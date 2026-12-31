//! Keeps up with the log of the Roblox being followed.

use fastrap_core::activity::{Event, Follower, Tail, log_of};
use fastrap_core::paths::Paths;

pub struct Follow {
    born: u64,
    tail: Option<Tail>,
    follower: Follower,
    read_failed: bool,
}

impl Follow {
    pub fn graphics(&self) -> &fastrap_core::renderer::Graphics {
        self.follower.graphics()
    }

    /// Follows the Roblox started at `born`, in milliseconds since 1970.
    pub fn new(born: u64) -> Self {
        Self { born, tail: None, follower: Follower::default(), read_failed: false }
    }

    pub fn poll(&mut self, paths: &Paths) -> Vec<Event> {
        if self.tail.is_none() {
            self.tail = log_of(paths, self.born).and_then(|path| Tail::open(path).ok());
        }
        let Some(tail) = &mut self.tail else { return Vec::new() };
        let mut events = Vec::new();
        match tail.follow(&mut self.follower, &mut events) {
            Ok(()) => self.read_failed = false,
            Err(error) if !self.read_failed => {
                fastrap_core::log::line(format!("Could not read the Roblox log. Will try again. {error}"));
                self.read_failed = true;
            }
            Err(_) => {}
        }
        events
    }
}
