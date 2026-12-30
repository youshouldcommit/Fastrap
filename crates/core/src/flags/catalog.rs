//! The bundled allowlist, in browsing order. A refreshed list controls eligibility,
//! including flags added or retired between releases of Fastrap.

use super::{D3D11, DPI, FRM, GRASS_MAX, GRASS_MIN, GRASS_MOVE, LODS, MSAA, OPENGL, SKY_GRAY, TEXTURE, TEXTURE_ON, VOXELS, VULKAN};
use crate::{Error, Result};

pub struct Flag {
    pub name: &'static str,
    pub title: &'static str,
    pub help: &'static str,
    pub values: Values,
}

impl Flag {
    /// Common names people use in guides that are missing from the technical keys.
    pub fn keywords(&self) -> &'static str {
        match self.name {
            MSAA => "anti aliasing anti-aliasing antialiasing",
            TEXTURE | TEXTURE_ON => "vram resolution",
            FRM => "graphics render distance draw distance",
            D3D11 => "directx dx11",
            DPI => "windows scale blurry",
            SKY_GRAY => "grey",
            VOXELS => "shadows lights",
            _ if LODS.contains(&self.name) => "lod mesh geometry",
            _ => "",
        }
    }
}

#[derive(Clone, Copy)]
pub enum Values {
    Choices(&'static [&'static str]),
    /// Limits for the picker, consistent with the Graphics controls. JSON stays unrestricted.
    Number { min: i32, max: i32, examples: &'static [&'static str] },
    Text,
}

impl Values {
    pub fn picks(self) -> &'static [&'static str] {
        match self {
            Self::Choices(options) => options,
            Self::Number { examples, .. } => examples,
            Self::Text => &[],
        }
    }

    pub(crate) fn validate(self, value: &str) -> Result<String> {
        let value = value.trim();
        match self {
            Self::Choices(options) => options.iter().find(|v| v.eq_ignore_ascii_case(value))
                .map(|v| v.to_string()).ok_or_else(|| "Choose a value from the list.".into()),
            Self::Number { min, max, .. } => value.parse::<i32>().ok().filter(|v| (min..=max).contains(v))
                .map(|v| v.to_string()).ok_or_else(|| Error(format!("Enter a whole number from {min} to {max}."))),
            Self::Text if value.is_empty() => Err("Give the flag a value, such as True or 240.".into()),
            Self::Text => Ok(value.into()),
        }
    }
}

pub fn description(name: &str) -> Option<&'static Flag> {
    CATALOG.iter().find(|flag| flag.name == name)
}

/// Newly allowed flags have a known type even before we can document their effect.
pub fn values(name: &str) -> Values {
    if let Some(flag) = description(name) {
        return flag.values;
    }
    let prefix = name.trim_start_matches(['D', 'S']);
    if prefix.starts_with("FFlag") {
        SWITCH
    } else if prefix.starts_with("FInt") || prefix.starts_with("FLog") {
        Values::Number { min: i32::MIN, max: i32::MAX, examples: &[] }
    } else {
        Values::Text
    }
}

const SWITCH: Values = Values::Choices(&["True", "False"]);
const GRASS: Values = Values::Number { min: 0, max: 1000, examples: &["0", "100", "300"] };
const RENDERER: &str = "True requests this renderer and clears the other two preferences. False removes the preference. Roblox can fall back if your GPU lacks support.";
const DETAIL: &str = "Distance in studs where a CSG union switches between these detail levels. Higher values keep the finer shape visible farther away.";

const fn detail(index: usize, title: &'static str, examples: &'static [&'static str]) -> Flag {
    Flag { name: LODS[index], title, help: DETAIL, values: Values::Number { min: 0, max: 4000, examples } }
}

pub const CATALOG: &[Flag] = &[
    Flag {
        name: MSAA, title: "Smooth edges",
        help: "MSAA smooths jagged edges. 1 turns it off. 2 and 4 take more samples per pixel for smoother edges at a higher GPU cost.",
        values: Values::Choices(&["1", "2", "4"]),
    },
    Flag {
        name: TEXTURE, title: "Texture quality",
        help: "Choose 0 for the blurriest textures or 3 for the sharpest. Higher levels use more video memory. Picking a level also enables the override.",
        values: Values::Choices(&["0", "1", "2", "3"]),
    },
    Flag {
        name: TEXTURE_ON, title: "Use texture override",
        help: "True applies the texture level you picked. False lets Roblox choose the quality without deleting your level.",
        values: SWITCH,
    },
    Flag {
        name: FRM, title: "Force a quality level",
        help: "Overrides the in-game slider with a fixed rendering level from 1 to 21. Higher levels can draw more distant detail and add effects.",
        values: Values::Number { min: 1, max: 21, examples: &["1", "10", "21"] },
    },
    Flag {
        name: DPI, title: "Ignore display scaling",
        help: "True draws at full resolution when Windows scaling exceeds 100%. This can sharpen the picture and increase GPU use. False allows scaling.",
        values: SWITCH,
    },
    Flag {
        name: "FFlagHandleAltEnterFullscreenManually", title: "Alt+Enter fullscreen",
        help: "True asks Roblox to handle Alt+Enter. False leaves fullscreen switching to the system where supported. Some versions ignore this shortcut.",
        values: SWITCH,
    },
    Flag { name: D3D11, title: "Direct3D 11", help: RENDERER, values: SWITCH },
    Flag { name: VULKAN, title: "Vulkan", help: RENDERER, values: SWITCH },
    Flag { name: OPENGL, title: "OpenGL", help: RENDERER, values: SWITCH },
    Flag {
        name: SKY_GRAY, title: "Plain gray sky",
        help: "True replaces the game's skybox with a flat gray sky. False lets the game draw its own sky.",
        values: SWITCH,
    },
    Flag {
        name: VOXELS, title: "Freeze lighting updates",
        help: "True pauses updates to older voxel lighting. Shadows can stay in place when objects move. False resumes updates.",
        values: SWITCH,
    },
    Flag {
        name: GRASS_MIN, title: "Minimum grass distance",
        help: "Sets the lower limit in studs for terrain grass draw distance. Keep it at or below the maximum. Set both distances to 0 to hide grass.",
        values: GRASS,
    },
    Flag {
        name: GRASS_MAX, title: "Maximum grass distance",
        help: "Sets the upper limit in studs for terrain grass draw distance. Higher values show grass farther away. Set both distances to 0 to hide grass.",
        values: GRASS,
    },
    Flag {
        name: GRASS_MOVE, title: "Grass movement",
        help: "Controls grass sway when Reduce Motion is on. 0 keeps grass still. Higher values up to 100 allow more movement.",
        values: Values::Number { min: 0, max: 100, examples: &["0", "50", "100"] },
    },
    detail(0, "CSG detail 0–1", &["0", "100", "250"]),
    detail(1, "CSG detail 1–2", &["0", "200", "500"]),
    detail(2, "CSG detail 2–3", &["0", "300", "750"]),
    detail(3, "CSG detail 3–4", &["0", "400", "1000"]),
];
