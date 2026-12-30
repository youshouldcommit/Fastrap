//! The overlay in the game: what it shows and how it looks.

use serde::{Deserialize, Deserializer, Serialize};

/// Kept separate from the overlay's appearance so a new look doesn't move it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Mode {
    #[default]
    Profile,
    Game,
    Second,
    Snapshot,
}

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

/// How exactly it says where the server is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Where {
    Off,
    Country,
    #[default]
    City,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Map {
    Off,
    /// The part of the world around the server.
    #[default]
    Region,
    World,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dots {
    Large,
    #[default]
    Small,
    /// No dots: the land filled in.
    Solid,
}

/// Up to version 1.1.0 these two were switches, and settings from then still say `true` or `false`.
fn or_switch<'de, D: Deserializer<'de>, T: Deserialize<'de> + Default>(from: D, off: T) -> Result<T, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Saved<T> {
        Switch(bool),
        Choice(T),
    }
    Ok(match Saved::deserialize(from)? {
        Saved::Switch(true) => T::default(),
        Saved::Switch(false) => off,
        Saved::Choice(choice) => choice,
    })
}

fn server<'de, D: Deserializer<'de>>(from: D) -> Result<Where, D::Error> {
    or_switch(from, Where::Off)
}

fn map<'de, D: Deserializer<'de>>(from: D) -> Result<Map, D::Error> {
    or_switch(from, Map::Off)
}

/// One thing the overlay can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Fps,
    Graph,
    Low,
    FrameTime,
    Ping,
    Loss,
    Played,
    ServerAge,
    Clock,
    Cpu,
    Memory,
    Map,
    Server,
}

impl Line {
    /// In the usual order, each with the setting that switches it on.
    pub const ALL: [(Line, &str); 13] = [
        (Line::Fps, "hud.fps"), (Line::Graph, "hud.graph"), (Line::Low, "hud.low"), (Line::FrameTime, "hud.frame_time"), (Line::Ping, "hud.ping"),
        (Line::Loss, "hud.loss"), (Line::Played, "hud.played"), (Line::ServerAge, "hud.server_age"), (Line::Clock, "hud.clock"), (Line::Cpu, "hud.cpu"),
        (Line::Memory, "hud.memory"), (Line::Map, "hud.map"), (Line::Server, "hud.server"),
    ];

    pub fn setting(self) -> &'static str {
        Line::ALL.iter().find(|(line, _)| *line == self).map_or("", |(_, id)| id)
    }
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
    /// Of the card.
    pub width: f32,
    /// Size of the card's large number.
    pub number: f32,
    /// Height of one line.
    pub spacing: f32,
    /// Setting ids of the lines from top to bottom, with commas between them. Empty for the usual order.
    pub order: String,
    /// Milliseconds between two looks at the numbers.
    pub every: u32,

    pub fps: bool,
    pub graph: bool,
    pub low: bool,
    pub frame_time: bool,
    pub ping: bool,
    pub loss: bool,
    #[serde(deserialize_with = "server")]
    pub server: Where,
    #[serde(deserialize_with = "map")]
    pub map: Map,
    pub dots: Dots,
    pub land: String,
    /// The dot where the server is.
    pub mark: String,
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
            margin: 12.0,
            size: 1.0,
            background: "#0D0E10".into(),
            shade: 0.8,
            text: "#FFFFFF".into(),
            muted: "#AAB0BB".into(),
            line: "#FFFFFF".into(),
            radius: 12.0,
            font: String::new(),
            width: 160.0,
            number: 32.0,
            spacing: 23.0,
            order: String::new(),
            every: 500,
            fps: true,
            graph: false,
            low: false,
            frame_time: false,
            ping: true,
            loss: false,
            server: Where::City,
            map: Map::Region,
            dots: Dots::Small,
            land: "#AAB0BB".into(),
            mark: "#FFFFFF".into(),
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
    /// The card was larger and showed more before 1.2. Somebody who never changed it gets the new one.
    pub(crate) fn renew(&mut self) {
        let old = Hud { margin: 16.0, shade: 0.86, radius: 14.0, width: 188.0, number: 40.0, spacing: 27.0, graph: true, low: true, ..Default::default() };
        if *self == old {
            *self = Hud::default();
        }
    }

    pub const PRESETS: [&str; 6] = ["Card", "Bar", "Numbers", "Just FPS", "Everything", "Paper"];

    pub fn preset(name: &str) -> Option<Hud> {
        let base = Hud { name: name.into(), ..Default::default() };
        Some(match name {
            "Card" => base,
            "Bar" => Hud { shape: Shape::Bar, x: 0.5, y: 0.0, radius: 19.0, map: Map::Off, ..base },
            "Numbers" => Hud { shape: Shape::Numbers, x: 1.0, y: 1.0, map: Map::Off, played: false, muted: "#FFFFFF".into(), ..base },
            "Just FPS" => Hud {
                shape: Shape::Bar, x: 0.5, y: 0.0, radius: 19.0, ping: false, server: Where::Off, map: Map::Off, played: false,
                ..base
            },
            "Everything" => Hud { width: 180.0, graph: true, low: true, frame_time: true, loss: true, server_age: true, clock: true, cpu: true, memory: true, ..base },
            "Paper" => Hud {
                background: "#FFFFFF".into(), shade: 0.93, text: "#16181D".into(), muted: "#565D6B".into(), line: "#16181D".into(),
                land: "#565D6B".into(), mark: "#16181D".into(), warn_color: "#C62828".into(), ..base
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

    /// Puts on another style. What is no part of a look stays: the order, how often the numbers
    /// are renewed, and a location the player has hidden.
    pub fn dress(&mut self, name: &str) {
        let Some(new) = Hud::preset(name) else { return };
        let was = Hud::preset(&self.name).unwrap_or_default();
        let old = std::mem::replace(self, new);
        (self.order, self.every) = (old.order, old.every);
        if old.server == Where::Off && was.server != Where::Off {
            self.server = Where::Off;
        }
        if old.map == Map::Off && was.map != Map::Off {
            self.map = Map::Off;
        }
    }

    /// Everything it can show, from top to bottom. A line the saved order does not name comes last.
    pub fn lines(&self) -> Vec<Line> {
        let mut out: Vec<Line> = Vec::with_capacity(Line::ALL.len());
        let named = self.order.split(',').filter_map(|id| Line::ALL.iter().find(|(_, own)| *own == id));
        for (line, _) in named.chain(&Line::ALL) {
            if !out.contains(line) {
                out.push(*line);
            }
        }
        out
    }

    pub fn shows(&self, line: Line) -> bool {
        match line {
            Line::Fps => self.fps,
            Line::Graph => self.graph,
            Line::Low => self.low,
            Line::FrameTime => self.frame_time,
            Line::Ping => self.ping,
            Line::Loss => self.loss,
            Line::Played => self.played,
            Line::ServerAge => self.server_age,
            Line::Clock => self.clock,
            Line::Cpu => self.cpu,
            Line::Memory => self.memory,
            Line::Map => self.map != Map::Off && self.shape == Shape::Card,
            Line::Server => self.server != Where::Off,
        }
    }

    pub fn set_order(&mut self, text: &str) {
        self.order = text.into();
        let ids: Vec<&str> = self.lines().into_iter().map(Line::setting).collect();
        let usual = ids.iter().eq(Line::ALL.iter().map(|(_, id)| id));
        self.order = if usual { String::new() } else { ids.join(",") };
    }

    /// Puts the `from`th shown line `by` places further down, or up when negative. Returns the new order.
    pub fn moved(&self, from: usize, by: i32) -> String {
        let mut lines = self.lines();
        // Lines that are switched off keep their neighbors.
        let mut shown: Vec<Line> = lines.iter().copied().filter(|l| self.shows(*l)).collect();
        if from < shown.len() {
            let line = shown.remove(from);
            shown.insert((from as i32).saturating_add(by).clamp(0, shown.len() as i32) as usize, line);
            let mut shown = shown.into_iter();
            for line in lines.iter_mut().filter(|l| self.shows(**l)) {
                *line = shown.next().unwrap_or(*line);
            }
        }
        lines.into_iter().map(Line::setting).collect::<Vec<_>>().join(",")
    }

    /// Whether anything on it says where the server is.
    pub fn places(&self) -> bool {
        self.shows(Line::Server) || self.shows(Line::Map)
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
    fn old_switches_still_count() {
        let read = |text: &str| serde_json::from_str::<Hud>(text).unwrap();
        let old = read(r#"{"server":false,"map":true}"#);
        assert_eq!((old.server, old.map), (Where::Off, Map::Region));
        assert_eq!(read(r#"{"server":true,"map":false}"#).map, Map::Off);
        let new = Hud { server: Where::Country, map: Map::World, ..Default::default() };
        assert_eq!(read(&serde_json::to_string(&new).unwrap()), new);
    }

    #[test]
    fn only_an_untouched_card_gets_the_new_one() {
        let old = Hud { margin: 16.0, shade: 0.86, radius: 14.0, width: 188.0, number: 40.0, spacing: 27.0, graph: true, low: true, ..Default::default() };
        let after = |mut hud: Hud| {
            hud.renew();
            hud
        };
        assert_eq!(after(old.clone()), Hud::default());
        let mine = Hud { size: 0.8, ..old };
        assert_eq!(after(mine.clone()), mine);
    }

    #[test]
    fn lines_can_change_places() {
        let mut hud = Hud { graph: true, low: true, ..Default::default() };
        assert_eq!(hud.lines()[..3], [Line::Fps, Line::Graph, Line::Low]);
        // Shown: FPS, graph, 1% low, ping, played, map, server. Ping goes to the top.
        hud.set_order(&hud.moved(3, -3));
        let shown = |hud: &Hud| hud.lines().into_iter().filter(|l| hud.shows(*l)).collect::<Vec<_>>();
        assert_eq!(shown(&hud), [Line::Ping, Line::Fps, Line::Graph, Line::Low, Line::Played, Line::Map, Line::Server]);
        assert_eq!(hud.lines().len(), Line::ALL.len());
        hud.set_order(&hud.moved(0, 3));
        assert_eq!(hud.order, "", "the usual order again");
        assert_eq!(hud.moved(99, 1), Hud { graph: true, low: true, ..Default::default() }.moved(99, 1));
        for junk in ["nope", ",,", "hud.map,hud.map,x"] {
            hud.set_order(junk);
            assert_eq!(hud.lines().len(), Line::ALL.len(), "{junk}");
        }
        assert_eq!(hud.lines()[0], Line::Map);
    }

    #[test]
    fn location_can_go_while_the_rest_stays() {
        let hud = Hud { server: Where::Off, map: Map::Off, ..Default::default() };
        assert!(!hud.places() && hud.shows(Line::Fps) && hud.shows(Line::Ping));
        assert!(!Hud { shape: Shape::Bar, server: Where::Off, ..Default::default() }.places(), "only the card has a map");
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
