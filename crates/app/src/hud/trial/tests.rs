use super::*;

#[test]
fn two_matching_gains_are_needed_without_a_regression_in_the_other_metric() {
    let base = Reading { fps: 100.0, low: 50.0 };
    let faster = Reading { fps: 108.0, low: 49.0 };
    let smoother = Reading { fps: 100.0, low: 58.0 };
    assert!(better(&[(base, faster), (base, faster)]));
    assert!(better(&[(base, smoother), (base, smoother)]));
    for noisy in [
        base, Reading { fps: 102.0, low: 51.0 }, Reading { fps: 120.0, low: 44.0 },
        Reading { fps: 95.0, low: 70.0 }, Reading { fps: f32::NAN, low: 40.0 },
    ] {
        assert!(!better(&[(base, noisy), (base, noisy)]));
    }
    assert!(!better(&[(base, faster), (base, smoother)]));
    assert!(!better(&[(base, faster), (base, base)]));
    assert!(!better(&[(base, faster), (Reading { fps: 117.0, low: 55.0 }, faster)]));
}

#[test]
fn both_orders_get_full_windows_even_when_the_hud_is_hidden() {
    let now = Instant::now();
    for (fast_ms, expected) in [(8.0, true), (10.0, false)] {
        let mut samples = Samples::new(now);
        let mut changes = Vec::new();
        for second in 1..=55 {
            let instant = now + Duration::from_secs(second);
            let frame_ms = if matches!(samples.readings.len(), 1 | 2) { fast_ms } else { 10.0 };
            let batch = vec![frame_ms; (1000.0 / frame_ms) as usize];
            match samples.feed(instant, &batch) {
                Step::Wait => {}
                Step::Check(fast) => changes.push((second, fast)),
                Step::NoGain => {
                    assert!(!expected);
                    assert_eq!((second, samples.readings.len()), (28, 2));
                    break;
                }
                Step::Finish(fast) => {
                    assert_eq!(second, 49);
                    assert_eq!(fast, expected);
                    assert_eq!(samples.readings.len(), 4);
                    break;
                }
                Step::Skip => panic!("continuous foreground samples should finish"),
            }
        }
        if expected {
            assert_eq!(changes, [(17, true), (28, true), (38, false)]);
        } else {
            assert_eq!(changes, [(17, true)], "no second run after an inconclusive first pair");
        }
    }
}

#[test]
fn one_long_pause_cannot_pick_the_cpu_setting_in_either_order() {
    let now = Instant::now();
    let mut stall = vec![10.0; 940];
    stall.push(600.0);
    let ordinary = vec![10.0; 1000];
    let fast = vec![8.0; 1250];
    for reverse in [false, true] {
        let mut samples = Samples::new(now);
        samples.after = now;
        let mut window = |s: u64, frames: &[f32]| samples.feed(now + Duration::from_secs(s), frames);
        if reverse {
            assert!(matches!(window(0, &ordinary), Step::Check(true)));
            assert!(matches!(window(2, &fast), Step::Check(true)));
            assert!(matches!(window(3, &ordinary), Step::Check(false)));
            assert!(matches!(window(5, &stall), Step::Finish(false)));
        } else {
            assert!(matches!(window(0, &stall), Step::Check(true)));
            assert!(matches!(window(2, &ordinary), Step::NoGain));
        }
        let reads = &samples.readings;
        let (a, b) = if reverse { (reads[3], reads[2]) } else { (reads[0], reads[1]) };
        assert!(better(&[(a.full, b.full)]), "the pause alone looked like a win");
        assert_eq!(a.without_longest, b.without_longest);
    }
}

#[test]
fn missing_frames_low_sample_counts_and_a_sustained_slowdown_cancel_the_trial() {
    let now = Instant::now();
    let mut samples = Samples::new(now);
    assert!(matches!(samples.feed(now + Duration::from_secs(4), &[]), Step::Skip));
    let mut slow = Samples::new(now);
    slow.after = now;
    for n in 1..=9 {
        assert!(matches!(slow.feed(now + Duration::from_secs(n), &[125.0; 8]), Step::Wait));
    }
    assert!(matches!(slow.feed(now + Duration::from_secs(10), &[125.0; 8]), Step::Skip));
    samples.after = now;
    let full = Reading { fps: 100.0, low: 80.0 };
    samples.readings.push(Sample { full, without_longest: full });
    for n in 1..=2 {
        assert!(matches!(samples.feed(now + Duration::from_secs(n), &[20.0; 50]), Step::Wait));
    }
    assert!(matches!(samples.feed(now + Duration::from_secs(3), &[20.0; 50]), Step::Finish(false)));
}

#[test]
fn a_slow_baseline_extends_every_window_even_when_the_candidate_is_faster() {
    let now = Instant::now();
    let mut samples = Samples::new(now);
    let mut changes = Vec::new();
    for second in 1..=89 {
        let batch: &[f32] = if matches!(samples.readings.len(), 1 | 2) { &[50.0; 20] } else { &[100.0; 10] };
        match samples.feed(now + Duration::from_secs(second), batch) {
            Step::Wait => {}
            Step::Check(fast) => changes.push((second, fast)),
            Step::Finish(true) => assert_eq!(second, 89),
            _ => panic!("stable 10 FPS and 20 FPS samples should remain comparable"),
        }
    }
    assert_eq!(changes, [(27, true), (48, true), (68, false)]);
    assert_eq!(samples.readings.len(), 4);
}

#[test]
#[ignore = "needs four available cores and extra CPU sets"]
fn interrupted_trials_and_confirmed_choices_follow_only_the_verified_game() {
    use fastrap_core::{deploy, paths::Paths, session::Session};
    use std::os::windows::{io::AsRawHandle, process::CommandExt};
    use std::process::{Child, Command, Stdio};
    use std::time::{SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, GetProcessDefaultCpuSets};

    struct ChildGuard(Child);
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let folder = tempfile::tempdir().unwrap();
    let paths = Paths::at(folder.path());
    let guid = "version-abc";
    let version = deploy::version_dir(&paths, guid);
    std::fs::create_dir_all(&version).unwrap();
    let file = version.join(deploy::PLAYER);
    let system = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    std::fs::copy(system.join("System32/ping.exe"), &file).unwrap();
    let child = ChildGuard(Command::new(file).args(["-n", "30", "127.0.0.1"])
        .creation_flags(CREATE_NO_WINDOW).stdout(Stdio::null()).spawn().unwrap());
    let selected = || {
        let (mut ids, mut count) = ([0; 64], 0);
        // SAFETY: the test owns this child and both output buffers.
        assert_ne!(unsafe { GetProcessDefaultCpuSets(child.0.as_raw_handle(), ids.as_mut_ptr(), 64, &mut count) }, 0);
        count > 0
    };
    let started = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    let pid = child.0.id();
    let session = Session { pid, guid: guid.into(), started, ..Default::default() };
    let mut trial = Trial::new(CorePreference::new(&paths, &session).unwrap());
    let now = Instant::now();
    let at = |s| now + Duration::from_secs(s);
    let visit = Some((started, 1));
    assert!(trial.follow(pid, visit, true, now).unwrap());
    for i in 1..=17 {
        assert_eq!(trial.feed(at(i), &[10.0; 100]).unwrap(), None);
    }
    assert!(selected());
    assert!(!trial.follow(pid, visit, false, at(18)).unwrap());
    assert!(!selected());
    assert!(trial.follow(pid, visit, true, at(19)).unwrap());
    for second in 1..=49 {
        let batch: &[f32] = if (18..=38).contains(&second) { &[8.0; 125] } else { &[10.0; 100] };
        assert_eq!(trial.feed(at(19 + second), batch).unwrap(), (second == 49).then_some(true));
    }
    assert!(selected());
    assert!(trial.layout().is_some());
    assert!(!trial.follow(pid, visit, false, at(69)).unwrap());
    assert!(!selected());
    assert!(!trial.follow(pid, visit, true, at(70)).unwrap());
    assert!(selected());
    assert!(trial.follow(pid, Some((started, 2)), true, at(71)).unwrap());
    assert!(!selected(), "a new server starts on Windows scheduling");
    assert_eq!(trial.layout(), None);
    // A hybrid may try a second choice, but only with a fresh Windows baseline.
    let first = trial.cores.layout();
    for s in 1..=28 {
        let outcome = trial.feed(at(71 + s), &[10.0; 100]).unwrap();
        if s < 28 {
            assert_eq!(outcome, None);
        }
    }
    assert!(!selected());
    if trial.cores.layout() != first {
        assert!(matches!(trial.state, State::Testing(_)));
        for s in 1..=43 {
            let batch: &[f32] = if (12..=32).contains(&s) { &[8.0; 125] } else { &[10.0; 100] };
            assert_eq!(trial.feed(at(99 + s), batch).unwrap(), (s == 43).then_some(true));
        }
        assert!(selected());
        assert_eq!(trial.layout(), trial.cores.layout());
        assert!(!trial.follow(pid, Some((started, 2)), false, at(143)).unwrap());
        assert!(!selected());
    } else {
        assert!(matches!(trial.state, State::Decided(false)));
    }
    assert!(trial.follow(pid + 1, visit, true, at(72)).is_err());
}
