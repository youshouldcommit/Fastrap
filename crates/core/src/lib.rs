//! Everything Fastrap does that does not need a window.

pub mod activity;
pub mod cleaner;
pub mod config;
pub mod countries;
pub mod cursor;
pub mod deploy;
pub mod exe_options;
pub mod flags;
pub mod fonts;
pub mod gbs;
pub mod history;
pub mod hud;
pub mod icons;
pub mod import;
pub mod lang;
pub mod link;
pub mod loading;
pub mod log;
pub mod logo;
pub mod mods;
pub mod net;
pub mod overlay;
pub mod paths;
pub mod performance;
pub mod prepare;
pub mod recent;
pub mod renderer;
pub mod screen;
pub mod session;
pub mod settings;
pub mod share;
pub mod sky;
pub mod sounds;
pub mod speed;
pub mod storage;
pub mod system;
pub mod theme;
pub mod update;
pub mod web;

pub type Result<T> = std::result::Result<T, Error>;

/// One error type for the whole engine: a sentence a player can read.
#[derive(Debug, Clone)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

impl From<&str> for Error {
    fn from(text: &str) -> Self {
        Error(text.into())
    }
}

macro_rules! from_error {
    ($($t:ty),*) => {$(
        impl From<$t> for Error {
            fn from(e: $t) -> Self { Error(e.to_string()) }
        }
    )*};
}
from_error!(std::io::Error, serde_json::Error, ureq::Error, zip::result::ZipError, image::ImageError);

/// Adds what was being attempted to an error.
pub trait Context<T> {
    fn context(self, what: impl std::fmt::Display) -> Result<T>;
}

impl<T, E: std::fmt::Display> Context<T> for std::result::Result<T, E> {
    fn context(self, what: impl std::fmt::Display) -> Result<T> {
        self.map_err(|e| Error(format!("{what}: {e}")))
    }
}
