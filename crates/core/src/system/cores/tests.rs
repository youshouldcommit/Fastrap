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

fn first(cpus: &[Cpu], allowed: usize) -> Option<Vec<u32>> {
    Some(candidates(cpus, allowed)?.first.ids)
}

#[test]
fn chooses_real_siblings_and_highest_class_without_assuming_numbering() {
    let mut cpus: Vec<_> = (0..6).map(|n| cpu(n + 10, n, 2)).collect();
    assert_eq!(candidates(&cpus, mask(&cpus)), None, "already one per core");
    cpus.extend((0..6).map(|n| cpu(n, n, 2)));
    assert_eq!(first(&cpus, mask(&cpus)), Some((795..=800).collect()), "single class with SMT");
    cpus.extend([cpu(6, 6, 1), cpu(7, 7, 0)]);
    cpus.reverse();
    assert_eq!(first(&cpus, mask(&cpus)), Some((795..=800).collect()));
    assert_eq!(first(&cpus, mask(&cpus) & !1), Some(vec![790, 795, 796, 797, 798, 799]), "use the permitted sibling");
    assert_eq!(candidates(&cpus, 0x3f), None, "the allowed subset already has one per core");
    assert_eq!(candidates(&cpus, 0), None);
    assert_eq!(candidates(&cpus, usize::MAX), None, "incomplete topology");
    cpus.retain(|c| c.CoreIndex != 1);
    let smaller = candidates(&cpus, mask(&cpus)).unwrap();
    assert_eq!(smaller.first.layout, CoreLayout::AllFastThreads);
    assert_eq!(smaller.second.unwrap().ids, [795, 796, 797, 798, 800]);
}

fn hybrid(fast: u8, efficient: u8) -> Vec<Cpu> {
    (0..fast).flat_map(|n| [cpu(n, n, 3), cpu(n + fast, n, 3)])
        .chain((0..efficient).map(|n| cpu(2 * fast + n, fast + n, 1))).collect()
}

#[test]
fn quad_cores_keep_every_physical_core_and_never_retry_the_same_choice() {
    for count in [4, 6, 8, 12, 16] {
        let cpus = hybrid(count, 0);
        let plans = candidates(&cpus, mask(&cpus)).unwrap();
        assert_eq!(plans.first.ids, (0..count).rev().map(|i| 800 - u32::from(i)).collect::<Vec<_>>());
        assert_eq!(plans.first.layout, CoreLayout::OnePerFastCore);
        assert_eq!(plans.second, None);
        assert_eq!(candidates(&cpus, (1 << count) - 1), None, "one thread per core already");
    }
    for count in 1..4 {
        let cpus = hybrid(count, 0);
        assert_eq!(candidates(&cpus, mask(&cpus)), None);
    }
}

#[test]
fn small_hybrids_never_collapse_to_a_pair_of_cores() {
    let cpus = hybrid(2, 8);
    let choices = candidates(&cpus, mask(&cpus)).unwrap();
    assert_eq!(choices.first.layout, CoreLayout::OnePerCore);
    assert_eq!(choices.first.ids, [789, 790, 791, 792, 793, 794, 795, 796, 799, 800]);
    assert!(choices.second.is_none());
    assert_eq!(candidates(&cpus, 0xff0), None, "only single-threaded cores allowed");
}

#[test]
fn hybrid_choices_are_distinct_and_only_use_eligible_threads() {
    for (n, e, first, second) in [(4, 4, 8, 4), (6, 8, 6, 12), (8, 16, 8, 16)] {
        let cpus = hybrid(n, e);
        let plan = candidates(&cpus, mask(&cpus)).unwrap();
        let other = plan.second.unwrap();
        assert_eq!((plan.first.ids.len(), other.ids.len()), (first, second));
        assert_ne!(plan.first.layout, other.layout);
        for id in plan.first.ids.iter().chain(&other.ids) {
            assert!(cpus.iter().any(|c| c.Id == *id && c.EfficiencyClass == 3));
        }
        let restricted = candidates(&cpus, (1 << (2 * n)) - 1).unwrap();
        assert!(restricted.second.is_none(), "all fast threads would just be the baseline");
    }
    let different = vec![cpu(0, 0, 8), cpu(1, 1, 2), cpu(2, 2, 2), cpu(3, 3, 2), cpu(4, 4, 2), cpu(5, 4, 2)];
    assert_eq!(first(&different, 0b111110), Some(vec![796, 797, 798, 799]));
}

#[test]
fn restricted_masks_keep_every_eligible_core_in_the_selected_class() {
    use std::collections::BTreeSet;
    for cpus in [hybrid(4, 0), hybrid(2, 8), hybrid(4, 4), hybrid(6, 2)] {
        for allowed in 0..=mask(&cpus) {
            let usable: Vec<_> = cpus.iter().filter(|c| allowed & (1 << c.LogicalProcessorIndex) != 0).collect();
            let cores: BTreeSet<_> = usable.iter().map(|c| c.CoreIndex).collect();
            let fastest = usable.iter().map(|c| c.EfficiencyClass).max();
            let fast: BTreeSet<_> = usable.iter().filter(|c| Some(c.EfficiencyClass) == fastest).map(|c| c.CoreIndex).collect();
            let split = fast.len() >= 4 && fast.len() < cores.len();
            let plans = candidates(&cpus, allowed);
            assert_eq!(plans.is_some(), cores.len() >= 4 && (split || usable.len() > cores.len()));
            let Some(plans) = plans else { continue };
            let expected = if split { &fast } else { &cores };
            for choice in std::iter::once(plans.first).chain(plans.second) {
                let selected: Vec<_> = usable.iter().filter(|c| choice.ids.contains(&c.Id)).collect();
                assert_eq!(choice.ids.len(), selected.len());
                assert!(selected.len() < usable.len());
                assert_eq!(selected.iter().map(|c| c.CoreIndex).collect::<BTreeSet<_>>(), *expected);
                if choice.layout == CoreLayout::AllFastThreads {
                    assert_eq!(selected.len(), usable.iter().filter(|c| fast.contains(&c.CoreIndex)).count());
                } else {
                    assert_eq!(selected.len(), expected.len());
                }
            }
        }
    }
}

#[test]
fn malformed_topologies_never_produce_a_preference() {
    let mut cpus = hybrid(4, 0);
    cpus.push(cpu(0, 2, 3));
    assert_eq!(candidates(&cpus, mask(&cpus)), None);
    cpus.pop();
    cpus[0].Id = cpus[1].Id;
    assert_eq!(candidates(&cpus, mask(&cpus)), None);
    cpus[0] = cpu(0, 0, 2);
    assert_eq!(candidates(&cpus, mask(&cpus)), None);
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
    let Some(plans) = candidates(&cpus, allowed) else {
        assert!(choice.check(false).is_err());
        return;
    };
    let ids = plans.first.ids;
    assert_eq!(choice.pid(), session.pid);
    choice.check(true).unwrap();
    assert_eq!(current(&process).unwrap(), ids);
    choice.check(true).unwrap();
    if let Some(alternate) = plans.second {
        assert!(choice.try_alternate().unwrap());
        assert!(current(&process).unwrap().is_empty(), "new baseline must be Windows");
        assert_eq!(choice.layout(), Some(alternate.layout));
        choice.check(true).unwrap();
        assert_eq!(current(&process).unwrap(), alternate.ids);
        assert!(!choice.try_alternate().unwrap());
        choice.restart().unwrap();
        assert!(current(&process).unwrap().is_empty());
        choice.check(true).unwrap();
        assert_eq!(current(&process).unwrap(), ids);
    }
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
