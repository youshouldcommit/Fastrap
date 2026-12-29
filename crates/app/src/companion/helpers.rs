//! The programs that run beside Roblox.

use fastrap_core::config::HelperApp;
use fastrap_core::system::{self, Started};
use fastrap_core::log;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A helper Fastrap started and may have to close.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Running {
    pub path: PathBuf,
    pub process: Started,
    pub close: bool,
}

/// Whether any app needs the companion: to start it, or to close it afterwards.
pub fn wanted(apps: &[HelperApp]) -> bool {
    apps.iter().any(|a| a.on && !a.path.as_os_str().is_empty() && (!a.before || a.close_with_game))
}

fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

pub struct Helpers {
    running: Vec<Running>,
    waiting: Vec<HelperApp>,
    since: Option<Instant>,
}

impl Helpers {
    /// `inherited` were started by the companion this one replaces.
    pub fn new(apps: &[HelperApp], started: &[Started], inherited: Vec<Running>) -> Self {
        let mut helpers = Helpers { running: inherited, waiting: Vec::new(), since: None };
        helpers.adopt(apps, started);
        helpers.waiting = apps
            .iter()
            .filter(|a| a.on && !a.before && !a.path.as_os_str().is_empty())
            .filter(|a| !helpers.running.iter().any(|r| same(&r.path, &a.path) && system::program_of(&r.process).is_some()))
            .cloned()
            .collect();
        helpers
    }

    /// Takes over what a launch started before Roblox.
    pub fn adopt(&mut self, apps: &[HelperApp], started: &[Started]) {
        let early: Vec<&HelperApp> = apps.iter().filter(|a| a.on && a.before).collect();
        for process in started.iter().filter(|s| s.pid != 0) {
            if self.running.iter().any(|r| r.process == *process) {
                continue;
            }
            // Gone already: nothing to close.
            let Some(path) = system::program_of(process) else { continue };
            // A launcher may start another program; then only close when every early app asks for it.
            let close = early
                .iter()
                .find(|a| same(&a.path, &path))
                .map_or_else(|| !early.is_empty() && early.iter().all(|a| a.close_with_game), |a| a.close_with_game);
            self.running.push(Running { path, process: process.clone(), close });
        }
    }

    /// Roblox has opened; delays count from the first call.
    pub fn begin(&mut self, now: Instant) {
        self.since.get_or_insert(now);
    }

    pub fn tick(&mut self, now: Instant) {
        let Some(since) = self.since else { return };
        let (due, waiting): (Vec<_>, Vec<_>) = std::mem::take(&mut self.waiting)
            .into_iter()
            .partition(|a| now.duration_since(since) >= Duration::from_secs(a.delay.into()));
        self.waiting = waiting;
        for app in due {
            match system::start_app(&app) {
                Ok(process) => self.running.push(Running { path: app.path, process, close: app.close_with_game }),
                Err(e) => log::line(e),
            }
        }
    }

    /// Whether something is still to be started or closed.
    pub fn busy(&self) -> bool {
        !self.waiting.is_empty() || self.running.iter().any(|r| r.close)
    }

    pub fn running(&self) -> &[Running] {
        &self.running
    }

    /// The game is over.
    pub fn close(&mut self) {
        self.waiting.clear();
        for helper in self.running.drain(..).filter(|r| r.close) {
            system::close_app(&helper.process);
        }
    }
}
