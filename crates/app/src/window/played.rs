//! "Played games": back to a game, or to the very server that was left.

use super::app::{App, later};
use super::format;
use crate::ui;
use fastrap_core::history;
use fastrap_core::lang::tr;
use std::time::{SystemTime, UNIX_EPOCH};

const SHOWN: usize = 50;
/// A server is likely still there this long after leaving it.
const SERVER_LASTS: u64 = 2 * 3600 * 1000;

#[derive(Default)]
pub struct Played {
    games: Vec<history::Played>,
}

impl App {
    pub fn open_played(&mut self) {
        let paths = self.paths.clone();
        later(
            move || history::games(&paths).into_iter().take(SHOWN).collect::<Vec<_>>(),
            |app, games| {
                app.fetch_icons_of(games.iter().map(|g| g.universe).collect());
                app.played.games = games;
                app.refresh();
            },
        );
    }

    pub fn played_rows(&self) -> Vec<ui::HistoryRow> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let row = |g: &history::Played| {
            let name = if g.name.is_empty() { tr(&format!("Place {}", g.place)) } else { g.name.clone() };
            let since = now.saturating_sub(g.last);
            let there = !g.server.private && !g.server.job.is_empty() && since < SERVER_LASTS;
            let icon = self.servers.icons.get(&g.universe);
            ui::HistoryRow {
                name: name.into(),
                detail: tr(&format!("Last played {}, {}", format::ago(since), format::played(g.sessions))).into(),
                place: g.place.to_string().into(),
                job: if there { g.server.job.as_str() } else { "" }.into(),
                picture: icon.cloned().unwrap_or_default(),
                has_picture: icon.is_some(),
            }
        };
        self.played.games.iter().map(row).collect()
    }
}
