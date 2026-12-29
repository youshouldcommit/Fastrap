//! Turns entries of the model into what `rows.slint` draws. Rows come from `Item`s by their
//! `Kind`; nothing here knows a particular setting beyond what the list says about it.

use super::color::{Rgb, color, contrast, hsv, rgb};
use super::format::{self, file_name};
use super::model::Entry;
use super::preview::{Job, Pictures};
use crate::ui;
use fastrap_core::config::{Config, Look};
use fastrap_core::cursor::{Cursor, Shape as CursorShape};
use fastrap_core::fonts::{self, Font};
use fastrap_core::hud::Hud;
use fastrap_core::lang::{self, tr};
use fastrap_core::screen::{PLACES, Progress, Screen};
use fastrap_core::settings::{Item, Kind};
use fastrap_core::sky::{self, Sky};
use fastrap_core::{gbs, sounds};
use slint::{Color, SharedString};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Fonts shown before "Show all" is chosen.
const FONTS_AT_FIRST: usize = 10;
const SWATCHES: [(&str, &str); 6] =
    [("#FFFFFF", "White"), ("#FF5D5D", "Red"), ("#FFD34E", "Yellow"), ("#5BE08A", "Green"), ("#5AB0FF", "Blue"), ("#C58BFF", "Purple")];

pub struct Context<'a> {
    pub config: &'a Config,
    /// Roblox's settings file, for what a setting is while it is left alone.
    pub xml: &'a str,
    pub picker: &'a str,
    pub fonts: &'a [String],
    pub fonts_dir: Option<&'a Path>,
    pub all_fonts: bool,
    pub notes: &'a HashMap<String, (String, bool)>,
    pub pictures: &'a mut Pictures,
    /// Physical pixels per logical one.
    pub dpi: f32,
    /// Search results and favorites name a setting in full, away from its page.
    pub full: bool,
    /// The panel that explains the chosen setting is on screen.
    pub explained: bool,
}

pub fn blank(kind: i32) -> ui::Row {
    ui::Row { kind, ..Default::default() }
}

fn choice(id: &str, label: &str, selected: bool) -> ui::Choice {
    named(id, &tr(label), selected)
}

/// A choice whose label is a name, the same in every language.
fn named(id: &str, label: &str, selected: bool) -> ui::Choice {
    ui::Choice { id: id.into(), label: label.into(), selected, ..Default::default() }
}

fn solid(text: &str) -> Color {
    color(rgb(text))
}

/// What Roblox itself has for a setting that is left alone.
pub fn roblox_value(item: &Item, xml: &str) -> Option<String> {
    gbs::read(xml, item.id.strip_prefix("roblox.")?)
}

/// The widest control that still sits beside its title at the window's default size.
const BESIDE: f32 = 420.0;

/// Roughly how wide a text is. The window measures nothing before it is on screen.
fn width(text: &str) -> f32 {
    text.chars()
        .map(|c| match c {
            '\u{2e80}'.. => 14.5,
            '\u{400}'..'\u{530}' => 8.2,
            _ => 7.2,
        })
        .sum()
}

fn segments_width(choices: &[ui::Choice]) -> f32 {
    choices.iter().map(|c| width(&c.label) + 25.0).sum::<f32>() + 8.0
}

/// Segments fit a handful of short words; more goes into a drop-down.
fn segmented(choices: &[ui::Choice]) -> bool {
    choices.len() <= 5 && segments_width(choices) <= BESIDE
}

fn options(item: &Item) -> Option<&'static [(&'static str, &'static str)]> {
    match item.kind {
        Kind::Choice(options) => Some(options),
        Kind::Maybe => Some(&[("", "Roblox decides"), ("true", "On"), ("false", "Off")]),
        _ => None,
    }
}

/// The choice a value stands for. A value outside the list is a file the player picked.
fn chosen<'a>(options: &[(&'a str, &'a str)], value: &'a str) -> &'a str {
    if options.iter().any(|(v, _)| *v == value) || !options.iter().any(|(v, _)| *v == "file") { value } else { "file" }
}

/// Entries of a drop-down or segmented control.
pub fn choices(item: &Item, config: &Config, installed: &[String], filter: &str) -> Vec<ui::Choice> {
    let value = (item.get)(config);
    if matches!(item.kind, Kind::Sound) {
        return sound_choices(item, &value);
    }
    if let Some(options) = options(item) {
        let now = chosen(options, &value);
        let mut list: Vec<_> = options.iter().map(|(v, l)| choice(v, l, *v == now)).collect();
        if let ("language", Some(first)) = (item.id, list.first_mut()) {
            first.label = item.show("").into();
        }
        return list;
    }
    if matches!(item.kind, Kind::WindowsFont) {
        let filter = filter.to_lowercase();
        return installed.iter().filter(|f| f.to_lowercase().contains(&filter)).map(|f| named(f, f, *f == value)).collect();
    }
    Vec::new()
}

fn sound_choices(item: &Item, value: &str) -> Vec<ui::Choice> {
    let mine = !value.is_empty() && value != "silent" && !value.starts_with("builtin:");
    let mut out = vec![choice("", "Roblox's own", value.is_empty()), choice("silent", "Silent", value == "silent")];
    if item.id == "sound.death" {
        let oof = format!("builtin:{}", sounds::SLOTS[0].1.replace("ouch", "oof"));
        out.push(choice(&oof, "Classic oof", value == oof));
    }
    let name = file_name(value);
    let short = if name.chars().count() > 16 { format!("{}...", name.chars().take(14).collect::<String>()) } else { name };
    out.push(if mine { named("file", &short, true) } else { choice("file", "Your own file", false) });
    out
}

pub fn font_file(font: &Font, fonts_dir: Option<&Path>) -> PathBuf {
    let roblox = |file: &str| fonts_dir.map(|d| d.join(file)).filter(|p| p.is_file());
    match font {
        Font::Roblox => roblox("BuilderSans-Medium.otf"),
        Font::BuiltIn(file) => roblox(file),
        Font::File(path) => Some(path.clone()),
    }
    .unwrap_or_else(|| crate::pictures::windows_font("segoeui.ttf"))
}

fn picture(c: &mut ui::Choice, image: Option<slint::Image>) {
    if let Some(image) = image {
        c.picture = image;
        c.has_picture = true;
    }
}

fn cursor_tiles(ctx: &mut Context) -> Vec<ui::Choice> {
    let mine = &ctx.config.setup.cursor;
    CursorShape::ALL
        .iter()
        .map(|shape| {
            let id = format!("{shape:?}");
            let label = match shape {
                CursorShape::Roblox => "Roblox's own",
                CursorShape::Image => "Your own image",
                _ => shape.label(),
            };
            let mut c = choice(&id, label, mine.shape == *shape);
            if !matches!(shape, CursorShape::Roblox) && (*shape != CursorShape::Image || mine.image.is_some()) {
                c.style = 1;
                let cursor = Cursor { shape: *shape, size: 46, ..mine.clone() };
                let image = ctx.pictures.get(Job::Tile { cursor, size: (68.0 * ctx.dpi).round() as u32 });
                picture(&mut c, image);
            }
            c
        })
        .collect()
}

/// Black or white, whichever reads better on this color.
fn ink(on: Rgb) -> Rgb {
    let (black, white) = ([0; 3], [255; 3]);
    if contrast(black, on) > contrast(white, on) { black } else { white }
}

fn sky_tiles(config: &Config) -> Vec<ui::Choice> {
    let mine = &config.setup.sky;
    let tile = |name: &str, sky: &Sky| ui::Choice {
        style: 2,
        c1: solid(&sky.top),
        c2: solid(&sky.middle),
        c3: solid(&sky.bottom),
        ink: color(ink(rgb(&sky.bottom))),
        ..choice(name, if *name == Sky::default().name { "Roblox's own" } else { name }, mine.name == *name)
    };
    let mut out: Vec<_> = Sky::PRESETS.iter().filter_map(|n| Some(tile(n, &Sky::preset(n)?))).collect();
    out.push(choice("Your own", "Mix your own", mine.name == "Your own"));
    out
}

fn font_tiles(ctx: &mut Context) -> (Vec<ui::Choice>, bool) {
    let mine = &ctx.config.setup.font;
    let more = ctx.fonts.len() > FONTS_AT_FIRST;
    let mut files: Vec<String> = ctx.fonts.to_vec();
    if more && !ctx.all_fonts {
        files.truncate(FONTS_AT_FIRST);
        if let Font::BuiltIn(file) = mine
            && !files.contains(file)
        {
            files.push(file.clone());
        }
    }
    let size = 26.0 * ctx.config.look.scale * ctx.dpi;
    let text = ctx.config.look.text.clone();
    let mut sample = |c: &mut ui::Choice, font: &Font| {
        c.style = 1;
        let image = ctx.pictures.get(Job::Sample { file: font_file(font, ctx.fonts_dir), size: size as u32, color: text.clone() });
        picture(c, image);
    };
    let mut roblox = choice("Roblox", "Roblox's own", *mine == Font::Roblox);
    sample(&mut roblox, &Font::Roblox);
    let mut out = vec![roblox];
    for file in files {
        let mut c = named(&file, &fonts::pretty(&file), *mine == Font::BuiltIn(file.clone()));
        sample(&mut c, &Font::BuiltIn(file.clone()));
        out.push(c);
    }
    let own = matches!(mine, Font::File(_));
    let mut c = choice("file", "Your own font", own);
    if own {
        sample(&mut c, mine);
    }
    out.push(c);
    (out, more)
}

/// What a launch style's tile draws: its real layout, small.
fn sketch(screen: &Screen) -> ui::Sketch {
    // The widest style that is not the whole screen takes this share of the little screen.
    let share = |w: f32| (w / 640.0 * 0.83).min(1.0);
    let (wide, tall) = screen.dimensions().map_or((1.0, 0.0), |(w, h)| (share(w), h / w));
    ui::Sketch {
        wide,
        tall,
        place: PLACES.iter().position(|(v, _)| *v == screen.place).unwrap_or(0) as i32,
        progress: match screen.progress {
            Progress::Bar => 0,
            Progress::Edge => 1,
            Progress::Ring => 2,
            Progress::Dots => 3,
            Progress::None => 4,
        },
        percent: screen.show_percent,
        cancel: screen.show_cancel,
        logo: screen.show_logo,
    }
}

fn screen_tiles(config: &Config) -> Vec<ui::Choice> {
    let presets = Screen::PRESETS.iter().filter_map(|n| Screen::preset(n));
    presets
        .chain(config.saved_screens.iter().cloned())
        .map(|s| ui::Choice {
            style: 4,
            shape: s.shape as i32,
            c1: solid(&s.background),
            c2: solid(&s.text),
            c3: solid(&s.bar),
            sketch: sketch(&s),
            ..choice(&s.name, &s.name, config.setup.screen.name == s.name)
        })
        .collect()
}

pub fn look_tiles(config: &Config) -> Vec<ui::Choice> {
    Look::presets()
        .chain(config.saved_looks.iter().cloned())
        .map(|l| ui::Choice {
            style: 3,
            c1: solid(&l.background),
            c2: solid(&l.card),
            c3: solid(&l.accent),
            ..choice(&l.name, &l.name, config.look.name == l.name)
        })
        .collect()
}

/// `room` is what the little game in a tile has for the overlay.
fn hud_tiles(config: &Config, pictures: &mut Pictures, dpi: f32, names: &[&str], room: (f32, f32)) -> Vec<ui::Choice> {
    let scale = config.look.scale;
    let mine = &config.hud;
    let sky = &config.setup.sky;
    names
        .iter()
        .filter_map(|name| Hud::preset(name))
        .map(|hud| {
            let mut c = ui::Choice {
                style: 5,
                c1: solid(&sky.top),
                c2: solid(&sky.middle),
                c3: solid(&sky.bottom),
                x: hud.x,
                y: hud.y,
                ..choice(&hud.name, &hud.name, mine.name == hud.name)
            };
            let px = |v: f32| (v * dpi).round() as u32;
            let job = Job::Hud { hud: Box::new(hud), fps: 240.0, w: px(room.0), h: px(room.1), most: 0.62 * scale * dpi, slot: 1 };
            let image = pictures.get(job);
            picture(&mut c, image);
            c
        })
        .collect()
}

/// The overlay on the welcome page: none, or one of the three kinds.
pub fn first_overlays(config: &Config, pictures: &mut Pictures, dpi: f32) -> Vec<ui::Choice> {
    let scale = config.look.scale;
    let mut tiles = hud_tiles(config, pictures, dpi, &["Card", "Bar", "Numbers"], (100.0 * scale - 24.0, 58.0 * scale - 16.0));
    tiles.iter_mut().for_each(|t| t.selected &= config.hud_on);
    let sky = &config.setup.sky;
    let (c1, c2, c3) = (solid(&sky.top), solid(&sky.middle), solid(&sky.bottom));
    tiles.insert(0, ui::Choice { style: 5, c1, c2, c3, ..choice("", "Off", !config.hud_on) });
    tiles
}

/// The saved style or look that is chosen, which can be forgotten again.
pub fn saved_in_use(item: &Item, config: &Config) -> Option<String> {
    let name = (item.get)(config);
    let saved = match item.kind {
        Kind::ScreenTiles => config.saved_screens.iter().any(|s| s.name == name),
        Kind::LookTiles => config.saved_looks.iter().any(|l| l.name == name),
        _ => false,
    };
    saved.then_some(name)
}

/// What is wrong with a choice as it stands, shown under its row.
fn problem(item: &Item, value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    match item.kind {
        Kind::SkyFolder => {
            let folder = Path::new(value);
            let missing: Vec<&str> =
                sky::SIDES.into_iter().filter(|s| !["tex", "dds"].iter().any(|e| folder.join(format!("sky512_{s}.{e}")).is_file())).collect();
            (!missing.is_empty()).then(|| format!("This folder has no sky512_{} picture, so the sky will not change.", missing.join(", sky512_")))
        }
        Kind::File(_) if !Path::new(value).is_file() => Some("This file is gone. Choose it again.".into()),
        _ => None,
    }
}

pub fn setting(ctx: &mut Context, item: &'static Item, titled: bool) -> (ui::Row, Vec<ui::Choice>) {
    let config = ctx.config;
    let value = (item.get)(config);
    let mut row = blank(0);
    let mut list = Vec::new();
    row.id = item.id.into();
    let title = if ctx.full { format::full_title(item) } else { tr(item.title) };
    if titled {
        row.title = title.into();
        let help = tr(item.help);
        row.help = if ctx.explained { format::first_sentence(&help) } else { &help }.into();
    }
    row.changed = item.changed(config);
    row.value = value.as_str().into();
    if let Some((text, bad)) = ctx.notes.get(item.id) {
        (row.note, row.bad) = (tr(text).into(), *bad);
    } else if let Some(text) = problem(item, &value) {
        (row.note, row.bad) = (tr(&text).into(), true);
    } else if item.id == "sky" && super::app::gray_sky(&config.setup) {
        row.note = tr("Plain gray sky is on in Graphics and covers this.").into();
    }
    match item.kind {
        Kind::Switch => (row.kind, row.wide) = (1, 42.0),
        Kind::Maybe | Kind::Choice(_) => {
            list = choices(item, config, &[], "");
            // A wide control beside a long sentence leaves it one word on a second line.
            let crowded = segments_width(&list) > 320.0 && width(format::first_sentence(&tr(item.help))) > 290.0;
            if segmented(&list) && !crowded {
                (row.kind, row.wide) = (2, segments_width(&list));
            } else {
                (row.kind, row.wide) = (3, 210.0);
                row.text = format::shown(item, &value).into();
                list = Vec::new();
            }
        }
        Kind::WindowsFont => {
            (row.kind, row.wide) = (3, 210.0);
            row.text = value.as_str().into();
        }
        Kind::Sound => {
            list = sound_choices(item, &value);
            row.playable = value.to_ascii_lowercase().ends_with(".wav");
            (row.kind, row.wide) = (9, segments_width(&list) + if row.playable { 40.0 } else { 0.0 });
            if row.wide > BESIDE {
                (row.kind, row.wide) = (3, 210.0 + if row.playable { 40.0 } else { 0.0 });
                row.text = list.iter().find(|c| c.selected).map(|c| c.label.clone()).unwrap_or_default();
                list = Vec::new();
            }
        }
        Kind::Number { min, max, step, .. } => {
            (row.kind, row.min, row.max, row.step) = (4, min, max, step);
            row.unset = value.is_empty();
            let shown = if row.unset { roblox_value(item, ctx.xml).unwrap_or_default() } else { value.clone() };
            row.number = shown.parse().ok().filter(|v: &f32| v.is_finite()).unwrap_or(min).clamp(min, max);
            row.text = format::shown(item, &value).into();
            row.wide = 300.0;
        }
        Kind::Text { hint } => {
            (row.kind, row.wide) = (5, 240.0);
            row.hint = tr(hint).into();
        }
        Kind::Color => {
            (row.kind, row.wide) = (6, 112.0);
            row.tint = solid(&value);
            if item.section == "Cursor" {
                list = SWATCHES
                    .iter()
                    .map(|(hex, name)| ui::Choice { c1: solid(hex), ..choice(hex, name, value.eq_ignore_ascii_case(hex)) })
                    .collect();
                row.wide += 6.0 * 33.0;
            }
            row.open = ctx.picker == item.id;
            (row.hue, row.sat, row.val) = hsv(rgb(&value));
        }
        Kind::File(_) | Kind::SkyFolder => {
            (row.kind, row.wide) = (7, 300.0);
            row.unset = value.is_empty();
            row.text = format::shown(item, &value).into();
        }
        Kind::CursorTiles => (row.kind, row.wide, list) = (8, 80.0, cursor_tiles(ctx)),
        Kind::SkyTiles => (row.kind, row.wide, list) = (8, 92.0, sky_tiles(config)),
        Kind::FontTiles => {
            let (tiles, more) = font_tiles(ctx);
            (row.kind, row.wide, list) = (8, 92.0, tiles);
            row.more = more;
            row.link = tr(&if ctx.all_fonts { "Show fewer fonts".into() } else { format!("Show all {} fonts", ctx.fonts.len()) }).into();
            row.link_id = "more-fonts".into();
            if ctx.fonts.is_empty() {
                row.note = tr("Fonts that come with Roblox show up here once Roblox is installed.").into();
            }
        }
        Kind::ScreenTiles => (row.kind, row.wide, list) = (8, 104.0, screen_tiles(config)),
        Kind::LookTiles => (row.kind, row.wide, list) = (8, 104.0, look_tiles(config)),
        Kind::HudTiles => {
            let scale = config.look.scale;
            let room = (122.0 * scale - 18.0, 88.0 * scale - 18.0);
            (row.kind, row.wide, list) = (8, 122.0, hud_tiles(config, ctx.pictures, ctx.dpi, &Hud::PRESETS, room));
        }
        Kind::Button(action) => {
            row.kind = 10;
            row.changed = false;
            let label = tr(format::button_label(action));
            row.wide = width(&label) * 1.04 + 32.0;
            row.text = label.into();
        }
        // Lists have editors of their own on their page; elsewhere a row leads there.
        Kind::Apps | Kind::Flags | Kind::Mods => {
            row.kind = 10;
            row.id = SharedString::from(format!("open:{:?}", item.page));
            row.text = tr("Open").into();
            row.wide = 90.0;
            row.help = format::shown(item, &value).into();
        }
    }
    if let Some(name) = saved_in_use(item, config) {
        row.more = true;
        row.link = tr(&format!("Forget \"{name}\"")).into();
        row.link_id = "forget".into();
    }
    (row, list)
}

/// A line of the Changes page: what it was, what it is now.
pub fn change(config: &Config, item: &'static Item, part_of: Option<&'static Item>, packs: &str) -> ui::Row {
    let mut row = blank(11);
    row.id = item.id.into();
    row.title = match part_of {
        Some(_) => format::full_title(item),
        None => tr(item.title),
    }
    .into();
    let was = format::shown(item, &item.default(config));
    let is = format::shown(item, &(item.get)(config));
    let now = match item.kind {
        Kind::Mods => tr(packs),
        Kind::Flags => is.clone(),
        _ if was == is => tr(&format!("{is}, with other files or values")),
        _ => tr(&format!("was {was}, now {is}")),
    };
    row.help = format!("{}{}{now}", tr(item.page.title()), lang::colon()).into();
    row.indent = part_of.is_some();
    row.wide = 150.0;
    row
}

pub fn heading(entry: &Entry, config: &Config) -> ui::Row {
    let mut row = blank(0);
    if let Entry::Heading { title, item, link, first } = entry {
        row.title = tr(title).into();
        row.open = *first;
        if let Some(item) = item {
            row.id = item.id.into();
            row.changed = item.changed(config);
        }
        if let Some(page) = link {
            row.link = tr("Go to page").into();
            row.link_id = format!("{page:?}").into();
        }
    }
    row
}

#[cfg(test)]
mod tests {
    use super::*;
    use fastrap_core::settings::find;

    #[test]
    fn short_lists_are_segments_and_long_ones_drop_down() {
        let short = |id: &str| segmented(&choices(find(id).unwrap(), &Config::default(), &[], ""));
        assert!(short("after_start") && short("renderer") && short("roblox.Fullscreen"));
        assert!(!short("roblox.SavedQualityLevel") && !short("clean_after"));
    }

    #[test]
    fn a_picked_file_selects_the_file_choice() {
        let emoji = options(find("emoji").unwrap()).unwrap();
        assert_eq!(chosen(emoji, "C:\\a.ttf"), "file");
        assert_eq!(chosen(emoji, "windows"), "windows");
    }

    #[test]
    fn death_sound_offers_the_classic_oof() {
        let labels = |id: &str| sound_choices(find(id).unwrap(), "").iter().map(|c| c.label.to_string()).collect::<Vec<_>>();
        assert_eq!(labels("sound.death"), ["Roblox's own", "Silent", "Classic oof", "Your own file"]);
        assert_eq!(labels("sound.jump"), ["Roblox's own", "Silent", "Your own file"]);
    }

    #[test]
    fn an_unset_slider_says_who_decides() {
        let config = Config::default();
        let mut pictures = Pictures::new(|_, _| {});
        let notes = HashMap::new();
        let mut ctx = Context {
            config: &config,
            xml: "",
            picker: "",
            fonts: &[],
            fonts_dir: None,
            all_fonts: false,
            notes: &notes,
            pictures: &mut pictures,
            dpi: 1.0,
            full: false,
            explained: false,
        };
        let (row, _) = setting(&mut ctx, find("roblox.FramerateCap").unwrap(), true);
        assert!(row.unset && !row.changed);
        assert_eq!(row.text, "Roblox decides");
    }

    #[test]
    fn launch_tiles_tell_the_styles_apart() {
        let of = |name: &str| sketch(&Screen::preset(name).unwrap());
        let all: Vec<_> = Screen::PRESETS.iter().filter(|n| **n != "Paper").map(|n| of(n)).collect();
        for (i, a) in all.iter().enumerate() {
            assert!(!all[i + 1..].contains(a), "{a:?}");
        }
        assert!(of("Corner").cancel && of("Poster").percent && of("Corner").place == 4);
    }
}
