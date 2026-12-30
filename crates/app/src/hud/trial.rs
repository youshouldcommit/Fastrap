//! Compare scheduling in the game itself, using the same foreground frames as the HUD.

use fastrap_core::{Result, log, speed::Tally, system::CorePreference};
use std::time::{Duration, Instant};

const WARM_UP: Duration = Duration::from_secs(8);
const SETTLE: Duration = Duration::from_secs(2);
const WINDOW: u32 = 10;

#[derive(Clone, Copy, Debug)]
struct Reading {
    fps: f32,
    low: f32,
}

/// Both pairs must improve the same measurement without sacrificing the other.
/// The second pair runs in reverse order to guard against a changing scene.
fn better(pairs: &[(Reading, Reading)]) -> bool {
    pairs.iter().all(|(normal, fast)| fast.fps >= normal.fps * 1.05 && fast.low >= normal.low * 0.95)
        || pairs.iter().all(|(normal, fast)| fast.low >= normal.low * 1.10 && fast.fps >= normal.fps * 0.99)
}

struct Samples {
    after: Instant,
    last: Instant,
    count: usize,
    tally: Tally,
    readings: Vec<Reading>,
}

enum Step {
    Wait,
    Check(bool),
    Finish(bool),
    Skip,
}

impl Samples {
    fn new(now: Instant) -> Self {
        Self { after: now + WARM_UP, last: now, count: 0, tally: Tally::default(), readings: Vec::with_capacity(4) }
    }

    fn feed(&mut self, now: Instant, frames: &[f32]) -> Step {
        if now.duration_since(self.last) > Duration::from_secs(3) || now.duration_since(self.after) > Duration::from_secs(u64::from(WINDOW) + 3) {
            return Step::Skip;
        }
        if !frames.is_empty() {
            self.last = now;
        }
        if now < self.after {
            return Step::Wait;
        }
        for &ms in frames {
            self.tally.add(ms);
        }
        self.count += frames.len();
        let seconds = self.tally.seconds();
        if seconds < 3 {
            return Step::Wait;
        }
        let Some(fps) = self.tally.fps() else { return Step::Skip };
        if let [baseline, ..] = self.readings.as_slice() && self.readings.len() <= 2 && fps < baseline.fps * 0.8 {
            return Step::Finish(false);
        }
        if seconds < WINDOW {
            return Step::Wait;
        }
        let Some(low) = self.tally.low().filter(|_| self.count >= 200) else { return Step::Skip };
        self.readings.push(Reading { fps, low });
        let fast = matches!(self.readings.len(), 2 | 3);
        log::line(format!("CPU core test, {}. {fps:.1} FPS, 1% low {low:.1}", if fast { "fast cores" } else { "Windows" }));
        self.tally = Tally::default();
        self.count = 0;
        // A pair in each order, with two seconds for the scheduler and the
        // queued ETW events to settle after each switch.
        match self.readings.as_slice() {
            [_] => { self.after = now + SETTLE; Step::Check(true) }
            &[a, b] if !better(&[(a, b)]) => Step::Finish(false),
            [_, _] => { self.after = now; Step::Check(true) }
            [_, _, _] => { self.after = now + SETTLE; Step::Check(false) }
            &[a, b, c, d] => Step::Finish(better(&[(a, b), (d, c)])),
            _ => Step::Skip,
        }
    }
}

enum State {
    Ready,
    Testing(Samples),
    Decided(bool),
    Skipped,
}

pub(super) struct Trial {
    cores: CorePreference,
    visit: Option<(u64, i64)>,
    focused: bool,
    state: State,
}

impl Trial {
    pub fn new(cores: CorePreference) -> Self {
        Self { cores, visit: None, focused: false, state: State::Ready }
    }

    /// The join time and report boundary separate servers even on a quick rejoin.
    /// A focus loss cancels partial comparisons. Completed decisions survive it.
    pub fn follow(&mut self, pid: u32, visit: Option<(u64, i64)>, focused: bool, now: Instant) -> Result<bool> {
        if pid != 0 && pid != self.cores.pid() {
            return Err("The player changed. The CPU core test stopped".into());
        }
        if visit != self.visit {
            if self.focused {
                self.cores.check(false)?;
            }
            self.visit = visit;
            self.focused = false;
            self.state = State::Ready;
        }
        if self.focused != focused {
            self.focused = focused;
            self.cores.check(focused && matches!(self.state, State::Decided(true)))?;
            match self.state {
                State::Ready if focused => self.state = State::Testing(Samples::new(now)),
                State::Testing(_) if !focused => self.state = State::Ready,
                _ => {}
            }
        }
        Ok(matches!(self.state, State::Testing(_)))
    }

    pub fn feed(&mut self, now: Instant, frames: &[f32]) -> Result<Option<bool>> {
        let State::Testing(test) = &mut self.state else { return Ok(None) };
        match test.feed(now, frames) {
            Step::Wait => {}
            Step::Check(fast) => self.cores.check(fast)?,
            Step::Finish(fast) => {
                self.cores.check(fast)?;
                self.state = State::Decided(fast);
                log::line(if fast { "CPU core test kept fast cores for this visit" } else { "CPU core test kept Windows scheduling" });
                return Ok(Some(fast));
            }
            Step::Skip => {
                self.cores.check(false)?;
                self.state = State::Skipped;
                log::line("CPU core test ended early due to incomplete frame data. Kept Windows scheduling");
            }
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests;
