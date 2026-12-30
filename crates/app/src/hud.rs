//! The overlay in the game, and measuring how the game runs.
//!
//! A thread of its own with a see-through window of its own, laid over Roblox while it is in
//! front. Clicks go through it. Frame counts come from Windows, without reading game memory.

mod allow;
pub mod frames;
pub mod paint;
mod ping;
mod trial;

pub use allow::{ask as ask_to_count, join as allow};

use crate::canvas::Canvas;
use crate::pictures::Fonts;
use fastrap_core::config::Config;
use fastrap_core::log;
use fastrap_core::system::{Busy, CorePreference, yield_to_game};
use trial::Trial;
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
use windows_sys::Win32::Foundation::{CloseHandle, HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Globalization::{GetTimeFormatEx, TIME_NOSECONDS};
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, ClientToScreen,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Threading::{GetCurrentThreadId, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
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
    fast_cores: Option<bool>,
    pings: (u64, u32),
    loss: (f32, u32),
}

#[derive(Default)]
struct State {
    pid: u32,
    game: Option<Arc<Game>>,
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
    config.follow_games && (config.hud_on || measures(config) || config.setup.cpu_trial)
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
    pub fn start(config: &Config, name: &str, cores: Option<CorePreference>) -> Live {
        let shared = Arc::new(Shared { state: Mutex::default(), stop: AtomicBool::new(false), thread: Default::default() });
        let (theirs, config, name) = (shared.clone(), config.clone(), format!("Fastrap frames {name}"));
        let setup = speed::setup(&config);
        let runner = std::thread::spawn(move || Runner::new(theirs, config, name, cores).run());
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
        let changed = state.pid != pid || state.game.as_deref() != game.as_ref();
        if changed {
            (state.pid, state.game) = (pid, game.map(Arc::new));
        }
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
            fast_cores: measured.fast_cores,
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
    canvas: Option<Canvas>,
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
        Some(Glass { window, canvas: None, shown: false, place: (0, 0) })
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

    fn paint(&mut self, picture: &Pixmap) -> bool {
        let dimensions = (picture.width(), picture.height());
        if self.canvas.as_ref().is_none_or(|canvas| canvas.size() != dimensions) {
            self.canvas = Canvas::new(dimensions);
        }
        let Some(canvas) = &mut self.canvas else { return false };
        let Some(whole) = tiny_skia::IntRect::from_xywh(0, 0, dimensions.0, dimensions.1) else { return false };
        canvas.put(whole, picture);
        let size = SIZE { cx: dimensions.0 as i32, cy: dimensions.1 as i32 };
        let from = POINT { x: 0, y: 0 };
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        // SAFETY: the window and its selected bitmap stay on this thread and outlive the call.
        unsafe { UpdateLayeredWindow(self.window, null_mut(), std::ptr::null(), &size, canvas.dc, &from, 0, &blend, ULW_ALPHA) != 0 }
    }
}

impl Drop for Glass {
    fn drop(&mut self) {
        // SAFETY: a window of this thread, destroyed once.
        unsafe { DestroyWindow(self.window) };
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
    times: Vec<i64>,
    /// Counting did not work for this Roblox, so it is not tried again.
    failed: u32,
    pace: Pace,
    trial: Option<Trial>,
    ping: Option<Ping>,
    aimed: Option<String>,
    busy: Busy,
    /// The player pressed the key to hide it.
    hidden: bool,
    key: Option<(HOT_KEY_MODIFIERS, u32)>,
    key_on: bool,
    drawn: Option<(paint::Content, f32, (f32, f32))>,
    /// Where it sits inside the game.
    offset: (i32, i32),
    due: Instant,
}

impl Runner {
    fn new(shared: Arc<Shared>, config: Config, name: String, cores: Option<CorePreference>) -> Runner {
        let mut runner = Runner {
            glass: None,
            fonts: Fonts::for_overlay(),
            frames: None,
            times: Vec::new(),
            failed: 0,
            pace: Pace::default(),
            trial: cores.map(Trial::new),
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
        if !config.setup.cpu_trial || !config.follow_games {
            self.trial = None;
        }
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
        yield_to_game();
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

    /// Only the visible overlay needs to follow a moving window.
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
        // SAFETY: IsIconic only queries the same foreground window.
        let playing = game.is_some() && pid != 0 && owner == pid && !front.is_null() && unsafe { IsIconic(front) } == 0;
        self.listen(playing);
        let visible = playing && self.config.hud_on && !self.hidden;
        let reporting = measures(&self.config);
        // Stopping a trace can wait for Windows to flush its last batch. Never
        // leave a topmost window on another application while waiting.
        if !visible {
            if let Some(glass) = &mut self.glass {
                glass.hide();
            }
            self.drawn = None;
        }
        let visit = game.as_ref().map(|game| (game.joined, boundary));
        let testing = if let Some(trial) = &mut self.trial {
            match trial.follow(pid, visit, playing, Instant::now()) {
                Ok(active) => active,
                Err(error) => {
                    log::line(error);
                    self.trial = None;
                    false
                }
            }
        } else {
            false
        };
        self.count(pid, game.is_some() && (testing || reporting || (visible && self.config.hud.counts())));
        if let Some(ping) = &self.ping {
            let ip = game.as_ref().filter(|_| playing && (visible || reporting)).map(|g| g.ip.as_str());
            if self.aimed.as_deref() != ip {
                ping.aim(ip);
                self.aimed = ip.map(str::to_owned);
            }
        }
        self.measure(playing, visible, boundary);
        if let Some(game) = game.filter(|_| visible) {
            self.show(front, pid, &game);
        }
        visible
    }

    fn count(&mut self, pid: u32, wanted: bool) {
        if pid == 0 || !wanted {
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
                self.trial = None;
                log::line(match problem {
                    Problem::NotAllowed => "Windows does not let this account count frames, so there is no FPS. Overlay in the settings has a button that allows it".into(),
                    Problem::Windows(code) => format!("Counting frames did not start (Windows error {code}), so there is no FPS"),
                });
            }
        }
    }

    fn measure(&mut self, playing: bool, visible: bool, boundary: i64) {
        let Some(frames) = &self.frames else { return };
        frames.drain_into(&mut self.times);
        if !playing {
            self.pace.pause();
            return;
        }
        let hud = &self.config.hud;
        self.pace.display(visible && (hud.fps || hud.frame_time), visible && hud.low, visible && hud.graph);
        let took = self.pace.playing(&self.times, boundary);
        if let Some(trial) = &mut self.trial {
            match trial.feed(Instant::now(), took) {
                Ok(Some(fast)) => {
                    let mut state = self.shared.state();
                    if state.boundary == boundary {
                        state.measured.fast_cores = Some(fast);
                    }
                }
                Ok(None) => {}
                Err(error) => {
                    log::line(error);
                    self.trial = None;
                }
            }
        }
        if took.is_empty() || !measures(&self.config) {
            return;
        }
        let reading = self.ping.as_ref().map(Ping::read).unwrap_or_default();
        let mut state = self.shared.state();
        if state.boundary != boundary {
            return;
        }
        let measured = &mut state.measured;
        took.iter().for_each(|&ms| measured.tally.add(ms));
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
            let content = paint::content(&self.config.hud, &reading);
            if moved || self.drawn.as_ref().is_none_or(|(old, ..)| *old != content) {
                let picture = paint::draw_inside(&self.config.hud, &content, room, scale, &mut self.fonts);
                let Some(glass) = &mut self.glass else { return };
                let Some(picture) = picture else {
                    self.drawn = Some((content, scale, room));
                    return glass.hide();
                };
                let (x, y) = paint::spot(&self.config.hud, room, (picture.width() as f32, picture.height() as f32), scale);
                if !glass.paint(&picture) {
                    self.drawn = None;
                    return glass.hide();
                }
                glass.put((at.0 + x.round() as i32, at.1 + y.round() as i32));
                self.drawn = Some((content, scale, room));
                self.offset = (x.round() as i32, y.round() as i32);
                return;
            }
        }
        if let Some(glass) = self.glass.as_mut().filter(|g| g.shown) {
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
    fn overlay_reuses_the_bitmap_until_the_window_size_changes() {
        let mut glass = Glass::new(false).unwrap();
        let first = Pixmap::new(96, 48).unwrap();
        assert!(glass.paint(&first));
        let dc = glass.canvas.as_ref().unwrap().dc;
        assert!(glass.paint(&first));
        assert_eq!(glass.canvas.as_ref().unwrap().dc, dc);
        assert!(glass.paint(&Pixmap::new(128, 64).unwrap()));
        assert_eq!(glass.canvas.as_ref().unwrap().size(), (128, 64));
        assert!(!glass.shown);
    }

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
        let live = Live::start(&Config::default(), "test", None);
        live.show(0, Some(Game::default()));
        live.show(std::process::id(), None);
        assert_eq!(live.take(), None);
        let start = Instant::now();
        drop(live);
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
