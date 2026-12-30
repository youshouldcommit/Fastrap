//! Turns a launch screen's settings into what `ui/face.slint` draws.

use crate::ui::FaceData;
use fastrap_core::lang::tr;
use fastrap_core::cursor::parse_color;
use fastrap_core::screen::{Progress, Screen, Shape};
use slint::{Color, Image, Rgba8Pixel, SharedPixelBuffer};
use image::DynamicImage;
use image::imageops::FilterType;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::thread::LocalKey;
use std::time::SystemTime;

/// Fastrap's logo, sharp enough for a large launch screen on a 150% display.
const LOGO: &[u8] = include_bytes!("../../../assets/brand/fastrap-256.png");
/// Stands in for `{game}` while the game's name is not known.
const SOME_GAME: &str = "Roblox";
/// The longest side a player's picture is kept at. Larger ones only cost time and memory.
const LARGEST: u32 = 2560;

/// `game` replaces `{game}` in the title. `scale` shrinks the whole thing for a preview.
pub fn data(screen: &Screen, game: Option<&str>, status: &str, scale: f32) -> FaceData {
    let fallback = Screen::default();
    let color = |text: &str, other: &str| {
        let [r, g, b, a] = parse_color(text).or_else(|| parse_color(other)).unwrap_or([128, 128, 128, 255]);
        Color::from_argb_u8(a, r, g, b)
    };
    // Words of the player's own stay as they typed them.
    let title = if screen.title == Screen::default().title { tr(&screen.title) } else { screen.title.clone() };
    let title = title.replace("{game}", game.map(fastrap_core::loading::bare).filter(|g| !g.is_empty()).unwrap_or(SOME_GAME));
    let size = if screen.size.is_finite() { screen.size.clamp(0.6, 2.0) } else { 1.0 };
    let full = screen.shape == Shape::Full;
    let logo = screen.show_logo && logo_source(screen).is_some();
    let background = screen.picture.as_deref().and_then(source).is_some();
    let mut data = FaceData {
        shape: match screen.shape {
            Shape::Card => 0,
            Shape::Strip => 1,
            Shape::Poster => 2,
            Shape::Full => 3,
        },
        progress: match screen.progress {
            Progress::Bar => 0,
            Progress::Edge => 1,
            Progress::Ring => 2,
            Progress::Dots => 3,
            Progress::None => 4,
        },
        scale: scale * size,
        // Line breaks would break the one-line layouts.
        title: title.split_whitespace().collect::<Vec<_>>().join(" ").into(),
        status: tr(status).into(),
        show_title: screen.show_title && !title.trim().is_empty(),
        show_status: screen.show_status,
        show_percent: screen.show_percent,
        show_cancel: screen.show_cancel,
        has_logo: logo,
        logo: Image::default(),
        logo_size: 0.0,
        has_picture: background,
        picture: Image::default(),
        dim: if screen.dim.is_finite() { screen.dim.clamp(0.0, 1.0) } else { fallback.dim },
        background: color(&screen.background, &fallback.background),
        text: color(&screen.text, &fallback.text),
        muted: color(&screen.muted, &fallback.muted),
        bar: color(&screen.bar, &fallback.bar),
        track: color(&screen.track, &fallback.track),
        radius: radius(screen) * scale,
        border: screen.border && !full,
        font: screen.font.as_str().into(),
        note: Default::default(),
        message: false,
        primary: Default::default(),
        dismiss: tr("Cancel").into(),
    };
    data.logo_size = logo_size(&data);
    let window = screen.dimensions().map_or((1280.0, 720.0), |(w, h)| (w / size, h / size));
    let window = (window.0 * data.scale, window.1 * data.scale);
    sharpen(&mut data, screen, window, 1.0);
    data
}

fn logo_size(data: &FaceData) -> f32 {
    let ring = !data.message && data.progress == 2;
    let base = match data.shape {
        _ if data.message => if data.shape == 3 { 80.0 } else { 40.0 },
        0 => if ring { 54.0 } else { 68.0 },
        1 => if ring { 38.0 } else { 56.0 },
        2 if data.has_picture => if ring { 32.0 } else { 48.0 },
        2 => 104.0,
        _ => 112.0,
    };
    base * data.scale
}

/// Draws the logo and the picture at exactly the pixels they take up, because the software
/// renderer scales pictures roughly. `window` is logical; `density` is the display's scaling.
pub fn sharpen(data: &mut FaceData, screen: &Screen, window: (f32, f32), density: f32) {
    let pixels = |logical: f32| (logical * density).round().clamp(1.0, LARGEST as f32) as u32;
    if data.has_logo {
        let side = pixels(data.logo_size);
        data.logo = logo_source(screen).and_then(|(key, from)| sized(&key, &from, side, side, false)).unwrap_or_default();
    }
    if data.has_picture
        && let Some(path) = screen.picture.as_deref()
        && let Some(from) = source(path)
    {
        // The poster shows it in its left panel only.
        let width = if data.shape == 2 { 248.0 * data.scale } else { window.0 };
        data.picture = sized(path, &from, pixels(width), pixels(window.1), true).unwrap_or_default();
    }
}

/// The corner radius in logical pixels.
pub fn radius(screen: &Screen) -> f32 {
    if screen.shape == Shape::Full || !screen.radius.is_finite() { 0.0 } else { screen.radius.clamp(0.0, 40.0) }
}

/// Turns the face into a question or a failure. `primary` is the button that goes on;
/// empty leaves only `dismiss`.
pub fn message(data: &mut FaceData, title: &str, text: &str, primary: &str, dismiss: &str) {
    // A strip is too low for a sentence and two buttons.
    if data.shape == 1 {
        data.shape = 0;
    }
    data.message = true;
    data.logo_size = logo_size(data);
    data.title = tr(title).into();
    data.status = tr(&sentence(text)).into();
    data.primary = tr(primary).into();
    data.dismiss = tr(dismiss).into();
    data.note = Default::default();
}

/// Errors come from many places, and not all of them end their sentence.
fn sentence(text: &str) -> String {
    let text = text.trim_end();
    if text.is_empty() || text.ends_with(['.', '?', '!']) { text.into() } else { format!("{text}.") }
}

/// Width and height in logical pixels of what `data` shows. `None` covers the whole screen.
pub fn dimensions(screen: &Screen, message: bool) -> Option<(f32, f32)> {
    match screen.shape {
        Shape::Strip if message => Screen { shape: Shape::Card, ..screen.clone() }.dimensions(),
        _ => screen.dimensions(),
    }
}

/// Fastrap's logo at exactly `side` physical pixels, so it is never scaled while drawing.
pub fn logo(side: u32) -> Image {
    let side = side.clamp(1, LARGEST);
    logo_source(&Screen::default()).and_then(|(key, from)| sized(&key, &from, side, side, false)).unwrap_or_default()
}

/// The player's logo when it can be read, otherwise Fastrap's.
fn logo_source(screen: &Screen) -> Option<(PathBuf, Rc<DynamicImage>)> {
    if let Some(path) = screen.logo.as_deref()
        && let Some(found) = source(path)
    {
        return Some((path.to_path_buf(), found));
    }
    thread_local!(static OWN: RefCell<Option<Rc<DynamicImage>>> = const { RefCell::new(None) });
    let own = OWN.with(|own| {
        let mut own = own.borrow_mut();
        if own.is_none() {
            *own = image::load_from_memory(LOGO).ok().map(Rc::new);
        }
        own.clone()
    })?;
    Some((PathBuf::new(), own))
}

/// A list of the last few things made, because the settings preview asks for them again and again.
type Kept<K, V> = RefCell<Vec<(K, V)>>;

fn kept<K: PartialEq + Clone + 'static, V: Clone>(list: &'static LocalKey<Kept<K, V>>, key: K, make: impl FnOnce() -> Option<V>) -> Option<V> {
    if let Some(found) = list.with(|list| list.borrow().iter().find(|(k, _)| *k == key).map(|(_, v)| v.clone())) {
        return Some(found);
    }
    let made = make()?;
    list.with(|list| {
        let mut list = list.borrow_mut();
        if list.len() >= 6 {
            list.remove(0);
        }
        list.push((key, made.clone()));
    });
    Some(made)
}

fn changed(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).ok()?.modified().ok()
}

/// The player's own picture, decoded.
fn source(path: &Path) -> Option<Rc<DynamicImage>> {
    thread_local!(static FILES: Kept<(PathBuf, SystemTime), Rc<DynamicImage>> = const { RefCell::new(Vec::new()) });
    kept(&FILES, (path.to_path_buf(), changed(path)?), || {
        let loaded = image::open(path).ok()?;
        let small = if loaded.width().max(loaded.height()) > LARGEST { loaded.thumbnail(LARGEST, LARGEST) } else { loaded };
        Some(Rc::new(small))
    })
}

/// `from` at `width` by `height`: cut to fill it when `fill`, otherwise fitted inside.
/// Colors are weighted by how solid they are, so see-through edges get no dark fringe.
fn sized(key: &Path, from: &DynamicImage, width: u32, height: u32, fill: bool) -> Option<Image> {
    type Key = (PathBuf, Option<SystemTime>, u32, u32, bool);
    thread_local!(static SIZED: Kept<Key, Image> = const { RefCell::new(Vec::new()) });
    kept(&SIZED, (key.to_path_buf(), changed(key), width, height, fill), || {
        let mut weighted = from.to_rgba8();
        for pixel in weighted.pixels_mut() {
            let [r, g, b, a] = pixel.0;
            let part = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
            pixel.0 = [part(r), part(g), part(b), a];
        }
        let weighted = DynamicImage::ImageRgba8(weighted);
        let filter = FilterType::CatmullRom;
        let made = if fill { crate::pictures::fill_image(weighted, width, height, filter) } else { weighted.resize(width, height, filter).into_rgba8() };
        let buffer = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(made.as_raw(), made.width(), made.height());
        Some(Image::from_rgba8_premultiplied(buffer))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_takes_the_game_name_and_bad_values_fall_back() {
        let mut screen = Screen::preset("Poster").unwrap();
        assert_eq!(data(&screen, None, "", 1.0).title, "Roblox");
        assert_eq!(data(&screen, Some("Two\nlines"), "", 1.0).title, "Two lines");
        screen.title = "  ".into();
        assert!(!data(&screen, None, "", 1.0).show_title);
        screen = Screen { background: "nonsense".into(), size: f32::NAN, logo: Some("nope.png".into()), picture: Some("nope.png".into()), ..Default::default() };
        let face = data(&screen, None, "x", 0.5);
        assert_eq!(face.background, Color::from_rgb_u8(0x13, 0x14, 0x17));
        assert!(face.has_logo && !face.has_picture && face.scale == 0.5 && face.radius == 7.0);
        screen.show_logo = false;
        assert!(!data(&screen, None, "", 1.0).has_logo);
    }

    #[test]
    fn messages_end_their_sentence_and_the_logo_comes_at_its_size() {
        assert_eq!(sentence("No room. Free some space"), "No room. Free some space.");
        assert_eq!(sentence("Switch channel?"), "Switch channel?");
        assert_eq!(sentence(""), "");
        assert_eq!((logo(45).size().width, logo(45).size().height), (45, 45));
    }

    #[test]
    fn a_message_needs_more_room_than_a_strip_has() {
        let screen = Screen::preset("Strip").unwrap();
        let mut face = data(&screen, None, "", 1.0);
        message(&mut face, "a", "b", "Try again", "Close");
        assert_eq!((face.shape, face.message), (0, true));
        assert_eq!(dimensions(&screen, true), Some((420.0, 260.0)));
        assert_eq!(dimensions(&screen, false), Some((460.0, 110.0)));
    }
}
