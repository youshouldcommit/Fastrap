//! Deletes old logs and caches. Never touches settings, logins or anything in use.

use crate::{config::Config, paths::Paths};
use std::fs::{self, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;
use std::time::Duration;
use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_FLAG_DELETE_ON_CLOSE, FILE_FLAG_OPEN_REPARSE_POINT};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Cleaned {
    pub files: usize,
    pub bytes: u64,
}

/// Deletes the kinds of files the player chose that are older than `age`.
pub fn run(paths: &Paths, config: &Config, age: Duration) -> Cleaned {
    let mut cleaned = Cleaned::default();
    if config.clean_roblox_logs {
        folder(&paths.roblox_logs(), age, &mut cleaned);
    }
    if config.clean_roblox_cache {
        // Downloaded game assets. The database beside it, LocalStorage and the settings stay.
        folder(&paths.roblox.join("rbx-storage"), age, &mut cleaned);
    }
    if config.clean_own_logs {
        folder(&paths.cache(), age, &mut cleaned);
        file(&paths.log().with_extension("old.log"), age, &mut cleaned);
    }
    cleaned
}

/// Everything below `root`, leaving all folders in place. A link is never gone through, so
/// nothing outside the folder can be reached.
fn folder(root: &Path, age: Duration, cleaned: &mut Cleaned) {
    if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
        return;
    }
    let mut open = vec![root.to_path_buf()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            match entry.file_type() {
                Ok(kind) if kind.is_dir() => open.push(entry.path()),
                Ok(kind) if kind.is_file() => file(&entry.path(), age, cleaned),
                _ => {}
            }
        }
    }
}

fn file(path: &Path, age: Duration, cleaned: &mut Cleaned) {
    let Ok(meta) = fs::symlink_metadata(path) else { return };
    let old = age.is_zero() || meta.modified().ok().and_then(|t| t.elapsed().ok()).is_some_and(|since| since >= age);
    if !meta.is_file() || !old {
        return;
    }
    // Sharing nothing makes this fail while any program has the file open, and closing the
    // handle is what deletes it, so there is no moment in between.
    let taken = OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path);
    if let Ok(handle) = taken {
        drop(handle);
        cleaned.files += 1;
        cleaned.bytes = cleaned.bytes.saturating_add(meta.len());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::path::PathBuf;
    use std::process::Command;
    use std::time::SystemTime;

    const DAY: Duration = Duration::from_secs(24 * 3600);

    fn put(path: PathBuf, days_old: u32) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"12345").unwrap();
        let file = File::options().write(true).open(&path).unwrap();
        file.set_modified(SystemTime::now() - DAY * days_old).unwrap();
        path
    }

    fn only(logs: bool, cache: bool, own: bool) -> Config {
        Config { clean_roblox_logs: logs, clean_roblox_cache: cache, clean_own_logs: own, ..Default::default() }
    }

    #[test]
    fn only_old_files_of_the_chosen_kinds() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let old_log = put(paths.roblox_logs().join("a.log"), 30);
        let new_log = put(paths.roblox_logs().join("b.log"), 1);
        let cached = put(paths.roblox.join("rbx-storage/0a/blob"), 30);
        let icon = put(paths.cache().join("icons/1.png"), 30);
        let own_log = put(paths.root.join("fastrap.old.log"), 30);
        let kept = [
            put(paths.roblox.join("LocalStorage/appStorage.json"), 30),
            put(paths.roblox.join("rbx-storage.db"), 30),
            put(paths.roblox_settings(), 30),
            put(paths.config(), 30),
            put(paths.history(), 30),
            put(paths.log(), 30),
        ];

        assert_eq!(run(&paths, &only(false, false, false), DAY * 7), Cleaned::default());
        assert_eq!(run(&paths, &only(true, false, false), DAY * 7), Cleaned { files: 1, bytes: 5 });
        assert!(!old_log.exists() && new_log.exists() && cached.exists() && icon.exists() && own_log.exists());
        assert_eq!(run(&paths, &only(false, true, false), DAY * 7).files, 1);
        assert!(!cached.exists() && icon.exists());
        assert_eq!(run(&paths, &only(false, false, true), DAY * 7).files, 2);
        assert!(!icon.exists() && !own_log.exists() && new_log.exists());

        assert_eq!(run(&paths, &only(true, true, true), Duration::ZERO).files, 1, "no age means every file");
        assert!(kept.iter().all(|p| p.exists()));
        // The folders themselves stay.
        assert!(paths.roblox_logs().is_dir() && paths.roblox.join("rbx-storage/0a").is_dir() && paths.cache().join("icons").is_dir());
    }

    #[test]
    fn files_in_use_are_left() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let busy = put(paths.roblox_logs().join("busy.log"), 30);
        // The way Roblox holds its log: others may read, write and delete.
        let held = OpenOptions::new().append(true).share_mode(7).open(&busy).unwrap();
        assert_eq!(run(&paths, &only(true, false, false), DAY).files, 0);
        assert!(busy.exists());
        drop(held);
        assert_eq!(run(&paths, &only(true, false, false), DAY).files, 1);
    }

    #[test]
    fn links_are_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let outside = put(dir.path().join("Documents/letter.txt"), 30);
        put(paths.roblox_logs().join("a.log"), 30);
        let junction = |from: &Path, to: &Path| {
            let made = Command::new("cmd").args(["/c", "mklink", "/J"]).arg(from).arg(to).output().unwrap();
            assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));
        };
        junction(&paths.roblox_logs().join("inside"), outside.parent().unwrap());
        assert_eq!(run(&paths, &only(true, false, false), DAY).files, 1);
        assert!(outside.exists());

        // A cleaned folder that is itself a link leads somewhere unknown, so it is left alone.
        junction(&paths.roblox.join("rbx-storage"), outside.parent().unwrap());
        assert_eq!(run(&paths, &only(false, true, false), DAY).files, 0);
        assert!(outside.exists());
    }
}
