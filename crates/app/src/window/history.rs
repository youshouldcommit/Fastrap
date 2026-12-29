//! Undo and redo: whole copies of the config, with the drags and typing of one control
//! merged into one step.

use fastrap_core::config::Config;
use std::time::{Duration, Instant};

const STEPS: usize = 100;
/// Changes to one control closer together than this count as one step to undo.
const ONE_STEP: Duration = Duration::from_millis(800);

struct Step {
    config: Config,
    what: String,
}

#[derive(Default)]
pub struct History {
    undo: Vec<Step>,
    redo: Vec<Step>,
    last: Option<(String, Instant)>,
}

/// Facts about Windows rather than choices. Undo must not pretend to change them.
pub(super) fn keep_facts(restored: &mut Config, now: &Config) {
    restored.handle_links = now.handle_links;
    restored.previous_handlers = now.previous_handlers.clone();
    restored.welcomed = now.welcomed;
}

impl History {
    /// Remembers how things were before a change made by the control `id`. `flowing`
    /// controls (drags and typing) change many times for one thing the player did.
    pub fn record(&mut self, before: Config, id: &str, what: &str, flowing: bool, now: Instant) {
        let same = flowing && self.redo.is_empty() && self.last.as_ref().is_some_and(|(l, at)| l == id && now.duration_since(*at) < ONE_STEP);
        if !same {
            self.undo.push(Step { config: before, what: what.into() });
            if self.undo.len() > STEPS {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = Some((id.into(), now));
    }

    /// Returns what was undone.
    pub fn undo(&mut self, current: &mut Config) -> Option<String> {
        let mut step = self.undo.pop()?;
        keep_facts(&mut step.config, current);
        let what = step.what.clone();
        self.redo.push(Step { config: std::mem::replace(current, step.config), what: step.what });
        self.last = None;
        Some(what)
    }

    pub fn redo(&mut self, current: &mut Config) -> Option<String> {
        let mut step = self.redo.pop()?;
        keep_facts(&mut step.config, current);
        let what = step.what.clone();
        self.undo.push(Step { config: std::mem::replace(current, step.config), what: step.what });
        self.last = None;
        Some(what)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_drag_is_one_step_and_redo_comes_back() {
        let mut history = History::default();
        let mut config = Config::default();
        let start = Instant::now();
        for (i, after) in [0u64, 100, 200, 2000].into_iter().enumerate() {
            history.record(config.clone(), "slider", "Size", true, start + Duration::from_millis(after));
            config.clean_after = i as u32 + 1;
        }
        assert_eq!(history.undo.len(), 2);
        assert!(history.undo(&mut config).is_some() && history.undo(&mut config).is_some());
        assert_eq!(config, Config::default());
        assert!(history.undo(&mut config).is_none());
        assert_eq!(history.redo(&mut config).as_deref(), Some("Size"));
        assert_eq!(config.clean_after, 3);
        for i in 0..150 {
            history.record(config.clone(), "chips", "Chips", false, start + Duration::from_millis(i));
        }
        assert_eq!((history.undo.len(), history.redo.len()), (STEPS, 0));
    }

    #[test]
    fn links_and_welcome_are_not_undone() {
        let mut history = History::default();
        let mut config = Config::default();
        history.record(config.clone(), "a", "A", false, Instant::now());
        config.discord = true;
        config.handle_links = true;
        config.welcomed = true;
        history.undo(&mut config);
        assert!(!config.discord && config.handle_links && config.welcomed);
    }
}
