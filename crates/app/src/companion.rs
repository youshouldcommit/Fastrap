//! Runs beside Roblox: window changes, helper programs, history, notifications and Discord.
//!
//! One thread waits for messages or the next second. Adaptive priority asks Windows
//! to schedule the verified player. Nothing reads or writes the game's memory.

mod discord;
mod follow;
mod helpers;
mod presence;
mod tray;
mod web;
mod window;

pub(crate) use window::other_screen;

use fastrap_core::activity::{Event, Server};
use fastrap_core::config::{Config, load_json, save_json};
use fastrap_core::lang::{self, tr};
use fastrap_core::loading::Stage;
use fastrap_core::paths::Paths;
use fastrap_core::recent::{self, Recent, Visit};
use fastrap_core::session::{self, Session};
use fastrap_core::system::{self, Adaptive, Only};
use fastrap_core::speed::{self, Speed};
use fastrap_core::{Result, cleaner, deploy, history, link::Link, log};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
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

use crate::cover::{self, Cover, paint::Facts};
use crate::hud::{self, Live};
use discord::{Discord, Timing};
use follow::Follow;
use helpers::{Helpers, Running};
pub use presence::server_link;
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
/// This long after leaving a game the player is in Roblox's menus and not on the way to
/// another server.
const MENU_WAIT: Duration = Duration::from_secs(10);
/// How often the log is read while a game may be joined, in milliseconds.
const AWAITS: u32 = 200;
const FLASH: Duration = Duration::from_secs(10);
const PLAYED_SHOWN: usize = 8;
/// A companion that replaces another can find a Roblox that has been open for long.
const JUST_STARTED: u64 = 15_000;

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
    config.follow_games && (config.keep_history || config.remember_servers || config.count_time || hud::wanted(config) || config.show_server_location || config.tray_icon || config.discord || cover::wanted(&config.setup))
}

fn cleans(config: &Config) -> bool {
    config.clean_after > 0 && (config.clean_roblox_logs || config.clean_roblox_cache || config.clean_own_logs)
}

/// Whether anything is switched on that needs a process beside Roblox. When not, a launch
/// leaves nothing running.
pub fn needed(config: &Config) -> bool {
    config.setup.priority == "adaptive" || window::wanted(&config.setup) || helpers::wanted(&config.setup.apps) || follows(config) || cleans(config)
}

fn priority(paths: &Paths, config: &Config, session: &Session) -> Option<Adaptive> {
    if config.setup.priority != "adaptive" {
        return None;
    }
    Adaptive::new(paths, session).map_err(log::line).ok()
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
    priority: Option<Adaptive>,
    helpers: Helpers,
    follow: Option<Follow>,
    lookups: Lookups,
    /// Names and pictures already looked up, by place.
    known: HashMap<u64, web::Game>,
    /// The loading screen and the joined game share one lookup.
    pending: HashSet<u64>,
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
    renderer: Option<(u64, fastrap_core::renderer::Trial)>,
    /// The screen while a game loads, and the color over the menus.
    cover: Option<Cover>,
    /// The place that is being joined.
    joining: u64,
    /// The universe whose artwork belongs to this loading screen.
    loading_universe: u64,
    loading: Facts,
    /// When the settings were last saved, so that the overlay can follow them.
    saved: Option<SystemTime>,
    /// When to hand unused memory back to Windows.
    trim: Option<Instant>,
    /// When to look for a new Roblox after leaving a game.
    fetch_at: Option<Instant>,
    /// Stops the Roblox download that is running.
    fetching: Option<Arc<AtomicBool>>,
}

impl Companion {
    #[allow(clippy::too_many_arguments)]
    fn new(paths: Paths, mut config: Config, session: &Session, handover: Handover, window: HWND, source: Box<dyn web::Source>, pipe: &str, timing: Timing) -> Self {
        let trial = session.renderer.as_ref().filter(|_| config.renderer_test && fastrap_core::renderer::available(&config));
        if let Some(trial) = trial {
            trial.apply(&mut config.setup);
        }
        let renderer = session.place.filter(|_| !session.forwarded).zip(trial.cloned());
        let mut games = handover.games;
        games.retain(|g| g.pid != session.pid && system::is_running_since(g.pid, g.started));
        games.push(Game { pid: session.pid, started: session.started });
        let helpers = Helpers::new(&config.setup.apps, &session.apps, handover.helpers);
        let follow = follows(&config).then(|| Follow::new(session.started));
        let discord = (follow.is_some() && config.discord).then(|| Discord::new(config.discord_app(), pipe, timing));
        let live = (follow.is_some() && hud::wanted(&config)).then(|| {
            let cores = if config.setup.cpu_trial {
                system::CorePreference::new(&paths, session).map_err(log::line).ok()
            } else {
                None
            };
            Live::start(&config, &home(&paths), cores, &paths)
        });
        let fonts = deploy::version_dir(&paths, &session.guid).join("content/fonts");
        let cover = (follow.is_some() && cover::wanted(&config.setup)).then(|| Cover::start(&config.setup, Some(fonts)));
        let tray = (follow.is_some() && config.tray_icon).then(|| Tray::new(window, "Fastrap"));
        let mut new = Self {
            keeper: Keeper::new(config.setup.clone(), session.pid),
            priority: priority(&paths, &config, session),
            lookups: Lookups::new(source, cover.is_some()),
            saved: saved(&paths),
            paths,
            config,
            window,
            games,
            helpers,
            follow,
            known: HashMap::new(),
            pending: HashSet::new(),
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
            renderer,
            trim: Some(Instant::now() + SETTLE),
            fetch_at: None,
            fetching: None,
            cover,
            joining: 0,
            loading_universe: 0,
            loading: Facts::default(),
        };
        // Started for a game: the way into it begins before Roblox has a window.
        let fresh = now_ms().saturating_sub(session.started) < JUST_STARTED;
        if let Some(place) = session.place.filter(|_| fresh) {
            new.show_cover();
            new.join(place, 0, Stage::Finding);
        }
        new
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
        if let Some(priority) = &mut self.priority && let Err(error) = priority.tick(now) {
            log::line(error);
            self.priority = None;
        }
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
        self.show_cover();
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
        self.priority.is_some() || self.follow.is_some() || self.helpers.busy() || cleans(&self.config) || !self.keeper.finished(now)
    }

    /// Fetch the next Roblox version while the player is back in the menus.
    fn update(&mut self, now: Instant) {
        let due = self.fetch_at.take_if(|at| now >= *at).is_some();
        // Another Roblox may be in a game this one knows nothing about.
        if due && self.config.update_roblox && self.config.update_ahead && self.games.len() == 1 {
            let (paths, channel, stop) = (self.paths.clone(), self.config.channel.clone(), Arc::new(AtomicBool::new(false)));
            self.fetching = Some(stop.clone());
            std::thread::spawn(move || {
                system::yield_to_game();
                crate::launch::fetch_ahead(&paths, &channel, &stop);
            });
        }
    }

    /// A game is starting or Roblox has ended, so a Roblox download must not go on.
    fn stop_fetching(&mut self) {
        self.fetch_at = None;
        if let Some(stop) = self.fetching.take() {
            stop.store(true, Relaxed);
        }
    }

    /// The followed Roblox has ended. True while another one is still running.
    fn game_over(&mut self) -> bool {
        self.priority = None;
        // Its last lines say when the game was left.
        self.read_log(Instant::now());
        for answer in self.lookups.answers() {
            self.answer(answer);
        }
        self.leave();
        self.renderer = None;
        self.stay_out();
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
        let loading = self.config.setup.loading.show_server && self.cover.as_ref().is_some_and(Cover::showing);
        if self.config.show_server_location || shows_place(&self.config) || loading {
            self.lookups.ask(Ask::Location(server.ip));
        }
        self.show_name();
    }

    fn event(&mut self, event: Event, now: Instant) {
        match event {
            Event::Launching => self.join(0, 0, Stage::Finding),
            Event::Joining(server) => self.join(server.place, server.universe, Stage::Joining),
            Event::Joined(server) => {
                // The log usually reports the universe only after Joining.
                if self.cover.as_ref().is_some_and(Cover::showing) {
                    self.join(server.place, server.universe, Stage::Loading);
                }
                self.stop_fetching();
                // The way between two servers says nothing about either.
                self.speed();
                let teleported = self.left.is_some_and(|left| now.duration_since(left) < TELEPORT);
                if !teleported || self.entered.0 != server.universe || server.universe == 0 {
                    self.entered = (server.universe, server.joined);
                }
                let mut playing = Playing { since: self.entered.1, server, ..Default::default() };
                self.custom = Custom::default();
                let (universe, place) = (playing.server.universe, playing.server.place);
                match self.known.get(&place).filter(|g| universe == 0 || g.universe == universe) {
                    Some(known) => {
                        playing.name.clone_from(&known.name);
                        playing.icon.clone_from(&known.icon);
                    }
                    None => {
                        if self.joining == place {
                            playing.name.clone_from(&self.loading.name);
                        }
                        self.hold = Some(now + NAME_WAIT);
                        self.ask_game(place, universe);
                    }
                }
                if self.config.remember_servers {
                    let visit = Visit { server: playing.server.clone(), name: playing.name.clone(), ..Default::default() };
                    self.remember(|r| r.enter(visit));
                }
                self.playing = Some(playing);
            }
            Event::ServerStarted(at) => {
                if let Some(playing) = &mut self.playing {
                    playing.server.started = Some(at);
                }
            }
            Event::Left(server) => {
                self.stay_out();
                let speed = self.speed();
                self.record(server, speed);
                self.left = Some(now);
                self.fetch_at = Some(now + MENU_WAIT);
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

    fn ask_game(&mut self, place: u64, universe: u64) {
        if self.pending.insert(place) {
            self.lookups.ask(Ask::Game { universe, place, icon: self.discord.is_some() && self.config.discord_show_game });
        }
    }

    /// A game is on its way. `place` is 0 while that is all that is known.
    fn join(&mut self, place: u64, universe: u64, stage: Stage) {
        let Some(cover) = self.cover.as_ref().filter(|_| self.config.setup.loading.on()) else { return };
        if !cover.showing() {
            (self.loading, self.joining, self.loading_universe) = (Facts::default(), 0, 0);
        }
        if place != 0 && (place != self.joining || (universe != 0 && universe != self.loading_universe)) {
            self.joining = place;
            // Never scan old logs or create a history file just to draw the first frame.
            let recent = if self.config.count_time || self.config.remember_servers {
                load_json(&self.paths.recent()).map_err(log::line).unwrap_or_default()
            } else {
                Recent::default()
            };
            let known = self.known.get(&place).filter(|g| universe == 0 || g.universe == universe);
            let universe = known.map_or(universe, |g| g.universe);
            (self.loading_universe, self.loading) = crate::window::game_facts(&self.paths, &self.config, &recent, place, universe);
            if self.loading_universe != 0 && self.config.setup.loading.needs_cover() {
                self.lookups.cover(self.loading_universe);
            }
            if let Some(game) = known {
                self.loading.name.clone_from(&game.name);
            } else {
                self.ask_game(place, self.loading_universe);
            }
        }
        if let Some(cover) = &self.cover {
            cover.show(self.loading.clone(), stage);
        }
    }

    /// More is known about the game that is being joined.
    fn tell(&mut self, tell: impl Fn(&mut Facts)) {
        tell(&mut self.loading);
        if let Some(cover) = &self.cover {
            cover.tell(tell);
        }
    }

    /// The player did not get into the game, or left it again.
    fn stay_out(&mut self) {
        (self.joining, self.loading_universe) = (0, 0);
        if let Some(cover) = &self.cover {
            cover.end();
        }
    }

    fn show_cover(&self) {
        if let Some(cover) = &self.cover {
            cover.follow(self.pid(), self.playing.is_none());
        }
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

    /// What Fastrap itself draws over Roblox changes as soon as it is changed in the settings.
    /// Everything else waits for the next launch.
    fn follow_settings(&mut self) {
        if self.live.is_none() && self.cover.is_none() {
            return;
        }
        let saved = saved(&self.paths);
        if saved == self.saved {
            return;
        }
        self.saved = saved;
        let Ok(new) = Config::load(&self.paths.config()) else { return };
        if !new.renderer_test || !fastrap_core::renderer::available(&new) {
            self.renderer = None;
        }
        lang::set(&new.language);
        // Resolve the profile from the new settings without applying other launch changes.
        self.config.hud_mode = new.overlay_mode();
        (self.config.hud, self.config.hud_on) = (new.hud, new.hud_on);
        (self.config.hud_key, self.config.hud_private) = (new.hud_key, new.hud_private);
        (self.config.measure_speed, self.config.speed_note) = (new.measure_speed, new.speed_note);
        // Opting out releases our CPU preference now. Opting in waits for a verified launch.
        self.config.setup.cpu_trial &= new.setup.cpu_trial && new.follow_games;
        if (&self.config.setup.loading, &self.config.setup.wash) != (&new.setup.loading, &new.setup.wash) {
            (self.config.setup.loading, self.config.setup.wash) = (new.setup.loading, new.setup.wash);
            if let Some(cover) = &self.cover {
                cover.setup(&self.config.setup);
            }
        }
        if let Some(live) = &self.live {
            live.change(&self.config);
        }
        if shows_place(&self.config) && let Some(playing) = self.playing.as_ref().filter(|p| p.location.is_empty()) {
            self.lookups.ask(Ask::Location(playing.server.ip.clone()));
        }
    }

    fn remember(&self, change: impl FnOnce(&mut Recent)) {
        if let Err(e) = recent::change(&self.paths, change) {
            log::line(e);
        }
    }

    fn record(&mut self, mut server: Server, mut speed: Option<Speed>) {
        // A newer Roblox's games are for its own companion to record, when they end.
        let newest = session::load(&self.paths);
        if newest.pid != 0 && !self.games.iter().any(|g| g.pid == newest.pid) && server.joined >= newest.started && system::is_running_since(newest.pid, newest.started) {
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
        let renderer = self.renderer.take_if(|(place, _)| *place == server.place).and_then(|(_, mut test)| {
            test.finish(self.follow.as_ref()?.graphics(), speed.as_mut());
            Some(test)
        });
        let session = history::Session { server, name, location, left: now_ms(), speed, renderer };
        let (visits, counts) = (self.config.remember_servers, self.config.count_time);
        if visits || counts {
            self.remember(|r| {
                if visits {
                    r.describe(&session.server, &session.name, &session.location);
                    r.finish(&session.server, session.left, session.speed.clone(), session.renderer.clone());
                }
                if counts {
                    r.count(&session.server, &session.name, session.left);
                }
            });
        }
        // The same log is read again after a companion is replaced.
        let seen = |s: &history::Session| s.server.job == session.server.job && s.server.joined == session.server.joined;
        if self.config.keep_history && !history::sessions(&self.paths, 20).iter().any(seen)
            && let Err(e) = history::add(&self.paths, &session)
        {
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
                self.pending.remove(&place);
                if place == self.joining && game.universe == self.loading_universe && !game.name.is_empty() {
                    self.tell(|f| f.name.clone_from(&game.name));
                }
                if let Some(playing) = self.playing.as_mut().filter(|p| p.server.place == place) {
                    if playing.server.universe != 0 && playing.server.universe != game.universe {
                        // Roblox supplied the id while an earlier lookup by place was still in flight.
                        let universe = playing.server.universe;
                        self.ask_game(place, universe);
                        return;
                    }
                    if !game.name.is_empty() {
                        playing.name.clone_from(&game.name);
                    }
                    playing.icon.clone_from(&game.icon);
                    let server = playing.server.clone();
                    self.hold = None;
                    self.describe(&server, &game.name, "");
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
                    let city = spot.name.split(',').next().unwrap_or_default().to_string();
                    playing.location.clone_from(&spot.name);
                    playing.at = spot.at;
                    playing.country = spot.country;
                    let server = playing.server.clone();
                    self.describe(&server, "", &spot.name);
                    if asked || self.config.show_server_location {
                        self.notify(&tr("Server location"), &spot.name);
                    }
                    if server.place == self.joining {
                        self.tell(|f| f.server.clone_from(&city));
                    }
                } else if asked {
                    self.notify(&tr("Server location"), &tr("The location could not be found"));
                }
            }
            Answer::Picture { asset, url } => {
                self.pictures.found(&mut self.custom, asset, url);
                self.ask_picture();
            }
            Answer::Universe { place, universe } => {
                if place == self.joining && self.loading_universe == 0 {
                    self.loading_universe = universe;
                    if self.config.setup.loading.needs_cover() {
                        let file = fastrap_core::web::cached_cover(&self.paths, universe);
                        self.tell(|f| f.cover.clone_from(&file));
                        self.lookups.cover(universe);
                    }
                }
            }
            Answer::Cover { universe, file } => {
                if self.loading_universe == universe {
                    self.tell(|f| f.cover = Some(file.clone()));
                }
            }
        }
    }

    /// What was looked up is worth keeping before the game ends too, in case that is a crash.
    fn describe(&self, server: &Server, name: &str, location: &str) {
        if self.config.remember_servers && !(name.is_empty() && location.is_empty()) {
            self.remember(|r| r.describe(server, name, location));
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
        let wants = self.playing.is_none() && self.config.remember_servers;
        let last = wants.then(|| recent::load(&self.paths).ok()?.servers.into_iter().next()).flatten();
        let items = Items {
            rejoin: last.as_ref().map(|v| if v.name.is_empty() { format!("Place {}", v.server.place) } else { v.name.clone() }),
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
            Some(Choice::Rejoin) => {
                if let Some(visit) = last {
                    start_self(&["--game", visit.link().argument()]);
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
        self.stay_out();
        (self.live, self.cover) = (None, None);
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
        (self.live, self.cover) = (None, None);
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
            // A loading screen that comes a second late is not worth much.
            let awaits = self.cover.is_some() && self.config.setup.loading.on() && (self.playing.is_none() || self.cover.as_ref().is_some_and(Cover::showing));
            let wait = if awaits {
                AWAITS
            } else if early && self.keeper.window().is_none() && window::wanted(&self.config.setup) {
                250
            } else {
                1000
            };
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
    let lookups = paths.clone();
    Companion::new(paths, config, &session, handover, host.0, Box::new(web::Online(lookups)), &pipe, Timing::default()).run();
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
