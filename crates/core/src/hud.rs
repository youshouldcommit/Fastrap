//! The overlay in the game: what it shows and how it looks.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    /// A corner card with one large number.
    #[default]
    Card,
    /// One line.
    Bar,
    /// Lines of text without a background.
    Numbers,
}

/// Where it can be put with one click: the value, and what it is called.
pub const PLACES: [(&str, &str); 9] = [
    ("0,0", "Top left"), ("0.5,0", "Top"), ("1,0", "Top right"),
    ("0,0.5", "Left"), ("0.5,0.5", "Center"), ("1,0.5", "Right"),
    ("0,1", "Bottom left"), ("0.5,1", "Bottom"), ("1,1", "Bottom right"),
];

/// Font files that come with Windows; empty is the window font of Windows 11.
pub const FONTS: [(&str, &str); 7] = [
    ("", "Segoe UI"), ("bahnschrift.ttf", "Bahnschrift"), ("consolab.ttf", "Consolas"), ("comicbd.ttf", "Comic Sans"),
    ("impact.ttf", "Impact"), ("georgiab.ttf", "Georgia"), ("file", "Your own font"),
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Hud {
    /// The ready-made style it started from.
    pub name: String,
    pub shape: Shape,
    /// Share of the free room to its left and above it, so 0.5 is the middle.
    pub x: f32,
    pub y: f32,
    /// Distance from the edges of the game, in pixels.
    pub margin: f32,
    pub size: f32,
    pub background: String,
    /// How solid the background is.
    pub shade: f32,
    pub text: String,
    pub muted: String,
    pub line: String,
    pub radius: f32,
    /// A file name in Windows' font folder, or a full path. Empty for the usual one.
    pub font: String,

    pub fps: bool,
    pub graph: bool,
    pub low: bool,
    pub frame_time: bool,
    pub ping: bool,
    pub loss: bool,
    pub server: bool,
    pub map: bool,
    pub server_age: bool,
    pub played: bool,
    pub clock: bool,
    pub cpu: bool,
    pub memory: bool,

    /// Gives numbers a color of their own when they get bad.
    pub warn: bool,
    pub warn_color: String,
    pub warn_fps: f32,
    pub warn_ping: f32,
}

impl Default for Hud {
    fn default() -> Self {
        Self {
            name: "Card".into(),
            shape: Shape::Card,
            // Roblox's chat is at the top left and its player list at the top right.
            x: 0.0,
            y: 1.0,
            margin: 16.0,
            size: 1.0,
            background: "#0D0E10".into(),
            shade: 0.86,
            text: "#FFFFFF".into(),
            muted: "#AAB0BB".into(),
            line: "#FFFFFF".into(),
            radius: 14.0,
            font: String::new(),
            fps: true,
            graph: true,
            low: true,
            frame_time: false,
            ping: true,
            loss: false,
            server: true,
            map: true,
            server_age: false,
            played: true,
            clock: false,
            cpu: false,
            memory: false,
            warn: true,
            warn_color: "#FF8F8F".into(),
            warn_fps: 30.0,
            warn_ping: 150.0,
        }
    }
}

impl Hud {
    pub const PRESETS: [&str; 6] = ["Card", "Bar", "Numbers", "Just FPS", "Everything", "Paper"];

    pub fn preset(name: &str) -> Option<Hud> {
        let base = Hud { name: name.into(), ..Default::default() };
        Some(match name {
            "Card" => base,
            "Bar" => Hud { shape: Shape::Bar, x: 0.5, y: 0.0, radius: 19.0, shade: 0.84, low: false, map: false, ..base },
            "Numbers" => Hud { shape: Shape::Numbers, x: 1.0, y: 1.0, graph: false, map: false, played: false, muted: "#FFFFFF".into(), ..base },
            "Just FPS" => Hud {
                shape: Shape::Bar, x: 0.5, y: 0.0, radius: 19.0, graph: false, low: false, ping: false, server: false, map: false, played: false,
                ..base
            },
            "Everything" => Hud { frame_time: true, loss: true, server_age: true, clock: true, cpu: true, memory: true, ..base },
            "Paper" => Hud {
                background: "#FFFFFF".into(), shade: 0.93, text: "#16181D".into(), muted: "#565D6B".into(), line: "#16181D".into(),
                warn_color: "#C62828".into(), ..base
            },
            _ => return None,
        })
    }

    pub fn place(&self) -> String {
        let part = |v: f32| format!("{:.3}", v.clamp(0.0, 1.0)).trim_end_matches('0').trim_end_matches('.').to_string();
        format!("{},{}", part(self.x), part(self.y))
    }

    pub fn set_place(&mut self, text: &str) {
        let part = |t: &str| t.trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 1.0));
        // Dropped close to an edge or the middle means there.
        let snap = |v: f32| [0.0, 0.5, 1.0].into_iter().find(|s| (s - v).abs() < 0.04).unwrap_or(v);
        if let Some((Some(x), Some(y))) = text.split_once(',').map(|(x, y)| (part(x), part(y))) {
            (self.x, self.y) = (snap(x), snap(y));
        }
    }

    /// Whether anything on it comes from counting frames.
    pub fn counts(&self) -> bool {
        self.fps || self.graph || self.low || self.frame_time
    }

    /// Whether anything on it comes from asking Roblox's network.
    pub fn pings(&self) -> bool {
        self.ping || self.loss
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_snap_to_edges_and_ignore_nonsense() {
        let mut hud = Hud::default();
        for (value, _) in PLACES {
            hud.set_place(value);
            assert_eq!(hud.place(), value);
        }
        hud.set_place("0.02,0.3");
        assert_eq!(hud.place(), "0,0.3");
        for junk in ["", "a,b", "NaN,1", "1"] {
            hud.set_place(junk);
            assert_eq!(hud.place(), "0,0.3", "{junk}");
        }
        hud.set_place("7,-3");
        assert_eq!(hud.place(), "1,0");
    }

    #[test]
    fn every_style_exists_under_its_name() {
        for name in Hud::PRESETS {
            assert_eq!(Hud::preset(name).unwrap().name, name);
        }
        assert_eq!(Hud::preset("Card"), Some(Hud::default()));
        assert_eq!(Hud::preset("Nope"), None);
    }
}
