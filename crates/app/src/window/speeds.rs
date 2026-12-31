//! "Speed reports": how fast each game ran, and what a changed setting did.

use super::app::{App, later};
use super::format;
use crate::ui;
use fastrap_core::lang::tr;
use fastrap_core::settings::Page;
use fastrap_core::speed::{self, Finding, GameSpeed};
use fastrap_core::system::CoreLayout;
use fastrap_core::history;
use slint::{ComponentHandle, ModelRc, VecModel};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Default)]
pub struct Speeds {
    findings: Vec<Finding>,
    games: Vec<GameSpeed>,
    loaded: bool,
}

/// "45 seconds", "12 minutes", "3 h 20 min".
pub fn lasted(seconds: u64) -> String {
    match seconds / 60 {
        0 => format::count(seconds as usize, "second", "seconds"),
        m @ 1..60 => format::count(m as usize, "minute", "minutes"),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{} h {} min", m / 60, m % 60),
    }
}

/// What a change did, in words.
fn verdict(f: &Finding) -> &'static str {
    if f.limit_changed {
        return "FPS limit changed";
    }
    if !f.clear {
        return "About the same";
    }
    let share = |a: f32, b: f32| (b - a) / a.max(1.0);
    let (all, low) = (share(f.before, f.after), share(f.low_before, f.low_after));
    // The average can stay as it is while the stutters change.
    match if all.abs() >= speed::CLEAR { all } else { 0.0 } {
        s if s > 0.0 => "faster",
        s if s < 0.0 => "slower",
        _ if low > 0.0 => "Fewer stutters",
        _ => "More stutters",
    }
}

impl App {
    pub fn open_speeds(&mut self) {
        let paths = self.paths.clone();
        later(
            move || {
                let sessions = history::sessions(&paths, usize::MAX);
                Speeds { findings: speed::findings(&sessions), games: speed::games(&sessions), loaded: true }
            },
            |app, speeds| {
                app.speeds = speeds;
                app.refresh();
            },
        );
    }

    pub fn fill_speeds(&self, window: &ui::SettingsWindow) {
        if self.view != Page::Speed {
            return;
        }
        let ui = window.global::<ui::Tools>();
        let findings: Vec<_> = self
            .speeds
            .findings
            .iter()
            .map(|f| {
                let verdict = verdict(f);
                // The bars show what the verdict talks about.
                let stutters = verdict.ends_with("stutters");
                let (before, after) = if stutters { (f.low_before, f.low_after) } else { (f.before, f.after) };
                let most = before.max(after).max(1.0);
                ui::FindingRow {
                    game: f.game.as_str().into(),
                    changes: f.changes.iter().map(|c| tr(c)).collect::<Vec<_>>().join(", ").into(),
                    before: format!("{before:.0}").into(),
                    after: format!("{after:.0}").into(),
                    before_share: before / most,
                    after_share: after / most,
                    lows: tr(&if stutters {
                        format!("FPS at the slowest moments. On average {:.0} before and {:.0} now", f.before, f.after)
                    } else {
                        format!("At the slowest moments {:.0} before and {:.0} now", f.low_before, f.low_after)
                    })
                    .into(),
                    verdict: tr(&match verdict {
                        way @ ("faster" | "slower") => format!("{:.0}% {way}", ((f.after - f.before) / f.before.max(1.0) * 100.0).abs()),
                        words => words.into(),
                    })
                    .into(),
                    clear: f.clear,
                }
            })
            .collect();
        ui.set_findings(ModelRc::from(Rc::new(VecModel::from(findings))));
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let games: Vec<_> = self
            .speeds
            .games
            .iter()
            .map(|g| {
                let mut detail = format!("{} measured, last played {}", lasted(g.seconds), format::ago(now.saturating_sub(g.last)));
                if g.at_limit {
                    detail += ". Held at your FPS limit";
                }
                ui::SpeedRow {
                    name: if g.name.is_empty() { tr(&format!("Place {}", g.place)) } else { g.name.clone() }.into(),
                    detail: tr(&detail).into(),
                    renderer: g.renderer.map(tr).unwrap_or_default().into(),
                    cores: g.fast_cores.map_or_else(Default::default, |fast| {
                        tr(match (fast, g.cpu_layout) {
                            (false, _) => "Last CPU test kept Windows scheduling",
                            (true, Some(CoreLayout::OnePerCore)) => "Last CPU test kept one thread per core",
                            (true, Some(CoreLayout::AllFastThreads)) => "Last CPU test kept all threads on fast cores",
                            (true, _) => "Last CPU test kept fast cores",
                        }).into()
                    }),
                    fps: format!("{:.0}", g.fps).into(),
                    low: format!("{:.0}", g.low).into(),
                    ping: tr(&g.ping.map_or_else(|| "Unknown".into(), |p| format!("{p} ms"))).into(),
                    share: (g.low / g.fps.max(1.0)).clamp(0.0, 1.0),
                }
            })
            .collect();
        ui.set_speeds(ModelRc::from(Rc::new(VecModel::from(games))));
        ui.set_speeds_loaded(self.speeds.loaded);
        let c = &self.config;
        // The switch itself is on this page, unless what it needs is off.
        ui.set_measuring(c.follow_games && c.keep_history);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_a_change() {
        let of = |before, after, low_before, low_after, clear| {
            verdict(&Finding { game: String::new(), changes: Vec::new(), before, after, low_before, low_after, limit_changed: false, clear })
        };
        assert_eq!(of(150.0, 195.0, 70.0, 60.0, true), "faster");
        assert_eq!(of(200.0, 150.0, 70.0, 80.0, true), "slower");
        assert_eq!(of(118.0, 121.0, 37.0, 42.0, true), "Fewer stutters");
        assert_eq!(of(118.0, 121.0, 42.0, 37.0, true), "More stutters");
        assert_eq!(of(100.0, 103.0, 50.0, 51.0, false), "About the same");
    }

    #[test]
    fn a_different_limit_is_not_a_speedup() {
        let change = Finding {
            game: String::new(), changes: Vec::new(), before: 311.0, after: 514.0,
            low_before: 180.0, low_after: 220.0, limit_changed: true, clear: false,
        };
        assert_eq!(verdict(&change), "FPS limit changed");
    }

    #[test]
    fn times_in_words() {
        assert_eq!([45, 60, 720, 3600, 12_000].map(lasted), ["45 seconds", "1 minute", "12 minutes", "1 h", "3 h 20 min"]);
    }
}
