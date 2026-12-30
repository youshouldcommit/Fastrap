//! "Find a server": pick a game, see its public servers, join the one you like.

use super::app::{App, later, with_app};
use super::format;
use crate::ui;
use fastrap_core::lang::tr;
use fastrap_core::link::Link;
use fastrap_core::settings::Page;
use fastrap_core::web::{self, GameServer, Hit};
use fastrap_core::{Result, history};
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, VecModel};
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

/// How long typing has to rest before a search is sent.
const REST: Duration = Duration::from_millis(350);
const RECENT: usize = 8;
const FOUND: usize = 12;
const ICON: u32 = 96;
/// Servers run at 60 steps a second when they keep up.
const FULL_SPEED: f32 = 55.0;
/// How many servers Roblox names at once.
const AT_ONCE: usize = 90;

type Pixels = SharedPixelBuffer<Rgba8Pixel>;

#[derive(Default)]
pub struct Servers {
    query: String,
    /// What the games in `found` were searched with.
    searched: String,
    /// Counts searches and visits, so a late answer to an old one is dropped.
    asked: u64,
    waiting: bool,
    problem: String,
    found: Option<Vec<Hit>>,
    recent: Vec<Hit>,
    game: Option<Hit>,
    list: Vec<GameServer>,
    order: String,
    /// Where servers the player was on stand, by their id.
    been: HashMap<String, String>,
    pub icons: HashMap<u64, Image>,
    rest: slint::Timer,
}

/// Lower is better: close to its players, keeping up, and with a place to join.
fn cost(server: &GameServer) -> f32 {
    let slow = (FULL_SPEED - server.fps).clamp(0.0, FULL_SPEED) * 6.0;
    let full = if server.playing + 1 >= server.max { 60.0 } else { 0.0 };
    // One lonely player says little about a server, and is seldom what somebody looks for.
    let empty = if server.playing < 2 { 40.0 } else { 0.0 };
    server.ping.unwrap_or(250) as f32 + slow + full + empty
}

fn sort(list: &mut [GameServer], order: &str) {
    match order {
        "ping" => list.sort_by_key(|s| s.ping.unwrap_or(u32::MAX)),
        "few" => list.sort_by_key(|s| s.playing),
        "many" => list.sort_by_key(|s| std::cmp::Reverse(s.playing)),
        _ => list.sort_by(|a, b| cost(a).total_cmp(&cost(b))),
    }
}

/// `1,234`, or with a space where a comma is the decimal sign.
fn thousands(n: u64) -> String {
    grouped(n, if matches!(fastrap_core::lang::current(), "en" | "ja" | "ko" | "zh-CN") { ',' } else { '\u{a0}' })
}

fn grouped(n: u64, sign: char) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(sign);
        }
        out.push(c);
    }
    out
}

fn picture(path: &Path) -> Option<Pixels> {
    let image = image::open(path).ok()?.resize_exact(ICON, ICON, image::imageops::FilterType::Triangle).to_rgba8();
    Some(Pixels::clone_from_slice(image.as_raw(), ICON, ICON))
}

fn game_of(link: &Link) -> Result<Hit> {
    let place = link.place.ok_or("That link does not say which game it is for")?;
    let universe = web::universe_of(place)?;
    let mut game = web::games(&[universe])?.into_iter().next().ok_or("Roblox does not know this game")?;
    // The servers of the place in the link, which may not be where the game starts.
    game.place = place;
    Ok(game)
}

impl App {
    /// Fills the page when it is opened.
    pub fn open_servers(&mut self) {
        let paths = self.paths.clone();
        later(
            move || {
                let been: HashMap<String, String> = history::sessions(&paths, 500)
                    .into_iter()
                    .filter(|s| !s.location.is_empty())
                    .map(|s| (s.server.job, s.location))
                    .collect();
                let played = history::games(&paths).into_iter().filter(|g| g.universe != 0 && !g.name.is_empty());
                let recent = played.take(RECENT).map(|g| Hit { universe: g.universe, place: g.place, name: g.name, ..Default::default() }).collect();
                (been, recent)
            },
            |app, (been, recent)| {
                (app.servers.been, app.servers.recent) = (been, recent);
                app.fetch_icons();
                app.refresh();
                app.count_players();
            },
        );
    }

    /// How many people play the recent games right now.
    fn count_players(&mut self) {
        let ids: Vec<u64> = self.servers.recent.iter().map(|h| h.universe).collect();
        if ids.is_empty() {
            return;
        }
        later(move || web::games(&ids), |app, now| {
            for hit in now.unwrap_or_default() {
                if let Some(game) = app.servers.recent.iter_mut().find(|g| g.universe == hit.universe) {
                    (game.players, game.rating) = (hit.players, hit.rating);
                }
            }
            app.refresh();
        });
    }

    fn fetch_icons(&mut self) {
        let shown = self.servers.recent.iter().chain(self.servers.found.iter().flatten()).chain(&self.servers.game);
        self.fetch_icons_of(shown.map(|h| h.universe).collect());
    }

    pub fn fetch_icons_of(&mut self, mut wanted: Vec<u64>) {
        wanted.retain(|u| *u != 0 && !self.servers.icons.contains_key(u));
        if wanted.is_empty() {
            return;
        }
        let paths = self.paths.clone();
        later(
            move || web::icons(&paths, &wanted).into_iter().filter_map(|(id, path)| Some((id, picture(&path)?))).collect::<Vec<_>>(),
            |app, pictures| {
                app.servers.icons.extend(pictures.into_iter().map(|(id, pixels)| (id, Image::from_rgba8(pixels))));
                app.refresh();
            },
        );
    }

    pub fn server_page(&mut self, verb: &str, id: &str, arg: &str) {
        match verb {
            "server-search" => {
                self.servers.query = arg.into();
                self.servers.rest.start(slint::TimerMode::SingleShot, REST, || with_app(App::find_games));
            }
            "server-find" => {
                self.servers.query = arg.into();
                self.find_games();
            }
            "server-game" => {
                let all = self.servers.found.iter().flatten().chain(&self.servers.recent);
                if let Some(game) = all.into_iter().find(|h| h.place.to_string() == id).cloned() {
                    self.show_servers(game);
                }
            }
            "server-back" => {
                self.servers.asked += 1;
                (self.servers.game, self.servers.waiting) = (None, false);
                self.servers.problem.clear();
                self.servers.list.clear();
                self.refresh();
            }
            "server-clear" => {
                self.servers.query.clear();
                self.find_games();
            }
            "server-again" => {
                if let Some(game) = self.servers.game.clone() {
                    self.show_servers(game);
                }
            }
            "server-order" => {
                self.servers.order = id.into();
                sort(&mut self.servers.list, id);
                self.refresh();
            }
            "server-best" => {
                let best = self.servers.list.iter().min_by(|a, b| cost(a).total_cmp(&cost(b))).map(|s| s.job.clone());
                if let (Some(job), Some(game)) = (best, &self.servers.game) {
                    let place = game.place.to_string();
                    self.act("rejoin", &place, &job);
                }
            }
            "server-join" => {
                if let Some(place) = self.servers.game.as_ref().map(|g| g.place.to_string()) {
                    self.act("rejoin", &place, id);
                }
            }
            _ => {}
        }
    }

    fn find_games(&mut self) {
        self.servers.rest.stop();
        self.servers.asked += 1;
        self.servers.problem.clear();
        let query = self.servers.query.trim().to_string();
        if query.is_empty() {
            (self.servers.found, self.servers.waiting) = (None, false);
            return self.refresh();
        }
        self.servers.waiting = true;
        self.refresh();
        let asked = self.servers.asked;
        if let Some(link) = Link::from_pasted(&query) {
            later(move || game_of(&link), move |app, game| {
                if app.servers.asked != asked {
                    return;
                }
                match game {
                    Ok(game) => app.show_servers(game),
                    Err(e) => app.servers_failed(e.0),
                }
            });
            return;
        }
        let asking = query.clone();
        later(move || web::search(&asking), move |app, found| {
            if app.servers.asked != asked {
                return;
            }
            match found {
                Ok(mut hits) => {
                    hits.truncate(FOUND);
                    (app.servers.found, app.servers.searched, app.servers.waiting) = (Some(hits), query, false);
                    app.fetch_icons();
                    app.refresh();
                }
                Err(e) => app.servers_failed(e.0),
            }
        });
    }

    fn servers_failed(&mut self, why: String) {
        (self.servers.problem, self.servers.waiting) = (why, false);
        self.refresh();
    }

    fn show_servers(&mut self, game: Hit) {
        self.servers.asked += 1;
        let (asked, place) = (self.servers.asked, game.place);
        self.servers.game = Some(game);
        self.servers.waiting = true;
        self.servers.problem.clear();
        self.servers.list.clear();
        self.fetch_icons();
        self.refresh();
        later(move || web::servers(place), move |app, list| {
            if app.servers.asked != asked {
                return;
            }
            match list {
                Ok(mut list) => {
                    list.retain(|s| s.playing < s.max);
                    sort(&mut list, &app.servers.order);
                    (app.servers.list, app.servers.waiting) = (list, false);
                    app.refresh();
                }
                Err(e) => app.servers_failed(e.0),
            }
        });
    }

    pub fn fill_servers(&self, window: &ui::SettingsWindow) {
        if self.view != Page::Servers {
            return;
        }
        let page = &self.servers;
        let ui = window.global::<ui::Tools>();
        let row = |h: &Hit| {
            let mut detail = Vec::new();
            if h.players > 0 {
                detail.push(tr(&format!("{} playing", thousands(h.players))));
            }
            if let Some(rating) = h.rating {
                detail.push(tr(&format!("{rating}% like it")));
            }
            let icon = page.icons.get(&h.universe);
            ui::GameRow {
                place: h.place.to_string().into(),
                name: h.name.as_str().into(),
                detail: detail.join(", ").into(),
                picture: icon.cloned().unwrap_or_default(),
                has_picture: icon.is_some(),
            }
        };
        ui.set_chosen(page.game.as_ref().map(&row).unwrap_or_default());
        let games: Vec<_> = page.found.as_ref().unwrap_or(&page.recent).iter().map(&row).collect();
        let nothing = page.found.as_ref().is_some_and(Vec::is_empty);
        ui.set_games(ModelRc::from(Rc::new(VecModel::from(games))));
        ui.set_searching(page.found.is_some());
        ui.set_query(page.query.as_str().into());
        ui.set_searched(page.searched.as_str().into());
        let best = page.list.iter().min_by(|a, b| cost(a).total_cmp(&cost(b))).map(|s| s.job.as_str());
        let servers: Vec<_> = page
            .list
            .iter()
            .map(|s| ui::ServerRow {
                job: s.job.as_str().into(),
                players: tr(&format!("{} of {}", s.playing, s.max)).into(),
                share: s.playing as f32 / s.max.max(1) as f32,
                ping: tr(&s.ping.map_or_else(|| "Unknown".into(), |p| format!("{p} ms"))).into(),
                // Nearly every server keeps up, so only the others are worth a word.
                slow: if s.fps >= FULL_SPEED { String::new() } else { tr(&format!("Runs slowly, {:.0} of 60", s.fps)) }.into(),
                note: match page.been.get(&s.job) {
                    Some(at) => tr(&format!("You were here. It is in {at}")),
                    None if best == Some(s.job.as_str()) => tr("Best pick"),
                    None => String::new(),
                }
                .into(),
            })
            .collect();
        let empty = !page.waiting && page.problem.is_empty() && page.game.is_some() && servers.is_empty();
        ui.set_servers(ModelRc::from(Rc::new(VecModel::from(servers))));
        ui.set_order(if page.order.is_empty() { "best" } else { &page.order }.into());
        ui.set_waiting(page.waiting);
        ui.set_problem(
            tr(if nothing {
                "No game by that name. Try other words, or paste the game's link."
            } else if empty {
                "There is no public server with room right now. Look again in a moment."
            } else {
                &page.problem
            })
            .into(),
        );
        let total = match page.list.len() {
            0 => String::new(),
            n @ AT_ONCE.. => format!("{n} with room"),
            n => format::count(n, "server with room", "servers with room"),
        };
        ui.set_total(tr(&total).into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn server(job: &str, playing: u32, ping: Option<u32>, fps: f32) -> GameServer {
        GameServer { job: job.into(), playing, max: 20, ping, fps }
    }

    #[test]
    fn the_best_server_is_near_quick_and_has_room() {
        let mut all = vec![
            server("full", 19, Some(30), 60.0),
            server("slow", 10, Some(30), 35.0),
            server("lonely", 1, Some(30), 60.0),
            server("good", 12, Some(45), 59.9),
            server("far", 12, Some(190), 60.0),
            server("unknown", 12, None, 60.0),
        ];
        let first = |all: &mut Vec<GameServer>, order: &str| {
            sort(all, order);
            all[0].job.clone()
        };
        assert_eq!(first(&mut all, "best"), "good");
        assert_eq!(all.last().unwrap().job, "unknown");
        assert_eq!(first(&mut all, "few"), "lonely");
        assert_eq!(first(&mut all, "many"), "full");
        assert_eq!((first(&mut all, "ping"), all[5].job.as_str()), (all[0].job.clone(), "unknown"));
    }

    #[test]
    fn large_numbers_are_grouped() {
        assert_eq!([0, 999, 1000, 1234567].map(|n| grouped(n, ',')), ["0", "999", "1,000", "1,234,567"]);
    }
}
