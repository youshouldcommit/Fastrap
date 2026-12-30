use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Sound {
    Roblox,
    /// Another sound that ships with Roblox, by file name.
    BuiltIn(String),
    File(PathBuf),
    Silent,
}

pub const DIR: &str = "content/sounds";

/// What the player hears, and the file Roblox plays for it.
pub const SLOTS: [(&str, &str); 10] = [
    ("Death", "ouch.ogg"),
    ("Footsteps", "action_footsteps_plastic.mp3"),
    ("Jump", "action_jump.mp3"),
    ("Landing", "action_jump_land.mp3"),
    ("Falling", "action_falling.ogg"),
    ("Swimming", "action_swim.mp3"),
    ("Splash", "impact_water.mp3"),
    ("Explosion", "impact_explosion_03.mp3"),
    ("Getting up", "action_get_up.mp3"),
    ("Volume slider", "volume_slider.ogg"),
];

impl Sound {
    pub fn label(&self) -> String {
        match self {
            Sound::Roblox => "Roblox default".into(),
            Sound::BuiltIn(f) if f == "oof.ogg" => "Classic oof".into(),
            Sound::BuiltIn(f) => f.clone(),
            Sound::File(p) => p.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
            Sound::Silent => "Silent".into(),
        }
    }
}

/// A tenth of a second of silence. Roblox looks at the content, not the extension.
pub fn silence() -> Vec<u8> {
    let samples = 2205u32;
    let mut wav = Vec::with_capacity(44 + samples as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + samples).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(22_050u32.to_le_bytes());
    wav.extend(22_050u32.to_le_bytes());
    wav.extend(1u16.to_le_bytes());
    wav.extend(8u16.to_le_bytes());
    wav.extend(b"data");
    wav.extend(samples.to_le_bytes());
    wav.resize(44 + samples as usize, 128);
    wav
}
