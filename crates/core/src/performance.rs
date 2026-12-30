//! One-click graphics choices. Only the underlying settings go to Roblox and to shared setups.

use crate::{config::Config, settings::{Item, find}};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy)]
pub struct Profile {
    pub id: &'static str,
    pub name: &'static str,
    /// None releases Fastrap's override and lets Roblox use its own setting.
    pub fps: Option<&'static str>,
    pub quality: &'static str,
    optimization: &'static str,
}

pub const PROFILES: [Profile; 4] = [
    Profile { id: "balanced", name: "Balanced", fps: None, quality: "6", optimization: "1" },
    Profile { id: "fast", name: "High FPS", fps: None, quality: "1", optimization: "0" },
    Profile { id: "quality", name: "Quality", fps: None, quality: "10", optimization: "2" },
    Profile { id: "saving", name: "Power saving", fps: Some("60"), quality: "3", optimization: "0" },
];

// The forced level overrides Roblox's slider. Keep it with the other three so Restore
// also works for someone who had tuned it by hand.
const IDS: [&str; 4] = ["roblox.FramerateCap", "roblox.SavedQualityLevel", "roblox.GraphicsOptimizationMode", "frm"];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Values([String; IDS.len()]);

// The old array identifies a profile chosen before caps were removed. Once upgraded,
// a player who sets the same limit by hand must keep it on the next launch.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Restore {
    Current { original: Values },
    Legacy(Values),
}

pub(crate) fn renew(config: &mut Config) {
    let Some(Restore::Legacy(original)) = &config.before_profile else { return };
    config.before_profile = Some(Restore::Current { original: original.clone() });
    let current = Values::current(config);
    if matches!(current.0.each_ref().map(String::as_str), ["144", "6", "1", ""] | ["480", "1", "0", ""] | ["120", "10", "2", ""]) {
        (controls()[0].set)(config, "");
    }
}

fn controls() -> [&'static Item; IDS.len()] {
    IDS.map(|id| find(id).expect("profile controls are registered settings"))
}

impl Values {
    fn current(config: &Config) -> Self {
        Self(controls().map(|item| (item.get)(config)))
    }

    fn profile(&self) -> Option<Profile> {
        PROFILES.into_iter().find(|p| self.0 == p.values())
    }
}

impl Profile {
    fn values(self) -> [&'static str; IDS.len()] {
        [self.fps.unwrap_or_default(), self.quality, self.optimization, ""]
    }
}

/// Derived from the actual settings so editing the sliders, importing and undoing all work.
pub fn selected(config: &Config) -> Option<Profile> {
    Values::current(config).profile()
}

/// The first switch saves the player's settings. Switching between profiles keeps that copy.
pub fn choose(config: &mut Config, id: &str) {
    if id == "restore" {
        if let Some(Restore::Current { original: Values(values) } | Restore::Legacy(Values(values))) = config.before_profile.take() {
            for (item, value) in controls().into_iter().zip(values) {
                (item.set)(config, &value);
            }
        }
        return;
    }
    let Some(profile) = PROFILES.into_iter().find(|p| p.id == id) else { return };
    let current = Values::current(config);
    if current.0 == profile.values() {
        return;
    }
    config.before_profile.get_or_insert(Restore::Current { original: current });
    for (item, value) in controls().into_iter().zip(profile.values()) {
        (item.set)(config, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hud::Mode;
    use crate::{gbs, settings};
    use std::collections::BTreeMap;

    #[test]
    fn high_fps_prefers_snapshots_but_respects_explicit_choices_and_restore() {
        let mut c: Config = serde_json::from_str("{}").unwrap();
        assert_eq!(c.hud_mode, Mode::Profile);
        assert_eq!(c.overlay_mode(), Mode::Game);
        choose(&mut c, "fast");
        assert_eq!(c.overlay_mode(), Mode::Snapshot);
        choose(&mut c, "restore");
        assert_eq!(c.overlay_mode(), Mode::Game);

        let item = find("hud_mode").unwrap();
        for (value, mode) in [("Game", Mode::Game), ("Second", Mode::Second), ("Snapshot", Mode::Snapshot)] {
            (item.set)(&mut c, value);
            for profile in PROFILES {
                choose(&mut c, profile.id);
                assert_eq!(c.overlay_mode(), mode);
                assert_eq!((item.get)(&c), value);
                assert_eq!(selected(&c).unwrap().id, profile.id);
            }
        }
        c.hud_key.clear();
        assert_eq!(c.overlay_mode(), Mode::Game);
        assert_eq!(c.hud_mode, Mode::Snapshot);
    }

    #[test]
    fn changes_are_visible_to_roblox_and_restore_exactly_even_after_a_restart() {
        let mut initial = Config::default();
        for (id, v) in [("roblox.FramerateCap", "320"), ("frm", "10"), ("texture", "3"), ("renderer", "vulkan"), ("roblox.ChatVisible", "false")] {
            (find(id).unwrap().set)(&mut initial, v);
        }
        initial.setup.flags_on = false;
        let mut c = initial.clone();
        let xml = r#"<Item class="UserGameSettings"><int name="FramerateCap">75</int><token name="SavedQualityLevel">0</token><token name="GraphicsOptimizationMode">1</token></Item>"#;
        let mut restore = BTreeMap::new();
        let mut applied = xml.to_owned();
        for p in PROFILES {
            choose(&mut c, p.id);
            assert_eq!(selected(&c).unwrap().id, p.id);
            assert_eq!((find("frm").unwrap().get)(&c), "");
            assert!(!c.setup.flags_on);
            assert_eq!((find("texture").unwrap().get)(&c), "3");
            assert_eq!((find("renderer").unwrap().get)(&c), "vulkan");
            applied = gbs::apply(&applied, &c.setup.roblox, &mut restore);
            let cap = if p.id == "saving" { Some("60") } else { None };
            assert_eq!(c.setup.roblox.get("FramerateCap").map(String::as_str), cap);
            for (key, value) in [("FramerateCap", cap.unwrap_or("75")), ("SavedQualityLevel", p.quality), ("GraphicsOptimizationMode", p.optimization)] {
                assert_eq!(gbs::read(&applied, key).as_deref(), Some(value));
            }
            c = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
        }
        choose(&mut c, "restore");
        assert_eq!(c, initial);
        let restored = gbs::apply(&applied, &c.setup.roblox, &mut restore);
        assert_eq!(restored, xml.replace(">75<", ">320<"));
    }

    #[test]
    fn switching_away_from_power_saving_releases_its_cap() {
        let xml = r#"<Item class="UserGameSettings"><int name="FramerateCap">165</int></Item>"#;
        for id in ["balanced", "fast", "quality"] {
            let mut c = Config::default();
            let mut restore = BTreeMap::new();
            choose(&mut c, "saving");
            let saved = gbs::apply(xml, &c.setup.roblox, &mut restore);
            assert_eq!(gbs::read(&saved, "FramerateCap").as_deref(), Some("60"));
            choose(&mut c, id);
            assert_eq!(gbs::apply(&saved, &c.setup.roblox, &mut restore), xml);
            assert!(restore.is_empty());
            assert_eq!(selected(&c).unwrap().id, id);
        }
    }

    #[test]
    fn only_an_old_profile_loses_its_old_limit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fastrap.json");
        for (id, cap) in [("balanced", "144"), ("fast", "480"), ("quality", "120")] {
            let mut old = Config::default();
            choose(&mut old, id);
            old.setup.roblox.insert("FramerateCap".into(), cap.into());
            old.before_profile = Some(Restore::Legacy(Values::current(&Config::default())));
            old.save(&path).unwrap();
            let mut c = Config::load(&path).unwrap();
            assert_eq!(selected(&c).unwrap().id, id);
            c.setup.roblox.insert("FramerateCap".into(), cap.into());
            c.save(&path).unwrap();
            assert_eq!(Config::load(&path).unwrap(), c);
            choose(&mut c, "restore");
            assert_eq!(c, Config::default());
        }
    }

    #[test]
    fn an_edit_leaves_the_preset_and_unknown_actions_do_nothing() {
        let mut c = Config::default();
        choose(&mut c, "restore");
        choose(&mut c, "invalid");
        assert_eq!(c, Config::default());
        choose(&mut c, "balanced");
        let chosen = c.clone();
        choose(&mut c, "balanced");
        assert_eq!(c, chosen);
        (find("roblox.SavedQualityLevel").unwrap().set)(&mut c, "2");
        assert!(selected(&c).is_none());
        settings::reset_all(&mut c);
        assert_eq!(c, Config::default());
    }
}
