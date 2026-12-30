use super::*;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[test]
fn short_spikes_do_not_raise_priority_and_focus_loss_resets_the_window() {
    let mut pressure = Pressure::default();
    for load in [0.99, 0.77, 0.96, 0.76, 0.90] {
        assert!(!pressure.sample(Some(load)));
    }
    for load in [0.86, 0.80, 0.65, 0.67, 0.80, 0.60, 0.65] {
        assert!(pressure.sample(Some(load)));
    }
    assert!(!pressure.sample(Some(0.7)));
    assert!(!pressure.sample(Some(0.96)));
    assert!(pressure.sample(Some(0.95)));
    assert!(!pressure.sample(None));
    assert!(!pressure.sample(Some(0.95)));
}

struct StandIn(Child);

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl StandIn {
    fn session(&self) -> Session {
        let started = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        Session { pid: self.0.id(), started, guid: "version-abc".into(), ..Default::default() }
    }

    fn class(&self) -> u32 {
        // SAFETY: this child belongs to this test.
        unsafe { GetPriorityClass(self.0.as_raw_handle()) }
    }

    fn cpu_time(&self) -> Duration {
        let mut times = [FILETIME::default(); 4];
        let [created, exited, kernel, user] = &mut times;
        // SAFETY: a live test child and four writable time values.
        assert_ne!(unsafe { GetProcessTimes(self.0.as_raw_handle(), created, exited, kernel, user) }, 0);
        Duration::from_nanos((ticks(*kernel) + ticks(*user)) * 100)
    }
}

/// Two copies of this test share one logical CPU. Only the load signal is
/// simulated. Windows schedules the processes and accounts their actual CPU time.
#[test]
#[ignore = "uses one logical processor for about seven seconds"]
fn contended_cpu() {
    const WORKER: &str = "FASTRAP_TEST_CPU_WORKER";
    if std::env::var_os(WORKER).is_some() {
        let (mut allowed, mut all) = (0, 0);
        // SAFETY: only these two short-lived test workers pin their own thread.
        unsafe {
            assert_ne!(GetProcessAffinityMask(GetCurrentProcess(), &mut allowed, &mut all), 0);
            let one = allowed.isolate_lowest_one();
            assert_ne!(SetThreadAffinityMask(GetCurrentThread(), one), 0);
        }
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline {
            for n in 0..10_000 {
                std::hint::black_box(n);
            }
        }
        return;
    }

    let file = std::env::current_exe().unwrap();
    let worker = || StandIn(Command::new(&file)
        .args(["--ignored", "--exact", "system::priority::tests::contended_cpu"])
        .env(WORKER, "1").creation_flags(CREATE_NO_WINDOW | NORMAL_PRIORITY_CLASS)
        .stdout(Stdio::null()).spawn().unwrap());
    let (player, other) = (worker(), worker());
    let mut adaptive = Adaptive::for_player(verify(&player.session(), &file).unwrap());
    std::thread::sleep(Duration::from_millis(300));
    for raised in [false, true, true, false, false, true] {
        if raised {
            adaptive.sample(Some(0.95)).unwrap();
            adaptive.sample(Some(0.95)).unwrap();
        } else {
            adaptive.sample(None).unwrap();
        }
        assert_eq!(player.class(), if raised { ABOVE_NORMAL_PRIORITY_CLASS } else { NORMAL_PRIORITY_CLASS });
        let (start, before, competing) = (Instant::now(), player.cpu_time(), other.cpu_time());
        std::thread::sleep(Duration::from_secs(1));
        let (elapsed, got, rest) = (start.elapsed(), player.cpu_time() - before, other.cpu_time() - competing);
        println!("raised={raised} elapsed_ms={} player_cpu_ms={} competing_cpu_ms={}", elapsed.as_millis(), got.as_millis(), rest.as_millis());
        assert!(got > Duration::ZERO);
        if !raised {
            assert!(rest > Duration::ZERO);
        }
    }
    drop(adaptive);
    assert_eq!(player.class(), NORMAL_PRIORITY_CLASS);
}

#[test]
fn only_a_verified_child_is_changed_and_its_priority_is_restored() {
    let file = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/ping.exe");
    let child = StandIn(Command::new(&file).args(["-n", "60", "127.0.0.1"])
        .creation_flags(CREATE_NO_WINDOW | NORMAL_PRIORITY_CLASS).stdout(Stdio::null()).spawn().unwrap());
    let session = child.session();
    let dir = tempfile::tempdir().unwrap();
    assert!(Adaptive::new(&Paths::at(dir.path()), &session).is_err());
    assert!(verify(&session, &std::env::current_exe().unwrap()).is_err());
    assert!(verify(&Session { started: 1, ..session.clone() }, &file).is_err());
    let mut adaptive = Adaptive::for_player(verify(&session, &file).unwrap());
    adaptive.sample(Some(0.90)).unwrap();
    assert_eq!(child.class(), NORMAL_PRIORITY_CLASS);
    adaptive.sample(Some(0.90)).unwrap();
    assert_eq!(child.class(), ABOVE_NORMAL_PRIORITY_CLASS);
    adaptive.tick(Instant::now()).unwrap();
    assert_eq!(child.class(), NORMAL_PRIORITY_CLASS, "the hidden test child is never in front");
    adaptive.set(true).unwrap();
    drop(adaptive);
    assert_eq!(child.class(), NORMAL_PRIORITY_CLASS);

    let mut reused = Adaptive::for_player(verify(&session, &file).unwrap());
    reused.player.created += 1;
    assert!(reused.set(true).is_err());
    assert_eq!(child.class(), NORMAL_PRIORITY_CLASS);
    let mut adaptive = Adaptive::for_player(verify(&session, &file).unwrap());
    adaptive.set(true).unwrap();
    // SAFETY: simulate an explicit choice on our child only.
    assert_ne!(unsafe { SetPriorityClass(child.0.as_raw_handle(), BELOW_NORMAL_PRIORITY_CLASS) }, 0);
    assert!(adaptive.set(false).is_err());
    drop(adaptive);
    assert_eq!(child.class(), BELOW_NORMAL_PRIORITY_CLASS);
}
