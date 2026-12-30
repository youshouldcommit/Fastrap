//! Turns a setup into files on disk, right before Roblox starts.

use crate::config::{Setup, load_json};
use crate::cursor::{self, Shape};
use crate::fonts::{self, Emoji, Font};
use crate::icons::{self, Icons, Paint, Set, Style};
use crate::logo::{self, Finder};
use crate::overlay::{self, Files, Report, Source, hex, slashed, stamp};
use crate::paths::{Paths, safe_relative, walk, write_atomic};
use crate::sky::{self, Sky};
use crate::sounds::{self, Sound};
use crate::theme::Logo;
use crate::{Context, Error, Result, deploy, flags, gbs, mods, settings};
use md5::{Digest, Md5};
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// Adds a file, taking the place of an earlier one even when only the letter case differs.
fn put(files: &mut Files, rel: impl Into<String>, source: Source) {
    let rel = rel.into();
    files.retain(|k, _| !k.eq_ignore_ascii_case(&rel));
    files.insert(rel, source);
}

const AVATAR_PLACE: &str = "ExtraContent/places/Mobile.rbxl";
const LOCK_CURSOR: &str = "content/textures/MouseLockedCursor.png";

/// The setting's picture and the file it replaces.
type Picture = (fn(&Setup) -> Option<&PathBuf>, &'static str);
const PICTURES: [Picture; 4] = [
    (|s| s.lock_cursor.as_ref(), LOCK_CURSOR),
    (|s| s.text_cursor.as_ref(), "content/textures/Cursors/KeyboardMouse/IBeamCursor.png"),
    (|s| s.sun.as_ref(), "content/sky/sun.jpg"),
    (|s| s.moon.as_ref(), "content/sky/moon.jpg"),
];

fn file_name(name: &str) -> bool {
    !name.contains(['/', '\\']) && safe_relative(name).is_some()
}

struct Build<'a> {
    paths: &'a Paths,
    version_dir: &'a Path,
    resolve: &'a (dyn Fn(&str) -> PathBuf + Sync),
    files: Files,
    problems: Vec<String>,
}

impl Build<'_> {
    fn original(&self, rel: &str) -> PathBuf {
        (self.resolve)(rel)
    }

    fn font(&mut self, font: &Font) -> Result<()> {
        let Some((asset, from)) = font.asset() else { return Ok(()) };
        match &from {
            Some(path) if !path.is_file() => return Err(Error(format!("{} is missing. Pick the font again", path.display()))),
            Some(_) => {}
            None if !file_name(&asset) || !self.original(&format!("content/fonts/{asset}")).is_file() => {
                return Err(Error(format!("Roblox no longer has {asset}. Pick another font")));
            }
            None => {}
        }
        let mut changed = 0;
        let mut failed = None;
        for entry in fs::read_dir(self.version_dir.join(fonts::FAMILIES)).into_iter().flatten().flatten() {
            let Ok(name) = entry.file_name().into_string() else { continue };
            if !name.to_ascii_lowercase().ends_with(".json") {
                continue;
            }
            let rel = format!("{}/{name}", fonts::FAMILIES);
            // A list that a mod pack added has no original to start from.
            let Ok(json) = fs::read(self.original(&rel)) else { continue };
            match fonts::rewrite_family(&name, &json, &asset) {
                Ok(Some(out)) => {
                    put(&mut self.files, rel, Source::Bytes(out));
                    changed += 1;
                }
                Ok(None) => {}
                Err(e) => failed = Some(format!("Could not change the font list {name}: {e}")),
            }
        }
        self.problems.extend(failed);
        if changed == 0 {
            return Err("Roblox's font lists were not found, so the font stays as it is".into());
        }
        if let Some(path) = from {
            put(&mut self.files, format!("content/fonts/{asset}"), Source::File(path));
        }
        Ok(())
    }

    fn sky(&mut self, sky: &Sky) -> Result<()> {
        if sky.is_roblox() {
            return Ok(());
        }
        match &sky.folder {
            Some(folder) => self.sky_from(folder),
            None => self.sky_generated(sky),
        }
    }

    fn sky_from(&mut self, folder: &Path) -> Result<()> {
        if !folder.is_dir() {
            return Err(Error(format!("The sky folder {} is missing. Pick it again", folder.display())));
        }
        for side in sky::SIDES {
            let found = ["tex", "dds", "png", "jpg"].iter().map(|e| folder.join(format!("sky512_{side}.{e}"))).filter(|p| p.is_file());
            let mut any = None;
            let dds = found.inspect(|p| any = Some(p.clone())).find(|p| {
                let mut head = [0; 4];
                fs::File::open(p).and_then(|mut f| f.read_exact(&mut head)).is_ok() && &head == b"DDS "
            });
            match (dds, any) {
                (Some(path), _) => put(&mut self.files, Sky::file(side), Source::File(path)),
                (None, Some(path)) => self.problems.push(format!("{} is not supported. Sky pictures must be DDS textures", path.display())),
                (None, None) => self.problems.push(format!("The sky folder has no sky512_{side} picture")),
            }
        }
        Ok(())
    }

    fn sky_generated(&mut self, sky: &Sky) -> Result<()> {
        let cache = self.paths.cache().join(format!("sky-{}", hex(&Md5::digest(serde_json::to_vec(sky)?))));
        let file = |side: &str| cache.join(format!("sky512_{side}.tex"));
        std::thread::scope(|scope| {
            let missing: Vec<_> = sky::SIDES
                .into_iter()
                .filter(|side| !file(side).is_file())
                .map(|side| {
                    let to = file(side);
                    scope.spawn(move || write_atomic(&to, &sky.texture(side)))
                })
                .collect();
            missing.into_iter().try_for_each(|thread| match thread.join() {
                Ok(done) => done.context("Could not save the sky"),
                Err(_) => Err("Could not draw the sky".into()),
            })
        })?;
        for side in sky::SIDES {
            put(&mut self.files, Sky::file(side), Source::File(file(side)));
        }
        Ok(())
    }

    fn emoji(&mut self, emoji: &Emoji) -> Result<()> {
        let from = match emoji {
            Emoji::Roblox => return Ok(()),
            Emoji::Windows => {
                let windows = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from("C:/Windows"), PathBuf::from);
                windows.join("Fonts/seguiemj.ttf")
            }
            Emoji::File(path) => path.clone(),
        };
        if !from.is_file() {
            return Err(Error(format!("The emoji font {} is missing. Pick it again", from.display())));
        }
        put(&mut self.files, fonts::EMOJI_FILE, Source::File(from));
        Ok(())
    }

    /// One of Roblox's pictures, in the format Roblox expects at that place.
    fn picture(&mut self, from: Option<&PathBuf>, rel: &str) -> Result<()> {
        let Some(from) = from else { return Ok(()) };
        let picture = image::open(from).context(format!("Could not open the picture {}", from.display()))?;
        let mut out = std::io::Cursor::new(Vec::new());
        if rel.ends_with(".jpg") {
            picture.into_rgb8().write_to(&mut out, image::ImageFormat::Jpeg)?;
        } else {
            // Roblox draws cursors at the size of their file.
            picture.thumbnail(64, 64).into_rgba8().write_to(&mut out, image::ImageFormat::Png)?;
        }
        put(&mut self.files, rel, Source::Bytes(out.into_inner()));
        Ok(())
    }

    fn icons(&mut self, icons: &Icons, sign: bool, light: bool) -> Result<()> {
        let read = |rel: &str| fs::read(self.original(rel)).map_err(|_| Error::from("Roblox's icons were not found, so they stay as they are"));
        if !sign && icons.set == Set::Roblox && icons.paint == Paint::Roblox && icons.style == Style::Roblox && !icons.selects {
            return Ok(());
        }
        let [outlined, solid] = icons::FONTS;
        let (outlined, solid) = (read(outlined)?, read(solid)?);
        for (rel, font) in icons::FONTS.into_iter().zip(icons.fonts_for([&outlined, &solid], sign, light)?) {
            if let Some(font) = font {
                put(&mut self.files, rel, Source::Bytes(font));
            }
        }
        Ok(())
    }

    fn brand(&self, logo: Logo, set: Set) -> Result<(Finder, Vec<u8>)> {
        let stays = || Error::from("Roblox's logo was not found, so it stays as it is");
        let read = |rel: &str| fs::read(self.original(rel)).map_err(|_| stays());
        let finder = Finder::new(&read(logo::NAME)?, &read(logo::SIGN)?).ok_or_else(stays)?;
        let font = if logo == Logo::Fastrap { read(logo::font(set)).or_else(|_| read(logo::font(Set::Roblox)))? } else { Vec::new() };
        Ok((finder, font))
    }

    fn icon_pictures(&mut self, icons: &Icons, logo: Logo) -> Result<()> {
        let mono = icons.paint == Paint::Monochrome;
        if logo == Logo::Roblox && icons.paint == Paint::Roblox {
            return Ok(());
        }
        // A missing logo or font must not prevent the other icons from changing.
        let brand = (logo != Logo::Roblox).then(|| self.brand(logo, icons.set));
        let artwork = brand.as_ref().and_then(|b| b.as_ref().ok()).map(|(finder, font)| (finder, logo, font.as_slice()));
        let mut names = Vec::new();
        if mono || artwork.is_some() {
            for folder in logo::SHEETS {
                names.extend(walk(&self.version_dir.join(folder)).iter().map(|path| format!("{folder}/{}", slashed(path))));
            }
        }
        let sheets = names.len();
        if mono {
            names.extend(icons::bitmaps(self.version_dir));
        } else if icons.paint != Paint::Roblox {
            names.extend(walk(&self.version_dir.join(icons::VOICE)).iter().map(|path| format!("{}/{}", icons::VOICE, slashed(path))));
        }

        let original = self.resolve;
        let draw = |(index, rel): (usize, &String)| {
            // An image introduced by a mod pack has no original.
            let png = match fs::read(original(rel)) {
                Ok(png) => png,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
                Err(_) => return Some(Err(format!("Could not read {rel}, so it was not changed"))),
            };
            let (bytes, branded) = if index < sheets || mono {
                let brand = if index < sheets { artwork } else { None };
                logo::sheet(&png, brand, mono)?
            } else {
                (icons.voice(&png)?, false)
            };
            Some(Ok((rel.clone(), bytes, branded)))
        };
        // Spread large sheets across the workers instead of queuing them all on one.
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().min(8)).min(names.len());
        let mut found = false;
        std::thread::scope(|scope| -> Result<()> {
            let running: Vec<_> = (0..workers).map(|start| {
                let batch = names.iter().enumerate().skip(start).step_by(workers);
                scope.spawn(move || batch.filter_map(draw).collect::<Vec<_>>())
            }).collect();
            for thread in running {
                for result in thread.join().map_err(|_| Error::from("Roblox's icons have changed, so they stay as they are"))? {
                    match result {
                        Ok((rel, png, branded)) => {
                            found |= branded;
                            put(&mut self.files, rel, Source::Bytes(png));
                        }
                        Err(problem) => self.problems.push(problem),
                    }
                }
            }
            Ok(())
        })?;
        if let Some(result) = brand {
            result?;
            if !found {
                return Err(Error::from("Roblox's logo was not found, so it stays as it is"));
            }
            if let Some(png) = logo::window().filter(|_| logo == Logo::Fastrap) {
                put(&mut self.files, logo::WINDOW, Source::Bytes(png));
            }
        }
        Ok(())
    }

    fn place(&mut self, from: Option<&PathBuf>) -> Result<()> {
        let Some(from) = from else { return Ok(()) };
        if !from.is_file() {
            return Err(Error(format!("{} is missing. Pick the avatar editor room again", from.display())));
        }
        put(&mut self.files, AVATAR_PLACE, Source::File(from.clone()));
        Ok(())
    }

    fn sound(&mut self, key: &str, sound: &Sound) -> Result<()> {
        let (_, file) = sounds::SLOTS
            .into_iter()
            .find(|(label, file)| label.eq_ignore_ascii_case(key) || file.eq_ignore_ascii_case(key))
            .ok_or_else(|| Error(format!("Fastrap does not know the sound {key}")))?;
        let source = match sound {
            Sound::Roblox => return Ok(()),
            Sound::Silent => Source::Bytes(sounds::silence()),
            Sound::File(path) if path.is_file() => Source::File(path.clone()),
            Sound::File(path) => return Err(Error(format!("{} is missing. Pick the {key} sound again", path.display()))),
            Sound::BuiltIn(name) => {
                let from = self.original(&format!("{}/{name}", sounds::DIR));
                if !file_name(name) || !from.is_file() {
                    return Err(Error(format!("Roblox no longer has {name}. Pick another {key} sound")));
                }
                Source::File(from)
            }
        };
        put(&mut self.files, format!("{}/{file}", sounds::DIR), source);
        Ok(())
    }
}

/// Everything the setup changes inside a Roblox version. Problems (a missing image, a
/// deleted sound) become sentences, never a failed launch.
pub fn build(paths: &Paths, version_dir: &Path, setup: &Setup) -> (Files, Vec<String>) {
    let originals = paths.originals().join(version_dir.file_name().unwrap_or_default());
    let resolve = overlay::original_paths(version_dir, &originals);
    let mut build = Build { paths, version_dir, resolve: &resolve, files: mods::files(paths, &setup.mods), problems: Vec::new() };
    for pack in setup.mods.iter().filter(|p| p.on) {
        if !paths.mods().join(&pack.name).is_dir() {
            build.problems.push(format!("The mod pack {} is missing", pack.name));
        }
    }
    let mut done = vec![
        build.font(&setup.font), build.emoji(&setup.emoji), build.sky(&setup.sky),
        build.icons(&setup.icons, setup.logo == Logo::Fastrap, setup.app_theme == "light"),
        build.icon_pictures(&setup.icons, setup.logo), build.place(setup.avatar_place.as_ref()),
    ];
    done.extend(PICTURES.map(|(from, rel)| build.picture(from(setup), rel)));
    build.problems.extend(done.into_iter().filter_map(|d| d.err()).map(|e| e.0));
    match setup.cursor.png() {
        Ok(Some(png)) => {
            let lock = (setup.cursor.on_lock() && setup.lock_cursor.is_none()).then_some(LOCK_CURSOR);
            cursor::FILES.into_iter().chain(lock).for_each(|rel| put(&mut build.files, rel, Source::Bytes(png.clone())));
        }
        Ok(None) => {}
        Err(e) => build.problems.push(e.0),
    }
    for (key, sound) in &setup.sounds {
        let done = build.sound(key, sound);
        build.problems.extend(done.err().map(|e| e.0));
    }
    if let Some(json) = flags::file(&settings::active_flags(setup)) {
        put(&mut build.files, flags::FILE, Source::Bytes(json));
    }
    (build.files, build.problems)
}

/// Changes whenever a Roblox launch setting, the version or a referenced file changes.
pub fn fingerprint(paths: &Paths, guid: &str, setup: &Setup) -> Result<String> {
    let mut referenced: Vec<PathBuf> = Vec::new();
    for dir in mods::enabled_folders(paths, &setup.mods) {
        referenced.extend(walk(&dir).into_iter().map(|f| dir.join(f)));
    }
    if setup.cursor.shape == Shape::Image {
        referenced.extend(setup.cursor.image.clone());
    }
    referenced.extend(PICTURES.iter().filter_map(|(from, _)| from(setup).cloned()));
    referenced.extend(setup.avatar_place.clone());
    if let Font::File(path) = &setup.font {
        referenced.push(path.clone());
    }
    if let Emoji::File(path) = &setup.emoji {
        referenced.push(path.clone());
    }
    if let Some(folder) = &setup.sky.folder {
        referenced.extend(walk(folder).into_iter().map(|f| folder.join(f)));
    }
    referenced.extend(setup.sounds.values().filter_map(|s| match s {
        Sound::File(path) => Some(path.clone()),
        _ => None,
    }));

    // Fastrap draws these in its own windows. Changing them must not restart a running
    // Roblox or rebuild its files. Keep the default setup's existing fingerprint.
    let launch = Setup { screen: Default::default(), loading: Default::default(), wash: Default::default(), ..setup.clone() };
    let mut hash = Md5::new();
    hash.update(env!("CARGO_PKG_VERSION"));
    hash.update(serde_json::to_vec(&launch)?);
    hash.update(guid);
    for path in referenced {
        hash.update(format!("\n{}|{:?}", slashed(&path), stamp(&path)));
    }
    Ok(hex(&hash.finalize()))
}

/// Applies the setup to an installed version and to Roblox's settings file.
/// Launching the same setup twice must be nearly free.
pub fn run(paths: &Paths, guid: &str, setup: &Setup) -> Result<Report> {
    let _turn = deploy::wait_turn(paths, &AtomicBool::new(false), &mut || {})?;
    let version_dir = deploy::version_dir(paths, guid);
    if !deploy::is_guid(guid) || !version_dir.is_dir() {
        return Err("That Roblox version is not installed. Launch again to install it".into());
    }
    let originals = paths.originals().join(guid);
    let print = fingerprint(paths, guid, setup)?;
    let same = load_json::<deploy::State>(&paths.state())?.applied == print;
    let mut report = match same.then(|| overlay::intact(&version_dir, &originals)).flatten() {
        Some(unchanged) => Report { unchanged, ..Default::default() },
        None => {
            // A run that dies halfway must not later look like the setup it started from.
            deploy::update_state(paths, |state| state.applied.clear())?;
            let (files, mut problems) = build(paths, &version_dir, setup);
            let mut report = overlay::apply(&version_dir, &originals, &files)?;
            problems.append(&mut report.problems);
            report.problems = problems;
            report
        }
    };

    // Anything that went wrong is tried again on the next launch.
    let applied = if report.problems.is_empty() { print } else { String::new() };
    if let Err(e) = deploy::update_state(paths, |state| state.applied = applied) {
        report.problems.push(format!("Could not remember what was changed: {e}"));
    }
    if let Err(e) = roblox_settings(paths, &setup.roblox, setup.lock_roblox) {
        report.problems.push(format!("Could not change Roblox's settings: {e}"));
    }
    Ok(report)
}

/// Gives Roblox's settings file back the player's own values, for uninstalling.
pub fn undo(paths: &Paths) -> Result<()> {
    roblox_settings(paths, &BTreeMap::new(), false)
}

fn roblox_settings(paths: &Paths, wanted: &BTreeMap<String, String>, lock: bool) -> Result<()> {
    let state: deploy::State = load_json(&paths.state())?;
    if lock && !state.locked {
        deploy::update_state(paths, |s| s.locked = true)?;
    }
    // A file the player made read-only some other way is not ours to open up.
    let change = (lock || state.locked).then_some(lock);
    let remember = |values: &BTreeMap<String, String>| deploy::update_state(paths, |s| s.restore = values.clone());
    gbs::apply_to(&paths.roblox_settings(), wanted, &state.restore, change, remember)?;
    if state.locked && !lock {
        deploy::update_state(paths, |s| s.locked = false)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::ModChoice;
    use crate::cursor::Cursor;
    use std::time::Instant;

    const GUID: &str = "version-0123abcd";

    fn put_file(path: &Path, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn setup() -> (tempfile::TempDir, Paths, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let version = paths.versions().join(GUID);
        put_file(&version.join("content/fonts/families/Arimo.json"), br#"{"faces":[{"assetId":"rbxasset://fonts/Arimo-Regular.ttf"}]}"#);
        put_file(&version.join("content/fonts/Arimo-Regular.ttf"), b"arimo");
        put_file(&version.join("content/fonts/Ubuntu-Regular.ttf"), b"ubuntu");
        put_file(&version.join("content/sounds/ouch.ogg"), b"ouch");
        put_file(&version.join("content/sounds/oof.ogg"), b"oof");
        put_file(&version.join("content/sounds/action_jump.mp3"), b"jump");
        (dir, paths, version)
    }

    fn family(version: &Path) -> String {
        fs::read_to_string(version.join("content/fonts/families/Arimo.json")).unwrap()
    }

    #[test]
    fn later_choices_win_and_fonts_start_from_the_original() {
        let (dir, paths, version) = setup();
        put_file(&paths.mods().join("pack/Content/Sounds/OUCH.ogg"), b"mod ouch");
        put_file(&paths.mods().join("pack/content/sounds/action_jump.mp3"), b"mod jump");
        let custom = dir.path().join("mine.ttf");
        put_file(&custom, b"mine");

        let mut s = Setup { font: Font::File(custom.clone()), ..Default::default() };
        s.mods.push(ModChoice { name: "pack".into(), on: true });
        s.sounds.insert("Death".into(), Sound::BuiltIn("oof.ogg".into()));
        s.sounds.insert("Landing".into(), Sound::Silent);
        s.cursor.shape = Shape::Dot;
        s.flags.insert("FFlagA".into(), "True".into());
        let (files, problems) = build(&paths, &version, &s);
        assert_eq!(problems, Vec::<String>::new());
        assert_eq!(files.keys().filter(|k| k.eq_ignore_ascii_case("content/sounds/ouch.ogg")).count(), 1);
        assert_eq!(files["content/sounds/ouch.ogg"], Source::File(version.join("content/sounds/oof.ogg")));
        assert_eq!(files["content/sounds/action_jump_land.mp3"], Source::Bytes(sounds::silence()));
        assert!(files.contains_key(flags::FILE) && files.contains_key(cursor::FILES[1]));

        assert!(run(&paths, GUID, &s).unwrap().problems.is_empty());
        assert!(family(&version).contains("FastrapFont.ttf"));
        assert_eq!(fs::read(version.join("content/sounds/ouch.ogg")).unwrap(), b"oof");
        s.font = Font::BuiltIn("Ubuntu-Regular.ttf".into());
        assert!(run(&paths, GUID, &s).unwrap().problems.is_empty());
        assert!(family(&version).contains("Ubuntu-Regular.ttf"));
        assert!(!version.join("content/fonts/FastrapFont.ttf").exists());

        assert!(run(&paths, GUID, &Setup::default()).unwrap().problems.is_empty());
        assert!(family(&version).contains("Arimo-Regular.ttf"));
        assert_eq!(fs::read(version.join("content/sounds/ouch.ogg")).unwrap(), b"ouch");
        assert!(!version.join(flags::FILE).exists());
    }

    #[test]
    fn missing_things_are_sentences_not_failures() {
        let (_dir, paths, version) = setup();
        let mut s = Setup { font: Font::File("nope.ttf".into()), emoji: Emoji::File("nope.ttf".into()), sun: Some("nope.png".into()), avatar_place: Some("nope.rbxl".into()), ..Default::default() };
        s.cursor.shape = Shape::Image;
        s.sounds.insert("Death".into(), Sound::File("nope.ogg".into()));
        s.sounds.insert("Jump".into(), Sound::BuiltIn("../x".into()));
        s.sky.folder = Some("nope".into());
        s.mods.push(ModChoice { name: "gone".into(), on: true });
        let (files, problems) = build(&paths, &version, &s);
        assert!(files.is_empty());
        assert_eq!(problems.len(), 9, "{problems:?}");
        let report = run(&paths, GUID, &s).unwrap();
        assert_eq!(report.problems.len(), 9);
        assert!(load_json::<deploy::State>(&paths.state()).unwrap().applied.is_empty());
        assert!(run(&paths, "../..", &s).is_err());
    }

    #[test]
    fn a_launch_that_dies_halfway_forgets_the_old_fingerprint() {
        let (_dir, paths, _version) = setup();
        let mut s = Setup::default();
        s.sounds.insert("Death".into(), Sound::Silent);
        assert!(run(&paths, GUID, &s).unwrap().problems.is_empty());
        let applied = || load_json::<deploy::State>(&paths.state()).unwrap().applied;
        assert!(!applied().is_empty());
        let manifest = paths.originals().join(GUID).join("manifest.json");
        fs::remove_file(&manifest).unwrap();
        fs::create_dir(&manifest).unwrap();
        s.sounds.insert("Jump".into(), Sound::Silent);
        assert!(run(&paths, GUID, &s).is_err());
        assert!(applied().is_empty());
    }

    #[test]
    fn pictures_become_what_roblox_reads() {
        let (dir, paths, version) = setup();
        let picture = dir.path().join("big.png");
        image::RgbaImage::from_pixel(200, 100, image::Rgba([10, 200, 30, 128])).save(&picture).unwrap();
        let place = dir.path().join("room.rbxl");
        put_file(&place, b"room");
        let s = Setup { lock_cursor: Some(picture.clone()), sun: Some(picture), avatar_place: Some(place.clone()), flags_on: false, flags: [("FFlagA".into(), "True".into())].into(), ..Default::default() };
        let (files, problems) = build(&paths, &version, &s);
        assert!(problems.is_empty(), "{problems:?}");
        let size = |rel: &str| {
            let Source::Bytes(bytes) = &files[rel] else { panic!("{rel}") };
            (image::guess_format(bytes).unwrap(), image::load_from_memory(bytes).unwrap().width())
        };
        assert_eq!(size("content/textures/MouseLockedCursor.png"), (image::ImageFormat::Png, 64));
        assert_eq!(size("content/sky/sun.jpg"), (image::ImageFormat::Jpeg, 200));
        assert_eq!(files[AVATAR_PLACE], Source::File(place));
        assert_eq!(files.len(), 3, "no flags file while flags are off");
    }

    #[test]
    fn icons_are_colored_and_put_back() {
        let (_dir, paths, version) = setup();
        let mut s = Setup { icons: Icons { paint: Paint::One, ..Default::default() }, ..Default::default() };
        let (files, problems) = build(&paths, &version, &s);
        assert!(files.is_empty() && problems.len() == 1, "{problems:?}");
        let font = icons::tests::small_font();
        for rel in icons::FONTS {
            put_file(&version.join(rel), &font);
        }
        let voice = version.join(icons::VOICE).join("MicLight/Muted.png");
        fs::create_dir_all(voice.parent().unwrap()).unwrap();
        image::RgbaImage::from_pixel(4, 4, image::Rgba([255; 4])).save(&voice).unwrap();
        assert!(run(&paths, GUID, &s).unwrap().problems.is_empty());
        let first = fs::read(version.join(icons::FONTS[0])).unwrap();
        assert!(first != font && image::open(&voice).unwrap().into_rgba8().get_pixel(0, 0).0 == [127, 178, 255, 255]);
        // Another color starts from Roblox's own again.
        s.icons.color = "#FF0000".into();
        assert!(run(&paths, GUID, &s).unwrap().problems.is_empty());
        assert_eq!(image::open(&voice).unwrap().into_rgba8().get_pixel(0, 0).0, [255, 0, 0, 255]);
        assert!(run(&paths, GUID, &Setup::default()).unwrap().problems.is_empty());
        assert_eq!(fs::read(version.join(icons::FONTS[0])).unwrap(), font);
        assert_eq!(image::open(&voice).unwrap().into_rgba8().get_pixel(0, 0).0, [255; 4]);
    }

    #[test]
    fn monochrome_includes_bitmap_states_and_leaves_unrelated_art_alone() {
        let (_dir, paths, version) = setup();
        let mut s = Setup::default();
        crate::theme::apply(&mut s, "Fold");
        s.logo = Logo::Roblox;
        for rel in icons::FONTS {
            put_file(&version.join(rel), &icons::tests::small_font());
        }
        let icons = [
            "content/textures/ui/VoiceChat/MicLight/Muted.png",
            "content/textures/ui/TopBar/coloredlogo.png",
            "ExtraContent/textures/ui/LuaApp/icons/ic-favorite.png",
            "ExtraContent/textures/ui/LuaChat/graphic/gr-indicator-online.png",
            "ExtraContent/textures/ui/ImageSet/LuaApp/img_set_1x_1.png",
        ];
        let artwork = "ExtraContent/textures/ui/LuaApp/graphic/album_art_fallback_blue.png";
        let original = logo::encode(&image::RgbaImage::from_pixel(2, 2, image::Rgba([10, 166, 240, 191]))).unwrap();
        for rel in icons.into_iter().chain([artwork]) {
            put_file(&version.join(rel), &original);
        }
        let changed = run(&paths, GUID, &s).unwrap();
        assert!(changed.problems.is_empty(), "{changed:?}");
        for rel in icons {
            let picture = image::open(version.join(rel)).unwrap().into_rgba8();
            assert!(picture.pixels().all(|p| p[0] == p[1] && p[1] == p[2] && p[3] == 191), "{rel}");
        }
        assert_eq!(fs::read(version.join(artwork)).unwrap(), original);
        assert_eq!(run(&paths, GUID, &s).unwrap().unchanged, changed.written);
        assert_eq!(run(&paths, GUID, &Setup::default()).unwrap().restored, changed.written);
        for rel in icons {
            assert_eq!(fs::read(version.join(rel)).unwrap(), original);
        }
    }

    #[test]
    #[ignore = "needs an installed Roblox"]
    fn real_fold_icons() {
        let source = PathBuf::from(std::env::var_os("FASTRAP_TEST_ROBLOX").unwrap());
        let (_dir, paths, version) = setup();
        let mut files = icons::bitmaps(&source);
        for folder in logo::SHEETS {
            files.extend(walk(&source.join(folder)).iter().map(|path| format!("{folder}/{}", slashed(path))));
        }
        assert!(!files.is_empty());
        for rel in files.iter().map(String::as_str).chain(icons::FONTS).chain([logo::NAME, logo::SIGN, logo::font(Set::Solar)]) {
            put_file(&version.join(rel), &fs::read(source.join(rel)).unwrap());
        }
        let mut fold = Setup::default();
        crate::theme::apply(&mut fold, "Fold");
        let start = Instant::now();
        let applied = run(&paths, GUID, &fold).unwrap();
        assert!(applied.problems.is_empty(), "{applied:?}");
        println!("Fold applied in {:?}, {} changed files", start.elapsed(), applied.written);
        let start = Instant::now();
        assert_eq!(run(&paths, GUID, &fold).unwrap().unchanged, applied.written);
        println!("Repeat took {:?}, checking {} PNGs", start.elapsed(), files.len());
        for rel in &files {
            let png = image::open(version.join(rel)).unwrap().into_rgba8();
            assert!(png.pixels().all(|p| p[3] == 0 || (p[0] == p[1] && p[1] == p[2])), "{rel}");
        }
        assert_eq!(run(&paths, GUID, &Setup::default()).unwrap().restored, applied.written);
        for rel in files.iter().map(String::as_str).chain(icons::FONTS) {
            assert!(fs::read(source.join(rel)).unwrap() == fs::read(version.join(rel)).unwrap(), "{rel}");
        }
    }

    #[test]
    fn the_cursor_stands_in_for_shift_lock_only_when_asked() {
        let (dir, paths, version) = setup();
        let mut s = Setup { cursor: Cursor { shape: Shape::Cross, ..Default::default() }, ..Default::default() };
        s.cursor.on_lock = Some(false);
        assert!(!build(&paths, &version, &s).0.contains_key(LOCK_CURSOR));
        s.cursor.on_lock = None;
        let files = build(&paths, &version, &s).0;
        assert_eq!(files[LOCK_CURSOR], files[cursor::FILES[0]]);
        let picture = dir.path().join("mine.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 200, 30, 255])).save(&picture).unwrap();
        s.lock_cursor = Some(picture);
        let files = build(&paths, &version, &s).0;
        assert_ne!(files[LOCK_CURSOR], files[cursor::FILES[0]], "a picked picture wins");
        s.cursor.shape = Shape::Roblox;
        s.lock_cursor = None;
        assert!(build(&paths, &version, &s).0.is_empty());
    }

    #[test]
    fn sky_folders_take_dds_files_only() {
        let (dir, paths, version) = setup();
        let folder = dir.path().join("sky");
        for side in sky::SIDES {
            put_file(&folder.join(format!("sky512_{side}.tex")), b"DDS data");
        }
        put_file(&folder.join("sky512_up.tex"), b"\x89PNG");
        let s = Setup { sky: Sky { folder: Some(folder), ..Default::default() }, ..Default::default() };
        let (files, problems) = build(&paths, &version, &s);
        assert_eq!((files.len(), problems.len()), (5, 1), "{problems:?}");
        assert!(problems[0].contains("not supported"));
    }

    #[test]
    fn only_fastraps_own_screens_can_change_without_restarting_roblox() {
        let (_dir, paths, _) = setup();
        let print = |s: &Setup| fingerprint(&paths, GUID, s).unwrap();
        let mut s = Setup::default();
        let before = print(&s);
        s.screen.show_percent = true;
        s.loading = crate::loading::Loading::preset("Fold").unwrap();
        s.wash.on = true;
        assert_eq!(print(&s), before);
        assert_ne!(fingerprint(&paths, "version-5678", &s).unwrap(), before);
        s.roblox.insert("FramerateCap".into(), "144".into());
        assert_ne!(print(&s), before);
        s.roblox.clear();
        s.icons.set = Set::Solar;
        assert_ne!(print(&s), before);
        s.icons = Icons::default();
        s.priority = "above".into();
        assert_ne!(print(&s), before);
    }

    #[test]
    fn an_unchanged_launch_is_nearly_free() {
        let (_dir, paths, version) = setup();
        let mut s = Setup {
            sky: Sky::preset("Deep night").unwrap(),
            font: Font::BuiltIn("Ubuntu-Regular.ttf".into()),
            cursor: Cursor { shape: Shape::Target, ..Default::default() },
            ..Default::default()
        };
        for (slot, _) in sounds::SLOTS {
            s.sounds.insert(slot.into(), Sound::Silent);
        }
        s.mods.push(ModChoice { name: "pack".into(), on: true });
        for i in 0..100 {
            put_file(&paths.mods().join(format!("pack/content/textures/{i}.png")), b"x");
        }
        put_file(&paths.roblox_settings(), b"<Item class=\"UserGameSettings\"><int name=\"FramerateCap\">60</int></Item>");
        s.roblox.insert("FramerateCap".into(), "240".into());

        let start = Instant::now();
        let first = run(&paths, GUID, &s).unwrap();
        let all = start.elapsed();
        println!("first launch: {} files in {all:?}", first.written);
        assert!(first.problems.is_empty(), "{:?}", first.problems);
        assert!(fs::read_to_string(paths.roblox_settings()).unwrap().contains(">240<"));

        let start = Instant::now();
        let second = run(&paths, GUID, &s).unwrap();
        let mut took = start.elapsed();
        assert_eq!((second.written, second.unchanged), (0, first.written));
        // The best of a few, as a busy PC can hold up any single one.
        for _ in 0..4 {
            let start = Instant::now();
            run(&paths, GUID, &s).unwrap();
            took = took.min(start.elapsed());
        }
        println!("unchanged launch: {} files checked in {took:?}", second.unchanged);
        // Against the first launch, because a fixed time means something else on every PC.
        assert!(took * 5 < all, "{took:?} of {all:?}");

        // Roblox or the player replaced one of our files.
        fs::write(version.join("content/textures/7.png"), b"other").unwrap();
        assert_eq!(run(&paths, GUID, &s).unwrap().written, 1);
        // A file in a mod pack changed.
        fs::write(paths.mods().join("pack/content/textures/8.png"), b"newer").unwrap();
        assert_eq!(run(&paths, GUID, &s).unwrap().written, 1);
    }
}
