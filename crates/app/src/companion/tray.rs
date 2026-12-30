//! The hidden window that hears from Windows, the icon next to the clock, its menu,
//! notifications and the clipboard.

use super::{Signal, signal, wide};
use fastrap_core::lang::tr;
use fastrap_core::{Context, Result};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, Ordering};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::UI::Shell::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

/// Sent by a newer companion, with its Roblox's process id.
pub const WM_REPLACE: u32 = WM_APP + 1;
const WM_TRAY: u32 = WM_APP + 2;
const CF_UNICODETEXT: u32 = 13;
const ICON_ID: u32 = 1;
/// The icon chosen with the keyboard.
const NIN_KEYSELECT: u32 = NIN_SELECT | 1;

/// Explorer announces with this message that the taskbar is new and every icon is gone.
static TASKBAR: AtomicU32 = AtomicU32::new(0);

unsafe extern "system" fn procedure(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_TRAY => {
            let event = (lparam as u32) & 0xffff;
            if [WM_CONTEXTMENU, NIN_SELECT, NIN_KEYSELECT].contains(&event) {
                let (x, y) = ((wparam & 0xffff) as i16, ((wparam >> 16) & 0xffff) as i16);
                signal(Signal::Menu(x.into(), y.into()));
            }
            0
        }
        WM_REPLACE => {
            // An open menu would keep the new companion waiting.
            // SAFETY: closes a menu of this thread, if there is one.
            unsafe { EndMenu() };
            signal(Signal::Replaced(wparam as u32));
            0
        }
        WM_ENDSESSION if wparam == 0 => 0,
        WM_CLOSE | WM_ENDSESSION => {
            // SAFETY: an open menu would hold up the end; closes one of this thread, if any.
            unsafe { EndMenu() };
            signal(Signal::Close);
            0
        }
        _ if message != 0 && message == TASKBAR.load(Ordering::Relaxed) => {
            signal(Signal::Taskbar);
            0
        }
        // SAFETY: passes on what Windows gave us.
        _ => unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
}

/// A window that is never shown. It must be a top-level one to hear broadcasts.
pub struct Host(pub HWND);

impl Host {
    pub fn new(class: &str) -> Result<Host> {
        let (name, taskbar) = (wide(class), wide("TaskbarCreated"));
        // SAFETY: the class structure and names are valid for the calls; registering twice fails harmlessly.
        unsafe {
            TASKBAR.store(RegisterWindowMessageW(taskbar.as_ptr()), Ordering::Relaxed);
            let instance = GetModuleHandleW(null());
            let wanted = WNDCLASSW { lpfnWndProc: Some(procedure), hInstance: instance, lpszClassName: name.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&wanted);
            let window = CreateWindowExW(0, name.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), instance, null());
            if window.is_null() {
                return Err(std::io::Error::last_os_error()).context("Could not start the companion");
            }
            Ok(Host(window))
        }
    }

    pub fn find(class: &str) -> Option<HWND> {
        let name = wide(class);
        // SAFETY: NUL terminated class name.
        let window = unsafe { FindWindowW(name.as_ptr(), null()) };
        (!window.is_null()).then_some(window)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        // SAFETY: our window.
        unsafe { DestroyWindow(self.0) };
    }
}

/// Copies text into a fixed buffer, cut off if need be.
fn fill(into: &mut [u16], text: &str) {
    let room = into.len().saturating_sub(1);
    let mut units = text.encode_utf16().take(room);
    for slot in into.iter_mut() {
        *slot = units.next().unwrap_or(0);
    }
}

/// The icon next to the clock. Removed when dropped.
pub struct Tray {
    window: HWND,
    icon: HICON,
    tip: String,
}

impl Tray {
    pub fn new(window: HWND, tip: &str) -> Tray {
        // SAFETY: resource 1 is the program's own icon; the shared system icon is the fallback.
        let icon = unsafe {
            let (width, height) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
            let own = LoadImageW(GetModuleHandleW(null()), std::ptr::without_provenance(1), IMAGE_ICON, width, height, LR_SHARED);
            if own.is_null() { LoadIconW(null_mut(), IDI_APPLICATION) } else { own }
        };
        let tray = Tray { window, icon, tip: tip.into() };
        tray.add();
        tray
    }

    fn data(&self) -> NOTIFYICONDATAW {
        // SAFETY: a plain structure for which zero is valid.
        let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        data.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
        data.hWnd = self.window;
        data.uID = ICON_ID;
        data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP;
        data.uCallbackMessage = WM_TRAY;
        data.hIcon = self.icon;
        fill(&mut data.szTip, &self.tip);
        data
    }

    fn tell(&self, what: u32, data: &NOTIFYICONDATAW) -> bool {
        // SAFETY: a filled structure with its size set.
        unsafe { Shell_NotifyIconW(what, data) != 0 }
    }

    /// Also used when the taskbar has been made anew.
    pub fn add(&self) -> bool {
        let mut data = self.data();
        let added = self.tell(NIM_ADD, &data);
        data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
        self.tell(NIM_SETVERSION, &data);
        added
    }

    pub fn set_tip(&mut self, tip: &str) {
        self.tip = tip.into();
        self.tell(NIM_MODIFY, &self.data());
    }

    pub fn notify(&self, title: &str, text: &str) -> bool {
        let mut data = self.data();
        data.uFlags |= NIF_INFO;
        data.dwInfoFlags = NIIF_NONE | NIIF_RESPECT_QUIET_TIME;
        fill(&mut data.szInfoTitle, title);
        fill(&mut data.szInfo, text);
        self.tell(NIM_MODIFY, &data)
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.tell(NIM_DELETE, &self.data());
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    /// Back to the last server.
    Rejoin,
    Location,
    Copy,
    Page,
    /// Starts the game at this place in the list of played games.
    Play(usize),
    Settings,
    Stop,
}

/// What the menu says right now.
#[derive(Debug, Default)]
pub struct Items {
    /// The name of the last game, when the player can go back to it.
    pub rejoin: Option<String>,
    /// The server's location, once known.
    pub location: Option<String>,
    pub in_game: bool,
    /// Whether the server can be linked to.
    pub public: bool,
    /// Names of the games played, newest first.
    pub played: Vec<String>,
}

const LOCATION: usize = 1;
const COPY: usize = 2;
const PAGE: usize = 3;
const SETTINGS: usize = 4;
const STOP: usize = 5;
const REJOIN: usize = 6;
const PLAY: usize = 100;

pub fn choice(id: usize) -> Option<Choice> {
    Some(match id {
        LOCATION => Choice::Location,
        COPY => Choice::Copy,
        PAGE => Choice::Page,
        SETTINGS => Choice::Settings,
        STOP => Choice::Stop,
        REJOIN => Choice::Rejoin,
        n => Choice::Play(n.checked_sub(PLAY)?),
    })
}

/// A native menu, so arrow keys and screen readers work with it.
pub struct Menu(HMENU);

impl Menu {
    fn empty() -> Menu {
        // SAFETY: plain creation; a null menu only makes the later calls fail.
        Menu(unsafe { CreatePopupMenu() })
    }

    fn item(&self, id: usize, text: &str, usable: bool) {
        self.named(id, &tr(text), usable);
    }

    /// A single & would underline the next letter instead of being shown.
    fn named(&self, id: usize, text: &str, usable: bool) {
        let text = wide(text);
        let flags = if usable { MF_STRING } else { MF_STRING | MF_GRAYED };
        // SAFETY: NUL terminated text that Windows copies.
        unsafe { AppendMenuW(self.0, flags, id, text.as_ptr()) };
    }

    fn line(&self) {
        // SAFETY: as above.
        unsafe { AppendMenuW(self.0, MF_SEPARATOR, 0, null()) };
    }

    pub fn new(items: &Items) -> Menu {
        let menu = Menu::empty();
        if let Some(name) = &items.rejoin {
            menu.item(REJOIN, &format!("&Rejoin {}", name.replace('&', "&&")), true);
            menu.line();
        }
        let location = match &items.location {
            Some(place) => format!("Server: {}", place.replace('&', "&&")),
            None => "Look up the server's location".into(),
        };
        menu.item(LOCATION, &location, items.in_game);
        menu.item(COPY, "&Copy a link to this server", items.public);
        menu.item(PAGE, "&Open the game's page", items.in_game);
        let played = Menu::empty();
        for (n, name) in items.played.iter().enumerate() {
            played.named(PLAY + n, &name.replace('&', "&&"), true);
        }
        if items.played.is_empty() {
            played.item(0, "Nothing played yet", false);
        }
        let title = wide(&tr("&Played games"));
        // SAFETY: the menu takes over the submenu and destroys it with itself.
        unsafe { AppendMenuW(menu.0, MF_POPUP, played.0 as usize, title.as_ptr()) };
        std::mem::forget(played);
        menu.line();
        menu.item(SETTINGS, "&Fastrap settings", true);
        menu.item(STOP, "&Stop following", true);
        menu
    }

    /// Shows the menu and waits for a choice.
    pub fn show(&self, window: HWND, x: i32, y: i32) -> Option<Choice> {
        // SAFETY: our own menu and window. Being in front makes a click elsewhere close the menu.
        unsafe {
            let mut at = POINT { x, y };
            if x == 0 && y == 0 {
                GetCursorPos(&mut at);
            }
            SetForegroundWindow(window);
            let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN;
            let id = TrackPopupMenu(self.0, flags, at.x, at.y, 0, window, null());
            PostMessageW(window, WM_NULL, 0, 0);
            choice(usize::try_from(id).ok().filter(|id| *id != 0)?)
        }
    }
}

impl Drop for Menu {
    fn drop(&mut self) {
        // SAFETY: a menu we created and still own.
        unsafe { DestroyMenu(self.0) };
    }
}

pub fn copy(window: HWND, text: &str) -> Result<()> {
    let units = wide(text);
    let failed = "Could not copy the link. Try again";
    // SAFETY: the memory is sized for the text, written while locked, and handed to the
    // clipboard, which owns it from then on.
    unsafe {
        if OpenClipboard(window) == 0 {
            return Err(failed.into());
        }
        let memory = GlobalAlloc(GMEM_MOVEABLE, units.len() * 2);
        let target = if memory.is_null() { null_mut() } else { GlobalLock(memory) };
        let mut done = false;
        if !target.is_null() {
            std::ptr::copy_nonoverlapping(units.as_ptr(), target.cast::<u16>(), units.len());
            GlobalUnlock(memory);
            done = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, memory).is_null();
        }
        if !done && !memory.is_null() {
            windows_sys::Win32::Foundation::GlobalFree(memory);
        }
        CloseClipboard();
        if done { Ok(()) } else { Err(failed.into()) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(menu: HMENU) -> Vec<(String, bool)> {
        // SAFETY: reads our own menu; the buffer's length is passed along.
        unsafe {
            (0..GetMenuItemCount(menu))
                .map(|n| {
                    let mut text = [0u16; 128];
                    let length = GetMenuStringW(menu, n as u32, text.as_mut_ptr(), 128, MF_BYPOSITION);
                    let grayed = GetMenuState(menu, n as u32, MF_BYPOSITION) & MF_GRAYED != 0;
                    (String::from_utf16_lossy(&text[..length as usize]), !grayed)
                })
                .collect()
        }
    }

    #[test]
    fn the_menu_offers_what_is_possible() {
        let nothing = Menu::new(&Items::default());
        let items = read(nothing.0);
        assert_eq!(items[1], ("&Copy a link to this server".into(), false));
        assert_eq!(items[3], ("&Played games".into(), true));
        // SAFETY: reads the submenu of our menu.
        assert_eq!(read(unsafe { GetSubMenu(nothing.0, 3) }), [("Nothing played yet".to_string(), false)]);
        assert_eq!(items.last().unwrap(), &("&Stop following".to_string(), true));

        let playing = Items { location: Some("Paris, FR".into()), in_game: true, public: true, played: vec!["Tom & Jerry".into()], ..Default::default() };
        let menu = Menu::new(&playing);
        let items = read(menu.0);
        assert_eq!(items[0], ("Server: Paris, FR".into(), true));
        assert!(items[1].1 && items[2].1);
        // SAFETY: as above.
        assert_eq!(read(unsafe { GetSubMenu(menu.0, 3) }), [("Tom && Jerry".to_string(), true)]);
        let left = Menu::new(&Items { rejoin: Some("Tom & Jerry".into()), ..Default::default() });
        assert_eq!(read(left.0)[0], ("&Rejoin Tom && Jerry".into(), true));
        assert_eq!(choice(REJOIN), Some(Choice::Rejoin));
        assert_eq!(choice(PLAY), Some(Choice::Play(0)));
        assert_eq!(choice(STOP), Some(Choice::Stop));
        assert_eq!(choice(50), None);
    }

    #[test]
    fn the_window_hears_explorer_a_newer_companion_and_the_icon() {
        let class = format!("Fastrap.Test.{}", std::process::id());
        let host = Host::new(&class).unwrap();
        assert_eq!(Host::find(&class), Some(host.0));
        crate::companion::signals();
        // SAFETY: messages to our own window, handled on this thread.
        unsafe {
            SendMessageW(host.0, TASKBAR.load(Ordering::Relaxed), 0, 0);
            SendMessageW(host.0, WM_REPLACE, 42, 0);
            SendMessageW(host.0, WM_TRAY, (7 << 16) | 5, NIN_KEYSELECT as isize);
            SendMessageW(host.0, WM_TRAY, 0, WM_MOUSEMOVE as isize);
        }
        assert_eq!(crate::companion::signals(), [Signal::Taskbar, Signal::Replaced(42), Signal::Menu(5, 7)]);
        drop(host);
        assert_eq!(Host::find(&class), None);
    }

    #[test]
    fn the_icon_is_added_changed_and_added_again() {
        let host = Host::new(&format!("Fastrap.TrayTest.{}", std::process::id())).unwrap();
        let mut tray = Tray::new(host.0, "Fastrap test");
        tray.set_tip(&"é".repeat(400));
        assert_eq!(tray.data().szTip[127], 0);
        // As after Explorer restarting. Without a taskbar, such as on a build server, there
        // is nothing to check.
        tray.tell(NIM_DELETE, &tray.data());
        if tray.add() {
            assert!(tray.tell(NIM_MODIFY, &tray.data()));
        }
    }
}
