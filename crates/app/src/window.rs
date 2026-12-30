//! The settings window.

mod actions;
mod app;
mod color;
#[cfg(debug_assertions)]
mod debug;
mod format;
mod history;
mod home;
mod model;
mod platform;
mod played;
mod preview;
mod rows;
mod servers;
mod speeds;
mod tables;

use crate::cover::paint::Facts;
use crate::ui;
use app::{App, Options, Shared, later, post, with_app};
use fastrap_core::config::{Config, load_json};
use fastrap_core::flags::Allowlist;
use fastrap_core::paths::Paths;
use fastrap_core::lang::tr;
use fastrap_core::{Context as _, Result, import, recent::Recent, settings, system, update, web};
use slint::{ComponentHandle, Image, Rgba8Pixel, SharedPixelBuffer};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const LOGO: &[u8] = include_bytes!("../../../assets/brand/fastrap-96.png");

enum Purpose {
    Settings(Option<String>),
    Uninstall,
}

pub use app::find_fonts;
pub use home::played_for;

pub fn run(paths: Paths, at: Option<String>) -> Result<()> {
    open(paths, Purpose::Settings(at))
}

/// Started from Windows' list of installed apps.
pub fn uninstall(paths: Paths) -> Result<()> {
    open(paths, Purpose::Uninstall)
}

/// A plain Windows message box, for when there is no window to show something in.
pub fn say(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_OK, MB_SETFOREGROUND, MessageBoxW};
    let wide = |t: &str| t.encode_utf16().chain([0]).collect::<Vec<u16>>();
    // SAFETY: both texts end in a zero and outlive the call.
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(&tr(text)).as_ptr(), wide(&tr(title)).as_ptr(), MB_OK | MB_SETFOREGROUND) };
}

/// What the loading screen and its preview can show before asking Roblox anything.
pub(crate) fn game_facts(paths: &Paths, config: &Config, recent: &Recent, place: u64, universe: u64) -> (u64, Facts) {
    let (id, mut facts) = remembered_game(config, recent, place, universe);
    if config.setup.loading.needs_cover() {
        facts.cover = web::cached_cover(paths, id);
    }
    (id, facts)
}

fn remembered_game(config: &Config, recent: &Recent, place: u64, universe: u64) -> (u64, Facts) {
    let seen = if config.remember_servers {
        recent.servers.iter().find(|v| v.server.place == place && (universe == 0 || v.server.universe == 0 || v.server.universe == universe))
    } else {
        None
    };
    let universe = if universe != 0 { universe } else { seen.map_or(0, |v| v.server.universe) };
    let game = if config.count_time {
        recent.games.iter().find(|g| if universe != 0 && g.universe != 0 { g.universe == universe } else { g.place == place })
    } else {
        None
    };
    let universe = if universe != 0 { universe } else { game.map_or(0, |g| g.universe) };
    let facts = Facts {
        name: game.map(|g| g.name.clone()).filter(|n| !n.is_empty()).or_else(|| seen.map(|v| v.name.clone())).unwrap_or_default(),
        time: game.filter(|g| g.ms >= 60_000).map(|g| played_for(g.ms)).unwrap_or_default(),
        ..Default::default()
    };
    (universe, facts)
}

fn last_game(paths: &Paths, config: &Config) -> Option<Facts> {
    if !config.follow_games || !config.remember_servers {
        return None;
    }
    let last: Recent = load_json(&paths.recent()).map_err(fastrap_core::log::line).ok()?;
    let visit = last.servers.first()?;
    let (_, mut facts) = game_facts(paths, config, &last, visit.server.place, visit.server.universe);
    facts.server = visit.location.split(',').next().unwrap_or_default().into();
    (!facts.name.is_empty() || facts.cover.is_some()).then_some(facts)
}

/// Use the local artwork for this exact place. Only the settings preview may fall
/// back to the last visit. Starting the app itself has no game to advertise.
pub(crate) fn poster_game(paths: &Paths, config: &Config, place: Option<u64>) -> Option<Facts> {
    let screen = &config.setup.screen;
    if !config.follow_games || !(config.remember_servers || config.count_time)
        || screen.shape != fastrap_core::screen::Shape::Poster || screen.picture.is_some()
    {
        return None;
    }
    let recent: Recent = load_json(&paths.recent()).map_err(fastrap_core::log::line).ok()?;
    let place = place.or_else(|| recent.servers.first().filter(|_| config.remember_servers).map(|v| v.server.place))?;
    let (universe, mut facts) = remembered_game(config, &recent, place, 0);
    facts.cover = web::cached_cover(paths, universe);
    (facts.cover.is_some() || !facts.name.is_empty()).then_some(facts)
}

/// Shows the loading screen as it is set up, with the last game.
pub fn try_loading(paths: &Paths) -> Result<()> {
    let config = Config::load(&paths.config())?;
    let facts = last_game(paths, &config);
    crate::cover::try_loading(&config.setup, find_fonts(paths), facts.unwrap_or_else(Facts::example));
    Ok(())
}

fn logo() -> Image {
    let Ok(img) = image::load_from_memory_with_format(LOGO, image::ImageFormat::Png) else { return Image::default() };
    let img = img.to_rgba8();
    Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(img.as_raw(), img.width(), img.height()))
}

fn connect(window: &ui::SettingsWindow) {
    let ui = window.global::<ui::Ui>();
    ui.on_act(|verb, id, arg| with_app(|app| app.act(&verb, &id, &arg)));
    ui.on_hsv(|id, h, s, v| with_app(|app| app.pick_hsv(&id, h, s, v)));
    window.on_resized(|| with_app(App::refresh));
    actions::on_close(window);
}

/// Between two looks for updates while the window stays open.
const LOOK_AGAIN: Duration = Duration::from_secs(30 * 60);

/// Work that can wait until the window is on screen.
fn start_background(app: &mut App) {
    app.open_view();
    app.scan_mods();
    later(crate::hud::may_count, |app, may| {
        app.can_count = Some(may);
        app.refresh();
    });
    later(platform::installed_fonts, |app, fonts| {
        app.installed_fonts = fonts;
        app.refresh();
    });
    if !app.read_only {
        // Late enough not to slow down the window, or a quick change of one setting.
        slint::Timer::single_shot(Duration::from_secs(5), || {
            with_app(|app| {
                update::tidy();
                app.look_for_updates();
                app.update_timer.start(slint::TimerMode::Repeated, LOOK_AGAIN, || with_app(|app| app.look_for_updates()));
            });
        });
        let paths = app.paths.clone();
        later(
            move || Allowlist::refresh(&paths),
            // Without a connection the list from last time, or the built-in one, stays.
            |app, list| {
                if let Ok(list) = list {
                    app.allow = list;
                    app.refresh();
                }
            },
        );
    }
}

fn open(paths: Paths, purpose: Purpose) -> Result<()> {
    #[cfg(debug_assertions)]
    let capture = debug::Capture::from_args(std::env::args().skip(1).collect())?;
    #[cfg(debug_assertions)]
    let capturing = capture.is_some();
    #[cfg(not(debug_assertions))]
    let capturing = false;

    let at = match &purpose {
        Purpose::Settings(at) => at.as_deref().filter(|id| settings::find(id).is_some()),
        Purpose::Uninstall => None,
    };
    let only = match &purpose {
        Purpose::Settings(_) if !capturing => match platform::only_window(&paths, at) {
            Some(only) => Some(only),
            None => return Ok(()),
        },
        _ => None,
    };

    // Settings that cannot be read right now are shown as defaults and never saved over.
    let (config, unreadable) = match Config::load(&paths.config()) {
        Ok(config) => (config, None),
        Err(e) => {
            fastrap_core::log::line(&e);
            (Config::default(), Some(e.0))
        }
    };
    let mut options = Options { config, read_only: unreadable.is_some(), view: None, selected: String::new(), query: String::new() };
    #[cfg(debug_assertions)]
    if let Some(capture) = &capture {
        capture.apply(&mut options)?;
    }
    if let Some(item) = at.and_then(settings::find) {
        options.view = Some(item.page);
        options.selected = item.id.into();
    }
    // The switch shows what Windows really does, whatever the file remembers.
    if !options.read_only {
        options.config.handle_links = system::owns_links(&paths);
    }

    #[cfg(debug_assertions)]
    if capturing {
        debug::headless()?;
    }
    let window = ui::SettingsWindow::new().context("The window could not be opened")?;
    let icon = logo();
    window.set_app_icon(icon);
    let welcome = unreadable.is_none() && !options.config.welcomed && matches!(purpose, Purpose::Settings(None)) && !capturing;
    #[cfg(debug_assertions)]
    let welcome = welcome || capture.as_ref().is_some_and(|c| c.welcome);
    let app: Shared = Rc::new(RefCell::new(App::new(&window, paths.clone(), options)));
    app::set_current(Some(app.clone()));
    connect(&window);
    app.borrow().connect_models();
    if welcome {
        let found = import::find(&paths);
        window.set_welcome(true);
        let setup = window.global::<ui::Setup>();
        setup.set_other_app(found.first().map(|f| f.name.as_str()).unwrap_or_default().into());
        setup.set_links(app.borrow().config.handle_links);
        platform::fit(window.window(), (actions::WELCOME_WIDTH, 600.0), true);
    }
    if let Some(at) = at {
        window.global::<ui::Ui>().set_wanted(at.into());
    }

    let place = platform::load_geometry(&paths);
    if !capturing && !welcome {
        if platform::on_screen(&place) {
            window.window().set_position(slint::PhysicalPosition::new(place.x, place.y));
            window.window().set_size(slint::PhysicalSize::new(place.width, place.height));
            window.window().set_maximized(place.maximized);
        } else {
            platform::fit(window.window(), platform::MAIN, true);
        }
    }
    app.borrow_mut().refresh();
    window.show().context("The window could not be shown")?;

    // The title bar's colors and the real size are only known once the window exists.
    let first = slint::Timer::default();
    let uninstalling = matches!(purpose, Purpose::Uninstall);
    first.start(slint::TimerMode::SingleShot, Duration::from_millis(1), move || {
        with_app(|app| {
            app.redraw_all();
            start_background(app);
            if let Some(problem) = &unreadable {
                app.quit_after_dialog = uninstalling;
                app.tell("Your settings could not be read", &format!("{problem}. Nothing is changed or saved until Fastrap can read them."));
            } else if uninstalling {
                app.quit_after_dialog = true;
                app.ask_uninstall();
            } else if !capturing && !welcome && let Some(window) = app.window.upgrade() {
                platform::save_geometry(&app.paths, window.window());
            }
        });
    });
    if !capturing && !uninstalling {
        platform::listen(&paths, |at| {
            post(move |app| app.woken(at));
        });
    }
    #[cfg(debug_assertions)]
    let _capture = capture.map(|c| c.start(&window));

    slint::run_event_loop().context("The window stopped unexpectedly")?;
    app.borrow_mut().save_now();
    app::set_current(None);
    if app.borrow().restart {
        // The new one would only wake this window while its name is still held.
        drop(only);
        actions::start_self(&[]).map_err(fastrap_core::Error)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastrap_core::{activity::Server, config::save_json, loading::Loading, paths::write_atomic, recent::Visit};

    #[test]
    fn the_loading_preview_only_uses_enabled_activity() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mut config = Config::default();
        config.setup.loading = Loading::preset("Fold").unwrap();
        let mut recent = Recent::default();
        let server = Server { place: 22, universe: 5, joined: 10, ..Default::default() };
        recent.count(&server, "Doors", 150_000);
        recent.enter(Visit { server: Server { place: 44, ..server }, location: "Paris, FR".into(), ..Default::default() });
        save_json(&paths.recent(), &recent).unwrap();
        let file = paths.cache().join("covers/5.png");
        write_atomic(&file, b"x").unwrap();
        assert!(poster_game(&paths, &config, Some(44)).is_none());
        config.setup.screen = fastrap_core::screen::Screen::preset("Poster").unwrap();
        assert_eq!(poster_game(&paths, &config, Some(44)).unwrap().cover.as_ref(), Some(&file));
        assert!(poster_game(&paths, &config, Some(25)).is_none());
        config.setup.screen.picture = Some("my-picture.png".into());
        assert!(poster_game(&paths, &config, Some(44)).is_none());
        config.setup.screen.picture = None;
        let facts = last_game(&paths, &config).unwrap();
        assert_eq!((facts.name.as_str(), facts.server.as_str(), facts.cover.as_ref()), ("Doors", "Paris", Some(&file)));
        assert!(!facts.time.is_empty() && !facts.sample);
        config.count_time = false;
        let facts = last_game(&paths, &config).unwrap();
        assert!(facts.time.is_empty() && facts.name.is_empty() && facts.cover.is_some());
        config.remember_servers = false;
        assert!(last_game(&paths, &config).is_none());
        config.remember_servers = true;
        config.follow_games = false;
        assert!(last_game(&paths, &config).is_none());
        assert!(poster_game(&paths, &config, Some(44)).is_none());
    }
}
