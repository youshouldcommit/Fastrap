//! Puts the windows into the chosen language.

use fastrap_core::lang;
use slint::fontique_012::{fontique, shared_collection};

/// Needs a window to exist already, shown or not.
pub fn apply() {
    // Only fails for a language without texts, and then English stays.
    let _ = slint::select_bundled_translation(if lang::is_english() { "" } else { lang::current() });
    // Chinese and Japanese share characters but draw them differently, and neither's fonts
    // have all of the other's. Left alone, Windows' first pick is the only one tried.
    let order = if lang::current() == "ja" { ["Yu Gothic UI", "Microsoft YaHei UI"] } else { ["Microsoft YaHei UI", "Yu Gothic UI"] };
    let mut fonts = shared_collection();
    let families: Vec<_> = order.iter().filter_map(|name| fonts.family_id(name)).collect();
    if !families.is_empty() {
        fonts.set_fallbacks(fontique::FallbackKey::new(fontique::Script::from_bytes(*b"Hani"), None), families.into_iter());
    }
}
