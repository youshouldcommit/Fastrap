//! How fast games ran, and whether a changed setting made a difference.

use crate::config::Config;
use crate::history::Session;
use crate::settings::{ITEMS, Kind, Page, find};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Shorter than this says more about loading than about playing.
pub const ENOUGH: u32 = 60;
/// Tenths of a millisecond; slower frames share the last place.
const PLACES: usize = 2000;
/// A difference below this share is as likely another server or another corner of the map.
pub const CLEAR: f32 = 0.10;
/// The slowest moments vary more from one visit to the next.
const CLEAR_LOW: f32 = 0.20;

/// How one stay on a server ran.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speed {
    /// Seconds that were measured: Roblox in front, in a game.
    pub seconds: u32,
    pub fps: f32,
    /// Frames per second during the slowest hundredth of the frames.
    pub low: f32,
    pub ping: Option<u32>,
    /// Share of pings that never came back.
    pub loss: f32,
    /// Settings that can change the speed and were not at their default, by id.
    pub setup: BTreeMap<String, String>,
}

/// Counts frames by how long they took, so an hour takes no more room than a minute.
#[derive(Clone)]
pub struct Tally {
    counts: Vec<u32>,
    frames: u64,
    time: f64,
}

impl Default for Tally {
    fn default() -> Self {
        Self { counts: vec![0; PLACES], frames: 0, time: 0.0 }
    }
}

impl Tally {
    /// Adds one frame that took this many milliseconds.
    pub fn add(&mut self, ms: f32) {
        if !ms.is_finite() || ms <= 0.0 {
            return;
        }
        let place = ((ms * 10.0) as usize).min(PLACES - 1);
        if let Some(count) = self.counts.get_mut(place) {
            *count += 1;
        }
        self.frames += 1;
        self.time += f64::from(ms);
    }

    pub fn seconds(&self) -> u32 {
        (self.time / 1000.0) as u32
    }

    pub fn fps(&self) -> Option<f32> {
        (self.time > 0.0).then(|| (self.frames as f64 * 1000.0 / self.time) as f32)
    }

    pub fn low(&self) -> Option<f32> {
        let wanted = self.frames.div_ceil(100);
        let (mut taken, mut time) = (0, 0.0);
        for (place, count) in self.counts.iter().enumerate().rev() {
            let some = u64::from(*count).min(wanted - taken);
            taken += some;
            time += some as f64 * (place as f64 + 0.5) / 10.0;
            if taken == wanted {
                break;
            }
        }
        (time > 0.0).then(|| (taken as f64 * 1000.0 / time) as f32)
    }
}

/// The settings that can change how fast Roblox runs, where they differ from the default.
pub fn setup(config: &Config) -> BTreeMap<String, String> {
    ITEMS
        .iter()
        .filter(|i| matches!(i.page, Page::Quality | Page::Window) && !i.id.starts_with("window_") && !matches!(i.kind, Kind::Button(_)))
        .chain(find("flags"))
        .filter_map(|i| {
            let value = (i.get)(config);
            (value != i.default(config)).then(|| (i.id.to_string(), value))
        })
        .collect()
}

/// What a change of settings did to one game.
#[derive(Debug, Clone, PartialEq)]
pub struct Finding {
    pub game: String,
    /// The settings that changed, such as "Smooth edges: 4x".
    pub changes: Vec<String>,
    pub before: f32,
    pub after: f32,
    pub low_before: f32,
    pub low_after: f32,
    /// Whether the difference is larger than chance.
    pub clear: bool,
}

fn same_game(a: &Session, b: &Session) -> bool {
    if a.server.universe != 0 { a.server.universe == b.server.universe } else { a.server.place == b.server.place }
}

/// Weighted by how long each one was measured.
fn average(all: &[&Speed], value: impl Fn(&Speed) -> f32) -> f32 {
    let time: f32 = all.iter().map(|s| s.seconds as f32).sum();
    if time > 0.0 { all.iter().map(|s| value(s) * s.seconds as f32).sum::<f32>() / time } else { 0.0 }
}

/// How one game ran, over everything that was measured.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GameSpeed {
    pub name: String,
    pub place: u64,
    pub fps: f32,
    pub low: f32,
    pub ping: Option<u32>,
    pub seconds: u64,
    /// Milliseconds since 1970.
    pub last: u64,
}

/// One entry per game, the one played last first. `sessions` is newest first.
pub fn games(sessions: &[Session]) -> Vec<GameSpeed> {
    let measured: Vec<(&Session, &Speed)> = sessions.iter().filter_map(|s| Some((s, s.speed.as_ref().filter(|v| v.seconds > 0)?))).collect();
    let mut done: Vec<&Session> = Vec::new();
    let mut out = Vec::new();
    for (session, _) in &measured {
        if done.iter().any(|d| same_game(d, session)) {
            continue;
        }
        done.push(session);
        let of_game: Vec<&(&Session, &Speed)> = measured.iter().filter(|(s, _)| same_game(s, session)).collect();
        let all: Vec<&Speed> = of_game.iter().map(|(_, v)| *v).collect();
        let seconds = all.iter().map(|s| u64::from(s.seconds)).sum();
        // A few seconds are mostly loading, and say nothing about the game.
        if seconds < u64::from(ENOUGH) {
            continue;
        }
        let pinged: Vec<&Speed> = all.iter().copied().filter(|s| s.ping.is_some()).collect();
        out.push(GameSpeed {
            name: of_game.iter().map(|(s, _)| &s.name).find(|n| !n.is_empty()).cloned().unwrap_or_default(),
            place: session.server.place,
            fps: average(&all, |s| s.fps),
            low: average(&all, |s| s.low),
            ping: (!pinged.is_empty()).then(|| average(&pinged, |s| s.ping.unwrap_or_default() as f32).round() as u32),
            seconds,
            last: session.left,
        });
    }
    out
}

fn described(from: &BTreeMap<String, String>, to: &BTreeMap<String, String>) -> Vec<String> {
    let mut ids: Vec<&String> = from.keys().chain(to.keys()).collect();
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .filter(|id| from.get(*id) != to.get(*id))
        .filter_map(|id| {
            let item = find(id)?;
            let value = to.get(id).cloned().unwrap_or_else(|| item.default(&Config::default()));
            Some(format!("{}: {}", item.title, item.show(&value)))
        })
        .collect()
}

/// For each game, the newest setup against the one played just before it. `sessions` is
/// newest first.
pub fn findings(sessions: &[Session]) -> Vec<Finding> {
    let measured: Vec<(&Session, &Speed)> =
        sessions.iter().filter_map(|s| s.speed.as_ref().filter(|v| v.seconds >= ENOUGH).map(|v| (s, v))).collect();
    let mut done: Vec<&Session> = Vec::new();
    let mut out = Vec::new();
    for (session, speed) in &measured {
        if done.iter().any(|d| same_game(d, session)) {
            continue;
        }
        done.push(session);
        let mut game = measured.iter().filter(|(s, _)| same_game(s, session)).map(|(_, v)| *v).peekable();
        let mut after = Vec::new();
        while let Some(v) = game.next_if(|v| v.setup == speed.setup) {
            after.push(v);
        }
        let Some(old) = game.peek().map(|v| v.setup.clone()) else { continue };
        let mut before = Vec::new();
        while let Some(v) = game.next_if(|v| v.setup == old) {
            before.push(v);
        }
        let changes = described(&old, &speed.setup);
        if changes.is_empty() {
            continue;
        }
        let (was, is) = (average(&before, |s| s.fps), average(&after, |s| s.fps));
        let (low_before, low_after) = (average(&before, |s| s.low), average(&after, |s| s.low));
        let differs = |a: f32, b: f32, by: f32| a > 0.0 && (b - a).abs() / a >= by;
        out.push(Finding {
            game: session.name.clone(),
            changes,
            before: was,
            after: is,
            low_before,
            low_after,
            clear: differs(was, is, CLEAR) || differs(low_before, low_after, CLEAR_LOW),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::Server;

    #[test]
    fn a_tally_knows_the_average_and_the_slowest_hundredth() {
        let mut tally = Tally::default();
        assert_eq!((tally.fps(), tally.low(), tally.seconds()), (None, None, 0));
        (0..990).for_each(|_| tally.add(5.0));
        (0..10).for_each(|_| tally.add(20.0));
        for junk in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            tally.add(junk);
        }
        assert!((tally.fps().unwrap() - 194.2).abs() < 0.5, "{:?}", tally.fps());
        assert!((tally.low().unwrap() - 50.0).abs() < 0.5, "{:?}", tally.low());
        assert_eq!(tally.seconds(), 5);
        tally.add(9000.0);
        assert!(tally.low().unwrap() > 0.0, "one long stop fits in");
    }

    fn played(universe: u64, fps: f32, seconds: u32, setup: &[(&str, &str)]) -> Session {
        let setup = setup.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        Session {
            server: Server { universe, ..Default::default() },
            name: format!("Game {universe}"),
            speed: Some(Speed { seconds, fps, low: fps / 2.0, setup, ..Default::default() }),
            ..Default::default()
        }
    }

    #[test]
    fn a_change_is_judged_within_one_game() {
        let sessions = [
            played(1, 200.0, 300, &[("msaa", "1")]),
            played(2, 90.0, 300, &[("msaa", "1")]),
            played(1, 180.0, 100, &[("msaa", "1")]),
            played(1, 20.0, 10, &[]),
            played(1, 150.0, 300, &[("msaa", "4")]),
            played(1, 999.0, 300, &[]),
        ];
        let found = findings(&sessions);
        assert_eq!(found.len(), 1, "the other game has nothing to compare: {found:?}");
        assert_eq!(found[0].changes, ["Smooth edges: Off"]);
        assert_eq!((found[0].before, found[0].after, found[0].clear), (150.0, 195.0, true));
    }

    #[test]
    fn games_are_summed_up_by_time() {
        let mut far = played(1, 100.0, 300, &[]);
        far.speed.as_mut().unwrap().ping = Some(200);
        let found = games(&[played(1, 200.0, 100, &[]), played(2, 60.0, 20, &[]), far, Session::default()]);
        assert_eq!(found.len(), 1, "20 seconds are too few: {found:?}");
        assert_eq!((found[0].fps, found[0].low, found[0].seconds, found[0].ping), (125.0, 62.5, 400, Some(200)));
    }

    #[test]
    fn a_tiny_difference_is_not_called_one() {
        let found = findings(&[played(1, 109.0, 300, &[]), played(1, 100.0, 300, &[("msaa", "4")])]);
        assert!(!found[0].clear);
        assert_eq!(found[0].changes, ["Smooth edges: Auto"]);
    }

    #[test]
    fn only_settings_that_matter_are_remembered() {
        let mut c = Config::default();
        assert!(setup(&c).is_empty());
        for (id, value) in [("msaa", "4"), ("cursor", "Dot"), ("window_title", "x"), ("roblox.FramerateCap", "240")] {
            (find(id).unwrap().set)(&mut c, value);
        }
        assert_eq!(setup(&c).into_keys().collect::<Vec<_>>(), ["msaa", "roblox.FramerateCap"]);
    }
}
