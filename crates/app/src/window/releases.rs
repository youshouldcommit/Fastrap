//! An update notice stays available independently of transient messages such as Undo.

use super::app::{App, later};
use fastrap_core::update::{self, Release};
use fastrap_core::{log, system};

const ID: &str = "fastrap.check";

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Check {
    Automatic,
    Manual,
}

#[derive(Default)]
pub(super) struct Notices {
    /// A manual request during a background check gets one fresh check when it ends.
    pending: Option<Check>,
    offered: Option<(Release, Check)>,
}

impl Notices {
    pub fn version(&self, enabled: bool) -> &str {
        match &self.offered {
            Some((release, reason)) if enabled || *reason == Check::Manual => release.version(),
            _ => "",
        }
    }
}

impl App {
    pub(super) fn check_fastrap(&mut self, reason: Check) {
        if self.read_only || self.quit_after_dialog {
            return;
        }
        if reason == Check::Manual {
            self.note(ID, "Asking GitHub for a newer Fastrap.", false);
        }
        if self.notices.pending.is_some() {
            if reason == Check::Manual {
                self.notices.pending = Some(reason);
            }
            return;
        }
        self.notices.pending = Some(reason);
        let paths = self.paths.clone();
        later(
            move || update::check(&paths, reason == Check::Manual),
            move |app, result| {
                if app.notices.pending.take() == Some(Check::Manual) && reason == Check::Automatic {
                    return app.check_fastrap(Check::Manual);
                }
                match result {
                    Ok(release) => app.offer_release(release, reason),
                    Err(e) if reason == Check::Manual => app.note(ID, e.0, true),
                    Err(e) => log::line(e),
                }
            },
        );
    }

    pub(super) fn offer_release(&mut self, release: Option<Release>, reason: Check) {
        if reason == Check::Automatic && !self.config.notify_fastrap {
            return;
        }
        self.notices.offered = release.map(|r| (r, reason));
        self.notes.remove(ID);
        if self.notices.offered.is_none() && reason == Check::Manual {
            self.note(ID, format!("You have the newest Fastrap, {}.", update::VERSION), false);
        } else {
            self.refresh();
            if reason == Check::Manual && let Some(window) = self.window.upgrade() {
                window.invoke_scroll_top();
            }
        }
    }

    pub(super) fn view_release(&mut self) {
        let Some((release, _)) = &self.notices.offered else { return };
        if self.read_only {
            return;
        }
        let page = release.page();
        if !system::try_open(&page) {
            self.tell("Could not open the browser", &page);
        }
    }

    pub(super) fn dismiss_release(&mut self) {
        let Some((release, _)) = self.notices.offered.take() else { return };
        self.refresh();
        if !self.read_only {
            let paths = self.paths.clone();
            later(move || release.dismiss(&paths), |app, done| {
                if let Err(e) = done {
                    app.toast(format!("Your changes could not be saved. {e}"), "");
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_hides_background_notices_but_keeps_manual_results_visible() {
        let mut notices = Notices::default();
        assert_eq!(notices.version(true), "");
        let release = || Release::from_tag("v2.1.0".into()).unwrap();
        notices.offered = Some((release(), Check::Automatic));
        assert_eq!(notices.version(true), "2.1.0");
        assert_eq!(notices.version(false), "");
        notices.offered = Some((release(), Check::Manual));
        assert_eq!(notices.version(false), "2.1.0");
    }
}
