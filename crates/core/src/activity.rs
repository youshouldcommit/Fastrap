//! Follows Roblox's log file to know which game is running.

use crate::log::days;
use crate::paths::Paths;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader};
use std::os::windows::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Server {
    pub place: u64,
    pub universe: u64,
    pub job: String,
    pub ip: String,
    pub private: bool,
    /// Milliseconds since 1970.
    pub joined: u64,
    /// When the server itself started.
    pub started: Option<u64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The player picked a game, and Roblox looks for a server.
    Launching,
    /// It found one. Only the place and the job are known for sure.
    Joining(Server),
    Joined(Server),
    /// The server's start time arrived after joining.
    ServerStarted(u64),
    Left(Server),
    /// JSON sent by the game with the BloxstrapRPC convention.
    Message(String),
}

const MESSAGE_LIMIT: usize = 4 * 1024;
/// A game can print text that looks like Roblox's own log lines. Real joins are never this
/// close together, nor are lines dated ahead of the clock.
const JOIN_APART: u64 = 2000;
const CLOCK_SLACK: u64 = 60_000;
/// `JoinTypeId` values Roblox uses when it sends a player to a reserved server.
const RESERVED_JOINS: [u32; 2] = [4, 6];

/// Pure state machine over log lines.
#[derive(Debug, Default)]
pub struct Follower {
    graphics: crate::renderer::Graphics,
    current: Option<Server>,
    pending: Option<Server>,
    reserved_next: bool,
    /// A game is sending the player on, which it shows in its own way.
    teleports: bool,
    last_message: Option<u64>,
    last_join: Option<u64>,
}

impl Follower {
    pub fn feed(&mut self, line: &str) -> Option<Event> {
        let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        self.feed_at(line, clock)
    }

    fn feed_at(&mut self, line: &str, clock: u64) -> Option<Event> {
        let (head, text) = line.trim_end().split_once(' ')?;
        // Most lines are unrelated output. Only parse a date for a recognized event,
        // still rejecting continuations without a timestamp before changing state.
        let stamp = || millis(head.split(',').next()?);

        if let Some(rest) = text.strip_prefix("[FLog::Graphics] ") {
            stamp()?;
            self.graphics.observe(rest, self.current.is_some());
        } else if let Some(rest) = text.strip_prefix("[FLog::Output] ! Joining game '") {
            let now = stamp()?;
            let too_soon = self.last_join.is_some_and(|last| now < last.saturating_add(JOIN_APART));
            if too_soon || now > clock.saturating_add(CLOCK_SLACK) {
                return None;
            }
            let mut server = joining(rest)?;
            server.private = std::mem::take(&mut self.reserved_next);
            self.pending = Some(server.clone());
            if let Some(left) = self.current.take() {
                return Some(Event::Left(left));
            }
            return (!self.teleports).then_some(Event::Joining(server));
        }
        if let Some(rest) = text.strip_prefix("[FLog::GameJoinLoadTime] Report game_join_loadtime:") {
            stamp()?;
            let server = self.pending.as_mut()?;
            for (key, value) in rest.split(',').filter_map(|p| p.trim().split_once(':')) {
                match key {
                    "universeid" => server.universe = value.parse().unwrap_or(0),
                    "referral_page" => server.private |= value.contains("RequestPrivateGame"),
                    _ => {}
                }
            }
        } else if let Some(rest) = text.strip_prefix("[FLog::Network] UDMUX Address = ") {
            stamp()?;
            self.pending.as_mut()?.ip = rest.split(',').next()?.trim().into();
        } else if let Some(rest) = text.strip_prefix("[FLog::Network] serverId: ") {
            let now = stamp()?;
            let mut server = self.pending.take()?;
            if let Some((ip, _)) = rest.split_once('|') {
                server.ip = ip.trim().into();
            }
            server.joined = now;
            self.last_join = Some(now);
            self.teleports = false;
            self.current = Some(server.clone());
            return Some(Event::Joined(server));
        } else if let Some(rest) = text.strip_prefix("[FLog::Output] Server Prefix: ") {
            stamp()?;
            let started = rest.split('_').find_map(compact_millis)?;
            if let Some(server) = self.pending.as_mut() {
                server.started = Some(started);
            } else if let Some(server) = self.current.as_mut().filter(|s| s.started != Some(started)) {
                server.started = Some(started);
                return Some(Event::ServerStarted(started));
            }
        } else if text.starts_with("[FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl") {
            stamp()?;
            self.teleports = true;
            self.reserved_next = join_type(text).is_some_and(|t| RESERVED_JOINS.contains(&t));
        } else if text.starts_with("[FLog::Network] Time to disconnect replication data:") {
            stamp()?;
            return self.current.take().map(Event::Left);
        } else if text.starts_with("[FLog::SingleSurfaceApp] launchUGCGame:") {
            stamp()?;
            return (self.current.is_none() && self.pending.is_none() && !self.teleports).then_some(Event::Launching);
        } else if text.starts_with("[FLog::SingleSurfaceApp] leaveUGCGameInternal") {
            stamp()?;
            self.teleports = false;
            self.pending = None;
            self.reserved_next = false;
            return self.current.take().map(Event::Left);
        } else if let Some(json) = text.strip_prefix("[FLog::CreatorOutput] [BloxstrapRPC] ") {
            let now = stamp()?;
            if now > clock.saturating_add(CLOCK_SLACK) {
                return None;
            }
            return self.message(json.trim(), now);
        }
        None
    }

    pub fn current(&self) -> Option<&Server> {
        self.current.as_ref()
    }

    pub fn graphics(&self) -> &crate::renderer::Graphics {
        &self.graphics
    }

    fn message(&mut self, json: &str, now: u64) -> Option<Event> {
        let too_soon = self.last_message.is_some_and(|last| now < last.saturating_add(1000));
        if self.current.is_none() || too_soon || json.len() > MESSAGE_LIMIT {
            return None;
        }
        serde_json::from_str::<serde_json::Value>(json).ok().filter(serde_json::Value::is_object)?;
        self.last_message = Some(now);
        Some(Event::Message(json.into()))
    }
}

/// `<job>' place <id> at <ip>`
fn joining(rest: &str) -> Option<Server> {
    let (job, rest) = rest.split_once('\'')?;
    let (place, ip) = rest.strip_prefix(" place ")?.split_once(" at ")?;
    if job.is_empty() || !job.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        return None;
    }
    Some(Server { job: job.into(), place: place.parse().ok()?, ip: ip.trim().into(), ..Default::default() })
}

/// The join script url carries JSON whose quotes may or may not be percent-encoded.
fn join_type(text: &str) -> Option<u32> {
    let rest = &text[text.find("JoinTypeId")? + "JoinTypeId".len()..];
    let rest = rest.strip_prefix("%22").or_else(|| rest.strip_prefix('"')).unwrap_or(rest);
    let rest = rest.strip_prefix("%3a").or_else(|| rest.strip_prefix("%3A")).or_else(|| rest.strip_prefix(':'))?;
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn number(text: &str, at: std::ops::Range<usize>) -> Option<u32> {
    let part = text.get(at)?;
    part.bytes().all(|b| b.is_ascii_digit()).then(|| part.parse().ok())?
}

fn moment(y: u32, mo: u32, d: u32, h: u32, mi: u32, s: u32, ms: u32) -> Option<u64> {
    if y < 1970 || !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    let seconds = days(i64::from(y), mo, d) as u64 * 86_400 + u64::from(h * 3600 + mi * 60 + s);
    Some(seconds * 1000 + u64::from(ms))
}

/// `2026-12-28T04:28:50.572Z`
fn millis(t: &str) -> Option<u64> {
    let n = |at| number(t, at);
    moment(n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?, n(20..23)?)
}

/// `20261228T034918Z`
fn compact_millis(t: &str) -> Option<u64> {
    if t.len() != 16 || t.get(8..9) != Some("T") || !t.ends_with('Z') {
        return None;
    }
    let n = |at| number(t, at);
    moment(n(0..4)?, n(4..6)?, n(6..8)?, n(9..11)?, n(11..13)?, n(13..15)?, 0)
}

const LINE_LIMIT: usize = 64 * 1024;
const READ_LIMIT: usize = 1024 * 1024;
/// The note of when a Roblox was started can be a moment late.
const LOG_SLACK: u64 = 500;

/// Reads new complete lines from a growing file.
#[derive(Debug)]
pub struct Tail {
    file: BufReader<File>,
    partial: Vec<u8>,
}

impl Tail {
    pub fn open(path: PathBuf) -> std::io::Result<Self> {
        // Read, write and delete sharing, so Roblox can still write, rename and clean up its log.
        let file = OpenOptions::new().read(true).share_mode(1 | 2 | 4).open(path)?;
        Ok(Self { file: BufReader::with_capacity(LINE_LIMIT, file), partial: Vec::new() })
    }

    /// Borrows complete lines straight from the read buffer. A line spanning reads
    /// needs its own buffer, including when a UTF-8 character straddles two reads.
    fn visit(&mut self, limit: usize, mut visit: impl FnMut(&str)) -> std::io::Result<()> {
        let mut left = limit;
        while left > 0 {
            let bytes = self.file.fill_buf()?;
            if bytes.is_empty() {
                break;
            }
            let n = bytes.len().min(left);
            for piece in bytes[..n].split_inclusive(|b| *b == b'\n') {
                let complete = piece.strip_suffix(b"\n");
                let body = complete.unwrap_or(piece);
                let line = if self.partial.is_empty() && complete.is_some() {
                    body
                } else {
                    let room = LINE_LIMIT.saturating_sub(self.partial.len());
                    self.partial.extend_from_slice(&body[..body.len().min(room)]);
                    if complete.is_none() {
                        continue;
                    }
                    &self.partial
                };
                visit(&String::from_utf8_lossy(line.strip_suffix(b"\r").unwrap_or(line)));
                self.partial.clear();
            }
            self.file.consume(n);
            left -= n;
        }
        Ok(())
    }

    /// A failed read keeps whatever arrived. The next call carries on from there.
    pub fn lines(&mut self) -> Vec<String> {
        let mut lines = Vec::new();
        let _ = self.visit(READ_LIMIT, |line| lines.push(line.to_owned()));
        lines
    }

    /// Follow up to the end seen at the start of this poll. A game continuously
    /// writing more output must not keep the companion from handling other work.
    pub fn follow(&mut self, follower: &mut Follower, events: &mut Vec<Event>) -> std::io::Result<()> {
        use std::io::Seek;
        let end = self.file.get_ref().metadata()?.len();
        let available = end.saturating_sub(self.file.stream_position()?);
        let clock = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        self.visit(available.min(usize::MAX as u64) as usize, |line| {
            if let Some(event) = follower.feed_at(line, clock) {
                events.push(event);
            }
        })
    }
}

/// The log of the Roblox started at `born`, in milliseconds since 1970: the first one made
/// after that. A later launch can hand its game to a running Roblox and leaves a short log too.
pub fn log_of(paths: &Paths, born: u64) -> Option<PathBuf> {
    let from = UNIX_EPOCH.checked_add(Duration::from_millis(born.saturating_sub(LOG_SLACK)))?;
    dated_logs(paths).filter(|(created, _)| *created >= from).min().map(|(_, path)| path)
}

fn dated_logs(paths: &Paths) -> impl Iterator<Item = (SystemTime, PathBuf)> {
    let player = |entry: &fs::DirEntry| {
        let name = entry.file_name().to_string_lossy().into_owned();
        name.contains("Player") && name.ends_with(".log") && !name.contains("CrashHandler")
    };
    let all = fs::read_dir(paths.roblox_logs()).into_iter().flatten().flatten();
    all.filter(player).filter_map(|entry| Some((entry.metadata().ok()?.created().ok()?, entry.path())))
}

/// Every log Roblox still has.
pub fn logs(paths: &Paths) -> Vec<PathBuf> {
    dated_logs(paths).map(|(_, path)| path).collect()
}

/// The servers in a log, when each was left, and whether the log says so. After a crash it is
/// the time of the last line.
pub fn sessions_in(log: PathBuf) -> Vec<(Server, u64, bool)> {
    let Ok(mut tail) = Tail::open(log) else { return Vec::new() };
    let (mut follower, mut found, mut now) = (Follower::default(), Vec::new(), 0);
    loop {
        let lines = tail.lines();
        if lines.is_empty() {
            break;
        }
        for line in lines {
            now = line.split(',').next().and_then(millis).unwrap_or(now);
            if let Some(Event::Left(server)) = follower.feed(&line) {
                found.push((server, now, true));
            }
        }
    }
    found.extend(follower.current.map(|server| (server, now, false)));
    found
}

/// Whether the Roblox started at `born` is in a game. `None` without a log to tell from.
pub fn in_game(paths: &Paths, born: u64) -> Option<bool> {
    let mut tail = Tail::open(log_of(paths, born)?).ok()?;
    let mut follower = Follower::default();
    loop {
        let lines = tail.lines();
        if lines.is_empty() {
            return Some(follower.current.is_some() || follower.pending.is_some());
        }
        lines.iter().for_each(|line| _ = follower.feed(line));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const JOIN: &str = "2026-12-28T04:28:50.572Z,1.572606,4e2c,6 [FLog::Output] ! Joining game '1da5aa11-c5f8-4c80-a98e-469b1aab35d5' place 17844293708 at 10.127.1.137";
    const LOADTIME: &str = "2026-12-28T04:28:50.572Z,1.572606,4e2c,6 [FLog::GameJoinLoadTime] Report game_join_loadtime: placeid:17844293708, join_time:0.87998344499777880756, universeid:6113928308, referral_page:RequestFollowUser, sid:eeda4d1a, clienttime:1798432130.47, userid:123, ";
    const UDMUX: &str = "2026-12-28T04:28:50.579Z,1.579575,4e2c,7 [FLog::Network] UDMUX Address = 128.116.48.33, Port = 52836 | RCC Server Address = 10.127.1.137, Port = 52836";
    const SERVER_ID: &str = "2026-12-28T04:28:50.702Z,1.702086,6494,7 [FLog::Network] serverId: 128.116.48.33|52836";
    const PREFIX: &str = "2026-12-28T04:28:51.286Z,2.286139,4e2c,6 [FLog::Output] Server Prefix: 0.751.0.7511605_20261228T034918Z_RCC_fe87f";
    const TELEPORT: &str = "2026-12-28T04:29:16.605Z,27.605608,5728,6,Info [FLog::UgcExperienceController] UgcExperienceController: doTeleport: joinScriptUrl https://assetgame.roblox.com/Game/Join.ashx?x=%7b\"JoinTypeId\"%3a6%2c\"Matchmaking";
    const DISCONNECT: &str = "2026-12-28T04:29:16.667Z,27.667280,2ce0,7 [FLog::Network] Time to disconnect replication data: 0.070900";
    const LEAVE: &str = "2026-12-28T04:41:13.692Z,744.692749,5728,6 [FLog::SingleSurfaceApp] leaveUGCGameInternal";

    fn all(f: &mut Follower, lines: &[&str]) -> Vec<Event> {
        // The fixtures' dates may be ahead of this PC's clock.
        lines.iter().filter_map(|l| f.feed_at(l, u64::MAX)).collect()
    }

    /// What happens apart from the way into a game.
    fn feed(f: &mut Follower, lines: &[&str]) -> Vec<Event> {
        let mut events = all(f, lines);
        events.retain(|e| !matches!(e, Event::Launching | Event::Joining(_)));
        events
    }

    /// The same line a few minutes later.
    fn at(line: &str, minute: &str) -> String {
        line.replacen("T04:28", &format!("T04:{minute}"), 1).replacen("T04:29", &format!("T04:{minute}"), 1)
    }

    fn rpc(time: &str, json: &str) -> String {
        format!("2026-12-28T{time}Z,1.0,1,6,Info [FLog::CreatorOutput] [BloxstrapRPC] {json}")
    }

    #[test]
    fn a_session_with_a_teleport() {
        let mut f = Follower::default();
        let events = feed(&mut f, &[JOIN, LOADTIME, UDMUX, SERVER_ID, PREFIX]);
        let server = Server {
            place: 17844293708,
            universe: 6113928308,
            job: "1da5aa11-c5f8-4c80-a98e-469b1aab35d5".into(),
            ip: "128.116.48.33".into(),
            private: false,
            joined: 1_798_432_130_702,
            started: None,
        };
        assert_eq!(events, [Event::Joined(server.clone()), Event::ServerStarted(1_798_429_758_000)]);
        assert_eq!(f.current().unwrap().started, Some(1_798_429_758_000));
        let events = feed(&mut f, &[TELEPORT, DISCONNECT, &at(JOIN, "30"), &at(SERVER_ID, "30")]);
        assert!(matches!(&events[..], [Event::Left(a), Event::Joined(b)] if !a.private && b.private));
        assert!(matches!(&feed(&mut f, &[LEAVE, DISCONNECT])[..], [Event::Left(_)]));
        assert!(f.current().is_none());
    }

    #[test]
    fn the_way_into_a_game_is_told_unless_a_game_leads_there() {
        const LAUNCH: &str = "2026-12-28T04:28:50.001Z,1.001606,4e2c,6 [FLog::SingleSurfaceApp] launchUGCGame: (stage:LuaApp).";
        let mut f = Follower::default();
        let events = all(&mut f, &[LAUNCH, JOIN, SERVER_ID]);
        assert!(matches!(&events[..], [Event::Launching, Event::Joining(a), Event::Joined(_)] if a.place == 17844293708));
        let onward = [TELEPORT, DISCONNECT, &at(LAUNCH, "30"), &at(JOIN, "30"), &at(SERVER_ID, "30")];
        assert!(matches!(&all(&mut f, &onward)[..], [Event::Left(_), Event::Joined(_)]));
        assert!(matches!(&all(&mut f, &[LEAVE, &at(LAUNCH, "50")])[..], [Event::Left(_), Event::Launching]));
    }

    #[test]
    fn missing_reordered_and_replaced_lines() {
        let mut f = Follower::default();
        assert!(matches!(&feed(&mut f, &[JOIN, SERVER_ID])[..], [Event::Joined(s)] if s.universe == 0));
        // A new join while in a game means the old one was left.
        let other = at(&JOIN.replace("17844293708", "5"), "30");
        assert!(matches!(&feed(&mut f, &[&other])[..], [Event::Left(s)] if s.place == 17844293708));
        assert!(f.current().is_none());
        let events = feed(&mut f, &[DISCONNECT, PREFIX, UDMUX, LOADTIME, &at(SERVER_ID, "30")]);
        assert!(matches!(&events[..], [Event::Joined(s)] if s.place == 5 && s.started.is_some()));
        // A join that never finished is dropped, and a pending one is replaced.
        let mut f = Follower::default();
        assert!(feed(&mut f, &[JOIN, LEAVE, SERVER_ID]).is_empty());
        assert!(matches!(&feed(&mut f, &[JOIN, &other, SERVER_ID])[..], [Event::Joined(s)] if s.place == 5));
    }

    #[test]
    fn private_servers() {
        let mut f = Follower::default();
        let referral = LOADTIME.replace("RequestFollowUser", "RequestPrivateGame");
        assert!(matches!(&feed(&mut f, &[JOIN, &referral, SERVER_ID])[..], [Event::Joined(s)] if s.private));
        for (teleport, private, minute) in [("JoinTypeId%22%3a4%2c", true, "31"), ("JoinTypeId\"%3a10%2c", false, "33")] {
            let line = TELEPORT.replace("JoinTypeId\"%3a6%2c", teleport);
            let events = feed(&mut f, &[&line, DISCONNECT, &at(JOIN, minute), &at(SERVER_ID, minute)]);
            assert!(matches!(&events[..], [_, Event::Joined(s)] if s.private == private), "{teleport}");
        }
    }

    #[test]
    fn game_messages_are_limited() {
        let mut f = Follower::default();
        let first = rpc("04:30:00.000", "{\"command\":\"a\"}");
        assert_eq!(f.feed_at(&first, u64::MAX), None, "not in a game");
        feed(&mut f, &[JOIN, SERVER_ID]);
        assert_eq!(f.feed_at(&first, u64::MAX), Some(Event::Message("{\"command\":\"a\"}".into())));
        assert_eq!(f.feed_at(&rpc("04:30:00.999", "{}"), u64::MAX), None);
        assert!(f.feed_at(&rpc("04:30:01.000", "{}"), u64::MAX).is_some());
        assert_eq!(f.feed_at(&rpc("04:30:05.000", "not json"), u64::MAX), None);
        assert_eq!(f.feed_at(&rpc("04:30:09.000", &format!("{{\"a\":\"{}\"}}", "x".repeat(5000))), u64::MAX), None);
    }

    #[test]
    fn faked_joins_cannot_flood() {
        let mut f = Follower::default();
        let now = millis("2026-12-28T04:30:00.000Z").unwrap();
        let join = |time: &str| [JOIN, SERVER_ID].map(|line| format!("2026-12-28T{time}Z{}", &line[line.find(',').unwrap()..]));
        let joined = |f: &mut Follower, time: &str| join(time).iter().any(|l| matches!(f.feed_at(l, now), Some(Event::Joined(_))));
        assert!(joined(&mut f, "04:29:00.000"));
        assert!(!joined(&mut f, "04:29:01.000"), "too close to the last one");
        assert!(!joined(&mut f, "04:28:00.000"), "dated backwards");
        assert!(!joined(&mut f, "05:30:00.000"), "dated ahead of the clock");
        assert!(joined(&mut f, "04:29:05.000"), "a real join afterwards still counts");
    }

    #[test]
    fn junk_is_ignored() {
        let mut f = Follower::default();
        for bad in ["", " ", "x [FLog::Output] ! Joining game 'a' place 1 at b", "2026-99-99T99:99:99.999Z x", "éééééééééééééééééééééééé y",
            "2026-12-28T04:28:50.572Z [FLog::Output] ! Joining game '", "2026-12-28T04:28:50.572Z [FLog::Network] serverId: "] {
            assert_eq!(f.feed(bad), None, "{bad}");
        }
    }

    #[test]
    fn following_skips_noise_and_waits_for_complete_events_across_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        let mut file = File::create(&path).unwrap();
        let mut tail = Tail::open(path).unwrap();
        let mut follower = Follower::default();
        let mut events = Vec::new();
        file.write_all(&vec![b'x'; READ_LIMIT + LINE_LIMIT - 20]).unwrap();
        write!(file, "\n{JOIN}\r\n{SERVER_ID}").unwrap();
        tail.follow(&mut follower, &mut events).unwrap();
        assert!(matches!(events.as_slice(), [Event::Joining(_)]));
        file.write_all(b"\ninvalid [FLog::SingleSurfaceApp] leaveUGCGameInternal\n").unwrap();
        tail.follow(&mut follower, &mut events).unwrap();
        tail.follow(&mut follower, &mut events).unwrap();
        assert!(matches!(events.as_slice(), [Event::Joining(_), Event::Joined(_)]));
        assert!(follower.current().is_some());
        writeln!(file, "{LEAVE}").unwrap();
        tail.follow(&mut follower, &mut events).unwrap();
        assert!(matches!(events.last(), Some(Event::Left(_))));
    }

    #[test]
    fn tail_waits_for_whole_lines() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.log");
        let mut file = File::create(&path).unwrap();
        let mut tail = Tail::open(path.clone()).unwrap();
        file.write_all(b"one\r\ntw").unwrap();
        assert_eq!(tail.lines(), ["one"]);
        file.write_all(b"o\n\xff\n").unwrap();
        assert_eq!(tail.lines(), ["two", "\u{fffd}"]);
        file.write_all(&vec![b'x'; 3 * 1024 * 1024]).unwrap();
        file.write_all(b"\nlast\n").unwrap();
        let mut all = Vec::new();
        for _ in 0..4 {
            all.extend(tail.lines());
        }
        assert_eq!(all.len(), 2);
        assert_eq!((all[0].len(), all[1].as_str()), (LINE_LIMIT, "last"));
        fs::remove_file(path).expect("the tail must not block deleting");
    }

    #[test]
    fn the_log_belongs_to_the_roblox_that_was_started() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let logs = paths.roblox_logs();
        fs::create_dir_all(&logs).unwrap();
        let now = || SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        assert_eq!((log_of(&paths, now()), in_game(&paths, now())), (None, None));
        fs::write(logs.join("z_Player_0_last.log"), "older").unwrap();
        std::thread::sleep(Duration::from_millis(LOG_SLACK + 100));
        let born = now();
        for name in ["a_Player_1_last.log", "b_Player_2_CrashHandler_last.log", "c_Studio_last.log", "d_Player.txt"] {
            fs::write(logs.join(name), "x").unwrap();
        }
        std::thread::sleep(Duration::from_millis(20));
        let handed_over = logs.join("0_Player_3_last.log");
        fs::write(&handed_over, "x").unwrap();
        let log = logs.join("a_Player_1_last.log");
        assert_eq!(log_of(&paths, born), Some(log.clone()));
        assert_eq!(log_of(&paths, born + 60_000), None);

        assert_eq!(in_game(&paths, born), Some(false));
        let joined = [JOIN, SERVER_ID, ""].join("\n").replace("2026-12-28", "2026-01-28");
        fs::write(&log, &joined).unwrap();
        assert_eq!(in_game(&paths, born), Some(true));
        fs::write(&log, joined + LEAVE + "\n").unwrap();
        assert_eq!(in_game(&paths, born), Some(false));
    }
}
