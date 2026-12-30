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
    Color, FillRule, GradientStop, LinearGradient, Mask, Paint, PathBuilder, Pixmap, PixmapPaint, Point,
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
    if !(w > 0.0 && h > 0.0) {
        return None;
    }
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

pub fn round_corners(map: &mut Pixmap, radius: f32) {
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
    cursor.render_at(size.max(1) as f32 / 64.0).ok()?
}

/// A cursor for a tile: Roblox's images hang the pointer off their centre, so the empty
/// part is cut away to sit the shape in the middle.
pub fn cursor_tile(cursor: &Cursor, size: u32) -> Option<Pixmap> {
    let source = self::cursor(cursor, size)?;
    let (mut left, mut top, mut right, mut bottom) = (source.width(), source.height(), 0, 0);
    for y in 0..source.height() {
        for x in 0..source.width() {
            if source.pixel(x, y).is_some_and(|p| p.alpha() > 8) {
                (left, top, right, bottom) = (left.min(x), top.min(y), right.max(x + 1), bottom.max(y + 1));
            }
        }
    }
    source.clone_rect(tiny_skia::IntRect::from_ltrb(left as i32, top as i32, right as i32, bottom as i32)?)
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
        for p in dst.as_chunks_mut::<4>().0 {
            let a = p[3];
            p[0] = p[0].min(a);
            p[1] = p[1].min(a);
            p[2] = p[2].min(a);
        }
    }
    Some(out)
}

pub fn cover(file: &Path, w: u32, h: u32, radius: f32) -> Option<Pixmap> {
    let mut map = fit(image::open(file).ok()?, w, h)?;
    round_corners(&mut map, radius);
    Some(map)
}

/// Crop before scaling. On a portrait monitor a 16:9 image would otherwise be
/// enlarged to over three times the number of pixels that are actually shown.
pub fn fill_image(source: image::DynamicImage, w: u32, h: u32, filter: image::imageops::FilterType) -> image::RgbaImage {
    let (sw, sh) = (source.width(), source.height());
    if sw == 0 || sh == 0 || w == 0 || h == 0 {
        return image::RgbaImage::new(w, h);
    }
    let width = (u64::from(sh) * u64::from(w) / u64::from(h)).clamp(1, u64::from(sw)) as u32;
    let height = (u64::from(sw) * u64::from(h) / u64::from(w)).clamp(1, u64::from(sh)) as u32;
    let cropped = if (width, height) == (sw, sh) { source } else {
        source.crop_imm((sw - width) / 2, (sh - height) / 2, width, height)
    };
    cropped.resize_exact(w, h, filter).into_rgba8()
}

fn fit(source: image::DynamicImage, w: u32, h: u32) -> Option<Pixmap> {
    let filled = fill_image(source, w, h, image::imageops::FilterType::CatmullRom);
    let mut map = Pixmap::new(w, h)?;
    for (to, from) in map.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(filled.pixels()) {
        let a = u16::from(from[3]);
        for c in 0..3 {
            to[c] = (u16::from(from[c]) * a / 255) as u8;
        }
        to[3] = from[3];
    }
    Some(map)
}

pub use fastrap_core::icons::gray;

/// Leave the game visible on the right, with a quiet surface behind the buttons.
pub fn hero(file: Option<&Path>, w: u32, h: u32, radius: f32, [r, g, b]: [u8; 3], monochrome: bool) -> Option<Pixmap> {
    let mut map = match file.and_then(|path| image::open(path).ok()) {
        Some(source) => fit(without_bars(source), w, h)?,
        None => Stage::default().render(w, h, 0.0, 1.0, &Sky::default())?,
    };
    if monochrome {
        gray(map.data_mut());
    }
    let stops = [(0.0, 1.0), (0.23, 0.92), (0.4, 0.76), (0.56, 0.56), (0.76, 0.04), (1.0, 0.0)];
    let stops = stops.map(|(at, a)| GradientStop::new(at, Color::from_rgba(f32::from(r) / 255.0, f32::from(g) / 255.0, f32::from(b) / 255.0, a).unwrap_or(Color::BLACK)));
    let shader = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(w as f32, 0.0), stops.to_vec(), SpreadMode::Pad, Transform::identity());
    if let (Some(shader), Some(all)) = (shader, Rect::from_xywh(0.0, 0.0, w as f32, h as f32)) {
        map.fill_rect(all, &Paint { shader, ..Default::default() }, Transform::identity(), None);
    }
    round_corners(&mut map, radius);
    Some(map)
}

/// Some thumbnails have a bright frame printed all the way around the scene. Look
/// for matching, straight edges on all four sides to avoid cropping ordinary artwork.
fn frame_inset(gray: &image::GrayImage) -> Option<(u32, u32)> {
    let (w, h) = gray.dimensions();
    if w.min(h) < 96 {
        return None;
    }
    let edge = |width: u32, height: u32, pixel: &dyn Fn(u32, u32) -> u8| {
        // Sample the middle of the line, away from frame corners and logos.
        let line = |x: u32| (0..24).filter(|i| {
            let y = (12 + i) * height / 48;
            pixel(x - 1, y).abs_diff(pixel(x + 1, y)) > 22
        }).count() >= 21;
        let depths = (width / 32..=width / 8).rev();
        let left = depths.clone().find(|&d| line(d))?;
        let right = depths.into_iter().find(|&d| line(width - 1 - d))?;
        (left.abs_diff(right) <= width / 36).then_some(left.max(right) + 2)
    };
    let x = edge(w, h, &|x, y| gray.get_pixel(x, y)[0])?;
    let y = edge(h, w, &|y, x| gray.get_pixel(x, y)[0])?;
    Some((x, y))
}

/// A full-bleed background omits bars or a printed frame. A separate thumbnail
/// always keeps the original composition.
pub fn without_bars(picture: image::DynamicImage) -> image::DynamicImage {
    let small = picture.to_luma8();
    let (w, h) = small.dimensions();
    if let Some((x, y)) = frame_inset(&small) {
        return picture.crop_imm(x, y, w - 2 * x, h - 2 * y);
    }
    let dark = |mut line: Box<dyn Iterator<Item = u8> + '_>| line.all(|l| l < 24);
    let row = |y: u32| dark(Box::new((0..w).map(|x| small.get_pixel(x, y).0[0])));
    let column = |x: u32| dark(Box::new((0..h).map(|y| small.get_pixel(x, y).0[0])));
    // More than this is a dark picture, not a bar.
    let (most_x, most_y) = (w / 6, h / 6);
    let count = |most: u32, bar: &dyn Fn(u32) -> bool| (0..most).take_while(|&i| bar(i)).count() as u32;
    let bars = [count(most_x, &column), count(most_x, &|i| column(w - 1 - i)), count(most_y, &row), count(most_y, &|i| row(h - 1 - i))];
    let [left, right, top, bottom] = bars.map(|b| if b == 0 { 0 } else { b + 1 });
    if bars == [0; 4] || bars[0] == most_x || bars[1] == most_x || bars[2] == most_y || bars[3] == most_y {
        return picture;
    }
    picture.crop_imm(left, top, w - left - right, h - top - bottom)
}

/// Font files, loaded once per weight.
#[derive(Default)]
pub struct Fonts {
    loaded: HashMap<(PathBuf, u16), Option<Rc<FontVec>>>,
    overlay: Option<Glyphs>,
}

/// A live counter uses the same few digits at the same subpixel positions.
/// Keep their coverage, so warning colors and the background can still change.
#[derive(PartialEq, Eq, Hash)]
struct GlyphKey {
    // The loaded fonts stay alive for the lifetime of the cache.
    font: *const FontVec,
    id: ab_glyph::GlyphId,
    size: u32,
    position: (u32, u32),
    canvas: (i32, i32),
    alpha: u8,
}

#[derive(Default)]
struct Glyphs {
    masks: HashMap<GlyphKey, Vec<(u32, u8)>>,
    pixels: usize,
}

impl Glyphs {
    fn keep(&mut self, key: GlyphKey, mask: Vec<(u32, u8)>) {
        // Bound memory even with a changing window size or an unusual font.
        if self.masks.len() >= 1024 || self.pixels + mask.capacity() > 48 * 1024 {
            self.masks.clear();
            self.pixels = 0;
        }
        self.pixels += mask.capacity();
        self.masks.insert(key, mask);
    }
}

pub fn windows_font(file: &str) -> PathBuf {
    let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    Path::new(&windows).join("Fonts").join(file)
}

/// Added to a weight for the cut of Windows' font that is meant for large words.
pub const DISPLAY: u16 = 10_000;

impl Fonts {
    pub fn for_overlay() -> Self {
        Self { overlay: Some(Glyphs::default()), ..Default::default() }
    }

    /// Whether there is a letter for this, in the font or in one that stands in for it.
    pub fn has(&mut self, path: &Path, weight: u16, c: char) -> bool {
        self.holding(path, weight, c).is_some_and(|f| f.glyph_id(c).0 != 0)
    }

    pub fn load(&mut self, path: &Path, weight: u16) -> Option<Rc<FontVec>> {
        self.loaded
            .entry((path.to_path_buf(), weight))
            .or_insert_with(|| {
                let mut font = FontVec::try_from_vec(std::fs::read(path).ok()?).ok()?;
                font.set_variation(b"wght", (weight % DISPLAY) as f32);
                if weight >= DISPLAY {
                    font.set_variation(b"opsz", 36.0);
                }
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

    /// Every letter with its font and how far it reaches. Digits of small text all take the same
    /// room, so counting numbers do not make the text beside them jump.
    fn letters(&mut self, path: &Path, weight: u16, size: f32, text: &str) -> Vec<(Rc<FontVec>, ab_glyph::GlyphId, f32)> {
        let Some(main) = self.load(path, weight) else { return Vec::new() };
        let scaled = main.as_scaled(em(&main, size));
        let large = weight >= DISPLAY;
        // Large names stand closer together.
        let closer = if weight >= DISPLAY + 700 { size * 0.028 } else { 0.0 };
        let digit = if !large && text.as_bytes().iter().any(u8::is_ascii_digit) {
            ('0'..='9').map(|c| scaled.h_advance(scaled.glyph_id(c))).fold(0.0, f32::max)
        } else {
            0.0
        };
        let mut last_digit = false;
        let mut out: Vec<(Rc<FontVec>, ab_glyph::GlyphId, f32)> = Vec::with_capacity(text.len());
        for c in text.chars() {
            let id = scaled.glyph_id(c);
            let fallback;
            let (font, id, face) = if id.0 == 0 && !c.is_whitespace() {
                let Some(other) = self.holding(path, weight, c) else { continue };
                fallback = other;
                (&fallback, fallback.glyph_id(c), fallback.as_scaled(em(&fallback, size)))
            } else {
                (&main, id, scaled)
            };
            if !last_digit && !c.is_ascii_digit() && let Some(before) = out.last_mut()
                && Rc::ptr_eq(&before.0, font)
            {
                before.2 += face.kern(before.1, id);
            }
            last_digit = c.is_ascii_digit();
            let reach = if last_digit && !large { digit } else { face.h_advance(id) - closer };
            out.push((font.clone(), id, reach));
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
        let pixels = map.pixels_mut();
        let mut blend = |index: u32, coverage: u8| {
            let Some(p) = pixels.get_mut(index as usize) else { return };
            let a = u32::from(coverage);
            let over = |new: u8, old: u8| ((new as u32 * a + old as u32 * (255 - a) + 127) / 255) as u8;
            let alpha = over(255, p.alpha());
            let part = |new, old| over(new, old).min(alpha);
            let mixed = [part(color.red(), p.red()), part(color.green(), p.green()), part(color.blue(), p.blue())];
            if let Some(new) = tiny_skia::PremultipliedColorU8::from_rgba(mixed[0], mixed[1], mixed[2], alpha) {
                *p = new;
            }
        };
        for (font, id, reach) in self.letters(path, weight, size, text) {
            let key = GlyphKey {
                font: Rc::as_ptr(&font), id, size: size.to_bits(), position: (x.to_bits(), y.to_bits()), canvas: (w, h), alpha: color.alpha(),
            };
            let position = ab_glyph::point(x, y);
            x += reach;
            if let Some(mask) = self.overlay.as_ref().and_then(|cache| cache.masks.get(&key)) {
                for &(index, coverage) in mask {
                    blend(index, coverage);
                }
                continue;
            }
            let Some(outline) = font.outline_glyph(id.with_scale_and_position(em(&font, size), position)) else { continue };
            let bounds = outline.px_bounds();
            let keep = self.overlay.is_some() && bounds.width() * bounds.height() <= 4096.0;
            let mut mask = Vec::new();
            outline.draw(|gx, gy, cover| {
                let (px, py) = (bounds.min.x as i32 + gx as i32, bounds.min.y as i32 + gy as i32);
                let coverage = (cover.clamp(0.0, 1.0) * color.alpha() as f32).round() as u8;
                if coverage == 0 || px < 0 || py < 0 || px >= w || py >= h {
                    return;
                }
                let index = py as u32 * w as u32 + px as u32;
                if keep {
                    mask.push((index, coverage));
                }
                blend(index, coverage);
            });
            if keep && let Some(cache) = &mut self.overlay {
                cache.keep(key, mask);
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_and_tall_crops_keep_the_center_and_fill_the_requested_size() {
        let picture = image::RgbaImage::from_fn(15, 9, |x, y| image::Rgba([x as u8, y as u8, 1, 255]));
        for (w, h) in [(3, 9), (15, 3), (15, 9), (1, 91), (91, 1)] {
            let result = fill_image(picture.clone().into(), w, h, image::imageops::FilterType::Nearest);
            assert_eq!(result.dimensions(), (w, h));
            assert_eq!(result.get_pixel(w / 2, h / 2), picture.get_pixel(7, 4));
        }
    }

    #[test]
    fn only_a_complete_frame_is_cropped() {
        let picture = |sides: bool| image::GrayImage::from_fn(320, 180, |x, y| {
            let edge = !(15..165).contains(&y) || (sides && !(25..295).contains(&x));
            image::Luma([if edge { 220 } else { 64 }])
        });
        assert_eq!(frame_inset(&picture(false)), None);
        assert_eq!(frame_inset(&picture(true)), Some((27, 17)));
        let cropped = without_bars(image::DynamicImage::ImageLuma8(picture(true)));
        assert_eq!((cropped.width(), cropped.height()), (266, 146));
        assert!(cropped.to_luma8().pixels().all(|p| p[0] == 64));
    }
}
