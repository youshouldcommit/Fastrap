//! The bits of Windows the settings window needs: one window at a time, its place on the
//! screen, the title bar's colors, installed fonts and playing a sound.

use super::color::Rgb;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use fastrap_core::config::{load_json, save_json};
use fastrap_core::paths::Paths;
use fastrap_core::system::Only;
use serde::{Deserialize, Serialize};
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use windows_sys::Win32::Foundation::{CloseHandle, LPARAM, RECT, WAIT_OBJECT_0};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    DEFAULT_CHARSET, EnumFontFamiliesExW, GetDC, GetMonitorInfoW, LOGFONTW, MONITOR_DEFAULTTONULL, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromRect, MonitorFromWindow, ReleaseDC, TEXTMETRICW,
};
use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject};
use windows_sys::Win32::UI::HiDpi::GetDpiForSystem;
use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindow, IsZoomed, SW_RESTORE, SetForegroundWindow, ShowWindow};

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The main window's size in logical pixels until the player picks another.
pub const MAIN: (f32, f32) = (1360.0, 800.0);
/// The window is never narrower, see `settings.slint`.
const NARROWEST: u32 = 900;

/// Window size and place. Uninstall can delete `window.json` and `window.goto` with the rest.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Geometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
    pub handle: isize,
}

fn geometry_file(paths: &Paths) -> PathBuf {
    paths.root.join("window.json")
}

/// A setting another start of Fastrap asked the open window to show.
fn goto_file(paths: &Paths) -> PathBuf {
    paths.root.join("window.goto")
}

pub fn load_geometry(paths: &Paths) -> Geometry {
    load_json(&geometry_file(paths)).unwrap_or_default()
}

/// Whether a remembered place is still on a screen.
pub fn on_screen(g: &Geometry) -> bool {
    let rect = RECT { left: g.x + 40, top: g.y, right: g.x + g.width as i32 - 40, bottom: g.y + 40 };
    // SAFETY: the rectangle lives for the call.
    // A size from when the window could be narrower gives way to the usual one.
    g.width >= NARROWEST && g.height >= 300 && !unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONULL) }.is_null()
}

fn handle(window: &slint::Window) -> Option<*mut c_void> {
    let handle = window.window_handle();
    let handle = handle.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get() as *mut c_void),
        _ => None,
    }
}

pub fn save_geometry(paths: &Paths, window: &slint::Window) {
    let Some(hwnd) = handle(window) else { return };
    let mut now = load_geometry(paths);
    // SAFETY: the handle belongs to the live window.
    now.maximized = unsafe { IsZoomed(hwnd) } != 0;
    now.handle = hwnd as isize;
    // A maximized or minimized window keeps the size it had before.
    if !now.maximized && !window.is_minimized() {
        let (at, size) = (window.position(), window.size());
        (now.x, now.y, now.width, now.height) = (at.x, at.y, size.width, size.height);
    }
    if let Err(e) = save_json(&geometry_file(paths), &now) {
        fastrap_core::log::line(format!("Could not remember the window's place: {e}"));
    }
}

/// Gives the window this size in logical pixels, or less where the screen has no room.
/// `center` puts it in the middle of its screen as well.
pub fn fit(window: &slint::Window, (width, height): (f32, f32), center: bool) {
    let hwnd = handle(window).unwrap_or_default();
    // Before the window exists its scale is not known, but the main screen's is.
    // SAFETY: plain questions about the screens; the structure's size is set as asked.
    let (k, area) = unsafe {
        let k = if hwnd.is_null() { GetDpiForSystem() as f32 / 96.0 } else { window.scale_factor() };
        let mut info = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTOPRIMARY), &mut info) == 0 {
            return;
        }
        (k, info.rcWork)
    };
    let (wide, tall) = ((area.right - area.left) as f32, (area.bottom - area.top) as f32);
    // Roughly the title bar.
    let bar = 32.0 * k;
    let size = ((width * k).min(wide * 0.95), (height * k).min(tall * 0.95 - bar));
    window.set_size(slint::PhysicalSize::new(size.0.round() as u32, size.1.round() as u32));
    if center {
        let at = (area.left as f32 + (wide - size.0) / 2.0, area.top as f32 + (tall - size.1 - bar) / 2.0);
        window.set_position(slint::PhysicalPosition::new(at.0.round() as i32, at.1.round() as i32));
    }
}

fn name_for(paths: &Paths) -> String {
    // Tests and real use must not find each other's windows.
    let hash = paths.root.to_string_lossy().to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    format!("settings-{hash:x}")
}

fn event(paths: &Paths) -> *mut c_void {
    let name = wide(&format!("Local\\Fastrap-{}-wake", name_for(paths)));
    // SAFETY: the name ends in a zero and outlives the call.
    unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) }
}

/// `None` when a settings window is already open; it is brought to the front instead.
pub fn only_window(paths: &Paths, at: Option<&str>) -> Option<Only> {
    if let Some(only) = Only::acquire(&name_for(paths)) {
        let _ = std::fs::remove_file(goto_file(paths));
        return Some(only);
    }
    if let Some(at) = at
        && let Err(e) = fastrap_core::paths::write_atomic(&goto_file(paths), at.as_bytes())
    {
        fastrap_core::log::line(format!("Could not pass the setting on: {e}"));
    }
    let hwnd = load_geometry(paths).handle as *mut c_void;
    let wake = event(paths);
    // SAFETY: the handles are checked, and the event is closed after setting it.
    unsafe {
        if !hwnd.is_null() && IsWindow(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
            SetForegroundWindow(hwnd);
        }
        if !wake.is_null() {
            SetEvent(wake);
            CloseHandle(wake);
        }
    }
    None
}

/// Calls `woken` with the asked-for setting every time Fastrap is started again.
pub fn listen(paths: &Paths, woken: impl Fn(Option<String>) + Send + 'static) {
    let handle = event(paths) as usize;
    if handle == 0 {
        return;
    }
    let goto = goto_file(paths);
    std::thread::spawn(move || {
        // SAFETY: the event stays open for as long as this thread, which is as long as the process.
        while unsafe { WaitForSingleObject(handle as *mut c_void, INFINITE) } == WAIT_OBJECT_0 {
            let at = std::fs::read_to_string(&goto).ok();
            let _ = std::fs::remove_file(&goto);
            woken(at);
        }
    });
}

pub fn title_bar(window: &slint::Window, background: Rgb, text: Rgb) {
    let Some(hwnd) = handle(window) else { return };
    for (attribute, c) in [(DWMWA_CAPTION_COLOR, background), (DWMWA_TEXT_COLOR, text)] {
        let value: u32 = u32::from_le_bytes([c[0], c[1], c[2], 0]);
        // SAFETY: the handle belongs to the live window, and the value is read during the call.
        unsafe { DwmSetWindowAttribute(hwnd, attribute as u32, (&raw const value).cast(), size_of::<u32>() as u32) };
    }
}

unsafe extern "system" fn family(font: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, list: LPARAM) -> i32 {
    // SAFETY: Windows passes a valid font, and `list` is the vector `installed_fonts` lent us.
    let (font, list) = unsafe { (&*font, &mut *(list as *mut Vec<String>)) };
    let end = font.lfFaceName.iter().position(|c| *c == 0).unwrap_or(font.lfFaceName.len());
    let name = String::from_utf16_lossy(&font.lfFaceName[..end]);
    // Names starting with @ are the sideways versions for vertical text.
    if !name.starts_with('@') {
        list.push(name);
    }
    1
}

pub fn installed_fonts() -> Vec<String> {
    let mut list: Vec<String> = Vec::new();
    let all = LOGFONTW { lfCharSet: DEFAULT_CHARSET, ..Default::default() };
    // SAFETY: the screen's device context is released, and the vector outlives the enumeration.
    unsafe {
        let screen = GetDC(std::ptr::null_mut());
        if !screen.is_null() {
            EnumFontFamiliesExW(screen, &all, Some(family), (&raw mut list) as LPARAM, 0);
            ReleaseDC(std::ptr::null_mut(), screen);
        }
    }
    list.sort_by_key(|n| n.to_lowercase());
    list.dedup();
    list
}

/// Plays a `.wav` file without waiting for it.
pub fn play(path: &Path) {
    let name = wide(&path.to_string_lossy());
    // SAFETY: the name ends in a zero; Windows copies it before returning.
    unsafe { PlaySoundW(name.as_ptr(), std::ptr::null_mut(), SND_ASYNC | SND_FILENAME | SND_NODEFAULT) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn homes_have_their_own_windows() {
        let a = name_for(&Paths::at(Path::new("C:\\a")));
        assert_eq!(a, name_for(&Paths::at(Path::new("C:\\A"))));
        assert_ne!(a, name_for(&Paths::at(Path::new("C:\\b"))));
    }

    #[test]
    fn windows_has_fonts() {
        assert!(installed_fonts().iter().any(|f| f == "Arial"));
    }
}
