//! Windows: links, processes, windows, shortcuts.

use crate::config::{Config, HelperApp, load_json};
use crate::{Context, Error, Result, deploy, link::Link, paths::Paths};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString, c_void};
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_registry::CURRENT_USER;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Globalization::GetDateFormatEx;
use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows_sys::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize};
use windows_sys::Win32::System::Diagnostics::ToolHelp::*;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::{BOOL, GUID, HRESULT, PCWSTR};

pub const PROTOCOLS: [&str; 2] = ["roblox", "roblox-player"];

const CLASSES: &str = "Software\\Classes";
const UNINSTALL: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Fastrap";
const CREATE_NO_WINDOW_FLAG: u32 = 0x0800_0000;

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}

/// A kernel handle that is always closed.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle came from a successful Win32 call and is owned here.
        unsafe { CloseHandle(self.0) };
    }
}

fn own_command(exe: &Path) -> String {
    format!("\"{}\" \"%1\"", exe.display())
}

fn command_at(base: &str, protocol: &str) -> Option<String> {
    let key = CURRENT_USER.open(format!("{base}\\{protocol}\\shell\\open\\command")).ok()?;
    key.get_string("").ok().filter(|c| !c.is_empty())
}

fn owns_at(base: &str, exe: &Path) -> bool {
    let ours = own_command(exe);
    PROTOCOLS.iter().all(|p| command_at(base, p).is_some_and(|c| c.eq_ignore_ascii_case(&ours)))
}

fn write_protocol(base: &str, protocol: &str, command: &str, icon: &str) -> windows_registry::Result<()> {
    let key = CURRENT_USER.create(format!("{base}\\{protocol}"))?;
    key.set_string("", "URL: Roblox Protocol")?;
    key.set_string("URL Protocol", "")?;
    key.create("DefaultIcon")?.set_string("", icon)?;
    key.create("shell\\open\\command")?.set_string("", command)
}

/// Writes down what had the links before touching them, so that a window that closes, or a
/// second protocol that fails, cannot lose it. Returns everything on record.
fn take_at(base: &str, paths: &Paths) -> Result<BTreeMap<String, String>> {
    let exe = paths.exe();
    let mut record = BTreeMap::new();
    deploy::update_state(paths, |state| {
        for protocol in PROTOCOLS {
            match command_at(base, protocol) {
                // Ours already, so what was there before still stands.
                Some(old) if is_fastrap(&old, &exe) => {}
                Some(old) => drop(state.handlers.insert(protocol.into(), old)),
                None => drop(state.handlers.remove(protocol)),
            }
        }
        record.clone_from(&state.handlers);
    })
    .context("Could not remember what has the Roblox links now")?;
    for protocol in PROTOCOLS {
        write_protocol(base, protocol, &own_command(&exe), &exe.display().to_string())
            .context("Could not point Roblox links at Fastrap")?;
    }
    Ok(record)
}

/// The program at the start of a registered command. An unquoted path may hold spaces.
fn program(command: &str) -> &str {
    if let Some(rest) = command.strip_prefix('"') {
        return rest.split('"').next().unwrap_or(rest);
    }
    command
        .to_ascii_lowercase()
        .match_indices(".exe")
        .map(|(at, found)| at + found.len())
        .find(|end| command[*end..].chars().next().is_none_or(|c| c == ' '))
        .map_or_else(|| command.split(' ').next().unwrap_or(command), |end| &command[..end])
}

/// Whether the program of a command is certainly no longer there.
fn program_gone(command: &str) -> bool {
    let path = program(command);
    // A bare name or a variable is Windows' to look up, not ours to judge.
    if path.contains('%') || !Path::new(path).is_absolute() || Path::new(path).is_file() {
        return false;
    }
    command.starts_with('"')
        || !command.match_indices(' ').map(|(at, _)| at).chain([command.len()]).any(|end| {
            let start = &command[..end];
            Path::new(start).is_file() || Path::new(&format!("{start}.exe")).is_file()
        })
}

fn is_fastrap(command: &str, exe: &Path) -> bool {
    let name = Path::new(program(command)).file_name();
    name.zip(exe.file_name()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
}

/// Where Roblox's own installer puts its versions.
fn official_folders(paths: &Paths) -> Vec<PathBuf> {
    let shared = std::env::var_os("ProgramFiles(x86)").map(|dir| PathBuf::from(dir).join("Roblox\\Versions"));
    [Some(paths.roblox.join("Versions")), shared].into_iter().flatten().collect()
}

/// The newest player Roblox installed itself.
fn official_player(folders: &[PathBuf]) -> Option<PathBuf> {
    folders
        .iter()
        .flat_map(|folder| fs::read_dir(folder).into_iter().flatten().flatten())
        .map(|version| version.path().join(deploy::PLAYER))
        .filter_map(|player| Some((fs::metadata(&player).ok()?.modified().ok()?, player)))
        .max()
        .map(|(_, player)| player)
}

fn give_back_at(base: &str, previous: &BTreeMap<String, String>, paths: &Paths, official: &[PathBuf]) -> Result<()> {
    let exe = paths.exe();
    let ours = own_command(&exe);
    let mut record = previous.clone();
    // What was written down when the links were taken is the newest word on it.
    record.extend(load_json::<deploy::State>(&paths.state())?.handlers);
    for protocol in PROTOCOLS {
        let current = command_at(base, protocol);
        // Another launcher took the links since; its registration is not ours to replace.
        if current.as_ref().is_some_and(|c| !c.eq_ignore_ascii_case(&ours)) {
            continue;
        }
        let old = record.get(protocol).filter(|old| !is_fastrap(old, &exe)).and_then(|old| {
            if program_gone(old) {
                official_player(official).map(|player| format!("\"{}\" %1", player.display()))
            } else {
                Some(old.clone())
            }
        });
        let done = match old {
            Some(old) => write_protocol(base, protocol, &old, program(&old)),
            None if current.is_some() => CURRENT_USER
                .options()
                .read()
                .write()
                .open(base)
                .and_then(|k| k.remove_tree(protocol)),
            None => Ok(()),
        };
        done.context("Could not give the Roblox links back")?;
    }
    Ok(())
}

/// Whether website Play buttons currently open this program.
pub fn owns_links(paths: &Paths) -> bool {
    owns_at(CLASSES, &paths.exe())
}

/// Points Roblox links at Fastrap and returns what had them before, as far as is known.
pub fn take_links(paths: &Paths) -> Result<BTreeMap<String, String>> {
    take_at(CLASSES, paths)
}

pub fn give_back_links(previous: &BTreeMap<String, String>) -> Result<()> {
    let paths = Paths::system();
    give_back_at(CLASSES, previous, &paths, &official_folders(&paths))
}

/// Where Windows really keeps the folder; the desktop may be inside OneDrive.
fn known_folder(folder: Folder) -> Result<PathBuf> {
    let id = match folder {
        Folder::Desktop => &FOLDERID_Desktop,
        Folder::StartMenu => &FOLDERID_Programs,
        Folder::Pictures => &FOLDERID_Pictures,
    };
    let mut text = null_mut();
    // SAFETY: `text` receives a NUL terminated string that is freed below, also after a failure.
    unsafe {
        let result = SHGetKnownFolderPath(id, 0, null_mut(), &mut text);
        let mut length = 0;
        while !text.is_null() && *text.add(length) != 0 {
            length += 1;
        }
        let path = (result >= 0 && length > 0).then(|| PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(text, length))));
        CoTaskMemFree(text.cast());
        path.ok_or_else(|| "Windows did not say where that folder is".into())
    }
}

/// Where Roblox saves the pictures taken in games.
pub fn screenshots() -> Result<PathBuf> {
    let folder = known_folder(Folder::Pictures)?.join("Roblox");
    if folder.is_dir() { Ok(folder) } else { Err("Roblox has not saved any screenshots yet".into()) }
}

fn start_menu_shortcut() -> Result<PathBuf> {
    Ok(known_folder(Folder::StartMenu)?.join("Fastrap.lnk"))
}

/// Copies this program to its home, adds a Start menu shortcut and an entry in Windows' app list.
pub fn install_self(paths: &Paths) -> Result<()> {
    let source = std::env::current_exe().context("Could not find Fastrap's own program file")?;
    install_at(paths, &source, &start_menu_shortcut()?, UNINSTALL)
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((fs::canonicalize(a), fs::canonicalize(b)), (Ok(a), Ok(b)) if a == b)
}

/// Copies beside the program first, so a copy that fails leaves the installed one alone.
fn put_program(source: &Path, exe: &Path) -> std::io::Result<()> {
    let new = exe.with_extension("exe.new");
    fs::copy(source, &new).inspect_err(|_| {
        let _ = fs::remove_file(&new);
    })?;
    swap_program(&new, exe)
}

fn swap_program(new: &Path, exe: &Path) -> std::io::Result<()> {
    if fs::rename(new, exe).is_ok() {
        return Ok(());
    }
    // A running program cannot be overwritten, but it can be moved out of the way.
    let old = exe.with_extension("exe.old");
    let _ = fs::remove_file(&old);
    fs::rename(exe, &old)?;
    fs::rename(new, exe).inspect_err(|_| {
        let _ = fs::rename(&old, exe);
    })
}

/// Puts another version of Fastrap in place of `exe`, which may be running.
pub fn replace_program(paths: &Paths, exe: &Path, bytes: &[u8], version: &str) -> Result<()> {
    replace_at(paths, exe, bytes, version, UNINSTALL)
}

fn replace_at(paths: &Paths, exe: &Path, bytes: &[u8], version: &str, entry: &str) -> Result<()> {
    // Uninstalling may have been quicker.
    if !exe.is_file() {
        return Err("Fastrap's program file is gone, so it was not updated".into());
    }
    let new = exe.with_extension("exe.new");
    let write = || {
        let mut file = fs::File::create(&new)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        swap_program(&new, exe)
    };
    write().inspect_err(|_| drop(fs::remove_file(&new))).context("The new Fastrap could not be put in place")?;
    if same_file(exe, &paths.exe())
        && let Ok(key) = CURRENT_USER.options().read().write().open(entry)
    {
        // Only what Windows' list of apps says, so not worth failing for.
        let _ = key.set_string("DisplayVersion", version);
    }
    Ok(())
}

fn install_at(paths: &Paths, source: &Path, shortcut: &Path, entry: &str) -> Result<()> {
    let exe = paths.exe();
    fs::create_dir_all(&paths.root).context("Could not create Fastrap's folder")?;
    if !same_file(source, &exe) {
        put_program(source, &exe).context("Could not install Fastrap. Close it everywhere and try again")?;
    }
    // Uninstall only clears out a folder that has this file.
    if !paths.config().exists() {
        Config::default().save(&paths.config())?;
    }
    create_shortcut(shortcut, &exe, "", None).context("Could not add Fastrap to the Start menu")?;

    let size = fs::metadata(&exe).map_or(0, |m| m.len() / 1024);
    let text = exe.display().to_string();
    let write = || -> windows_registry::Result<()> {
        let key = CURRENT_USER.create(entry)?;
        key.set_string("DisplayName", "Fastrap")?;
        key.set_string("DisplayIcon", &text)?;
        key.set_string("DisplayVersion", env!("CARGO_PKG_VERSION"))?;
        key.set_string("Publisher", "Fastrap")?;
        key.set_string("UninstallString", format!("\"{text}\" --uninstall"))?;
        key.set_u32("NoModify", 1)?;
        key.set_u32("NoRepair", 1)?;
        key.set_u32("EstimatedSize", u32::try_from(size).unwrap_or(u32::MAX))
    };
    write().context("Could not add Fastrap to the list of installed apps")
}

pub fn uninstall_self(paths: &Paths, previous: &BTreeMap<String, String>) -> Result<()> {
    let folders: Vec<PathBuf> = [Folder::Desktop, Folder::StartMenu].into_iter().filter_map(|f| known_folder(f).ok()).collect();
    let (shortcut, official) = (start_menu_shortcut()?, official_folders(paths));
    let places = Places {
        registry: crate::storage::REGISTRY,
        classes: CLASSES,
        entry: UNINSTALL,
        folders: &folders,
        shortcut: &shortcut,
        official: &official,
    };
    uninstall_with(paths, previous, &places, || roblox_open() || !close_players())
}

/// Where uninstalling looks outside Fastrap's folder. Tests point it somewhere temporary.
struct Places<'a> {
    registry: &'a str,
    classes: &'a str,
    entry: &'a str,
    folders: &'a [PathBuf],
    shortcut: &'a Path,
    official: &'a [PathBuf],
}

fn uninstall_with(paths: &Paths, previous: &BTreeMap<String, String>, places: &Places, roblox_runs: impl Fn() -> bool) -> Result<()> {
    // Held to the end, so no launch starts while its files are going away.
    let _turn = deploy::try_turn(paths).ok_or("Fastrap is starting or updating Roblox. Wait until it has finished, then uninstall again")?;
    if roblox_runs() {
        return Err("Roblox is running. Close it, then uninstall Fastrap".into());
    }
    if paths.config().is_file() {
        // Roblox's own values go back before the state that remembers them is deleted.
        crate::prepare::undo(paths).context("Could not give Roblox its settings back, so nothing was removed")?;
        crate::storage::apply(paths, places.registry, &Default::default())
            .context("Could not give Roblox its app settings back, so nothing was removed")?;
        crate::exe_options::forget_all(paths);
    }
    uninstall_at(paths, previous, places)
}

fn gone(result: std::io::Result<()>) -> std::io::Result<()> {
    match result {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Removes the shortcuts in these folders that open this program.
fn remove_shortcuts(folders: &[PathBuf], exe: &Path) {
    let ours = exe.as_os_str().to_string_lossy().to_lowercase();
    for entry in folders.iter().flat_map(|f| fs::read_dir(f).into_iter().flatten().flatten()) {
        let path = entry.path();
        let link = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk"));
        if link && read_shortcut(&path).is_some_and(|(target, _)| target.to_lowercase() == ours) {
            let _ = fs::remove_file(path);
        }
    }
}

/// Removes a file of ours together with the copies kept beside it.
fn remove_kept(file: &Path) -> std::io::Result<()> {
    for extra in ["bak", "damaged"] {
        let _ = fs::remove_file(file.with_extension(extra));
    }
    let mut temp = file.as_os_str().to_os_string();
    temp.push(".tmp");
    let _ = fs::remove_file(temp);
    gone(fs::remove_file(file))
}

const IN_USE: &str = "Some files are still in use. Close Roblox and Fastrap, then uninstall again";

fn uninstall_at(paths: &Paths, previous: &BTreeMap<String, String>, places: &Places) -> Result<()> {
    // Without the config file this may not be Fastrap's folder, so nothing in it is touched.
    let ours = paths.config().is_file();
    if ours {
        for dir in [paths.versions(), paths.originals()] {
            gone(fs::remove_dir_all(dir)).context(IN_USE)?;
        }
    }
    give_back_at(places.classes, previous, paths, places.official)?;
    if ours {
        crate::storage::forget_startup(paths, places.registry);
    }
    remove_shortcuts(places.folders, &paths.exe());
    if ours {
        let mut stuck = false;
        for dir in [paths.mods(), paths.files(), paths.cache()] {
            stuck |= gone(fs::remove_dir_all(dir)).is_err();
        }
        // The settings window's place and errand, and what one companion leaves for the next.
        let extras = ["window.json", "window.goto", "handover.json"].map(|name| paths.root.join(name));
        let recent = paths.recent();
        for file in [paths.lock(), paths.session(), paths.history(), paths.log(), recent.with_extension("lock"), recent].into_iter().chain(extras) {
            stuck |= remove_kept(&file).is_err();
        }
        let _ = fs::remove_file(paths.root.join("fastrap.old.log"));
        for extra in ["exe.old", "exe.new"] {
            let _ = fs::remove_file(paths.exe().with_extension(extra));
        }
        if stuck {
            return Err(IN_USE.into());
        }
        // What can put things back goes last, and the file that marks the folder as ours
        // after it, so a failed uninstall can be run again.
        remove_kept(&paths.state()).context(IN_USE)?;
        remove_kept(&paths.config()).context("Could not remove Fastrap's settings")?;
    }
    gone(fs::remove_file(places.shortcut)).context("Could not remove the Start menu shortcut")?;
    // A missing entry is what we want anyway.
    let _ = CURRENT_USER.remove_tree(places.entry);
    delete_after_exit(paths, ours)
}

/// A running program cannot delete itself, so a hidden command prompt waits for it to end.
fn delete_after_exit(paths: &Paths, remove_root: bool) -> Result<()> {
    let exe = paths.exe();
    if !exe.is_file() {
        if remove_root {
            let _ = fs::remove_dir(&paths.root);
        }
        return Ok(());
    }
    // The paths travel as variables so that no character in them is read as a command.
    let mut script = String::from(
        "/d /c \"for /l %i in (1,1,60) do @if exist \"%FASTRAP_EXE%\" (ping -n 2 127.0.0.1 >nul & del /f /q \"%FASTRAP_EXE%\" >nul 2>&1)",
    );
    if remove_root {
        script.push_str(" & rmdir \"%FASTRAP_ROOT%\" >nul 2>&1");
    }
    script.push('"');
    Command::new("cmd")
        .raw_arg(script)
        .env("FASTRAP_EXE", &exe)
        .env("FASTRAP_ROOT", &paths.root)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW_FLAG)
        .spawn()
        .context("Could not finish removing Fastrap. Delete its folder by hand")?;
    Ok(())
}

/// Keeps COM set up for as long as it lives.
struct Com(bool);

impl Com {
    fn new() -> Self {
        // SAFETY: plain initialisation; a failure means another mode is already active, which works too.
        Com(unsafe { CoInitializeEx(null(), COINIT_APARTMENTTHREADED as u32) } >= 0)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: matches the successful initialisation above.
            unsafe { CoUninitialize() };
        }
    }
}

// windows-sys has no COM interfaces, so the two needed tables are declared here.
#[repr(C)]
struct UnknownTable {
    query: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
}

type SetText = unsafe extern "system" fn(*mut c_void, PCWSTR) -> HRESULT;

#[repr(C)]
struct ShellLinkTable {
    unknown: UnknownTable,
    get_path: unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> HRESULT,
    /// GetIDList, SetIDList, GetDescription.
    skip_a: [usize; 3],
    set_description: SetText,
    get_working_directory: usize,
    set_working_directory: SetText,
    get_arguments: unsafe extern "system" fn(*mut c_void, *mut u16, i32) -> HRESULT,
    set_arguments: SetText,
    /// Hotkey and show command getters and setters, then GetIconLocation.
    skip_b: [usize; 5],
    set_icon_location: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
    /// SetRelativePath and Resolve.
    skip_c: [usize; 2],
    set_path: SetText,
}

#[repr(C)]
struct PersistFileTable {
    unknown: UnknownTable,
    /// GetClassID, IsDirty.
    skip: [usize; 2],
    load: unsafe extern "system" fn(*mut c_void, PCWSTR, u32) -> HRESULT,
    save: unsafe extern "system" fn(*mut c_void, PCWSTR, BOOL) -> HRESULT,
}

/// An owned COM interface pointer.
struct Interface(*mut c_void);

impl Interface {
    /// # Safety
    /// `T` must be the table of the interface this pointer was obtained as.
    unsafe fn table<T>(&self) -> &T {
        unsafe { &**(self.0 as *const *const T) }
    }
}

impl Drop for Interface {
    fn drop(&mut self) {
        // SAFETY: every interface starts with the IUnknown table, and we own one reference.
        unsafe { (self.table::<UnknownTable>().release)(self.0) };
    }
}

fn checked(result: HRESULT) -> Result<()> {
    if result < 0 { Err(Error(format!("Windows error {result:#010x}"))) } else { Ok(()) }
}

const SHELL_LINK: GUID = GUID::from_u128(0x000214f9_0000_0000_c000_000000000046);
const PERSIST_FILE: GUID = GUID::from_u128(0x0000010b_0000_0000_c000_000000000046);

/// A new shortcut object with its file interface. COM must be set up for as long as they live.
fn shell_link() -> Result<(Interface, Interface)> {
    let mut raw = null_mut();
    // SAFETY: valid out pointers; the first interface is a shell link, asked for its file interface.
    unsafe {
        checked(CoCreateInstance(&ShellLink, null_mut(), CLSCTX_INPROC_SERVER, &SHELL_LINK, &mut raw))?;
        let link = Interface(raw);
        let mut raw = null_mut();
        checked((link.table::<ShellLinkTable>().unknown.query)(link.0, &PERSIST_FILE, &mut raw))?;
        Ok((link, Interface(raw)))
    }
}

fn create_shortcut(shortcut: &Path, target: &Path, args: &str, icon: Option<&Path>) -> Result<()> {
    if let Some(dir) = shortcut.parent() {
        fs::create_dir_all(dir)?;
    }
    let _com = Com::new();
    let (program, file, args) = (wide(target), wide(shortcut), wide(args));
    let folder = wide(target.parent().unwrap_or(target));
    let description = wide("Fastrap");
    let (link, persist) = shell_link()?;
    // SAFETY: each pointer is used with its own table and every string is NUL terminated.
    unsafe {
        let table = link.table::<ShellLinkTable>();
        checked((table.set_path)(link.0, program.as_ptr()))?;
        checked((table.set_working_directory)(link.0, folder.as_ptr()))?;
        checked((table.set_description)(link.0, description.as_ptr()))?;
        checked((table.set_arguments)(link.0, args.as_ptr()))?;
        if let Some(icon) = icon {
            checked((table.set_icon_location)(link.0, wide(icon).as_ptr(), 0))?;
        }
        checked((persist.table::<PersistFileTable>().save)(persist.0, file.as_ptr(), 1))
    }
}

/// The program and arguments a shortcut opens.
fn read_shortcut(shortcut: &Path) -> Option<(String, String)> {
    let _com = Com::new();
    let (link, persist) = shell_link().ok()?;
    let file = wide(shortcut);
    let mut target = vec![0u16; 32 * 1024];
    let mut args = vec![0u16; 32 * 1024];
    // SAFETY: the buffers' lengths are passed along; a null find-data pointer is allowed.
    unsafe {
        checked((persist.table::<PersistFileTable>().load)(persist.0, file.as_ptr(), 0)).ok()?;
        let table = link.table::<ShellLinkTable>();
        checked((table.get_path)(link.0, target.as_mut_ptr(), target.len() as i32, null_mut(), 0)).ok()?;
        checked((table.get_arguments)(link.0, args.as_mut_ptr(), args.len() as i32)).ok()?;
    }
    let text = |buffer: &[u16]| String::from_utf16_lossy(buffer.split(|c| *c == 0).next().unwrap_or_default());
    Some((text(&target), text(&args)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Folder {
    Desktop,
    StartMenu,
    Pictures,
}

/// A file name Windows accepts, made from any text such as a game's name.
fn file_name(name: &str) -> String {
    let clean: String = name.chars().map(|c| if c.is_control() || "<>:\"/\\|?*".contains(c) { ' ' } else { c }).take(80).collect();
    let clean = clean.split_whitespace().collect::<Vec<_>>().join(" ");
    let clean = clean.trim_matches([' ', '.']);
    let stem = clean.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str())
        || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit()));
    match clean {
        "" => "Fastrap".into(),
        _ if device => format!("{clean} shortcut"),
        _ => clean.into(),
    }
}

fn shortcut_in(dir: &Path, target: &Path, name: &str, args: &str, icon: Option<&Path>) -> Result<PathBuf> {
    let name = file_name(name);
    let same = |path: &Path| {
        read_shortcut(path).is_some_and(|(t, a)| t.eq_ignore_ascii_case(&target.to_string_lossy()) && a == args)
    };
    let path = (1..1000)
        .map(|n| dir.join(if n == 1 { format!("{name}.lnk") } else { format!("{name} ({n}).lnk") }))
        .find(|path| !path.exists() || same(path))
        .ok_or("There are too many shortcuts with that name. Delete some and try again")?;
    create_shortcut(&path, target, args, icon).context("Could not make the shortcut")?;
    Ok(path)
}

/// Makes a shortcut to Fastrap with these arguments and returns where it is.
pub fn shortcut(paths: &Paths, folder: Folder, name: &str, args: &str, icon: Option<&Path>) -> Result<PathBuf> {
    shortcut_in(&known_folder(folder)?, &paths.exe(), name, args, icon)
}

/// Opens Windows' properties window for a program.
pub fn show_properties(program: &Path) -> Result<()> {
    if !program.is_file() {
        return Err("Roblox is not installed. Start it from Fastrap to download it again".into());
    }
    let _com = Com::new();
    // Windows names the page in its own language; on a name it does not know it opens the first one.
    let (file, page) = (wide(program), wide("Compatibility"));
    // SAFETY: NUL terminated strings that outlive the call.
    if unsafe { SHObjectProperties(null_mut(), SHOP_FILEPATH as u32, file.as_ptr(), page.as_ptr()) } == 0 {
        return Err("Windows could not open the properties. Right-click the program in its folder instead".into());
    }
    Ok(())
}

/// The brand icon, as built into the program.
const ICON: &[u8] = include_bytes!("../../../assets/brand/fastrap.ico");
const ICON_SIZES: [u32; 7] = [16, 24, 32, 48, 64, 128, 256];

/// An .ico file holding these pictures, each no larger than 256 pixels a side.
fn ico(pictures: &[image::RgbaImage]) -> Result<Vec<u8>> {
    let mut entries = Vec::new();
    let mut data = Vec::new();
    let header = 6 + 16 * pictures.len();
    for picture in pictures {
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png)?;
        let png = png.into_inner();
        // A side of 256 is written as 0.
        entries.extend([(picture.width() % 256) as u8, (picture.height() % 256) as u8, 0, 0, 1, 0, 32, 0]);
        entries.extend((png.len() as u32).to_le_bytes());
        entries.extend(((header + data.len()) as u32).to_le_bytes());
        data.extend(png);
    }
    let mut file = vec![0, 0, 1, 0];
    file.extend((pictures.len() as u16).to_le_bytes());
    file.extend(entries);
    file.extend(data);
    Ok(file)
}

/// The logo's shape in one color: the tile with the letter cut out of it.
fn mono(side: u32, gray: u8) -> Result<image::RgbaImage> {
    use tiny_skia::{BlendMode, FillRule, Paint, PathBuilder, Pixmap, Transform};
    // A quarter circle as a cubic curve.
    const K: f32 = 0.552_284_8;
    let mut tile = PathBuilder::new();
    let (a, b, r) = (24.0, 232.0, 24.0);
    tile.move_to(a + r, a);
    tile.line_to(b - r, a);
    tile.cubic_to(b - r + r * K, a, b, a + r - r * K, b, a + r);
    tile.line_to(b, b - r);
    tile.cubic_to(b, b - r + r * K, b - r + r * K, b, b - r, b);
    tile.line_to(a + r, b);
    tile.cubic_to(a + r - r * K, b, a, b - r + r * K, a, b - r);
    tile.line_to(a, a + r);
    tile.cubic_to(a, a + r - r * K, a + r - r * K, a, a + r, a);
    tile.close();

    let mut letter = PathBuilder::new();
    let bowl = |p: &mut PathBuilder, x: f32, top: f32, r: f32| {
        p.cubic_to(x + r * K, top, x + r, top + r - r * K, x + r, top + r);
        p.cubic_to(x + r, top + r + r * K, x + r * K, top + 2.0 * r, x, top + 2.0 * r);
    };
    letter.move_to(66.0, 55.0);
    letter.line_to(141.0, 55.0);
    bowl(&mut letter, 141.0, 55.0, 48.0);
    for (x, y) in [(106.0, 151.0), (106.0, 201.0), (66.0, 201.0)] {
        letter.line_to(x, y);
    }
    letter.close();
    letter.move_to(106.0, 88.0);
    letter.line_to(139.0, 88.0);
    bowl(&mut letter, 139.0, 88.0, 15.0);
    letter.line_to(106.0, 118.0);
    letter.close();
    letter.move_to(116.0, 166.0);
    for (x, y) in [(147.0, 150.0), (198.0, 201.0), (149.0, 201.0)] {
        letter.line_to(x, y);
    }
    letter.close();

    let (Some(tile), Some(letter), Some(mut pixels)) = (tile.finish(), letter.finish(), Pixmap::new(side, side)) else {
        return Err("Could not draw the icon".into());
    };
    let scale = side as f32 / 256.0;
    let at = Transform::from_rotate_at(15.0, 128.0, 128.0).post_scale(scale, scale);
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color_rgba8(gray, gray, gray, 255);
    pixels.fill_path(&tile, &paint, FillRule::Winding, at, None);
    paint.blend_mode = BlendMode::DestinationOut;
    pixels.fill_path(&letter, &paint, FillRule::EvenOdd, at, None);
    let data = pixels.pixels().iter().flat_map(|p| {
        let c = p.demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    });
    image::RgbaImage::from_raw(side, side, data.collect()).ok_or_else(|| "Could not draw the icon".into())
}

/// Writes Fastrap's icons into a folder and returns how many.
pub fn save_icons(to: &Path) -> Result<usize> {
    let one_color = |gray| -> Result<Vec<u8>> { ico(&ICON_SIZES.iter().map(|&s| mono(s, gray)).collect::<Result<Vec<_>>>()?) };
    let icons = [("fastrap.ico", ICON.to_vec()), ("fastrap-light.ico", one_color(255)?), ("fastrap-dark.ico", one_color(0)?)];
    fs::create_dir_all(to).context("Could not make the folder for the icons")?;
    for (name, bytes) in &icons {
        crate::paths::write_atomic(&to.join(name), bytes).context("Could not save the icons")?;
    }
    Ok(icons.len())
}

/// Turns a picture, such as a game's icon, into an .ico for a shortcut.
pub fn png_to_ico(from: &Path, to: &Path) -> Result<()> {
    let picture = image::open(from).context("Could not open the picture")?;
    let largest = picture.width().max(picture.height());
    let sizes: Vec<image::RgbaImage> = ICON_SIZES
        .iter()
        .copied()
        .filter(|&s| s == ICON_SIZES[0] || s <= largest)
        .map(|s| picture.resize_exact(s, s, image::imageops::FilterType::Lanczos3).into_rgba8())
        .collect();
    crate::paths::write_atomic(to, &ico(&sizes)?).context("Could not save the icon")
}

/// Starts Roblox and returns its process id. Keeps no handle open.
/// `priority` is empty, `above` or `high`.
pub fn start_roblox(version_dir: &Path, link: &Link, priority: &str) -> Result<u32> {
    let program = version_dir.join(crate::deploy::PLAYER);
    if !program.is_file() {
        return Err("Roblox is not installed. Start it from Fastrap to download it again".into());
    }
    // `Link` has already encoded quotes, spaces and backslashes, so plain quoting is exact.
    let mut line = format!("\"{}\"", program.display());
    let argument: String = link.argument().chars().filter(|c| *c != '"').collect();
    if !argument.is_empty() {
        line.push_str(&format!(" \"{argument}\""));
    }
    let (program, mut line, folder) = (wide(&program), wide(line), wide(version_dir));
    let flags = priority_flags(priority);
    // std's Command always lets the child inherit handles, so this calls Windows directly.
    // SAFETY: all strings are NUL terminated and outlive the call; both returned handles are closed at once.
    unsafe {
        let startup = STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, ..std::mem::zeroed() };
        let mut process: PROCESS_INFORMATION = std::mem::zeroed();
        let started = CreateProcessW(program.as_ptr(), line.as_mut_ptr(), null(), null(), 0, flags, null(), folder.as_ptr(), &startup, &mut process);
        if started == 0 {
            let error = GetLastError();
            if error == ERROR_ELEVATION_REQUIRED {
                return Err("Windows will only start Roblox as administrator. Turn that off in the properties of RobloxPlayerBeta.exe, under Compatibility".into());
            }
            return Err(std::io::Error::from_raw_os_error(error as i32)).context("Could not start Roblox");
        }
        drop((Handle(process.hThread), Handle(process.hProcess)));
        Ok(process.dwProcessId)
    }
}

fn priority_flags(priority: &str) -> u32 {
    match priority {
        "above" => ABOVE_NORMAL_PRIORITY_CLASS,
        "high" => HIGH_PRIORITY_CLASS,
        _ => 0,
    }
}

struct Search {
    pid: u32,
    found: Vec<HWND>,
}

unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `Search` that `windows_of` passed in and still borrows.
    let search = unsafe { &mut *(data as *mut Search) };
    let mut pid = 0;
    // SAFETY: `window` is the handle Windows is enumerating.
    unsafe { GetWindowThreadProcessId(window, &mut pid) };
    if pid == search.pid {
        search.found.push(window);
    }
    1
}

fn windows_of(pid: u32) -> Vec<HWND> {
    let mut search = Search { pid, found: Vec::new() };
    // SAFETY: the callback only runs during this call.
    unsafe { EnumWindows(Some(collect), &mut search as *mut Search as LPARAM) };
    search.found
}

fn is_main_window(window: HWND) -> bool {
    // SAFETY: these calls only read, and fail harmlessly on a window that has gone.
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        IsWindowVisible(window) != 0
            && GetWindow(window, GW_OWNER).is_null()
            && GetWindowRect(window, &mut rect) != 0
            && rect.right > rect.left
            && rect.bottom > rect.top
    }
}

/// Waits for a visible top-level window. `None` when Roblox closes or time runs out.
pub fn wait_for_window(pid: u32, limit: Duration) -> Option<isize> {
    let start = Instant::now();
    let mut looked_alive = Instant::now();
    loop {
        if let Some(window) = windows_of(pid).into_iter().find(|w| is_main_window(*w)) {
            return Some(window as isize);
        }
        if start.elapsed() >= limit {
            return None;
        }
        if looked_alive.elapsed() >= Duration::from_millis(500) {
            if !is_running(pid) {
                return None;
            }
            looked_alive = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// Looks through the process list, which opens no handle to any process.
fn find_process(mut wanted: impl FnMut(u32, &str) -> bool) -> Option<u32> {
    // SAFETY: the snapshot handle is closed by `Handle`; the entry has its size set as required.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        let snapshot = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            let length = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            if wanted(entry.th32ProcessID, &String::from_utf16_lossy(&entry.szExeFile[..length])) {
                return Some(entry.th32ProcessID);
            }
            more = Process32NextW(snapshot.0, &mut entry);
        }
        None
    }
}

/// How far a running Roblox has got.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stage {
    /// It has not shown its window yet.
    Opening,
    Open,
    /// Roblox starts itself again next to the clock when its window is closed. That copy takes
    /// over the next launch, with the settings and flags it was started with.
    Hidden,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Player {
    pub process: Started,
    /// When it was started, in milliseconds since 1970.
    pub born: u64,
    pub path: PathBuf,
    pub stage: Stage,
}

/// Every Roblox that is running, whoever started it.
pub fn players() -> Vec<Player> {
    let mut pids = Vec::new();
    find_process(|pid, name| {
        if name.eq_ignore_ascii_case(crate::deploy::PLAYER) {
            pids.push(pid);
        }
        false
    });
    let player = |pid| {
        // SAFETY: the handle is checked and closed; it only allows asking about the process.
        let created = unsafe {
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return None;
            }
            created(Handle(process).0)
        };
        let process = Started { pid, created };
        let path = program_of(&process)?;
        Some(Player { process, born: since_1970(created).unwrap_or(0), path, stage: stage(&windows_of(pid)) })
    };
    pids.into_iter().filter_map(player).collect()
}

fn stage(windows: &[HWND]) -> Stage {
    if windows.iter().any(|w| is_main_window(*w)) {
        return Stage::Open;
    }
    // The tray icon comes a moment before the window, which exists for a while before it shows.
    let has = |class: &str| windows.iter().any(|w| class_of(*w) == class);
    if has("SystrayIcon") && !has("WINDOWSCLIENT") { Stage::Hidden } else { Stage::Opening }
}

fn class_of(window: HWND) -> String {
    let mut name = [0u16; 64];
    // SAFETY: the buffer's length is passed along.
    let length = unsafe { GetClassNameW(window, name.as_mut_ptr(), name.len() as i32) };
    String::from_utf16_lossy(&name[..length.max(0) as usize])
}

/// Whether Roblox runs in a way the player would call open.
pub fn roblox_open() -> bool {
    players().iter().any(|p| p.stage != Stage::Hidden)
}

/// Closes every Roblox and the hidden copies they leave behind. An open one gets three seconds
/// to save its settings. False when one is still there after that.
pub fn close_players() -> bool {
    let start = Instant::now();
    let mut asked: Vec<Started> = Vec::new();
    loop {
        let all = players();
        if all.is_empty() {
            return true;
        }
        let patient = start.elapsed() < Duration::from_secs(3);
        for player in all {
            if patient && asked.contains(&player.process) {
                continue;
            }
            if patient && player.stage == Stage::Open {
                // SAFETY: posting to a window that has gone fails harmlessly.
                windows_of(player.process.pid).into_iter().for_each(|w| unsafe { _ = PostMessageW(w, WM_CLOSE, 0, 0) });
                asked.push(player.process);
            } else {
                end(&player.process);
            }
        }
        if start.elapsed() >= Duration::from_secs(5) {
            return false;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn end(app: &Started) {
    // SAFETY: the handle is checked and closed. Holding it also keeps the process id from being reused.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, 0, app.pid);
        if process.is_null() {
            return;
        }
        let process = Handle(process);
        if created(process.0) == app.created {
            TerminateProcess(process.0, 0);
        }
    }
}

/// Windows counts 100 ns from 1601.
fn since_1970(filetime: u64) -> Option<u64> {
    (filetime / 10_000).checked_sub(FROM_1601)
}

const FROM_1601: u64 = 11_644_473_600_000;

/// The same moment on the clock of this PC, as milliseconds since 1970.
pub fn local_ms(ms: u64) -> u64 {
    let ticks = ms.saturating_add(FROM_1601).saturating_mul(10_000);
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    // SAFETY: valid structures on the stack; a null time zone is the current one.
    unsafe {
        let (mut utc, mut local, mut out): (SYSTEMTIME, SYSTEMTIME, FILETIME) = std::mem::zeroed();
        if FileTimeToSystemTime(&time, &mut utc) == 0
            || SystemTimeToTzSpecificLocalTime(null(), &utc, &mut local) == 0
            || SystemTimeToFileTime(&local, &mut out) == 0
        {
            return ms;
        }
        let ticks = u64::from(out.dwHighDateTime) << 32 | u64::from(out.dwLowDateTime);
        since_1970(ticks).unwrap_or(ms)
    }
}

/// A day, counted from 1970, the way people who speak the language write it. `picture` is one
/// of Windows' date pictures, such as `ddd` for the weekday.
pub fn date(day: u64, language: &str, picture: &str) -> String {
    let (year, month, day) = crate::log::civil(day as i64);
    // SAFETY: a plain structure for which zero is valid.
    let mut time: SYSTEMTIME = unsafe { std::mem::zeroed() };
    (time.wYear, time.wMonth, time.wDay) = (year as u16, month as u16, day as u16);
    let (language, picture) = (wide(language), wide(picture));
    let mut out = [0u16; 80];
    // SAFETY: NUL terminated texts, and the buffer's length is passed along.
    let length = unsafe { GetDateFormatEx(language.as_ptr(), 0, &time, picture.as_ptr(), out.as_mut_ptr(), out.len() as i32, null()) };
    String::from_utf16_lossy(out.get(..(length as usize).saturating_sub(1)).unwrap_or_default())
}

pub fn is_running(pid: u32) -> bool {
    pid != 0 && find_process(|id, _| id == pid).is_some()
}

/// Whether the process noted at `noted`, in milliseconds since 1970, still runs. Windows
/// hands a finished process's id to another, which can only be a younger one.
pub fn is_running_since(pid: u32, noted: u64) -> bool {
    if !is_running(pid) {
        return false;
    }
    // SAFETY: the handle is checked and closed; it only allows asking about the process.
    let born = unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() { 0 } else { created(Handle(process).0) }
    };
    // When Windows will not say, the id has to be enough.
    since_1970(born).is_none_or(|born| born <= noted.saturating_add(2000))
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Started {
    pub pid: u32,
    /// Creation time, so a reused process id is never closed by mistake.
    pub created: u64,
}

fn created(process: HANDLE) -> u64 {
    // SAFETY: four valid out pointers; the handle has query access.
    unsafe {
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let [created, exited, kernel, user] = &mut times;
        if GetProcessTimes(process, created, exited, kernel, user) == 0 {
            return 0;
        }
        u64::from(created.dwHighDateTime) << 32 | u64::from(created.dwLowDateTime)
    }
}

pub fn start_app(app: &HelperApp) -> Result<Started> {
    launch(app, if app.minimized { SW_SHOWMINNOACTIVE } else { SW_SHOWNORMAL })
}

/// The program file of an app started earlier, or `None` once it has ended.
pub fn program_of(app: &Started) -> Option<PathBuf> {
    // SAFETY: the handle is checked and closed; the buffer's length is passed along.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, app.pid);
        if process.is_null() {
            return None;
        }
        let process = Handle(process);
        if created(process.0) != app.created {
            return None;
        }
        let mut name = vec![0u16; 32 * 1024];
        let mut length = name.len() as u32;
        if QueryFullProcessImageNameW(process.0, PROCESS_NAME_WIN32, name.as_mut_ptr(), &mut length) == 0 {
            return None;
        }
        name.truncate(length as usize);
        Some(OsString::from_wide(&name).into())
    }
}

fn launch(app: &HelperApp, show: i32) -> Result<Started> {
    let name = if app.name.is_empty() { app.path.display().to_string() } else { app.name.clone() };
    if !app.path.is_file() {
        return Err(Error(format!("{name} was not found. Pick its program again")));
    }
    let _com = Com::new();
    let (verb, file, args) = (wide("open"), wide(&app.path), wide(&app.args));
    let folder = app.path.parent().filter(|p| !p.as_os_str().is_empty()).map(wide);
    // SAFETY: the structure is zeroed, sized, and its strings outlive the call; the process handle is closed.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
        info.lpVerb = verb.as_ptr();
        info.lpFile = file.as_ptr();
        info.lpParameters = args.as_ptr();
        info.lpDirectory = folder.as_ref().map_or(null(), |f| f.as_ptr());
        info.nShow = show;
        if ShellExecuteExW(&mut info) == 0 {
            return Err(std::io::Error::last_os_error()).context(format!("Could not start {name}"));
        }
        // A document can open in a program that was already running; then there is nothing to close later.
        if info.hProcess.is_null() {
            return Ok(Started::default());
        }
        let process = Handle(info.hProcess);
        Ok(Started { pid: GetProcessId(process.0), created: created(process.0) })
    }
}

/// Asks the app to close, then ends it after two seconds.
pub fn close_app(app: &Started) {
    if app.pid == 0 {
        return;
    }
    // SAFETY: the handle is checked and closed. Holding it also keeps the process id from being reused.
    unsafe {
        let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
        let process = OpenProcess(access, 0, app.pid);
        if process.is_null() {
            return;
        }
        let process = Handle(process);
        if created(process.0) != app.created {
            return;
        }
        for window in windows_of(app.pid) {
            PostMessageW(window, WM_CLOSE, 0, 0);
        }
        if WaitForSingleObject(process.0, 2000) == WAIT_TIMEOUT {
            TerminateProcess(process.0, 0);
        }
    }
}

/// Sends a message without hanging when the other program has stopped answering.
fn send(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) {
    let mut answer = 0;
    // SAFETY: callers pass a pointer in `lparam` only for messages Windows copies across processes,
    // and keep it alive for the call.
    unsafe { SendMessageTimeoutW(window, message, wparam, lparam, SMTO_ABORTIFHUNG, 1000, &mut answer) };
}

pub fn set_window_title(window: isize, title: &str) {
    let title = wide(title);
    send(window as HWND, WM_SETTEXT, 0, title.as_ptr() as LPARAM);
}

/// The big and small icon of a window, loaded from a file. A window shows them only while
/// these are kept.
pub struct Icons([HICON; 2]);

impl Drop for Icons {
    fn drop(&mut self) {
        for icon in self.0.into_iter().filter(|i| !i.is_null()) {
            // SAFETY: each icon was created for this value alone.
            unsafe { DestroyIcon(icon) };
        }
    }
}

impl Icons {
    pub fn load(path: &Path) -> Result<Icons> {
        let extension = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let file = wide(path);
        // SAFETY: asks Windows for two standard sizes.
        let sizes = unsafe { [GetSystemMetrics(SM_CXICON), GetSystemMetrics(SM_CXSMICON)] };
        let mut icons = Icons([null_mut(); 2]);
        match extension.as_str() {
            "ico" => {
                for (icon, size) in icons.0.iter_mut().zip(sizes) {
                    // SAFETY: NUL terminated file name.
                    *icon = unsafe { LoadImageW(null_mut(), file.as_ptr(), IMAGE_ICON, size, size, LR_LOADFROMFILE) };
                }
            }
            "exe" => {
                let [big, small] = &mut icons.0;
                // SAFETY: room for exactly one icon of each size.
                unsafe { ExtractIconExW(file.as_ptr(), 0, big, small, 1) };
            }
            _ => {
                let picture = image::open(path).context("Could not open the icon picture")?;
                for (icon, size) in icons.0.iter_mut().zip(sizes) {
                    let side = size.max(16) as u32;
                    let mut png = std::io::Cursor::new(Vec::new());
                    picture
                        .resize_exact(side, side, image::imageops::FilterType::Lanczos3)
                        .into_rgba8()
                        .write_to(&mut png, image::ImageFormat::Png)?;
                    let png = png.into_inner();
                    // SAFETY: the buffer holds a whole PNG of the given length; Windows copies it.
                    *icon = unsafe {
                        CreateIconFromResourceEx(png.as_ptr(), png.len() as u32, 1, 0x0003_0000, side as i32, side as i32, LR_DEFAULTCOLOR)
                    };
                }
            }
        }
        if icons.0.iter().any(|i| i.is_null()) {
            return Err("That file has no icon Windows can use. Pick a .png, .ico or .exe".into());
        }
        Ok(icons)
    }

    /// Whether the window still shows the big one.
    pub fn shown_on(&self, window: isize) -> bool {
        let mut current = 0;
        // SAFETY: only reads; gives up when the other program does not answer.
        let answered = unsafe {
            SendMessageTimeoutW(window as HWND, WM_GETICON, ICON_BIG as WPARAM, 0, SMTO_ABORTIFHUNG, 1000, &mut current)
        };
        answered == 0 || current == self.0[0] as usize
    }

    pub fn put_on(&self, window: isize) {
        let [big, small] = self.0;
        send(window as HWND, WM_SETICON, ICON_BIG as WPARAM, big as LPARAM);
        send(window as HWND, WM_SETICON, ICON_SMALL as WPARAM, small as LPARAM);
    }
}

pub fn set_window_icon(window: isize, icon: &Path) -> Result<()> {
    // SAFETY: only asks whether the handle is a window.
    if unsafe { IsWindow(window as HWND) } == 0 {
        return Err("The Roblox window has closed".into());
    }
    let icons = Icons::load(icon)?;
    icons.put_on(window);
    // The window goes on using them for as long as this program runs.
    std::mem::forget(icons);
    Ok(())
}

pub fn make_borderless(window: isize) {
    let window = window as HWND;
    // SAFETY: every call fails harmlessly on a window that has gone; `monitor` has its size set.
    unsafe {
        if IsWindow(window) == 0 {
            return;
        }
        if IsZoomed(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        let mut monitor: MONITORINFO = std::mem::zeroed();
        monitor.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST), &mut monitor) == 0 {
            return;
        }
        let style = GetWindowLongW(window, GWL_STYLE) as u32;
        let bare = style & !(WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX);
        SetWindowLongW(window, GWL_STYLE, bare as i32);
        let area = monitor.rcMonitor;
        // One pixel taller than the screen, so Windows does not treat it as exclusive fullscreen.
        SetWindowPos(
            window,
            null_mut(),
            area.left,
            area.top,
            area.right - area.left,
            area.bottom - area.top + 1,
            SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Held for as long as this is the only process with that name.
pub struct Only(isize);

impl Only {
    pub fn acquire(name: &str) -> Option<Self> {
        let name = wide(format!("Local\\Fastrap-{name}"));
        // SAFETY: NUL terminated name; the handle is closed either here or on drop.
        unsafe {
            let mutex = CreateMutexW(null(), 0, name.as_ptr());
            if mutex.is_null() {
                return None;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(mutex);
                return None;
            }
            Some(Only(mutex as isize))
        }
    }
}

impl Drop for Only {
    fn drop(&mut self) {
        drop(Handle(self.0 as HANDLE));
    }
}

/// What `open` is willing to hand to Windows: web pages and folders, never a program.
fn openable(target: &str) -> Option<String> {
    let lower = target.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Some(target.into());
    }
    // The trailing separator stops Windows from running `name.exe` next to a folder called `name`.
    Path::new(target).is_dir().then(|| format!("{}\\", target.trim_end_matches(['\\', '/'])))
}

/// Opens a web page or folder.
pub fn open(target: &str) {
    let Some(target) = openable(target) else { return };
    let _com = Com::new();
    let (verb, target) = (wide("open"), wide(target));
    // SAFETY: NUL terminated strings that outlive the call.
    unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), target.as_ptr(), null(), null(), SW_SHOWNORMAL) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_in_the_language() {
        // 28 December 2026 was a Monday.
        assert_eq!([date(20_815, "en", "ddd"), date(20_815, "de", "ddd"), date(20_815, "ja", "ddd")], ["Mon", "Mo", "月"]);
        assert_eq!(date(20_815, "en", "d MMM yyyy"), "28 Dec 2026");
        let day = 86_400_000;
        assert!(local_ms(100 * day).abs_diff(100 * day) <= 14 * 3_600_000 && local_ms(100 * day).is_multiple_of(60_000));
    }
    use std::time::{SystemTime, UNIX_EPOCH};

    /// A registry branch of our own, removed afterwards.
    struct TestKey(String);

    impl TestKey {
        fn new() -> Self {
            let unique = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
            TestKey(format!("Software\\FastrapTest-{}-{unique}", std::process::id()))
        }
    }

    impl Drop for TestKey {
        fn drop(&mut self) {
            let _ = CURRENT_USER.remove_tree(&self.0);
        }
    }

    #[test]
    fn links_are_taken_and_given_back() {
        let root = TestKey::new();
        let base = format!("{}\\Classes", root.0);
        let other = "\"C:\\Other\\Fish.exe\" -player \"%1\"";
        write_protocol(&base, "roblox", other, "C:\\Other\\Fish.exe").unwrap();

        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let exe = &paths.exe();
        assert!(!owns_at(&base, exe));
        let previous = take_at(&base, &paths).unwrap();
        assert_eq!(previous, BTreeMap::from([("roblox".to_string(), other.to_string())]));
        assert!(owns_at(&base, exe));
        assert_eq!(command_at(&base, "roblox-player").unwrap(), own_command(exe));
        // Taking them again, or only one that was lost, keeps what is on record.
        assert_eq!(take_at(&base, &paths).unwrap(), previous);
        write_protocol(&base, "roblox-player", "C:\\Third.exe %1", "x").unwrap();
        let both = take_at(&base, &paths).unwrap();
        assert_eq!((both["roblox"].as_str(), both["roblox-player"].as_str()), (other, "C:\\Third.exe %1"));
        CURRENT_USER.options().read().write().open(&base).unwrap().remove_tree("roblox-player").unwrap();
        assert_eq!(take_at(&base, &paths).unwrap(), previous, "nothing had it, so nothing is on record");

        // A program that is still there gets its links back.
        let fish = dir.path().join("Some Folder\\Fish.exe");
        fs::create_dir_all(fish.parent().unwrap()).unwrap();
        fs::write(&fish, "x").unwrap();
        let other = &format!("{} -player %1", fish.display());
        let previous = BTreeMap::from([("roblox".to_string(), other.clone())]);
        deploy::update_state(&paths, |s| s.handlers = previous.clone()).unwrap();
        give_back_at(&base, &previous, &paths, &[]).unwrap();
        assert_eq!(command_at(&base, "roblox").unwrap(), *other);
        assert!(CURRENT_USER.open(format!("{base}\\roblox-player")).is_err());
        // A second time changes nothing: those links are no longer ours.
        give_back_at(&base, &BTreeMap::new(), &paths, &[]).unwrap();
        assert_eq!(command_at(&base, "roblox").as_ref(), Some(other));
        assert_eq!(program(other), fish.display().to_string());
    }

    #[test]
    fn links_of_a_program_that_is_gone_go_to_roblox_or_nowhere() {
        let root = TestKey::new();
        let base = format!("{}\\Classes", root.0);
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let gone = format!("\"{}\" %1", dir.path().join("Fish.exe").display());
        let previous = BTreeMap::from(PROTOCOLS.map(|p| (p.to_string(), gone.clone())));
        take_at(&base, &paths).unwrap();
        give_back_at(&base, &previous, &paths, &[]).unwrap();
        assert!(command_at(&base, "roblox").is_none());

        let versions = paths.roblox.join("Versions");
        let player = versions.join("version-1").join(deploy::PLAYER);
        fs::create_dir_all(player.parent().unwrap()).unwrap();
        fs::write(&player, "x").unwrap();
        take_at(&base, &paths).unwrap();
        give_back_at(&base, &previous, &paths, &[versions]).unwrap();
        assert_eq!(command_at(&base, "roblox").unwrap(), format!("\"{}\" %1", player.display()));
        // Fastrap is never put back as what was there before.
        let us = BTreeMap::from([("roblox".to_string(), own_command(&paths.exe()))]);
        take_at(&base, &paths).unwrap();
        deploy::update_state(&paths, |s| s.handlers = us.clone()).unwrap();
        give_back_at(&base, &us, &paths, &[]).unwrap();
        assert!(command_at(&base, "roblox").is_none());
        for kept in ["rundll32.exe x.dll %1", "%ProgramFiles%\\a.exe %1", "\"%LOCALAPPDATA%\\a.exe\""] {
            assert!(!program_gone(kept), "{kept}");
        }
    }

    #[test]
    fn a_failed_copy_leaves_the_installed_program() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("Fastrap.exe");
        fs::write(&exe, "old").unwrap();
        assert!(put_program(&dir.path().join("missing.exe"), &exe).is_err());
        assert_eq!(fs::read(&exe).unwrap(), b"old");
        let source = dir.path().join("new.exe");
        fs::write(&source, "new").unwrap();
        put_program(&source, &exe).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"new");
    }

    #[test]
    #[ignore = "started by the test below"]
    fn stays_open() {
        std::thread::sleep(Duration::from_secs(60));
    }

    #[test]
    fn an_update_replaces_a_running_program() {
        let root = TestKey::new();
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let exe = paths.exe();
        fs::create_dir_all(&paths.root).unwrap();
        fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
        let mut running = Command::new(&exe).args(["--ignored", "--exact", "system::tests::stays_open"]).creation_flags(CREATE_NO_WINDOW_FLAG).stdout(std::process::Stdio::null()).spawn().unwrap();

        // Without an entry in Windows' list of apps, none is made.
        replace_at(&paths, &exe, b"second", "1.2.0", &root.0).unwrap();
        assert!(CURRENT_USER.open(&root.0).is_err());
        CURRENT_USER.create(&root.0).unwrap().set_string("DisplayVersion", "1.1.0").unwrap();
        replace_at(&paths, &exe, b"third", "1.3.0", &root.0).unwrap();
        assert_eq!(fs::read(&exe).unwrap(), b"third");
        assert_eq!(CURRENT_USER.open(&root.0).unwrap().get_string("DisplayVersion").unwrap(), "1.3.0");
        assert!(running.try_wait().unwrap().is_none(), "what was running carries on");
        running.kill().unwrap();
        running.wait().unwrap();

        // A copy elsewhere is not the one Windows lists, and a missing one is not brought back.
        let other = dir.path().join("other.exe");
        fs::write(&other, "old").unwrap();
        replace_at(&paths, &other, b"new", "1.4.0", &root.0).unwrap();
        assert_eq!(CURRENT_USER.open(&root.0).unwrap().get_string("DisplayVersion").unwrap(), "1.3.0");
        fs::remove_file(&other).unwrap();
        assert!(replace_at(&paths, &other, b"new", "1.4.0", &root.0).is_err() && !other.exists());
    }

    #[test]
    fn a_younger_process_is_someone_else() {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_millis() as u64;
        assert!(is_running_since(std::process::id(), now));
        assert!(!is_running_since(std::process::id(), 1000));
        assert!(!is_running_since(0, now));
    }

    #[test]
    fn uninstall_changes_nothing_unless_it_can_finish() {
        let dir = tempfile::tempdir().unwrap();
        let root = TestKey::new();
        let (classes, entry) = (format!("{}\\Classes", root.0), format!("{}\\U", root.0));
        let paths = Paths::at(dir.path());
        Config::default().save(&paths.config()).unwrap();
        fs::create_dir_all(paths.versions()).unwrap();
        fs::create_dir_all(paths.mods()).unwrap();
        deploy::update_state(&paths, |s| drop(s.restore.insert("FramerateCap".into(), "60".into()))).unwrap();
        take_at(&classes, &paths).unwrap();
        let shortcut = dir.path().join("none.lnk");
        let places = Places { registry: &root.0, classes: &classes, entry: &entry, folders: &[], shortcut: &shortcut, official: &[] };
        let untouched = || {
            assert!(paths.versions().exists() && paths.mods().exists() && paths.state().exists() && paths.config().exists());
            assert!(owns_at(&classes, &paths.exe()));
        };
        let refused = uninstall_with(&paths, &BTreeMap::new(), &places, || true).unwrap_err();
        assert!(refused.0.contains("Roblox is running"), "{refused}");
        untouched();
        std::thread::scope(|scope| {
            let _turn = deploy::try_turn(&paths).unwrap();
            let other = scope.spawn(|| uninstall_with(&paths, &BTreeMap::new(), &places, || false));
            assert!(other.join().unwrap().is_err());
        });
        untouched();
        // Roblox's settings cannot be read, so its values cannot be given back.
        fs::create_dir_all(paths.roblox_settings()).unwrap();
        let stuck = uninstall_with(&paths, &BTreeMap::new(), &places, || false).unwrap_err();
        assert!(stuck.0.contains("nothing was removed"), "{stuck}");
        untouched();
        fs::remove_dir(paths.roblox_settings()).unwrap();
        uninstall_with(&paths, &BTreeMap::new(), &places, || false).unwrap();
        assert!(!paths.root.exists() && command_at(&classes, "roblox").is_none());
    }

    fn wait_until(mut done: impl FnMut() -> bool) -> bool {
        let start = Instant::now();
        while !done() {
            if start.elapsed() > Duration::from_secs(10) {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        true
    }

    #[test]
    fn install_then_uninstall() {
        let dir = tempfile::tempdir().unwrap();
        let root = TestKey::new();
        let (classes, entry) = (format!("{}\\Classes", root.0), format!("{}\\Uninstall", root.0));
        let paths = Paths::at(dir.path());
        let source = dir.path().join("download 100%.exe");
        fs::write(&source, vec![1; 4096]).unwrap();
        let shortcut = dir.path().join("menu\\Fastrap.lnk");

        install_at(&paths, &source, &shortcut, &entry).unwrap();
        assert!(paths.exe().is_file() && paths.config().is_file() && shortcut.is_file());
        let key = CURRENT_USER.open(&entry).unwrap();
        assert_eq!(key.get_string("UninstallString").unwrap(), format!("\"{}\" --uninstall", paths.exe().display()));
        assert_eq!(key.get_u32("EstimatedSize").unwrap(), 4);
        drop(key);
        install_at(&paths, &paths.exe(), &shortcut, &entry).unwrap();

        take_at(&classes, &paths).unwrap();
        fs::create_dir_all(paths.versions().join("v")).unwrap();
        fs::write(paths.history(), "x").unwrap();
        let desktop = dir.path().join("desktop");
        let ours = shortcut_in(&desktop, &paths.exe(), "A game", "roblox://x", None).unwrap();
        let theirs = shortcut_in(&desktop, &source, "Other", "", None).unwrap();
        for extra in ["window.json", "window.goto", "handover.json", "state.lock.tmp", "recent.json", "recent.lock", "recent.bak"] {
            fs::write(paths.root.join(extra), "{}").unwrap();
        }
        let folders = [desktop];
        let places = Places { registry: &root.0, classes: &classes, entry: &entry, folders: &folders, shortcut: &shortcut, official: &[] };
        uninstall_at(&paths, &BTreeMap::new(), &places).unwrap();
        assert!(!ours.exists() && theirs.is_file());
        assert!(!shortcut.exists() && !paths.versions().exists() && !paths.config().exists());
        assert!(CURRENT_USER.open(&entry).is_err() && command_at(&classes, "roblox").is_none());
        assert!(wait_until(|| !paths.root.exists()), "the program deletes itself");
    }

    #[test]
    fn uninstall_leaves_other_peoples_files_alone() {
        let dir = tempfile::tempdir().unwrap();
        let root = TestKey::new();
        let classes = format!("{}\\Classes", root.0);
        let paths = Paths::at(dir.path());
        let theirs = paths.mods().join("photo.png");
        fs::create_dir_all(paths.mods()).unwrap();
        fs::write(&theirs, "x").unwrap();
        let (shortcut, entry) = (dir.path().join("none.lnk"), format!("{}\\U", root.0));
        let places = Places { registry: &root.0, classes: &classes, entry: &entry, folders: &[], shortcut: &shortcut, official: &[] };
        uninstall_at(&paths, &BTreeMap::new(), &places).unwrap();
        assert!(theirs.is_file(), "no config file means it may not be our folder");

        Config::default().save(&paths.config()).unwrap();
        fs::write(paths.root.join("notes.txt"), "x").unwrap();
        uninstall_at(&paths, &BTreeMap::new(), &places).unwrap();
        assert!(!theirs.exists() && paths.root.join("notes.txt").is_file());
    }

    #[test]
    fn apps_start_and_close() {
        let system = std::env::var_os("SystemRoot").unwrap();
        let app = HelperApp {
            name: "ping".into(),
            path: Path::new(&system).join("System32\\PING.EXE"),
            args: "-n 30 127.0.0.1".into(),
            ..Default::default()
        };
        let started = launch(&app, SW_HIDE).unwrap();
        assert!(started.pid != 0 && started.created != 0 && is_running(started.pid));
        let name = program_of(&started).unwrap();
        assert!(name.file_name().unwrap().eq_ignore_ascii_case("PING.EXE"));
        assert_eq!(program_of(&Started { created: 1, ..started.clone() }), None);
        close_app(&Started { created: started.created + 1, ..started.clone() });
        assert!(is_running(started.pid), "a different creation time is someone else");
        close_app(&started);
        assert!(wait_until(|| !is_running(started.pid)));
        assert_eq!(wait_for_window(started.pid, Duration::from_millis(100)), None);
        assert!(start_app(&HelperApp { path: "C:\\nope\\nope.exe".into(), ..app }).is_err());
    }

    #[test]
    fn title_icon_and_borderless_on_our_own_window() {
        let class = wide("STATIC");
        // Never shown, so nothing appears on screen.
        // SAFETY: a plain hidden window owned by this thread, destroyed below.
        let window = unsafe {
            CreateWindowExW(0, class.as_ptr(), null(), WS_OVERLAPPEDWINDOW, 0, 0, 200, 100, null_mut(), null_mut(), null_mut(), null())
        };
        assert!(!window.is_null());
        let handle = window as isize;

        set_window_title(handle, "My game");
        let mut text = [0u16; 32];
        // SAFETY: the buffer length is passed along.
        let length = unsafe { GetWindowTextW(window, text.as_mut_ptr(), text.len() as i32) };
        assert_eq!(String::from_utf16_lossy(&text[..length as usize]), "My game");

        let dir = tempfile::tempdir().unwrap();
        let png = dir.path().join("i.png");
        image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 80, 40, 255])).save(&png).unwrap();
        set_window_icon(handle, &png).unwrap();
        // SAFETY: reads the icon just set.
        assert_ne!(unsafe { SendMessageW(window, WM_GETICON, ICON_BIG as WPARAM, 0) }, 0);
        fs::write(dir.path().join("bad.ico"), "junk").unwrap();
        assert!(set_window_icon(handle, &dir.path().join("bad.ico")).is_err());

        make_borderless(handle);
        // SAFETY: reads style and size, then destroys our window.
        unsafe {
            assert_eq!(GetWindowLongW(window, GWL_STYLE) as u32 & (WS_CAPTION | WS_THICKFRAME | WS_SYSMENU), 0);
            let mut rect: RECT = std::mem::zeroed();
            GetWindowRect(window, &mut rect);
            assert!(rect.bottom - rect.top > 480);
            DestroyWindow(window);
        }
        assert!(set_window_icon(handle, &png).is_err());
    }

    #[test]
    fn shortcuts_keep_what_they_open() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("Fastrap.exe");
        let icon = dir.path().join("i.ico");
        fs::write(&target, "x").unwrap();
        let folder = dir.path().join("links");
        let first = shortcut_in(&folder, &target, "Doors: Hotel?", "--play", Some(&icon)).unwrap();
        assert_eq!(first, folder.join("Doors Hotel.lnk"));
        assert_eq!(read_shortcut(&first), Some((target.display().to_string(), "--play".into())));
        assert_eq!(shortcut_in(&folder, &target, "Doors: Hotel?", "--play", None).unwrap(), first, "the same one is replaced");
        let second = shortcut_in(&folder, &target, "Doors: Hotel?", "roblox://placeId=1", None).unwrap();
        assert_eq!(second, folder.join("Doors Hotel (2).lnk"));
        assert_eq!(read_shortcut(&first).unwrap().1, "--play");
        fs::write(folder.join("Broken.lnk"), "not a shortcut").unwrap();
        assert_eq!(shortcut_in(&folder, &target, "Broken", "", None).unwrap(), folder.join("Broken (2).lnk"));
        for (name, file) in [("..", "Fastrap"), ("  ", "Fastrap"), ("a/b\\c", "a b c"), ("con", "con shortcut"), ("COM1.x", "COM1.x shortcut")] {
            assert_eq!(file_name(name), file, "{name}");
        }
        assert_eq!(file_name(&"é".repeat(300)).chars().count(), 80);
        assert!(known_folder(Folder::Desktop).unwrap().is_absolute());
    }

    #[test]
    fn icons_are_written_and_windows_reads_them() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("icons");
        assert_eq!(save_icons(&out).unwrap(), 3);
        for name in ["fastrap.ico", "fastrap-light.ico", "fastrap-dark.ico"] {
            assert!(Icons::load(&out.join(name)).is_ok(), "{name}");
        }
        let light = mono(256, 255).unwrap();
        // The tile is filled, the letter's stem is cut out, the corner is empty.
        assert_eq!(light.get_pixel(60, 128).0, [255, 255, 255, 255]);
        assert_eq!(light.get_pixel(90, 128).0[3], 0);
        assert_eq!(light.get_pixel(2, 2).0[3], 0);

        let png = dir.path().join("game.png");
        image::RgbaImage::from_pixel(150, 150, image::Rgba([1, 2, 3, 255])).save(&png).unwrap();
        let made = dir.path().join("game.ico");
        png_to_ico(&png, &made).unwrap();
        assert_eq!(fs::read(&made).unwrap()[4], 6, "sizes up to 128");
        assert!(Icons::load(&made).is_ok());
        assert!(png_to_ico(&dir.path().join("none.png"), &made).is_err());
    }

    #[test]
    fn priority_and_missing_programs() {
        assert_eq!(priority_flags(""), 0);
        assert_eq!(priority_flags("above"), ABOVE_NORMAL_PRIORITY_CLASS);
        assert_eq!(priority_flags("high"), HIGH_PRIORITY_CLASS);
        assert_eq!(priority_flags("realtime"), 0);
        let dir = tempfile::tempdir().unwrap();
        assert!(start_roblox(dir.path(), &Link::home(), "high").is_err());
        assert!(show_properties(&dir.path().join("none.exe")).is_err());
    }

    #[test]
    fn only_one() {
        let name = format!("test-{}", std::process::id());
        let first = Only::acquire(&name);
        assert!(first.is_some());
        assert!(Only::acquire(&name).is_none());
        drop(first);
        assert!(Only::acquire(&name).is_some());
    }

    #[test]
    fn only_pages_and_folders_open() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.exe");
        fs::write(&file, "x").unwrap();
        for bad in ["calc.exe", "file:///c:/x", "roblox://x", "", file.to_str().unwrap()] {
            assert_eq!(openable(bad), None, "{bad}");
        }
        assert!(openable("https://roblox.com").is_some());
        assert!(openable(dir.path().to_str().unwrap()).unwrap().ends_with('\\'));
    }
}
