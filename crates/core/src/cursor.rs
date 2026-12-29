//! Roblox draws its cursor from 64x64 images whose exact centre is the click point.

use crate::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tiny_skia::{Color, FillRule, LineJoin, Paint, PathBuilder, Pixmap, PixmapPaint, Stroke, Transform};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cursor {
    pub shape: Shape,
    pub size: u32,
    pub color: String,
    pub outline: String,
    pub outline_width: f32,
    pub image: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Shape {
    /// Roblox's own cursor.
    Roblox,
    Arrow,
    Dot,
    Cross,
    Ring,
    Plus,
    Image,
}

impl Shape {
    pub const ALL: [Shape; 7] =
        [Shape::Roblox, Shape::Arrow, Shape::Dot, Shape::Cross, Shape::Ring, Shape::Plus, Shape::Image];

    pub fn label(self) -> &'static str {
        match self {
            Shape::Roblox => "Roblox's own",
            Shape::Arrow => "Arrow",
            Shape::Dot => "Dot",
            Shape::Cross => "Crosshair",
            Shape::Ring => "Ring",
            Shape::Plus => "Plus",
            Shape::Image => "Your image",
        }
    }
}

impl Default for Cursor {
    fn default() -> Self {
        Self {
            shape: Shape::Roblox,
            size: 32,
            color: "#FFFFFF".into(),
            outline: "#131417".into(),
            outline_width: 2.5,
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

impl Cursor {
    /// The 64x64 image, or `None` for Roblox's own.
    pub fn render(&self) -> Result<Option<Pixmap>> {
        let mut map = Pixmap::new(SIZE, SIZE).unwrap();
        // Everything has to stay inside the image, so an arrow, which hangs off its
        // tip at the centre, can use half of it and centred shapes all of it.
        let size = self.size.clamp(6, 64) as f32;
        let edge = self.outline_width.clamp(0.0, 8.0);
        let c = SIZE as f32 / 2.0;
        let mut pb = PathBuilder::new();
        match self.shape {
            Shape::Roblox => return Ok(None),
            Shape::Image => {
                let path = self.image.as_deref().ok_or("Pick an image for the cursor first")?;
                draw_image(&mut map, path, size)?;
                return Ok(Some(map));
            }
            Shape::Arrow => {
                let k = (size / 2.0 - edge - 1.5).max(4.0) / 27.0;
                let points = [(0., 0.), (0., 24.), (6., 18.5), (10.5, 27.), (15., 25.), (10.8, 16.8), (18.5, 16.8)];
                for (i, (x, y)) in points.iter().enumerate() {
                    let (x, y) = (c + x * k, c + y * k);
                    if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
                }
                pb.close();
            }
            Shape::Dot => pb.push_circle(c, c, (size / 2.0 - edge - 1.0).max(1.5) * 0.6),
            Shape::Ring => {
                let outer = (size / 2.0 - edge - 1.0).max(3.0);
                pb.push_circle(c, c, outer);
                pb.push_circle(c, c, outer * 0.68);
            }
            Shape::Cross | Shape::Plus => {
                let reach = (size / 2.0 - edge - 1.0).max(3.0);
                let half = (size / 22.0).max(1.0);
                let gap = if self.shape == Shape::Cross { reach * 0.38 } else { 0.0 };
                if gap == 0.0 {
                    let (h, r) = (half, reach);
                    let p = [(-h, -r), (h, -r), (h, -h), (r, -h), (r, h), (h, h), (h, r), (-h, r), (-h, h), (-r, h), (-r, -h), (-h, -h)];
                    for (i, (x, y)) in p.iter().enumerate() {
                        if i == 0 { pb.move_to(c + x, c + y) } else { pb.line_to(c + x, c + y) }
                    }
                    pb.close();
                } else {
                    for (dx, dy) in [(0., -1.), (0., 1.), (-1., 0.), (1., 0.)] {
                        let (x0, y0) = (c + dx * gap, c + dy * gap);
                        let (x1, y1) = (c + dx * reach, c + dy * reach);
                        let (px, py) = (if dy != 0. { half } else { 0. }, if dx != 0. { half } else { 0. });
                        if let Some(r) = tiny_skia::Rect::from_ltrb(x0.min(x1) - px, y0.min(y1) - py, x0.max(x1) + px, y0.max(y1) + py) {
                            pb.push_rect(r);
                        }
                    }
                }
            }
        }
        let path = pb.finish().ok_or("Could not draw the cursor")?;
        if edge > 0.0 {
            let stroke = Stroke { width: edge * 2.0, line_join: LineJoin::Round, ..Default::default() };
            map.stroke_path(&path, &paint(&self.outline), &stroke, Transform::identity(), None);
        }
        let mut fill = paint(&self.color);
        // The outline is drawn under the shape, so a see-through fill has to replace it, not blend with it.
        fill.blend_mode = tiny_skia::BlendMode::Source;
        map.fill_path(&path, &fill, FillRule::EvenOdd, Transform::identity(), None);
        Ok(Some(map))
    }

    pub fn png(&self) -> Result<Option<Vec<u8>>> {
        self.render()?.map(|m| m.encode_png().context("Could not save the cursor")).transpose()
    }
}

/// Fits the picture around the click point. Arrow-like pictures can be padded by their author.
fn draw_image(map: &mut Pixmap, path: &Path, size: f32) -> Result<()> {
    let img = image::open(path).context("Could not open the cursor image")?.to_rgba8();
    let (w, h) = img.dimensions();
    let mut src = Pixmap::new(w, h).ok_or("The cursor image is empty")?;
    for (dst, px) in src.pixels_mut().iter_mut().zip(img.pixels()) {
        *dst = tiny_skia::ColorU8::from_rgba(px[0], px[1], px[2], px[3]).premultiply();
    }
    let k = size / w.max(h) as f32;
    let c = SIZE as f32 / 2.0;
    let paint = PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
    let place = Transform::from_scale(k, k).post_translate(c - w as f32 * k / 2.0, c - h as f32 * k / 2.0);
    map.draw_pixmap(0, 0, src.as_ref(), &paint, place, None);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_fits_and_marks_the_click_point() {
        for shape in Shape::ALL {
            if matches!(shape, Shape::Roblox | Shape::Image) { continue }
            for size in [1, 6, 32, 64, 500] {
                let map = Cursor { shape, size, ..Default::default() }.render().unwrap().unwrap();
                assert_eq!((map.width(), map.height()), (64, 64));
                let used = map.pixels().iter().filter(|p| p.alpha() > 0).count();
                assert!(used > 4, "{shape:?} {size}");
                let border = (0..64).any(|i| [(i, 0), (0, i), (i, 63), (63, i)].iter().any(|&(x, y)| map.pixel(x, y).unwrap().alpha() > 200));
                assert!(!border, "{shape:?} {size} is cut off");
            }
        }
        let arrow = Cursor { shape: Shape::Arrow, size: 64, ..Default::default() }.render().unwrap().unwrap();
        assert!(arrow.pixel(33, 36).unwrap().alpha() > 200, "the arrow hangs off the centre");
        assert_eq!(arrow.pixel(20, 20).unwrap().alpha(), 0);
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
