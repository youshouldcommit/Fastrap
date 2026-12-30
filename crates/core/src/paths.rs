use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::{env, fs, io};

/// Where Fastrap and Roblox keep their files. Tests point both somewhere temporary.
#[derive(Debug, Clone)]
pub struct Paths {
    pub root: PathBuf,
    pub roblox: PathBuf,
    pub local: PathBuf,
}

impl Paths {
    pub fn system() -> Self {
        let local = env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(env::temp_dir);
        Self {
            root: env::var_os("FASTRAP_HOME").map(PathBuf::from).unwrap_or_else(|| local.join("Fastrap")),
            roblox: env::var_os("FASTRAP_ROBLOX_HOME").map(PathBuf::from).unwrap_or_else(|| local.join("Roblox")),
            local,
        }
    }

    pub fn at(root: &Path) -> Self {
        Self { root: root.join("Fastrap"), roblox: root.join("Roblox"), local: root.into() }
    }

    pub fn config(&self) -> PathBuf { self.root.join("fastrap.json") }
    pub fn state(&self) -> PathBuf { self.root.join("state.json") }
    pub fn lock(&self) -> PathBuf { self.root.join("state.lock") }
    pub fn session(&self) -> PathBuf { self.root.join("session.json") }
    pub fn history(&self) -> PathBuf { self.root.join("history.jsonl") }
    pub fn recent(&self) -> PathBuf { self.root.join("recent.json") }
    pub fn log(&self) -> PathBuf { self.root.join("fastrap.log") }
    pub fn exe(&self) -> PathBuf { self.root.join("Fastrap.exe") }
    pub fn versions(&self) -> PathBuf { self.root.join("versions") }
    pub fn originals(&self) -> PathBuf { self.root.join("originals") }
    pub fn mods(&self) -> PathBuf { self.root.join("mods") }
    pub fn files(&self) -> PathBuf { self.root.join("files") }
    pub fn cache(&self) -> PathBuf { self.root.join("cache") }
    pub fn roblox_logs(&self) -> PathBuf { self.roblox.join("logs") }
    pub fn roblox_settings(&self) -> PathBuf { self.roblox.join("GlobalBasicSettings_13.xml") }
}

/// Writes through a temporary file, so a crash never leaves half a file behind.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let tmp = path.with_file_name(name);
    let mut file = fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    // The new name must never reach the disk before the content does.
    file.sync_all()?;
    drop(file);
    fs::rename(&tmp, path)
}

/// Turns a path from a zip, mod pack or shared file into a safe relative path.
/// Returns `None` for anything that could leave the folder it is meant for.
pub fn safe_relative(raw: &str) -> Option<PathBuf> {
    let clean = raw.replace('\\', "/");
    if clean.contains(':') || clean.starts_with('/') || clean.contains('\0') {
        return None;
    }
    let mut out = PathBuf::new();
    for part in Path::new(&clean).components() {
        match part {
            Component::Normal(p) => {
                let text = p.to_str()?;
                if text.ends_with('.') || text.ends_with(' ') {
                    return None;
                }
                out.push(p);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

/// Every file below `dir`, as paths relative to it.
pub fn walk(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(next) = open.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            match entry.file_type() {
                Ok(t) if t.is_dir() => open.push(path),
                Ok(t) if t.is_file() => found.extend(path.strip_prefix(dir).map(Path::to_path_buf)),
                _ => {}
            }
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_paths_are_refused() {
        for bad in ["../x", "a/../../x", "C:\\x", "/x", "\\\\server\\x", "a/..", "", "x:stream", "dir./x"] {
            assert_eq!(safe_relative(bad), None, "{bad}");
        }
        assert_eq!(safe_relative("content\\fonts\\a.ttf"), Some(PathBuf::from("content/fonts/a.ttf")));
        assert_eq!(safe_relative("./a.txt"), Some(PathBuf::from("a.txt")));
    }
}
