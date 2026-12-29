//! Values as the player reads and types them.

use fastrap_core::config::ModChoice;
use fastrap_core::lang::{self, tr};
use fastrap_core::settings::{Item, Kind, Unit, find};

/// Text typed into a number box as a value the setting takes. `None` when it makes no sense.
pub fn parse_typed(item: &Item, text: &str) -> Option<String> {
    let text = text.trim();
    match item.kind {
        Kind::Number { min, max, step, unit, may_be_empty } => {
            if may_be_empty && (text.is_empty() || text.eq_ignore_ascii_case("roblox decides") || text == tr("Roblox decides")) {
                return Some(String::new());
            }
            // Turkish writes %50.
            let digits: String = text.trim_start_matches('%').chars().take_while(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | ' ')).filter(|c| *c != ' ').collect();
            let mut value: f32 = digits.replace(',', ".").parse().ok().filter(|v: &f32| v.is_finite())?;
            if unit == Unit::Percent {
                value /= 100.0;
            }
            value = value.clamp(min, max);
            if step >= 1.0 {
                value = value.round();
            }
            Some(number(value))
        }
        Kind::Color => {
            let hex = text.trim_start_matches('#');
            (matches!(hex.len(), 3 | 6) && hex.chars().all(|c| c.is_ascii_hexdigit())).then(|| format!("#{}", hex.to_ascii_uppercase()))
        }
        _ => Some(text.into()),
    }
}

/// Up to three decimals, without trailing zeros.
pub fn number(v: f32) -> String {
    let text = format!("{v:.3}");
    text.trim_end_matches('0').trim_end_matches('.').into()
}

/// "Overlay" for the parts of "Overlay style".
fn whose(parent: &Item) -> &'static str {
    parent.title.strip_suffix(" style").unwrap_or(parent.title)
}

/// The name a setting has outside its page, such as "Cursor size" rather than "Size".
pub fn full_title(item: &Item) -> String {
    if item.section == "Sounds" {
        return tr(&format!("{} sound", item.title));
    }
    let Some(parent) = find(item.parent) else { return tr(item.title) };
    // Joining two words into one name follows other rules in every language.
    if !lang::is_english() {
        return format!("{}{}{}", tr(whose(parent)), lang::colon(), tr(item.title));
    }
    let first = parent.title.split(' ').next().unwrap_or_default().to_lowercase();
    if item.title.to_lowercase().contains(&first) {
        return item.title.into();
    }
    let mut rest = item.title.chars();
    let first = rest.next();
    // "FPS" stays as it is.
    if rest.as_str().starts_with(|c: char| c.is_uppercase()) {
        return format!("{} {}", whose(parent), item.title);
    }
    let lower = first.map(|c| c.to_lowercase().collect::<String>() + rest.as_str()).unwrap_or_default();
    format!("{} {lower}", whose(parent))
}

/// A setting's value in words. What the player typed, and the names of files, stay as they are.
pub fn shown(item: &Item, value: &str) -> String {
    let text = item.show(value);
    let own = matches!(item.kind, Kind::Text { .. } | Kind::File(_) | Kind::SkyFolder | Kind::WindowsFont | Kind::Color);
    if own && !value.is_empty() { text } else { tr(&text) }
}

/// The start of a longer explanation; the panel on the right has all of it.
pub fn first_sentence(text: &str) -> &str {
    let end = |mark: &str, kept: usize| text.find(mark).map(|at| at + kept);
    end(". ", 1).into_iter().chain(end("。", "。".len())).min().and_then(|at| text.get(..at)).unwrap_or(text)
}

pub fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).into()
}

/// The words on a button row.
pub fn button_label(action: fastrap_core::settings::Action) -> &'static str {
    use fastrap_core::settings::Action as A;
    match action {
        A::ImportFishstrap => "Bring over",
        A::ExportSetup => "Save file",
        A::ImportSetup => "Load file",
        A::OpenFastrapFolder | A::OpenModsFolder | A::OpenRobloxFolder => "Open folder",
        A::OpenLogs => "Open log",
        A::AddMod => "Add pack",
        A::CheckRobloxUpdate | A::CheckFastrapUpdate => "Check now",
        A::ReinstallRoblox => "Reinstall",
        A::CompatibilityWindow => "Open options",
        A::CleanNow => "Clean up",
        A::ShowHistory => "Show games",
        A::ClearHistory => "Forget games",
        A::SaveScreen => "Save style",
        A::TestScreen => "Try it",
        A::SaveLook => "Save look",
        A::ShortcutDesktop => "Add to desktop",
        A::ShortcutStartMenu => "Add to Start",
        A::ShortcutRoblox => "Make shortcut",
        A::ShortcutGame => "Make shortcut",
        A::ExtractIcons => "Save icons",
        A::ResetEverything => "Reset everything",
        A::Uninstall => "Uninstall",
        A::About => "Show",
        A::ShowSpeed => "Open",
        A::AllowFrames => "Allow",
    }
}

pub fn size(bytes: u64) -> String {
    match bytes {
        b if b < 1024 => format!("{b} bytes"),
        b if b < 1024 * 1024 => format!("{} KB", b / 1024),
        b => format!("{:.1} MB", b as f64 / 1_048_576.0),
    }
}

pub fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

pub fn played(times: usize) -> String {
    if times == 1 { "played once".into() } else { format!("played {times} times") }
}

/// How many of the packs in the mods folder are switched on.
pub fn packs_on(order: &[ModChoice]) -> String {
    if order.is_empty() {
        return "None".into();
    }
    format!("{} of {} on", order.iter().filter(|c| c.on).count(), order.len())
}

/// "just now", "5 minutes ago", "3 days ago".
pub fn ago(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0 => "just now".into(),
        1..60 => format!("{} ago", count(minutes as usize, "minute", "minutes")),
        60..1440 => format!("{} ago", count(minutes as usize / 60, "hour", "hours")),
        _ => format!("{} ago", count(minutes as usize / 1440, "day", "days")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(id: &str, text: &str) -> Option<String> {
        parse_typed(find(id).unwrap(), text)
    }

    #[test]
    fn typed_numbers_are_understood_and_kept_in_range() {
        assert_eq!(typed("cursor.size", "40 px").as_deref(), Some("40"));
        assert_eq!(typed("cursor.size", "4000").as_deref(), Some("64"));
        assert_eq!(typed("sky.stars", "60%").as_deref(), Some("0.6"));
        assert_eq!(typed("sky.stars", "%60").as_deref(), Some("0.6"));
        assert_eq!(typed("cursor.outline_width", "1,5").as_deref(), Some("1.5"));
        assert_eq!(typed("roblox.FramerateCap", "").as_deref(), Some(""));
        assert_eq!(typed("roblox.FramerateCap", "Roblox decides").as_deref(), Some(""));
        assert_eq!(typed("roblox.FramerateCap", "240 fps").as_deref(), Some("240"));
        assert_eq!(typed("cursor.size", "big"), None);
        assert_eq!(typed("cursor.size", ""), None);
    }

    #[test]
    fn typed_colors() {
        assert_eq!(typed("cursor.color", "ff0000").as_deref(), Some("#FF0000"));
        assert_eq!(typed("cursor.color", "#abc").as_deref(), Some("#ABC"));
        assert_eq!(typed("cursor.color", "red"), None);
    }

    #[test]
    fn titles_name_what_they_belong_to() {
        assert_eq!(full_title(find("cursor.size").unwrap()), "Cursor size");
        assert_eq!(full_title(find("cursor.image").unwrap()), "Cursor picture");
        assert_eq!(full_title(find("sound.death").unwrap()), "Death sound");
        assert_eq!(full_title(find("sky.stars").unwrap()), "Sky stars");
        assert_eq!(full_title(find("screen.shape").unwrap()), "Launch screen shape");
        assert_eq!(full_title(find("hud.place").unwrap()), "Overlay place");
        assert_eq!(full_title(find("hud.fps").unwrap()), "Overlay FPS");
    }

    #[test]
    fn rows_keep_to_one_sentence() {
        assert_eq!(first_sentence("One 4.5 thing. Then more."), "One 4.5 thing.");
        assert_eq!(first_sentence("一つ。二つ。"), "一つ。");
        assert_eq!(first_sentence("Just one."), "Just one.");
        assert_eq!(first_sentence(""), "");
    }

    #[test]
    fn counts_in_words() {
        assert_eq!(played(1), "played once");
        assert_eq!(played(3), "played 3 times");
        let pack = |on| ModChoice { name: "a".into(), on };
        assert_eq!(packs_on(&[pack(false), pack(true), pack(false)]), "1 of 3 on");
        assert_eq!(packs_on(&[]), "None");
    }

    #[test]
    fn times() {
        assert_eq!(ago(10_000), "just now");
        assert_eq!(ago(61_000), "1 minute ago");
        assert_eq!(ago(3 * 86_400_000), "3 days ago");
    }
}
