//! Compare scheduling in the game itself, using the same foreground frames as the HUD.

use fastrap_core::{Result, log, speed::{Reading, Tally, better}, system::{CoreLayout, CorePreference}};
use std::time::{Duration, Instant};

const WARM_UP: Duration = Duration::from_secs(8);
const SETTLE: Duration = Duration::from_secs(2);
const WINDOW: u32 = 10;
const MIN_FRAMES: u64 = 200;

#[derive(Clone, Copy)]
struct Sample {
    full: Reading,
    without_longest: Reading,
}

struct Samples {
    after: Instant,
    last: Instant,
    window: u32,
    tally: Tally,
    readings: Vec<Sample>,
}

enum Step {
    Wait,
    Check(bool),
    NoGain,
    Finish(bool),
    Skip,
}

impl Samples {
    fn new(now: Instant) -> Self {
        Self { after: now + WARM_UP, last: now, window: WINDOW, tally: Tally::default(), readings: Vec::with_capacity(4) }
    }

    fn feed(&mut self, now: Instant, frames: &[f32]) -> Step {
        if now.duration_since(self.last) > Duration::from_secs(3) || now.duration_since(self.after) > Duration::from_secs(u64::from(self.window) + 3) {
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
        let seconds = self.tally.seconds();
        if seconds < 3 {
            return Step::Wait;
        }
        let Some(fps) = self.tally.fps() else { return Step::Skip };
        if let [baseline, ..] = self.readings.as_slice() && self.readings.len() <= 2 && fps < baseline.full.fps * 0.8 {
            return Step::Finish(false);
        }
        // Choose a longer duration only on the Windows baseline. Give every
        // candidate the same time while preserving the minimum frame count.
        if self.readings.is_empty() && self.window == WINDOW && seconds >= WINDOW && self.tally.frames() < MIN_FRAMES {
            if self.tally.frames() < MIN_FRAMES / 2 {
                return Step::Skip;
            }
            self.window = WINDOW * 2;
        }
        if seconds < self.window {
            return Step::Wait;
        }
        let Some((full, without_longest)) = std::mem::take(&mut self.tally).trial_readings(MIN_FRAMES) else {
            return Step::Skip;
        };
        self.readings.push(Sample { full, without_longest });
        let fast = matches!(self.readings.len(), 2 | 3);
        log::line(format!("CPU core test, {}. {fps:.1} FPS, 1% low {:.1}", if fast { "candidate" } else { "Windows" }, full.low));
        // A pair in each order, with two seconds for the scheduler and the
        // queued ETW events to settle after each switch.
        match self.readings.as_slice() {
            [_] => { self.after = now + SETTLE; Step::Check(true) }
            &[a, b] if !better(&[(a.full, b.full), (a.without_longest, b.without_longest)]) => Step::NoGain,
            [_, _] => { self.after = now; Step::Check(true) }
            [_, _, _] => { self.after = now + SETTLE; Step::Check(false) }
            &[a, b, c, d] => Step::Finish(better(&[
                (a.full, b.full), (d.full, c.full),
                (a.without_longest, b.without_longest), (d.without_longest, c.without_longest),
            ])),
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

    pub fn layout(&self) -> Option<CoreLayout> {
        if matches!(self.state, State::Decided(true)) { self.cores.layout() } else { None }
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
            if focused && matches!(self.state, State::Ready) {
                self.cores.restart()?;
                self.state = State::Testing(Samples::new(now));
            } else {
                self.cores.check(focused && matches!(self.state, State::Decided(true)))?;
                if !focused && matches!(self.state, State::Testing(_)) {
                    self.state = State::Ready;
                }
            }
            self.focused = focused;
        }
        Ok(matches!(self.state, State::Testing(_)))
    }

    pub fn feed(&mut self, now: Instant, frames: &[f32]) -> Result<Option<bool>> {
        let State::Testing(test) = &mut self.state else { return Ok(None) };
        let step = test.feed(now, frames);
        match step {
            Step::Wait => {}
            Step::Check(fast) => self.cores.check(fast)?,
            Step::NoGain if self.cores.try_alternate()? => {
                // Begin with a fresh Windows sample, never the first candidate's frames.
                *test = Samples::new(now);
                test.after = now + SETTLE;
                log::line("CPU core test is comparing another layout");
            }
            Step::NoGain | Step::Finish(_) => {
                let fast = matches!(step, Step::Finish(true));
                self.cores.check(fast)?;
                self.state = State::Decided(fast);
                if let Some(layout) = self.layout() {
                    log::line(format!("CPU core test kept {layout:?} for this visit"));
                } else {
                    log::line("CPU core test kept Windows scheduling");
                }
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
