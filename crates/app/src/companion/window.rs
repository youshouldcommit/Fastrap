//! Roblox's window: title, icon, borderless, size and screen. Roblox puts some of these
//! back while it loads, so they are applied again, but never against what the player does.

use super::{Signal, signal};
use fastrap_core::config::Setup;
use fastrap_core::cursor::parse_color;
use fastrap_core::system::{self, Icons};
use fastrap_core::log;
use fastrap_core::theme::Logo;
use std::path::PathBuf;
use std::ptr::null_mut;
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
use windows_sys::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DWMWCP_ROUND, DWMWCP_ROUNDSMALL,
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::core::BOOL;

const CHECK: Duration = Duration::from_secs(2);
/// While Roblox loads it restores its own placement.
const LOADING: Duration = Duration::from_secs(10);
/// And its own title bar, for a little longer.
const SETTLING: Duration = Duration::from_secs(30);

pub fn wanted(setup: &Setup) -> bool {
    stays(setup) || !frame(setup).is_empty() || size(&setup.window_size).is_some() || setup.monitor > 0
}

/// Whether the changes only last while someone watches over them. An icon belongs to the
/// program that loaded it, and Roblox puts its title and title bar back.
pub fn stays(setup: &Setup) -> bool {
    !setup.window_title.is_empty() || icon(setup).is_some() || setup.borderless
}

/// The file with the picture of the window. Fastrap's own sign comes with its logo.
fn icon(setup: &Setup) -> Option<PathBuf> {
    let own = || std::env::current_exe().ok().filter(|_| setup.logo == Logo::Fastrap);
    setup.window_icon.clone().or_else(own)
}

/// What Windows is asked to draw around Roblox: an attribute of the window and its value.
fn frame(setup: &Setup) -> Vec<(i32, u32)> {
    let mut all = Vec::new();
    if setup.borderless {
        return all;
    }
    if setup.title_bar {
        for (what, color) in [(DWMWA_CAPTION_COLOR, &setup.title_color), (DWMWA_TEXT_COLOR, &setup.title_text), (DWMWA_BORDER_COLOR, &setup.title_border)] {
            all.extend(parse_color(color).map(|[r, g, b, _]| (what, u32::from_le_bytes([r, g, b, 0]))));
        }
    }
    let corners = match setup.corners.as_str() {
        "square" => Some(DWMWCP_DONOTROUND),
        "small" => Some(DWMWCP_ROUNDSMALL),
        "round" => Some(DWMWCP_ROUND),
        _ => None,
    };
    all.extend(corners.map(|c| (DWMWA_WINDOW_CORNER_PREFERENCE, c as u32)));
    all
}

/// `1600x900`, within what a screen could hold.
fn size(text: &str) -> Option<(i32, i32)> {
    let (width, height) = text.trim().split_once(['x', 'X'])?;
    let side = |s: &str| s.trim().parse::<i32>().ok().filter(|n| (200..=16_000).contains(n));
    Some((side(width)?, side(height)?))
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Area {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
}

impl From<RECT> for Area {
    fn from(r: RECT) -> Self {
        Area { left: r.left, top: r.top, width: r.right - r.left, height: r.bottom - r.top }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Screen {
    whole: Area,
    work: Area,
    primary: bool,
}

fn screen_at(monitor: HMONITOR) -> Option<Screen> {
    // SAFETY: the structure is zeroed and has its size set.
    unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        (GetMonitorInfoW(monitor, &mut info) != 0).then(|| Screen {
            whole: info.rcMonitor.into(),
            work: info.rcWork.into(),
            primary: info.dwFlags & 1 != 0,
        })
    }
}

unsafe extern "system" fn collect(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the list `screens` passed in and still borrows.
    let screens = unsafe { &mut *(data as *mut Vec<Screen>) };
    screens.extend(screen_at(monitor));
    1
}

/// The main screen first, then from left to right.
fn screens() -> Vec<Screen> {
    let mut screens: Vec<Screen> = Vec::new();
    // SAFETY: the callback only runs during this call.
    unsafe { EnumDisplayMonitors(null_mut(), std::ptr::null(), Some(collect), &mut screens as *mut _ as LPARAM) };
    screens.sort_by_key(|s| (!s.primary, s.whole.left, s.whole.top));
    screens
}

/// Prefer the primary display when the game is elsewhere. A window can span
/// displays, so excluding just its nearest monitor can still cover the game.
fn separate(screens: &[Screen], game: Area) -> Option<Area> {
    screens.iter().find(|screen| {
        let area = screen.whole;
        screen.work.width > 0 && screen.work.height > 0 && (
            area.left >= game.left + game.width || game.left >= area.left + area.width ||
            area.top >= game.top + game.height || game.top >= area.top + area.height
        )
    }).map(|screen| screen.work)
}

pub(crate) fn other_screen(game: RECT) -> Option<RECT> {
    let area = separate(&screens(), game.into())?;
    Some(RECT { left: area.left, top: area.top, right: area.left + area.width, bottom: area.top + area.height })
}

fn area(window: HWND) -> Area {
    // SAFETY: fills the structure, or leaves it empty for a window that has gone.
    unsafe {
        let mut rect: RECT = std::mem::zeroed();
        GetWindowRect(window, &mut rect);
        rect.into()
    }
}

fn move_to(window: HWND, to: Area) {
    // SAFETY: fails harmlessly on a window that has gone.
    unsafe { SetWindowPos(window, null_mut(), to.left, to.top, to.width, to.height, SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE) };
}

fn has_title_bar(window: HWND) -> bool {
    // SAFETY: only reads.
    unsafe { GetWindowLongW(window, GWL_STYLE) as u32 & WS_CAPTION == WS_CAPTION }
}

/// Whether the handle still belongs to that process. A finished process has no windows.
pub fn belongs(window: isize, pid: u32) -> bool {
    let mut owner = 0;
    // SAFETY: only reads; a stale handle gives 0.
    unsafe { GetWindowThreadProcessId(window as HWND, &mut owner) != 0 && owner == pid }
}

struct Hook(HWINEVENTHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: the hook came from SetWinEventHook on this thread.
        unsafe { UnhookWinEvent(self.0) };
    }
}

unsafe extern "system" fn renamed(_: HWINEVENTHOOK, _: u32, window: HWND, object: i32, _: i32, _: u32, _: u32) {
    if object == OBJID_WINDOW && !window.is_null() {
        signal(Signal::Renamed(window as isize));
    }
}

pub struct Keeper {
    setup: Setup,
    icons: Option<Icons>,
    pid: u32,
    window: Option<isize>,
    /// Whether the changes have been made to that window yet.
    changed: bool,
    attached: Instant,
    checked: Instant,
    /// Where the window was before it was placed, and where it was put.
    placed: Option<(Area, Area)>,
    /// Where the window went when its title bar was taken away.
    bare: Area,
    hook: Option<Hook>,
}

impl Keeper {
    pub fn new(setup: Setup, pid: u32) -> Self {
        let icons = icon(&setup).and_then(|path| Icons::load(&path).map_err(log::line).ok());
        let now = Instant::now();
        let nowhere = Area { left: 0, top: 0, width: 0, height: 0 };
        Self { setup, icons, pid, window: None, changed: false, attached: now, checked: now, placed: None, bare: nowhere, hook: None }
    }

    /// Follows another Roblox process from the start.
    pub fn follow(&mut self, pid: u32) {
        (self.pid, self.window, self.changed, self.placed, self.hook) = (pid, None, false, None, None);
    }

    pub fn window(&self) -> Option<isize> {
        self.window
    }

    /// Whether there is nothing left that needs this to go on.
    pub fn finished(&self, now: Instant) -> bool {
        !stays(&self.setup) && (!wanted(&self.setup) || (self.changed && now.duration_since(self.attached) >= LOADING))
    }

    pub fn tick(&mut self, now: Instant) {
        // A splash screen is hidden or destroyed once the real window is up.
        // SAFETY: only reads.
        if self.window.is_some_and(|w| !belongs(w, self.pid) || unsafe { IsWindowVisible(w as HWND) } == 0) {
            (self.window, self.changed, self.placed, self.hook) = (None, false, None, None);
        }
        let Some(window) = self.window.or_else(|| system::wait_for_window(self.pid, Duration::ZERO)) else { return };
        self.window = Some(window);
        // A window that has stopped answering would hold this up too.
        // SAFETY: only reads.
        if unsafe { IsHungAppWindow(window as HWND) } != 0 {
            return;
        }
        if !self.changed {
            self.attach(window, now);
        } else if now.duration_since(self.checked) >= CHECK {
            self.keep(now);
        }
    }

    fn attach(&mut self, window: isize, now: Instant) {
        let handle = window as HWND;
        // A minimized window has no real place yet; try again when the player brings it up.
        // SAFETY: only reads.
        if wanted(&self.setup) && unsafe { IsIconic(handle) } != 0 {
            return;
        }
        (self.window, self.changed, self.attached, self.checked) = (Some(window), true, now, now);
        self.name(window);
        if let Some(icons) = &self.icons {
            icons.put_on(window);
        }
        self.dress(handle);
        self.place(handle);
        if self.setup.borderless {
            self.strip(handle);
        }
        if !self.setup.window_title.is_empty() {
            // SAFETY: an out-of-context hook for one process; the callback outlives the program.
            let hook = unsafe {
                SetWinEventHook(EVENT_OBJECT_NAMECHANGE, EVENT_OBJECT_NAMECHANGE, null_mut(), Some(renamed), self.pid, 0, WINEVENT_OUTOFCONTEXT)
            };
            self.hook = (!hook.is_null()).then(|| Hook(hook));
        }
    }

    /// Windows 10 does not know these and says no, which changes nothing.
    fn dress(&self, window: HWND) {
        for (what, value) in frame(&self.setup) {
            // SAFETY: the value is four bytes, as every one of these attributes wants.
            unsafe { DwmSetWindowAttribute(window, what as u32, (&raw const value).cast(), size_of::<u32>() as u32) };
        }
    }

    fn name(&self, window: isize) {
        let title = &self.setup.window_title;
        if title.is_empty() {
            return;
        }
        let mut current = [0u16; 256];
        // SAFETY: the buffer's length is passed along.
        let length = unsafe { GetWindowTextW(window as HWND, current.as_mut_ptr(), current.len() as i32) };
        if current.iter().take(length.max(0) as usize).copied().ne(title.encode_utf16().take(current.len() - 1)) {
            system::set_window_title(window, title);
        }
    }

    pub fn renamed(&self, window: isize) {
        if self.window == Some(window) {
            self.name(window);
        }
    }

    fn strip(&mut self, window: HWND) {
        // SAFETY: only reads.
        let Some(screen) = screen_at(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) }) else { return };
        system::make_borderless(window as isize);
        self.bare = screen.whole;
    }

    /// Moves to the chosen screen and gives the chosen size.
    fn place(&mut self, window: HWND) {
        let size = size(&self.setup.window_size).filter(|_| !self.setup.borderless);
        let screens = screens();
        let chosen = (self.setup.monitor as usize).checked_sub(1).and_then(|n| screens.get(n)).copied();
        // SAFETY: only reads.
        let here = screen_at(unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) });
        let (Some(here), true) = (here, size.is_some() || chosen.is_some()) else { return };
        let screen = chosen.unwrap_or(here);
        let before = area(window);
        let fullscreen = !has_title_bar(window) && before.width >= here.whole.width && before.height >= here.whole.height;
        if fullscreen {
            if screen != here {
                move_to(window, Area { height: screen.whole.height + (before.height - here.whole.height), ..screen.whole });
            }
            return;
        }
        // SAFETY: reads state and restores a maximized window before it is moved.
        let maximized = unsafe { IsZoomed(window) != 0 };
        if size.is_none() && screen == here {
            return;
        }
        if maximized {
            // SAFETY: as above.
            unsafe { ShowWindow(window, SW_RESTORE) };
        }
        let current = area(window);
        let (width, height) = match size {
            // The chosen size is the game's picture; the frame comes on top.
            Some((width, height)) => {
                // SAFETY: fills the structure.
                let mut inside: RECT = unsafe { std::mem::zeroed() };
                // SAFETY: as above.
                unsafe { GetClientRect(window, &mut inside) };
                (width + current.width - inside.right, height + current.height - inside.bottom)
            }
            None => (current.width, current.height),
        };
        // Centred, but never with the title bar or left edge off the screen.
        let to = Area {
            left: screen.work.left + ((screen.work.width - width) / 2).max(0),
            top: screen.work.top + ((screen.work.height - height) / 2).max(0),
            width,
            height,
        };
        move_to(window, to);
        if maximized && size.is_none() {
            // SAFETY: as above.
            unsafe { ShowWindow(window, SW_MAXIMIZE) };
        }
        self.placed = Some((current, area(window)));
    }

    /// Puts back what Roblox undid.
    fn keep(&mut self, now: Instant) {
        let Some(window) = self.window else { return };
        self.checked = now;
        let handle = window as HWND;
        self.name(window);
        if let Some(icons) = self.icons.as_ref().filter(|i| !i.shown_on(window)) {
            icons.put_on(window);
        }
        // SAFETY: only reads.
        if unsafe { IsIconic(handle) } != 0 {
            return;
        }
        let age = now.duration_since(self.attached);
        if age < SETTLING {
            self.dress(handle);
        }
        // Exactly where it was before is Roblox restoring it, not the player moving it.
        if let Some((before, after)) = self.placed.filter(|_| age < LOADING)
            && area(handle) == before
        {
            move_to(handle, after);
        }
        // Later, a title bar on a window that has not moved is still Roblox's doing; one on a
        // smaller window is the player leaving fullscreen.
        if self.setup.borderless && has_title_bar(handle) && (age < SETTLING || area(handle) == self.bare) {
            self.strip(handle);
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn second_screen_uses_only_unused_work_areas() {
        let main = Area { left: 0, top: 0, width: 2560, height: 1440 };
        let side = Area { left: -1080, top: -400, width: 1080, height: 1920 };
        let work = Area { height: 1880, ..side };
        let primary = Screen { whole: main, work: main, primary: true };
        let portrait = Screen { whole: side, work, primary: false };
        assert_eq!(separate(&[primary], main), None);
        assert_eq!(separate(&[primary, primary], main), None);
        assert_eq!(separate(&[primary, portrait], main), Some(work));
        assert_eq!(separate(&[primary, portrait], side), Some(main));
        assert_eq!(separate(&[primary, portrait], Area { left: -1, ..main }), None);
        let above = Area { top: -1440, ..main };
        assert_eq!(separate(&[primary, Screen { whole: above, work: above, primary: false }], main), Some(above));
    }

    /// A window of our own that is never shown.
    pub struct Own(pub HWND);

    impl Own {
        pub fn new() -> Self {
            let class: Vec<u16> = "Fastrap.TestWindow\0".encode_utf16().collect();
            // SAFETY: a plain hidden window owned by this thread, destroyed on drop; registering
            // the class twice fails harmlessly.
            let window = unsafe {
                let wanted = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), lpszClassName: class.as_ptr(), ..std::mem::zeroed() };
                RegisterClassW(&wanted);
                CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_OVERLAPPEDWINDOW, 40, 40, 640, 480, null_mut(), null_mut(), null_mut(), std::ptr::null())
            };
            assert!(!window.is_null());
            Own(window)
        }

        fn title(&self) -> String {
            let mut text = [0u16; 64];
            // SAFETY: the buffer's length is passed along.
            let length = unsafe { GetWindowTextW(self.0, text.as_mut_ptr(), text.len() as i32) };
            String::from_utf16_lossy(&text[..length as usize])
        }

        fn inside(&self) -> (i32, i32) {
            // SAFETY: fills the structure.
            unsafe {
                let mut rect: RECT = std::mem::zeroed();
                GetClientRect(self.0, &mut rect);
                (rect.right, rect.bottom)
            }
        }

        fn frame_again(&self) {
            // SAFETY: gives our own window its title bar back.
            unsafe { SetWindowLongW(self.0, GWL_STYLE, WS_OVERLAPPEDWINDOW as i32) };
        }
    }

    impl Drop for Own {
        fn drop(&mut self) {
            // SAFETY: our window.
            unsafe { DestroyWindow(self.0) };
        }
    }

    fn keeper(setup: Setup) -> Keeper {
        Keeper::new(setup, std::process::id())
    }

    #[test]
    fn what_needs_watching() {
        let title = Setup { window_title: "A".into(), ..Default::default() };
        let icon = Setup { window_icon: Some(PathBuf::from("a.ico")), ..Default::default() };
        let size_only = Setup { window_size: "800x600".into(), monitor: 2, ..Default::default() };
        assert!(wanted(&title) && stays(&title) && stays(&icon) && stays(&Setup { borderless: true, ..Default::default() }));
        assert!(wanted(&size_only) && !stays(&size_only));
        let colored = Setup { title_bar: true, title_color: "#102030".into(), corners: "square".into(), ..Default::default() };
        assert_eq!(frame(&colored)[0], (DWMWA_CAPTION_COLOR, 0x0030_2010));
        assert!(wanted(&colored) && !stays(&colored) && frame(&colored).len() == 4);
        assert!(frame(&Setup { borderless: true, ..colored }).is_empty(), "nothing to color without a title bar");
        assert!(!wanted(&Setup::default()) && !wanted(&Setup { window_size: "big".into(), ..Default::default() }));
        assert_eq!(size(" 1600 X 900 "), Some((1600, 900)));
        for bad in ["", "1600", "0x900", "-5x900", "99999x900", "axb"] {
            assert_eq!(size(bad), None, "{bad}");
        }
    }

    #[test]
    fn title_and_icon_are_put_back() {
        let dir = tempfile::tempdir().unwrap();
        let icon = dir.path().join("i.png");
        image::RgbaImage::from_pixel(32, 32, image::Rgba([1, 200, 1, 255])).save(&icon).unwrap();
        let own = Own::new();
        let mut keeper = keeper(Setup { window_title: "Mine".into(), window_icon: Some(icon), ..Default::default() });
        let start = Instant::now();
        keeper.attach(own.0 as isize, start);
        assert_eq!(own.title(), "Mine");
        assert!(keeper.icons.as_ref().unwrap().shown_on(own.0 as isize));

        super::super::signals();
        system::set_window_title(own.0 as isize, "Roblox");
        // The hook's news arrives with the thread's messages.
        let heard = (0..100).any(|_| {
            super::super::pump();
            std::thread::sleep(Duration::from_millis(10));
            super::super::signals().contains(&Signal::Renamed(own.0 as isize))
        });
        assert!(heard, "no name change event");
        keeper.renamed(own.0 as isize);
        assert_eq!(own.title(), "Mine");

        // SAFETY: takes the icon off our own window.
        unsafe { SendMessageW(own.0, WM_SETICON, ICON_BIG as usize, 0) };
        system::set_window_title(own.0 as isize, "Roblox");
        keeper.keep(start + CHECK);
        assert_eq!(own.title(), "Mine");
        assert!(keeper.icons.as_ref().unwrap().shown_on(own.0 as isize));
        assert!(!keeper.finished(start + SETTLING));
    }

    #[test]
    fn size_is_kept_while_loading_and_the_player_may_move_it() {
        let own = Own::new();
        let mut keeper = keeper(Setup { window_size: "800x600".into(), monitor: 1, ..Default::default() });
        let start = Instant::now();
        keeper.attach(own.0 as isize, start);
        assert_eq!(own.inside(), (800, 600));
        let (before, after) = keeper.placed.unwrap();
        let primary = screens()[0];
        assert!(primary.primary && after.left >= primary.work.left && after.top >= primary.work.top);

        move_to(own.0, before);
        keeper.keep(start + CHECK);
        assert_eq!(area(own.0), after, "Roblox restoring itself is undone");
        let moved = Area { left: after.left + 7, ..after };
        move_to(own.0, moved);
        keeper.keep(start + CHECK * 2);
        assert_eq!(area(own.0), moved, "the player moving it is left alone");
        move_to(own.0, before);
        keeper.keep(start + LOADING + CHECK);
        assert_eq!(area(own.0), before);
        assert!(keeper.finished(start + LOADING));
    }

    #[test]
    fn borderless_is_restored_but_not_against_the_player() {
        let own = Own::new();
        let mut keeper = keeper(Setup { borderless: true, window_size: "800x600".into(), ..Default::default() });
        let start = Instant::now();
        keeper.attach(own.0 as isize, start);
        // make_borderless moves the window without waiting.
        super::super::pump();
        assert!(!has_title_bar(own.0) && keeper.placed.is_none());
        assert_eq!(area(own.0), keeper.bare);
        // SAFETY: queries the test window on this thread.
        let monitor = unsafe { MonitorFromWindow(own.0, MONITOR_DEFAULTTONEAREST) };
        assert_eq!(keeper.bare, screen_at(monitor).unwrap().whole);

        own.frame_again();
        keeper.keep(start + SETTLING + CHECK);
        super::super::pump();
        assert!(!has_title_bar(own.0), "same place, so Roblox did it");

        own.frame_again();
        move_to(own.0, Area { left: 10, top: 10, width: 500, height: 400 });
        keeper.keep(start + SETTLING + CHECK * 2);
        assert!(has_title_bar(own.0), "a smaller window is the player's choice");
        keeper.keep(start + CHECK);
        super::super::pump();
        assert!(!has_title_bar(own.0), "while loading it is always restored");
    }

    #[test]
    fn a_window_that_has_gone_is_forgotten() {
        let own = Own::new();
        let handle = own.0 as isize;
        assert!(belongs(handle, std::process::id()) && !belongs(handle, 1));
        let mut keeper = keeper(Setup::default());
        keeper.attach(handle, Instant::now());
        drop(own);
        keeper.tick(Instant::now());
        assert_eq!(keeper.window(), None);
    }
}
