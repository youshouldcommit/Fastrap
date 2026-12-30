//! `.fastrap` files: a zip with `setup.json` and the pictures, sounds and fonts it uses.

use crate::config::{Look, Setup};
use crate::fonts::{Emoji, Font};
use crate::hud::Hud;
use crate::paths::{Paths, safe_relative, write_atomic};
use crate::sounds::Sound;
use crate::{Context, Error, Result, sky};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

const KEEP_LIMIT: u64 = 200 * 1024 * 1024;
const UNPACKED_LIMIT: u64 = 300 * 1024 * 1024;
const JSON_LIMIT: u64 = 4 * 1024 * 1024;
const ALLOWED: [&str; 11] = ["png", "jpg", "jpeg", "ttf", "otf", "ogg", "mp3", "wav", "tex", "dds", "ico"];
const DAMAGED: &str = "This file is not a Fastrap setup, or it is damaged";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shared {
    pub setup: Option<Setup>,
    pub look: Option<Look>,
    pub hud: Option<Hud>,
}

fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

fn allowed(path: &Path) -> bool {
    ALLOWED.contains(&extension(path).as_str())
}

fn short_hash(bytes: &[u8]) -> String {
    Md5::digest(bytes).iter().take(4).map(|b| format!("{b:02x}")).collect()
}

fn read_limited(source: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    source.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(format!("It is larger than {} MB", limit / 1024 / 1024).as_str().into());
    }
    Ok(bytes)
}

/// Copies a file the player picked into `files/`, so moving the original breaks nothing.
pub fn keep(paths: &Paths, source: &Path) -> Result<PathBuf> {
    let what = || format!("Could not keep a copy of {}", source.display());
    let bytes = File::open(source).map_err(Into::into).and_then(|f| read_limited(f, KEEP_LIMIT)).context(what())?;
    let stem = source.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    store(paths, &stem, &extension(source), &bytes).context(what())
}

fn store(paths: &Paths, stem: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    let hash = short_hash(bytes);
    // A file that has been through here before already carries its hash.
    let stem = stem.strip_suffix(&format!("-{hash}")).unwrap_or(stem);
    let clean: String = stem.chars().filter(|c| c.is_alphanumeric() || " -_.".contains(*c)).take(60).collect();
    let clean = match clean.trim_matches([' ', '.']) {
        "" => "file",
        clean => clean,
    };
    let dot = if ext.is_empty() { "" } else { "." };
    let target = paths.files().join(format!("{clean}-{hash}{dot}{ext}"));
    if !fs::read(&target).is_ok_and(|old| old == bytes) {
        write_atomic(&target, bytes)?;
    }
    Ok(target)
}

struct Packer {
    zip: ZipWriter<File>,
    count: usize,
    bytes: u64,
}

impl Packer {
    fn folder(&mut self) -> String {
        self.count += 1;
        format!("files/{}", self.count)
    }

    fn entry(&mut self, name: &str, bytes: &[u8]) -> Result<()> {
        self.bytes = self.bytes.saturating_add(bytes.len() as u64);
        if self.bytes > UNPACKED_LIMIT {
            return Err("This setup uses more than 300 MB of files, which is too large to share".into());
        }
        self.zip.start_file(name, SimpleFileOptions::default())?;
        self.zip.write_all(bytes)?;
        Ok(())
    }

    fn file(&mut self, folder: &str, source: &Path) -> Result<String> {
        let bytes = File::open(source)
            .map_err(Into::into)
            .and_then(|f| read_limited(f, KEEP_LIMIT))
            .context(format!("Could not read {}. Pick it again, then export", source.display()))?;
        let name = source.file_name().unwrap_or_default().to_string_lossy();
        let inside = format!("{folder}/{name}");
        self.entry(&inside, &bytes)?;
        Ok(inside)
    }

    /// Where the file ends up inside the zip, or `None` for a kind that is not shared.
    fn add(&mut self, source: &Path) -> Result<Option<PathBuf>> {
        if !allowed(source) {
            return Ok(None);
        }
        let folder = self.folder();
        Ok(Some(self.file(&folder, source)?.into()))
    }

    fn setup(&mut self, setup: &mut Setup) -> Result<()> {
        private(setup);
        for picture in pictures(setup) {
            // A picture left over from an earlier choice is not worth failing for.
            *picture = match picture.take().filter(|p| p.is_file()) {
                Some(path) => self.add(&path)?,
                None => None,
            };
        }
        if let Some(source) = setup.sky.folder.take() {
            let folder = self.folder();
            for side in sky::SIDES {
                let name = format!("sky512_{side}");
                let found = ["tex", "dds"].iter().map(|e| source.join(format!("{name}.{e}"))).find(|p| p.is_file());
                let from = found.ok_or_else(|| Error(format!("The sky folder {} has no {name} picture", source.display())))?;
                let bytes = File::open(&from).map_err(Into::into).and_then(|f| read_limited(f, KEEP_LIMIT))?;
                self.entry(&format!("{folder}/{name}.tex"), &bytes)?;
            }
            setup.sky.folder = Some(folder.into());
        }
        if let Font::File(path) = &setup.font {
            setup.font = self.add(path)?.map_or(Font::Roblox, Font::File);
        }
        if let Emoji::File(path) = &setup.emoji {
            setup.emoji = self.add(path)?.map_or(Emoji::Roblox, Emoji::File);
        }
        for (slot, sound) in std::mem::take(&mut setup.sounds) {
            let sound = match sound {
                Sound::File(path) => self.add(&path)?.map(Sound::File),
                other => Some(other),
            };
            if let Some(sound) = sound {
                setup.sounds.insert(slot, sound);
            }
        }
        Ok(())
    }
}

/// What never leaves this PC and is never taken from someone else's file: anything that
/// starts a program, and files Roblox would run.
fn private(setup: &mut Setup) {
    setup.apps.clear();
    setup.mods.clear();
    setup.avatar_place = None;
}

fn pictures(setup: &mut Setup) -> [&mut Option<PathBuf>; 9] {
    [
        &mut setup.cursor.image, &mut setup.lock_cursor, &mut setup.text_cursor, &mut setup.sun, &mut setup.moon, &mut setup.window_icon,
        &mut setup.screen.logo, &mut setup.screen.picture, &mut setup.loading.picture,
    ]
}

pub fn export(shared: &Shared, to: &Path) -> Result<()> {
    let mut name = to.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let tmp = to.with_file_name(name);
    let done = pack(shared, &tmp).and_then(|()| Ok(fs::rename(&tmp, to)?));
    if done.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    done.context("Could not export the setup")
}

fn pack(shared: &Shared, to: &Path) -> Result<()> {
    let mut shared = shared.clone();
    let mut packer = Packer { zip: ZipWriter::new(File::create(to)?), count: 0, bytes: 0 };
    if let Some(setup) = &mut shared.setup {
        packer.setup(setup)?;
    }
    packer.entry("setup.json", &serde_json::to_vec_pretty(&shared)?)?;
    packer.zip.finish()?;
    Ok(())
}

struct Unpacker<'a> {
    paths: &'a Paths,
    zip: ZipArchive<File>,
    left: u64,
}

/// A single file or folder name that cannot lead anywhere else.
fn plain_name(name: &str) -> bool {
    safe_relative(name).is_some_and(|p| p.as_os_str() == name && p.components().count() == 1)
}

impl Unpacker<'_> {
    /// The zip entry name for a path in a shared setup. Anything that is not inside `files/` is refused.
    fn inside(raw: &Path) -> Option<String> {
        let safe = safe_relative(raw.to_str()?)?;
        let name = safe.to_str()?.replace('\\', "/");
        name.starts_with("files/").then_some(name)
    }

    fn read(&mut self, name: &str) -> Result<Vec<u8>> {
        let entry = self.zip.by_name(name).context(DAMAGED)?;
        let bytes = read_limited(entry, self.left.min(KEEP_LIMIT)).context("This setup is too large or damaged")?;
        self.left -= bytes.len() as u64;
        Ok(bytes)
    }

    fn file(&mut self, raw: &Path) -> Result<Option<PathBuf>> {
        let Some(name) = Self::inside(raw).filter(|_| allowed(raw)) else { return Ok(None) };
        let bytes = self.read(&name)?;
        let stem = raw.file_stem().unwrap_or_default().to_string_lossy();
        store(self.paths, &stem, &extension(raw), &bytes).map(Some)
    }

    /// A sky keeps its six file names, so it gets a folder of its own instead of going through `store`.
    fn sky(&mut self, raw: &Path) -> Result<Option<PathBuf>> {
        let Some(folder) = Self::inside(raw) else { return Ok(None) };
        let mut sides = Vec::new();
        let mut all = Md5::new();
        for side in sky::SIDES {
            let file = format!("sky512_{side}.tex");
            let bytes = self.read(&format!("{folder}/{file}"))?;
            all.update(&bytes);
            sides.push((file, bytes));
        }
        let hash: String = all.finalize().iter().take(4).map(|b| format!("{b:02x}")).collect();
        let target = self.paths.files().join(format!("sky-{hash}"));
        for (file, bytes) in sides {
            write_atomic(&target.join(file), &bytes)?;
        }
        Ok(Some(target))
    }

    fn setup(&mut self, setup: &mut Setup) -> Result<()> {
        private(setup);
        for picture in pictures(setup) {
            if let Some(path) = picture.take() {
                *picture = self.file(&path)?;
            }
        }
        if let Some(folder) = setup.sky.folder.take() {
            setup.sky.folder = self.sky(&folder)?;
        }
        setup.font = match std::mem::take(&mut setup.font) {
            Font::File(path) => self.file(&path)?.map_or(Font::Roblox, Font::File),
            Font::BuiltIn(name) if !plain_name(&name) => Font::Roblox,
            other => other,
        };
        if let Emoji::File(path) = &setup.emoji {
            setup.emoji = self.file(path)?.map_or(Emoji::Roblox, Emoji::File);
        }
        for (slot, sound) in std::mem::take(&mut setup.sounds) {
            let sound = match sound {
                Sound::File(path) => self.file(&path)?.map(Sound::File),
                Sound::BuiltIn(name) if !plain_name(&name) => None,
                other => Some(other),
            };
            if let Some(sound) = sound {
                setup.sounds.insert(slot, sound);
            }
        }
        Ok(())
    }
}

/// Helper apps and anything else that could run a program are removed from what comes in.
pub fn import(paths: &Paths, from: &Path) -> Result<Shared> {
    let file = File::open(from).context("Could not open the setup file")?;
    let zip = ZipArchive::new(file).context(DAMAGED)?;
    let mut unpacker = Unpacker { paths, zip, left: UNPACKED_LIMIT };
    let json = read_limited(unpacker.zip.by_name("setup.json").context(DAMAGED)?, JSON_LIMIT).context(DAMAGED)?;
    let mut shared: Shared = serde_json::from_slice(&json).context(DAMAGED)?;
    if let Some(setup) = &mut shared.setup {
        unpacker.setup(setup)?;
        crate::theme::renew(setup);
    }
    Ok(shared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{HelperApp, ModChoice};
    use crate::cursor::{Cursor, Shape};
    use crate::sky::Sky;

    #[test]
    fn keep_names_by_content() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let source = dir.path().join("My Cursor.PNG");
        fs::write(&source, b"abc").unwrap();
        let kept = keep(&paths, &source).unwrap();
        assert_eq!(kept, paths.files().join("My Cursor-90015098.png"));
        assert_eq!(keep(&paths, &kept).unwrap(), kept);
        assert!(keep(&paths, &dir.path().join("gone.png")).is_err());
    }

    #[test]
    fn a_setup_travels_to_another_pc() {
        let here = tempfile::tempdir().unwrap();
        let there = tempfile::tempdir().unwrap();
        let file = |name: &str| {
            let path = here.path().join(name);
            fs::write(&path, name).unwrap();
            path
        };
        let sky = here.path().join("sky");
        fs::create_dir(&sky).unwrap();
        for side in sky::SIDES {
            fs::write(sky.join(format!("sky512_{side}.tex")), side).unwrap();
        }
        let mut setup = Setup {
            cursor: Cursor { shape: Shape::Image, image: Some(file("c.png")), ..Default::default() },
            sky: Sky { folder: Some(sky), ..Default::default() },
            font: Font::File(file("f.ttf")),
            window_icon: Some(file("tool.exe")),
            moon: Some(here.path().join("deleted.png")),
            avatar_place: Some(file("room.rbxl")),
            apps: vec![HelperApp::default()],
            mods: vec![ModChoice { name: "Pack".into(), on: true }],
            ..Default::default()
        };
        setup.screen.picture = Some(file("p.jpg"));
        setup.sounds.insert("Jump".into(), Sound::File(file("j.ogg")));
        setup.sounds.insert("Death".into(), Sound::Silent);
        let shared = Shared { setup: Some(setup), look: Some(Look::default()), hud: Some(Hud::default()) };
        let out = here.path().join("a.fastrap");
        export(&shared, &out).unwrap();
        let mut zip = ZipArchive::new(File::open(&out).unwrap()).unwrap();
        let mut json = String::new();
        zip.by_name("setup.json").unwrap().read_to_string(&mut json).unwrap();
        assert!(!json.contains("tool.exe") && !json.contains("Temp"), "{json}");

        let paths = Paths::at(there.path());
        let got = import(&paths, &out).unwrap();
        assert_eq!(got.look, shared.look);
        let setup = got.setup.unwrap();
        assert!(setup.apps.is_empty() && setup.mods.is_empty() && setup.window_icon.is_none() && setup.moon.is_none() && setup.avatar_place.is_none());
        let image = setup.cursor.image.unwrap();
        assert!(image.starts_with(paths.files()) && fs::read(image).unwrap() == b"c.png");
        assert_eq!(fs::read(setup.screen.picture.unwrap()).unwrap(), b"p.jpg");
        assert_eq!(fs::read(setup.sky.folder.unwrap().join("sky512_up.tex")).unwrap(), b"up");
        assert!(matches!(&setup.font, Font::File(p) if p.starts_with(paths.files())));
        assert!(matches!(&setup.sounds["Jump"], Sound::File(p) if p.starts_with(paths.files())));
        assert_eq!(setup.sounds["Death"], Sound::Silent);
    }

    #[test]
    fn hostile_files_bring_nothing_in() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let path = dir.path().join("bad.fastrap");
        let write = |json: &str| {
            let mut zip = ZipWriter::new(File::create(&path).unwrap());
            for (name, bytes) in [("setup.json", json), ("files/a.exe", "x"), ("files/../b.png", "x")] {
                zip.start_file(name, SimpleFileOptions::default()).unwrap();
                zip.write_all(bytes.as_bytes()).unwrap();
            }
            zip.finish().unwrap();
        };
        write(r#"{"setup":{"window_icon":"files/a.exe","font":{"File":"C:\\Windows\\win.ini"},"avatar_place":"files/a.rbxl",
            "cursor":{"image":"files/../b.png"},"screen":{"logo":"C:\\x.png"},"sounds":{"Jump":{"BuiltIn":"..\\..\\x"}},
            "apps":[{"path":"calc.exe"}],"mods":[{"name":"..","on":true}]}}"#);
        assert_eq!(import(&paths, &path).unwrap().setup.unwrap(), Setup::default());
        assert!(!paths.files().exists());
        write("nonsense");
        assert!(import(&paths, &path).is_err());
        fs::write(&path, b"not a zip").unwrap();
        assert!(import(&paths, &path).is_err());
    }
}
