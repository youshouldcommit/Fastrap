//! Draws the screen over Roblox while a game loads. The picture is made once; every moment only
//! asks for the parts of it that change.

use crate::pictures::{DISPLAY, Fonts, Stage as Village, gray, rgba, rounded, solid, windows_font};
use fastrap_core::lang::tr;
use fastrap_core::loading::{self, Art, Bar, Layout, Loading, Motion, Stage};
use fastrap_core::logo;
use fastrap_core::sky::Sky;
use image::imageops::FilterType;
use std::path::{Path, PathBuf};
use tiny_skia::{PremultipliedColorU8, Color, FillRule, FilterQuality, GradientStop, IntRect, LinearGradient, Paint, Pixmap, PixmapPaint, Point, Rect, SpreadMode, Stroke, Transform};

/// The words slide in from this far, and take this long.
const SLIDE: f32 = 14.0;
const ENTER: f32 = 0.42;
const AFTER: f32 = 0.09;
/// A light passes over the picture this often, and takes this long.
const LIGHT_EVERY: f32 = 4.5;
const LIGHT_FIRST: f32 = 0.7;
const LIGHT_FOR: f32 = 1.7;
/// Words smaller than this are left out of little pictures.
const LEGIBLE: f32 = 5.5;

/// What is known about the game so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facts {
    pub name: String,
    /// The city of the server.
    pub server: String,
    /// How long the player has been in this game before, ready to read.
    pub time: String,
    pub cover: Option<PathBuf>,
    /// Shows a made-up game where there is no picture, for looking at the settings.
    pub sample: bool,
}

impl Facts {
    pub fn example() -> Facts {
        Facts { name: "Jailbreak".into(), server: "Frankfurt".into(), time: "2 h 10 min".into(), cover: None, sample: true }
    }
}

/// How far everything is, in seconds since the screen appeared.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    pub t: f32,
    pub progress: f32,
    pub stage: Stage,
}

impl Moment {
    /// Everything has arrived; for pictures that do not move.
    pub const STILL: Moment = Moment { t: 1000.0, progress: 0.58, stage: Stage::Joining };
}

struct Layer {
    map: Pixmap,
    x: f32,
    y: f32,
    /// When it came, in the seconds of `Moment`.
    born: f32,
}

pub struct Painter {
    look: Loading,
    width: u32,
    height: u32,
    k: f32,
    /// The pixels the bottom corners of the window are rounded by.
    round: f32,
    /// Two of what `text` writes: the usual weight and the one for names.
    files: (PathBuf, PathBuf),
    fonts: Fonts,
    base: Pixmap,
    layers: Vec<Layer>,
    status: [Option<Layer>; 3],
    bar: Option<Rect>,
    /// When the card with the game's picture came.
    carded: f32,
    facts: Facts,
}

/// From 0 to 1, quickly at first.
fn ease(t: f32) -> f32 {
    let left = 1.0 - t.clamp(0.0, 1.0);
    1.0 - left * left * left * left
}

/// The file of a font of `loading::FONTS`. `roblox` is the folder of Roblox's own fonts.
fn font_file(name: &str, bold: bool, roblox: Option<&Path>) -> PathBuf {
    let own = match name {
        loading::PIXEL_FONT => roblox.map(|d| d.join(name)).unwrap_or_default(),
        _ if name.contains(['/', '\\']) => name.into(),
        _ => windows_font(name),
    };
    if !name.is_empty() && name != "file" && own.is_file() {
        return own;
    }
    let new = windows_font("SegUIVar.ttf");
    // Windows 10 has a file for each weight instead.
    if new.is_file() { new } else { windows_font(if bold { "segoeuib.ttf" } else { "segoeui.ttf" }) }
}

/// How far inside its picture the first letter starts, so that words can stand on one line with
/// what is above them.
fn inset(map: &Pixmap) -> f32 {
    let wide = map.width() as usize;
    map.pixels().chunks_exact(wide).filter_map(|row| row.iter().position(|p| p.alpha() > 100)).min().unwrap_or(0) as f32
}

/// For opaque artwork enlarged to display size, sample directly into the final
/// canvas. Keep the higher-quality area filter for shrinking and transparent art.
fn background(source: image::DynamicImage, w: u32, h: u32, pixelated: bool) -> Option<image::RgbaImage> {
    let (sw, sh) = (source.width(), source.height());
    let scale = (w as f32 / sw as f32).max(h as f32 / sh as f32);
    if scale > 1.0 {
        let rgba = source.into_rgba8();
        if rgba.pixels().all(|p| p[3] == 255) {
            let image = tiny_skia::PixmapRef::from_bytes(&rgba, sw, sh)?;
            let mut canvas = Pixmap::new(w, h)?;
            let x = (w as f32 - sw as f32 * scale) * 0.5;
            let y = (h as f32 - sh as f32 * scale) * 0.5;
            let transform = Transform::from_scale(scale, scale).post_translate(x, y);
            let quality = if pixelated { FilterQuality::Nearest } else { FilterQuality::Bilinear };
            let paint = PixmapPaint { quality, blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
            canvas.draw_pixmap(0, 0, image, &paint, transform, None);
            return image::RgbaImage::from_raw(w, h, canvas.take());
        }
        return Some(crate::pictures::fill_image(rgba.into(), w, h, FilterType::Triangle));
    }
    let filter = if pixelated { FilterType::Nearest } else { FilterType::Triangle };
    Some(crate::pictures::fill_image(source, w, h, filter))
}

/// The picture behind everything, as wide and tall as wanted.
fn art(look: &Loading, facts: &Facts, w: u32, h: u32) -> Option<image::RgbaImage> {
    let (bytes, pixels): (&[u8], bool) = match look.art {
        Art::Planes => (include_bytes!("../../../../assets/loading/planes.jpg"), false),
        Art::Panes => (include_bytes!("../../../../assets/loading/panes.jpg"), false),
        Art::Waves => (include_bytes!("../../../../assets/loading/waves.jpg"), false),
        Art::City => (include_bytes!("../../../../assets/loading/city.png"), true),
        Art::Mountains => (include_bytes!("../../../../assets/loading/mountains.png"), true),
        Art::Fold | Art::Game => {
            let mut picture = if let Some(source) = facts.cover.as_ref().and_then(|path| image::open(path).ok()) {
                background(crate::pictures::without_bars(source), w, h, false)?
            } else if facts.sample {
                let map = Village::default().render(w, h, 0.0, 1.0, &Sky::default())?;
                image::RgbaImage::from_raw(w, h, map.take())?
            } else if look.art == Art::Fold {
                // A quiet horizon while offline or waiting for a thumbnail.
                background(image::load_from_memory(include_bytes!("../../../../assets/loading/mountains.png")).ok()?, w, h, true)?
            } else {
                return None;
            };
            if look.gray {
                gray(&mut picture);
            }
            return Some(picture);
        }
        Art::Own => return background(image::open(look.picture.as_ref()?).ok()?, w, h, false),
        Art::None => return None,
    };
    background(image::load_from_memory(bytes).ok()?, w, h, pixels)
}

impl Painter {
    pub fn new(look: &Loading, (width, height): (u32, u32), facts: &Facts, roblox: Option<&Path>) -> Option<Painter> {
        let k = (width as f32 / 1280.0).min(height as f32 / 720.0);
        let base = Pixmap::new(width, height)?;
        let mut painter = Painter {
            files: (font_file(&look.font, false, roblox), font_file(&look.font, true, roblox)),
            look: look.clone(),
            width,
            height,
            k,
            round: 0.0,
            fonts: Fonts::default(),
            base,
            layers: Vec::new(),
            status: [None, None, None],
            bar: None,
            carded: 0.0,
            facts: facts.clone(),
        };
        painter.backdrop();
        painter.arrange(&Facts::default(), 0.0);
        Some(painter)
    }

    pub fn rounded(mut self, radius: f32) -> Painter {
        self.round = radius;
        self
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    fn backdrop(&mut self) {
        let color = rgba(&self.look.background);
        let Some(picture) = art(&self.look, &self.facts, self.width, self.height) else {
            self.base.fill(Color::from_rgba(color.red(), color.green(), color.blue(), 1.0).unwrap_or(Color::BLACK));
            return;
        };
        let back = color.to_color_u8();
        let back = [back.red(), back.green(), back.blue()].map(u32::from);
        let keep = (1.0 - self.look.dim.clamp(0.0, 1.0)) * 256.0;
        let corner = self.look.layout == Layout::Corner;
        let fold = self.look.art == Art::Fold;
        let shade = matches!(self.look.art, Art::Fold | Art::Game | Art::Own);
        // Compute each axis once. Let the image reach the right edge while keeping
        // the title and the server line readable even on an all-white thumbnail.
        let ramp = |v: f32| {
            let t = v.clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let across: Vec<_> = (0..self.width).map(|x| {
            let x = x as f32 / self.width as f32;
            if !shade || !corner { 1.0 }
            else if fold { 0.05 + 0.91 * ramp((x - 0.14) / 0.62) }
            else { 0.24 + 0.76 * ramp(x / 0.83) }
        }).collect();
        let rows = self.base.data_mut().chunks_exact_mut(self.width as usize * 4);
        for (y, (out, row)) in rows.zip(picture.rows()).enumerate() {
            let y = y as f32 / self.height as f32;
            let bottom = ramp((y - 0.35) / 0.65);
            let top = if fold { 0.12 } else { 0.88 } * (1.0 - ramp(y / 0.72));
            let vertical = if !shade { 1.0 } else if corner { 1.0 - 0.7 * bottom } else { 1.0 - 0.94 * bottom };
            for ((to, from), &side) in out.as_chunks_mut::<4>().0.iter_mut().zip(row).zip(&across) {
                let amount = (side + (1.0 - side) * top) * vertical;
                let kept = (keep * amount) as u32 * u32::from(from[3]) / 255;
                for c in 0..3 {
                    to[c] = ((u32::from(from[c]) * kept + back[c] * (256 - kept)) >> 8) as u8;
                }
                to[3] = 255;
            }
        }
    }

    /// Something new is known. True when the picture behind everything is another one now.
    pub fn tell(&mut self, facts: &Facts, now: f32) -> bool {
        if *facts == self.facts {
            return false;
        }
        let before = std::mem::replace(&mut self.facts, facts.clone());
        let new = matches!(self.look.art, Art::Fold | Art::Game) && (before.cover != facts.cover || before.sample != facts.sample);
        if new {
            self.backdrop();
        }
        self.arrange(&before, now);
        new
    }

    /// Pixels for a line of text that stands `down` below the top of the picture. Its parts can
    /// differ in weight and color. Last comes how long the text is, since the picture has room to spare.
    fn line(&mut self, parts: &[(&str, u16, Color)], size: f32) -> Option<(Pixmap, f32, f32)> {
        let file = |s: &Self, weight: u16| if weight % DISPLAY >= 600 { s.files.1.clone() } else { s.files.0.clone() };
        let mut widths = Vec::new();
        for (text, weight, _) in parts {
            let path = file(self, *weight);
            widths.push(self.fonts.measure(&path, *weight, size, text));
        }
        let down = (size * 1.05).ceil();
        let long = widths.iter().sum::<f32>();
        let mut map = Pixmap::new((long + size * 0.3).ceil() as u32, (size * 1.45).ceil() as u32)?;
        let mut x = 0.0;
        for ((text, weight, color), wide) in parts.iter().zip(widths) {
            let path = file(self, *weight);
            self.fonts.write(&mut map, &path, *weight, size, (x, down), *color, text);
            x += wide;
        }
        Some((map, down, long))
    }

    /// The name on one line or two, as large as fits.
    fn name(&mut self, name: &str, size: f32, room: f32) -> (f32, Vec<String>) {
        const WEIGHT: u16 = DISPLAY + 700;
        let path = self.files.1.clone();
        let mut wide = |text: &str, size: f32| self.fonts.measure(&path, WEIGHT, size, text);
        let full = wide(name, size);
        if full <= room {
            return (size, vec![name.into()]);
        }
        let one = size * room / full;
        if one >= size * 0.72 {
            return (one, vec![name.into()]);
        }
        let words: Vec<&str> = name.split(' ').collect();
        let mut small = size * 0.72;
        for _ in 0..3 {
            // The break that makes both lines most alike.
            let halves = (1..words.len()).map(|i| (words[..i].join(" "), words[i..].join(" ")));
            let best = halves.map(|(a, b)| (wide(&a, small).max(wide(&b, small)), a, b)).min_by(|a, b| a.0.total_cmp(&b.0));
            if let Some((_, a, b)) = best.filter(|(w, ..)| *w <= room) {
                return (small, vec![a, b]);
            }
            small *= 0.88;
        }
        let mut text = name.to_string();
        while text.chars().count() > 4 && wide(&text, small) > room {
            text = text.trim_end_matches('…').chars().take(text.chars().count() - 2).collect::<String>().trim_end().to_string() + "…";
        }
        (small, vec![text])
    }

    /// Puts everything in its place. What was there before keeps the time it came.
    fn arrange(&mut self, before: &Facts, now: f32) {
        let (k, w, h) = (self.k, self.width as f32, self.height as f32);
        let look = self.look.clone();
        // The pixel letters are much wider than others.
        let pixels = look.font == loading::PIXEL_FONT;
        let (strong, soft) = (rgba(&look.text), rgba(&look.muted));
        let center = look.layout == Layout::Center;
        let born = |same: bool, late: f32| if now == 0.0 { late } else if same { -10.0 } else { now };
        let old = |s: &Self, i: usize| s.layers.get(i).map(|l| l.born);
        let mut layers = Vec::new();
        let kept = (old(self, 0), old(self, 1));

        let small = 18.0 * k * if pixels { 0.93 } else { 1.0 };
        let facts_size = 21.6 * k * if pixels { 0.89 } else { 1.0 };
        let bar_h = match look.bar {
            Bar::Line => (3.0 * k).round().max(1.0),
            Bar::Round => (6.0 * k).round().max(2.0),
            Bar::Blocks => (20.0 * k).round().max(3.0),
            Bar::None => 0.0,
        };
        let left = 64.0 * k;
        // From the bottom up.
        let mut y = h - if center { 40.0 } else { 60.0 } * k;
        self.status = [None, None, None];
        if look.show_status && small >= LEGIBLE {
            for (slot, stage) in [Stage::Finding, Stage::Joining, Stage::Loading].into_iter().enumerate() {
                let Some((map, down, long)) = self.line(&[(&tr(stage.label()), DISPLAY + 450, soft)], small) else { continue };
                let x = if center { (w - long) / 2.0 } else { left - inset(&map) };
                self.status[slot] = Some(Layer { x, y: y - down, map, born: 2.0 * AFTER });
            }
            y -= small + 16.0 * k;
        }
        self.bar = None;
        if bar_h > 0.0 {
            let wide = if center { 300.0 * k } else { 620.0 * k };
            y -= bar_h;
            self.bar = Rect::from_xywh(if center { (w - wide) / 2.0 } else { left }.round(), y.round(), wide.round(), bar_h);
            y -= if center { 32.0 } else { 36.0 } * k;
        }

        // Facts come one after the other, so that a late one moves nothing.
        let mut told = Vec::new();
        if look.show_time && !self.facts.time.is_empty() {
            told.push((tr(&format!("{} played", self.facts.time)), self.facts.time.clone(), before.time == self.facts.time));
        }
        if look.show_server && !self.facts.server.is_empty() {
            told.push((tr(&format!("Server in {}", self.facts.server)), self.facts.server.clone(), before.server == self.facts.server));
        }
        let mut row = Vec::new();
        if facts_size >= LEGIBLE {
            for (text, value, same) in told {
                let (a, b, c) = text.split_once(&value).map_or((text.as_str(), "", ""), |(a, c)| (a, value.as_str(), c));
                if let Some((map, down, long)) = self.line(&[(a, DISPLAY + 450, soft), (b, DISPLAY + 650, strong), (c, DISPLAY + 450, soft)], facts_size) {
                    row.push((map, down, long, same));
                }
            }
            // The line stays free until something is known, so that the name does not jump.
            let any = look.show_time || look.show_server;
            let gap = 28.0 * k + facts_size * 0.3;
            let all = row.iter().map(|r| r.2 + gap).sum::<f32>() - gap;
            let mut x = if center { (w - all) / 2.0 } else { left };
            for (i, (map, down, long, same)) in row.into_iter().enumerate() {
                if i == 0 && !center {
                    x -= inset(&map);
                }
                let born = if same { kept.1.unwrap_or(AFTER) } else { born(false, AFTER) };
                layers.push(Layer { x, y: y - down, map, born });
                x += long + gap;
            }
            if any {
                y -= facts_size * 0.72 + if center { 25.0 } else { 31.0 } * k;
            }
        }

        let name = {
            let path = self.files.1.clone();
            let fonts = std::cell::RefCell::new(&mut self.fonts);
            loading::clean(loading::bare(&self.facts.name), |c| fonts.borrow_mut().has(&path, 700, c))
        };
        let mut top = Vec::new();
        if !name.is_empty() {
            let size = if center { 42.0 } else { 70.0 } * k * if pixels { 0.88 } else { 1.0 };
            let (size, lines) = self.name(&name, size, if center { w * 0.8 } else { (w * 0.62).max(620.0 * k) });
            let came = if before.name == self.facts.name { kept.0.unwrap_or(0.0) } else { born(false, 0.0) };
            for (i, text) in lines.iter().rev().enumerate() {
                if i > 0 {
                    y -= size * 1.06;
                }
                if let Some((map, down, long)) = self.line(&[(text, DISPLAY + 700, strong)], size) {
                    let x = if center { (w - long) / 2.0 } else { left - inset(&map) };
                    top.push(Layer { x, y: y - down, map, born: came });
                }
            }
            // Up to the top of the capital letters.
            y -= size * if pixels { 0.88 } else { 0.72 };
        }
        if before.cover != self.facts.cover {
            self.carded = now;
        }
        // Above the words, and in the corner below the sign, which leaves both where they are.
        let head = if center { 56.0 } else { 120.0 } * k;
        let foot = y - if center { 40.0 } else { 33.0 } * k;
        let card = if look.show_picture { self.card((foot - head).max(0.0), if center { 405.0 } else { 205.0 } * k, pixels) } else { None };
        let alone = center && card.is_some();
        if let Some(map) = card {
            let (x, y) = if center { ((w - map.width() as f32) / 2.0, head) } else { (left, foot - map.height() as f32) };
            layers.push(Layer { x, y, map, born: self.carded });
        }
        if look.show_logo && !alone {
            let side = (44.0 * k).round().max(6.0);
            if let Some(mut map) = logo::sign(side as u32, side as u32) {
                tint(&mut map, strong);
                let x = if center { (w - side) / 2.0 } else { left };
                layers.push(Layer { x, y: 52.0 * k, map, born: 0.0 });
            }
        }
        top.append(&mut layers);
        self.layers = top;
        for layer in self.layers.iter_mut().chain(self.status.iter_mut().flatten()) {
            // On whole pixels, or letters get soft.
            (layer.x, layer.y) = (layer.x.round(), layer.y.round());
        }
    }

    /// The game's picture, as tall as wanted where there is room for that.
    fn card(&self, room: f32, tall: f32, square: bool) -> Option<Pixmap> {
        let h = tall.min(room).round();
        let w = (h * 16.0 / 9.0).round();
        let radius = if square { 0.0 } else { (h * 0.064).max(12.0 * self.k) };
        let (width, height) = (w as u32, h as u32);
        let mut map = match &self.facts.cover {
            _ if h < 24.0 => None,
            Some(file) => crate::pictures::cover(file, width, height, radius),
            None if self.facts.sample => Village::default().render(width, height, radius, 1.0, &Sky::default()),
            None => None,
        }?;
        if self.look.gray {
            gray(map.data_mut());
        }
        // A thin edge, or a dark picture has no shape on a dark screen.
        let line = self.k.round().max(1.0);
        if let Some(edge) = rounded(w - line, h - line, radius - line / 2.0) {
            let stroke = Stroke { width: line, ..Default::default() };
            map.stroke_path(&edge, &solid(Color::from_rgba8(255, 255, 255, 34)), &stroke, Transform::from_translate(line / 2.0, line / 2.0), None);
        }
        Some(map)
    }

    fn moves(&self) -> bool {
        self.look.motion == Motion::Smooth
    }

    /// How visible something is, and how far it still has to go.
    fn arrived(&self, born: f32, t: f32) -> (f32, f32) {
        if self.look.motion == Motion::None {
            return (1.0, 0.0);
        }
        let done = ease((t - born) / ENTER);
        (done, if self.moves() { (1.0 - done) * SLIDE * self.k } else { 0.0 })
    }

    /// The middle of the passing light at half height, if one is passing.
    fn light(&self, t: f32) -> Option<f32> {
        let since = (t - LIGHT_FIRST).rem_euclid(LIGHT_EVERY);
        if !self.moves() || matches!(self.look.art, Art::None | Art::Fold) || t < LIGHT_FIRST || since > LIGHT_FOR || t >= Moment::STILL.t {
            return None;
        }
        let part = since / LIGHT_FOR;
        let part = part * part * (3.0 - 2.0 * part);
        Some(self.width as f32 * (-0.45 + 1.9 * part))
    }

    fn light_reach(&self) -> (f32, f32) {
        // Half its width, and how far it leans from the middle to an edge.
        (self.width as f32 * 0.17, self.height as f32 * 0.22)
    }

    /// The parts that differ between two moments.
    pub fn changed(&self, from: Moment, to: Moment) -> Vec<IntRect> {
        let mut out = Vec::new();
        let mut words: Option<[f32; 4]> = None;
        let mut add = |x: f32, y: f32, w: f32, h: f32| {
            let all = words.get_or_insert([x, y, x + w, y + h]);
            *all = [all[0].min(x), all[1].min(y), all[2].max(x + w), all[3].max(y + h)];
        };
        let far = SLIDE * self.k;
        let mut visit = |layer: &Layer, seen: bool| {
            if seen && self.arrived(layer.born, from.t) != self.arrived(layer.born, to.t) {
                add(layer.x - 1.0, layer.y - 1.0, layer.map.width() as f32 + 2.0, layer.map.height() as f32 + far + 2.0);
            }
        };
        self.layers.iter().for_each(|l| visit(l, true));
        self.status.iter().flatten().for_each(|l| visit(l, true));
        if from.stage != to.stage {
            for layer in self.status.iter().flatten() {
                add(layer.x, layer.y, layer.map.width() as f32, layer.map.height() as f32 + far);
            }
        }
        if let Some(bar) = self.bar.filter(|_| from.progress != to.progress) {
            add(bar.x() - 2.0, bar.y() - 2.0, bar.width() + 4.0, bar.height() + 4.0);
        }
        let lights = [self.light(from.t), self.light(to.t)];
        if lights[0] != lights[1] {
            let (half, lean) = self.light_reach();
            let from = lights.iter().flatten().fold(f32::MAX, |a, b| a.min(*b)) - half - lean;
            let to = lights.iter().flatten().fold(f32::MIN, |a, b| a.max(*b)) + half + lean;
            out.extend(self.inside(from, 0.0, to, self.height as f32));
        }
        out.extend(words.and_then(|[a, b, c, d]| self.inside(a, b, c, d)));
        out
    }

    fn inside(&self, x0: f32, y0: f32, x1: f32, y1: f32) -> Option<IntRect> {
        let clamp = |v: f32, most: u32| v.clamp(0.0, most as f32) as i32;
        IntRect::from_ltrb(clamp(x0.floor(), self.width), clamp(y0.floor(), self.height), clamp(x1.ceil(), self.width), clamp(y1.ceil(), self.height))
    }

    pub fn whole(&self) -> Option<IntRect> {
        IntRect::from_xywh(0, 0, self.width, self.height)
    }

    /// One part of the screen at a moment.
    pub fn draw(&self, part: IntRect, now: Moment) -> Option<Pixmap> {
        let mut out = Pixmap::new(part.width(), part.height())?;
        let (x0, y0) = (part.x() as usize, part.y() as usize);
        let (row, all) = (part.width() as usize * 4, self.width as usize * 4);
        for (y, to) in out.data_mut().chunks_exact_mut(row).enumerate() {
            let from = (y0 + y) * all + x0 * 4;
            if let Some(from) = self.base.data().get(from..from + row) {
                to.copy_from_slice(from);
            }
        }
        if let Some(light) = self.light(now.t) {
            self.shine(&mut out, (x0, y0), light);
        }
        let place = |layer: &Layer, down: f32| (layer.x as i32 - part.x(), (layer.y + down).round() as i32 - part.y());
        let mut lay = |layer: &Layer, shown: f32| {
            let (seen, down) = self.arrived(layer.born, now.t);
            if seen * shown > 0.0 {
                let (x, y) = place(layer, down);
                let paint = PixmapPaint { opacity: seen * shown, ..Default::default() };
                out.draw_pixmap(x, y, layer.map.as_ref(), &paint, Transform::identity(), None);
            }
        };
        self.layers.iter().for_each(|l| lay(l, 1.0));
        if let Some(layer) = self.status.get(now.stage as usize).and_then(Option::as_ref) {
            lay(layer, 1.0);
        }
        if let Some(bar) = self.bar {
            self.progress(&mut out, bar, (part.x() as f32, part.y() as f32), now);
        }
        self.corners(&mut out, part);
        Some(out)
    }

    pub fn still(&self) -> Option<Pixmap> {
        self.draw(self.whole()?, Moment::STILL)
    }

    /// Brightens what is there, so black stays black.
    fn shine(&self, out: &mut Pixmap, (x0, y0): (usize, usize), light: f32) {
        let (half, lean) = self.light_reach();
        let gain: Vec<u32> = (0..=256).map(|i| ((1.0 - i as f32 / 256.0).powi(2) * (1.0 + 2.0 * i as f32 / 256.0) * 150.0) as u32).collect();
        let width = out.width() as usize;
        let middle = self.height as f32 / 2.0;
        for (y, row) in out.data_mut().chunks_exact_mut(width * 4).enumerate() {
            let center = light + lean * (1.0 - (y0 + y) as f32 / middle);
            // In the pixels of the whole screen, so that a part comes out just like the whole.
            let from = ((center - half).max(0.0) as usize).max(x0);
            let to = ((center + half).max(0.0) as usize).min(x0 + width);
            for x in from..to {
                let far = ((x as f32 - center).abs() / half * 256.0).min(256.0) as usize;
                let more = 256 + gain[far];
                for c in &mut row[(x - x0) * 4..(x - x0) * 4 + 3] {
                    *c = ((u32::from(*c) * more) >> 8).min(255) as u8;
                }
            }
        }
    }

    fn progress(&self, out: &mut Pixmap, bar: Rect, (x0, y0): (f32, f32), now: Moment) {
        let (seen, _) = self.arrived(2.0 * AFTER, now.t);
        let faint = |color: Color, a: f32| Color::from_rgba(color.red(), color.green(), color.blue(), (color.alpha() * a * seen).clamp(0.0, 1.0)).unwrap_or(color);
        let (first, second, track) = (rgba(&self.look.accent), rgba(&self.look.second), rgba(&self.look.text));
        let at = Transform::from_translate(bar.x() - x0, bar.y() - y0);
        let mix = |t: f32| Color::from_rgba(first.red() + (second.red() - first.red()) * t, first.green() + (second.green() - first.green()) * t, first.blue() + (second.blue() - first.blue()) * t, 1.0).unwrap_or(first);
        let (w, h, done) = (bar.width(), bar.height(), now.progress.clamp(0.0, 1.0));
        if self.look.bar == Bar::Blocks {
            let (count, gap) = (12, (h * 0.35).round().max(1.0));
            let lit = (done * count as f32).ceil() as i32;
            let start = if self.look.layout == Layout::Center { ((w - count as f32 * (h + gap) + gap) / 2.0).round() } else { 0.0 };
            for i in 0..count {
                let color = if i < lit { faint(mix(i as f32 / (count - 1) as f32), 1.0) } else { faint(track, 0.16) };
                let Some(block) = Rect::from_xywh(start + i as f32 * (h + gap), 0.0, h, h) else { continue };
                out.fill_rect(block, &Paint { anti_alias: false, ..solid(color) }, at, None);
            }
            return;
        }
        let radius = if self.look.bar == Bar::Round { h / 2.0 } else { 0.0 };
        if let Some(path) = rounded(w, h, radius) {
            out.fill_path(&path, &solid(faint(track, 0.18)), FillRule::Winding, at, None);
        }
        let reach = w * done;
        let Some(path) = rounded(reach.max(h), h, radius).filter(|_| reach > 0.5) else { return };
        let stops = vec![GradientStop::new(0.0, faint(first, 1.0)), GradientStop::new(1.0, faint(second, 1.0))];
        let shader = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(w, 0.0), stops, SpreadMode::Pad, Transform::identity());
        let paint = shader.map_or_else(|| solid(faint(first, 1.0)), |shader| Paint { shader, anti_alias: true, ..Default::default() });
        out.fill_path(&path, &paint, FillRule::Winding, at, None);
    }

    /// Windows rounds the corners of Roblox's window, so the bottom ones are left free.
    fn corners(&self, out: &mut Pixmap, part: IntRect) {
        let r = self.round;
        let (w, h, wide) = (self.width as f32, self.height as f32, part.width() as usize);
        let first = (h - r - part.y() as f32).floor().max(0.0) as usize;
        for (y, row) in out.pixels_mut().chunks_exact_mut(wide).enumerate().skip(first) {
            let down = (part.y() as f32 + y as f32 + 0.5 - (h - r)).max(0.0);
            for (x, p) in row.iter_mut().enumerate() {
                let x = part.x() as f32 + x as f32 + 0.5;
                let side = (r - x).max(x - (w - r)).max(0.0);
                let seen = (r + 0.5 - side.hypot(down)).clamp(0.0, 1.0);
                if side > 0.0 && seen < 1.0 {
                    let part = |c: u8| (f32::from(c) * seen) as u8;
                    *p = PremultipliedColorU8::from_rgba(part(p.red()), part(p.green()), part(p.blue()), part(p.alpha())).unwrap_or(*p);
                }
            }
        }
    }
}

pub fn tint(map: &mut Pixmap, color: Color) {
    let color = color.to_color_u8();
    for p in map.pixels_mut() {
        let part = |c: u8| (u16::from(c) * u16::from(p.alpha()) / 255) as u8;
        if let Some(new) = PremultipliedColorU8::from_rgba(part(color.red()), part(color.green()), part(color.blue()), p.alpha()) {
            *p = new;
        }
    }
}

/// The whole screen as a small picture with round corners.
pub fn picture(look: &Loading, facts: &Facts, (w, h): (u32, u32), radius: f32, roblox: Option<&Path>) -> Option<Pixmap> {
    // Drawn at least this large, so that a small one looks like the real one.
    let k = (640.0 / w as f32).max(1.0);
    let (fw, fh) = ((w as f32 * k).round() as u32, (h as f32 * k).round() as u32);
    let full = Painter::new(look, (fw, fh), facts, roblox)?.still()?;
    let mut map = Pixmap::new(w, h)?;
    if k > 1.0 {
        let whole = image::RgbaImage::from_raw(fw, fh, full.take())?;
        let small = image::imageops::resize(&whole, w, h, FilterType::Triangle);
        map.data_mut().copy_from_slice(small.as_raw());
    } else {
        let paint = PixmapPaint { quality: FilterQuality::Nearest, ..Default::default() };
        map.draw_pixmap(0, 0, full.as_ref(), &paint, Transform::identity(), None);
    }
    crate::pictures::round_corners(&mut map, radius);
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn same(a: &Pixmap, b: &Pixmap) -> bool {
        a.data() == b.data()
    }

    #[test]
    fn redrawing_only_what_changed_gives_the_whole_picture() {
        for preset in &Loading::PRESETS[1..] {
            let look = Loading::preset(preset).unwrap();
            let mut painter = Painter::new(&look, (320, 180), &Facts::example(), None).unwrap().rounded(8.0);
            let whole = painter.whole().unwrap();
            let mut last = Moment { t: 0.0, progress: 0.0, stage: Stage::Finding };
            let mut shown = painter.draw(whole, last).unwrap();
            for step in 1..60 {
                let now = Moment { t: step as f32 * 0.05, progress: step as f32 / 60.0, stage: if step > 20 { Stage::Joining } else { Stage::Finding } };
                if step == 30 {
                    painter.tell(&Facts { server: "Paris".into(), ..Facts::example() }, now.t);
                    shown = painter.draw(whole, now).unwrap();
                }
                for part in painter.changed(last, now) {
                    let new = painter.draw(part, now).unwrap();
                    let paint = PixmapPaint { blend_mode: tiny_skia::BlendMode::Source, ..Default::default() };
                    shown.draw_pixmap(part.x(), part.y(), new.as_ref(), &paint, Transform::identity(), None);
                }
                last = now;
                assert!(same(&shown, &painter.draw(whole, now).unwrap()), "{preset} at step {step}");
            }
        }
    }

    #[test]
    fn it_draws_at_any_size_with_any_name() {
        let long = "[UPD! 🎉] A very long name of a game that nobody would ever want to read to its end (Christmas)";
        for (w, h) in [(120, 68), (800, 600), (400, 900), (30, 20), (1, 1)] {
            for name in [long, "", "🔥", "Donaudampfschifffahrtsgesellschaftskapitänsmützenabzeichen", "겨울 나라 冬の国"] {
                for preset in Loading::PRESETS {
                    let facts = Facts { name: name.into(), ..Facts::example() };
                    let painter = Painter::new(&Loading::preset(preset).unwrap(), (w, h), &facts, None).unwrap();
                    assert!(painter.still().is_some());
                }
            }
        }
    }

    #[test]
    fn the_games_picture_stands_free_above_the_name() {
        let drawn = |look: &Loading, facts: &Facts| Painter::new(look, (1280, 720), facts, None).unwrap();
        let fold = Loading { show_picture: true, ..Loading::preset("Fold").unwrap() };
        let bare = Loading { show_picture: false, ..fold.clone() };
        let (with, without) = (drawn(&fold, &Facts::example()), drawn(&bare, &Facts::example()));
        assert_eq!(with.layers.len(), without.layers.len() + 1);
        // The words do not move for it.
        assert_eq!((with.layers[0].x, with.layers[0].y), (without.layers[0].x, without.layers[0].y));
        let card = with.layers.iter().find(|l| l.map.width() == 364).unwrap();
        assert_eq!(card.x, with.layers[0].x + inset(&with.layers[0].map));
        assert!(card.y + card.map.height() as f32 <= with.layers[0].y + 12.0 && card.y >= 116.0);
        assert!(card.map.pixels().iter().all(|p| p.red() == p.green() && p.green() == p.blue()));
        // Nothing is made up for a real game without a picture.
        let real = Facts { sample: false, ..Facts::example() };
        assert_eq!(drawn(&fold, &real).layers.len(), without.layers.len());
    }

    #[test]
    fn arriving_and_missing_art_refresh_the_backdrop_without_repainting_it_for_a_city() {
        for preset in ["Fold", "Game picture", "Gallery"] {
            let look = Loading::preset(preset).unwrap();
            let absent = Facts::default();
            let mut painter = Painter::new(&look, (320, 180), &absent, None).unwrap();
            let first = painter.base.clone();
            assert!(painter.tell(&Facts::example(), 0.3));
            assert!(!same(&first, &painter.base));
            assert!(!painter.tell(&Facts { server: "München".into(), ..Facts::example() }, 1.0));
            assert!(painter.tell(&absent, 2.0));
            assert!(same(&first, &painter.base));
        }
    }

    #[test]
    fn upscaled_scenes_are_opaque_to_the_edges_and_keep_custom_transparency() {
        for (w, h) in [(19, 41), (87, 31), (91, 91)] {
            for alpha in [255, 78] {
                let src = image::RgbaImage::from_pixel(13, 7, image::Rgba([91, 32, 157, alpha]));
                let scaled = background(src.into(), w, h, false).unwrap();
                assert_eq!(scaled.dimensions(), (w, h));
                assert!(scaled.pixels().all(|p| p[3] == alpha && p[0].abs_diff(91) < 2));
            }
        }
    }

    #[test]
    fn a_damaged_picture_leaves_the_background() {
        let look = Loading { art: Art::Own, picture: Some("nowhere.png".into()), background: "#102030".into(), ..Loading::preset("Fold").unwrap() };
        let map = Painter::new(&look, (200, 100), &Facts::default(), None).unwrap().still().unwrap();
        assert_eq!(map.pixel(199, 0).unwrap().red(), 0x10);
    }

    /// Writes every style into the folder `FASTRAP_TEST_OUT`.
    #[test]
    #[ignore = "only draws pictures"]
    fn pictures() {
        let out = PathBuf::from(std::env::var("FASTRAP_TEST_OUT").unwrap());
        let fonts = std::env::var("FASTRAP_TEST_ROBLOX").map(|d| PathBuf::from(d).join("content/fonts")).ok();
        let cover = std::env::var("FASTRAP_TEST_COVER").map(PathBuf::from).ok();
        let mut facts = Facts { cover, ..Facts::example() };
        if let Ok(name) = std::env::var("FASTRAP_TEST_NAME") {
            facts.name = name;
        }
        for preset in &Loading::PRESETS[1..] {
            let start = std::time::Instant::now();
            let painter = Painter::new(&Loading::preset(preset).unwrap(), (1600, 900), &facts, fonts.as_deref()).unwrap();
            let made = start.elapsed();
            painter.still().unwrap().save_png(out.join(format!("load-{preset}.png"))).unwrap();
            let now = Moment { t: LIGHT_FIRST + 0.8, progress: 0.3, stage: Stage::Joining };
            let start = std::time::Instant::now();
            let mut previous = Moment { t: 0.0, progress: 0.0, stage: Stage::Finding };
            for i in 1..=180 {
                let next = Moment { t: i as f32 / 60.0, progress: i as f32 / 180.0, stage: if i < 60 { Stage::Finding } else { Stage::Joining } };
                for part in painter.changed(previous, next) {
                    std::hint::black_box(painter.draw(part, next).unwrap());
                }
                previous = next;
            }
            println!("{preset}: made in {made:?}, an animated frame in {:?}", start.elapsed() / 180);
            painter.draw(painter.whole().unwrap(), now).unwrap().save_png(out.join(format!("load-{preset}-light.png"))).unwrap();
        }
    }
}
