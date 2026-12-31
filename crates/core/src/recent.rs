//! The last few servers and the time played. Kept in a small file of its own, so both work
//! without the list of played games.

use crate::activity::{self, Server};
use crate::config::{load_json, save_json};
use crate::{Context, Result, history, link::Link, paths::Paths, session, speed::Speed, system};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};

/// How many servers are remembered.
pub const SERVERS: usize = 3;
/// Whoever leaves a server this soon for another of the same game was only passing through.
const PASSING: u64 = 60_000;
const DAY: u64 = 86_400_000;
const DAYS: usize = 31;
/// Roblox can be started and read more than once; this many games back are recognised.
const COUNTED: usize = 50;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Visit {
    pub server: Server,
    pub name: String,
    pub location: String,
    /// 0 while the player is there, and after a crash.
    pub left: u64,
    /// How it ran, when that was measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renderer: Option<crate::renderer::Trial>,
}

impl Visit {
    pub fn last(&self) -> u64 {
        self.left.max(self.server.joined)
    }

    /// Whether Roblox lets the player back into this very server.
    pub fn can_return(&self) -> bool {
        !self.server.private && !self.server.job.is_empty()
    }

    /// Back to the server, or into the game when that is not possible.
    pub fn link(&self) -> Link {
        if self.can_return() { Link::server(self.server.place, &self.server.job) } else { Link::game(self.server.place) }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Time {
    pub universe: u64,
    pub place: u64,
    pub name: String,
    pub ms: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Recent {
    /// The last one first.
    pub servers: Vec<Visit>,
    /// Milliseconds in games, altogether.
    pub total: u64,
    /// When counting started. 0 before the first game.
    pub since: u64,
    /// Milliseconds by day, counted from 1970 in local time.
    pub days: BTreeMap<u64, u64>,
    /// The most played first.
    pub games: Vec<Time>,
    /// When the last counted games were joined, so that none counts twice.
    counted: Vec<u64>,
}

fn same_game(a: &Server, universe: u64, place: u64) -> bool {
    a.place == place || (a.universe != 0 && a.universe == universe)
}

impl Recent {
    /// The player is on this server now.
    pub fn enter(&mut self, visit: Visit) {
        let new = &visit.server;
        // Roblox's log is read again from the start after Fastrap was replaced.
        let before = |v: &Visit| v.left != 0 && ((v.server.job == new.job && v.server.joined == new.joined) || (new.private && new.joined < v.left));
        if self.servers.iter().any(before) {
            return;
        }
        let same = |v: &Visit| same_game(&v.server, new.universe, new.place);
        let known = self.servers.iter().position(|v| v.server.job == new.job);
        // Nobody can be sent back to a private server, so the public one of that game stays.
        let instead = || self.servers.iter().position(|v| new.private && v.can_return() && same(v));
        let next = match known.or_else(instead) {
            Some(at) => {
                let mut old = self.servers.remove(at);
                (old.left, old.speed, old.renderer) = (0, None, None);
                if old.server.job == new.job {
                    old.server = visit.server;
                }
                old.name = if visit.name.is_empty() { old.name } else { visit.name };
                old.location = if visit.location.is_empty() { old.location } else { visit.location };
                old
            }
            None => {
                let passed = |v: &Visit| v.left != 0 && v.left < v.server.joined.saturating_add(PASSING);
                if self.servers.first().is_some_and(|v| same(v) && passed(v)) {
                    self.servers.remove(0);
                }
                self.servers.retain(|v| v.can_return() || !same(v));
                visit
            }
        };
        self.servers.insert(0, next);
        self.servers.truncate(SERVERS);
    }

    /// The visit to this server, or to the one that stands for it.
    fn visit(&mut self, server: &Server) -> Option<&mut Visit> {
        let own = self.servers.iter().position(|v| v.server.job == server.job);
        let at = own.or_else(|| self.servers.iter().position(|v| server.private && same_game(&v.server, server.universe, server.place)))?;
        self.servers.get_mut(at)
    }

    pub fn leave(&mut self, server: &Server, left: u64, speed: Option<Speed>) {
        self.finish(server, left, speed, None);
    }

    pub fn finish(&mut self, server: &Server, left: u64, speed: Option<Speed>, renderer: Option<crate::renderer::Trial>) {
        if let Some(visit) = self.visit(server).filter(|v| v.left == 0) {
            (visit.left, visit.speed) = (left, speed);
            if visit.server.place == server.place {
                visit.renderer = renderer;
            }
        }
    }

    /// What was looked up after joining.
    pub fn describe(&mut self, server: &Server, name: &str, location: &str) {
        let Some(visit) = self.visit(server) else { return };
        if !name.is_empty() {
            visit.name = name.into();
        }
        if !location.is_empty() && visit.server.job == server.job {
            visit.location = location.into();
        }
    }

    /// Adds a game's time, once.
    pub fn count(&mut self, server: &Server, name: &str, left: u64) {
        // What was forgotten halfway through a game stays forgotten.
        let from = server.joined.max(self.since);
        if server.joined == 0 || left <= from || self.counted.contains(&server.joined) {
            return;
        }
        if self.since == 0 {
            self.since = from;
        }
        self.counted.insert(0, server.joined);
        self.counted.truncate(COUNTED);
        let ms = left - from;
        self.total = self.total.saturating_add(ms);
        let (mut at, end) = (system::local_ms(from), system::local_ms(left));
        while at < end {
            let until = end.min((at / DAY + 1) * DAY);
            *self.days.entry(at / DAY).or_default() += until - at;
            at = until;
        }
        while self.days.len() > DAYS {
            self.days.pop_first();
        }
        match self.games.iter_mut().find(|g| same_game(server, g.universe, g.place)) {
            Some(game) => {
                game.ms = game.ms.saturating_add(ms);
                if !name.is_empty() {
                    game.name = name.into();
                }
            }
            None => self.games.push(Time { universe: server.universe, place: server.place, name: name.into(), ms }),
        }
        self.games.sort_by_key(|g| std::cmp::Reverse(g.ms));
    }

    /// The last seven days up to `now`, today last: each one's number and its milliseconds.
    pub fn week(&self, now: u64) -> [(u64, u64); 7] {
        let today = system::local_ms(now) / DAY;
        std::array::from_fn(|i| {
            let day = today.saturating_sub(6 - i as u64);
            (day, self.days.get(&day).copied().unwrap_or(0))
        })
    }

    pub fn nameless(&self) -> Vec<u64> {
        let servers = self.servers.iter().filter(|v| v.name.is_empty()).map(|v| v.server.universe);
        let games = self.games.iter().filter(|g| g.name.is_empty()).map(|g| g.universe);
        let mut all: Vec<u64> = servers.chain(games).filter(|u| *u != 0).collect();
        all.sort_unstable();
        all.dedup();
        all
    }

    pub fn name(&mut self, universe: u64, name: &str) {
        for visit in self.servers.iter_mut().filter(|v| v.server.universe == universe) {
            visit.name = name.into();
        }
        for game in self.games.iter_mut().filter(|g| g.universe == universe) {
            game.name = name.into();
        }
    }
}

/// What is remembered. The first time that is what the played games and Roblox's own logs
/// still know.
pub fn load(paths: &Paths) -> Result<Recent> {
    // Already saved snapshots are replaced atomically. Only the first read is a write.
    if paths.recent().try_exists()? {
        return load_json(&paths.recent());
    }
    change(paths, |_| {})
}

/// Home looks up names while the companion records games. Lock a separate file because
/// saving replaces recent.json itself. Dropping the handle also releases the lock on error.
fn lock(paths: &Paths) -> Result<File> {
    fs::create_dir_all(&paths.root)?;
    let file = File::options().create(true).truncate(false).write(true).open(paths.recent().with_extension("lock"))
        .context("Could not open the lock for recent games. Check that Fastrap can write to its folder")?;
    file.lock().context("Could not lock recent games. Try again")?;
    Ok(file)
}

pub fn change(paths: &Paths, edit: impl FnOnce(&mut Recent)) -> Result<Recent> {
    let _held = lock(paths)?;
    let path = paths.recent();
    // Another writer may have finished the import or cleared the list while we waited.
    let mut recent = if path.try_exists()? { load_json(&path)? } else { from_before(paths) };
    edit(&mut recent);
    save_json(&path, &recent)?;
    Ok(recent)
}

/// Forgets everything, also what `load` could find again.
pub fn clear(paths: &Paths, now: u64) -> Result<()> {
    let _held = lock(paths)?;
    save_json(&paths.recent(), &Recent { since: now, ..Default::default() })?;
    // The copy kept for a damaged file would still have it.
    match fs::remove_file(paths.recent().with_extension("bak")) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

/// The game a running Roblox is in, when this is the server it is on.
pub fn playing(paths: &Paths, visit: &Visit) -> bool {
    let session = session::load(paths);
    visit.left == 0 && visit.server.joined >= session.started && system::is_running_since(session.pid, session.started)
}

fn from_before(paths: &Paths) -> Recent {
    let mut all: Vec<history::Session> = history::sessions(paths, usize::MAX);
    // The game being played is counted when it ends.
    let session = session::load(paths);
    let live = system::is_running_since(session.pid, session.started).then(|| activity::log_of(paths, session.started)).flatten();
    for log in activity::logs(paths) {
        let running = live.as_ref() == Some(&log);
        for (server, left, ended) in activity::sessions_in(log) {
            if (ended || !running) && !all.iter().any(|s| s.server.joined == server.joined) {
                all.push(history::Session { server, left, ..Default::default() });
            }
        }
    }
    all.sort_by_key(|s| s.server.joined);
    let mut recent = Recent::default();
    for s in all {
        recent.count(&s.server, &s.name, s.left);
        recent.enter(Visit { server: s.server.clone(), name: s.name, location: s.location, ..Default::default() });
        recent.finish(&s.server, s.left, s.speed, s.renderer);
    }
    recent
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60_000;
    /// Noon on a day in 2026.
    const NOON: u64 = 1_798_372_800_000;

    fn server(universe: u64, job: &str, joined: u64) -> Server {
        Server { universe, place: universe * 10, job: job.into(), joined, ..Default::default() }
    }

    fn play(r: &mut Recent, server: Server, minutes: u64) {
        let left = server.joined + minutes * MINUTE;
        r.enter(Visit { server: server.clone(), name: format!("Game {}", server.universe), ..Default::default() });
        r.count(&server, "", left);
        r.leave(&server, left, None);
    }

    fn jobs(r: &Recent) -> Vec<&str> {
        r.servers.iter().map(|v| v.server.job.as_str()).collect()
    }

    #[test]
    fn only_the_last_three_servers_stay() {
        let mut r = Recent::default();
        for (n, job) in ["a", "b", "c", "d"].into_iter().enumerate() {
            play(&mut r, server(n as u64 + 1, job, NOON + n as u64 * 100 * MINUTE), 10);
        }
        assert_eq!(jobs(&r), ["d", "c", "b"]);
        // The same server again moves up instead of appearing twice.
        play(&mut r, server(3, "c", NOON + 500 * MINUTE), 10);
        assert_eq!(jobs(&r), ["c", "d", "b"]);
        assert_eq!((r.servers[0].server.joined, r.servers[0].left), (NOON + 500 * MINUTE, NOON + 510 * MINUTE));
        // Two servers of one game are two servers.
        play(&mut r, server(3, "e", NOON + 600 * MINUTE), 10);
        assert_eq!(jobs(&r), ["e", "c", "d"]);
    }

    #[test]
    fn private_servers_do_not_push_out_the_public_one() {
        let hidden = |job: &str, at: u64| Server { private: true, ..server(1, job, at) };
        let mut r = Recent::default();
        play(&mut r, server(1, "lobby", NOON), 5);
        play(&mut r, server(2, "other", NOON + 10 * MINUTE), 5);
        play(&mut r, hidden("match", NOON + 20 * MINUTE), 5);
        assert_eq!(jobs(&r), ["lobby", "other"]);
        assert_eq!(r.servers[0].left, NOON + 25 * MINUTE);
        assert!(r.servers[0].can_return());
        // One of a game not in the list is listed, until there is a public one.
        play(&mut r, Server { private: true, ..server(3, "mine", NOON + 30 * MINUTE) }, 5);
        assert!(!r.servers[0].can_return());
        play(&mut r, server(3, "public", NOON + 40 * MINUTE), 5);
        assert_eq!(jobs(&r), ["public", "lobby", "other"]);
    }

    #[test]
    fn an_old_game_read_again_changes_nothing() {
        let mut r = Recent::default();
        play(&mut r, server(1, "a", NOON), 5);
        play(&mut r, server(2, "b", NOON + 10 * MINUTE), 5);
        let before = r.clone();
        for (universe, job, at) in [(1, "a", NOON), (2, "b", NOON + 10 * MINUTE)] {
            let s = server(universe, job, at);
            r.enter(Visit { server: s.clone(), ..Default::default() });
            r.count(&s, "", NOON + 90 * MINUTE);
            r.leave(&s, NOON + 90 * MINUTE, None);
        }
        assert_eq!(r, before);
    }

    #[test]
    fn servers_passed_through_are_dropped() {
        let mut r = Recent::default();
        let lobby = server(1, "lobby", NOON);
        r.enter(Visit { server: lobby.clone(), ..Default::default() });
        r.leave(&lobby, NOON + 20_000, None);
        play(&mut r, server(1, "world", NOON + 25_000), 30);
        assert_eq!(jobs(&r), ["world"]);
    }

    #[test]
    fn time_is_counted_once_by_day_and_by_game() {
        let mut r = Recent::default();
        play(&mut r, server(1, "a", NOON), 30);
        play(&mut r, server(2, "b", NOON + 60 * MINUTE), 45);
        play(&mut r, server(1, "a", NOON), 30);
        assert_eq!(r.total, 75 * MINUTE);
        assert_eq!(r.games.iter().map(|g| (g.universe, g.ms / MINUTE)).collect::<Vec<_>>(), [(2, 45), (1, 30)]);
        // A night of 24 hours falls on two days, whatever the time zone.
        play(&mut r, server(1, "c", NOON + 600 * MINUTE), 24 * 60);
        assert_eq!(r.days.values().sum::<u64>(), r.total);
        assert!(r.days.len() >= 2 && r.days.values().all(|ms| *ms <= DAY));
        assert_eq!(r.games[0].universe, 1);
        let week = r.week(NOON + 600 * MINUTE + DAY);
        assert_eq!(week.iter().map(|(_, ms)| ms).sum::<u64>(), r.total);
        assert_eq!(r.week(NOON + 30 * DAY).iter().map(|(_, ms)| ms).sum::<u64>(), 0);
    }

    #[test]
    fn nonsense_times_do_not_count() {
        let mut r = Recent::default();
        r.count(&server(1, "a", 0), "", NOON);
        r.count(&server(1, "a", NOON), "", NOON - 1);
        assert_eq!(r, Recent::default());
    }

    #[test]
    fn names_arrive_later() {
        let mut r = Recent::default();
        let s = server(5, "a", NOON);
        r.enter(Visit { server: s.clone(), ..Default::default() });
        r.count(&s, "", NOON + MINUTE);
        assert_eq!(r.nameless(), [5]);
        r.describe(&s, "", "Paris, FR");
        r.name(5, "Doors");
        assert_eq!((r.servers[0].name.as_str(), r.servers[0].location.as_str(), r.games[0].name.as_str()), ("Doors", "Paris, FR", "Doors"));
        assert!(r.nameless().is_empty());
    }

    #[test]
    fn a_name_lookup_and_a_game_ending_keep_both_changes() {
        let dir = tempfile::tempdir().unwrap();
        let paths = &Paths::at(dir.path());
        let (start, next) = std::sync::mpsc::sync_channel(0);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                next.recv().unwrap();
                change(paths, |r| r.name(1, "Doors")).unwrap();
            });
            change(paths, move |r| {
                let other = File::options().write(true).open(paths.recent().with_extension("lock")).unwrap();
                assert!(matches!(other.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
                start.send(()).unwrap();
                play(r, server(1, "a", NOON), 10);
            }).unwrap();
        });
        let r = load(paths).unwrap();
        assert_eq!((r.total, r.servers[0].name.as_str(), r.games[0].name.as_str()), (10 * MINUTE, "Doors", "Doors"));
    }

    #[test]
    fn a_clear_waits_for_edits_and_forgets_the_backup_too() {
        let dir = tempfile::tempdir().unwrap();
        let paths = &Paths::at(dir.path());
        change(paths, |r| play(r, server(1, "a", NOON), 10)).unwrap();
        let when = NOON + 25 * MINUTE;
        let (start, next) = std::sync::mpsc::sync_channel(0);
        std::thread::scope(|scope| {
            scope.spawn(move || {
                next.recv().unwrap();
                clear(paths, when).unwrap();
            });
            change(paths, move |r| {
                start.send(()).unwrap();
                r.name(1, "Doors");
            }).unwrap();
        });
        change(paths, |r| r.name(1, "An even later answer")).unwrap();
        assert_eq!(load(paths).unwrap(), Recent { since: when, ..Default::default() });
        assert!(!paths.recent().with_extension("bak").exists());
    }

    #[test]
    fn the_first_time_it_starts_from_what_is_known() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let session = history::Session { server: server(1, "a", NOON), name: "Doors".into(), left: NOON + 10 * MINUTE, ..Default::default() };
        history::add(&paths, &session).unwrap();
        std::fs::create_dir_all(paths.roblox_logs()).unwrap();
        let line = |time: &str, text: &str| format!("2026-12-28T{time}.000Z,1.0,1,6 {text}\n");
        let log = [
            line("10:00:00", "[FLog::Output] ! Joining game 'b0b' place 77 at 10.0.0.1"),
            line("10:00:01", "[FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:77, universeid:7, "),
            line("10:00:02", "[FLog::Network] serverId: 128.116.48.33|1"),
            line("10:20:02", "[FLog::Other] the last line before a crash"),
        ];
        std::fs::write(paths.roblox_logs().join("0.1_Player_ABC_last.log"), log.concat()).unwrap();
        let r = load(&paths).unwrap();
        assert_eq!(jobs(&r), ["b0b", "a"]);
        assert_eq!((r.total, r.nameless()), (30 * MINUTE, vec![7]));
        clear(&paths, NOON).unwrap();
        assert_eq!(load(&paths).unwrap(), Recent { since: NOON, ..Default::default() }, "what was forgotten does not come back");
    }

    #[test]
    fn forgetting_during_a_game_only_counts_the_rest() {
        let mut r = Recent { since: NOON + 10 * MINUTE, ..Default::default() };
        r.count(&server(1, "a", NOON), "", NOON + 15 * MINUTE);
        assert_eq!(r.total, 5 * MINUTE);
    }
}
