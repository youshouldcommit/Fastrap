//! Puts another name and sign where the Roblox app shows its own. Both are parts of larger
//! pictures that Roblox arranges anew in every version, so they are looked for by their shape.

use crate::icons::Set;
use crate::theme::Logo;
use image::{Rgba, RgbaImage};
use tiny_skia::{Color, FillRule, Paint, Path, PathBuilder, PathSegment, Pixmap, Point, Transform};
use ttf_parser::{Face, OutlineBuilder};

/// Folders of the pictures.
pub const SHEETS: [&str; 2] =
    ["ExtraContent/LuaPackages/Packages/_Index/FoundationImages/FoundationImages/SpriteSheets", "ExtraContent/textures/ui/ImageSet/LuaApp"];
/// Roblox's name and sign on their own, to know what to look for.
pub const NAME: &str = "ExtraContent/textures/ui/LuaApp/graphic/Auth/logo_white_1x.png";
pub const SIGN: &str = "content/textures/loading/robloxTilt.png";
/// The picture of the window.
pub const WINDOW: &str = "ExtraContent/textures/ui/LuaApp/icons/pc_window_icon_128.png";

/// The letters the name is written in, which come with Roblox.
pub fn font(set: Set) -> &'static str {
    match set {
        Set::Roblox | Set::Solar => "content/fonts/BuilderExtended-Bold.otf",
        Set::Pixel => "content/fonts/PressStart2P-Regular.ttf",
        Set::Sticker => "content/fonts/FredokaOne-Regular.ttf",
    }
}

/// Left, top, right and bottom of something in a picture.
type Spot = [u32; 4];
const KEY: u32 = 16;

pub struct Finder {
    /// Where each letter of the name starts and ends, as shares of its width.
    letters: Vec<(f32, f32)>,
    sign: Vec<f32>,
}

/// Everything in a picture that hangs together.
fn pieces(picture: &RgbaImage) -> Vec<Spot> {
    let (w, h) = picture.dimensions();
    let solid = |x: u32, y: u32| picture.get_pixel(x, y).0[3] > 40;
    let mut seen = vec![false; (w * h) as usize];
    let mut out = Vec::new();
    let mut open = Vec::new();
    for start in 0..w * h {
        let (x, y) = (start % w, start / w);
        if seen[start as usize] || !solid(x, y) {
            continue;
        }
        seen[start as usize] = true;
        open.push((x, y));
        let mut spot = [x, y, x + 1, y + 1];
        while let Some((x, y)) = open.pop() {
            spot = [spot[0].min(x), spot[1].min(y), spot[2].max(x + 1), spot[3].max(y + 1)];
            for ny in y.saturating_sub(1)..(y + 2).min(h) {
                for nx in x.saturating_sub(1)..(x + 2).min(w) {
                    let at = (ny * w + nx) as usize;
                    if !seen[at] && solid(nx, ny) {
                        seen[at] = true;
                        open.push((nx, ny));
                    }
                }
            }
        }
        out.push(spot);
    }
    out
}

/// How much of each of 16 by 16 fields is filled.
fn key(picture: &RgbaImage, [x0, y0, x1, y1]: Spot) -> Vec<f32> {
    let cut = image::imageops::crop_imm(picture, x0, y0, x1 - x0, y1 - y0).to_image();
    let alpha = image::ImageBuffer::from_fn(x1 - x0, y1 - y0, |x, y| image::Luma([f32::from(cut.get_pixel(x, y).0[3]) / 255.0]));
    image::imageops::resize(&alpha, KEY, KEY, image::imageops::FilterType::Triangle).into_raw()
}

impl Finder {
    pub fn new(name: &[u8], sign: &[u8]) -> Option<Finder> {
        let read = |png: &[u8]| Some(image::load_from_memory(png).ok()?.into_rgba8());
        let mut all = pieces(&read(name)?);
        all.sort_unstable();
        let (first, last) = (all.first()?[0] as f32, all.last()?[2] as f32);
        let share = |x: u32| (x as f32 - first) / (last - first);
        let sign = read(sign)?;
        let whole = pieces(&sign).into_iter().max_by_key(|s| (s[2] - s[0]) * (s[3] - s[1]))?;
        // One piece would be found everywhere.
        (all.len() >= 4).then(|| Finder { letters: all.iter().map(|s| (share(s[0]), share(s[2]))).collect(), sign: key(&sign, whole) })
    }

    /// Everywhere the name stands.
    fn names(&self, pieces: &[Spot]) -> Vec<Spot> {
        let large: Vec<&Spot> = pieces.iter().filter(|p| p[2] - p[0] > 6 && p[3] - p[1] > 8).collect();
        let mut out = Vec::new();
        for first in &large {
            for last in &large {
                let (w, h) = (last[2] as f32 - first[0] as f32, first[3] as f32 - first[1] as f32);
                if !(4.4..6.6).contains(&(w / h)) || last[3].abs_diff(first[3]) > 3 {
                    continue;
                }
                let near = |a: u32, share: f32| (a as f32 - first[0] as f32 - share * w).abs() <= (w * 0.02).max(2.0);
                let level = |p: &Spot| p[3].abs_diff(first[3]) as f32 <= h * 0.4;
                if self.letters.iter().all(|(from, to)| large.iter().any(|p| near(p[0], *from) && near(p[2], *to) && level(p))) {
                    out.push([first[0], first[1].min(last[1]), last[2], first[3].max(last[3])]);
                }
            }
        }
        out
    }

    /// Everywhere the sign stands, in white.
    fn signs(&self, picture: &RgbaImage, pieces: &[Spot]) -> Vec<Spot> {
        let mut out = pieces.to_vec();
        out.retain(|&[x0, y0, x1, y1]| {
            let (w, h) = (x1 - x0, y1 - y0);
            if !(12..=200).contains(&w) || w.abs_diff(h) > 2 {
                return false;
            }
            let white = (y0..y1).flat_map(|y| (x0..x1).map(move |x| (x, y))).all(|(x, y)| {
                let [r, g, b, a] = picture.get_pixel(x, y).0;
                a <= 200 || r.min(g).min(b) >= 200
            });
            let off = || key(picture, [x0, y0, x1, y1]).iter().zip(&self.sign).map(|(a, b)| (a - b).abs()).sum::<f32>() / (KEY * KEY) as f32;
            white && off() < 0.09
        });
        out
    }

    fn spots(&self, picture: &RgbaImage) -> (Vec<Spot>, Vec<Spot>) {
        let pieces = pieces(picture);
        let (names, mut signs) = (self.names(&pieces), self.signs(picture, &pieces));
        // A letter of the name looks like the sign.
        signs.retain(|s| !names.iter().any(|n| s[0] < n[2] && n[0] < s[2] && s[1] < n[3] && n[1] < s[3]));
        (names, signs)
    }

    /// The picture with the new logo, or `None` when it has neither name nor sign.
    pub fn redraw(&self, png: &[u8], logo: Logo, font: &[u8]) -> Option<Vec<u8>> {
        sheet(png, Some((self, logo, font)), false).map(|(bytes, _)| bytes)
    }

    fn replace(&self, picture: &mut RgbaImage, logo: Logo, font: &[u8]) -> Option<bool> {
        let (names, mut signs) = self.spots(picture);
        if logo == Logo::Hidden {
            signs.clear();
        }
        if names.is_empty() && signs.is_empty() {
            return Some(false);
        }
        for &[x0, y0, x1, y1] in &names {
            // The thin edge of the letters reaches a little further than their middle.
            clear(picture, [x0.saturating_sub(2), y0.saturating_sub(2), x1 + 2, y1 + 2]);
            if logo == Logo::Fastrap {
                lay(picture, &name(x1 - x0, y1 - y0, font)?, x0, y0);
            }
        }
        for &[x0, y0, x1, y1] in &signs {
            clear(picture, [x0, y0, x1, y1]);
            lay(picture, &sign(x1 - x0, y1 - y0)?, x0, y0);
        }
        Some(true)
    }
}

/// The name and the icons can share a sheet. Match the original shapes before changing colors.
pub(crate) fn sheet(png: &[u8], brand: Option<(&Finder, Logo, &[u8])>, mono: bool) -> Option<(Vec<u8>, bool)> {
    let mut picture = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
    let replaced = match brand {
        Some((finder, logo, font)) => finder.replace(&mut picture, logo, font)?,
        None => false,
    };
    let changed = mono && crate::icons::desaturate(&mut picture);
    if replaced || changed { Some((encode(&picture)?, replaced)) } else { None }
}

fn clear(picture: &mut RgbaImage, [x0, y0, x1, y1]: Spot) {
    for y in y0..y1.min(picture.height()) {
        for x in x0..x1.min(picture.width()) {
            picture.put_pixel(x, y, Rgba([255, 255, 255, 0]));
        }
    }
}

fn lay(picture: &mut RgbaImage, over: &Pixmap, x0: u32, y0: u32) {
    for (i, p) in over.pixels().iter().enumerate() {
        let (x, y) = (x0 + i as u32 % over.width(), y0 + i as u32 / over.width());
        if p.alpha() > 0 && x < picture.width() && y < picture.height() {
            picture.put_pixel(x, y, Rgba([255, 255, 255, p.alpha()]));
        }
    }
}

pub(crate) fn encode(picture: &RgbaImage) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    picture.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// Fastrap's sign in white, with a real hole where the F is, so it can be tinted. This is
/// `assets/brand/fastrap.svg` without its dark edge.
fn mark(map: &mut Pixmap, side: f32) {
    if let Some(path) = shape(side) {
        map.fill_path(&path, &white(), FillRule::EvenOdd, Transform::identity(), None);
    }
}

/// Its outline in a square this large. The first part is the outer edge, the others are holes.
fn shape(side: f32) -> Option<Path> {
    let turn = 12f32.to_radians();
    // The turned square reaches this far to each side of the middle.
    let far = 366.0 * (turn.cos() + turn.sin()) - 73.2 * (turn.cos() + turn.sin() - 1.0);
    let place = Transform::from_translate(-512.0, -512.0).post_rotate(12.0).post_scale(side / 2.0 / far, side / 2.0 / far).post_translate(side / 2.0, side / 2.0);
    let mut p = PathBuilder::new();
    p.move_to(219.2, 146.0);
    p.line_to(804.8, 146.0);
    p.quad_to(878.0, 146.0, 878.0, 219.2);
    p.line_to(878.0, 804.8);
    p.quad_to(878.0, 878.0, 804.8, 878.0);
    p.line_to(219.2, 878.0);
    p.quad_to(146.0, 878.0, 146.0, 804.8);
    p.line_to(146.0, 219.2);
    p.quad_to(146.0, 146.0, 219.2, 146.0);
    p.close();
    p.move_to(300.0, 730.0);
    p.line_to(300.0, 365.0);
    p.quad_to(300.0, 310.0, 354.0, 296.0);
    p.line_to(766.0, 190.0);
    p.line_to(766.0, 365.0);
    p.line_to(409.0, 457.0);
    p.quad_to(348.0, 473.0, 405.0, 504.0);
    p.line_to(490.0, 550.0);
    p.line_to(490.0, 815.0);
    p.line_to(342.0, 770.0);
    p.quad_to(300.0, 757.0, 300.0, 730.0);
    p.close();
    p.move_to(490.0, 550.0);
    p.line_to(735.0, 455.0);
    p.line_to(735.0, 612.0);
    p.line_to(490.0, 660.0);
    p.close();
    p.finish()?.transform(place)
}

/// The sign as a letter of a TrueType font, in the place of one with this box.
pub fn letter([left, bottom, right, top]: [i16; 4]) -> Option<Vec<u8>> {
    let side = f32::from(right.checked_sub(left)?.min(top.checked_sub(bottom)?));
    if side <= 0.0 {
        return None;
    }
    let mut parts: Vec<Vec<(i16, i16, bool)>> = Vec::new();
    let spot = |p: Point| (left + p.x.round() as i16, bottom + (side - p.y).round() as i16);
    for segment in shape(side)?.segments() {
        let points = match segment {
            PathSegment::MoveTo(p) => {
                parts.push(Vec::new());
                vec![(p, true)]
            }
            PathSegment::LineTo(p) => vec![(p, true)],
            PathSegment::QuadTo(a, p) => vec![(a, false), (p, true)],
            _ => continue,
        };
        parts.last_mut()?.extend(points.into_iter().map(|(p, on)| (spot(p).0, spot(p).1, on)));
    }
    for part in &mut parts {
        // The way back to the start is drawn anyway.
        if part.len() > 1 && part.first() == part.last() {
            part.pop();
        }
    }
    // Fonts have holes where an outline runs the other way round.
    parts.iter_mut().skip(1).for_each(|part| part.reverse());

    let all: Vec<(i16, i16, bool)> = parts.iter().flatten().copied().collect();
    let edge = |of: fn(&(i16, i16, bool)) -> i16| Some((all.iter().map(of).min()?, all.iter().map(of).max()?));
    let ((x0, x1), (y0, y1)) = (edge(|p| p.0)?, edge(|p| p.1)?);
    let mut out: Vec<u8> = [parts.len() as i16, x0, y0, x1, y1].iter().flat_map(|n| n.to_be_bytes()).collect();
    let mut end = 0;
    for part in &parts {
        end += part.len() as u16;
        out.extend((end - 1).to_be_bytes());
    }
    // No instructions, then for each point whether the line goes through it.
    out.extend([0, 0]);
    out.extend(all.iter().map(|p| u8::from(p.2)));
    for of in [|p: &(i16, i16, bool)| p.0, |p: &(i16, i16, bool)| p.1] {
        let mut last = 0i16;
        for p in &all {
            out.extend(of(p).wrapping_sub(last).to_be_bytes());
            last = of(p);
        }
    }
    Some(out)
}

fn white() -> Paint<'static> {
    let mut paint = Paint { anti_alias: true, ..Default::default() };
    paint.set_color(Color::WHITE);
    paint
}

pub fn sign(w: u32, h: u32) -> Option<Pixmap> {
    let mut map = Pixmap::new(w, h)?;
    mark(&mut map, w.min(h) as f32);
    Some(map)
}

/// The picture of the window.
pub fn window() -> Option<Vec<u8>> {
    sign(128, 128)?.encode_png().ok()
}

struct Letters {
    path: PathBuilder,
    x: f32,
}

impl OutlineBuilder for Letters {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(self.x + x, -y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(self.x + x, -y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.path.quad_to(self.x + x1, -y1, self.x + x, -y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.path.cubic_to(self.x + x1, -y1, self.x + x2, -y2, self.x + x, -y);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

/// The sign and "Fastrap" beside it, as large as they fit.
pub fn name(w: u32, h: u32, font: &[u8]) -> Option<Pixmap> {
    let mut map = Pixmap::new(w, h)?;
    let (width, height) = (w as f32, h as f32);
    mark(&mut map, height);
    let face = Face::parse(font, 0).ok()?;
    let mut pen = Letters { path: PathBuilder::new(), x: 0.0 };
    for letter in "Fastrap".chars() {
        let glyph = face.glyph_index(letter)?;
        face.outline_glyph(glyph, &mut pen);
        pen.x += f32::from(face.glyph_hor_advance(glyph)?);
    }
    let path = pen.path.finish()?;
    let (from, box_) = (height * 1.25, path.bounds());
    let k = ((width - from) / box_.width()).min(height * 0.98 / box_.height());
    let place = Transform::from_translate(-box_.left(), -box_.top()).post_scale(k, k).post_translate(from, (height - box_.height() * k) / 2.0);
    map.fill_path(&path, &white(), FillRule::Winding, place, None);
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A name of five bars and a sign with a hole, the way Roblox's look to the finder.
    fn drawn(size: (u32, u32), at: &[(u32, u32)], signs: &[(u32, u32)]) -> RgbaImage {
        let mut picture = RgbaImage::new(size.0, size.1);
        let mut fill = |x0: u32, y0: u32, w: u32, h: u32, color: [u8; 4]| {
            for y in y0..y0 + h {
                for x in x0..x0 + w {
                    picture.put_pixel(x, y, Rgba(color));
                }
            }
        };
        for (x, y) in at {
            for (i, wide) in [16, 9, 18, 10, 15].into_iter().enumerate() {
                fill(x + 22 * i as u32, *y, wide, 20, [255; 4]);
            }
        }
        for (x, y) in signs {
            fill(*x, *y, 30, 30, [255; 4]);
            fill(x + 8, y + 8, 14, 14, [0; 4]);
        }
        picture
    }

    #[test]
    fn the_name_and_the_sign_are_found_and_replaced() {
        let png = |p: &RgbaImage| encode(p).unwrap();
        let finder = Finder::new(&png(&drawn((120, 30), &[(3, 4)], &[])), &png(&drawn((40, 40), &[], &[(4, 4)]))).unwrap();
        let mut sheet = drawn((400, 200), &[(150, 90)], &[(20, 20), (300, 10)]);
        // The third letter of this name is a small sign.
        let mut tricky = drawn((200, 60), &[(20, 20)], &[]);
        for (x, y) in (20..40).flat_map(|y| (62..84).map(move |x| (x, y))) {
            let hole = (68..78).contains(&x) && (25..35).contains(&y);
            tricky.put_pixel(x, y, Rgba(if hole { [0; 4] } else { [255; 4] }));
        }
        let all = pieces(&tricky);
        assert_eq!(finder.signs(&tricky, &all).len(), 1);
        assert_eq!(finder.spots(&tricky), (vec![[20, 20, 123, 40]], vec![]));
        // Something else that must stay, of the size of the sign.
        for i in 0..30 {
            sheet.put_pixel(40 + i, 150 + i, Rgba([200, 10, 10, 255]));
        }
        let (names, signs) = finder.spots(&sheet);
        assert_eq!((names, signs.len()), (vec![[150, 90, 253, 110]], 2));
        let hidden = image::load_from_memory(&finder.redraw(&png(&sheet), Logo::Hidden, b"").unwrap()).unwrap().into_rgba8();
        assert_eq!((hidden.get_pixel(155, 100).0[3], hidden.get_pixel(22, 22).0[3], hidden.get_pixel(50, 160).0), (0, 255, [200, 10, 10, 255]));
        let (mono, replaced) = super::sheet(&png(&sheet), Some((&finder, Logo::Hidden, b"")), true).unwrap();
        let mono = image::load_from_memory(&mono).unwrap().into_rgba8();
        assert!(replaced);
        assert_eq!(mono.get_pixel(155, 100).0[3], 0);
        assert!(mono.pixels().all(|p| p[0] == p[1] && p[1] == p[2]));
        assert!(mono.pixels().zip(hidden.pixels()).all(|(p, q)| p[3] == q[3]));
        assert_eq!(finder.redraw(&png(&RgbaImage::new(50, 50)), Logo::Fastrap, b""), None);
        assert!(Finder::new(b"junk", b"junk").is_none());
    }

    #[test]
    fn the_sign_is_a_letter_too() {
        let glyph = letter([128, -256, 1920, 1536]).unwrap();
        let number = |at: usize| i16::from_be_bytes([glyph[at], glyph[at + 1]]);
        assert_eq!(number(0), 3, "the square and the F");
        let (left, bottom, right, top) = (number(2), number(4), number(6), number(8));
// Round corners are held by points a little outside.
        for (edge, wanted) in [(left, 128), (bottom, -256), (right, 1920), (top, 1536)] {
            assert!((edge - wanted).abs() <= 40, "{edge} instead of {wanted}");
        }
        assert!(letter([0, 0, i16::MIN, 5]).is_none());
    }

    #[test]
    fn the_sign_fills_its_box_and_has_a_hole() {
        let map = sign(100, 100).unwrap();
        let alpha = |x, y| map.pixel(x, y).unwrap().alpha();
        assert!((0..100).any(|y| alpha(1, y) > 0) && (0..100).any(|y| alpha(98, y) > 0));
        assert_eq!((alpha(0, 0), alpha(12, 50)), (0, 255));
        assert_eq!(alpha(32, 69), 0, "the F");
        assert!(window().is_some());
    }

    /// `FASTRAP_TEST_ROBLOX` names a Roblox version folder that is only read.
    #[test]
    #[ignore = "needs an installed Roblox"]
    fn real_pictures() {
        let dir = std::path::PathBuf::from(std::env::var("FASTRAP_TEST_ROBLOX").unwrap());
        let read = |rel: &str| std::fs::read(dir.join(rel)).unwrap();
        let start = std::time::Instant::now();
        let finder = Finder::new(&read(NAME), &read(SIGN)).unwrap();
        let mut found = 0;
        for file in std::fs::read_dir(dir.join(SHEETS[0])).unwrap().flatten() {
            let Some(new) = finder.redraw(&std::fs::read(file.path()).unwrap(), Logo::Fastrap, &read(font(Set::Solar))) else { continue };
            found += 1;
            if let Some(to) = std::env::var_os("FASTRAP_TEST_OUT") {
                std::fs::write(std::path::Path::new(&to).join(file.file_name()), new).unwrap();
            }
        }
        println!("{found} pictures in {:?}", start.elapsed());
        assert!(found >= 3);
    }
}
