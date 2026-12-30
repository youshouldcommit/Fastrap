//! The Roblox app in small, with the chosen icons, logo and color, for the preview and tiles.

use crate::cover::paint::{self, Facts, tint};
use crate::pictures::{self, DISPLAY, Fonts, rgba, round_corners, rounded, solid, windows_font};
use fastrap_core::lang::tr;
use fastrap_core::config::Setup;
use fastrap_core::icons::{self, Icons, Paint as Tint};
use fastrap_core::loading::Loading;
use fastrap_core::paths::Paths;
use fastrap_core::theme::{Logo, Wash};
use fastrap_core::{logo, overlay};
use std::path::{Path, PathBuf};
use tiny_skia::{Color, FillRule, FilterQuality, GradientStop, LinearGradient, Paint, Pixmap, PixmapPaint, Point, Rect, SpreadMode, Stroke, Transform};

#[derive(Debug, Clone)]
pub struct Parts {
    icons: Icons,
    logo: Logo,
    wash: Wash,
    light: bool,
    mono: bool,
}

impl Parts {
    pub fn of(setup: &Setup) -> Parts {
        Parts { icons: setup.icons.clone(), logo: setup.logo, wash: setup.wash.clone(), light: setup.app_theme == "light", mono: setup.app_look == "Fold" }
    }
}

/// Files of an installed Roblox the way it came. All empty without one.
#[derive(Debug, Clone, Default)]
pub struct Files {
    icons: [PathBuf; 2],
    name: PathBuf,
    /// The folder of the fonts.
    fonts: PathBuf,
}

impl Files {
    pub fn of(paths: &Paths, fonts: Option<&Path>) -> Files {
        // `<version>/content/fonts`
        let Some((fonts, version)) = fonts.and_then(|f| Some((f, f.parent()?.parent()?))) else { return Files::default() };
        let originals = paths.originals().join(version.file_name().unwrap_or_default());
        let file = |rel: &str| overlay::original(version, &originals, rel);
        Files { icons: icons::FONTS.map(file), name: file(logo::NAME), fonts: fonts.into() }
    }

    fn read(&self) -> Option<[Vec<u8>; 2]> {
        let [a, b] = &self.icons;
        Some([std::fs::read(a).ok()?, std::fs::read(b).ok()?])
    }
}

/// Draws icons of one set.
struct Artist<'a> {
    icons: &'a Icons,
    fonts: Option<[Vec<u8>; 2]>,
    light: bool,
}

impl Artist<'_> {
    fn icon(&self, map: &mut Pixmap, name: &str, selected: bool, (x, y): (f32, f32), size: f32) {
        let fonts = self.fonts.as_ref().map(|[a, b]| [&a[..], &b[..]]);
        let place = Transform::from_scale(size, size).post_translate(x, y);
        for (path, [r, g, b, a]) in self.icons.drawing_for(name, selected, fonts, self.light).unwrap_or_default() {
            let plain = self.light && self.icons.paint == Tint::Roblox && [r, g, b] == [255; 3];
            let color = if plain { Color::from_rgba8(25, 27, 31, a) } else { Color::from_rgba8(r, g, b, a) };
            map.fill_path(&path, &solid(color), FillRule::Winding, place, None);
        }
    }
}

fn bar(map: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, radius: f32, color: Color) {
    if let Some(path) = rounded(w, h, radius) {
        map.fill_path(&path, &solid(color), FillRule::Winding, Transform::from_translate(x, y), None);
    }
}

fn wash(map: &mut Pixmap, wash: &Wash) {
    if !wash.on {
        return;
    }
    let see = |color: &str| {
        let mut color = rgba(color);
        color.set_alpha(wash.strength.clamp(0.0, 0.6));
        color
    };
    let (w, h) = (map.width() as f32, map.height() as f32);
    let stops = vec![GradientStop::new(0.0, see(&wash.top)), GradientStop::new(1.0, see(&wash.bottom))];
    let shader = LinearGradient::new(Point::from_xy(0.0, 0.0), Point::from_xy(0.0, h), stops, SpreadMode::Pad, Transform::identity());
    if let (Some(shader), Some(all)) = (shader, Rect::from_xywh(0.0, 0.0, w, h)) {
        map.fill_rect(all, &Paint { shader, ..Default::default() }, Transform::identity(), None);
    }
}

/// The name at the top of the app, this tall.
fn name(map: &mut Pixmap, parts: &Parts, files: &Files, (x, y): (f32, f32), h: f32, ink: Color) {
    let picture = match parts.logo {
        Logo::Hidden => return,
        Logo::Fastrap => {
            let fonts = files.fonts.parent().and_then(Path::parent).map(|root| [logo::font(parts.icons.set), logo::font(icons::Set::Roblox)].map(|rel| root.join(rel)));
            let font = fonts.and_then(|all| all.into_iter().find_map(|file| std::fs::read(file).ok()));
            let font = font.or_else(|| std::fs::read(crate::pictures::windows_font("segoeuib.ttf")).ok()).unwrap_or_default();
            logo::name((h * 5.4).round() as u32, h.round() as u32, &font)
        }
        Logo::Roblox => Pixmap::load_png(&files.name).ok(),
    };
    let Some(mut picture) = picture else { return bar(map, x, y + h * 0.15, h * 5.0, h * 0.7, h * 0.2, ink) };
    tint(&mut picture, ink);
    let k = h / picture.height() as f32;
    let paint = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    map.draw_pixmap(0, 0, picture.as_ref(), &paint, Transform::from_scale(k, k).post_translate(x.round(), y.round()), None);
}

/// The start page of the app, cut off at the right and the bottom. `top` pixels are left for the
/// title bar.
pub fn app(parts: &Parts, files: &Files, facts: &Facts, (w, h): (u32, u32), top: u32, radius: f32) -> Option<Pixmap> {
    let mut all = Pixmap::new(w, h)?;
    let h = h.saturating_sub(top).max(1);
    let mut map = Pixmap::new(w, h)?;
    let k = w as f32 / 340.0;
    let width = w as f32 / k;
    let mono = parts.icons.paint == Tint::Monochrome;
    let gray = |dark: u8, light: u8| {
        let level = if parts.light { light } else { dark };
        let blue = if parts.light || mono { level } else { level.saturating_add(2) };
        Color::from_rgba8(level, level, blue, 255)
    };
    let (ink, faint) = (gray(247, 25), gray(38, 226));
    map.fill(gray(18, 247));
    let artist = Artist { icons: &parts.icons, fonts: files.read(), light: parts.light };
    let line = |map: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, r: f32, color: Color| bar(map, x * k, y * k, w * k, h * k, r * k, color);

    for (i, icon) in ["house", "moments", "nebula", "speech-bubble-align-center", "person"].into_iter().enumerate() {
        let y = 59.0 + 43.0 * i as f32;
        if i == 0 {
            line(&mut map, 8.0, y - 7.0, 36.0, 36.0, 10.0, faint);
        }
        artist.icon(&mut map, icon, i == 0, (15.0 * k, y * k), 22.0 * k);
    }
    name(&mut map, parts, files, (62.0 * k, 19.0 * k), 15.0 * k, ink);
    let search = 162.0;
    line(&mut map, search, 15.0, width - search - 82.0, 23.0, 7.0, faint);
    artist.icon(&mut map, "magnifying-glass", false, ((search + 6.0) * k, 20.0 * k), 13.0 * k);
    artist.icon(&mut map, "robux", false, ((width - 66.0) * k, 17.0 * k), 19.0 * k);
    artist.icon(&mut map, "bell", false, ((width - 34.0) * k, 17.0 * k), 19.0 * k);

    let mut fonts = Fonts::default();
    let bold = windows_font("segoeuib.ttf");
    let write = |fonts: &mut Fonts, map: &mut Pixmap, label: &str, y: f32| {
        fonts.write(map, &bold, DISPLAY + 700, 14.0 * k, (61.0 * k, y * k), ink, &tr(label));
    };
    write(&mut fonts, &mut map, "Home", 72.0);
    // The same cached picture as Home, with a legible foreground in either theme.
    let background = match (parts.light, mono) {
        (true, true) => [230; 3],
        (false, true) => [33; 3],
        (true, false) => [228, 230, 233],
        (false, false) => [32, 33, 37],
    };
    let size = |v: f32| (v * k).round().max(1.0) as u32;
    if let Some(art) = pictures::hero(facts.cover.as_deref(), size(263.0), size(117.0), 10.0 * k, background, parts.mono) {
        map.draw_pixmap((61.0 * k).round() as i32, (83.0 * k).round() as i32, art.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    }
    let mut title: String = fastrap_core::loading::bare(&facts.name).chars().take(80).collect();
    let size = 17.0 * k;
    let wide = |fonts: &mut Fonts, s: &str| fonts.measure(&bold, DISPLAY + 700, size, s);
    if wide(&mut fonts, &title) > 141.0 * k {
        while !title.is_empty() && wide(&mut fonts, &title) > 121.0 * k {
            title.pop();
        }
        title.push('…');
    }
    fonts.write(&mut map, &bold, DISPLAY + 700, size, (74.0 * k, 139.0 * k), ink, &title);
    line(&mut map, 74.0, 154.0, 47.0, 28.0, 8.0, gray(59, 248));
    artist.icon(&mut map, "play-small", false, (89.0 * k, 159.5 * k), 17.0 * k);
    write(&mut fonts, &mut map, "Friends", 228.0);
    for (i, icon) in ["person-plus", "person", "person", "person", "person", "person"].into_iter().enumerate() {
        let x = 61.0 + 46.0 * i as f32;
        line(&mut map, x, 240.0, 34.0, 34.0, 17.0, faint);
        artist.icon(&mut map, icon, false, ((x + 8.0) * k, 248.0 * k), 18.0 * k);
        if matches!(i, 1 | 2 | 4) {
            let online = if mono { gray(234, 50) } else { Color::from_rgba8(57, 180, 110, 255) };
            line(&mut map, x + 24.0, 265.0, 8.0, 8.0, 4.0, online);
        }
    }
    wash(&mut map, &parts.wash);
    all.draw_pixmap(0, top as i32, map.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
    // A thin edge, as the app is about as dark as the window it is shown in.
    let line = (w as f32 / 340.0).round().max(1.0);
    if let Some(edge) = rounded(w as f32 - line, all.height() as f32 - line, radius - line / 2.0) {
        let stroke = Stroke { width: line, ..Default::default() };
        let color = if parts.light { Color::from_rgba8(0, 0, 0, 30) } else { Color::from_rgba8(255, 255, 255, 28) };
        all.stroke_path(&edge, &solid(color), &stroke, Transform::from_translate(line / 2.0, line / 2.0), None);
    }
    round_corners(&mut all, radius);
    Some(all)
}

/// What sets a look apart: its icons beside its loading screen.
pub fn tile(parts: &Parts, look: &Loading, files: &Files, (w, h): (u32, u32), radius: f32) -> Option<Pixmap> {
    let mut map = Pixmap::new(w, h)?;
    let blue = if parts.icons.paint == Tint::Monochrome { 18 } else { 21 };
    map.fill(Color::from_rgba8(18, 18, blue, 255));
    let (width, height) = (w as f32, h as f32);
    let side = (height * 0.38).round();
    let artist = Artist { icons: &parts.icons, fonts: files.read(), light: false };
    let size = height * 0.215;
    for (i, icon) in ["house", "moments", "bell"].into_iter().enumerate() {
        artist.icon(&mut map, icon, i == 0, ((side - size) / 2.0, height * (0.1 + 0.29 * i as f32)), size);
    }
    wash(&mut map, &parts.wash);
    let (left, gap) = (side, height * 0.09);
    let (aw, ah) = ((width - left - gap).round(), (height - 2.0 * gap).round());
    let sharp = height * 0.07;
    if look.on() {
        let plain = Loading { show_status: false, show_server: false, show_time: false, show_logo: false, ..look.clone() };
        if let Some(art) = paint::picture(&plain, &Facts::example(), (aw as u32, ah as u32), sharp, Some(&files.fonts)) {
            map.draw_pixmap(left as i32, gap as i32, art.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    } else {
        let half = (aw - gap * 0.7) / 2.0;
        for i in 0..4 {
            let (x, y) = (left + (half + gap * 0.7) * (i % 2) as f32, gap + (ah / 2.0 + gap * 0.2) * (i / 2) as f32);
            bar(&mut map, x, y, half, ah / 2.0 - gap * 0.4, sharp, Color::from_rgba8(46 + 6 * i, 46 + 6 * i, 50 + 6 * i, 255));
        }
    }
    round_corners(&mut map, radius);
    Some(map)
}

/// Six icons of a set, on nothing.
pub fn icons(icons: &Icons, files: &Files, (w, h): (u32, u32)) -> Option<Pixmap> {
    let mut map = Pixmap::new(w, h)?;
    let artist = Artist { icons, fonts: files.read(), light: false };
    let size = (h as f32 * 0.4).min(w as f32 * 0.26);
    let (across, down) = ((w as f32 - 3.0 * size) / 4.0, (h as f32 - 2.0 * size) / 3.0);
    for (i, name) in ["house", "gear", "person", "bell", "moments", "magnifying-glass"].into_iter().enumerate() {
        let (x, y) = ((i % 3) as f32, (i / 3) as f32);
        artist.icon(&mut map, name, i == 0, (across + x * (size + across), down + y * (size + down)), size);
    }
    Some(map)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastrap_core::theme;

    #[test]
    fn fold_has_neutral_icons_and_status_dots_in_both_themes() {
        let mut setup = Setup::default();
        theme::apply(&mut setup, "Fold");
        for theme in ["dark", "light"] {
            setup.app_theme = theme.into();
            let map = app(&Parts::of(&setup), &Files::default(), &Facts::example(), (340, 300), 0, 8.0).unwrap();
            assert!(map.pixels().iter().all(|p| p.red() == p.green() && p.green() == p.blue()));
            let dot = map.pixel(135, 269).unwrap();
            assert!(dot.red().abs_diff(map.pixel(136, 260).unwrap().red()) > 100);
        }
    }

    #[test]
    fn every_look_has_a_picture_even_without_roblox() {
        for name in theme::PRESETS {
            let mut setup = Setup::default();
            theme::apply(&mut setup, name);
            for size in [(340, 300), (200, 500), (3, 3)] {
                assert!(app(&Parts::of(&setup), &Files::default(), &Facts::example(), size, 2, 8.0).is_some());
                assert!(tile(&Parts::of(&setup), &setup.loading, &Files::default(), size, 8.0).is_some());
                assert!(icons(&setup.icons, &Files::default(), size).is_some());
            }
        }
    }
}
