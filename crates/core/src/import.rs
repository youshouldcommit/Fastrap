//! Brings settings over from Fishstrap, Bloxstrap and their relatives. Only reads, never changes them.

use crate::config::{Config, HelperApp, ModChoice};
use crate::fonts::{self, Emoji, Font};
use crate::paths::{Paths, walk};
use crate::{Context, Result, flags, share};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};

const NAMES: [&str; 4] = ["Fishstrap", "Bloxstrap", "Froststrap", "Voidstrap"];
const MODS_LIMIT: u64 = 1024 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub name: String,
    pub dir: PathBuf,
}

pub fn find(paths: &Paths) -> Vec<Found> {
    NAMES
        .iter()
        .map(|name| Found { name: (*name).into(), dir: paths.local.join(name) })
        .filter(|found| found.dir.join("Settings.json").is_file())
        .collect()
}

/// Brings everything with an equivalent into `config` and returns one plain sentence per
/// thing that came over or could not. Only what differs from the other app's own default is
/// taken, and doing it again changes nothing more.
pub fn import(paths: &Paths, from: &Found, config: &mut Config) -> Result<Vec<String>> {
    let name = &from.name;
    let text = read_text(&from.dir.join("Settings.json")).context(format!("Could not open {name}'s settings"))?;
    let settings: Value =
        serde_json::from_str(&text).context(format!("Could not read {name}'s settings, the file is damaged"))?;
    let old = Old(&settings);
    let mut notes = Vec::new();
    let modifications = from.dir.join("Modifications");

    if old.is("UseFastFlagManager") != Some(false) {
        import_flags(&modifications.join(flags::FILE), config, &mut notes);
    }
    import_mods(paths, name, &modifications, config, &mut notes);
    import_window(paths, name, old, config, &mut notes);
    import_apps(old, config, &mut notes);
    import_launching(paths, old, config, &mut notes);
    import_following(old, config, &mut notes);
    import_cleaner(old, config, &mut notes);
    missing(name, old, &mut notes);
    if notes.is_empty() {
        notes.push(format!("{name} has nothing to bring over."));
    }
    Ok(notes)
}

/// The other app's settings file.
#[derive(Clone, Copy)]
struct Old<'a>(&'a Value);

impl<'a> Old<'a> {
    fn is(self, key: &str) -> Option<bool> {
        self.0.get(key).and_then(Value::as_bool)
    }

    fn text(self, key: &str) -> &'a str {
        self.0.get(key).and_then(Value::as_str).unwrap_or_default().trim()
    }

    /// A choice from a list, saved as its position or its name.
    fn choice(self, key: &str, names: &[&str]) -> Option<usize> {
        let value = self.0.get(key)?;
        match value.as_str() {
            Some(text) => names.iter().position(|n| n.eq_ignore_ascii_case(text)),
            None => value.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n < names.len()),
        }
    }
}

fn import_window(paths: &Paths, name: &str, old: Old, config: &mut Config, notes: &mut Vec<String>) {
    const ICONS: [&str; 9] =
        ["IconDefault", "Icon2008", "Icon2011", "IconEarly2015", "IconLate2015", "Icon2017", "Icon2019", "Icon2022", "IconCustom"];
    let title = Some(old.text("RobloxTitle")).filter(|t| !t.is_empty() && *t != "Roblox");
    let borderless = old.is("FakeBorderlessFullscreen") == Some(true);
    let icon = old.choice("RobloxIcon", &ICONS).filter(|i| *i != 0);
    // Fishstrap has a main switch for these; where it is off, none of them did anything.
    if old.is("EnableWindowManipulation") == Some(false) {
        if title.is_some() || borderless || icon.is_some() {
            notes.push(format!("Window changes were switched off in {name}, so its window title, icon and borderless choices did not come over."));
        }
        return;
    }
    if let Some(title) = title {
        config.setup.window_title = title.into();
        notes.push(format!("The window title \"{title}\" came over."));
    }
    if borderless {
        config.setup.borderless = true;
        notes.push("Borderless fullscreen is on.".into());
    }
    let Some(icon) = icon else { return };
    let custom = old.text("RobloxIconCustomLocation");
    if ICONS.get(icon) != Some(&"IconCustom") || custom.is_empty() {
        notes.push(format!("The window icon you picked is built into {name} and did not come over. Pick a picture instead."));
        return;
    }
    match share::keep(paths, Path::new(custom)) {
        Ok(kept) => {
            config.setup.window_icon = Some(kept);
            notes.push("Your window icon came over.".into());
        }
        Err(e) => notes.push(format!("Your window icon could not be copied. {e}")),
    }
}

fn import_apps(old: Old, config: &mut Config, notes: &mut Vec<String>) {
    let apps: Vec<HelperApp> =
        old.0.get("CustomIntegrations").and_then(Value::as_array).into_iter().flatten().filter_map(helper_app).collect();
    if apps.is_empty() {
        return;
    }
    notes.push(format!("{} helper {} came over.", apps.len(), if apps.len() == 1 { "app" } else { "apps" }));
    for app in apps {
        if !config.setup.apps.iter().any(|a| a.path == app.path && a.args == app.args) {
            config.setup.apps.push(app);
        }
    }
}

fn import_launching(paths: &Paths, old: Old, config: &mut Config, notes: &mut Vec<String>) {
    if old.is("ConfirmLaunches") == Some(false) {
        config.ask_before_second = false;
        notes.push("Fastrap will not ask before leaving a game for another one.".into());
    }
    if old.is("EnableRobloxBackgroundApp") == Some(true) {
        config.setup.background_app = Some(true);
        notes.push("Roblox may stay in the background.".into());
    }
    if let Some(theme @ 1..) = old.choice("RobloxTheme", &["Default", "Light", "Dark"]) {
        let theme = if theme == 1 { "light" } else { "dark" };
        config.setup.app_theme = theme.into();
        notes.push(format!("The {theme} Roblox theme came over."));
    }
    if old.is("ForceRobloxLanguage") == Some(true) {
        config.setup.force_language = true;
        notes.push("Roblox will use the language of the website you start it from.".into());
    }
    // The other app makes Roblox's settings file read-only to keep them.
    if fs::metadata(paths.roblox_settings()).is_ok_and(|m| m.permissions().readonly()) {
        config.setup.lock_roblox = true;
        notes.push("Roblox still cannot change its settings back.".into());
    }
    let channel = old.text("Channel");
    let usual = ["", "production", "live"].iter().any(|c| c.eq_ignore_ascii_case(channel));
    if !usual && channel.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        config.channel = channel.into();
        notes.push(format!("The Roblox channel \"{channel}\" came over."));
    }
    if let Some(mode @ 1..) = old.choice("ChannelChangeMode", &["Automatic", "Prompt", "Ignore"]) {
        config.channel_links = if mode == 1 { "ask" } else { "ignore" }.into();
        notes.push(if mode == 1 {
            "Fastrap will ask when the website wants another channel.".into()
        } else {
            "Fastrap will stay on your channel when the website wants another.".into()
        });
    }
}

fn import_following(old: Old, config: &mut Config, notes: &mut Vec<String>) {
    if old.is("EnableActivityTracking") == Some(false) {
        config.follow_games = false;
        config.keep_history = false;
        notes.push("Following which game is running is off, and no history is kept.".into());
    }
    if old.is("ShowServerDetails") == Some(true) {
        config.show_server_location = true;
        notes.push("Fastrap will say where the server is when you join.".into());
    }
    if old.is("CheckForUpdates") == Some(false) {
        config.update_fastrap = false;
        notes.push("Fastrap will not update itself.".into());
    }
    if old.is("UseDiscordRichPresence") == Some(false) {
        config.discord = false;
        notes.push("Showing Roblox on Discord is off.".into());
    } else if old.is("HideRPCButtons") == Some(false) {
        config.discord = true;
        config.discord_join_button = true;
        notes.push("Roblox shows on your Discord profile, and people can join you from there.".into());
    }
}

fn import_cleaner(old: Old, config: &mut Config, notes: &mut Vec<String>) {
    const AGES: [&str; 6] = ["Never", "OneDay", "OneWeek", "TwoWeeks", "OneMonth", "TwoMonths"];
    const USUAL: usize = 3;
    if let Some(age) = old.choice("CleanerOptions", &AGES).filter(|a| *a != USUAL) {
        config.clean_after = [0, 1, 7, 14, 30, 60].get(age).copied().unwrap_or(0);
        notes.push(match config.clean_after {
            0 => "Old files are never deleted.".into(),
            1 => "Files older than 1 day are deleted.".into(),
            days => format!("Files older than {days} days are deleted."),
        });
    }
    let Some(folders) = old.0.get("CleanerDirectories").and_then(Value::as_array) else { return };
    let has = |name: &str| folders.iter().any(|f| f.as_str() == Some(name));
    let usual = ["RobloxCache", "RobloxStudioCache", "RobloxLogs", "FishstrapLogs"];
    if folders.len() == usual.len() && usual.iter().all(|f| has(f)) {
        return;
    }
    config.clean_roblox_logs = has("RobloxLogs");
    config.clean_roblox_cache = has("RobloxCache");
    config.clean_own_logs = has("FishstrapLogs") || has("FishstrapCache");
    notes.push("Your choice of folders to clean came over. Fastrap never cleans Roblox Studio's cache.".into());
}

/// What the player had turned on that Fastrap has no equivalent for.
fn missing(name: &str, old: Old, notes: &mut Vec<String>) {
    let gone = [
        (old.is("EnableBetterMatchmaking") == Some(true), "picking servers automatically"),
        (old.is("ShowAccountOnRichPresence") == Some(true), "showing your account on Discord"),
        (old.is("AllowDiscordInvites") == Some(true), "Discord invites"),
        (old.is("UseDisableAppPatch") == Some(true), "closing Roblox instead of returning to its app"),
        (old.is("BackgroundUpdatesEnabled") == Some(true), "updating Roblox in the background"),
        (!old.text("SelectedCustomTheme").is_empty(), "your custom launch screen"),
    ];
    let gone: Vec<&str> = gone.into_iter().filter_map(|(had, what)| had.then_some(what)).collect();
    if !gone.is_empty() {
        notes.push(format!("Not in Fastrap, so left in {name}: {}.", gone.join(", ")));
    }
}

fn read_text(path: &Path) -> std::io::Result<String> {
    let bytes = fs::read(path)?;
    let body = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    Ok(String::from_utf8_lossy(body).into_owned())
}

fn helper_app(value: &Value) -> Option<HelperApp> {
    let text = |key: &str| value.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let path = text("Location");
    (!path.trim().is_empty()).then(|| HelperApp {
        name: text("Name"),
        path: path.into(),
        args: text("LaunchArgs"),
        close_with_game: value.get("AutoClose").and_then(Value::as_bool).unwrap_or(true),
        before: value.get("PreLaunch").and_then(Value::as_bool).unwrap_or(false),
        delay: value.get("Delay").and_then(Value::as_u64).map_or(0, |ms| (ms / 1000).min(600) as u32),
        ..Default::default()
    })
}

fn import_flags(file: &Path, config: &mut Config, notes: &mut Vec<String>) {
    if !file.is_file() {
        return;
    }
    let Ok(found) = read_text(file).map_err(Into::into).and_then(|t| flags::parse_pasted(&t)) else {
        notes.push("The FastFlags file is damaged, so no flags came over.".into());
        return;
    };
    if found.is_empty() {
        return;
    }
    let allowed = flags::Allowlist::default();
    let ignored = found.keys().filter(|flag| !allowed.allows(flag)).count();
    let count = found.len();
    notes.push(match ignored {
        0 => format!("{count} FastFlags came over, and Roblox listens to all of them."),
        _ => format!("{count} FastFlags came over. Roblox will ignore {ignored} of them."),
    });
    config.setup.flags.extend(found);
}

fn import_mods(paths: &Paths, name: &str, from: &Path, config: &mut Config, notes: &mut Vec<String>) {
    let relative = |path: &Path| path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    let mut files = walk(from);
    files.retain(|f| relative(f) != flags::FILE.to_ascii_lowercase());

    if let Some(font) = files.iter().find(|f| relative(f) == "content/fonts/customfont.ttf") {
        match share::keep(paths, &from.join(font)) {
            Ok(kept) => {
                config.setup.font = Font::File(kept);
                notes.push("Your custom font came over.".into());
            }
            Err(e) => notes.push(format!("Your custom font could not be copied. {e}")),
        }
        files.retain(|f| {
            let f = relative(f);
            f != "content/fonts/customfont.ttf" && !f.starts_with("content/fonts/families/")
        });
    }
    if let Some(emoji) = files.iter().find(|f| relative(f) == fonts::EMOJI_FILE.to_ascii_lowercase()).cloned() {
        match share::keep(paths, &from.join(&emoji)) {
            Ok(kept) => {
                config.setup.emoji = Emoji::File(kept);
                notes.push("Your emoji came over.".into());
            }
            Err(e) => notes.push(format!("Your emoji could not be copied. {e}")),
        }
        files.retain(|f| *f != emoji);
    }
    if files.is_empty() {
        return;
    }

    let pack = format!("From {name}");
    let target = paths.mods().join(&pack);
    let (mut total, mut copied, mut too_big, mut failed) = (0u64, 0, 0, 0);
    for file in files {
        let source = from.join(&file);
        let size = fs::metadata(&source).map_or(0, |m| m.len());
        if total.saturating_add(size) > MODS_LIMIT {
            too_big += 1;
            continue;
        }
        let to = target.join(&file);
        let done = to.parent().map_or(Ok(()), fs::create_dir_all).and_then(|()| fs::copy(&source, &to));
        match done {
            Ok(_) => {
                total += size;
                copied += 1;
            }
            Err(_) => failed += 1,
        }
    }
    if copied > 0 {
        if !config.setup.mods.iter().any(|m| m.name == pack) {
            config.setup.mods.push(ModChoice { name: pack.clone(), on: true });
        }
        notes.push(format!("{copied} modified files came over as the mod pack \"{pack}\"."));
    }
    if too_big > 0 {
        notes.push(format!("{too_big} files were left out because the mods are larger than 1 GB."));
    }
    if failed > 0 {
        notes.push(format!("{failed} files could not be copied. Close {name} and import again."));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    #[test]
    fn brings_everything_over() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        assert!(find(&paths).is_empty());
        let old = dir.path().join("Fishstrap");
        put(&old.join("Settings.json"), b"\xEF\xBB\xBF{\"RobloxTitle\":\"Mine\",\"FakeBorderlessFullscreen\":true,\"UseFastFlagManager\":true,\"Theme\":\"odd\",\"CustomIntegrations\":[{\"Name\":\"A\",\"Location\":\"C:\\\\a.exe\",\"LaunchArgs\":\"-x\",\"AutoClose\":false,\"Delay\":2500},{\"Name\":\"empty\"},5]}");
        let mods = old.join("Modifications");
        put(&mods.join(flags::FILE), b"\xEF\xBB\xBF{\"FFlagDebugSkyGray\":\"True\",\"DFIntNope\":3}");
        put(&mods.join("content/textures/a.png"), b"png");
        put(&mods.join("content/fonts/CustomFont.ttf"), b"font");
        put(&mods.join("content/fonts/families/Arimo.json"), b"{}");

        let found = find(&paths);
        assert_eq!(found, [Found { name: "Fishstrap".into(), dir: old.clone() }]);
        let mut config = Config::default();
        let notes = import(&paths, &found[0], &mut config).unwrap();
        let once = config.clone();
        assert_eq!(import(&paths, &found[0], &mut config).unwrap(), notes);
        assert_eq!(config, once, "importing twice adds nothing");
        let setup = config.setup;
        assert_eq!(setup.flags["DFIntNope"], "3");
        assert_eq!(setup.window_title, "Mine");
        assert!(setup.borderless);
        assert_eq!(setup.apps, [HelperApp { name: "A".into(), path: "C:\\a.exe".into(), args: "-x".into(), close_with_game: false, delay: 2, ..Default::default() }]);
        let Font::File(font) = setup.font else { panic!("no font") };
        assert!(font.starts_with(paths.files()) && fs::read(font).unwrap() == b"font");
        assert_eq!(setup.mods, [ModChoice { name: "From Fishstrap".into(), on: true }]);
        let pack = paths.mods().join("From Fishstrap");
        assert_eq!(walk(&pack), [PathBuf::from("content/textures/a.png")]);
        assert!(notes.iter().any(|n| n == "2 FastFlags came over. Roblox will ignore 1 of them."), "{notes:?}");
    }

    #[test]
    fn little_or_broken_settings() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let from = Found { name: "Bloxstrap".into(), dir: dir.path().join("Bloxstrap") };
        let mut config = Config::default();
        assert!(import(&paths, &from, &mut config).is_err());
        put(&from.dir.join("Settings.json"), b"\0\0");
        assert!(import(&paths, &from, &mut config).is_err());
        put(&from.dir.join("Settings.json"), br#"{"RobloxTitle":"Roblox","UseFastFlagManager":false,"CustomIntegrations":null}"#);
        put(&from.dir.join("Modifications").join(flags::FILE), br#"{"FFlagA":"True"}"#);
        let notes = import(&paths, &from, &mut config).unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(notes, ["Bloxstrap has nothing to bring over."]);
        assert!(!paths.mods().exists());
    }

    /// Every setting written out at the other app's own defaults changes nothing.
    #[test]
    fn untouched_settings_change_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let from = Found { name: "Fishstrap".into(), dir: dir.path().join("Fishstrap") };
        put(&from.dir.join("Settings.json"), br#"{"ConfirmLaunches":true,"EnableActivityTracking":true,"ShowServerDetails":false,
            "UseDiscordRichPresence":true,"HideRPCButtons":true,"Channel":"production","ChannelChangeMode":0,"CheckForUpdates":true,
            "EnableRobloxBackgroundApp":false,"RobloxTheme":0,"ForceRobloxLanguage":false,"CleanerOptions":3,
            "CleanerDirectories":["RobloxLogs","RobloxCache","RobloxStudioCache","FishstrapLogs"],"RobloxTitle":"Roblox",
            "RobloxIcon":0,"RobloxIconCustomLocation":"","FakeBorderlessFullscreen":false,"EnableWindowManipulation":false,
            "SelectedCustomTheme":null,"CustomIntegrations":[]}"#);
        let mut config = Config { discord: true, clean_after: 7, ..Default::default() };
        let before = config.clone();
        assert_eq!(import(&paths, &from, &mut config).unwrap(), ["Fishstrap has nothing to bring over."]);
        assert_eq!(config, before);
    }

    #[test]
    fn changed_settings_come_over() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let from = Found { name: "Fishstrap".into(), dir: dir.path().join("Fishstrap") };
        let icon = dir.path().join("mine.ico");
        put(&icon, b"icon");
        let settings = serde_json::json!({
            "ConfirmLaunches": false, "EnableActivityTracking": false, "ShowServerDetails": true, "HideRPCButtons": false,
            "Channel": "zlive-1", "ChannelChangeMode": 1, "EnableRobloxBackgroundApp": true, "RobloxTheme": "Dark",
            "ForceRobloxLanguage": true, "CleanerOptions": 4, "CleanerDirectories": ["RobloxLogs"], "RobloxIcon": 8,
            "RobloxIconCustomLocation": icon, "EnableBetterMatchmaking": true, "CheckForUpdates": false,
        });
        put(&from.dir.join("Settings.json"), settings.to_string().as_bytes());
        let mut config = Config::default();
        let notes = import(&paths, &from, &mut config).unwrap();
        assert!(!config.ask_before_second && !config.follow_games && !config.keep_history && config.show_server_location);
        assert!(config.discord_join_button && config.discord && config.discord_app_id.is_empty() && config.update_roblox && !config.update_fastrap);
        assert_eq!((config.channel.as_str(), config.channel_links.as_str(), config.clean_after), ("zlive-1", "ask", 30));
        assert!(config.clean_roblox_logs && !config.clean_roblox_cache && !config.clean_own_logs);
        assert_eq!((config.setup.app_theme.as_str(), config.setup.background_app, config.setup.force_language), ("dark", Some(true), true));
        assert_eq!(fs::read(config.setup.window_icon.unwrap()).unwrap(), b"icon");
        assert!(notes.iter().any(|n| n.starts_with("Not in Fastrap") && n.contains("servers automatically")), "{notes:?}");
    }

    #[test]
    fn built_in_icons_and_bad_values_stay_behind() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let from = Found { name: "Bloxstrap".into(), dir: dir.path().join("Bloxstrap") };
        put(&from.dir.join("Settings.json"), br#"{"RobloxIcon":3,"Channel":"a/../b","RobloxTheme":99,"CleanerOptions":-1}"#);
        let mut config = Config::default();
        let notes = import(&paths, &from, &mut config).unwrap();
        assert_eq!(config, Config::default());
        assert_eq!(notes, ["The window icon you picked is built into Bloxstrap and did not come over. Pick a picture instead."]);
    }
}
