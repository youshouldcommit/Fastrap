//! FastFlags. Roblox ignores every flag that is not on its allowlist.

use crate::{Result, net, paths::Paths};
use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;

pub const FILE: &str = "ClientSettings/ClientAppSettings.json";
const SOURCE: &str = "https://devforum.roblox.com/raw/3966569/1";

pub(crate) const VULKAN: &str = "FFlagDebugGraphicsPreferVulkan";
pub(crate) const D3D11: &str = "FFlagDebugGraphicsPreferD3D11";
pub(crate) const OPENGL: &str = "FFlagDebugGraphicsPreferOpenGL";
pub(crate) const MSAA: &str = "FIntDebugForceMSAASamples";
pub(crate) const TEXTURE_ON: &str = "DFFlagTextureQualityOverrideEnabled";
pub(crate) const TEXTURE: &str = "DFIntTextureQualityOverride";
pub(crate) const DPI: &str = "DFFlagDisableDPIScale";
pub(crate) const FRM: &str = "DFIntDebugFRMQualityLevelOverride";
pub(crate) const GRASS_MIN: &str = "FIntFRMMinGrassDistance";
pub(crate) const GRASS_MAX: &str = "FIntFRMMaxGrassDistance";
pub(crate) const GRASS_MOVE: &str = "FIntGrassMovementReducedMotionFactor";
pub(crate) const SKY_GRAY: &str = "FFlagDebugSkyGray";
pub(crate) const VOXELS: &str = "DFFlagDebugPauseVoxelizer";
pub(crate) const LODS: [&str; 4] = [
    "DFIntCSGLevelOfDetailSwitchingDistance",
    "DFIntCSGLevelOfDetailSwitchingDistanceL12",
    "DFIntCSGLevelOfDetailSwitchingDistanceL23",
    "DFIntCSGLevelOfDetailSwitchingDistanceL34",
];

mod catalog;
pub use catalog::{CATALOG, Flag, Values, description, values};

#[derive(Debug, Clone)]
pub struct Allowlist(Vec<String>);

impl Default for Allowlist {
    fn default() -> Self {
        Self(CATALOG.iter().map(|flag| flag.name.to_string()).collect())
    }
}

impl Allowlist {
    pub fn allows(&self, flag: &str) -> bool {
        self.0.iter().any(|f| f == flag)
    }

    pub fn names(&self) -> &[String] {
        &self.0
    }

    pub fn load(paths: &Paths) -> Self {
        fs::read_to_string(paths.cache().join("allowlist.txt")).ok().and_then(|t| Self::from_post(&t)).unwrap_or_default()
    }

    /// Fetches the current list. A page that no longer looks like the list is ignored.
    pub fn refresh(paths: &Paths) -> Result<Self> {
        let text = net::text(SOURCE, Duration::from_secs(8))?;
        let list = Self::from_post(&text).ok_or("Roblox's flag list has moved")?;
        crate::paths::write_atomic(&paths.cache().join("allowlist.txt"), text.as_bytes())?;
        Ok(list)
    }

    fn from_post(text: &str) -> Option<Self> {
        let mut seen = std::collections::BTreeSet::new();
        let names: Vec<String> = text
            .lines()
            .filter_map(|l| l.trim().strip_prefix(['*', '-']))
            .map(|l| l.trim().trim_matches('`'))
            .filter(|l| is_flag_name(l) && seen.insert(*l))
            .map(str::to_owned)
            .collect();
        (names.len() >= 5).then_some(Self(names))
    }
}

pub fn is_flag_name(name: &str) -> bool {
    ["FFlag", "DFFlag", "SFFlag", "FInt", "DFInt", "SFInt", "FString", "DFString", "SFString", "FLog", "DFLog"]
        .iter()
        .any(|p| name.len() > p.len() && name.starts_with(p))
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Reads flags pasted as JSON, with or without the outer braces.
pub fn parse_pasted(text: &str) -> Result<BTreeMap<String, String>> {
    let text = text.trim().trim_end_matches(',');
    let wrapped = if text.starts_with('{') { text.to_string() } else { format!("{{{text}}}") };
    let map: BTreeMap<String, serde_json::Value> =
        serde_json::from_str(&wrapped).map_err(|_| crate::Error("That is not a FastFlag list. It should look like {\"FlagName\": \"value\"}".into()))?;
    Ok(map
        .into_iter()
        .filter(|(k, _)| is_flag_name(k))
        .map(|(k, v)| (k, v.as_str().map_or_else(|| v.to_string(), String::from)))
        .collect())
}

pub fn file(flags: &BTreeMap<String, String>) -> Option<Vec<u8>> {
    if flags.is_empty() { None } else { serde_json::to_vec_pretty(flags).ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowlist_from_post() {
        let post = "intro\n* **How it works**: text\n* FFlagA\n* DFIntB\n- FIntC\n* `FFlagD`\n* FStringE\n* notaflag";
        assert_eq!(Allowlist::from_post(post).unwrap().names(), ["FFlagA", "DFIntB", "FIntC", "FFlagD", "FStringE"]);
        assert!(Allowlist::from_post("<html>gone</html>").is_none());
        assert!(Allowlist::default().allows("FFlagDebugGraphicsPreferD3D11"));
        assert!(!Allowlist::default().allows("FFlagDisableDepthOfField"));
    }

    #[test]
    fn every_bundled_flag_has_guidance_and_valid_picks() {
        let mut names = std::collections::BTreeSet::new();
        for flag in CATALOG {
            assert!(names.insert(flag.name) && is_flag_name(flag.name));
            assert!(!flag.title.is_empty() && !flag.help.is_empty());
            assert!(flag.values.picks().len() >= 2);
            for &pick in flag.values.picks() {
                assert_eq!(values(flag.name).validate(pick).unwrap(), pick);
            }
        }
        assert_eq!(names.len(), 18);
        assert!(crate::settings::NAMED_FLAGS.iter().all(|name| names.contains(name)));
    }

    #[test]
    fn a_refresh_can_retire_or_add_a_flag_without_guessing_its_effect() {
        let post = "* FFlagNew\n* FFlagNew\n* DFIntNew\n* SFStringNew\n* FIntC\n* DFIntTextureQualityOverride";
        let list = Allowlist::from_post(post).unwrap();
        assert_eq!(list.names().len(), 5);
        assert!(!list.allows(MSAA));
        assert!(description("FFlagNew").is_none());
        let mut c = crate::config::Config::default();
        let mut pick = |name, value| crate::settings::pick_flag(&mut c, &list, name, value);
        assert!(pick(MSAA, "2").is_err());
        assert!(pick(TEXTURE, "2").is_err(), "the companion flag was retired");
        assert!(pick("DFIntNew", "3.5").is_err());
        assert!(pick("FFlagNew", "maybe").is_err());
        pick("FFlagNew", "true").unwrap();
        pick("DFIntNew", " -42 ").unwrap();
        pick("SFStringNew", "test").unwrap();
        assert_eq!(c.setup.flags.len(), 3);
        assert_eq!(c.setup.flags["FFlagNew"], "True");
        assert_eq!(c.setup.flags["DFIntNew"], "-42");
    }

    #[test]
    fn pasted_flags() {
        let flags = parse_pasted("\"FFlagA\": true, \"DFIntB\": 5, \"FStringC\": \"x\", \"junk\": 1,").unwrap();
        assert_eq!(flags.len(), 3);
        assert_eq!((flags["FFlagA"].as_str(), flags["DFIntB"].as_str()), ("true", "5"));
        assert!(parse_pasted("hello").is_err());
    }

    #[test]
    fn no_flags_means_no_file() {
        let flags = BTreeMap::from([("FFlagA".into(), "True".into())]);
        assert_eq!(String::from_utf8(file(&flags).unwrap()).unwrap(), "{\n  \"FFlagA\": \"True\"\n}");
        assert!(file(&BTreeMap::new()).is_none());
    }
}
