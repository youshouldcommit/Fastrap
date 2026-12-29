//! Roblox's own settings file. Only the named values change; everything else stays byte for byte.

use crate::{Context, Result, paths::write_atomic};
use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// One slider in Roblox's menu, but five values in its file.
const MOUSE: [&str; 5] = [
    "MouseSensitivity", "MouseSensitivityFirstPerson.X", "MouseSensitivityFirstPerson.Y", "MouseSensitivityThirdPerson.X", "MouseSensitivityThirdPerson.Y",
];

/// Byte range of a value such as `<int name="FramerateCap">480</int>`. `Name.X` is a part of a vector.
fn find(xml: &str, name: &str) -> Option<std::ops::Range<usize>> {
    let from = xml.find("class=\"UserGameSettings\"")?;
    let (name, part) = name.split_once('.').map_or((name, None), |(n, p)| (n, Some(p)));
    let key = format!(" name=\"{name}\">");
    let mut start = from + xml[from..].find(&key)? + key.len();
    if let Some(part) = part {
        let inside = &xml[start..start + xml[start..].find("</Vector2>")?];
        let tag = format!("<{part}>");
        start += inside.find(&tag)? + tag.len();
    }
    let end = start + xml[start..].find('<')?;
    xml[end..].starts_with("</").then_some(start..end)
}

pub fn read(xml: &str, name: &str) -> Option<String> {
    Some(xml[find(xml, name)?].to_string())
}

/// Applies `wanted`. Values Fastrap changed are put back once they are no longer asked for;
/// `restore` remembers what they were.
pub fn apply(xml: &str, wanted: &BTreeMap<String, String>, restore: &mut BTreeMap<String, String>) -> String {
    let mut all = wanted.clone();
    if let Some(mouse) = wanted.get(MOUSE[0]) {
        all.extend(MOUSE.map(|name| (name.to_string(), mouse.clone())));
    }
    let wanted = &all;
    let mut out = xml.to_string();
    let mut set = |name: &str, value: &str| {
        let clean: String = value.chars().filter(|c| c.is_ascii_alphanumeric() || ".-_".contains(*c)).collect();
        if let Some(range) = find(&out, name) {
            out.replace_range(range, &clean);
        }
    };
    let back: Vec<_> = restore.iter().filter(|(k, _)| !wanted.contains_key(*k)).map(|(k, v)| (k.clone(), v.clone())).collect();
    for (name, value) in back {
        set(&name, &value);
        restore.remove(&name);
    }
    for (name, value) in wanted {
        if let Some(old) = read(xml, name) {
            restore.entry(name.clone()).or_insert(old);
        }
        set(name, value);
    }
    out
}

/// Changes Roblox's settings file. `remember` stores the values to restore, and runs before
/// the file changes, so a crash in between cannot lose the player's own values. Without a
/// `lock` the file stays as read-only as it is.
pub fn apply_to(
    path: &Path,
    wanted: &BTreeMap<String, String>,
    restore: &BTreeMap<String, String>,
    lock: Option<bool>,
    remember: impl Fn(&BTreeMap<String, String>) -> Result<()>,
) -> Result<()> {
    // Roblox writes the file on its first run; before that there is nothing to change.
    let xml = match fs::read_to_string(path) {
        Ok(xml) => xml,
        Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::InvalidData) => return Ok(()),
        // Skipping it silently would let uninstall forget the values it still has to give back.
        Err(e) => return Err(e).context("Could not read Roblox's settings file. Close Roblox and try again"),
    };
    let mut after = restore.clone();
    let out = apply(&xml, wanted, &mut after);
    let locked = fs::metadata(path)?.permissions().readonly();
    let lock = lock.unwrap_or(locked);
    if out != xml {
        let mut both = after.clone();
        both.extend(restore.iter().map(|(k, v)| (k.clone(), v.clone())));
        remember(&both)?;
        set_locked(path, false)?;
        write_atomic(path, out.as_bytes())?;
    }
    if after != *restore {
        remember(&after)?;
    }
    if out != xml || locked != lock {
        set_locked(path, lock)?;
    }
    Ok(())
}

fn set_locked(path: &Path, locked: bool) -> Result<()> {
    let mut perms = fs::metadata(path)?.permissions();
    if perms.readonly() != locked {
        perms.set_readonly(locked);
        fs::set_permissions(path, perms)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "<roblox>\r\n<Item class=\"Other\"><Properties><int name=\"FramerateCap\">1</int></Properties></Item>\r\n<Item class=\"UserGameSettings\"><Properties>\r\n<int name=\"FramerateCap\">480</int>\r\n<float name=\"MasterVolume\">0.1</float>\r\n<Vector2 name=\"StartScreenSize\"><X>1</X></Vector2>\r\n</Properties></Item></roblox>";

    fn map(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
    }

    #[test]
    fn only_the_named_value_changes_and_comes_back() {
        let mut restore = BTreeMap::new();
        let out = apply(XML, &map(&[("FramerateCap", "240")]), &mut restore);
        assert_eq!(out, XML.replace(">480<", ">240<"));
        assert_eq!(restore, map(&[("FramerateCap", "480")]));
        let again = apply(&out, &map(&[("FramerateCap", "60")]), &mut restore);
        assert_eq!(restore, map(&[("FramerateCap", "480")]), "the player's own value is remembered, not ours");
        assert_eq!(apply(&again, &BTreeMap::new(), &mut restore), XML);
        assert!(restore.is_empty());
    }

    #[test]
    fn odd_values_cannot_break_the_file() {
        let mut restore = BTreeMap::new();
        let out = apply(XML, &map(&[("MasterVolume", "1</float><x>"), ("Missing", "1"), ("StartScreenSize", "9")]), &mut restore);
        assert_eq!(out, XML.replace(">0.1<", ">1floatx<"));
        assert_eq!(apply("", &map(&[("FramerateCap", "1")]), &mut restore), "");
    }

    #[test]
    fn mouse_speed_reaches_both_cameras() {
        let xml = "<Item class=\"UserGameSettings\"><float name=\"MouseSensitivity\">1</float><Vector2 name=\"MouseSensitivityFirstPerson\">\n<X>1</X>\n<Y>1</Y>\n</Vector2><Vector2 name=\"MouseSensitivityThirdPerson\"><X>1</X><Y>2</Y></Vector2></Item>";
        let mut restore = BTreeMap::new();
        let out = apply(xml, &map(&[("MouseSensitivity", "0.5")]), &mut restore);
        assert_eq!(out.matches(">0.5<").count(), 5);
        assert_eq!(apply(&out, &BTreeMap::new(), &mut restore), xml);
    }

    #[test]
    fn the_file_is_changed_only_after_the_old_values_are_safe() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.xml");
        fs::write(&path, XML).unwrap();
        let wanted = map(&[("FramerateCap", "240")]);
        assert!(apply_to(&path, &wanted, &BTreeMap::new(), None, |_| Err("disk full".into())).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), XML);

        let saved = std::cell::RefCell::new(BTreeMap::new());
        let keep = |values: &BTreeMap<String, String>| {
            *saved.borrow_mut() = values.clone();
            Ok(())
        };
        apply_to(&path, &wanted, &BTreeMap::new(), Some(true), keep).unwrap();
        assert!(fs::metadata(&path).unwrap().permissions().readonly());
        let restore = saved.borrow().clone();
        assert_eq!(restore, map(&[("FramerateCap", "480")]));
        apply_to(&path, &wanted, &restore, None, keep).unwrap();
        assert!(fs::metadata(&path).unwrap().permissions().readonly(), "a lock nobody mentioned stays");
        apply_to(&path, &BTreeMap::new(), &restore, Some(false), keep).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), XML);
        assert!(saved.borrow().is_empty() && !fs::metadata(&path).unwrap().permissions().readonly());
    }
}
