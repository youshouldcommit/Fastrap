//! Draws the overlay. The game and the preview in the settings use the same picture.

use super::frames::POINTS;
use crate::pictures::{Fonts, rgba, rounded, solid, windows_font};
use fastrap_core::hud::{Hud, Shape};
use fastrap_core::lang::tr;
use std::path::{Path, PathBuf};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, PathBuilder, Pixmap, Rect, Stroke, Transform};

/// Land and sea in steps of 2 degrees: 180 across from 180 W, 70 down from 80 N, a bit each.
/// Made from Natural Earth, which is in the public domain.
const LAND: &[u8] = include_bytes!("../../../../assets/stage/land.bin");
const LAND_SIZE: (i32, i32) = (180, 70);
/// How much of it the map shows.
const SHOWN: (i32, i32) = (52, 21);

const CARD: f32 = 188.0;
const PAD: f32 = 16.0;
const INNER: f32 = CARD - 2.0 * PAD;
const BAR: f32 = 38.0;

/// Everything the overlay can show, as it is right now.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Reading {
    pub fps: Option<f32>,
    pub low: Option<f32>,
    /// Milliseconds of the slowest frame in each short stretch, newest last.
    pub line: Vec<f32>,
    pub ping: Option<u32>,
    pub loss: Option<f32>,
    pub server: String,
    /// Latitude and longitude.
    pub at: Option<(f32, f32)>,
    /// Seconds.
    pub server_age: Option<u64>,
    pub played: Option<u64>,
    pub clock: String,
    /// Share of the processor in use.
    pub cpu: Option<f32>,
    /// Bytes.
    pub memory: Option<u64>,
}

impl Reading {
    /// What the preview shows.
    pub fn example(fps: f32) -> Reading {
        let steady = 1000.0 / fps.max(1.0);
        // A calm line with three stutters, always the same one.
        let line = (0..POINTS)
            .map(|i| {
                let wave = ((i * 7919) % 13) as f32 / 13.0 - 0.5;
                steady * (1.0 + wave * 0.14) + if matches!(i, 22 | 61 | 62) { steady * 0.9 } else { 0.0 }
            })
            .collect();
        Reading {
            fps: Some(fps - 2.0),
            low: Some((fps * 0.72).round()),
            line,
            ping: Some(38),
            loss: Some(0.0),
            server: "Ashburn, US".into(),
            at: Some((39.0, -77.5)),
            server_age: Some(2 * 3600 + 300),
            played: Some(42 * 60 + 10),
            clock: "21:04".into(),
            cpu: Some(0.23),
            memory: Some(1_900_000_000),
        }
    }
}

struct Part {
    label: String,
    value: String,
    unit: String,
    /// Whether the card says the unit as well.
    timed: bool,
    bad: bool,
}

/// `42:10`, or `1:02:10`.
fn timer(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn age(seconds: u64) -> String {
    match seconds / 60 {
        m @ 0..60 => format!("{m} min"),
        m @ 60..2880 => format!("{} h {} min", m / 60, m % 60),
        m => format!("{} days", m / 1440),
    }
}

fn number(value: Option<f32>) -> String {
    value.map_or_else(|| "-".into(), |v| format!("{}", v.round()))
}

/// The big number first, then the rest in order.
fn parts(hud: &Hud, now: &Reading) -> (Option<Part>, Vec<Part>) {
    let slow = |v: Option<f32>| hud.warn && v.is_some_and(|v| v < hud.warn_fps);
    let part = |label: &str, value: String, unit: &str, bad| Part { label: tr(label), value: tr(&value), unit: tr(unit), timed: unit == "ms", bad };
    let fps = hud.fps.then(|| part("FPS", number(now.fps), "FPS", slow(now.fps)));
    let mut out = Vec::new();
    if hud.low {
        out.push(part("1% low", number(now.low), "low", slow(now.low)));
    }
    if hud.frame_time {
        let ms = now.fps.filter(|f| *f > 0.0).map_or_else(|| "-".into(), |f| format!("{:.1}", 1000.0 / f));
        out.push(part("Frame time", ms, "ms", false));
    }
    if hud.ping {
        let far = hud.warn && now.ping.is_some_and(|p| p as f32 > hud.warn_ping);
        out.push(part("Ping", now.ping.map_or_else(|| "-".into(), |p| p.to_string()), "ms", far));
    }
    if hud.loss {
        let lost = now.loss.map_or_else(|| "-".into(), |l| format!("{}%", (l * 100.0).round()));
        out.push(part("Lost pings", lost, "lost", hud.warn && now.loss.is_some_and(|l| l > 0.0)));
    }
    if hud.played {
        out.push(part("Playing", now.played.map_or_else(|| "-".into(), timer), "", false));
    }
    if hud.server_age {
        out.push(part("Server age", now.server_age.map_or_else(|| "-".into(), age), "old", false));
    }
    if hud.clock {
        out.push(part("Clock", now.clock.clone(), "", false));
    }
    if hud.cpu {
        out.push(part("Processor", now.cpu.map_or_else(|| "-".into(), |c| format!("{}%", (c * 100.0).round())), "CPU", false));
    }
    if hud.memory {
        out.push(part("Memory", now.memory.map_or_else(|| "-".into(), |m| format!("{:.1} GB", m as f64 / 1e9)), "", false));
    }
    (fps, out)
}

/// The file of the chosen font, and whether its weight can be changed.
fn font(name: &str, bold: bool) -> PathBuf {
    let own = if name.contains(['/', '\\']) { PathBuf::from(name) } else { windows_font(name) };
    if !name.is_empty() && name != "file" && own.is_file() {
        return own;
    }
    let new = windows_font("SegUIVar.ttf");
    // Windows 10 has a file for each weight instead.
    if new.is_file() { new } else { windows_font(if bold { "segoeuib.ttf" } else { "segoeui.ttf" }) }
}

struct Pen<'a> {
    fonts: &'a mut Fonts,
    regular: PathBuf,
    bold: PathBuf,
    k: f32,
    text: Color,
    muted: Color,
    warn: Color,
    /// Darkens what is behind the letters, for text without a background.
    halo: bool,
}

impl Pen<'_> {
    fn file(&self, weight: u16) -> &Path {
        if weight >= 600 { &self.bold } else { &self.regular }
    }

    fn width(&mut self, text: &str, size: f32, weight: u16) -> f32 {
        let file = self.file(weight).to_path_buf();
        self.fonts.measure(&file, weight, size * self.k, text) / self.k
    }

    /// Writes at `x`, with the letters standing on `y`. Both in unscaled pixels.
    fn write(&mut self, map: &mut Pixmap, text: &str, at: (f32, f32), size: f32, weight: u16, color: Color) {
        let file = self.file(weight).to_path_buf();
        let (x, y, size) = (at.0 * self.k, at.1 * self.k, size * self.k);
        if self.halo {
            let dark = Color::from_rgba8(0, 0, 0, 90);
            let far = 1.2 * self.k.max(0.8);
            for (dx, dy) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (-0.7, -0.7), (0.7, -0.7), (-0.7, 0.7), (0.7, 0.7), (0.0, 1.7)] {
                self.fonts.write(map, &file, weight, size, (x + dx * far, y + dy * far), dark, text);
            }
        }
        self.fonts.write(map, &file, weight, size, (x, y), color, text);
    }

    fn color(&self, part: &Part) -> Color {
        if part.bad { self.warn } else { self.text }
    }

    /// The text cut to fit, at a size that is at most a little smaller.
    fn fitted(&mut self, text: &str, size: f32, weight: u16, room: f32) -> (String, f32, f32) {
        let width = self.width(text, size, weight);
        if width <= room {
            return (text.into(), size, width);
        }
        let small = (size * room / width).max(size * 0.82);
        let mut text = text.to_string();
        let mut width = self.width(&text, small, weight);
        while width > room && text.chars().count() > 4 {
            let kept = text.trim_end_matches('…').chars().count() - 1;
            text = text.chars().take(kept).collect::<String>().trim_end().to_string() + "…";
            width = self.width(&text, small, weight);
        }
        (text, small, width)
    }
}

fn graph(map: &mut Pixmap, line: &[f32], at: (f32, f32), size: (f32, f32), k: f32, color: Color, thick: f32) {
    let mut sorted = line.to_vec();
    sorted.sort_by(f32::total_cmp);
    let usual = sorted.get(sorted.len() / 2).copied().unwrap_or(1.0).max(0.1);
    let most = sorted.last().copied().unwrap_or(1.0).max(usual * 2.4);
    let low = usual * 0.7;
    let step = size.0 / (POINTS - 1) as f32;
    let start = POINTS.saturating_sub(line.len());
    let height = |v: f32| at.1 + size.1 * (1.0 - ((v - low) / (most - low)).clamp(0.0, 1.0));
    let mut path = PathBuilder::new();
    // Nothing measured yet is a flat line, so the graph does not jump into place.
    path.move_to(at.0 * k, height(line.first().copied().unwrap_or(usual)) * k);
    for (i, v) in line.iter().enumerate() {
        path.line_to((at.0 + (start + i) as f32 * step) * k, height(*v) * k);
    }
    if line.is_empty() {
        path.line_to((at.0 + size.0) * k, height(usual) * k);
    }
    if let Some(path) = path.finish() {
        let stroke = Stroke { width: thick * k, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
        map.stroke_path(&path, &solid(color), &stroke, Transform::identity(), None);
    }
}

fn land(x: i32, y: i32) -> bool {
    if !(0..LAND_SIZE.1).contains(&y) {
        return false;
    }
    let bit = (y * LAND_SIZE.0 + x.rem_euclid(LAND_SIZE.0)) as usize;
    LAND.get(bit / 8).is_some_and(|byte| byte & (128 >> (bit % 8)) != 0)
}

fn circle(map: &mut Pixmap, x: f32, y: f32, radius: f32, color: Color) {
    if let Some(path) = PathBuilder::from_circle(x, y, radius) {
        map.fill_path(&path, &solid(color), FillRule::Winding, Transform::identity(), None);
    }
}

fn faded(mut color: Color, by: f32) -> Color {
    color.set_alpha((color.alpha() * by).clamp(0.0, 1.0));
    color
}

/// The part of the world around the server, as dots. Returns its height.
fn world(map: &mut Pixmap, server: (f32, f32), at: (f32, f32), k: f32, dots: Color, mark: Color) -> f32 {
    let step = INNER / SHOWN.0 as f32;
    let (sx, sy) = ((server.1 + 180.0) / 2.0, (80.0 - server.0) / 2.0);
    let left = sx.floor() as i32 - SHOWN.0 / 2;
    let top = (sy.floor() as i32 - SHOWN.1 / 2).clamp(0, LAND_SIZE.1 - SHOWN.1);
    for row in 0..SHOWN.1 {
        for column in 0..SHOWN.0 {
            if !land(left + column, top + row) {
                continue;
            }
            // Fades out at the sides, so it does not look cut off.
            let edge = |i: i32, n: i32| ((i + 1).min(n - i) as f32 / 6.0).min(1.0);
            let strength = 0.95 * edge(column, SHOWN.0) * edge(row, SHOWN.1);
            let (x, y) = (at.0 + (column as f32 + 0.5) * step, at.1 + (row as f32 + 0.5) * step);
            circle(map, x * k, y * k, 0.37 * step * k, faded(dots, strength));
        }
    }
    let (x, y) = ((at.0 + (sx - left as f32) * step) * k, (at.1 + (sy - top as f32).clamp(0.5, SHOWN.1 as f32 - 0.5) * step) * k);
    circle(map, x, y, 9.5 * k, faded(mark, 0.18));
    circle(map, x, y, 4.0 * k, mark);
    SHOWN.1 as f32 * step
}

fn sheet(width: f32, height: f32, k: f32, hud: &Hud) -> Option<Pixmap> {
    let mut map = Pixmap::new((width * k).ceil().max(1.0) as u32, (height * k).ceil().max(1.0) as u32)?;
    let path = rounded(map.width() as f32, map.height() as f32, hud.radius * k)?;
    map.fill_path(&path, &solid(faded(rgba(&hud.background), hud.shade)), FillRule::Winding, Transform::identity(), None);
    Some(map)
}

fn card(hud: &Hud, now: &Reading, pen: &mut Pen) -> Option<Pixmap> {
    let (fps, rows) = parts(hud, now);
    let spot = now.at.filter(|_| hud.map);
    let server = hud.server && !now.server.is_empty();
    const ROW: f32 = 27.0;
    let map_height = SHOWN.1 as f32 * INNER / SHOWN.0 as f32;
    // Every block brings the space above it.
    let mut height = 14.0;
    height += if fps.is_some() { 32.0 + 8.0 } else { 0.0 };
    height += if hud.graph { 30.0 + 6.0 } else { 0.0 };
    height += rows.len() as f32 * ROW;
    height += if spot.is_some() { 12.0 + 12.0 + map_height } else { 0.0 };
    height += if server { ROW + 2.0 } else { 0.0 };
    height += 7.0;
    let mut map = sheet(CARD, height, pen.k, hud)?;
    let mut y = 14.0;
    if let Some(fps) = &fps {
        let color = pen.color(fps);
        pen.write(&mut map, &fps.value, (PAD - 1.5, y + 30.0), 40.0, 750, color);
        let width = pen.width(&fps.value, 40.0, 750);
        let muted = pen.muted;
        pen.write(&mut map, &fps.unit, (PAD + width + 6.0, y + 30.0), 14.0, 500, muted);
        y += 40.0;
    }
    if hud.graph {
        graph(&mut map, &now.line, (PAD, y + 1.0), (INNER, 28.0), pen.k, rgba(&hud.line), 1.5);
        y += 36.0;
    }
    let row = |pen: &mut Pen, map: &mut Pixmap, y: f32, label: &str, value: &str, color: Color| {
        let muted = pen.muted;
        let room = INNER - pen.width(label, 14.0, 500) - 10.0;
        let (text, size, width) = pen.fitted(value, 14.0, 650, INNER);
        if width <= room {
            pen.write(map, label, (PAD, y + 19.0), 14.0, 500, muted);
            pen.write(map, &text, (CARD - PAD - width, y + 19.0), size, 650, color);
        } else {
            // A long city needs the whole line and says by itself what it is.
            pen.write(map, &text, (PAD, y + 19.0), size, 650, color);
        }
    };
    for part in &rows {
        let value = if part.timed { format!("{} {}", part.value, part.unit) } else { part.value.clone() };
        let color = pen.color(part);
        row(pen, &mut map, y, &part.label, &value, color);
        y += ROW;
    }
    if let Some(spot) = spot {
        y += 12.0;
        if let Some(line) = Rect::from_xywh(PAD * pen.k, (y * pen.k).round(), INNER * pen.k, pen.k.max(1.0).round()) {
            map.fill_rect(line, &solid(faded(pen.muted, 0.22)), Transform::identity(), None);
        }
        y += 12.0;
        y += world(&mut map, spot, (PAD, y), pen.k, pen.muted, pen.text);
    }
    if server {
        let color = pen.text;
        row(pen, &mut map, y + 2.0, &tr("Server"), &now.server, color);
    }
    Some(map)
}

/// One piece of the bar or one line of numbers: its texts, with their size, weight and color.
type Piece = Vec<(String, f32, u16, Color)>;

fn pieces(hud: &Hud, now: &Reading, pen: &Pen, sizes: [f32; 2]) -> Vec<Piece> {
    let (fps, rows) = parts(hud, now);
    let mut out: Vec<Piece> = Vec::new();
    for part in fps.iter().chain(&rows) {
        let mut piece = vec![(part.value.clone(), sizes[0], 700, pen.color(part))];
        if !part.unit.is_empty() {
            piece.push((part.unit.clone(), sizes[1], 500, pen.muted));
        }
        out.push(piece);
    }
    if hud.server && !now.server.is_empty() {
        out.push(vec![(now.server.clone(), sizes[1] + 1.0, 600, pen.text)]);
    }
    out
}

const BETWEEN: f32 = 5.0;

fn length(piece: &Piece, pen: &mut Pen) -> f32 {
    piece.iter().map(|(text, size, weight, _)| pen.width(text, *size, *weight)).sum::<f32>() + BETWEEN * piece.len().saturating_sub(1) as f32
}

fn put(map: &mut Pixmap, piece: &Piece, mut x: f32, y: f32, pen: &mut Pen) {
    for (text, size, weight, color) in piece {
        pen.write(map, text, (x, y), *size, *weight, *color);
        x += pen.width(text, *size, *weight) + BETWEEN;
    }
}

fn bar(hud: &Hud, now: &Reading, pen: &mut Pen) -> Option<Pixmap> {
    const SIDE: f32 = 18.0;
    const GAP: f32 = 26.0;
    const GRAPH: f32 = 74.0;
    let all = pieces(hud, now, pen, [15.0, 13.0]);
    let widths: Vec<f32> = all.iter().map(|p| length(p, pen)).collect();
    // The graph follows the FPS, or comes first without them.
    let after = usize::from(hud.fps);
    let extra = if !hud.graph { 0.0 } else if hud.fps { GRAPH + 12.0 } else { GRAPH + if all.is_empty() { 0.0 } else { GAP } };
    let width = 2.0 * SIDE + widths.iter().sum::<f32>() + GAP * all.len().saturating_sub(1) as f32 + extra;
    let mut map = sheet(width, BAR, pen.k, hud)?;
    let mut x = SIDE;
    let line = |map: &mut Pixmap, x: f32, pen: &Pen| {
        if let Some(line) = Rect::from_xywh((x * pen.k).round(), 11.0 * pen.k, pen.k.max(1.0).round(), 16.0 * pen.k) {
            map.fill_rect(line, &solid(faded(pen.muted, 0.3)), Transform::identity(), None);
        }
    };
    for n in 0..=all.len() {
        if hud.graph && n == after {
            let from = if hud.fps { x - GAP + 12.0 } else { x };
            graph(&mut map, &now.line, (from, 10.0), (GRAPH, 17.0), pen.k, rgba(&hud.line), 1.3);
            x = from + GRAPH + GAP;
            if n < all.len() && !hud.fps {
                line(&mut map, x - GAP / 2.0, pen);
            }
        }
        let Some((piece, width)) = all.get(n).zip(widths.get(n)) else { break };
        if n > 0 {
            line(&mut map, x - GAP / 2.0, pen);
        }
        put(&mut map, piece, x, 24.3, pen);
        x += width + GAP;
    }
    Some(map)
}

fn numbers(hud: &Hud, now: &Reading, pen: &mut Pen) -> Option<Pixmap> {
    const LINE: f32 = 25.0;
    /// Room for the dark edge around the letters.
    const EDGE: f32 = 4.0;
    pen.halo = true;
    let all = pieces(hud, now, pen, [20.0, 16.0]);
    let widths: Vec<f32> = all.iter().map(|p| length(p, pen)).collect();
    let graph_room = if hud.graph { 34.0 } else { 0.0 };
    let widest = widths.iter().copied().fold(if hud.graph { 110.0 } else { 1.0 }, f32::max);
    let (width, height) = (widest + 2.0 * EDGE, all.len() as f32 * LINE + graph_room + 2.0 * EDGE);
    let mut map = Pixmap::new((width * pen.k).ceil() as u32, (height * pen.k).ceil().max(1.0) as u32)?;
    let start = |w: f32| EDGE + (widest - w) * hud.x.clamp(0.0, 1.0);
    let mut y = EDGE;
    for (piece, width) in all.iter().zip(widths) {
        put(&mut map, piece, start(width), y + 19.0, pen);
        y += LINE;
    }
    if hud.graph {
        let at = (start(110.0), y + 4.0);
        graph(&mut map, &now.line, at, (110.0, 24.0), pen.k, Color::from_rgba8(0, 0, 0, 130), 3.6);
        graph(&mut map, &now.line, at, (110.0, 24.0), pen.k, rgba(&hud.line), 1.5);
    }
    Some(map)
}

/// The overlay with `scale` pixels for each of its own, or `None` when it shows nothing.
pub fn draw(hud: &Hud, now: &Reading, scale: f32, fonts: &mut Fonts) -> Option<Pixmap> {
    let (fps, rows) = parts(hud, now);
    if fps.is_none() && rows.is_empty() && !hud.graph && !(hud.server && !now.server.is_empty()) && !(hud.map && now.at.is_some()) {
        return None;
    }
    let mut pen = Pen {
        fonts,
        regular: font(&hud.font, false),
        bold: font(&hud.font, true),
        k: scale * hud.size.clamp(0.4, 3.0),
        text: rgba(&hud.text),
        muted: rgba(&hud.muted),
        warn: rgba(&hud.warn_color),
        halo: false,
    };
    match hud.shape {
        Shape::Card => card(hud, now, &mut pen),
        Shape::Bar => bar(hud, now, &mut pen),
        Shape::Numbers => numbers(hud, now, &mut pen),
    }
}

/// The same, but smaller when a game of `room` has no place for all of it.
pub fn draw_inside(hud: &Hud, now: &Reading, room: (f32, f32), scale: f32, fonts: &mut Fonts) -> Option<Pixmap> {
    let picture = draw(hud, now, scale, fonts)?;
    let share = |room: f32, size: u32| (room - 2.0 * hud.margin.clamp(0.0, 400.0) * scale).max(room * 0.5) / size.max(1) as f32;
    let fit = share(room.0, picture.width()).min(share(room.1, picture.height()));
    // Below a third nobody could read it, and a game that is minimized has no room at all.
    if fit >= 1.0 { Some(picture) } else { draw(hud, now, scale * fit.max(0.33), fonts) }
}

/// Its top left corner inside a game of `room`.
pub fn spot(hud: &Hud, room: (f32, f32), size: (f32, f32), scale: f32) -> (f32, f32) {
    let margin = hud.margin.clamp(0.0, 400.0) * scale;
    let along = |room: f32, size: f32, share: f32| {
        let free = room - size - 2.0 * margin;
        if free > 0.0 { margin + free * share.clamp(0.0, 1.0) } else { ((room - size) / 2.0).max(0.0) }
    };
    (along(room.0, size.0, hud.x), along(room.1, size.1, hud.y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_style_draws_with_and_without_readings() {
        let mut fonts = Fonts::default();
        for name in Hud::PRESETS {
            let hud = Hud::preset(name).unwrap();
            let full = draw(&hud, &Reading::example(240.0), 1.0, &mut fonts).unwrap();
            assert!(full.pixels().iter().any(|p| p.alpha() > 200), "{name}");
            assert!(draw(&hud, &Reading::default(), 1.0, &mut fonts).is_some(), "{name}");
            let double = draw(&hud, &Reading::example(240.0), 2.0, &mut fonts).unwrap();
            assert!(double.width().abs_diff(full.width() * 2) <= 2 && double.height().abs_diff(full.height() * 2) <= 2, "{name}");
        }
        let nothing = Hud {
            fps: false, graph: false, low: false, ping: false, server: false, map: false, played: false,
            ..Default::default()
        };
        assert!(draw(&nothing, &Reading::example(60.0), 1.0, &mut fonts).is_none());
    }

    /// Every style over a bright picture and a dark one, to look at.
    #[test]
    #[ignore = "writes a picture to the folder in FASTRAP_SHEET"]
    fn sheet() {
        let mut fonts = Fonts::default();
        let to = std::path::PathBuf::from(std::env::var_os("FASTRAP_SHEET").unwrap());
        let scale = 1.5;
        let mut all = Pixmap::new(1860, 1160).unwrap();
        let mut stage = crate::pictures::Stage::default();
        let sky = |name| fastrap_core::sky::Sky::preset(name).unwrap_or_default();
        let paint = tiny_skia::PixmapPaint::default();
        for (i, name) in Hud::PRESETS.iter().enumerate() {
            let (column, row) = (i as i32 % 3, i as i32 / 3);
            let back = stage.render(610, 570, 8.0, 1.0, &sky(if i % 2 == 0 { "Roblox" } else { "Midnight" })).unwrap();
            all.draw_pixmap(column * 620, row * 580, back.as_ref(), &paint, Transform::identity(), None);
            let hud = Hud::preset(name).unwrap();
            let picture = draw_inside(&hud, &Reading::example(240.0), (610.0, 570.0), scale, &mut fonts).unwrap();
            let (x, y) = spot(&hud, (610.0, 570.0), (picture.width() as f32, picture.height() as f32), scale);
            all.draw_pixmap(column * 620 + x as i32, row * 580 + y as i32, picture.as_ref(), &paint, Transform::identity(), None);
        }
        all.save_png(to.join("sheet.png")).unwrap();
    }

    #[test]
    fn long_cities_are_made_to_fit() {
        let mut fonts = Fonts::default();
        let hud = Hud::default();
        let now = Reading { server: "San Fernando del Valle de Catamarca, AR".into(), at: Some((89.0, 179.9)), ..Reading::example(60.0) };
        assert_eq!(draw(&hud, &now, 1.0, &mut fonts).unwrap().width(), CARD as u32);
    }

    #[test]
    fn it_stays_inside_the_game() {
        let mut hud = Hud::default();
        for (place, _) in fastrap_core::hud::PLACES {
            hud.set_place(place);
            let (x, y) = spot(&hud, (1920.0, 1080.0), (188.0, 300.0), 1.0);
            assert!(x >= 16.0 && y >= 16.0 && x + 188.0 <= 1904.0 && y + 300.0 <= 1064.0, "{place}: {x} {y}");
        }
        assert_eq!(spot(&hud, (100.0, 100.0), (188.0, 300.0), 1.0), (0.0, 0.0));
    }

    #[test]
    fn a_small_game_gets_a_smaller_overlay() {
        let mut fonts = Fonts::default();
        let now = Reading::example(240.0);
        for name in Hud::PRESETS {
            let hud = Hud::preset(name).unwrap();
            let usual = draw(&hud, &now, 1.0, &mut fonts).unwrap();
            let large = draw_inside(&hud, &now, (1920.0, 1080.0), 1.0, &mut fonts).unwrap();
            assert_eq!((large.width(), large.height()), (usual.width(), usual.height()), "{name}");
            let small = draw_inside(&hud, &now, (480.0, 320.0), 1.0, &mut fonts).unwrap();
            let (w, h) = (480.0 - 2.0 * hud.margin + 3.0, 320.0 - 2.0 * hud.margin + 3.0);
            assert!(small.width() as f32 <= w && small.height() as f32 <= h, "{name}: {} x {}", small.width(), small.height());
            assert!(draw_inside(&hud, &now, (0.0, 0.0), 1.0, &mut fonts).is_some(), "{name}");
        }
    }

    #[test]
    fn times_read_naturally() {
        assert_eq!((timer(5), timer(2530), timer(3730)), ("0:05".into(), "42:10".into(), "1:02:10".into()));
        assert_eq!((age(300), age(7500), age(300_000)), ("5 min".into(), "2 h 5 min".into(), "3 days".into()));
    }

    #[test]
    fn the_map_knows_land_from_sea() {
        let is_land = |lat: f32, lon: f32| land(((lon + 180.0) / 2.0) as i32, ((80.0 - lat) / 2.0) as i32);
        assert!(is_land(40.0, -100.0) && is_land(50.0, 10.0) && is_land(-25.0, 135.0));
        assert!(!is_land(30.0, -45.0) && !is_land(0.0, -150.0));
    }
}
