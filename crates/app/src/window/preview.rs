//! The pictures of the window, drawn on a thread of their own, and the panel on the right.

use crate::cover::paint::{self as loading, Facts};
use crate::hud::paint::{self, Reading};
use crate::miniature::{self, Files, Parts};
use crate::pictures::{self, Fonts, Stage};
use fastrap_core::cursor::Cursor;
use fastrap_core::hud::{Dots, Hud, Map};
use fastrap_core::icons::Icons;
use fastrap_core::lang;
use fastrap_core::loading::Loading;
use fastrap_core::sky::Sky;
use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

/// Kept pictures before the cache starts over; dragging a color makes many.
const KEPT: usize = 300;
const CHAT: [&str; 2] = ["mara: nice shot", "you: gg"];
const EMOJI: [char; 3] = ['😀', '🔥', '🎉'];

#[derive(Debug, Clone)]
pub enum Job {
    /// `small` for the one in tiles, which exists beside the large one.
    Scene { w: u32, h: u32, radius: u32, dot: f32, sky: Sky, small: bool },
    Chat { file: PathBuf, emoji: Option<PathBuf>, size: u32, line: u32 },
    Pointer { cursor: Cursor, size: u32 },
    Tile { cursor: Cursor, size: u32 },
    Sample { file: PathBuf, size: u32, color: String },
    /// The overlay, as large as fits in `w` by `h` but no larger than `most`.
    Hud { hud: Box<Hud>, fps: f32, w: u32, h: u32, most: f32, slot: u8 },
    Hero { file: Option<PathBuf>, w: u32, h: u32, radius: f32, fade: [u8; 3] },
    Cover { file: PathBuf, w: u32, h: u32, radius: f32 },
    /// The Roblox app in small. `Tile` pictures are of the parts that tell looks apart.
    App { parts: Box<Parts>, files: Files, facts: Box<Facts>, w: u32, h: u32, top: u32, radius: u32 },
    AppTile { parts: Box<Parts>, look: Box<Loading>, files: Files, w: u32, h: u32, radius: u32 },
    IconTile { icons: Icons, files: Files, w: u32, h: u32 },
    /// Only the large preview uses the last game. Tiles stay stable as you switch looks.
    Loading { look: Box<Loading>, fonts: Option<PathBuf>, w: u32, h: u32, radius: u32, game: Option<Box<Facts>> },
    Map { w: u32, around: bool, dots: Dots, k: f32, colors: [String; 2] },
}

pub type Drawn = Option<SharedPixelBuffer<Rgba8Pixel>>;

pub struct Pictures {
    jobs: Sender<(String, Job)>,
    done: HashMap<String, Image>,
    asked: HashSet<String>,
}

impl Pictures {
    /// `deliver` runs on the drawing thread; `None` for pixels means the job was dropped.
    pub fn new(deliver: impl Fn(String, Option<Drawn>) + Send + 'static) -> Self {
        let (jobs, rx) = channel();
        std::thread::spawn(move || draw(rx, deliver));
        Pictures { jobs, done: HashMap::new(), asked: HashSet::new() }
    }

    /// The picture if it is ready, and asks for it if not.
    pub fn get(&mut self, job: Job) -> Option<Image> {
        // The overlay has words in it.
        let key = format!("{} {job:?}", lang::current());
        if let Some(image) = self.done.get(&key) {
            return Some(image.clone());
        }
        if self.asked.insert(key.clone()) {
            // Fails only when the drawing thread is gone, and then there is nothing to show anyway.
            let _ = self.jobs.send((key, job));
        }
        None
    }

    pub fn put(&mut self, key: String, drawn: Option<Drawn>) {
        self.asked.remove(&key);
        if let Some(drawn) = drawn {
            if self.done.len() >= KEPT {
                self.done.clear();
            }
            self.done.insert(key, drawn.map(Image::from_rgba8_premultiplied).unwrap_or_default());
        }
    }

    pub fn waiting(&self) -> bool {
        !self.asked.is_empty()
    }
}

/// Jobs that replace an older one of their kind that has not been drawn yet.
fn slot(job: &Job) -> Option<u8> {
    match job {
        Job::Scene { small: false, .. } => Some(0),
        Job::Chat { .. } => Some(1),
        Job::Pointer { .. } => Some(2),
        Job::Hud { slot, .. } if *slot == 0 => Some(3),
        Job::App { .. } | Job::Loading { game: Some(_), .. } => Some(4),
        Job::Hero { .. } => Some(5),
        Job::Scene { .. } | Job::Tile { .. } | Job::Sample { .. } | Job::Hud { .. } | Job::Map { .. } | Job::Cover { .. } | Job::AppTile { .. } | Job::IconTile { .. } | Job::Loading { .. } => None,
    }
}

fn draw(jobs: Receiver<(String, Job)>, deliver: impl Fn(String, Option<Drawn>)) {
    let (mut stage, mut little) = (Stage::default(), Stage::default());
    let mut fonts = Fonts::default();
    while let Ok(first) = jobs.recv() {
        let mut batch = vec![first];
        batch.extend(jobs.try_iter());
        let slots: Vec<Option<u8>> = batch.iter().map(|(_, j)| slot(j)).collect();
        for (i, (key, job)) in batch.into_iter().enumerate() {
            let stale = slots[i].is_some() && slots[i + 1..].contains(&slots[i]);
            if stale {
                deliver(key, None);
                continue;
            }
            let map = match job {
                Job::Scene { w, h, radius, dot, sky, small } => if small { &mut little } else { &mut stage }.render(w, h, radius as f32, dot, &sky),
                Job::Chat { file, emoji, size, line } => chat(&mut fonts, &file, emoji.as_ref(), size as f32, line as f32),
                Job::Pointer { cursor, size } => pictures::cursor(&cursor, size),
                Job::Tile { cursor, size } => pictures::cursor_tile(&cursor, size),
                Job::Hud { hud, fps, w, h, most, .. } => overlay(&mut fonts, &hud, fps, (w as f32, h as f32), most),
                Job::Map { w, around, dots, k, colors: [land, mark] } => {
                    let hud = Hud { map: if around { Map::Region } else { Map::World }, dots, ..Default::default() };
                    paint::map(&hud, &Reading::example(60.0), w as f32, k, [&land, &mark])
                }
                Job::App { parts, files, facts, w, h, top, radius } => miniature::app(&parts, &files, &facts, (w, h), top, radius as f32),
                Job::AppTile { parts, look, files, w, h, radius } => miniature::tile(&parts, &look, &files, (w, h), radius as f32),
                Job::IconTile { icons, files, w, h } => miniature::icons(&icons, &files, (w, h)),
                Job::Loading { look, fonts, w, h, radius, game } => {
                    let facts = game.map_or_else(Facts::example, |facts| *facts);
                    loading::picture(&look, &facts, (w, h), radius as f32, fonts.as_deref())
                }
                Job::Hero { file, w, h, radius, fade } => pictures::hero(file.as_deref(), w, h, radius, fade, true),
                Job::Cover { file, w, h, radius } => pictures::cover(&file, w, h, radius),
                Job::Sample { file, size, color } => fonts.text(&file, size as f32, size as f32 * 1.4, &color, &["Ag"]),
            };
            deliver(key, Some(map.as_ref().map(pictures::buffer)));
        }
    }
}

fn overlay(fonts: &mut Fonts, hud: &Hud, fps: f32, room: (f32, f32), most: f32) -> Option<tiny_skia::Pixmap> {
    let now = Reading::example(fps);
    let full = paint::draw(hud, &now, 1.0, fonts)?;
    let scale = (room.0 / full.width() as f32).min(room.1 / full.height() as f32).min(most);
    paint::draw(hud, &now, scale.max(0.05), fonts)
}

/// Two lines of chat in the chosen font, and a row of the chosen emoji below them.
fn chat(fonts: &mut Fonts, file: &std::path::Path, emoji: Option<&PathBuf>, size: f32, line: f32) -> Option<tiny_skia::Pixmap> {
    let text = fonts
        .text(file, size, line, "#FFFFFF", &CHAT)
        .or_else(|| fonts.text(&pictures::windows_font("segoeui.ttf"), size, line, "#FFFFFF", &CHAT))?;
    let Some(row) = emoji.and_then(|path| pictures::emoji(path, size * 1.1, &EMOJI)) else { return Some(text) };
    let gap = (size * 0.3) as u32;
    let mut all = tiny_skia::Pixmap::new(text.width().max(row.width()), text.height() + gap + row.height())?;
    let paint = tiny_skia::PixmapPaint::default();
    all.draw_pixmap(0, 0, text.as_ref(), &paint, tiny_skia::Transform::identity(), None);
    all.draw_pixmap(0, (text.height() + gap) as i32, row.as_ref(), &paint, tiny_skia::Transform::identity(), None);
    Some(all)
}

/// Where a launch screen of `screen` size sits inside a preview box: x, y, width, height, scale.
pub fn face_spot(dimensions: Option<(f32, f32)>, place: &str, size: (f32, f32)) -> (f32, f32, f32, f32, f32) {
    let (bw, bh) = size;
    // A whole-screen style is shown as a small screen of its own.
    let Some((w, h)) = dimensions else { return (0.0, 0.0, bw, bh, bw / 1100.0) };
    let margin = (bw * 0.06).round();
    let k = ((bw - 2.0 * margin) / w).min((bh - 2.0 * margin) / h).clamp(0.05, 1.0);
    let (fw, fh) = (w * k, h * k);
    let x = match place {
        "bottom-left" => margin,
        "bottom-right" => bw - fw - margin,
        _ => (bw - fw) / 2.0,
    };
    let y = match place {
        "top" => margin,
        "bottom" | "bottom-left" | "bottom-right" => bh - fh - margin,
        _ => (bh - fh) / 2.0,
    };
    (x, y, fw, fh, k)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_launch_screen_stays_inside_the_preview() {
        for place in ["center", "top", "bottom", "bottom-left", "bottom-right"] {
            for dims in [Some((420.0, 260.0)), Some((640.0, 300.0)), Some((920.0, 220.0))] {
                let (x, y, w, h, _) = face_spot(dims, place, (340.0, 300.0));
                assert!(x >= 0.0 && y >= 0.0 && x + w <= 340.0 && y + h <= 300.0, "{place} {x} {y} {w} {h}");
            }
        }
        assert_eq!(face_spot(None, "center", (340.0, 200.0)).2, 340.0);
    }

    #[test]
    fn newer_previews_replace_older_ones() {
        let cursor = Cursor::default();
        assert_eq!(slot(&Job::Pointer { cursor: cursor.clone(), size: 1 }), Some(2));
        assert_eq!(slot(&Job::Tile { cursor, size: 1 }), None);
    }
}
