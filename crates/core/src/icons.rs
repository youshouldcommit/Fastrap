//! The icons of Roblox's app and menus. They are letters of two fonts, one outlined and one
//! solid for whatever is selected, so a table of colors added to the fonts colors them all.

use crate::cursor::parse_color;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tiny_skia::{Path, PathBuilder};
use ttf_parser::{Face, GlyphId};

/// The outlined icons, then the solid ones.
pub const FONTS: [&str; 2] = [
    "ExtraContent/LuaPackages/Packages/_Index/BuilderIcons/BuilderIcons/Font/BuilderIcons-Regular.ttf",
    "ExtraContent/LuaPackages/Packages/_Index/BuilderIcons/BuilderIcons/Font/BuilderIcons-Filled.ttf",
];
/// The microphones and speakers are pictures.
pub const VOICE: &str = "content/textures/ui/VoiceChat";

/// Roblox also ships icons as individual PNGs and as strips of animation frames. Restrict
/// this pass to interface assets so cursors, materials and game textures keep their colors.
pub(crate) fn bitmaps(version: &std::path::Path) -> Vec<String> {
    use crate::{overlay::slashed, paths::walk};
    let mut files = Vec::new();
    for root in ["content/textures/ui", "ExtraContent/textures/ui"] {
        for path in walk(&version.join(root)) {
            let file = slashed(&path);
            let (folder, name) = file.rsplit_once('/').unwrap_or(("", &file));
            let group = folder.split('/').next().unwrap_or_default();
            let icon = match group {
                "LuaApp" => matches!(folder, "LuaApp/category" | "LuaApp/ExternalSite") || folder.starts_with("LuaApp/icons"),
                "LuaChat" => matches!(folder, "LuaChat/icons" | "LuaChat/graphic"),
                "ImageSet" => folder != "ImageSet/LuaApp", // Processed along with the logo.
                "Settings" => matches!(folder, "Settings/Help" | "Settings/Players" | "Settings/LeaveGame"),
                "LegacyRbxGui" => name.starts_with("popup_"),
                "Moments" => folder.starts_with("Moments/Reactions"),
                "InGameMenu" => name.contains("Controller") || name.starts_with("roblox_logo"),
                "AvatarExperience" => name.contains("Button") || name.starts_with("broken-avatar"),
                "Backpack" | "Camera" | "Capture" | "Chat" | "common" | "Controls" | "Emotes" | "ExternalIdentity"
                | "Gamepad" | "InGameChat" | "Input" | "InspectMenu" | "Keyboard" | "LuaChatV2" | "MenuBar"
                | "NetworkPause" | "PlayerList" | "ScreenshotHud" | "TopBar" | "VideoServerScreen" | "VoiceChat" => true,
                _ => false,
            };
            let name = name.to_ascii_lowercase();
            let named = ["icon", "robux", "arrow", "badge", "spinner", "hamburger", "premium", "closebutton",
                "dialog_purpose", "chatbubble", "vr_", "notification", "indicator", "ico_", "ic-"]
                .iter().any(|part| name.contains(part));
            if (icon || named) && name.ends_with(".png") {
                files.push(format!("{root}/{file}"));
            }
        }
    }
    let textures = version.join("content/textures");
    for folder in ["MenuBar", "SelfView", "VRStatus", "DevConsole", "AvatarEditorImages", "loading"] {
        for path in walk(&textures.join(folder)) {
            let name = slashed(&path);
            let part = match folder {
                "loading" => name.starts_with("roblox") || name.starts_with("cancelButton") || name == "loadingCircle.png",
                "AvatarEditorImages" => name.starts_with("AvatarEditor") || name.starts_with("Catalog") || name == "Sheet.png",
                _ => true,
            };
            if part && name.ends_with(".png") {
                files.push(format!("content/textures/{folder}/{name}"));
            }
        }
    }
    for entry in std::fs::read_dir(textures).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let lower = name.to_ascii_lowercase();
        if lower.ends_with(".png") && (lower.contains("icon") || lower.contains("loadingcircle") || lower.starts_with("chatbubble")) {
            files.push(format!("content/textures/{name}"));
        }
    }
    files
}

/// Whose drawings the icons are.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Set {
    #[default]
    Roblox,
    Solar,
    Pixel,
    /// In colors of their own.
    Sticker,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Paint {
    #[default]
    Roblox,
    /// Neutral ink on every layer, including selected icons, sticker colors and bitmap icons.
    Monochrome,
    One,
    /// Every icon somewhere between two colors.
    Mix,
    /// Every icon a color of its own.
    Rainbow,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Style {
    #[default]
    Roblox,
    Outlined,
    Solid,
    /// A pale shape under the lines.
    TwoTone,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Icons {
    pub set: Set,
    pub paint: Paint,
    pub color: String,
    /// The other end of the mix.
    pub second: String,
    /// Whether what is selected has a color of its own.
    pub selects: bool,
    pub selected: String,
    pub style: Style,
}

impl Default for Icons {
    fn default() -> Self {
        Icons { set: Set::Roblox, paint: Paint::Roblox, color: "#7FB2FF".into(), second: "#FF8FD0".into(), selects: false, selected: "#7FB2FF".into(), style: Style::Roblox }
    }
}

type Rgb = [u8; 3];
/// What Roblox's own sign is called in its fonts.
const SIGN: &str = "tilt";

fn rgb(text: &str) -> Rgb {
    parse_color(text).map_or([255; 3], |[r, g, b, _]| [r, g, b])
}

/// Accepts both straight and premultiplied RGBA. Alpha and antialiased edges stay intact.
pub fn gray(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let light = (u32::from(p[0]) * 54 + u32::from(p[1]) * 183 + u32::from(p[2]) * 19) >> 8;
        p[..3].fill(light as u8);
    }
}

/// Unchanged assets need neither an overlay nor a backup.
pub(crate) fn desaturate(picture: &mut image::RgbaImage) -> bool {
    if !picture.pixels().any(|p| p[3] != 0 && (p[0] != p[1] || p[1] != p[2])) {
        return false;
    }
    gray(picture.as_mut());
    true
}

/// A bright color all the way around the wheel, `at` from 0 to 1.
fn wheel(at: f32) -> Rgb {
    let part = |shift: f32| {
        let x = ((at + shift).fract() * 6.0 - 3.0).abs() - 1.0;
        (255.0 * (1.0 - 0.6 * (1.0 - x.clamp(0.0, 1.0)))).round() as u8
    };
    [part(0.0), part(2.0 / 3.0), part(1.0 / 3.0)]
}

impl Icons {
    /// The two fonts as they should be, from the original ones. `None` for one that stays.
    /// `sign` puts Fastrap's sign in the place of Roblox's.
    pub fn fonts(&self, originals: [&[u8]; 2], sign: bool) -> crate::Result<[Option<Vec<u8>>; 2]> {
        self.fonts_for(originals, sign, false)
    }

    pub(crate) fn fonts_for(&self, originals: [&[u8]; 2], sign: bool, light: bool) -> crate::Result<[Option<Vec<u8>>; 2]> {
        let mut out = [None, None];
        for (i, slot) in out.iter_mut().enumerate() {
            let from = match self.style {
                Style::Roblox | Style::TwoTone => i,
                Style::Outlined => 0,
                Style::Solid => 1,
            };
            let (font, solid) = (originals[from], i == 1);
            // Roblox's own icons are white or black, whichever suits its theme.
            let colored = self.paint != Paint::Roblox || (solid && self.selects);
            *slot = if colored || sign || self.set != Set::Roblox || (self.style == Style::TwoTone && !solid) {
                Some(self.redrawn(font, originals[1 - from], [from == 1, solid], sign, light).ok_or("Roblox's icons have changed, so they stay as they are")?)
            } else {
                (from != i).then(|| font.to_vec())
            };
        }
        Ok(out)
    }

    /// The color of the icon with this letter. The same one in both fonts, so that an icon does
    /// not change color when it is chosen, unless the player wants that.
    pub fn color_of(&self, letter: u32, solid: bool) -> Rgb {
        if solid && self.selects && self.paint != Paint::Monochrome {
            return rgb(&self.selected);
        }
        // Spreads neighbours far apart.
        let at = (letter as f32 * 0.618_034).fract();
        match self.paint {
            Paint::Roblox | Paint::Monochrome => [255; 3],
            Paint::One => rgb(&self.color),
            Paint::Mix => {
                let (a, b) = (rgb(&self.color), rgb(&self.second));
                // Steps, or the table of colors gets long.
                let t = (at * 8.0).floor() / 7.0;
                std::array::from_fn(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * t).round() as u8)
            }
            Paint::Rainbow => wheel((at * 24.0).floor() / 24.0),
        }
    }

    fn layer(&self, role: Role, [r, g, b]: Rgb, light: bool) -> [u8; 4] {
        let mut color = match role {
            Role::Main => [r, g, b, 255],
            Role::Pale => [r, g, b, PALE],
            Role::Own(color) => color,
        };
        if self.paint == Paint::Monochrome {
            if matches!(role, Role::Own(_)) {
                gray(&mut color);
            } else if light {
                color[..3].fill(25);
            }
        }
        color
    }

    /// The font with the chosen drawings and colors in it. `other` is the font with the same
    /// icons outlined instead of filled, or the other way round. `selected` is what the font is
    /// used for, whatever it holds. `None` when it is not a font Fastrap understands.
    fn redrawn(&self, font: &[u8], other: &[u8], [filled, selected]: [bool; 2], sign: bool, light: bool) -> Option<Vec<u8>> {
        let face = Face::parse(font, 0).ok()?;
        let two_tone = self.style == Style::TwoTone && !selected;
        let pack = pack(self.set);
        let shapes = two_tone.then(|| by_name(other)).flatten().unwrap_or_default();
        let (letters, names) = (letters(&face), names(font));
        let mut sheet = Outlines::read(font)?;
        let mut icons: Vec<(u16, Vec<(u16, Ink)>)> = Vec::new();
        let colored = self.paint != Paint::Roblox || (selected && self.selects);
        for glyph in (0..face.number_of_glyphs()).filter(|g| face.glyph_bounding_box(GlyphId(*g)).is_some()) {
            let color = self.color_of(letters.get(&glyph).copied().unwrap_or(u32::from(glyph)), selected);
            let ink = |role: Role| match role {
                Role::Main if !colored => Ink::TEXT,
                // Neither too dark on black nor too light on white.
                Role::Pale if !colored => Ink([128, 128, 132, 190]),
                _ => Ink(self.layer(role, color, light)),
            };
            let name = names.get(usize::from(glyph)).copied().unwrap_or_default();
            if sign && name == SIGN {
                let b = face.glyph_bounding_box(GlyphId(glyph))?;
                sheet.replace(glyph, &crate::logo::letter([b.x_min, b.y_min, b.x_max, b.y_max])?)?;
                if colored {
                    icons.push((glyph, vec![(glyph, ink(Role::Main))]));
                }
                continue;
            }
            if let Some(drawing) = pack.get(name) {
                let plain = if filled { &drawing.filled } else { &drawing.plain };
                let layers = if two_tone && !drawing.two_tone.is_empty() { &drawing.two_tone } else { plain };
                let one = |all: &'static Layers| if let [(Role::Main, outline)] = all.as_slice() { Some(*outline) } else { None };
                if let Some(outline) = one(layers).or_else(|| one(plain)) {
                    // Without colors of its own it stays an ordinary letter.
                    sheet.replace(glyph, outline)?;
                }
                if layers.len() > 1 || colored || !matches!(layers.as_slice(), [(Role::Main, _)]) {
                    let mut all = Vec::with_capacity(layers.len());
                    for (role, outline) in layers {
                        all.push((sheet.add(outline)?, ink(*role)));
                    }
                    icons.push((glyph, all));
                }
            } else {
                let under = shapes.get(name).filter(|_| two_tone && !hollow(name));
                let mut all = Vec::new();
                if let Some(shape) = under {
                    all.push((sheet.add(shape)?, ink(Role::Pale)));
                }
                if colored || under.is_some() {
                    all.push((glyph, ink(Role::Main)));
                    icons.push((glyph, all));
                }
            }
        }
        sheet.write(&icons)
    }

    /// The layers of one icon, from the bottom up, for drawing it elsewhere. Shapes are in a
    /// square of 1 by 1. `None` where only Roblox has the icon and `originals` are missing.
    pub fn drawing(&self, name: &str, selected: bool, originals: Option<[&[u8]; 2]>) -> Option<Vec<(Path, [u8; 4])>> {
        self.drawing_for(name, selected, originals, false)
    }

    pub fn drawing_for(&self, name: &str, selected: bool, originals: Option<[&[u8]; 2]>, light: bool) -> Option<Vec<(Path, [u8; 4])>> {
        let filled = match self.style {
            Style::Roblox | Style::TwoTone => selected,
            Style::Outlined => false,
            Style::Solid => true,
        };
        let pack = pack(self.set);
        let faces = originals.and_then(|all| Some((all, [Face::parse(all[0], 0).ok()?, Face::parse(all[1], 0).ok()?])));
        let own = |solid: bool| {
            let (fonts, faces) = faces.as_ref()?;
            let glyph = names(fonts[usize::from(solid)]).iter().position(|n| *n == name)?;
            Some((GlyphId(glyph as u16), &faces[usize::from(solid)]))
        };
        let letter = own(filled).and_then(|(g, face)| letters(face).get(&g.0).copied()).unwrap_or(name.len() as u32 * 7 + u32::from(name.bytes().next()?));
        let color = self.color_of(letter, selected);
        let two_tone = self.style == Style::TwoTone && !selected;
        let mut out = Vec::new();
        if let Some(drawing) = pack.get(name) {
            let plain = if filled { &drawing.filled } else { &drawing.plain };
            for (role, outline) in if two_tone && !drawing.two_tone.is_empty() { &drawing.two_tone } else { plain } {
                out.push((shape(outline)?, self.layer(*role, color, light)));
            }
            return Some(out);
        }
        let path = |solid: bool| {
            let (glyph, face) = own(solid)?;
            let mut pen = Pen(PathBuilder::new());
            face.outline_glyph(glyph, &mut pen)?;
            pen.0.finish()
        };
        if two_tone && !hollow(name) {
            out.extend(path(true).map(|p| (p, self.layer(Role::Pale, color, light))));
        }
        out.push((path(filled)?, self.layer(Role::Main, color, light)));
        Some(out)
    }

    /// Voice chat normally colors only the white parts. Monochrome applies to every state.
    pub fn voice(&self, png: &[u8]) -> Option<Vec<u8>> {
        let mut picture = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?.into_rgba8();
        if self.paint == Paint::Monochrome {
            return desaturate(&mut picture).then(|| crate::logo::encode(&picture))?;
        }
        let color = self.color_of(u32::from(b'm'), false);
        let mut any = false;
        for p in picture.pixels_mut().filter(|p| p[3] > 0) {
            let [r, g, b, _] = p.0;
            let (low, high) = (r.min(g).min(b), r.max(g).max(b));
            // Red, green and dark gray mean something.
            if low >= 150 && high - low < 30 {
                for (channel, wanted) in p.0.iter_mut().zip(color) {
                    *channel = (u16::from(wanted) * u16::from(high) / 255) as u8;
                }
                any = true;
            }
        }
        any.then(|| crate::logo::encode(&picture))?
    }
}

/// A lens with something in it is no lens.
fn hollow(name: &str) -> bool {
    name.starts_with("magnifying-glass")
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn checksum(bytes: &[u8]) -> u32 {
    bytes.chunks(4).fold(0u32, |sum, part| {
        let mut word = [0; 4];
        word[..part.len()].copy_from_slice(part);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

/// How solid the pale half of a two-tone icon is.
const PALE: u8 = 105;

/// A color with its opacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Ink([u8; 4]);

impl Ink {
    /// The color of the text around it. Fully see-through means nothing else.
    const TEXT: Ink = Ink([0; 4]);
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Role {
    Main,
    Pale,
    Own([u8; 4]),
}

/// An outline the way a TrueType font keeps it.
type Outline = &'static [u8];
type Layers = Vec<(Role, Outline)>;

struct Drawing {
    plain: Layers,
    two_tone: Layers,
    filled: Layers,
}

/// Icons that take the place of Roblox's, by the name Roblox's font has for them. The files
/// are made from the packs named in THIRD-PARTY.md by `tools/icons/pack.py`.
fn pack(set: Set) -> &'static BTreeMap<&'static str, Drawing> {
    use std::sync::LazyLock;
    static NONE: BTreeMap<&str, Drawing> = BTreeMap::new();
    static SOLAR: LazyLock<BTreeMap<&str, Drawing>> = LazyLock::new(|| read_pack(include_bytes!("../../../assets/icons/solar.bin")));
    static PIXEL: LazyLock<BTreeMap<&str, Drawing>> = LazyLock::new(|| read_pack(include_bytes!("../../../assets/icons/pixel.bin")));
    static STICKER: LazyLock<BTreeMap<&str, Drawing>> = LazyLock::new(|| read_pack(include_bytes!("../../../assets/icons/sticker.bin")));
    match set {
        Set::Roblox => &NONE,
        Set::Solar => &SOLAR,
        Set::Pixel => &PIXEL,
        Set::Sticker => &STICKER,
    }
}

/// A count, then for each icon its name and three lists of layers: outlined, two-tone and
/// filled. 255 in place of the last list means it is the first one again.
fn read_pack(mut from: &'static [u8]) -> BTreeMap<&'static str, Drawing> {
    fn take(from: &mut &'static [u8], n: usize) -> Option<&'static [u8]> {
        let (head, rest) = from.split_at_checked(n)?;
        *from = rest;
        Some(head)
    }
    fn number(from: &mut &'static [u8]) -> Option<usize> {
        Some(usize::from(u16::from_be_bytes(take(from, 2)?.try_into().ok()?)))
    }
    fn layers(from: &mut &'static [u8], count: u8) -> Option<Layers> {
        (0..count)
            .map(|_| {
                let role = match take(from, 1)?[0] {
                    0 => Role::Main,
                    1 => Role::Pale,
                    _ => Role::Own(take(from, 4)?.try_into().ok()?),
                };
                let length = number(from)?;
                Some((role, take(from, length)?))
            })
            .collect()
    }
    fn icon(from: &mut &'static [u8]) -> Option<(&'static str, Drawing)> {
        let length = usize::from(take(from, 1)?[0]);
        let name = std::str::from_utf8(take(from, length)?).ok()?;
        let list = |from: &mut &'static [u8]| take(from, 1).map(|n| n[0]);
        let n = list(from)?;
        let plain = layers(from, n)?;
        let n = list(from)?;
        let two_tone = layers(from, n)?;
        let n = list(from)?;
        let filled = if n == 255 { plain.clone() } else { layers(from, n)? };
        Some((name, Drawing { plain, two_tone, filled }))
    }
    let count = number(&mut from).unwrap_or(0);
    (0..count).map_while(|_| icon(&mut from)).collect()
}

/// The letter each glyph stands for.
fn letters(face: &Face) -> BTreeMap<u16, u32> {
    let mut letters = BTreeMap::new();
    for table in face.tables().cmap.iter().flat_map(|c| c.subtables).filter(|t| t.is_unicode()) {
        table.codepoints(|letter| {
            if let Some(glyph) = table.glyph_index(letter) {
                letters.entry(glyph.0).or_insert(letter);
            }
        });
    }
    letters
}

/// The name of every glyph. The reader in `ttf_parser` stops at the first empty one, which in
/// Roblox's fonts comes before all others.
fn names(font: &[u8]) -> Vec<&str> {
    /// Names below this are not in the file, and none of them is an icon.
    const KNOWN: usize = 258;
    let read = || {
        let post = ttf_parser::RawFace::parse(font, 0).ok()?.table(ttf_parser::Tag::from_bytes(b"post"))?;
        let count = usize::from(u16_at(post, 32).filter(|_| u32_at(post, 0) == Some(0x0002_0000))?);
        let mut rest = post.get(34 + 2 * count..)?;
        let mut kept = Vec::new();
        while let Some((length, more)) = rest.split_first() {
            let Some((name, more)) = more.split_at_checked(usize::from(*length)) else { break };
            kept.push(std::str::from_utf8(name).unwrap_or_default());
            rest = more;
        }
        let name = |i| usize::from(u16_at(post, 34 + 2 * i).unwrap_or(0)).checked_sub(KNOWN).and_then(|n| kept.get(n).copied());
        Some((0..count).map(|i| name(i).unwrap_or_default()).collect())
    };
    read().unwrap_or_default()
}

/// The outlines of a font by the names of its glyphs.
fn by_name(font: &[u8]) -> Option<BTreeMap<&str, Vec<u8>>> {
    let named = names(font).into_iter().zip(Outlines::read(font)?.glyphs);
    Some(named.filter(|(name, outline)| !name.is_empty() && !outline.is_empty()).collect())
}

struct Pen(PathBuilder);

/// Letters of the icon fonts are 2048 tall and reach 384 below their line.
fn at(x: f32, y: f32) -> (f32, f32) {
    (x / 2048.0, (1664.0 - y) / 2048.0)
}

impl ttf_parser::OutlineBuilder for Pen {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = at(x, y);
        self.0.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = at(x, y);
        self.0.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (at(x1, y1), at(x, y));
        self.0.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let ((x1, y1), (x2, y2), (x, y)) = (at(x1, y1), at(x2, y2), at(x, y));
        self.0.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.0.close();
    }
}

/// A packed outline as a path in a square of 1 by 1.
fn shape(outline: &[u8]) -> Option<Path> {
    // The smallest font that can hold it, so that one reader of outlines is enough.
    let loca: Vec<u8> = [0u32, outline.len() as u32].iter().flat_map(|n| n.to_be_bytes()).collect();
    let table = ttf_parser::loca::Table::parse(1.try_into().ok()?, ttf_parser::head::IndexToLocationFormat::Long, &loca)?;
    let mut pen = Pen(PathBuilder::new());
    ttf_parser::glyf::Table::parse(table, outline)?.outline(GlyphId(0), &mut pen)?;
    pen.0.finish()
}

/// A font taken apart, so that outlines can be swapped and added.
struct Outlines {
    version: [u8; 4],
    tables: BTreeMap<[u8; 4], Vec<u8>>,
    glyphs: Vec<Vec<u8>>,
    /// How far each letter reaches, and where its outline starts.
    reach: Vec<(u16, i16)>,
}

impl Outlines {
    fn read(font: &[u8]) -> Option<Outlines> {
        let mut tables: BTreeMap<[u8; 4], Vec<u8>> = BTreeMap::new();
        for i in 0..usize::from(u16_at(font, 4)?) {
            let at = 12 + 16 * i;
            let tag: [u8; 4] = font.get(at..at + 4)?.try_into().ok()?;
            let (from, length) = (u32_at(font, at + 8)? as usize, u32_at(font, at + 12)? as usize);
            tables.insert(tag, font.get(from..from.checked_add(length)?)?.to_vec());
        }
        let count = usize::from(u16_at(tables.get(b"maxp")?, 4)?);
        let long = u16_at(tables.get(b"head")?, 50)? != 0;
        let (loca, glyf) = (tables.get(b"loca")?, tables.get(b"glyf")?);
        let place = |i: usize| if long { u32_at(loca, 4 * i).map(|n| n as usize) } else { u16_at(loca, 2 * i).map(|n| usize::from(n) * 2) };
        let glyphs: Option<Vec<Vec<u8>>> = (0..count).map(|i| Some(glyf.get(place(i)?..place(i + 1)?)?.to_vec())).collect();
        let (hmtx, wide) = (tables.get(b"hmtx")?, usize::from(u16_at(tables.get(b"hhea")?, 34)?));
        let last = wide.checked_sub(1)?;
        let reach: Option<Vec<(u16, i16)>> = (0..count)
            .map(|i| Some(if i < wide { (u16_at(hmtx, 4 * i)?, u16_at(hmtx, 4 * i + 2)? as i16) } else { (u16_at(hmtx, 4 * last)?, u16_at(hmtx, 4 * wide + 2 * (i - wide))? as i16) }))
            .collect();
        Some(Outlines { version: font.get(..4)?.try_into().ok()?, glyphs: glyphs?, reach: reach?, tables })
    }

    fn replace(&mut self, glyph: u16, outline: &[u8]) -> Option<()> {
        self.reach.get_mut(usize::from(glyph))?.1 = u16_at(outline, 2)? as i16;
        *self.glyphs.get_mut(usize::from(glyph))? = outline.to_vec();
        Some(())
    }

    fn add(&mut self, outline: &[u8]) -> Option<u16> {
        let glyph = u16::try_from(self.glyphs.len()).ok().filter(|n| *n < u16::MAX)?;
        // Every icon is as wide as it is tall.
        self.reach.push((2048, u16_at(outline, 2)? as i16));
        self.glyphs.push(outline.to_vec());
        Some(glyph)
    }

    /// The font again. `icons` are the glyphs with colors and their layers from the bottom up,
    /// in the order of the glyphs, for the oldest kind of color table, which Roblox reads.
    fn write(mut self, icons: &[(u16, Vec<(u16, Ink)>)]) -> Option<Vec<u8>> {
        // An older color table is about glyphs as they were.
        self.tables.retain(|tag, _| ![b"COLR", b"CPAL"].contains(&tag));
        if !icons.is_empty() {
            let mut palette: Vec<Ink> = icons.iter().flat_map(|(_, layers)| layers).map(|(_, ink)| *ink).filter(|i| *i != Ink::TEXT).collect();
            palette.sort_unstable();
            palette.dedup();
            if palette.is_empty() {
                palette.push(Ink([255; 4]));
            }
            let count = u16::try_from(icons.len()).ok()?;
            let all = u16::try_from(icons.iter().map(|(_, layers)| layers.len()).sum::<usize>()).ok()?;
            let mut colr = [0u16.to_be_bytes(), count.to_be_bytes()].concat();
            colr.extend(14u32.to_be_bytes());
            colr.extend((14 + 6 * u32::from(count)).to_be_bytes());
            colr.extend(all.to_be_bytes());
            let mut first = 0u16;
            for (glyph, layers) in icons {
                colr.extend([*glyph, first, layers.len() as u16].iter().flat_map(|n| n.to_be_bytes()));
                first += layers.len() as u16;
            }
            for (glyph, ink) in icons.iter().flat_map(|(_, layers)| layers) {
                let entry = if *ink == Ink::TEXT { 0xFFFF } else { palette.binary_search(ink).ok()? as u16 };
                colr.extend([glyph.to_be_bytes(), entry.to_be_bytes()].concat());
            }
            let colors = (palette.len() as u16).to_be_bytes();
            let mut cpal = [0u16.to_be_bytes(), colors, 1u16.to_be_bytes(), colors].concat();
            cpal.extend(14u32.to_be_bytes());
            cpal.extend(0u16.to_be_bytes());
            cpal.extend(palette.iter().flat_map(|Ink([r, g, b, a])| [*b, *g, *r, *a]));
            self.tables.insert(*b"COLR", colr);
            self.tables.insert(*b"CPAL", cpal);
        }

        let count = u16::try_from(self.glyphs.len()).ok()?;
        let (mut glyf, mut loca) = (Vec::new(), Vec::new());
        for glyph in &self.glyphs {
            loca.extend((glyf.len() as u32).to_be_bytes());
            glyf.extend(glyph);
            glyf.resize(glyf.len().next_multiple_of(4), 0);
        }
        loca.extend((glyf.len() as u32).to_be_bytes());
        self.tables.insert(*b"glyf", glyf);
        self.tables.insert(*b"loca", loca);
        self.tables.insert(*b"hmtx", self.reach.iter().flat_map(|(wide, left)| [wide.to_be_bytes(), left.to_be_bytes()].concat()).collect());
        self.tables.get_mut(b"hhea")?.get_mut(34..36)?.copy_from_slice(&count.to_be_bytes());
        let maxp = self.tables.get_mut(b"maxp")?;
        maxp.get_mut(4..6)?.copy_from_slice(&count.to_be_bytes());
        // The most points and contours a glyph has.
        let (points, contours) = self.glyphs.iter().map(|g| size_of(g)).fold((0, 0), |a, b| (a.0.max(b.0), a.1.max(b.1)));
        for (at, most) in [(6, points), (8, contours)] {
            let old = u16_at(maxp, at)?;
            maxp.get_mut(at..at + 2)?.copy_from_slice(&old.max(most).to_be_bytes());
        }
        // The names no longer match the number of glyphs, and nothing looks for them.
        if let Some(post) = self.tables.get_mut(b"post") {
            post.truncate(32);
            post.get_mut(..4)?.copy_from_slice(&0x0003_0000u32.to_be_bytes());
        }
        let head = self.tables.get_mut(b"head")?;
        head.get_mut(50..52)?.copy_from_slice(&1u16.to_be_bytes());
        // The sum over the whole file is worked out with this one empty.
        head.get_mut(8..12)?.fill(0);

        let number = self.tables.len() as u16;
        let steps = number.checked_ilog2()?;
        let range = 16u16 << steps;
        let mut out = self.version.to_vec();
        out.extend([number, range, steps as u16, number * 16 - range].iter().flat_map(|n| n.to_be_bytes()));
        let mut at = 12 + 16 * self.tables.len();
        let mut head = 0;
        for (tag, table) in &self.tables {
            if tag == b"head" {
                head = at;
            }
            out.extend(tag);
            out.extend([checksum(table), at as u32, table.len() as u32].iter().flat_map(|n| n.to_be_bytes()));
            at += table.len().next_multiple_of(4);
        }
        for table in self.tables.values() {
            out.extend(table);
            out.resize(out.len().next_multiple_of(4), 0);
        }
        let whole = 0xB1B0_AFBAu32.wrapping_sub(checksum(&out));
        out.get_mut(head + 8..head + 12)?.copy_from_slice(&whole.to_be_bytes());
        Some(out)
    }
}

/// How many points and contours an outline has.
fn size_of(outline: &[u8]) -> (u16, u16) {
    let contours = u16_at(outline, 0).filter(|n| *n < 0x8000).unwrap_or(0);
    let last = contours.checked_sub(1).and_then(|n| u16_at(outline, 10 + 2 * usize::from(n)));
    (last.map_or(0, |n| n.saturating_add(1)), contours)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A font with the letters A and B as squares, and nothing for a space.
    pub fn small_font() -> Vec<u8> {
        let be = |all: &[i32]| all.iter().flat_map(|n| (*n as u16).to_be_bytes()).collect::<Vec<u8>>();
        let mut head = be(&[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0, 1000]);
        head.extend([0; 16]);
        head.extend(be(&[0, 0, 500, 500, 0, 8, 2, 0, 0]));
        let mut hhea = be(&[1, 0, 800, -200, 0, 500]);
        hhea.extend([0; 22]);
        hhea.extend(be(&[4]));
        let maxp = be(&[1, 0, 4, 4, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        let hmtx = be(&[500, 0, 500, 0, 500, 0, 500, 0]);
        // One contour of four points: 0,0 500,0 500,500 0,500.
        let mut square = be(&[1, 0, 0, 500, 500, 3, 0]);
        square.extend([1; 4]);
        square.extend(be(&[0, 500, 0, -500, 0, 0, 500, 0]));
        let size = square.len() as i32 / 2;
        let glyf = [square.clone(), square].concat();
        // Glyph 0 and 1 are empty.
        let loca = be(&[0, 0, 0, size, size * 2]);
        // Space, A and B to glyphs 1, 2 and 3.
        let mut cmap = be(&[0, 1, 3, 1, 0, 12]);
        cmap.extend(be(&[4, 40, 0, 6, 4, 1, 2, 32, 66, -1, 0, 32, 65, -1, 1 - 32, 2 - 65, 1, 0, 0, 0]));
        let tables = [(b"cmap", cmap), (b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp)];
        let mut out = be(&[1, 0, tables.len() as i32, 64, 2, 48]);
        let mut at = 12 + 16 * tables.len();
        for (tag, table) in &tables {
            out.extend(*tag);
            out.extend([checksum(table), at as u32, table.len() as u32].iter().flat_map(|n| n.to_be_bytes()));
            at += table.len().next_multiple_of(4);
        }
        for (_, table) in tables {
            out.extend(table);
            out.resize(out.len().next_multiple_of(4), 0);
        }
        out
    }

    struct Colors(Vec<Rgb>);

    impl ttf_parser::colr::Painter<'_> for Colors {
        fn outline_glyph(&mut self, _: ttf_parser::GlyphId) {}
        fn paint(&mut self, paint: ttf_parser::colr::Paint<'_>) {
            if let ttf_parser::colr::Paint::Solid(c) = paint {
                self.0.push([c.red, c.green, c.blue]);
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

    fn color_in(font: &[u8], letter: char) -> Option<Rgb> {
        let face = Face::parse(font, 0).unwrap();
        let mut colors = Colors(Vec::new());
        face.paint_color_glyph(face.glyph_index(letter)?, 0, ttf_parser::RgbaColor::new(0, 0, 0, 255), &mut colors)?;
        colors.0.first().copied()
    }

    #[test]
    fn every_icon_gets_its_color_and_the_file_stays_whole() {
        let font = small_font();
        assert_eq!(color_in(&font, 'A'), None);
        let one = Icons { paint: Paint::One, color: "#102030".into(), selects: true, selected: "#FF0000".into(), ..Default::default() };
        let out = one.redrawn(&font, &font, [false, false], false, false).unwrap();
        assert_eq!((color_in(&out, 'A'), color_in(&out, 'B')), (Some([16, 32, 48]), Some([16, 32, 48])));
        assert_eq!(color_in(&out, ' '), None, "nothing to color");
        assert_eq!(color_in(&one.redrawn(&font, &font, [false, true], false, false).unwrap(), 'A'), Some([255, 0, 0]));
        assert_eq!(checksum(&out), 0xB1B0_AFBA);
        // Again on top of the first, as after a mod pack brought a colored font.
        assert_eq!(one.redrawn(&out, &out, [false, false], false, false).unwrap(), out);
        let rainbow = Icons { paint: Paint::Rainbow, ..Default::default() };
        let out = rainbow.redrawn(&font, &font, [false, false], false, false).unwrap();
        assert_ne!(color_in(&out, 'A'), color_in(&out, 'B'));
        assert_eq!(color_in(&out, 'A'), color_in(&rainbow.redrawn(&font, &font, [false, true], false, false).unwrap(), 'A'), "the same when selected");
    }

    #[test]
    fn fonts_that_stay_are_not_written() {
        let font = small_font();
        let of = |icons: Icons| icons.fonts([&font, b"solid"], false);
        assert_eq!(of(Icons::default()).unwrap(), [None, None]);
        assert_eq!(of(Icons { style: Style::Solid, ..Default::default() }).unwrap(), [Some(b"solid".to_vec()), None]);
        assert_eq!(of(Icons { style: Style::Outlined, ..Default::default() }).unwrap(), [None, Some(font.clone())]);
        // Only what is selected is colored; the rest still follows Roblox's theme.
        let selected = of(Icons { selects: true, style: Style::Outlined, ..Default::default() }).unwrap();
        assert!(selected[0].is_none() && color_in(selected[1].as_ref().unwrap(), 'A') == Some([127, 178, 255]));
        assert!(of(Icons { paint: Paint::One, ..Default::default() }).is_err(), "not a font");
    }

    #[test]
    fn a_mix_stays_between_its_colors() {
        let mix = Icons { paint: Paint::Mix, color: "#000000".into(), second: "#64C800".into(), ..Default::default() };
        let all: Vec<Rgb> = (0..200).map(|c| mix.color_of(c, false)).collect();
        assert!(all.contains(&[0, 0, 0]) && all.contains(&[100, 200, 0]));
        assert!(all.iter().all(|[r, g, b]| r.abs_diff(g / 2) <= 1 && *b == 0));
    }

    #[test]
    fn damaged_fonts_are_refused() {
        let font = small_font();
        let icons = Icons { paint: Paint::One, ..Default::default() };
        assert!(icons.redrawn(b"", b"", [false, false], false, false).is_none() && icons.redrawn(b"not a font at all", b"", [false, false], false, false).is_none());
        for cut in (0..font.len()).step_by(7) {
            let _ = icons.redrawn(&font[..cut], &font, [false, false], false, false);
        }
    }

    #[test]
    fn only_the_white_of_a_voice_picture_changes() {
        let mut picture = image::RgbaImage::new(3, 1);
        picture.put_pixel(0, 0, image::Rgba([255, 255, 255, 200]));
        picture.put_pixel(1, 0, image::Rgba([0, 180, 100, 255]));
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let icons = Icons { paint: Paint::One, color: "#8040FF".into(), ..Default::default() };
        let out = image::load_from_memory(&icons.voice(png.get_ref()).unwrap()).unwrap().into_rgba8();
        assert_eq!((out.get_pixel(0, 0).0, out.get_pixel(1, 0).0, out.get_pixel(2, 0).0[3]), ([128, 64, 255, 200], [0, 180, 100, 255], 0));
        assert!(icons.voice(b"junk").is_none());
    }

    #[test]
    fn every_monochrome_layer_ignores_color_overrides_in_both_states() {
        let mut icons = Icons { paint: Paint::Monochrome, selects: true, selected: "#FF0088".into(), style: Style::TwoTone, ..Default::default() };
        let font = small_font();
        for light in [true, false] {
            for bytes in icons.fonts_for([&font, &font], false, light).unwrap().into_iter().flatten() {
                assert_eq!(color_in(&bytes, 'A'), Some([if light { 25 } else { 255 }; 3]));
            }
            for set in [Set::Solar, Set::Pixel, Set::Sticker] {
                icons.set = set;
                for name in pack(set).keys() {
                    for selected in [true, false] {
                        let layers = icons.drawing_for(name, selected, None, light).unwrap();
                        assert!(layers.iter().all(|(_, [r, g, b, _])| r == g && g == b), "{set:?} {name}");
                    }
                }
            }
        }
    }

    #[test]
    fn every_packed_icon_can_be_read() {
        for (set, many) in [(Set::Solar, 240), (Set::Pixel, 240), (Set::Sticker, 255)] {
            let pack = pack(set);
            assert!(pack.len() >= many, "{set:?} has {}", pack.len());
            for (name, drawing) in pack {
                assert!(!drawing.plain.is_empty() && !drawing.filled.is_empty(), "{name}");
                for (_, outline) in drawing.plain.iter().chain(&drawing.two_tone).chain(&drawing.filled) {
                    assert!(shape(outline).is_some_and(|p| p.bounds().width() <= 1.35), "{set:?} {name}");
                }
            }
            assert!(["house", "gear", "person", "bell", "magnifying-glass", "moments"].iter().all(|n| pack.contains_key(n)));
        }
    }

    #[test]
    fn a_drawing_has_the_layers_of_its_style() {
        let layers = |icons: &Icons, name, on| icons.drawing(name, on, None).map(|d| d.into_iter().map(|(_, c)| c).collect::<Vec<_>>());
        let two = Icons { set: Set::Solar, style: Style::TwoTone, ..Default::default() };
        assert_eq!(layers(&two, "house", false), Some(vec![[255, 255, 255, PALE], [255; 4]]));
        assert_eq!(layers(&two, "house", true), Some(vec![[255; 4]]));
        let red = Icons { set: Set::Pixel, paint: Paint::One, color: "#FF0000".into(), ..Default::default() };
        assert_eq!(layers(&red, "house", false), Some(vec![[255, 0, 0, 255]]));
        assert!(layers(&Icons { set: Set::Sticker, ..red }, "house", false).unwrap().len() > 3);
        assert_eq!(layers(&Icons::default(), "house", false), None, "only Roblox has it");
    }

    /// Against the fonts of an installed Roblox, whose folder is in `FASTRAP_TEST_ROBLOX`.
    #[test]
    #[ignore = "needs an installed Roblox"]
    fn real_icon_fonts() {
        let dir = std::path::PathBuf::from(std::env::var_os("FASTRAP_TEST_ROBLOX").unwrap());
        let fonts = FONTS.map(|rel| std::fs::read(dir.join(rel)).unwrap());
        let [a, b] = [&fonts[0][..], &fonts[1][..]];
        for set in [Set::Roblox, Set::Solar, Set::Pixel, Set::Sticker] {
            for (paint, style) in [(Paint::Rainbow, Style::Roblox), (Paint::Roblox, Style::TwoTone), (Paint::Mix, Style::TwoTone), (Paint::Roblox, Style::Solid), (Paint::Monochrome, Style::TwoTone)] {
                let icons = Icons { set, paint, style, ..Default::default() };
                for (out, font, slot) in icons.fonts([a, b], true).unwrap().into_iter().zip([(a, false), (b, true)]).filter_map(|(o, (f, s))| Some((o?, f, s))) {
                    let font = if style == Style::Solid { b } else { font };
                    let (new, old) = (Face::parse(&out, 0).unwrap(), Face::parse(font, 0).unwrap());
                    assert!(checksum(&out) == 0xB1B0_AFBA && out.len() < 900_000, "{}", out.len());
                    let house = names(font).iter().position(|n| *n == "house").unwrap();
                    let boxes = [&new, &old].map(|f| f.glyph_bounding_box(GlyphId(house as u16)));
                    assert_eq!(boxes[0] != boxes[1], set != Set::Roblox && set != Set::Sticker, "{set:?} house");
                    for g in 0..old.number_of_glyphs() {
                        let g = GlyphId(g);
                        assert_eq!(new.glyph_bounding_box(g).is_some(), old.glyph_bounding_box(g).is_some());
                        assert_eq!(new.glyph_hor_advance(g), old.glyph_hor_advance(g));
                        if paint == Paint::Monochrome && old.glyph_bounding_box(g).is_some() {
                            let mut colors = Colors(Vec::new());
                            new.paint_color_glyph(g, 0, ttf_parser::RgbaColor::new(255, 0, 0, 255), &mut colors).unwrap();
                            assert!(!colors.0.is_empty() && colors.0.iter().all(|[r, g, b]| r == g && g == b), "{set:?} {g:?}");
                        }
                    }
                    if let Some(dir) = std::env::var_os("FASTRAP_TEST_OUT") {
                        let kind = if slot { "Filled" } else { "Regular" };
                        std::fs::write(std::path::Path::new(&dir).join(format!("{set:?}-{paint:?}-{style:?}-{kind}.ttf")), &out).unwrap();
                    }
                }
            }
        }
    }
}
