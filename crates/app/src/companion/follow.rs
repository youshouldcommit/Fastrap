//! Keeps up with the log of the Roblox being followed.

use fastrap_core::activity::{Event, Follower, Tail, log_of};
use fastrap_core::paths::Paths;

pub struct Follow {
    born: u64,
    tail: Option<Tail>,
    follower: Follower,
}

impl Follow {
    /// Follows the Roblox started at `born`, in milliseconds since 1970.
    pub fn new(born: u64) -> Self {
        Self { born, tail: None, follower: Follower::default() }
    }

    pub fn poll(&mut self, paths: &Paths) -> Vec<Event> {
        if self.tail.is_none() {
            self.tail = log_of(paths, self.born).and_then(|path| Tail::open(path).ok());
        }
        let Some(tail) = &mut self.tail else { return Vec::new() };
        let mut events = Vec::new();
        // A long log comes in parts, and only its end says where the player is now.
        loop {
            let lines = tail.lines();
            if lines.is_empty() {
                return events;
            }
            events.extend(lines.iter().filter_map(|line| self.follower.feed(line)));
        }
    }
}
