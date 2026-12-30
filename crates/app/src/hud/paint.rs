//! Draws the overlay. The game and the preview in the settings use the same picture.

use super::frames::POINTS;
use crate::pictures::{Fonts, rgba, rounded, solid, windows_font};
use fastrap_core::countries;
use fastrap_core::hud::{Dots, Hud, Line, Map, Shape, Where};
use fastrap_core::lang::tr;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use tiny_skia::{Color, FillRule, LineCap, LineJoin, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};

/// Land and sea in steps of half a degree: 720 across from 180 W, 360 down from 90 N, a bit each.
/// Made from Natural Earth, which is in the public domain, by `tools/world.py`.
const LAND: &[u8] = include_bytes!("../../../../assets/stage/land.bin");
const LAND_SIZE: (i32, i32) = (720, 360);

const PAD: f32 = 16.0;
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
    /// City and country, as the companion found it.
    pub server: String,
    /// Two letters.
    pub country: String,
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
            country: "US".into(),
            at: Some((39.0, -77.5)),
            server_age: Some(2 * 3600 + 300),
            played: Some(42 * 60 + 10),
            clock: "21:04".into(),
            cpu: Some(0.23),
            memory: Some(1_900_000_000),
        }
    }
}

#[derive(PartialEq)]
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

/// A reading in words. `None` for the lines that are not text.
fn part(line: Line, hud: &Hud, now: &Reading) -> Option<Part> {
    let slow = |v: Option<f32>| hud.warn && v.is_some_and(|v| v < hud.warn_fps);
    let part = |label: &str, value: Option<String>, unit: &str, bad| {
        let value = value.unwrap_or_else(|| "-".into());
        Some(Part { label: tr(label), value: tr(&value), unit: tr(unit), timed: unit == "ms", bad })
    };
    let whole = |v: f32| v.round().to_string();
    let percent = |v: f32| format!("{}%", (v * 100.0).round());
    match line {
        Line::Fps => part("FPS", now.fps.map(whole), "FPS", slow(now.fps)),
        Line::Low => part("1% low", now.low.map(whole), "low", slow(now.low)),
        Line::FrameTime => part("Frame time", now.fps.filter(|f| *f > 0.0).map(|f| format!("{:.1}", 1000.0 / f)), "ms", false),
        Line::Ping => part("Ping", now.ping.map(|p| p.to_string()), "ms", hud.warn && now.ping.is_some_and(|p| p as f32 > hud.warn_ping)),
        Line::Loss => part("Lost pings", now.loss.map(percent), "lost", hud.warn && now.loss.is_some_and(|l| l > 0.0)),
        Line::Played => part("Playing", now.played.map(timer), "", false),
        Line::ServerAge => part("Server age", now.server_age.map(age), "old", false),
        Line::Clock => part("Clock", Some(now.clock.clone()), "", false),
        Line::Cpu => part("Processor", now.cpu.map(percent), "CPU", false),
        Line::Memory => part("Memory", now.memory.map(|m| format!("{:.1} GB", m as f64 / 1e9)), "", false),
        Line::Graph | Line::Map | Line::Server => None,
    }
}

#[derive(PartialEq)]
enum Block {
    Text(Line, Part),
    Graph,
    Map((f32, f32)),
    Server(String),
}

/// Compare what the player sees. Fractional FPS changes, hidden counters and seconds
/// on a minute clock should not wake the compositor. Warning colors still count.
#[derive(PartialEq)]
pub struct Content {
    blocks: Vec<Block>,
    line: Vec<f32>,
}

pub fn content(hud: &Hud, now: &Reading) -> Content {
    let block = |line| match line {
        Line::Graph => Some(Block::Graph),
        Line::Map => now.at.map(Block::Map),
        Line::Server => {
            let place = match hud.server {
                Where::Country if !now.country.is_empty() => countries::name(&now.country),
                _ => now.server.clone(),
            };
            (!place.is_empty()).then_some(Block::Server(place))
        }
        line => part(line, hud, now).map(|p| Block::Text(line, p)),
    };
    let blocks = hud.lines().into_iter().filter(|l| hud.shows(*l)).filter_map(block).collect();
    let line = if hud.graph { now.line.clone() } else { Vec::new() };
    Content { blocks, line }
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

/// Whether most of a square of `size` degrees around this point is land, give or take the coast.
fn land(lat: f32, lon: f32, size: f32) -> bool {
    let cells = ((size * 2.0).round() as i32).max(1);
    let (left, top) = (((lon - size / 2.0 + 180.0) * 2.0).round() as i32, ((90.0 - lat - size / 2.0) * 2.0).round() as i32);
    let mut hits = 0;
    for y in (top..top + cells).filter(|y| (0..LAND_SIZE.1).contains(y)) {
        for x in left..left + cells {
            let bit = (y * LAND_SIZE.0 + x.rem_euclid(LAND_SIZE.0)) as usize;
            hits += i32::from(LAND.get(bit / 8).is_some_and(|byte| byte & (128 >> (bit % 8)) != 0));
        }
    }
    hits * 5 >= cells * cells * 2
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

/// The dots of a map and what they cover.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Grid {
    columns: i32,
    rows: i32,
    /// Degrees from one dot to the next.
    step: f32,
    /// The same in whole pixels, or the dots would blur into each other.
    gap: u32,
    /// Latitude and longitude of the top left corner.
    corner: (f32, f32),
}

impl Grid {
    /// For a map `width` pixels wide.
    fn new(hud: &Hud, (lat, lon): (f32, f32), width: f32) -> Grid {
        let gap = match hud.dots {
            Dots::Large => (width / 52.0).round().max(3.0),
            Dots::Small => (width / 78.0).round().max(2.0),
            Dots::Solid => 1.0,
        };
        let (columns, gap) = (((width / gap) as i32).max(1), gap as u32);
        if hud.map == Map::World {
            let step = 360.0 / columns as f32;
            // Without the ice at both ends, unless the server stands on it.
            let (top, bottom) = (lat.max(78.0), lat.min(-56.0));
            return Grid { columns, rows: ((top - bottom) / step).ceil() as i32, step, gap, corner: (top, -180.0) };
        }
        let step = 104.0 / columns as f32;
        let rows = (42.0 / step).round() as i32;
        let tall = rows as f32 * step;
        // The server stands on the middle of a dot.
        let half = |n: i32| (n / 2) as f32 * step + step / 2.0;
        Grid { columns, rows, step, gap, corner: ((lat + half(rows)).clamp(tall - 90.0, 84.0), lon - half(columns)) }
    }
}

/// The map as last drawn. It is the same from one look to the next, and has too many dots to
/// draw twice a second.
type Drawn = Option<(Grid, (f32, f32), f32, [Color; 2], Pixmap)>;
thread_local! {
    static WORLD: RefCell<Drawn> = const { RefCell::new(None) };
}

/// The map on its own, for the page with its settings.
pub fn map(hud: &Hud, now: &Reading, width: f32, k: f32, [dots, mark]: [&str; 2]) -> Option<Pixmap> {
    let at = now.at?;
    let map = world(Grid::new(hud, at, width), at, k, [rgba(dots), rgba(mark)])?;
    if hud.map == Map::World {
        return Some(map);
    }
    // Without the empty sea at the sides, so the land stands in the middle of its card.
    let (w, h) = (map.width() as usize, map.height() as usize);
    let land = |x: &usize| (0..h).filter(|y| map.pixels().get(y * w + x).is_some_and(|p| p.alpha() > 40)).count() > h / 16;
    let (left, right) = ((0..w).find(land)?, (0..w).rev().find(land)?);
    map.clone_rect(tiny_skia::IntRect::from_xywh(left as i32, 0, (right - left + 1) as u32, h as u32)?)
}

/// The world around the server as dots.
fn world(grid: Grid, server: (f32, f32), k: f32, [dots, mark]: [Color; 2]) -> Option<Pixmap> {
    let gap = grid.gap as f32;
    let mut map = Pixmap::new(grid.columns as u32 * grid.gap, grid.rows as u32 * grid.gap)?;
    // Around the world the dots go on at the other side, so only a region fades out there.
    let sides = grid.columns as f32 * grid.step < 350.0;
    let place = ((server.1 - grid.corner.1).rem_euclid(360.0) / grid.step, (grid.corner.0 - server.0) / grid.step);
    for row in 0..grid.rows {
        for column in 0..grid.columns {
            // Clear around the server, so its mark is seen on any color.
            if (column as f32 + 0.5 - place.0).hypot(row as f32 + 0.5 - place.1) * gap < 7.0 * k {
                continue;
            }
            let (lat, lon) = (grid.corner.0 - (row as f32 + 0.5) * grid.step, grid.corner.1 + (column as f32 + 0.5) * grid.step);
            if !land(lat, lon, grid.step) {
                continue;
            }
            // Fades out at the edges, so it does not look cut off.
            let edge = |i: i32, n: i32| ((i + 1).min(n - i) as f32 * 9.0 / grid.columns as f32).min(1.0);
            let strength = if sides { edge(column, grid.columns) * edge(row, grid.rows) } else { 1.0 };
            let (x, y) = (column as f32 * gap, row as f32 * gap);
            match grid.gap {
                // Dots this small are whole pixels, with a faint glow or the land would look dark.
                1..=3 => {
                    let dot = (gap - 1.0).max(1.0);
                    for (size, alpha) in [(gap, if gap > 1.0 { 0.3 / dot } else { 0.0 }), (dot, 1.0)] {
                        if let Some(dot) = Rect::from_xywh(x, y, size, size) {
                            map.fill_rect(dot, &solid(faded(dots, strength * alpha)), Transform::identity(), None);
                        }
                    }
                }
                _ => circle(&mut map, x + gap / 2.0, y + gap / 2.0, 0.38 * gap, faded(dots, strength)),
            }
        }
    }
    let (x, y) = (place.0 * gap, place.1.clamp(0.5, grid.rows as f32 - 0.5) * gap);
    circle(&mut map, x, y, 6.0 * k, faded(mark, 0.25));
    circle(&mut map, x, y, 3.2 * k, mark);
    Some(map)
}

fn sheet(width: f32, height: f32, k: f32, hud: &Hud) -> Option<Pixmap> {
    let mut map = Pixmap::new((width * k).ceil().max(1.0) as u32, (height * k).ceil().max(1.0) as u32)?;
    let path = rounded(map.width() as f32, map.height() as f32, hud.radius * k)?;
    map.fill_path(&path, &solid(faded(rgba(&hud.background), hud.shade)), FillRule::Winding, Transform::identity(), None);
    Some(map)
}

fn card(hud: &Hud, now: &Content, pen: &mut Pen) -> Option<Pixmap> {
    let all = &now.blocks;
    let (wide, big, line) = (hud.width.clamp(120.0, 400.0), hud.number.clamp(12.0, 100.0), hud.spacing.clamp(16.0, 60.0));
    let inner = wide - 2.0 * PAD;
    // Every block says how much room it takes, with what it needs above it.
    let above = |i: usize| match (all.get(i), i.checked_sub(1).and_then(|i| all.get(i))) {
        (_, None) => 0.0,
        (Some(Block::Map(_)), _) => 24.0,
        (Some(Block::Text(Line::Fps, _)), _) => 6.0,
        (_, Some(Block::Map(_))) => 2.0,
        _ => 0.0,
    };
    let k = pen.k;
    let grid = |at| Grid::new(hud, at, inner * k);
    let tall = |block: &Block| match block {
        Block::Text(Line::Fps, _) => big,
        Block::Graph => 36.0,
        Block::Map(at) => (grid(*at).rows as u32 * grid(*at).gap) as f32 / k,
        Block::Text(..) | Block::Server(_) => line,
    };
    let last = if matches!(all.last(), Some(Block::Map(_))) { 14.0 } else { 7.0 };
    let height = 14.0 + all.iter().enumerate().map(|(i, b)| above(i) + tall(b)).sum::<f32>() + last;
    let mut map = sheet(wide, height, pen.k, hud)?;
    let mut y = 14.0;
    let row = |pen: &mut Pen, map: &mut Pixmap, y: f32, label: &str, value: &str, color: Color| {
        let muted = pen.muted;
        let y = y + line / 2.0 + 5.5;
        let room = inner - pen.width(label, 14.0, 500) - 10.0;
        let (text, size, width) = pen.fitted(value, 14.0, 650, inner);
        if width <= room {
            pen.write(map, label, (PAD, y), 14.0, 500, muted);
            pen.write(map, &text, (wide - PAD - width, y), size, 650, color);
        } else {
            // A long city needs the whole line and says by itself what it is.
            pen.write(map, &text, (PAD, y), size, 650, color);
        }
    };
    for (i, block) in all.iter().enumerate() {
        y += above(i);
        match block {
            Block::Text(Line::Fps, fps) => {
                let (color, muted) = (pen.color(fps), pen.muted);
                pen.write(&mut map, &fps.value, (PAD - big * 0.0375, y + big * 0.75), big, 750, color);
                let width = pen.width(&fps.value, big, 750);
                pen.write(&mut map, &fps.unit, (PAD + width + 6.0, y + big * 0.75), 14.0, 500, muted);
            }
            Block::Graph => graph(&mut map, &now.line, (PAD, y + 1.0), (inner, 28.0), pen.k, rgba(&hud.line), 1.5),
            Block::Text(_, part) => {
                let value = if part.timed { format!("{} {}", part.value, part.unit) } else { part.value.clone() };
                let color = pen.color(part);
                row(pen, &mut map, y, &part.label, &value, color);
            }
            Block::Server(place) => {
                let color = pen.text;
                row(pen, &mut map, y, &tr("Server"), place, color);
            }
            Block::Map(at) => {
                if i > 0
                    && let Some(rule) = Rect::from_xywh(PAD * pen.k, ((y - 12.0) * pen.k).round(), inner * pen.k, pen.k.max(1.0).round())
                {
                    map.fill_rect(rule, &solid(faded(pen.muted, 0.22)), Transform::identity(), None);
                }
                let (grid, width, colors) = (grid(*at), inner * pen.k, [rgba(&hud.land), rgba(&hud.mark)]);
                WORLD.with_borrow_mut(|kept| {
                    if !kept.as_ref().is_some_and(|(g, s, w, c, _)| (*g, *s, *w, *c) == (grid, *at, width, colors)) {
                        *kept = world(grid, *at, pen.k, colors).map(|map| (grid, *at, width, colors, map));
                    }
                    if let Some((.., dots)) = kept {
                        let x = PAD * pen.k + (width - dots.width() as f32) / 2.0;
                        let (x, y) = (x.round() as i32, (y * pen.k).round() as i32);
                        map.draw_pixmap(x, y, dots.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                    }
                });
            }
        }
        y += tall(block);
    }
    Some(map)
}

/// One piece of the bar or one line of numbers: its texts, with their size, weight and color.
type Piece<'a> = Vec<(&'a str, f32, u16, Color)>;

/// In order, with `None` where the graph goes.
fn pieces<'a>(now: &'a Content, pen: &Pen, sizes: [f32; 2]) -> Vec<Option<Piece<'a>>> {
    let piece = |block: &'a Block| match block {
        Block::Graph | Block::Map(_) => None,
        Block::Server(place) => Some(vec![(place.as_str(), sizes[1] + 1.0, 600, pen.text)]),
        Block::Text(_, part) => {
            let color = pen.color(part);
            let mut piece = vec![(part.value.as_str(), sizes[0], 700, color)];
            if !part.unit.is_empty() {
                piece.push((part.unit.as_str(), sizes[1], 500, pen.muted));
            }
            Some(piece)
        }
    };
    now.blocks.iter().map(piece).collect()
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

fn bar(hud: &Hud, now: &Content, pen: &mut Pen) -> Option<Pixmap> {
    const SIDE: f32 = 18.0;
    const GAP: f32 = 26.0;
    const GRAPH: f32 = 74.0;
    let all = pieces(now, pen, [15.0, 13.0]);
    let widths: Vec<f32> = all.iter().map(|p| p.as_ref().map_or(GRAPH, |p| length(p, pen))).collect();
    // The graph belongs to the FPS when it comes right after them.
    let order: Vec<Line> = hud.lines().into_iter().filter(|l| hud.shows(*l)).collect();
    let joined = order.windows(2).any(|pair| pair == [Line::Fps, Line::Graph]);
    let gap = |i: usize| match all.get(i) {
        _ if i == 0 => 0.0,
        Some(None) if joined => 12.0,
        _ => GAP,
    };
    let width = 2.0 * SIDE + widths.iter().enumerate().map(|(i, w)| gap(i) + w).sum::<f32>();
    let mut map = sheet(width, BAR, pen.k, hud)?;
    let mut x = SIDE;
    for (i, (piece, width)) in all.iter().zip(&widths).enumerate() {
        x += gap(i);
        if gap(i) == GAP
            && let Some(line) = Rect::from_xywh(((x - GAP / 2.0) * pen.k).round(), 11.0 * pen.k, pen.k.max(1.0).round(), 16.0 * pen.k)
        {
            map.fill_rect(line, &solid(faded(pen.muted, 0.3)), Transform::identity(), None);
        }
        match piece {
            Some(piece) => put(&mut map, piece, x, 24.3, pen),
            None => graph(&mut map, &now.line, (x, 10.0), (GRAPH, 17.0), pen.k, rgba(&hud.line), 1.3),
        }
        x += width;
    }
    Some(map)
}

fn numbers(hud: &Hud, now: &Content, pen: &mut Pen) -> Option<Pixmap> {
    const LINE: f32 = 25.0;
    const GRAPH: (f32, f32) = (110.0, 34.0);
    /// Room for the dark edge around the letters.
    const EDGE: f32 = 4.0;
    pen.halo = true;
    let all = pieces(now, pen, [20.0, 16.0]);
    let sizes: Vec<(f32, f32)> = all.iter().map(|p| p.as_ref().map_or(GRAPH, |p| (length(p, pen), LINE))).collect();
    let widest = sizes.iter().map(|(w, _)| *w).fold(1.0, f32::max);
    let (width, height) = (widest + 2.0 * EDGE, sizes.iter().map(|(_, h)| h).sum::<f32>() + 2.0 * EDGE);
    let mut map = Pixmap::new((width * pen.k).ceil() as u32, (height * pen.k).ceil().max(1.0) as u32)?;
    let mut y = EDGE;
    for (piece, (width, height)) in all.iter().zip(sizes) {
        let x = EDGE + (widest - width) * hud.x.clamp(0.0, 1.0);
        match piece {
            Some(piece) => put(&mut map, piece, x, y + 19.0, pen),
            None => {
                let (at, size) = ((x, y + 5.0), (GRAPH.0, 24.0));
                graph(&mut map, &now.line, at, size, pen.k, Color::from_rgba8(0, 0, 0, 130), 3.6);
                graph(&mut map, &now.line, at, size, pen.k, rgba(&hud.line), 1.5);
            }
        }
        y += height;
    }
    Some(map)
}

/// The overlay with `scale` pixels for each of its own, or `None` when it shows nothing.
pub fn draw(hud: &Hud, now: &Reading, scale: f32, fonts: &mut Fonts) -> Option<Pixmap> {
    render(hud, &content(hud, now), scale, fonts)
}

fn render(hud: &Hud, now: &Content, scale: f32, fonts: &mut Fonts) -> Option<Pixmap> {
    if now.blocks.is_empty() {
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
pub fn draw_inside(hud: &Hud, now: &Content, room: (f32, f32), scale: f32, fonts: &mut Fonts) -> Option<Pixmap> {
    let picture = render(hud, now, scale, fonts)?;
    let share = |room: f32, size: u32| (room - 2.0 * hud.margin.clamp(0.0, 400.0) * scale).max(room * 0.5) / size.max(1) as f32;
    let fit = share(room.0, picture.width()).min(share(room.1, picture.height()));
    // Below a third nobody could read it, and a game that is minimized has no room at all.
    if fit >= 1.0 { Some(picture) } else { render(hud, now, scale * fit.max(0.33), fonts) }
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
    fn repaint_only_for_visible_changes_including_warnings_and_graphs() {
        let mut hud = Hud::preset("Just FPS").unwrap();
        hud.warn = true;
        hud.warn_fps = 60.0;
        let mut now = Reading { fps: Some(60.1), ..Default::default() };
        let first = content(&hud, &now);
        now.fps = Some(60.3);
        now.played = Some(5);
        now.ping = Some(40);
        now.line = vec![16.6];
        assert!(first == content(&hud, &now));
        now.fps = Some(59.9);
        assert!(first != content(&hud, &now), "same digits, different warning");
        now.fps = Some(60.1);
        hud.graph = true;
        let graph = content(&hud, &now);
        now.line.push(32.0);
        assert!(graph != content(&hud, &now));
    }

    #[test]
    fn warm_overlay_and_uncached_preview_agree_pixel_for_pixel() {
        let mut live = Fonts::for_overlay();
        let mut preview = Fonts::default();
        for name in Hud::PRESETS {
            let hud = Hud::preset(name).unwrap();
            for (fps, scale) in [(61.0, 1.0), (60.9, 1.0), (29.0, 1.0), (299.0, 1.25), (299.0, 1.25)] {
                let now = Reading::example(fps);
                let expected = draw(&hud, &now, scale, &mut preview).unwrap();
                let actual = draw(&hud, &now, scale, &mut live).unwrap();
                assert!(expected.data() == actual.data(), "{name}, {fps}, {scale}");
            }
        }
    }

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
            fps: false, graph: false, low: false, ping: false, server: Where::Off, map: Map::Off, played: false,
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
            let picture = draw_inside(&hud, &content(&hud, &Reading::example(240.0)), (610.0, 570.0), scale, &mut fonts).unwrap();
            let (x, y) = spot(&hud, (610.0, 570.0), (picture.width() as f32, picture.height() as f32), scale);
            all.draw_pixmap(column * 620 + x as i32, row * 580 + y as i32, picture.as_ref(), &paint, Transform::identity(), None);
        }
        all.save_png(to.join("sheet.png")).unwrap();

        // Servers all over the world, on every kind of map.
        let mut all = Pixmap::new(1900, 1160).unwrap();
        all.fill(Color::from_rgba8(90, 110, 90, 255));
        let places = ["US", "BR", "DE", "SG", "JP", "AU", "FJ", "ZA", "IN", "IS"];
        for (i, code) in places.into_iter().enumerate() {
            let (map, dots) = [(Map::Region, Dots::Small), (Map::Region, Dots::Solid), (Map::World, Dots::Small), (Map::World, Dots::Large), (Map::Region, Dots::Large)][i % 5];
            let hud = Hud { map, dots, server: Where::Country, low: false, played: false, shade: 1.0, ..Default::default() };
            let now = Reading { country: code.into(), at: countries::middle(code), ..Reading::example(240.0) };
            let picture = draw(&hud, &now, 1.9, &mut fonts).unwrap();
            all.draw_pixmap(10 + i as i32 % 5 * 376, 10 + i as i32 / 5 * 570, picture.as_ref(), &paint, Transform::identity(), None);
        }
        all.save_png(to.join("maps.png")).unwrap();
        // How long drawing takes, the first time and with the map at hand.
        for _ in 0..2 {
            let start = std::time::Instant::now();
            draw(&Hud::default(), &Reading::example(61.0), 1.0, &mut fonts).unwrap();
            println!("drawn in {:?}", start.elapsed());
        }
    }

    #[test]
    fn long_cities_are_made_to_fit() {
        let mut fonts = Fonts::default();
        let hud = Hud::default();
        let now = Reading { server: "San Fernando del Valle de Catamarca, AR".into(), at: Some((89.0, 179.9)), ..Reading::example(60.0) };
        assert_eq!(draw(&hud, &now, 1.0, &mut fonts).unwrap().width(), hud.width as u32);
    }

    #[test]
    fn it_stays_inside_the_game() {
        let mut hud = Hud::default();
        for (place, _) in fastrap_core::hud::PLACES {
            hud.set_place(place);
            let (x, y) = spot(&hud, (1920.0, 1080.0), (188.0, 300.0), 1.0);
            let edge = hud.margin;
            assert!(x >= edge && y >= edge && x + 188.0 <= 1920.0 - edge && y + 300.0 <= 1080.0 - edge, "{place}: {x} {y}");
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
            let now = content(&hud, &now);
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
        let is_land = |lat, lon| land(lat, lon, 1.4);
        assert!(is_land(40.0, -100.0) && is_land(50.0, 10.0) && is_land(-25.0, 135.0) && is_land(1.0, 101.8));
        assert!(!is_land(30.0, -45.0) && !is_land(0.0, -150.0));
    }

    #[test]
    fn every_country_has_a_place_on_every_map() {
        // The date line, both ends of the world and tiny islands included.
        for code in ["US", "SG", "FJ", "TV", "KI", "NZ", "AQ", "SJ", "MV", "BR", "RU", "HM"] {
            let at = countries::middle(code).unwrap();
            for map in [Map::Region, Map::World] {
                for dots in [Dots::Large, Dots::Small, Dots::Solid] {
                    let grid = Grid::new(&Hud { map, dots, ..Default::default() }, at, 156.0);
                    let row = (grid.corner.0 - at.0) / grid.step;
                    assert!(row >= 0.0 && row <= grid.rows as f32, "{code} {map:?} {dots:?}: {row}");
                    let [land, mark] = [Color::from_rgba8(0, 0, 255, 255), Color::from_rgba8(255, 0, 0, 255)];
                    let drawn = world(grid, at, 1.0, [land, mark]).unwrap();
                    assert!(drawn.pixels().iter().any(|p| p.red() > 250), "{code} {map:?} {dots:?}");
                }
            }
        }
    }

    #[test]
    fn the_location_goes_as_far_as_the_player_wants() {
        let now = Reading::example(60.0);
        let place = |server| content(&Hud { server, map: Map::Off, ..Default::default() }, &now).blocks.into_iter().find_map(|b| match b {
            Block::Server(place) => Some(place),
            _ => None,
        });
        assert_eq!(place(Where::City).as_deref(), Some("Ashburn, US"));
        assert_eq!(place(Where::Country).as_deref(), Some("United States"));
        assert_eq!(place(Where::Off), None);
        let hud = Hud { graph: true, server: Where::Off, map: Map::Off, ..Default::default() };
        assert!(matches!(content(&hud, &now).blocks[..], [Block::Text(Line::Fps, _), Block::Graph, ..]), "everything else stays");
    }
}
