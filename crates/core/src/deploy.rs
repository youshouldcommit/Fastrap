//! Finding, downloading and installing Roblox itself.

use crate::config::{load_json, save_json};
use crate::overlay::{self, hex, writable};
use crate::paths::{Paths, safe_relative, write_atomic};
use crate::system::Only;
use crate::{Context, Error, Result, exe_options, log, net, storage};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const PLAYER: &str = "RobloxPlayerBeta.exe";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Latest {
    pub version: String,
    pub guid: String,
}

/// `state.json`: facts about this PC, as opposed to choices.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub installed: Option<Installed>,
    pub latest: Latest,
    /// When `latest` was fetched, in milliseconds since 1970.
    pub checked: u64,
    pub channel: String,
    /// Roblox settings Fastrap changed, with the player's own values.
    pub restore: BTreeMap<String, String>,
    /// Fastrap made Roblox's settings file read-only.
    pub locked: bool,
    /// Fingerprint of the last applied setup.
    pub applied: String,
    /// What Fastrap changed in Roblox's app storage.
    pub storage: storage::Kept,
    /// What Fastrap told Windows about a Roblox program, by the program's full path.
    pub exe_options: BTreeMap<String, exe_options::Changed>,
    /// What handled each Roblox link protocol before Fastrap took it.
    pub handlers: BTreeMap<String, String>,
    /// When Fastrap last asked for a newer version of itself, in milliseconds since 1970.
    pub fastrap_checked: u64,
    /// A release tag, never a download URL or a program.
    pub fastrap_release: String,
    /// The version whose notice was dismissed.
    pub fastrap_dismissed: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Installed {
    pub guid: String,
    pub version: String,
    pub packages: BTreeMap<String, Package>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Package {
    pub md5: String,
    pub files: Vec<String>,
}

const APIS: [&str; 2] = ["https://clientsettingscdn.roblox.com", "https://clientsettings.roblox.com"];
const MIRRORS: [&str; 4] = [
    "https://setup.rbxcdn.com",
    "https://setup-aws.rbxcdn.com",
    "https://setup-ak.rbxcdn.com",
    "https://s3.amazonaws.com/setup.roblox.com",
];
/// Where each package of the manifest belongs inside the version folder.
const FOLDERS: [(&str, &str); 22] = [
    ("RobloxApp.zip", ""),
    ("Libraries.zip", ""),
    ("redist.zip", ""),
    ("WebView2.zip", ""),
    ("shaders.zip", "shaders"),
    ("ssl.zip", "ssl"),
    ("content-avatar.zip", "content/avatar"),
    ("content-configs.zip", "content/configs"),
    ("content-fonts.zip", "content/fonts"),
    ("content-sky.zip", "content/sky"),
    ("content-sounds.zip", "content/sounds"),
    ("content-textures2.zip", "content/textures"),
    ("content-models.zip", "content/models"),
    ("content-textures3.zip", "PlatformContent/pc/textures"),
    ("content-terrain.zip", "PlatformContent/pc/terrain"),
    ("content-platform-fonts.zip", "PlatformContent/pc/fonts"),
    ("content-platform-dictionaries.zip", "PlatformContent/pc/shared_compression_dictionaries"),
    ("extracontent-luapackages.zip", "ExtraContent/LuaPackages"),
    ("extracontent-translations.zip", "ExtraContent/translations"),
    ("extracontent-models.zip", "ExtraContent/models"),
    ("extracontent-textures.zip", "ExtraContent/textures"),
    ("extracontent-places.zip", "ExtraContent/places"),
];
const NOT_NEEDED: [&str; 2] = ["RobloxPlayerInstaller.exe", "WebView2RuntimeInstaller.zip"];
const APP_SETTINGS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n<Settings>\r\n\t<ContentFolder>content</ContentFolder>\r\n\t<BaseUrl>http://www.roblox.com</BaseUrl>\r\n</Settings>\r\n";
/// Written last inside a version folder: what it was made from.
const RECORD: &str = ".fastrap-install.json";
const WORKERS: usize = 6;
/// How long the list of files may take when there is a version to play instead.
const LIST_LIMIT: Duration = Duration::from_millis(if cfg!(test) { 800 } else { 6000 });

pub(crate) fn is_guid(guid: &str) -> bool {
    guid.strip_prefix("version-").is_some_and(|hex| !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The one way to change `state.json`, so the settings window and a launch running
/// side by side do not undo each other.
pub(crate) fn update_state(paths: &Paths, change: impl FnOnce(&mut State)) -> Result<()> {
    static LOCK: Mutex<()> = Mutex::new(());
    let _held = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // The same between processes. Windows lets go of the lock when the file closes.
    fs::create_dir_all(&paths.root)?;
    let file = OpenOptions::new().create(true).truncate(false).write(true).open(paths.lock())?;
    file.lock()?;
    let mut state: State = load_json(&paths.state())?;
    change(&mut state);
    save_json(&paths.state(), &state)
}

/// Held while Roblox's files are being installed, changed or removed, so no two
/// processes do that at once. Asking again on the same thread is free.
pub struct Turn {
    held: Option<(Only, PathBuf)>,
}

thread_local! {
    static HELD: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

impl Drop for Turn {
    fn drop(&mut self) {
        if let Some((_, root)) = &self.held {
            HELD.with(|held| held.borrow_mut().retain(|r| r != root));
        }
    }
}

/// The turn, or `None` while another process has it.
pub fn try_turn(paths: &Paths) -> Option<Turn> {
    let root = paths.root.clone();
    if HELD.with(|held| held.borrow().contains(&root)) {
        return Some(Turn { held: None });
    }
    let name = format!("install-{}", hex(&Md5::digest(root.to_string_lossy().to_lowercase().as_bytes())));
    let only = Only::acquire(&name)?;
    // Left behind when Fastrap was closed during a download.
    let _ = fs::remove_file(ahead_file(paths));
    HELD.with(|held| held.borrow_mut().push(root.clone()));
    Some(Turn { held: Some((only, root)) })
}

/// Waits for the turn. `waiting` runs each time it is still someone else's.
pub fn wait_turn(paths: &Paths, cancel: &AtomicBool, waiting: &mut dyn FnMut()) -> Result<Turn> {
    loop {
        if let Some(turn) = try_turn(paths) {
            return Ok(turn);
        }
        cancelled(cancel)?;
        waiting();
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

fn normal_channel(channel: &str) -> Result<String> {
    let channel = channel.trim();
    if channel.is_empty() || channel.eq_ignore_ascii_case("production") || channel.eq_ignore_ascii_case("live") {
        return Ok("production".into());
    }
    if !channel.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        return Err("The update channel may only hold letters, numbers and dashes".into());
    }
    Ok(channel.into())
}

/// The current Roblox version. Uses the answer from the last 10 minutes when there is one.
pub fn latest(paths: &Paths, channel: &str, limit: Duration) -> Result<Latest> {
    latest_with(paths, channel, limit, false, &net::bytes)
}

/// Like `latest`, but asks Roblox even when an answer from the last 10 minutes is at hand.
pub fn check_now(paths: &Paths, channel: &str, limit: Duration) -> Result<Latest> {
    latest_with(paths, channel, limit, true, &net::bytes)
}

fn latest_with(
    paths: &Paths,
    channel: &str,
    limit: Duration,
    fresh: bool,
    fetch: &dyn Fn(&str, Duration) -> Result<Vec<u8>>,
) -> Result<Latest> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Answer {
        version: String,
        client_version_upload: String,
    }

    let channel = normal_channel(channel)?;
    let state: State = load_json(&paths.state()).unwrap_or_default();
    if !fresh && state.channel == channel && is_guid(&state.latest.guid) && now().abs_diff(state.checked) < 600_000 {
        return Ok(state.latest);
    }
    let mut path = "/v2/client-version/WindowsPlayer".to_string();
    if channel != "production" {
        path = format!("{path}/channel/{channel}");
    }
    let start = Instant::now();
    let mut failed = Error("no time left".into());
    for (index, api) in APIS.iter().enumerate() {
        let left = limit.saturating_sub(start.elapsed());
        // The first address may not use up all the time, or the second never gets a chance.
        let share = if index == 0 { left.mul_f32(0.6) } else { left };
        if share.is_zero() {
            break;
        }
        let answer = fetch(&format!("{api}{path}"), share).and_then(|body| Ok(serde_json::from_slice::<Answer>(&body)?));
        match answer {
            Ok(a) if is_guid(&a.client_version_upload) => {
                let latest = Latest { version: a.version, guid: a.client_version_upload };
                let saved = update_state(paths, |s| {
                    s.latest = latest.clone();
                    s.checked = now();
                    s.channel = channel;
                });
                // Not being able to remember the answer is no reason to hold up the launch.
                if let Err(e) = saved {
                    log::line(format!("Could not save the Roblox version: {e}"));
                }
                return Ok(latest);
            }
            Ok(_) => failed = "Roblox sent a version name Fastrap does not accept".into(),
            Err(e) => failed = e,
        }
    }
    Err(Error(format!("Could not check the Roblox version: {failed}")))
}

/// The installed version, if its program is really there.
pub fn installed(paths: &Paths) -> Option<Installed> {
    load_json::<State>(&paths.state())
        .unwrap_or_default()
        .installed
        .filter(|i| is_guid(&i.guid) && version_dir(paths, &i.guid).join(PLAYER).is_file())
}

pub fn version_dir(paths: &Paths, guid: &str) -> PathBuf {
    paths.versions().join(guid)
}

/// Where downloads come from: an address in, the bytes behind it out.
pub type Open<'a> = dyn Fn(&str) -> Result<Box<dyn Read + Send>> + Sync + 'a;

/// Installs `latest` next to the current version and switches over at the end.
/// `progress` gets bytes done and bytes in total. Safe to cancel or kill at any moment.
pub fn install(paths: &Paths, latest: &Latest, cancel: &AtomicBool, progress: &(dyn Fn(u64, u64) + Sync)) -> Result<Installed> {
    install_with(paths, latest, cancel, progress, &|url| Ok(download(url)))
}

fn ahead_file(paths: &Paths) -> PathBuf {
    paths.root.join("ahead")
}

/// How far a download started by `ahead` is, while it runs.
pub fn ahead_done(paths: &Paths) -> Option<f32> {
    fs::read_to_string(ahead_file(paths)).ok()?.parse().ok().map(|percent: u8| f32::from(percent.min(100)) / 100.0)
}

/// Fetches a version newer than the installed one while nobody waits for it. `None` when
/// there is nothing to do; a first install is left to the first launch.
pub fn ahead(paths: &Paths, channel: &str, cancel: &AtomicBool) -> Result<Option<Installed>> {
    ahead_with(paths, channel, cancel, &net::bytes, &|url| Ok(download(url)))
}

fn ahead_with(paths: &Paths, channel: &str, cancel: &AtomicBool, fetch: &dyn Fn(&str, Duration) -> Result<Vec<u8>>, open: &Open) -> Result<Option<Installed>> {
    let Some(_turn) = try_turn(paths) else { return Ok(None) };
    let Some(installed) = installed(paths) else { return Ok(None) };
    let latest = latest_with(paths, channel, Duration::from_secs(10), false, fetch)?;
    if latest.guid == installed.guid {
        return Ok(None);
    }
    struct Gone(PathBuf);
    impl Drop for Gone {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let file = Gone(ahead_file(paths));
    let _ = fs::write(&file.0, "0");
    let shown = std::sync::atomic::AtomicU64::new(0);
    let done = install_with(paths, &latest, cancel, &|done, total| {
        let percent = (done * 100).checked_div(total).unwrap_or(0);
        if shown.swap(percent, Relaxed) != percent {
            let _ = fs::write(&file.0, percent.to_string());
        }
    }, open)?;
    clean_up(paths);
    Ok(Some(done))
}

/// Fresh files for a version that may already be there, for when something in it is broken.
/// The old folder stays until the new one is complete. Refuses while that version runs.
pub fn reinstall(paths: &Paths, latest: &Latest, cancel: &AtomicBool, progress: &(dyn Fn(u64, u64) + Sync)) -> Result<Installed> {
    build_version(paths, latest, cancel, progress, &|url| Ok(download(url)), true)
}

/// A download that runs on a thread of its own. Reading it says `WouldBlock` while nothing
/// has arrived, so a silent server never holds up Cancel.
struct Arriving {
    chunks: Receiver<io::Result<Vec<u8>>>,
    current: io::Cursor<Vec<u8>>,
    done: bool,
}

impl Arriving {
    fn new(open: impl FnOnce() -> Result<Box<dyn Read + Send>> + Send + 'static) -> Self {
        let (send, chunks) = sync_channel(4);
        // Not joined: a request nobody waits for any more ends by its own time limits.
        std::thread::spawn(move || {
            let mut reader = match open() {
                Ok(reader) => reader,
                Err(e) => return drop(send.send(Err(io::Error::other(e.0)))),
            };
            loop {
                let mut chunk = vec![0; 64 * 1024];
                let read = reader.read(&mut chunk).map(|n| {
                    chunk.truncate(n);
                    chunk
                });
                let last = read.as_ref().map_or(true, Vec::is_empty);
                if send.send(read).is_err() || last {
                    break;
                }
            }
        });
        Arriving { chunks, current: Default::default(), done: false }
    }
}

impl Read for Arriving {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let n = self.current.read(buf)?;
            if n > 0 || self.done || buf.is_empty() {
                return Ok(n);
            }
            match self.chunks.recv_timeout(Duration::from_millis(100)) {
                Ok(chunk) => {
                    let chunk = chunk?;
                    self.done = chunk.is_empty();
                    self.current = io::Cursor::new(chunk);
                }
                Err(RecvTimeoutError::Timeout) => return Err(io::ErrorKind::WouldBlock.into()),
                Err(RecvTimeoutError::Disconnected) => return Err(io::ErrorKind::UnexpectedEof.into()),
            }
        }
    }
}

fn download(url: &str) -> Box<dyn Read + Send> {
    let url = url.to_string();
    Box::new(Arriving::new(move || net::stream(&url)))
}

/// The list of files, given up on at `deadline` or when cancelled.
fn read_list(mut reader: Box<dyn Read + Send>, cancel: &AtomicBool, deadline: Option<Instant>) -> Result<String> {
    let mut list = Vec::new();
    let mut piece = [0; 8192];
    while list.len() < 1 << 20 {
        cancelled(cancel)?;
        if deadline.is_some_and(|end| Instant::now() >= end) {
            return Err("the server did not answer in time".into());
        }
        match reader.read(&mut piece) {
            Ok(0) => break,
            Ok(n) => list.extend_from_slice(piece.get(..n).unwrap_or_default()),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(String::from_utf8_lossy(&list).into_owned())
}

#[derive(Debug, PartialEq)]
struct Item {
    name: String,
    md5: String,
    packed: u64,
    unpacked: u64,
}

fn parse_manifest(text: &str) -> Result<Vec<Item>> {
    let bad = || Error("Roblox's list of files could not be read. Try again in a few minutes".into());
    let mut lines = text.lines().map(str::trim);
    if lines.next() != Some("v0") {
        return Err(bad());
    }
    let lines: Vec<&str> = lines.filter(|l| !l.is_empty()).collect();
    if lines.is_empty() || !lines.len().is_multiple_of(4) {
        return Err(bad());
    }
    lines
        .as_chunks::<4>()
        .0
        .iter()
        .map(|[name, md5, packed, unpacked]| {
            if md5.len() != 32 || !md5.bytes().all(|b| b.is_ascii_hexdigit()) || name.contains(['/', '\\', '?', '#']) {
                return Err(bad());
            }
            Ok(Item {
                name: name.to_string(),
                md5: md5.to_ascii_lowercase(),
                packed: packed.parse().map_err(|_| bad())?,
                unpacked: unpacked.parse().map_err(|_| bad())?,
            })
        })
        .collect()
}

fn cancelled(cancel: &AtomicBool) -> Result<()> {
    if cancel.load(Relaxed) { Err("The installation was cancelled".into()) } else { Ok(()) }
}

/// What the record inside a version folder holds.
#[derive(Serialize, Deserialize)]
struct Record {
    #[serde(flatten)]
    installed: Installed,
    /// Size of each file as it was unpacked.
    #[serde(default)]
    sizes: BTreeMap<String, u64>,
}

/// A version folder that was finished and still has every file, each with its own size.
/// `changed` are the lower-case paths Fastrap has put its own files over.
fn complete(dir: &Path, guid: &str, changed: &BTreeSet<String>) -> Option<Installed> {
    let record: Record = serde_json::from_slice(&fs::read(dir.join(RECORD)).ok()?).ok()?;
    let right = |file: &String| {
        fs::metadata(dir.join(file)).is_ok_and(|meta| {
            meta.is_file() && record.sizes.get(file).is_none_or(|size| meta.len() == *size || changed.contains(&file.to_lowercase()))
        })
    };
    let whole = record.installed.guid == guid
        && dir.join(PLAYER).is_file()
        && record.installed.packages.values().flat_map(|p| &p.files).all(right);
    whole.then_some(record.installed)
}

fn switch_to(paths: &Paths, installed: &Installed) -> Result<()> {
    update_state(paths, |s| {
        s.installed = Some(installed.clone());
        s.applied.clear();
    })
}

fn free_space(dir: &Path) -> Option<u64> {
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0u64;
    // SAFETY: `wide` ends in a zero and `free` outlives the call; the unused outputs may be null.
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
    };
    (ok != 0).then_some(free)
}

/// `install` with the downloads coming from `open`, so tests need no network.
pub fn install_with(paths: &Paths, latest: &Latest, cancel: &AtomicBool, progress: &(dyn Fn(u64, u64) + Sync), open: &Open) -> Result<Installed> {
    build_version(paths, latest, cancel, progress, open, false)
}

fn build_version(
    paths: &Paths,
    latest: &Latest,
    cancel: &AtomicBool,
    progress: &(dyn Fn(u64, u64) + Sync),
    open: &Open,
    fresh: bool,
) -> Result<Installed> {
    if !is_guid(&latest.guid) {
        return Err("That is not a Roblox version Fastrap can install".into());
    }
    let _turn = wait_turn(paths, cancel, &mut || {})?;
    let dir = version_dir(paths, &latest.guid);
    if fresh {
        if running(&dir) {
            return Err("Roblox is running from this version. Close Roblox and try again".into());
        }
    } else if let Some(done) = complete(&dir, &latest.guid, &overlay::replaced(&paths.originals().join(&latest.guid))) {
        switch_to(paths, &done)?;
        return Ok(done);
    }
    cancelled(cancel)?;

    let channel = normal_channel(&load_json::<State>(&paths.state()).unwrap_or_default().channel)?;
    let prefix = if channel == "production" { "" } else { "/channel/common" };
    let base = |attempt: usize| format!("{}{prefix}/{}-", MIRRORS[attempt % MIRRORS.len()], latest.guid);

    let mut items = None;
    let mut failed = Error(String::new());
    let give_up = (!fresh && installed(paths).is_some()).then(|| Instant::now() + LIST_LIMIT);
    for attempt in 0..MIRRORS.len() {
        cancelled(cancel)?;
        if give_up.is_some_and(|end| Instant::now() >= end) {
            break;
        }
        // One silent address may not use up all the time, or the others never get a chance.
        let deadline = give_up.map(|end| end.min(Instant::now() + LIST_LIMIT / 2));
        let text = open(&format!("{}rbxPkgManifest.txt", base(attempt)))
            .and_then(|reader| parse_manifest(&read_list(reader, cancel, deadline)?));
        match text {
            Ok(found) => {
                items = Some(found);
                break;
            }
            Err(e) => failed = e,
        }
    }
    let mut items = items.ok_or_else(|| Error(format!("Could not get Roblox's list of files: {failed}. Check your internet connection")))?;
    items.retain(|item| {
        let known = FOLDERS.iter().any(|(name, _)| *name == item.name);
        if !known && !NOT_NEEDED.contains(&item.name.as_str()) {
            log::line(format!("Unknown Roblox package {} was skipped", item.name));
        }
        known
    });
    items.sort_by_key(|item| std::cmp::Reverse(item.packed));

    // A broken folder of this same version is not a source of good files, and a fresh
    // installation takes nothing from what is there.
    let old = installed(paths).filter(|i| !fresh && i.guid != latest.guid);
    let reusable = |item: &Item| old.as_ref().and_then(|o| o.packages.get(&item.name)).is_some_and(|p| p.md5 == item.md5);
    let new: Vec<&Item> = items.iter().filter(|i| !reusable(i)).collect();
    let needed = new.iter().fold(0u64, |sum, i| sum.saturating_add(i.unpacked)).saturating_add(100 << 20);
    fs::create_dir_all(paths.versions()).context("Could not create Fastrap's folder")?;
    if let Some(free) = free_space(&paths.versions()).filter(|free| *free < needed) {
        return Err(Error(format!("Roblox needs {} MB of free space and only {} MB is free. Make some room and try again", needed >> 20, free >> 20)));
    }

    let staging = paths.versions().join(format!(".new-{}", latest.guid));
    if staging.exists() {
        fs::remove_dir_all(&staging).context("Could not clear an earlier unfinished installation")?;
    }
    fs::create_dir_all(&staging)?;

    let built = (|| {
        let old_originals = old.as_ref().map(|o| paths.originals().join(&o.guid));
        let job = Job {
            staging: &staging,
            replaced: old_originals.as_deref().map(overlay::replaced).unwrap_or_default(),
            old: old.as_ref().zip(old_originals).map(|(o, originals)| (o, version_dir(paths, &o.guid), originals)),
            caches: [paths.local.join("Fishstrap/Downloads"), paths.local.join("Bloxstrap/Downloads"), paths.roblox.join("Downloads")],
            base: &base,
            open,
            cancel,
            stop: AtomicBool::new(false),
            done: AtomicU64::new(0),
            total: items.iter().map(|i| i.packed).sum(),
            progress,
        };
        let packages = job.run(&items)?;
        write_atomic(&staging.join("AppSettings.xml"), APP_SETTINGS.as_bytes())?;
        if !staging.join(PLAYER).is_file() {
            return Err(Error(format!("Roblox's download did not include {PLAYER}. Try again later")));
        }
        let sizes = packages
            .values()
            .flat_map(|p| &p.files)
            .filter_map(|f| Some((f.clone(), fs::metadata(staging.join(f)).ok()?.len())))
            .collect();
        let record = Record { installed: Installed { guid: latest.guid.clone(), version: latest.version.clone(), packages }, sizes };
        write_atomic(&staging.join(RECORD), &serde_json::to_vec(&record)?)?;
        cancelled(cancel)?;
        go_live(paths, &staging, &dir)?;
        Ok(record.installed)
    })();
    match built {
        Ok(installed) => {
            switch_to(paths, &installed)?;
            Ok(installed)
        }
        Err(e) => {
            let _ = fs::remove_dir_all(&staging);
            Err(e)
        }
    }
}

/// Windows often holds a new file for a moment, usually for an antivirus scan.
fn rename_soon(from: &Path, to: &Path) -> io::Result<()> {
    let start = Instant::now();
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(e) if start.elapsed() >= Duration::from_secs(2) => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// Puts the finished folder in place. A folder already there is moved aside first and
/// comes back if the new one cannot take its place.
fn go_live(paths: &Paths, staging: &Path, dir: &Path) -> Result<()> {
    let failed = |e: io::Error| Error(format!("Could not switch to the new Roblox version: {e}. Try again"));
    let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let aside = paths.versions().join(format!(".old-{name}"));
    let replacing = dir.exists();
    if replacing {
        if running(dir) {
            return Err("Roblox is still running from this version. Close Roblox and try again".into());
        }
        let _ = fs::remove_dir_all(&aside);
        rename_soon(dir, &aside).map_err(failed)?;
    }
    if let Err(e) = rename_soon(staging, dir) {
        if replacing {
            let _ = rename_soon(&aside, dir);
        }
        return Err(failed(e));
    }
    // Backups made from the folder that was there would restore into the wrong one.
    let _ = fs::remove_dir_all(paths.originals().join(&name));
    let _ = fs::remove_dir_all(&aside);
    Ok(())
}

/// Whether the program in this version folder is running. Opening a running program for
/// writing fails, also through another hard link to it.
fn running(dir: &Path) -> bool {
    let player = dir.join(PLAYER);
    if !player.is_file() {
        return false;
    }
    writable(&player);
    OpenOptions::new().write(true).open(&player).is_err()
}

/// Reads through to `inner` while hashing, counting and watching for cancel.
struct Tee<'a, 'b> {
    inner: Box<dyn Read + Send>,
    hash: Md5,
    count: u64,
    job: &'a Job<'b>,
}

impl Read for Tee<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = loop {
            if self.job.cancel.load(Relaxed) || self.job.stop.load(Relaxed) {
                return Err(io::Error::other("cancelled"));
            }
            match self.inner.read(buf) {
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                read => break read?,
            }
        };
        let read = buf.get(..n).unwrap_or_default();
        self.hash.update(read);
        self.count += n as u64;
        self.job.advance(n as u64);
        Ok(n)
    }
}

struct Job<'a> {
    staging: &'a Path,
    old: Option<(&'a Installed, PathBuf, PathBuf)>,
    /// Lower-case paths in the old version that hold our files instead of Roblox's.
    replaced: BTreeSet<String>,
    caches: [PathBuf; 3],
    base: &'a (dyn Fn(usize) -> String + Sync),
    open: &'a Open<'a>,
    cancel: &'a AtomicBool,
    stop: AtomicBool,
    done: AtomicU64,
    total: u64,
    progress: &'a (dyn Fn(u64, u64) + Sync),
}

/// The files one package has put in place so far.
struct Unpacked {
    folder: &'static str,
    files: Vec<String>,
    room: u64,
}

impl Unpacked {
    fn new(item: &Item) -> Self {
        let folder = FOLDERS.iter().find(|(name, _)| *name == item.name).map_or("", |(_, folder)| folder);
        Unpacked { folder, files: Vec::new(), room: item.unpacked.saturating_add(item.unpacked / 10).saturating_add(16 << 20) }
    }

    fn entry(&mut self, staging: &Path, name: &str, data: &mut impl Read) -> Result<()> {
        // Roblox's own packages start some folder names with a separator.
        let bare = name.trim_start_matches(['/', '\\']);
        if bare.is_empty() {
            return Ok(());
        }
        let Some(rel) = safe_relative(bare) else {
            log::line(format!("Skipped an unsafe file name in a Roblox package: {name}"));
            return Ok(());
        };
        let mut rel = overlay::slashed(&rel);
        if !self.folder.is_empty() {
            rel = format!("{}/{rel}", self.folder);
        }
        let to = staging.join(&rel);
        if name.ends_with(['/', '\\']) {
            fs::create_dir_all(to)?;
            return Ok(());
        }
        if let Some(dir) = to.parent() {
            fs::create_dir_all(dir)?;
        }
        // Whatever is there may be a link into the installed version, so never write into it.
        remove_file(&to)?;
        let mut file = File::create(&to)?;
        self.files.push(rel);
        let copied = io::copy(&mut data.take(self.room + 1), &mut file)?;
        file.flush()?;
        self.room = self.room.checked_sub(copied).ok_or("a package is larger than Roblox said")?;
        Ok(())
    }

    fn discard(self, staging: &Path) {
        for file in self.files {
            let _ = remove_file(&staging.join(file));
        }
    }
}

fn remove_file(path: &Path) -> io::Result<()> {
    writable(path);
    match fs::remove_file(path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

impl Job<'_> {
    fn advance(&self, bytes: u64) {
        let done = self.done.fetch_add(bytes, Relaxed) + bytes;
        (self.progress)(done.min(self.total), self.total);
    }

    fn run(&self, items: &[Item]) -> Result<BTreeMap<String, Package>> {
        let next = AtomicUsize::new(0);
        let packages = Mutex::new(BTreeMap::new());
        let failed = Mutex::new(None);
        std::thread::scope(|scope| {
            for _ in 0..WORKERS {
                scope.spawn(|| {
                    while let Some(item) = items.get(next.fetch_add(1, Relaxed)) {
                        if self.stop.load(Relaxed) {
                            break;
                        }
                        match self.package(item) {
                            Ok(files) => {
                                let package = Package { md5: item.md5.clone(), files };
                                packages.lock().unwrap_or_else(|e| e.into_inner()).insert(item.name.clone(), package);
                            }
                            Err(e) => {
                                failed.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert(e);
                                self.stop.store(true, Relaxed);
                            }
                        }
                    }
                });
            }
        });
        cancelled(self.cancel)?;
        match failed.into_inner().unwrap_or_else(|e| e.into_inner()) {
            Some(e) => Err(e),
            None => Ok(packages.into_inner().unwrap_or_else(|e| e.into_inner())),
        }
    }

    /// Puts one package into the new folder from the cheapest source that has it.
    fn package(&self, item: &Item) -> Result<Vec<String>> {
        cancelled(self.cancel)?;
        if let Some(files) = self.link(item) {
            self.advance(item.packed);
            return Ok(files);
        }
        for cache in &self.caches {
            let file = cache.join(&item.md5);
            if fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() == item.packed) {
                match self.unpack(item, &|| Ok(Box::new(File::open(&file)?) as Box<dyn Read + Send>)) {
                    Ok(files) => return Ok(files),
                    Err(e) => log::line(format!("Could not use {}: {e}", file.display())),
                }
                cancelled(self.cancel)?;
            }
        }
        let mut failed = Error(String::new());
        for attempt in 0..MIRRORS.len() {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(500));
            }
            cancelled(self.cancel)?;
            let url = format!("{}{}", (self.base)(attempt), item.name);
            match self.unpack(item, &|| (self.open)(&url)) {
                Ok(files) => return Ok(files),
                Err(e) => failed = e,
            }
            if self.stop.load(Relaxed) {
                break;
            }
            log::line(format!("Downloading {} failed: {failed}", item.name));
        }
        cancelled(self.cancel)?;
        Err(Error(format!("Could not download Roblox ({}): {failed}. Check your internet connection and try again", item.name)))
    }

    /// Hard-links the package's files out of the installed version when it has the same one.
    fn link(&self, item: &Item) -> Option<Vec<String>> {
        let (old, old_dir, originals) = self.old.as_ref()?;
        let package = old.packages.get(&item.name).filter(|p| p.md5 == item.md5)?;
        let mut done = Unpacked::new(item);
        for rel in &package.files {
            let linked = safe_relative(rel).and_then(|_| {
                let from = if self.replaced.contains(&rel.to_lowercase()) {
                    // Without the saved original this file would carry our change into the new version.
                    Some(overlay::original(old_dir, originals, rel)).filter(|p| p.starts_with(originals) && p.is_file())?
                } else {
                    old_dir.join(rel)
                };
                let to = self.staging.join(rel);
                fs::create_dir_all(to.parent()?).ok()?;
                remove_file(&to).ok()?;
                fs::hard_link(&from, &to).or_else(|_| fs::copy(&from, &to).map(drop)).ok()
            });
            if linked.is_none() {
                done.discard(self.staging);
                return None;
            }
            done.files.push(rel.clone());
        }
        Some(done.files)
    }

    /// Unpacks while the bytes arrive. A wrong checksum leaves nothing behind.
    fn unpack(&self, item: &Item, source: &dyn Fn() -> Result<Box<dyn Read + Send>>) -> Result<Vec<String>> {
        let mut out = Unpacked::new(item);
        let mut tee = Tee { inner: source()?, hash: Md5::new(), count: 0, job: self };
        let streamed = (|| {
            let unreadable = loop {
                match zip::read::read_zipfile_from_stream(&mut tee) {
                    Ok(Some(mut entry)) => {
                        let name = entry.name()?.into_owned();
                        out.entry(self.staging, &name, &mut entry)?;
                    }
                    Ok(None) => break false,
                    Err(_) => break true,
                }
            };
            // The checksum covers the whole file, including the list at its end.
            io::copy(&mut tee, &mut io::sink())?;
            if hex(&std::mem::take(&mut tee.hash).finalize()) != item.md5 {
                return Err(Error("the file arrived damaged".into()));
            }
            Ok(unreadable)
        })();
        let mut counted = tee.count;
        let result = match streamed {
            Ok(false) => Ok(()),
            // Sound by its checksum, but laid out so it can only be read from a file.
            Ok(true) => {
                std::mem::replace(&mut out, Unpacked::new(item)).discard(self.staging);
                self.done.fetch_sub(std::mem::take(&mut counted), Relaxed);
                self.through_file(item, source, &mut out, &mut counted)
            }
            Err(e) => Err(e),
        };
        match result {
            Ok(()) => Ok(out.files),
            Err(e) => {
                out.discard(self.staging);
                // Take the failed bytes back out of the progress.
                self.done.fetch_sub(counted, Relaxed);
                Err(e)
            }
        }
    }

    fn through_file(&self, item: &Item, source: &dyn Fn() -> Result<Box<dyn Read + Send>>, out: &mut Unpacked, counted: &mut u64) -> Result<()> {
        let temp = self.staging.join(format!(".{}.download", item.name));
        let done = (|| {
            let mut tee = Tee { inner: source()?, hash: Md5::new(), count: 0, job: self };
            let copied = File::create(&temp).and_then(|mut file| io::copy(&mut tee, &mut file));
            *counted = tee.count;
            copied?;
            if hex(&tee.hash.finalize()) != item.md5 {
                return Err(Error("the file arrived damaged".into()));
            }
            let mut archive = zip::ZipArchive::new(File::open(&temp)?).context("the package could not be opened")?;
            for index in 0..archive.len() {
                cancelled(self.cancel)?;
                let mut entry = archive.by_index(index)?;
                let name = entry.name()?.into_owned();
                out.entry(self.staging, &name, &mut entry)?;
            }
            Ok(())
        })();
        let _ = fs::remove_file(&temp);
        done
    }
}

/// Removes a version folder unless its program is running.
fn remove_version(dir: &Path) -> bool {
    let player = dir.join(PLAYER);
    // Deleting is not enough of a test: a running program can still lose one of its hard links.
    if player.exists() && (running(dir) || fs::remove_file(&player).is_err()) {
        return false;
    }
    fs::remove_dir_all(dir).is_ok()
}

fn folders(dir: &Path) -> impl Iterator<Item = (String, PathBuf)> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| Some((e.file_name().into_string().ok()?, e.path())))
}

/// Deletes versions and backups that are no longer used. Skips anything still running, and
/// does nothing while another process is installing: the next clean-up gets it.
pub fn clean_up(paths: &Paths) {
    let Some(_turn) = try_turn(paths) else { return };
    // Without knowing which version is in use, only unfinished ones are safe to remove.
    let keep = load_json::<State>(&paths.state()).unwrap_or_default().installed.map(|i| i.guid);
    for (name, dir) in folders(&paths.versions()) {
        let unused = keep.as_ref().is_some_and(|keep| name.starts_with("version-") && !name.eq_ignore_ascii_case(keep));
        if (unused || name.starts_with(".new-") || name.starts_with(".old-")) && remove_version(&dir) && unused {
            exe_options::forget(paths, &dir.join(PLAYER));
        }
    }
    let Some(keep) = keep else { return };
    for (name, dir) in folders(&paths.originals()) {
        if name.starts_with("version-") && !name.eq_ignore_ascii_case(&keep) && !paths.versions().join(&name).exists() {
            let _ = fs::remove_dir_all(dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Cursor;

    fn zipped(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    /// A zip whose sizes come after the data, which cannot be read as a stream.
    fn zipped_backwards(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new_stream(Vec::new());
        for (name, text) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn manifest(packages: &[(&str, &[u8])]) -> String {
        let mut text = "v0\r\n".to_string();
        for (name, bytes) in packages {
            text += &format!("{name}\r\n{}\r\n{}\r\n{}\r\n", hex(&Md5::digest(bytes)), bytes.len(), 1000);
        }
        text
    }

    /// Stands in for Roblox's servers: serves whatever ends a URL, and remembers what was asked.
    #[derive(Default)]
    struct Server {
        files: HashMap<String, Vec<u8>>,
        asked: Mutex<Vec<String>>,
    }

    impl Server {
        fn new(guid: &str, packages: &[(&str, &[u8])], serve: bool) -> Self {
            let mut files = HashMap::from([(format!("{guid}-rbxPkgManifest.txt"), manifest(packages).into_bytes())]);
            if serve {
                files.extend(packages.iter().map(|(n, b)| (format!("{guid}-{n}"), b.to_vec())));
            }
            Server { files, ..Default::default() }
        }

        fn open(&self, url: &str) -> Result<Box<dyn Read + Send>> {
            self.asked.lock().unwrap().push(url.to_string());
            let name = url.rsplit('/').next().unwrap();
            let bytes = self.files.get(name).ok_or("not found")?.clone();
            Ok(Box::new(Cursor::new(bytes)))
        }

        fn install(&self, paths: &Paths, guid: &str) -> Result<Installed> {
            let latest = Latest { version: "1.0".into(), guid: guid.into() };
            install_with(paths, &latest, &AtomicBool::new(false), &|_, _| {}, &|url| self.open(url))
        }
    }

    /// A server that accepts and then says nothing.
    struct Silent;

    impl Read for Silent {
        fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_secs(60));
            Ok(0)
        }
    }

    fn silent(_: &str) -> Result<Box<dyn Read + Send>> {
        Ok(Box::new(Arriving::new(|| Ok(Box::new(Silent)))))
    }

    #[test]
    fn a_silent_server_holds_up_neither_the_installed_version_nor_cancel() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let server = Server::new("version-01", &[("RobloxApp.zip", &app())], true);
        server.install(&paths, "version-01").unwrap();
        let next = Latest { version: "2".into(), guid: "version-02".into() };
        let cancel = AtomicBool::new(false);
        let start = Instant::now();
        assert!(install_with(&paths, &next, &cancel, &|_, _| {}, &silent).is_err());
        assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());

        let fresh = tempfile::tempdir().unwrap();
        let paths = Paths::at(fresh.path());
        std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                cancel.store(true, Relaxed);
            });
            let start = Instant::now();
            assert!(install_with(&paths, &next, &cancel, &|_, _| {}, &silent).is_err());
            assert!(start.elapsed() < Duration::from_secs(5), "{:?}", start.elapsed());
        });
    }

    #[test]
    fn a_download_arrives_whole_from_its_thread() {
        let bytes: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
        let sent = bytes.clone();
        let mut reader = Arriving::new(move || Ok(Box::new(Cursor::new(sent))));
        let mut got = Vec::new();
        let mut piece = [0; 1000];
        loop {
            match reader.read(&mut piece) {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&piece[..n]),
                Err(e) => assert_eq!(e.kind(), io::ErrorKind::WouldBlock),
            }
        }
        assert_eq!(got, bytes);
        assert_eq!(reader.read(&mut piece).unwrap(), 0);
    }

    fn app() -> Vec<u8> {
        zipped(&[(PLAYER, "program"), ("content\\", ""), ("\\ui\\VR\\", ""), ("..\\..\\escape.txt", "no")])
    }

    fn sounds() -> Vec<u8> {
        zipped(&[("ouch.ogg", "ouch"), ("sub\\deep.ogg", "deep")])
    }

    fn staging_left(paths: &Paths) -> bool {
        folders(&paths.versions()).any(|(name, _)| name.starts_with(".new-"))
    }

    #[test]
    fn manifest_parses() {
        let text = "v0\r\na.zip\r\n0123456789ABCDEF0123456789abcdef\r\n10\r\n20\r\nb.zip\r\n0123456789abcdef0123456789abcdef\r\n1\r\n2\r\n";
        let items = parse_manifest(text).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0], Item { name: "a.zip".into(), md5: "0123456789abcdef0123456789abcdef".into(), packed: 10, unpacked: 20 });
        for bad in ["", "v1\r\n", "v0\r\n", "v0\r\na.zip\r\nzz\r\n1\r\n2", "v0\r\na.zip\r\n0123456789abcdef0123456789abcdef\r\n1\r\n", "<html>"] {
            assert!(parse_manifest(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn installs_from_a_downloads_folder_without_downloading() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let (app, sounds) = (app(), sounds());
        let server = Server::new(
            "version-a1",
            &[("RobloxApp.zip", &app), ("content-sounds.zip", &sounds), ("RobloxPlayerInstaller.exe", b"x"), ("brand-new.zip", b"y")],
            false,
        );
        let downloads = paths.local.join("Fishstrap/Downloads");
        fs::create_dir_all(&downloads).unwrap();
        for bytes in [&app, &sounds] {
            fs::write(downloads.join(hex(&Md5::digest(bytes))), bytes).unwrap();
        }
        let installed_now = server.install(&paths, "version-a1").unwrap();
        let version = version_dir(&paths, "version-a1");
        assert_eq!(fs::read(version.join(PLAYER)).unwrap(), b"program");
        assert!(version.join("ui/VR").is_dir());
        assert_eq!(fs::read(version.join("content/sounds/sub/deep.ogg")).unwrap(), b"deep");
        assert_eq!(fs::read_to_string(version.join("AppSettings.xml")).unwrap(), APP_SETTINGS);
        assert!(!paths.versions().join("escape.txt").exists() && !paths.root.join("escape.txt").exists());
        assert_eq!(installed_now.packages.len(), 2);
        assert_eq!(installed(&paths), Some(installed_now.clone()));
        assert_eq!(server.asked.lock().unwrap().len(), 1, "only the list of files");
        assert_eq!(fs::read_dir(&downloads).unwrap().count(), 2);
        assert!(!staging_left(&paths));

        // A finished folder is reused as it is, even when the state file was lost.
        fs::remove_file(paths.state()).unwrap();
        assert_eq!(Server::default().install(&paths, "version-a1").unwrap(), installed_now);
        assert_eq!(installed(&paths), Some(installed_now));
    }

    #[test]
    fn downloads_retry_damaged_files_and_handle_unstreamable_zips() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let app = app();
        let sounds = zipped_backwards(&[("ouch.ogg", "ouch")]);
        let server = Server::new("version-b2", &[("RobloxApp.zip", &app), ("content-sounds.zip", &sounds)], true);
        let tried = AtomicUsize::new(0);
        let last = Mutex::new((0, 0));
        let latest = Latest { version: "1".into(), guid: "version-b2".into() };
        install_with(&paths, &latest, &AtomicBool::new(false), &|done, total| *last.lock().unwrap() = (done, total), &|url| {
            if url.ends_with("RobloxApp.zip") && tried.fetch_add(1, Relaxed) == 0 {
                return Ok(Box::new(Cursor::new(vec![7u8; 100])));
            }
            server.open(url)
        })
        .unwrap();
        let version = version_dir(&paths, "version-b2");
        assert_eq!(fs::read(version.join("content/sounds/ouch.ogg")).unwrap(), b"ouch");
        assert!(server.asked.lock().unwrap().iter().any(|u| u.starts_with(MIRRORS[1]) && u.ends_with("RobloxApp.zip")));
        let total = (app.len() + sounds.len()) as u64;
        assert_eq!(*last.lock().unwrap(), (total, total));
        assert!(!fs::read_dir(version).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".download")));
    }

    #[test]
    fn a_wrong_checksum_fails_after_four_tries_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let app = app();
        let mut server = Server::new("version-c3", &[("RobloxApp.zip", &app)], true);
        server.files.insert("version-c3-RobloxApp.zip".into(), zipped(&[(PLAYER, "tampered")]));
        let error = server.install(&paths, "version-c3").unwrap_err();
        assert!(error.0.contains("damaged"), "{error}");
        assert_eq!(server.asked.lock().unwrap().len(), 5);

        // The same for a package that has to go through a file, where progress is counted twice over.
        let broken = zipped_backwards(&[("a", "b")]);
        let mut server = Server::new("version-c4", &[("RobloxApp.zip", &broken)], true);
        let opened = AtomicUsize::new(0);
        server.files.insert("version-c4-other".into(), b"junk".to_vec());
        let latest = Latest { version: "1".into(), guid: "version-c4".into() };
        let high = AtomicU64::new(0);
        let error = install_with(&paths, &latest, &AtomicBool::new(false), &|done, _| { high.fetch_max(done, Relaxed); }, &|url| {
            // Every second request, which is the one for the temporary file, gets junk.
            if url.ends_with(".zip") && opened.fetch_add(1, Relaxed) % 2 == 1 {
                return server.open("version-c4-other");
            }
            server.open(url)
        });
        assert!(error.is_err());
        assert!(high.load(Relaxed) <= broken.len() as u64);
        assert!(installed(&paths).is_none() && !version_dir(&paths, "version-c3").exists() && !staging_left(&paths));
    }

    #[test]
    fn unchanged_packages_are_hard_linked_from_the_installed_version() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let (app, sounds) = (app(), sounds());
        let old = [("RobloxApp.zip", app.as_slice()), ("content-sounds.zip", sounds.as_slice())];
        Server::new("version-d4", &old, true).install(&paths, "version-d4").unwrap();
        let old_dir = version_dir(&paths, "version-d4");
        let mine = overlay::Files::from([("content/sounds/Ouch.ogg".to_string(), overlay::Source::Bytes(b"mine".to_vec()))]);
        overlay::apply(&old_dir, &paths.originals().join("version-d4"), &mine).unwrap();

        let server = Server::new("version-e5", &old, false);
        server.install(&paths, "version-e5").unwrap();
        assert_eq!(server.asked.lock().unwrap().len(), 1);
        let new_dir = version_dir(&paths, "version-e5");
        assert_eq!(fs::read(new_dir.join("content/sounds/ouch.ogg")).unwrap(), b"ouch", "the original, not our change");
        assert_eq!(fs::read(old_dir.join("content/sounds/ouch.ogg")).unwrap(), b"mine");
        OpenOptions::new().append(true).open(new_dir.join(PLAYER)).unwrap().write_all(b"!").unwrap();
        assert_eq!(fs::read(old_dir.join(PLAYER)).unwrap(), b"program!", "one file, two names");
    }

    #[test]
    fn a_cancelled_install_leaves_the_installed_version_alone() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let app = app();
        let first = Server::new("version-f6", &[("RobloxApp.zip", &app)], true).install(&paths, "version-f6").unwrap();
        let next = zipped(&[(PLAYER, "newer program")]);
        let server = Server::new("version-f7", &[("RobloxApp.zip", &next)], true);
        let cancel = AtomicBool::new(false);
        let latest = Latest { version: "2".into(), guid: "version-f7".into() };
        let error = install_with(&paths, &latest, &cancel, &|_, _| cancel.store(true, Relaxed), &|url| server.open(url)).unwrap_err();
        assert!(error.0.contains("cancelled"), "{error}");
        assert_eq!(installed(&paths), Some(first));
        assert!(!version_dir(&paths, "version-f7").exists() && !staging_left(&paths));
        assert!(Server::default().install(&paths, "version-../..").is_err());
    }

    #[test]
    fn a_new_version_is_fetched_before_it_is_needed() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let answer = |guid: &'static str| {
            move |_: &str, _: Duration| Ok(format!(r#"{{"version":"9","clientVersionUpload":"{guid}"}}"#).into_bytes())
        };
        let new = Server::new("version-02", &[("RobloxApp.zip", &app())], true);
        let half = Mutex::new(None);
        let open = |url: &str| {
            half.lock().unwrap().get_or_insert_with(|| ahead_done(&paths));
            new.open(url)
        };
        assert!(ahead_with(&paths, "production", &AtomicBool::new(false), &answer("version-02"), &open).unwrap().is_none(), "the first install is not ours");
        let first = Server::new("version-01", &[("RobloxApp.zip", &app())], true).install(&paths, "version-01").unwrap();
        assert!(ahead_with(&paths, "production", &AtomicBool::new(true), &answer("version-02"), &open).is_err(), "a game started");
        assert_eq!((installed(&paths), staging_left(&paths), ahead_done(&paths)), (Some(first), false, None));
        fs::write(ahead_file(&paths), "40").unwrap();
        drop(try_turn(&paths).unwrap());
        assert_eq!(ahead_done(&paths), None, "left behind by a Fastrap that was closed");
        let done = ahead_with(&paths, "production", &AtomicBool::new(false), &answer("version-02"), &open).unwrap().unwrap();
        assert_eq!((done.guid.as_str(), installed(&paths).unwrap().guid.as_str()), ("version-02", "version-02"));
        assert_eq!(*half.lock().unwrap(), Some(Some(0.0)), "a launch can see that it is under way");
        assert_eq!(ahead_done(&paths), None);
        assert!(!version_dir(&paths, "version-01").exists());
        assert!(ahead_with(&paths, "production", &AtomicBool::new(false), &answer("version-02"), &open).unwrap().is_none(), "nothing newer");
    }

    #[test]
    fn a_damaged_folder_of_the_same_version_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let (app, sounds) = (app(), sounds());
        let server = Server::new("version-a9", &[("RobloxApp.zip", &app), ("content-sounds.zip", &sounds)], true);
        server.install(&paths, "version-a9").unwrap();
        let version = version_dir(&paths, "version-a9");
        fs::remove_file(version.join("content/sounds/ouch.ogg")).unwrap();
        server.install(&paths, "version-a9").unwrap();
        assert_eq!(fs::read(version.join("content/sounds/ouch.ogg")).unwrap(), b"ouch");
    }

    #[test]
    fn a_fresh_copy_replaces_the_version_only_once_it_is_complete() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let (app, sounds) = (app(), sounds());
        let packages = [("RobloxApp.zip", app.as_slice()), ("content-sounds.zip", sounds.as_slice())];
        let server = Server::new("version-a7", &packages, true);
        server.install(&paths, "version-a7").unwrap();
        let version = version_dir(&paths, "version-a7");
        let file = version.join("content/sounds/ouch.ogg");
        fs::write(&file, "ruined").unwrap();
        fs::create_dir_all(paths.originals().join("version-a7")).unwrap();
        let latest = Latest { version: "1.0".into(), guid: "version-a7".into() };
        let fresh = |server: &Server| build_version(&paths, &latest, &AtomicBool::new(false), &|_, _| {}, &|url| server.open(url), true);

        // Half way: the list arrives and a package does not.
        let broken = Server::new("version-a7", &packages, false);
        assert!(fresh(&broken).is_err());
        assert_eq!(fs::read(&file).unwrap(), b"ruined", "the old folder is as it was");
        assert!(installed(&paths).is_some() && !staging_left(&paths));

        fresh(&server).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"ouch");
        assert!(!paths.originals().join("version-a7").exists() && !paths.versions().join(".old-version-a7").exists());

        let pretend = paths.root.join("pretend.exe");
        fs::copy(r"C:\Windows\System32\PING.EXE", &pretend).unwrap();
        let player = version.join(PLAYER);
        fs::remove_file(&player).unwrap();
        fs::hard_link(&pretend, &player).unwrap();
        let mut running = std::process::Command::new(&player).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let refused = fresh(&server);
        running.kill().unwrap();
        running.wait().unwrap();
        assert!(refused.unwrap_err().0.contains("Close Roblox"));
        assert!(player.is_file());
    }

    #[test]
    fn a_file_of_the_wrong_size_counts_as_damage_unless_we_put_it_there() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let (app, sounds) = (app(), sounds());
        let server = Server::new("version-b8", &[("RobloxApp.zip", &app), ("content-sounds.zip", &sounds)], true);
        server.install(&paths, "version-b8").unwrap();
        let version = version_dir(&paths, "version-b8");
        assert!(complete(&version, "version-b8", &BTreeSet::new()).is_some());
        fs::write(version.join("content/sounds/ouch.ogg"), "cut").unwrap();
        fs::write(version.join("content/sounds/sub/deep.ogg"), "").unwrap();
        assert!(complete(&version, "version-b8", &BTreeSet::new()).is_none());
        let ours = BTreeSet::from(["content/sounds/ouch.ogg".to_string(), "content/sounds/sub/deep.ogg".to_string()]);
        assert!(complete(&version, "version-b8", &ours).is_some());
        server.install(&paths, "version-b8").unwrap();
        assert_eq!(fs::read(version.join("content/sounds/ouch.ogg")).unwrap(), b"ouch");
    }

    #[test]
    fn only_one_at_a_time_changes_roblox() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let turn = try_turn(&paths).unwrap();
        assert!(try_turn(&paths).is_some(), "asking again on the same thread is free");
        let cancel = AtomicBool::new(false);
        let waited = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let other = scope.spawn(|| {
                assert!(try_turn(&paths).is_none());
                wait_turn(&paths, &cancel, &mut || waited.store(true, Relaxed)).map(drop)
            });
            while !waited.load(Relaxed) {
                std::thread::sleep(Duration::from_millis(10));
            }
            drop(turn);
            other.join().unwrap().unwrap();
        });
        let turn = try_turn(&paths).unwrap();
        cancel.store(true, Relaxed);
        std::thread::scope(|scope| {
            assert!(scope.spawn(|| wait_turn(&paths, &cancel, &mut || {}).is_err()).join().unwrap());
        });
        drop(turn);
    }

    #[test]
    fn clean_up_keeps_the_installed_version_and_anything_running() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let put = |rel: &str| {
            let path = paths.root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"x").unwrap();
        };
        for guid in ["version-11", "version-22", "version-33"] {
            put(&format!("versions/{guid}/{PLAYER}"));
            put(&format!("originals/{guid}/manifest.json"));
        }
        put("versions/.new-version-44/a");
        put("versions/notes/a");
        put("originals/version-55/manifest.json");

        clean_up(&paths);
        assert!(version_dir(&paths, "version-11").exists(), "nothing is known to be in use");
        assert!(!paths.versions().join(".new-version-44").exists());

        // A harmless program standing in for Roblox, running under another link to the same file.
        let pretend = paths.root.join("pretend.exe");
        fs::copy(r"C:\Windows\System32\PING.EXE", &pretend).unwrap();
        let player = version_dir(&paths, "version-33").join(PLAYER);
        fs::remove_file(&player).unwrap();
        fs::hard_link(&pretend, &player).unwrap();
        let mut running = std::process::Command::new(&pretend).args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        update_state(&paths, |s| s.installed = Some(Installed { guid: "version-11".into(), ..Default::default() })).unwrap();
        clean_up(&paths);
        running.kill().unwrap();
        running.wait().unwrap();

        let left: Vec<String> = ["version-11", "version-22", "version-33", "version-55"]
            .into_iter()
            .filter(|g| paths.originals().join(g).exists())
            .map(String::from)
            .collect();
        assert_eq!(left, ["version-11", "version-33"]);
        assert!(!version_dir(&paths, "version-22").exists());
        assert!(player.exists(), "a running version is left alone");
        assert!(paths.versions().join("notes/a").exists());
    }

    #[test]
    fn the_version_answer_is_checked_cached_and_has_a_fallback() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let asked = Mutex::new(Vec::new());
        let fetch = |url: &str, _: Duration| -> Result<Vec<u8>> {
            asked.lock().unwrap().push(url.to_string());
            if url.contains("cdn") {
                return Err("down".into());
            }
            Ok(br#"{"version":"0.1","clientVersionUpload":"version-52ce6b53b208434f"}"#.to_vec())
        };
        let limit = Duration::from_secs(1);
        let found = latest_with(&paths, "LIVE", limit, false, &fetch).unwrap();
        assert_eq!(found.guid, "version-52ce6b53b208434f");
        assert_eq!(latest_with(&paths, "production", limit, false, &fetch).unwrap(), found);
        assert_eq!(asked.lock().unwrap().len(), 2);
        latest_with(&paths, "zbeta", limit, false, &fetch).unwrap();
        assert!(asked.lock().unwrap()[3].ends_with("/v2/client-version/WindowsPlayer/channel/zbeta"));
        assert!(latest_with(&paths, "../x", limit, false, &fetch).is_err());
        let evil = |_: &str, _: Duration| Ok(br#"{"version":"1","clientVersionUpload":"version-..\\.."}"#.to_vec());
        assert!(latest_with(&paths, "other", limit, false, &evil).is_err());
    }

    /// Downloads about 230 MB. `FASTRAP_LIVE_REUSE=1` lets it read the real download folders.
    #[test]
    #[ignore]
    fn live_install() {
        let dir = tempfile::tempdir().unwrap();
        let mut paths = Paths::at(dir.path());
        if std::env::var_os("FASTRAP_LIVE_REUSE").is_some() {
            let real = Paths::system();
            paths.local = real.local;
            paths.roblox = real.roblox;
        }
        log::init(dir.path().join("live.log"));
        struct Counted<'a>(Box<dyn Read + Send>, &'a AtomicU64);
        impl Read for Counted<'_> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let n = self.0.read(buf)?;
                self.1.fetch_add(n as u64, Relaxed);
                Ok(n)
            }
        }
        // The counter has to outlive every boxed reader.
        let counter: &'static AtomicU64 = Box::leak(Box::default());
        let start = Instant::now();
        let found = latest(&paths, "production", Duration::from_secs(10)).unwrap();
        let total = AtomicU64::new(0);
        let installed_now = install_with(&paths, &found, &AtomicBool::new(false), &|_, t| total.store(t, Relaxed), &|url| {
            Ok(Box::new(Counted(net::stream(url)?, counter)))
        })
        .unwrap();
        let seconds = start.elapsed().as_secs_f64();
        let version = version_dir(&paths, &found.guid);
        assert!(version.join(PLAYER).is_file());
        let files = crate::paths::walk(&version);
        let on_disk: u64 = files.iter().filter_map(|f| fs::metadata(version.join(f)).ok()).map(|m| m.len()).sum();
        println!(
            "{} {}: {seconds:.1} s, {:.1} MB downloaded of {:.1} MB packed, {:.1} MB on disk in {} files, {} packages",
            found.version,
            found.guid,
            counter.load(Relaxed) as f64 / 1e6,
            total.load(Relaxed) as f64 / 1e6,
            on_disk as f64 / 1e6,
            files.len(),
            installed_now.packages.len(),
        );
        print!("{}", fs::read_to_string(dir.path().join("live.log")).unwrap_or_default());
        let other = Paths::system().local.join("Fishstrap/Versions").join(&found.guid);
        if other.is_dir() {
            let ours: BTreeSet<String> = files.iter().map(|f| overlay::slashed(f).to_lowercase()).collect();
            let theirs: BTreeSet<String> = crate::paths::walk(&other).iter().map(|f| overlay::slashed(f).to_lowercase()).collect();
            let show = |list: Vec<&String>| format!("{} {:?}", list.len(), list.iter().take(12).collect::<Vec<_>>());
            println!("missing compared with Fishstrap: {}", show(theirs.difference(&ours).collect()));
            println!("extra compared with Fishstrap: {}", show(ours.difference(&theirs).collect()));
        }
        dir.close().unwrap();
    }
}
