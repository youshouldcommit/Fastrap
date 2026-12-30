//! Release notices for the settings window. Only release metadata is requested.

use crate::config::load_json;
use crate::paths::Paths;
use crate::{Context, Result, deploy, net};
use serde::Deserialize;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

const RELEASES: &str = "https://api.github.com/repos/youshouldcommit/Fastrap/releases?per_page=10";
const ANSWER_WITHIN: Duration = Duration::from_secs(15);
const SIX_HOURS_MS: u64 = 6 * 60 * 60 * 1000;

#[derive(Deserialize)]
struct Entry {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

/// A stable version tag. Neither GitHub nor the local cache supplies a URL to open.
#[derive(Debug, PartialEq)]
pub struct Release {
    tag: String,
    number: [u32; 3],
}

impl Release {
    pub fn from_tag(tag: String) -> Option<Self> {
        let number = numbers(tag.strip_prefix('v').unwrap_or(&tag))?;
        Some(Self { tag, number })
    }

    pub fn version(&self) -> &str {
        self.tag.strip_prefix('v').unwrap_or(&self.tag)
    }

    pub fn page(&self) -> String {
        format!("https://github.com/youshouldcommit/Fastrap/releases/tag/{}", self.tag)
    }

    /// Hide only this release. An explicit check can still show it.
    pub fn dismiss(self, paths: &Paths) -> Result<()> {
        deploy::update_state(paths, |s| s.fastrap_dismissed = self.version().to_owned())
    }
}

fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.split('.');
    let mut result = [0; 3];
    for number in &mut result {
        let part = parts.next()?;
        if !part.bytes().all(|b| b.is_ascii_digit()) || (part.len() > 1 && part.starts_with('0')) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(result)
}

/// An explicit check always asks GitHub, including when notices are switched off.
pub fn check(paths: &Paths, manual: bool) -> Result<Option<Release>> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
    check_with(paths, VERSION, manual, now, |url| net::bytes(url, ANSWER_WITHIN))
}

fn check_with(paths: &Paths, have: &str, manual: bool, now: u64, fetch: impl FnOnce(&str) -> Result<Vec<u8>>) -> Result<Option<Release>> {
    let have = numbers(have).ok_or("Could not read Fastrap's version")?;
    let state: deploy::State = load_json(&paths.state())?;
    let mut dismissed = state.fastrap_dismissed;
    let fresh = state.fastrap_checked != 0 && now.checked_sub(state.fastrap_checked).is_some_and(|age| age < SIX_HOURS_MS);
    let release = if !manual && fresh {
        Release::from_tag(state.fastrap_release)
    } else {
        let answer = fetch(RELEASES).context("Could not ask GitHub for a newer Fastrap")?;
        let entries: Vec<Entry> = serde_json::from_slice(&answer).context("GitHub's answer about Fastrap could not be read")?;
        let latest = entries.into_iter()
            .filter(|r| !r.draft && !r.prerelease)
            .filter_map(|r| Release::from_tag(r.tag_name))
            .max_by_key(|r| r.number);
        deploy::update_state(paths, |s| {
            s.fastrap_checked = now;
            s.fastrap_release = latest.as_ref().map(|r| r.tag.clone()).unwrap_or_default();
            // The player may have dismissed the notice while GitHub was answering.
            dismissed.clone_from(&s.fastrap_dismissed);
        })?;
        latest
    };
    Ok(release.filter(|r| r.number > have && (manual || r.version() != dismissed)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::fs;

    fn answer(tag: &str) -> Result<Vec<u8>> {
        Ok(json!([{"tag_name": tag, "draft": false, "prerelease": false}]).to_string().into_bytes())
    }

    #[test]
    fn the_only_request_is_for_metadata_and_the_link_is_for_the_exact_stable_tag() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        fs::create_dir_all(&paths.root).unwrap();
        fs::write(paths.exe(), b"installed").unwrap();
        let release = check_with(&paths, "1.8.0", false, 100, |url| {
            assert_eq!(url, RELEASES);
            Ok(json!([
                {"tag_name":"v2.0.0", "draft":true, "prerelease":false},
                {"tag_name":"v3.0.0", "draft":false, "prerelease":true},
                {"tag_name":"v1.10.0", "draft":false, "prerelease":false, "html_url":"file:///bad",
                 "assets":[{"name":"Fastrap.exe", "browser_download_url":"https://example.org/program.exe"}]},
                {"tag_name":"v1.9.0", "draft":false, "prerelease":false}
            ]).to_string().into_bytes())
        }).unwrap().unwrap();
        assert_eq!(release.version(), "1.10.0");
        assert_eq!(release.page(), "https://github.com/youshouldcommit/Fastrap/releases/tag/v1.10.0");
        assert_eq!(fs::read(paths.exe()).unwrap(), b"installed");
        assert!(!paths.exe().with_extension("exe.new").exists());
        assert!(!paths.exe().with_extension("exe.old").exists());
        for have in ["1.10.0", "2.0.0"] {
            assert_eq!(check_with(&paths, have, false, 101, |_| unreachable!()).unwrap(), None);
        }
    }

    #[test]
    fn untrusted_tags_cannot_change_the_destination() {
        for tag in ["", "v2", "v2.0.0-beta", "v2.0.0#x", "2.0.0/other", "v2.0.0?x", "v+2.0.0", "v002.0.0", "v4294967296.0.0", "v2.0.0.0"] {
            assert_eq!(Release::from_tag(tag.into()), None, "{tag}");
        }
        let release = Release::from_tag("2.0.0".into()).unwrap();
        assert_eq!(release.page(), "https://github.com/youshouldcommit/Fastrap/releases/tag/2.0.0");
    }

    #[test]
    fn dismissal_survives_restarts_but_manual_checks_and_newer_versions_still_work() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let check = |manual, now, tag: &str| check_with(&paths, "1.0.0", manual, now, |_| {
            assert!(!tag.is_empty(), "should use cached metadata");
            answer(tag)
        }).unwrap();
        let first = check(false, 100, "v1.1.0").unwrap();
        assert_eq!(check(false, 101, "").unwrap(), first);
        first.dismiss(&paths).unwrap();
        assert_eq!(check(false, 102, ""), None);
        assert_eq!(check(true, 103, "v1.1.0").unwrap().version(), "1.1.0");
        assert_eq!(check(false, 103 + SIX_HOURS_MS, "v1.1.0"), None);
        assert_eq!(check(false, 103 + 2 * SIX_HOURS_MS, "v1.2.0").unwrap().version(), "1.2.0");
        assert_eq!(check(true, 104 + 2 * SIX_HOURS_MS, "v1.0.0"), None);
        assert_eq!(check(false, 105 + 2 * SIX_HOURS_MS, ""), None);
    }

    #[test]
    fn a_slow_background_response_cannot_bring_back_a_dismissed_notice() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let first = check_with(&paths, "1.0.0", false, 100, |_| answer("v1.1.0")).unwrap().unwrap();
        let later = check_with(&paths, "1.0.0", false, 100 + SIX_HOURS_MS, |_| {
            first.dismiss(&paths)?;
            answer("v1.1.0")
        }).unwrap();
        assert_eq!(later, None);
    }

    #[test]
    fn failures_do_not_count_as_successful_checks() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        assert!(check_with(&paths, VERSION, false, 123, |_| Err("offline".into())).is_err());
        assert!(check_with(&paths, VERSION, false, 124, |_| Ok(b"<html>".to_vec())).is_err());
        assert_eq!(check_with(&paths, VERSION, false, 125, |_| Ok(b"[]".to_vec())).unwrap(), None);
        assert_eq!(check_with(&paths, VERSION, false, 126, |_| unreachable!()).unwrap(), None);
    }
}
