//! Skies. Roblox's default sky is six 1024x1024 DXT1 textures with 11 mip levels.

use crate::cursor::parse_color;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sky {
    pub name: String,
    pub top: String,
    pub middle: String,
    pub bottom: String,
    /// 0 to 1.
    pub stars: f32,
    /// A folder with six `sky512_*.tex` files, used instead of the colours.
    pub folder: Option<PathBuf>,
}

impl Default for Sky {
    fn default() -> Self {
        Self::preset("Roblox default").unwrap()
    }
}

pub const SIDES: [&str; 6] = ["ft", "bk", "lf", "rt", "up", "dn"];
pub const DIR: &str = "PlatformContent/pc/textures/sky";
const SIZE: usize = 1024;

impl Sky {
    pub const PRESETS: [&str; 9] = [
        "Roblox default", "Late sunset", "Clear day", "Deep night", "Overcast", "Vapor", "Mint morning", "Red planet", "Black void",
    ];

    pub fn preset(name: &str) -> Option<Sky> {
        let (top, middle, bottom, stars) = match name {
            "Roblox default" => ("#3E78C9", "#8FBDEB", "#DCEBF7", 0.0),
            "Late sunset" => ("#3F5F9E", "#E79A78", "#F6D3A4", 0.0),
            "Clear day" => ("#2A6FD0", "#7DB7F2", "#D6EEFF", 0.0),
            "Deep night" => ("#070A1F", "#161D45", "#3A3F78", 0.6),
            "Overcast" => ("#7F8B97", "#A9B2BA", "#D3D8DB", 0.0),
            "Vapor" => ("#2B1055", "#B0509F", "#FFB38A", 0.25),
            "Mint morning" => ("#5FA8A0", "#B8E3CF", "#FFF3D6", 0.0),
            "Red planet" => ("#3A1210", "#A3452B", "#F0A56B", 0.15),
            "Black void" => ("#000000", "#000000", "#0A0A0F", 0.0),
            _ => return None,
        };
        Some(Sky {
            name: name.into(),
            top: top.into(),
            middle: middle.into(),
            bottom: bottom.into(),
            stars,
            folder: None,
        })
    }

    pub fn is_roblox(&self) -> bool {
        self.folder.is_none() && self.name == "Roblox default"
    }

    pub fn file(side: &str) -> String {
        format!("{DIR}/sky512_{side}.tex")
    }

    /// Colour in a direction. `up` is 1 straight up, 0 at the horizon, -1 straight down.
    fn color(&self, stops: &[[f32; 3]; 3], up: f32) -> [f32; 3] {
        let [top, middle, bottom] = stops;
        let t = up.clamp(0.0, 1.0).sqrt();
        let (a, b, k) = if t < 0.45 { (bottom, middle, t / 0.45) } else { (middle, top, (t - 0.45) / 0.55) };
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * k)
    }

    /// One side of the sky box, as a finished texture file.
    pub fn texture(&self, side: &str) -> Vec<u8> {
        let stops = [&self.top, &self.middle, &self.bottom]
            .map(|c| parse_color(c).unwrap_or([0, 0, 0, 255]))
            .map(|c| [c[0] as f32, c[1] as f32, c[2] as f32]);
        let flat = side == "up" || side == "dn";
        let mut px = vec![[0u8; 3]; SIZE * SIZE];
        for y in 0..SIZE {
            let v = 1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0;
            for x in 0..SIZE {
                let u = (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0;
                let len = (u * u + v * v + 1.0).sqrt();
                let up = if flat { if side == "up" { 1.0 / len } else { -1.0 / len } } else { v / len };
                let c = self.color(&stops, up);
                // A little ordered noise hides the steps a 16-bit texture would show.
                let n = (hash(x as u32, y as u32, 7) % 256) as f32 / 256.0 * 6.0 - 3.0;
                px[y * SIZE + x] = c.map(|c| (c + n).clamp(0.0, 255.0) as u8);
            }
        }
        if self.stars > 0.0 && side != "dn" {
            let seed = side.bytes().fold(17, |a, b| a * 31 + b as u32);
            for i in 0..(self.stars.min(1.0) * 1400.0) as u32 {
                let (x, y) = (hash(i, seed, 1) as usize % SIZE, hash(i, seed, 2) as usize % SIZE);
                if !flat && y > SIZE / 2 { continue }
                let bright = 0.35 + (hash(i, seed, 3) % 100) as f32 / 160.0;
                let big = hash(i, seed, 4).is_multiple_of(9);
                for (dx, dy, k) in [(0, 0, 1.0), (1, 0, 0.5), (0, 1, 0.5), (1, 1, 0.3)] {
                    if k < 1.0 && !big { continue }
                    let p = &mut px[(y + dy).min(SIZE - 1) * SIZE + (x + dx).min(SIZE - 1)];
                    *p = p.map(|c| (c as f32 + (255.0 - c as f32) * bright * k) as u8);
                }
            }
        }
        dds(px)
    }
}

fn hash(a: u32, b: u32, c: u32) -> u32 {
    let mut h = a.wrapping_mul(0x9E37_79B1) ^ b.wrapping_mul(0x85EB_CA77) ^ c.wrapping_mul(0xC2B2_AE3D);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2C1B_3C6D);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297A_2D39);
    h ^ (h >> 15)
}

fn dds(mut px: Vec<[u8; 3]>) -> Vec<u8> {
    let mut out = Vec::with_capacity(699_192);
    let mut head = [0u32; 32];
    head[0] = u32::from_le_bytes(*b"DDS ");
    (head[1], head[2], head[3], head[4]) = (124, 0x000A_1007, SIZE as u32, SIZE as u32);
    (head[5], head[7]) = ((SIZE * SIZE / 2) as u32, 11);
    (head[19], head[20], head[21]) = (32, 4, u32::from_le_bytes(*b"DXT1"));
    head[27] = 0x0040_1008;
    out.extend(head.iter().flat_map(|w| w.to_le_bytes()));
    let mut size = SIZE;
    loop {
        for by in (0..size).step_by(4) {
            for bx in (0..size).step_by(4) {
                let block = std::array::from_fn(|i| px[(by + i / 4).min(size - 1) * size + (bx + i % 4).min(size - 1)]);
                out.extend(dxt1(&block));
            }
        }
        if size == 1 { return out }
        let half = size / 2;
        px = (0..half * half)
            .map(|i| {
                let (x, y) = (i % half * 2, i / half * 2);
                std::array::from_fn(|c| {
                    let sum: u32 = [(0, 0), (1, 0), (0, 1), (1, 1)].iter().map(|(dx, dy)| px[(y + dy) * size + x + dx][c] as u32).sum();
                    (sum / 4) as u8
                })
            })
            .collect();
        size = half;
    }
}

fn dxt1(block: &[[u8; 3]; 16]) -> [u8; 8] {
    let light = |p: &[u8; 3]| p[0] as u32 * 3 + p[1] as u32 * 6 + p[2] as u32;
    let lo = block.iter().min_by_key(|p| light(p)).unwrap();
    let hi = block.iter().max_by_key(|p| light(p)).unwrap();
    let pack = |p: &[u8; 3]| {
        let r = (p[0] as u32 * 31 + 127) / 255;
        let g = (p[1] as u32 * 63 + 127) / 255;
        let b = (p[2] as u32 * 31 + 127) / 255;
        (r << 11 | g << 5 | b) as u16
    };
    let (mut a, mut b) = (pack(hi), pack(lo));
    if a < b { std::mem::swap(&mut a, &mut b) }
    let open = |c: u16| [(c >> 11) as i32 * 255 / 31, (c >> 5 & 63) as i32 * 255 / 63, (c & 31) as i32 * 255 / 31];
    let (ca, cb) = (open(a), open(b));
    let table = [ca, cb, std::array::from_fn(|i| (2 * ca[i] + cb[i]) / 3), std::array::from_fn(|i| (ca[i] + 2 * cb[i]) / 3)];
    let mut bits = 0u32;
    // With equal ends the format switches to a mode with transparency, so stay on index 0.
    if a != b {
        for (i, p) in block.iter().enumerate() {
            let best = (0..4).min_by_key(|&k| (0..3).map(|c| (table[k][c] - p[c] as i32).pow(2)).sum::<i32>()).unwrap();
            bits |= (best as u32) << (i * 2);
        }
    }
    let mut out = [0; 8];
    out[..2].copy_from_slice(&a.to_le_bytes());
    out[2..4].copy_from_slice(&b.to_le_bytes());
    out[4..].copy_from_slice(&bits.to_le_bytes());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_matches_robloxs_own_layout() {
        let t = Sky::preset("Deep night").unwrap().texture("ft");
        assert_eq!(t.len(), 699_192, "same byte size as the file it replaces");
        let word = |i: usize| u32::from_le_bytes(t[i * 4..i * 4 + 4].try_into().unwrap());
        assert_eq!((word(1), word(2), word(3), word(4), word(5), word(7)), (124, 659_463, 1024, 1024, 524_288, 11));
        assert_eq!((word(19), word(20), word(21), word(27)), (32, 4, 827_611_204, 4_198_408));
    }

    #[test]
    fn colour_follows_height() {
        let sky = Sky::preset("Late sunset").unwrap();
        let stops = [[0.; 3], [100.; 3], [200.; 3]];
        assert_eq!(sky.color(&stops, -0.5), [200.; 3], "below the horizon");
        assert_eq!(sky.color(&stops, 1.0), [0.; 3], "straight up");
        let seam: Vec<_> = (0..=20).map(|i| sky.color(&stops, i as f32 / 20.0)[0]).collect();
        assert!(seam.windows(2).all(|w| w[0] >= w[1]), "no jumps back");
    }

    #[test]
    fn dxt1_keeps_colours() {
        assert_eq!(dxt1(&[[255, 255, 255]; 16]), [255, 255, 255, 255, 0, 0, 0, 0]);
        let mut b = [[0; 3]; 16];
        b[15] = [255; 3];
        let out = dxt1(&b);
        assert_eq!(&out[..4], [255, 255, 0, 0]);
        assert_eq!(out[7] >> 6, 0);
        assert_eq!(out[4] & 3, 1);
    }

    #[test]
    fn presets_exist() {
        for name in Sky::PRESETS { assert_eq!(Sky::preset(name).unwrap().name, name) }
        assert!(Sky::default().is_roblox());
    }
}
