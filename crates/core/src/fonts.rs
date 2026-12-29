//! Changing the in-game font: Roblox's font lists are pointed at one other file.

use crate::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum Font {
    #[default]
    Roblox,
    /// A font that ships with Roblox, by file name.
    BuiltIn(String),
    File(PathBuf),
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum Emoji {
    #[default]
    Roblox,
    /// The emoji of the installed Windows version, copied from its font folder.
    Windows,
    File(PathBuf),
}

/// The file Roblox draws emoji from.
pub const EMOJI_FILE: &str = "content/fonts/TwemojiMozilla.ttf";
pub const FAMILIES: &str = "content/fonts/families";
const CUSTOM: &str = "FastrapFont.ttf";

impl Font {
    pub fn label(&self) -> String {
        match self {
            Font::Roblox => "Roblox's own".into(),
            Font::BuiltIn(file) => pretty(file),
            Font::File(path) => pretty(&path.file_name().unwrap_or_default().to_string_lossy()),
        }
    }

    /// Where the font sits inside Roblox, and the file to put there if it is not already.
    pub fn asset(&self) -> Option<(String, Option<PathBuf>)> {
        match self {
            Font::Roblox => None,
            Font::BuiltIn(file) => Some((file.clone(), None)),
            Font::File(path) => Some((CUSTOM.into(), Some(path.clone()))),
        }
    }
}

/// `SourceSansPro-Regular.ttf` to `Source Sans Pro`.
pub fn pretty(file: &str) -> String {
    let stem = file.rsplit_once('.').map_or(file, |(s, _)| s).trim_end_matches("-Regular");
    let mut out = String::new();
    let mut last = ' ';
    for c in stem.chars() {
        if c == '-' || c == '_' {
            out.push(' ');
        } else {
            if c.is_uppercase() && last.is_lowercase() { out.push(' ') }
            out.push(c);
        }
        last = c;
    }
    out
}

/// Fonts that ship with this Roblox version and make sense as the main font.
pub fn built_in(version_dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = std::fs::read_dir(version_dir.join("content/fonts"))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| (n.ends_with(".ttf") || n.ends_with(".otf")) && !n.starts_with("Noto") && !n.contains("Emoji") && !n.contains("Icon") && n != CUSTOM)
        .collect();
    let regular: Vec<String> = all.iter().filter(|n| n.contains("-Regular") || !n.contains('-')).cloned().collect();
    if !regular.is_empty() { all = regular }
    all.sort();
    all
}

/// Points every face of a font list at `asset`. Emoji, icon and fallback lists keep
/// their own files, otherwise other languages and icons would turn into boxes.
pub fn rewrite_family(name: &str, json: &[u8], asset: &str) -> Result<Option<Vec<u8>>> {
    if ["fallback", "emoji", "icon"].iter().any(|skip| name.to_ascii_lowercase().contains(skip)) {
        return Ok(None);
    }
    let mut family: serde_json::Value = serde_json::from_slice(json)?;
    let Some(faces) = family.get_mut("faces").and_then(|f| f.as_array_mut()) else { return Ok(None) };
    for face in faces {
        face["assetId"] = format!("rbxasset://fonts/{asset}").into();
    }
    Ok(Some(serde_json::to_vec(&family)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families_point_at_the_new_font() {
        let json = br#"{"name":"Arimo","faces":[{"name":"Regular","weight":400,"assetId":"rbxasset://fonts/Arimo-Regular.ttf"},{"name":"Bold","weight":700,"assetId":"x"}]}"#;
        let out = rewrite_family("Arimo.json", json, "FastrapFont.ttf").unwrap().unwrap();
        let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
        for i in 0..2 { assert_eq!(v["faces"][i]["assetId"], "rbxasset://fonts/FastrapFont.ttf") }
        assert_eq!(v["faces"][1]["weight"], 700);
        assert!(rewrite_family("NotoSansCJKFallback.json", json, "x").unwrap().is_none());
        assert!(rewrite_family("a.json", b"\0", "x").is_err());
    }

    #[test]
    fn names() {
        assert_eq!(pretty("SourceSansPro-Regular.ttf"), "Source Sans Pro");
        assert_eq!(pretty("Montserrat-Bold.ttf"), "Montserrat Bold");
    }
}
