//! What the player does: every verb the window sends, its dialogs, file pickers and the
//! work that runs beside the window.

use super::app::{App, later, post};
use super::model;
use super::releases::Check;
use super::{color, format, platform, rows, tables};
use crate::ui;
use fastrap_core::config::{Config, Look};
use fastrap_core::cursor::Shape as CursorShape;
use fastrap_core::flags;
use fastrap_core::hud::Hud;
use fastrap_core::import::{self, Found};
use fastrap_core::lang::tr;
use fastrap_core::link::Link;
use fastrap_core::paths::Paths;
use fastrap_core::screen::Screen;
use fastrap_core::settings::{self, Action, ITEMS, Item, Kind, Page};
use fastrap_core::share::{self, Shared};
use fastrap_core::system::{self, Folder};
use fastrap_core::{cleaner, deploy, history, mods, recent, web};
use slint::{CloseRequestResponse, ComponentHandle, ModelRc, SharedString, VecModel};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ANSWER_WITHIN: Duration = Duration::from_secs(8);
pub const WELCOME_WIDTH: f32 = 540.0;
const PROGRAMS: &[&str] = &["exe", "bat", "cmd", "lnk"];

/// What the open dialog is waiting to do.
pub enum Pending {
    Import(Found),
    Apply(Box<Shared>),
    RemoveMod(String),
    ClearHistory,
    ForgetServers,
    Reinstall,
    ResetAll,
    CleanNow,
    Uninstall,
    ModSource,
    PasteFlags,
    GameLink,
    Working(Arc<AtomicBool>),
    /// Only shows something.
    Note,
}

/// What a file dialog is for.
#[derive(Clone)]
enum Pick {
    File(&'static Item),
    CursorImage,
    Font,
    Emoji,
    HudFont,
    Sound(&'static Item),
    SkyFolder(&'static Item),
    NewApp,
    AppPath(usize),
    ModZip,
    ModFolder,
    LoadSetup,
    SaveSetup,
    Icons,
}

impl Pick {
    /// The file dialog, blocking. Runs on a thread of its own.
    fn ask(&self) -> Option<PathBuf> {
        let dialog = rfd::FileDialog::new();
        match self {
            Pick::File(item) => match item.kind {
                Kind::File(extensions) => dialog.set_title(tr(item.title)).add_filter(tr("Files that work here"), extensions).pick_file(),
                _ => None,
            },
            Pick::CursorImage => dialog.add_filter(tr("Pictures"), &["png", "jpg", "jpeg"]).pick_file(),
            Pick::Font | Pick::Emoji | Pick::HudFont => dialog.add_filter(tr("Fonts"), &["ttf", "otf"]).pick_file(),
            Pick::Sound(_) => dialog.add_filter(tr("Sounds"), &["ogg", "mp3", "wav"]).pick_file(),
            Pick::SkyFolder(_) => dialog.set_title(tr("The folder with your six sky pictures")).pick_folder(),
            Pick::NewApp | Pick::AppPath(_) => dialog.add_filter(tr("Programs"), PROGRAMS).pick_file(),
            Pick::ModZip => dialog.add_filter(tr("Mod pack"), &["zip"]).pick_file(),
            Pick::ModFolder => dialog.set_title(tr("The mod pack's folder")).pick_folder(),
            Pick::LoadSetup => dialog.add_filter(tr("Fastrap setup"), &["fastrap"]).pick_file(),
            Pick::SaveSetup => dialog.add_filter(tr("Fastrap setup"), &["fastrap"]).set_file_name(format!("{}.fastrap", tr("My setup"))).save_file(),
            Pick::Icons => dialog.set_title(tr("Where to save the icons")).pick_folder(),
        }
    }

    /// Pictures, fonts and sounds are copied, so moving the original breaks nothing.
    fn keeps(&self) -> bool {
        matches!(self, Pick::File(_) | Pick::CursorImage | Pick::Font | Pick::Emoji | Pick::HudFont | Pick::Sound(_))
    }
}

fn question(title: &str, body: &str, confirm: &str) -> ui::Dialog {
    ui::Dialog { kind: 1, title: tr(title).into(), body: tr(body).into(), confirm: tr(confirm).into(), cancel: tr("Cancel").into(), ..Default::default() }
}

/// Starts this same program again with other arguments, without waiting for it.
pub fn start_self(args: &[&str]) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("Could not find Fastrap's own program file: {e}"))?;
    std::process::Command::new(exe).args(args).spawn().map(drop).map_err(|e| format!("Could not start Fastrap again: {e}"))
}

/// The setup from someone else's file on top of ours. Helper programs, mod packs and the
/// avatar room never travel, so ours stay.
pub fn applied(current: &Config, shared: &Shared) -> Config {
    let mut new = current.clone();
    if let Some(mut setup) = shared.setup.clone() {
        setup.apps = current.setup.apps.clone();
        setup.mods = current.setup.mods.clone();
        setup.avatar_place = current.setup.avatar_place.clone();
        new.setup = setup;
        new.before_profile = None;
        new.before_fps = None;
    }
    if let Some(look) = &shared.look {
        new.look = look.clone();
    }
    if let Some(hud) = &shared.hud {
        new.hud = hud.clone();
    }
    new
}

/// One line for every setting that would read differently.
pub fn differences(from: &Config, to: &Config) -> Vec<String> {
    ITEMS
        .iter()
        .filter(|i| !matches!(i.kind, Kind::Button(_)) && (i.get)(from) != (i.get)(to))
        .map(|i| {
            let (was, is) = (format::shown(i, &(i.get)(from)), format::shown(i, &(i.get)(to)));
            let name = format::full_title(i);
            if was == is { format!("{name}: {is}, with other files or values") } else { format!("{name}: from {was} to {is}") }
        })
        .collect()
}

/// Whether the welcome page's switches include `name`.
fn choice_has(switched_on: &str, name: &str) -> bool {
    switched_on.split(',').any(|s| s == name)
}

/// A name not taken yet: "My style", then "My style 2".
fn free_name(base: &str, taken: impl Fn(&str) -> bool) -> String {
    std::iter::once(base.to_string())
        .chain((2..).map(|n| format!("{base} {n}")))
        .find(|name| !taken(name))
        .unwrap_or_else(|| base.into())
}

impl App {
    fn ui(&self) -> Option<ui::SettingsWindow> {
        self.window.upgrade()
    }

    pub fn note(&mut self, id: &str, text: impl Into<String>, bad: bool) {
        self.notes.insert(id.into(), (text.into(), bad));
        self.refresh();
    }

    fn ask(&mut self, pending: Pending, dialog: ui::Dialog, lines: Vec<String>) {
        let Some(window) = self.ui() else { return };
        self.pending = Some(pending);
        let lines: Vec<SharedString> = lines.iter().map(|line| tr(line).into()).collect();
        window.set_dialog_lines(ModelRc::from(Rc::new(VecModel::from(lines))));
        window.set_dialog(dialog);
    }

    fn dialog_error(&mut self, text: &str) {
        let Some(window) = self.ui() else { return };
        let mut dialog = window.get_dialog();
        dialog.error = tr(text).into();
        window.set_dialog(dialog);
    }

    pub fn close_dialog(&mut self) {
        self.pending = None;
        if self.quit_after_dialog {
            let _ = slint::quit_event_loop();
        }
        if let Some(window) = self.ui() {
            window.set_dialog(ui::Dialog::default());
            window.invoke_focus_keys();
        }
    }

    pub fn tell(&mut self, title: &str, body: &str) {
        let dialog = ui::Dialog { cancel: tr("Close").into(), ..question(title, body, "") };
        self.ask(Pending::Note, dialog, Vec::new());
    }

    // ---- Verbs

    pub fn act(&mut self, verb: &str, id: &str, arg: &str) {
        match verb {
            "nav" => self.nav_to(id),
            // To the page before or after this one, through every tab.
            "step" => {
                let pages: Vec<Page> = Page::all().collect();
                let at = pages.iter().position(|p| *p == self.view).unwrap_or(0) + pages.len();
                let to = if id == "back" { at - 1 } else { at + 1 };
                if let Some(page) = pages.get(to % pages.len()) {
                    self.nav_to(&model::id_of(*page));
                }
            }
            "order-open" => {
                self.ordering = !self.ordering;
                self.selected = "hud.order".into();
                self.refresh();
                if self.ordering && let Some(window) = self.ui() {
                    window.global::<ui::Ui>().set_wanted("hud.order".into());
                }
            }
            // The place in the list, and how far down it goes.
            "order-move" => {
                let steps = arg.parse::<f32>().unwrap_or(0.0) as i32;
                let order = self.config.hud.moved(id.parse().unwrap_or(usize::MAX), steps);
                self.set("hud.order", &order, false);
            }
            "search" => {
                self.query = arg.into();
                self.picker.clear();
                self.refresh();
            }
            "escape" => {
                self.query.clear();
                self.refresh();
            }
            "hover" => self.point_at(id),
            "show" => {
                if let Some(item) = self.item(id) {
                    self.nav_to(&model::id_of(item.page));
                    self.selected = id.into();
                    self.refresh();
                    if let Some(window) = self.ui() {
                        window.global::<ui::Ui>().set_wanted(id.into());
                    }
                }
            }
            "set" => self.set(id, arg, false),
            "drag" => self.set(id, arg, true),
            "typed" => match self.item(id).and_then(|i| format::parse_typed(i, arg)) {
                Some(value) => self.set(id, &value, false),
                None => self.refresh(),
            },
            "choose" => self.choose(id, arg),
            "picker" => {
                self.picker = id.into();
                if !id.is_empty() {
                    self.selected = id.into();
                }
                self.refresh();
                if id.is_empty() && let Some(window) = self.ui() {
                    window.invoke_focus_keys();
                }
            }
            "menu" => self.menu(id),
            "menu-search" => {
                self.menu_filter = arg.into();
                self.fill_menu();
            }
            "browse" => self.browse(id),
            "reset" => self.reset(id),
            "favorite" => self.favorite(id),
            "more-fonts" => {
                self.all_fonts = !self.all_fonts;
                self.refresh();
            }
            "forget" => self.forget(id),
            "run" => self.run(id),
            "play" => {
                if let Some(item) = self.item(id) {
                    platform::play(Path::new(&(item.get)(&self.config)));
                }
            }
            "undo" => self.undo(false),
            "redo" => self.undo(true),
            "toast" => self.hide_toast(),
            "view-release" => self.view_release(),
            "dismiss-release" => self.dismiss_release(),
            "start" => self.start(),
            "dialog" => self.answer(id, arg),
            "welcome" => self.welcome(id, arg),
            "rejoin" => self.rejoin(id, arg),
            _ if verb.starts_with("home-") => self.home_verb(verb, id, arg),
            "measure-on" => {
                self.edit("measure_speed", "Measuring", false, |c| (c.follow_games, c.keep_history, c.measure_speed) = (true, true, true));
            }
            _ if verb.starts_with("server-") => self.server_page(verb, id, arg),
            _ if verb.starts_with("flag-") => self.flags(verb, id, arg),
            _ if verb.starts_with("app-") => self.apps(verb, id, arg),
            _ if verb.starts_with("mod-") => self.mod_list(verb, id, arg),
            _ => {}
        }
    }

    pub fn pick_hsv(&mut self, id: &str, h: f32, s: f32, v: f32) {
        self.set(id, &color::from_hsv(h, s, v), true);
    }

    pub fn nav_to(&mut self, id: &str) {
        let Some(page) = model::page_of(id) else { return };
        self.view = page;
        self.ordering = false;
        self.query.clear();
        self.picker.clear();
        self.selected.clear();
        self.flag_problem.clear();
        if let Some(window) = self.ui() {
            window.invoke_clear_search();
        }
        self.open_view();
        self.refresh();
    }

    /// Looks up what a page shows besides settings.
    pub fn open_view(&mut self) {
        match self.view {
            Page::Home => self.open_home(),
            Page::Mods => self.scan_mods(),
            Page::Servers => self.open_servers(),
            Page::Played => self.open_played(),
            Page::Speed => self.open_speeds(),
            _ => {}
        }
    }

    fn set(&mut self, id: &str, value: &str, flowing: bool) {
        let Some(item) = self.item(id) else { return };
        self.selected = id.into();
        self.notes.remove(id);
        if id == "handle_links" {
            return self.set_links(value == "true");
        }
        if !self.edit(id, &format::full_title(item), flowing, |c| (item.set)(c, value)) {
            self.refresh();
        }
    }

    fn choose(&mut self, id: &str, choice: &str) {
        let Some(item) = self.item(id) else { return };
        self.selected = id.into();
        let now = (item.get)(&self.config);
        match item.kind {
            Kind::Sound if choice == "file" => self.pick(Pick::Sound(item)),
            Kind::FontTiles if choice == "file" => self.pick(Pick::Font),
            Kind::Choice(_) if id == "emoji" && choice == "file" => self.pick(Pick::Emoji),
            Kind::Choice(_) if id == "hud.font" && choice == "file" => self.pick(Pick::HudFont),
            Kind::CursorTiles if choice == "Image" && self.config.setup.cursor.image.is_none() => self.pick(Pick::CursorImage),
            // Pressing the picture tile again changes the picture.
            Kind::CursorTiles if choice == "Image" && now == "Image" => self.pick(Pick::CursorImage),
            Kind::SkyTiles if choice == "Your own" => {
                self.edit(id, "Sky", false, |c| c.setup.sky.name = "Your own".into());
            }
            _ => self.set(id, choice, false),
        }
        self.refresh();
    }

    fn menu(&mut self, id: &str) {
        let Some(window) = self.ui() else { return };
        self.menu_filter.clear();
        window.global::<ui::Ui>().set_menu_id(id.into());
        if id.is_empty() {
            window.invoke_focus_keys();
        } else {
            self.selected = id.into();
            self.fill_menu();
            self.refresh();
        }
    }

    fn fill_menu(&mut self) {
        let Some(window) = self.ui() else { return };
        let id = window.global::<ui::Ui>().get_menu_id();
        let list = self.item(&id).map(|item| rows::choices(item, &self.config, &self.installed_fonts, &self.menu_filter)).unwrap_or_default();
        window.global::<ui::Ui>().set_menu_at(list.iter().position(|c| c.selected).unwrap_or(0) as i32);
        window.global::<ui::Ui>().set_menu(ModelRc::from(Rc::new(VecModel::from(list))));
    }

    fn browse(&mut self, id: &str) {
        let Some(item) = self.item(id) else { return };
        self.selected = id.into();
        match item.kind {
            Kind::File(_) => self.pick(Pick::File(item)),
            Kind::SkyFolder => self.pick(Pick::SkyFolder(item)),
            _ => {}
        }
    }

    fn reset(&mut self, id: &str) {
        let Some(item) = self.item(id) else { return };
        self.notes.remove(id);
        if id == "handle_links" {
            return self.set_links(false);
        }
        let title = format::full_title(item);
        if self.edit("reset", &title, false, |c| item.reset(c)) {
            self.toast(format!("{title} is back to default"), "Undo");
        }
    }

    fn favorite(&mut self, id: &str) {
        let id = id.to_string();
        let was = self.config.favorites.contains(&id);
        let changed = self.edit("favorite", "Favorites", false, |c| {
            if was {
                c.favorites.retain(|f| *f != id);
            } else {
                c.favorites.push(id.clone());
            }
        });
        if changed {
            self.toast(if was { "Removed from favorites" } else { "Added to favorites" }.into(), "Undo");
        }
    }

    fn forget(&mut self, id: &str) {
        let Some(item) = self.item(id) else { return };
        let Some(name) = rows::saved_in_use(item, &self.config) else { return };
        let looks = matches!(item.kind, Kind::LookTiles);
        self.edit("forget", &name, false, |c| {
            if looks {
                c.saved_looks.retain(|l| l.name != name);
                c.look = Look::default();
            } else {
                c.saved_screens.retain(|s| s.name != name);
                c.setup.screen = Screen::default();
            }
        });
    }

    // ---- Buttons

    fn run(&mut self, id: &str) {
        if let Some(page) = id.strip_prefix("open:") {
            return self.nav_to(page);
        }
        match id {
            "clear-search" => return self.nav_to(&model::id_of(self.view)),
            "follow-on" => return self.set("follow_games", "true", false),
            "remember-on" => return self.set("remember_servers", "true", false),
            "count-on" => {
                self.edit("count_time", "Play time", false, |c| (c.follow_games, c.count_time) = (true, true));
                return;
            }
            "hud-on" => return self.set("hud_on", "true", false),
            "reset" => return self.action("reset", Action::ResetEverything),
            _ => {}
        }
        if let Some(item) = self.item(id)
            && let Kind::Button(action) = item.kind
        {
            self.selected = id.into();
            self.notes.remove(id);
            self.action(item.id, action);
        }
    }

    fn action(&mut self, id: &'static str, action: Action) {
        match action {
            Action::OpenPage(page) => self.nav_to(&model::id_of(page)),
            Action::ImportFishstrap => self.offer_import(id),
            Action::ExportSetup => self.pick(Pick::SaveSetup),
            Action::ImportSetup => self.pick(Pick::LoadSetup),
            Action::OpenFastrapFolder => self.open_folder(id, self.paths.root.clone()),
            Action::OpenModsFolder => self.open_folder(id, self.paths.mods()),
            Action::OpenRobloxFolder => match deploy::installed(&self.paths) {
                Some(installed) => self.open_folder(id, deploy::version_dir(&self.paths, &installed.guid)),
                None => self.note(id, "Fastrap has not installed Roblox yet. It does the first time you start it.", true),
            },
            Action::OpenLogs => {
                let log = self.paths.log();
                if !log.is_file() {
                    return self.note(id, "Nothing has been written to the log yet.", false);
                }
                if let Err(e) = std::process::Command::new("notepad").arg(&log).spawn() {
                    self.note(id, format!("Could not open the log: {e}. It is at {}.", log.display()), true);
                }
            }
            Action::AddMod => {
                let dialog = ui::Dialog { other: tr("Choose a .zip").into(), ..question("Add a mod pack", "Is your pack a folder or a .zip file?", "Choose a folder") };
                self.ask(Pending::ModSource, dialog, Vec::new());
            }
            Action::CheckRobloxUpdate => self.check_version(id),
            Action::CheckFastrapUpdate => self.check_fastrap(Check::Manual),
            Action::ReinstallRoblox => {
                let body = "Every file of Roblox is downloaded again. Your settings and mod packs stay.";
                self.ask(Pending::Reinstall, question("Reinstall Roblox?", body, "Reinstall Roblox"), Vec::new());
            }
            Action::CompatibilityWindow => match deploy::installed(&self.paths) {
                Some(installed) => {
                    let program = deploy::version_dir(&self.paths, &installed.guid).join(deploy::PLAYER);
                    if let Err(e) = system::show_properties(&program) {
                        self.note(id, e.0, true);
                    }
                }
                None => self.note(id, "Fastrap has not installed Roblox yet. It does the first time you start it.", true),
            },
            Action::CleanNow => {
                let body = "The kinds of files switched on above are deleted, whatever their age.";
                self.ask(Pending::CleanNow, question("Clean up now?", body, "Delete the files"), Vec::new());
            }
            Action::ClearHistory => {
                let body = "The list of games you played is emptied. This cannot be undone.";
                self.ask(Pending::ClearHistory, question("Forget played games?", body, "Forget games"), Vec::new());
            }
            Action::ForgetServers => {
                let body = "The last servers and your play time are emptied, and counting starts again. This cannot be undone.";
                self.ask(Pending::ForgetServers, question("Forget servers and play time?", body, "Forget them"), Vec::new());
            }
            Action::OpenScreenshots => match system::screenshots() {
                Ok(folder) if !self.read_only => system::open(&folder.to_string_lossy()),
                Ok(_) => {}
                Err(e) => self.note(id, e.0, false),
            },
            Action::SaveScreen => {
                let taken = |n: &str| Screen::preset(n).is_some() || self.config.saved_screens.iter().any(|s| s.name == n);
                let name = free_name(&tr("My style"), taken);
                let changed = self.edit(id, "Launch screen style", false, |c| {
                    c.setup.screen.name = name.clone();
                    c.saved_screens.push(c.setup.screen.clone());
                });
                if changed {
                    self.note(id, format!("Saved as \"{name}\". It is with the styles at the top."), false);
                }
            }
            Action::TestScreen | Action::TestLoading => {
                if !self.ready_to_launch() {
                    return;
                }
                let preview = if matches!(action, Action::TestScreen) { "--try-screen" } else { "--try-loading" };
                if let Err(e) = start_self(&[preview]) {
                    self.note(id, e, true);
                }
            }
            Action::SaveLook => {
                let taken = |n: &str| Look::preset(n).is_some() || self.config.saved_looks.iter().any(|l| l.name == n);
                let name = free_name(&tr("My look"), taken);
                let changed = self.edit(id, "Look", false, |c| {
                    c.look.name = name.clone();
                    c.saved_looks.push(c.look.clone());
                });
                if changed {
                    self.note(id, format!("Saved as \"{name}\". It is with the looks at the top."), false);
                }
            }
            Action::ShortcutDesktop => self.shortcut(id, Folder::Desktop, "Fastrap".into(), String::new()),
            Action::ShortcutStartMenu => self.shortcut(id, Folder::StartMenu, "Fastrap".into(), String::new()),
            Action::ShortcutRoblox => self.shortcut(id, Folder::Desktop, "Roblox".into(), "--play".into()),
            Action::ShortcutGame => {
                let body = "Paste the link of a game or a private server from roblox.com.";
                let dialog = ui::Dialog { kind: 4, ..question("Make a shortcut to a game", body, "Make shortcut") };
                self.ask(Pending::GameLink, dialog, Vec::new());
            }
            Action::ExtractIcons => self.pick(Pick::Icons),
            Action::ResetEverything => {
                let body = "Every setting goes back to how it came. Favorites, saved styles and website links stay. You can undo this.";
                self.ask(Pending::ResetAll, question("Put everything back?", body, "Put everything back"), Vec::new());
            }
            Action::Uninstall => self.ask_uninstall(),
            Action::AllowFrames => {
                if self.read_only {
                    return;
                }
                self.note(id, "Windows is asking for an administrator.", false);
                later(crate::hud::ask_to_count, move |app, done| match done {
                    Ok(true) => app.note(id, "Done. Sign out of Windows and back in, and the overlay counts frames.", false),
                    Ok(false) => app.note(id, "Windows was told no, so nothing changed.", false),
                    Err(e) => app.note(id, e.0, true),
                });
            }
            Action::About => {
                let title = format!("Fastrap {}", env!("CARGO_PKG_VERSION"));
                let body = "Written from scratch. Its ideas come from Fishstrap by returnrqt and Bloxstrap by pizzaboxer, both open source under the MIT license.\n\nThe icons are from the Solar set by 480 Design, under CC BY 4.0.\n\nFastrap is not made by Roblox or connected with it.";
                self.ask(Pending::Note, ui::Dialog { kind: 8, cancel: tr("Close").into(), ..question(&title, body, "") }, Vec::new());
            }
        }
    }

    pub fn ask_uninstall(&mut self) {
        let body = "Website links go back to what had them before, and Fastrap's files, including mod packs and its copy of Roblox, are removed.";
        self.ask(Pending::Uninstall, question("Uninstall Fastrap?", body, "Uninstall Fastrap"), Vec::new());
    }

    fn open_folder(&mut self, id: &str, folder: PathBuf) {
        match std::fs::create_dir_all(&folder) {
            Ok(()) if !self.read_only => system::open(&folder.to_string_lossy()),
            Ok(()) => {}
            Err(e) => self.note(id, format!("Could not open {}: {e}", folder.display()), true),
        }
    }

    fn shortcut(&mut self, id: &'static str, folder: Folder, name: String, args: String) {
        if self.read_only {
            return;
        }
        let paths = self.paths.clone();
        self.make_shortcut(id, move || {
            install(&paths)?;
            system::shortcut(&paths, folder, &name, &args, None)
        });
    }

    /// With the game's own name and picture, where Roblox gives them.
    fn game_shortcut(&mut self, name: String, link: Link) {
        if self.read_only {
            return;
        }
        let paths = self.paths.clone();
        self.note("shortcut.game", "Making the shortcut.", false);
        self.make_shortcut("shortcut.game", move || {
            install(&paths)?;
            let universe = link.place.and_then(|place| web::universe_of(place).ok());
            let known = || universe.and_then(|u| web::games(&[u]).ok()?.into_iter().next()).map(|game| game.name);
            let name = if name.is_empty() { known().unwrap_or_else(|| tr("Roblox game")) } else { name };
            // Kept with the player's files: the cache is cleaned, and the shortcut would lose its picture.
            let icon = universe.and_then(|u| {
                let (_, png) = web::icons(&paths, &[u]).into_iter().next()?;
                let ico = paths.files().join(format!("game-{u}.ico"));
                system::png_to_ico(&png, &ico).map_err(fastrap_core::log::line).ok().map(|()| ico)
            });
            system::shortcut(&paths, Folder::Desktop, &name, &format!("--game {}", link.argument()), icon.as_deref())
        });
    }

    fn make_shortcut(&mut self, id: &'static str, work: impl FnOnce() -> fastrap_core::Result<PathBuf> + Send + 'static) {
        later(work, move |app, result| match result {
            Ok(at) => app.note(id, format!("Made {}", at.display()), false),
            Err(e) => app.note(id, e.0, true),
        });
    }

    fn check_version(&mut self, id: &'static str) {
        self.note(id, "Asking Roblox which version is current.", false);
        let (paths, channel) = (self.paths.clone(), self.config.channel.clone());
        later(
            move || (deploy::check_now(&paths, &channel, ANSWER_WITHIN), deploy::installed(&paths)),
            move |app, (latest, installed)| match latest {
                Ok(latest) => {
                    let text = match installed {
                        Some(i) if i.guid == latest.guid => format!("You have the current version, {}.", latest.version),
                        Some(i) => format!("Version {} is out. You have {}; the next start updates it.", latest.version, i.version),
                        None => format!("Version {} is current. The first start installs it.", latest.version),
                    };
                    app.note(id, text, false);
                }
                Err(e) => app.note(id, e.0, true),
            },
        );
    }

    fn reinstall(&mut self) {
        const ID: &str = "version.reinstall";
        if system::roblox_open() {
            self.close_dialog();
            return self.note(ID, "Roblox is running. Close it, then reinstall.", true);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let done = Arc::new((AtomicU64::new(0), AtomicU64::new(0)));
        let dialog = ui::Dialog { kind: 6, ..question("Reinstalling Roblox", "Asking Roblox for the current version.", "") };
        self.ask(Pending::Working(cancel.clone()), dialog, Vec::new());
        let seen = done.clone();
        self.poll_timer.start(slint::TimerMode::Repeated, Duration::from_millis(100), move || {
            let (have, total) = (seen.0.load(Relaxed), seen.1.load(Relaxed));
            if total > 0 {
                super::app::with_app(|app| app.progress(have, total));
            }
        });
        let (paths, channel) = (self.paths.clone(), self.config.channel.clone());
        later(
            move || {
                let latest = deploy::check_now(&paths, &channel, ANSWER_WITHIN)?;
                // A copy hidden next to the clock keeps its files in use.
                system::close_players();
                deploy::reinstall(&paths, &latest, &cancel, &|have, total| {
                    done.0.store(have, Relaxed);
                    done.1.store(total, Relaxed);
                })
            },
            |app, result| {
                app.poll_timer.stop();
                app.close_dialog();
                match result {
                    Ok(installed) => app.note(ID, format!("Installed version {}.", installed.version), false),
                    Err(e) => app.note(ID, e.0, true),
                }
            },
        );
    }

    fn progress(&mut self, have: u64, total: u64) {
        let Some(window) = self.ui() else { return };
        window.set_progress(have as f32 / total as f32);
        let mut dialog = window.get_dialog();
        dialog.body = tr(&format!("Downloading: {} of {}", format::size(have), format::size(total))).into();
        window.set_dialog(dialog);
    }

    fn clean(&mut self) {
        const ID: &str = "clean.now";
        let (paths, config) = (self.paths.clone(), self.config.clone());
        self.note(ID, "Cleaning up.", false);
        later(
            move || cleaner::run(&paths, &config, Duration::ZERO),
            |app, cleaned| {
                let text = match cleaned.files {
                    0 => "There was nothing to delete.".to_string(),
                    n => format!("Deleted {}, {}.", format::count(n, "file", "files"), format::size(cleaned.bytes)),
                };
                app.note(ID, text, false);
            },
        );
    }

    fn rejoin(&mut self, place: &str, job: &str) {
        let Ok(place) = place.parse() else { return };
        self.open_link(&if job.is_empty() { Link::game(place) } else { Link::server(place, job) });
    }

    /// Opens a game, a server or a page of Roblox.
    pub fn open_link(&mut self, link: &Link) {
        if !self.ready_to_launch() {
            return;
        }
        let sign_in = crate::launch::sign_in_page(&self.paths, &self.config, link).is_some();
        match start_self(&["--game", link.argument()]) {
            Ok(()) => {
                self.close_dialog();
                let text = if sign_in { "Press Play on the page that opened. That signs Roblox in." } else { "Starting Roblox" };
                self.toast(text.into(), "");
            }
            Err(e) if self.pending.is_some() => self.dialog_error(&e),
            Err(e) => self.tell("Roblox did not start", &e),
        }
    }

    // ---- Starting Roblox

    fn start(&mut self) {
        if !self.ready_to_launch() {
            return;
        }
        if let Err(e) = start_self(&["--play"]) {
            return self.tell("Roblox did not start", &e);
        }
        let Some(window) = self.ui() else { return };
        match self.config.after_start.as_str() {
            "minimize" => window.window().set_minimized(true),
            "close" => {
                platform::save_geometry(&self.paths, window.window());
                let _ = slint::quit_event_loop();
            }
            _ => self.toast("Starting Roblox".into(), ""),
        }
    }

    /// Only while the window is open: closing it ends what is still being fetched, and the
    /// next look or launch starts that again.
    pub fn look_for_updates(&mut self) {
        if self.config.update_roblox && self.config.update_ahead {
            let (paths, channel) = (self.paths.clone(), self.config.channel.clone());
            std::thread::spawn(move || {
                if !system::players().iter().any(|p| p.stage == system::Stage::Open) {
                    crate::launch::fetch_ahead(&paths, &channel, &AtomicBool::new(false));
                }
            });
        }
        if self.config.notify_fastrap {
            self.check_fastrap(Check::Automatic);
        }
    }

    // ---- Website links

    fn set_links(&mut self, on: bool) {
        if self.read_only {
            return;
        }
        let (paths, previous) = (self.paths.clone(), self.config.previous_handlers.clone());
        later(
            move || {
                let done = if on { take_links(&paths) } else { system::give_back_links(&previous).map(|()| Default::default()) };
                (done, system::owns_links(&paths))
            },
            move |app, (done, owns)| {
                app.config.handle_links = owns;
                match done {
                    Ok(taken) => {
                        app.config.previous_handlers.extend(taken);
                        app.notes.remove("handle_links");
                        app.toast(if owns { "Website Play buttons open Fastrap" } else { "Website links are given back" }.into(), "");
                    }
                    Err(e) => {
                        app.welcome_problem(&e.0);
                        app.notes.insert("handle_links".into(), (e.0, true));
                    }
                }
                if let Some(window) = app.ui() {
                    window.global::<ui::Setup>().set_links(owns);
                }
                app.changed_config();
                // What had the links before is only known here, so it is not left to a timer.
                app.save_now();
                app.refresh();
            },
        );
    }

    fn welcome_problem(&self, text: &str) {
        if let Some(window) = self.ui() {
            window.global::<ui::Setup>().set_problem(tr(text).into());
        }
    }

    fn welcome(&mut self, choice: &str, arg: &str) {
        match choice {
            // The switches as they stand. The link switch is carried out first: the window
            // comes back here once Windows has changed, and stays open if it could not.
            "continue" => {
                let (links, import) = (choice_has(arg, "links"), choice_has(arg, "import"));
                if links != self.config.handle_links {
                    return self.set_links(links);
                }
                match import.then(|| import::find(&self.paths).into_iter().next()).flatten() {
                    Some(found) => self.import(found),
                    None => self.finish_welcome(),
                }
            }
            "overlay" => {
                self.config.hud_on = !arg.is_empty();
                if let Some(hud) = Hud::preset(arg) {
                    self.config.hud = hud;
                }
                self.changed_config();
                self.refresh();
            }
            "fit" => {
                // The setup measures itself once more while it is closing. That must not count,
                // or the main window ends up as small as the setup was.
                let (Some(window), Ok(tall)) = (self.ui().filter(ui::SettingsWindow::get_welcome), arg.parse::<f32>()) else { return };
                let wide = WELCOME_WIDTH * self.scale();
                platform::fit(window.window(), (wide, tall), !std::mem::replace(&mut self.placed, true));
            }
            _ => {}
        }
    }

    fn finish_welcome(&mut self) {
        let Some(window) = self.ui().filter(ui::SettingsWindow::get_welcome) else { return };
        window.set_welcome(false);
        platform::fit(window.window(), platform::MAIN, true);
        self.hide_toast();
        window.invoke_focus_keys();
        // The overlay was chosen, but this Windows account may not count frames yet.
        if self.config.hud_on && self.can_count == Some(false) {
            self.nav_to(&model::id_of(Page::Shows));
            window.global::<ui::Ui>().set_wanted("hud.allow".into());
            self.selected = "hud.allow".into();
        }
        if !self.config.welcomed {
            self.config.welcomed = true;
            self.changed_config();
        }
    }

    // ---- Import

    fn offer_import(&mut self, id: &'static str) {
        let Some(found) = import::find(&self.paths).into_iter().next() else {
            return self.note(id, "Neither Fishstrap nor Bloxstrap is set up on this PC, so there is nothing to bring over.", false);
        };
        let body = format!(
            "Flags, mods, helper programs and window settings come over from {}. They replace yours where both have something, and you can undo it. {0} is left as it is.",
            found.name
        );
        let title = format!("Bring settings over from {}?", found.name);
        self.ask(Pending::Import(found), question(&title, &body, "Bring them over"), Vec::new());
    }

    fn import(&mut self, found: Found) {
        let dialog = ui::Dialog { kind: 1, title: tr(&format!("Bringing settings over from {}", found.name)).into(), ..Default::default() };
        // Nothing else can be changed while this runs, so the result can replace the config.
        self.ask(Pending::Working(Arc::default()), dialog, Vec::new());
        let (paths, mut config) = (self.paths.clone(), self.config.clone());
        later(
            move || import::import(&paths, &found, &mut config).map(|notes| (config, notes)),
            |app, result| {
                app.close_dialog();
                match result {
                    Ok((config, notes)) => {
                        app.finish_welcome();
                        app.scan_mods();
                        // The import worked on a copy that may be older than what Windows holds now.
                        app.edit("import", "Import", false, |c| {
                            let mut new = config;
                            super::history::keep_facts(&mut new, c);
                            *c = new;
                        });
                        let dialog = ui::Dialog { kind: 2, cancel: "".into(), ..question("Brought over", "", "Done") };
                        app.ask(Pending::Note, dialog, notes);
                    }
                    Err(e) => {
                        app.welcome_problem(&e.0);
                        app.tell("Nothing came over", &e.0);
                    }
                }
            },
        );
    }

    // ---- Dialog answers

    fn answer(&mut self, button: &str, text: &str) {
        if button == "cancel" {
            if let Some(Pending::Working(cancel)) = &self.pending {
                cancel.store(true, Relaxed);
                return self.dialog_error("Stopping.");
            }
            return self.close_dialog();
        }
        if button == "other" {
            if matches!(self.pending, Some(Pending::ModSource)) {
                self.close_dialog();
                self.pick(Pick::ModZip);
            }
            return;
        }
        match self.pending.take() {
            Some(Pending::Import(found)) => self.import(found),
            Some(Pending::Apply(shared)) => {
                self.close_dialog();
                let new = applied(&self.config, &shared);
                if self.edit("import", "Loaded file", false, |c| *c = new) {
                    self.toast("The file is applied".into(), "Undo");
                }
            }
            Some(Pending::RemoveMod(name)) => {
                self.close_dialog();
                self.remove_mod(name);
            }
            Some(Pending::ClearHistory) => {
                self.close_dialog();
                let result = history::clear(&self.paths);
                self.open_played();
                match result {
                    Ok(()) => self.note("history.clear", "The list is empty.", false),
                    Err(e) => self.note("history.clear", e.0, true),
                }
            }
            Some(Pending::ForgetServers) => {
                self.close_dialog();
                let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
                let paths = self.paths.clone();
                later(move || recent::clear(&paths, now), |app, result| {
                    app.invalidate_recent();
                    match result {
                        Ok(()) => app.note("recent.clear", "Forgotten. Counting starts again now.", false),
                        Err(e) => app.note("recent.clear", e.0, true),
                    }
                });
            }
            Some(Pending::Reinstall) => self.reinstall(),
            Some(Pending::ResetAll) => {
                self.close_dialog();
                if self.edit("reset-all", "Everything", false, settings::reset_all) {
                    self.toast("Everything is back to default".into(), "Undo");
                }
            }
            Some(Pending::CleanNow) => {
                self.close_dialog();
                self.clean();
            }
            Some(Pending::Uninstall) => self.uninstall(),
            Some(Pending::ModSource) => {
                self.close_dialog();
                self.pick(Pick::ModFolder);
            }
            Some(Pending::PasteFlags) => {
                let mut new = self.config.clone();
                match tables::paste_flags(&mut new, text) {
                    Ok(n) => {
                        self.flag_filter.clear();
                        self.flag_saved = true;
                        self.close_dialog();
                        if self.edit("flags", "Flags", false, |c| *c = new) {
                            self.toast(format!("Added {}", format::count(n, "flag", "flags")), "Undo");
                        }
                    }
                    Err(e) => {
                        self.pending = Some(Pending::PasteFlags);
                        self.dialog_error(&e.0);
                    }
                }
            }
            Some(Pending::GameLink) => {
                let (link, name) = text.split_once('\n').unwrap_or((text, ""));
                let Some(link) = Link::from_pasted(link) else {
                    self.pending = Some(Pending::GameLink);
                    return self.dialog_error("That is not a link to a Roblox game. Copy it from the game's page on roblox.com.");
                };
                self.close_dialog();
                self.game_shortcut(name.trim().to_string(), link);
            }
            Some(Pending::Working(cancel)) => self.pending = Some(Pending::Working(cancel)),
            Some(Pending::Note) | None => self.close_dialog(),
        }
    }

    fn uninstall(&mut self) {
        if self.read_only {
            return self.close_dialog();
        }
        let (paths, previous) = (self.paths.clone(), self.config.previous_handlers.clone());
        // Nothing may be written while the folder is being removed.
        self.read_only = true;
        later(
            move || {
                // With Roblox running the uninstall refuses, and then the companion has to stay.
                if !system::roblox_open() {
                    crate::companion::close(&paths);
                }
                system::uninstall_self(&paths, &previous)
            },
            |app, result| match result {
                Ok(()) => {
                    let _ = slint::quit_event_loop();
                }
                Err(e) => {
                    app.read_only = false;
                    app.tell("Fastrap was not removed", &e.0);
                }
            },
        );
    }

    // ---- Files

    fn pick(&mut self, pick: Pick) {
        if self.picking || self.read_only {
            return;
        }
        self.picking = true;
        let paths = self.paths.clone();
        std::thread::spawn(move || {
            let chosen = pick.ask().map(|path| match pick.keeps() {
                // Programs given as an icon are left where they are.
                true if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) => share::keep(&paths, &path),
                _ => Ok(path),
            });
            post(move |app| {
                app.picking = false;
                match chosen {
                    Some(Ok(path)) => app.picked(pick, path),
                    Some(Err(e)) => app.tell("The file could not be used", &e.0),
                    None => {}
                }
            });
        });
    }

    fn picked(&mut self, pick: Pick, path: PathBuf) {
        let text = path.to_string_lossy().into_owned();
        match pick {
            Pick::File(item) | Pick::SkyFolder(item) | Pick::Sound(item) => self.set(item.id, &text, false),
            Pick::Font => self.set("font", &text, false),
            Pick::Emoji => self.set("emoji", &text, false),
            Pick::HudFont => self.set("hud.font", &text, false),
            Pick::CursorImage => {
                self.edit("cursor.image", "Cursor picture", false, |c| {
                    c.setup.cursor.image = Some(path);
                    c.setup.cursor.shape = CursorShape::Image;
                });
            }
            Pick::NewApp => {
                if self.edit("apps", "Programs", false, |c| c.setup.apps.push(tables::new_app(path))) {
                    self.open_app = Some(self.config.setup.apps.len() - 1);
                    self.refresh();
                }
            }
            Pick::AppPath(i) => {
                self.edit("apps", "Programs", false, |c| {
                    if let Some(app) = c.setup.apps.get_mut(i) {
                        app.path = path;
                    }
                });
            }
            Pick::ModZip | Pick::ModFolder => self.add_mod(path),
            Pick::LoadSetup => self.load_setup(path),
            Pick::SaveSetup => self.save_setup(path),
            Pick::Icons => match system::save_icons(&path) {
                Ok(n) => self.note("shortcut.icons", format!("Saved {} in {}", format::count(n, "icon", "icons"), path.display()), false),
                Err(e) => self.note("shortcut.icons", e.0, true),
            },
        }
    }

    fn save_setup(&mut self, to: PathBuf) {
        let mut hud = self.config.hud.clone();
        // A font of the player's own stays on this PC; the others come with Windows.
        if !fastrap_core::hud::FONTS.iter().any(|(file, _)| *file == hud.font) {
            hud.font.clear();
        }
        let shared = Shared { setup: Some(self.config.setup.clone()), look: Some(self.config.look.clone()), hud: Some(hud) };
        later(
            move || share::export(&shared, &to).map(|()| to),
            |app, result| match result {
                Ok(to) => app.note("export", format!("Saved {}", to.display()), false),
                Err(e) => app.note("export", e.0, true),
            },
        );
    }

    fn load_setup(&mut self, from: PathBuf) {
        let paths = self.paths.clone();
        later(
            move || share::import(&paths, &from),
            |app, result| match result {
                Ok(shared) => app.show_setup(shared),
                Err(e) => app.note("import", e.0, true),
            },
        );
    }

    /// Lists what a loaded file would change, before it changes anything.
    pub fn show_setup(&mut self, shared: Shared) {
        let lines = differences(&self.config, &applied(&self.config, &shared));
        if lines.is_empty() {
            return self.note("import", "That file would change nothing: you already have all of it.", false);
        }
        let body = format!("This file changes {}. Nothing changes until you apply it.", format::count(lines.len(), "setting", "settings"));
        let dialog = ui::Dialog { kind: 2, ..question("Apply this file?", &body, "Apply the changes") };
        self.ask(Pending::Apply(Box::new(shared)), dialog, lines);
    }

    fn add_mod(&mut self, source: PathBuf) {
        let paths = self.paths.clone();
        self.note("mods.add", "Adding the pack.", false);
        later(
            move || {
                let added = mods::add(&paths, &source);
                (added, super::app::scan_mods(&paths))
            },
            |app, (added, (packs, _))| match added {
                Ok(pack) => {
                    app.disk_packs = packs;
                    let mut order = app.pack_order();
                    if let Some(choice) = order.iter_mut().find(|c| c.name == pack.name) {
                        choice.on = true;
                    }
                    app.notes.insert("mods.add".into(), (format!("Added \"{}\".", pack.name), false));
                    app.edit("mods", "Mod packs", false, |c| c.setup.mods = order);
                    app.scan_mods();
                }
                Err(e) => app.note("mods.add", e.0, true),
            },
        );
    }

    fn remove_mod(&mut self, name: String) {
        let paths = self.paths.clone();
        let gone = name.clone();
        later(
            move || mods::remove(&paths, &gone),
            move |app, result| match result {
                Ok(()) => {
                    // The files are deleted, so this is not a step to undo.
                    app.config.setup.mods.retain(|m| m.name != name);
                    app.changed_config();
                    app.toast(format!("Removed \"{name}\""), "");
                    app.scan_mods();
                }
                Err(e) => app.note("mods", e.0, true),
            },
        );
    }

    // ---- Lists

    fn flags(&mut self, verb: &str, name: &str, arg: &str) {
        self.flag_problem.clear();
        self.flag_error_name.clear();
        self.selected = "flags".into();
        match verb {
            "flag-tab" => {
                self.flag_saved = name == "saved";
                self.flag_filter.clear();
                self.refresh();
            }
            "flag-pick" => {
                let mut new = self.config.clone();
                match settings::pick_flag(&mut new, &self.allow, name, arg) {
                    Ok(()) => {
                        let title = flags::description(name).map_or(name, |d| d.title);
                        self.edit("flags", title, false, |c| *c = new);
                    }
                    Err(e) => {
                        self.flag_error_name = name.into();
                        self.flag_problem = e.0;
                        self.refresh();
                    }
                }
            }
            "flag-search" => {
                self.flag_filter = arg.into();
                self.refresh();
            }
            "flag-value" => {
                self.edit(&format!("flag {name}"), name, true, |c| tables::set_flag(c, name, arg));
            }
            // Here the second value is the name, the third its value.
            "flag-add" => {
                let mut new = self.config.clone();
                match tables::add_flag(&mut new, name, arg) {
                    Ok(()) => {
                        self.flag_filter.clear();
                        self.flag_saved = true;
                        self.edit("flags", name.trim(), false, |c| *c = new);
                    }
                    Err(e) => {
                        self.flag_problem = e.0;
                        self.refresh();
                    }
                }
            }
            "flag-remove" => {
                self.edit("flags", name, false, |c| {
                    c.setup.flags.remove(name);
                });
            }
            "flag-prune" => {
                let allow = self.allow.clone();
                if self.edit("flags", "Flags", false, |c| tables::remove_ignored(c, &allow)) {
                    self.toast("Removed the ignored flags".into(), "Undo");
                }
            }
            "flag-paste" => {
                let body = "Paste flags as JSON, such as {\"FFlagName\": \"True\"}. Flags you already have get the new value.";
                let dialog = ui::Dialog { kind: 3, ..question("Paste flags", body, "Add flags") };
                self.ask(Pending::PasteFlags, dialog, Vec::new());
            }
            "flag-copy" => {
                let Some(window) = self.ui() else { return };
                if self.config.setup.flags.is_empty() {
                    return self.toast("There are no flags to copy".into(), "");
                }
                window.invoke_copy_text(tables::flags_json(&self.config).into());
                window.invoke_focus_keys();
                self.toast(format!("Copied {}", format::count(self.config.setup.flags.len(), "flag", "flags")), "");
            }
            _ => {}
        }
    }

    fn apps(&mut self, verb: &str, id: &str, arg: &str) {
        self.selected = "apps".into();
        if verb == "app-add" {
            return self.pick(Pick::NewApp);
        }
        let Ok(i) = id.parse::<usize>() else { return };
        match verb {
            "app-open" => {
                self.open_app = (self.open_app != Some(i)).then_some(i);
                self.refresh();
            }
            "app-browse" => self.pick(Pick::AppPath(i)),
            "app-up" | "app-down" => {
                let steps = if verb == "app-up" { -1 } else { 1 };
                if self.edit("apps", "Programs", false, |c| tables::move_item(&mut c.setup.apps, i, steps)) && self.open_app == Some(i) {
                    self.open_app = Some(i.saturating_add_signed(steps).min(self.config.setup.apps.len().saturating_sub(1)));
                    self.refresh();
                }
            }
            "app-remove" => {
                self.open_app = None;
                if self.edit("apps", "Programs", false, |c| {
                    if i < c.setup.apps.len() {
                        c.setup.apps.remove(i);
                    }
                }) {
                    self.toast("Removed the program".into(), "Undo");
                }
            }
            _ => {
                let typing = matches!(verb, "app-name" | "app-path" | "app-args");
                self.edit(&format!("{verb} {i}"), "Programs", typing, |c| {
                    let Some(app) = c.setup.apps.get_mut(i) else { return };
                    match verb {
                        "app-on" => app.on = !app.on,
                        "app-name" => app.name = arg.into(),
                        "app-path" => app.path = arg.trim().trim_matches('"').into(),
                        "app-args" => app.args = arg.into(),
                        "app-delay" => app.delay = arg.trim().parse().map_or(app.delay, |d: u32| d.min(600)),
                        "app-before" => app.before = !app.before,
                        "app-min" => app.minimized = !app.minimized,
                        "app-close" => app.close_with_game = !app.close_with_game,
                        _ => {}
                    }
                });
            }
        }
    }

    fn mod_list(&mut self, verb: &str, id: &str, arg: &str) {
        self.selected = "mods".into();
        let Ok(i) = id.parse::<usize>() else { return };
        let mut order = self.pack_order();
        let Some(name) = order.get(i).map(|c| c.name.clone()) else { return };
        match verb {
            "mod-on" => order[i].on = !order[i].on,
            "mod-up" => tables::move_item(&mut order, i, -1),
            "mod-down" => tables::move_item(&mut order, i, 1),
            "mod-move" => tables::move_item(&mut order, i, arg.parse::<f32>().unwrap_or(0.0) as isize),
            "mod-remove" => {
                let body = "Its files are deleted from Fastrap's mods folder. This cannot be undone.";
                let title = format!("Remove \"{name}\"?");
                return self.ask(Pending::RemoveMod(name), question(&title, body, "Remove the pack"), Vec::new());
            }
            _ => return,
        }
        // A drag that ends where it began is not a change.
        if order != self.pack_order() {
            self.edit("mods", "Mod packs", false, |c| c.setup.mods = order);
        } else {
            self.refresh();
        }
    }
}

/// Puts a copy of this program in Fastrap's folder, so nothing ever points at a download folder.
fn install(paths: &Paths) -> fastrap_core::Result<()> {
    let here = std::env::current_exe().ok().and_then(|p| p.canonicalize().ok());
    if here.is_none() || here != paths.exe().canonicalize().ok() {
        system::install_self(paths)?;
    }
    Ok(())
}

fn take_links(paths: &Paths) -> fastrap_core::Result<std::collections::BTreeMap<String, String>> {
    install(paths)?;
    system::take_links(paths)
}

/// Saves before the window goes away, and remembers where it was.
pub fn on_close(window: &ui::SettingsWindow) {
    window.window().on_close_requested(|| {
        super::app::with_app(|app| {
            app.save_now();
            if let Some(w) = app.window.upgrade().filter(|w| !w.get_welcome()) {
                platform::save_geometry(&app.paths, w.window());
            }
        });
        CloseRequestResponse::HideWindow
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastrap_core::config::{HelperApp, Setup};

    #[test]
    fn a_loaded_file_keeps_our_programs_and_lists_its_changes() {
        let mut ours = Config::default();
        ours.setup.apps = vec![HelperApp { name: "OBS".into(), ..Default::default() }];
        let mut theirs = Setup { borderless: true, ..Default::default() };
        theirs.window_title = "Theirs".into();
        let new = applied(&ours, &Shared { setup: Some(theirs), ..Default::default() });
        assert_eq!(new.setup.apps, ours.setup.apps);
        let lines = differences(&ours, &new);
        assert_eq!(lines, ["Window title: from Roblox to Theirs", "Borderless window: from Off to On"]);
        assert!(differences(&ours, &ours).is_empty());
    }

    #[test]
    fn saved_styles_get_free_names() {
        assert_eq!(free_name("My style", |_| false), "My style");
        assert_eq!(free_name("My style", |n| n == "My style" || n == "My style 2"), "My style 3");
    }
}
