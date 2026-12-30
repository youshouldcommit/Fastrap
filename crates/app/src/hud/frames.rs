//! Counts Roblox's frames. Windows itself reports every frame a program hands to the screen
//! (the same events its own tools use), so nothing is put into Roblox or read from it.

use std::ffi::c_void;
use std::ptr::null;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{SystemTime, UNIX_EPOCH};
use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SUCCESS};
use windows_sys::Win32::System::Diagnostics::Etw::*;
use windows_sys::core::GUID;

/// Microsoft-Windows-DXGI.
const DXGI: GUID = GUID::from_u128(0xca11c036_0102_4a2d_a6ad_f03cfed5d3c9);
/// Its keyword for frames.
const PRESENTS: u64 = 2;
/// The start of `Present`, and of its form for several layers.
const STARTS: [u16; 2] = [42, 55];
/// `DXGI_PRESENT_TEST`: asks a question and shows nothing.
const ONLY_TEST: u32 = 1;
/// Frames kept until they are taken; more than a minute at 1000 a second.
const KEPT: usize = 65_536;
/// `EVENT_TRACE_USE_MS_FLUSH_TIMER`, which gives the flush time in milliseconds.
const MILLISECONDS: u32 = 0x10;

#[derive(Debug, PartialEq)]
pub enum Problem {
    /// This account may not count the frames of other programs.
    NotAllowed,
    Windows(u32),
}

#[repr(C)]
struct Properties {
    head: EVENT_TRACE_PROPERTIES,
    /// Windows writes the session's name here.
    name: [u16; 128],
}

impl Properties {
    fn new() -> Self {
        // SAFETY: plain numbers, for which all zeros is a valid value.
        let mut all: Properties = unsafe { std::mem::zeroed() };
        all.head.Wnode.BufferSize = size_of::<Properties>() as u32;
        all.head.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
        // Times in units of the performance counter.
        all.head.Wnode.ClientContext = 1;
        all.head.BufferSize = 16;
        all.head.MinimumBuffers = 4;
        all.head.MaximumBuffers = 16;
        all.head.LogFileMode = EVENT_TRACE_REAL_TIME_MODE | EVENT_TRACE_NO_PER_PROCESSOR_BUFFERING | MILLISECONDS;
        all.head.FlushTimer = 200;
        all.head.LoggerNameOffset = std::mem::offset_of!(Properties, name) as u32;
        all
    }
}

struct Seen {
    pid: u32,
    /// When frames were handed over, in 100 nanoseconds.
    times: Mutex<Vec<i64>>,
}

pub struct Frames {
    name: Vec<u16>,
    trace: PROCESSTRACE_HANDLE,
    reader: Option<JoinHandle<()>>,
    seen: Arc<Seen>,
}

unsafe extern "system" fn event(record: *mut EVENT_RECORD) {
    // SAFETY: Windows passes a valid record, whose context is the `Seen` that `Frames` keeps
    // alive until the reading thread has ended.
    unsafe {
        let Some(record) = record.as_ref() else { return };
        let Some(seen) = (record.UserContext as *const Seen).as_ref() else { return };
        let head = &record.EventHeader;
        if head.ProcessId != seen.pid || head.ProviderId.data1 != DXGI.data1 || !STARTS.contains(&head.EventDescriptor.Id) {
            return;
        }
        // The swap chain's address, then the flags.
        if record.UserDataLength >= 12 && (record.UserData as *const u8).add(8).cast::<u32>().read_unaligned() & ONLY_TEST != 0 {
            return;
        }
        let mut times = seen.times.lock().unwrap_or_else(PoisonError::into_inner);
        if times.len() < KEPT {
            times.push(head.TimeStamp);
        }
    }
}

fn stop(name: &[u16]) {
    let mut properties = Properties::new();
    // SAFETY: a name that ends in zero and room for the answer. Fails when there is none.
    unsafe { ControlTraceW(CONTROLTRACE_HANDLE { Value: 0 }, name.as_ptr(), &mut properties.head, EVENT_TRACE_CONTROL_STOP) };
}

impl Frames {
    /// `name` tells this session apart; one left behind by a crash is replaced.
    pub fn start(name: &str, pid: u32) -> Result<Frames, Problem> {
        let name: Vec<u16> = name.encode_utf16().take(120).chain([0]).collect();
        stop(&name);
        let mut properties = Properties::new();
        let mut session = CONTROLTRACE_HANDLE::default();
        // SAFETY: everything passed is valid for the call, and the name ends in zero.
        match unsafe { StartTraceW(&mut session, name.as_ptr(), &mut properties.head) } {
            ERROR_SUCCESS => {}
            ERROR_ACCESS_DENIED => return Err(Problem::NotAllowed),
            code => return Err(Problem::Windows(code)),
        }
        let failed = |code| {
            stop(&name);
            Err(if code == ERROR_ACCESS_DENIED { Problem::NotAllowed } else { Problem::Windows(code) })
        };

        // Windows leaves out everything else before it costs anything.
        let mut process = pid;
        // `EVENT_FILTER_EVENT_ID`: take these, padding, how many, which.
        let mut events: [u16; 4] = [1, STARTS.len() as u16, STARTS[0], STARTS[1]];
        let mut filters = [
            EVENT_FILTER_DESCRIPTOR { Ptr: &raw mut process as u64, Size: 4, Type: EVENT_FILTER_TYPE_PID },
            EVENT_FILTER_DESCRIPTOR { Ptr: events.as_mut_ptr() as u64, Size: size_of_val(&events) as u32, Type: EVENT_FILTER_TYPE_EVENT_ID },
        ];
        let parameters = ENABLE_TRACE_PARAMETERS {
            Version: ENABLE_TRACE_PARAMETERS_VERSION_2,
            EnableFilterDesc: filters.as_mut_ptr(),
            FilterDescCount: filters.len() as u32,
            ..Default::default()
        };
        // SAFETY: the filters outlive the call, which copies them.
        let code = unsafe {
            EnableTraceEx2(session, &DXGI, EVENT_CONTROL_CODE_ENABLE_PROVIDER, TRACE_LEVEL_INFORMATION as u8, PRESENTS, 0, 0, &parameters)
        };
        if code != ERROR_SUCCESS {
            return failed(code);
        }

        let seen = Arc::new(Seen { pid, times: Mutex::new(Vec::new()) });
        let mut log = EVENT_TRACE_LOGFILEW { LoggerName: name.as_ptr().cast_mut(), Context: Arc::as_ptr(&seen) as *mut c_void, ..Default::default() };
        log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(event);
        // SAFETY: the structure is filled in and the name lives as long as `Frames`.
        let trace = unsafe { OpenTraceW(&mut log) };
        if trace.Value == u64::MAX {
            // SAFETY: reads this thread's last error.
            return failed(unsafe { windows_sys::Win32::Foundation::GetLastError() });
        }
        let reader = std::thread::spawn(move || {
            fastrap_core::system::yield_to_game();
            // SAFETY: returns once the session is stopped, and the handle stays valid until then.
            unsafe { ProcessTrace(&trace, 1, null(), null()) };
        });
        Ok(Frames { name, trace, reader: Some(reader), seen })
    }

    pub fn pid(&self) -> u32 {
        self.seen.pid
    }

    /// Swap two reusable buffers. Sorting and measuring never hold up the ETW callback.
    pub fn drain_into(&self, times: &mut Vec<i64>) {
        times.clear();
        std::mem::swap(times, &mut *self.seen.times.lock().unwrap_or_else(PoisonError::into_inner));
        // ETW can deliver events from different threads slightly out of order.
        if !times.is_sorted() {
            times.sort_unstable();
        }
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        stop(&self.name);
        // SAFETY: the handle came from `OpenTraceW` and is closed once.
        unsafe { CloseTrace(self.trace) };
        // The thread uses `seen`, so it has to be gone before that is.
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}

/// What the overlay and the reports need to know about the frames.
#[derive(Default)]
pub struct Pace {
    foreground: Option<i64>,
    last: Option<i64>,
    /// Frame times of the last seconds, newest last: when, and how many milliseconds.
    recent: std::collections::VecDeque<(i64, f32)>,
    /// The slowest frame of each short stretch.
    line: std::collections::VecDeque<f32>,
    stretch: (i64, f32),
    intervals: Vec<f32>,
    slowest: Vec<f32>,
    /// Most overlays only need the last second. Reports use their own running tally.
    short: bool,
    skip_history: bool,
    skip_graph: bool,
}

const SECOND: i64 = 10_000_000;
/// How far back the 1% low looks.
const WINDOW: i64 = 15 * SECOND;
const STRETCH: i64 = SECOND / 8;
pub const POINTS: usize = 90;

/// ProcessTrace converts the counter to Windows system time, in 100 ns ticks since 1601.
pub fn timestamp() -> i64 {
    const EPOCH: i64 = 11_644_473_600 * SECOND;
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    EPOCH + (elapsed.as_nanos() / 100) as i64
}

impl Pace {
    pub fn display(&mut self, fps: bool, low: bool, graph: bool) {
        self.short = !low;
        self.skip_history = !fps && !low;
        if self.skip_history {
            self.recent.clear();
        }
        self.skip_graph = !graph;
        if !graph {
            self.line.clear();
            self.stretch = (0, 0.0);
        }
    }

    /// ETW batches its events. After switching back or changing server, ignore frames
    /// drawn before this stretch of play, even if they arrive several polls later.
    pub fn playing(&mut self, times: &[i64], boundary: i64) -> &[f32] {
        if self.foreground.is_some_and(|since| since < boundary) {
            self.pause();
        }
        let since = *self.foreground.get_or_insert_with(|| timestamp().max(boundary));
        self.feed(&times[times.partition_point(|at| *at < since)..])
    }

    /// Takes new frames and returns how long each took.
    fn feed(&mut self, times: &[i64]) -> &[f32] {
        self.intervals.clear();
        for &time in times {
            // A late event must not move the clock back and lengthen the next frame.
            if self.last.is_some_and(|last| time <= last) {
                continue;
            }
            let Some(last) = self.last.replace(time) else { continue };
            let ticks = time.saturating_sub(last);
            if ticks > SECOND {
                // The game stopped presenting, for instance while minimized.
                self.clear_history();
                continue;
            }
            let ms = ticks as f32 / 10_000.0;
            self.intervals.push(ms);
            if !self.skip_history {
                self.recent.push_back((time, ms));
            }
            if self.skip_graph {
                continue;
            }
            if time - self.stretch.0 >= STRETCH {
                if self.stretch.0 != 0 {
                    self.line.push_back(self.stretch.1);
                }
                self.stretch = (time, ms);
            } else {
                self.stretch.1 = self.stretch.1.max(ms);
            }
        }
        if let Some(last) = self.last {
            let history = if self.short { SECOND } else { WINDOW };
            while self.recent.front().is_some_and(|(at, _)| last - at > history) {
                self.recent.pop_front();
            }
        }
        while self.line.len() > POINTS {
            self.line.pop_front();
        }
        &self.intervals
    }

    /// Forgets a stretch that was not play, such as another window in front.
    pub fn pause(&mut self) {
        self.foreground = None;
        self.last = None;
        self.clear_history();
    }

    fn clear_history(&mut self) {
        self.recent.clear();
        self.line.clear();
        self.stretch = (0, 0.0);
    }

    pub fn fps(&self) -> Option<f32> {
        let end = self.last?;
        let (mut frames, mut time) = (0, 0.0);
        for (_, ms) in self.recent.iter().rev().take_while(|(at, _)| end - at < SECOND) {
            frames += 1;
            time += ms;
        }
        (time > 0.0).then(|| frames as f32 * 1000.0 / time)
    }

    pub fn low(&mut self) -> Option<f32> {
        // Less than this and the slowest hundredth is one single frame.
        if self.recent.len() < 200 {
            return None;
        }
        let all = &mut self.slowest;
        all.clear();
        all.extend(self.recent.iter().map(|(_, ms)| *ms));
        let some = all.len().div_ceil(100);
        all.select_nth_unstable_by(some, |a, b| b.total_cmp(a));
        let time: f32 = all[..some].iter().sum();
        Some(some as f32 * 1000.0 / time)
    }

    pub fn line(&self) -> Vec<f32> {
        self.line.iter().copied().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_steady_pace_with_a_stutter() {
        let mut pace = Pace::default();
        assert_eq!((pace.fps(), pace.low()), (None, None));
        // 100 frames a second for four seconds, with one frame of 60 ms near the end.
        let mut time = SECOND;
        let mut times = vec![time];
        for n in 0..400 {
            time += if n == 380 { 600_000 } else { 100_000 };
            times.push(time);
        }
        let took = pace.feed(&times);
        assert_eq!(took.len(), 400);
        let fps = pace.fps().unwrap();
        assert!((94.0..=97.0).contains(&fps), "{fps}");
        // The slowest four of 400: 60, 10, 10 and 10 ms.
        assert!((pace.low().unwrap() - 4000.0 / 90.0).abs() < 0.1);
        assert!(pace.line().contains(&60.0) && pace.line().len() > 25);
    }

    /// Nearest-rank frame times. Use every complete interval in the benchmark, even a freeze
    /// too long to distinguish from a pause in the overlay.
    fn sample(mut times: Vec<i64>, start: i64, seconds: u32) -> Result<String, String> {
        let end = start + i64::from(seconds) * SECOND;
        times.retain(|at| (start..end).contains(at));
        times.sort_unstable();
        times.dedup();
        let mut ticks: Vec<_> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
        ticks.sort_unstable();
        let n = ticks.len();
        if n == 0 {
            return Err("No complete DXGI frame intervals. Check the PID and keep a Direct3D window drawing during the test.".into());
        }
        let measured = ticks.iter().sum::<i64>() as f64 / SECOND as f64;
        let fps = n as f64 / measured;
        let slow = n.div_ceil(100);
        let low = slow as f64 * SECOND as f64 / ticks[n - slow..].iter().sum::<i64>() as f64;
        let ms = |percent: usize| ticks[(n * percent).div_ceil(100) - 1] as f64 / 10_000.0;
        Ok(format!(
            "DXGI requested_s={seconds} measured_s={measured:.3} intervals={n} fps={fps:.2} low_1pct={low:.2} p50_ms={:.3} p95_ms={:.3} p99_ms={:.3} worst_ms={:.3}",
            ms(50), ms(95), ms(99), ms(100)
        ))
    }

    #[test]
    fn benchmark_uses_complete_intervals_and_keeps_stalls() {
        let mut times: Vec<_> = (0..100).map(|n| SECOND + n * 100_000).collect();
        times.extend([SECOND, 0, SECOND * 4, SECOND * 3 + 4_900_000]);
        times.reverse();
        assert_eq!(sample(times, SECOND, 3).unwrap(),
            "DXGI requested_s=3 measured_s=2.490 intervals=100 fps=40.16 low_1pct=0.67 p50_ms=10.000 p95_ms=10.000 p99_ms=10.000 worst_ms=1500.000");
        assert!(sample(vec![0, SECOND, SECOND], SECOND, 2).is_err());
    }

    #[test]
    fn background_and_previous_server_events_do_not_cross_a_boundary() {
        let mut pace = Pace::default();
        let first = timestamp() + 10 * SECOND;
        let next = first + SECOND;
        assert_eq!(pace.playing(&[first, first + 100_000], first), [10.0]);
        assert!(pace.playing(&[first + 200_000, first + 300_000], next).is_empty());
        assert!(pace.playing(&[next - 100_000, next], next).is_empty());
        assert_eq!(pace.playing(&[next + 200_000], next), [20.0]);
        assert_eq!(pace.fps(), Some(50.0));
        pace.pause();
        assert!(pace.playing(&[0, SECOND], 0).is_empty());
    }

    /// Counts the frames of a running program: FASTRAP_PID, for FASTRAP_SECONDS.
    #[test]
    #[ignore = "needs a running program that draws"]
    fn live_count() -> Result<(), String> {
        use std::time::{Duration, Instant};

        let of = |name: &str| {
            std::env::var(name).ok().and_then(|s| s.parse::<u32>().ok()).filter(|n| *n > 0)
                .ok_or_else(|| format!("Set {name} to a positive integer."))
        };
        let (pid, seconds) = (of("FASTRAP_PID")?, of("FASTRAP_SECONDS")?);
        let frames = Frames::start(&format!("Fastrap live test {pid}"), pid).map_err(|problem| match problem {
            Problem::NotAllowed => "Windows denied frame counting. Check the permission on the Overlay page.".to_owned(),
            Problem::Windows(code) => format!("Could not start Windows frame tracing (error {code})."),
        })?;
        let mut times = Vec::new();
        let start = timestamp();
        let deadline = Instant::now() + Duration::from_secs(seconds.into());
        let mut batch = Vec::new();
        // Drain during long runs to stay below KEPT. Stop and join the ETW reader before
        // taking the last buffered events, then cut the sample at the requested time.
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            std::thread::sleep(left.min(Duration::from_secs(1)));
            frames.drain_into(&mut batch);
            times.append(&mut batch);
        }
        let seen = Arc::clone(&frames.seen);
        drop(frames);
        times.append(&mut seen.times.lock().unwrap_or_else(PoisonError::into_inner));
        println!("{}", sample(times, start, seconds)?);
        Ok(())
    }

    #[test]
    fn short_history_keeps_the_same_fps_and_every_interval_for_reports() {
        let mut full = Pace::default();
        let mut simple = Pace::default();
        simple.display(true, false, false);
        let mut time = SECOND;
        for batch in 0..160 {
            let times: Vec<_> = (0..90).map(|n| {
                time += if n == batch % 90 { 310_000 } else { 20_000 };
                time
            }).collect();
            assert_eq!(full.feed(&times), simple.feed(&times));
            assert_eq!(full.fps(), simple.fps());
        }
        assert!(simple.line().is_empty());
        assert!(simple.recent.len() <= 501);
        assert!(full.recent.len() > 5000);
        assert!(!full.line().is_empty());
    }

    #[test]
    fn hidden_reports_skip_both_display_buffers_and_resume_with_fresh_frames() {
        let mut pace = Pace::default();
        let times: Vec<_> = (1..=12_000).map(|i| i * 20_000).collect();
        pace.feed(&times[..2000]);
        assert!(pace.low().is_some() && !pace.line().is_empty());
        pace.display(false, false, false);
        assert_eq!(pace.feed(&times[2000..]), vec![2.0; 10_000]);
        assert!(pace.recent.is_empty() && pace.line().is_empty());
        assert_eq!(pace.fps(), None);
        pace.display(true, false, false);
        assert_eq!(pace.feed(&[times[11_999] + 100_000]), [10.0]);
        assert_eq!(pace.fps(), Some(100.0));
    }

    #[test]
    fn pauses_and_disorder_are_not_frames() {
        let mut pace = Pace::default();
        assert!(pace.feed(&[SECOND, SECOND * 9]).is_empty(), "eight seconds is not a frame");
        assert!(pace.feed(&[SECOND * 9 - 50_000]).is_empty());
        assert_eq!(pace.feed(&[SECOND * 9 + 100_000]), [10.0]);
        pace.pause();
        assert_eq!((pace.fps(), pace.low(), pace.line()), (None, None, Vec::new()));
        assert!(pace.feed(&[SECOND * 9 + 100_000]).is_empty());
        assert_eq!(pace.fps(), None, "old frames do not count after switching back");
        assert_eq!(pace.feed(&[SECOND * 9 + 200_000]), [10.0]);
        for n in 0..5000 {
            pace.feed(&[SECOND * 10 + n * 100_000]);
        }
        assert!(pace.line().len() <= POINTS && pace.recent.len() <= 1502);
        pace.pause();
        assert_eq!((pace.fps(), pace.low(), pace.line()), (None, None, Vec::new()));
    }
}
