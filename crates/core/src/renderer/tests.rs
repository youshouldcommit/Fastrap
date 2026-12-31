use super::*;
use crate::activity::{Follower, Server};
use crate::recent::Visit;
use crate::settings;

fn config() -> Config {
    let mut config = Config { renderer_test: true, ..Config::default() };
    for (id, value) in [("renderer", "d3d11"), ("msaa", "2"), ("texture", "3"), ("roblox.FramerateCap", "320"), ("roblox.SavedQualityLevel", "4")] {
        (settings::find(id).unwrap().set)(&mut config, value);
    }
    config
}

fn observed(api: Api) -> Follower {
    let mut log = Follower::default();
    let device = match api {
        Api::Direct3D => "D3D11 Adapter: Vendor 1002 Device 7550 VRAM 16191 RAM 16283",
        Api::Vulkan => "Vulkan Device: Vendor 1002 Device 7550",
    };
    for text in [device, "SceneManager: resizing main targets to 2316x1440"] {
        log.feed(&format!("2026-12-30T23:18:10.929Z,0.929160,4c94,6 [FLog::Graphics] {text}"));
    }
    log
}

fn run(paths: &Paths, c: &Config, place: u64) -> Trial {
    plan(paths, c, "version-a1", Some(place), &session::load(paths)).unwrap().unwrap()
}

fn measured(fps: f32, low: f32) -> Speed {
    Speed { seconds: speed::ENOUGH, fps, low, ..Default::default() }
}

#[test]
fn tests_in_both_orders_and_changes_only_the_renderer_even_without_full_history() {
    for keep_history in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let c = Config { keep_history, ..config() };
        let original = c.setup.clone();
        let mut expected = original.clone();
        expected.flags.remove(D3D11);
        expected.flags.insert(VULKAN.into(), "True".into());
        for (i, api) in [Api::Direct3D, Api::Vulkan, Api::Vulkan, Api::Direct3D].into_iter().enumerate() {
            let mut trial = run(&paths, &c, 7);
            let started = i as u64 + 1;
            trial.begin(started);
            let mut launch = original.clone();
            trial.apply(&mut launch);
            assert_eq!(trial.requested(), api);
            assert_eq!(&launch, if api == Api::Vulkan { &expected } else { &original });
            session::save(&paths, &session::Session { place: Some(7), started, renderer: Some(trial.clone()), ..Default::default() }).unwrap();
            let mut speed = measured(if api == Api::Vulkan { 120.0 } else { 100.0 }, 60.0);
            trial.finish(observed(api).graphics(), Some(&mut speed));
            assert_eq!(speed.setup["renderer"], api.id());
            let server = Server { place: 7, joined: started, job: i.to_string(), ..Default::default() };
            if keep_history {
                history::add(&paths, &history::Session { server, speed: Some(speed), renderer: Some(trial), ..Default::default() }).unwrap();
            } else {
                recent::change(&paths, |r| {
                    r.enter(Visit { server: server.clone(), ..Default::default() });
                    r.finish(&server, started + 60_000, Some(speed), Some(trial));
                }).unwrap();
            }
        }
        assert_eq!(run(&paths, &c, 7).step, Step::Keep(Api::Vulkan));
        assert_eq!(run(&paths, &c, 8).step, Step::First);
        assert_eq!(plan(&paths, &c, "version-a2", Some(7), &session::Session::default()).unwrap().unwrap().step, Step::First);
        assert_eq!(paths.history().exists(), keep_history);
        assert_eq!(c.setup, original);
        let mut edited = c.clone();
        (settings::find("msaa").unwrap().set)(&mut edited, "4");
        assert_eq!(run(&paths, &edited, 7).step, Step::First);
    }
}

#[test]
fn two_different_winning_cpu_layouts_cannot_decide_a_renderer() {
    use crate::system::CoreLayout;
    let dir = tempfile::tempdir().unwrap();
    let mut test = run(&Paths::at(dir.path()), &config(), 7);
    let mut first = Speed { fast_cores: Some(true), cpu_layout: Some(CoreLayout::AllFastThreads), ..measured(100.0, 60.0) };
    test.finish(observed(Api::Direct3D).graphics(), Some(&mut first));
    let mut second = Speed { fast_cores: Some(true), cpu_layout: Some(CoreLayout::OnePerFastCore), ..measured(160.0, 100.0) };
    test.finish(observed(Api::Vulkan).graphics(), Some(&mut second));
    assert_eq!(test.step, Step::Stop);
}

#[test]
fn the_crossroads_readings_do_not_justify_overriding_direct3d() {
    let dir = tempfile::tempdir().unwrap();
    let mut test = run(&Paths::at(dir.path()), &config(), 1818);
    for (api, fps, low) in [
        (Api::Direct3D, 305.31, 96.44), (Api::Vulkan, 316.29, 122.58),
        (Api::Vulkan, 311.84, 83.16), (Api::Direct3D, 315.87, 111.32),
    ] {
        assert_eq!(test.requested(), api);
        test.finish(observed(api).graphics(), Some(&mut measured(fps, low)));
    }
    assert_eq!(test.step, Step::Keep(Api::Direct3D));
}

#[test]
fn a_short_visit_does_not_vote_and_bad_trials_fail_closed() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let c = config();
    let mut test = run(&paths, &c, 7);
    let dx = observed(Api::Direct3D);
    let mut short = Speed { seconds: 10, ..measured(200.0, 100.0) };
    test.finish(dx.graphics(), Some(&mut short));
    assert_eq!(test.step, Step::First);
    test.finish(dx.graphics(), Some(&mut measured(100.0, 50.0)));
    assert_eq!(test.requested(), Api::Vulkan);
    let mut vk = observed(Api::Vulkan);
    let mut no_frames = test.clone();
    no_frames.finish(vk.graphics(), None);
    assert_eq!(no_frames.step, Step::Stop);
    let mut resize = Graphics::default();
    resize.observe("Vulkan Device: Vendor 1002 Device 7550", false);
    resize.observe("SceneManager: resizing main targets to 1280x720", false);
    vk.feed("2026-12-30T23:18:10.929Z,0.9,4,6 [FLog::Graphics] Vulkan Device: Vendor 1002 Device 7440");
    for log in [dx.graphics(), vk.graphics(), &resize, &Graphics::default()] {
        let mut bad = test.clone();
        bad.finish(log, Some(&mut measured(200.0, 100.0)));
        assert_eq!(bad.step, Step::Stop);
        let mut setup = c.setup.clone();
        bad.apply(&mut setup);
        assert_eq!(setup, c.setup);
    }
    test.begin(42);
    let last = session::Session { started: 42, renderer: Some(test), place: Some(7), ..Default::default() };
    assert_eq!(plan(&paths, &c, "version-a1", Some(7), &last).unwrap().unwrap().step, Step::Stop);
}

#[test]
fn respects_the_allowlist_privacy_and_manual_opengl() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let mut c = config();
    assert!(plan(&paths, &c, "version-a1", None, &session::Session::default()).unwrap().is_none());
    for id in ["renderer_test", "measure_speed", "follow_games", "flags_on"] {
        let mut off = c.clone();
        (settings::find(id).unwrap().set)(&mut off, "false");
        assert!(plan(&paths, &off, "version-a1", Some(7), &session::Session::default()).unwrap().is_none(), "{id}");
    }
    assert!(!available(&Config { keep_history: false, remember_servers: false, ..c.clone() }));
    (settings::find("renderer").unwrap().set)(&mut c, "opengl");
    assert!(!available(&c));
    (settings::find("renderer").unwrap().set)(&mut c, "vulkan");
    assert_eq!(run(&paths, &c, 7).requested(), Api::Vulkan);
    crate::paths::write_atomic(&paths.cache().join("allowlist.txt"), b"* FFlagA\n* FFlagB\n* FFlagC\n* FFlagD\n* FFlagE").unwrap();
    assert!(plan(&paths, &c, "version-a1", Some(7), &session::Session::default()).unwrap().is_none());
}
