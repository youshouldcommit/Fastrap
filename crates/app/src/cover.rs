//! What Fastrap lays over Roblox outside of games: the screen while a game loads, and the
//! color over the menus.
//!
//! A thread with two see-through windows that never take the mouse or the keyboard. Roblox is
//! never opened, changed or read.

pub mod paint;

use fastrap_core::config::Setup;
use fastrap_core::cursor::parse_color;
use fastrap_core::loading::{Loading, Motion, Stage};
use fastrap_core::theme::Wash;
use paint::{Facts, Moment, Painter};
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tiny_skia::IntRect;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GdiFlush, GetMonitorInfoW, HBITMAP, HDC, HGDIOBJ, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
    SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

const FADE_IN: f32 = 0.18;
const FADE_OUT: f32 = 0.35;
/// It goes by then, whatever happens.
const LONGEST: Duration = Duration::from_secs(25);
/// Roblox was asked for a game but never found a server.
const NOTHING: Duration = Duration::from_secs(8);
const IDLE: u32 = 1000;
/// How long the color takes to grow and fade once.
const BREATH: f32 = 8.0;

/// A game being joined.
#[derive(Debug, Clone, Default, PartialEq)]
struct Show {
    facts: Facts,
    stage: Stage,
    /// Counts up, so that a new one starts from the beginning.
    number: u32,
}

#[derive(Default)]
struct State {
    pid: u32,
    show: Option<Show>,
    number: u32,
    /// Roblox shows its menus.
    menus: bool,
    setup: Option<(Loading, Wash)>,
}

struct Shared {
    state: Mutex<State>,
    stop: AtomicBool,
    thread: AtomicU32,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub fn wanted(setup: &Setup) -> bool {
    setup.loading.on() || setup.wash.on
}

pub struct Cover {
    shared: Arc<Shared>,
    runner: Option<JoinHandle<()>>,
}

impl Cover {
    /// `fonts` is the folder of Roblox's own fonts.
    pub fn start(setup: &Setup, fonts: Option<PathBuf>) -> Cover {
        let shared = Arc::new(Shared { state: Mutex::default(), stop: AtomicBool::new(false), thread: AtomicU32::new(0) });
        let (theirs, loading, wash) = (shared.clone(), setup.loading.clone(), setup.wash.clone());
        let runner = std::thread::spawn(move || Runner::new(theirs, loading, wash, fonts).run());
        Cover { shared, runner: Some(runner) }
    }

    fn change(&self, change: impl FnOnce(&mut State)) {
        change(&mut self.shared.state());
        // SAFETY: a message without content to a thread that may not have a queue yet, in
        // which case it looks by itself soon enough.
        unsafe { PostThreadMessageW(self.shared.thread.load(Relaxed), WM_NULL, 0, 0) };
    }

    /// The Roblox to lay things over, and whether it shows its menus.
    pub fn follow(&self, pid: u32, menus: bool) {
        let state = self.shared.state();
        let same = (state.pid, state.menus) == (pid, menus);
        drop(state);
        if !same {
            self.change(|s| (s.pid, s.menus) = (pid, menus));
        }
    }

    pub fn setup(&self, setup: &Setup) {
        self.change(|s| s.setup = Some((setup.loading.clone(), setup.wash.clone())));
    }

    /// A game is being joined. Goes on with the one that is shown when there is one.
    pub fn show(&self, facts: Facts, stage: Stage) {
        self.change(|s| match &mut s.show {
            Some(show) => (show.facts, show.stage) = (facts, stage),
            None => {
                s.number = s.number.wrapping_add(1);
                s.show = Some(Show { facts, stage, number: s.number });
            }
        });
    }

    /// Something more is known about the game that is shown.
    pub fn tell(&self, tell: impl FnOnce(&mut Facts)) {
        if self.shared.state().show.is_some() {
            self.change(|s| if let Some(show) = &mut s.show { tell(&mut show.facts) });
        }
    }

    /// The game is not joined after all.
    pub fn end(&self) {
        if self.shared.state().show.is_some() {
            self.change(|s| s.show = None);
        }
    }

    pub fn showing(&self) -> bool {
        self.shared.state().show.is_some()
    }
}

impl Drop for Cover {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        self.change(|_| ());
        if let Some(runner) = self.runner.take() {
            let _ = runner.join();
        }
    }
}

/// Pixels that Windows can show, kept between frames.
struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    before: HGDIOBJ,
    bits: *mut u8,
    size: (u32, u32),
}

impl Canvas {
    fn new((width, height): (u32, u32)) -> Option<Canvas> {
        // SAFETY: what is made here is given back in `drop`, or here when a part fails.
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            if dc.is_null() {
                return None;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                // Negative for rows from top to bottom.
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() || bits.is_null() {
                DeleteDC(dc);
                return None;
            }
            let before = SelectObject(dc, bitmap);
            Some(Canvas { dc, bitmap, before, bits: bits.cast(), size: (width, height) })
        }
    }

    fn pixels(&mut self) -> &mut [u8] {
        // SAFETY: the bitmap was made with this many pixels of four bytes and lives as long as
        // `self`; nothing is left in GDI's queue for it.
        unsafe {
            GdiFlush();
            std::slice::from_raw_parts_mut(self.bits, self.size.0 as usize * self.size.1 as usize * 4)
        }
    }

    /// `picture` belongs to `part`, which lies inside.
    fn put(&mut self, part: IntRect, picture: &tiny_skia::Pixmap) {
        let all = self.size.0 as usize * 4;
        let (x, row) = (part.x() as usize * 4, part.width() as usize * 4);
        for (to, from) in self.pixels().chunks_exact_mut(all).skip(part.y() as usize).zip(picture.data().chunks_exact(row)) {
            let Some(to) = to.get_mut(x..x + row) else { return };
            for (to, from) in to.as_chunks_mut::<4>().0.iter_mut().zip(from.as_chunks::<4>().0) {
                *to = [from[2], from[1], from[0], from[3]];
            }
        }
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        // SAFETY: made in `new` and given back once.
        unsafe {
            SelectObject(self.dc, self.before);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

struct Sheet {
    #[cfg(test)]
    submitted: std::cell::Cell<bool>,
    window: HWND,
    canvas: Option<Canvas>,
    at: (i32, i32),
    alpha: u8,
    shown: bool,
}

impl Sheet {
    fn new(top: bool) -> Option<Sheet> {
        let class = w!("Fastrap.Cover");
        // SAFETY: registers a class with Windows' own procedure and makes a window of it.
        let window = unsafe {
            let instance = GetModuleHandleW(null());
            let mut all: WNDCLASSW = std::mem::zeroed();
            all.lpfnWndProc = Some(DefWindowProcW);
            all.hInstance = instance;
            all.lpszClassName = class;
            // Fails when it is there already, which is fine.
            RegisterClassW(&all);
            let style = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | if top { WS_EX_TOPMOST } else { 0 };
            CreateWindowExW(style, class, w!("Fastrap"), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), instance, null())
        };
        (!window.is_null()).then_some(Sheet {
            #[cfg(test)]
            submitted: std::cell::Cell::new(false),
            window, canvas: None, at: (0, 0), alpha: 0, shown: false,
        })
    }

    /// Hands Windows what the canvas holds, or only the part that is new.
    fn send(&self, part: Option<IntRect>) {
        let Some(canvas) = &self.canvas else { return };
        let (size, from, at) = (SIZE { cx: canvas.size.0 as i32, cy: canvas.size.1 as i32 }, POINT { x: 0, y: 0 }, POINT { x: self.at.0, y: self.at.1 });
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: self.alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        let dirty = part.map(|p| RECT { left: p.left(), top: p.top(), right: p.right(), bottom: p.bottom() });
        let info = UPDATELAYEREDWINDOWINFO {
            cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32,
            hdcDst: null_mut(),
            pptDst: &at,
            psize: &size,
            hdcSrc: canvas.dc,
            pptSrc: &from,
            crKey: 0,
            pblend: &blend,
            dwFlags: ULW_ALPHA,
            prcDirty: dirty.as_ref().map_or(null(), |d| d),
        };
        // SAFETY: a window of this thread; everything pointed to outlives the call.
        let sent = unsafe { UpdateLayeredWindowIndirect(self.window, &info) } != 0;
        #[cfg(test)]
        self.submitted.set(sent);
        // A compositor outage can affect every animated frame.
        static REPORTED: AtomicBool = AtomicBool::new(false);
        if !sent && !REPORTED.swap(true, Relaxed) {
            fastrap_core::log::line(format!("Could not update the loading screen: {}", std::io::Error::last_os_error()));
        }
    }

    /// Changes how solid it is without sending its pixels again.
    fn fade(&mut self, alpha: u8) {
        if std::mem::replace(&mut self.alpha, alpha) == alpha {
            return;
        }
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: AC_SRC_ALPHA as u8 };
        // SAFETY: a window of this thread; only its opacity is given.
        unsafe { UpdateLayeredWindow(self.window, null_mut(), null(), null(), null_mut(), null(), 0, &blend, ULW_ALPHA) };
    }

    /// Shows it directly in front of `behind`, or in front of everything.
    fn place(&mut self, at: (i32, i32), behind: Option<HWND>) {
        // SAFETY: windows are only asked about their order; the one that moves is ours.
        unsafe {
            let (after, order) = match behind {
                None => (HWND_TOPMOST, 0),
                Some(window) => {
                    let above = GetWindow(window, GW_HWNDPREV);
                    if above == self.window { (null_mut(), SWP_NOZORDER) } else { (above, 0) }
                }
            };
            if self.shown && self.at == at && (order != 0 || behind.is_none()) {
                return;
            }
            (self.at, self.shown) = (at, true);
            SetWindowPos(self.window, after, at.0, at.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER | order);
        }
    }

    fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            // SAFETY: a window of this thread.
            unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }
}

impl Drop for Sheet {
    fn drop(&mut self) {
        // SAFETY: a window of this thread, destroyed once.
        unsafe { DestroyWindow(self.window) };
    }
}

unsafe extern "system" fn something_moved(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    // Being called is what ends the wait; the loop looks for itself.
}

struct Hook(HWINEVENTHOOK);

impl Hook {
    fn new(event: u32, pid: u32) -> Hook {
        // SAFETY: the callback lives as long as the program.
        Hook(unsafe { SetWinEventHook(event, event, null_mut(), Some(something_moved), pid, 0, WINEVENT_OUTOFCONTEXT) })
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the hook came from this thread.
            unsafe { UnhookWinEvent(self.0) };
        }
    }
}

/// The inside of a window on the screen, and how much its corners are rounded.
#[derive(Clone, Copy, PartialEq)]
struct Area {
    at: (i32, i32),
    size: (u32, u32),
    round: f32,
}

fn area(window: HWND) -> Option<Area> {
    // SAFETY: fills plain structures, or leaves them empty for a window that has gone.
    unsafe {
        let mut inside: RECT = std::mem::zeroed();
        let mut at = POINT { x: 0, y: 0 };
        if IsWindowVisible(window) == 0 || IsIconic(window) != 0 || GetClientRect(window, &mut inside) == 0 || ClientToScreen(window, &mut at) == 0 {
            return None;
        }
        let style = GetWindowLongPtrW(window, GWL_STYLE) as u32;
        let framed = IsZoomed(window) == 0 && style & WS_THICKFRAME != 0;
        let round = if framed { 8.0 * GetDpiForWindow(window).max(96) as f32 / 96.0 } else { 0.0 };
        (inside.right > 200 && inside.bottom > 150).then_some(Area { at: (at.x, at.y), size: (inside.right as u32, inside.bottom as u32), round })
    }
}

/// The screen that is up.
struct Running {
    show: Show,
    began: Instant,
    /// When the server answered.
    joined: Option<Instant>,
    /// When it started to fade out, and how solid it was then.
    leaving: Option<(Instant, f32)>,
    painter: Option<Painter>,
    drawn: Option<(Moment, Area)>,
    /// A full repaint (new artwork, window resize or focus) must not restart the bar.
    progress: f32,
    /// When it first could be seen, which is what its movements start from.
    seen: Option<Instant>,
}

impl Running {
    fn target(&self) -> f32 {
        match self.show.stage {
            Stage::Finding => 0.3,
            Stage::Joining => 0.62,
            Stage::Loading => 1.0,
        }
    }
}

struct Runner {
    shared: Arc<Shared>,
    look: Loading,
    wash: Wash,
    fonts: Option<PathBuf>,
    /// The one for the loading screen and the one for the color.
    sheets: (Option<Sheet>, Option<Sheet>),
    running: Option<Running>,
    /// What the color was last drawn for.
    washed: Option<(Wash, Area)>,
    /// Roblox's window, once it was in front.
    window: Option<(HWND, u32)>,
    moves: Option<(Hook, u32)>,
    began: Instant,
    last: Instant,
}

/// The window in front if it belongs to this process.
fn in_front(pid: u32) -> Option<HWND> {
    let mut owner = 0;
    // SAFETY: only reads; there may be no window in front.
    let window = unsafe {
        let window = GetForegroundWindow();
        GetWindowThreadProcessId(window, &mut owner);
        window
    };
    (pid != 0 && owner == pid && !window.is_null()).then_some(window)
}

fn belongs(window: HWND, pid: u32) -> bool {
    let mut owner = 0;
    // SAFETY: only reads.
    unsafe { GetWindowThreadProcessId(window, &mut owner) };
    owner == pid
}

impl Runner {
    fn new(shared: Arc<Shared>, look: Loading, wash: Wash, fonts: Option<PathBuf>) -> Runner {
        let now = Instant::now();
        Runner { shared, look, wash, fonts, sheets: (None, None), running: None, washed: None, window: None, moves: None, began: now, last: now }
    }

    fn run(mut self) {
        // SAFETY: calls about this thread only.
        unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // Makes the message queue, so that waking works from here on.
            let mut message: MSG = std::mem::zeroed();
            PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
            self.shared.thread.store(GetCurrentThreadId(), Relaxed);
        }
        let _front = Hook::new(EVENT_SYSTEM_FOREGROUND, 0);
        while !self.shared.stop.load(Relaxed) {
            let wait = self.look();
            wait_for_messages(wait);
        }
    }

    /// One round. How many milliseconds may pass until the next.
    fn look(&mut self) -> u32 {
        let now = Instant::now();
        let (pid, show, menus, setup) = {
            let mut state = self.shared.state();
            (state.pid, state.show.clone(), state.menus, state.setup.take())
        };
        if let Some((look, wash)) = setup {
            if look != self.look && let Some(running) = &mut self.running {
                running.painter = None;
            }
            (self.look, self.wash) = (look, wash);
        }
        let front = in_front(pid);
        if let Some(window) = front {
            self.window = Some((window, pid));
        }
        self.window = self.window.filter(|(w, p)| *p == pid && belongs(*w, pid));
        let washing = self.wash.on && menus && self.window.is_some();
        if washing != self.moves.as_ref().is_some_and(|(_, p)| *p == pid) {
            self.moves = washing.then(|| (Hook::new(EVENT_OBJECT_LOCATIONCHANGE, pid), pid));
        }
        let color = self.color(washing, front.is_some());
        self.load(show.filter(|_| self.look.on()), front.and_then(area), now).min(color)
    }

    /// The color over the menus.
    fn color(&mut self, on: bool, front: bool) -> u32 {
        let found = self.window.filter(|_| on).and_then(|(window, _)| Some((window, area(window)?)));
        let Some((window, area)) = found else {
            if on {
                self.sheets.1.iter_mut().for_each(Sheet::hide);
            } else {
                (self.sheets.1, self.washed) = (None, None);
            }
            return IDLE;
        };
        if self.sheets.1.is_none() {
            self.sheets.1 = Sheet::new(false);
        }
        let Some(sheet) = &mut self.sheets.1 else { return IDLE };
        if self.washed.as_ref().is_none_or(|(wash, old)| *wash != self.wash || (old.size, old.round) != (area.size, area.round)) {
            if sheet.canvas.as_ref().is_none_or(|c| c.size != area.size) {
                sheet.canvas = Canvas::new(area.size);
            }
            let Some(canvas) = &mut sheet.canvas else { return IDLE };
            gradient(canvas, &self.wash, area.round);
            (sheet.at, sheet.alpha) = (area.at, 255);
            sheet.send(None);
        }
        sheet.place(area.at, Some(window));
        self.washed = Some((self.wash.clone(), area));
        if !self.wash.breathes {
            sheet.fade(255);
            return IDLE;
        }
        let part = (self.began.elapsed().as_secs_f32() / BREATH * std::f32::consts::TAU).sin() * 0.5 + 0.5;
        sheet.fade((255.0 * (0.55 + 0.45 * part)) as u8);
        // Nobody looks at it closely behind another window.
        if front { 60 } else { IDLE }
    }

    /// The screen while a game loads.
    fn load(&mut self, show: Option<Show>, area: Option<Area>, now: Instant) -> u32 {
        match (&mut self.running, show) {
            (Some(running), Some(show)) if running.show.number == show.number => {
                if show.stage == Stage::Loading && running.joined.is_none() {
                    running.joined = Some(now);
                }
                if let (Some(painter), Some(seen)) = (&mut running.painter, running.seen)
                    && painter.tell(&show.facts, now.duration_since(seen).as_secs_f32())
                {
                    running.drawn = None;
                }
                // Something new can be anywhere among the words.
                if running.show.facts != show.facts {
                    running.drawn = None;
                }
                running.show = show;
            }
            (Some(running), None) if running.leaving.is_none() => running.leaving = Some((now, 1.0)),
            (Some(_), None) | (None, None) => {}
            (_, Some(show)) => {
                let joined = (show.stage == Stage::Loading).then_some(now);
                self.running = Some(Running { show, began: now, joined, leaving: None, painter: None, drawn: None, progress: 0.0, seen: None });
            }
        }
        let Some(running) = &mut self.running else {
            self.sheets.0 = None;
            self.last = now;
            return IDLE;
        };
        let stay = Duration::from_secs_f32(self.look.stay.clamp(0.0, 60.0));
        let done = running.joined.is_some_and(|at| now.duration_since(at) >= stay);
        let waited = now.duration_since(running.began);
        if (done || waited >= LONGEST + stay || (waited >= NOTHING && running.show.stage == Stage::Finding)) && running.leaving.is_none() {
            running.leaving = Some((now, 1.0));
            let mut state = self.shared.state();
            if state.show.as_ref().is_some_and(|s| s.number == running.show.number) {
                state.show = None;
            }
        }
        let still = self.look.motion == Motion::None;
        let gone = running.leaving.map(|(at, _)| now.duration_since(at).as_secs_f32() / FADE_OUT);
        if gone.is_some_and(|g| g >= 1.0 || still || running.seen.is_none()) {
            (self.running, self.sheets.0) = (None, None);
            return 0;
        }
        // Another window is in front, so the way to it stays free.
        let Some(area) = area else {
            self.sheets.0.iter_mut().for_each(Sheet::hide);
            running.drawn = None;
            return 100;
        };
        if self.sheets.0.is_none() {
            self.sheets.0 = Sheet::new(true);
        }
        let Some(sheet) = &mut self.sheets.0 else { return IDLE };
        if running.painter.as_ref().is_none_or(|p| p.size() != area.size) {
            sheet.canvas = Canvas::new(area.size);
            running.painter = Painter::new(&self.look, area.size, &running.show.facts, self.fonts.as_deref()).map(|p| p.rounded(area.round));
            running.drawn = None;
        }
        let (Some(painter), Some(canvas)) = (&running.painter, &mut sheet.canvas) else { return IDLE };
        let seen = *running.seen.get_or_insert_with(Instant::now);
        let t = now.saturating_duration_since(seen).as_secs_f32();
        let before = running.drawn.map(|(m, _)| m);
        let passed = now.duration_since(self.last).as_secs_f32().min(0.1);
        self.last = now;
        let from = running.progress;
        // Quick at first and then slower, until the next thing happens.
        let speed = if running.joined.is_some() { 2.2 / stay.as_secs_f32().max(0.3) } else { 1.4 };
        let next = from + (running.target() - from) * (1.0 - (-passed * speed).exp());
        // In whole pixels, or it would be drawn again for nothing.
        let step = area.size.0 as f32;
        let progress = if still { running.target() } else { next.max(from + (0.4 / step)).min(running.target().max(from)) };
        running.progress = progress;
        let moment = Moment { t: if still { Moment::STILL.t } else { t }, progress, stage: running.show.stage };
        let alpha = if still { 1.0 } else { (t / FADE_IN).min(1.0) } * gone.map_or(1.0, |g| (1.0 - g) * (1.0 - g));
        let alpha = (alpha.clamp(0.0, 1.0) * 255.0) as u8;
        match before {
            Some(before) => {
                sheet.fade(alpha);
                for part in painter.changed(before, moment) {
                    if let (Some(picture), Some(canvas)) = (painter.draw(part, moment), &mut sheet.canvas) {
                        canvas.put(part, &picture);
                        sheet.send(Some(part));
                    }
                }
            }
            None => {
                let Some((whole, picture)) = painter.whole().and_then(|w| Some((w, painter.draw(w, moment)?))) else { return IDLE };
                canvas.put(whole, &picture);
                (sheet.at, sheet.alpha) = (area.at, alpha);
                sheet.send(None);
            }
        }
        sheet.place(area.at, None);
        running.drawn = Some((moment, area));
        if still {
            return 100;
        }
        // While things move, every picture of the screen gets a new one.
        // SAFETY: waits for the next picture; fails when there is no compositor.
        if (t < 1.2 || gone.is_some()) && unsafe { DwmFlush() } >= 0 { 0 } else { 16 }
    }
}

/// The color from top to bottom, see-through by the same amount everywhere.
fn gradient(canvas: &mut Canvas, wash: &Wash, round: f32) {
    let (top, bottom) = (parse_color(&wash.top).unwrap_or([0; 4]), parse_color(&wash.bottom).unwrap_or([0; 4]));
    let alpha = wash.strength.clamp(0.0, 0.6);
    let (width, height) = (canvas.size.0 as usize, canvas.size.1 as usize);
    for (y, row) in canvas.pixels().chunks_exact_mut(width * 4).enumerate() {
        let t = y as f32 / height.max(1) as f32;
        let part = |i: usize| ((f32::from(top[i]) + (f32::from(bottom[i]) - f32::from(top[i])) * t) * alpha).round() as u8;
        let color = [part(2), part(1), part(0), (alpha * 255.0).round() as u8];
        row.as_chunks_mut::<4>().0.fill(color);
        // The bottom corners of the window are round.
        let up = (height - y) as f32 - 0.5;
        if up < round {
            let cut = ((round - (round * round - (round - up).powi(2)).max(0.0).sqrt()).round() as usize).min(width / 2);
            row[..cut * 4].fill(0);
            row[(width - cut) * 4..].fill(0);
        }
    }
}

/// Shows the loading screen for a few seconds over the whole screen, without Roblox.
pub fn try_loading(setup: &Setup, fonts: Option<PathBuf>, facts: Facts) {
    let shared = Arc::new(Shared { state: Mutex::default(), stop: AtomicBool::new(false), thread: AtomicU32::new(0) });
    let mut runner = Runner::new(shared, setup.loading.clone(), Wash::default(), fonts);
    let area = preview_area();
    let began = Instant::now();
    let after = |ms: u64| began.elapsed() >= Duration::from_millis(ms);
    // In the order and about as fast as in Roblox.
    loop {
        let known = Facts {
            name: if after(350) { facts.name.clone() } else { String::new() },
            time: if after(350) { facts.time.clone() } else { String::new() },
            server: if after(1500) { facts.server.clone() } else { String::new() },
            cover: facts.cover.clone(),
            sample: facts.sample,
        };
        let stage = if after(2200) { Stage::Loading } else if after(700) { Stage::Joining } else { Stage::Finding };
        let over = after(2300) && runner.running.is_none();
        if over || after(30_000) {
            return;
        }
        let left = runner.running.as_ref().is_some_and(|r| r.leaving.is_some());
        let wait = runner.load((!left).then_some(Show { facts: known, stage, number: 1 }), Some(area), Instant::now());
        wait_for_messages(wait.min(50));
    }
}

fn wait_for_messages(wait: u32) {
    // SAFETY: waits for messages only, then handles them on the window's thread.
    unsafe {
        MsgWaitForMultipleObjects(0, null(), 0, wait, QS_ALLINPUT);
        let mut message: MSG = std::mem::zeroed();
        while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&message);
        }
    }
}

fn preview_area() -> Area {
    // SAFETY: calls about this thread, and plain structures that Windows fills.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let mut at = POINT { x: 0, y: 0 };
        GetCursorPos(&mut at);
        let mut info: MONITORINFO = std::mem::zeroed();
        info.cbSize = size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTOPRIMARY), &mut info);
        let all = info.rcMonitor;
        Area { at: (all.left, all.top), size: ((all.right - all.left).max(1) as u32, (all.bottom - all.top).max(1) as u32), round: 0.0 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Measure successful layered-window updates during the compositor-paced entrance.
    /// Do not count multiple dirty rectangles as frames or mix these with Roblox's FPS.
    #[test]
    #[ignore = "shows each loading screen on the current monitor"]
    fn live_loading() {
        let area = preview_area();
        assert!(area.size.0 > 1 && area.size.1 > 1);
        let fonts = std::env::var_os("FASTRAP_TEST_ROBLOX").map(|d| PathBuf::from(d).join("content/fonts"));
        let cover = std::env::var_os("FASTRAP_TEST_COVER").map(PathBuf::from);
        let facts = Facts { cover, ..Facts::example() };
        for name in &Loading::PRESETS[1..] {
            let shared = Arc::new(Shared { state: Mutex::default(), stop: AtomicBool::new(false), thread: AtomicU32::new(0) });
            let mut runner = Runner::new(shared, Loading::preset(name).unwrap(), Wash::default(), fonts.clone());
            let show = Show { facts: facts.clone(), stage: Stage::Joining, number: 1 };
            let began = Instant::now();
            runner.load(Some(show.clone()), Some(area), began);
            let sheet = runner.sheets.0.as_ref().unwrap();
            assert!(sheet.shown && sheet.submitted.replace(false));
            let first = Instant::now();
            let mut count = 0;
            while first.elapsed() < Duration::from_millis(1100) {
                let wait = runner.load(Some(show.clone()), Some(area), Instant::now());
                if runner.sheets.0.as_ref().unwrap().submitted.replace(false) {
                    count += 1;
                }
                wait_for_messages(wait);
            }
            let elapsed = first.elapsed().as_secs_f64();
            assert!(count > 0);
            println!("loading={name} size={}x{} first_ms={:.1} updates={count} seconds={elapsed:.3} updates_per_s={:.1}",
                area.size.0, area.size.1, first.duration_since(began).as_secs_f64() * 1000.0, f64::from(count) / elapsed);
        }
    }

    #[test]
    fn a_canvas_holds_what_is_put_on_it() {
        let mut canvas = Canvas::new((40, 30)).unwrap();
        let mut picture = tiny_skia::Pixmap::new(10, 5).unwrap();
        picture.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        canvas.put(IntRect::from_xywh(30, 25, 10, 5).unwrap(), &picture);
        let at = |c: &mut Canvas, x: usize, y: usize| -> [u8; 4] { c.pixels()[(y * 40 + x) * 4..][..4].try_into().unwrap() };
        assert_eq!((at(&mut canvas, 39, 29), at(&mut canvas, 29, 29)), ([30, 20, 10, 255], [0; 4]));
        let wash = Wash { top: "#FF0000".into(), bottom: "#0000FF".into(), strength: 0.2, ..Default::default() };
        gradient(&mut canvas, &wash, 8.0);
        assert_eq!((at(&mut canvas, 20, 0), at(&mut canvas, 0, 29)), ([0, 0, 51, 51], [0; 4]));
    }

    #[test]
    fn it_starts_and_ends_without_roblox() {
        let mut setup = Setup::default();
        fastrap_core::theme::apply(&mut setup, "Night glass");
        let cover = Cover::start(&setup, None);
        cover.follow(std::process::id(), true);
        cover.show(Facts::example(), Stage::Finding);
        assert!(cover.showing());
        let first = cover.shared.state().show.as_ref().unwrap().number;
        cover.show(Facts::example(), Stage::Joining);
        assert_eq!(cover.shared.state().show.as_ref().unwrap().number, first);
        cover.tell(|f| f.server = "Paris".into());
        cover.end();
        assert!(!cover.showing());
        cover.show(Facts::example(), Stage::Finding);
        assert_ne!(cover.shared.state().show.as_ref().unwrap().number, first);
        let start = Instant::now();
        drop(cover);
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
