//! The launch screen: what is shown between pressing Play and Roblox opening.

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screen {
    /// The ready-made style it started from.
    pub name: String,
    pub shape: Shape,
    /// One of `PLACES`.
    pub place: String,
    pub size: f32,
    /// May hold `{game}`, which becomes the game's name once it is known.
    pub title: String,
    pub show_title: bool,
    pub show_status: bool,
    pub show_percent: bool,
    pub show_cancel: bool,
    pub show_logo: bool,
    /// Shown instead of Fastrap's logo.
    pub logo: Option<PathBuf>,
    pub progress: Progress,
    pub background: String,
    pub text: String,
    pub muted: String,
    pub bar: String,
    pub track: String,
    /// Fills the background, behind everything else.
    pub picture: Option<PathBuf>,
    /// How much the picture is darkened towards `background`, 0 to 1.
    pub dim: f32,
    pub radius: f32,
    pub border: bool,
    pub font: String,
    pub on_top: bool,
    /// Only appears when something has to be downloaded.
    pub only_downloads: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    /// Logo above the text, 420 x 260.
    #[default]
    Card,
    /// Logo beside the text, 460 x 110.
    Strip,
    /// Picture on the left, text on the right, 640 x 300.
    Poster,
    /// Covers the whole screen.
    Full,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Progress {
    #[default]
    Bar,
    /// A line along the bottom edge.
    Edge,
    Ring,
    Dots,
    None,
}

pub const PLACES: [(&str, &str); 5] =
    [("center", "Center"), ("top", "Top"), ("bottom", "Bottom"), ("bottom-left", "Bottom left"), ("bottom-right", "Bottom right")];

impl Default for Screen {
    fn default() -> Self {
        Self {
            name: "Card".into(),
            shape: Shape::Card,
            place: "center".into(),
            size: 1.0,
            title: "Starting Roblox".into(),
            show_title: true,
            show_status: true,
            show_percent: false,
            show_cancel: true,
            show_logo: true,
            logo: None,
            progress: Progress::Bar,
            background: "#131417".into(),
            text: "#EDEFF3".into(),
            muted: "#9DA3AF".into(),
            bar: "#EDEFF3".into(),
            track: "#30333A".into(),
            picture: None,
            dim: 0.55,
            radius: 14.0,
            border: true,
            font: "Segoe UI Variable Text".into(),
            on_top: false,
            only_downloads: false,
        }
    }
}

impl Screen {
    pub const PRESETS: [&str; 7] = ["Card", "Strip", "Corner", "Poster", "Curtain", "Paper", "Quiet"];

    pub fn preset(name: &str) -> Option<Screen> {
        let base = Screen { name: name.into(), ..Default::default() };
        Some(match name {
            "Card" => base,
            "Strip" => Screen { shape: Shape::Strip, progress: Progress::Edge, ..base },
            "Corner" => Screen { shape: Shape::Strip, place: "bottom-right".into(), size: 0.85, progress: Progress::Ring, ..base },
            "Poster" => Screen { shape: Shape::Poster, title: "{game}".into(), show_percent: true, ..base },
            "Curtain" => Screen { shape: Shape::Full, background: "#000000".into(), progress: Progress::Dots, radius: 0.0, border: false, ..base },
            "Paper" => Screen {
                background: "#FFFFFF".into(),
                text: "#16181D".into(),
                muted: "#565D6B".into(),
                bar: "#16181D".into(),
                track: "#DADDE4".into(),
                ..base
            },
            "Quiet" => Screen { shape: Shape::Strip, place: "bottom".into(), only_downloads: true, show_percent: true, ..base },
            _ => return None,
        })
    }

    /// Width and height in logical pixels. `None` for one that covers the whole screen.
    pub fn dimensions(&self) -> Option<(f32, f32)> {
        let (w, h) = match self.shape {
            Shape::Card => (420.0, 260.0),
            Shape::Strip => (460.0, 110.0),
            Shape::Poster => (640.0, 300.0),
            Shape::Full => return None,
        };
        let size = if self.size.is_finite() { self.size.clamp(0.6, 2.0) } else { 1.0 };
        Some((w * size, h * size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_preset_exists_and_knows_its_name() {
        for name in Screen::PRESETS {
            assert_eq!(Screen::preset(name).unwrap().name, name);
        }
        assert_eq!(Screen::preset("Card").unwrap(), Screen::default());
        assert!(Screen::preset("nope").is_none());
    }
}
