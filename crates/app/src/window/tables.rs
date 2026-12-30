//! Edits to the lists with editors of their own: flags, helper programs and mod packs.

use fastrap_core::config::{Config, HelperApp, ModChoice};
use fastrap_core::flags::{self, Allowlist};
use fastrap_core::lang::{plain, tr};
use fastrap_core::mods::Pack;
use fastrap_core::settings::NAMED_FLAGS;
use fastrap_core::{Error, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub struct FlagRow<'a> {
    pub name: &'a str,
    pub value: Option<&'a str>,
    pub title: String,
    pub help: String,
    pub allowed: bool,
    pub named: bool,
}

pub fn flag_rows<'a>(config: &'a Config, allow: &'a Allowlist, filter: &str, saved: bool) -> Vec<FlagRow<'a>> {
    let filter = plain(filter);
    let row = |name: &'a str| {
        let allowed = allow.allows(name);
        let value = config.setup.flags.get(name).map(String::as_str);
        let description = flags::description(name);
        let title = description.map_or_else(String::new, |d| tr(d.title));
        let help = match description {
            Some(d) if allowed => tr(d.help),
            None if allowed => tr("Fastrap has no description for this flag yet."),
            _ => String::new(),
        };
        if !filter.trim().is_empty() {
            let mut search = format!("{name} {} {title} {help}", value.unwrap_or_default());
            if let Some(d) = description {
                search.push_str(&format!(" {} {} {}", d.title, d.help, d.keywords()));
            }
            let search = plain(&search);
            if !filter.split_whitespace().all(|word| search.contains(word)) {
                return None;
            }
        }
        Some(FlagRow { name, value, title, help, allowed, named: NAMED_FLAGS.contains(&name) })
    };
    if saved {
        return config.setup.flags.keys().filter_map(|name| row(name)).collect();
    }
    let known = flags::CATALOG.iter().map(|flag| flag.name).filter(|name| allow.allows(name));
    let new = allow.names().iter().map(String::as_str).filter(|name| flags::description(name).is_none());
    known.chain(new).filter_map(row).collect()
}

pub fn ignored(config: &Config, allow: &Allowlist) -> usize {
    config.setup.flags.keys().filter(|f| !allow.allows(f)).count()
}

pub fn set_flag(config: &mut Config, name: &str, value: &str) {
    if let Some(v) = config.setup.flags.get_mut(name) {
        *v = value.trim().into();
    }
}

pub fn add_flag(config: &mut Config, name: &str, value: &str) -> Result<()> {
    let (name, value) = (name.trim(), value.trim());
    if !flags::is_flag_name(name) {
        return Err(Error("A flag name starts with FFlag, DFFlag, FInt, DFInt, FString or FLog and has only letters, numbers and underscores.".into()));
    }
    if value.is_empty() {
        return Err(Error("Give the flag a value, such as True or 240.".into()));
    }
    if config.setup.flags.contains_key(name) {
        return Err(Error(format!("{name} is already in the list. Change its value there.")));
    }
    config.setup.flags.insert(name.into(), value.into());
    Ok(())
}

/// Adds pasted JSON, replacing values of flags already listed. Returns how many came in.
pub fn paste_flags(config: &mut Config, text: &str) -> Result<usize> {
    let new = flags::parse_pasted(text)?;
    if new.is_empty() {
        return Err(Error("There are no FastFlags in that text.".into()));
    }
    let n = new.len();
    config.setup.flags.extend(new);
    Ok(n)
}

pub fn remove_ignored(config: &mut Config, allow: &Allowlist) {
    config.setup.flags.retain(|name, _| allow.allows(name));
}

pub fn flags_json(config: &Config) -> String {
    let all: BTreeMap<_, _> = config.setup.flags.iter().collect();
    serde_json::to_string_pretty(&all).unwrap_or_default()
}

pub fn move_item<T>(list: &mut Vec<T>, from: usize, steps: isize) {
    if from >= list.len() {
        return;
    }
    let to = from.saturating_add_signed(steps).min(list.len() - 1);
    let item = list.remove(from);
    list.insert(to, item);
}

pub fn new_app(path: PathBuf) -> HelperApp {
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    HelperApp { name, path, ..Default::default() }
}

/// The packs as the player ordered them, then the ones found on disk that are not listed
/// yet, switched off.
pub fn packs(chosen: &[ModChoice], disk: &[Pack]) -> Vec<ModChoice> {
    let mut all: Vec<ModChoice> = chosen.iter().filter(|c| disk.iter().any(|p| p.name == c.name)).cloned().collect();
    all.extend(disk.iter().filter(|p| !chosen.iter().any(|c| c.name == p.name)).map(|p| ModChoice { name: p.name.clone(), on: false }));
    all
}

/// For each switched-on pack, a sentence about later packs that change the same files.
pub fn clashes(order: &[ModChoice], files: &BTreeMap<String, BTreeSet<String>>) -> BTreeMap<String, String> {
    let on: Vec<&str> = order.iter().filter(|c| c.on).map(|c| c.name.as_str()).collect();
    let mut out = BTreeMap::new();
    for (i, name) in on.iter().enumerate() {
        let Some(mine) = files.get(*name) else { continue };
        // The last pack that shares a file is the one that wins it.
        for other in on[i + 1..].iter().rev() {
            let shared = files.get(*other).map_or(0, |f| mine.intersection(f).count());
            if shared > 0 {
                let what = if shared == 1 { "1 file".to_string() } else { format!("{shared} files") };
                out.insert(name.to_string(), format!("{other} also changes {what}, and wins"));
                break;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flags_are_added_pasted_and_pruned() {
        let mut c = Config::default();
        let allow = Allowlist::default();
        assert!(add_flag(&mut c, "nope", "1").is_err());
        assert!(add_flag(&mut c, "FFlagX", "").is_err());
        add_flag(&mut c, "FFlagDebugSkyGray", "True").unwrap();
        assert!(add_flag(&mut c, "FFlagDebugSkyGray", "False").is_err());
        assert_eq!(paste_flags(&mut c, "\"FFlagY\": true, \"DFIntZ\": 3").unwrap(), 2);
        assert!(paste_flags(&mut c, "junk").is_err());
        assert_eq!(ignored(&c, &allow), 2);
        let rows = flag_rows(&c, &allow, "sky", true);
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].name, rows[0].value, rows[0].allowed, rows[0].named), ("FFlagDebugSkyGray", Some("True"), true, true));
        set_flag(&mut c, "FFlagY", " false ");
        assert_eq!(c.setup.flags["FFlagY"], "false");
        remove_ignored(&mut c, &allow);
        assert_eq!(c.setup.flags.len(), 1);
        assert!(flags_json(&c).contains("\"FFlagDebugSkyGray\": \"True\""));
    }

    #[test]
    fn browse_searches_effects_and_saved_search_includes_ignored_flags() {
        let mut c = Config::default();
        let allow = Allowlist::default();
        assert_eq!(flag_rows(&c, &allow, "", false).len(), 18);
        assert!(flag_rows(&c, &allow, "", true).is_empty());
        add_flag(&mut c, "FFlagCustom", "True").unwrap();
        add_flag(&mut c, "FFlagDebugSkyGray", "False").unwrap();
        for term in ["Skybox", "gray  PLAIN", "  fflagdebugskygray  "] {
            let results = flag_rows(&c, &allow, term, false);
            assert_eq!(results.len(), 1);
            assert_eq!(results[0].value, Some("False"));
            assert!(!results[0].help.is_empty());
        }
        for term in ["jagged", "anti aliasing", "MSAA"] {
            assert_eq!(flag_rows(&c, &allow, term, false)[0].name, "FIntDebugForceMSAASamples");
        }
        assert!(flag_rows(&c, &allow, "FFlagCustom", false).is_empty());
        let saved = flag_rows(&c, &allow, "FFlagCustom", true);
        assert_eq!(saved.len(), 1);
        assert!(!saved[0].allowed);
    }

    #[test]
    fn moving_stays_inside_the_list() {
        let mut list = vec![1, 2, 3];
        move_item(&mut list, 0, 5);
        assert_eq!(list, [2, 3, 1]);
        move_item(&mut list, 2, -1);
        assert_eq!(list, [2, 1, 3]);
        move_item(&mut list, 9, 1);
        move_item(&mut list, 0, -4);
        assert_eq!(list, [2, 1, 3]);
    }

    #[test]
    fn packs_on_disk_join_the_list_switched_off() {
        let disk = [Pack { name: "a".into(), files: 1, bytes: 1 }, Pack { name: "b".into(), files: 1, bytes: 1 }];
        let chosen = [ModChoice { name: "b".into(), on: true }, ModChoice { name: "gone".into(), on: true }];
        assert_eq!(packs(&chosen, &disk), [ModChoice { name: "b".into(), on: true }, ModChoice { name: "a".into(), on: false }]);
    }

    #[test]
    fn clashing_packs_say_who_wins() {
        let order = ["a", "b"].map(|n| ModChoice { name: n.into(), on: true });
        let files = BTreeMap::from([("a".into(), BTreeSet::from(["x".to_string()])), ("b".into(), BTreeSet::from(["x".to_string()]))]);
        let found = clashes(&order, &files);
        assert_eq!(found["a"], "b also changes 1 file, and wins");
        assert!(!found.contains_key("b"));
    }
}
