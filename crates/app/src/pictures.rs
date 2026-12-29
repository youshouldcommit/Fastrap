//! Everything the window draws itself: the preview, cursors and samples of fonts.

use ab_glyph::{Font as _, FontVec, ScaleFont as _, VariableFont as _};
use fastrap_core::lang;
use fastrap_core::cursor::{Cursor, parse_color};
use fastrap_core::sky::Sky;
use slint::{Rgba8Pixel, SharedPixelBuffer};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use tiny_skia::{
    Color, FillRule, FilterQuality, GradientStop, LinearGradient, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Point,
    Rect, SpreadMode, Transform,
};

const SCENE: &[u8] = include_bytes!("../../../assets/stage/scene.png");

/// Pixels that can cross threads; the window turns them into an image with
/// `Image::from_rgba8_premultiplied`.
pub fn buffer(map: &Pixmap) -> SharedPixelBuffer<Rgba8Pixel> {
    SharedPixelBuffer::clone_from_slice(map.data(), map.width(), map.height())
}

pub fn rgba(text: &str) -> Color {
    let [r, g, b, a] = parse_color(text).unwrap_or([0, 0, 0, 255]);
    Color::from_rgba8(r, g, b, a)
}

pub fn solid(color: Color) -> Paint<'static> {
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color(color);
    paint
}

pub fn rounded(w: f32, h: f32, radius: f32) -> Option<tiny_skia::Path> {
    let r = radius.clamp(0.0, w.min(h) / 2.0);
    // Distance of a cubic's handles that best matches a quarter circle.
    let k = r * 0.447_715;
    let mut p = PathBuilder::new();
    p.move_to(r, 0.0);
    p.line_to(w - r, 0.0);
    p.cubic_to(w - k, 0.0, w, k, w, r);
    p.line_to(w, h - r);
    p.cubic_to(w, h - k, w - k, h, w - r, h);
    p.line_to(r, h);
    p.cubic_to(k, h, 0.0, h - k, 0.0, h - r);
    p.line_to(0.0, r);
    p.cubic_to(0.0, k, k, 0.0, r, 0.0);
    p.close();
    p.finish()
}

fn gradient(map: &mut Pixmap, colors: [&str; 3]) {
    let h = map.height() as f32;
    let stops = [0.0, 0.55, 0.75].iter().zip(colors).map(|(at, c)| GradientStop::new(*at, rgba(c))).collect();
    let shader = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, h), stops, SpreadMode::Pad, Transform::identity());
    if let (Some(shader), Some(all)) = (shader, Rect::from_xywh(0.0, 0.0, map.width() as f32, h)) {
        map.fill_rect(all, &Paint { shader, ..Default::default() }, Transform::identity(), None);
    }
}

fn round_corners(map: &mut Pixmap, radius: f32) {
    let (w, h) = (map.width(), map.height());
    let (Some(mut mask), Some(path)) = (Mask::new(w, h), rounded(w as f32, h as f32, radius)) else { return };
    mask.fill_path(&path, FillRule::Winding, true, Transform::identity());
    map.apply_mask(&mask);
}

fn stars(map: &mut Pixmap, amount: f32, dot: f32) {
    let (w, h) = (map.width() as f32, map.height() as f32);
    // A fixed scatter, so the sky does not jump around while it is being edited.
    let mut seed = 0x2545_F491u32;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        (seed % 10_000) as f32 / 10_000.0
    };
    for _ in 0..(amount.clamp(0.0, 1.0) * 220.0) as u32 {
        let (x, y, size, bright) = (next() * w, next() * h * 0.55, next(), next());
        let mut p = PathBuilder::new();
        p.push_circle(x, y, dot * (0.6 + size * size));
        if let Some(path) = p.finish() {
            let color = Color::from_rgba(1.0, 1.0, 1.0, 0.35 + bright * 0.6).unwrap_or(Color::WHITE);
            map.fill_path(&path, &solid(color), FillRule::Winding, Transform::identity(), None);
        }
    }
}

pub fn cursor(cursor: &Cursor, size: u32) -> Option<Pixmap> {
    let source = cursor.render().ok()??;
    let mut map = Pixmap::new(size.max(1), size.max(1))?;
    let k = size as f32 / source.width() as f32;
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    map.draw_pixmap(0, 0, source.as_ref(), &paint, Transform::from_scale(k, k), None);
    Some(map)
}

/// A cursor for a tile: Roblox's images hang the pointer off their centre, so the empty
/// part is cut away to sit the shape in the middle.
pub fn cursor_tile(cursor: &Cursor, size: u32) -> Option<Pixmap> {
    let source = cursor.render().ok()??;
    let (mut left, mut top, mut right, mut bottom) = (source.width(), source.height(), 0, 0);
    for y in 0..source.height() {
        for x in 0..source.width() {
            if source.pixel(x, y).is_some_and(|p| p.alpha() > 8) {
                (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1));
            }
        }
    }
    if right <= left || bottom <= top {
        return None;
    }
    let k = size as f32 / source.width() as f32;
    let mut map = Pixmap::new(((right - left) as f32 * k).ceil() as u32, ((bottom - top) as f32 * k).ceil() as u32)?;
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    let place = Transform::from_row(k, 0.0, 0.0, k, -(left as f32) * k, -(top as f32) * k);
    map.draw_pixmap(0, 0, source.as_ref(), &paint, place, None);
    Some(map)
}

/// The preview's sky and village at one size, kept so color edits only redraw the sky.
#[derive(Default)]
pub struct Stage {
    scene: Option<Pixmap>,
}

impl Stage {
    pub fn render(&mut self, w: u32, h: u32, radius: f32, dot: f32, sky: &Sky) -> Option<Pixmap> {
        let mut map = Pixmap::new(w.max(1), h.max(1))?;
        gradient(&mut map, [&sky.top, &sky.middle, &sky.bottom]);
        if sky.stars > 0.0 {
            stars(&mut map, sky.stars, dot);
        }
        if self.scene.as_ref().is_none_or(|s| s.width() != map.width() || s.height() != map.height()) {
            self.scene = scene(map.width(), map.height());
        }
        if let Some(scene) = &self.scene {
            map.draw_pixmap(0, 0, scene.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        round_corners(&mut map, radius);
        Some(map)
    }
}

/// The village scaled to cover the stage, standing on its bottom edge.
fn scene(w: u32, h: u32) -> Option<Pixmap> {
    let source = image::load_from_memory_with_format(SCENE, image::ImageFormat::Png).ok()?.to_rgba8();
    let (sw, sh) = source.dimensions();
    let k = (w as f32 / sw as f32).max(h as f32 / sh as f32);
    let (rw, rh) = ((sw as f32 * k).ceil() as u32, (sh as f32 * k).ceil() as u32);
    // Lanczos keeps the small details; scaling straight alpha would fringe the roofline.
    let mut premultiplied = source;
    for p in premultiplied.pixels_mut() {
        let a = p[3] as u16;
        for c in 0..3 {
            p[c] = (p[c] as u16 * a / 255) as u8;
        }
    }
    let scaled = image::imageops::resize(&premultiplied, rw, rh, image::imageops::FilterType::CatmullRom);
    let mut out = Pixmap::new(w, h)?;
    let (ox, oy) = ((rw.saturating_sub(w)) / 2, rh.saturating_sub(h));
    let row = w.min(rw) as usize * 4;
    let data = out.data_mut();
    for y in 0..h.min(rh) {
        let from = ((y + oy) * rw + ox) as usize * 4;
        let to = (y * w) as usize * 4;
        let (Some(src), Some(dst)) = (scaled.as_raw().get(from..from + row), data.get_mut(to..to + row)) else { continue };
        dst.copy_from_slice(src);
        // The filter can ring a color above its alpha, which is not a valid premultiplied pixel.
        for p in dst.chunks_exact_mut(4) {
            let a = p[3];
            p[0] = p[0].min(a);
            p[1] = p[1].min(a);
            p[2] = p[2].min(a);
        }
    }
    Some(out)
}

/// Font files, loaded once per weight.
#[derive(Default)]
pub struct Fonts {
    loaded: HashMap<(PathBuf, u16), Option<Rc<FontVec>>>,
}

pub fn windows_font(file: &str) -> PathBuf {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    Path::new(&windows).join("Fonts").join(file)
}

impl Fonts {
    pub fn load(&mut self, path: &Path, weight: u16) -> Option<Rc<FontVec>> {
        self.loaded
            .entry((path.to_path_buf(), weight))
            .or_insert_with(|| {
                let mut font = FontVec::try_from_vec(std::fs::read(path).ok()?).ok()?;
                font.set_variation(b"wght", weight as f32);
                Some(Rc::new(font))
            })
            .clone()
    }

    /// Width of one line at `size` pixels per em.
    pub fn width(&mut self, path: &Path, weight: u16, size: f32, text: &str) -> f32 {
        let Some(font) = self.load(path, weight) else { return text.chars().count() as f32 * size * 0.55 };
        let scaled = font.as_scaled(em(&font, size));
        let mut last = None;
        let mut x = 0.0;
        for c in text.chars() {
            let id = scaled.glyph_id(c);
            x += last.map_or(0.0, |l| scaled.kern(l, id)) + scaled.h_advance(id);
            last = Some(id);
        }
        x
    }

    /// The font that has a letter: the chosen one, or the one Windows has for its script.
    fn holding(&mut self, path: &Path, weight: u16, c: char) -> Option<Rc<FontVec>> {
        let font = self.load(path, weight)?;
        if c.is_whitespace() || font.glyph_id(c).0 != 0 {
            return Some(font);
        }
        let others: &[&str] = match c {
            '\u{ac00}'..='\u{d7a3}' => &["malgun.ttf"],
            // The same characters are drawn differently in Chinese and Japanese.
            '\u{2e80}'.. if lang::current() == "zh-CN" => &["msyh.ttc", "YuGothM.ttc"],
            '\u{2e80}'.. => &["YuGothM.ttc", "msyh.ttc"],
            _ => &["segoeui.ttf"],
        };
        let other = others.iter().filter_map(|file| self.load(&windows_font(file), 500)).find(|f| f.glyph_id(c).0 != 0);
        Some(other.unwrap_or(font))
    }

    /// Every letter with its font and how far it reaches. Digits all take the same room, so
    /// counting numbers do not make the text beside them jump.
    fn letters(&mut self, path: &Path, weight: u16, size: f32, text: &str) -> Vec<(Rc<FontVec>, ab_glyph::GlyphId, f32)> {
        let Some(main) = self.load(path, weight) else { return Vec::new() };
        let scaled = main.as_scaled(em(&main, size));
        let digit = ('0'..='9').map(|c| scaled.h_advance(scaled.glyph_id(c))).fold(0.0, f32::max);
        let mut last: Option<char> = None;
        let mut out: Vec<(Rc<FontVec>, ab_glyph::GlyphId, f32)> = Vec::with_capacity(text.len());
        for c in text.chars() {
            let Some(font) = self.holding(path, weight, c) else { continue };
            let scaled = font.as_scaled(em(&font, size));
            let id = scaled.glyph_id(c);
            if let (Some(l), Some(before)) = (last.filter(|l| !l.is_ascii_digit() && !c.is_ascii_digit()), out.last_mut())
                && Rc::ptr_eq(&before.0, &font)
            {
                before.2 += scaled.kern(scaled.glyph_id(l), id);
            }
            let reach = if c.is_ascii_digit() { digit } else { scaled.h_advance(id) };
            out.push((font, id, reach));
            last = Some(c);
        }
        out
    }

    /// Width of what `write` writes.
    pub fn measure(&mut self, path: &Path, weight: u16, size: f32, text: &str) -> f32 {
        self.letters(path, weight, size, text).iter().map(|(.., reach)| reach).sum()
    }

    /// Writes one line over what is there, starting at `x` and standing on `y`.
    #[allow(clippy::too_many_arguments)]
    pub fn write(&mut self, map: &mut Pixmap, path: &Path, weight: u16, size: f32, (mut x, y): (f32, f32), color: Color, text: &str) {
        let (w, h) = (map.width() as i32, map.height() as i32);
        let color = color.to_color_u8();
        for (font, id, reach) in self.letters(path, weight, size, text) {
            let glyph = id.with_scale_and_position(em(&font, size), ab_glyph::point(x, y));
            x += reach;
            let Some(outline) = font.outline_glyph(glyph) else { continue };
            let bounds = outline.px_bounds();
            let pixels = map.pixels_mut();
            outline.draw(|gx, gy, cover| {
                let (px, py) = (bounds.min.x as i32 + gx as i32, bounds.min.y as i32 + gy as i32);
                if px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let Some(p) = pixels.get_mut((py * w + px) as usize) else { return };
                let a = (cover.clamp(0.0, 1.0) * color.alpha() as f32).round() as u32;
                let over = |new: u8, old: u8| ((new as u32 * a + old as u32 * (255 - a) + 127) / 255) as u8;
                let alpha = over(255, p.alpha());
                let part = |new, old| over(new, old).min(alpha);
                let mixed = [part(color.red(), p.red()), part(color.green(), p.green()), part(color.blue(), p.blue())];
                if let Some(new) = tiny_skia::PremultipliedColorU8::from_rgba(mixed[0], mixed[1], mixed[2], alpha) {
                    *p = new;
                }
            });
        }
    }

    /// Lines of text as a picture, so any font file can be shown without installing it.
    /// `None` when the file cannot be read.
    pub fn text(&mut self, path: &Path, size: f32, line: f32, color: &str, lines: &[&str]) -> Option<Pixmap> {
        let font = self.load(path, 500)?;
        let widest = lines.iter().map(|l| self.width(path, 500, size, l)).fold(1.0, f32::max);
        let mut map = Pixmap::new((widest + size * 0.3).ceil() as u32, (line * lines.len() as f32).ceil().max(1.0) as u32)?;
        let [r, g, b, _] = parse_color(color).unwrap_or([255; 4]);
        let scale = em(&font, size);
        let scaled = font.as_scaled(scale);
        let (w, h) = (map.width() as i32, map.height() as i32);
        for (n, text) in lines.iter().enumerate() {
            let baseline = line * n as f32 + (line + scaled.ascent() + scaled.descent()) / 2.0;
            let mut x = 0.0;
            let mut last = None;
            for c in text.chars() {
                let id = scaled.glyph_id(c);
                x += last.map_or(0.0, |l| scaled.kern(l, id));
                last = Some(id);
                let glyph = id.with_scale_and_position(scale, ab_glyph::point(x, baseline.round()));
                x += scaled.h_advance(id);
                let Some(outline) = font.outline_glyph(glyph) else { continue };
                let bounds = outline.px_bounds();
                let pixels = map.pixels_mut();
                outline.draw(|gx, gy, cover| {
                    let (px, py) = (bounds.min.x as i32 + gx as i32, bounds.min.y as i32 + gy as i32);
                    if px < 0 || py < 0 || px >= w || py >= h {
                        return;
                    }
                    let a = (cover.clamp(0.0, 1.0) * 255.0) as u8;
                    let pre = |v: u8| (v as u16 * a as u16 / 255) as u8;
                    if let Some(p) = pixels.get_mut((py * w + px) as usize)
                        && a > p.alpha()
                        && let Some(new) = tiny_skia::PremultipliedColorU8::from_rgba(pre(r), pre(g), pre(b), a)
                    {
                        *p = new;
                    }
                });
            }
        }
        Some(map)
    }
}

/// Color emoji of one font, side by side, `size` pixels high. `None` when the file cannot
/// be read or has no color glyphs for any of them.
pub fn emoji(path: &Path, size: f32, chars: &[char]) -> Option<Pixmap> {
    let data = std::fs::read(path).ok()?;
    let face = ttf_parser::Face::parse(&data, 0).ok()?;
    let k = size / face.units_per_em() as f32;
    let step = (size * 1.35).ceil();
    let mut map = Pixmap::new((step * chars.len() as f32) as u32, (size * 1.25).ceil() as u32)?;
    let mut drawn = false;
    for (n, c) in chars.iter().enumerate() {
        let Some(glyph) = face.glyph_index(*c) else { continue };
        let base = Transform::from_row(k, 0.0, 0.0, -k, step * n as f32, size);
        let mut painter = Emoji { face: &face, map: &mut map, base, path: None, drawn: false };
        let ink = ttf_parser::RgbaColor::new(255, 255, 255, 255);
        let color = face.paint_color_glyph(glyph, 0, ink, &mut painter).is_some() && painter.drawn;
        // Fonts without color layers still have a plain shape to show.
        if !color {
            ttf_parser::colr::Painter::outline_glyph(&mut painter, glyph);
            painter.fill(Color::WHITE);
        }
        drawn |= painter.drawn;
    }
    drawn.then_some(map)
}

struct Emoji<'a, 'f> {
    face: &'a ttf_parser::Face<'f>,
    map: &'a mut Pixmap,
    base: Transform,
    path: Option<tiny_skia::Path>,
    drawn: bool,
}

impl Emoji<'_, '_> {
    fn fill(&mut self, color: Color) {
        if let Some(path) = &self.path {
            self.map.fill_path(path, &solid(color), FillRule::Winding, self.base, None);
            self.drawn = true;
        }
    }
}

struct Outline(PathBuilder);

impl ttf_parser::OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
        self.0.quad_to(a, b, x, y);
    }
    fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
        self.0.cubic_to(a, b, c, d, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn plain_color(c: ttf_parser::RgbaColor) -> Color {
    Color::from_rgba8(c.red, c.green, c.blue, c.alpha)
}

// Gradients are painted with their first color, which is close enough at chat size.
impl<'a> ttf_parser::colr::Painter<'a> for Emoji<'_, '_> {
    fn outline_glyph(&mut self, glyph_id: ttf_parser::GlyphId) {
        let mut outline = Outline(PathBuilder::new());
        self.path = self.face.outline_glyph(glyph_id, &mut outline).and_then(|_| outline.0.finish());
    }

    fn paint(&mut self, paint: ttf_parser::colr::Paint<'a>) {
        use ttf_parser::colr::Paint as P;
        let color = match paint {
            P::Solid(c) => Some(plain_color(c)),
            P::LinearGradient(g) => g.stops(0, &[]).next().map(|s| plain_color(s.color)),
            P::RadialGradient(g) => g.stops(0, &[]).next().map(|s| plain_color(s.color)),
            P::SweepGradient(g) => g.stops(0, &[]).next().map(|s| plain_color(s.color)),
        };
        if let Some(color) = color {
            self.fill(color);
        }
    }

    fn push_clip(&mut self) {}
    fn push_clip_box(&mut self, _: ttf_parser::colr::ClipBox) {}
    fn pop_clip(&mut self) {}
    fn push_layer(&mut self, _: ttf_parser::colr::CompositeMode) {}
    fn pop_layer(&mut self) {}
    fn push_transform(&mut self, _: ttf_parser::Transform) {}
    fn pop_transform(&mut self) {}
}

fn em(font: &FontVec, size: f32) -> ab_glyph::PxScale {
    ab_glyph::PxScale::from(size * font.height_unscaled() / font.units_per_em().unwrap_or(1000.0))
}
