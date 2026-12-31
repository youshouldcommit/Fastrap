//! Games played, one JSON object per line.

use crate::paths::{Paths, write_atomic};
use crate::{Context, Result, activity::Server, speed::Speed};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};

/// Past this many lines the file is cut back to `KEEP`.
const TRIM_AT: usize = 3000;
const KEEP: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub server: Server,
    pub name: String,
    pub location: String,
    pub left: u64,
    /// How it ran, when that was measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    /// State for the next direct launch of this place. Clearing history also resets the test.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renderer: Option<crate::renderer::Trial>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Played {
    pub universe: u64,
    pub place: u64,
    pub name: String,
    pub last: u64,
    pub total_ms: u64,
    pub sessions: usize,
    /// The server played on last.
    pub server: Server,
}

pub fn add(paths: &Paths, session: &Session) -> Result<()> {
    append(paths, session).context("Could not save your play history")
}

fn append(paths: &Paths, session: &Session) -> Result<()> {
    let path = paths.history();
    fs::create_dir_all(&paths.root)?;
    let old = match fs::read(&path) {
        Ok(old) => old,
        Err(e) if e.kind() == ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let mut line = Vec::new();
    // A crash can leave half a line behind; the new one must not be glued to it.
    if old.last().is_some_and(|b| *b != b'\n') {
        line.push(b'\n');
    }
    serde_json::to_writer(&mut line, session)?;
    line.push(b'\n');

    let lines: Vec<&[u8]> = old.split_inclusive(|b| *b == b'\n').collect();
    if lines.len() < TRIM_AT {
        OpenOptions::new().create(true).append(true).open(&path)?.write_all(&line)?;
    } else {
        let mut kept = lines[lines.len() - (KEEP - 1)..].concat();
        kept.extend(line);
        write_atomic(&path, &kept)?;
    }
    Ok(())
}

/// Newest first. Damaged lines are skipped.
pub fn sessions(paths: &Paths, limit: usize) -> Vec<Session> {
    let bytes = fs::read(paths.history()).unwrap_or_default();
    bytes.rsplit(|b| *b == b'\n').filter_map(|line| serde_json::from_slice(line).ok()).take(limit).collect()
}

/// One entry per game, most recently played first.
pub fn games(paths: &Paths) -> Vec<Played> {
    let mut all: Vec<Played> = Vec::new();
    let mut seen = HashMap::new();
    for session in sessions(paths, usize::MAX) {
        let Server { universe, place, joined, .. } = session.server;
        let key = (universe, if universe == 0 { place } else { 0 });
        let at = *seen.entry(key).or_insert_with(|| {
            all.push(Played { universe, place, server: session.server.clone(), ..Default::default() });
            all.len() - 1
        });
        let game = &mut all[at];
        // Sessions arrive newest first, so the first name found is the latest one.
        if game.name.is_empty() {
            game.name = session.name;
        }
        game.last = game.last.max(joined).max(session.left);
        game.total_ms = game.total_ms.saturating_add(session.left.saturating_sub(joined));
        game.sessions += 1;
    }
    all.sort_by_key(|game| std::cmp::Reverse(game.last));
    all
}

pub fn clear(paths: &Paths) -> Result<()> {
    match fs::remove_file(paths.history()) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e).context("Could not clear your play history"),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(universe: u64, place: u64, name: &str, joined: u64, left: u64) -> Session {
        Session { server: Server { universe, place, joined, ..Default::default() }, name: name.into(), left, ..Default::default() }
    }

    #[test]
    fn merges_by_game_and_skips_damage() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        assert!(sessions(&paths, 10).is_empty());
        clear(&paths).unwrap();
        add(&paths, &session(1, 10, "Old name", 100, 200)).unwrap();
        add(&paths, &session(0, 7, "Lone", 300, 250)).unwrap();
        OpenOptions::new().append(true).open(paths.history()).unwrap().write_all(b"{\"server\":\xff half").unwrap();
        add(&paths, &session(1, 11, "New name", 400, 450)).unwrap();
        assert_eq!(sessions(&paths, 2).iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["New name", "Lone"]);
        let games = games(&paths);
        let server = Server { universe: 1, place: 11, joined: 400, ..Default::default() };
        assert_eq!(games[0], Played { universe: 1, place: 11, name: "New name".into(), last: 450, total_ms: 150, sessions: 2, server });
        assert_eq!((games[1].place, games[1].total_ms, games.len()), (7, 0, 2));
        clear(&paths).unwrap();
        assert!(sessions(&paths, 10).is_empty());
    }

    #[test]
    fn long_files_are_trimmed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        fs::create_dir_all(&paths.root).unwrap();
        let text: String = (0..TRIM_AT).map(|i| serde_json::to_string(&session(1, 1, "g", i as u64, 0)).unwrap() + "\n").collect();
        fs::write(paths.history(), text).unwrap();
        add(&paths, &session(1, 1, "last", 9999, 0)).unwrap();
        let all = sessions(&paths, usize::MAX);
        assert_eq!(all.len(), KEEP);
        assert_eq!((all[0].server.joined, all[KEEP - 1].server.joined), (9999, (TRIM_AT - KEEP + 1) as u64));
    }
}
