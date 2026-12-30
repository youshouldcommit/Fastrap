//! The screen over Roblox while it joins a game.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Loading {
    /// The ready-made style it started from. `OFF` leaves Roblox's own screen alone.
    pub name: String,
    pub art: Art,
    /// Shown for `Art::Own`.
    pub picture: Option<PathBuf>,
    /// How much the picture is darkened towards `background`, 0 to 1.
    pub dim: f32,
    pub layout: Layout,
    pub bar: Bar,
    pub background: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    /// The other end of the bar.
    pub second: String,
    /// As in `hud::Hud`.
    pub font: String,
    pub motion: Motion,
    /// The game's picture as a card.
    pub show_picture: bool,
    /// That picture without its colors, wherever it is shown.
    pub gray: bool,
    pub show_server: bool,
    pub show_time: bool,
    pub show_status: bool,
    pub show_logo: bool,
    /// Seconds it stays after the server has answered.
    pub stay: f32,
}

pub const OFF: &str = "Roblox";

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Art {
    #[default]
    Fold,
    Planes,
    Panes,
    Waves,
    City,
    Mountains,
    /// The picture of the game that is joined.
    Game,
    Own,
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Layout {
    /// Large words in the bottom left corner.
    #[default]
    Corner,
    /// In the middle, with a larger card.
    Center,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Bar {
    #[default]
    Line,
    Round,
    Blocks,
    None,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Motion {
    /// The words slide in and a light passes over the picture.
    #[default]
    Smooth,
    /// Only fades and the bar.
    Quiet,
    None,
}

impl Default for Loading {
    fn default() -> Self {
        Self {
            name: OFF.into(),
            art: Art::Fold,
            picture: None,
            dim: 0.0,
            layout: Layout::Corner,
            bar: Bar::Line,
            background: "#000000".into(),
            text: "#FFFFFF".into(),
            muted: "#B4B6BD".into(),
            accent: "#FFFFFF".into(),
            second: "#FFFFFF".into(),
            font: String::new(),
            motion: Motion::Smooth,
            show_picture: true,
            gray: true,
            show_server: true,
            show_time: true,
            show_status: true,
            show_logo: true,
            stay: 3.0,
        }
    }
}

impl Loading {
    pub const PRESETS: [&str; 8] = [OFF, "Fold", "Night glass", "Pixel night", "Game picture", "Alpine", "Gallery", "Quiet"];

    pub fn preset(name: &str) -> Option<Loading> {
        let base = Loading { name: name.into(), ..Default::default() };
        Some(match name {
            OFF => base,
            "Fold" => Loading {
                background: "#111215".into(),
                muted: "#C3C7CE".into(),
                accent: "#ECF4FF".into(),
                second: "#75B1FF".into(),
                show_picture: false,
                ..base
            },
            "Night glass" => Loading {
                art: Art::Waves,
                layout: Layout::Center,
                gray: false,
                bar: Bar::Round,
                background: "#0B0A1C".into(),
                muted: "#C9CDF0".into(),
                accent: "#7EB0FF".into(),
                second: "#D684FF".into(),
                ..base
            },
            "Pixel night" => Loading {
                art: Art::City,
                gray: false,
                bar: Bar::Blocks,
                background: "#0C1033".into(),
                muted: "#FFC247".into(),
                accent: "#FFC247".into(),
                second: "#FF85A1".into(),
                font: PIXEL_FONT.into(),
                ..base
            },
            "Game picture" => Loading { art: Art::Game, dim: 0.35, show_picture: false, gray: false, ..base },
            "Alpine" => Loading {
                art: Art::Mountains,
                background: "#101B2D".into(),
                muted: "#C2E2F9".into(),
                accent: "#94F1DA".into(),
                second: "#83B9FD".into(),
                bar: Bar::Round,
                gray: false,
                motion: Motion::Quiet,
                ..base
            },
            "Gallery" => Loading {
                art: Art::Game,
                layout: Layout::Center,
                background: "#111215".into(),
                dim: 0.18,
                show_picture: false,
                gray: false,
                show_logo: false,
                motion: Motion::Quiet,
                ..base
            },
            "Quiet" => Loading { art: Art::None, background: "#0F1012".into(), show_picture: false, show_logo: false, motion: Motion::Quiet, ..base },
            _ => return None,
        })
    }

    pub fn on(&self) -> bool {
        self.name != OFF
    }

    pub fn needs_cover(&self) -> bool {
        self.on() && (self.show_picture || matches!(self.art, Art::Fold | Art::Game))
    }
}

/// The pixel letters that come with Roblox, taken from the installed one.
pub const PIXEL_FONT: &str = "PressStart2P-Regular.ttf";

/// `hud::FONTS` with one more.
pub const FONTS: [(&str, &str); 8] = {
    let from = crate::hud::FONTS;
    [from[0], from[1], (PIXEL_FONT, "Pixels"), from[2], from[3], from[4], from[5], from[6]]
};

/// What is said while a game is joined, in order.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Stage {
    #[default]
    Finding,
    Joining,
    Loading,
}

impl Stage {
    pub fn label(self) -> &'static str {
        match self {
            Stage::Finding => "Finding a server",
            Stage::Joining => "Joining the server",
            Stage::Loading => "Loading the game",
        }
    }
}

/// The name of a game without the news around it: "[UPDATE 🎄] Rivals" is just "Rivals". What
/// would leave no name stays.
pub fn bare(name: &str) -> &str {
    let named = |rest: &str| rest.chars().any(char::is_alphanumeric);
    let mut left = name.trim();
    loop {
        let symbols = |c: char| !c.is_ascii() && !c.is_alphanumeric() && c != '【' && c != '】';
        let mut rest = left.trim_start_matches(symbols).trim_end_matches(symbols).trim();
        for (open, close) in [('[', ']'), ('【', '】')] {
            if let Some((_, after)) = rest.strip_prefix(open).and_then(|r| r.split_once(close)).filter(|(_, after)| named(after)) {
                rest = after.trim();
            }
            if let Some((before, _)) = rest.strip_suffix(close).and_then(|r| r.rsplit_once(open)).filter(|(before, _)| named(before)) {
                rest = before.trim();
            }
        }
        if rest == left || !named(rest) {
            return left;
        }
        left = rest;
    }
}

/// The name of a game without what no font has a letter for, such as emoji, and without the
/// brackets that are left empty by that.
pub fn clean(name: &str, has: impl Fn(char) -> bool) -> String {
    let kept: String = name.chars().filter(|c| c.is_whitespace() || (!c.is_control() && has(*c))).collect();
    let mut out = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    for (open, close) in [('[', ']'), ('(', ')'), ('{', '}'), ('【', '】')] {
        for empty in [format!("{open}{close}"), format!("{open} {close}")] {
            out = out.replace(&empty, " ");
        }
        out = out.replace(&format!("{open} "), &open.to_string()).replace(&format!(" {close}"), &close.to_string());
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_exists_and_knows_its_name() {
        for name in Loading::PRESETS {
            let preset = Loading::preset(name).unwrap();
            assert_eq!((preset.name.as_str(), preset.on()), (name, name != OFF));
            for color in [&preset.background, &preset.text, &preset.muted, &preset.accent, &preset.second] {
                assert!(crate::cursor::parse_color(color).is_some());
            }
            assert!(FONTS.iter().any(|(file, _)| *file == preset.font));
        }
        assert_eq!(Loading::preset(OFF).unwrap(), Loading::default());
        assert!(Loading::preset("nope").is_none());
    }

    #[test]
    fn a_game_scene_also_needs_art_when_the_card_is_hidden() {
        let mut look = Loading::default();
        assert!(!look.needs_cover());
        look.name = "Fold".into();
        look.show_picture = false;
        assert!(look.needs_cover());
        look.art = Art::Game;
        assert!(look.needs_cover());
        look.art = Art::Waves;
        assert!(!look.needs_cover());
        look.show_picture = true;
        assert!(look.needs_cover());
    }

    #[test]
    fn a_name_comes_without_the_news() {
        assert_eq!(bare("[🎄 CHRISTMAS UPDATE] Steal a Brainrot"), "Steal a Brainrot");
        assert_eq!(bare("❄️[DUELS] 【NEW】 Murderers VS Sheriffs 🔥 [UPD]"), "Murderers VS Sheriffs");
        assert_eq!(bare("Grow a Garden 🌱"), "Grow a Garden");
        for whole in ["DOORS", "[UPDATE]", "🔥🔥", "", "[", "a [b", "ドア【", "Obby (Easy)", "#1 Tycoon!"] {
            assert_eq!(bare(whole), whole);
        }
    }

    #[test]
    fn names_lose_what_cannot_be_written() {
        let plain = |c: char| c.is_ascii_graphic();
        assert_eq!(clean("[UPD! 🎉] Build an AI", plain), "[UPD!] Build an AI");
        assert_eq!(clean("[🎄🎁] Rivals  🔥", plain), "Rivals");
        assert_eq!(clean("❄️[DUELS] Murderers VS Sheriffs", plain), "[DUELS] Murderers VS Sheriffs");
        assert_eq!(clean("🔥🔥", plain), "");
    }
}
