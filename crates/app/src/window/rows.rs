//! Turns entries of the model into what `rows.slint` draws. Rows come from `Item`s by their
//! `Kind`; nothing here knows a particular setting beyond what the list says about it.

use super::color::{color, rgb};
use super::format::{self, file_name};
use super::model::{self, Card, Entry};
use super::preview::{Job, Pictures};
use crate::miniature::{Files, Parts};
use crate::ui;
use fastrap_core::config::{Config, Look, Setup};
use fastrap_core::cursor::{Cursor, Shape as CursorShape};
use fastrap_core::fonts::{self, Font};
use fastrap_core::hud::{self, Hud, Line, Map};
use fastrap_core::icons::{Icons, Set};
use fastrap_core::lang::{self, tr};
use fastrap_core::loading::Loading;
use fastrap_core::screen::{self, Progress, Screen};
use fastrap_core::settings::{self, Item, Kind, Page, find};
use fastrap_core::sky::{self, Sky};
use fastrap_core::{gbs, sounds, theme};
use slint::Color;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Fonts shown before "Show all" is chosen.
const FONTS_AT_FIRST: usize = 10;
/// Room between two settings, and between two picture tiles. The same as in `rows.slint`.
const GAP: f32 = 6.0;
const TILE_GAP: f32 = 12.0;
/// The name below a tile.
const UNDER: f32 = 22.0;
const SWATCHES: [(&str, &str); 6] =
    [("#FFFFFF", "White"), ("#FF5D5D", "Red"), ("#FFD34E", "Yellow"), ("#5BE08A", "Green"), ("#5AB0FF", "Blue"), ("#C58BFF", "Purple")];

pub struct Context<'a> {
    pub config: &'a Config,
    /// Roblox's settings file, for what a setting is while it is left alone.
    pub xml: &'a str,
    pub fonts: &'a [String],
    pub fonts_dir: Option<&'a Path>,
    pub files: &'a Files,
    pub all_fonts: bool,
    pub notes: &'a HashMap<String, (String, bool)>,
    pub pictures: &'a mut Pictures,
    /// Physical pixels per logical one.
    pub dpi: f32,
    /// Search results and favorites name a setting in full, away from its page.
    pub full: bool,
    /// Settings from all over stand together, so each has its whole name.
    pub named: bool,
    /// The editor for the order of the overlay's lines is open.
    pub ordering: bool,
    /// Room inside the card that is being filled, at a scale of 1.
    pub room: f32,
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

/// Roughly how wide a text is. The window measures nothing before it is on screen.
fn width(text: &str) -> f32 {
    text.chars()
        .map(|c| match c {
            '\u{2e80}'.. => 14.5,
            '\u{400}'..'\u{530}' => 8.2,
            'i' | 'j' | 'l' | 't' | 'f' | 'r' | 'I' | ' ' | '.' | ',' | '\'' | ':' | '1' => 4.5,
            'm' | 'w' | 'M' | 'W' => 11.6,
            'A'..='Z' => 9.2,
            _ => 7.7,
        })
        .sum()
}

/// The width of each segment if the choices are few and fit into `room`, which is what the
/// title beside them leaves.
fn segments(choices: &[ui::Choice], room: f32) -> Option<f32> {
    let each = choices.iter().map(|c| width(&c.label)).fold(24.0, f32::max) * 0.95 + 16.0;
    (choices.len() <= 3 && each * choices.len() as f32 + GAP <= room).then_some(each)
}

fn options(item: &Item) -> Option<&'static [(&'static str, &'static str)]> {
    match item.kind {
        Kind::Choice(options) => Some(options),
        Kind::Maybe => Some(&[("", "Auto"), ("true", "On"), ("false", "Off")]),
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
                CursorShape::Roblox => "Roblox",
                CursorShape::Image => "Image",
                _ => shape.label(),
            };
            let mut c = choice(&id, label, mine.shape == *shape);
            c.icon = if *shape == CursorShape::Roblox { "cursor" } else { "picture" }.into();
            if shape.drawn() || (*shape == CursorShape::Image && mine.image.is_some()) {
                c.style = 6;
                // In the player's colors, and all enlarged alike: a dot is smaller than an arrow.
                let mut cursor = Cursor { size: None, on_lock: None, ..mine.clone() };
                cursor.set_shape(*shape);
                let zoom = if shape.drawn() { 1.5 } else { 0.75 };
                let image = ctx.pictures.get(Job::Tile { cursor, size: (64.0 * zoom * ctx.dpi).round() as u32 });
                picture(&mut c, image);
            }
            c
        })
        .collect()
}

fn sky_tiles(config: &Config) -> Vec<ui::Choice> {
    let mine = &config.setup.sky;
    let tile = |name: &str, sky: &Sky| ui::Choice {
        style: 2,
        c1: solid(&sky.top),
        c2: solid(&sky.middle),
        c3: solid(&sky.bottom),
        ..choice(name, if *name == Sky::default().name { "Roblox's own" } else { name }, mine.name == *name)
    };
    let mut out: Vec<_> = Sky::PRESETS.iter().filter_map(|n| Some(tile(n, &Sky::preset(n)?))).collect();
    out.push(ui::Choice { icon: "plus".into(), ..choice("Your own", "Mix your own", mine.name == "Your own") });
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
    c.icon = "text".into();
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
        place: screen::PLACES.iter().position(|(v, _)| *v == screen.place).unwrap_or(0) as i32,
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
    names
        .iter()
        .filter_map(|name| Hud::preset(name))
        .map(|hud| {
            let mut c = ui::Choice {
                style: 5,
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
    let mut tiles = hud_tiles(config, pictures, dpi, &["Card", "Bar", "Numbers"], (100.0 * scale - 12.0, 78.0 * scale - 12.0));
    tiles.iter_mut().for_each(|t| t.selected &= config.hud_on);
    tiles.insert(0, ui::Choice { style: 5, ..choice("", "Off", !config.hud_on) });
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

/// The width of a tile when `count` of them share `room`, as `Tiles` in `rows.slint` has it.
pub fn tile_width(room: f32, least: f32, count: usize, dpi: f32) -> f32 {
    let count = count.max(1) as f32;
    let fit = ((room + TILE_GAP) / (least + TILE_GAP)).floor().max(1.0);
    let columns = (count / (count / fit).ceil()).ceil();
    ((room - (columns - 1.0) * TILE_GAP) / columns * dpi).floor() / dpi
}

/// Tiles whose pictures fill them: the least width and the height of one, at a scale of 1.
const WIDE_TILE: (f32, f32) = (132.0, 98.0);

/// The size of a picture in them, and how round its corners are.
fn wide_tile(ctx: &Context, count: usize) -> (u32, u32, u32) {
    let scale = ctx.config.look.scale;
    let wide = tile_width(ctx.room * scale, WIDE_TILE.0 * scale, count, ctx.dpi);
    let px = |v: f32| (v * ctx.dpi).round().max(1.0) as u32;
    (px(wide), px((WIDE_TILE.1 - UNDER) * scale), px((ctx.config.look.radius * 1.25).clamp(0.0, 20.0)))
}

fn app_tiles(ctx: &mut Context) -> Vec<ui::Choice> {
    let (w, h, radius) = wide_tile(ctx, theme::PRESETS.len());
    let looks = theme::PRESETS.into_iter().map(|name| {
        let mut setup = Setup::default();
        theme::apply(&mut setup, name);
        let mut c = ui::Choice { style: 7, ..choice(name, if name == theme::ROBLOX { "Roblox's own" } else { name }, ctx.config.setup.app_look == name) };
        let job = Job::AppTile { parts: Box::new(Parts::of(&setup)), look: Box::new(setup.loading), files: ctx.files.clone(), w, h, radius };
        let image = ctx.pictures.get(job);
        picture(&mut c, image);
        c
    });
    looks.collect()
}

/// The sets in the player's colors.
fn icon_tiles(ctx: &mut Context) -> Vec<ui::Choice> {
    let mine = &ctx.config.setup.icons;
    let (w, h, _) = wide_tile(ctx, 4);
    let sets = [Set::Roblox, Set::Solar, Set::Pixel, Set::Sticker].into_iter().map(|set| {
        let id = format!("{set:?}");
        let mut c = ui::Choice { style: 7, ..choice(&id, if set == Set::Roblox { "Roblox's own" } else { settings::icon_set(&id) }, mine.set == set) };
        let job = Job::IconTile { icons: Icons { set, ..mine.clone() }, files: ctx.files.clone(), w, h };
        let image = ctx.pictures.get(job);
        picture(&mut c, image);
        c
    });
    sets.collect()
}

fn loading_tiles(ctx: &mut Context) -> Vec<ui::Choice> {
    let mine = &ctx.config.setup.loading;
    let (w, h, radius) = wide_tile(ctx, Loading::PRESETS.len());
    let looks = Loading::PRESETS.iter().filter_map(|name| Loading::preset(name)).map(|look| {
        let chosen = mine.name == look.name;
        if !look.on() {
            return ui::Choice { icon: "play".into(), ..choice(&look.name, "Roblox's own", chosen) };
        }
        let mut c = ui::Choice { style: 7, ..choice(&look.name, &look.name, chosen) };
        let image = ctx.pictures.get(Job::Loading { look: Box::new(look), fonts: ctx.fonts_dir.map(Into::into), w, h, radius, game: None });
        picture(&mut c, image);
        c
    });
    looks.collect()
}

/// The overlay's tiles: the least width and the height of one, at a scale of 1.
const HUD_TILE: (f32, f32) = (104.0, 104.0);

/// The size of the game picture in the tiles of the overlay page.
pub fn hud_tile(room: f32, scale: f32, dpi: f32) -> (f32, f32) {
    (tile_width(room, HUD_TILE.0 * scale, Hud::PRESETS.len(), dpi), (HUD_TILE.1 - UNDER) * scale)
}

/// Nine squares, with an empty id where this thing cannot go.
fn places(item: &Item, value: &str) -> (Vec<ui::Choice>, i32) {
    let known: &[(&str, &str)] = if item.id == "hud.place" { &hud::PLACES } else { &screen::PLACES };
    let list: Vec<_> = hud::PLACES
        .iter()
        .map(|(_, label)| {
            let id = known.iter().find(|(_, l)| l == label).map_or("", |(v, _)| v);
            choice(id, label, !id.is_empty() && id == value)
        })
        .collect();
    let at = list.iter().position(|c| c.selected).map_or(-1, |i| i as i32);
    (list, at)
}

/// One setting. `share` is how many like it stand on a line.
fn setting(ctx: &mut Context, item: &'static Item, share: i32) -> (ui::Row, Vec<ui::Choice>) {
    let config = ctx.config;
    let value = (item.get)(config);
    let mut row = blank(0);
    let mut list = Vec::new();
    row.id = item.id.into();
    row.share = share;
    // The card already says which page it is from.
    let title = if ctx.named { format::full_title(item) } else { tr(item.title) };
    // What the name leaves for the control, with the room for the way back.
    let cell = (ctx.room - (share - 1) as f32 * GAP) / share as f32;
    let left = cell - width(&title) - 64.0;
    row.title = title.into();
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
        Kind::Switch => row.kind = 1,
        Kind::Choice(_) if matches!(item.id, "hud.place" | "screen.place") => {
            row.kind = 21;
            (list, row.at) = places(item, &value);
            row.text = format::shown(item, &value).into();
        }
        Kind::Maybe | Kind::Choice(_) => {
            list = choices(item, config, &[], "");
            if let Some(each) = segments(&list, left + 32.0) {
                (row.kind, row.wide) = (2, each);
                row.at = list.iter().position(|c| c.selected).map_or(-1, |i| i as i32);
            } else {
                row.kind = 3;
                row.unset = value.is_empty();
                row.text = format::shown(item, &value).into();
                list = Vec::new();
            }
        }
        Kind::WindowsFont => {
            row.kind = 3;
            row.text = value.as_str().into();
        }
        Kind::Sound => {
            row.kind = 3;
            row.unset = value.is_empty();
            row.playable = value.to_ascii_lowercase().ends_with(".wav");
            row.text = sound_choices(item, &value).into_iter().find(|c| c.selected).map(|c| c.label).unwrap_or_default();
        }
        Kind::Number { min, max, step, .. } => {
            (row.kind, row.min, row.max, row.step) = (4, min, max, step);
            row.unset = value.is_empty();
            let kept = row.unset.then(|| roblox_value(item, ctx.xml)).flatten();
            row.known = kept.is_some();
            let shown = if row.unset { kept.unwrap_or_default() } else { value.clone() };
            row.number = shown.parse().ok().filter(|v: &f32| v.is_finite()).unwrap_or(min).clamp(min, max);
            row.text = format::shown(item, &value).into();
        }
        Kind::Text { hint } => {
            row.kind = 5;
            // An example would look like a value that is set.
            row.hint = if item.show("") == "Auto" { tr("Auto") } else { tr(hint) }.into();
        }
        Kind::Color => {
            row.kind = 6;
            row.tint = solid(&value);
        }
        Kind::File(_) | Kind::SkyFolder => {
            row.kind = 7;
            row.unset = value.is_empty();
            row.text = format::shown(item, &value).into();
        }
        Kind::CursorTiles => {
            list = cursor_tiles(ctx);
            // Always on one line. The names go when the longest has no room there.
            let count = list.len().max(1) as f32;
            let each = (ctx.room - (count - 1.0) * TILE_GAP) / count - 0.5;
            row.bare = list.iter().any(|c| width(&c.label) * 0.93 > each);
            (row.kind, row.wide, row.tall) = (8, each.max(12.0), if row.bare { 58.0 } else { 58.0 + UNDER });
        }
        Kind::SkyTiles => (row.kind, row.wide, row.tall, list) = (8, 90.0, 86.0, sky_tiles(config)),
        Kind::FontTiles => {
            (row.kind, row.wide, row.tall) = (8, 96.0, 80.0);
            (list, _) = font_tiles(ctx);
            if ctx.fonts.is_empty() {
                row.note = tr("Fonts that come with Roblox show up here once Roblox is installed.").into();
            }
        }
        Kind::ScreenTiles => (row.kind, row.wide, row.tall, list) = (8, 112.0, 94.0, screen_tiles(config)),
        Kind::LookTiles => (row.kind, row.wide, row.tall, list) = (8, 104.0, 88.0, look_tiles(config)),
        Kind::AppTiles => (row.kind, row.wide, row.tall, list) = (8, WIDE_TILE.0, WIDE_TILE.1, app_tiles(ctx)),
        Kind::IconTiles => (row.kind, row.wide, row.tall, list) = (8, WIDE_TILE.0, WIDE_TILE.1, icon_tiles(ctx)),
        Kind::LoadingTiles => (row.kind, row.wide, row.tall, list) = (8, WIDE_TILE.0, WIDE_TILE.1, loading_tiles(ctx)),
        Kind::HudTiles => {
            let scale = config.look.scale;
            let (w, h) = hud_tile(ctx.room * scale, scale, ctx.dpi);
            (row.kind, row.wide, row.tall) = (8, HUD_TILE.0, HUD_TILE.1);
            list = hud_tiles(config, ctx.pictures, ctx.dpi, &Hud::PRESETS, (w - 12.0, h - 12.0));
        }
        Kind::Button(_) => {
            row.kind = 10;
            row.changed = false;
        }
        Kind::Order if ctx.full => (row.kind, row.id) = (10, open(item)),
        Kind::Order => {
            row.kind = 19;
            let shown = config.hud.lines().into_iter().filter(|l| config.hud.shows(*l));
            list = shown.filter_map(|l| find(l.setting())).map(|i| choice(i.id, line_name(i), false)).collect();
        }
        // Lists have editors of their own on their page; elsewhere a row leads there.
        Kind::Apps | Kind::Flags | Kind::Mods if ctx.full => {
            (row.kind, row.id) = (10, open(item));
            row.text = format::shown(item, &value).into();
        }
        Kind::Apps => row.kind = 13,
        Kind::Mods => row.kind = 14,
        Kind::Flags => row.kind = 15,
    }
    if matches!(row.kind, 3 | 7 | 10) {
        // A long name wraps before what it is set to is cut short.
        row.wide = (width(&row.text) * 1.1 + 6.0).min((left - 20.0).max(cell * 0.52));
    } else if row.kind == 5 {
        row.wide = (left - 24.0).clamp(90.0, 260.0);
    }
    (row, list)
}

fn open(item: &Item) -> slint::SharedString {
    format!("open:{}", model::id_of(item.page)).into()
}

/// What the overlay itself calls a line.
fn line_name(item: &Item) -> &'static str {
    if item.id == Line::Server.setting() { "Server" } else { item.title }
}

/// Small switches side by side.
fn chips(config: &Config, items: &[&'static Item]) -> (ui::Row, Vec<ui::Choice>) {
    let chip = |item: &&'static Item| ui::Choice {
        changed: item.changed(config),
        ..choice(item.id, item.title, (item.get)(config) == "true")
    };
    (ui::Row { id: "chips".into(), ..blank(18) }, items.iter().map(chip).collect())
}

/// The map with a server on it, as the overlay draws it. Without one it is the world, dimmed.
fn map(ctx: &mut Context) -> ui::Row {
    let mut row = blank(22);
    row.id = "map".into();
    let mut hud = ctx.config.hud.clone();
    row.unset = hud.map == Map::Off;
    if row.unset {
        hud.map = Map::World;
    }
    let look = &ctx.config.look;
    let job = Job::Map {
        // Around a server there is sea to cut off at the sides.
        w: ((ctx.room * look.scale).min(400.0) * if hud.map == Map::World { 1.0 } else { 1.25 } * ctx.dpi) as u32,
        around: hud.map != Map::World,
        dots: hud.dots,
        k: ctx.dpi,
        colors: [look.muted.clone(), look.text.clone()],
    };
    row.picture = ctx.pictures.get(job).unwrap_or_default();
    row
}

/// A line of the Changes page: what it was, what it is now.
fn change(config: &Config, item: &'static Item, part_of: Option<&'static Item>, packs: &str) -> ui::Row {
    let mut row = blank(11);
    row.id = item.id.into();
    row.title = if part_of.is_some() { format::full_title(item) } else { tr(item.title) }.into();
    let was = format::shown(item, &item.default(config));
    let is = format::shown(item, &(item.get)(config));
    row.help = match item.kind {
        Kind::Mods => tr(packs),
        Kind::Flags => is,
        _ if was == is => tr(&format!("{is}, with other files or values")),
        _ => tr(&format!("was {was}, now {is}")),
    }
    .into();
    row
}

/// "Overlay: Style", or only the tab where that says it all.
fn where_is(page: Page) -> String {
    let tab = tr(page.tab().title());
    if page.tab().pages().len() == 1 || page.tab().title() == page.title() { tab } else { format!("{tab}{}{}", lang::colon(), tr(page.title())) }
}

/// How many entries like this one go on a line, for the whole row of them. 0 for one that is
/// never beside another.
fn class(entry: &Entry) -> u8 {
    match entry {
        Entry::Setting(item) => match item.kind {
            Kind::Color => 2,
            Kind::Apps | Kind::Flags | Kind::Mods | Kind::Order => 0,
            _ if model::is_tiles(item) || matches!(item.id, "hud.place" | "screen.place") => 0,
            _ => 1,
        },
        _ => 0,
    }
}

/// How many share the line of each entry, so that no line has a hole at its end.
fn shares(entries: &[Entry], wide: bool) -> Vec<i32> {
    let mut out = Vec::with_capacity(entries.len());
    while out.len() < entries.len() {
        let first = class(&entries[out.len()]);
        let run = entries[out.len()..].iter().take_while(|e| class(e) == first && first > 0).count().max(1);
        let most = match (first, wide) {
            (0, _) | (1, false) => 1,
            (1, true) | (_, false) => 2,
            _ if run % 4 == 0 || (run % 3 != 0 && run % 4 > run % 3) => 4,
            _ => 3,
        };
        out.extend((0..run).map(|i| if i < run - run % most { most } else { run % most }).map(|n| n as i32));
    }
    out
}

/// Roughly how high a card gets in half the width, for finding it a place.
pub fn height(card: &Card, line: f32, ordering: bool) -> f32 {
    let one = |e: &Entry| match e {
        Entry::Setting(item) if matches!(item.id, "hud.place" | "screen.place") => 152.0,
        Entry::Setting(item) if matches!(item.kind, Kind::Color) => line / 2.0,
        Entry::Setting(item) if matches!(item.kind, Kind::Order) && !ordering => 0.0,
        Entry::Map => 140.0,
        Entry::Change { .. } => 58.0,
        _ => line,
    };
    let title = if card.title.is_empty() { 26.0 } else { 56.0 };
    title + card.entries.iter().map(|e| one(e) + GAP).sum::<f32>()
}

/// A card with its rows, each with its choices. The rows still have to go into models.
pub fn card(ctx: &mut Context, card: &Card, packs: &str, wide: bool) -> (ui::Card, Vec<(ui::Row, Vec<ui::Choice>)>) {
    let title = card.page.map_or_else(|| tr(card.title), where_is);
    // Two cards without a name can stand on one page.
    let first = card.entries.first().and_then(|e| e.items().first()).map_or("", |i| i.id);
    let id = card.page.map_or_else(|| format!("{} {first}", card.title), model::id_of);
    let mut out = ui::Card { id: id.into(), title: title.into(), ..Default::default() };
    if let Some(page) = card.page {
        (out.action, out.verb, out.arg, out.leads) = (tr("Go to page").into(), "nav".into(), model::id_of(page).into(), true);
    }
    let mut rows = Vec::with_capacity(card.entries.len());
    for (entry, share) in card.entries.iter().zip(shares(&card.entries, wide)) {
        if let Entry::Setting(item) = entry
            && !ctx.full
        {
            let act = match item.kind {
                Kind::Order if ctx.ordering => Some(("Done".to_string(), "order-open")),
                Kind::Order => Some(("Change order".into(), "order-open")),
                Kind::FontTiles if ctx.fonts.len() > FONTS_AT_FIRST && ctx.all_fonts => Some(("Show fewer fonts".into(), "more-fonts")),
                Kind::FontTiles if ctx.fonts.len() > FONTS_AT_FIRST => Some((format!("Show all {} fonts", ctx.fonts.len()), "more-fonts")),
                _ => saved_in_use(item, ctx.config).map(|name| (format!("Forget \"{name}\""), "forget")),
            };
            if let Some((label, verb)) = act {
                (out.action, out.verb, out.arg) = (tr(&label).into(), verb.into(), item.id.into());
                out.leads = verb == "order-open" && !ctx.ordering;
            }
            if matches!(item.kind, Kind::Order) && !ctx.ordering {
                continue;
            }
        }
        let (mut row, choices) = match entry {
            Entry::Setting(item) => setting(ctx, item, share),
            Entry::Chips(items) => chips(ctx.config, items),
            Entry::Map => (map(ctx), Vec::new()),
            Entry::Change { item, part_of } => (change(ctx.config, item, *part_of, packs), Vec::new()),
            Entry::Servers => (blank(16), Vec::new()),
            Entry::Speed => (blank(17), Vec::new()),
            Entry::Played => (blank(20), Vec::new()),
            Entry::Message { title, help, button } => {
                let mut row = blank(12);
                (row.title, row.help) = (tr(title).into(), tr(help).into());
                if let Some((label, id)) = button {
                    (row.link, row.link_id) = (tr(label).into(), (*id).into());
                }
                (row, Vec::new())
            }
        };
        row.share = share;
        rows.push((row, choices));
    }
    (out, rows)
}

/// The names of a tab's pages with how long each one is, and how wide one is on average.
pub fn pages(all: &[Page], open: Option<Page>) -> (Vec<ui::Choice>, f32) {
    let mut list: Vec<_> = all.iter().map(|p| choice(&model::id_of(*p), p.title(), Some(*p) == open)).collect();
    let mut start = 0.0;
    for c in &mut list {
        (c.start, c.long) = (start, (width(&c.label) * 1.05).max(20.0));
        start += c.long;
    }
    let count = list.len().max(1) as f32;
    (list, start / count + 28.0)
}

pub fn swatches(value: &str) -> Vec<ui::Choice> {
    let one = |(hex, name): &(&str, &str)| ui::Choice { c1: solid(hex), ..choice(hex, name, value.eq_ignore_ascii_case(hex)) };
    SWATCHES.iter().map(one).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::LazyLock;

    static NO_FILES: LazyLock<Files> = LazyLock::new(Files::default);

    fn context<'a>(config: &'a Config, notes: &'a HashMap<String, (String, bool)>, pictures: &'a mut Pictures) -> Context<'a> {
        Context {
            config,
            xml: "",
            fonts: &[],
            fonts_dir: None,
            files: &NO_FILES,
            all_fonts: false,
            notes,
            pictures,
            dpi: 1.0,
            full: false,
            named: false,
            ordering: false,
            room: 336.0,
        }
    }

    fn kind(id: &str, share: i32, room: f32) -> i32 {
        let (config, notes, mut pictures) = (Config::default(), HashMap::new(), Pictures::new(|_, _| {}));
        let mut ctx = context(&config, &notes, &mut pictures);
        ctx.room = room;
        setting(&mut ctx, find(id).unwrap(), share).0.kind
    }

    #[test]
    fn short_choices_are_segments_and_the_rest_drops_down() {
        assert_eq!(kind("roblox.ChatVisible", 1, 336.0), 2);
        assert_eq!(kind("roblox.SavedQualityLevel", 1, 336.0), 3, "too many");
        assert_eq!(kind("roblox.ChatVisible", 2, 336.0), 3, "no room");
        assert_eq!(kind("hud.place", 1, 336.0), 21);
        assert_eq!(kind("screen.place", 1, 336.0), 21);
    }

    #[test]
    fn a_place_the_launch_screen_cannot_have_is_left_out() {
        let (list, at) = places(find("screen.place").unwrap(), "bottom-right");
        assert_eq!((list.len(), at), (9, 8));
        assert_eq!(list.iter().filter(|c| c.id.is_empty()).count(), 4);
        assert_eq!(places(find("hud.place").unwrap(), "0.2,0.3").1, -1, "dragged somewhere of its own");
    }

    #[test]
    fn lines_have_no_holes() {
        let entry = |id: &str| Entry::Setting(find(id).unwrap());
        let switches = |n: usize| vec![entry("borderless"); n];
        let colors = |n: usize| vec![entry("cursor.color"); n];
        assert_eq!(shares(&switches(3), true), [2, 2, 1]);
        assert_eq!(shares(&switches(3), false), [1, 1, 1]);
        assert_eq!(shares(&colors(9), true), [3; 9]);
        assert_eq!(shares(&colors(8), true), [4; 8]);
        assert_eq!(shares(&colors(5), true), [3, 3, 3, 2, 2]);
        assert_eq!(shares(&[switches(2), colors(2)].concat(), false), [1, 1, 2, 2]);
        assert_eq!(shares(&[vec![Entry::Map], switches(1)].concat(), true), [1, 1]);
    }

    #[test]
    fn tiles_end_on_whole_pixels() {
        assert_eq!(tile_width(700.0, 104.0, 6, 1.0), 106.0);
        assert_eq!(tile_width(300.0, 104.0, 6, 1.0), 144.0);
        assert_eq!((tile_width(700.0, 104.0, 6, 1.5) * 1.5).fract(), 0.0);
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
        let (config, notes, mut pictures) = (Config::default(), HashMap::new(), Pictures::new(|_, _| {}));
        let (row, _) = setting(&mut context(&config, &notes, &mut pictures), find("roblox.FramerateCap").unwrap(), 1);
        assert!(row.unset && !row.changed);
        assert_eq!(row.text, "Auto");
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
