//! Runs beside Roblox: window changes, helper programs, history, notifications and Discord.
//!
//! One thread waits for messages or the next second, and nothing it does can reach into
//! Roblox: it only looks at the process list, the log and the window.

mod discord;
mod follow;
mod helpers;
mod presence;
mod tray;
mod web;
mod window;

use fastrap_core::activity::{Event, Server};
use fastrap_core::config::{Config, load_json, save_json};
use fastrap_core::lang::{self, tr};
use fastrap_core::paths::Paths;
use fastrap_core::session::{self, Session};
use fastrap_core::system::{self, Only};
use fastrap_core::speed::{self, Speed};
use fastrap_core::{Result, cleaner, history, link::Link, log, update};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Threading::{GetCurrentProcess, SetProcessWorkingSetSize};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW, PostMessageW, QS_ALLINPUT, TranslateMessage,
    WM_CLOSE,
};

use crate::hud::{self, Live};
use discord::{Discord, Timing};
use follow::Follow;
use helpers::{Helpers, Running};
use presence::{Custom, Pictures, Playing};
use tray::{Choice, Host, Items, Menu, Tray};
use web::{Answer, Ask, Lookups};
use window::Keeper;

/// How long a joined game is held back from Discord while its name is looked up.
const NAME_WAIT: Duration = Duration::from_secs(5);
/// Helpers start by then even if no window ever appeared.
const WINDOW_WAIT: Duration = Duration::from_secs(60);
/// A game joined again this soon after leaving it was a teleport.
const TELEPORT: Duration = Duration::from_secs(60);
/// Start-up and web requests touch far more memory than waiting does, so it is given back
/// this long afterwards.
const SETTLE: Duration = Duration::from_secs(10);
/// Roblox has finished starting by then, so looking for a new Fastrap does not slow it down.
const UPDATE_WAIT: Duration = Duration::from_secs(60);
/// This long after leaving a game the player is in Roblox's menus and not on the way to
/// another server.
const MENU_WAIT: Duration = Duration::from_secs(10);
const FLASH: Duration = Duration::from_secs(10);
const PLAYED_SHOWN: usize = 8;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// What Windows told us, collected while messages are handled and acted on afterwards.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Signal {
    /// The tray icon was chosen, at this point of the screen.
    Menu(i32, i32),
    /// The taskbar is new.
    Taskbar,
    /// A newer companion wants to take over, for this Roblox.
    Replaced(u32),
    Close,
    /// This window's title changed.
    Renamed(isize),
}

thread_local! {
    static SIGNALS: RefCell<Vec<Signal>> = const { RefCell::new(Vec::new()) };
}

fn signal(signal: Signal) {
    SIGNALS.with_borrow_mut(|all| all.push(signal));
}

fn signals() -> Vec<Signal> {
    SIGNALS.take()
}

fn pump() {
    // SAFETY: the usual message loop on this thread's own queue.
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

/// Whether the log has to be followed.
fn follows(config: &Config) -> bool {
    config.follow_games && (config.keep_history || config.hud_on || config.show_server_location || config.tray_icon || config.discord)
}

fn cleans(config: &Config) -> bool {
    config.clean_after > 0 && (config.clean_roblox_logs || config.clean_roblox_cache || config.clean_own_logs)
}

/// Whether anything is switched on that needs a process beside Roblox. When not, a launch
/// leaves nothing running.
pub fn needed(config: &Config) -> bool {
    window::wanted(&config.setup) || helpers::wanted(&config.setup.apps) || follows(config) || cleans(config)
}

/// A short stable fingerprint of Fastrap's folder, so companions of different folders
/// never replace each other.
fn home(paths: &Paths) -> String {
    let text = paths.root.to_string_lossy().to_lowercase();
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("{hash:016x}")
}

fn class(paths: &Paths) -> String {
    format!("Fastrap.Companion.{}", home(paths))
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Game {
    pid: u32,
    /// When it was started, in milliseconds since 1970.
    started: u64,
}

/// What one companion leaves for the one that replaces it.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Handover {
    /// Games that may still be running besides the new one.
    games: Vec<Game>,
    helpers: Vec<Running>,
}

fn handover_file(paths: &Paths) -> PathBuf {
    paths.root.join("handover.json")
}

/// Becomes the only companion, telling an older one to make way.
fn take_over(paths: &Paths, pid: u32) -> Option<(Only, Handover)> {
    let name = format!("companion-{}", home(paths));
    let file = handover_file(paths);
    if let Some(only) = Only::acquire(&name) {
        // Left behind by a replacement that never happened.
        let _ = std::fs::remove_file(&file);
        return Some((only, Handover::default()));
    }
    let mut asked = false;
    for _ in 0..150 {
        if !asked && let Some(old) = Host::find(&class(paths)) {
            // SAFETY: a message with a number; nothing is shared.
            asked = unsafe { PostMessageW(old, tray::WM_REPLACE, pid as usize, 0) } != 0;
        }
        std::thread::sleep(Duration::from_millis(100));
        if let Some(only) = Only::acquire(&name) {
            let handover = load_json(&file).unwrap_or_default();
            let _ = std::fs::remove_file(&file);
            return Some((only, handover));
        }
    }
    None
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

struct Companion {
    paths: Paths,
    config: Config,
    window: HWND,
    /// The last one is followed.
    games: Vec<Game>,
    keeper: Keeper,
    helpers: Helpers,
    follow: Option<Follow>,
    lookups: Lookups,
    /// Names and pictures already looked up, by place.
    known: HashMap<u64, web::Game>,
    playing: Option<Playing>,
    custom: Custom,
    pictures: Pictures,
    /// The last game entered and when, and when it was left, so teleports keep its start time.
    entered: (u64, u64),
    left: Option<Instant>,
    /// Until then Discord waits for the game's name.
    hold: Option<Instant>,
    discord: Option<Discord>,
    sent: Option<serde_json::Value>,
    tray: Option<Tray>,
    /// An icon shown only for a notification.
    flash: Option<(Tray, Instant)>,
    /// The last notification.
    noted: Option<Instant>,
    /// The player asked where the server is, so the answer is shown.
    asked: bool,
    started: Instant,
    /// The overlay, and measuring how the game runs.
    live: Option<Live>,
    /// When the settings were last saved, so that the overlay can follow them.
    saved: Option<SystemTime>,
    /// When to hand unused memory back to Windows.
    trim: Option<Instant>,
    /// When to look for a new Fastrap, and for a new Roblox.
    updates: (Option<Instant>, Option<Instant>),
    /// Stops the Roblox download that is running.
    fetching: Option<Arc<AtomicBool>>,
}

impl Companion {
    #[allow(clippy::too_many_arguments)]
    fn new(paths: Paths, config: Config, session: &Session, handover: Handover, window: HWND, source: Box<dyn web::Source>, pipe: &str, timing: Timing) -> Self {
        let mut games = handover.games;
        games.retain(|g| g.pid != session.pid && system::is_running_since(g.pid, g.started));
        games.push(Game { pid: session.pid, started: session.started });
        let helpers = Helpers::new(&config.setup.apps, &session.apps, handover.helpers);
        let follow = follows(&config).then(|| Follow::new(session.started));
        let discord = (follow.is_some() && config.discord).then(|| Discord::new(config.discord_app(), pipe, timing));
        let live = (follow.is_some() && hud::wanted(&config)).then(|| Live::start(&config, &home(&paths)));
        let tray = (follow.is_some() && config.tray_icon).then(|| Tray::new(window, "Fastrap"));
        Self {
            keeper: Keeper::new(config.setup.clone(), session.pid),
            lookups: Lookups::new(source),
            saved: saved(&paths),
            paths,
            config,
            window,
            games,
            helpers,
            follow,
            known: HashMap::new(),
            playing: None,
            custom: Custom::default(),
            pictures: Pictures::default(),
            entered: (0, 0),
            left: None,
            hold: None,
            discord,
            sent: None,
            tray,
            flash: None,
            noted: None,
            asked: false,
            started: Instant::now(),
            live,
            trim: Some(Instant::now() + SETTLE),
            updates: (Some(Instant::now() + UPDATE_WAIT), None),
            fetching: None,
        }
    }

    fn pid(&self) -> u32 {
        self.games.last().map_or(0, |g| g.pid)
    }

    fn alive(&self) -> bool {
        let Some(game) = self.games.last() else { return false };
        // A window that is still its own answers without reading the process list.
        self.keeper.window().is_some_and(|w| window::belongs(w, game.pid)) || system::is_running_since(game.pid, game.started)
    }

    /// One round of work. False when there is nothing left to do.
    fn tick(&mut self, now: Instant) -> bool {
        if !self.alive() && !self.game_over() {
            return false;
        }
        self.keeper.tick(now);
        if self.keeper.window().is_some() || now.duration_since(self.started) >= WINDOW_WAIT {
            self.helpers.begin(now);
        }
        self.helpers.tick(now);
        self.read_log(now);
        for answer in self.lookups.answers() {
            self.answer(answer);
            self.trim = Some(now + SETTLE);
        }
        self.follow_settings();
        self.show_live();
        self.publish(now);
        self.update(now);
        if self.flash.as_ref().is_some_and(|(_, until)| now >= *until) {
            self.flash = None;
        }
        if self.trim.is_some_and(|at| now >= at) {
            self.trim = None;
            // SAFETY: applies to this process only; the pages come back when they are used.
            unsafe { SetProcessWorkingSetSize(GetCurrentProcess(), usize::MAX, usize::MAX) };
        }
        self.follow.is_some() || self.helpers.busy() || cleans(&self.config) || !self.keeper.finished(now)
    }

    /// Looks for new versions while Roblox is open. This process ends with Roblox, and
    /// nothing is left running to finish them.
    fn update(&mut self, now: Instant) {
        let due = |at: &mut Option<Instant>| at.take_if(|at| now >= *at).is_some();
        if due(&mut self.updates.0) && self.config.update_fastrap {
            let paths = self.paths.clone();
            std::thread::spawn(move || match update::run(&paths, false) {
                Ok(Some(version)) => log::line(format!("Fastrap {version} is installed")),
                Ok(None) => {}
                Err(e) => log::line(e),
            });
        }
        // Another Roblox may be in a game this one knows nothing about.
        if due(&mut self.updates.1) && self.config.update_roblox && self.config.update_ahead && self.games.len() == 1 {
            let (paths, channel, stop) = (self.paths.clone(), self.config.channel.clone(), Arc::new(AtomicBool::new(false)));
            self.fetching = Some(stop.clone());
            std::thread::spawn(move || crate::launch::fetch_ahead(&paths, &channel, &stop));
        }
    }

    /// A game is starting or Roblox has ended, so a Roblox download must not go on.
    fn stop_fetching(&mut self) {
        self.updates.1 = None;
        if let Some(stop) = self.fetching.take() {
            stop.store(true, Relaxed);
        }
    }

    /// The followed Roblox has ended. True while another one is still running.
    fn game_over(&mut self) -> bool {
        // Its last lines say when the game was left.
        self.read_log(Instant::now());
        for answer in self.lookups.answers() {
            self.answer(answer);
        }
        self.leave();
        self.stop_fetching();
        self.publish(Instant::now());
        let gone = self.games.pop().map_or(0, |g| g.pid);
        self.games.retain(|g| system::is_running_since(g.pid, g.started));
        // A launch can put a new Roblox in place before its companion has taken over.
        let newer = session::load(&self.paths);
        if newer.pid != gone && !self.games.iter().any(|g| g.pid == newer.pid) && system::is_running_since(newer.pid, newer.started) {
            self.helpers.adopt(&self.config.setup.apps, &newer.apps);
            self.games.push(Game { pid: newer.pid, started: newer.started });
        }
        if self.games.is_empty() {
            self.helpers.close();
            if cleans(&self.config) {
                let age = Duration::from_secs(u64::from(self.config.clean_after) * 24 * 3600);
                let cleaned = cleaner::run(&self.paths, &self.config, age);
                log::line(format!("Cleaned up {} files, {} bytes", cleaned.files, cleaned.bytes));
            }
            return false;
        }
        self.keeper.follow(self.pid());
        self.show_live();
        let born = self.games.last().map_or(0, |g| g.started);
        self.follow = self.follow.is_some().then(|| Follow::new(born));
        true
    }

    fn read_log(&mut self, now: Instant) {
        let Some(follow) = &mut self.follow else { return };
        let before = self.playing.as_ref().map(|p| p.server.job.clone());
        for event in follow.poll(&self.paths) {
            self.event(event, now);
        }
        // Only the server the player is in now is worth announcing, not ones passed through.
        let Some(server) = self.playing.as_ref().map(|p| p.server.clone()) else { return };
        if before.as_ref() == Some(&server.job) {
            return;
        }
        if self.config.show_server_location || shows_place(&self.config) {
            self.lookups.ask(Ask::Location(server.ip));
        }
        self.show_name();
    }

    fn event(&mut self, event: Event, now: Instant) {
        match event {
            Event::Joined(server) => {
                self.stop_fetching();
                // The way between two servers says nothing about either.
                self.speed();
                let teleported = self.left.is_some_and(|left| now.duration_since(left) < TELEPORT);
                if !teleported || self.entered.0 != server.universe || server.universe == 0 {
                    self.entered = (server.universe, server.joined);
                }
                let mut playing = Playing { since: self.entered.1, server, ..Default::default() };
                self.custom = Custom::default();
                match self.known.get(&playing.server.place) {
                    Some(known) => {
                        playing.name.clone_from(&known.name);
                        playing.icon.clone_from(&known.icon);
                    }
                    None => {
                        let (universe, place) = (playing.server.universe, playing.server.place);
                        self.hold = Some(now + NAME_WAIT);
                        self.lookups.ask(Ask::Game { universe, place, icon: self.discord.is_some() && self.config.discord_show_game });
                    }
                }
                self.playing = Some(playing);
            }
            Event::ServerStarted(at) => {
                if let Some(playing) = &mut self.playing {
                    playing.server.started = Some(at);
                }
            }
            Event::Left(server) => {
                let speed = self.speed();
                self.record(server, speed);
                self.left = Some(now);
                self.updates.1 = Some(now + MENU_WAIT);
                self.playing = None;
                self.hold = None;
                self.show_name();
            }
            Event::Message(json) => {
                if self.discord.is_some() && self.playing.is_some() {
                    // What it asks for now waits in `custom`; only one lookup runs at a time.
                    self.custom.apply(&json);
                    self.ask_picture();
                }
            }
        }
    }

    /// Records the game being played, if any, and forgets it.
    fn leave(&mut self) {
        let speed = self.speed();
        if let Some(server) = self.playing.as_ref().map(|p| p.server.clone()) {
            self.record(server, speed);
        }
        self.playing = None;
        self.hold = None;
    }

    fn speed(&self) -> Option<Speed> {
        self.live.as_ref()?.take()
    }

    /// Tells the overlay which game to draw over and what to say about it.
    fn show_live(&self) {
        let Some(live) = &self.live else { return };
        let game = self.playing.as_ref().map(|p| hud::Game {
            ip: p.server.ip.clone(),
            server: p.location.clone(),
            country: p.country.clone(),
            at: p.at,
            joined: p.since,
            server_started: p.server.started,
        });
        live.show(self.pid(), game);
    }

    /// The overlay changes while playing as soon as it is changed in the settings. Everything
    /// else waits for the next launch.
    fn follow_settings(&mut self) {
        let Some(live) = &self.live else { return };
        let saved = saved(&self.paths);
        if saved == self.saved {
            return;
        }
        self.saved = saved;
        let Ok(new) = Config::load(&self.paths.config()) else { return };
        lang::set(&new.language);
        (self.config.hud, self.config.hud_on) = (new.hud, new.hud_on);
        (self.config.hud_key, self.config.hud_private) = (new.hud_key, new.hud_private);
        (self.config.measure_speed, self.config.speed_note) = (new.measure_speed, new.speed_note);
        live.change(&self.config);
        if shows_place(&self.config) && let Some(playing) = self.playing.as_ref().filter(|p| p.location.is_empty()) {
            self.lookups.ask(Ask::Location(playing.server.ip.clone()));
        }
    }

    fn record(&mut self, mut server: Server, speed: Option<Speed>) {
        if !self.config.keep_history {
            return;
        }
        // A newer Roblox's games are for its own companion to record, when they end.
        let newest = session::load(&self.paths);
        if newest.pid != 0 && !self.games.iter().any(|g| g.pid == newest.pid) && server.joined >= newest.started && system::is_running_since(newest.pid, newest.started) {
            return;
        }
        // The same log is read again after a companion is replaced.
        let seen = history::sessions(&self.paths, 20);
        if seen.iter().any(|s| s.server.job == server.job && s.server.joined == server.joined) {
            return;
        }
        let playing = self.playing.as_ref().filter(|p| p.server.job == server.job);
        if let Some(playing) = playing {
            server.started = playing.server.started;
        }
        let name = self.known.get(&server.place).map(|g| g.name.clone()).unwrap_or_default();
        if let Some(universe) = self.known.get(&server.place).map(|g| g.universe).filter(|_| server.universe == 0) {
            server.universe = universe;
        }
        let location = playing.map(|p| p.location.clone()).unwrap_or_default();
        let session = history::Session { server, name, location, left: now_ms(), speed };
        if let Err(e) = history::add(&self.paths, &session) {
            log::line(e);
        }
        if let Some(speed) = session.speed.filter(|s| self.config.speed_note && s.seconds >= speed::ENOUGH) {
            let title = if session.name.is_empty() { "How the game ran" } else { &session.name };
            self.notify(&tr(title), &tr(&summed_up(&speed)));
        }
    }

    fn show_name(&mut self) {
        let Some(tray) = &mut self.tray else { return };
        match self.playing.as_ref().filter(|p| !p.name.is_empty()) {
            Some(playing) => tray.set_tip(&format!("Fastrap: {}", playing.name)),
            None => tray.set_tip("Fastrap"),
        }
    }

    fn notify(&mut self, title: &str, text: &str) {
        self.noted = Some(Instant::now());
        if let Some(tray) = &self.tray {
            tray.notify(title, text);
            return;
        }
        let (tray, until) = self.flash.get_or_insert_with(|| (Tray::new(self.window, "Fastrap"), Instant::now()));
        *until = Instant::now() + FLASH;
        tray.notify(title, text);
    }

    fn answer(&mut self, answer: Answer) {
        match answer {
            Answer::Game { place, game } => {
                if let Some(playing) = self.playing.as_mut().filter(|p| p.server.place == place) {
                    playing.name.clone_from(&game.name);
                    playing.icon.clone_from(&game.icon);
                    self.hold = None;
                }
                // A failed lookup is tried again next time.
                if !game.name.is_empty() {
                    self.known.insert(place, game);
                }
                self.show_name();
            }
            Answer::Location { ip, spot } => {
                let Some(playing) = self.playing.as_mut().filter(|p| p.server.ip == ip) else { return };
                let asked = std::mem::take(&mut self.asked);
                if let Some(spot) = spot {
                    playing.location.clone_from(&spot.name);
                    playing.at = spot.at;
                    playing.country = spot.country;
                    if asked || self.config.show_server_location {
                        self.notify(&tr("Server location"), &spot.name);
                    }
                } else if asked {
                    self.notify(&tr("Server location"), &tr("The location could not be found"));
                }
            }
            Answer::Picture { asset, url } => {
                self.pictures.found(&mut self.custom, asset, url);
                self.ask_picture();
            }
        }
    }

    fn ask_picture(&mut self) {
        if let Some(asset) = self.pictures.next(&mut self.custom) {
            self.lookups.ask(Ask::Picture(asset));
        }
    }

    fn publish(&mut self, now: Instant) {
        let Some(discord) = &self.discord else { return };
        if self.playing.is_some() && self.hold.is_some_and(|until| now < until) {
            return;
        }
        let activity = self.playing.as_ref().map(|p| presence::activity(&self.config, p, &self.custom));
        if activity != self.sent {
            discord.set(activity.clone());
            self.sent = activity;
        }
    }

    fn menu(&mut self, x: i32, y: i32) {
        let played: Vec<history::Played> = history::games(&self.paths).into_iter().take(PLAYED_SHOWN).collect();
        let items = Items {
            location: self.playing.as_ref().filter(|p| !p.location.is_empty()).map(|p| p.location.clone()),
            in_game: self.playing.is_some(),
            public: self.playing.as_ref().is_some_and(|p| presence::server_link(&p.server).is_some()),
            played: played
                .iter()
                .map(|g| if g.name.is_empty() { format!("Place {}", g.place) } else { g.name.clone() })
                .collect(),
        };
        match Menu::new(&items).show(self.window, x, y) {
            Some(Choice::Location) => match self.playing.as_ref().map(|p| (p.location.clone(), p.server.ip.clone())) {
                Some((location, ip)) if location.is_empty() => {
                    self.asked = true;
                    self.lookups.ask(Ask::Location(ip));
                }
                Some((location, _)) => self.notify(&tr("Server location"), &location),
                None => {}
            },
            Some(Choice::Copy) => {
                if let Some(link) = self.playing.as_ref().and_then(|p| presence::server_link(&p.server))
                    && let Err(e) = tray::copy(self.window, &link)
                {
                    log::line(e);
                }
            }
            Some(Choice::Page) => {
                if let Some(playing) = &self.playing {
                    system::open(&format!("https://www.roblox.com/games/{}", playing.server.place));
                }
            }
            Some(Choice::Play(n)) => {
                if let Some(game) = played.get(n) {
                    start_self(&["--game", Link::game(game.place).argument()]);
                }
            }
            Some(Choice::Settings) => start_self(&[]),
            Some(Choice::Stop) => self.stop_following(),
            None => {}
        }
    }

    /// Drops everything that comes from the log. Window changes and helpers stay looked after.
    fn stop_following(&mut self) {
        self.leave();
        self.live = None;
        (self.follow, self.discord, self.tray, self.flash, self.sent) = (None, None, None, None, None);
    }

    /// Makes way for a newer companion. Nothing that belongs to a running game is closed.
    fn replaced(&mut self, by: u32) {
        if by != self.pid() {
            self.leave();
        }
        self.games.retain(|g| g.pid != by);
        let handover = Handover { games: self.games.clone(), helpers: self.helpers.running().to_vec() };
        if let Err(e) = save_json(&handover_file(&self.paths), &handover) {
            log::line(e);
        }
    }

    /// False when the companion should end.
    fn signal(&mut self, signal: Signal) -> bool {
        match signal {
            Signal::Menu(x, y) => self.menu(x, y),
            Signal::Taskbar => {
                for tray in self.tray.iter().chain(self.flash.iter().map(|(t, _)| t)) {
                    tray.add();
                }
            }
            Signal::Renamed(window) => self.keeper.renamed(window),
            Signal::Replaced(by) => {
                self.replaced(by);
                return false;
            }
            Signal::Close => {
                self.leave();
                return false;
            }
        }
        true
    }

    /// Roblox has ended. The last notification stays readable for a moment.
    fn see_off(mut self) {
        self.live = None;
        while let Some(left) = self.noted.and_then(|at| FLASH.checked_sub(at.elapsed())) {
            // SAFETY: waits on the message queue only.
            unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, left.as_millis() as u32 + 1, QS_ALLINPUT) };
            pump();
            // A new companion or the uninstaller does not have to wait for it.
            if signals().iter().any(|s| matches!(s, Signal::Replaced(_) | Signal::Close)) {
                return;
            }
        }
    }

    fn run(mut self) {
        loop {
            pump();
            if !signals().into_iter().all(|s| self.signal(s)) {
                return;
            }
            if !self.tick(Instant::now()) {
                return self.see_off();
            }
            // Quicker while the window is awaited, so it changes as soon as it appears.
            let early = self.started.elapsed() < WINDOW_WAIT;
            let wait = if early && self.keeper.window().is_none() && window::wanted(&self.config.setup) { 250 } else { 1000 };
            // SAFETY: waits on the message queue only, for at most `wait` milliseconds.
            unsafe { MsgWaitForMultipleObjects(0, std::ptr::null(), 0, wait, QS_ALLINPUT) };
        }
    }
}

/// Whether the overlay says where the server is.
fn shows_place(config: &Config) -> bool {
    config.hud_on && config.hud.places()
}

fn saved(paths: &Paths) -> Option<SystemTime> {
    std::fs::metadata(paths.config()).and_then(|m| m.modified()).ok()
}

fn summed_up(speed: &Speed) -> String {
    let mut text = format!("{:.0} FPS on average, {:.0} at the slowest moments", speed.fps, speed.low);
    if let Some(ping) = speed.ping {
        text += &format!(", ping {ping} ms");
    }
    text
}

/// Starts another Fastrap, for the settings or a game.
fn start_self(args: &[&str]) {
    let started = std::env::current_exe().and_then(|exe| Command::new(exe).args(args).spawn());
    if let Err(e) = started {
        log::line(format!("Could not open Fastrap: {e}"));
    }
}

fn serve(paths: Paths) -> Result<()> {
    let config = Config::load(&paths.config())?;
    let session = session::load(&paths);
    if !needed(&config) || !system::is_running_since(session.pid, session.started) {
        return Ok(());
    }
    // SAFETY: only changes how this thread sees screen coordinates.
    unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    let Some((only, handover)) = take_over(&paths, session.pid) else {
        return Err("Another companion is still running and did not make way".into());
    };
    let host = Host::new(&class(&paths))?;
    // Tests and measurements name another pipe, so that nothing reaches the real Discord.
    let pipe = std::env::var("FASTRAP_DISCORD_PIPE").unwrap_or_else(|_| discord::PIPE.into());
    Companion::new(paths, config, &session, handover, host.0, Box::new(web::Online), &pipe, Timing::default()).run();
    drop(host);
    drop(only);
    Ok(())
}

/// Asks this folder's companion to end and waits a little for it, so that it cannot write
/// files again or keep the program in use while Fastrap is removed.
pub fn close(paths: &Paths) {
    let Some(window) = Host::find(&class(paths)) else { return };
    // SAFETY: a message without pointers to a window that may have gone by now.
    unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
    let name = format!("companion-{}", home(paths));
    for _ in 0..50 {
        if Only::acquire(&name).is_some() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

pub fn run(paths: Paths) -> Result<()> {
    // Nobody is waiting for the companion, so a problem goes to the log, not onto the game.
    if let Err(e) = serve(paths) {
        log::line(e);
    }
    Ok(())
}

#[cfg(test)]
mod tests;
