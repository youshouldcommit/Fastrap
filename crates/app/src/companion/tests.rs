//! The companion as a whole, beside a stand-in for Roblox. No real Roblox, Discord or
//! web service is touched.

use super::*;
use fastrap_core::config::HelperApp;
use fastrap_core::system::Started;
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::windows::fs::FileTimesExt;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Child;

const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// A process of our own that only waits, standing in for Roblox. Ended when dropped.
struct FakeGame(Child);

impl FakeGame {
    fn new() -> Self {
        let ping = Command::new("ping").args(["-n", "60", "127.0.0.1"]).creation_flags(CREATE_NO_WINDOW).stdout(std::process::Stdio::null()).spawn();
        FakeGame(ping.unwrap())
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    fn end(&mut self) {
        self.0.kill().unwrap();
        self.0.wait().unwrap();
    }
}

impl Drop for FakeGame {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Canned;

impl web::Source for Canned {
    fn universe(&self, _: u64) -> u64 {
        5
    }

    fn game(&self, universe: u64, _: u64, icon: bool) -> web::Game {
        web::Game { universe, name: "Doors".into(), icon: icon.then(|| "https://tr.rbxcdn.com/d".into()) }
    }

    fn location(&self, _: &str) -> Result<fastrap_core::web::Spot> {
        Ok(fastrap_core::web::Spot { name: "Paris, FR".into(), country: "FR".into(), at: Some((48.9, 2.4)) })
    }

    fn picture(&self, _: u64) -> Option<String> {
        None
    }

    fn cover(&self, _: u64) -> Option<PathBuf> {
        None
    }
}

fn stamp() -> String {
    log::stamp(now_ms()).replace(' ', "T") + "Z"
}

fn append(path: &Path, lines: &[&str]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut file = OpenOptions::new().create(true).append(true).open(path).unwrap();
    for line in lines {
        writeln!(file, "{},1.0,1,6 {line}", stamp()).unwrap();
    }
}

fn join_lines(path: &Path, job: &str) {
    append(path, &[
        &format!("[FLog::Output] ! Joining game '{job}' place 77 at 10.0.0.1"),
        "[FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:77, universeid:5, ",
        "[FLog::Network] UDMUX Address = 128.116.48.33, Port = 1 | RCC Server Address = 10.0.0.1, Port = 1",
        "[FLog::Network] serverId: 128.116.48.33|1",
    ]);
}

/// A helper with no window at all.
fn quiet_helper(dir: &Path) -> HelperApp {
    let script = dir.join("wait.vbs");
    fs::write(&script, "WScript.Sleep 60000").unwrap();
    let system = std::env::var_os("SystemRoot").unwrap();
    HelperApp {
        name: "helper".into(),
        path: Path::new(&system).join("System32\\wscript.exe"),
        args: format!("//B \"{}\"", script.display()),
        ..Default::default()
    }
}

fn wait_until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(15), "took too long");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn quick() -> Timing {
    Timing { between: Duration::from_millis(20), retry: Duration::from_millis(20) }
}

fn session_for(game: &FakeGame) -> Session {
    Session { pid: game.pid(), started: now_ms(), ..Default::default() }
}

#[test]
#[ignore = "times the companion on generated log bursts and overlay readings"]
fn runtime_cost() {
    use crate::{hud::paint, pictures::Fonts};
    use fastrap_core::hud::Hud;

    fn time(label: &str, count: usize, mut run: impl FnMut(usize) -> bool) {
        run(0);
        let mut elapsed = Vec::with_capacity(count);
        let mut changes = 0;
        for n in 1..=count {
            let start = Instant::now();
            changes += usize::from(run(n));
            elapsed.push(start.elapsed().as_secs_f64() * 1e6);
        }
        elapsed.sort_by(f64::total_cmp);
        let at = |p: usize| elapsed[(count * p / 100) - 1];
        println!("{label} n={count} changes={changes} total_ms={:.2} p50_us={:.1} p95_us={:.1} p99_us={:.1} max_us={:.1}",
            elapsed.iter().sum::<f64>() / 1000.0, at(50), at(95), at(99), at(100));
    }

    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let file = paths.roblox_logs().join("Player.log");
    let noise = "[FLog::Output] A line of routine game output while frames are being drawn.";
    append(&file, &vec![noise; 8000]);
    join_lines(&file, "aa-1");
    time("log 8000 lines", 100, |_| {
        assert!(matches!(Follow::new(0).poll(&paths).last(), Some(Event::Joined(_))));
        true
    });

    for (name, jitter) in [("Card", true), ("Card", false), ("Just FPS", true), ("Everything", false)] {
        let hud = Hud::preset(name).unwrap();
        let mut reading = paint::Reading::example(120.0);
        let mut fonts = Fonts::for_overlay();
        let mut last = None;
        time(&format!("{name} jitter={jitter}"), 600, |n| {
            reading.fps = Some(120.0 + (n % 7) as f32 * if jitter { 0.04 } else { 1.0 });
            reading.played = Some((n / 2) as u64);
            let content = paint::content(&hud, &reading);
            if last.as_ref() == Some(&content) {
                return false;
            }
            let pic = paint::draw_inside(&hud, &content, (1920.0, 1080.0), 1.0, &mut fonts).unwrap();
            std::hint::black_box(pic);
            last = Some(content);
            true
        });
    }
}

#[test]
fn loading_starts_with_the_cached_game_even_without_play_time() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let game = FakeGame::new();
    let host = Host::new(&format!("Fastrap.CoverTest.{}", std::process::id())).unwrap();
    let mut config = Config { tray_icon: false, hud_on: false, measure_speed: false, count_time: false, ..Default::default() };
    config.setup.loading = fastrap_core::loading::Loading::preset("Game picture").unwrap();
    let server = Server { place: 77, universe: 5, job: "aa-1".into(), ..Default::default() };
    recent::change(&paths, |r| {
        r.enter(Visit { server: server.clone(), name: "Last game".into(), ..Default::default() });
        r.count(&Server { joined: 1, ..server.clone() }, "Old name", 90_000);
    }).unwrap();
    let first = paths.cache().join("covers/5.png");
    let second = paths.cache().join("covers/9.png");
    fastrap_core::paths::write_atomic(&first, b"x").unwrap();
    fastrap_core::paths::write_atomic(&second, b"y").unwrap();
    let session = Session { place: Some(77), ..session_for(&game) };
    let mut companion = Companion::new(paths, config, &session, Handover::default(), host.0, Box::new(Canned), "unused", quick());
    // No answer has been processed: the server alone gives us its universe and artwork.
    assert_eq!(companion.loading, Facts { name: "Last game".into(), cover: Some(first.clone()), ..Default::default() });
    companion.join(88, 0, Stage::Joining);
    assert_eq!(companion.loading, Facts::default());
    companion.event(Event::Joined(Server { place: 88, universe: 9, ..Default::default() }), Instant::now());
    assert_eq!(companion.loading.cover.as_ref(), Some(&second), "the log supplied the universe");
    companion.answer(Answer::Cover { universe: 5, file: first });
    companion.answer(Answer::Universe { place: 88, universe: 5 });
    companion.answer(Answer::Game { place: 77, game: web::Game { universe: 5, name: "Late".into(), ..Default::default() } });
    assert_eq!(companion.loading, Facts { cover: Some(second), ..Default::default() }, "late answers from the previous game are ignored");
}

#[test]
fn needed_only_when_something_is_on() {
    let off = Config { follow_games: false, ..Default::default() };
    assert!(needed(&Config::default()));
    assert!(!needed(&off));
    let mut adaptive = off.clone();
    adaptive.setup.priority = "adaptive".into();
    assert!(needed(&adaptive));
    adaptive.setup.priority = "above".into();
    assert!(!needed(&adaptive), "fixed priority is set at launch");
    let following = Config { keep_history: false, remember_servers: false, count_time: false, tray_icon: false, hud_on: false, ..Default::default() };
    assert!(needed(&Config { remember_servers: true, ..following.clone() }));
    assert!(needed(&Config { hud_on: true, ..following.clone() }));
    assert!(!needed(&following));
    let mut trial = following.clone();
    trial.setup.cpu_trial = true;
    assert!(needed(&trial), "a core test needs neither overlay nor saved reports");
    trial.follow_games = false;
    assert!(!needed(&trial), "a core test must respect the tracking switch");
    assert!(needed(&Config { discord: true, ..following.clone() }));
    assert!(needed(&Config { show_server_location: true, ..following }));
    assert!(needed(&Config { clean_after: 7, ..off.clone() }));
    assert!(!needed(&Config { clean_after: 7, clean_roblox_logs: false, clean_own_logs: false, ..off.clone() }));
    let mut window = off.clone();
    window.setup.window_size = "800x600".into();
    assert!(needed(&window));
    let mut apps = off.clone();
    apps.setup.apps = vec![HelperApp { path: "a.exe".into(), before: true, close_with_game: false, ..Default::default() }];
    assert!(!needed(&apps), "the launch starts it and nothing closes it");
    apps.setup.apps[0].close_with_game = true;
    assert!(needed(&apps));
}

#[test]
fn a_whole_game_from_join_to_cleaning_up() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let fake = discord::tests::serve(discord::tests::unused_name(), 100);
    let mut game = FakeGame::new();

    let mut config = Config { show_server_location: false, discord: true, discord_app_id: "9".into(), discord_join_button: true, tray_icon: false, clean_after: 1, ..Default::default() };
    config.setup.apps = vec![quiet_helper(dir.path())];
    config.save(&paths.config()).unwrap();
    let old_log = paths.roblox_logs().join("old_Player_0_last.log");
    append(&old_log, &["[FLog::Output] nothing"]);
    let file = fs::File::options().write(true).open(&old_log).unwrap();
    let then = SystemTime::now() - Duration::from_secs(3 * 24 * 3600);
    file.set_times(fs::FileTimes::new().set_modified(then).set_created(then)).unwrap();
    drop(file);

    let host = Host::new(&format!("Fastrap.GameTest.{}", std::process::id())).unwrap();
    session::save(&paths, &session_for(&game)).unwrap();
    let mut companion = Companion::new(paths.clone(), config, &session_for(&game), Handover::default(), host.0, Box::new(Canned), &fake.name, quick());
    let log = paths.roblox_logs().join("new_Player_1_last.log");
    join_lines(&log, "ab-1");
    companion.helpers.begin(Instant::now());
    assert!(companion.tick(Instant::now()));
    let helper = companion.helpers.running()[0].process.clone();
    assert!(system::program_of(&helper).is_some());

    wait_until(|| {
        companion.tick(Instant::now());
        companion.sent.is_some()
    });
    assert_eq!(fake.next().0, 0);
    let shown = fake.next().1["args"]["activity"].clone();
    assert_eq!((shown["details"].as_str(), shown["assets"]["large_image"].as_str()), (Some("Doors"), Some("https://tr.rbxcdn.com/d")));
    assert_eq!(shown["buttons"][0]["label"], "Join server");

    let message = json!({"command": "SetRichPresence", "data": {"details": "Room 50"}});
    let visit = recent::load(&paths).unwrap().servers.remove(0);
    assert_eq!((visit.name.as_str(), visit.server.job.as_str(), visit.left), ("Doors", "ab-1", 0), "remembered while playing");
    append(&log, &[&format!("[FLog::CreatorOutput] [BloxstrapRPC] {message}")]);
    companion.tick(Instant::now());
    assert_eq!(fake.next().1["args"]["activity"]["details"], "Room 50");

    game.end();
    assert!(!companion.tick(Instant::now()), "nothing left to do");
    let played = history::sessions(&paths, 10);
    assert_eq!(played.len(), 1);
    assert_eq!((played[0].name.as_str(), played[0].server.place, played[0].server.job.as_str()), ("Doors", 77, "ab-1"));
    let recent = recent::load(&paths).unwrap();
    assert!(recent.servers[0].left > 0 && recent.total > 0 && recent.games[0].name == "Doors");
    assert_eq!(fake.next().1["args"]["activity"], Value::Null);
    wait_until(|| system::program_of(&helper).is_none() || !system::is_running(helper.pid));
    assert!(!old_log.exists() && log.exists(), "only the old log was cleaned");
}

#[test]
fn a_newer_companion_takes_over_without_closing_helpers() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let first = FakeGame::new();
    let mut second = FakeGame::new();
    let mut config = Config { tray_icon: false, ..Default::default() };
    config.setup.apps = vec![quiet_helper(dir.path())];

    let (ready, is_ready) = std::sync::mpsc::channel::<Started>();
    let older = {
        let (paths, config, session) = (paths.clone(), config.clone(), session_for(&first));
        std::thread::spawn(move || {
            let (only, handover) = take_over(&paths, session.pid).unwrap();
            let host = Host::new(&class(&paths)).unwrap();
            let mut companion = Companion::new(paths.clone(), config, &session, handover, host.0, Box::new(Canned), "unused", quick());
            join_lines(&paths.roblox_logs().join("a_Player_1_last.log"), "aa-1");
            companion.helpers.begin(Instant::now());
            companion.tick(Instant::now());
            ready.send(companion.helpers.running()[0].process.clone()).unwrap();
            companion.run();
            drop(host);
            drop(only);
        })
    };
    let helper = is_ready.recv_timeout(Duration::from_secs(15)).unwrap();

    let (only, handover) = take_over(&paths, second.pid()).unwrap();
    older.join().unwrap();
    assert_eq!(handover.games.iter().map(|g| g.pid).collect::<Vec<_>>(), [first.pid()]);
    assert_eq!(handover.helpers.len(), 1);
    assert!(system::is_running(helper.pid));
    assert!(!handover_file(&paths).exists());
    assert_eq!(history::sessions(&paths, 10).len(), 1, "the old game was noted");

    let host = Host::new(&class(&paths)).unwrap();
    let mut companion = Companion::new(paths.clone(), config, &session_for(&second), handover, host.0, Box::new(Canned), "unused", quick());
    companion.helpers.begin(Instant::now());
    companion.tick(Instant::now());
    assert_eq!(companion.helpers.running().len(), 1, "not started twice");

    // The newer game ends while the first still runs: the helper stays.
    second.end();
    assert!(companion.tick(Instant::now()));
    assert_eq!(companion.pid(), first.pid());
    assert!(system::is_running(helper.pid));
    drop(first);
    assert!(!companion.tick(Instant::now()));
    wait_until(|| !system::is_running(helper.pid));
    drop(only);
}

#[test]
fn a_new_roblox_named_in_the_session_is_followed() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let mut first = FakeGame::new();
    let second = FakeGame::new();
    let host = Host::new(&format!("Fastrap.NextTest.{}", std::process::id())).unwrap();
    let config = Config { tray_icon: false, ..Default::default() };
    let mut companion = Companion::new(paths.clone(), config, &session_for(&first), Handover::default(), host.0, Box::new(Canned), "unused", quick());
    session::save(&paths, &session_for(&second)).unwrap();
    first.end();
    assert!(companion.tick(Instant::now()));
    assert_eq!(companion.pid(), second.pid());
}

#[test]
fn window_changes_alone_end_the_companion() {
    let dir = tempfile::tempdir().unwrap();
    let mut config = Config { follow_games: false, ..Default::default() };
    config.setup.window_size = "800x600".into();
    let game = FakeGame::new();
    let host = Host::new(&format!("Fastrap.SizeTest.{}", std::process::id())).unwrap();
    let mut companion = Companion::new(Paths::at(dir.path()), config, &session_for(&game), Handover::default(), host.0, Box::new(Canned), "unused", quick());
    assert!(companion.tick(Instant::now()), "still waiting for the window");
    assert!(companion.follow.is_none() && companion.tray.is_none());
}

#[test]
fn teleports_keep_the_start_time_and_a_newer_roblox_records_its_own_games() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let game = FakeGame::new();
    let other = FakeGame::new();
    let host = Host::new(&format!("Fastrap.HopTest.{}", std::process::id())).unwrap();
    let config = Config { tray_icon: false, ..Default::default() };
    let mut companion = Companion::new(paths.clone(), config, &session_for(&game), Handover::default(), host.0, Box::new(Canned), "unused", quick());
    let server = |job: &str, joined| Server { place: 1, universe: 5, job: job.into(), joined, ..Default::default() };
    let now = Instant::now();
    companion.event(Event::Joined(server("a", 100)), now);
    companion.event(Event::Left(server("a", 100)), now);
    companion.event(Event::Joined(server("b", 200)), now);
    assert_eq!(companion.playing.as_ref().unwrap().since, 100);
    companion.event(Event::Left(server("b", 200)), now);
    companion.event(Event::Joined(server("c", 300)), now + TELEPORT * 2);
    assert_eq!(companion.playing.as_ref().unwrap().since, 300);

    let newer = session_for(&other);
    session::save(&paths, &newer).unwrap();
    companion.event(Event::Left(server("c", newer.started + 1000)), now);
    assert_eq!(history::sessions(&paths, 10).len(), 2);
}

#[test]
fn updates_wait_for_the_menus_and_end_with_roblox() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let mut game = FakeGame::new();
    let host = Host::new(&format!("Fastrap.UpdateTest.{}", std::process::id())).unwrap();
    let config = Config { tray_icon: false, ..Default::default() };
    let mut companion = Companion::new(paths.clone(), config, &session_for(&game), Handover::default(), host.0, Box::new(Canned), "unused", quick());
    let server = Server { place: 77, job: "ab-1".into(), ..Default::default() };
    let now = Instant::now();
    companion.update(now);
    assert!(companion.fetch_at.is_none() && companion.fetching.is_none(), "not while Roblox starts");
    companion.update(now + Duration::from_secs(120));
    assert!(!paths.state().exists() && companion.fetching.is_none(), "no launcher checks during play");

    companion.event(Event::Left(server.clone()), now);
    companion.update(now + MENU_WAIT / 2);
    assert!(companion.fetching.is_none(), "it may be a teleport");
    companion.event(Event::Joined(server.clone()), now);
    companion.update(now + MENU_WAIT * 2);
    assert!(companion.fetching.is_none(), "never during a game");

    companion.event(Event::Left(server.clone()), now);
    companion.update(now + MENU_WAIT * 2);
    let stop = companion.fetching.clone().unwrap();
    companion.event(Event::Joined(server.clone()), now);
    assert!(stop.load(Relaxed), "the next game has the connection to itself");

    companion.event(Event::Left(server), now);
    companion.update(now + MENU_WAIT * 2);
    let stop = companion.fetching.clone().unwrap();
    game.end();
    assert!(!companion.tick(Instant::now()));
    assert!(stop.load(Relaxed), "nothing goes on without Roblox");
}

#[test]
fn an_uninstall_can_ask_the_companion_to_end() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    close(&paths);
    let (ready, is_ready) = std::sync::mpsc::channel();
    let theirs = paths.clone();
    let companion = std::thread::spawn(move || {
        let only = Only::acquire(&format!("companion-{}", home(&theirs))).unwrap();
        let host = Host::new(&class(&theirs)).unwrap();
        ready.send(()).unwrap();
        while !signals().contains(&Signal::Close) {
            pump();
            std::thread::sleep(Duration::from_millis(10));
        }
        drop((host, only));
    });
    is_ready.recv().unwrap();
    close(&paths);
    assert!(Only::acquire(&format!("companion-{}", home(&paths))).is_some());
    companion.join().unwrap();
}
