//! Counts Roblox's frames. Windows itself reports every frame a program hands to the screen
//! (the same events its own tools use), so nothing is put into Roblox or read from it.

use std::ffi::c_void;
use std::ptr::null;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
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
            // SAFETY: returns once the session is stopped, and the handle stays valid until then.
            unsafe { ProcessTrace(&trace, 1, null(), null()) };
        });
        Ok(Frames { name, trace, reader: Some(reader), seen })
    }

    pub fn pid(&self) -> u32 {
        self.seen.pid
    }

    /// The times of the frames since the last call, in 100 nanoseconds.
    pub fn take(&self) -> Vec<i64> {
        std::mem::take(&mut *self.seen.times.lock().unwrap_or_else(PoisonError::into_inner))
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
pub struct Pace {
    last: Option<i64>,
    /// Frame times of the last seconds, newest last: when, and how many milliseconds.
    recent: std::collections::VecDeque<(i64, f32)>,
    /// The slowest frame of each short stretch.
    line: std::collections::VecDeque<f32>,
    stretch: (i64, f32),
}

const SECOND: i64 = 10_000_000;
/// How far back the 1% low looks.
const WINDOW: i64 = 15 * SECOND;
const STRETCH: i64 = SECOND / 8;
pub const POINTS: usize = 90;
/// Roblox was not drawing: loading, minimized or stopped in between.
const PAUSE: f32 = 1000.0;

impl Default for Pace {
    fn default() -> Self {
        Self { last: None, recent: Default::default(), line: Default::default(), stretch: (0, 0.0) }
    }
}

impl Pace {
    /// Takes new frames and returns how long each took.
    pub fn feed(&mut self, times: &[i64]) -> Vec<f32> {
        let mut took = Vec::with_capacity(times.len());
        for &time in times {
            let Some(last) = self.last.replace(time) else { continue };
            let ms = (time - last) as f32 / 10_000.0;
            // Two threads can hand in events slightly out of order.
            if ms <= 0.0 || ms > PAUSE {
                continue;
            }
            took.push(ms);
            self.recent.push_back((time, ms));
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
            while self.recent.front().is_some_and(|(at, _)| last - at > WINDOW) {
                self.recent.pop_front();
            }
        }
        while self.line.len() > POINTS {
            self.line.pop_front();
        }
        took
    }

    /// Forgets a stretch that was not play, such as another window in front.
    pub fn pause(&mut self) {
        self.last = None;
    }

    pub fn fps(&self) -> Option<f32> {
        let end = self.last?;
        let (mut frames, mut time) = (0, 0.0);
        for (at, ms) in self.recent.iter().rev().take_while(|(at, _)| end - at < SECOND) {
            let _ = at;
            frames += 1;
            time += ms;
        }
        (time > 0.0).then(|| frames as f32 * 1000.0 / time)
    }

    pub fn low(&self) -> Option<f32> {
        // Less than this and the slowest hundredth is one single frame.
        if self.recent.len() < 200 {
            return None;
        }
        let mut all: Vec<f32> = self.recent.iter().map(|(_, ms)| *ms).collect();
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

    /// Counts the frames of a running program: FASTRAP_PID, for FASTRAP_SECONDS.
    #[test]
    #[ignore = "needs a running program that draws"]
    fn live_count() {
        let of = |name: &str| std::env::var(name).unwrap().parse::<u32>().unwrap();
        let frames = Frames::start("Fastrap frames live test", of("FASTRAP_PID")).map_err(|_| "not allowed").unwrap();
        std::thread::sleep(std::time::Duration::from_secs(of("FASTRAP_SECONDS").into()));
        let mut pace = Pace::default();
        let mut tally = fastrap_core::speed::Tally::default();
        pace.feed(&frames.take()).into_iter().for_each(|ms| tally.add(ms));
        println!("{:?} FPS, {:?} low, {} s", tally.fps(), tally.low(), tally.seconds());
    }

    #[test]
    fn pauses_and_disorder_are_not_frames() {
        let mut pace = Pace::default();
        assert!(pace.feed(&[SECOND, SECOND * 9]).is_empty(), "eight seconds is not a frame");
        assert!(pace.feed(&[SECOND * 9 - 5]).is_empty());
        pace.pause();
        assert!(pace.feed(&[SECOND * 9 + 100_000]).is_empty());
        assert_eq!(pace.feed(&[SECOND * 9 + 200_000]), [10.0]);
        for n in 0..5000 {
            pace.feed(&[SECOND * 10 + n * 100_000]);
        }
        assert!(pace.line().len() <= POINTS && pace.recent.len() <= 1502);
    }
}
