//! Everything the player can choose. `settings.rs` describes each choice for the interface.

use crate::cursor::Cursor;
use crate::fonts::{Emoji, Font};
use crate::hud::{Hud, Mode as HudMode};
use crate::icons::Icons;
use crate::loading::Loading;
use crate::paths::write_atomic;
use crate::screen::Screen;
use crate::sky::Sky;
use crate::sounds::Sound;
use crate::theme::{self, Logo, Wash};
use crate::Context;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

/// How Roblox runs. The default leaves everything the way Roblox ships it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Setup {
    pub cursor: Cursor,
    /// Pictures for the shift lock and text cursors.
    pub lock_cursor: Option<PathBuf>,
    pub text_cursor: Option<PathBuf>,
    pub sky: Sky,
    pub sun: Option<PathBuf>,
    pub moon: Option<PathBuf>,
    pub font: Font,
    pub emoji: Emoji,
    /// Slot label from `sounds::SLOTS` to what it plays.
    pub sounds: BTreeMap<String, Sound>,
    /// The ready-made look of the Roblox app it started from, one of `theme::PRESETS`.
    pub app_look: String,
    pub icons: Icons,
    pub logo: Logo,
    pub wash: Wash,
    /// Replaces the room behind the avatar editor (`ExtraContent/places/Mobile.rbxl`).
    pub avatar_place: Option<PathBuf>,

    /// Roblox's own settings by their name in its settings file, such as `FramerateCap`.
    pub roblox: BTreeMap<String, String>,
    /// Keeps Roblox's settings file read-only, so Roblox cannot change it back.
    pub lock_roblox: bool,
    pub flags_on: bool,
    pub flags: BTreeMap<String, String>,
    /// Later packs win when two change the same file.
    pub mods: Vec<ModChoice>,

    /// Empty, `light` or `dark`.
    pub app_theme: String,
    /// Whether Roblox may start with Windows and stay in the tray.
    pub background_app: Option<bool>,
    /// Empty, `saving` or `fast`.
    pub gpu: String,
    pub no_fullscreen_optimizations: bool,
    /// Empty, `adaptive`, `above` or `high`.
    pub priority: String,
    /// Compare Windows scheduling with one logical processor per fast core during play.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub cpu_trial: bool,
    /// Uses the language of the launch link even where Roblox does not support it.
    pub force_language: bool,

    pub window_title: String,
    pub window_icon: Option<PathBuf>,
    /// Whether the title bar has the three colors below.
    pub title_bar: bool,
    pub title_color: String,
    pub title_text: String,
    pub title_border: String,
    /// Empty, `square`, `small` or `round`.
    pub corners: String,
    pub borderless: bool,
    /// Empty, or `1600x900`.
    pub window_size: String,
    /// 0 leaves it to Windows; 1 is the first screen.
    pub monitor: u32,
    /// What Roblox opens on: empty for home, or a page's name in a Roblox link.
    pub start_page: String,
    pub apps: Vec<HelperApp>,
    pub screen: Screen,
    /// Shown over Roblox while it joins a game.
    pub loading: Loading,
}

impl Default for Setup {
    fn default() -> Self {
        Self {
            cursor: Cursor::default(),
            lock_cursor: None,
            text_cursor: None,
            sky: Sky::default(),
            sun: None,
            moon: None,
            font: Font::default(),
            emoji: Emoji::default(),
            sounds: BTreeMap::new(),
            app_look: theme::ROBLOX.into(),
            icons: Icons::default(),
            logo: Logo::default(),
            wash: Wash::default(),
            avatar_place: None,
            roblox: BTreeMap::new(),
            lock_roblox: false,
            flags_on: true,
            flags: BTreeMap::new(),
            mods: Vec::new(),
            app_theme: String::new(),
            background_app: None,
            gpu: String::new(),
            no_fullscreen_optimizations: false,
            priority: String::new(),
            cpu_trial: false,
            force_language: false,
            window_title: String::new(),
            window_icon: None,
            title_bar: false,
            title_color: "#1E2A44".into(),
            title_text: "#FFFFFF".into(),
            title_border: "#1E2A44".into(),
            corners: String::new(),
            borderless: false,
            window_size: String::new(),
            monitor: 0,
            start_page: String::new(),
            apps: Vec::new(),
            screen: Screen::default(),
            loading: Loading::default(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ModChoice {
    /// The pack's folder name in `mods/`.
    pub name: String,
    pub on: bool,
}

/// A program that runs alongside Roblox.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HelperApp {
    pub on: bool,
    pub name: String,
    pub path: PathBuf,
    pub args: String,
    /// Starts it before Roblox instead of once Roblox has opened.
    pub before: bool,
    /// Seconds to wait first.
    pub delay: u32,
    pub minimized: bool,
    pub close_with_game: bool,
}

impl Default for HelperApp {
    fn default() -> Self {
        Self {
            on: true,
            name: String::new(),
            path: PathBuf::new(),
            args: String::new(),
            before: false,
            delay: 0,
            minimized: false,
            close_with_game: true,
        }
    }
}

/// How the Fastrap window looks.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// The ready-made look it started from.
    pub name: String,
    pub background: String,
    pub sidebar: String,
    /// Cards, fields and the panel on the right.
    pub card: String,
    /// Switches, sliders and buttons that are not in use.
    pub control: String,
    pub line: String,
    pub text: String,
    pub muted: String,
    pub accent: String,
    pub on_accent: String,
    /// The dot beside anything that was changed.
    pub changed: String,
    pub font: String,
    pub radius: f32,
    pub scale: f32,
    pub sidebar_width: f32,
    pub panel_width: f32,
    pub row_height: f32,
    pub preview: bool,
    pub preview_left: bool,
    pub animate: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look::made(LOOKS[0])
    }
}

/// Name, then background, sidebar, card, control, line, text, muted, accent, on accent, changed.
type LookColors = (&'static str, [&'static str; 10]);

const LOOKS: [LookColors; 8] = [
    ("White on black", ["#0F1012", "#0F1012", "#18191D", "#363A43", "#25282E", "#EDEFF3", "#9DA3AF", "#EDEFF3", "#131417", "#7FB2FF"]),
    ("True black", ["#000000", "#000000", "#0E0F11", "#2A2C31", "#1D1F23", "#F4F5F7", "#A0A5AF", "#F4F5F7", "#000000", "#8FBBFF"]),
    ("Graphite", ["#24262B", "#1C1E22", "#2E3137", "#464A53", "#383B42", "#F1F2F5", "#B0B5C0", "#F1F2F5", "#1C1E22", "#8FBBFF"]),
    ("Midnight blue", ["#10141F", "#0A0D16", "#181E2D", "#2C354B", "#222A3C", "#E9EEFA", "#98A5C2", "#6FA0FF", "#0A0D16", "#FFD479"]),
    ("Plum", ["#19131F", "#110C16", "#241B2D", "#3E3049", "#30253A", "#F3EBF8", "#B3A0C0", "#C99BF0", "#170F1E", "#FFD479"]),
    ("Crimson", ["#171213", "#0F0B0C", "#221A1C", "#3B2E31", "#2D2326", "#F6ECEE", "#B8A3A7", "#F0697B", "#1A0C0F", "#8FBBFF"]),
    ("Paper", ["#F4F5F7", "#E8EAEE", "#FFFFFF", "#CBD0D9", "#DADDE4", "#16181D", "#565D6B", "#16181D", "#FFFFFF", "#1F5FD0"]),
    ("High contrast", ["#000000", "#000000", "#141414", "#5A5A5A", "#8C8C8C", "#FFFFFF", "#E0E0E0", "#FFFF00", "#000000", "#00FFFF"]),
];

impl Look {
    pub fn presets() -> impl Iterator<Item = Look> {
        LOOKS.into_iter().map(Look::made)
    }

    pub fn preset(name: &str) -> Option<Look> {
        Look::presets().find(|l| l.name == name)
    }

    /// The first look came in lighter colors and with higher rows before 1.2. Somebody who never changed it gets the
    /// new ones.
    fn renew(&mut self) {
        let old = Look::made(("White on black", ["#131417", "#0D0E10", "#1B1D21", "#30333A", "#25282E", "#EDEFF3", "#9DA3AF", "#EDEFF3", "#131417", "#7FB2FF"]));
        if *self == (Look { sidebar_width: self.sidebar_width, row_height: 50.0, ..old }) {
            *self = Look::default();
        }
    }

    fn made((name, colors): LookColors) -> Look {
        let [background, sidebar, card, control, line, text, muted, accent, on_accent, changed] = colors.map(String::from);
        Look {
            name: name.into(),
            background,
            sidebar,
            card,
            control,
            line,
            text,
            muted,
            accent,
            on_accent,
            changed,
            font: "Segoe UI Variable Text".into(),
            radius: 8.0,
            scale: 1.0,
            sidebar_width: 228.0,
            panel_width: 380.0,
            row_height: 38.0,
            preview: true,
            preview_left: false,
            animate: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// One of `lang::LANGUAGES`; empty follows Windows.
    pub language: String,
    pub setup: Setup,
    /// Local restore point for the graphics settings controlled by Home. Never shared.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_profile: Option<crate::performance::Restore>,
    /// Local undo for the higher FPS limit. An empty value returns control to Roblox.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before_fps: Option<String>,
    /// Keep a custom loading screen while trying app looks on this PC.
    pub keep_loading: bool,
    pub look: Look,
    pub hud: Hud,
    /// Whether the overlay is shown in games.
    pub hud_on: bool,
    pub hud_mode: HudMode,
    /// The key that shows and hides it, such as `F8`, or empty.
    pub hud_key: String,
    /// Leaves the overlay out of screenshots and recordings.
    pub hud_private: bool,
    /// Keeps the last few servers for the home page.
    pub remember_servers: bool,
    /// Adds up the time in games.
    pub count_time: bool,
    /// Keeps how fast each game ran with the played games.
    pub measure_speed: bool,
    /// Compare rendering backends across launches without editing the saved flags.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub renderer_test: bool,
    /// Sums a game up in a notification when it is left.
    pub speed_note: bool,
    /// Ids from `settings.rs`, in the order the player added them.
    pub favorites: Vec<String>,
    pub saved_looks: Vec<Look>,
    pub saved_screens: Vec<Screen>,

    /// Send website Play buttons to Fastrap.
    pub handle_links: bool,
    /// When games started from Fastrap go through roblox.com, for the account in the browser:
    /// `signed_out`, `always` or `never`.
    pub browser_login: String,
    /// What handled the links before Fastrap, so they can be given back.
    pub previous_handlers: BTreeMap<String, String>,
    /// Ask before opening Roblox a second time.
    pub ask_before_second: bool,
    /// What the settings window does after "Start Roblox": `stay`, `minimize` or `close`.
    pub after_start: String,

    /// Follow Roblox's log to know which game is running. Everything below needs it.
    pub follow_games: bool,
    pub tray_icon: bool,
    pub show_server_location: bool,
    pub keep_history: bool,
    pub discord: bool,
    /// Empty uses Fastrap's own.
    pub discord_app_id: String,
    pub discord_show_game: bool,
    pub discord_join_button: bool,

    /// Show release notices in the settings window. Keep existing opt-outs.
    #[serde(rename = "update_fastrap")]
    pub notify_fastrap: bool,
    /// Install new Roblox versions when they come out.
    pub update_roblox: bool,
    /// Download them before they are needed.
    pub update_ahead: bool,
    pub channel: String,
    /// What to do when a launch link asks for another channel: `follow`, `ask` or `ignore`.
    pub channel_links: String,
    /// Days after which old files are deleted. 0 never cleans.
    pub clean_after: u32,
    pub clean_roblox_logs: bool,
    pub clean_roblox_cache: bool,
    pub clean_own_logs: bool,
    pub welcomed: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            language: String::new(),
            setup: Setup::default(),
            before_profile: None,
            before_fps: None,
            keep_loading: false,
            look: Look::default(),
            hud: Hud::default(),
            hud_on: true,
            hud_mode: HudMode::Profile,
            hud_key: "F8".into(),
            hud_private: false,
            remember_servers: true,
            count_time: true,
            measure_speed: true,
            renderer_test: false,
            speed_note: false,
            favorites: Vec::new(),
            saved_looks: Vec::new(),
            saved_screens: Vec::new(),
            handle_links: false,
            browser_login: "signed_out".into(),
            previous_handlers: BTreeMap::new(),
            ask_before_second: false,
            after_start: "minimize".into(),
            follow_games: true,
            tray_icon: true,
            show_server_location: false,
            keep_history: true,
            discord: false,
            discord_app_id: String::new(),
            discord_show_game: true,
            discord_join_button: false,
            notify_fastrap: true,
            update_roblox: true,
            update_ahead: true,
            channel: "production".into(),
            channel_links: "ignore".into(),
            clean_after: 0,
            clean_roblox_logs: true,
            clean_roblox_cache: false,
            clean_own_logs: true,
            welcomed: false,
        }
    }
}

/// Fastrap's Discord application. The number is public, not a secret.
const DISCORD_APP: &str = "1587272997016829975";

impl Config {
    /// A manual choice wins over Home. Never hide the only way to see stats.
    pub fn overlay_mode(&self) -> HudMode {
        let mode = match self.hud_mode {
            HudMode::Profile if crate::performance::selected(self).is_some_and(|p| p.id == "fast") => HudMode::Snapshot,
            HudMode::Profile => HudMode::Game,
            mode => mode,
        };
        if mode == HudMode::Snapshot && self.hud_key.is_empty() { HudMode::Game } else { mode }
    }

    /// The Discord application whose name the profile shows.
    pub fn discord_app(&self) -> &str {
        match self.discord_app_id.trim() {
            "" => DISCORD_APP,
            own => own,
        }
    }

    pub fn load(path: &Path) -> crate::Result<Self> {
        let mut config: Config = load_json(path)?;
        config.look.renew();
        config.hud.renew();
        theme::renew(&mut config.setup);
        crate::performance::renew(&mut config);
        // Not in use, so all it could do is give the next shape the thick outline of 1.1.0.
        if config.setup.cursor == (Cursor { outline_width: 2.5, on_lock: config.setup.cursor.on_lock, ..Default::default() }) {
            config.setup.cursor = Cursor::default();
        }
        Ok(config)
    }

    pub fn save(&self, path: &Path) -> crate::Result<()> {
        save_json(path, self)
    }
}

/// The file's bytes, or `None` when there is no such file. Another program holding it for a
/// moment is waited for.
fn read_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    // ERROR_SHARING_VIOLATION and ERROR_LOCK_VIOLATION.
    let held = |e: &io::Error| matches!(e.raw_os_error(), Some(32 | 33));
    let start = Instant::now();
    loop {
        match fs::read(path) {
            Ok(bytes) => return Ok(Some(bytes)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) if held(&e) && start.elapsed() < Duration::from_secs(1) => std::thread::sleep(Duration::from_millis(50)),
            Err(e) => return Err(e),
        }
    }
}

/// Loads a JSON file. A damaged file falls back to the last good copy, then to defaults;
/// the damaged file is kept so nothing is lost silently. A file that is there but cannot be
/// read is an error, so that nothing older is ever saved over it.
pub fn load_json<T: DeserializeOwned + Default>(path: &Path) -> crate::Result<T> {
    let read = |p: &Path| {
        read_file(p)
            .map(|bytes| bytes.map(|b| serde_json::from_slice::<T>(&b).ok()))
            .context(format!("Could not read {}. Close the program that is using it and try again", p.display()))
    };
    match read(path)? {
        Some(Some(value)) => return Ok(value),
        Some(None) => {
            crate::log::line(format!("{} is damaged, using the last good copy", path.display()));
            let _ = fs::copy(path, path.with_extension("damaged"));
        }
        None => {}
    }
    Ok(read(&path.with_extension("bak"))?.flatten().unwrap_or_default())
}

pub fn save_json<T: Serialize>(path: &Path, value: &T) -> crate::Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    let old = read_file(path).context(format!("Could not read {}, so it was not changed", path.display()))?;
    if let Some(old) = old {
        if old == bytes {
            return Ok(());
        }
        if serde_json::from_slice::<serde_json::Value>(&old).is_ok() {
            write_atomic(&path.with_extension("bak"), &old)?;
        }
    }
    Ok(write_atomic(path, &bytes)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn existing_update_preferences_control_notices_only() {
        assert!(Config::default().notify_fastrap);
        let old: Config = serde_json::from_str(r#"{"update_fastrap":false}"#).unwrap();
        assert!(!old.notify_fastrap);
        assert_eq!(serde_json::to_value(old).unwrap()["update_fastrap"], false);
    }

    fn sample() -> Config {
        let mut c = Config::default();
        c.setup.roblox.insert("FramerateCap".into(), "144".into());
        c.setup.flags.insert("A".into(), "True".into());
        c.setup.window_title = "Base".into();
        c
    }

    #[test]
    fn an_unused_cursor_forgets_its_old_outline() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fastrap.json");
        let load = |shape: &str| {
            fs::write(&path, format!(r##"{{"setup":{{"cursor":{{"shape":"{shape}","size":32,"outline_width":2.5}}}}}}"##)).unwrap();
            Config::load(&path).unwrap().setup.cursor
        };
        assert_eq!(load("Roblox"), Cursor::default());
        assert_eq!(load("Dot").outline_width, 2.5, "one in use stays");
    }

    #[test]
    fn the_first_look_takes_its_new_colors() {
        let old = Look { background: "#131417".into(), sidebar: "#0D0E10".into(), card: "#1B1D21".into(), control: "#30333A".into(), sidebar_width: 212.0, row_height: 50.0, ..Look::default() };
        let mut look = old.clone();
        look.renew();
        assert_eq!(look, Look::default());
        let mine = Look { accent: "#FF0000".into(), ..old };
        let mut look = mine.clone();
        look.renew();
        assert_eq!(look, mine, "a look the player changed stays");
    }

    #[test]
    fn damaged_file_uses_last_good_copy() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fastrap.json");
        let good = sample();
        good.save(&path).unwrap();
        let mut newer = good.clone();
        newer.discord = true;
        newer.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), newer);
        for junk in [&b"\0\0\0\0"[..], b"{\"setup\": {", b""] {
            fs::write(&path, junk).unwrap();
            assert_eq!(Config::load(&path).unwrap(), good);
            assert!(path.with_extension("damaged").exists());
        }
    }

    #[test]
    fn saving_over_a_damaged_file_keeps_the_good_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.json");
        let good = sample();
        good.save(&path).unwrap();
        Config::default().save(&path).unwrap();
        fs::write(&path, b"\0\0").unwrap();
        Config::default().save(&path).unwrap();
        fs::write(&path, b"\0\0").unwrap();
        assert_eq!(Config::load(&path).unwrap(), good);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_replaced() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("c.json");
        let good = sample();
        good.save(&path).unwrap();
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap();
        assert!(Config::load(&path).is_err());
        assert!(Config::default().save(&path).is_err());
        drop(held);
        assert_eq!(Config::load(&path).unwrap(), good);
        assert!(!path.with_extension("damaged").exists());
    }

    #[test]
    fn unknown_and_missing_fields_are_fine() {
        let c: Config = serde_json::from_str(r#"{"discord":true,"from_the_future":1,"setup":{"borderless":true}}"#).unwrap();
        assert!(c.discord && c.keep_history && c.setup.borderless && c.setup.flags_on);
    }
}
