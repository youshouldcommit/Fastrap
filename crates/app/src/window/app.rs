//! The window's state, and keeping what is on screen in step with it.

use super::actions::Pending;
use super::color::{Rgb, color, readable, rgb};
use super::history::History;
use super::model::{self, Entry, View};
use super::preview::{self, Job, Pictures};
use super::servers::Servers;
use super::speeds::Speeds;
use super::{format, platform, rows, tables};
use crate::ui;
use fastrap_core::config::{Config, Look, ModChoice, Setup};
use fastrap_core::cursor::{Cursor, Shape as CursorShape};
use fastrap_core::flags::Allowlist;
use fastrap_core::fonts::{self, Emoji, Font};
use fastrap_core::lang::{self, tr};
use fastrap_core::mods::{self, Pack};
use fastrap_core::paths::{Paths, walk};
use fastrap_core::settings::{self, Item, Kind, Page, find};
use fastrap_core::sky::Sky;
use fastrap_core::{deploy, gbs};
use slint::{ComponentHandle, Image, Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

const SAVE_AFTER: Duration = Duration::from_millis(300);
const TOAST_FOR: Duration = Duration::from_secs(4);

pub type Shared = Rc<RefCell<App>>;

thread_local! {
    static APP: RefCell<Option<Shared>> = const { RefCell::new(None) };
}

pub fn set_current(app: Option<Shared>) {
    APP.with(|a| *a.borrow_mut() = app);
}

/// Runs `f` on the window's state, from a callback on the window's thread.
pub fn with_app(f: impl FnOnce(&mut App)) {
    let Some(app) = APP.with(|a| a.borrow().clone()) else { return };
    // Only fails for a callback fired while another one is still running.
    if let Ok(mut app) = app.try_borrow_mut() {
        f(&mut app);
    }
}

/// Runs `f` on the window's thread, from any other thread.
pub fn post(f: impl FnOnce(&mut App) + Send + 'static) {
    // Fails only when the window is closing, and then nobody is waiting.
    let _ = slint::invoke_from_event_loop(move || with_app(f));
}

/// Does slow work off the window's thread and hands the result back.
pub fn later<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(&mut App, T) + Send + 'static) {
    std::thread::spawn(move || {
        let result = work();
        post(move |app| done(app, result));
    });
}

/// Keeps a model's rows in place, so the controls on screen survive an update.
fn sync<T: Clone + PartialEq + 'static>(model: &VecModel<T>, items: Vec<T>) {
    sync_by(model, items, |_| ());
}

/// The same, moving rows by their key so that ones that appear or go do not redraw the rest.
fn sync_by<T: Clone + PartialEq + 'static, K: PartialEq>(model: &VecModel<T>, items: Vec<T>, key: impl Fn(&T) -> K) {
    let keys: Vec<K> = items.iter().map(&key).collect();
    for i in (0..model.row_count()).rev() {
        if model.row_data(i).is_some_and(|old| !keys.contains(&key(&old))) {
            model.remove(i);
        }
    }
    for (i, item) in items.into_iter().enumerate() {
        match model.row_data(i) {
            Some(old) if key(&old) == keys[i] => {
                if old != item {
                    model.set_row_data(i, item);
                }
            }
            _ => model.insert(i, item),
        }
    }
    while model.row_count() > keys.len() {
        model.remove(model.row_count() - 1);
    }
}

#[derive(Default)]
struct Models {
    rows: Rc<VecModel<ui::Row>>,
    choices: HashMap<String, Rc<VecModel<ui::Choice>>>,
    nav: Rc<VecModel<ui::Nav>>,
    facts: Rc<VecModel<ui::Fact>>,
    flags: Rc<VecModel<ui::FlagRow>>,
    apps: Rc<VecModel<ui::AppRow>>,
    mods: Rc<VecModel<ui::ModRow>>,
    menu: Rc<VecModel<ui::Choice>>,
}

/// What a start of the window is asked for.
pub struct Options {
    pub config: Config,
    /// Captures never write anything.
    pub read_only: bool,
    pub view: Option<View>,
    pub selected: String,
    pub query: String,
}

pub struct App {
    pub window: slint::Weak<ui::SettingsWindow>,
    pub paths: Paths,
    pub config: Config,
    pub read_only: bool,
    history: History,
    pub view: View,
    pub query: String,
    pub selected: String,
    /// The color whose picker is open.
    pub picker: String,
    pub all_fonts: bool,
    pub open_app: Option<usize>,
    pub flag_filter: String,
    pub flag_problem: String,
    pub menu_filter: String,
    /// Messages under a setting's row: the text, and whether it is a problem.
    pub notes: HashMap<String, (String, bool)>,
    pub pictures: Pictures,
    /// Roblox's settings file, for what a setting is while left alone.
    pub xml: String,
    pub allow: Allowlist,
    pub disk_packs: Vec<Pack>,
    pack_files: BTreeMap<String, BTreeSet<String>>,
    pub installed_fonts: Vec<String>,
    roblox_fonts: Vec<String>,
    fonts_dir: Option<PathBuf>,
    pub pending: Option<Pending>,
    /// Opened only to ask about uninstalling.
    pub quit_after_dialog: bool,
    /// Opens the new Fastrap once this one has ended.
    pub restart: bool,
    /// A file dialog is open.
    pub picking: bool,
    dirty: bool,
    save_timer: slint::Timer,
    toast_timer: slint::Timer,
    pub poll_timer: slint::Timer,
    pub servers: Servers,
    pub speeds: Speeds,
    /// Whether this Windows account may count frames, once that is known.
    pub can_count: Option<bool>,
    models: Models,
    look: Option<Look>,
    /// The saved choice the window's texts are in.
    language: Option<String>,
    /// The welcome page has its size and place.
    pub placed: bool,
    scene: Option<Image>,
    chat: Option<Image>,
    pointer: Option<Image>,
    overlay: Option<Image>,
    view_key: String,
}

/// The fonts folder of the newest Roblox that has one: Fastrap's copies or Roblox's own.
fn find_fonts(paths: &Paths) -> Option<PathBuf> {
    let installed = deploy::installed(paths).map(|i| deploy::version_dir(paths, &i.guid).join("content/fonts")).filter(|p| p.is_dir());
    installed.or_else(|| {
        std::fs::read_dir(paths.roblox.join("Versions"))
            .ok()?
            .flatten()
            .map(|e| e.path().join("content/fonts"))
            .filter(|p| p.is_dir())
            .max_by_key(|p| p.metadata().and_then(|m| m.modified()).ok())
    })
}

/// What Roblox will have: the player's choice, otherwise what its settings file says now.
fn roblox_has(setup: &Setup, xml: &str, name: &str) -> String {
    setup.roblox.get(name).cloned().or_else(|| gbs::read(xml, name)).unwrap_or_default()
}

pub(super) fn gray_sky(setup: &Setup) -> bool {
    settings::active_flags(setup).get("FFlagDebugSkyGray").is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

/// The sky the preview draws. Roblox's gray one replaces colors, stars and pictures alike.
fn shown_sky(setup: &Setup) -> Sky {
    if !gray_sky(setup) {
        return setup.sky.clone();
    }
    let gray = || "#808080".to_string();
    Sky { top: gray(), middle: gray(), bottom: gray(), stars: 0.0, ..setup.sky.clone() }
}

/// How much larger Roblox draws its chat at each of its text sizes.
fn chat_text_size(choice: &str) -> f32 {
    match choice {
        "2" => 1.15,
        "3" => 1.3,
        "4" => 1.45,
        _ => 1.0,
    }
}

/// Every mod pack on disk, and the files each one changes.
pub fn scan_mods(paths: &Paths) -> (Vec<Pack>, BTreeMap<String, BTreeSet<String>>) {
    let packs = mods::list(paths);
    let files = packs
        .iter()
        .map(|p| (p.name.clone(), walk(&paths.mods().join(&p.name)).iter().map(|f| f.to_string_lossy().to_lowercase()).collect()))
        .collect();
    (packs, files)
}

impl App {
    pub fn new(window: &ui::SettingsWindow, paths: Paths, options: Options) -> App {
        let fonts_dir = find_fonts(&paths);
        let pictures = Pictures::new(|key, drawn| post(move |app| app.drawn(key, drawn)));
        let xml = std::fs::read_to_string(paths.roblox_settings()).unwrap_or_default();
        App {
            window: window.as_weak(),
            allow: Allowlist::load(&paths),
            roblox_fonts: fonts_dir.as_deref().map(|d| fonts::built_in(d.parent().and_then(|p| p.parent()).unwrap_or(d))).unwrap_or_default(),
            fonts_dir,
            paths,
            config: options.config,
            read_only: options.read_only,
            history: History::default(),
            view: options.view.unwrap_or(View::Page(Page::CursorSky)),
            query: options.query,
            selected: options.selected,
            picker: String::new(),
            all_fonts: false,
            open_app: None,
            flag_filter: String::new(),
            flag_problem: String::new(),
            menu_filter: String::new(),
            notes: HashMap::new(),
            pictures,
            xml,
            disk_packs: Vec::new(),
            pack_files: BTreeMap::new(),
            installed_fonts: Vec::new(),
            pending: None,
            quit_after_dialog: false,
            restart: false,
            picking: false,
            dirty: false,
            save_timer: slint::Timer::default(),
            toast_timer: slint::Timer::default(),
            poll_timer: slint::Timer::default(),
            servers: Servers::default(),
            speeds: Speeds::default(),
            can_count: None,
            models: Models::default(),
            look: None,
            language: None,
            placed: false,
            scene: None,
            chat: None,
            pointer: None,
            overlay: None,
            view_key: String::new(),
        }
    }

    /// Hands the models to the window once; later updates change them in place.
    pub fn connect_models(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let ui = window.global::<ui::Ui>();
        window.set_rows(ModelRc::from(self.models.rows.clone()));
        window.set_nav(ModelRc::from(self.models.nav.clone()));
        window.set_about_facts(ModelRc::from(self.models.facts.clone()));
        ui.set_flags(ModelRc::from(self.models.flags.clone()));
        ui.set_apps(ModelRc::from(self.models.apps.clone()));
        ui.set_mods(ModelRc::from(self.models.mods.clone()));
        ui.set_menu(ModelRc::from(self.models.menu.clone()));
    }

    fn drawn(&mut self, key: String, drawn: Option<preview::Drawn>) {
        self.pictures.put(key, drawn);
        // One redraw once everything asked for has arrived, not one per picture.
        if !self.pictures.waiting() {
            self.refresh();
        }
    }

    pub fn scan_mods(&self) {
        let paths = self.paths.clone();
        later(move || scan_mods(&paths), |app, (packs, files)| {
            app.disk_packs = packs;
            app.pack_files = files;
            app.refresh();
        });
    }

    // ---- Changing the config

    /// Runs one edit: remembers it for undo, saves it soon and redraws.
    pub fn edit(&mut self, id: &str, what: &str, flowing: bool, change: impl FnOnce(&mut Config)) -> bool {
        let before = self.config.clone();
        change(&mut self.config);
        if self.config == before {
            self.refresh();
            return false;
        }
        self.history.record(before, id, what, flowing, Instant::now());
        self.changed_config();
        self.toast(format!("{what} changed"), "Undo");
        self.refresh();
        true
    }

    /// A change that is not a step to undo: facts about Windows, or the welcome page.
    pub fn changed_config(&mut self) {
        self.dirty = true;
        if self.read_only {
            return;
        }
        self.save_timer.start(slint::TimerMode::SingleShot, SAVE_AFTER, || with_app(App::save_now));
    }

    pub fn save_now(&mut self) {
        if !self.dirty || self.read_only {
            return;
        }
        match self.config.save(&self.paths.config()) {
            Ok(()) => self.dirty = false,
            Err(e) => {
                fastrap_core::log::line(format!("Saving settings failed: {e}"));
                self.toast(format!("Your changes could not be saved. {e}"), "");
            }
        }
    }

    pub fn undo(&mut self, redo: bool) {
        let done = if redo { self.history.redo(&mut self.config) } else { self.history.undo(&mut self.config) };
        match done {
            Some(what) => {
                self.changed_config();
                self.toast(format!("{}: {what}", if redo { "Redone" } else { "Undone" }), if redo { "Undo" } else { "Redo" });
            }
            None => self.toast(format!("Nothing to {}", if redo { "redo" } else { "undo" }), ""),
        }
        self.refresh();
    }

    pub fn toast(&mut self, text: String, action: &str) {
        let Some(window) = self.window.upgrade() else { return };
        window.set_toast(tr(&text).into());
        window.set_toast_action(action.into());
        // An update is worth more than a glance, so that one stays until it is answered.
        match action {
            "Restart" => self.toast_timer.stop(),
            _ => self.toast_timer.start(slint::TimerMode::SingleShot, TOAST_FOR, || with_app(|a| a.hide_toast())),
        }
    }

    pub fn hide_toast(&mut self) {
        if let Some(window) = self.window.upgrade() {
            window.set_toast(SharedString::default());
        }
    }

    // ---- Drawing

    pub fn scale(&self) -> f32 {
        self.config.look.scale.clamp(0.8, 1.6)
    }

    fn dpi(&self) -> f32 {
        self.window.upgrade().map_or(1.0, |w| w.window().scale_factor())
    }

    fn size(&self) -> (f32, f32) {
        let Some(w) = self.window.upgrade() else { return platform::MAIN };
        let size = w.window().size().to_logical(w.window().scale_factor());
        if size.width < 1.0 { platform::MAIN } else { (size.width, size.height) }
    }

    /// Sets every color and size from the look.
    fn theme(&mut self, window: &ui::SettingsWindow) {
        let look = &self.config.look;
        if self.look.as_ref() == Some(look) {
            return;
        }
        let theme = window.global::<ui::Theme>();
        let [background, sidebar, card, control, line] = [&look.background, &look.sidebar, &look.card, &look.control, &look.line].map(|c| rgb(c));
        // Whatever the player picks, words stay readable on what they sit on.
        let best: Rgb = if super::color::contrast([0; 3], background) > super::color::contrast([255; 3], background) { [0; 3] } else { [255; 3] };
        let text = readable(rgb(&look.text), &[background], best, 4.5);
        // A panel the text cannot be read on moves towards the background, where it can.
        let [sidebar, card, control] = [sidebar, card, control].map(|surface| readable(surface, &[text], background, 4.5));
        let surfaces = [background, sidebar, card];
        let muted = readable(rgb(&look.muted), &surfaces, text, 4.5);
        let accent = readable(rgb(&look.accent), &[background, card], text, 2.0);
        let on_accent = readable(rgb(&look.on_accent), &[accent], rgb(&look.on_accent), 4.5);
        theme.set_background(color(background));
        theme.set_sidebar(color(sidebar));
        theme.set_card(color(card));
        theme.set_control(color(control));
        theme.set_line(color(line));
        theme.set_text(color(text));
        theme.set_muted(color(muted));
        theme.set_accent(color(accent));
        theme.set_on_accent(color(on_accent));
        theme.set_edge(color(readable([0x6b, 0x70, 0x79], &[background, card], text, 3.0)));
        theme.set_changed(color(readable(rgb(&look.changed), &[background, card], text, 3.0)));
        theme.set_warn(color(readable([255, 143, 143], &[background, card], text, 4.5)));
        theme.set_font(look.font.as_str().into());
        theme.set_radius(look.radius.clamp(0.0, 20.0));
        theme.set_scale(self.scale());
        theme.set_row(look.row_height.clamp(38.0, 72.0) * self.scale());
        theme.set_quick(if look.animate { 130 } else { 0 });
        platform::title_bar(window.window(), background, text);
        self.look = Some(look.clone());
    }

    /// Widths of the three columns, and the height of the preview.
    fn layout(&self, window: &ui::SettingsWindow) -> (f32, f32) {
        let (width, height) = self.size();
        let k = self.scale();
        let look = &self.config.look;
        let sidebar = (look.sidebar_width.clamp(170.0, 320.0) * k).min(width * 0.43);
        // The settings keep at least this much; the preview gives way first.
        let panel = (look.panel_width.clamp(300.0, 560.0) * k).min(width - sidebar - 440.0 * k);
        let shown = look.preview && width >= 980.0 && panel >= 290.0;
        let main = width - sidebar - if shown { panel } else { 0.0 };
        let inner = panel - 40.0 * k;
        // Larger text needs more of the panel, so the picture takes less of it.
        let preview_h = (inner * 0.882).min(height * (0.4 / k.max(1.0)).max(0.28)).round();
        window.set_sidebar_width(sidebar.round());
        window.set_panel_width(panel.max(0.0).round());
        window.set_show_panel(shown);
        window.set_panel_left(look.preview_left);
        window.set_preview_height(preview_h);
        let ui = window.global::<ui::Ui>();
        ui.set_width((main - 56.0 * k).min(900.0 * k).round());
        ui.set_window_height(height);
        let dpi = self.dpi();
        ui.set_dpi(dpi);
        // Drawn at the exact pixels, or the renderer gives it stair steps.
        window.set_logo(crate::face::logo((30.0 * k * dpi).round() as u32));
        (inner.round(), preview_h)
    }

    /// Everything the window says itself follows at once; the rest is written again by `refresh`.
    fn speak(&mut self) {
        if self.language.as_ref() == Some(&self.config.language) {
            return;
        }
        lang::set(&self.config.language);
        crate::speech::apply();
        self.language = Some(self.config.language.clone());
    }

    pub fn refresh(&mut self) {
        let Some(window) = self.window.upgrade() else { return };
        self.speak();
        self.theme(&window);
        let (inner, preview_h) = self.layout(&window);
        let mut entries = model::entries(&self.config, self.view, &self.query);
        // Asking for something Windows already allows would only confuse.
        if self.can_count != Some(false) {
            entries.retain(|e| !matches!(e, Entry::Setting { item, .. } if item.id == "hud.allow"));
        }
        let view_key = format!("{:?} {}", self.view, self.query);
        if view_key != self.view_key {
            self.view_key = view_key;
            window.invoke_scroll_top();
        }
        self.nav();
        window.set_heading(tr(if self.query.trim().is_empty() { self.view.title() } else { "Search results" }).into());
        let item = self.described(&entries);
        self.rows(&entries, item.map_or("", |i| i.id));
        self.lists();
        self.fill_servers(&window);
        self.fill_speeds(&window);
        self.about(&window, item, inner, preview_h);
        if window.get_welcome() {
            self.fill_welcome(&window);
        }
    }

    fn fill_welcome(&mut self, window: &ui::SettingsWindow) {
        let setup = window.global::<ui::Setup>();
        let dpi = self.dpi();
        setup.set_language(lang::name(lang::current()).into());
        let looks = rows::look_tiles(&self.config);
        let overlays = rows::first_overlays(&self.config, &mut self.pictures, dpi);
        for (id, tiles) in [("welcome looks", looks), ("welcome overlays", overlays)] {
            let model = self.models.choices.entry(id.into()).or_default().clone();
            sync(&model, tiles);
            if id == "welcome looks" { setup.set_looks(ModelRc::from(model)) } else { setup.set_overlays(ModelRc::from(model)) }
        }
    }

    fn nav(&mut self) {
        let count = |n: usize| if n == 0 { SharedString::default() } else { n.to_string().into() };
        let searching = !self.query.trim().is_empty();
        let entry = |view: View, label: &str, icon: &str, number: usize, bottom: bool| ui::Nav {
            id: view.id().into(),
            label: tr(label).into(),
            icon: icon.into(),
            count: count(number),
            active: !searching && self.view == view,
            bottom,
        };
        let tool = |view: View, icon: &str| entry(view, view.title(), icon, 0, false);
        let mut all = vec![tool(View::Favorites, "star"), tool(View::Servers, "globe"), tool(View::Speed, "bars")];
        for page in Page::ALL.into_iter().filter(|p| *p != Page::Look) {
            let (icon, number) = match page {
                Page::CursorSky => ("look", 0),
                Page::FontsSounds => ("text", 0),
                Page::Graphics => ("gfx", 0),
                Page::Flags => ("flag", self.config.setup.flags.len()),
                Page::Mods => ("mods", self.pack_order().iter().filter(|p| p.on).count()),
                Page::Launching => ("play", 0),
                Page::Overlay => ("meter", 0),
                Page::Playing => ("eye", 0),
                Page::Version | Page::Look => ("box", 0),
            };
            all.push(entry(View::Page(page), page.title(), icon, number, false));
        }
        // As many as that page lists, parts included.
        all.push(entry(View::Changes, "Changes", "undo", model::changed(&self.config).len(), true));
        all.push(entry(View::Page(Page::Look), Page::Look.title(), "paint", 0, true));
        sync(&self.models.nav, all);
    }

    fn rows(&mut self, entries: &[Entry], described: &str) {
        let own_page = |item: &Item| self.query.trim().is_empty() && self.view == View::Page(item.page);
        let dpi = self.dpi();
        let packs = format::packs_on(&self.pack_order());
        let mut ctx = rows::Context {
            config: &self.config,
            xml: &self.xml,
            picker: &self.picker,
            fonts: &self.roblox_fonts,
            fonts_dir: self.fonts_dir.as_deref(),
            all_fonts: self.all_fonts,
            notes: &self.notes,
            pictures: &mut self.pictures,
            dpi,
            full: !self.query.trim().is_empty() || self.view == View::Favorites,
            explained: self.window.upgrade().is_some_and(|w| w.get_show_panel()),
        };
        let mut out: Vec<(ui::Row, Vec<ui::Choice>)> = Vec::new();
        for entry in entries {
            let (mut row, choices) = match entry {
                Entry::Heading { .. } => (rows::heading(entry, ctx.config), Vec::new()),
                Entry::Setting { item, .. } if matches!(item.kind, Kind::Apps | Kind::Flags | Kind::Mods) && own_page(item) => {
                    let mut row = rows::blank(match item.kind {
                        Kind::Apps => 13,
                        Kind::Mods => 14,
                        _ => 15,
                    });
                    row.id = item.id.into();
                    (row, Vec::new())
                }
                Entry::Setting { item, titled } => rows::setting(&mut ctx, item, *titled),
                Entry::Change { item, part_of } => (rows::change(ctx.config, item, *part_of, &packs), Vec::new()),
                Entry::Servers => (rows::blank(16), Vec::new()),
                Entry::Speed => (rows::blank(17), Vec::new()),
                Entry::Message { title, help, button } => {
                    let mut row = rows::blank(12);
                    (row.title, row.help) = (tr(title).into(), tr(help).into());
                    if let Some((label, id)) = button {
                        (row.link, row.link_id) = (tr(label).into(), (*id).into());
                        row.id = (*id).into();
                    }
                    (row, Vec::new())
                }
            };
            let after_heading = out.last().is_none_or(|(p, _)| p.kind == 0 || p.kind == 12);
            row.divider = !after_heading && !matches!(row.kind, 0 | 12 | 13..=17);
            // The editors fill their page, so marking them would mark everything.
            let editor = matches!(row.kind, 13..=17);
            row.selected = !editor && !matches!(row.kind, 0 | 12) && row.id == described;
            // Tiles have the heading above them for a title.
            if row.kind == 8
                && row.title.is_empty()
                && row.id == described
                && let Some((above, _)) = out.last_mut().filter(|(r, _)| r.kind == 0)
            {
                (above.selected, above.more) = (true, true);
            }
            out.push((row, choices));
        }
        let mut live = Vec::with_capacity(out.len());
        for (mut row, choices) in out {
            if !choices.is_empty() {
                let model = self.models.choices.entry(row.id.to_string()).or_default().clone();
                sync(&model, choices);
                row.choices = ModelRc::from(model);
            }
            live.push(row);
        }
        sync_by(&self.models.rows, live, |r| (r.kind, r.id.clone(), r.title.clone()));
    }

    fn lists(&mut self) {
        let Some(window) = self.window.upgrade() else { return };
        let ui = window.global::<ui::Ui>();
        let flags = tables::flag_rows(&self.config, &self.allow, &self.flag_filter)
            .into_iter()
            .map(|(name, value, works, named)| ui::FlagRow { name: name.into(), value: value.into(), works, named })
            .collect();
        if self.view == View::Page(Page::Flags) {
            sync_by(&self.models.flags, flags, |f| f.name.clone());
        }
        ui.set_flag_total(self.config.setup.flags.len() as i32);
        ui.set_ignored(tables::ignored(&self.config, &self.allow) as i32);
        ui.set_flag_problem(tr(&self.flag_problem).into());
        let apps = self
            .config
            .setup
            .apps
            .iter()
            .enumerate()
            .map(|(i, a)| ui::AppRow {
                index: i as i32,
                on: a.on,
                name: a.name.as_str().into(),
                path: a.path.display().to_string().into(),
                args: a.args.as_str().into(),
                before: a.before,
                delay: a.delay.to_string().into(),
                minimized: a.minimized,
                close: a.close_with_game,
                open: self.open_app == Some(i),
                problem: if a.path.as_os_str().is_empty() {
                    tr("Choose the program to start").into()
                } else if !a.path.is_file() {
                    tr("This program is not there any more").into()
                } else {
                    SharedString::default()
                },
            })
            .collect();
        sync(&self.models.apps, apps);
        let order = tables::packs(&self.config.setup.mods, &self.disk_packs);
        let clashes = tables::clashes(&order, &self.pack_files);
        let last = order.len().saturating_sub(1);
        let mods = order
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let pack = self.disk_packs.iter().find(|p| p.name == c.name);
                let info = pack.map_or_else(String::new, |p| format!("{}, {}", tr(&format::count(p.files, "file", "files")), tr(&format::size(p.bytes))));
                ui::ModRow {
                    index: i as i32,
                    on: c.on,
                    name: c.name.as_str().into(),
                    info: info.into(),
                    clash: clashes.get(&c.name).map_or_else(SharedString::default, |t| tr(t).into()),
                    first: i == 0,
                    last: i == last,
                }
            })
            .collect();
        sync_by(&self.models.mods, mods, |m| m.name.clone());
    }

    /// The setting the panel explains: the chosen one if it is on screen, else the first.
    fn described(&self, entries: &[Entry]) -> Option<&'static Item> {
        let shown: Vec<&'static Item> = entries
            .iter()
            .filter_map(|e| match e {
                Entry::Setting { item, .. } | Entry::Change { item, .. } => Some(*item),
                _ => None,
            })
            .collect();
        shown.iter().find(|i| i.id == self.selected).or_else(|| shown.iter().find(|i| !matches!(i.kind, Kind::Button(_)))).or_else(|| shown.first()).copied()
    }

    fn about(&mut self, window: &ui::SettingsWindow, item: Option<&'static Item>, inner: f32, preview_h: f32) {
        let mut facts = Vec::new();
        let fact = |label: &str, value: String| ui::Fact { label: tr(label).into(), value: value.into() };
        match item {
            Some(item) => {
                window.set_about_title(format::full_title(item).into());
                window.set_about_body(tr(item.help).into());
                window.set_about_id(item.id.into());
                window.set_about_favorite(self.config.favorites.iter().any(|f| f == item.id));
                window.set_about_can_reset(!matches!(item.kind, Kind::Button(_)) && item.changed(&self.config));
                if !matches!(item.kind, Kind::Button(_)) {
                    let now = (item.get)(&self.config);
                    let left_alone = if now.is_empty() { rows::roblox_value(item, &self.xml) } else { None };
                    let packs = matches!(item.kind, Kind::Mods).then(|| format::packs_on(&self.pack_order()));
                    facts.push(fact("Now", packs.as_deref().map_or_else(|| format::shown(item, left_alone.as_deref().unwrap_or(&now)), tr)));
                    let whose = match item.parent {
                        "screen" => "In this style",
                        "look" => "In this look",
                        "hud" => "In this style",
                        _ => "Default",
                    };
                    let default = match packs {
                        Some(packs) if packs != "None" => tr("All off"),
                        _ => format::shown(item, &item.default(&self.config)),
                    };
                    facts.push(fact(whose, default));
                }
            }
            None => {
                window.set_about_title(tr(self.view.title()).into());
                window.set_about_body(tr(self.view.about()).into());
                window.set_about_id(SharedString::default());
            }
        }
        sync(&self.models.facts, facts);
        self.preview(window, item, inner, preview_h);
    }

    fn preview(&mut self, window: &ui::SettingsWindow, item: Option<&Item>, inner: f32, height: f32) {
        if !window.get_show_panel() || inner < 1.0 || height < 1.0 {
            return;
        }
        let dpi = self.dpi();
        let setup = &self.config.setup;
        let launch = item.is_some_and(|i| i.id == "screen" || i.id.starts_with("screen."));
        let px = |v: f32| (v * dpi).round().max(1.0) as u32;
        let mut view = ui::Preview { launch, ..Default::default() };
        let cap = roblox_has(setup, &self.xml, "FramerateCap").parse::<f32>().ok().filter(|c| *c > 0.0).unwrap_or(60.0);
        // What is drawn over the preview follows the preview's size, not the window's text size.
        let unit = (inner / 340.0).clamp(0.6, 1.6);
        view.pointer_size = 64.0 * unit;
        if launch {
            let screen = &setup.screen;
            let (x, y, w, h, scale) = preview::face_spot(screen.dimensions(), &screen.place, (inner, height));
            (view.face_x, view.face_y, view.face_w, view.face_h) = (x, y, w, h);
            let mut face = crate::face::data(screen, Some("Jailbreak"), "Downloading Roblox", scale);
            crate::face::sharpen(&mut face, screen, (w, h), dpi);
            window.set_face(face);
        } else {
            let radius = (self.config.look.radius.clamp(0.0, 20.0) * 1.25).min(16.0);
            let scene = Job::Scene { w: px(inner), h: px(height), radius: px(radius), dot: dpi, sky: shown_sky(setup) };
            self.scene = self.pictures.get(scene).or_else(|| self.scene.take());
            let fonts_dir = self.fonts_dir.as_deref();
            let roblox_emoji = || fonts_dir.map(|d| d.join("TwemojiMozilla.ttf"));
            let emoji = match &setup.emoji {
                Emoji::Roblox => roblox_emoji(),
                Emoji::Windows => Some(crate::pictures::windows_font("seguiemj.ttf")),
                Emoji::File(path) => Some(path.clone()),
            };
            let text = unit * chat_text_size(&roblox_has(setup, &self.xml, "PreferredTextSize"));
            let chat = Job::Chat { file: rows::font_file(&setup.font, fonts_dir), emoji, size: px(13.0 * text), line: px(19.0 * text) };
            self.chat = self.pictures.get(chat).or_else(|| self.chat.take());
            let mut cursor = setup.cursor.clone();
            // Roblox's own cursor cannot be drawn from here, so a plain arrow stands in for it.
            if cursor.shape == CursorShape::Roblox || (cursor.shape == CursorShape::Image && cursor.image.is_none()) {
                cursor = Cursor { shape: CursorShape::Arrow, size: 44, ..Default::default() };
            }
            let pointer = Job::Pointer { cursor, size: px(64.0 * unit) };
            self.pointer = self.pictures.get(pointer).or_else(|| self.pointer.take());
            let mine = self.view == View::Page(Page::Overlay) || item.is_some_and(|i| i.page == Page::Overlay);
            if self.config.follow_games && self.config.hud_on {
                // Larger than life next to the game around it, or nobody could read it here.
                // Below the chat, where the standard style sits.
                let chat = self.chat.as_ref().map_or(0.0, |c| c.size().height as f32 / dpi + 42.0);
                let room = if mine { (inner * 0.86, (height - chat).max(height * 0.5)) } else { (inner * 0.42, height * 0.5) };
                let most = if mine { 1.0 } else { 0.6 } * unit;
                let hud = self.config.hud.clone();
                let job = Job::Hud { hud: Box::new(hud.clone()), fps: cap, w: px(room.0), h: px(room.1), most: most * dpi, slot: 0 };
                self.overlay = self.pictures.get(job).or_else(|| self.overlay.take());
                if let Some(size) = self.overlay.as_ref().map(Image::size).filter(|s| s.width > 1) {
                    let (w, h) = (size.width as f32 / dpi, size.height as f32 / dpi);
                    // The distance from the edge shrinks with the game.
                    let shrunk = inner / 1920.0 * 2.2;
                    (view.overlay_x, view.overlay_y) = crate::hud::paint::spot(&hud, (inner, height), (w, h), shrunk);
                    (view.overlay_w, view.overlay_h, view.overlay_gap) = (w, h, hud.margin * shrunk);
                    view.overlay = self.overlay.clone().unwrap_or_default();
                    (view.has_overlay, view.movable) = (true, mine);
                    if mine {
                        view.note = tr("Shown larger").into();
                    }
                }
            }
            view.scene = self.scene.clone().unwrap_or_default();
            view.pointer = self.pointer.clone().unwrap_or_default();
            if let Some(chat) = self.chat.as_ref().filter(|_| roblox_has(setup, &self.xml, "ChatVisible") != "false") {
                let size = chat.size();
                (view.chat, view.chat_w, view.chat_h) = (chat.clone(), size.width as f32 / dpi, size.height as f32 / dpi);
            }
            if setup.sky.folder.is_some() && !gray_sky(setup) {
                view.note = tr("Your own sky pictures are not drawn here").into();
            } else if matches!(&setup.font, Font::File(p) if !p.is_file()) {
                view.note = tr("The font file is gone").into();
            }
        }
        window.set_preview(view);
    }

    /// Sets the colors again too, for when the window has only just appeared.
    pub fn redraw_all(&mut self) {
        self.look = None;
        self.refresh();
    }

    /// Fastrap was started again while this window is open.
    pub fn woken(&mut self, at: Option<String>) {
        let Some(window) = self.window.upgrade() else { return };
        window.window().set_minimized(false);
        if let Some(item) = at.and_then(|id| find(&id)) {
            self.nav_to(&View::Page(item.page).id());
            self.selected = item.id.into();
            window.global::<ui::Ui>().set_wanted(item.id.into());
            self.refresh();
        }
    }

    /// The order the mod list is shown in, with packs that are only on disk at the end.
    pub fn pack_order(&self) -> Vec<ModChoice> {
        tables::packs(&self.config.setup.mods, &self.disk_packs)
    }

    pub fn item(&self, id: &str) -> Option<&'static Item> {
        find(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preview_draws_the_sky_the_settings_give() {
        let mut setup = Setup::default();
        assert_eq!(shown_sky(&setup), setup.sky);
        setup.flags.insert("FFlagDebugSkyGray".into(), "True".into());
        let sky = shown_sky(&setup);
        assert!(sky.top == sky.bottom && sky.middle == sky.top && sky.stars == 0.0);
        setup.flags_on = false;
        assert_eq!(shown_sky(&setup), setup.sky, "flags switched off change nothing");
    }

    #[test]
    fn the_players_choice_beats_what_roblox_has() {
        let mut setup = Setup::default();
        assert_eq!(roblox_has(&setup, "", "ChatVisible"), "");
        setup.roblox.insert("ChatVisible".into(), "false".into());
        assert_eq!(roblox_has(&setup, "", "ChatVisible"), "false");
        assert!(chat_text_size("4") > chat_text_size(""));
    }
}
