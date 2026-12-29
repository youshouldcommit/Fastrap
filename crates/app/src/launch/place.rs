//! Where the launch window goes and what Windows does with it.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::ffi::c_void;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::{
    ClientToScreen, CreateRoundRectRgn, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
    SetWindowRgn,
};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows_sys::Win32::UI::Shell::{DefSubclassProc, QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState, SetWindowSubclass};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FLASHW_TIMERNOFG, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GWL_STYLE, GetClassNameW, GetCursorPos, GetForegroundWindow,
    GetShellWindow, GetWindowLongW, GetWindowRect, HWND_TOPMOST, STYLESTRUCT, SWP_FRAMECHANGED, SWP_NOACTIVATE,
    SWP_NOZORDER, SetWindowLongW, SetWindowPos, WM_NCACTIVATE, WM_NCPAINT, WM_SETICON, WM_SETTEXT, WM_STYLECHANGING, WS_CAPTION,
    WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
};

/// Space between a corner or edge of the screen and the window, in logical pixels.
const MARGIN: f32 = 24.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy)]
pub struct Monitor {
    pub full: Area,
    /// The screen without the taskbar.
    pub work: Area,
    pub scale: f32,
}

impl From<RECT> for Area {
    fn from(r: RECT) -> Self {
        Area { x: r.left, y: r.top, width: r.right - r.left, height: r.bottom - r.top }
    }
}

fn info(monitor: *mut c_void) -> Option<MONITORINFO> {
    // SAFETY: the structure is zeroed and has its size set.
    unsafe {
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        (GetMonitorInfoW(monitor, &mut info) != 0).then_some(info)
    }
}

/// The monitor the mouse is on.
pub fn mouse_monitor() -> Monitor {
    let mut point = POINT { x: 0, y: 0 };
    let (mut dpi_x, mut dpi_y) = (96, 96);
    // SAFETY: plain queries with valid out pointers.
    let monitor = unsafe {
        GetCursorPos(&mut point);
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        monitor
    };
    let fallback = Area { x: 0, y: 0, width: 1920, height: 1080 };
    let (full, work) = info(monitor).map_or((fallback, fallback), |i| (i.rcMonitor.into(), i.rcWork.into()));
    Monitor { full, work, scale: dpi_x.max(96) as f32 / 96.0 }
}

/// The window's place in physical pixels. `size` is logical; `None` covers the whole screen.
pub fn rect(monitor: &Monitor, place: &str, size: Option<(f32, f32)>) -> Area {
    let Some((width, height)) = size else { return monitor.full };
    let work = monitor.work;
    let px = |logical: f32| (logical * monitor.scale).round() as i32;
    let (width, height, margin) = (px(width).min(work.width), px(height).min(work.height), px(MARGIN));
    let middle = work.x + (work.width - width) / 2;
    let (left, right) = (work.x + margin, work.x + work.width - width - margin);
    let (top, bottom) = (work.y + margin, work.y + work.height - height - margin);
    let (x, y) = match place {
        "top" => (middle, top),
        "bottom" => (middle, bottom),
        "bottom-left" => (left, bottom),
        "bottom-right" => (right, bottom),
        _ => (middle, work.y + (work.height - height) / 2),
    };
    Area { x, y, width, height }
}

/// Whether a game or video has the whole screen right now. Taking the keyboard from it
/// would minimise it or interrupt play.
pub fn fullscreen_in_front() -> bool {
    let mut state = 0;
    // SAFETY: every call only reads, and fails harmlessly on a window that has gone.
    unsafe {
        if SHQueryUserNotificationState(&mut state) >= 0 && state == QUNS_RUNNING_D3D_FULL_SCREEN {
            return true;
        }
        let front = GetForegroundWindow();
        if front.is_null() || front == GetShellWindow() {
            return false;
        }
        let mut class = [0u16; 32];
        let length = GetClassNameW(front, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let class = String::from_utf16_lossy(class.get(..length).unwrap_or_default());
        // The desktop itself is as large as the screen.
        if class == "Progman" || class == "WorkerW" {
            return false;
        }
        let mut window: RECT = std::mem::zeroed();
        let Some(screen) = info(MonitorFromWindow(front, MONITOR_DEFAULTTONEAREST)) else { return false };
        let full = screen.rcMonitor;
        GetWindowRect(front, &mut window) != 0
            && window.left <= full.left
            && window.top <= full.top
            && window.right >= full.right
            && window.bottom >= full.bottom
            && GetWindowLongW(front, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION
    }
}

pub fn handle(window: &slint::Window) -> Option<HWND> {
    match window.window_handle().window_handle().ok()?.as_raw() {
        RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
        _ => None,
    }
}

/// Everything that gives a window a title bar or an edge.
const FRAME: u32 = WS_CAPTION | WS_THICKFRAME | WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;

/// Takes the title bar away for good. winit only hides it, and for a window with a shape of its
/// own Windows then paints the old gray one over it when the focus or the title changes.
fn remove_frame(window: HWND) {
    // SAFETY: calls on our own window, from its own thread; `keep_frameless` needs no data.
    unsafe {
        SetWindowSubclass(window, Some(keep_frameless), 1, 0);
        // Passes through `keep_frameless`, which takes the frame out.
        SetWindowLongW(window, GWL_STYLE, GetWindowLongW(window, GWL_STYLE));
    }
}

unsafe extern "system" fn keep_frameless(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    // SAFETY: for this message and `GWL_STYLE`, `lparam` points at the styles about to be set.
    unsafe {
        match message {
            WM_STYLECHANGING if wparam as i32 == GWL_STYLE => {
                (*(lparam as *mut STYLESTRUCT)).styleNew &= !FRAME;
                0
            }
            // Even without a frame, Windows paints a title strip at these.
            WM_NCPAINT => 0,
            WM_NCACTIVATE => DefSubclassProc(window, message, wparam, -1),
            WM_SETTEXT | WM_SETICON => {
                // It has no way to say "do not paint", but it leaves a hidden window alone.
                let style = GetWindowLongW(window, GWL_STYLE);
                if style as u32 & WS_VISIBLE == 0 {
                    return DefSubclassProc(window, message, wparam, lparam);
                }
                SetWindowLongW(window, GWL_STYLE, (style as u32 & !WS_VISIBLE) as i32);
                let answer = DefSubclassProc(window, message, wparam, lparam);
                SetWindowLongW(window, GWL_STYLE, style);
                answer
            }
            _ => DefSubclassProc(window, message, wparam, lparam),
        }
    }
}

/// Puts the window in its place and cuts its corners round. The software renderer has
/// no see-through pixels, so the shape of the window does it. Never takes the focus.
pub fn apply(window: HWND, area: Area, radius: f32, on_top: bool) {
    remove_frame(window);
    let (after, order) = if on_top { (HWND_TOPMOST, 0) } else { (std::ptr::null_mut(), SWP_NOZORDER) };
    // SAFETY: calls on our own window; the region belongs to Windows once it is set.
    unsafe {
        // Windows 11 would otherwise add its own rounding and outline on top of ours.
        let square: i32 = 1;
        let no_border: u32 = 0xFFFF_FFFE;
        DwmSetWindowAttribute(window, DWMWA_WINDOW_CORNER_PREFERENCE as u32, (&raw const square).cast(), 4);
        DwmSetWindowAttribute(window, DWMWA_BORDER_COLOR as u32, (&raw const no_border).cast(), 4);
        SetWindowPos(window, after, area.x, area.y, area.width, area.height, SWP_NOACTIVATE | SWP_FRAMECHANGED | order);
        let corner = (radius * 2.0).round() as i32;
        let region = if corner > 0 {
            let mut client = POINT { x: 0, y: 0 };
            let mut outer: RECT = std::mem::zeroed();
            ClientToScreen(window, &mut client);
            GetWindowRect(window, &mut outer);
            let (x, y) = (client.x - outer.left, client.y - outer.top);
            CreateRoundRectRgn(x, y, x + area.width + 1, y + area.height + 1, corner, corner)
        } else {
            std::ptr::null_mut()
        };
        SetWindowRgn(window, region, 1);
    }
}

/// Blinks the taskbar button until the window is looked at.
pub fn flash(window: HWND) {
    let info = FLASHWINFO { cbSize: size_of::<FLASHWINFO>() as u32, hwnd: window, dwFlags: FLASHW_TRAY | FLASHW_TIMERNOFG, uCount: 0, dwTimeout: 0 };
    // SAFETY: the structure is filled in and sized.
    unsafe { FlashWindowEx(&info) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, WS_OVERLAPPEDWINDOW};

    #[test]
    fn the_frame_never_comes_back() {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let null = std::ptr::null_mut();
        // SAFETY: a hidden window of our own, destroyed at the end.
        unsafe {
            let window = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, null, null, null, std::ptr::null());
            apply(window, Area { x: 10, y: 10, width: 420, height: 260 }, 12.0, false);
            let framed = || GetWindowLongW(window, GWL_STYLE) as u32 & FRAME;
            assert_eq!(framed(), 0);
            // winit sets all styles again whenever one of them changes.
            SetWindowLongW(window, GWL_STYLE, WS_OVERLAPPEDWINDOW as i32);
            assert_eq!(framed(), 0);
            DestroyWindow(window);
        }
    }

    #[test]
    fn places_keep_to_the_work_area() {
        let monitor = Monitor {
            full: Area { x: -2560, y: 0, width: 2560, height: 1440 },
            work: Area { x: -2560, y: 0, width: 2560, height: 1380 },
            scale: 1.5,
        };
        let size = Some((420.0, 260.0));
        assert_eq!(rect(&monitor, "center", size), Area { x: -1595, y: 495, width: 630, height: 390 });
        assert_eq!(rect(&monitor, "bottom-right", size), Area { x: -666, y: 954, width: 630, height: 390 });
        assert_eq!(rect(&monitor, "bottom-left", size).x, -2524);
        assert_eq!(rect(&monitor, "top", size).y, 36);
        assert_eq!(rect(&monitor, "bottom", size), Area { x: -1595, y: 954, width: 630, height: 390 });
        assert_eq!(rect(&monitor, "center", None), monitor.full);
        assert_eq!(rect(&monitor, "nonsense", Some((9999.0, 9999.0))), monitor.work);
    }
}
