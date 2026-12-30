//! Roblox draws its cursor from 64x64 images whose exact centre is the click point.

use crate::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tiny_skia::{BlendMode, Color, FillRule, FilterQuality, LineJoin, Paint, Path as Outline, PathBuilder, Pixmap, PixmapPaint, Rect, Stroke, Transform};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cursor {
    pub shape: Shape,
    /// What the player sees from edge to edge, outline included. Up to 1.1.0 this was saved as `size` and counted the
    /// empty room around the shape too.
    #[serde(rename = "width")]
    pub size: Option<u32>,
    pub color: String,
    pub outline: String,
    pub outline_width: f32,
    /// These come with the shape, like the size, until the player sets them.
    pub thickness: Option<f32>,
    /// How far the lines stay from the middle.
    pub gap: Option<f32>,
    /// The width of the dot in the middle.
    pub dot: Option<f32>,
    /// Degrees, clockwise.
    pub turn: Option<f32>,
    /// The color of the dot. Without one it has the color of the rest.
    pub dot_color: Option<String>,
    /// Round ends and corners.
    pub round: bool,
    pub glow: f32,
    pub opacity: f32,
    /// Stands in for Roblox's shift lock picture too. Crosshairs do unless the player says no.
    pub on_lock: Option<bool>,
    pub image: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    /// Roblox's own cursor.
    Roblox,
    Arrow,
    Pointer,
    Dot,
    Cross,
    Plus,
    Tee,
    X,
    // Settings from when there were more shapes still load, with the closest one.
    #[serde(alias = "Ring", alias = "Scope", alias = "Corners", alias = "Chevron")]
    Target,
    Image,
}

impl Shape {
    pub const ALL: [Shape; 10] = [
        Shape::Roblox,
        Shape::Arrow,
        Shape::Pointer,
        Shape::Dot,
        Shape::Cross,
        Shape::Plus,
        Shape::Tee,
        Shape::X,
        Shape::Target,
        Shape::Image,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Shape::Roblox => "Roblox's own",
            Shape::Arrow => "Arrow",
            Shape::Pointer => "Pointer",
            Shape::Dot => "Dot",
            Shape::Cross => "Crosshair",
            Shape::Plus => "Plus",
            Shape::Tee => "T shape",
            Shape::X => "X",
            Shape::Target => "Target",
            Shape::Image => "Your image",
        }
    }

    /// Drawn here, so it has a color and an outline.
    pub fn drawn(self) -> bool {
        !matches!(self, Shape::Roblox | Shape::Image)
    }

    /// Made of lines, which have a thickness and room for a dot between them.
    pub fn lines(self) -> bool {
        self.drawn() && !matches!(self, Shape::Arrow | Shape::Pointer | Shape::Dot)
    }

    pub fn has_gap(self) -> bool {
        matches!(self, Shape::Cross | Shape::Plus | Shape::Tee | Shape::X)
    }

    /// A circle looks the same from every side.
    pub fn turns(self) -> bool {
        self.lines() && self != Shape::Target
    }

    /// Has ends or corners that can be round.
    pub fn has_ends(self) -> bool {
        self.drawn() && !matches!(self, Shape::Dot | Shape::Target)
    }

    /// An arrow hangs off its tip, which is the middle of the image, so it can only be half as large.
    pub fn hangs(self) -> bool {
        matches!(self, Shape::Arrow | Shape::Pointer)
    }

    /// Size, thickness, gap, dot and turn. Roblox's own arrow is 23 px tall.
    fn own(self) -> [f32; 5] {
        match self {
            Shape::Arrow | Shape::Pointer => [24.0, 2.0, 0.0, 0.0, 0.0],
            Shape::Dot => [8.0, 2.0, 0.0, 0.0, 0.0],
            Shape::Cross | Shape::Tee => [24.0, 2.0, 4.0, 0.0, 0.0],
            Shape::X => [24.0, 2.0, 4.0, 0.0, 45.0],
            Shape::Target => [24.0, 2.0, 0.0, 4.0, 0.0],
            Shape::Plus => [18.0, 2.0, 0.0, 0.0, 0.0],
            Shape::Roblox => [24.0, 2.0, 0.0, 0.0, 0.0],
            // Pictures made for Roblox have this size, with the room around the pointer in them.
            Shape::Image => [SIZE as f32, 2.0, 0.0, 0.0, 0.0],
        }
    }
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            shape: Shape::Roblox,
            size: None,
            color: "#FFFFFF".into(),
            outline: "#131417".into(),
            outline_width: 1.0,
            thickness: None,
            gap: None,
            dot: None,
            turn: None,
            dot_color: None,
            round: false,
            glow: 0.0,
            opacity: 1.0,
            on_lock: None,
            image: None,
        }
    }
}

pub const FILES: [&str; 2] = [
    "content/textures/Cursors/KeyboardMouse/ArrowCursor.png",
    "content/textures/Cursors/KeyboardMouse/ArrowFarCursor.png",
];

const SIZE: u32 = 64;

/// `#RGB`, `#RRGGBB` or `#RRGGBBAA`.
pub fn parse_color(text: &str) -> Option<[u8; 4]> {
    let hex = text.trim().trim_start_matches('#');
    if !hex.is_ascii() {
        return None;
    }
    let full = if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_string() };
    let byte = |i: usize| u8::from_str_radix(full.get(i..i + 2)?, 16).ok();
    match full.len() {
        6 => Some([byte(0)?, byte(2)?, byte(4)?, 255]),
        8 => Some([byte(0)?, byte(2)?, byte(4)?, byte(6)?]),
        _ => None,
    }
}

fn paint(color: &str) -> Paint<'static> {
    let [r, g, b, a] = parse_color(color).unwrap_or([255; 4]);
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color(Color::from_rgba8(r, g, b, a));
    paint
}

/// How far the glow reaches at most.
const GLOW: f32 = 8.0;

impl Cursor {
    pub fn size(&self) -> f32 {
        self.size.map_or(self.shape.own()[0], |v| v as f32).clamp(4.0, SIZE as f32)
    }

    pub fn thickness(&self) -> f32 {
        self.thickness.unwrap_or(self.shape.own()[1]).clamp(1.0, 16.0).round()
    }

    pub fn gap(&self) -> f32 {
        self.gap.unwrap_or(self.shape.own()[2]).clamp(0.0, 24.0).round()
    }

    pub fn dot(&self) -> f32 {
        self.dot.unwrap_or(self.shape.own()[3]).clamp(0.0, 24.0)
    }

    pub fn turn(&self) -> f32 {
        self.turn.unwrap_or(self.shape.own()[4]).clamp(0.0, 90.0)
    }

    pub fn dot_color(&self) -> &str {
        self.dot_color.as_deref().unwrap_or(&self.color)
    }

    pub fn on_lock(&self) -> bool {
        self.on_lock.unwrap_or(self.shape.lines() || self.shape == Shape::Dot)
    }

    /// Another shape comes with its own size and proportions; the colors stay the player's.
    pub fn set_shape(&mut self, shape: Shape) {
        if self.shape != shape {
            self.shape = shape;
            (self.size, self.thickness, self.gap, self.dot, self.turn) = (None, None, None, None, None);
        }
    }

    /// The image Roblox gets, or `None` for Roblox's own.
    pub fn render(&self) -> Result<Option<Pixmap>> {
        self.render_at(1.0)
    }

    /// The same image `k` times as large, drawn anew so it stays sharp.
    pub fn render_at(&self, k: f32) -> Result<Option<Pixmap>> {
        let k = if k.is_finite() { k.clamp(0.1, 16.0) } else { 1.0 };
        let side = (SIZE as f32 * k).round().max(1.0) as u32;
        let mut map = Pixmap::new(side, side).ok_or("Could not draw the cursor")?;
        let opacity = if self.opacity.is_finite() { self.opacity.clamp(0.05, 1.0) } else { 1.0 };
        match self.shape {
            Shape::Roblox => return Ok(None),
            Shape::Image => {
                let path = self.image.as_deref().ok_or("Pick an image for the cursor first")?;
                draw_image(&mut map, path, self.size(), k)?;
            }
            _ => self.draw(&mut map, k).ok_or("Could not draw the cursor")?,
        }
        if opacity < 1.0 {
            for px in map.data_mut() {
                *px = (*px as f32 * opacity).round() as u8;
            }
        }
        Ok(Some(map))
    }

    fn draw(&self, map: &mut Pixmap, k: f32) -> Option<()> {
        let edge = if self.outline_width.is_finite() { self.outline_width.clamp(0.0, 8.0) } else { 0.0 };
        let glow = if self.glow.is_finite() { self.glow.clamp(0.0, 1.0) } else { 0.0 };
        // Straight lines stay on whole pixels only while nothing has to be shrunk to fit below.
        let room = SIZE as f32 / 2.0 - edge - 2.0 - if glow > 0.0 { GLOW } else { 0.0 };
        let across = if self.shape.hangs() { self.size() - 2.0 * edge } else { self.size() / 2.0 - edge };
        let (body, dot) = self.paths(across.min(room).max(2.0));
        // An odd thickness is centred on a pixel, not between two, or its lines would be blurred.
        let odd = self.shape.lines() && self.shape.turns() && self.thickness() % 2.0 == 1.0;
        let c = SIZE as f32 / 2.0 + if odd { 0.5 } else { 0.0 };
        let turn = if self.shape.turns() { self.turn() } else { 0.0 };
        let mut place = Transform::from_rotate(turn);
        // Nothing may be cut off at the edge of the image.
        let far = [&body, &dot].into_iter().flatten().filter_map(|p| Some(p.clone().transform(place)?.bounds())).fold(1.0f32, |far, b| {
            far.max(-b.left()).max(-b.top()).max(b.right()).max(b.bottom())
        });
        // A sharp corner of the outline reaches further once it is turned.
        let border = edge * if turn % 90.0 == 0.0 { 1.0 } else { std::f32::consts::SQRT_2 };
        let most = SIZE as f32 / 2.0 - border - 1.0 - if odd { 0.5 } else { 0.0 } - if glow > 0.0 { GLOW } else { 0.0 };
        if far > most {
            place = place.post_scale(most / far, most / far);
        }
        let place = place.post_translate(c, c).post_scale(k, k);

        let parts = [(&body, self.color.as_str()), (&dot, self.dot_color())];
        if glow > 0.0 {
            for (path, color) in parts {
                if let Some(path) = path {
                    shine(map, path, color, place, k, glow);
                }
            }
        }
        if edge > 0.0 {
            // Sharp corners only where the shape has them; the dot is round either way.
            let line_join = if self.round || self.shape.hangs() { LineJoin::Round } else { LineJoin::Miter };
            let stroke = Stroke { width: edge * 2.0, line_join, ..Default::default() };
            for (path, _) in parts {
                if let Some(path) = path {
                    map.stroke_path(path, &paint(&self.outline), &stroke, place, None);
                }
            }
        }
        for (path, color) in parts {
            if let Some(path) = path {
                let mut fill = paint(color);
                // The outline is drawn under the shape, so a see-through fill has to replace it, not blend with it.
                fill.blend_mode = BlendMode::Source;
                map.fill_path(path, &fill, FillRule::Winding, place, None);
            }
        }
        (body.is_some() || dot.is_some()).then_some(())
    }

    /// The shape around 0, 0, which is the click point, and its dot.
    fn paths(&self, reach: f32) -> (Option<Outline>, Option<Outline>) {
        let reach = if self.shape.lines() { reach.floor() } else { reach };
        let thick = self.thickness().min(reach);
        let half = thick / 2.0;
        // Free of the outline, so what is set is what stays open.
        let edge = if self.outline_width.is_finite() { self.outline_width.clamp(0.0, 8.0).ceil() } else { 0.0 };
        let gap = if self.gap() > 0.0 { (self.gap() + edge).min(reach - 2.0).max(0.0) } else { 0.0 };
        // Ends on whole pixels, like the sides.
        let fit = |v: f32| v.round() + half.fract();
        let line = |pb: &mut PathBuilder, x0: f32, y0: f32, x1: f32, y1: f32| {
            let across = if x0 == x1 { (half, 0.0) } else { (0.0, half) };
            if let Some(r) = Rect::from_ltrb(x0.min(x1) - across.0, y0.min(y1) - across.1, x0.max(x1) + across.0, y0.max(y1) + across.1) {
                if self.round { round_rect(pb, r, half) } else { pb.push_rect(r) }
            }
        };
        // Lines away from the middle. Without a gap the ones across from each other are one.
        let rays = |pb: &mut PathBuilder, top: bool, from: f32, to: f32| {
            if from <= half {
                line(pb, -to, 0.0, to, 0.0);
                line(pb, 0.0, if top { -to } else { -half }, 0.0, to);
            } else {
                line(pb, -to, 0.0, -from, 0.0);
                line(pb, from, 0.0, to, 0.0);
                line(pb, 0.0, from, 0.0, to);
                if top { line(pb, 0.0, -to, 0.0, -from) }
            }
        };
        let mut pb = PathBuilder::new();
        let mut body = None;
        match self.shape {
            // These hang off their tip, so they have half the image.
            Shape::Arrow => body = polygon(&[(0., 0.), (0., 22.), (5.2, 17.2), (8.8, 25.4), (12.6, 23.7), (9., 15.7), (16., 15.2)], reach / 25.4, self.round),
            Shape::Pointer => body = polygon(&[(0., 0.), (7., 21.5), (10.6, 10.6), (21.5, 7.)], reach / 21.5, self.round),
            Shape::Dot => pb.push_circle(0.0, 0.0, reach),
            Shape::Cross | Shape::Plus | Shape::X => rays(&mut pb, true, fit(gap), fit(reach)),
            Shape::Tee => rays(&mut pb, false, fit(gap), fit(reach)),
            Shape::Target => ring(&mut pb, reach, thick),
            Shape::Roblox | Shape::Image => {}
        }
        let size = if self.shape.lines() { self.dot().min(reach * 2.0) } else { 0.0 };
        let mut spot = PathBuilder::new();
        if size > 3.0 {
            spot.push_circle(0.0, 0.0, size / 2.0);
        } else if let Some(r) = Rect::from_xywh(-size / 2.0, -size / 2.0, size, size).filter(|_| size > 0.0) {
            // A circle this small would only be a blur.
            spot.push_rect(r);
        }
        (body.or_else(|| pb.finish()), spot.finish())
    }

    pub fn png(&self) -> Result<Option<Vec<u8>>> {
        self.render()?.map(|m| m.encode_png().context("Could not save the cursor")).transpose()
    }
}

fn ring(pb: &mut PathBuilder, outer: f32, thick: f32) {
    pb.push_circle(0.0, 0.0, outer);
    let inner = outer - thick;
    if inner <= 0.5 {
        return;
    }
    // The other way around, which makes it a hole.
    let k = inner * 0.552_284_8;
    pb.move_to(inner, 0.0);
    pb.cubic_to(inner, -k, k, -inner, 0.0, -inner);
    pb.cubic_to(-k, -inner, -inner, -k, -inner, 0.0);
    pb.cubic_to(-inner, k, -k, inner, 0.0, inner);
    pb.cubic_to(k, inner, inner, k, inner, 0.0);
    pb.close();
}

fn round_rect(pb: &mut PathBuilder, r: Rect, radius: f32) {
    let radius = radius.min(r.width() / 2.0).min(r.height() / 2.0);
    let k = radius * (1.0 - 0.552_284_8);
    let (left, top, right, bottom) = (r.left(), r.top(), r.right(), r.bottom());
    pb.move_to(left + radius, top);
    pb.line_to(right - radius, top);
    pb.cubic_to(right - k, top, right, top + k, right, top + radius);
    pb.line_to(right, bottom - radius);
    pb.cubic_to(right, bottom - k, right - k, bottom, right - radius, bottom);
    pb.line_to(left + radius, bottom);
    pb.cubic_to(left + k, bottom, left, bottom - k, left, bottom - radius);
    pb.line_to(left, top + radius);
    pb.cubic_to(left, top + k, left + k, top, left + radius, top);
    pb.close();
}

/// A closed shape with its corners taken off a little, or a lot when it is to be round.
fn polygon(points: &[(f32, f32)], k: f32, round: bool) -> Option<Outline> {
    let radius: f32 = if round { 3.2 } else { 1.1 };
    let mut pb = PathBuilder::new();
    let count = points.len();
    for (i, &(x, y)) in points.iter().enumerate() {
        let toward = |(tx, ty): (f32, f32)| {
            let (dx, dy) = (tx - x, ty - y);
            let long = dx.hypot(dy).max(0.001);
            // The tip points at what is clicked, so it stays sharper than the rest.
            let cut = (radius * if i == 0 { 0.6 } else { 1.0 }).min(long * 0.45) / long;
            ((x + dx * cut) * k, (y + dy * cut) * k)
        };
        let (from, to) = (toward(*points.get((i + count - 1) % count)?), toward(*points.get((i + 1) % count)?));
        if i == 0 { pb.move_to(from.0, from.1) } else { pb.line_to(from.0, from.1) }
        pb.quad_to(x * k, y * k, to.0, to.1);
    }
    pb.close();
    pb.finish()
}

/// A soft light around a shape, in its color.
fn shine(map: &mut Pixmap, path: &Outline, color: &str, place: Transform, k: f32, strength: f32) {
    let Some(mut light) = Pixmap::new(map.width(), map.height()) else { return };
    let around = Stroke { width: 3.0, line_join: LineJoin::Round, ..Default::default() };
    light.fill_path(path, &paint("#FFFFFF"), FillRule::Winding, place, None);
    light.stroke_path(path, &paint("#FFFFFF"), &around, place, None);
    let (w, h) = (map.width() as usize, map.height() as usize);
    let mut alpha: Vec<f32> = light.pixels().iter().map(|p| p.alpha() as f32).collect();
    // Three averages in a row are as good as a real blur.
    let radius = (GLOW / 3.0 * k).round().max(1.0) as usize;
    for _ in 0..3 {
        alpha = blur(&alpha, w, h, radius);
        alpha = blur(&alpha, h, w, radius);
    }
    let [r, g, b, _] = parse_color(color).unwrap_or([255; 4]);
    for (px, a) in light.pixels_mut().iter_mut().zip(alpha) {
        *px = tiny_skia::ColorU8::from_rgba(r, g, b, (a * strength * 1.4).min(255.0) as u8).premultiply();
    }
    map.draw_pixmap(0, 0, light.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
}

/// Averages along the rows and turns the picture on its side, so a second time does the columns.
fn blur(from: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    let mut to = vec![0.0; from.len()];
    let count = (radius * 2 + 1) as f32;
    for (y, row) in from.chunks_exact(w).enumerate() {
        let at = |x: usize| row.get(x).copied().unwrap_or(0.0);
        let mut sum: f32 = (0..radius).map(at).sum();
        for x in 0..w {
            sum += at(x + radius);
            if let Some(out) = to.get_mut(x * h + y) {
                *out = sum / count;
            }
            sum -= x.checked_sub(radius).map_or(0.0, at);
        }
    }
    to
}

/// Fits the picture around the click point. Arrow-like pictures can be padded by their author.
fn draw_image(map: &mut Pixmap, path: &Path, size: f32, sharp: f32) -> Result<()> {
    let img = image::open(path).context("Could not open the cursor image")?.to_rgba8();
    let (w, h) = img.dimensions();
    let mut src = Pixmap::new(w, h).ok_or("The cursor image is empty")?;
    for (dst, px) in src.pixels_mut().iter_mut().zip(img.pixels()) {
        *dst = tiny_skia::ColorU8::from_rgba(px[0], px[1], px[2], px[3]).premultiply();
    }
    let k = size * sharp / w.max(h) as f32;
    let c = SIZE as f32 * sharp / 2.0;
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    let place = Transform::from_scale(k, k).post_translate(c - w as f32 * k / 2.0, c - h as f32 * k / 2.0);
    map.draw_pixmap(0, 0, src.as_ref(), &paint, place, None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drawn() -> impl Iterator<Item = Shape> {
        Shape::ALL.into_iter().filter(|s| s.drawn())
    }

    fn alpha(map: &Pixmap, x: u32, y: u32) -> u8 {
        map.pixel(x, y).unwrap().alpha()
    }

    #[test]
    fn every_shape_fits_whatever_is_set() {
        let plain = Cursor::default();
        let looks = [
            plain.clone(),
            Cursor { round: true, glow: 1.0, ..plain.clone() },
            Cursor { thickness: Some(16.0), gap: Some(24.0), dot: Some(24.0), turn: Some(30.0), outline_width: 8.0, ..plain.clone() },
            Cursor { thickness: Some(1.0), gap: Some(0.0), outline_width: 0.0, turn: Some(45.0), ..plain },
        ];
        for shape in drawn() {
            for look in &looks {
                for size in [1, 6, 32, 64, 500] {
                    let map = Cursor { shape, size: Some(size), ..look.clone() }.render().unwrap().unwrap();
                    assert_eq!((map.width(), map.height()), (64, 64));
                    let used = map.pixels().iter().filter(|p| p.alpha() > 0).count();
                    assert!(used >= 4, "{shape:?} {size}");
                    let border = (0..64).any(|i| [(i, 0), (0, i), (i, 63), (63, i)].iter().any(|&(x, y)| alpha(&map, x, y) > 100));
                    assert!(!border, "{shape:?} {size} is cut off");
                }
            }
        }
        for shape in [Shape::Arrow, Shape::Pointer] {
            let map = Cursor { shape, size: Some(64), ..Default::default() }.render().unwrap().unwrap();
            assert!(alpha(&map, 36, 40) > 200, "{shape:?} hangs off the centre");
            assert_eq!(alpha(&map, 20, 20), 0);
        }
    }

    #[test]
    fn a_shape_is_as_large_as_it_says() {
        let seen = |cursor: &Cursor| {
            let map = cursor.render().unwrap().unwrap();
            let mut lit = (0..64).filter(|&y| (0..64).any(|x| alpha(&map, x, y) > 60));
            let first = lit.next().unwrap();
            let rows = (lit.next_back().unwrap() - first + 1) as f32;
            assert!((rows - cursor.size()).abs() <= 1.0, "{:?}: {rows} instead of {}", cursor.shape, cursor.size());
            rows
        };
        for shape in drawn().filter(|s| !matches!(s, Shape::X | Shape::Tee)) {
            let own = seen(&Cursor { shape, ..Default::default() });
            assert!(own <= 24.0, "{shape:?} starts out small");
            for (size, outline_width) in [(12, 1.0), (20, 0.0), (26, 2.0)] {
                seen(&Cursor { shape, size: Some(size), outline_width, ..Default::default() });
            }
        }
        assert_eq!(seen(&Cursor { shape: Shape::Dot, ..Default::default() }), 8.0);
    }

    #[test]
    fn older_settings_still_load() {
        let old: Cursor = serde_json::from_str(r##"{"shape":"Ring","size":32,"color":"#FF0000"}"##).unwrap();
        assert_eq!((old.shape, old.size(), old.color.as_str()), (Shape::Target, 24.0, "#FF0000"));
        let new = Cursor { shape: Shape::Dot, size: Some(12), ..Default::default() };
        assert_eq!(serde_json::from_str::<Cursor>(&serde_json::to_string(&new).unwrap()).unwrap(), new);
    }

    #[test]
    fn a_crosshair_is_there_in_shift_lock_and_an_arrow_is_not() {
        let on = |shape| Cursor { shape, ..Default::default() }.on_lock();
        assert!(on(Shape::Dot) && on(Shape::Cross) && on(Shape::Target));
        assert!(!on(Shape::Arrow) && !on(Shape::Image) && !on(Shape::Roblox));
        assert!(!Cursor { shape: Shape::Cross, on_lock: Some(false), ..Default::default() }.on_lock());
    }

    #[test]
    fn straight_lines_are_sharp() {
        for shape in [Shape::Cross, Shape::Plus, Shape::Tee] {
            for thickness in [1.0, 2.0, 3.0, 4.0] {
                for outline_width in [0.0, 1.0, 2.0] {
                    let map = Cursor { shape, thickness: Some(thickness), dot: Some(0.0), outline_width, ..Default::default() }.render().unwrap().unwrap();
                    assert!(map.pixels().iter().all(|p| matches!(p.alpha(), 0 | 255)), "{shape:?} {thickness} {outline_width}");
                }
            }
        }
    }

    #[test]
    fn settings_change_what_is_drawn() {
        let base = Cursor { shape: Shape::Cross, ..Default::default() };
        let middle = |c: &Cursor| c.render().unwrap().unwrap().pixel(32, 32).unwrap().demultiply();
        assert_eq!(middle(&base).alpha(), 0, "the middle is free");
        assert_eq!(middle(&Cursor { gap: Some(0.0), ..base.clone() }).red(), 255);
        let dot = Cursor { dot: Some(6.0), dot_color: Some("#FF0000".into()), ..base.clone() };
        assert_eq!((middle(&dot).red(), middle(&dot).green()), (255, 0));
        assert_eq!(middle(&Cursor { opacity: 0.5, ..dot.clone() }).alpha(), 128);
        let up = |c: &Cursor| alpha(&c.render().unwrap().unwrap(), 32, 22);
        assert_eq!((up(&base), up(&Cursor { shape: Shape::Tee, ..base.clone() }), up(&Cursor { shape: Shape::X, ..base.clone() })), (255, 0, 0));
        let lit = |c: &Cursor| c.render().unwrap().unwrap().pixels().iter().filter(|p| p.alpha() > 0).count();
        assert!(lit(&Cursor { glow: 0.5, ..base.clone() }) > lit(&base) * 2);

        let mut other = Cursor { color: "#00FF00".into(), ..dot };
        other.set_shape(Shape::Target);
        assert_eq!((other.dot(), other.color.as_str()), (4.0, "#00FF00"));
        assert!(other.gap.is_none() && other.dot.is_none(), "a shape comes with its own proportions");
    }

    #[test]
    fn larger_is_the_same_picture() {
        for shape in drawn() {
            let cursor = Cursor { shape, size: Some(48), ..Default::default() };
            let (small, large) = (cursor.render().unwrap().unwrap(), cursor.render_at(3.0).unwrap().unwrap());
            assert_eq!(large.width(), 192);
            let area = |m: &Pixmap| m.pixels().iter().map(|p| p.alpha() as f32).sum::<f32>();
            let ratio = area(&large) / area(&small) / 9.0;
            assert!((0.97..1.03).contains(&ratio), "{shape:?} {ratio}");
        }
    }

    #[test]
    fn colors() {
        assert_eq!(parse_color("#fff"), Some([255; 4]));
        assert_eq!(parse_color("E0793A80"), Some([0xE0, 0x79, 0x3A, 0x80]));
        for bad in ["", "#12", "zzzzzz", "#ééé"] { assert_eq!(parse_color(bad), None) }
    }

    #[test]
    fn missing_image_is_an_error_not_a_crash() {
        assert!(Cursor { shape: Shape::Image, ..Default::default() }.png().is_err());
        assert!(Cursor { shape: Shape::Image, image: Some("nope.png".into()), ..Default::default() }.png().is_err());
        assert!(Cursor::default().png().unwrap().is_none());
    }
}
