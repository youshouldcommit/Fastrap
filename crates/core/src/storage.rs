//! Roblox's app storage, `LocalStorage/appStorage.json`, and its own start-with-Windows entry.
//!
//! Only the values named here change; the rest of the file stays byte for byte. No user id
//! or anything else in the file is read, used or stored.

use crate::config::{Setup, load_json};
use crate::deploy::{State, update_state};
use crate::paths::{Paths, write_atomic};
use crate::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::{Path, PathBuf};
use windows_registry::CURRENT_USER;

/// Where Windows keeps these settings, below `HKCU`. Tests pass a key of their own.
pub const REGISTRY: &str = "Software";

const RUN: &str = "Microsoft\\Windows\\CurrentVersion\\Run";
/// The name of Roblox's own entry in that list.
const RUN_NAME: &str = "RobloxPlayerBeta";
const AT_STARTUP: &str = "LaunchAtStartup";
const TO_TRAY: &str = "MinimizeToTray";
const TRAY_ASKED: &str = "SystemTrayModalShown";
const THEME: &str = "AuthenticatedTheme";
/// A JSON object in a string, one theme for each account that used this PC.
const DEVICE_THEMES: &str = "DeviceLevelTheme";
const USER: &str = "UserId";

/// The player's own values from before Fastrap changed them.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Key to its value as written in the file. `None` when the key was not there.
    values: BTreeMap<String, Option<String>>,
    /// The themes inside `DeviceLevelTheme`, in their order. The accounts they belong to
    /// are deliberately not kept.
    themes: Vec<String>,
    /// Roblox's start-with-Windows command.
    run: Option<String>,
}

/// Brings app storage in line with the setup. With both settings left alone this reads
/// nothing and writes nothing, unless there is something to put back.
pub fn apply(paths: &Paths, registry: &str, setup: &Setup) -> Result<()> {
    let theme = match setup.app_theme.as_str() {
        "dark" => Some("dark"),
        "light" => Some("light"),
        _ => None,
    };
    let background = setup.background_app;
    let mut kept = load_json::<State>(&paths.state())?.storage;
    if background.is_none() && theme.is_none() && kept == Kept::default() {
        return Ok(());
    }
    let start = kept.clone();
    let file = app_storage(paths);
    // Roblox makes the file itself. A missing or damaged one is left for Roblox to sort out.
    let text = match fs::read_to_string(&file) {
        Ok(text) => Some(text).filter(|t| members(t).is_some()),
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => None,
        Err(e) => return Err(e).context("Could not read Roblox's app settings. Close Roblox and try again"),
    };
    let changed = text.as_ref().map(|text| edit(text, background, theme, &mut kept));
    let run = run_entry(registry, background, &mut kept);

    // Remembered before anything changes, so a crash cannot lose the player's own values.
    let mut both = kept.clone();
    both.values.extend(start.values.clone());
    if both.themes.is_empty() {
        both.themes.clone_from(&start.themes);
    }
    both.run = both.run.or_else(|| start.run.clone());
    if both != start {
        update_state(paths, |s| s.storage = both.clone())?;
    }
    if let (Some(old), Some(new)) = (&text, &changed)
        && old != new
    {
        write(&file, new)?;
    }
    run.write(registry)?;
    if kept != both {
        update_state(paths, |s| s.storage = kept)?;
    }
    Ok(())
}

/// Whether nobody is signed in to the Roblox app, going by its own settings. The login itself
/// is somewhere else and is never read.
pub fn signed_out(paths: &Paths) -> bool {
    match fs::read_to_string(app_storage(paths)) {
        Ok(text) => value(&text, USER).is_none_or(|id| matches!(id.trim_matches('"'), "" | "-1" | "0" | "null")),
        Err(e) => e.kind() == ErrorKind::NotFound,
    }
}

fn app_storage(paths: &Paths) -> PathBuf {
    paths.roblox.join("LocalStorage").join("appStorage.json")
}

fn write(file: &Path, text: &str) -> Result<()> {
    write_atomic(file, text.as_bytes()).context("Could not change Roblox's app settings. Close Roblox and try again")
}

fn edit(original: &str, background: Option<bool>, theme: Option<&str>, kept: &mut Kept) -> String {
    let mut text = original.to_string();
    let quoted = |v: &str| Value::String(v.into()).to_string();
    let on = background.map(|on| quoted(if on { "true" } else { "false" }));
    let keys = [
        (AT_STARTUP, on.clone()),
        (TO_TRAY, on.clone()),
        (TRAY_ASKED, on.map(|_| quoted("true"))),
        (THEME, theme.map(quoted)),
    ];
    for (key, wanted) in keys {
        let current = value(&text, key).map(str::to_string);
        match wanted {
            Some(wanted) => {
                if current.as_deref() != Some(wanted.as_str()) {
                    kept.values.entry(key.into()).or_insert(current);
                    text = set(&text, key, Some(&wanted));
                }
            }
            None => {
                if let Some(old) = kept.values.remove(key) {
                    text = set(&text, key, old.as_deref());
                }
            }
        }
    }

    // The accounts are only the names of the entries; nothing looks at them.
    let themes = value(&text, DEVICE_THEMES)
        .and_then(|raw| serde_json::from_str::<String>(raw).ok())
        .filter(|inner| members(inner).is_some_and(|m| !m.is_empty()));
    let Some(mut inner) = themes else {
        if theme.is_none() {
            kept.themes.clear();
        }
        return text;
    };
    let before = inner.clone();
    let count = members(&inner).map_or(0, |m| m.len());
    let olds: Vec<String> = (0..count).filter_map(|i| members(&inner)?.get(i).map(|m| inner[m.value.clone()].to_string())).collect();
    let new: Vec<Option<String>> = match theme {
        Some(theme) => {
            let wanted = quoted(theme);
            if olds.iter().all(|old| *old == wanted) {
                return text;
            }
            if kept.themes.is_empty() {
                kept.themes.clone_from(&olds);
            }
            vec![Some(wanted); count]
        }
        None => {
            if kept.themes.is_empty() {
                return text;
            }
            let old = std::mem::take(&mut kept.themes);
            (0..count).map(|i| old.get(i).or(old.last()).cloned()).collect()
        }
    };
    for (index, new) in new.into_iter().enumerate().rev() {
        if let (Some(new), Some(member)) = (new, members(&inner).and_then(|m| m.into_iter().nth(index))) {
            inner.replace_range(member.value, &new);
        }
    }
    if inner != before {
        text = set(&text, DEVICE_THEMES, Some(&quoted(&inner)));
    }
    text
}

struct Member {
    key: String,
    /// From the opening quote of the key to the end of the value.
    whole: Range<usize>,
    value: Range<usize>,
}

/// The members of the JSON object in `text`, with where each one sits. `None` when the
/// text is not one JSON object.
fn members(text: &str) -> Option<Vec<Member>> {
    let body = text.trim_start_matches('\u{feff}');
    if !serde_json::from_str::<Value>(body).ok()?.is_object() {
        return None;
    }
    let bytes = text.as_bytes();
    let skip = |mut at: usize, also: u8| {
        while bytes.get(at).is_some_and(|b| b.is_ascii_whitespace() || *b == also) {
            at += 1;
        }
        at
    };
    // The text is known to be valid JSON, so these only have to find where things end.
    let string_end = |mut at: usize| {
        at += 1;
        while let Some(b) = bytes.get(at) {
            match b {
                b'\\' => at += 2,
                b'"' => return at + 1,
                _ => at += 1,
            }
        }
        bytes.len()
    };
    let value_end = |mut at: usize| {
        let mut depth = 0;
        while let Some(&b) = bytes.get(at) {
            match b {
                b'"' => {
                    at = string_end(at);
                    if depth == 0 {
                        return at;
                    }
                    continue;
                }
                b'{' | b'[' => depth += 1,
                b'}' | b']' if depth == 0 => return at,
                b'}' | b']' => {
                    depth -= 1;
                    if depth == 0 {
                        return at + 1;
                    }
                }
                b',' if depth == 0 => return at,
                b if depth == 0 && b.is_ascii_whitespace() => return at,
                _ => {}
            }
            at += 1;
        }
        at
    };
    let mut found = Vec::new();
    let mut at = skip(text.find('{')? + 1, b',');
    while bytes.get(at) == Some(&b'"') {
        let start = at;
        let key_end = string_end(at);
        let key = serde_json::from_str(text.get(start..key_end)?).ok()?;
        let value = skip(key_end, b':');
        let end = value_end(value);
        found.push(Member { key, whole: start..end, value: value..end });
        at = skip(end, b',');
    }
    Some(found)
}

/// A value as written in the file.
fn value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    let member = members(text)?.into_iter().rev().find(|m| m.key == key)?;
    text.get(member.value)
}

/// The text with `key` holding `raw`, or without the key. Nothing else moves.
fn set(text: &str, key: &str, raw: Option<&str>) -> String {
    let mut out = text.to_string();
    let Some(all) = members(text) else { return out };
    let found = all.iter().rposition(|m| m.key == key);
    match (found.and_then(|i| all.get(i).map(|m| (i, m))), raw) {
        (Some((_, member)), Some(raw)) => out.replace_range(member.value.clone(), raw),
        (Some((i, member)), None) => {
            // Take the comma with it: the one before, or the one after for the first member.
            let range = match (i.checked_sub(1).and_then(|p| all.get(p)), all.get(i + 1)) {
                (Some(before), _) => before.whole.end..member.whole.end,
                (None, Some(after)) => member.whole.start..after.whole.start,
                (None, None) => member.whole.clone(),
            };
            out.replace_range(range, "");
        }
        (None, Some(raw)) => {
            let pair = format!("{}:{raw}", Value::String(key.into()));
            match all.last() {
                Some(last) => out.insert_str(last.whole.end, &format!(",{pair}")),
                None => {
                    if let Some(open) = out.find('{') {
                        out.insert_str(open + 1, &pair);
                    }
                }
            }
        }
        (None, None) => {}
    }
    out
}

/// What to do with Roblox's start-with-Windows entry.
enum Run {
    Leave,
    Remove,
    Add(String),
}

impl Run {
    fn write(self, registry: &str) -> Result<()> {
        let path = format!("{registry}\\{RUN}");
        let done = match self {
            Run::Leave => Ok(()),
            Run::Remove => CURRENT_USER.options().read().write().open(&path).and_then(|k| k.remove_value(RUN_NAME)),
            Run::Add(command) => CURRENT_USER.create(&path).and_then(|k| k.set_string(RUN_NAME, &command)),
        };
        done.context("Could not change whether Roblox starts with Windows")
    }
}

/// Whether a startup command runs Roblox's player.
fn is_roblox(command: &str) -> bool {
    program(command).rsplit(['\\', '/']).next().is_some_and(|name| name.eq_ignore_ascii_case(crate::deploy::PLAYER))
}

fn program(command: &str) -> &str {
    match command.strip_prefix('"') {
        Some(rest) => rest.split('"').next().unwrap_or(rest),
        None => command.split(" --").next().unwrap_or(command),
    }
}

/// Removes Roblox's startup entry when it opens a copy in Fastrap's folder, because that copy is
/// going away. Any other Roblox writes its own entry the next time it runs.
pub fn forget_startup(paths: &Paths, registry: &str) {
    let Ok(run) = CURRENT_USER.options().read().write().open(format!("{registry}\\{RUN}")) else { return };
    let ours = |command: &str| {
        let folder = paths.versions();
        is_roblox(command) && program(command).to_lowercase().starts_with(&format!("{}\\", folder.display()).to_lowercase())
    };
    if run.get_string(RUN_NAME).is_ok_and(|command| ours(&command)) {
        let _ = run.remove_value(RUN_NAME);
    }
}

fn run_entry(registry: &str, background: Option<bool>, kept: &mut Kept) -> Run {
    let current = || CURRENT_USER.open(format!("{registry}\\{RUN}")).ok()?.get_string(RUN_NAME).ok();
    match background {
        Some(false) => match current().filter(|c| is_roblox(c)) {
            Some(entry) => {
                kept.run.get_or_insert(entry);
                Run::Remove
            }
            None => Run::Leave,
        },
        // Roblox writes the entry itself once it is allowed to.
        Some(true) => {
            kept.run = None;
            Run::Leave
        }
        None => match kept.run.take() {
            // Only if it still points somewhere, and Roblox has not written one since.
            Some(old) if current().is_none() && Path::new(program(&old)).is_file() => Run::Add(old),
            _ => Run::Leave,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exe_options::tests::TestKey;

    // Escapes, an unknown nested value and odd spacing must all survive.
    const FILE: &str = r#"{"UserId":"1234","Junk":{"a":[1,"}",2.50]},  "Path":"C:\/x\u0041", "MinimizeToTray":"true","DeviceLevelTheme":"{\"111\":\"light\",\"222\":\"dark\"}"}"#;

    fn setup(background_app: Option<bool>, theme: &str) -> Setup {
        Setup { background_app, app_theme: theme.into(), ..Default::default() }
    }

    fn roblox(text: &str) -> (tempfile::TempDir, Paths, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let file = paths.roblox.join("LocalStorage/appStorage.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, text).unwrap();
        (dir, paths, file)
    }

    #[test]
    fn only_the_named_values_change_and_all_come_back() {
        let (_dir, paths, file) = roblox(FILE);
        let key = TestKey::new();
        apply(&paths, &key.0, &setup(Some(false), "dark")).unwrap();
        let out = fs::read_to_string(&file).unwrap();
        let expected = FILE
            .replace(r#""MinimizeToTray":"true""#, r#""MinimizeToTray":"false""#)
            .replace(r#"\"light\""#, r#"\"dark\""#)
            .replace(r#"\"}"}"#, r#"\"}","LaunchAtStartup":"false","SystemTrayModalShown":"true","AuthenticatedTheme":"dark"}"#);
        assert_eq!(out, expected);
        let kept = fs::read_to_string(paths.state()).unwrap();
        assert!(!kept.contains("111") && !kept.contains("222") && !kept.contains("1234"), "no account is stored");

        apply(&paths, &key.0, &setup(Some(false), "dark")).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
        apply(&paths, &key.0, &setup(None, "")).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), FILE);
        assert_eq!(load_json::<State>(&paths.state()).unwrap().storage, Kept::default());
    }

    #[test]
    fn defaults_touch_nothing_and_damaged_files_are_left_alone() {
        let (_dir, paths, file) = roblox(FILE);
        let key = TestKey::new();
        apply(&paths, &key.0, &setup(None, "")).unwrap();
        assert!(!paths.state().exists());
        for junk in ["", "[1]", "{\"a\":", "\0\0"] {
            fs::write(&file, junk).unwrap();
            apply(&paths, &key.0, &setup(Some(true), "light")).unwrap();
            assert_eq!(fs::read_to_string(&file).unwrap(), junk);
        }
        fs::remove_file(&file).unwrap();
        apply(&paths, &key.0, &setup(Some(true), "light")).unwrap();
        assert!(!file.exists());
    }

    #[test]
    fn an_empty_object_gets_the_keys_and_loses_them_again() {
        let (_dir, paths, file) = roblox("\u{feff}{}");
        let key = TestKey::new();
        apply(&paths, &key.0, &setup(Some(true), "")).unwrap();
        let out = fs::read_to_string(&file).unwrap();
        assert_eq!(out, "\u{feff}{\"LaunchAtStartup\":\"true\",\"MinimizeToTray\":\"true\",\"SystemTrayModalShown\":\"true\"}");
        apply(&paths, &key.0, &setup(None, "")).unwrap();
        assert_eq!(fs::read_to_string(&file).unwrap(), "\u{feff}{}");
    }

    #[test]
    fn signed_out_is_told_from_robloxs_own_settings() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        assert!(signed_out(&paths), "Roblox has never run");
        let file = app_storage(&paths);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        for (text, expected) in [
            (r#"{"UserId":"-1"}"#, true),
            (r#"{"UserId":""}"#, true),
            (r#"{"Other":"1"}"#, true),
            (r#"{"UserId":"1234"}"#, false),
        ] {
            fs::write(&file, text).unwrap();
            assert_eq!(signed_out(&paths), expected, "{text}");
        }
    }

    #[test]
    fn only_robloxs_own_startup_entry_is_removed() {
        let (dir, paths, _file) = roblox("{}");
        let key = TestKey::new();
        let run = format!("{}\\{RUN}", key.0);
        let read = || CURRENT_USER.open(&run).ok().and_then(|k| k.get_string(RUN_NAME).ok());

        let other = "\"C:\\Tools\\other.exe\" --for RobloxPlayerBeta.exe";
        CURRENT_USER.create(&run).unwrap().set_string(RUN_NAME, other).unwrap();
        apply(&paths, &key.0, &setup(Some(false), "")).unwrap();
        assert_eq!(read().as_deref(), Some(other));

        let player = dir.path().join(crate::deploy::PLAYER);
        fs::write(&player, "x").unwrap();
        let ours = format!("\"{}\" --launch-to-tray", player.display());
        CURRENT_USER.create(&run).unwrap().set_string(RUN_NAME, &ours).unwrap();
        apply(&paths, &key.0, &setup(Some(false), "")).unwrap();
        assert_eq!(read(), None);
        apply(&paths, &key.0, &setup(None, "")).unwrap();
        assert_eq!(read(), Some(ours));
    }

    #[test]
    fn uninstalling_forgets_only_a_startup_entry_into_our_folder() {
        let (dir, paths, _file) = roblox("{}");
        let key = TestKey::new();
        forget_startup(&paths, &key.0);
        let run = CURRENT_USER.create(format!("{}\\{RUN}", key.0)).unwrap();
        let entry = |folder: &Path| format!("\"{}\" --launch-to-tray", folder.join("version-1").join(crate::deploy::PLAYER).display());

        let other = entry(&dir.path().join("Elsewhere"));
        run.set_string(RUN_NAME, &other).unwrap();
        forget_startup(&paths, &key.0);
        assert_eq!(run.get_string(RUN_NAME).ok(), Some(other));

        run.set_string(RUN_NAME, entry(&paths.versions()).to_uppercase()).unwrap();
        forget_startup(&paths, &key.0);
        assert!(run.get_string(RUN_NAME).is_err());
    }
}
