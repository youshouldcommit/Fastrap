//! Fastrap's own updates, from the releases on its GitHub page.

use crate::paths::Paths;
use crate::{Context, Result, deploy, net, system};
use serde::Deserialize;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const RELEASES: &str = "https://api.github.com/repos/youshouldcommit/Fastrap/releases?per_page=10";
/// Nothing from anywhere else is ever downloaded.
const DOWNLOADS: &str = "https://github.com/youshouldcommit/Fastrap/releases/download/";
const PROGRAM: &str = "Fastrap.exe";
const LARGEST: u64 = 200 * 1024 * 1024;
const ANSWER_WITHIN: Duration = Duration::from_secs(15);
/// Between two checks nobody asked for, in milliseconds. GitHub answers an address only 60
/// times an hour, and a school or a family can share one.
const REST: u64 = 6 * 60 * 60 * 1000;

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    browser_download_url: String,
    /// `sha256:` and the hash GitHub worked out when the file was uploaded.
    digest: Option<String>,
}

#[derive(Debug, PartialEq)]
struct New {
    version: String,
    url: String,
    size: u64,
    sha256: String,
}

/// Held while the program file is being replaced.
static REPLACING: Mutex<()> = Mutex::new(());

type Fetch<'a> = &'a dyn Fn(&str) -> Result<Vec<u8>>;
type Open<'a> = &'a dyn Fn(&str) -> Result<Box<dyn Read + Send>>;

fn numbers(version: &str) -> Option<[u32; 3]> {
    let parts: Option<Vec<u32>> = version.split('.').map(|n| n.parse().ok()).collect();
    parts?.try_into().ok()
}

/// The newest finished release above `have` whose program can be checked after the download.
fn newest(releases: Vec<Release>, have: &str) -> Option<New> {
    let have = numbers(have)?;
    let usable = releases.into_iter().filter(|r| !r.draft && !r.prerelease).filter_map(|release| {
        let version = release.tag_name.strip_prefix('v').unwrap_or(&release.tag_name).to_string();
        let number = numbers(&version).filter(|n| *n > have)?;
        let asset = release.assets.into_iter().find(|a| a.name == PROGRAM)?;
        let sha256 = asset.digest?.strip_prefix("sha256:").filter(|h| h.len() == 64)?.to_ascii_lowercase();
        let sound = asset.browser_download_url.starts_with(DOWNLOADS) && (1..=LARGEST).contains(&asset.size);
        sound.then_some((number, New { version, url: asset.browser_download_url, size: asset.size, sha256 }))
    });
    usable.max_by_key(|(number, _)| *number).map(|(_, new)| new)
}

fn sha256(bytes: &[u8]) -> Result<String> {
    let length = u32::try_from(bytes.len()).map_err(|_| "The file is too large to check")?;
    let mut hash = [0u8; 32];
    // SAFETY: both buffers live for the call and are passed with their own lengths.
    let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, std::ptr::null(), 0, bytes.as_ptr(), length, hash.as_mut_ptr(), hash.len() as u32) };
    if status != 0 {
        return Err("Windows could not check the file".into());
    }
    Ok(hash.iter().map(|b| format!("{b:02x}")).collect())
}

fn download(new: &New, open: Open) -> Result<Vec<u8>> {
    let mut bytes = Vec::with_capacity(new.size as usize);
    open(&new.url)?.take(new.size + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 != new.size || sha256(&bytes)? != new.sha256 {
        return Err("The download was damaged, so nothing was changed".into());
    }
    Ok(bytes)
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// Puts a newer Fastrap in place of this program and returns its version. What is running
/// carries on as it is; the next start is the new one. `None` when there is nothing newer.
/// `asked` checks even when that was done a moment ago.
pub fn run(paths: &Paths, asked: bool) -> Result<Option<String>> {
    // A program somebody is working on must not be swapped for a released one.
    if cfg!(debug_assertions) {
        return Ok(None);
    }
    let exe = std::env::current_exe().context("Could not find Fastrap's own program file")?;
    run_with(paths, &exe, VERSION, asked, &|url| net::bytes(url, ANSWER_WITHIN), &net::stream)
}

fn run_with(paths: &Paths, exe: &Path, have: &str, asked: bool, fetch: Fetch, open: Open) -> Result<Option<String>> {
    let checked = crate::config::load_json::<deploy::State>(&paths.state()).unwrap_or_default().fastrap_checked;
    if !asked && now().abs_diff(checked) < REST {
        return Ok(None);
    }
    let answer = fetch(RELEASES).context("Could not ask GitHub for a newer Fastrap")?;
    let releases = serde_json::from_slice(&answer).context("GitHub's answer about Fastrap could not be read")?;
    deploy::update_state(paths, |s| s.fastrap_checked = now())?;
    let Some(new) = newest(releases, have) else { return Ok(None) };
    // Already in place, but this process was started before that.
    let there = fs::read(exe).is_ok_and(|bytes| sha256(&bytes).is_ok_and(|hash| hash == new.sha256));
    if !there {
        let bytes = download(&new, open).context("The new Fastrap could not be downloaded")?;
        // Taken only now, so that a game never waits for the download.
        let _turn = deploy::try_turn(paths).ok_or("Fastrap is busy with Roblox's files, so it updates later")?;
        let _replacing = REPLACING.lock();
        system::replace_program(paths, exe, &bytes, &new.version)?;
    }
    Ok(Some(new.version))
}

/// Waits until the program file is whole. Fastrap ends while an update may still be running,
/// which is fine at any other moment.
pub fn settle() {
    drop(REPLACING.lock());
}

/// Deletes the program an update replaced, once nothing runs it any more.
pub fn tidy() {
    if let Ok(exe) = std::env::current_exe() {
        let _ = fs::remove_file(exe.with_extension("exe.old"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::cell::Cell;

    const PROGRAM_TEXT: &[u8] = b"a newer program";

    fn release(version: &str) -> Value {
        json!({
            "tag_name": format!("v{version}"), "draft": false, "prerelease": false,
            "assets": [
                { "name": "LICENSE", "size": 3, "browser_download_url": format!("{DOWNLOADS}v{version}/LICENSE"), "digest": null },
                { "name": PROGRAM, "size": PROGRAM_TEXT.len(), "browser_download_url": format!("{DOWNLOADS}v{version}/{PROGRAM}"),
                  "digest": format!("sha256:{}", sha256(PROGRAM_TEXT).unwrap()) },
            ],
        })
    }

    fn found(releases: Value, have: &str) -> Option<String> {
        newest(serde_json::from_value(releases).unwrap(), have).map(|n| n.version)
    }

    #[test]
    fn the_hash_is_the_usual_sha256() {
        assert_eq!(sha256(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn only_a_newer_finished_release_counts() {
        let all = json!([release("1.9.0"), release("1.10.0"), release("1.2.0")]);
        assert_eq!(found(all.clone(), "1.1.0").as_deref(), Some("1.10.0"), "compared as numbers, in any order");
        assert_eq!(found(all.clone(), "1.10.0"), None);
        assert_eq!(found(all, "2.0.0"), None, "never back to an older one");
        assert_eq!(found(json!([]), "1.0.0"), None);
        for key in ["draft", "prerelease"] {
            let mut early = release("3.0.0");
            early[key] = true.into();
            assert_eq!(found(json!([early, release("1.2.0")]), "1.1.0").as_deref(), Some("1.2.0"));
        }
        for tag in ["nightly", "v2", "v2.0.0-beta", ""] {
            let mut odd = release("2.0.0");
            odd["tag_name"] = tag.into();
            assert_eq!(found(json!([odd]), "1.0.0"), None, "{tag}");
        }
    }

    #[test]
    fn a_program_that_cannot_be_checked_is_left_alone() {
        let broken = |key: &str, value: Value| {
            let mut release = release("2.0.0");
            release["assets"][1][key] = value;
            found(json!([release]), "1.0.0")
        };
        assert_eq!(broken("digest", Value::Null), None);
        assert_eq!(broken("digest", "md5:123".into()), None);
        assert_eq!(broken("size", 0.into()), None);
        assert_eq!(broken("size", (LARGEST + 1).into()), None);
        assert_eq!(broken("name", "Other.exe".into()), None);
        for url in ["https://evil.io/Fastrap.exe", "http://github.com/youshouldcommit/Fastrap/releases/download/v2.0.0/Fastrap.exe", "https://github.com/someone/Fastrap/releases/download/v2.0.0/Fastrap.exe"] {
            assert_eq!(broken("browser_download_url", url.into()), None, "{url}");
        }
    }

    #[test]
    fn updates_once_and_only_with_the_right_file() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let exe = dir.path().join("Fastrap.exe");
        fs::write(&exe, "old").unwrap();
        let (asked, downloads) = (Cell::new(0), Cell::new(0));
        let fetch = |url: &str| {
            assert_eq!(url, RELEASES);
            asked.set(asked.get() + 1);
            Ok(json!([release("1.2.0")]).to_string().into_bytes())
        };
        let gives = |bytes: &'static [u8]| {
            let downloads = &downloads;
            move |_: &str| {
                downloads.set(downloads.get() + 1);
                Ok(Box::new(bytes) as Box<dyn Read + Send>)
            }
        };

        for wrong in [&b"a newer progra?"[..], b"short", b"a newer program and more"] {
            let e = run_with(&paths, &exe, "1.1.0", true, &fetch, &gives(wrong)).unwrap_err();
            assert!(e.0.contains("damaged"), "{e}");
            assert_eq!(fs::read(&exe).unwrap(), b"old");
        }
        assert_eq!(run_with(&paths, &exe, "1.1.0", false, &fetch, &gives(PROGRAM_TEXT)).unwrap(), None, "asked a moment ago");
        assert_eq!((asked.get(), downloads.get()), (3, 3));

        assert_eq!(run_with(&paths, &exe, "1.1.0", true, &fetch, &gives(PROGRAM_TEXT)).unwrap().as_deref(), Some("1.2.0"));
        assert_eq!(fs::read(&exe).unwrap(), PROGRAM_TEXT);
        assert!(!exe.with_extension("exe.new").exists());
        // The process that did it still has the old version, but does not download again.
        assert_eq!(run_with(&paths, &exe, "1.1.0", true, &fetch, &gives(PROGRAM_TEXT)).unwrap().as_deref(), Some("1.2.0"));
        assert_eq!(downloads.get(), 4);
        assert_eq!(run_with(&paths, &exe, "1.2.0", true, &fetch, &gives(PROGRAM_TEXT)).unwrap(), None);
    }

    #[test]
    fn a_failed_question_is_asked_again() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let exe = dir.path().join("Fastrap.exe");
        let nothing = |_: &str| -> Result<Box<dyn Read + Send>> { unreachable!() };
        assert!(run_with(&paths, &exe, "1.0.0", false, &|_| Err("offline".into()), &nothing).is_err());
        assert!(run_with(&paths, &exe, "1.0.0", false, &|_| Ok(b"<html>".to_vec()), &nothing).is_err());
        assert_eq!(run_with(&paths, &exe, "1.0.0", false, &|_| Ok(b"[]".to_vec()), &nothing).unwrap(), None);
        assert_eq!(run_with(&paths, &exe, "1.0.0", false, &|_| unreachable!(), &nothing).unwrap(), None);
    }
}
