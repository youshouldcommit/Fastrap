//! Debug builds can draw the window into a PNG with a given config, size, page and search,
//! to check the layout without clicking through it. Nothing is written or started, and no
//! real window opens, so it cannot take the keyboard away from whatever is in use.
//!
//! `fastrap --capture out.png [--size 1360x800] [--page Graphics] [--search fps] [--scale 1.5]
//! [--look Paper] [--config file.json] [--select id] [--welcome] [--do "step;step"]`
//! Add `--frames 120` to time complete software redraws after the images arrive.

use super::app::{Options, with_app};
use super::model::page_of;
use crate::ui;
use fastrap_core::config::{Config, Look};
use fastrap_core::{Context as _, Result, settings};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{EventLoopProxy, Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, Rgb8Pixel, SharedString};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

type Task = Box<dyn FnOnce() + Send>;

thread_local! {
    static WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
}

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
    tasks: Receiver<Task>,
    send: Sender<Task>,
    quit: std::sync::Arc<AtomicBool>,
    started: Instant,
}

struct Proxy {
    send: Sender<Task>,
    quit: std::sync::Arc<AtomicBool>,
}

impl EventLoopProxy for Proxy {
    fn quit_event_loop(&self) -> std::result::Result<(), slint::EventLoopError> {
        self.quit.store(true, SeqCst);
        Ok(())
    }

    fn invoke_from_event_loop(&self, task: Task) -> std::result::Result<(), slint::EventLoopError> {
        self.send.send(task).map_err(|_| slint::EventLoopError::EventLoopTerminated)
    }
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> std::result::Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> Duration {
        self.started.elapsed()
    }

    fn new_event_loop_proxy(&self) -> Option<Box<dyn EventLoopProxy>> {
        Some(Box::new(Proxy { send: self.send.clone(), quit: self.quit.clone() }))
    }

    fn run_event_loop(&self) -> std::result::Result<(), slint::PlatformError> {
        while !self.quit.load(SeqCst) {
            slint::platform::update_timers_and_animations();
            while let Ok(task) = self.tasks.try_recv() {
                task();
            }
            // Drawing is what lets layouts settle and `changed` handlers run.
            draw(&self.window);
            std::thread::sleep(Duration::from_millis(8));
        }
        Ok(())
    }
}

fn draw(window: &MinimalSoftwareWindow) -> (Vec<Rgb8Pixel>, PhysicalSize) {
    let size = window.size();
    let width = size.width as usize;
    let mut pixels = vec![Rgb8Pixel::default(); width * size.height as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width);
    });
    (pixels, size)
}

/// Must run before the first window is made.
pub fn headless() -> Result<()> {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    WINDOW.with(|w| *w.borrow_mut() = Some(window.clone()));
    let (send, tasks) = channel();
    let platform = Headless { window, tasks, send, quit: Default::default(), started: Instant::now() };
    slint::platform::set_platform(Box::new(platform)).map_err(|_| "The off-screen window could not be set up".into())
}

pub struct Capture {
    to: PathBuf,
    frames: usize,
    size: (f32, f32),
    page: Option<String>,
    search: String,
    scale: Option<f32>,
    look: Option<String>,
    config: Option<PathBuf>,
    select: String,
    pub welcome: bool,
    /// Input sent before the picture is taken.
    script: String,
}

impl Capture {
    pub fn from_args(args: Vec<String>) -> Result<Option<Capture>> {
        let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
        let Some(to) = value("--capture") else { return Ok(None) };
        let frames = match value("--frames") {
            Some(n) => n.parse::<usize>().ok().filter(|n| (1..=1000).contains(n)).ok_or("Choose between 1 and 1000 frames")?,
            None => 0,
        };
        let size = value("--size")
            .and_then(|s| s.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
            // The welcome page finds its own size.
            .unwrap_or(if args.iter().any(|a| a == "--welcome") { (0.0, 0.0) } else { super::platform::MAIN });
        Ok(Some(Capture {
            to: to.into(),
            frames,
            size,
            page: value("--page"),
            search: value("--search").unwrap_or_default(),
            scale: value("--scale").and_then(|s| s.parse().ok()),
            look: value("--look"),
            config: value("--config").map(Into::into),
            select: value("--select").unwrap_or_default(),
            welcome: args.iter().any(|a| a == "--welcome"),
            script: value("--do").unwrap_or_default(),
        }))
    }

    pub fn apply(&self, options: &mut Options) -> Result<()> {
        options.read_only = true;
        if let Some(path) = &self.config {
            let text = std::fs::read(path).context(format!("Could not read {}", path.display()))?;
            options.config = serde_json::from_slice::<Config>(&text).context("That config does not parse")?;
        }
        if let Some(name) = &self.look {
            options.config.look = Look::preset(name).ok_or("There is no look of that name")?;
        }
        if let Some(scale) = self.scale {
            options.config.look.scale = scale;
        }
        options.selected = self.select.clone();
        options.view = self.page.as_deref().and_then(page_of).or_else(|| settings::find(&self.select).map(|i| i.page));
        options.query = self.search.clone();
        Ok(())
    }

    /// Returns the timer that has to live until the picture is taken.
    pub fn start(self, window: &ui::SettingsWindow) -> Rc<slint::Timer> {
        window.window().dispatch_event(WindowEvent::WindowActiveChanged(true));
        if self.size.0 > 0.0 {
            window.window().set_size(slint::LogicalSize::new(self.size.0, self.size.1));
        }
        if !self.search.is_empty() {
            window.invoke_set_search(self.search.as_str().into());
        }
        let timer = Rc::new(slint::Timer::default());
        let weak = window.as_weak();
        let mut steps: Vec<String> = self.script.split(';').filter(|s| !s.is_empty()).map(String::from).collect();
        steps.reverse();
        let (to, mut quiet) = (self.to.clone(), 0);
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(120), move || {
            let Some(window) = weak.upgrade() else { return };
            quiet += 1;
            // Wait for the window to settle, then one step at a time, then for the pictures.
            if quiet < 4 {
                return;
            }
            if let Some(step) = steps.pop() {
                play(&window, &step);
                quiet = 2;
                return;
            }
            let mut waiting = false;
            with_app(|app| waiting = app.pictures.waiting());
            if waiting && quiet < 60 {
                return;
            }
            if quiet < 7 {
                return;
            }
            if let Err(e) = snapshot(&to, self.frames) {
                eprintln!("{e}");
            }
            let _ = slint::quit_event_loop();
        });
        timer
    }
}

/// `click:x,y` `drag:x,y,x2,y2` `move:x,y` `wheel:x,y,dy` `text:abc` `key:ctrl+z|tab|enter|...`
/// `act:verb|id|value` `updated:1.2.0` `trouble:Avatar`
fn play(window: &ui::SettingsWindow, step: &str) {
    let send = |e: WindowEvent| window.window().dispatch_event(e);
    let button = PointerEventButton::Left;
    let tap = |text: SharedString| {
        send(WindowEvent::KeyPressed { text: text.clone() });
        send(WindowEvent::KeyReleased { text });
    };
    let (what, rest) = step.split_once(':').unwrap_or((step, ""));
    let n: Vec<f32> = rest.split(',').filter_map(|v| v.parse().ok()).collect();
    let at = |i: usize| LogicalPosition::new(n.get(i).copied().unwrap_or(0.0), n.get(i + 1).copied().unwrap_or(0.0));
    match what {
        "move" => send(WindowEvent::PointerMoved { position: at(0) }),
        "click" | "drag" => {
            let end = if what == "drag" { at(2) } else { at(0) };
            send(WindowEvent::PointerMoved { position: at(0) });
            send(WindowEvent::PointerPressed { position: at(0), button });
            send(WindowEvent::PointerMoved { position: end });
            send(WindowEvent::PointerReleased { position: end, button });
        }
        "wheel" => {
            let delta_y = n.get(2).copied().unwrap_or(0.0);
            send(WindowEvent::PointerMoved { position: at(0) });
            send(WindowEvent::PointerScrolled { position: at(0), delta_x: 0.0, delta_y });
        }
        "text" => rest.chars().for_each(|c| tap(c.to_string().into())),
        "key" => {
            let (control, name) = rest.strip_prefix("ctrl+").map_or((false, rest), |r| (true, r));
            let key: SharedString = match name {
                "tab" => Key::Tab.into(),
                "enter" => Key::Return.into(),
                "esc" => Key::Escape.into(),
                "right" => Key::RightArrow.into(),
                "down" => Key::DownArrow.into(),
                "space" => " ".into(),
                other => other.into(),
            };
            if control {
                send(WindowEvent::KeyPressed { text: Key::Control.into() });
            }
            tap(key);
            if control {
                send(WindowEvent::KeyReleased { text: Key::Control.into() });
            }
        }
        "updated" => with_app(|app| app.offer_release(fastrap_core::update::Release::from_tag(rest.into()), super::releases::Check::Manual)),
        "trouble" => with_app(|app| app.trouble(rest)),
        "act" => {
            let mut parts = rest.split('|');
            let (verb, id, value) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().unwrap_or(""));
            with_app(|app| app.act(verb, id, value));
        }
        _ => {}
    }
}

fn snapshot(to: &Path, frames: usize) -> Result<()> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    use image::{ExtendedColorType, ImageEncoder};
    let window = WINDOW.with(|w| w.borrow().clone()).ok_or("There is no window to capture")?;
    let (mut pixels, size) = draw(&window);
    if frames > 0 {
        // Reuse the target. File encoding and desktop presentation aren't rendering work.
        let mut times = Vec::with_capacity(frames);
        for _ in 0..frames {
            window.request_redraw();
            let start = Instant::now();
            if !window.draw_if_needed(|renderer| { renderer.render(&mut pixels, size.width as usize); }) {
                return Err("The window did not redraw".into());
            }
            times.push(start.elapsed().as_secs_f64() * 1000.0);
        }
        times.sort_unstable_by(f64::total_cmp);
        let mean = times.iter().sum::<f64>() / frames as f64;
        let p95 = times[(frames * 95).div_ceil(100) - 1];
        println!("redraw size={}x{} frames={frames} mean_ms={mean:.3} p95_ms={p95:.3}", size.width, size.height);
    }
    let bytes: Vec<u8> = pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    let file = std::fs::File::create(to).context("Could not save the capture")?;
    PngEncoder::new_with_quality(std::io::BufWriter::new(file), CompressionType::Best, FilterType::Adaptive)
        .write_image(&bytes, size.width, size.height, ExtendedColorType::Rgb8)
        .context("Could not save the capture")
}
