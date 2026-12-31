//! What a launch hands to the companion, in `session.json`.

use crate::config::{load_json, save_json};
use crate::{Result, paths::Paths, system::Started};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    /// Roblox's process id.
    pub pid: u32,
    /// When it was started, in milliseconds since 1970.
    pub started: u64,
    pub guid: String,
    /// What `prepare` called the setup it was started with. Empty when some of it failed.
    pub setup: String,
    pub place: Option<u64>,
    /// An open window took the link. Its renderer carries over without another vote.
    pub forwarded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renderer: Option<crate::renderer::Trial>,
    /// Helper programs the launch already started.
    pub apps: Vec<Started>,
}

pub fn save(paths: &Paths, session: &Session) -> Result<()> {
    save_json(&paths.session(), session)
}

pub fn load(paths: &Paths) -> Session {
    load_json(&paths.session()).unwrap_or_default()
}
