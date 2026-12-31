//! How fast games ran, and whether a changed setting made a difference.

use crate::config::Config;
use crate::history::Session;
use crate::paths::Paths;
use crate::settings::{ITEMS, Kind, Page, find};
use crate::system::CoreLayout;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Shorter than this says more about loading than about playing.
pub const ENOUGH: u32 = 60;
/// Tenths of a millisecond through 100 ms, then whole milliseconds through one second.
const PLACES: usize = 1901;
/// A difference below this share is as likely another server or another corner of the map.
pub const CLEAR: f32 = 0.10;
/// The slowest moments vary more from one visit to the next.
const CLEAR_LOW: f32 = 0.20;
const FPS_LIMIT: &str = "roblox.FramerateCap";

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    pub fps: f32,
    pub low: f32,
}

/// Both pairs must improve the same measurement without sacrificing the other.
/// The second pair runs in reverse order to guard against a changing scene.
pub fn better(pairs: &[(Reading, Reading)]) -> bool {
    let valid = |r: &Reading| r.fps.is_finite() && r.low.is_finite() && r.fps > 0.0 && r.low > 0.0;
    if pairs.is_empty() || pairs.iter().any(|(a, b)| !valid(a) || !valid(b)) {
        return false;
    }
    pairs.iter().all(|(normal, fast)| fast.fps >= normal.fps * 1.05 && fast.low >= normal.low * 0.95)
        || pairs.iter().all(|(normal, fast)| fast.low >= normal.low * 1.10 && fast.fps >= normal.fps * 0.99)
}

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
    /// The completed in-game CPU comparison. None for interrupted or untested visits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_cores: Option<bool>,
    /// Older reports recorded only whether a custom selection won.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpu_layout: Option<CoreLayout>,
    /// Settings that can change the speed and were not at their default, by id.
    pub setup: BTreeMap<String, String>,
}

impl Speed {
    /// Only a recorded limit can explain a particular visit. The slider may
    /// already have changed by the time the player opens Home.
    pub fn held_limit(&self) -> Option<u32> {
        let cap = self.setup.get(FPS_LIMIT)?.parse::<u32>().ok()?;
        (cap > 0 && (self.fps - cap as f32).abs() < cap as f32 * 0.03).then_some(cap)
    }
}

/// Counts frames by how long they took, so an hour takes no more room than a minute.
#[derive(Clone)]
pub struct Tally {
    /// Keep actual times as well as counts. A long stall must not get rounded down to the last bucket.
    buckets: Vec<(u64, f64)>,
    frames: u64,
    time: f64,
    longest: f32,
}

impl Default for Tally {
    fn default() -> Self {
        Self { buckets: vec![(0, 0.0); PLACES], frames: 0, time: 0.0, longest: 0.0 }
    }
}

impl Tally {
    /// Adds one frame that took this many milliseconds.
    pub fn add(&mut self, ms: f32) {
        if !ms.is_finite() || ms <= 0.0 {
            return;
        }
        let place = if ms < 100.0 { ms * 10.0 } else { 1000.0 + (ms - 100.0) };
        if let Some((count, time)) = self.buckets.get_mut((place as usize).min(PLACES - 1)) {
            *count += 1;
            *time += f64::from(ms);
        }
        self.frames += 1;
        self.time += f64::from(ms);
        self.longest = self.longest.max(ms);
    }

    pub fn seconds(&self) -> u32 {
        (self.time / 1000.0) as u32
    }

    pub fn frames(&self) -> u64 {
        self.frames
    }

    pub fn fps(&self) -> Option<f32> {
        (self.time > 0.0).then(|| (self.frames as f64 * 1000.0 / self.time) as f32)
    }

    pub fn low(&self) -> Option<f32> {
        let wanted = self.frames.div_ceil(100);
        let (mut taken, mut time) = (0, 0.0);
        for &(count, total) in self.buckets.iter().rev() {
            if count == 0 {
                continue;
            }
            let some = count.min(wanted - taken);
            taken += some;
            time += total * some as f64 / count as f64;
            if taken == wanted {
                break;
            }
        }
        (time > 0.0).then(|| (taken as f64 * 1000.0 / time) as f32)
    }

    /// Consume a finished test window. A single stall can dominate the 1% low.
    /// Keep the actual reading and check the result again without that one frame.
    pub fn trial_readings(mut self, minimum_frames: u64) -> Option<(Reading, Reading)> {
        if self.frames < minimum_frames.max(2) {
            return None;
        }
        let read = |t: &Self| Some(Reading { fps: t.fps()?, low: t.low()? });
        let full = read(&self)?;
        let (count, time) = self.buckets.iter_mut().rev().find(|(count, _)| *count > 0)?;
        *count -= 1;
        *time -= f64::from(self.longest);
        self.frames -= 1;
        self.time -= f64::from(self.longest);
        Some((full, read(&self)?))
    }
}

/// The settings that can change how fast Roblox runs, where they differ from the default.
pub fn setup(config: &Config) -> BTreeMap<String, String> {
    // Disabled flags are still saved for later, but cannot explain a change in FPS.
    let mut active;
    let config = if config.setup.flags_on || config.setup.flags.is_empty() {
        config
    } else {
        active = config.clone();
        active.setup.flags.clear();
        &active
    };
    ITEMS
        .iter()
        .filter(|i| matches!(i.page, Page::Quality | Page::Window) && (i.shown)(config) && !matches!(i.kind, Kind::Button(_)))
        .chain(find("flags"))
        .chain(["hud_on", "hud_mode"].into_iter().filter_map(find).filter(|i| (i.shown)(config)))
        .filter_map(|i| {
            let value = (i.get)(config);
            (value != i.default(config)).then(|| (i.id.to_string(), value))
        })
        .collect()
}

/// When Fastrap leaves the limit to Roblox, keep the value from this launch.
/// Reading it when showing a report would apply today's limit to older visits.
pub fn setup_at_launch(config: &Config, paths: &Paths) -> BTreeMap<String, String> {
    let mut values = setup(config);
    if !values.contains_key(FPS_LIMIT) {
        let xml = match std::fs::read_to_string(paths.roblox_settings()) {
            Ok(xml) => xml,
            Err(e) => {
                if e.kind() != std::io::ErrorKind::NotFound {
                    crate::log::line(format!("Could not read the Roblox FPS limit for this visit. {e}"));
                }
                return values;
            }
        };
        if let Some(cap) = crate::gbs::read(&xml, "FramerateCap").and_then(|s| s.parse::<u32>().ok()) {
            values.insert(FPS_LIMIT.into(), cap.to_string());
        }
    }
    values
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
    /// Different limits can explain the readings by themselves.
    pub limit_changed: bool,
    /// Whether comparable readings differ by enough to report a direction.
    pub clear: bool,
}

/// Keep newest first, grouping by the same key as play history. An unknown universe cannot
/// be attributed to a known game just because it was seen on the same place.
fn by_game(sessions: &[Session], minimum: u32) -> Vec<Vec<(&Session, &Speed)>> {
    let mut games = Vec::<Vec<_>>::new();
    let mut index = HashMap::new();
    for session in sessions {
        let Some(speed) = session.speed.as_ref().filter(|v| v.seconds >= minimum) else { continue };
        let server = &session.server;
        let key = (server.universe, if server.universe == 0 { server.place } else { 0 });
        let at = *index.entry(key).or_insert_with(|| {
            games.push(Vec::new());
            games.len() - 1
        });
        games[at].push((session, speed));
    }
    games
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
    /// Each measured visit held the same recorded FPS limit.
    pub at_limit: bool,
    /// Only the latest visit's decision, never inferred from the averaged FPS.
    pub fast_cores: Option<bool>,
    pub cpu_layout: Option<CoreLayout>,
    pub renderer: Option<&'static str>,
    /// Milliseconds since 1970.
    pub last: u64,
}

/// One entry per game, the one played last first. `sessions` is newest first.
pub fn games(sessions: &[Session]) -> Vec<GameSpeed> {
    let mut out = Vec::new();
    for of_game in by_game(sessions, 1) {
        let Some(&(session, newest)) = of_game.first() else { continue };
        let all: Vec<&Speed> = of_game.iter().map(|(_, v)| *v).collect();
        let seconds = all.iter().map(|s| u64::from(s.seconds)).sum();
        // A few seconds are mostly loading, and say nothing about the game.
        if seconds < u64::from(ENOUGH) {
            continue;
        }
        let pinged: Vec<&Speed> = all.iter().copied().filter(|s| s.ping.is_some()).collect();
        let at_limit = newest.held_limit().is_some_and(|cap| all.iter().all(|s| s.held_limit() == Some(cap)));
        out.push(GameSpeed {
            name: of_game.iter().map(|(s, _)| &s.name).find(|n| !n.is_empty()).cloned().unwrap_or_default(),
            place: session.server.place,
            fps: average(&all, |s| s.fps),
            low: average(&all, |s| s.low),
            ping: (!pinged.is_empty()).then(|| average(&pinged, |s| s.ping.unwrap_or_default() as f32).round() as u32),
            seconds,
            at_limit,
            fast_cores: newest.fast_cores,
            cpu_layout: newest.cpu_layout,
            renderer: session.renderer.as_ref().map(crate::renderer::Trial::status),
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
    let mut out = Vec::new();
    for of_game in by_game(sessions, ENOUGH) {
        let Some(&(session, speed)) = of_game.first() else { continue };
        let mut game = of_game.into_iter().map(|(_, v)| v).peekable();
        let mut after = Vec::new();
        while let Some(v) = game.next_if(|v| v.setup == speed.setup) {
            after.push(v);
        }
        let Some(&old) = game.peek() else { continue };
        let mut before = Vec::new();
        while let Some(v) = game.next_if(|v| v.setup == old.setup) {
            before.push(v);
        }
        let changes = described(&old.setup, &speed.setup);
        if changes.is_empty() {
            continue;
        }
        let (was, is) = (average(&before, |s| s.fps), average(&after, |s| s.fps));
        let (low_before, low_after) = (average(&before, |s| s.low), average(&after, |s| s.low));
        let differs = |a: f32, b: f32, by: f32| a > 0.0 && (b - a).abs() / a >= by;
        let limit_changed = old.setup.get(FPS_LIMIT) != speed.setup.get(FPS_LIMIT);
        out.push(Finding {
            game: session.name.clone(),
            changes,
            before: was,
            after: is,
            low_before,
            low_after,
            limit_changed,
            clear: !limit_changed && (differs(was, is, CLEAR) || differs(low_before, low_after, CLEAR_LOW)),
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

    #[test]
    fn long_stalls_and_fast_frames_keep_their_real_times() {
        let mut tally = Tally::default();
        (0..198).for_each(|_| tally.add(2.5));
        assert_eq!(tally.low(), Some(400.0));
        tally.add(300.0);
        tally.add(700.0);
        assert_eq!(tally.low(), Some(2.0), "two frames in one second");
    }

    #[test]
    fn the_second_reading_removes_one_actual_stall_even_in_the_overflow_bucket() {
        let mut tally = Tally::default();
        (0..199).for_each(|_| tally.add(5.0));
        tally.add(2400.0);
        tally.add(1200.0);
        let (full, checked) = tally.clone().trial_readings(200).unwrap();
        assert_eq!((Some(full.fps), Some(full.low)), (tally.fps(), tally.low()));
        assert!((checked.fps - 200_000.0 / 2195.0).abs() < 0.001);
        assert!((checked.low - 2000.0 / 1205.0).abs() < 0.001, "200 frames still include the slower two");
    }

    #[test]
    fn trial_minimum_counts_only_valid_frames() {
        let mut tally = Tally::default();
        for ms in [0.0, f32::NAN, 8.0, f32::INFINITY, -1.0] {
            tally.add(ms);
        }
        assert_eq!(tally.clone().trial_readings(0), None);
        tally.add(8.0);
        assert_eq!(tally.clone().trial_readings(3), None);
        let (full, checked) = tally.trial_readings(2).unwrap();
        assert_eq!(full, checked, "identical frames must not invent a difference");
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
    fn an_old_core_test_does_not_describe_a_new_visit() {
        let mut first = played(1, 92.0, 80, &[]);
        first.speed.as_mut().unwrap().fast_cores = Some(true);
        let mut next = played(1, 98.0, 80, &[]);
        assert_eq!(games(&[next.clone(), first.clone()])[0].fast_cores, None);
        next.speed.as_mut().unwrap().fast_cores = Some(false);
        assert_eq!(games(&[next, first])[0].fast_cores, Some(false));
        assert_eq!(serde_json::from_str::<Speed>(r#"{"fps":60}"#).unwrap().fast_cores, None);
    }

    #[test]
    fn a_limit_needs_matching_evidence_from_every_visit() {
        let at = |fps: f32, cap: &str| played(1, fps, 60, &[("roblox.FramerateCap", cap)]);
        let first = at(119.0, "120");
        assert!(games(&[first.clone(), at(120.0, "120")])[0].at_limit);
        for other in [at(95.0, "120"), at(60.0, "60"), at(120.0, "0"), at(120.0, "bad"), played(1, 120.0, 60, &[])] {
            assert!(!games(&[first.clone(), other])[0].at_limit);
        }
        assert!(!games(&[at(100.0, "120"), at(140.0, "120")])[0].at_limit, "an average can be misleading");
    }

    #[test]
    fn changing_the_limit_keeps_both_readings_without_a_verdict() {
        let low = played(1, 311.0, 90, &[(FPS_LIMIT, "320")]);
        let high = played(1, 514.0, 90, &[(FPS_LIMIT, "600")]);
        let both = played(1, 560.0, 90, &[(FPS_LIMIT, "9999"), ("msaa", "2")]);
        for visits in [[high.clone(), low.clone()], [low, high.clone()], [both.clone(), high], [both.clone(), played(1, 60.0, 90, &[])]] {
            let results = findings(&visits);
            assert_eq!(results.len(), 1);
            assert!(results[0].limit_changed && !results[0].clear);
            assert_eq!(results[0].before, visits[1].speed.as_ref().unwrap().fps);
            assert_eq!(results[0].after, visits[0].speed.as_ref().unwrap().fps);
        }
        let same_limit = findings(&[both, played(1, 450.0, 90, &[(FPS_LIMIT, "9999"), ("msaa", "4")])]);
        assert!(same_limit[0].clear && !same_limit[0].limit_changed);
    }

    #[test]
    fn a_visit_remembers_the_inherited_limit_without_changing_it() {
        let temp = tempfile::tempdir().unwrap();
        let paths = Paths::at(temp.path());
        let file = paths.roblox_settings();
        let mut config = Config::default();
        assert!(!setup_at_launch(&config, &paths).contains_key(FPS_LIMIT));
        for cap in ["invalid", "320", "9999"] {
            let xml = format!(r#"<Item class="UserGameSettings"><int name="FramerateCap">{cap}</int></Item>"#);
            crate::paths::write_atomic(&file, xml.as_bytes()).unwrap();
            let snapshot = setup_at_launch(&config, &paths);
            assert_eq!(snapshot.get(FPS_LIMIT).map(String::as_str), (cap != "invalid").then_some(cap));
            assert_eq!(std::fs::read_to_string(&file).unwrap(), xml);
        }
        config.setup.roblox.insert("FramerateCap".into(), "600".into());
        assert_eq!(setup_at_launch(&config, &paths)[FPS_LIMIT], "600");
    }

    #[test]
    fn unknown_universes_are_neither_lost_nor_counted_twice() {
        let mut known = played(1, 120.0, 60, &[("msaa", "1")]);
        let mut unknown = played(0, 60.0, 60, &[]);
        known.server.place = 10;
        unknown.server.place = 10;
        for visits in [[known.clone(), unknown.clone()], [unknown, known]] {
            let all = games(&visits);
            assert_eq!(all.len(), 2);
            assert_eq!(all.iter().map(|g| g.seconds).sum::<u64>(), 120);
            assert!(findings(&visits).is_empty());
        }
    }

    #[test]
    fn a_tiny_difference_is_not_called_one() {
        let found = findings(&[played(1, 109.0, 300, &[]), played(1, 100.0, 300, &[("msaa", "4")])]);
        assert!(!found[0].clear);
        assert_eq!(found[0].changes, ["Smooth edges: Auto"]);
    }

    #[test]
    fn reports_distinguish_overlay_modes_only_while_enabled() {
        let mut c = Config { hud_mode: crate::hud::Mode::Second, ..Config::default() };
        assert_eq!(described(&BTreeMap::new(), &setup(&c)), ["Overlay mode: Second screen"]);
        c.hud_on = false;
        assert_eq!(setup(&c).into_keys().collect::<Vec<_>>(), ["hud_on"]);
        c.follow_games = false;
        assert!(setup(&c).is_empty());
    }

    #[test]
    fn only_settings_that_matter_are_remembered() {
        let mut c = Config::default();
        assert!(setup(&c).is_empty());
        for (id, value) in [("msaa", "4"), ("cursor", "Dot"), ("window_title", "x"), ("roblox.FramerateCap", "240")] {
            (find(id).unwrap().set)(&mut c, value);
        }
        assert_eq!(setup(&c).into_keys().collect::<Vec<_>>(), ["msaa", "roblox.FramerateCap"]);
        c.setup.flags_on = false;
        c.setup.window_size = "1600x900".into();
        assert_eq!(setup(&c).into_keys().collect::<Vec<_>>(), ["roblox.FramerateCap", "window_size"]);
        c.setup.borderless = true;
        assert_eq!(setup(&c).into_keys().collect::<Vec<_>>(), ["borderless", "roblox.FramerateCap"]);
        assert!(!c.setup.flags.is_empty(), "the player's flags remain saved");
    }
}
