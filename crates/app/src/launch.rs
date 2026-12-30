//! From a link to a running Roblox: the launch window. The work itself is in `flow`, on a
//! thread of its own; this side only shows what it says and passes on what is pressed.

mod flow;
mod place;
#[cfg(test)]
mod snapshots;

use crate::face;
use crate::ui::{FaceData, LaunchWindow};
use flow::{Launch, Question, RealWorld, Report, World};
use fastrap_core::config::Config;
use fastrap_core::lang::tr;
use fastrap_core::screen::Screen;
use fastrap_core::{Context, Result, deploy, link::Link, log, paths::Paths, storage, system};
use slint::winit_030::winit;
use slint::{CloseRequestResponse, ComponentHandle, Timer, TimerMode};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Once shown, the window stays at least this long, so it never only flickers.
const SHORTEST: Duration = Duration::from_millis(600);
/// And this long after it says that something could not be done.
const NOTE_TIME: Duration = Duration::from_millis(2500);

/// What the work has said so far.
#[derive(Default)]
struct View {
    status: String,
    done: Option<f32>,
    note: String,
    game: Option<String>,
    downloading: bool,
    question: Option<Question>,
    answer: Option<bool>,
    failed: Option<String>,
    finished: bool,
}

struct Shared {
    view: Mutex<View>,
    answered: Condvar,
    cancel: AtomicBool,
}

impl Shared {
    fn view(&self) -> MutexGuard<'_, View> {
        self.view.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn answer(&self, yes: bool) {
        let mut view = self.view();
        view.question = None;
        view.answer = Some(yes);
        self.answered.notify_all();
    }

    fn cancel(&self) {
        self.cancel.store(true, Relaxed);
        self.answer(false);
    }
}

impl Report for Shared {
    fn status(&self, text: &str) {
        let mut view = self.view();
        view.status = text.into();
        view.done = None;
    }

    fn progress(&self, done: f32) {
        self.view().done = (done >= 0.0).then_some(done);
    }

    fn downloading(&self) {
        self.view().downloading = true;
    }

    fn note(&self, text: &str) {
        self.view().note = text.into();
    }

    fn game(&self, name: String) {
        self.view().game = Some(name);
    }

    fn ask(&self, question: Question) -> bool {
        let mut view = self.view();
        if self.cancel.load(Relaxed) {
            return false;
        }
        view.answer = None;
        view.question = Some(question);
        while view.answer.is_none() {
            view = self.answered.wait(view).unwrap_or_else(|e| e.into_inner());
        }
        view.answer == Some(true) && !self.cancel.load(Relaxed)
    }

    fn finished(&self) {
        self.view().finished = true;
    }
}

type Work = Arc<dyn Fn(&Arc<Shared>) + Send + Sync>;

/// What the window currently shows, to redraw only on a change.
#[derive(Debug, Clone, Default, PartialEq)]
struct Shown {
    status: String,
    note: String,
    game: Option<String>,
    question: Option<Question>,
    failed: Option<String>,
}

struct Controller {
    screen: Screen,
    work: Work,
    shared: Arc<Shared>,
    worker: Option<JoinHandle<()>>,
    window: Option<LaunchWindow>,
    monitor: place::Monitor,
    shown: Shown,
    opened: Instant,
    noted: Option<Instant>,
    /// The player closed it, or it has done its job.
    dismissed: bool,
    /// Where the window belongs, until it exists and has been put there.
    unplaced: Option<(place::Area, f32)>,
    /// The window could not be opened; the launch finishes without one.
    windowless: bool,
}

fn start(work: &Work, shared: &Arc<Shared>) -> Option<JoinHandle<()>> {
    let (work, mine) = (work.clone(), shared.clone());
    std::thread::Builder::new().name("launch".into()).spawn(move || work(&mine)).map_err(|e| {
        shared.view().failed = Some(format!("Windows could not start the work: {e}. Try again"));
    })
    .ok()
}

fn question_words(question: &Question) -> (&'static str, String, &'static str, &'static str) {
    match question {
        Question::AlreadyRunning => (
            "You are in a game",
            "Opening another one closes it.".into(),
            "Open anyway",
            "Cancel",
        ),
        Question::Channel { wanted, current } => (
            "Switch Roblox channel?",
            format!("The website asks for the channel {wanted}. You are on {current}. Other channels can be broken."),
            "Switch",
            "Stay on mine",
        ),
    }
}

impl Controller {
    fn data(&self) -> FaceData {
        let shown = &self.shown;
        let mut data = face::data(&self.screen, shown.game.as_deref(), &shown.status, 1.0);
        data.note = tr(&shown.note).into();
        if let Some(error) = &shown.failed {
            face::message(&mut data, "Roblox could not start", error, "Try again", "Close");
        } else if let Some(question) = &shown.question {
            let (title, text, primary, dismiss) = question_words(question);
            face::message(&mut data, title, &text, primary, dismiss);
        }
        data
    }

    fn area(&self) -> place::Area {
        let message = self.shown.failed.is_some() || self.shown.question.is_some();
        place::rect(&self.monitor, &self.screen.place, face::dimensions(&self.screen, message))
    }

    /// Fills the window and, when its size changes, moves it.
    fn fill(&mut self) {
        let Some(window) = &self.window else { return };
        let area = self.area();
        let scale = self.monitor.scale;
        let size = (area.width as f32 / scale, area.height as f32 / scale);
        let mut data = self.data();
        face::sharpen(&mut data, &self.screen, size, scale);
        window.set_face(data);
        window.set_face_width(size.0);
        window.set_face_height(size.1);
        self.unplaced = Some((area, face::radius(&self.screen) * scale));
        self.place();
    }

    fn place(&mut self) {
        let Some(window) = &self.window else { return };
        let Some(handle) = place::handle(window.window()) else { return };
        if let Some((area, radius)) = self.unplaced.take() {
            place::apply(handle, area, radius, self.screen.on_top);
            if self.shown.failed.is_some() || self.shown.question.is_some() {
                place::flash(handle);
            }
        }
    }

    fn open(&mut self, this: &Rc<RefCell<Controller>>) -> Result<()> {
        let area = self.area();
        NEXT.with(|next| *next.borrow_mut() = Some(Next { area, active: !place::fullscreen_in_front(), on_top: self.screen.on_top }));
        let window = LaunchWindow::new().context("Could not open the launch screen")?;
        crate::speech::apply();
        let weak = Rc::downgrade(this);
        window.on_cancel(move || {
            if let Some(this) = weak.upgrade() {
                this.borrow_mut().pressed_cancel();
            }
        });
        let weak = Rc::downgrade(this);
        window.on_proceed(move || {
            if let Some(this) = weak.upgrade() {
                this.borrow_mut().pressed_proceed();
            }
        });
        let weak = Rc::downgrade(this);
        window.window().on_close_requested(move || {
            if let Some(this) = weak.upgrade()
                && let Ok(mut this) = this.try_borrow_mut()
            {
                this.dismiss();
            }
            CloseRequestResponse::HideWindow
        });
        window.set_done(-1.0);
        self.window = Some(window);
        self.opened = Instant::now();
        self.fill();
        if let Some(window) = &self.window {
            window.show().context("Could not show the launch screen")?;
        }
        self.place();
        Ok(())
    }

    fn dismiss(&mut self) {
        self.dismissed = true;
        self.shared.cancel();
        if let Some(window) = &self.window {
            let _ = window.hide();
        }
    }

    fn pressed_cancel(&mut self) {
        // "No" to a channel only means staying on this one; the launch goes on.
        if self.shown.failed.is_none() && matches!(self.shown.question, Some(Question::Channel { .. })) {
            self.shared.answer(false);
        } else {
            self.dismiss();
        }
    }

    fn pressed_proceed(&mut self) {
        if self.shown.failed.is_some() {
            *self.shared.view() = View::default();
            self.shared.cancel.store(false, Relaxed);
            self.noted = None;
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            self.worker = start(&self.work, &self.shared);
        } else if self.shown.question.is_some() {
            self.shared.answer(true);
        }
    }

    fn tick(&mut self, this: &Rc<RefCell<Controller>>) {
        let (shown, done, downloading, finished) = {
            let view = self.shared.view();
            let shown = Shown {
                status: view.status.clone(),
                note: view.note.clone(),
                game: view.game.clone(),
                question: view.question.clone(),
                failed: view.failed.clone(),
            };
            (shown, view.done, view.downloading, view.finished)
        };
        if self.dismissed {
            self.quit_when_done();
            return;
        }
        let changed = shown != self.shown;
        if !shown.note.is_empty() && self.noted.is_none() {
            self.noted = Some(Instant::now());
        }
        self.shown = shown;
        let ended = self.worker.as_ref().is_none_or(JoinHandle::is_finished);
        let needed = !self.screen.only_downloads
            || downloading
            || self.shown.question.is_some()
            || self.shown.failed.is_some()
            || !self.shown.note.is_empty();
        // A launch that is already over needs no window.
        if self.window.is_none() && needed && !finished && (!ended || self.shown.failed.is_some()) {
            if let Err(e) = self.open(this) {
                log::line(e);
                self.window = None;
                self.windowless = true;
                self.dismissed = true;
                let _ = slint::quit_event_loop();
                return;
            }
        } else if changed {
            self.fill();
        }
        self.place();
        if let Some(window) = &self.window {
            window.set_done(done.unwrap_or(-1.0));
        }
        if self.shown.failed.is_some() {
            return;
        }
        // Over when Roblox is there, or when the work ended without it: the player said no.
        let over = finished || ended;
        let seen_enough = self.window.is_none()
            || (self.opened.elapsed() >= SHORTEST && self.noted.is_none_or(|at| at.elapsed() >= NOTE_TIME));
        if over && seen_enough {
            self.dismissed = true;
            if let Some(window) = &self.window {
                let _ = window.hide();
            }
            self.quit_when_done();
        }
    }

    /// The work may still be tidying up after the window has gone.
    fn quit_when_done(&self) {
        if self.worker.as_ref().is_none_or(JoinHandle::is_finished) {
            let _ = slint::quit_event_loop();
        }
    }
}

/// How the next window has to be created, read by the hook Slint calls for it.
#[derive(Clone, Copy)]
struct Next {
    area: place::Area,
    active: bool,
    on_top: bool,
}

thread_local!(static NEXT: RefCell<Option<Next>> = const { RefCell::new(None) });

fn choose_backend() -> Result<()> {
    slint::BackendSelector::new()
        .with_winit_window_attributes_hook(|attributes| {
            let Some(next) = NEXT.with(|next| *next.borrow()) else { return attributes };
            let level = if next.on_top { winit::window::WindowLevel::AlwaysOnTop } else { winit::window::WindowLevel::Normal };
            attributes
                .with_active(next.active)
                .with_window_level(level)
                .with_position(winit::dpi::PhysicalPosition::new(next.area.x, next.area.y))
        })
        .select()
        .context("Could not start the launch screen")
}

/// Sees the work through without a window. There is nobody to ask, so the answer to
/// anything is no. An error is what the launch itself failed with.
fn without_window(shared: &Arc<Shared>, worker: Option<JoinHandle<()>>) -> Result<()> {
    while worker.as_ref().is_some_and(|w| !w.is_finished()) {
        let asked = shared.view().question.clone();
        if let Some(question) = asked {
            shared.answer(false);
            if question == Question::AlreadyRunning {
                shared.view().failed = Some("You are in a game, and the launch screen could not open to ask about leaving it. Close Roblox and try again".into());
            }
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    if let Some(worker) = worker {
        let _ = worker.join();
    }
    shared.view().failed.take().map_or(Ok(()), |e| Err(fastrap_core::Error(e)))
}

/// Shows the launch screen while `work` runs, until it is over or closed. A screen that
/// cannot be shown never stops the launch.
fn show(screen: Screen, work: Work) -> Result<()> {
    let shared = Arc::new(Shared { view: Mutex::default(), answered: Condvar::new(), cancel: AtomicBool::new(false) });
    let worker = start(&work, &shared);
    // Also tells Windows that this program handles display scaling itself.
    if let Err(e) = choose_backend() {
        log::line(e);
        return without_window(&shared, worker);
    }
    let controller = Rc::new(RefCell::new(Controller {
        screen,
        work,
        shared: shared.clone(),
        worker,
        window: None,
        monitor: place::mouse_monitor(),
        shown: Shown::default(),
        opened: Instant::now(),
        noted: None,
        dismissed: false,
        unplaced: None,
        windowless: false,
    }));
    // The first look at once, so the window is there without waiting for the timer.
    let tick = {
        let controller = controller.clone();
        move || {
            // A button handler may be running; the next tick is soon enough.
            if let Ok(mut c) = controller.try_borrow_mut() {
                c.tick(&controller);
            }
        }
    };
    tick();
    if !controller.borrow().windowless {
        let timer = Timer::default();
        timer.start(TimerMode::Repeated, Duration::from_millis(30), tick);
        if let Err(e) = slint::run_event_loop_until_quit() {
            log::line(format!("The launch screen stopped working: {e}"));
            controller.borrow_mut().windowless = true;
        }
        timer.stop();
    }

    let mut controller = controller.borrow_mut();
    controller.window = None;
    let worker = controller.worker.take();
    if controller.windowless {
        return without_window(&shared, worker);
    }
    if let Some(worker) = worker {
        let _ = worker.join();
    }
    Ok(())
}

pub fn run(paths: Paths, link: Link) -> Result<()> {
    log::line(format!("Launching: {}", link.describe()));
    let config = Config::load(&paths.config()).unwrap_or_default();
    let poster = link.place.and_then(|place| crate::window::poster_game(&paths, &config, Some(place)));
    let mut screen = config.setup.screen;
    if let Some(game) = &poster {
        screen.picture.clone_from(&game.cover);
    }
    let world: Arc<dyn World> = Arc::new(RealWorld);
    show(screen, Arc::new(move |shared| {
        if let Some(game) = &poster {
            shared.game(game.name.clone());
        }
        // Read again on "Try again", so a setting changed meanwhile counts.
        let report: Arc<dyn Report> = shared.clone();
        let done = Config::load(&paths.config()).and_then(|config| {
            let what = Launch { paths: paths.clone(), config, link: link.clone() };
            flow::launch(&what, &world, &report, &shared.cancel)
        });
        if let Err(e) = done {
            log::line(&e);
            shared.view().failed = Some(e.0);
        }
    }))
}

/// The page to press Play on, when a game picked in Fastrap has to go through the website.
/// Only that button signs Roblox in with the account in the browser: it answers with a link
/// of its own, which starts another Fastrap with `run`.
pub fn sign_in_page(paths: &Paths, config: &Config, link: &Link) -> Option<String> {
    let wanted = match config.browser_login.as_str() {
        "always" => true,
        "never" => false,
        _ => storage::signed_out(paths),
    };
    link.website().filter(|_| wanted && system::owns_links(paths))
}

/// Starts a game picked in Fastrap.
pub fn game(paths: Paths, link: Link) -> Result<()> {
    let config = Config::load(&paths.config()).unwrap_or_default();
    let Some(page) = sign_in_page(&paths, &config, &link) else { return run(paths, link) };
    log::line(format!("Opening the website to sign in: {}", link.describe()));
    system::open(&page);
    Ok(())
}

/// Gets a new Roblox before anyone waits for it. Quiet: a problem is left to the next launch.
/// The caller makes sure that no game is being played, which a download would slow down.
pub fn fetch_ahead(paths: &Paths, channel: &str, cancel: &AtomicBool) {
    match deploy::ahead(paths, channel, cancel) {
        Ok(Some(new)) => log::line(format!("Roblox {} was fetched ahead of time", new.version)),
        Ok(None) => {}
        Err(_) if cancel.load(Relaxed) => {}
        Err(e) => log::line(format!("Fetching a new Roblox ahead of time did not work: {e}")),
    }
}

pub fn try_screen(paths: Paths) -> Result<()> {
    let config = Config::load(&paths.config()).unwrap_or_default();
    let poster = crate::window::poster_game(&paths, &config, None);
    let mut screen = config.setup.screen;
    if let Some(game) = &poster {
        screen.picture.clone_from(&game.cover);
    }
    screen.only_downloads = false;
    show(screen, Arc::new(move |shared| {
        shared.game(poster.as_ref().map_or_else(|| "Your game".into(), |game| game.name.clone()));
        pretend(shared);
    }))
}

/// About six seconds of what a launch with an update looks like.
fn pretend(shared: &Arc<Shared>) {
    let pause = |milliseconds: u64| {
        let end = Instant::now() + Duration::from_millis(milliseconds);
        while Instant::now() < end && !shared.cancel.load(Relaxed) {
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    shared.status("Checking for a new version");
    pause(1200);
    shared.status("Downloading Roblox");
    for step in 0..=100u16 {
        shared.progress(f32::from(step) / 100.0);
        pause(28);
    }
    shared.status("Getting your setup ready");
    pause(1000);
    shared.status("Starting Roblox");
    pause(1000);
    shared.finished();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_window_the_launch_still_runs_to_its_end() {
        let ran = Arc::new(AtomicBool::new(false));
        let seen = ran.clone();
        let work: Work = Arc::new(move |shared| {
            assert!(!shared.ask(Question::Channel { wanted: "a".into(), current: "b".into() }));
            std::thread::sleep(Duration::from_millis(100));
            seen.store(true, Relaxed);
        });
        let fresh = || Arc::new(Shared { view: Mutex::default(), answered: Condvar::new(), cancel: AtomicBool::new(false) });
        let shared = fresh();
        assert!(without_window(&shared, start(&work, &shared)).is_ok());
        assert!(ran.load(Relaxed));

        let work: Work = Arc::new(|shared| shared.view().failed = Some("No disk space".into()));
        let shared = fresh();
        assert_eq!(without_window(&shared, start(&work, &shared)).unwrap_err().0, "No disk space");
    }
}
