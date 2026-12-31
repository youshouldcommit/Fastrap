//! A renderer can only be selected before Roblox starts. Compare normal visits to
//! the same place, reversing the order for confirmation. Never edit the saved setup.

use crate::config::{Config, Setup};
use crate::flags::{Allowlist, D3D11, OPENGL, VULKAN};
use crate::paths::Paths;
use crate::speed::{self, Reading, Speed};
use crate::{Result, gbs, history, prepare, recent, session};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Api {
    Direct3D,
    Vulkan,
}

impl Api {
    fn other(self) -> Self {
        match self {
            Self::Direct3D => Self::Vulkan,
            Self::Vulkan => Self::Direct3D,
        }
    }

    fn id(self) -> &'static str {
        match self {
            Self::Direct3D => "d3d11",
            Self::Vulkan => "vulkan",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
struct Target {
    adapter: (u32, u32),
    size: (u32, u32),
    fast_cores: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cpu_layout: Option<crate::system::CoreLayout>,
}

/// Only numeric device and target information from the player's own graphics log.
/// A requested preference alone does not tell us which API actually started.
#[derive(Debug, Default)]
pub struct Graphics {
    device: Option<(Api, (u32, u32))>,
    size: Option<(u32, u32)>,
    changed: bool,
}

impl Graphics {
    pub fn observe(&mut self, line: &str, playing: bool) {
        for (prefix, api) in [("D3D11 Adapter: Vendor ", Api::Direct3D), ("Vulkan Device: Vendor ", Api::Vulkan)] {
            if let Some(rest) = line.strip_prefix(prefix) {
                let mut parts = rest.split_whitespace();
                let number = |s: &str| u32::from_str_radix(s, 16).ok();
                let vendor = parts.next().and_then(number);
                let label = parts.next();
                let model = parts.next().and_then(number);
                if let (Some(vendor), Some("Device"), Some(model)) = (vendor, label, model) {
                    let next = (api, (vendor, model));
                    self.changed |= playing && self.device.is_some_and(|old| old != next);
                    self.device = Some(next);
                }
                return;
            }
        }
        if let Some(rest) = line.strip_prefix("SceneManager: resizing main targets to ")
            && let Some((x, y)) = rest.split_once('x')
            && let (Ok(w), Ok(h)) = (x.parse::<u32>(), y.parse::<u32>())
            && w > 0 && h > 0
        {
            self.changed |= playing && self.size.is_some_and(|old| old != (w, h));
            self.size = Some((w, h));
        }
    }
}

fn enabled(setup: &Setup, name: &str) -> bool {
    setup.flags.get(name).is_some_and(|value| value.eq_ignore_ascii_case("true"))
}

pub fn available(config: &Config) -> bool {
    config.follow_games && (config.keep_history || config.remember_servers) && config.measure_speed && config.setup.flags_on
        && !enabled(&config.setup, OPENGL)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
enum Step {
    First,
    Second(Reading),
    Third(Reading, Reading),
    Fourth(Reading, Reading, Reading),
    Keep(Api),
    Stop,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Trial {
    key: String,
    baseline: Api,
    target: Option<Target>,
    step: Step,
    /// The same process can visit a place several times. Count it only once.
    started: u64,
}

impl Trial {
    fn requested(&self) -> Api {
        match self.step {
            Step::Second(_) | Step::Third(..) => self.baseline.other(),
            Step::Keep(api) => api,
            _ => self.baseline,
        }
    }

    pub fn status(&self) -> &'static str {
        match self.step {
            Step::Keep(Api::Direct3D) => "Renderer test kept Direct3D 11",
            Step::Keep(Api::Vulkan) => "Renderer test kept Vulkan",
            Step::Stop => "Renderer test stopped",
            _ => "Renderer test in progress",
        }
    }

    pub fn apply(&self, setup: &mut Setup) {
        if self.step != Step::Stop {
            let flag = if self.requested() == Api::Vulkan { VULKAN } else { D3D11 };
            setup.flags.remove(D3D11);
            setup.flags.remove(VULKAN);
            setup.flags.insert(flag.into(), "True".into());
        }
    }

    /// Called once for the game named in the launch link, even if it was followed
    /// by a teleport. Unconfirmed renderers and different displays cannot win.
    pub fn finish(&mut self, graphics: &Graphics, speed: Option<&mut Speed>) {
        if self.step == Step::Stop {
            return;
        }
        let (Some((api, adapter)), Some(size), Some(speed)) = (graphics.device, graphics.size, speed) else {
            self.step = Step::Stop;
            return;
        };
        speed.setup.insert("renderer".into(), api.id().into());
        let target = Target { adapter, size, fast_cores: speed.fast_cores, cpu_layout: speed.cpu_layout };
        if graphics.changed || self.requested() != api || self.target.is_some_and(|before| before != target) {
            self.step = Step::Stop;
            return;
        }
        if speed.seconds < speed::ENOUGH {
            return;
        }
        self.target = Some(target);
        let current = Reading { fps: speed.fps, low: speed.low };
        self.step = match self.step {
            Step::First => Step::Second(current),
            Step::Second(a) if !speed::better(&[(a, current)]) => Step::Keep(self.baseline),
            Step::Second(a) => Step::Third(a, current),
            Step::Third(a, b) => Step::Fourth(a, b, current),
            Step::Fourth(a, b, c) => {
                let won = speed::better(&[(a, b), (current, c)]);
                Step::Keep(if won { self.baseline.other() } else { self.baseline })
            }
            Step::Keep(api) => Step::Keep(api),
            Step::Stop => Step::Stop,
        };
    }

    pub fn begin(&mut self, started: u64) {
        self.started = started;
    }
}

/// Include Roblox's own choices when the launcher doesn't override them.
fn key(paths: &Paths, config: &Config, guid: &str) -> Result<String> {
    let mut key = prepare::fingerprint(paths, guid, &config.setup)?;
    let xml = match std::fs::read_to_string(paths.roblox_settings()) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(_) => return Err("Could not check Roblox graphics settings. The renderer test was skipped".into()),
    };
    for name in ["FramerateCap", "SavedQualityLevel", "GraphicsOptimizationMode", "Fullscreen"] {
        if !config.setup.roblox.contains_key(name) {
            let value = gbs::read(&xml, name).unwrap_or_default();
            if value.len() > 10 || !value.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return Err("Roblox graphics settings changed format. The renderer test was skipped".into());
            }
            key.push('/');
            key.push_str(&value);
        }
    }
    Ok(format!("{key}/{:?}/{}", config.overlay_mode(), config.hud_on))
}

/// Start only on a direct game launch. An app-menu launch can't know which
/// experience will be played and must not borrow another game's choice.
pub fn plan(paths: &Paths, config: &Config, guid: &str, place: Option<u64>, last: &session::Session) -> Result<Option<Trial>> {
    let Some(place) = place.filter(|&place| place != 0 && config.renderer_test && available(config)) else { return Ok(None) };
    let allow = Allowlist::load(paths);
    if !allow.allows(D3D11) || !allow.allows(VULKAN) {
        return Ok(None);
    }
    let key = key(paths, config, guid)?;
    let prior = if config.keep_history {
        history::sessions(paths, 200).into_iter().find(|s| s.server.place == place && s.renderer.is_some()).and_then(|s| s.renderer)
    } else if paths.recent().try_exists()? {
        recent::load(paths)?.servers.into_iter().find(|v| v.server.place == place && v.renderer.is_some()).and_then(|v| v.renderer)
    } else {
        None
    };
    let baseline = if enabled(&config.setup, VULKAN) { Api::Vulkan } else { Api::Direct3D };
    let mut trial = prior.filter(|t| t.key == key && t.baseline == baseline)
        .unwrap_or(Trial { key, baseline, target: None, step: Step::First, started: 0 });
    // A crash or missing frame counter must never strand the next launch on a bad API.
    if !last.forwarded && last.place == Some(place) && last.renderer.as_ref().is_some_and(|t| {
        t.key == trial.key && t.requested() != baseline && t.started != trial.started
    }) {
        trial.step = Step::Stop;
    }
    Ok(Some(trial))
}

#[cfg(test)]
mod tests;
