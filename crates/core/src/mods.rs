//! Mod packs: folders in `mods/` laid out like the Roblox folder.

use crate::config::ModChoice;
use crate::overlay::{Files, Source, slashed, writable};
use crate::paths::{Paths, safe_relative, walk};
use crate::{Context, Error, Result, flags, system};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    pub name: String,
    pub files: usize,
    pub bytes: u64,
}

const ROOTS: [&str; 5] = ["content", "PlatformContent", "ExtraContent", "ClientSettings", "shaders"];
const MAX_BYTES: u64 = 2 * 1024 * 1024 * 1024;
const MAX_ENTRIES: usize = 50_000;
/// Marks a pack that is still being copied.
const PARTIAL: &str = ".adding-";

/// The files of a pack that Fastrap uses, relative to the pack.
fn usable(dir: &Path) -> Vec<PathBuf> {
    walk(dir)
        .into_iter()
        .filter(|rel| {
            let name = rel.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
            let junk = name.starts_with("readme") || name == "thumbs.db" || name == "desktop.ini" || name.ends_with(".lock");
            !junk && !slashed(rel).eq_ignore_ascii_case(flags::FILE)
        })
        .collect()
}

fn pack(dir: &Path, name: String) -> Pack {
    let files = usable(dir);
    let bytes = files.iter().filter_map(|f| fs::metadata(dir.join(f)).ok()).map(|m| m.len()).sum();
    Pack { name, files: files.len(), bytes }
}

/// Removes copies left behind by a Fastrap that ended while adding a pack.
fn clear_partial(mods: &Path) {
    for entry in fs::read_dir(mods).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|n| n.strip_prefix(PARTIAL)).filter(|p| p.bytes().all(|b| b.is_ascii_digit()));
        let gone = pid.and_then(|p| p.parse().ok()).is_some_and(|pid| !system::is_running(pid));
        if gone && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

pub fn list(paths: &Paths) -> Vec<Pack> {
    clear_partial(&paths.mods());
    let mut all: Vec<Pack> = fs::read_dir(paths.mods())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((e.path(), e.file_name().into_string().ok()?)))
        .filter(|(_, name)| !name.starts_with('.'))
        .map(|(dir, name)| pack(&dir, name))
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

/// Goes down through wrapper folders to the one laid out like Roblox.
fn root(mut dir: PathBuf) -> Result<PathBuf> {
    for _ in 0..16 {
        let folders: Vec<_> = fs::read_dir(&dir)?
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && e.file_name() != "__MACOSX")
            .collect();
        if folders.iter().any(|e| ROOTS.iter().any(|r| e.file_name().eq_ignore_ascii_case(r))) {
            return Ok(dir);
        }
        match folders.as_slice() {
            [only] => dir = only.path(),
            _ => break,
        }
    }
    Err("This does not look like a mod pack. It should contain a content, PlatformContent, ExtraContent or shaders folder".into())
}

struct Budget {
    entries: usize,
    bytes: u64,
}

impl Budget {
    fn entry(&mut self) -> Result<()> {
        self.entries = self.entries.checked_sub(1).ok_or("This pack has too many files to be a mod pack")?;
        Ok(())
    }

    /// Counts what is really written, because a zip can lie about its sizes.
    fn write(&mut self, from: impl Read, to: &Path) -> Result<()> {
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir)?;
        }
        let mut file = File::create(to)?;
        let copied = io::copy(&mut from.take(self.bytes + 1), &mut file)?;
        self.bytes = self.bytes.checked_sub(copied).ok_or("This pack is larger than 2 GB")?;
        Ok(())
    }
}

fn unzip(source: &Path, into: &Path, budget: &mut Budget) -> Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(source)?).context("Could not read the zip")?;
    for index in 0..archive.len() {
        budget.entry()?;
        let entry = archive.by_index(index).context("Could not read the zip")?;
        let name = entry.name().context("Could not read the zip")?.into_owned();
        // Entries that point outside the pack are left out.
        let Some(rel) = safe_relative(&name) else { continue };
        if name.ends_with(['/', '\\']) {
            fs::create_dir_all(into.join(rel))?;
        } else {
            budget.write(entry, &into.join(rel))?;
        }
    }
    Ok(())
}

fn copy_folder(source: &Path, into: &Path, budget: &mut Budget) -> Result<()> {
    // Listed before copying, so a pack that contains the destination cannot copy itself forever.
    for rel in walk(source) {
        budget.entry()?;
        let to = into.join(&rel);
        budget.write(File::open(source.join(&rel))?, &to)?;
        writable(&to);
    }
    Ok(())
}

fn free_name(mods: &Path, wanted: &str) -> (String, PathBuf) {
    let wanted = wanted.trim().trim_matches('.').trim();
    let base = if wanted.is_empty() { "Mod pack" } else { wanted };
    let mut name = base.to_string();
    let mut number = 1;
    while mods.join(&name).exists() {
        number += 1;
        name = format!("{base} {number}");
    }
    let path = mods.join(&name);
    (name, path)
}

/// Copies a folder or `.zip` into `mods/`. Finds the real root when the pack is wrapped in extra folders.
pub fn add(paths: &Paths, source: &Path) -> Result<Pack> {
    let zipped = source.is_file() && source.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    if !zipped && !source.is_dir() {
        return Err("Pick a folder or a .zip file".into());
    }
    let mods = paths.mods();
    fs::create_dir_all(&mods).context("Could not create the mods folder")?;
    clear_partial(&mods);
    let temp = mods.join(format!("{PARTIAL}{}", std::process::id()));
    let _ = fs::remove_dir_all(&temp);

    let added = (|| {
        let mut budget = Budget { entries: MAX_ENTRIES, bytes: MAX_BYTES };
        let found = if zipped {
            unzip(source, &temp, &mut budget)?;
            root(temp.clone())?
        } else {
            let inner = root(source.to_path_buf())?;
            copy_folder(&inner, &temp, &mut budget)?;
            temp.clone()
        };
        if usable(&found).is_empty() {
            return Err(Error("This pack has no files Fastrap can use. FastFlags are set on the flags page".into()));
        }
        let label = if zipped { source.file_stem() } else { source.file_name() };
        let (name, to) = free_name(&mods, &label.unwrap_or_default().to_string_lossy());
        fs::rename(&found, &to).context("Could not move the pack into place")?;
        Ok(pack(&to, name))
    })();
    let _ = fs::remove_dir_all(&temp);
    added.map_err(|e| Error(format!("Could not add the mod pack. {e}")))
}

/// The folder of a pack, only if `name` is a plain folder name. Names can arrive in shared setups.
fn folder(paths: &Paths, name: &str) -> Option<PathBuf> {
    let plain = !name.starts_with('.') && !name.contains(['/', '\\']) && safe_relative(name).is_some_and(|p| p.as_os_str() == name);
    plain.then(|| paths.mods().join(name))
}

pub fn remove(paths: &Paths, name: &str) -> Result<()> {
    let dir = folder(paths, name).ok_or("That is not the name of a mod pack")?;
    fs::remove_dir_all(dir).context(format!("Could not remove {name}"))
}

/// Folders of the packs that are switched on, in the order they are applied.
pub(crate) fn enabled_folders(paths: &Paths, packs: &[ModChoice]) -> Vec<PathBuf> {
    packs.iter().filter(|p| p.on).filter_map(|p| folder(paths, &p.name)).collect()
}

/// Files of every pack that is switched on. Later packs win.
pub fn files(paths: &Paths, packs: &[ModChoice]) -> Files {
    let mut found: BTreeMap<String, (String, Source)> = BTreeMap::new();
    for dir in enabled_folders(paths, packs) {
        for file in usable(&dir) {
            let rel = slashed(&file);
            found.insert(rel.to_lowercase(), (rel, Source::File(dir.join(file))));
        }
    }
    found.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn put(path: &Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn zipped(path: &Path, entries: &[(&str, &str)]) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        for (name, text) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn a_wrapped_folder_is_unwrapped_and_names_do_not_clash() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let source = dir.path().join("Cool pack");
        put(&source.join("download/inner/Content/a.png"), "a");
        put(&source.join("download/inner/ClientSettings/ClientAppSettings.json"), "{}");
        put(&source.join("download/inner/Content/README.txt"), "no");
        put(&source.join("download/inner/Content/Thumbs.db"), "no");
        let first = add(&paths, &source).unwrap();
        assert_eq!(first, Pack { name: "Cool pack".into(), files: 1, bytes: 1 });
        assert_eq!(add(&paths, &source).unwrap().name, "Cool pack 2");
        assert_eq!(add(&paths, &source).unwrap().name, "Cool pack 3");
        assert_eq!(list(&paths).len(), 3);
        let on = [("Cool pack", true), ("Cool pack 2", true), ("Cool pack 3", false)].map(|(name, on)| ModChoice { name: name.into(), on });
        let all = files(&paths, &on);
        assert_eq!(all.keys().collect::<Vec<_>>(), ["Content/a.png"]);
        assert_eq!(all["Content/a.png"], Source::File(paths.mods().join("Cool pack 2").join("Content").join("a.png")), "later wins");
    }

    #[test]
    fn a_wrapped_zip_is_unwrapped() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let source = dir.path().join("Sky.zip");
        zipped(&source, &[("wrap/wrap2/PlatformContent/pc/x.tex", "tex"), ("wrap/readme.md", "hi")]);
        let pack = add(&paths, &source).unwrap();
        assert_eq!((pack.name.as_str(), pack.files), ("Sky", 1));
        assert!(paths.mods().join("Sky/PlatformContent/pc/x.tex").is_file());
        assert_eq!(fs::read_dir(paths.mods()).unwrap().count(), 1, "no temporary folder left");
    }

    #[test]
    fn zip_entries_cannot_leave_the_pack() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let source = dir.path().join("evil.zip");
        zipped(&source, &[("content/ok.png", "ok"), ("../escaped.txt", "x"), ("content/../../up.txt", "x"), ("/abs.txt", "x"), ("C:\\drive.txt", "x")]);
        assert_eq!(add(&paths, &source).unwrap().files, 1);
        for name in ["escaped.txt", "up.txt", "abs.txt"] {
            assert!(!paths.mods().join(name).exists() && !paths.root.join(name).exists() && !dir.path().join(name).exists());
        }
        assert_eq!(walk(&paths.root).len(), 1);
    }

    #[test]
    fn folders_that_are_not_packs_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let source = dir.path().join("photos");
        put(&source.join("a/1.png"), "1");
        put(&source.join("b/2.png"), "2");
        assert!(add(&paths, &source).unwrap_err().0.contains("does not look like a mod pack"));
        assert!(add(&paths, &dir.path().join("missing.zip")).is_err());
        assert!(list(&paths).is_empty());
    }

    #[test]
    fn only_dead_partial_copies_are_cleared() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let mine = format!(".adding-{}", std::process::id());
        for name in [".adding-4294967294", &mine, ".adding-x", ".adding-", "4294967294"] {
            put(&paths.mods().join(name).join("content/a"), "a");
        }
        list(&paths);
        assert!(!paths.mods().join(".adding-4294967294").exists());
        for name in [&mine[..], ".adding-x", ".adding-", "4294967294"] {
            assert!(paths.mods().join(name).exists(), "{name}");
        }
    }

    #[test]
    fn remove_only_deletes_a_pack() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        put(&paths.mods().join("one/content/a"), "a");
        put(&paths.root.join("keep.txt"), "keep");
        for bad in ["", ".", "..", "../mods", "one/content", "one\\content", "C:\\", "/"] {
            assert!(remove(&paths, bad).is_err(), "{bad}");
        }
        assert!(files(&paths, &[ModChoice { name: "..".into(), on: true }]).is_empty());
        remove(&paths, "one").unwrap();
        assert!(list(&paths).is_empty() && paths.root.join("keep.txt").exists());
    }
}
