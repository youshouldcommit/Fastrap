//! Every setting in one list. Pages, search, favorites, undo, "Changes" and
//! "Back to default" all come from here, so a new setting is one new entry.
//!
//! Values travel as text: `get` reads one, `set` writes one, and text that makes no sense is
//! ignored. An empty value means "leave it the way Roblox has it" where a setting allows that.

use crate::config::{Config, HelperApp, Look, ModChoice, Setup};
use crate::cursor::{Shape as CursorShape, parse_color};
use crate::flags::{self, Allowlist, D3D11, DPI, FRM, GRASS_MAX, GRASS_MIN, GRASS_MOVE, LODS, MSAA, OPENGL, SKY_GRAY, TEXTURE, TEXTURE_ON, VOXELS, VULKAN};
use crate::fonts::{Emoji, Font};
use crate::icons::{Paint, Set, Style};
use crate::hud::{self, Dots, Map, Mode as HudMode, Shape as HudShape, Where};
use crate::lang;
use crate::loading::{self, Art, Bar, Layout, Loading, Motion};
use crate::screen::{PLACES, Progress, Screen, Shape};
use crate::sky::Sky;
use crate::sounds::Sound;
use crate::theme::{self, Logo};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::LazyLock;

/// What the sidebar lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Home,
    Looks,
    Graphics,
    Flags,
    Controls,
    Overlay,
    Launch,
    Activity,
    Mine,
    Fastrap,
}

/// The pages of a tab stand side by side above its settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Page {
    Home,
    Servers,
    Played,
    Speed,
    Cursor,
    App,
    Loading,
    Sky,
    Fonts,
    Sounds,
    Mods,
    Quality,
    Window,
    Flags,
    Controls,
    Shows,
    Style,
    Starting,
    Screen,
    Version,
    Activity,
    Changes,
    Favorites,
    Look,
    General,
}

impl Tab {
    pub const ALL: [Tab; 10] = [
        Tab::Home, Tab::Looks, Tab::Graphics, Tab::Flags, Tab::Controls, Tab::Overlay, Tab::Launch, Tab::Activity, Tab::Mine, Tab::Fastrap,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Home => "Home",
            Tab::Looks => "Look and sounds",
            Tab::Graphics => "Graphics",
            Tab::Flags => "FastFlags",
            Tab::Controls => "Controls",
            Tab::Overlay => "Overlay",
            Tab::Launch => "Launch",
            Tab::Activity => "Activity",
            Tab::Mine => "My changes",
            Tab::Fastrap => "Fastrap",
        }
    }

    /// In order. The first one opens with the tab.
    pub fn pages(self) -> &'static [Page] {
        match self {
            Tab::Home => &[Page::Home],
            Tab::Looks => &[Page::Cursor, Page::App, Page::Loading, Page::Sky, Page::Fonts, Page::Sounds, Page::Mods],
            Tab::Graphics => &[Page::Quality, Page::Window],
            Tab::Flags => &[Page::Flags],
            Tab::Controls => &[Page::Controls],
            Tab::Overlay => &[Page::Shows, Page::Style],
            Tab::Launch => &[Page::Starting, Page::Screen, Page::Version],
            Tab::Activity => &[Page::Activity, Page::Servers, Page::Played, Page::Speed],
            Tab::Mine => &[Page::Changes, Page::Favorites],
            Tab::Fastrap => &[Page::Look, Page::General],
        }
    }

    /// The setting that switches all of the tab on and off. It stands beside the title.
    pub fn main(self) -> Option<&'static str> {
        match self {
            Tab::Flags => Some("flags_on"),
            Tab::Overlay => Some("hud_on"),
            Tab::Activity => Some("follow_games"),
            _ => None,
        }
    }
}

impl Page {
    /// What the panel says on a page while no setting is chosen, for pages with more than settings.
    pub fn about(self) -> Option<&'static str> {
        match self {
            Page::Home => Some("The servers you were on last, the time you played, and the settings you gave a star."),
            Page::Servers => Some("The public servers of a game with room for you. The ping is the average of the people playing there, so a low one means they are close to it. Where a server stands is only known once you have been on it. No login is used."),
            Page::Played => Some("The games you played, newest first. For a while after you leave, you can go back to the very same server. The list stays on this PC."),
            Page::Speed => Some("Fastrap counts the frames Windows shows for Roblox while you play and keeps the result on this PC. The 1% low is the speed during the slowest hundredth of the frames. When it is far below the average, you feel stutters."),
            Page::Changes => Some("Every setting that differs from how it came, and what it was before. Click one to go to it."),
            Page::Loading => Some("Fastrap lays this over Roblox's window while it joins a game. Roblox goes on loading below it."),
            Page::Favorites => Some("The settings you gave a star, together on one page."),
            _ => None,
        }
    }

    pub fn all() -> impl Iterator<Item = Page> {
        Tab::ALL.into_iter().flat_map(|t| t.pages().iter().copied())
    }

    pub fn tab(self) -> Tab {
        Tab::ALL.into_iter().find(|t| t.pages().contains(&self)).unwrap_or(Tab::Home)
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::Home => "Overview",
            Page::Servers => "Find a server",
            Page::Played => "Played games",
            Page::Speed => "Speed reports",
            Page::Cursor => "Cursor",
            Page::App => "Roblox app",
            Page::Loading => "Game loading",
            Page::Sky => "Sky",
            Page::Fonts => "Fonts",
            Page::Sounds => "Sounds",
            Page::Mods => "Mod packs",
            Page::Quality => "Quality",
            Page::Window => "Window",
            Page::Flags => "FastFlags",
            Page::Controls => "Controls",
            Page::Shows => "What it shows",
            Page::Style => "Style",
            Page::Starting => "Starting Roblox",
            Page::Screen => "Launch screen",
            Page::Version => "Updates and files",
            Page::Activity => "Activity",
            Page::Changes => "Changed settings",
            Page::Favorites => "Favorites",
            Page::Look => "Look",
            Page::General => "General",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    None,
    /// Kept as 0 to 1, shown as 0% to 100%.
    Percent,
    Pixels,
    Fps,
    Studs,
    Seconds,
    Millis,
    Times,
    Degrees,
}

/// Things a button does. The window carries them out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    OpenPage(Page),
    ImportFishstrap,
    ExportSetup,
    ImportSetup,
    OpenFastrapFolder,
    OpenModsFolder,
    OpenRobloxFolder,
    OpenLogs,
    AddMod,
    CheckRobloxUpdate,
    CheckFastrapUpdate,
    ReinstallRoblox,
    CompatibilityWindow,
    CleanNow,
    AllowFrames,
    ClearHistory,
    ForgetServers,
    OpenScreenshots,
    SaveScreen,
    TestScreen,
    TestLoading,
    SaveLook,
    ShortcutDesktop,
    ShortcutStartMenu,
    ShortcutRoblox,
    ShortcutGame,
    ExtractIcons,
    ResetEverything,
    Uninstall,
    About,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// `true` or `false`.
    Switch,
    /// Empty for "leave it", `true` or `false`.
    Maybe,
    /// Value and label pairs.
    Choice(&'static [(&'static str, &'static str)]),
    Number { min: f32, max: f32, step: f32, unit: Unit, may_be_empty: bool },
    Text { hint: &'static str },
    /// `#RRGGBB`.
    Color,
    /// A path, or empty. The list holds the accepted extensions.
    File(&'static [&'static str]),
    /// A folder with six sky pictures.
    SkyFolder,
    /// Picture tiles. The value is the name of the chosen one.
    CursorTiles,
    SkyTiles,
    /// `Roblox`, a font file that ships with Roblox, or a full path.
    FontTiles,
    ScreenTiles,
    LookTiles,
    /// Looks of the Roblox app, and icons to choose from.
    AppTiles,
    IconTiles,
    LoadingTiles,
    HudTiles,
    /// A font family installed in Windows.
    WindowsFont,
    /// Empty, `silent`, `builtin:oof.ogg` or a full path.
    Sound,
    /// Lists with an editor of their own; the value is JSON.
    Apps,
    Flags,
    Mods,
    /// Setting ids of the overlay's lines from top to bottom, or empty for the usual order.
    Order,
    Button(Action),
}

pub struct Item {
    pub id: &'static str,
    pub page: Page,
    pub section: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    /// Other words people search for.
    pub words: &'static str,
    pub kind: Kind,
    /// The setting this one fine-tunes, or empty. Its default follows the parent's choice.
    pub parent: &'static str,
    pub get: fn(&Config) -> String,
    pub set: fn(&mut Config, &str),
    /// A small one, shown next to others like it on its page.
    pub tile: bool,
    /// Whether it does anything with the other choices as they are.
    pub shown: fn(&Config) -> bool,
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.id)
    }
}

/// How a field turns into text and back.
trait Value {
    fn show(&self) -> String;
    fn read(&mut self, text: &str);
}

impl Value for bool {
    fn show(&self) -> String {
        self.to_string()
    }
    fn read(&mut self, text: &str) {
        if let Ok(v) = text.parse() {
            *self = v;
        }
    }
}

impl Value for Option<bool> {
    fn show(&self) -> String {
        self.map(|v| v.to_string()).unwrap_or_default()
    }
    fn read(&mut self, text: &str) {
        *self = text.parse().ok();
    }
}

impl Value for u32 {
    fn show(&self) -> String {
        self.to_string()
    }
    fn read(&mut self, text: &str) {
        if let Some(v) = number(text) {
            *self = v.round().max(0.0) as u32;
        }
    }
}

impl Value for f32 {
    fn show(&self) -> String {
        plain(*self)
    }
    fn read(&mut self, text: &str) {
        if let Some(v) = number(text) {
            *self = v;
        }
    }
}

impl Value for String {
    fn show(&self) -> String {
        self.clone()
    }
    fn read(&mut self, text: &str) {
        *self = text.trim().into();
    }
}

impl Value for Option<PathBuf> {
    fn show(&self) -> String {
        self.as_ref().map(|p| p.display().to_string()).unwrap_or_default()
    }
    fn read(&mut self, text: &str) {
        *self = (!text.is_empty()).then(|| text.into());
    }
}

impl Value for Emoji {
    fn show(&self) -> String {
        match self {
            Emoji::Roblox => String::new(),
            Emoji::Windows => "windows".into(),
            Emoji::File(path) => path.display().to_string(),
        }
    }
    fn read(&mut self, text: &str) {
        *self = match text {
            "" => Emoji::Roblox,
            "windows" => Emoji::Windows,
            path => Emoji::File(path.into()),
        };
    }
}

impl Value for Font {
    fn show(&self) -> String {
        match self {
            Font::Roblox => "Roblox".into(),
            Font::BuiltIn(file) => file.clone(),
            Font::File(path) => path.display().to_string(),
        }
    }
    fn read(&mut self, text: &str) {
        *self = match text {
            "" | "Roblox" => Font::Roblox,
            path if path.contains(['/', '\\']) => Font::File(path.into()),
            file => Font::BuiltIn(file.into()),
        };
    }
}

macro_rules! names {
    ($type:ty: $($variant:ident)*) => {
        impl Value for $type {
            fn show(&self) -> String {
                format!("{self:?}")
            }
            fn read(&mut self, text: &str) {
                match text {
                    $(stringify!($variant) => *self = <$type>::$variant,)*
                    _ => {}
                }
            }
        }
    };
}
names!(CursorShape: Roblox Arrow Pointer Dot Cross Plus Tee X Target Image);
names!(Shape: Card Strip Poster Full);
names!(Progress: Bar Edge Ring Dots None);
names!(HudShape: Card Bar Numbers);
names!(HudMode: Profile Game Second Snapshot);
names!(Where: Off Country City);
names!(Map: Off Region World);
names!(Dots: Large Small Solid);
names!(Paint: Roblox Monochrome One Mix Rainbow);
names!(Style: Roblox Outlined Solid TwoTone);
names!(Set: Roblox Solar Pixel Sticker);
names!(Logo: Roblox Fastrap Hidden);
names!(Art: Fold Planes Panes Waves City Mountains Game Own None);
names!(Layout: Corner Center);
names!(Bar: Line Round Blocks None);
names!(Motion: Smooth Quiet None);

fn number(text: &str) -> Option<f32> {
    text.trim().parse::<f32>().ok().filter(|v| v.is_finite())
}

/// Up to three decimals, without trailing zeros.
fn plain(v: f32) -> String {
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').into()
}

fn sound(c: &Config, slot: &str) -> String {
    match c.setup.sounds.get(slot) {
        None | Some(Sound::Roblox) => String::new(),
        Some(Sound::Silent) => "silent".into(),
        Some(Sound::BuiltIn(file)) => format!("builtin:{file}"),
        Some(Sound::File(path)) => path.display().to_string(),
    }
}

fn set_sound(c: &mut Config, slot: &str, text: &str) {
    let sound = match text {
        "" => {
            c.setup.sounds.remove(slot);
            return;
        }
        "silent" => Sound::Silent,
        other => match other.strip_prefix("builtin:") {
            Some(file) => Sound::BuiltIn(file.into()),
            None => Sound::File(other.into()),
        },
    };
    c.setup.sounds.insert(slot.into(), sound);
}

fn put(map: &mut BTreeMap<String, String>, name: &str, value: &str) {
    if value.is_empty() {
        map.remove(name);
    } else {
        map.insert(name.into(), value.into());
    }
}

fn flag(c: &Config, name: &str) -> String {
    c.setup.flags.get(name).cloned().unwrap_or_default()
}

/// Flags that have a setting of their own on the Graphics page.
pub const NAMED_FLAGS: [&str; 17] = [
    VULKAN, D3D11, OPENGL, MSAA, TEXTURE_ON, TEXTURE, DPI, FRM, GRASS_MIN, GRASS_MAX, GRASS_MOVE, SKY_GRAY, VOXELS, LODS[0], LODS[1], LODS[2], LODS[3],
];
const RENDERERS: [(&str, &str); 3] = [("d3d11", D3D11), ("vulkan", VULKAN), ("opengl", OPENGL)];

fn set_texture(c: &mut Config, level: &str) {
    put(&mut c.setup.flags, TEXTURE, level);
    put(&mut c.setup.flags, TEXTURE_ON, if level.is_empty() { "" } else { "True" });
}

fn set_renderer(c: &mut Config, renderer: &str) {
    for (name, flag) in RENDERERS {
        put(&mut c.setup.flags, flag, if name == renderer { "True" } else { "" });
    }
}

/// A choice in the browser is one edit, including any linked Graphics settings.
/// Manual entry and JSON deliberately keep the exact keys and values the user supplied.
pub fn pick_flag(c: &mut Config, allow: &Allowlist, name: &str, value: &str) -> crate::Result<()> {
    if !allow.allows(name) || (name == TEXTURE && !allow.allows(TEXTURE_ON)) {
        return Err("This flag is no longer available.".into());
    }
    let value = flags::values(name).validate(value)?;
    if name == TEXTURE {
        set_texture(c, &value);
    } else if let Some((renderer, _)) = RENDERERS.iter().find(|(_, f)| *f == name && value == "True") {
        set_renderer(c, renderer);
    } else {
        put(&mut c.setup.flags, name, &value);
    }
    Ok(())
}

/// Only leave a flag out of Changes if a Graphics control actually accounts for it.
/// The picker can save a single distance or an explicit False where Graphics has one switch.
fn extra_flags(c: &Config) -> impl Iterator<Item = (&String, &String)> {
    let map = &c.setup.flags;
    let has = move |key: &str| map.get(key).is_some_and(|v| !v.is_empty());
    let texture = has(TEXTURE) && map.get(TEXTURE_ON).is_some_and(|v| v.eq_ignore_ascii_case("true"));
    map.iter().filter(move |(key, value)| {
        let name = key.as_str();
        match name {
            TEXTURE | TEXTURE_ON => !texture,
            GRASS_MIN | GRASS_MAX => !has(GRASS_MAX),
            DPI | SKY_GRAY | VOXELS | D3D11 | VULKAN | OPENGL => !value.eq_ignore_ascii_case("true"),
            _ if LODS.contains(&name) => !has(LODS[0]),
            _ => value.is_empty() || !NAMED_FLAGS.contains(&name),
        }
    })
}

fn other_flags(c: &Config) -> String {
    let rest: BTreeMap<_, _> = extra_flags(c).collect();
    if rest.is_empty() { String::new() } else { serde_json::to_string(&rest).unwrap_or_default() }
}

fn set_other_flags(c: &mut Config, text: &str) {
    let Ok(new) = (if text.is_empty() { Ok(BTreeMap::new()) } else { flags::parse_pasted(text) }) else { return };
    let old: Vec<_> = extra_flags(c).map(|(key, _)| key.clone()).collect();
    for key in old {
        c.setup.flags.remove(&key);
    }
    c.setup.flags.extend(new);
}

fn list<T: serde::Serialize>(items: &[T]) -> String {
    if items.is_empty() { String::new() } else { serde_json::to_string(items).unwrap_or_default() }
}

fn set_list<T: serde::de::DeserializeOwned>(items: &mut Vec<T>, text: &str) {
    if text.is_empty() {
        items.clear();
    } else if let Ok(new) = serde_json::from_str(text) {
        *items = new;
    }
}

const OWN: &str = "Your own";
const PICTURES: &[&str] = &["png", "jpg", "jpeg"];
const ON_WHEN_FOLLOWING: fn(&Config) -> bool = |c| c.follow_games;
const WITH_HUD: fn(&Config) -> bool = |c| c.follow_games && c.hud_on;
const WITH_CARD: fn(&Config) -> bool = |c| WITH_HUD(c) && c.hud.shape == HudShape::Card;
const WITH_MAP: fn(&Config) -> bool = |c| WITH_CARD(c) && c.hud.map != Map::Off;
const LOW_TO_HIGH: &[(&str, &str)] = &[("", "Auto"), ("0", "Lowest"), ("1", "Low"), ("2", "Medium"), ("3", "High")];

/// A slider that can also be left alone.
const fn leave(min: f32, max: f32, step: f32, unit: Unit) -> Kind {
    Kind::Number { min, max, step, unit, may_be_empty: true }
}

const fn range(min: f32, max: f32, step: f32, unit: Unit) -> Kind {
    Kind::Number { min, max, step, unit, may_be_empty: false }
}

pub static ITEMS: LazyLock<Vec<Item>> = LazyLock::new(build);

fn build() -> Vec<Item> {
    let mut all = Vec::with_capacity(230);
    let mut page = Page::Cursor;
    let mut section = "Cursor";

    macro_rules! add {
        ($id:expr, $title:expr, $help:expr, $words:expr, $kind:expr, $get:expr, $set:expr) => {
            all.push(Item { id: $id, page, section, title: $title, help: $help, words: $words, kind: $kind, parent: "", tile: false, get: $get, set: $set, shown: |_| true })
        };
    }
    // A plain field of the config.
    macro_rules! field {
        ($id:expr, $title:expr, $help:expr, $words:expr, $kind:expr, $($path:tt)+) => {
            add!($id, $title, $help, $words, $kind, |c| c.$($path)+.show(), |c, v| c.$($path)+.read(v))
        };
    }
    macro_rules! color {
        ($id:expr, $title:expr, $help:expr, $($path:tt)+) => {
            add!($id, $title, $help, "color colour", Kind::Color, |c| c.$($path)+.clone(), |c, v| if parse_color(v).is_some() { c.$($path)+ = v.into() })
        };
    }
    macro_rules! roblox {
        ($name:literal, $title:expr, $help:expr, $words:expr, $kind:expr) => {
            add!(concat!("roblox.", $name), $title, $help, $words, $kind,
                |c| c.setup.roblox.get($name).cloned().unwrap_or_default(), |c, v| put(&mut c.setup.roblox, $name, v))
        };
    }
    macro_rules! flag {
        ($id:expr, $flag:expr, $title:expr, $help:expr, $words:expr, $kind:expr) => {
            add!($id, $title, $help, $words, $kind, |c| flag(c, $flag), |c, v| put(&mut c.setup.flags, $flag, v))
        };
    }
    // A flag that is either set to True or not there at all, which is its default.
    macro_rules! on_off {
        ($id:expr, $flag:expr, $title:expr, $help:expr, $words:expr) => {
            add!($id, $title, $help, $words, Kind::Switch, |c| flag(c, $flag).eq_ignore_ascii_case("true").to_string(), |c, v| {
                if let Ok(on) = v.parse::<bool>() {
                    put(&mut c.setup.flags, $flag, if on { "True" } else { "" });
                }
            })
        };
    }
    macro_rules! sound {
        ($id:expr, $slot:literal, $help:expr, $words:expr) => {
            add!($id, $slot, $help, $words, Kind::Sound, |c| sound(c, $slot), |c, v| set_sound(c, $slot, v))
        };
    }
    macro_rules! button {
        ($id:expr, $title:expr, $help:expr, $words:expr, $action:ident) => {
            add!($id, $title, $help, $words, Kind::Button(Action::$action), |_| String::new(), |_, _| {})
        };
    }
    // Changes the entry that was just added.
    macro_rules! part_of { ($parent:expr) => { if let Some(i) = all.last_mut() { i.parent = $parent } }; }
    // A small one, shown side by side with others like it.
    macro_rules! chip { () => { if let Some(i) = all.last_mut() { i.tile = true } }; }
    macro_rules! shown { ($when:expr) => { if let Some(i) = all.last_mut() { i.shown = $when } }; }

    // ---- Look and sounds
    add!("cursor", "Cursor", "The mouse pointer inside Roblox. Pick a shape and make it yours, or use a picture.", "crosshair mouse pointer aim", Kind::CursorTiles,
        |c| c.setup.cursor.shape.show(), |c, v| {
            let mut shape = c.setup.cursor.shape;
            shape.read(v);
            c.setup.cursor.set_shape(shape);
        });
    // One that comes with the shape, and is only kept when the player wants another.
    macro_rules! aim {
        ($field:ident, $title:expr, $help:expr, $words:expr, $kind:expr, $when:expr) => {
            add!(concat!("cursor.", stringify!($field)), $title, $help, $words, $kind, |c| plain(c.setup.cursor.$field()), |c, v| if let Some(v) = number(v) {
                c.setup.cursor.$field = None;
                c.setup.cursor.$field = Some(v).filter(|v| *v != c.setup.cursor.$field());
            });
            part_of!("cursor"); shown!(|c| { let when: fn(CursorShape) -> bool = $when; when(c.setup.cursor.shape) });
        };
    }
    section = "Shape";
    // Two sliders for one number, because an arrow cannot get as large as the rest.
    macro_rules! size {
        ($id:expr, $help:expr, $most:expr, $hangs:expr) => {
            add!($id, "Size", $help, "cursor bigger smaller", range(4.0, $most, 1.0, Unit::Pixels), |c| {
                // Only the one in use counts as changed.
                plain(if c.setup.cursor.shape.hangs() == $hangs { c.setup.cursor.size() } else { 24.0 })
            }, |c, v| if let Some(v) = number(v) {
                c.setup.cursor.size = None;
                c.setup.cursor.size = Some(v as u32).filter(|v| *v as f32 != c.setup.cursor.size());
            });
            part_of!("cursor"); shown!(|c| c.setup.cursor.shape != CursorShape::Roblox && c.setup.cursor.shape.hangs() == $hangs);
        };
    }
    size!("cursor.size", "From one side to the other, with the outline.", 64.0, false);
    size!("cursor.arrow_size", "How tall the arrow is. Roblox's own is 23 px.", 30.0, true);
    aim!(thickness, "Thickness", "How thick the lines are.", "width bold crosshair", range(1.0, 12.0, 1.0, Unit::Pixels), CursorShape::lines);
    aim!(gap, "Gap", "How far the lines stay from the middle. 0 closes them.", "space middle crosshair", range(0.0, 20.0, 1.0, Unit::Pixels), CursorShape::has_gap);
    aim!(dot, "Middle dot", "How large the dot in the middle is. 0 removes it.", "center crosshair", range(0.0, 16.0, 1.0, Unit::Pixels), CursorShape::lines);
    aim!(turn, "Turn", "45° makes an X out of a cross.", "rotate angle crosshair", range(0.0, 90.0, 5.0, Unit::Degrees), CursorShape::turns);
    field!("cursor.round", "Round ends", "Rounds the ends of the lines and the corners.", "soft crosshair", Kind::Switch, setup.cursor.round);
    part_of!("cursor"); shown!(|c| c.setup.cursor.shape.has_ends());
    add!("cursor.on_lock", "Use it for shift lock", "Shows this cursor while shift lock is on too, unless you pick a shift lock picture.", "shiftlock crosshair", Kind::Switch, |c| c.setup.cursor.on_lock().to_string(), |c, v| if let Ok(on) = v.parse::<bool>() {
        c.setup.cursor.on_lock = None;
        c.setup.cursor.on_lock = Some(on).filter(|on| *on != c.setup.cursor.on_lock());
    });
    part_of!("cursor"); shown!(|c| c.setup.cursor.shape != CursorShape::Roblox);
    section = "Colors";
    color!("cursor.color", "Color", "The fill of the cursor.", setup.cursor.color);
    part_of!("cursor"); shown!(own_shape);
    add!("cursor.dot_color", "Dot color", "The color of the dot in the middle.", "color colour crosshair center", Kind::Color, |c| c.setup.cursor.dot_color().into(), |c, v| if parse_color(v).is_some() {
        // The same color again means it follows the rest.
        c.setup.cursor.dot_color = (v != c.setup.cursor.color).then(|| v.into());
    });
    part_of!("cursor"); shown!(|c| c.setup.cursor.shape.lines() && c.setup.cursor.dot() > 0.0);
    color!("cursor.outline", "Outline color", "A dark outline keeps a light cursor visible.", setup.cursor.outline);
    part_of!("cursor"); shown!(own_shape);
    field!("cursor.outline_width", "Outline width", "0 removes the outline.", "border", range(0.0, 8.0, 0.5, Unit::Pixels), setup.cursor.outline_width);
    part_of!("cursor"); shown!(own_shape);
    field!("cursor.glow", "Glow", "A soft light around the cursor, in its color.", "neon shine", range(0.0, 1.0, 0.05, Unit::Percent), setup.cursor.glow);
    part_of!("cursor"); shown!(own_shape);
    field!("cursor.opacity", "Opacity", "Lower lets the game show through the cursor.", "transparent see-through", range(0.05, 1.0, 0.05, Unit::Percent), setup.cursor.opacity);
    part_of!("cursor"); shown!(|c| c.setup.cursor.shape != CursorShape::Roblox);
    field!("cursor.image", "Cursor picture", "A square picture works best. The middle of the picture is the point that clicks.", "custom image png", Kind::File(PICTURES), setup.cursor.image);
    part_of!("cursor"); shown!(|c| c.setup.cursor.shape == CursorShape::Image);
    section = "Other pictures";
    field!("lock_cursor", "Shift lock picture", "What appears in the middle of the screen while shift lock is on.", "shiftlock mouse locked crosshair", Kind::File(PICTURES), setup.lock_cursor);
    field!("text_cursor", "Text cursor picture", "What the mouse turns into over a text box.", "ibeam typing", Kind::File(PICTURES), setup.text_cursor);

    page = Page::App;
    section = "Look";
    add!("app_look", "Look of the Roblox app", "Changes the icons, the logo, the title bar and the screen while a game loads, all at once. You can change each of them below.", "theme style custom ui skin roblox app", Kind::AppTiles,
        |c| c.setup.app_look.clone(), |c, v| {
            let saved = c.keep_loading.then(|| std::mem::take(&mut c.setup.loading));
            theme::apply(&mut c.setup, v);
            if let Some(loading) = saved {
                c.setup.loading = loading;
            }
        });
    field!("keep_loading", "Keep my loading screen", "Keep your game loading screen when switching app looks.", "lock loading theme style", Kind::Switch, keep_loading);
    field!("logo", "Logo", "The name at the top of the app, the icon of the window, and the Roblox sign, which is also the menu button in games.", "brand name wordmark tilt", Kind::Choice(&[("Roblox", "Roblox"), ("Fastrap", "Fastrap"), ("Hidden", "No name")]), setup.logo);
    section = "Icons";
    field!("icon_set", "Icons", "In the Roblox app, its menus and the top bar in games. A few that only Roblox has keep their shape.", "icon pack custom pixel sticker solar", Kind::IconTiles, setup.icons.set);
    field!("icons", "Icon colors", "Every icon can have one color, or all of them many.", "recolor tint theme rainbow gradient logo grayscale", Kind::Choice(&[("Roblox", "Roblox's own"), ("Monochrome", "Monochrome"), ("One", "One color"), ("Mix", "Mix of two"), ("Rainbow", "Rainbow")]), setup.icons.paint);
    color!("icons.color", "Icon color", "The voice chat microphone gets it too.", setup.icons.color);
    part_of!("icons"); shown!(|c| matches!(c.setup.icons.paint, Paint::One | Paint::Mix));
    color!("icons.second", "Second color", "Every icon gets a color somewhere between the two.", setup.icons.second);
    part_of!("icons"); shown!(|c| c.setup.icons.paint == Paint::Mix);
    field!("icons.selects", "Another color for selected icons", "Such as the page that is open in the Roblox app.", "active highlight", Kind::Switch, setup.icons.selects);
    part_of!("icons"); shown!(|c| c.setup.icons.paint != Paint::Monochrome);
    color!("icons.selected", "Selected icons", "", setup.icons.selected);
    part_of!("icons"); shown!(|c| c.setup.icons.paint != Paint::Monochrome && c.setup.icons.selects);
    field!("icons.style", "Icon style", "Roblox draws its icons as outlines and fills the selected one.", "filled outline bold", Kind::Choice(&[("Roblox", "Roblox's own"), ("Outlined", "Outlined"), ("Solid", "Solid"), ("TwoTone", "Two-tone")]), setup.icons.style);
    part_of!("icon_set"); shown!(|c| c.setup.icons.set != Set::Sticker);
    section = "Color over the app";
    field!("wash", "Lay a color over the app", "A soft color from top to bottom over Roblox's menus, but not over games. Roblox's own black or white stays below it.", "tint gradient background glow theme", Kind::Switch, setup.wash.on);
    color!("wash.top", "Top color", "", setup.wash.top);
    part_of!("wash"); shown!(|c| c.setup.wash.on);
    color!("wash.bottom", "Bottom color", "", setup.wash.bottom);
    part_of!("wash"); shown!(|c| c.setup.wash.on);
    field!("wash.strength", "Strength", "Lower keeps pictures closer to their real colors.", "opacity", range(0.04, 0.4, 0.02, Unit::Percent), setup.wash.strength);
    part_of!("wash"); shown!(|c| c.setup.wash.on);
    field!("wash.breathes", "Slowly grow and fade", "", "animation animate breathing", Kind::Switch, setup.wash.breathes);
    part_of!("wash"); shown!(|c| c.setup.wash.on);
    section = "Window";
    field!("window_title", "Window title", "The name in Roblox's title bar and on the taskbar.", "rename", Kind::Text { hint: "Roblox" }, setup.window_title);
    field!("window_icon", "Window icon", "The picture on the taskbar while Roblox runs.", "logo", Kind::File(&["png", "jpg", "jpeg", "ico", "exe"]), setup.window_icon);
    field!("title_bar", "Color the title bar", "In games, while Roblox is not in fullscreen. The Roblox app draws a bar of its own. Needs Windows 11.", "caption titlebar window theme", Kind::Switch, setup.title_bar);
    shown!(|c| !c.setup.borderless);
    macro_rules! bar {
        ($id:expr, $title:expr, $part:ident) => {
            color!($id, $title, "", setup.$part);
            part_of!("title_bar"); shown!(|c| c.setup.title_bar && !c.setup.borderless);
        };
    }
    bar!("title_bar.color", "Title bar", title_color);
    bar!("title_bar.text", "Title text", title_text);
    bar!("title_bar.border", "Window border", title_border);
    field!("corners", "Window corners", "Needs Windows 11.", "round square rounded", Kind::Choice(&[("", "Auto"), ("square", "Square"), ("small", "Small"), ("round", "Round")]), setup.corners);
    shown!(|c| !c.setup.borderless);
    section = "Menus";
    field!("start_page", "Roblox opens on", "The page you see after Start Roblox.", "home avatar friends marketplace chat first page", Kind::Choice(&[("", "Home"), ("avatar", "Avatar"), ("friends", "Friends"), ("catalog", "Marketplace"), ("chat", "Chat")]), setup.start_page);
    field!("app_theme", "Roblox app theme", "The colors of Roblox's own menus.", "dark light mode", Kind::Choice(&[("", "Auto"), ("dark", "Dark"), ("light", "Light")]), setup.app_theme);
    roblox!("PreferredTransparency", "Menu background", "How solid the background of Roblox's menus is.", "transparency opacity", leave(0.0, 1.0, 0.05, Unit::Percent));
    roblox!("PeoplePageLayout", "People in the menu", "How the menu you open with Esc shows the players.", "players list tiles grid escape", Kind::Choice(&[("", "Auto"), ("0", "Tiles"), ("1", "List")]));
    roblox!("ReducedMotion", "Reduce motion", "Fewer moving effects in Roblox's menus.", "accessibility animation", Kind::Maybe);
    roblox!("UiNavigationKeyBindEnabled", "Keyboard menu navigation", "Whether the \\ key moves the selection to on-screen buttons.", "ui navigation backslash", Kind::Maybe);
    section = "On the screen in a game";
    roblox!("ChatVisible", "Show chat", "Whether the chat starts open.", "", Kind::Maybe);
    roblox!("PlayerListVisible", "Show the player list", "Whether the leaderboard starts open.", "leaderboard", Kind::Maybe);
    roblox!("PlayerNamesEnabled", "Show player names", "The names above characters.", "nametags", Kind::Maybe);
    roblox!("PerformanceStatsVisible", "Show performance stats", "The bar with memory, processor and ping.", "fps counter", Kind::Maybe);

    page = Page::Loading;
    section = "Style";
    add!("loading", "Game loading screen", "What covers Roblox while it joins a game. It needs Activity to be on.", "custom loading ui joining game animation", Kind::LoadingTiles,
        |c| c.setup.loading.name.clone(), |c, v| if let Some(loading) = Loading::preset(v) { c.setup.loading = loading });
    button!("loading.test", "Try it", "Shows it for a few seconds, without starting Roblox.", "preview test", TestLoading);
    shown!(|c| c.setup.loading.on());
    macro_rules! loading {
        ($id:expr, $title:expr, $help:expr, $words:expr, $kind:expr, $part:ident) => {
            field!($id, $title, $help, $words, $kind, setup.loading.$part);
            part_of!("loading"); shown!(|c| c.setup.loading.on());
        };
        (color $id:expr, $title:expr, $help:expr, $part:ident) => {
            color!($id, $title, $help, setup.loading.$part);
            part_of!("loading"); shown!(|c| c.setup.loading.on());
        };
    }
    section = "Background";
    loading!("loading.art", "Picture", "", "background wallpaper art", Kind::Choice(&[("Fold", "Game scene"), ("Planes", "Paper planes"), ("Panes", "Glass panes"), ("Waves", "Glass waves"), ("City", "Pixel city"), ("Mountains", "Pixel mountains"), ("Game", "The game's own"), ("Own", "Your own"), ("None", "None")]), art);
    loading!("loading.picture", "Your own picture", "Fills the screen, cut where it does not fit.", "background wallpaper image", Kind::File(PICTURES), picture);
    shown!(|c| c.setup.loading.on() && c.setup.loading.art == Art::Own);
    loading!("loading.dim", "Darken the picture", "Towards the background color, so that the words are easier to read.", "shade opacity", range(0.0, 0.9, 0.05, Unit::Percent), dim);
    shown!(|c| c.setup.loading.on() && c.setup.loading.art != Art::None);
    section = "Layout";
    loading!("loading.layout", "Place", "", "position corner center card", Kind::Choice(&[("Corner", "Bottom left"), ("Center", "Center")]), layout);
    loading!("loading.bar", "Progress bar", "", "loading bar blocks", Kind::Choice(&[("Line", "Line"), ("Round", "Round"), ("Blocks", "Blocks"), ("None", "None")]), bar);
    loading!("loading.font", "Font", "", "typeface text", Kind::Choice(&loading::FONTS), font);
    loading!("loading.motion", "Animation", "", "animation animate reduce motion", Kind::Choice(&[("Smooth", "Smooth"), ("Quiet", "Only fades"), ("None", "None")]), motion);
    loading!("loading.stay", "Stay after joining", "Roblox does not say when a game has finished loading, so it goes this long after the server has answered.", "duration time seconds longer", range(0.0, 15.0, 0.5, Unit::Seconds), stay);
    section = "Shown";
    macro_rules! part {
        ($id:expr, $title:expr, $help:expr, $part:ident) => {
            loading!($id, $title, $help, "show hide", Kind::Switch, $part);
            chip!();
        };
    }
    part!("loading.thumbnail", "Game picture", "The thumbnail of the game you join.", show_picture);
    part!("loading.gray", "Black and white picture", "Takes the colors out of the picture of the game.", gray);
    shown!(|c| c.setup.loading.needs_cover());
    part!("loading.server", "Server location", "The city the server is in.", show_server);
    part!("loading.time", "Your time in the game", "Counted by Fastrap since it was installed.", show_time);
    part!("loading.status", "What is happening", "", show_status);
    part!("loading.logo", "Fastrap's sign", "", show_logo);
    section = "Colors";
    loading!(color "loading.text", "Name", "", text);
    loading!(color "loading.muted", "Other text", "", muted);
    loading!(color "loading.accent", "Bar", "", accent);
    loading!(color "loading.second", "End of the bar", "The bar goes from one color to the other.", second);
    loading!(color "loading.background", "Background", "", background);

    page = Page::Sky;
    section = "Sky";
    add!("sky", "Sky", "Replaces Roblox's default sky. Games that bring their own sky keep it.", "skybox background", Kind::SkyTiles,
        |c| c.setup.sky.name.clone(), |c, v| if let Some(sky) = Sky::preset(v) { c.setup.sky = sky });
    macro_rules! sky_color {
        ($id:expr, $title:expr, $help:expr, $part:ident) => {
            add!($id, $title, $help, "color colour sky", Kind::Color, |c| c.setup.sky.$part.clone(), |c, v| {
                if parse_color(v).is_some() && c.setup.sky.$part != v {
                    c.setup.sky.$part = v.into();
                    c.setup.sky.name = OWN.into();
                }
            });
            part_of!("sky"); shown!(|c| c.setup.sky.folder.is_none());
        };
    }
    section = "Mix your own";
    sky_color!("sky.top", "Sky top", "The color straight above you.", top);
    sky_color!("sky.middle", "Sky middle", "The color halfway up.", middle);
    sky_color!("sky.bottom", "Horizon", "The color where the sky meets the ground.", bottom);
    add!("sky.stars", "Stars", "How many stars are drawn. 0% draws none.", "night", range(0.0, 1.0, 0.05, Unit::Percent), |c| c.setup.sky.stars.show(), |c, v| {
        let before = c.setup.sky.stars;
        c.setup.sky.stars.read(v);
        if c.setup.sky.stars != before {
            c.setup.sky.name = OWN.into();
        }
    });
    part_of!("sky"); shown!(|c| c.setup.sky.folder.is_none());
    add!("sky.folder", "Your own sky pictures", "A folder with the six files of a Roblox sky, named sky512_ft, bk, lf, rt, up and dn, as .tex or .dds textures.", "skybox custom textures", Kind::SkyFolder,
        |c| c.setup.sky.folder.show(), |c, v| {
            c.setup.sky.folder.read(v);
            if c.setup.sky.folder.is_some() {
                c.setup.sky.name = OWN.into();
            }
        });
    part_of!("sky");
    section = "Sun and moon";
    field!("sun", "Sun picture", "Shown in games that use Roblox's default sun.", "sky", Kind::File(PICTURES), setup.sun);
    field!("moon", "Moon picture", "Shown in games that use Roblox's default moon.", "sky night", Kind::File(PICTURES), setup.moon);

    page = Page::Fonts;
    section = "Font";
    field!("font", "Font", "Used for chat, menus and names. Games that bring their own font keep it.", "text typeface ttf otf custom", Kind::FontTiles, setup.font);
    section = "Text and emoji";
    field!("emoji", "Emoji", "Roblox's emoji, or those of another font.", "smiley twemoji catmoji", Kind::Choice(&[("", "Roblox's own"), ("windows", "Windows"), ("file", "Your own font")]), setup.emoji);
    if let Some(i) = all.last_mut() {
        // "file" only opens the picker; it is not a font.
        i.set = |c, v| if v != "file" { c.setup.emoji.read(v) };
    }
    roblox!("PreferredTextSize", "Text size", "Larger text in Roblox's menus and in games that support it.", "font size bigger accessibility", Kind::Choice(&[("", "Auto"), ("1", "Medium"), ("2", "Large"), ("3", "Larger"), ("4", "Largest")]));

    page = Page::Sounds;
    section = "Sounds";
    sound!("sound.death", "Death", "Played when a character dies. The classic oof is still in Roblox's files.", "die oof ouch sound");
    sound!("sound.steps", "Footsteps", "Played while walking.", "walking running sound");
    sound!("sound.jump", "Jump", "Played when jumping.", "sound");
    sound!("sound.land", "Landing", "Played when landing after a jump.", "fall sound");
    sound!("sound.fall", "Falling", "Played while falling.", "wind sound");
    sound!("sound.swim", "Swimming", "Played while swimming.", "water sound");
    sound!("sound.splash", "Splash", "Played when falling into water.", "water sound");
    sound!("sound.explosion", "Explosion", "Played by Roblox's built-in explosion.", "boom sound");
    sound!("sound.get_up", "Getting up", "Played when a character gets back on its feet.", "stand sound");
    sound!("sound.slider", "Volume slider", "Played when you move the volume in Roblox's menu.", "click menu sound");

    section = "Volume";
    roblox!("MasterVolume", "Volume", "The volume in Roblox's own menu.", "loud quiet sound", leave(0.0, 1.0, 0.05, Unit::Percent));
    roblox!("VoiceChatVolume", "Voice chat volume", "How loud other players' voices are.", "mic", leave(0.0, 1.0, 0.05, Unit::Percent));
    roblox!("PartyVoiceVolume", "Party voice volume", "How loud the voices in your party are.", "mic friends", leave(0.0, 1.0, 0.05, Unit::Percent));

    page = Page::Mods;
    section = "Mod packs";
    add!("mods", "Mod packs", "Folders of files laid over Roblox. Drag to change the order: a pack further down wins when two change the same file.", "modifications textures custom files", Kind::Mods,
        |c| list(&c.setup.mods), |c, v| set_list::<ModChoice>(&mut c.setup.mods, v));
    button!("mods.add", "Add a mod pack", "Takes a folder or a .zip laid out like the Roblox folder.", "import zip", AddMod);
    button!("mods.folder", "Open the mods folder", "Every pack is a folder here. You can change files by hand.", "modifications", OpenModsFolder);
    section = "Single files";
    field!("avatar_place", "Avatar editor room", "A .rbxl place shown behind your avatar in the Roblox app. Bring your own file, such as a copy of the old room.", "old avatar editor background", Kind::File(&["rbxl"]), setup.avatar_place);

    // ---- Graphics
    page = Page::Quality;
    section = "FPS and quality";
    add!("roblox.FramerateCap", "FPS limit", "The most frames Roblox draws each second. Above your screen's refresh rate the mouse can still feel smoother, at the cost of heat.", "fps unlocker limit framerate 144 240 320 600 boost", leave(30.0, 1000.0, 1.0, Unit::Fps),
        |c| c.setup.roblox.get("FramerateCap").cloned().unwrap_or_default(), |c, v| {
            c.before_fps = None;
            put(&mut c.setup.roblox, "FramerateCap", v);
        });
    field!("cpu_trial", "CPU core test", "Tests core choices for this PC. Keeps a change only if FPS or smoothness improves twice. Needs FPS access and at least four cores with a different thread choice.", "cpu processor performance cores fps stutter scheduling smt hybrid quad laptop ryzen intel", Kind::Switch, setup.cpu_trial);
    shown!(ON_WHEN_FOLLOWING);
    roblox!("SavedQualityLevel", "Graphics level", "The slider from Roblox's own menu. Lower levels run faster.", "quality performance", Kind::Choice(&[("", "Auto"), ("0", "Roblox's automatic mode"), ("1", "1"), ("2", "2"), ("3", "3"), ("4", "4"), ("5", "5"), ("6", "6"), ("7", "7"), ("8", "8"), ("9", "9"), ("10", "10")]));
    roblox!("GraphicsOptimizationMode", "When your PC is slow, keep", "What Roblox protects when your PC cannot keep up.", "optimization performance quality balanced", Kind::Choice(&[("", "Auto"), ("0", "Frames"), ("1", "Balance"), ("2", "Looks")]));
    flag!("frm", FRM, "Force a quality level", "Fixes the detail level from 1 to 21, whatever the graphics level says. This lets you see far with low effects, or the other way round.", "frm render distance override", leave(1.0, 21.0, 1.0, Unit::None));
    flag!("msaa", MSAA, "Smooth edges", "Anti-aliasing. 4x looks smoothest and costs the most.", "anti-aliasing msaa jagged", Kind::Choice(&[("", "Auto"), ("1", "Off"), ("2", "2x"), ("4", "4x")]));
    add!("texture", "Texture quality", "How sharp surfaces are. Lower needs less graphics memory.", "blurry vram", Kind::Choice(LOW_TO_HIGH),
        |c| if flag(c, TEXTURE_ON).eq_ignore_ascii_case("true") { flag(c, TEXTURE) } else { String::new() },
        set_texture);
    add!("mesh_detail", "Keep detail on far objects", "How far away built shapes keep their full detail. Higher looks better and runs slower.", "lod mesh distance csg", leave(0.0, 1000.0, 50.0, Unit::Studs),
        |c| flag(c, LODS[0]), |c, v| {
            // Each lower level of detail starts one step further away.
            let base = number(v);
            for (i, name) in LODS.into_iter().enumerate() {
                put(&mut c.setup.flags, name, &base.map(|b| plain((b * (i + 1) as f32).round())).unwrap_or_default());
            }
        });

    section = "Graphics card";
    field!("renderer_test", "Renderer test", "Launch the same game directly and play for at least a minute each time. Compares Direct3D 11 and Vulkan up to twice each without changing graphics quality.", "gpu rendering benchmark dx11 d3d11 vulkan graphics fps performance compare", Kind::Switch, renderer_test);
    shown!(|c| c.renderer_test || crate::renderer::available(c));
    add!("renderer", "Renderer", "How Roblox talks to your graphics card. Try another one if you see glitches or stutter.", "vulkan directx d3d11 opengl rendering mode",
        Kind::Choice(&[("", "Auto"), ("d3d11", "Direct3D 11"), ("vulkan", "Vulkan"), ("opengl", "OpenGL")]),
        |c| RENDERERS.iter().find(|(_, f)| flag(c, f).eq_ignore_ascii_case("true")).map(|(v, _)| v.to_string()).unwrap_or_default(),
        set_renderer);
    field!("gpu", "Which graphics card", "On laptops with two graphics cards, picks the one Windows gives Roblox.", "gpu nvidia integrated laptop", Kind::Choice(&[("", "Windows decides"), ("saving", "Power saving"), ("fast", "Fastest")]), setup.gpu);
    field!("priority", "Priority", "Adaptive raises Roblox to Above normal when the processor stays busy. It returns to Normal when the load drops or you switch away.", "cpu process fps adaptive", Kind::Choice(&[("", "Normal"), ("adaptive", "Adaptive"), ("above", "Above normal"), ("high", "High")]), setup.priority);

    section = "Grass and lighting";
    add!("grass", "Grass distance", "How far away terrain grass is drawn. 0 removes it.", "terrain", leave(0.0, 1000.0, 10.0, Unit::Studs), |c| flag(c, GRASS_MAX), |c, v| {
        put(&mut c.setup.flags, GRASS_MAX, v);
        put(&mut c.setup.flags, GRASS_MIN, v);
    });
    flag!("grass_motion", GRASS_MOVE, "Grass movement", "How much grass sways while \"Reduce motion\" is on. 0 keeps it still.", "wind terrain", leave(0.0, 100.0, 5.0, Unit::None));
    on_off!("sky_gray", SKY_GRAY, "Plain gray sky", "Replaces every sky with flat gray, also in games that bring their own.", "remove skybox");
    on_off!("voxels", VOXELS, "Freeze lighting updates", "Stops older voxel lighting from updating. Faster, but shadows no longer follow changes.", "shadows lights voxelizer");

    page = Page::Window;
    section = "How it opens";
    roblox!("Fullscreen", "Start in fullscreen", "Whether Roblox opens in fullscreen.", "", Kind::Maybe);
    roblox!("StartMaximized", "Start maximized", "Whether the window fills the desktop when Roblox opens.", "", Kind::Maybe);
    field!("borderless", "Borderless window", "Fills the screen without a title bar, so switching to other windows is instant.", "fullscreen fake alt tab", Kind::Switch, setup.borderless);
    field!("window_size", "Window size", "The size Roblox opens at, such as 1600x900. Leave it empty to keep Roblox's own.", "resolution", Kind::Text { hint: "1600x900" }, setup.window_size);
    shown!(|c| !c.setup.borderless);
    field!("monitor", "Open on screen", "Which screen Roblox opens on.", "monitor display second", Kind::Choice(&[("0", "Windows decides"), ("1", "Screen 1"), ("2", "Screen 2"), ("3", "Screen 3"), ("4", "Screen 4"), ("5", "Screen 5"), ("6", "Screen 6")]), setup.monitor);
    section = "Display";
    field!("no_fullscreen_optimizations", "Turn off fullscreen optimizations", "A Windows feature that can add input delay on some PCs.", "latency input lag fso", Kind::Switch, setup.no_fullscreen_optimizations);
    on_off!("dpi", DPI, "Ignore display scaling", "Draws at your screen's full resolution when Windows is set to 125% or more. Sharper, but slower.", "dpi blurry resolution");
    // ---- FastFlags
    page = Page::Flags;
    section = "FastFlags";
    field!("flags_on", "Use FastFlags", "Turn this off to start Roblox without any of your flags, without losing them.", "allow fast flags ffl manager", Kind::Switch, setup.flags_on);
    add!("flags", "Your flags", "Choose a value to save it for the next launch. Roblox allows these flags, but the effect can vary by game, device and client version.", "fast flags fflag list picker json editor paste", Kind::Flags, other_flags, set_other_flags);

    // ---- Controls
    page = Page::Controls;
    section = "Mouse and camera";
    roblox!("MouseSensitivity", "Mouse sensitivity", "The camera speed in Roblox's own menu.", "aim camera", leave(0.05, 4.0, 0.01, Unit::Times));
    roblox!("ControlMode", "Shift lock", "Whether Shift locks the mouse in games that allow it.", "mouse lock switch", Kind::Choice(&[("", "Auto"), ("1", "On"), ("0", "Off")]));
    roblox!("ComputerCameraMovementMode", "Camera", "How the camera follows you.", "follow classic orbital toggle", Kind::Choice(&[("", "Auto"), ("0", "Roblox's default"), ("1", "Classic"), ("2", "Follow"), ("3", "Orbital"), ("4", "Toggle")]));
    roblox!("ComputerMovementMode", "Movement", "Walk with the keyboard or by clicking the ground.", "click to move", Kind::Choice(&[("", "Auto"), ("0", "Roblox's default"), ("1", "Keyboard"), ("2", "Click to move")]));
    roblox!("CameraYInverted", "Invert the camera", "Moving up looks down.", "y axis", Kind::Maybe);
    section = "Controller";
    roblox!("GamepadCameraSensitivity", "Controller sensitivity", "The camera speed with a controller.", "gamepad stick", leave(0.05, 4.0, 0.05, Unit::Times));
    roblox!("HapticStrength", "Vibration", "How strongly a controller shakes.", "rumble haptic gamepad", leave(0.0, 1.0, 0.05, Unit::Percent));
    section = "VR";
    roblox!("VREnabled", "VR", "Whether Roblox uses a headset when one is connected.", "headset virtual reality", Kind::Maybe);
    roblox!("VignetteEnabled", "VR vignette", "Darkens the edges while moving in VR.", "comfort", Kind::Maybe);

    section = "Roblox's settings file";
    field!("lock_roblox", "Stop Roblox changing these back", "Makes Roblox's settings file read-only. Changes you make in Roblox's own menu are then forgotten when it closes.", "read only lock global basic settings", Kind::Switch, setup.lock_roblox);

    // ---- Launch
    page = Page::Starting;
    section = "Opening games";
    field!("handle_links", "Use Fastrap for Play on roblox.com", "Play on roblox.com starts Roblox through Fastrap. Turning this off gives the links back to whatever had them.", "browser protocol default launcher register", Kind::Switch, handle_links);
    field!("browser_login", "Sign in through your browser", "A game you start from Fastrap opens on roblox.com first. Press Play there, and Roblox is signed in with your browser's account. Fastrap never sees your login.", "auto login account session website cookie", Kind::Choice(&[("signed_out", "When signed out"), ("always", "Always"), ("never", "Never")]), browser_login);
    shown!(|c| c.handle_links);
    field!("ask_before_second", "Ask before leaving a game", "Warns you when opening another game would close the one you are in.", "confirm multiple instance", Kind::Switch, ask_before_second);
    field!("after_start", "After pressing Start Roblox", "What this window does.", "close minimize", Kind::Choice(&[("stay", "Stay open"), ("minimize", "Minimize"), ("close", "Close")]), after_start);
    field!("force_language", "Use the website's language", "Starts Roblox in the language of roblox.com, also when Roblox does not officially support it.", "locale translation unsupported", Kind::Switch, setup.force_language);
    field!("background_app", "Keep Roblox in the background", "Whether Roblox starts with Windows and stays in the tray.", "startup tray autostart", Kind::Maybe, setup.background_app);

    section = "Shortcuts";
    button!("shortcut.desktop", "Put Fastrap on the desktop", "Opens these settings.", "icon", ShortcutDesktop);
    button!("shortcut.start", "Put Fastrap in the Start menu", "Opens these settings.", "icon", ShortcutStartMenu);
    button!("shortcut.roblox", "Make a Roblox shortcut", "Starts the Roblox app through Fastrap, from the desktop.", "icon player", ShortcutRoblox);
    button!("shortcut.game", "Make a shortcut to a game", "Paste a game's link and get an icon on the desktop that opens it straight away.", "icon place private server", ShortcutGame);
    button!("shortcut.icons", "Save Fastrap's icons", "Writes the icons as .ico files, to use on your own shortcuts.", "extract", ExtractIcons);

    section = "Open with Roblox";
    add!("apps", "Open with Roblox", "Programs that start with Roblox, and can close with it.", "custom integrations launch extra autorun", Kind::Apps,
        |c| list(&c.setup.apps), |c, v| set_list::<HelperApp>(&mut c.setup.apps, v));

    page = Page::Screen;
    section = "Launch screen";
    add!("screen", "Launch screen", "What you see while Roblox starts. Pick a style, then change any part of it below.", "bootstrapper theme loading splash style", Kind::ScreenTiles,
        |c| c.setup.screen.name.clone(),
        |c, v| if let Some(s) = c.saved_screens.iter().find(|s| s.name == v).cloned().or_else(|| Screen::preset(v)) { c.setup.screen = s });
    macro_rules! part {
        ($id:expr, $title:expr, $help:expr, $words:expr, $kind:expr, $part:ident) => {
            field!($id, $title, $help, $words, $kind, setup.screen.$part);
            part_of!("screen");
        };
        (color $id:expr, $title:expr, $help:expr, $part:ident) => {
            color!($id, $title, $help, setup.screen.$part);
            part_of!("screen");
        };
    }
    button!("screen.test", "Try it", "Shows the launch screen for a few seconds without starting Roblox.", "test preview", TestScreen);
    button!("screen.save", "Save as your own style", "Adds the launch screen as it is now to the styles above.", "theme preset", SaveScreen);
    section = "Size and place";
    part!("screen.shape", "Shape", "The layout of the launch screen.", "layout", Kind::Choice(&[("Card", "Card"), ("Strip", "Strip"), ("Poster", "Poster"), ("Full", "Whole screen")]), shape);
    part!("screen.place", "Place", "Where it appears.", "position corner", Kind::Choice(&PLACES), place);
    shown!(|c| c.setup.screen.shape != Shape::Full);
    part!("screen.size", "Size", "How large it is.", "scale", range(0.6, 2.0, 0.05, Unit::Percent), size);
    part!("screen.radius", "Corner radius", "0 makes square corners.", "round", range(0.0, 40.0, 1.0, Unit::Pixels), radius);
    shown!(|c| c.setup.screen.shape != Shape::Full);
    part!("screen.border", "Border", "A thin line around the launch screen.", "outline", Kind::Switch, border);
    section = "Colors and picture";
    part!(color "screen.background", "Background", "", background);
    part!(color "screen.text", "Text color", "", text);
    part!(color "screen.muted", "Quiet text color", "Used for the status line.", muted);
    part!(color "screen.bar", "Progress color", "", bar);
    part!(color "screen.track", "Empty bar color", "", track);
    part!("screen.picture", "Background picture", "Fills the launch screen behind the text.", "image wallpaper", Kind::File(PICTURES), picture);
    part!("screen.dim", "Darken the picture", "Keeps the text readable on a busy picture.", "brightness", range(0.0, 1.0, 0.05, Unit::Percent), dim);
    shown!(|c| c.setup.screen.picture.is_some());

    section = "When it shows";
    part!("screen.only_downloads", "Only when downloading", "Skips the launch screen when Roblox is already up to date.", "hide quiet", Kind::Switch, only_downloads);
    part!("screen.on_top", "Keep it above other windows", "", "topmost", Kind::Switch, on_top);
    section = "What it shows";
    part!("screen.show_title", "Text", "", "title", Kind::Switch, show_title);
    chip!();
    part!("screen.show_status", "What is happening", "The line under the text, such as \"Downloading\".", "status", Kind::Switch, show_status);
    chip!();
    part!("screen.show_percent", "Percentage", "Only appears while something is being downloaded.", "progress", Kind::Switch, show_percent);
    chip!();
    part!("screen.show_cancel", "Cancel button", "", "stop", Kind::Switch, show_cancel);
    chip!();
    part!("screen.show_logo", "Logo", "", "icon", Kind::Switch, show_logo);
    chip!();
    part!("screen.title", "What the text says", "Write {game} where the game's name should go.", "title message", Kind::Text { hint: "Starting Roblox" }, title);
    part!("screen.logo", "Logo picture", "Your own picture instead of Fastrap's.", "icon image", Kind::File(PICTURES), logo);
    shown!(|c| c.setup.screen.show_logo);
    part!("screen.progress", "Progress", "How progress is drawn.", "bar ring spinner", Kind::Choice(&[("Bar", "Bar"), ("Edge", "Edge"), ("Ring", "Ring"), ("Dots", "Dots"), ("None", "None")]), progress);
    part!("screen.font", "Launch screen font", "Any font installed in Windows.", "typeface", Kind::WindowsFont, font);
    page = Page::Version;
    section = "Updates";
    field!("update_roblox", "Keep Roblox up to date", "Downloads new versions before starting. When off, Fastrap keeps the version you have for as long as Roblox accepts it.", "auto update upgrade", Kind::Switch, update_roblox);
    field!("update_ahead", "Get new versions ahead of time", "Downloads a new Roblox version while Fastrap or Roblox is open, but not during a game, so starting a game does not have to wait for it.", "background download preload faster", Kind::Switch, update_ahead);
    shown!(|c| c.update_roblox);
    button!("version.check", "Check for a new version", "", "update", CheckRobloxUpdate);
    field!("channel", "Channel", "Keep production unless you know you need another. Test channels can be broken.", "deployment live zflag", Kind::Text { hint: "production" }, channel);
    if let Some(i) = all.last_mut() {
        i.set = |c, v| c.channel = if v.trim().is_empty() { "production".into() } else { v.trim().into() };
    }
    field!("channel_links", "When the website asks for another channel", "Roblox sometimes sends people to a test channel through the Play button.", "switch", Kind::Choice(&[("ignore", "Stay on mine"), ("ask", "Ask me"), ("follow", "Switch")]), channel_links);
    section = "Files";
    button!("version.reinstall", "Reinstall Roblox", "Downloads every file again. Your settings and mod packs stay.", "force repair fix broken", ReinstallRoblox);
    button!("version.folder", "Open Roblox's folder", "Mod packs belong in the mods folder instead: this one is replaced on every update.", "location directory", OpenRobloxFolder);
    button!("version.compatibility", "Windows' compatibility options", "Opens the properties of Roblox's program.", "administrator properties", CompatibilityWindow);
    section = "Cleaning up";
    field!("clean_after", "Delete old files after", "Runs quietly after Roblox has closed.", "cleaner storage space", Kind::Choice(&[("0", "Never"), ("1", "1 day"), ("7", "1 week"), ("14", "2 weeks"), ("30", "1 month"), ("60", "2 months")]), clean_after);
    field!("clean_roblox_logs", "Delete Roblox's logs", "", "cleaner", Kind::Switch, clean_roblox_logs);
    field!("clean_roblox_cache", "Delete Roblox's download cache", "Games load a little slower the first time after this.", "cleaner http", Kind::Switch, clean_roblox_cache);
    field!("clean_own_logs", "Delete Fastrap's cache", "Icons and drawn skies. They are made again when needed.", "cleaner", Kind::Switch, clean_own_logs);
    button!("clean.now", "Clean up now", "Deletes the kinds of files chosen above, whatever their age.", "cleaner", CleanNow);

    // ---- Overlay
    page = Page::Shows;
    section = "What it shows";
    field!("hud_on", "Show the overlay", "FPS, ping and where the server is, drawn over the game. Windows counts the frames and Fastrap only draws a window on top, so nothing touches Roblox.", "fps counter hud stats performance", Kind::Switch, hud_on);
    shown!(ON_WHEN_FOLLOWING);
    field!("hud_mode", "Overlay mode", "High FPS uses On demand by default. Press the overlay key for a six-second snapshot taken before the overlay appears. Second screen keeps stats live.", "fps performance monitor display stats hotkey f8 snapshot", Kind::Choice(&[("Profile", "Follow profile"), ("Game", "Over the game"), ("Second", "Second screen"), ("Snapshot", "On demand")]), hud_mode);
    shown!(WITH_HUD);
    button!("hud.allow", "Allow frame counting", "Windows only lets some accounts count the frames of other programs. This asks for an administrator once, then takes effect the next time you sign in to Windows.", "fps permission administrator", AllowFrames);
    shown!(WITH_HUD);
    macro_rules! hud {
        ($id:expr, $title:expr, $help:expr, $words:expr, $kind:expr, $part:ident) => {
            field!($id, $title, $help, $words, $kind, hud.$part);
            part_of!("hud");
        };
        (color $id:expr, $title:expr, $help:expr, $part:ident) => {
            color!($id, $title, $help, hud.$part);
            part_of!("hud");
        };
    }
    macro_rules! tick {
        ($id:expr, $title:expr, $help:expr, $words:expr, $part:ident) => {
            hud!($id, $title, $help, $words, Kind::Switch, $part);
            chip!();
        };
    }
    section = "On the overlay";
    tick!("hud.fps", "FPS", "How many frames Roblox drew in the last second.", "frames per second counter", fps);
    tick!("hud.graph", "Frame graph", "A line of how long the slowest frames took. Peaks are the stutters you feel.", "chart frametime stutter", graph);
    tick!("hud.low", "1% low", "FPS during the slowest hundredth of the frames. Close to the FPS means it runs smoothly.", "worst stutter", low);
    tick!("hud.frame_time", "Frame time", "How many milliseconds one frame takes.", "frametime latency", frame_time);
    tick!("hud.ping", "Ping", "The time to Roblox's data center and back. Roblox's own number adds the game's work on top.", "latency lag ms", ping);
    tick!("hud.loss", "Lost pings", "The share of pings that did not come back in the last minute. Anything above 0 can feel like rubber-banding.", "packet loss lag", loss);
    tick!("hud.played", "Time played", "Since you joined the game.", "session timer", played);
    tick!("hud.server_age", "Server age", "How long the server has been running. Old servers can be slower.", "uptime", server_age);
    tick!("hud.clock", "Clock", "The time on this PC.", "time", clock);
    tick!("hud.cpu", "Processor", "How busy the whole PC's processor is.", "cpu usage", cpu);
    tick!("hud.memory", "Memory", "How much memory Roblox uses.", "ram usage", memory);
    add!("hud.order", "What comes first", "Drag to change the order.", "arrange sort move lines", Kind::Order, |c| c.hud.order.clone(), |c, v| c.hud.set_order(v));
    part_of!("hud");
    section = "Location";
    hud!("hud.server", "Server location", "City and country, only the country, or nothing. Fastrap looks the server's address up at ipinfo.io.", "location region country city server hide privacy", Kind::Choice(&[("Off", "Off"), ("Country", "Country"), ("City", "City")]), server);
    hud!("hud.map", "Map", "A dotted map with the server on it. Only the card has room for it.", "world location region hide privacy", Kind::Choice(&[("Off", "Off"), ("Region", "Region"), ("World", "World")]), map);
    shown!(WITH_CARD);
    hud!("hud.dots", "Map dots", "Small dots show more of the coast. Solid fills the land instead.", "detail resolution", Kind::Choice(&[("Large", "Large"), ("Small", "Small"), ("Solid", "Solid")]), dots);
    shown!(WITH_MAP);
    section = "While playing";
    field!("hud_key", "Key to show and hide it", "Works while Roblox is in front. The game does not see this key.", "hotkey shortcut keybind toggle", Kind::Choice(&[("", "None"), ("F6", "F6"), ("F7", "F7"), ("F8", "F8"), ("F10", "F10"), ("Insert", "Insert"), ("Shift+F6", "Shift + F6"), ("Shift+F8", "Shift + F8"), ("Ctrl+F8", "Ctrl + F8"), ("Alt+F8", "Alt + F8")]), hud_key);
    shown!(WITH_HUD);
    field!("hud_private", "Leave it out of recordings", "You see the overlay, but screenshots, recordings and streams do not.", "obs capture stream hide screenshot", Kind::Switch, hud_private);
    shown!(WITH_HUD);
    hud!("hud.every", "Update speed", "Slower is calmer to look at. Faster shows short stutters sooner.", "refresh rate interval speed", Kind::Choice(&[("1000", "Every second"), ("500", "Twice a second"), ("250", "4 times a second")]), every);

    section = "Warnings";
    hud!("hud.warn", "Color numbers that are bad", "FPS and ping change color past the limits below.", "warning alert", Kind::Switch, warn);
    hud!(color "hud.warn_color", "Warning color", "", warn_color);
    shown!(|c| WITH_HUD(c) && c.hud.warn);
    hud!("hud.warn_fps", "FPS below", "", "warning limit", range(10.0, 240.0, 5.0, Unit::Fps), warn_fps);
    shown!(|c| WITH_HUD(c) && c.hud.warn);
    hud!("hud.warn_ping", "Ping above", "", "warning limit", range(30.0, 500.0, 10.0, Unit::Millis), warn_ping);
    shown!(|c| WITH_HUD(c) && c.hud.warn);

    page = Page::Style;
    section = "Style";
    add!("hud", "Overlay style", "What the overlay looks like. Pick one, then change any part of it below. You can also drag it around in the preview.", "overlay theme preset layout", Kind::HudTiles,
        |c| c.hud.name.clone(), |c, v| c.hud.dress(v));
    shown!(WITH_HUD);
    section = "Place";
    add!("hud.place", "Place", "Where it sits in the game. Drag it in the preview to put it anywhere.", "position corner move", Kind::Choice(&hud::PLACES), |c| c.hud.place(), |c, v| c.hud.set_place(v));
    part_of!("hud");
    hud!("hud.margin", "Distance from the edge", "", "margin gap", range(0.0, 120.0, 2.0, Unit::Pixels), margin);
    section = "Size";
    hud!("hud.size", "Size", "How large it is.", "scale bigger smaller", range(0.6, 2.0, 0.05, Unit::Percent), size);
    hud!("hud.width", "Width of the card", "", "wide narrow", range(130.0, 300.0, 2.0, Unit::Pixels), width);
    shown!(WITH_CARD);
    hud!("hud.number", "Size of the large number", "The FPS at the top of the card.", "fps bigger text", range(20.0, 60.0, 1.0, Unit::Pixels), number);
    shown!(|c| WITH_CARD(c) && c.hud.fps);
    hud!("hud.spacing", "Room between lines", "", "compact dense spacing height", range(20.0, 34.0, 1.0, Unit::Pixels), spacing);
    shown!(WITH_CARD);
    section = "Shape and font";
    hud!("hud.shape", "Shape", "A card, one line, or text without a background.", "layout bar numbers", Kind::Choice(&[("Card", "Card"), ("Bar", "One line"), ("Numbers", "Text only")]), shape);
    hud!("hud.font", "Font", "", "typeface", Kind::Choice(&hud::FONTS), font);
    hud!("hud.radius", "Corner radius", "0 makes square corners.", "round radius", range(0.0, 30.0, 1.0, Unit::Pixels), radius);
    shown!(|c| WITH_HUD(c) && c.hud.shape != HudShape::Numbers);

    section = "Colors";
    hud!(color "hud.text", "Numbers", "", text);
    hud!(color "hud.muted", "Labels", "", muted);
    hud!(color "hud.line", "Graph", "", line);
    hud!(color "hud.background", "Background", "", background);
    shown!(|c| WITH_HUD(c) && c.hud.shape != HudShape::Numbers);
    hud!(color "hud.land", "Land", "", land);
    shown!(WITH_MAP);
    hud!(color "hud.mark", "Server dot", "", mark);
    shown!(WITH_MAP);
    hud!("hud.shade", "How solid the background is", "0% leaves only the text.", "opacity transparency", range(0.0, 1.0, 0.02, Unit::Percent), shade);
    shown!(|c| WITH_HUD(c) && c.hud.shape != HudShape::Numbers);

    // ---- History and performance
    page = Page::Played;
    section = "On the overview";
    field!("remember_servers", "Remember the last servers", "Keeps the last three you were on, so one press takes you back. On this PC only.", "rejoin recent server home", Kind::Switch, remember_servers);
    shown!(ON_WHEN_FOLLOWING);
    field!("count_time", "Count your play time", "Adds up the time you spend in games. On this PC only.", "playtime total hours home", Kind::Switch, count_time);
    shown!(ON_WHEN_FOLLOWING);
    button!("recent.clear", "Forget servers and play time", "Empties both and starts counting again.", "delete reset rejoin", ForgetServers);
    section = "Played games";
    field!("keep_history", "Remember games you played", "Keeps a list on this PC only.", "history recent rejoin", Kind::Switch, keep_history);
    shown!(ON_WHEN_FOLLOWING);
    button!("history.clear", "Forget played games", "Empties the list.", "delete history", ClearHistory);

    page = Page::Speed;
    section = "Speed reports";
    field!("measure_speed", "Measure how games run", "Keeps the average FPS, the slowest moments and the ping of your games, on this PC only.", "benchmark performance fps report", Kind::Switch, measure_speed);
    shown!(|c| c.follow_games && (c.keep_history || c.remember_servers));
    field!("speed_note", "Sum it up after each game", "A notification with the FPS and ping when you leave a game.", "notification report", Kind::Switch, speed_note);
    shown!(|c| c.follow_games && (c.keep_history || c.remember_servers) && c.measure_speed);

    // ---- Activity
    page = Page::Activity;
    section = "Activity";
    for (id, tool, words) in [
        ("activity.servers", Page::Servers, "find server public join"),
        ("activity.played", Page::Played, "history recent games rejoin"),
        ("activity.speed", Page::Speed, "fps benchmark performance reports"),
    ] {
        add!(id, tool.title(), tool.about().unwrap_or_default(), words, Kind::Button(Action::OpenPage(tool)), |_| String::new(), |_, _| {});
    }
    section = "Follow the game";
    field!("follow_games", "Know which game is running", "Reads the log Roblox writes on this PC. The server's location, played games and Discord need it.", "activity tracking", Kind::Switch, follow_games);
    field!("tray_icon", "Icon next to the clock", "Shows the current server and lets you copy its link or stop following.", "tray notification", Kind::Switch, tray_icon);
    shown!(ON_WHEN_FOLLOWING);
    field!("show_server_location", "Server location when you join", "Shows a notification with the server's city and country when you join. Looks the address up at ipinfo.io.", "region ping query server details", Kind::Switch, show_server_location);
    shown!(ON_WHEN_FOLLOWING);

    section = "Discord";
    field!("discord", "Show Roblox on your profile", "Tells the Discord app on this PC what you are playing.", "rich presence status rpc", Kind::Switch, discord);
    shown!(ON_WHEN_FOLLOWING);
    field!("discord_app_id", "Discord application ID", "Leave this empty to use Fastrap's. With an application of your own, your profile shows its name instead.", "client id", Kind::Text { hint: "Optional" }, discord_app_id);
    shown!(|c| c.follow_games && c.discord);
    field!("discord_show_game", "Show which game", "Off only says that you are playing Roblox.", "privacy", Kind::Switch, discord_show_game);
    shown!(|c| c.follow_games && c.discord);
    field!("discord_join_button", "Let people join you", "Adds a button that takes others to your server. Never shown for private servers.", "invite", Kind::Switch, discord_join_button);
    shown!(|c| c.follow_games && c.discord);

    // ---- Fastrap
    page = Page::Look;
    section = "Fastrap's look";
    add!("look", "Look", "Changes this window straight away. Pick one, then change any color below.", "theme dark light mode skin", Kind::LookTiles,
        |c| c.look.name.clone(),
        |c, v| if let Some(l) = c.saved_looks.iter().find(|l| l.name == v).cloned().or_else(|| Look::preset(v)) { c.look = l });
    macro_rules! look {
        ($id:expr, $title:expr, $help:expr, $words:expr, $kind:expr, $part:ident) => {
            field!($id, $title, $help, $words, $kind, look.$part);
            part_of!("look");
        };
        (color $id:expr, $title:expr, $help:expr, $part:ident) => {
            color!($id, $title, $help, look.$part);
            part_of!("look");
        };
    }
    button!("look.save", "Save as your own look", "Adds the look as it is now to the ones above.", "theme preset", SaveLook);
    section = "Colors";
    look!(color "look.accent", "Accent", "Switches that are on, sliders and the main button.", accent);
    look!(color "look.on_accent", "Text on the accent", "", on_accent);
    look!(color "look.background", "Background", "", background);
    look!(color "look.sidebar", "Sidebar", "", sidebar);
    look!(color "look.card", "Cards and fields", "", card);
    look!(color "look.control", "Switched off", "", control);
    look!(color "look.line", "Lines", "", line);
    look!(color "look.text", "Text", "", text);
    look!(color "look.muted", "Quiet text", "", muted);
    look!(color "look.changed", "Changed dot", "The dot beside settings you changed.", changed);

    section = "Size and shape";
    look!("look.scale", "Size of everything", "", "zoom text bigger dpi", range(0.8, 1.6, 0.05, Unit::Percent), scale);
    look!("look.font", "Window font", "Any font installed in Windows.", "typeface", Kind::WindowsFont, font);
    look!("look.radius", "Corner radius", "0 makes square corners.", "round", range(0.0, 20.0, 1.0, Unit::Pixels), radius);
    look!("look.row_height", "Row height", "Smaller fits more settings on the screen.", "compact dense spacing", range(32.0, 60.0, 2.0, Unit::Pixels), row_height);
    look!("look.animate", "Animate", "Small movements when something changes.", "motion", Kind::Switch, animate);
    section = "Sidebar and preview";
    look!("look.sidebar_width", "Sidebar width", "", "", range(170.0, 320.0, 2.0, Unit::Pixels), sidebar_width);
    look!("look.preview", "Show the preview", "The picture of Roblox beside your settings.", "panel hide", Kind::Switch, preview);
    look!("look.panel_width", "Preview width", "", "", range(300.0, 560.0, 5.0, Unit::Pixels), panel_width);
    shown!(|c| c.look.preview);
    look!("look.preview_left", "Preview on the left", "", "side swap", Kind::Switch, preview_left);
    shown!(|c| c.look.preview);

    page = Page::General;
    section = "Language and updates";
    field!("language", "Language", "Fastrap's window, launch screen and overlay. Roblox's own language is set in Roblox.", "translate idioma sprache langue język dil язык 言語 언어 语言", Kind::Choice(&LANGUAGES), language);
    field!("update_fastrap", "Fastrap update notices", "Check GitHub for new versions while this window is open. You choose when to download and install them.", "auto update upgrade notify version github", Kind::Switch, notify_fastrap);
    button!("fastrap.check", "Check for Fastrap updates", "", "update version upgrade github release", CheckFastrapUpdate);
    button!("about", "About Fastrap", "Its version, and whose work it builds on.", "credits version license slint bloxstrap", About);

    section = "Backup and reset";
    button!("export", "Save everything to a file", "One file with your setup and the pictures, sounds and fonts it uses. Helper programs and mod packs are left out.", "export backup share", ExportSetup);
    button!("import", "Load a file", "Shows what is inside before anything changes.", "import backup share", ImportSetup);
    button!("import.fishstrap", "Bring settings over from Fishstrap", "Also reads Bloxstrap. Copies flags, mods, helper programs and window settings. The other app is left alone.", "bloxstrap migrate", ImportFishstrap);
    button!("reset", "Put everything back to default", "You can undo this.", "reset", ResetEverything);
    button!("uninstall", "Uninstall Fastrap", "Gives website links back and removes its files.", "remove delete", Uninstall);
    section = "Files";
    button!("folder", "Open Fastrap's folder", "", "location", OpenFastrapFolder);
    button!("screenshots", "Open your Roblox screenshots", "The folder where Roblox saves the pictures you take in games.", "pictures photos", OpenScreenshots);
    button!("logs", "Open the log", "Useful when something goes wrong.", "debug", OpenLogs);

    all
}

fn own_shape(c: &Config) -> bool {
    c.setup.cursor.shape.drawn()
}

pub fn find(id: &str) -> Option<&'static Item> {
    ITEMS.iter().find(|i| i.id == id)
}

fn children(id: &str) -> impl Iterator<Item = &'static Item> {
    ITEMS.iter().filter(move |i| !id.is_empty() && i.parent == id)
}

impl Item {
    /// What "Back to default" would set. For a part of something larger that is what the
    /// chosen style ships with.
    pub fn default(&self, config: &Config) -> String {
        let mut base = Config::default();
        if self.id != "app_look" {
            // A whole look decides what its parts start from.
            theme::apply(&mut base.setup, &config.setup.app_look);
            if config.keep_loading {
                base.setup.loading = Loading::default();
            }
        }
        if let Some(parent) = find(self.parent) {
            base.saved_looks.clone_from(&config.saved_looks);
            base.saved_screens.clone_from(&config.saved_screens);
            (parent.set)(&mut base, &(parent.get)(config));
            // The dot has the color of the rest until it gets its own.
            base.setup.cursor.color.clone_from(&config.setup.cursor.color);
            if self.id == "cursor.color" {
                base.setup.cursor.color = Config::default().setup.cursor.color;
            }
        }
        (self.get)(&base)
    }

    /// Whether the player changed this, or anything that belongs to it.
    pub fn changed(&self, config: &Config) -> bool {
        (self.get)(config) != self.default(config) || children(self.id).any(|i| i.changed(config))
    }

    pub fn reset(&self, config: &mut Config) {
        for part in children(self.id) {
            let value = part.default(config);
            (part.set)(config, &value);
        }
        let value = self.default(config);
        (self.set)(config, &value);
    }

    /// The value the way a person reads it.
    pub fn show(&self, value: &str) -> String {
        if value.is_empty() {
            if self.id == "language" {
                return format!("{} (Windows)", lang::name(lang::resolve("")));
            }
            if matches!(self.kind, Kind::Order) {
                return "Usual order".into();
            }
            return match self.kind {
                Kind::Choice(options) => options.iter().find(|(v, _)| v.is_empty()).map_or("None", |(_, label)| label).into(),
                Kind::Maybe | Kind::Number { .. } => "Auto".into(),
                Kind::Sound => "Roblox's own".into(),
                // An example to copy is not what is in use.
                Kind::Text { .. } if self.id == "window_size" => "Auto".into(),
                Kind::Text { .. } if self.id == "discord_app_id" => "Fastrap's".into(),
                Kind::Text { hint } => hint.into(),
                _ => match (self.kind, self.id) {
                    (_, "screen.logo") => "Fastrap's",
                    (_, "loading.picture") => "None",
                    (Kind::File(_), id) if !matches!(id, "screen.picture" | "cursor.image") => "Roblox's own",
                    _ => "None",
                }
                .into(),
            };
        }
        let file = || value.rsplit(['/', '\\']).next().unwrap_or(value).to_string();
        match self.kind {
            Kind::Switch | Kind::Maybe => if value == "true" { "On" } else { "Off" }.into(),
            Kind::Choice(options) if self.id == "hud.place" => options.iter().find(|(v, _)| *v == value).map_or("Where you put it", |(_, l)| l).into(),
            Kind::Choice(options) => options.iter().find(|(v, _)| *v == value).map_or_else(file, |(_, l)| l.to_string()),
            Kind::Number { unit, .. } => match (number(value), unit) {
                (Some(v), Unit::Percent) => format!("{}%", (v * 100.0).round()),
                (Some(v), Unit::Pixels) => format!("{} px", plain(v)),
                (Some(v), Unit::Fps) => format!("{} fps", plain(v)),
                (Some(v), Unit::Studs) => format!("{} studs", plain(v)),
                (Some(v), Unit::Seconds) => format!("{} s", plain(v)),
                (Some(v), Unit::Millis) => format!("{} ms", plain(v)),
                (Some(v), Unit::Degrees) => format!("{}°", plain(v)),
                (Some(v), Unit::Times) => format!("{:.2}", v),
                (Some(v), Unit::None) => plain(v),
                (None, _) => value.into(),
            },
            Kind::CursorTiles => CursorShape::ALL.iter().find(|s| s.show() == value).map_or(value, |s| s.label()).into(),
            Kind::FontTiles => {
                let mut font = Font::Roblox;
                font.read(value);
                font.label()
            }
            Kind::SkyTiles | Kind::AppTiles | Kind::IconTiles | Kind::LoadingTiles if value == Sky::default().name => "Roblox's own".into(),
            Kind::IconTiles => icon_set(value).into(),
            Kind::Sound => match value.strip_prefix("builtin:") {
                Some(name) => Sound::BuiltIn(name.into()).label(),
                None if value == "silent" => "Silent".into(),
                None => file(),
            },
            Kind::File(_) | Kind::SkyFolder => file(),
            Kind::Order => "Your own order".into(),
            Kind::Apps => counted(value, "program", "programs"),
            Kind::Mods => {
                let packs: Vec<ModChoice> = serde_json::from_str(value).unwrap_or_default();
                format!("{} of {} on", packs.iter().filter(|p| p.on).count(), packs.len())
            }
            // Flags with a setting of their own are counted there, not here.
            Kind::Flags => format!("{} added by you", entries(value)),
            _ => value.into(),
        }
    }
}

/// What a set of icons is called.
pub fn icon_set(value: &str) -> &str {
    match value {
        "Solar" => "Soft",
        "Sticker" => "Stickers",
        other => other,
    }
}

/// The languages by their own names, after following Windows.
static LANGUAGES: [(&str, &str); lang::LANGUAGES.len() + 1] = {
    let mut all = [("", "Windows"); lang::LANGUAGES.len() + 1];
    let mut i = 0;
    while i < lang::LANGUAGES.len() {
        all[i + 1] = lang::LANGUAGES[i];
        i += 1;
    }
    all
};

fn entries(json: &str) -> usize {
    match serde_json::from_str(json) {
        Ok(serde_json::Value::Array(a)) => a.len(),
        Ok(serde_json::Value::Object(o)) => o.len(),
        _ => 0,
    }
}

fn counted(json: &str, one: &str, many: &str) -> String {
    let n = entries(json);
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Everything that differs from the default, with parts folded into what they belong to.
pub fn changes(config: &Config) -> Vec<&'static Item> {
    ITEMS.iter().filter(|i| i.parent.is_empty() && i.changed(config)).collect()
}

/// Puts every listed setting back. Favorites, saved styles and link ownership stay.
pub fn reset_all(config: &mut Config) {
    config.before_profile = None;
    config.before_fps = None;
    for item in changes(config) {
        // Giving links back is a change to Windows, so it only happens through its own switch.
        if item.id != "handle_links" {
            item.reset(config);
        }
    }
}

/// Settings that match every typed word, best first. Forgives one wrong letter in longer words.
pub fn search(query: &str) -> Vec<&'static Item> {
    let query = lang::plain(query);
    let typed: Vec<&str> = query.split_whitespace().collect();
    if typed.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(u32, &Item)> = ITEMS
        .iter()
        .filter_map(|item| {
            let fields = [(item.title, 0), (item.words, 4), (item.section, 6), (item.page.title(), 7), (item.page.tab().title(), 8), (item.help, 9)];
            // The English words find it too, for somebody following an English guide.
            let own = fields.iter().filter(|_| !lang::is_english()).map(|(t, c)| (lang::plain(&lang::tr(t)), *c));
            let fields: Vec<(String, u32)> = own.chain(fields.iter().map(|(t, c)| (t.to_lowercase(), *c))).collect();
            let mut cost = 0;
            for word in &typed {
                cost += fields.iter().filter_map(|(text, base)| Some(base + closeness(text, word)?)).min()?;
            }
            Some((cost, item))
        })
        .collect();
    found.sort_by_key(|(cost, _)| *cost);
    found.into_iter().map(|(_, item)| item).collect()
}

/// 0 for a word that starts the text, up to 20 for a near miss, `None` for no match.
fn closeness(text: &str, typed: &str) -> Option<u32> {
    if text.starts_with(typed) {
        return Some(0);
    }
    let mut words = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty());
    if words.clone().any(|w| w.starts_with(typed)) {
        return Some(1);
    }
    // Japanese and Chinese put no spaces between words.
    if (typed.chars().count() >= 3 || typed.contains(|c: char| c >= '\u{2e80}')) && text.contains(typed) {
        return Some(3);
    }
    (typed.chars().count() >= 4 && words.any(|w| one_off(w, typed))).then_some(20)
}

/// Whether `typed` starts `word` after fixing one wrong, missing, extra or swapped letter.
fn one_off(word: &str, typed: &str) -> bool {
    let (w, t): (Vec<char>, Vec<char>) = (word.chars().collect(), typed.chars().collect());
    let same = w.iter().zip(&t).take_while(|(a, b)| a == b).count();
    let starts = |a: &[char], b: &[char]| a.len() >= b.len() && a[..b.len()] == *b;
    let rest = |v: &'_ [char], from: usize| v.get(from..).unwrap_or_default().to_vec();
    // The first letter is almost never the wrong one, and requiring it avoids odd matches.
    same >= 1
        && (starts(&rest(&w, same + 1), &rest(&t, same + 1))
            || starts(&rest(&w, same + 1), &rest(&t, same))
            || starts(&rest(&w, same), &rest(&t, same + 1))
            || (w.get(same) == t.get(same + 1) && w.get(same + 1) == t.get(same) && starts(&rest(&w, same + 2), &rest(&t, same + 2))))
}

/// The setup with "FastFlags off" applied, for the launch itself.
pub fn active_flags(setup: &Setup) -> BTreeMap<String, String> {
    if setup.flags_on { setup.flags.clone() } else { BTreeMap::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn set(c: &mut Config, id: &str, value: &str) {
        (find(id).unwrap().set)(c, value);
    }

    fn get(c: &Config, id: &str) -> String {
        (find(id).unwrap().get)(c)
    }

    #[test]
    fn picks_and_graphics_share_linked_settings() {
        let mut c = Config::default();
        let allow = Allowlist::default();
        c.setup.flags_on = false;
        pick_flag(&mut c, &allow, TEXTURE, "0").unwrap();
        assert_eq!(get(&c, "texture"), "0");
        assert_eq!(c.setup.flags[TEXTURE_ON], "True");
        pick_flag(&mut c, &allow, TEXTURE_ON, "False").unwrap();
        assert_eq!(get(&c, "texture"), "");
        assert_eq!(c.setup.flags[TEXTURE], "0");
        set(&mut c, "renderer", "d3d11");
        pick_flag(&mut c, &allow, VULKAN, "true").unwrap();
        assert_eq!(get(&c, "renderer"), "vulkan");
        assert!(!c.setup.flags.contains_key(D3D11));
        pick_flag(&mut c, &allow, OPENGL, "False").unwrap();
        assert_eq!(get(&c, "renderer"), "vulkan");
        pick_flag(&mut c, &allow, LODS[2], "456").unwrap();
        assert!(!c.setup.flags.contains_key(LODS[0]));
        assert!(active_flags(&c.setup).is_empty());
        c.setup.flags_on = true;
        assert_eq!(active_flags(&c.setup)[LODS[2]], "456");
    }

    #[test]
    fn invalid_picks_do_not_change_any_setting() {
        let mut c = Config::default();
        let allow = Allowlist::default();
        set(&mut c, "texture", "3");
        let before = c.clone();
        for (name, value) in [
            ("FFlagUnknown", "True"), (MSAA, "3"), (TEXTURE, "4"), (FRM, "22"), (FRM, "0"),
            (GRASS_MAX, "-1"), (GRASS_MOVE, "1.5"), (SKY_GRAY, "yes"), (LODS[0], "999999999999"),
        ] {
            assert!(pick_flag(&mut c, &allow, name, value).is_err());
            assert_eq!(c, before);
        }
    }

    /// A value other than the default that the setting must accept.
    fn other(item: &Item, now: &str) -> Option<String> {
        Some(match item.kind {
            Kind::Switch => (now != "true").to_string(),
            Kind::Maybe => "true".into(),
            Kind::Choice(options) => options.iter().map(|(v, _)| *v).find(|v| *v != now && *v != "file")?.into(),
            Kind::Number { min, max, .. } => plain(if number(now) == Some(max) { min } else { max }),
            Kind::Text { .. } | Kind::WindowsFont => "something".into(),
            Kind::Color => "#123456".into(),
            Kind::File(_) | Kind::SkyFolder => "C:\\files\\a.png".into(),
            Kind::CursorTiles => "Dot".into(),
            Kind::SkyTiles => "Vapor".into(),
            Kind::FontTiles => "Oswald.ttf".into(),
            Kind::ScreenTiles => "Poster".into(),
            Kind::LookTiles => "Paper".into(),
            Kind::AppTiles => "Fold".into(),
            Kind::IconTiles => "Pixel".into(),
            Kind::LoadingTiles => "Night glass".into(),
            Kind::HudTiles => "Bar".into(),
            Kind::Sound => "silent".into(),
            Kind::Apps => list(&[HelperApp { name: "A".into(), ..Default::default() }]),
            Kind::Flags => "{\"FFlagX\":\"True\"}".into(),
            Kind::Mods => list(&[ModChoice { name: "A".into(), on: true }]),
            Kind::Order => hud::Hud::default().moved(0, 2),
            Kind::Button(_) => return None,
        })
    }

    #[test]
    fn every_setting_can_be_changed_listed_and_put_back() {
        let ids: HashSet<_> = ITEMS.iter().map(|i| i.id).collect();
        assert_eq!(ids.len(), ITEMS.len(), "ids are unique");
        let clean = Config::default();
        assert!(changes(&clean).is_empty(), "{:?}", changes(&clean));
        for item in ITEMS.iter() {
            assert!(item.parent.is_empty() || find(item.parent).is_some_and(|p| p.parent.is_empty()), "{}", item.id);
            let Some(value) = other(item, &(item.get)(&clean)) else { continue };
            let mut c = clean.clone();
            if item.id == "cursor.arrow_size" {
                c.setup.cursor.set_shape(CursorShape::Arrow);
            }
            (item.set)(&mut c, &value);
            let sizes = ["cursor.size", "cursor.arrow_size"].into_iter().filter(|id| find(id).unwrap().changed(&c)).count();
            assert!(sizes <= 1, "one size is one change");
            assert_eq!((item.get)(&c), value, "{} keeps what it is given", item.id);
            let top = if item.parent.is_empty() { item } else { find(item.parent).unwrap() };
            assert_eq!(changes(&c).iter().map(|i| i.id).collect::<Vec<_>>(), [top.id], "{}", item.id);
            assert!(!item.show(&value).is_empty());
            top.reset(&mut c);
            assert_eq!(c, clean, "{} resets completely", item.id);
        }
    }

    #[test]
    fn every_page_is_in_one_tab() {
        let pages: Vec<Page> = Page::all().collect();
        assert_eq!(pages.iter().collect::<HashSet<_>>().len(), pages.len());
        for item in ITEMS.iter() {
            assert!(pages.contains(&item.page), "{}", item.id);
        }
        for page in pages {
            assert!(page.tab().pages().contains(&page));
            let own_view = matches!(page, Page::Home | Page::Servers | Page::Changes | Page::Favorites);
            assert_eq!(ITEMS.iter().any(|i| i.page == page), !own_view, "{page:?}");
        }
    }

    #[test]
    fn another_style_keeps_the_order_and_a_hidden_location() {
        let mut c = Config::default();
        let order = c.hud.moved(0, 2);
        set(&mut c, "hud.order", &order);
        set(&mut c, "hud.server", "Off");
        set(&mut c, "hud.every", "250");
        set(&mut c, "hud", "Bar");
        assert_eq!((c.hud.server, c.hud.every, &c.hud.order), (Where::Off, 250, &order));
        set(&mut c, "hud.server", "City");
        set(&mut c, "hud", "Numbers");
        set(&mut c, "hud", "Card");
        assert_ne!(c.hud.server, Where::Off, "a style without a location hides it only while it is chosen");
    }

    #[test]
    fn nonsense_never_breaks_a_value() {
        for item in ITEMS.iter() {
            for junk in ["", "NaN", "inf", "-1e99", "🙂", "{", "[1]"] {
                let mut c = Config::default();
                (item.set)(&mut c, junk);
                let json = serde_json::to_vec(&c).unwrap();
                assert_eq!(serde_json::from_slice::<Config>(&json).unwrap(), c, "{} {junk}", item.id);
            }
        }
    }

    #[test]
    fn parts_follow_the_chosen_style() {
        let mut c = Config::default();
        set(&mut c, "screen", "Paper");
        let part = find("screen.background").unwrap();
        assert!(!part.changed(&c), "a style's own color is not a change to the color");
        set(&mut c, "screen.background", "#112233");
        assert!(part.changed(&c));
        assert_eq!(part.default(&c), "#FFFFFF");
        part.reset(&mut c);
        assert_eq!(c.setup.screen, Screen::preset("Paper").unwrap());
        assert_eq!(changes(&c).len(), 1);
    }

    #[test]
    fn individual_picks_remain_visible_and_resettable_in_changes() {
        let allow = Allowlist::default();
        for flag in flags::CATALOG {
            for &pick in flag.values.picks() {
                let mut c = Config::default();
                pick_flag(&mut c, &allow, flag.name, pick).unwrap();
                assert_eq!(changes(&c).len(), 1, "{} = {pick}", flag.name);
                reset_all(&mut c);
                assert!(c.setup.flags.is_empty(), "{} = {pick}", flag.name);
            }
        }
    }

    #[test]
    fn named_flags_are_not_listed_twice() {
        let mut c = Config::default();
        set(&mut c, "msaa", "4");
        set(&mut c, "flags", "{\"FFlagX\":\"True\"}");
        set(&mut c, "renderer", "vulkan");
        set(&mut c, "renderer", "d3d11");
        assert_eq!(get(&c, "renderer"), "d3d11");
        assert_eq!(c.setup.flags.len(), 3);
        assert_eq!(changes(&c).iter().map(|i| i.id).collect::<Vec<_>>(), ["msaa", "renderer", "flags"]);
        find("flags").unwrap().reset(&mut c);
        assert_eq!(get(&c, "msaa"), "4");
        assert_eq!(c.setup.flags.len(), 2);
        set(&mut c, "flags_on", "false");
        assert!(active_flags(&c.setup).is_empty());
    }

    #[test]
    fn search_finds_what_people_type() {
        for (typed, id) in [
            ("fps", "roblox.FramerateCap"), ("oof", "sound.death"), ("skybox", "sky"), ("crosshair", "cursor"), ("anti-aliasing", "msaa"),
            ("vulkan", "renderer"), ("bootstrapper", "screen"), ("fishstrap", "import.fishstrap"), ("shiftlock", "lock_cursor"),
            ("curser", "cursor"), ("volme", "roblox.MasterVolume"), ("discrod", "discord"), ("window title", "window_title"), ("dark mode", "app_theme"),
        ] {
            let found = search(typed);
            assert!(found.iter().take(3).any(|i| i.id == id), "{typed}: {:?}", &found[..found.len().min(5)]);
        }
        assert!(search("  ").is_empty() && search("qqqqzz").is_empty());
    }

    #[test]
    fn switching_app_looks_can_leave_a_custom_loading_screen_alone() {
        let mut c = Config::default();
        set(&mut c, "loading", "Gallery");
        set(&mut c, "loading.stay", "7");
        let custom = c.setup.loading.clone();
        set(&mut c, "keep_loading", "true");
        for name in theme::PRESETS {
            set(&mut c, "app_look", name);
            assert_eq!(c.setup.loading, custom);
            assert_eq!(c.setup.app_look, name);
        }
        reset_all(&mut c);
        assert_eq!(c, Config::default());
        set(&mut c, "app_look", "Alpine");
        assert_eq!(c.setup.loading, Loading::preset("Alpine").unwrap());
    }

    #[test]
    fn reset_all_keeps_links_and_favorites() {
        let mut c = Config { handle_links: true, favorites: vec!["sky".into()], ..Default::default() };
        set(&mut c, "sky", "Vapor");
        set(&mut c, "look", "Paper");
        reset_all(&mut c);
        assert_eq!(c, Config { handle_links: true, favorites: vec!["sky".into()], ..Default::default() });
    }

    #[test]
    fn plain_on_off_flags_are_switches() {
        for id in ["sky_gray", "voxels", "dpi"] {
            let mut c = Config::default();
            assert_eq!(get(&c, id), "false", "{id}");
            set(&mut c, id, "true");
            assert_eq!(c.setup.flags.values().collect::<Vec<_>>(), ["True"], "{id}");
            set(&mut c, id, "false");
            assert_eq!(c, Config::default(), "{id}: off is the default");
        }
    }

    #[test]
    fn unset_values_and_counts_read_the_same_everywhere() {
        let show = |id: &str, value: &str| find(id).unwrap().show(value);
        for id in ["roblox.FramerateCap", "roblox.ControlMode", "roblox.ChatVisible", "app_theme", "msaa", "window_size"] {
            assert_eq!(show(id, ""), "Auto", "{id}");
        }
        for id in ["sound.death", "emoji", "sun"] {
            assert_eq!(show(id, ""), "Roblox's own", "{id}");
        }
        assert_eq!(show("flags", "{\"FFlagA\":\"1\",\"FFlagB\":\"2\"}"), "2 added by you");
        assert_eq!(show("mods", &list(&[ModChoice { name: "a".into(), on: false }])), "0 of 1 on");
    }

    #[test]
    fn what_cleaning_deletes_is_always_shown() {
        let c = Config::default();
        assert_eq!(c.clean_after, 0);
        for id in ["clean_roblox_logs", "clean_roblox_cache", "clean_own_logs"] {
            assert!((find(id).unwrap().shown)(&c), "{id}");
        }
    }

    #[test]
    fn screen_places_match_the_model() {
        assert!(PLACES.iter().any(|(v, _)| *v == Screen::default().place));
    }
}
