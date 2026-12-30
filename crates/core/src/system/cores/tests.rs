use super::*;
use crate::deploy;
use std::os::windows::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;

fn cpu(index: u8, core: u8, class: u8) -> Cpu {
    Cpu { Id: 800 - u32::from(index), LogicalProcessorIndex: index, CoreIndex: core, EfficiencyClass: class, ..Cpu::default() }
}

fn mask(cpus: &[Cpu]) -> usize {
    cpus.iter().fold(0, |bits, c| bits | (1usize << c.LogicalProcessorIndex))
}

#[test]
fn chooses_real_siblings_and_highest_class_without_assuming_numbering() {
    let mut cpus: Vec<_> = (0..6).map(|n| cpu(n + 10, n, 2)).collect();
    assert_eq!(candidates(&cpus, mask(&cpus)), None, "already one per core");
    cpus.extend((0..6).map(|n| cpu(n, n, 2)));
    assert_eq!(candidates(&cpus, mask(&cpus)), Some((795..=800).collect()), "single class with SMT");
    cpus.extend([cpu(6, 6, 1), cpu(7, 7, 0)]);
    cpus.reverse();
    assert_eq!(candidates(&cpus, mask(&cpus)), Some((795..=800).collect()));
    assert_eq!(candidates(&cpus, mask(&cpus) & !1), Some(vec![790, 795, 796, 797, 798, 799]), "use the permitted sibling");
    assert_eq!(candidates(&cpus, 0x3f), None, "the allowed subset already has one per core");
    assert_eq!(candidates(&cpus, 0), None);
    assert_eq!(candidates(&cpus, usize::MAX), None, "incomplete topology");
    cpus.retain(|c| c.CoreIndex != 1);
    assert_eq!(candidates(&cpus, mask(&cpus)), None, "only five fast cores");
}

#[test]
fn reserved_cpus_groups_and_numa_nodes_are_left_alone() {
    let plain: Vec<_> = (0..8).map(|n| cpu(n, n, u8::from(n > 0))).collect();
    assert!(candidates(&plain, mask(&plain)).is_some());
    for extra in [
        Cpu { Group: 1, ..cpu(8, 8, 1) },
        Cpu { NumaNodeIndex: 1, ..cpu(8, 8, 1) },
        {
            let mut c = cpu(8, 8, 1);
            c.Anonymous1.AllFlags = SYSTEM_CPU_SET_INFORMATION_ALLOCATED as u8;
            c
        },
    ] {
        let mut cpus = plain.clone();
        cpus.push(extra);
        assert_eq!(candidates(&cpus, mask(&cpus)), None);
    }
}

struct StandIn(Child);

impl Drop for StandIn {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn verifies_the_child_restores_its_defaults_and_respects_a_later_choice() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::at(dir.path());
    let guid = "version-abc";
    let folder = deploy::version_dir(&paths, guid);
    std::fs::create_dir_all(&folder).unwrap();
    let ping = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32/ping.exe");
    let file = folder.join(deploy::PLAYER);
    std::fs::copy(ping, &file).unwrap();
    let child = StandIn(Command::new(file).args(["-n", "30", "127.0.0.1"])
        .creation_flags(CREATE_NO_WINDOW).stdout(Stdio::null()).spawn().unwrap());
    let started = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
    let session = Session { pid: child.0.id(), guid: guid.into(), started, ..Session::default() };
    assert!(CorePreference::new(&paths, &Session { started: 1, ..session.clone() }).is_err());
    let cpus = topology().unwrap();
    assert!(!cpus.is_empty());
    // SAFETY: query and select CPU sets only on our temporary test child.
    let process = Handle(unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_LIMITED_INFORMATION, 0, session.pid) });
    assert!(!process.0.is_null());
    let mut choice = CorePreference::new(&paths, &session).unwrap();
    let (mut allowed, mut all) = (0, 0);
    // SAFETY: only query the temporary child.
    assert_ne!(unsafe { GetProcessAffinityMask(process.0, &mut allowed, &mut all) }, 0);
    let Some(ids) = candidates(&cpus, allowed) else {
        assert!(choice.check(false).is_err());
        return;
    };
    assert_eq!(choice.pid(), session.pid);
    choice.check(true).unwrap();
    assert_eq!(current(&process).unwrap(), ids);
    choice.check(true).unwrap();
    drop(choice);
    assert!(current(&process).unwrap().is_empty());

    let mut choice = CorePreference::new(&paths, &session).unwrap();
    choice.player.created += 1;
    assert!(choice.check(true).is_err());
    assert!(current(&process).unwrap().is_empty());
    let mut choice = CorePreference::new(&paths, &session).unwrap();
    choice.check(true).unwrap();
    // SAFETY: simulate another program choosing just one set for the test child.
    assert_ne!(unsafe { SetProcessDefaultCpuSets(process.0, ids.as_ptr(), 1) }, 0);
    assert!(choice.check(false).is_err());
    drop(choice);
    assert!(CorePreference::new(&paths, &session).unwrap().check(false).is_err());
    assert_eq!(current(&process).unwrap(), ids[..1]);
}
