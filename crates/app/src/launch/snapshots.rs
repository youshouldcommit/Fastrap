//! Draws the launch screen without a window and checks what comes out. With
//! `FASTRAP_CAPTURES` naming a folder, the pictures are also saved there:
//! `FASTRAP_CAPTURES=docs/design/captures/launch cargo test -p fastrap snapshots`.

use crate::face;
use crate::ui::{FaceData, LaunchWindow};
use fastrap_core::screen::Screen;
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, PhysicalSize, PlatformError, Rgb8Pixel};
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.0.clone())
    }

    /// Frozen, so moving progress looks the same every time.
    fn duration_since_start(&self) -> Duration {
        Duration::from_millis(900)
    }
}

struct Case {
    name: &'static str,
    screen: Screen,
    data: FaceData,
    done: f32,
}

fn case(name: &'static str, screen: Screen, game: Option<&str>, status: &str, done: f32) -> Case {
    let data = face::data(&screen, game, status, 1.0);
    Case { name, screen, data, done }
}

fn preset(name: &str) -> Screen {
    Screen::preset(name).unwrap()
}

const LONG: &str = "[UPDATE 12] Tower of Impossibly Long Names: Mega Obby Simulator Tycoon X";
const DOWNLOADING: &str = "Downloading Roblox";

fn cases(picture: &std::path::Path) -> Vec<Case> {
    let mut all: Vec<Case> = Screen::PRESETS
        .into_iter()
        .map(|name| case(name, preset(name), Some("Jailbreak"), DOWNLOADING, 0.42))
        .collect();

    let long = Screen { picture: Some(picture.into()), ..preset("Poster") };
    all.push(case("hard-long-name", long, Some(LONG), DOWNLOADING, 0.7));
    let bare = Screen { show_logo: false, show_title: false, show_status: false, ..preset("Card") };
    all.push(case("hard-bare", bare, None, DOWNLOADING, 0.25));
    let screen = preset("Strip");
    let mut data = face::data(&screen, None, "", 1.0);
    face::message(
        &mut data,
        "Roblox could not start",
        "Could not download Roblox (content-textures2.zip): the file arrived damaged. Check your internet connection and try again",
        "Try again",
        "Close",
    );
    all.push(Case { name: "hard-error", screen, data, done: -1.0 });
    all
}

/// Cases that are only looked at, not kept: other shapes, sizes and states.
fn more(picture: &std::path::Path) -> Vec<Case> {
    let mut all = Vec::new();
    let mut note = case("note-card", preset("Card"), None, "Starting Roblox", -1.0);
    note.data.note = "nope.ttf is missing. Pick the font again".into();
    all.push(note);
    let mut note = case("note-strip", preset("Strip"), None, "Starting Roblox", -1.0);
    note.data.note = "2 changes could not be made. C:\\Users\\someone\\Pictures\\a-very-long-file-name.png is missing".into();
    all.push(note);
    let mut ask = case("ask-card", preset("Card"), None, "", -1.0);
    face::message(&mut ask.data, "Roblox is already running", "Opening another game usually closes the one you are in.", "Open anyway", "Cancel");
    all.push(ask);
    for (name, base) in [("ask-poster", "Poster"), ("ask-curtain", "Curtain"), ("error-paper", "Paper")] {
        let mut ask = case(name, preset(base), None, "", -1.0);
        face::message(&mut ask.data, "Switch Roblox channel?", "The website asks for the channel zbeta. You are on production. Other channels can be broken.", "Switch", "Stay on mine");
        all.push(ask);
    }
    for (name, size) in [("small", 0.6), ("big", 2.0)] {
        for base in ["Card", "Strip", "Poster"] {
            let screen = Screen { size, show_percent: true, ..preset(base) };
            let name = Box::leak(format!("{name}-{base}").into_boxed_str());
            all.push(case(name, screen, Some(LONG), DOWNLOADING, 0.42));
        }
    }
    let long = |base: &str| Screen { title: "{game}".into(), ..preset(base) };
    all.push(case("long-strip", long("Strip"), Some(LONG), "Checking for a new version", -1.0));
    all.push(case("long-card", long("Card"), Some(LONG), "Checking for a new version", -1.0));
    all.push(case("long-curtain", long("Curtain"), Some(LONG), "Getting your setup ready", -1.0));
    let ring = Screen { progress: fastrap_core::screen::Progress::Ring, show_percent: true, ..preset("Card") };
    all.push(case("ring-card", ring.clone(), None, DOWNLOADING, 0.66));
    all.push(case("ring-card-bare", Screen { show_logo: false, ..ring.clone() }, None, DOWNLOADING, -1.0));
    all.push(case("ring-poster", Screen { shape: fastrap_core::screen::Shape::Poster, ..ring.clone() }, None, DOWNLOADING, 0.3));
    all.push(case("ring-curtain", Screen { shape: fastrap_core::screen::Shape::Full, ..ring }, None, DOWNLOADING, 0.8));
    all.push(case("picture-card", Screen { picture: Some(picture.into()), ..preset("Card") }, None, DOWNLOADING, 0.5));
    all.push(case("nologo-strip", Screen { show_logo: false, ..preset("Strip") }, None, DOWNLOADING, 0.5));
    all.push(case("nologo-poster", Screen { show_logo: false, ..preset("Poster") }, Some("Jailbreak"), DOWNLOADING, 0.5));
    all.push(case("nostatus-strip", Screen { show_status: false, ..preset("Strip") }, None, DOWNLOADING, 0.5));
    all
}

/// The window's pixels on a plain grey desktop, with the corners cut as the window's
/// shape cuts them.
fn framed(pixels: &[Rgb8Pixel], width: usize, height: usize, radius: f32) -> image::RgbImage {
    let margin = 16;
    let mut out = image::RgbImage::from_pixel((width + 2 * margin) as u32, (height + 2 * margin) as u32, image::Rgb([104, 110, 122]));
    for (i, p) in pixels.iter().enumerate() {
        let (x, y) = (i % width, i / width);
        let dx = (radius - (x as f32 + 0.5)).max(x as f32 + 0.5 - (width as f32 - radius)).max(0.0);
        let dy = (radius - (y as f32 + 0.5)).max(y as f32 + 0.5 - (height as f32 - radius)).max(0.0);
        if dx * dx + dy * dy <= radius * radius {
            out.put_pixel((x + margin) as u32, (y + margin) as u32, image::Rgb([p.r, p.g, p.b]));
        }
    }
    out
}

#[test]
fn every_launch_screen_draws() {
    let dir = tempfile::tempdir().unwrap();
    let picture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../assets/stage/scene.png");
    let kept = std::env::var_os("FASTRAP_CAPTURES").map(|folder| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(folder));
    let extra = std::env::var_os("FASTRAP_CAPTURES_MORE").map(PathBuf::from);

    let adapter = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(adapter.clone()))).unwrap();
    let window = LaunchWindow::new().unwrap();
    window.show().unwrap();

    let mut all: Vec<(Case, bool)> = cases(&picture).into_iter().map(|c| (c, true)).collect();
    all.extend(more(&picture).into_iter().map(|c| (c, false)));
    for (case, keep) in all {
        let message = case.data.message;
        let (width, height) = face::dimensions(&case.screen, message).unwrap_or((1280.0, 720.0));
        for scale in [1.0f32, 1.5] {
            let size = PhysicalSize::new((width * scale).round() as u32, (height * scale).round() as u32);
            adapter.window().dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: scale });
            adapter.set_size(size);
            window.set_face_width(width);
            window.set_face_height(height);
            let mut data = case.data.clone();
            face::sharpen(&mut data, &case.screen, (width, height), scale);
            window.set_face(data);
            window.set_done(case.done);
            slint::platform::update_timers_and_animations();
            adapter.request_redraw();
            let mut pixels = vec![Rgb8Pixel::default(); (size.width * size.height) as usize];
            assert!(adapter.draw_if_needed(|renderer| {
                renderer.render(&mut pixels, size.width as usize);
            }));
            let first = pixels[0];
            assert!(pixels.iter().any(|p| *p != first), "{} drew nothing", case.name);
            let framed = framed(&pixels, size.width as usize, size.height as usize, face::radius(&case.screen) * scale);
            let folder = if keep { kept.as_ref() } else { extra.as_ref() };
            let folder = folder.cloned().unwrap_or_else(|| dir.path().to_path_buf());
            std::fs::create_dir_all(&folder).unwrap();
            let file = folder.join(format!("{}-{}.png", case.name.to_lowercase(), (scale * 100.0) as u32));
            framed.save(&file).unwrap();
            assert!(std::fs::metadata(&file).unwrap().len() < 300 * 1024, "{} is too large", file.display());
        }
    }
}
