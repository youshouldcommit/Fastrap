//! The steps of a launch, in order, without any window. What leaves this PC or starts a
//! program goes through `World`, so tests can stand in for it.

use crate::companion;
use fastrap_core::config::{Config, HelperApp, Setup, load_json};
use fastrap_core::deploy::{self, Installed, Latest};
use fastrap_core::link::Link;
use fastrap_core::paths::Paths;
use fastrap_core::session::{self, Session};
use fastrap_core::system::{self, Player, Stage, Started};
use fastrap_core::{Error, Result, activity, exe_options, log, prepare, renderer, storage, web};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How long the version question may take before the installed version is used.
const CHECK_LIMIT: Duration = Duration::from_secs(2);
/// How long Roblox gets to show its window before the launch screen gives up on it.
const WINDOW_LIMIT: Duration = Duration::from_secs(30);

/// Something only the player can decide.
#[derive(Debug, Clone, PartialEq)]
pub enum Question {
    /// Roblox is open and in a game. No means the launch stops.
    AlreadyRunning,
    /// The website's link asks for another update channel. No means stay on `current`.
    Channel { wanted: String, current: String },
}

/// What the launch screen hears from a launch.
pub trait Report: Send + Sync {
    fn status(&self, text: &str);
    /// 0 to 1, or below 0 while there is nothing to measure.
    fn progress(&self, done: f32);
    /// Something is being downloaded, so the screen has to be there.
    fn downloading(&self);
    /// One line about something that could not be done.
    fn note(&self, text: &str);
    fn game(&self, name: String);
    /// Waits for the answer. Returns false once the launch is cancelled.
    fn ask(&self, question: Question) -> bool;
    /// Roblox is open, or has had long enough.
    fn finished(&self);
}

pub trait World: Send + Sync {
    fn latest(&self, paths: &Paths, channel: &str) -> Result<Latest> {
        deploy::latest(paths, channel, CHECK_LIMIT)
    }

    fn install(&self, paths: &Paths, latest: &Latest, cancel: &AtomicBool, progress: &(dyn Fn(u64, u64) + Sync)) -> Result<Installed> {
        deploy::install(paths, latest, cancel, progress)
    }

    fn players(&self) -> Vec<Player> {
        system::players()
    }

    fn close_players(&self) -> bool {
        system::close_players()
    }

    fn start_roblox(&self, version_dir: &Path, link: &Link, priority: &str) -> Result<u32> {
        system::start_roblox(version_dir, link, priority)
    }

    fn wait_for_window(&self, pid: u32) {
        system::wait_for_window(pid, WINDOW_LIMIT);
    }

    fn start_app(&self, app: &HelperApp) -> Result<Started> {
        system::start_app(app)
    }

    fn close_app(&self, app: &Started) {
        system::close_app(app);
    }

    fn start_companion(&self) -> Result<()> {
        let exe = std::env::current_exe()?;
        std::process::Command::new(exe).arg("--companion").spawn()?;
        Ok(())
    }

    fn game_name(&self, place: u64) -> Option<String> {
        let universe = web::universe_of(place).ok()?;
        web::games(&[universe]).ok()?.into_iter().next().map(|game| game.name)
    }

    /// The key below `HKCU` that Windows' own settings for Roblox live under.
    fn registry(&self) -> &str {
        storage::REGISTRY
    }
}

pub struct RealWorld;

impl World for RealWorld {}

pub struct Launch {
    pub paths: Paths,
    pub config: Config,
    pub link: Link,
}

fn normal(channel: &str) -> String {
    let channel = channel.trim().to_ascii_lowercase();
    if channel.is_empty() || channel == "live" { "production".into() } else { channel }
}

/// The `name:value` field of a website link.
fn field<'a>(argument: &'a str, name: &str) -> Option<&'a str> {
    argument.split('+').find_map(|part| {
        let (key, value) = part.split_once(':')?;
        key.eq_ignore_ascii_case(name).then_some(value)
    })
}

/// The channel a link asks for, when it names one Fastrap can use.
fn link_channel(link: &Link) -> Option<String> {
    let wanted = field(link.argument(), "channel")?;
    let fine = !wanted.is_empty() && wanted.len() <= 64 && wanted.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    fine.then(|| normal(wanted))
}

/// Roblox puts `en_us` for a language it does not officially support and keeps the
/// website's own in `gameLocale`. This hands the website's language to Roblox.
fn website_language(link: Link) -> Link {
    let argument = link.argument();
    let Some(language) = field(argument, "gameLocale").filter(|l| !l.is_empty() && l.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_')) else {
        return link;
    };
    let from = "robloxlocale:en_us+";
    // Lowering ASCII keeps every byte where it was.
    let Some(at) = format!("{argument}+").to_ascii_lowercase().find(from) else { return link };
    let mut changed = argument.to_string();
    changed.replace_range(at..at + from.len() - 1, &format!("robloxLocale:{language}"));
    Link::parse(&changed).unwrap_or(link)
}

/// Runs a launch to the end. `Ok(false)` means the player cancelled it.
pub fn launch(launch: &Launch, world: &Arc<dyn World>, report: &Arc<dyn Report>, cancel: &AtomicBool) -> Result<bool> {
    let result = steps(launch, world, report, cancel);
    match result {
        // Whatever failed because of the cancel is not an error to show.
        Err(_) if cancel.load(Relaxed) => Ok(false),
        other => other,
    }
}

fn steps(launch: &Launch, world: &Arc<dyn World>, report: &Arc<dyn Report>, cancel: &AtomicBool) -> Result<bool> {
    let Launch { paths, config, link } = launch;
    fetch_game_name(launch, world, report);

    let mut asked = false;
    let mut may_open = || {
        if asked || !config.ask_before_second || !in_game(paths, &world.players()) {
            return true;
        }
        asked = true;
        report.ask(Question::AlreadyRunning)
    };
    if !may_open() {
        return Ok(false);
    }
    let channel = pick_channel(config, link, report);
    if cancel.load(Relaxed) {
        return Ok(false);
    }

    let mut waited = false;
    let turn = deploy::wait_turn(paths, cancel, &mut || {
        waited = true;
        // Usually that is a new Roblox being fetched ahead of time.
        match deploy::ahead_done(paths) {
            Some(done) => {
                report.downloading();
                report.status("Downloading Roblox");
                report.progress(done);
            }
            None => report.status("Waiting for another Fastrap to finish"),
        }
    })?;
    // The launch that was waited for may have opened Roblox.
    if waited && !may_open() {
        return Ok(false);
    }

    let mut problems = Vec::new();
    let guid = update(launch, &channel, world, report, cancel, &mut problems)?;
    if cancel.load(Relaxed) {
        return Ok(false);
    }

    report.status("Getting your setup ready");
    report.progress(-1.0);
    let version_dir = deploy::version_dir(paths, &guid);
    let last = session::load(paths);
    let players = world.players();
    let signs_in = field(link.argument(), "gameinfo").is_some();
    let can_test = signs_in || players.iter().all(|player| player.stage == Stage::Hidden);
    let mut renderer = if can_test {
        renderer::plan(paths, config, &guid, link.place, &last).unwrap_or_else(|error| {
            log::line(error);
            None
        })
    } else {
        None
    };
    // Sending a link to an open window must not restart Roblox just to change API.
    // Still check that all other launch settings match the process on screen.
    let in_use = last.renderer.as_ref().filter(|_| !can_test && config.renderer_test && renderer::available(config));
    let tuned = renderer.as_ref().or(in_use).map(|test| {
        let mut setup = config.setup.clone();
        test.apply(&mut setup);
        setup
    });
    let candidate = tuned.as_ref().unwrap_or(&config.setup);
    let kept = reusable(&players, &last, &version_dir, || prepare::fingerprint(paths, &guid, candidate).ok()).filter(|_| !signs_in);
    let setup = if kept.is_none() && in_use.is_some() { &config.setup } else { candidate };
    let mut applied = last.setup;
    if kept.is_none() {
        // Roblox writes its settings when it closes, which would undo what comes next.
        if !players.is_empty() && !world.close_players() {
            problems.push("The Roblox that was open did not close, so changes may not show yet".into());
        }
        applied = apply(paths, setup, world, &guid, &version_dir, &mut problems);
    }

    let apps = match kept.filter(|player| player.process.pid == last.pid) {
        Some(_) => last.apps,
        None => start_apps(&setup.apps, world, report, cancel, &mut problems),
    };
    // Nothing will close these for a launch that ends before Roblox is there.
    let close = |apps: &[Started]| apps.iter().for_each(|app| world.close_app(app));

    problems.iter().for_each(log::line);
    if let Some(first) = problems.first() {
        match problems.len() {
            1 => report.note(first),
            n => report.note(&format!("{n} changes could not be made. {first}")),
        }
    }
    if cancel.load(Relaxed) {
        close(&apps);
        return Ok(false);
    }

    report.status("Starting Roblox");
    let link = match link {
        link if link.is_plain() && !setup.start_page.is_empty() => Link::page(&setup.start_page),
        link if setup.force_language => website_language(link.clone()),
        link => link.clone(),
    };
    let new = world.start_roblox(&version_dir, &link, &setup.priority).inspect_err(|_| close(&apps))?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    // A running Roblox takes the link from the new one, which then ends by itself.
    let (pid, started) = kept.map_or((new, now), |player| (player.process.pid, player.born));
    log::line(if kept.is_some() { "The running Roblox was given the link" } else { "Roblox was started" });

    // Roblox is running from here on, so nothing below may fail the launch.
    let forwarded = kept.is_some() && !can_test;
    if applied.is_empty() {
        renderer = None;
    } else if forwarded {
        renderer = in_use.cloned();
    } else if let Some(test) = &mut renderer {
        test.begin(started);
    }
    if let Err(e) = session::save(paths, &Session { pid, started, guid, setup: applied, place: link.place, apps, forwarded, renderer }) {
        log::line(format!("Could not save what the companion needs: {e}"));
    }
    if companion::needed(config)
        && let Err(e) = world.start_companion()
    {
        log::line(format!("Could not start the companion: {e}"));
    }
    drop(turn);

    world.wait_for_window(pid);
    report.finished();
    deploy::clean_up(paths);
    Ok(true)
}

fn in_game(paths: &Paths, players: &[Player]) -> bool {
    // Without a log to tell from, it is better to ask.
    players.iter().any(|p| p.stage == Stage::Open && activity::in_game(paths, p.born).unwrap_or(true))
}

/// The running Roblox, when it was started from this version with exactly this setup. It can
/// open the game itself, which is much faster than starting over.
fn reusable<'a>(players: &'a [Player], last: &Session, version_dir: &Path, setup: impl Fn() -> Option<String>) -> Option<&'a Player> {
    let [player] = players else { return None };
    let real = |path: &Path| std::fs::canonicalize(path).ok();
    let ours = real(&player.path).is_some_and(|path| real(&version_dir.join(deploy::PLAYER)) == Some(path));
    // A hidden copy is younger than the Roblox that left it behind, and loaded the same files.
    let since = player.born.saturating_add(2000) >= last.started;
    (ours && since && !last.setup.is_empty() && setup() == Some(last.setup.clone())).then_some(player)
}

/// Puts the setup in place. Returns its name for next time, or nothing when some of it failed.
fn apply(paths: &Paths, setup: &Setup, world: &Arc<dyn World>, guid: &str, version_dir: &Path, problems: &mut Vec<String>) -> String {
    match prepare::run(paths, guid, setup) {
        Ok(done) => problems.extend(done.problems),
        Err(e) => problems.push(e.0),
    }
    if let Err(e) = storage::apply(paths, world.registry(), setup) {
        problems.push(e.0);
    }
    if let Err(e) = exe_options::apply(paths, world.registry(), &version_dir.join(deploy::PLAYER), setup) {
        problems.push(e.0);
    }
    let state = load_json::<deploy::State>(&paths.state()).unwrap_or_default();
    if problems.is_empty() { state.applied } else { String::new() }
}

/// The game's name is only asked for when the screen shows it, and never waited for.
fn fetch_game_name(launch: &Launch, world: &Arc<dyn World>, report: &Arc<dyn Report>) {
    let screen = &launch.config.setup.screen;
    let Some(place) = launch.link.place.filter(|_| screen.show_title && screen.title.contains("{game}")) else { return };
    let (world, report) = (world.clone(), report.clone());
    std::thread::spawn(move || {
        if let Some(name) = world.game_name(place) {
            report.game(name);
        }
    });
}

fn pick_channel(config: &Config, link: &Link, report: &Arc<dyn Report>) -> String {
    let current = normal(&config.channel);
    let Some(wanted) = link_channel(link).filter(|w| *w != current && config.update_roblox) else { return current };
    let follow = match config.channel_links.as_str() {
        "follow" => true,
        "ask" => report.ask(Question::Channel { wanted: wanted.clone(), current: current.clone() }),
        _ => false,
    };
    if follow { wanted } else { current }
}

/// Makes sure the right version is installed and returns which one to start.
fn update(
    launch: &Launch,
    channel: &str,
    world: &Arc<dyn World>,
    report: &Arc<dyn Report>,
    cancel: &AtomicBool,
    problems: &mut Vec<String>,
) -> Result<String> {
    let Launch { paths, config, .. } = launch;
    let installed = deploy::installed(paths);
    if let Some(installed) = installed.as_ref().filter(|_| !config.update_roblox) {
        return Ok(installed.guid.clone());
    }
    report.status("Checking for a new version");
    let mut answer = world.latest(paths, channel);
    // A channel from a link may have no build at all, or be closed to the public.
    let own = normal(&config.channel);
    if answer.is_err() && channel != own {
        answer = world.latest(paths, &own);
    }
    let latest = match (answer, installed.as_ref()) {
        (Ok(latest), _) => latest,
        (Err(e), Some(installed)) => {
            log::line(format!("{e}. Starting the installed version"));
            return Ok(installed.guid.clone());
        }
        (Err(e), None) => return Err(Error(format!("{e}. Roblox has to be downloaded first, so connect to the internet and try again"))),
    };
    if installed.as_ref().is_some_and(|i| i.guid == latest.guid) {
        return Ok(latest.guid);
    }
    report.status("Downloading Roblox");
    let done = world.install(paths, &latest, cancel, &|done, total| {
        report.downloading();
        report.progress(if total == 0 { -1.0 } else { (done as f64 / total as f64) as f32 });
    });
    match (done, installed) {
        (Ok(done), _) => Ok(done.guid),
        // Roblox accepts the version before for a while, so an update that fails is no
        // reason not to play.
        (Err(e), Some(installed)) if !cancel.load(Relaxed) => {
            log::line(format!("{e}. Starting the installed version"));
            problems.push("Roblox could not be updated, so the version you have is starting".into());
            Ok(installed.guid)
        }
        (Err(e), _) => Err(e),
    }
}

/// Starts the programs that go before Roblox, each after its own delay, stopping early when
/// cancelled. Returns the ones that have to be closed later.
fn start_apps(
    apps: &[HelperApp],
    world: &Arc<dyn World>,
    report: &Arc<dyn Report>,
    cancel: &AtomicBool,
    problems: &mut Vec<String>,
) -> Vec<Started> {
    let mut before: Vec<&HelperApp> = apps.iter().filter(|a| a.on && a.before).collect();
    before.sort_by_key(|a| a.delay);
    let begin = Instant::now();
    let mut started = Vec::new();
    for app in before {
        let wait = Duration::from_secs(app.delay.into());
        if begin.elapsed() < wait {
            report.status(&format!("Waiting to start {}", if app.name.is_empty() { "a program" } else { &app.name }));
        }
        while begin.elapsed() < wait {
            if cancel.load(Relaxed) {
                return started;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        match world.start_app(app) {
            Ok(process) if app.close_with_game => started.push(process),
            Ok(_) => {}
            Err(e) => problems.push(e.0),
        }
    }
    started
}

#[cfg(test)]
pub(crate) mod tests;
