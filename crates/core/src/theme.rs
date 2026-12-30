//! One press for a whole look of the Roblox app: icons, logo, title bar, color and the screen
//! while a game loads.

use crate::config::Setup;
use crate::icons::{Icons, Paint, Set, Style};
use crate::loading::Loading;
use serde::{Deserialize, Serialize};

pub const ROBLOX: &str = "Roblox";
pub const PRESETS: [&str; 6] = [ROBLOX, "Fold", "Night glass", "Pixel night", "Alpine", "Stickers"];

/// What stands where Roblox shows its name and sign.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Logo {
    #[default]
    Roblox,
    Fastrap,
    /// No name. The sign stays, because it is a button in games.
    Hidden,
}

/// A color laid over Roblox's menus.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wash {
    pub on: bool,
    pub top: String,
    pub bottom: String,
    /// 0 to 0.4.
    pub strength: f32,
    pub breathes: bool,
}

impl Default for Wash {
    fn default() -> Self {
        Self { on: false, top: "#4A6BFF".into(), bottom: "#B04DFF".into(), strength: 0.14, breathes: true }
    }
}

/// Upgrade the two parts independently. A custom loading screen can accompany Fold's icons.
pub(crate) fn renew(setup: &mut Setup) {
    let legacy_screen = setup.loading == (Loading { name: "Fold".into(), ..Default::default() });
    if setup.app_look == "Fold" {
        let original = Icons { set: Set::Solar, style: Style::TwoTone, ..Default::default() };
        let blue = Icons { selects: true, selected: "#8EBFFF".into(), ..original.clone() };
        if (legacy_screen && setup.icons == original) || setup.icons == blue {
            setup.icons = fold_icons();
        }
    }
    if legacy_screen {
        setup.loading = Loading::preset("Fold").expect("Fold is a built-in loading screen");
    }
}

fn fold_icons() -> Icons {
    Icons {
        set: Set::Solar, style: Style::Solid, paint: Paint::Monochrome,
        color: "#DADADA".into(), second: "#909090".into(), selected: "#FFFFFF".into(), selects: false,
    }
}

/// Gives the setup a whole look. Anything the look is not about stays. False for a name that
/// does not exist.
pub fn apply(setup: &mut Setup, name: &str) -> bool {
    let old = Setup::default();
    let bar = |setup: &mut Setup, back: &str, text: &str| {
        setup.title_bar = true;
        (setup.title_color, setup.title_text, setup.title_border) = (back.into(), text.into(), back.into());
    };
    if !PRESETS.contains(&name) {
        return false;
    }
    setup.app_look = name.into();
    (setup.icons, setup.logo, setup.wash) = (old.icons, Logo::Fastrap, old.wash);
    setup.title_bar = old.title_bar;
    (setup.title_color, setup.title_text, setup.title_border) = (old.title_color, old.title_text, old.title_border);
    let loading = match name {
        "Fold" => {
            setup.icons = fold_icons();
            bar(setup, "#0F1012", "#EDEFF3");
            "Fold"
        }
        "Night glass" => {
            let (color, second) = ("#7EB0FF".into(), "#D684FF".into());
            setup.icons = Icons { set: Set::Solar, style: Style::TwoTone, paint: Paint::Mix, color, second, ..Default::default() };
            setup.wash.on = true;
            bar(setup, "#15132B", "#E9E6FF");
            "Night glass"
        }
        "Pixel night" => {
            let (color, second) = ("#FFC247".into(), "#FF85A1".into());
            setup.icons = Icons { set: Set::Pixel, paint: Paint::Mix, color, second, ..Default::default() };
            bar(setup, "#0C1033", "#FFC247");
            "Pixel night"
        }
        "Alpine" => {
            setup.icons = Icons { set: Set::Solar, paint: Paint::Mix, color: "#94F1DA".into(), second: "#83B9FD".into(), ..Default::default() };
            setup.wash = Wash { on: true, top: "#288FA6".into(), bottom: "#2B4A92".into(), strength: 0.13, breathes: false };
            bar(setup, "#101B2D", "#D4F5FC");
            "Alpine"
        }
        "Stickers" => {
            setup.icons = Icons { set: Set::Sticker, ..Default::default() };
            "Game picture"
        }
        _ => {
            setup.logo = Logo::Roblox;
            crate::loading::OFF
        }
    };
    setup.loading = Loading::preset(loading).unwrap_or_default();
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fold_defaults_to_solid_icons_and_keeps_explicit_style_changes() {
        let mut setup = Setup::default();
        apply(&mut setup, "Fold");
        assert_eq!((setup.icons.style, setup.icons.paint), (Style::Solid, Paint::Monochrome));
        for style in [Style::TwoTone, Style::Outlined, Style::Roblox] {
            setup.icons.style = style;
            renew(&mut setup);
            assert_eq!(setup.icons.style, style);
        }
        apply(&mut setup, "Night glass");
        assert_eq!(setup.icons.style, Style::TwoTone);
    }

    #[test]
    fn old_fold_changes_once_and_leaves_custom_screens_alone() {
        let mut old = Setup::default();
        apply(&mut old, "Fold");
        let current = old.clone();
        old.loading = Loading { name: "Fold".into(), ..Default::default() };
        old.icons = Icons { set: Set::Solar, style: Style::TwoTone, ..Default::default() };
        let mut custom = old.clone();
        custom.loading.stay = 1.5;
        let saved = custom.clone();
        renew(&mut old);
        renew(&mut old);
        assert_eq!(old, current);
        renew(&mut custom);
        assert_eq!(custom, saved);
    }

    #[test]
    fn fold_upgrades_the_blue_selection_even_with_a_different_loading_screen() {
        let mut setup = Setup::default();
        apply(&mut setup, "Fold");
        setup.loading = Loading::preset("Gallery").unwrap();
        let expected = setup.clone();
        setup.icons = Icons { set: Set::Solar, style: Style::TwoTone, selects: true, selected: "#8EBFFF".into(), ..Default::default() };
        renew(&mut setup);
        assert_eq!(setup, expected);
        assert_eq!(setup.icons.paint, Paint::Monochrome);
        assert!(!setup.icons.selects);
    }

    #[test]
    fn a_look_can_be_taken_back() {
        let mut setup = Setup::default();
        for name in PRESETS.into_iter().rev() {
            assert!(apply(&mut setup, name));
            assert_eq!((setup.app_look.as_str(), setup.loading.on()), (name, name != ROBLOX));
        }
        assert_eq!(setup, Setup::default());
        assert!(!apply(&mut setup, "nope"));
        assert_eq!(setup, Setup::default());
    }
}
