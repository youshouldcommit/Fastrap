//! Color math: keeping text readable in any look, and the picker's hue square.

use fastrap_core::cursor::parse_color;

pub type Rgb = [u8; 3];

pub fn rgb(text: &str) -> Rgb {
    let [r, g, b, _] = parse_color(text).unwrap_or([128, 128, 128, 255]);
    [r, g, b]
}

pub fn color(c: Rgb) -> slint::Color {
    slint::Color::from_rgb_u8(c[0], c[1], c[2])
}

pub fn mix(a: Rgb, b: Rgb, amount: f32) -> Rgb {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * amount.clamp(0.0, 1.0)).round() as u8)
}

fn luminance(c: Rgb) -> f32 {
    let lin = c.map(|v| {
        let v = v as f32 / 255.0;
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    });
    0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
}

pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (a, b) = (luminance(a), luminance(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// `color`, moved towards `towards` only as far as it takes to be readable on every
/// background. Falls back to black or white, whichever reads better.
pub fn readable(color: Rgb, on: &[Rgb], towards: Rgb, least: f32) -> Rgb {
    let worst = |c: Rgb| on.iter().map(|b| contrast(c, *b)).fold(f32::MAX, f32::min);
    for step in 0..=10 {
        let c = mix(color, towards, step as f32 / 10.0);
        if worst(c) >= least {
            return c;
        }
    }
    let (black, white) = ([0; 3], [255; 3]);
    if worst(black) > worst(white) { black } else { white }
}

/// Hue, saturation and value, each 0 to 1.
pub fn hsv(c: Rgb) -> (f32, f32, f32) {
    let [r, g, b] = c.map(|v| v as f32 / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    (h / 6.0, if max == 0.0 { 0.0 } else { d / max }, max)
}

pub fn from_hsv(h: f32, s: f32, v: f32) -> String {
    let channel = |n: f32| {
        let k = (n + h * 6.0).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02X}{:02X}{:02X}", byte(channel(5.0)), byte(channel(3.0)), byte(channel(1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_colors_stay_readable() {
        let grey = [128; 3];
        for on in [[0; 3], [255; 3], grey, [224, 121, 58]] {
            assert!(contrast(readable(grey, &[on], grey, 4.5), on) >= 4.5, "{on:?}");
        }
        assert_eq!(readable([255; 3], &[[0; 3]], grey, 4.5), [255; 3], "already fine");
    }

    #[test]
    fn a_surface_that_hides_the_text_moves_towards_the_background() {
        let (white, black, dark) = ([255; 3], [0; 3], [19, 20, 23]);
        let surface = readable(dark, &[black], white, 4.5);
        assert!(contrast(surface, black) >= 4.5);
        assert_eq!(readable(dark, &[white], black, 4.5), dark, "a fine surface is left alone");
    }

    #[test]
    fn colors_survive_the_picker() {
        for hex in ["#FF0000", "#00FF00", "#0000FF", "#E0793A", "#808080", "#000000", "#FFFFFF"] {
            let (h, s, v) = hsv(rgb(hex));
            assert_eq!(from_hsv(h, s, v), hex);
        }
    }
}
