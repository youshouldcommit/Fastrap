//! Windows' own options for one program: which graphics card it gets and whether Windows
//! may change how it goes fullscreen. Both are kept under the program's full path.

use crate::config::{Setup, load_json};
use crate::deploy::{State, update_state};
use crate::paths::Paths;
use crate::{Context, Result, log};
use serde::{Deserialize, Serialize};
use std::path::Path;
use windows_registry::CURRENT_USER;

const GPU: &str = "Microsoft\\DirectX\\UserGpuPreferences";
const LAYERS: &str = "Microsoft\\Windows NT\\CurrentVersion\\AppCompatFlags\\Layers";
const PREFERENCE: &str = "GpuPreference=";
const NO_FSO: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";

/// What Fastrap changed for one program, so it can be taken back.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Changed {
    /// The key below `HKCU` it was written under.
    registry: String,
    gpu: bool,
    /// The player's own graphics choice, when there was one.
    gpu_before: Option<String>,
    fullscreen: bool,
}

/// Brings Windows in line with the setup for this Roblox program. `registry` is the key
/// below `HKCU`, normally `storage::REGISTRY`.
pub fn apply(paths: &Paths, registry: &str, program: &Path, setup: &Setup) -> Result<()> {
    let gpu = match setup.gpu.as_str() {
        "saving" => Some(format!("{PREFERENCE}1")),
        "fast" => Some(format!("{PREFERENCE}2")),
        _ => None,
    };
    change(paths, registry, program, gpu, setup.no_fullscreen_optimizations)
}

fn change(paths: &Paths, registry: &str, program: &Path, gpu: Option<String>, no_fullscreen: bool) -> Result<()> {
    let name = program.display().to_string();
    let before = load_json::<State>(&paths.state())?.exe_options.get(&name).cloned();
    if gpu.is_none() && !no_fullscreen && before.is_none() {
        return Ok(());
    }
    let mut now = before.clone().unwrap_or_default();
    now.registry = registry.to_string();

    let gpu_key = format!("{registry}\\{GPU}");
    let old = read(&gpu_key, &name);
    let mut parts: Vec<&str> = old.split(';').map(str::trim).filter(|p| !p.is_empty()).collect();
    let current = parts.iter().find(|p| p.starts_with(PREFERENCE)).map(|p| p.to_string());
    let set = |parts: &mut Vec<&str>, value: Option<&str>| {
        parts.retain(|p| !p.starts_with(PREFERENCE));
        let text: String = parts.iter().copied().chain(value).map(|p| format!("{p};")).collect();
        (gpu_key.clone(), text)
    };
    let gpu_write = match &gpu {
        Some(wanted) if current.as_ref() != Some(wanted) => {
            if !now.gpu {
                now.gpu = true;
                now.gpu_before.clone_from(&current);
            }
            Some(set(&mut parts, Some(wanted)))
        }
        None if now.gpu => {
            now.gpu = false;
            let back = now.gpu_before.take();
            Some(set(&mut parts, back.as_deref()))
        }
        _ => None,
    };

    let layers_key = format!("{registry}\\{LAYERS}");
    let old = read(&layers_key, &name);
    let mut flags: Vec<&str> = old.split_whitespace().collect();
    let has = flags.iter().any(|f| f.eq_ignore_ascii_case(NO_FSO));
    let layers_write = if no_fullscreen && !has {
        now.fullscreen = true;
        if flags.is_empty() {
            flags.push("~");
        }
        flags.push(NO_FSO);
        Some((layers_key, flags.join(" ")))
    } else if !no_fullscreen && now.fullscreen {
        now.fullscreen = false;
        flags.retain(|f| !f.eq_ignore_ascii_case(NO_FSO));
        // A lone "~" is only the marker in front of the flags.
        let text = if flags == ["~"] { String::new() } else { flags.join(" ") };
        Some((layers_key, text))
    } else {
        None
    };

    // Recorded first, so what is written can always be taken back.
    let mut both = now.clone();
    if let Some(before) = &before {
        both.fullscreen |= before.fullscreen;
        if before.gpu && !both.gpu {
            both.gpu = true;
            both.gpu_before.clone_from(&before.gpu_before);
        }
    }
    remember(paths, &name, &both)?;
    for (key, text) in gpu_write.into_iter().chain(layers_write) {
        write(&key, &name, &text).context("Could not change Windows' options for Roblox")?;
    }
    remember(paths, &name, &now)
}

fn remember(paths: &Paths, name: &str, changed: &Changed) -> Result<()> {
    let keep = changed.gpu || changed.fullscreen;
    if load_json::<State>(&paths.state())?.exe_options.get(name) == keep.then_some(changed) {
        return Ok(());
    }
    update_state(paths, |s| match keep {
        true => drop(s.exe_options.insert(name.to_string(), changed.clone())),
        false => drop(s.exe_options.remove(name)),
    })
}

fn read(key: &str, name: &str) -> String {
    CURRENT_USER.open(key).and_then(|k| k.get_string(name)).unwrap_or_default()
}

fn write(key: &str, name: &str, text: &str) -> windows_registry::Result<()> {
    if text.is_empty() {
        CURRENT_USER.options().read().write().open(key)?.remove_value(name)
    } else {
        CURRENT_USER.create(key)?.set_string(name, text)
    }
}

/// Takes back what was set for one program, such as a version that is being deleted.
pub fn forget(paths: &Paths, program: &Path) {
    let name = program.display().to_string();
    let Some(changed) = load_json::<State>(&paths.state()).unwrap_or_default().exe_options.get(&name).cloned() else { return };
    if let Err(e) = change(paths, &changed.registry, program, None, false) {
        log::line(e);
    }
}

/// Takes back everything, for uninstalling.
pub fn forget_all(paths: &Paths) {
    for name in load_json::<State>(&paths.state()).unwrap_or_default().exe_options.keys() {
        forget(paths, Path::new(name));
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A registry branch of our own, removed afterwards.
    pub(crate) struct TestKey(pub String);

    impl TestKey {
        pub(crate) fn new() -> Self {
            let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            TestKey(format!("Software\\FastrapTest-{}-{unique}", std::process::id()))
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(&self.0);
        }
    }

    fn setup(gpu: &str, no_fullscreen_optimizations: bool) -> Setup {
        Setup { gpu: gpu.into(), no_fullscreen_optimizations, ..Default::default() }
    }

    #[test]
    fn other_flags_stay_and_ours_leave() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let key = TestKey::new();
        let program = paths.versions().join("version-1").join(crate::deploy::PLAYER);
        let name = program.display().to_string();
        let (gpu, layers) = (format!("{}\\{GPU}", key.0), format!("{}\\{LAYERS}", key.0));

        apply(&paths, &key.0, &program, &setup("", false)).unwrap();
        assert!(!paths.state().exists() && CURRENT_USER.open(&key.0).is_err(), "defaults write nothing");

        write(&gpu, &name, "SwapEffectUpgradeEnable=1;GpuPreference=0;").unwrap();
        write(&layers, &name, "~ RUNASADMIN").unwrap();
        apply(&paths, &key.0, &program, &setup("fast", true)).unwrap();
        assert_eq!(read(&gpu, &name), "SwapEffectUpgradeEnable=1;GpuPreference=2;");
        assert_eq!(read(&layers, &name), format!("~ RUNASADMIN {NO_FSO}"));
        apply(&paths, &key.0, &program, &setup("saving", true)).unwrap();
        assert_eq!(read(&gpu, &name), "SwapEffectUpgradeEnable=1;GpuPreference=1;");

        apply(&paths, &key.0, &program, &setup("", false)).unwrap();
        assert_eq!(read(&gpu, &name), "SwapEffectUpgradeEnable=1;GpuPreference=0;");
        assert_eq!(read(&layers, &name), "~ RUNASADMIN");
        assert!(load_json::<State>(&paths.state()).unwrap().exe_options.is_empty());
    }

    #[test]
    fn values_we_made_are_removed_and_the_players_own_flag_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let key = TestKey::new();
        let program = dir.path().join(crate::deploy::PLAYER);
        let name = program.display().to_string();
        let (gpu, layers) = (format!("{}\\{GPU}", key.0), format!("{}\\{LAYERS}", key.0));

        apply(&paths, &key.0, &program, &setup("saving", true)).unwrap();
        assert_eq!((read(&gpu, &name), read(&layers, &name)), ("GpuPreference=1;".into(), format!("~ {NO_FSO}")));
        forget_all(&paths);
        assert!(CURRENT_USER.open(&gpu).unwrap().get_string(&name).is_err());
        assert!(CURRENT_USER.open(&layers).unwrap().get_string(&name).is_err());

        write(&layers, &name, &format!("~ {NO_FSO}")).unwrap();
        apply(&paths, &key.0, &program, &setup("", true)).unwrap();
        forget(&paths, &program);
        assert_eq!(read(&layers, &name), format!("~ {NO_FSO}"));
    }
}
