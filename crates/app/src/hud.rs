//! The overlay in the game, and measuring how the game runs.
//!
//! A thread of its own with a see-through window of its own, laid over Roblox while it is in
//! front. Clicks go through it. Roblox is never opened, changed or read.

mod allow;
pub mod frames;
pub mod paint;
mod ping;

pub use allow::{ask as ask_to_count, join as allow};

use crate::pictures::Fonts;
use fastrap_core::config::Config;
use fastrap_core::log;
use fastrap_core::speed::{self, Speed, Tally};
use frames::{Frames, Pace, Problem};
use paint::Reading;
use ping::Ping;
use std::collections::BTreeMap;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tiny_skia::Pixmap;
use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION, ClientToScreen, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, GetSystemTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, RegisterHotKey, UnregisterHotKey, VK_F1, VK_INSERT,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

/// How often the game's window is looked at while the overlay is over it.
const LOOK: u32 = 125;
const IDLE: u32 = 1000;
const HOTKEY: i32 = 1;

/// The game being played, as the companion knows it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Game {
    pub ip: String,
    pub server: String,
    pub country: String,
    pub at: Option<(f32, f32)>,
    /// Milliseconds since 1970.
    pub joined: u64,
    pub server_started: Option<u64>,
}

#[derive(Default)]
struct Measured {
    tally: Tally,
    pings: (u64, u32),
    loss: (f32, u32),
}

#[derive(Default)]
struct State {
    pid: u32,
    game: Option<Game>,
    /// Settings changed since the last look.
    config: Option<Config>,
    measured: Measured,
    /// ETW can still be delivering frames from the previous server.
    boundary: i64,
}

struct Shared {
    state: Mutex<State>,
    stop: AtomicBool,
    thread: std::sync::atomic::AtomicU32,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Whether there is anything for it to do.
pub fn wanted(config: &Config) -> bool {
    config.follow_games && (config.hud_on || measures(config))
}

fn measures(config: &Config) -> bool {
    (config.keep_history || config.remember_servers) && config.measure_speed
}

pub struct Live {
    shared: Arc<Shared>,
    runner: Option<JoinHandle<()>>,
    setup: BTreeMap<String, String>,
}

impl Live {
    /// `name` keeps the frame counters of two copies of Fastrap apart.
    pub fn start(config: &Config, name: &str) -> Live {
        let shared = Arc::new(Shared { state: Mutex::default(), stop: AtomicBool::new(false), thread: Default::default() });
        let (theirs, config, name) = (shared.clone(), config.clone(), format!("Fastrap frames {name}"));
        let setup = speed::setup(&config);
        let runner = std::thread::spawn(move || Runner::new(theirs, config, name).run());
        Live { shared, runner: Some(runner), setup }
    }

    fn wake(&self) {
        // SAFETY: a message without content to a thread that may not have a queue yet, in
        // which case it looks by itself soon enough.
        unsafe { PostThreadMessageW(self.shared.thread.load(Relaxed), WM_NULL, 0, 0) };
    }

    /// The Roblox to draw over, and what is being played in it.
    pub fn show(&self, pid: u32, game: Option<Game>) {
        let mut state = self.shared.state();
        let changed = state.pid != pid || state.game != game;
        (state.pid, state.game) = (pid, game);
        drop(state);
        if changed {
            self.wake();
        }
    }

    /// Follows a change of the settings while playing.
    pub fn change(&self, config: &Config) {
        self.shared.state().config = Some(config.clone());
        self.wake();
    }

    /// How the game ran since the last call.
    pub fn take(&self) -> Option<Speed> {
        let measured = {
            let mut state = self.shared.state();
            state.boundary = frames::timestamp();
            std::mem::take(&mut state.measured)
        };
        let tally = &measured.tally;
        Some(Speed {
            seconds: tally.seconds(),
            fps: tally.fps()?,
            low: tally.low()?,
            ping: (measured.pings.1 > 0).then(|| (measured.pings.0 / u64::from(measured.pings.1)) as u32),
            loss: if measured.loss.1 > 0 { measured.loss.0 / measured.loss.1 as f32 } else { 0.0 },
            setup: self.setup.clone(),
        })
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        self.wake();
        if let Some(runner) = self.runner.take() {
            let _ = runner.join();
        }
    }
}

/// `Ctrl+F8` as Windows wants it.
fn hotkey(text: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut parts = text.split('+').rev();
    let key = match parts.next()? {
        "Insert" => u32::from(VK_INSERT),
        f => u32::from(VK_F1) + f.strip_prefix('F')?.parse::<u32>().ok().filter(|n| (1..=24).contains(n))? - 1,
    };
    let mut with = MOD_NOREPEAT;
    for part in parts {
        with |= match part {
            "Ctrl" => MOD_CONTROL,
            "Alt" => MOD_ALT,
            "Shift" => MOD_SHIFT,
            _ => return None,
        };
    }
    Some((with, key))
}

unsafe extern "system" fn front_changed(_: HWINEVENTHOOK, _: u32, _: HWND, _: i32, _: i32, _: u32, _: u32) {
    // Being called is what ends the wait; the loop looks for itself.
}

/// The see-through window. It never takes the mouse or the keyboard.
struct Glass {
    window: HWND,
    shown: bool,
    place: (i32, i32),
}

impl Glass {
    fn new(private: bool) -> Option<Glass> {
        let class = w!("Fastrap.Overlay");
        // SAFETY: registers a class with Windows' own procedure and makes a window of it.
        let window = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let mut all: WNDCLASSW = std::mem::zeroed();
            all.lpfnWndProc = Some(DefWindowProcW);
            all.hInstance = instance;
            all.lpszClassName = class;
            // Fails when it is there already, which is fine.
            RegisterClassW(&all);
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class, w!("Fastrap overlay"), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), instance, std::ptr::null(),
            )
        };
        if window.is_null() {
            return None;
        }
        if private {
            // SAFETY: a window of this thread.
            unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) };
        }
        Some(Glass { window, shown: false, place: (0, 0) })
    }

    fn hide(&mut self) {
        if std::mem::take(&mut self.shown) {
            // SAFETY: a window of this thread.
            unsafe { ShowWindow(self.window, SW_HIDE) };
        }
    }

    fn put(&mut self, place: (i32, i32)) {
        if self.shown && self.place == place {
            return;
        }
        self.place = place;
        self.shown = true;
        // SAFETY: a window of this thread.
        unsafe { SetWindowPos(self.window, HWND_TOPMOST, place.0, place.1, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOOWNERZORDER) };
    }

    fn paint(&self, picture: &Pixmap) {
        let (width, height) = (picture.width() as i32, picture.height() as i32);
        // SAFETY: everything made here is given back here, and the pixels are written within
        // the size the bitmap was made with.
        unsafe {
            let canvas = CreateCompatibleDC(null_mut());
            if canvas.is_null() {
                return;
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                // Negative for rows from top to bottom.
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..std::mem::zeroed()
            };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(canvas, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if !bitmap.is_null() && !bits.is_null() {
                let to = std::slice::from_raw_parts_mut(bits as *mut u8, picture.data().len());
                for (to, from) in to.as_chunks_mut::<4>().0.iter_mut().zip(picture.data().as_chunks::<4>().0) {
                    *to = [from[2], from[1], from[0], from[3]];
                }
                let before = SelectObject(canvas, bitmap);
                let size = SIZE { cx: width, cy: height };
                let from = POINT { x: 0, y: 0 };
                let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
                UpdateLayeredWindow(self.window, null_mut(), std::ptr::null(), &size, canvas, &from, 0, &blend, ULW_ALPHA);
                SelectObject(canvas, before);
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            DeleteDC(canvas);
        }
    }
}

impl Drop for Glass {
    fn drop(&mut self) {
        // SAFETY: a window of this thread, destroyed once.
        unsafe { DestroyWindow(self.window) };
    }
}

fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// Share of the processor in use since the last look.
#[derive(Default)]
struct Busy {
    before: (u64, u64),
}

impl Busy {
    fn look(&mut self) -> Option<f32> {
        // SAFETY: fills three plain structures.
        let (idle, all) = unsafe {
            let (mut idle, mut kernel, mut user): (FILETIME, FILETIME, FILETIME) = std::mem::zeroed();
            if GetSystemTimes(&mut idle, &mut kernel, &mut user) == 0 {
                return None;
            }
            // The kernel's time includes the idle time.
            (ticks(idle), ticks(kernel) + ticks(user))
        };
        let before = std::mem::replace(&mut self.before, (idle, all));
        let (rest, total) = (idle.saturating_sub(before.0), all.saturating_sub(before.1));
        (before.1 > 0 && total > 0).then(|| 1.0 - (rest as f32 / total as f32).clamp(0.0, 1.0))
    }
}

fn memory(pid: u32) -> Option<u64> {
    // SAFETY: asks for one number and closes the handle straight away.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut counters: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        let done = GetProcessMemoryInfo(process, &mut counters, size_of::<PROCESS_MEMORY_COUNTERS>() as u32);
        CloseHandle(process);
        (done != 0).then_some(counters.WorkingSetSize as u64)
    }
}

/// The time the way this PC writes it.
fn clock() -> String {
    let mut text = [0u16; 32];
    // SAFETY: the buffer's length is passed along; the rest asks for the user's own format.
    let length = unsafe { GetTimeFormatEx(std::ptr::null(), TIME_NOSECONDS, std::ptr::null(), std::ptr::null(), text.as_mut_ptr(), text.len() as i32) };
    String::from_utf16_lossy(text.get(..(length - 1).max(0) as usize).unwrap_or_default())
}

struct Runner {
    shared: Arc<Shared>,
    config: Config,
    name: String,
    glass: Option<Glass>,
    fonts: Fonts,
    frames: Option<Frames>,
    /// Counting did not work for this Roblox, so it is not tried again.
    failed: u32,
    pace: Pace,
    ping: Option<Ping>,
    aimed: Option<String>,
    busy: Busy,
    /// The player pressed the key to hide it.
    hidden: bool,
    key: Option<(HOT_KEY_MODIFIERS, u32)>,
    key_on: bool,
    drawn: Option<(Reading, f32, (f32, f32))>,
    /// Where it sits inside the game.
    offset: (i32, i32),
    due: Instant,
}

impl Runner {
    fn new(shared: Arc<Shared>, config: Config, name: String) -> Runner {
        let mut runner = Runner {
            glass: None,
            fonts: Fonts::default(),
            frames: None,
            failed: 0,
            pace: Pace::default(),
            ping: None,
            aimed: None,
            busy: Busy::default(),
            hidden: false,
            key: None,
            key_on: false,
            drawn: None,
            offset: (0, 0),
            due: Instant::now(),
            shared,
            config: Config::default(),
            name,
        };
        runner.adopt(config);
        runner
    }

    fn adopt(&mut self, config: Config) {
        self.listen(false);
        self.key = hotkey(&config.hud_key).filter(|_| config.hud_on);
        // Made anew, because Windows only keeps a window out of recordings from its start.
        self.glass = None;
        let pings = (config.hud_on && config.hud.pings()) || measures(&config);
        if pings != self.ping.is_some() {
            self.ping = pings.then(Ping::new);
            self.aimed = None;
        }
        self.drawn = None;
        self.config = config;
    }

    fn run(mut self) {
        // SAFETY: calls about this thread only; the hook's callback lives as long as the program.
        let hook = unsafe {
            SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            // Makes the message queue, so that waking works from here on.
            let mut message: MSG = std::mem::zeroed();
            PeekMessageW(&mut message, null_mut(), 0, 0, PM_NOREMOVE);
            self.shared.thread.store(GetCurrentThreadId(), Relaxed);
            SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, null_mut(), Some(front_changed), 0, 0, WINEVENT_OUTOFCONTEXT)
        };
        while !self.shared.stop.load(Relaxed) {
            let wait = if self.look() { LOOK } else { IDLE };
            // SAFETY: waits for messages only, then handles them.
            unsafe {
                MsgWaitForMultipleObjects(0, std::ptr::null(), 0, wait, QS_ALLINPUT);
                let mut message: MSG = std::mem::zeroed();
                while PeekMessageW(&mut message, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if message.message == WM_HOTKEY {
                        self.hidden = !self.hidden;
                        self.due = Instant::now();
                    }
                    DispatchMessageW(&message);
                }
            }
        }
        self.listen(false);
        if !hook.is_null() {
            // SAFETY: the hook came from this thread.
            unsafe { UnhookWinEvent(hook) };
        }
    }

    /// Takes the key only while Roblox is in front, so other programs keep it.
    fn listen(&mut self, on: bool) {
        let Some((with, key)) = self.key.filter(|_| self.key_on != on) else { return };
        // SAFETY: registers for this thread.
        unsafe {
            if on {
                if RegisterHotKey(null_mut(), HOTKEY, with, key) == 0 {
                    log::line(format!("{} is used by another program, so it cannot hide the overlay", self.config.hud_key));
                    self.key = None;
                    return;
                }
            } else {
                UnregisterHotKey(null_mut(), HOTKEY);
            }
        }
        self.key_on = on;
    }

    /// One round. True while Roblox is in front with a game.
    fn look(&mut self) -> bool {
        let (pid, game, config, boundary) = {
            let mut state = self.shared.state();
            (state.pid, state.game.clone(), state.config.take(), state.boundary)
        };
        if let Some(config) = config {
            self.adopt(config);
        }
        let mut owner = 0;
        // SAFETY: only reads; there may be no window in front.
        let front = unsafe {
            let window = GetForegroundWindow();
            GetWindowThreadProcessId(window, &mut owner);
            window
        };
        let playing = game.is_some() && pid != 0 && owner == pid && !front.is_null();
        self.listen(playing);
        self.count(pid, game.is_some());
        if let Some(ping) = &self.ping {
            let ip = game.as_ref().map(|g| g.ip.clone());
            if self.aimed != ip {
                ping.aim(ip.as_deref());
                self.aimed = ip;
            }
        }
        self.measure(playing, boundary);
        match game.filter(|_| playing && !self.hidden) {
            Some(game) if self.config.hud_on => self.show(front, pid, &game),
            _ => {
                if let Some(glass) = &mut self.glass {
                    glass.hide();
                }
                self.drawn = None;
            }
        }
        playing
    }

    fn count(&mut self, pid: u32, in_game: bool) {
        let wanted = self.config.hud.counts() && self.config.hud_on || measures(&self.config);
        if !in_game || pid == 0 || !wanted {
            if self.frames.take().is_some() {
                self.pace = Pace::default();
            }
            return;
        }
        if self.frames.as_ref().is_some_and(|f| f.pid() == pid) || self.failed == pid {
            return;
        }
        self.frames = None;
        self.pace = Pace::default();
        match Frames::start(&self.name, pid) {
            Ok(frames) => self.frames = Some(frames),
            Err(problem) => {
                self.failed = pid;
                log::line(match problem {
                    Problem::NotAllowed => "Windows does not let this account count frames, so there is no FPS. Overlay in the settings has a button that allows it".into(),
                    Problem::Windows(code) => format!("Counting frames did not start (Windows error {code}), so there is no FPS"),
                });
            }
        }
    }

    fn measure(&mut self, playing: bool, boundary: i64) {
        let Some(frames) = &self.frames else { return };
        let times = frames.take();
        if !playing {
            self.pace.pause();
            return;
        }
        let took = self.pace.playing(&times, boundary);
        if took.is_empty() || !measures(&self.config) {
            return;
        }
        let reading = self.ping.as_ref().map(Ping::read).unwrap_or_default();
        let mut state = self.shared.state();
        if state.boundary != boundary {
            return;
        }
        let measured = &mut state.measured;
        took.into_iter().for_each(|ms| measured.tally.add(ms));
        if let Some(ms) = reading.ms {
            measured.pings = (measured.pings.0 + u64::from(ms), measured.pings.1 + 1);
        }
        if let Some(loss) = reading.loss {
            measured.loss = (measured.loss.0 + loss, measured.loss.1 + 1);
        }
    }

    fn reading(&mut self, pid: u32, game: &Game) -> Reading {
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis() as u64;
        let since = |at: u64| now.saturating_sub(at) / 1000;
        let ping = self.ping.as_ref().map(Ping::read).unwrap_or_default();
        let hud = &self.config.hud;
        Reading {
            fps: if hud.fps || hud.frame_time { self.pace.fps() } else { None },
            low: if hud.low { self.pace.low() } else { None },
            line: if hud.graph { self.pace.line() } else { Vec::new() },
            ping: ping.ms,
            loss: ping.loss,
            server: game.server.clone(),
            country: game.country.clone(),
            at: game.at,
            server_age: game.server_started.map(since),
            played: Some(since(game.joined)),
            clock: if hud.clock { clock() } else { String::new() },
            cpu: if hud.cpu { self.busy.look() } else { None },
            memory: if hud.memory { memory(pid) } else { None },
        }
    }

    fn show(&mut self, over: HWND, pid: u32, game: &Game) {
        if self.glass.is_none() {
            self.glass = Glass::new(self.config.hud_private);
        }
        // The game's picture without the title bar.
        // SAFETY: fills plain structures, or leaves them empty for a window that has gone.
        let (at, room, scale) = unsafe {
            let mut inside: RECT = std::mem::zeroed();
            let mut corner = POINT { x: 0, y: 0 };
            GetClientRect(over, &mut inside);
            ClientToScreen(over, &mut corner);
            ((corner.x, corner.y), (inside.right as f32, inside.bottom as f32), GetDpiForWindow(over).max(96) as f32 / 96.0)
        };
        let now = Instant::now();
        let moved = self.drawn.as_ref().is_none_or(|(_, s, r)| *s != scale || *r != room);
        if now >= self.due || moved {
            self.due = now + Duration::from_millis(self.config.hud.every.clamp(250, 5000).into());
            let reading = self.reading(pid, game);
            if moved || self.drawn.as_ref().is_none_or(|(old, ..)| *old != reading) {
                let picture = paint::draw_inside(&self.config.hud, &reading, room, scale, &mut self.fonts);
                let Some(glass) = &mut self.glass else { return };
                let Some(picture) = picture else { return glass.hide() };
                let (x, y) = paint::spot(&self.config.hud, room, (picture.width() as f32, picture.height() as f32), scale);
                glass.paint(&picture);
                glass.put((at.0 + x.round() as i32, at.1 + y.round() as i32));
                self.drawn = Some((reading, scale, room));
                self.offset = (x.round() as i32, y.round() as i32);
                return;
            }
        }
        if let Some(glass) = &mut self.glass {
            glass.put((at.0 + self.offset.0, at.1 + self.offset.1));
        }
    }
}

/// Whether this account may count the frames of other programs.
pub fn may_count() -> bool {
    match Frames::start("Fastrap frames check", std::process::id()) {
        Ok(_) => true,
        Err(problem) => problem != Problem::NotAllowed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_understood() {
        assert_eq!(hotkey("F8"), Some((MOD_NOREPEAT, 0x77)));
        assert_eq!(hotkey("Ctrl+F8"), Some((MOD_NOREPEAT | MOD_CONTROL, 0x77)));
        assert_eq!(hotkey("Insert"), Some((MOD_NOREPEAT, 0x2D)));
        for junk in ["", "F", "F99", "Win+F8", "+"] {
            assert_eq!(hotkey(junk), None, "{junk}");
        }
        let item = fastrap_core::settings::find("hud_key").unwrap();
        let fastrap_core::settings::Kind::Choice(all) = item.kind else { panic!() };
        assert!(all.iter().skip(1).all(|(v, _)| hotkey(v).is_some()));
    }

    #[test]
    fn it_knows_this_pc() {
        assert!(memory(std::process::id()).unwrap() > 1_000_000);
        assert!(!clock().is_empty());
        let mut busy = Busy::default();
        assert_eq!(busy.look(), None, "one look says nothing");
    }

    #[test]
    fn it_starts_and_ends_without_a_game() {
        let live = Live::start(&Config::default(), "test");
        live.show(0, Some(Game::default()));
        live.show(std::process::id(), None);
        assert_eq!(live.take(), None);
        let start = Instant::now();
        drop(live);
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
