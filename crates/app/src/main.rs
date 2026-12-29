#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod companion;
mod face;
mod hud;
mod launch;
mod pictures;
mod speech;
mod window;

use fastrap_core::{Result, config::Config, lang, link::Link, log, paths::Paths, update};
use std::process::ExitCode;

mod ui {
    #![allow(clippy::all, dead_code)]
    slint::include_modules!();
}

/// One program, started in different ways. Every launch and the companion are processes of
/// their own, so closing the settings never touches a running game.
enum Mode {
    /// The settings, optionally at one setting.
    Settings(Option<String>),
    /// A link from the website or a shortcut, or plain "Start Roblox".
    Launch(Link),
    /// A game picked in Fastrap or by one of its shortcuts.
    Game(Link),
    /// Shows the launch screen for a few seconds without starting anything.
    TryScreen,
    /// Runs beside Roblox. Started by a launch.
    Companion,
    /// Fetches a new Roblox while nobody waits for it.
    UpdateAhead,
    /// Fetches a new Fastrap after a game.
    UpdateFastrap,
    /// Lets this account count frames. Runs as administrator.
    AllowFrames(Option<String>),
    Uninstall,
}

fn mode(args: &[String]) -> Mode {
    match args.first().map(String::as_str) {
        None => Mode::Settings(None),
        Some("--settings") => Mode::Settings(args.get(1).cloned()),
        Some("--play") => Mode::Launch(Link::home()),
        Some("--game") => args.get(1).and_then(|link| Link::parse(link)).map_or(Mode::Settings(None), Mode::Game),
        Some("--try-screen") => Mode::TryScreen,
        Some("--companion") => Mode::Companion,
        Some("--update-ahead") => Mode::UpdateAhead,
        Some("--update-fastrap") => Mode::UpdateFastrap,
        Some("--allow-frames") => Mode::AllowFrames(args.get(1).cloned()),
        Some("--uninstall") => Mode::Uninstall,
        // The text itself may hold a login ticket, so a bad one is dropped without a trace.
        Some(link) => Link::parse(link).map_or(Mode::Settings(None), Mode::Launch),
    }
}

fn run(paths: Paths, mode: Mode) -> Result<()> {
    match mode {
        Mode::Settings(at) => window::run(paths, at),
        Mode::Launch(link) => launch::run(paths, link),
        Mode::Game(link) => launch::game(paths, link),
        Mode::TryScreen => launch::try_screen(paths),
        Mode::Companion => companion::run(paths),
        Mode::UpdateAhead => launch::update_ahead(paths),
        Mode::UpdateFastrap => {
            // Nobody is waiting for it, so a problem goes to the log only.
            match update::run(&paths, false) {
                Ok(Some(version)) => log::line(format!("Fastrap {version} is installed")),
                Ok(None) => {}
                Err(e) => log::line(e),
            }
            Ok(())
        }
        Mode::AllowFrames(account) => hud::allow(account.as_deref()),
        Mode::Uninstall => window::uninstall(paths),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let paths = Paths::system();
    log::init(paths.log());
    lang::set(&Config::load(&paths.config()).unwrap_or_default().language);
    match run(paths, mode(&args)) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            log::line(&e);
            window::say("Fastrap", &e.0);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments_pick_the_mode() {
        let pick = |args: &[&str]| mode(&args.iter().map(|a| a.to_string()).collect::<Vec<_>>());
        assert!(matches!(pick(&[]), Mode::Settings(None)));
        assert!(matches!(pick(&["--settings", "sky"]), Mode::Settings(Some(id)) if id == "sky"));
        assert!(matches!(pick(&["--play"]), Mode::Launch(_)));
        assert!(matches!(pick(&["roblox://experiences/start?placeId=5"]), Mode::Launch(l) if l.place == Some(5)));
        assert!(matches!(pick(&["--game", "roblox://experiences/start?placeId=5"]), Mode::Game(l) if l.place == Some(5)));
        assert!(matches!(pick(&["--game", "C:\\x.exe"]), Mode::Settings(None)));
        assert!(matches!(pick(&["C:\\x.exe"]), Mode::Settings(None)));
        assert!(matches!(pick(&["--companion"]), Mode::Companion));
        assert!(matches!(pick(&["--update-fastrap"]), Mode::UpdateFastrap));
    }
}
