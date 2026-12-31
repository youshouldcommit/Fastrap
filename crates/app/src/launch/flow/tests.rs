//! Whole launches in a temporary folder: a made-up Roblox whose program is Windows' PING,
//! a stand-in for Roblox's servers, and nothing that reaches the real Roblox.

use super::*;
use md5::{Digest, Md5};
use fastrap_core::fonts::Font;
use std::collections::HashMap;
use std::io::{Cursor, Read, Write};
use std::sync::atomic::AtomicUsize;
use std::sync::Mutex;

fn zipped(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

#[derive(Default)]
struct Fake {
    guid: String,
    files: HashMap<String, Vec<u8>>,
    offline: bool,
    /// Set while the download runs, to press Cancel half way.
    cancel_during_download: Option<Arc<AtomicBool>>,
    /// Makes the download slow enough for a second launch to arrive.
    slow: Option<Duration>,
    /// The Roblox that is already running, and whether it was told to close.
    players: Mutex<Vec<Player>>,
    told_to_close: AtomicBool,
    downloads: AtomicUsize,
    companions: AtomicUsize,
    started: Mutex<Vec<(String, String)>>,
    channels: Mutex<Vec<String>>,
    apps: Mutex<Vec<String>>,
    closed: Mutex<Vec<Started>>,
    /// Roblox refuses to start.
    broken_start: bool,
    registry: String,
}

impl Fake {
    fn new(guid: &str) -> Self {
        let program = std::fs::read(r"C:\Windows\System32\PING.EXE").unwrap();
        let app = zipped(&[(deploy::PLAYER, &program), ("content/a.txt", b"a")]);
        let md5: String = Md5::digest(&app).iter().map(|b| format!("{b:02x}")).collect();
        let list = format!("v0\r\nRobloxApp.zip\r\n{md5}\r\n{}\r\n{}\r\n", app.len(), program.len() + 1);
        let files = HashMap::from([(format!("{guid}-rbxPkgManifest.txt"), list.into_bytes()), (format!("{guid}-RobloxApp.zip"), app)]);
        let registry = format!("Software\\FastrapTest-launch-{}-{guid}", std::process::id());
        Fake { guid: guid.into(), files, registry, ..Default::default() }
    }

    fn open(&self, url: &str) -> Result<Box<dyn Read + Send>> {
        let name = url.rsplit('/').next().unwrap_or_default();
        if name.ends_with(".zip") {
            self.downloads.fetch_add(1, Relaxed);
            if let Some(cancel) = &self.cancel_during_download {
                cancel.store(true, Relaxed);
            }
            if let Some(slow) = self.slow {
                std::thread::sleep(slow);
            }
        }
        Ok(Box::new(Cursor::new(self.files.get(name).ok_or("not found")?.clone())))
    }
}

impl World for Fake {
    fn latest(&self, _: &Paths, channel: &str) -> Result<Latest> {
        self.channels.lock().unwrap().push(channel.into());
        if self.offline {
            return Err("Could not check the Roblox version".into());
        }
        Ok(Latest { version: "1.0".into(), guid: self.guid.clone() })
    }

    fn install(&self, paths: &Paths, latest: &Latest, cancel: &AtomicBool, progress: &(dyn Fn(u64, u64) + Sync)) -> Result<Installed> {
        deploy::install_with(paths, latest, cancel, progress, &|url| self.open(url))
    }

    fn players(&self) -> Vec<Player> {
        self.players.lock().unwrap().clone()
    }

    fn close_players(&self) -> bool {
        self.told_to_close.store(true, Relaxed);
        self.players.lock().unwrap().clear();
        true
    }

    fn start_roblox(&self, version_dir: &std::path::Path, link: &Link, priority: &str) -> Result<u32> {
        if self.broken_start {
            return Err("Could not start Roblox".into());
        }
        self.started.lock().unwrap().push((link.argument().into(), priority.into()));
        // The real call, on the made-up program. A plain link keeps PING quiet and short.
        system::start_roblox(version_dir, &Link::home(), priority)
    }

    fn wait_for_window(&self, _: u32) {}

    fn start_app(&self, app: &HelperApp) -> Result<Started> {
        self.apps.lock().unwrap().push(app.name.clone());
        Ok(Started { pid: 7, created: 7 })
    }

    fn close_app(&self, app: &Started) {
        self.closed.lock().unwrap().push(app.clone());
    }

    fn start_companion(&self) -> Result<()> {
        self.companions.fetch_add(1, Relaxed);
        Ok(())
    }

    fn game_name(&self, _: u64) -> Option<String> {
        Some("A game".into())
    }

    fn registry(&self) -> &str {
        &self.registry
    }
}

#[derive(Default)]
struct Heard {
    statuses: Mutex<Vec<String>>,
    notes: Mutex<Vec<String>>,
    asked: Mutex<Vec<Question>>,
    answer: bool,
    downloading: AtomicBool,
    finished: AtomicBool,
    last: Mutex<f32>,
}

impl Report for Heard {
    fn status(&self, text: &str) {
        self.statuses.lock().unwrap().push(text.into());
    }
    fn progress(&self, done: f32) {
        *self.last.lock().unwrap() = done;
    }
    fn downloading(&self) {
        self.downloading.store(true, Relaxed);
    }
    fn note(&self, text: &str) {
        self.notes.lock().unwrap().push(text.into());
    }
    fn game(&self, _: String) {}
    fn ask(&self, question: Question) -> bool {
        self.asked.lock().unwrap().push(question);
        self.answer
    }
    fn finished(&self) {
        self.finished.store(true, Relaxed);
    }
}

struct Run {
    outcome: Result<bool>,
    heard: Arc<Heard>,
}

fn go(paths: &Paths, config: &Config, link: Link, fake: &Arc<Fake>, heard: Heard, cancel: &AtomicBool) -> Run {
    let heard = Arc::new(heard);
    let world: Arc<dyn World> = fake.clone();
    let report: Arc<dyn Report> = heard.clone();
    let what = Launch { paths: paths.clone(), config: config.clone(), link };
    Run { outcome: launch(&what, &world, &report, cancel), heard }
}

fn plain(paths: &Paths, fake: &Arc<Fake>) -> Run {
    go(paths, &Config::default(), Link::home(), fake, Heard::default(), &AtomicBool::new(false))
}

#[test]
fn a_plain_start_opens_the_chosen_page_and_a_game_does_not() {
    let (_dir, paths) = temp();
    let fake = Arc::new(Fake::new("version-a1"));
    let mut config = Config::default();
    config.setup.start_page = "avatar".into();
    for link in [Link::home(), Link::game(7)] {
        go(&paths, &config, link, &fake, Heard::default(), &AtomicBool::new(false)).outcome.unwrap();
    }
    let started: Vec<String> = fake.started.lock().unwrap().iter().map(|(link, _)| link.clone()).collect();
    assert_eq!(started, ["roblox://navigation/avatar", "roblox://experiences/start?placeId=7"]);
}

fn temp() -> (tempfile::TempDir, Paths) {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    (dir, paths)
}

#[test]
fn a_first_launch_installs_and_the_next_one_changes_nothing() {
    let (_dir, paths) = temp();
    let fake = Arc::new(Fake::new("version-a1"));
    let first = plain(&paths, &fake);
    assert!(first.outcome.unwrap());
    let statuses = first.heard.statuses.lock().unwrap().clone();
    assert_eq!(statuses, ["Checking for a new version", "Downloading Roblox", "Getting your setup ready", "Starting Roblox"]);
    assert!(first.heard.downloading.load(Relaxed) && first.heard.finished.load(Relaxed));
    let session = session::load(&paths);
    assert!(session.pid != 0 && session.guid == "version-a1" && session.started != 0);
    assert_eq!((fake.downloads.load(Relaxed), fake.companions.load(Relaxed)), (1, 1));

    let second = plain(&paths, &fake);
    assert!(second.outcome.unwrap());
    assert!(!second.heard.downloading.load(Relaxed));
    assert!(!second.heard.statuses.lock().unwrap().iter().any(|s| s == "Downloading Roblox"));
    assert_eq!(fake.downloads.load(Relaxed), 1);
    assert!(second.heard.notes.lock().unwrap().is_empty());
    let state: deploy::State = fastrap_core::config::load_json(&paths.state()).unwrap();
    assert!(state.exe_options.is_empty() && state.storage == Default::default(), "defaults change nothing in Windows or Roblox");
}

#[test]
fn offline_starts_what_is_installed_and_says_why_when_there_is_nothing() {
    let (_dir, paths) = temp();
    let offline = Arc::new(Fake { offline: true, ..Fake::new("version-b2") });
    let nothing = plain(&paths, &offline);
    assert!(nothing.outcome.unwrap_err().0.contains("connect to the internet"));
    assert!(offline.started.lock().unwrap().is_empty());

    plain(&paths, &Arc::new(Fake::new("version-b2"))).outcome.unwrap();
    assert!(plain(&paths, &offline).outcome.unwrap());
    assert_eq!(offline.started.lock().unwrap().len(), 1);

    // An answer about a newer version, but then no download.
    let broken = Arc::new(Fake { files: HashMap::new(), ..Fake::new("version-b9") });
    let run = plain(&paths, &broken);
    assert!(run.outcome.unwrap());
    assert_eq!(session::load(&paths).guid, "version-b2");
    assert!(run.heard.notes.lock().unwrap()[0].contains("could not be updated"));

    // With updates off nothing is asked at all.
    let config = Config { update_roblox: false, ..Default::default() };
    let newer = Arc::new(Fake::new("version-b3"));
    assert!(go(&paths, &config, Link::home(), &newer, Heard::default(), &AtomicBool::new(false)).outcome.unwrap());
    assert!(newer.channels.lock().unwrap().is_empty());
    assert_eq!(session::load(&paths).guid, "version-b2");
}

#[test]
fn cancel_during_the_download_starts_nothing_and_leaves_nothing() {
    let (_dir, paths) = temp();
    let cancel = Arc::new(AtomicBool::new(false));
    let fake = Arc::new(Fake { cancel_during_download: Some(cancel.clone()), ..Fake::new("version-c3") });
    let run = go(&paths, &Config::default(), Link::home(), &fake, Heard::default(), &cancel);
    assert!(!run.outcome.unwrap());
    assert!(deploy::installed(&paths).is_none() && fake.started.lock().unwrap().is_empty());
    assert_eq!(std::fs::read_dir(paths.versions()).unwrap().count(), 0);
}

#[test]
fn a_second_launch_waits_for_the_first_and_downloads_nothing() {
    let (_dir, paths) = temp();
    let fake = Arc::new(Fake { slow: Some(Duration::from_millis(600)), ..Fake::new("version-d4") });
    std::thread::scope(|scope| {
        let first = scope.spawn(|| plain(&paths, &fake));
        while fake.downloads.load(Relaxed) == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
        let second = scope.spawn(|| plain(&paths, &fake));
        assert!(first.join().unwrap().outcome.unwrap());
        let second = second.join().unwrap();
        assert!(second.outcome.unwrap());
        assert_eq!(second.heard.statuses.lock().unwrap().first().map(String::as_str), Some("Waiting for another Fastrap to finish"));
    });
    assert_eq!((fake.downloads.load(Relaxed), fake.started.lock().unwrap().len()), (1, 2));
}

#[test]
fn problems_are_one_line_and_the_launch_goes_on() {
    let (_dir, paths) = temp();
    let fake = Arc::new(Fake::new("version-e5"));
    let mut config = Config::default();
    config.setup.font = Font::File("nope.ttf".into());
    config.setup.sun = Some("nope.png".into());
    config.setup.priority = "above".into();
    config.setup.apps = vec![
        HelperApp { name: "second".into(), before: true, delay: 1, close_with_game: false, ..Default::default() },
        HelperApp { name: "first".into(), before: true, ..Default::default() },
        HelperApp { name: "after".into(), ..Default::default() },
        HelperApp { name: "off".into(), before: true, on: false, ..Default::default() },
    ];
    let start = Instant::now();
    let run = go(&paths, &config, Link::home(), &fake, Heard::default(), &AtomicBool::new(false));
    assert!(run.outcome.unwrap());
    assert!(start.elapsed() >= Duration::from_secs(1));
    let notes = run.heard.notes.lock().unwrap().clone();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("2 changes could not be made"), "{notes:?}");
    assert_eq!(*fake.apps.lock().unwrap(), ["first", "second"]);
    assert_eq!(session::load(&paths).apps, [Started { pid: 7, created: 7 }]);
    assert_eq!(fake.started.lock().unwrap()[0].1, "above");
}

#[test]
fn helpers_of_a_launch_that_fails_or_is_cancelled_are_closed() {
    let (_dir, paths) = temp();
    let mut config = Config::default();
    config.setup.apps = vec![
        HelperApp { name: "closes".into(), before: true, ..Default::default() },
        HelperApp { name: "stays".into(), before: true, close_with_game: false, ..Default::default() },
    ];
    let fake = Arc::new(Fake { broken_start: true, ..Fake::new("version-aa1") });
    assert!(go(&paths, &config, Link::home(), &fake, Heard::default(), &AtomicBool::new(false)).outcome.is_err());
    assert_eq!(*fake.closed.lock().unwrap(), [Started { pid: 7, created: 7 }]);

    // Cancelled while waiting for the next one.
    config.setup.apps[1] = HelperApp { name: "later".into(), before: true, delay: 30, ..Default::default() };
    let fake = Arc::new(Fake::new("version-aa1"));
    let cancel = Arc::new(AtomicBool::new(false));
    std::thread::scope(|scope| {
        scope.spawn(|| {
            while fake.apps.lock().unwrap().is_empty() {
                std::thread::sleep(Duration::from_millis(10));
            }
            cancel.store(true, Relaxed);
        });
        assert!(!go(&paths, &config, Link::home(), &fake, Heard::default(), &cancel).outcome.unwrap());
    });
    assert_eq!(fake.closed.lock().unwrap().len(), 1);
    assert!(fake.started.lock().unwrap().is_empty());
}

#[test]
fn leaving_a_game_is_asked_about() {
    let (_dir, paths) = temp();
    let fake = Arc::new(Fake::new("version-f6"));
    // Without a log, an open Roblox could be in a game. A hidden one cannot.
    *fake.players.lock().unwrap() = vec![player(&paths, "version-old", 7, 1, Stage::Open)];
    let config = Config { ask_before_second: true, ..Default::default() };
    let go_on = |answer| go(&paths, &config, Link::home(), &fake, Heard { answer, ..Default::default() }, &AtomicBool::new(false));
    let no = go_on(false);
    assert!(!no.outcome.unwrap());
    assert_eq!(*no.heard.asked.lock().unwrap(), [Question::AlreadyRunning]);
    assert!(fake.started.lock().unwrap().is_empty() && fake.channels.lock().unwrap().is_empty());

    let yes = go_on(true);
    assert!(yes.outcome.unwrap());
    assert_eq!(yes.heard.asked.lock().unwrap().len(), 1);
    assert!(fake.told_to_close.load(Relaxed));

    *fake.players.lock().unwrap() = vec![player(&paths, "version-old", 7, 1, Stage::Hidden)];
    let hidden = go_on(false);
    assert!(hidden.outcome.unwrap() && hidden.heard.asked.lock().unwrap().is_empty());
}

fn player(paths: &Paths, guid: &str, pid: u32, born: u64, stage: Stage) -> Player {
    Player { process: Started { pid, created: 1 }, born, path: deploy::version_dir(paths, guid).join(deploy::PLAYER), stage }
}

#[test]
fn home_limit_reaches_roblox_and_restores_custom_or_native_fps_after_restart() {
    use fastrap_core::{flags, performance, settings};
    for saved in ["", "320"] {
        let (_dir, paths) = temp();
        let guid = "version-a1";
        let fake = Arc::new(Fake::new(guid));
        let mut c = Config::default();
        for (id, value) in [("roblox.FramerateCap", saved), ("texture", "3"), ("msaa", "2"), ("renderer", "d3d11")] {
            (settings::find(id).unwrap().set)(&mut c, value);
        }
        let original = c.clone();
        let file = paths.roblox_settings();
        let xml = r#"<Item class="UserGameSettings"><int name="FramerateCap">144</int><token name="SavedQualityLevel">4</token><bool name="Fullscreen">true</bool></Item>"#;
        std::fs::create_dir_all(&paths.roblox).unwrap();
        std::fs::write(&file, xml).unwrap();
        let launch = |config: &Config| {
            config.save(&paths.config()).unwrap();
            let restored = Config::load(&paths.config()).unwrap();
            assert!(go(&paths, &restored, Link::game(7), &fake, Heard::default(), &AtomicBool::new(false)).outcome.unwrap());
            let flags_file = deploy::version_dir(&paths, guid).join(flags::FILE);
            assert_eq!(flags::parse_pasted(&std::fs::read_to_string(flags_file).unwrap()).unwrap(), original.setup.flags);
            restored
        };
        launch(&c);
        let baseline = std::fs::read_to_string(&file).unwrap();
        performance::toggle_limit(&mut c, &baseline);
        c = launch(&c);
        let raised = std::fs::read_to_string(&file).unwrap();
        assert_eq!(raised, xml.replace(">144<", ">600<"));
        performance::toggle_limit(&mut c, &raised);
        assert_eq!(launch(&c), original);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), baseline);
    }
}

#[test]
fn renderer_test_reaches_the_player_and_preserves_the_saved_graphics() {
    use fastrap_core::{flags, history, renderer::Graphics, settings, speed};
    let (_dir, paths) = temp();
    let guid = "version-abcd";
    let fake = Arc::new(Fake::new(guid));
    let mut c = Config { renderer_test: true, ..Config::default() };
    for (id, value) in [("renderer", "d3d11"), ("msaa", "2"), ("texture", "3"), ("grass", "0"), ("roblox.SavedQualityLevel", "4"), ("roblox.FramerateCap", "320")] {
        (settings::find(id).unwrap().set)(&mut c, value);
    }
    c.save(&paths.config()).unwrap();
    let xml = r#"<Item class="UserGameSettings"><int name="FramerateCap">320</int><token name="SavedQualityLevel">4</token></Item>"#;
    std::fs::create_dir_all(&paths.roblox).unwrap();
    std::fs::write(paths.roblox_settings(), xml).unwrap();
    let launch_game = |c: &Config| go(&paths, c, Link::game(7), &fake, Heard::default(), &AtomicBool::new(false)).outcome.unwrap();
    let file = deploy::version_dir(&paths, guid).join(flags::FILE);
    let read_flags = || flags::parse_pasted(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(launch_game(&c));
    assert_eq!(read_flags(), c.setup.flags);
    let mut trial = session::load(&paths).renderer.unwrap();
    let mut graphics = Graphics::default();
    graphics.observe("D3D11 Adapter: Vendor 1002 Device 7550 VRAM 16191 RAM 16283", false);
    graphics.observe("SceneManager: resizing main targets to 2316x1440", false);
    let mut speed = speed::Speed { seconds: 65, fps: 250.0, low: 130.0, ..Default::default() };
    trial.finish(&graphics, Some(&mut speed));
    history::add(&paths, &history::Session {
        server: activity::Server { place: 7, ..Default::default() },
        speed: Some(speed), renderer: Some(trial), ..Default::default()
    }).unwrap();
    assert!(launch_game(&c));
    let mut vk = c.clone();
    (settings::find("renderer").unwrap().set)(&mut vk, "vulkan");
    assert_eq!(read_flags(), vk.setup.flags);
    assert_eq!(Config::load(&paths.config()).unwrap(), c);
    assert_eq!(std::fs::read_to_string(paths.roblox_settings()).unwrap(), xml);

    let last = session::load(&paths);
    assert!(!last.forwarded);
    *fake.players.lock().unwrap() = vec![player(&paths, guid, last.pid, last.started, Stage::Open)];
    for place in [7, 8, 7] {
        assert!(go(&paths, &c, Link::game(place), &fake, Heard::default(), &AtomicBool::new(false)).outcome.unwrap());
        assert!(!fake.told_to_close.load(Relaxed));
        let handed = session::load(&paths);
        assert!(handed.forwarded);
        assert_eq!(handed.renderer, last.renderer);
        assert_eq!(read_flags(), vk.setup.flags);
    }
    fake.players.lock().unwrap().clear();
    c.renderer_test = false;
    assert!(launch_game(&c));
    assert_eq!(read_flags(), c.setup.flags);
    assert!(session::load(&paths).renderer.is_none());
}

#[test]
fn a_running_roblox_takes_the_link_only_with_the_same_setup() {
    let (_dir, paths) = temp();
    let fake = Arc::new(Fake::new("version-f7"));
    plain(&paths, &fake).outcome.unwrap();
    let first = session::load(&paths);
    assert!(!first.setup.is_empty());

    // The hidden copy that Roblox left behind when its window was closed.
    let born = first.started + 5000;
    *fake.players.lock().unwrap() = vec![player(&paths, "version-f7", 4242, born, Stage::Hidden)];
    plain(&paths, &fake).outcome.unwrap();
    let handed = session::load(&paths);
    assert_eq!((handed.pid, handed.started, &handed.setup), (4242, born, &first.setup));
    assert!(!fake.told_to_close.load(Relaxed));
    assert_eq!(fake.started.lock().unwrap().len(), 2, "the link still goes through a new process");

    // The same Roblox again keeps its helper programs instead of starting them twice.
    session::save(&paths, &Session { apps: vec![Started { pid: 7, created: 7 }], ..handed.clone() }).unwrap();
    plain(&paths, &fake).outcome.unwrap();
    assert_eq!(session::load(&paths).apps, [Started { pid: 7, created: 7 }]);

    // Roblox ends the running one for a link that signs in, so that must not be followed.
    go(&paths, &Config::default(), web_link("", "en_us"), &fake, Heard::default(), &AtomicBool::new(false)).outcome.unwrap();
    assert!(fake.told_to_close.swap(false, Relaxed) && session::load(&paths).pid != 4242);
    let first = session::load(&paths);
    *fake.players.lock().unwrap() = vec![player(&paths, "version-f7", 4242, first.started + 5000, Stage::Hidden)];

    let mut changed = Config::default();
    changed.setup.priority = "above".into();
    go(&paths, &changed, Link::home(), &fake, Heard::default(), &AtomicBool::new(false)).outcome.unwrap();
    assert!(fake.told_to_close.swap(false, Relaxed));
    let fresh = session::load(&paths);
    assert!(fresh.pid != 4242 && fresh.setup != first.setup);

    // Older than the last launch, so it was started some other way.
    *fake.players.lock().unwrap() = vec![player(&paths, "version-f7", 4243, fresh.started - 60_000, Stage::Hidden)];
    go(&paths, &changed, Link::home(), &fake, Heard::default(), &AtomicBool::new(false)).outcome.unwrap();
    assert!(fake.told_to_close.load(Relaxed));
}

fn web_link(channel: &str, locale: &str) -> Link {
    Link::parse(&format!(
        "roblox-player:1+launchmode:play+gameinfo:TICKET+robloxLocale:{locale}+gameLocale:de_de+channel:{channel}+LaunchExp:InApp"
    ))
    .unwrap()
}

#[test]
fn a_link_can_ask_for_a_channel() {
    for (choice, answer, expected) in [("ignore", true, "production"), ("follow", false, "zbeta"), ("ask", true, "zbeta"), ("ask", false, "production")] {
        let (_dir, paths) = temp();
        let fake = Arc::new(Fake::new("version-a7"));
        let config = Config { channel_links: choice.into(), ..Default::default() };
        let heard = Heard { answer, ..Default::default() };
        let run = go(&paths, &config, web_link("ZBeta", "en_us"), &fake, heard, &AtomicBool::new(false));
        assert!(run.outcome.unwrap());
        assert_eq!(*fake.channels.lock().unwrap(), [expected], "{choice} {answer}");
    }
    assert_eq!(link_channel(&web_link("", "en_us")), None);
    assert_eq!(link_channel(&web_link("a/../b", "en_us")), None);
    assert_eq!(link_channel(&Link::home()), None);
}

#[test]
fn the_websites_language_is_handed_over_only_when_asked() {
    let link = web_link("", "en_us");
    let changed = website_language(link.clone());
    assert_eq!(changed.argument(), link.argument().replace("robloxLocale:en_us", "robloxLocale:de_de"));
    let supported = web_link("", "fr_fr");
    assert_eq!(website_language(supported.clone()).argument(), supported.argument());
    assert_eq!(website_language(Link::home()).argument(), "");

    for force in [false, true] {
        let (_dir, paths) = temp();
        let fake = Arc::new(Fake::new("version-b8"));
        let mut config = Config::default();
        config.setup.force_language = force;
        go(&paths, &config, link.clone(), &fake, Heard::default(), &AtomicBool::new(false)).outcome.unwrap();
        let sent = fake.started.lock().unwrap()[0].0.clone();
        assert_eq!(sent.contains("robloxLocale:de_de"), force);
    }
}
