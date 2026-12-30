//! The window's state, and keeping what is on screen in step with it.

use super::actions::Pending;
use super::color::{Rgb, color, hsv, readable, rgb};
use super::history::History;
use super::home::Home;
use super::model::{self, Card, Entry};
use super::preview::{self, Job, Pictures};
use super::played::Played;
use super::releases::Notices;
use crate::miniature::{Files, Parts};
use super::servers::Servers;
use super::speeds::Speeds;
use super::{format, platform, rows, tables};
use crate::ui;
use fastrap_core::config::{Config, Look, ModChoice, Setup};
use fastrap_core::cursor::{Cursor, Shape as CursorShape};
use fastrap_core::flags::{self, Allowlist, Values};
use fastrap_core::fonts::{self, Emoji, Font};
use fastrap_core::lang::{self, tr};
use fastrap_core::mods::{self, Pack};
use fastrap_core::paths::{Paths, walk};
use fastrap_core::settings::{self, Item, Kind, Page, Tab, find};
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
    bands: Rc<VecModel<ui::Band>>,
    /// The cards of a band's side, and the rows of a card, each by its name.
    cards: HashMap<String, Rc<VecModel<ui::Card>>>,
    rows: HashMap<String, Rc<VecModel<ui::Row>>>,
    pages: Rc<VecModel<ui::Choice>>,
    choices: HashMap<String, Rc<VecModel<ui::Choice>>>,
    nav: Rc<VecModel<ui::Nav>>,
    facts: Rc<VecModel<ui::Fact>>,
    flags: Rc<VecModel<ui::FlagRow>>,
    apps: Rc<VecModel<ui::AppRow>>,
    mods: Rc<VecModel<ui::ModRow>>,
    menu: Rc<VecModel<ui::Choice>>,
    played: Rc<VecModel<ui::HistoryRow>>,
    days: Rc<VecModel<ui::DayBar>>,
    top_games: Rc<VecModel<ui::TopGame>>,
    profiles: Rc<VecModel<ui::PerformanceChoice>>,
}

/// What a start of the window is asked for.
pub struct Options {
    pub config: Config,
    /// Captures never write anything.
    pub read_only: bool,
    pub view: Option<Page>,
    pub selected: String,
    pub query: String,
}

pub struct App {
    pub window: slint::Weak<ui::SettingsWindow>,
    pub paths: Paths,
    pub config: Config,
    pub read_only: bool,
    history: History,
    pub view: Page,
    pub query: String,
    pub selected: String,
    /// The color whose picker is open.
    pub picker: String,
    pub all_fonts: bool,
    /// The editor for the order of the overlay's lines is open.
    pub ordering: bool,
    pub open_app: Option<usize>,
    pub flag_saved: bool,
    pub flag_error_name: String,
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
    roblox_files: Files,
    pub pending: Option<Pending>,
    /// Opened only to ask about uninstalling.
    pub quit_after_dialog: bool,
    pub notices: Notices,
    /// A file dialog is open.
    pub picking: bool,
    dirty: bool,
    save_timer: slint::Timer,
    toast_timer: slint::Timer,
    pub poll_timer: slint::Timer,
    pub update_timer: slint::Timer,
    pub servers: Servers,
    pub speeds: Speeds,
    pub played: Played,
    pub home: Home,
    /// Whether this Windows account may count frames, once that is known.
    pub can_count: Option<bool>,
    models: Models,
    look: Option<Look>,
    /// The saved choice the window's texts are in.
    language: Option<String>,
    /// The welcome page has its size and place.
    pub placed: bool,
    scene: Option<Image>,
    /// A picture that takes the whole preview.
    full: Option<Image>,
    small_scene: Option<Image>,
    chat: Option<Image>,
    pointer: Option<Image>,
    overlay: Option<Image>,
    view_key: String,
    /// Cards side by side, and the room inside one that goes across.
    columns: usize,
    pub room: f32,
}

/// The fonts folder of the newest Roblox that has one: Fastrap's copies or Roblox's own.
pub fn find_fonts(paths: &Paths) -> Option<PathBuf> {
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
            roblox_files: Files::of(&paths, fonts_dir.as_deref()),
            fonts_dir,
            paths,
            config: options.config,
            read_only: options.read_only,
            history: History::default(),
            view: options.view.unwrap_or(Page::Home),
            query: options.query,
            selected: options.selected,
            picker: String::new(),
            all_fonts: false,
            ordering: false,
            open_app: None,
            flag_saved: false,
            flag_error_name: String::new(),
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
            notices: Notices::default(),
            picking: false,
            dirty: false,
            save_timer: slint::Timer::default(),
            toast_timer: slint::Timer::default(),
            poll_timer: slint::Timer::default(),
            update_timer: slint::Timer::default(),
            servers: Servers::default(),
            speeds: Speeds::default(),
            played: Played::default(),
            home: Home::default(),
            can_count: None,
            models: Models::default(),
            look: None,
            language: None,
            placed: false,
            scene: None,
            full: None,
            small_scene: None,
            chat: None,
            pointer: None,
            overlay: None,
            view_key: String::new(),
            columns: 2,
            room: 700.0,
        }
    }

    /// Hands the models to the window once; later updates change them in place.
    pub fn connect_models(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let ui = window.global::<ui::Ui>();
        window.set_bands(ModelRc::from(self.models.bands.clone()));
        window.set_pages(ModelRc::from(self.models.pages.clone()));
        window.set_nav(ModelRc::from(self.models.nav.clone()));
        window.set_about_facts(ModelRc::from(self.models.facts.clone()));
        ui.set_flags(ModelRc::from(self.models.flags.clone()));
        ui.set_apps(ModelRc::from(self.models.apps.clone()));
        ui.set_mods(ModelRc::from(self.models.mods.clone()));
        ui.set_menu(ModelRc::from(self.models.menu.clone()));
        window.global::<ui::Tools>().set_played(ModelRc::from(self.models.played.clone()));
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

    /// The next process reads the file, so a failed save must stop the launch and keep its error visible.
    pub(super) fn ready_to_launch(&mut self) -> bool {
        if self.read_only {
            return false;
        }
        self.save_now();
        !self.dirty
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
        self.toast_timer.start(slint::TimerMode::SingleShot, TOAST_FOR, || with_app(|a| a.hide_toast()));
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

    pub fn dpi(&self) -> f32 {
        self.window.upgrade().map_or(1.0, |w| w.window().scale_factor())
    }

    fn size(&self) -> (f32, f32) {
        let Some(w) = self.window.upgrade() else { return platform::MAIN };
        let size = w.window().size().to_logical(w.window().scale_factor());
        if size.width < 1.0 { platform::MAIN } else { (size.width, size.height) }
    }

    /// The height of one setting.
    fn line(&self) -> f32 {
        (self.config.look.row_height.clamp(32.0, 60.0) * self.scale()).round()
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
        theme.set_row(self.line());
        theme.set_quick(if look.animate { 130 } else { 0 });
        platform::title_bar(window.window(), background, text);
        self.look = Some(look.clone());
    }

    /// Widths of the three columns, and the size of the preview.
    fn layout(&mut self, window: &ui::SettingsWindow) -> (f32, f32) {
        let (width, height) = self.size();
        let k = self.scale();
        let look = &self.config.look;
        let (edge, gap) = (20.0 * k, 12.0 * k);
        let sidebar = (look.sidebar_width.clamp(170.0, 320.0) * k).min(width * 0.43).round();
        // The settings keep at least this much; the preview gives way first.
        let panel = ((look.panel_width.clamp(300.0, 560.0) - 20.0) * k).min(width - sidebar - edge - gap - 440.0 * k).round();
        let shown = look.preview && width >= 980.0 && panel >= 270.0;
        let main = width - sidebar - edge - if shown { panel + gap } else { 0.0 };
        // What the text under it needs comes first: a help text, two values and the buttons.
        let preview_h = (panel * 0.9).min(height * 0.42).min((height - 415.0 * k).max(height * 0.28)).round();
        window.set_sidebar_width(sidebar);
        window.set_panel_width(panel.max(0.0));
        window.set_show_panel(shown);
        window.set_panel_left(look.preview_left);
        window.set_preview_height(preview_h);
        // Two columns once each has room for a name and its control.
        self.columns = if main / k >= 640.0 { 2 } else { 1 };
        self.room = main - 32.0 * k;
        let ui = window.global::<ui::Ui>();
        ui.set_width(self.room);
        ui.set_window_height(height);
        let dpi = self.dpi();
        ui.set_dpi(dpi);
        // Drawn at the exact pixels, or the renderer gives it stair steps.
        window.set_logo(crate::face::logo((32.0 * k * dpi).round() as u32));
        (panel, preview_h)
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
        window.set_available_version(self.notices.version(self.config.notify_fastrap).into());
        let (inner, preview_h) = self.layout(&window);
        let cards = self.cards();
        let view_key = format!("{:?} {}", self.view, self.query);
        if view_key != self.view_key {
            self.view_key = view_key;
            window.invoke_scroll_top();
        }
        self.nav(&window);
        self.bands(&cards);
        self.lists(&cards);
        self.fill_servers(&window);
        self.fill_speeds(&window);
        self.fill_played();
        self.fill_home(&window, self.view == Page::Home && self.query.trim().is_empty());
        self.fill_picker(&window);
        self.about(&window, &cards, inner, preview_h);
        if window.get_welcome() {
            self.fill_welcome(&window);
        }
    }

    fn cards(&self) -> Vec<Card> {
        let mut cards = model::cards(&self.config, self.view, &self.query);
        // Asking for something Windows already allows would only confuse.
        if self.can_count != Some(false) {
            for card in &mut cards {
                for entry in &mut card.entries {
                    if let Entry::Chips(items) = entry {
                        items.retain(|i| i.id != "hud.allow");
                    }
                }
                card.entries.retain(|e| !matches!(e, Entry::Setting(i) if i.id == "hud.allow") && !matches!(e, Entry::Chips(items) if items.is_empty()));
            }
            cards.retain(|c| !c.entries.is_empty());
        }
        cards
    }

    /// The pointer rests on a setting, so the panel explains it. Nothing else changes.
    pub fn point_at(&mut self, id: &str) {
        let Some(window) = self.window.upgrade() else { return };
        if self.selected == id || self.item(id).is_none() {
            return;
        }
        self.selected = id.into();
        let (inner, preview_h) = self.layout(&window);
        let cards = self.cards();
        self.about(&window, &cards, inner, preview_h);
    }

    fn fill_picker(&self, window: &ui::SettingsWindow) {
        let ui = window.global::<ui::Ui>();
        let item = find(&self.picker);
        if let Some(item) = item {
            let value = (item.get)(&self.config);
            let (h, s, v) = hsv(rgb(&value));
            ui.set_hue(h);
            ui.set_sat(s);
            ui.set_val(v);
            ui.set_color_title(format::full_title(item).into());
            ui.set_swatches(ModelRc::from(Rc::new(VecModel::from(super::rows::swatches(&value)))));
            ui.set_color_value(value.into());
        }
        ui.set_color_id(item.map_or("", |i| i.id).into());
    }

    fn fill_played(&self) {
        if self.view == Page::Played {
            sync_by(&self.models.played, self.played_rows(), |g| g.place.clone());
        }
    }

    pub(super) fn profiles(&self, home: &ui::Home) {
        use fastrap_core::performance::{PROFILES, selected};
        let active = selected(&self.config);
        let choices = PROFILES.into_iter().map(|p| ui::PerformanceChoice {
            id: p.id.into(),
            label: tr(p.name).into(),
            fps: p.fps.map(|limit| tr(&format!("{limit} FPS"))).unwrap_or_default().into(),
            level: format!("{} {}/10", tr("Graphics level"), p.quality).into(),
            quality: format!("{}/10", p.quality).into(),
            selected: active.is_some_and(|a| a.id == p.id),
        }).collect();
        sync(&self.models.profiles, choices);
        home.set_profiles(ModelRc::from(self.models.profiles.clone()));
        let snapshot = self.config.hud_on && self.config.follow_games && self.config.overlay_mode() == fastrap_core::hud::Mode::Snapshot;
        home.set_stats_key(if snapshot { self.config.hud_key.as_str().into() } else { Default::default() });
        home.set_can_restore(self.config.before_profile.is_some());
        home.set_custom(active.is_none());
    }

    pub fn days(&self, home: &ui::Home, days: Vec<ui::DayBar>) {
        sync(&self.models.days, days);
        home.set_days(ModelRc::from(self.models.days.clone()));
    }

    pub fn games(&self, home: &ui::Home, games: Vec<ui::TopGame>) {
        sync_by(&self.models.top_games, games, |g| g.place.clone());
        home.set_games(ModelRc::from(self.models.top_games.clone()));
    }

    fn fill_welcome(&mut self, window: &ui::SettingsWindow) {
        let setup = window.global::<ui::Setup>();
        let dpi = self.dpi();
        setup.set_language(lang::name(lang::current()).into());
        let looks = rows::look_tiles(&self.config);
        let overlays = rows::first_overlays(&self.config, &mut self.pictures, dpi);
        let k = self.scale();
        let room = super::actions::WELCOME_WIDTH * k - 48.0 * k;
        self.fill_scene(window, (rows::tile_width(room, 96.0 * k, overlays.len(), dpi), 78.0 * k));
        for (id, tiles) in [("welcome looks", looks), ("welcome overlays", overlays)] {
            let model = self.models.choices.entry(id.into()).or_default().clone();
            sync(&model, tiles);
            if id == "welcome looks" { setup.set_looks(ModelRc::from(model)) } else { setup.set_overlays(ModelRc::from(model)) }
        }
    }

    /// The game behind the overlays in tiles of this size.
    fn fill_scene(&mut self, window: &ui::SettingsWindow, (w, h): (f32, f32)) {
        let dpi = self.dpi();
        let px = |v: f32| (v * dpi).round().max(1.0) as u32;
        let radius = (10.0 * self.config.look.radius.clamp(0.0, 20.0) / 8.0).min(19.0);
        let scene = Job::Scene { w: px(w), h: px(h), radius: px(radius), dot: dpi, sky: shown_sky(&self.config.setup), small: true };
        self.small_scene = self.pictures.get(scene).or_else(|| self.small_scene.take());
        window.global::<ui::Ui>().set_scene(self.small_scene.clone().unwrap_or_default());
    }

    fn nav(&mut self, window: &ui::SettingsWindow) {
        let count = |n: usize| if n == 0 { SharedString::default() } else { n.to_string().into() };
        let searching = !self.query.trim().is_empty();
        let mut all = Vec::new();
        for tab in Tab::ALL {
            let (icon, number) = match tab {
                Tab::Home => ("home", 0),
                Tab::Looks => ("look", 0),
                Tab::Graphics => ("graphics", 0),
                Tab::Flags => ("flag", self.config.setup.flags.len()),
                Tab::Controls => ("mouse", 0),
                Tab::Overlay => ("overlay", 0),
                Tab::Launch => ("launch", 0),
                Tab::Activity => ("activity", 0),
                // As many as its first page lists, parts included.
                Tab::Mine => ("pen", model::changed(&self.config).len()),
                Tab::Fastrap => ("gear", 0),
            };
            all.push(ui::Nav {
                id: format!("tab:{tab:?}").into(),
                label: tr(tab.title()).into(),
                icon: icon.into(),
                count: count(number),
                active: !searching && self.view.tab() == tab,
            });
        }
        let at = all.iter().position(|n| n.active);
        window.set_nav_at(at.map_or(-1, |i| i as i32));
        window.set_nav_split(Tab::ALL.iter().position(|t| *t == Tab::Mine).unwrap_or(all.len()) as i32);
        sync_by(&self.models.nav, all, |n| n.id.clone());

        let (heading, sections) = if searching { ("Search results", &[][..]) } else { model::header(self.view) };
        let (pages, each) = rows::pages(sections, Some(self.view));
        window.set_page_at(pages.iter().position(|p| p.selected).map_or(-1, |i| i as i32));
        window.set_page_cell(each * self.scale());
        sync_by(&self.models.pages, pages, |p| p.id.clone());
        window.set_heading(tr(heading).into());
        let main = model::main_switch(self.view).filter(|_| !searching);
        window.set_main_id(main.map_or("", |i| i.id).into());
        window.set_main_name(main.map(|i| tr(i.title)).unwrap_or_default().into());
        window.set_main_on(main.is_some_and(|i| (i.get)(&self.config) == "true"));
    }

    fn bands(&mut self, cards: &[Card]) {
        let (k, dpi) = (self.scale(), self.dpi());
        if cards.iter().flat_map(|c| &c.entries).flat_map(|e| e.items()).any(|i| matches!(i.kind, Kind::HudTiles))
            && let Some(window) = self.window.upgrade()
        {
            self.fill_scene(&window, rows::hud_tile(self.room, k, dpi));
        }
        let packs = format::packs_on(&self.pack_order());
        let searching = !self.query.trim().is_empty();
        let line = self.line() / k;
        let mut ctx = rows::Context {
            config: &self.config,
            xml: &self.xml,
            fonts: &self.roblox_fonts,
            fonts_dir: self.fonts_dir.as_deref(),
            files: &self.roblox_files,
            all_fonts: self.all_fonts,
            notes: &self.notes,
            pictures: &mut self.pictures,
            dpi,
            full: searching || matches!(self.view, Page::Favorites | Page::Home),
            named: self.view == Page::Home && !searching,
            ordering: self.ordering,
            room: 0.0,
        };
        let sizes: Vec<_> = cards.iter().map(|c| (c.wide(), rows::height(c, line, self.ordering))).collect();
        let mut bands = Vec::new();
        for (left, right) in model::arrange(&sizes, self.columns) {
            // The last cards grow to end on one line, unless that would leave a hole in one.
            let level = model::uneven(&sizes, &left, &right) < 48.0;
            let wide = right.is_empty();
            // Two cards lose the room between them and the edges of one.
            ctx.room = if wide { self.room / k } else { (self.room / k - 44.0) / 2.0 };
            let mut side = |all: Vec<usize>| {
                let mut out = Vec::new();
                for (mut card, rows) in all.iter().filter_map(|i| cards.get(*i)).map(|c| rows::card(&mut ctx, c, &packs, wide)).collect::<Vec<_>>() {
                    // A search has cards of its own, so nothing of the page is taken for a result.
                    let key = format!("{:?} {searching} {}", self.view, card.id);
                    let live = rows
                        .into_iter()
                        .map(|(mut row, choices)| {
                            let model = self.models.choices.entry(format!("{key} {}", row.id)).or_default().clone();
                            sync(&model, choices);
                            row.choices = ModelRc::from(model);
                            row
                        })
                        .collect();
                    let model = self.models.rows.entry(key.clone()).or_default().clone();
                    sync_by(&model, live, |r| (r.kind, r.id.clone(), r.title.clone()));
                    (card.id, card.rows) = (key.into(), ModelRc::from(model));
                    out.push(card);
                }
                out
            };
            let (left, right) = (side(left), side(right));
            let id = left.first().map(|c| c.id.clone()).unwrap_or_default();
            let mut model = |name: &str, cards| {
                let model = self.models.cards.entry(format!("{name} {id}")).or_default().clone();
                sync_by(&model, cards, |c: &ui::Card| c.id.clone());
                ModelRc::from(model)
            };
            let (left, right) = (model("left", left), model("right", right));
            bands.push(ui::Band { id, left, right, level });
        }
        sync_by(&self.models.bands, bands, |b| b.id.clone());
    }

    fn lists(&mut self, cards: &[Card]) {
        // Some of these check every helper on disk or compare every pair of mod packs.
        // A refresh of Home should not pay for editors that are off screen.
        let shown = |id: &str| cards.iter().flat_map(|c| &c.entries).flat_map(Entry::items).any(|i| i.id == id);
        if shown("flags") {
            self.list_flags();
        }
        if shown("apps") {
            self.list_apps();
        }
        if shown("mods") {
            self.list_mods();
        }
    }

    fn list_flags(&self) {
        let Some(window) = self.window.upgrade() else { return };
        let ui = window.global::<ui::Ui>();
        let flags = tables::flag_rows(&self.config, &self.allow, &self.flag_filter, self.flag_saved)
            .into_iter()
            .map(|row| {
                let value = row.value.unwrap_or_default();
                let mut flag = ui::FlagRow {
                    name: row.name.into(), value: value.into(), title: row.title.into(), help: row.help.into(),
                    allowed: row.allowed, named: row.named, saved: row.value.is_some(), at: -1, ..Default::default()
                };
                if !self.flag_saved {
                    let values = flags::values(row.name);
                    let picks = values.picks();
                    flag.at = picks.iter().position(|v| v.eq_ignore_ascii_case(value)).map_or(-1, |i| i as i32);
                    flag.choices = ModelRc::new(VecModel::from(picks.iter().map(|&v| ui::Choice {
                        id: v.into(), label: v.into(), selected: v.eq_ignore_ascii_case(value), ..Default::default()
                    }).collect::<Vec<_>>()));
                    flag.custom = !matches!(values, Values::Choices(_));
                    if let Values::Number { min, max, .. } = values && !picks.is_empty() {
                        flag.hint = format!("{min}–{max}").into();
                    }
                }
                flag
            })
            .collect();
        sync_by(&self.models.flags, flags, |f| f.name.clone());
        ui.set_flag_saved(self.flag_saved);
        ui.set_flag_filter(self.flag_filter.as_str().into());
        ui.set_flags_on(self.config.setup.flags_on);
        ui.set_flag_error_name(self.flag_error_name.as_str().into());
        ui.set_flag_count(self.allow.names().len() as i32);
        ui.set_flag_total(self.config.setup.flags.len() as i32);
        ui.set_ignored(tables::ignored(&self.config, &self.allow) as i32);
        ui.set_flag_problem(tr(&self.flag_problem).into());
    }

    fn list_apps(&self) {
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
    }

    fn list_mods(&self) {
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

    /// The setting the panel explains: the one pointed at last if it is on screen, else the first.
    /// A page with more than settings explains itself first.
    fn described(&self, cards: &[Card]) -> Option<&'static Item> {
        let shown = || cards.iter().flat_map(|c| &c.entries).flat_map(|e| e.items()).copied();
        let first = || shown().find(|i| !matches!(i.kind, Kind::Button(_))).or_else(|| shown().next());
        let searching = !self.query.trim().is_empty();
        let page = if searching { None } else { self.view.about() };
        let main = model::main_switch(self.view).filter(|_| !searching);
        shown().chain(main).find(|i| i.id == self.selected).or_else(|| if page.is_some() { None } else { first() }).or(main.filter(|_| page.is_none()))
    }

    fn about(&mut self, window: &ui::SettingsWindow, cards: &[Card], inner: f32, preview_h: f32) {
        let item = self.described(cards);
        let mut facts = Vec::new();
        let fact = |label: &str, value: String| ui::Fact { label: tr(label).into(), value: value.into() };
        match item {
            Some(item) => {
                window.set_about_title(format::full_title(item).into());
                let help = tr(item.help);
                window.set_about_short(format::first_sentence(&help).into());
                window.set_about_body(help.into());
                window.set_about_id(item.id.into());
                window.set_about_favorite(self.config.favorites.iter().any(|f| f == item.id));
                window.set_about_can_reset(!matches!(item.kind, Kind::Button(_)) && item.changed(&self.config));
                if matches!(item.kind, Kind::Flags) {
                    facts.push(fact("Your flags", self.config.setup.flags.len().to_string()));
                    facts.push(fact("Ignored by Roblox", tables::ignored(&self.config, &self.allow).to_string()));
                } else if !matches!(item.kind, Kind::Button(_)) {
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
            None if self.view == Page::Home => {
                let (text, now) = self.roblox_now();
                window.set_about_title("Roblox".into());
                window.set_about_short(text.as_str().into());
                window.set_about_body(text.into());
                window.set_about_id(SharedString::default());
                facts.extend(now.into_iter().map(|(label, value)| fact(label, value)));
            }
            None => {
                let help = tr(self.view.about().unwrap_or_default());
                window.set_about_title(tr(self.view.title()).into());
                window.set_about_short(format::first_sentence(&help).into());
                window.set_about_body(help.into());
                window.set_about_id(SharedString::default());
            }
        }
        sync(&self.models.facts, facts);
        if !window.get_home() {
            self.preview(window, item, inner, preview_h);
        }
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
        // On its own page the cursor is the point, so it is shown at exactly twice its size.
        let aims = item.map_or(self.view, |i| i.page) == Page::Cursor;
        view.pointer_size = px(if aims { 128.0 } else { 64.0 * unit }) as f32 / dpi;
        if aims {
            view.note = tr("Twice the real size").into();
        }
        let page = item.map_or(self.view, |i| i.page);
        // The title bar and the rest of the page are about games.
        let menus = page == Page::App && item.is_none_or(|i| matches!(i.section, "Look" | "Icons" | "Color over the app") || i.id == "app_theme");
        let covers = page == Page::Loading && setup.loading.on();
        if !launch && !covers && setup.title_bar && !setup.borderless {
            let title = if setup.window_title.is_empty() { "Roblox" } else { &setup.window_title };
            (view.title_bar, view.title) = (true, title.into());
            (view.title_color, view.title_text) = (color(rgb(&setup.title_color)), color(rgb(&setup.title_text)));
        }
        if menus || covers {
            let facts = Box::new(self.preview_game());
            let radius = px((self.config.look.radius.clamp(0.0, 20.0) * 18.0 / 8.0).min(28.0));
            let job = if menus {
                // As tall as the title bar in `panel.slint`.
                let top = if view.title_bar { px(28.0 * self.config.look.scale) } else { 0 };
                Job::App { parts: Box::new(Parts::of(setup)), files: self.roblox_files.clone(), facts, w: px(inner), h: px(height), top, radius }
            } else {
                Job::Loading { look: Box::new(setup.loading.clone()), fonts: self.fonts_dir.clone(), w: px(inner), h: px(height), radius, game: Some(facts) }
            };
            self.full = self.pictures.get(job).or_else(|| self.full.take());
            view.full = self.full.clone().unwrap_or_default();
            (view.has_full, view.note) = (true, SharedString::default());
        } else if launch {
            let game = self.preview_game();
            let mut poster = setup.screen.clone();
            if poster.shape == fastrap_core::screen::Shape::Poster && poster.picture.is_none() {
                poster.picture = game.cover;
            }
            let screen = &poster;
            let (x, y, w, h, scale) = preview::face_spot(screen.dimensions(), &screen.place, (inner, height));
            (view.face_x, view.face_y, view.face_w, view.face_h) = (x, y, w, h);
            let mut face = crate::face::data(screen, Some(&game.name), "Downloading Roblox", scale);
            crate::face::sharpen(&mut face, screen, (w, h), dpi);
            window.set_face(face);
        } else {
            let radius = (self.config.look.radius.clamp(0.0, 20.0) * 18.0 / 8.0).min(28.0);
            let scene = Job::Scene { w: px(inner), h: px(height), radius: px(radius), dot: dpi, sky: shown_sky(setup), small: false };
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
                cursor = Cursor { shape: CursorShape::Arrow, ..Default::default() };
            }
            let pointer = Job::Pointer { cursor, size: px(view.pointer_size) };
            self.pointer = self.pictures.get(pointer).or_else(|| self.pointer.take());
            let mine = self.view.tab() == Tab::Overlay || item.is_some_and(|i| i.page.tab() == Tab::Overlay);
            if self.config.follow_games && self.config.hud_on {
                // Larger than life next to the game around it, or nobody could read it here.
                let room = if mine { (inner * 0.86, height * 0.94) } else { (inner * 0.42, height * 0.5) };
                let most = if mine { 1.0 } else { 0.6 } * unit;
                let hud = self.config.hud.clone();
                // A setting about the warnings has one to show.
                let fps = if item.is_some_and(|i| i.id.starts_with("hud.warn")) && hud.warn { hud.warn_fps * 0.8 } else { cap };
                let job = Job::Hud { hud: Box::new(hud.clone()), fps, w: px(room.0), h: px(room.1), most: most * dpi, slot: 0 };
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
            // An overlay large enough to read needs the room.
            if let Some(chat) = self.chat.as_ref().filter(|_| !view.movable && roblox_has(setup, &self.xml, "ChatVisible") != "false") {
                let size = chat.size();
                (view.chat, view.chat_w, view.chat_h) = (chat.clone(), size.width as f32 / dpi, size.height as f32 / dpi);
            }
            if setup.sky.folder.is_some() && !gray_sky(setup) {
                view.note = tr("Your own sky pictures are not drawn here").into();
            } else if matches!(&setup.font, Font::File(p) if !p.is_file()) {
                view.note = tr("The font file is gone").into();
            }
            if page == Page::Loading {
                view.note = tr("Roblox shows its own").into();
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
            self.nav_to(&model::id_of(item.page));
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
