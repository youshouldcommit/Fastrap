//! The first page: back to the last servers, the time played, and how Roblox is doing.

use super::app::{App, later, with_app};
use super::format;
use super::preview::Job;
use super::speeds::lasted;
use crate::companion::server_link;
use crate::cover::paint::Facts;
use crate::ui;
use fastrap_core::lang::{self, tr};
use fastrap_core::link::Link;
use fastrap_core::loading;
use fastrap_core::recent::{self, Recent, Visit};
use fastrap_core::settings::Page;
use fastrap_core::{config::Config, deploy, log, performance, system, web};
use slint::{Color, ComponentHandle, ModelRc, VecModel};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const STATUS_PAGE: &str = "https://status.roblox.com";
/// The companion writes when a game ends, and "5 minutes ago" gets older.
const AGAIN: Duration = Duration::from_secs(10);
/// Roblox is not asked how it is doing each time the page is opened.
const STATUS_LASTS: Duration = Duration::from_secs(5 * 60);
const ANSWER_WITHIN: Duration = Duration::from_secs(8);
const MOST_PLAYED: usize = 3;
/// How tall the last game is, at the least and at the most.
const HERO: (f32, f32) = (226.0, 290.0);

#[derive(Default)]
pub struct Home {
    recent: Recent,
    loaded: bool,
    scope: Option<(bool, bool)>,
    generation: u64,
    /// The player is on the first of the servers right now.
    playing: bool,
    /// Parts of Roblox that do not work, once that is known.
    problems: Option<Vec<String>>,
    /// The Roblox that is installed, and whether it is the newest one.
    version: Option<(String, Option<bool>)>,
    checked_install: bool,
    asked: Option<Instant>,
    /// Pictures on this PC: the wide ones, and the square ones.
    covers: HashMap<u64, PathBuf>,
    icons: HashMap<u64, PathBuf>,
    /// What was looked up already, found or not.
    looked_up: HashMap<u64, Instant>,
    wide_requests: HashMap<u64, Instant>,
    timer: slint::Timer,
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

/// "3 h 20 min", and only the hours once there are many.
pub fn played_for(ms: u64) -> String {
    let seconds = ms / 1000;
    tr(&if seconds >= 36_000 { format!("{} h", seconds / 3600) } else { lasted(seconds) })
}

/// A day with its month and year, the way it is written where the language is spoken.
fn day(number: u64) -> String {
    let language = lang::current();
    let picture = match language {
        "ja" | "zh-CN" => "yyyy'年'M'月'd'日'",
        "ko" => "yyyy'년' M'월' d'일'",
        "de" => "d. MMM yyyy",
        "en" => "MMM d, yyyy",
        _ => "d MMM yyyy",
    };
    system::date(number, language, picture)
}

fn card(visit: &Visit, first: bool, playing: bool, now: u64) -> ui::ServerCard {
    let server = &visit.server;
    let back = visit.can_return();
    let ago = format::ago(now.saturating_sub(visit.last()));
    ui::ServerCard {
        label: tr(if playing { "Playing now" } else if back { "Last server" } else { "Last game" }).into(),
        name: name_of(&visit.name, server.place).into(),
        r#where: if back { visit.location.clone() } else { tr("Private server") }.into(),
        when: tr(&match (first, playing) {
            (true, true) => format!("For {}", lasted(now.saturating_sub(server.joined) / 1000)),
            (true, false) => format!("Last played {ago}"),
            // The small cards have less room.
            _ => ago,
        })
        .into(),
        action: tr(if back { "Rejoin" } else { "Play" }).into(),
        place: server.place.to_string().into(),
        job: if back { server.job.as_str() } else { "" }.into(),
        ..Default::default()
    }
}

fn name_of(name: &str, place: u64) -> String {
    if name.is_empty() { tr(&format!("Place {place}")) } else { loading::bare(name).into() }
}

/// Why there is no server to go back to: a title, what to do, the button and what it runs.
fn nothing(config: &Config) -> [&'static str; 4] {
    if !config.follow_games {
        return ["Fastrap is not following your games", "This needs to know which game is running. Fastrap reads that from the log Roblox writes on this PC.", "Enable activity", "follow-on"];
    }
    if !config.remember_servers {
        return ["The last servers are not remembered", "Keeps the last three you were on, so one press takes you back. On this PC only.", "Remember the last servers", "remember-on"];
    }
    ["Ready to play?", "Choose a profile, then start Roblox. Your last three servers will appear here.", "Find a server", "open:Servers"]
}

fn scope(c: &Config) -> (bool, bool) {
    (c.follow_games && c.remember_servers, c.follow_games && c.count_time)
}

fn visible_games(recent: &Recent, (servers, counting): (bool, bool)) -> Vec<u64> {
    let visits = recent.servers.iter().take(recent::SERVERS).filter(|_| servers).map(|v| v.server.universe);
    let games = recent.games.iter().take(MOST_PLAYED).filter(|_| counting).map(|g| g.universe);
    let mut ids: Vec<_> = visits.chain(games).filter(|u| *u != 0).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

impl App {
    /// Reuse Home's pictures. A slider drag must never touch disk or start a web request.
    pub(super) fn preview_game(&self) -> Facts {
        let Some(visit) = self.home.recent.servers.first().filter(|_| scope(&self.config).0) else {
            return Facts::example();
        };
        let (id, mut facts) = super::remembered_game(&self.config, &self.home.recent, visit.server.place, visit.server.universe);
        let Some(path) = self.home.covers.get(&id) else { return Facts::example() };
        facts.cover = Some(path.clone());
        facts.server = visit.location.split(',').next().unwrap_or_default().into();
        facts
    }

    pub fn open_home(&mut self) {
        if self.home.scope.is_none() || self.home.loaded {
            self.read_recent();
        }
        self.home.timer.start(slint::TimerMode::Repeated, AGAIN, || {
            with_app(|app| {
                if app.view != Page::Home {
                    app.home.timer.stop();
                } else if app.window.upgrade().is_some_and(|w| !w.window().is_minimized()) {
                    app.read_recent();
                }
            });
        });
        if self.home.asked.is_none_or(|at| at.elapsed() > STATUS_LASTS) {
            self.home.asked = Some(Instant::now());
            let (paths, channel) = (self.paths.clone(), self.config.channel.clone());
            later(
                move || {
                    let installed = deploy::installed(&paths);
                    let newest = installed.as_ref().and_then(|_| deploy::check_now(&paths, &channel, ANSWER_WITHIN).ok());
                    let version = installed.map(|i| (i.version, newest.map(|n| n.guid == i.guid)));
                    (version, web::problems().map_err(log::line).ok())
                },
                |app, (version, problems)| {
                    (app.home.version, app.home.problems) = (version, problems);
                    app.home.checked_install = true;
                    app.refresh();
                },
            );
        }
    }

    pub(super) fn invalidate_recent(&mut self) {
        self.home.generation = self.home.generation.wrapping_add(1);
        self.home.scope = None;
        self.home.recent = Recent::default();
        self.home.loaded = false;
        self.home.playing = false;
        self.home.looked_up.clear();
        self.home.wide_requests.clear();
        self.home.covers.clear();
        self.home.icons.clear();
        self.refresh();
    }

    fn read_recent(&mut self) {
        let enabled = scope(&self.config);
        self.home.scope = Some(enabled);
        self.home.generation = self.home.generation.wrapping_add(1);
        let number = self.home.generation;
        if enabled == (false, false) {
            self.home.recent = Recent::default();
            self.home.playing = false;
            self.home.loaded = true;
            return;
        }
        let paths = self.paths.clone();
        later(
            move || {
                let recent = recent::load(&paths).map_err(log::line).unwrap_or_default();
                let playing = enabled.0 && recent.servers.first().is_some_and(|v| recent::playing(&paths, v));
                let last = recent.servers.first().filter(|_| enabled.0).map(|v| v.server.universe);
                let cover = last.and_then(|id| Some((id, web::cached_cover(&paths, id)?)));
                let icons: Vec<_> = visible_games(&recent, enabled).into_iter()
                    .filter_map(|id| Some((id, web::cached_icon(&paths, id)?))).collect();
                (recent, playing, cover, icons)
            },
            move |app, (recent, playing, cover, icons)| {
                if app.home.generation != number || scope(&app.config) != enabled {
                    return;
                }
                (app.home.recent, app.home.playing, app.home.loaded) = (recent, playing, true);
                app.home.covers.extend(cover);
                app.home.icons.extend(icons);
                app.look_up_games();
                app.refresh();
            },
        );
    }

    /// The hero may change to a game whose square icon is already known. Never wait for
    /// name or icon requests to finish before showing a wide picture.
    fn look_up_games(&mut self) {
        let enabled = scope(&self.config);
        let recent = &self.home.recent;
        let due = |asked: &HashMap<u64, Instant>, id: u64| asked.get(&id).is_none_or(|at| at.elapsed() >= STATUS_LASTS);
        if let Some(id) = recent.servers.first().filter(|_| enabled.0).map(|v| v.server.universe)
            && id != 0 && due(&self.home.wide_requests, id)
        {
            self.home.wide_requests.insert(id, Instant::now());
            let paths = self.paths.clone();
            later(move || web::covers(&paths, &[id]), |app, covers| {
                if scope(&app.config).0 && !covers.is_empty() {
                    app.home.covers.extend(covers);
                    app.refresh();
                }
            });
        }
        let wanted: Vec<_> = visible_games(recent, enabled).into_iter().filter(|&id| due(&self.home.looked_up, id)).collect();
        if wanted.is_empty() {
            return;
        }
        self.home.looked_up.extend(wanted.iter().map(|&id| (id, Instant::now())));
        let nameless: Vec<u64> = recent.nameless().into_iter().filter(|u| wanted.contains(u)).collect();
        let (paths, read_only) = (self.paths.clone(), self.read_only);
        later(
            move || {
                let names = if nameless.is_empty() { Vec::new() } else { web::games(&nameless).map_err(log::line).unwrap_or_default() };
                if !names.is_empty() && !read_only {
                    let saved = recent::change(&paths, |r| names.iter().for_each(|g| r.name(g.universe, &g.name)));
                    let _ = saved.map_err(log::line);
                }
                (names, web::icons(&paths, &wanted))
            },
            move |app, (names, icons)| {
                if enabled == scope(&app.config) {
                    names.iter().for_each(|g| app.home.recent.name(g.universe, &g.name));
                    app.home.icons.extend(icons);
                    app.refresh();
                }
            },
        );
    }

    pub fn fill_home(&mut self, window: &ui::SettingsWindow, shown: bool) {
        window.set_home(shown);
        if !shown {
            return;
        }
        let (known, counting) = scope(&self.config);
        if self.home.scope != Some((known, counting)) {
            self.read_recent();
        }
        let home = window.global::<ui::Home>();
        self.profiles(&home);
        let theme = window.global::<ui::Theme>();
        let (scale, dpi, now) = (self.scale(), self.dpi(), now());
        let radius = self.config.look.radius.clamp(0.0, 20.0) / 8.0;
        let round = |v: f32, limit: f32| (v * radius).min(limit) * dpi;
        let px = |v: f32| (v * dpi).round().max(1.0) as u32;
        // The cards here stand on the page itself, not inside another card.
        let room = self.room + 32.0 * scale;
        let hero = (room * 0.39).clamp(HERO.0 * scale, HERO.1 * scale).round();
        home.set_hero_height(hero);
        home.set_ready(self.home.loaded);
        home.set_needs_install(self.home.checked_install && self.home.version.is_none());
        home.set_activity(self.config.follow_games);

        let visits: Vec<_> = self.home.recent.servers.iter().filter(|_| known).take(recent::SERVERS).collect();
        let back: Color = theme.get_card();
        let fade = [back.red(), back.green(), back.blue()];
        let wide = |file| Job::Hero { file, w: px(room), h: px(hero), radius: round(18.0, 28.0), fade };
        let cover = visits.first().and_then(|v| self.home.covers.get(&v.server.universe)).cloned();
        let hero_picture = self.pictures.get(wide(cover));
        home.set_art(hero_picture.unwrap_or_default());
        let mut cards = Vec::new();
        for (i, &visit) in visits.iter().enumerate() {
            let mut one = card(visit, i == 0, i == 0 && self.home.playing, now);
            let universe = visit.server.universe;
            if i != 0 && let Some(picture) = self.square(universe, px(62.0 * scale), round(10.0, 14.0)).and_then(|job| self.pictures.get(job)) {
                (one.picture, one.has_picture) = (picture, true);
            }
            cards.push(one);
        }
        let mut cards = cards.into_iter();
        home.set_last(cards.next().unwrap_or_default());
        home.set_others(ModelRc::from(Rc::new(VecModel::from(cards.collect::<Vec<_>>()))));
        let [title, help, button, verb] = nothing(&self.config);
        home.set_empty_title(tr(title).into());
        home.set_empty_help(tr(help).into());
        home.set_empty_button(tr(button).into());
        home.set_empty_verb(verb.into());
        let trouble = self.home.problems.as_ref().filter(|p| !p.is_empty()).map(|p| tr(&format!("Roblox is having problems. Affected: {}", p.join(", "))));
        home.set_trouble(trouble.unwrap_or_default().into());

        // The game being played counts from the start, not only once it has ended.
        let mut time = self.home.recent.clone();
        if counting && self.home.playing && let Some(visit) = visits.first() {
            time.count(&visit.server, "", now);
        }
        home.set_counting(counting);
        home.set_total(played_for(time.total).into());
        let since = if time.since == 0 { String::new() } else { tr(&format!("since {}", day(system::local_ms(time.since) / 86_400_000))) };
        home.set_since(since.into());
        let week = time.week(now);
        let sum: u64 = week.iter().map(|d| d.1).sum();
        // Nothing yet is said once, and an old sum means little while nothing is counted.
        let told = home.get_counting() && sum > 0;
        home.set_week(if told { tr(&format!("{} in the last 7 days", played_for(sum))) } else { String::new() }.into());
        let most = week.iter().map(|d| d.1).max().unwrap_or(0).max(1);
        let days: Vec<_> = week
            .iter()
            .enumerate()
            .map(|(i, (number, ms))| ui::DayBar {
                name: if i == 6 { tr("Today") } else { system::date(*number, lang::current(), "ddd") }.into(),
                time: played_for(*ms).into(),
                share: *ms as f32 / most as f32,
                today: i == 6,
            })
            .collect();
        // In place, or the bar under the pointer would be a new one every few seconds.
        self.days(&home, days);
        let mut games = Vec::new();
        for game in time.games.iter().take(MOST_PLAYED).filter(|_| counting) {
            let picture = self.square(game.universe, px(38.0 * scale), round(10.0, 14.0)).and_then(|job| self.pictures.get(job));
            games.push(ui::TopGame {
                name: name_of(&game.name, game.place).into(),
                time: played_for(game.ms).into(),
                place: game.place.to_string().into(),
                has_picture: picture.is_some(),
                picture: picture.unwrap_or_default(),
            });
        }
        self.games(&home, games);

        let measured = visits.first().filter(|_| self.config.measure_speed).and_then(|v| v.speed.as_ref().filter(|s| s.seconds > 0).map(|s| (v, s)));
        let action = performance::limit_action(&self.config, &self.xml);
        let near_limit = measured.is_some_and(|(_, speed)| {
            speed.seconds >= fastrap_core::speed::ENOUGH && speed.held_limit().is_some_and(|cap| {
                self.config.setup.roblox.get("FramerateCap") == Some(&cap.to_string())
            })
        });
        home.set_near_limit(near_limit);
        home.set_high_limit(performance::HIGH_LIMIT.to_string().into());
        home.set_can_raise(action == Some(performance::LimitAction::Raise));
        home.set_previous_limit(match action {
            Some(performance::LimitAction::Restore(Some(limit))) => tr(&format!("{limit} FPS")).into(),
            Some(performance::LimitAction::Restore(None)) => tr("Auto").into(),
            _ => Default::default(),
        });
        let ran = measured.map(|(v, s)| match &v.renderer {
            Some(test) if self.config.renderer_test => tr(test.status()),
            _ => tr(&format!("{}, {} measured", name_of(&v.name, v.server.place), lasted(s.seconds.into()))),
        });
        home.set_ran(ran.unwrap_or_default().into());
        if let Some((_, speed)) = measured {
            home.set_fps(format!("{:.0}", speed.fps).into());
            home.set_low(format!("{:.0}", speed.low).into());
            home.set_ping(speed.ping.map(|p| tr(&format!("{p} ms"))).unwrap_or_default().into());
        }
    }

    /// Roblox seldom has problems when a picture of them is needed.
    #[cfg(debug_assertions)]
    pub fn trouble(&mut self, part: &str) {
        self.home.problems = Some(vec![part.into()]);
        self.refresh();
    }

    fn square(&self, universe: u64, size: u32, radius: f32) -> Option<Job> {
        self.home.icons.get(&universe).map(|file| Job::Cover { file: file.clone(), w: size, h: size, radius })
    }

    /// What the panel says about Roblox: a sentence, and a few facts by their names.
    pub fn roblox_now(&self) -> (String, Vec<(&'static str, String)>) {
        let text = match &self.home.problems {
            None => String::new(),
            Some(none) if none.is_empty() => tr("Roblox's servers are working."),
            Some(parts) => tr(&format!("Roblox is having problems. Affected: {}", parts.join(", "))),
        };
        let version = match &self.home.version {
            None if self.home.checked_install => tr("Not installed yet"),
            None => String::new(),
            Some((_, Some(true))) => tr("Up to date"),
            Some((_, Some(false))) => tr("Updates on the next start"),
            Some((version, None)) => version.clone(),
        };
        let mut facts = Vec::new();
        if !version.is_empty() {
            facts.push(("Version", version));
        }
        facts.push(("Play on roblox.com opens", tr(if self.config.handle_links { "Fastrap" } else { "Another program" })));
        facts.push(("Changed settings", super::model::changed(&self.config).len().to_string()));
        (text, facts)
    }

    pub fn home_verb(&mut self, verb: &str, id: &str, arg: &str) {
        match verb {
            "home-profile" => {
                self.edit("home-profile", "Performance profile", false, |config| performance::choose(config, id));
            }
            "home-limit" => {
                let xml = self.xml.clone();
                self.edit("roblox.FramerateCap", "FPS limit", false, |config| performance::toggle_limit(config, &xml));
            }
            "home-status" if !self.read_only => system::open(STATUS_PAGE),
            "home-screenshots" => match system::screenshots() {
                Ok(folder) if self.read_only => drop(folder),
                Ok(folder) => system::open(&folder.to_string_lossy()),
                Err(e) => self.toast(e.0, ""),
            },
            "home-open" => self.open_link(&Link::page(id)),
            "home-invite" => {
                let Some(visit) = self.home.recent.servers.iter().find(|v| v.server.job == arg) else { return };
                let (Some(link), Some(window)) = (server_link(&visit.server), self.window.upgrade()) else { return };
                window.invoke_copy_text(link.into());
                window.invoke_focus_keys();
                self.toast("Copied a link to this server".into(), "");
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastrap_core::activity::Server;

    const MINUTE: u64 = 60_000;

    fn visit(private: bool) -> Visit {
        let server = Server { universe: 1, place: 10, job: "ab-1".into(), joined: 5 * MINUTE, private, ..Default::default() };
        Visit { server, name: "DOORS".into(), location: "Ashburn, US".into(), left: 20 * MINUTE, ..Default::default() }
    }

    #[test]
    fn a_card_says_where_and_when() {
        let one = card(&visit(false), true, false, 24 * MINUTE);
        assert_eq!([&one.label, &one.r#where, &one.when, &one.action, &one.job], ["Last server", "Ashburn, US", "Last played 4 minutes ago", "Rejoin", "ab-1"]);
        let one = card(&visit(true), true, false, 24 * MINUTE);
        assert_eq!([&one.label, &one.r#where, &one.action, &one.job], ["Last game", "Private server", "Play", ""], "nobody can be sent back there");
        let mut here = visit(false);
        here.left = 0;
        let one = card(&here, true, true, 24 * MINUTE);
        assert_eq!([&one.label, &one.when], ["Playing now", "For 19 minutes"]);
        here.name.clear();
        assert_eq!(card(&here, false, false, 24 * MINUTE).name, "Place 10");
    }

    #[test]
    fn long_times_are_only_hours() {
        assert_eq!([0, 30 * MINUTE, 200 * MINUTE, 7440 * MINUTE].map(played_for), ["0 seconds", "30 minutes", "3 h 20 min", "124 h"]);
    }

    #[test]
    fn only_visible_games_are_looked_up() {
        let mut recent = Recent::default();
        recent.servers.push(visit(false));
        recent.games.push(recent::Time { universe: 2, ..Default::default() });
        let mut c = Config::default();
        assert_eq!(visible_games(&recent, scope(&c)), [1, 2]);
        c.count_time = false;
        assert_eq!(visible_games(&recent, scope(&c)), [1]);
        c.count_time = true;
        c.remember_servers = false;
        assert_eq!(visible_games(&recent, scope(&c)), [2]);
        c.follow_games = false;
        assert!(visible_games(&recent, scope(&c)).is_empty());
    }

    #[test]
    fn an_empty_page_says_what_to_do() {
        let mut c = Config::default();
        assert_eq!(nothing(&c)[3], "open:Servers");
        c.remember_servers = false;
        assert_eq!(nothing(&c)[3], "remember-on");
        c.follow_games = false;
        assert_eq!(nothing(&c)[3], "follow-on");
    }
}
