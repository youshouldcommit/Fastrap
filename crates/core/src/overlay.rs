//! Lays changed files over a Roblox version and puts the originals back when they go away.
//!
//! Layout: `originals/<guid>/files/<rel>` holds the untouched copy of every file that was
//! replaced, `originals/<guid>/manifest.json` lists what Fastrap put in place.
//! The `originals` argument of the functions here is that per-version folder, `originals/<guid>`.

use crate::config::{load_json, save_json};
use crate::paths::{safe_relative, walk};
use crate::{Context, Error, Result};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, PartialEq)]
pub enum Source {
    Bytes(Vec<u8>),
    File(PathBuf),
}

/// Path inside the Roblox version folder (always with `/`) to what belongs there.
pub type Files = BTreeMap<String, Source>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub written: usize,
    pub restored: usize,
    pub unchanged: usize,
    /// Plain sentences for the player, one per file that could not be changed.
    pub problems: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Manifest {
    /// Keyed by lower-case path, because Windows file names ignore case.
    files: BTreeMap<String, Entry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Entry {
    path: String,
    /// Whether Roblox had a file there before Fastrap.
    existed: bool,
    /// Fingerprint of what was put there.
    source: String,
    size: u64,
    time: u64,
}

const TMP: &str = ".fastrap-tmp";

fn manifest_file(originals: &Path) -> PathBuf {
    originals.join("manifest.json")
}

fn backup(originals: &Path, rel: &str) -> PathBuf {
    originals.join("files").join(rel)
}

fn temp(path: &Path) -> PathBuf {
    let mut name = path.file_name().map(OsString::from).unwrap_or_default();
    name.push(TMP);
    path.with_file_name(name)
}

/// Size and modification time in nanoseconds.
pub(crate) fn stamp(path: &Path) -> Option<(u64, u64)> {
    let meta = fs::metadata(path).ok().filter(|m| m.is_file())?;
    let time = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    Some((meta.len(), time.as_nanos() as u64))
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn writable(path: &Path) {
    if let Ok(meta) = fs::metadata(path) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = fs::set_permissions(path, perms);
        }
    }
}

fn delete(path: &Path) -> std::io::Result<()> {
    writable(path);
    match fs::remove_file(path) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Installed files can be hard links shared with another version, so the target is never
/// written into: the new content waits beside it and is renamed over it.
fn replace(tmp: &Path, target: &Path) -> std::io::Result<()> {
    writable(target);
    fs::rename(tmp, target)
}

fn load(originals: &Path) -> Result<Manifest> {
    let mut manifest = load_json::<Manifest>(&manifest_file(originals))?;
    // A backup the manifest does not know about means the manifest was lost or a run died early.
    for found in walk(&originals.join("files")) {
        let rel = slashed(&found);
        if !rel.ends_with(TMP) {
            manifest.files.entry(rel.to_lowercase()).or_insert_with(|| Entry { path: rel, existed: true, ..Default::default() });
        }
    }
    Ok(manifest)
}

pub(crate) fn slashed(path: &Path) -> String {
    path.components().filter_map(|c| c.as_os_str().to_str()).collect::<Vec<_>>().join("/")
}

fn fingerprint(source: &Source) -> Result<String> {
    Ok(match source {
        Source::Bytes(bytes) => format!("md5|{}", hex(&Md5::digest(bytes))),
        Source::File(path) => {
            let (size, time) = stamp(path).ok_or_else(|| Error(format!("{} is missing", path.display())))?;
            format!("file|{}|{size}|{time}", path.display())
        }
    })
}

/// Makes the backup if this version has none yet, and puts the new content beside the target.
fn stage(target: &Path, backup: Option<&Path>, source: &Source) -> Result<PathBuf> {
    if target.is_dir() {
        return Err("a folder is in the way".into());
    }
    if let Some(backup) = backup.filter(|b| !b.exists()) {
        let tmp = temp(backup);
        if let Some(dir) = backup.parent() {
            fs::create_dir_all(dir)?;
        }
        delete(&tmp)?;
        // Renamed into place so that a half-copied backup is never mistaken for the original.
        fs::copy(target, &tmp).context("could not keep a copy of Roblox's own file")?;
        fs::rename(&tmp, backup)?;
    }
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = temp(target);
    delete(&tmp)?;
    match source {
        Source::Bytes(bytes) => fs::write(&tmp, bytes)?,
        Source::File(from) => {
            fs::copy(from, &tmp).context(format!("could not read {}", from.display()))?;
            writable(&tmp);
        }
    }
    Ok(tmp)
}

struct Staged {
    key: String,
    tmp: PathBuf,
    before: Option<Entry>,
}

/// Makes the version folder hold exactly the originals plus `files`.
pub fn apply(version_dir: &Path, originals: &Path, files: &Files) -> Result<Report> {
    if !version_dir.is_dir() {
        return Err("Roblox is not installed where expected. Launch again to install it".into());
    }
    let mut report = Report::default();
    let mut manifest = load(originals)?;

    let mut wanted: BTreeMap<String, (String, &Source)> = BTreeMap::new();
    for (raw, source) in files {
        match safe_relative(raw).map(|p| slashed(&p)).filter(|rel| allowed(rel)) {
            Some(rel) => drop(wanted.insert(rel.to_lowercase(), (rel, source))),
            None => report.problems.push(format!("Skipped {raw}. Fastrap never changes programs, avatar meshes, Roblox's connection files or files outside Roblox")),
        }
    }

    let mut staged = Vec::new();
    for (key, (rel, source)) in &wanted {
        let target = version_dir.join(rel);
        let before = manifest.files.get(key).cloned();
        let change = fingerprint(source).and_then(|print| {
            if before.as_ref().is_some_and(|e| e.source == print && stamp(&target) == Some((e.size, e.time))) {
                return Ok(None);
            }
            let existed = before.as_ref().map_or_else(|| target.is_file(), |e| e.existed);
            let keep = backup(originals, rel);
            let tmp = stage(&target, existed.then_some(keep.as_path()), source)?;
            let (size, time) = stamp(&tmp).ok_or("could not read back the new file")?;
            Ok(Some((tmp, Entry { path: rel.clone(), existed, source: print, size, time })))
        });
        match change {
            Ok(None) => report.unchanged += 1,
            Ok(Some((tmp, entry))) => {
                manifest.files.insert(key.clone(), entry);
                staged.push(Staged { key: key.clone(), tmp, before });
            }
            Err(e) => report.problems.push(format!("Could not change {rel}: {e}")),
        }
    }

    let gone: Vec<(String, Entry)> =
        manifest.files.iter().filter(|(k, _)| !wanted.contains_key(*k)).map(|(k, e)| (k.clone(), e.clone())).collect();

    if staged.is_empty() && gone.is_empty() {
        return Ok(report);
    }
    // Recorded before anything is replaced, so a crash from here on can always be undone.
    if !staged.is_empty()
        && let Err(e) = save_json(&manifest_file(originals), &manifest)
    {
        for change in &staged {
            let _ = delete(&change.tmp);
        }
        return Err(Error(format!("Could not record the changes to Roblox's files: {e}")));
    }

    for change in staged {
        let Some(entry) = manifest.files.get(&change.key) else { continue };
        let (rel, existed) = (entry.path.clone(), entry.existed);
        match replace(&change.tmp, &version_dir.join(&rel)) {
            Ok(()) => report.written += 1,
            Err(e) => {
                report.problems.push(format!("Could not change {rel}: {e}. Close Roblox and try again"));
                let _ = delete(&change.tmp);
                match change.before {
                    Some(before) => drop(manifest.files.insert(change.key, before)),
                    None => {
                        manifest.files.remove(&change.key);
                        if existed {
                            let _ = delete(&backup(originals, &rel));
                        }
                    }
                }
            }
        }
    }

    let mut finished = Vec::new();
    for (key, entry) in gone {
        // The manifest is a file on disk, so its paths get the same checks as new ones.
        // Connection files an earlier Fastrap replaced still get their originals back.
        let Some(rel) = safe_relative(&entry.path).map(|p| slashed(&p)).filter(|rel| harmless(rel)) else {
            manifest.files.remove(&key);
            continue;
        };
        let target = version_dir.join(&rel);
        let keep = backup(originals, &rel);
        let done = if !entry.existed {
            delete(&temp(&target)).and_then(|()| delete(&target)).map_err(Error::from)
        } else if keep.is_file() {
            let tmp = temp(&target);
            if let Some(dir) = target.parent() {
                let _ = fs::create_dir_all(dir);
            }
            delete(&tmp)
                .and_then(|()| fs::copy(&keep, &tmp))
                .and_then(|_| replace(&tmp, &target))
                .map_err(Error::from)
        } else {
            Err("the saved copy of the original is missing. Delete the version folder to install it again".into())
        };
        match done {
            Ok(()) => {
                manifest.files.remove(&key);
                finished.push(keep);
                report.restored += 1;
            }
            Err(e) => report.problems.push(format!("Could not restore {rel}: {e}")),
        }
    }

    save_json(&manifest_file(originals), &manifest).context("Could not record the changes to Roblox's files")?;
    // Only after the manifest no longer lists them, so a crash never leaves an entry without its copy.
    for keep in finished {
        let _ = delete(&keep);
    }
    Ok(report)
}

/// How many files are in place, or `None` when any of them is no longer what Fastrap wrote.
pub(crate) fn intact(version_dir: &Path, originals: &Path) -> Option<usize> {
    let manifest: Manifest = load_json(&manifest_file(originals)).ok()?;
    manifest
        .files
        .values()
        .all(|e| stamp(&version_dir.join(&e.path)) == Some((e.size, e.time)))
        .then_some(manifest.files.len())
}

/// Lower-case paths that currently hold Fastrap's file or may do so.
pub(crate) fn replaced(originals: &Path) -> std::collections::BTreeSet<String> {
    match load(originals) {
        Ok(manifest) => manifest.files.into_keys().collect(),
        // The saved copies say the most important part by themselves.
        Err(_) => walk(&originals.join("files")).iter().map(|f| slashed(f).to_lowercase()).collect(),
    }
}

/// The untouched copy of a file, whether or not it is currently replaced.
pub fn original(version_dir: &Path, originals: &Path, rel: &str) -> PathBuf {
    original_paths(version_dir, originals)(rel)
}

/// Resolve a batch against the same manifest. The files are applied only after the batch finishes.
pub(crate) fn original_paths<'a>(version_dir: &'a Path, originals: &'a Path) -> impl Fn(&str) -> PathBuf + 'a {
    let manifest = std::sync::OnceLock::new();
    move |rel| {
        let keep = backup(originals, rel);
        if keep.is_file() {
            return keep;
        }
        // A file Fastrap added has no original, so point at the backup that does not exist.
        let manifest: &Manifest = manifest.get_or_init(|| load_json(&manifest_file(originals)).unwrap_or_default());
        match manifest.files.get(&rel.replace('\\', "/").to_lowercase()) {
            Some(entry) if !entry.existed => keep,
            _ => version_dir.join(rel),
        }
    }
}

/// False for programs, libraries, the avatar meshes Roblox checks, and the files that say
/// which server Roblox talks to and whom it trusts.
pub fn allowed(rel: &str) -> bool {
    let connection = safe_relative(rel).is_some_and(|path| {
        let rel = slashed(&path).to_lowercase();
        rel == "appsettings.xml" || rel.starts_with("ssl/")
    });
    !connection && harmless(rel)
}

fn harmless(rel: &str) -> bool {
    let Some(path) = safe_relative(rel) else { return false };
    let rel = slashed(&path).to_lowercase();
    let extension = rel.rsplit('/').next().and_then(|name| name.rsplit_once('.')).map_or("", |(_, e)| e);
    if ["exe", "dll", "sys", "bat", "cmd", "ps1", "msi", "scr"].contains(&extension) {
        return false;
    }
    extension != "mesh"
        || !["heads", "compositing", "meshes"].iter().any(|dir| rel.starts_with(&format!("content/avatar/{dir}/")))
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Roblox {
        _dir: tempfile::TempDir,
        version: PathBuf,
        originals: PathBuf,
    }

    fn roblox() -> Roblox {
        let dir = tempfile::tempdir().unwrap();
        let version = dir.path().join("versions/version-a");
        let originals = dir.path().join("originals/version-a");
        put(&version.join("content/a.png"), b"original a");
        put(&version.join("content/sub/b.ogg"), b"original b");
        Roblox { _dir: dir, version, originals }
    }

    fn put(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn files(list: &[(&str, &str)]) -> Files {
        list.iter().map(|(rel, text)| (rel.to_string(), Source::Bytes(text.as_bytes().to_vec()))).collect()
    }

    impl Roblox {
        fn apply(&self, f: &Files) -> Report {
            apply(&self.version, &self.originals, f).unwrap()
        }
        fn read(&self, rel: &str) -> Option<Vec<u8>> {
            fs::read(self.version.join(rel)).ok()
        }
    }

    #[test]
    fn apply_change_remove_returns_the_exact_original_bytes() {
        let r = roblox();
        let f = files(&[("content/a.png", "mine"), ("content/new/c.txt", "added")]);
        let report = r.apply(&f);
        assert_eq!((report.written, report.restored, report.problems.len()), (2, 0, 0));
        assert_eq!(r.read("content/a.png").unwrap(), b"mine");
        assert_eq!(fs::read(original(&r.version, &r.originals, "content/a.png")).unwrap(), b"original a");
        assert!(!original(&r.version, &r.originals, "content/new/c.txt").exists(), "an added file has no original");
        assert_eq!(original(&r.version, &r.originals, "content/sub/b.ogg"), r.version.join("content/sub/b.ogg"));

        let report = r.apply(&f);
        assert_eq!((report.written, report.unchanged), (0, 2));
        assert_eq!(intact(&r.version, &r.originals), Some(2));

        let report = r.apply(&files(&[("content/a.png", "other")]));
        assert_eq!((report.written, report.restored), (1, 1));
        assert!(r.read("content/new/c.txt").is_none());

        let report = r.apply(&Files::new());
        assert_eq!((report.restored, report.problems.len()), (1, 0));
        assert_eq!(r.read("content/a.png").unwrap(), b"original a");
        assert_eq!(r.read("content/sub/b.ogg").unwrap(), b"original b");
        assert_eq!(walk(&r.version).len(), 2);
        assert!(walk(&r.originals.join("files")).is_empty());
    }

    #[test]
    fn replaced_or_deleted_files_are_written_again() {
        let r = roblox();
        let f = files(&[("content/a.png", "mine"), ("content/sub/b.ogg", "mine b")]);
        r.apply(&f);
        fs::write(r.version.join("content/a.png"), b"someone else was here").unwrap();
        fs::remove_file(r.version.join("content/sub/b.ogg")).unwrap();
        assert_eq!(intact(&r.version, &r.originals), None);
        assert_eq!(r.apply(&f).written, 2);
        r.apply(&Files::new());
        assert_eq!(r.read("content/a.png").unwrap(), b"original a");
        assert_eq!(r.read("content/sub/b.ogg").unwrap(), b"original b");
    }

    #[test]
    fn source_files_are_compared_by_size_and_time() {
        let r = roblox();
        let picture = r._dir.path().join("picture.png");
        fs::write(&picture, b"one").unwrap();
        let f = Files::from([("content/a.png".to_string(), Source::File(picture.clone()))]);
        assert_eq!(r.apply(&f).written, 1);
        assert_eq!(r.apply(&f).unchanged, 1);
        fs::write(&picture, b"three").unwrap();
        assert_eq!(r.apply(&f).written, 1);
        assert_eq!(r.read("content/a.png").unwrap(), b"three");
        fs::remove_file(&picture).unwrap();
        let report = r.apply(&f);
        assert_eq!((report.written, report.restored, report.problems.len()), (0, 0, 1));
        assert_eq!(r.read("content/a.png").unwrap(), b"three", "kept until the choice goes away");
    }

    #[test]
    fn a_crash_after_the_manifest_was_recorded_still_restores() {
        for replaced in [false, true] {
            let r = roblox();
            // What `apply` has on disk right before and right after the rename.
            put(&backup(&r.originals, "content/a.png"), b"original a");
            let entry = |path: &str, existed| (path.to_lowercase(), Entry { path: path.into(), existed, source: "md5|x".into(), size: 4, time: 1 });
            let manifest = Manifest { files: BTreeMap::from([entry("content/a.png", true), entry("content/c.txt", false)]) };
            save_json(&manifest_file(&r.originals), &manifest).unwrap();
            put(&temp(&r.version.join("content/c.txt")), b"half");
            if replaced {
                put(&r.version.join("content/a.png"), b"mine");
                put(&r.version.join("content/c.txt"), b"mine");
            }
            let report = r.apply(&Files::new());
            assert_eq!((report.restored, report.problems.len()), (2, 0));
            assert_eq!(r.read("content/a.png").unwrap(), b"original a");
            assert_eq!(walk(&r.version).len(), 2);
        }
    }

    #[test]
    fn a_lost_manifest_is_recovered_from_the_backups() {
        let r = roblox();
        r.apply(&files(&[("content/a.png", "mine")]));
        fs::remove_file(manifest_file(&r.originals)).unwrap();
        let _ = fs::remove_file(manifest_file(&r.originals).with_extension("bak"));
        r.apply(&Files::new());
        assert_eq!(r.read("content/a.png").unwrap(), b"original a");
    }

    #[test]
    fn an_existing_backup_is_never_overwritten() {
        let r = roblox();
        put(&backup(&r.originals, "content/a.png"), b"the first original");
        r.apply(&files(&[("content/a.png", "mine")]));
        r.apply(&files(&[("content/a.png", "mine again")]));
        assert_eq!(fs::read(backup(&r.originals, "content/a.png")).unwrap(), b"the first original");
    }

    #[test]
    fn a_hard_linked_twin_keeps_its_content() {
        let r = roblox();
        let twin = r._dir.path().join("twin.png");
        fs::hard_link(r.version.join("content/a.png"), &twin).unwrap();
        r.apply(&files(&[("content/a.png", "mine")]));
        assert_eq!(fs::read(&twin).unwrap(), b"original a");
        r.apply(&Files::new());
        assert_eq!(fs::read(&twin).unwrap(), b"original a");
    }

    #[test]
    fn read_only_files_are_changed_and_restored() {
        let r = roblox();
        let target = r.version.join("content/a.png");
        let mut perms = fs::metadata(&target).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&target, perms).unwrap();
        assert!(r.apply(&files(&[("content/a.png", "mine")])).problems.is_empty());
        assert!(r.apply(&Files::new()).problems.is_empty());
        assert_eq!(r.read("content/a.png").unwrap(), b"original a");
        writable(&target);
    }

    #[test]
    fn a_locked_file_is_a_problem_and_the_rest_continues() {
        use std::os::windows::fs::OpenOptionsExt;
        let r = roblox();
        let lock = fs::OpenOptions::new().read(true).share_mode(0).open(r.version.join("content/a.png")).unwrap();
        let report = r.apply(&files(&[("content/a.png", "mine"), ("content/sub/b.ogg", "mine b")]));
        assert_eq!((report.written, report.problems.len()), (1, 1), "{:?}", report.problems);
        drop(lock);
        r.apply(&Files::new());
        assert_eq!(r.read("content/a.png").unwrap(), b"original a");
        assert_eq!(r.read("content/sub/b.ogg").unwrap(), b"original b");
    }

    #[test]
    fn bad_paths_and_programs_are_refused() {
        let r = roblox();
        let report = r.apply(&files(&[
            ("../escape.txt", "x"),
            ("C:/x.txt", "x"),
            ("content/evil.EXE", "x"),
            ("content/a.dll", "x"),
            ("content/avatar/Heads/head.mesh", "x"),
            ("content/avatar\\meshes\\m.MESH", "x"),
        ]));
        assert_eq!((report.written, report.problems.len()), (0, 6));
        assert!(!r._dir.path().join("versions/escape.txt").exists());
        assert!(allowed("content/models/a.mesh") && allowed("content/avatar/heads/a.png"));
        assert!(!allowed("./content/avatar/compositing/a.mesh") && !allowed("x.Ps1"));
    }

    #[test]
    fn a_new_version_gets_fresh_backups_while_mods_are_on() {
        let r = roblox();
        let f = files(&[("content/a.png", "mine")]);
        r.apply(&f);
        let next = r._dir.path().join("versions/version-b");
        let next_originals = r._dir.path().join("originals/version-b");
        put(&next.join("content/a.png"), b"updated a");
        apply(&next, &next_originals, &f).unwrap();
        assert_eq!(fs::read(original(&next, &next_originals, "content/a.png")).unwrap(), b"updated a");
        apply(&next, &next_originals, &Files::new()).unwrap();
        assert_eq!(fs::read(next.join("content/a.png")).unwrap(), b"updated a");
        assert_eq!(fs::read(original(&r.version, &r.originals, "content/a.png")).unwrap(), b"original a");
    }
}
