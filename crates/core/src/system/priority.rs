//! Windows scheduling for Fastrap workers and the optional adaptive player priority.

use super::{Handle, Started, created, program_of, since_1970};
use crate::{Context, Result, deploy, log, paths::Paths, session::Session};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{ERROR_INVALID_PARAMETER, FILETIME};
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId, IsIconic};

/// Only lower this worker. Lowering the whole companion would also affect programs
/// it starts, including a later launch from the tray.
pub fn yield_to_game() {
    // SAFETY: the pseudo handle belongs to the calling thread and needs no close.
    if unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) } == 0 {
        log::line(format!("Windows could not lower the priority of a Fastrap worker. {}", std::io::Error::last_os_error()));
    }
}

fn ticks(time: FILETIME) -> u64 {
    u64::from(time.dwHighDateTime) << 32 | u64::from(time.dwLowDateTime)
}

/// Share of the processor in use since the last look.
#[derive(Default)]
pub struct Busy {
    before: (u64, u64),
}

impl Busy {
    pub fn look(&mut self) -> Option<f32> {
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

/// Two busy seconds to enter, three quieter ones to leave. A middle band avoids
/// switching back and forth at one threshold. Losing focus always wins.
#[derive(Default)]
struct Pressure {
    samples: u8,
    raised: bool,
}

impl Pressure {
    fn sample(&mut self, busy: Option<f32>) -> bool {
        let Some(load) = busy else {
            *self = Self::default();
            return false;
        };
        let change = if self.raised { load <= 0.70 } else { load >= 0.85 };
        self.samples = if change { self.samples + 1 } else { 0 };
        if self.samples >= if self.raised { 3 } else { 2 } {
            self.raised = !self.raised;
            self.samples = 0;
        }
        self.raised
    }
}

pub(super) fn verify_launch(paths: &Paths, session: &Session) -> Result<Started> {
    if session.pid == 0 || !deploy::is_guid(&session.guid) {
        return Err("Could not verify the Roblox launch for CPU scheduling".into());
    }
    let expected = deploy::version_dir(paths, &session.guid).join(deploy::PLAYER);
    verify(session, &expected)
}

fn verify(session: &Session, expected: &std::path::Path) -> Result<Started> {
    // SAFETY: query access only. The owned handle is released before returning.
    let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, session.pid) };
    if raw.is_null() {
        return Err(std::io::Error::last_os_error()).context("Windows could not verify the Roblox process");
    }
    let player = Started { pid: session.pid, created: created(Handle(raw).0) };
    let actual = program_of(&player).ok_or("Could not verify the Roblox program for CPU scheduling")?;
    if since_1970(player.created).is_none_or(|start| start.abs_diff(session.started) > 2000)
        || actual.canonicalize()? != expected.canonicalize()?
    {
        return Err("The running program does not match this Roblox launch. CPU scheduling was left alone".into());
    }
    Ok(player)
}

/// Only for the player started by this launch. No open process handle between changes.
pub struct Adaptive {
    player: Started,
    cpu: Busy,
    pressure: Pressure,
    next: Instant,
    raised: bool,
}

impl Adaptive {
    pub fn new(paths: &Paths, session: &Session) -> Result<Self> {
        Ok(Self::for_player(verify_launch(paths, session)?))
    }

    fn for_player(player: Started) -> Self {
        Self { player, cpu: Busy::default(), pressure: Pressure::default(), next: Instant::now(), raised: false }
    }

    /// A clock gate keeps extra tray messages and the faster loading loop from
    /// counting as more CPU samples. A failed check never calls for more priority.
    pub fn tick(&mut self, now: Instant) -> Result<()> {
        let mut owner = 0;
        // SAFETY: only queries Windows about its foreground window.
        let focused = unsafe {
            let window = GetForegroundWindow();
            !window.is_null() && GetWindowThreadProcessId(window, &mut owner) != 0 && owner == self.player.pid && IsIconic(window) == 0
        };
        let load = if !focused {
            self.cpu = Busy::default();
            self.next = now;
            None
        } else if now < self.next {
            return Ok(());
        } else {
            self.next = now + Duration::from_secs(1);
            self.cpu.look()
        };
        self.sample(load)
    }

    fn sample(&mut self, load: Option<f32>) -> Result<()> {
        let raise = self.pressure.sample(load);
        self.set(raise)
    }

    fn set(&mut self, raise: bool) -> Result<()> {
        if self.raised == raise {
            return Ok(());
        }
        // SAFETY: the same short-lived handle is used to verify identity, check the
        // existing priority and change it. No memory or thread access is requested.
        let raw = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION, 0, self.player.pid) };
        if raw.is_null() {
            let error = std::io::Error::last_os_error();
            if !raise && error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
                self.raised = false;
                return Ok(());
            }
            return Err(error).context("Windows did not allow changing Roblox priority");
        }
        let process = Handle(raw);
        if created(process.0) != self.player.created {
            self.raised = false;
            return Err("The Roblox process changed. Priority was left alone".into());
        }
        let (before, after) = if raise {
            (NORMAL_PRIORITY_CLASS, ABOVE_NORMAL_PRIORITY_CLASS)
        } else {
            (ABOVE_NORMAL_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS)
        };
        // SAFETY: query and set rights were granted on this handle.
        let current = unsafe { GetPriorityClass(process.0) };
        if current == 0 {
            return Err(std::io::Error::last_os_error()).context("Windows could not check Roblox priority");
        }
        if current != before {
            self.raised = false;
            return Err("Another program changed Roblox priority. Fastrap left it alone".into());
        }
        // SAFETY: both values are documented priority classes.
        if unsafe { SetPriorityClass(process.0, after) } == 0 {
            return Err(std::io::Error::last_os_error()).context("Windows could not change Roblox priority");
        }
        self.raised = raise;
        Ok(())
    }
}

impl Drop for Adaptive {
    fn drop(&mut self) {
        if let Err(error) = self.set(false) {
            log::line(format!("Could not restore normal priority. {error}"));
        }
    }
}

#[cfg(test)]
mod tests;
