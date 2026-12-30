use super::*;
use std::collections::BTreeSet;

const POLISH: &str = r#"
msgid ""
msgstr "Content-Type: text/plain; charset=UTF-8\n"

#. A comment "with quotes"
msgid "On"
msgstr "Włączone"

msgid "Cursor"
msgstr "Kursor"

msgid "{t} changed"
msgstr "Zmieniono: {t}"

msgid "was {t}, now {t}"
msgstr "teraz {1}, wcześniej {0}"

msgid "{n} minute ago"
msgid_plural "{n} minutes ago"
msgstr[0] "{n} minutę temu"
msgstr[1] "{n} minuty temu"
msgstr[2] "{n} minut temu"

msgid "Could not save the sky"
msgstr "Nie udało się "
"zapisać nieba"

msgid "It is gone. Pick it again."
msgstr "Nie ma tego. Wybierz ponownie."

msgid "{n} of {n}"
msgstr "{n} z {n}"

msgid "Saved {}"
msgstr "Zapisano {}"
"#;

fn polish() -> Table {
    Table::read("pl", POLISH)
}

#[test]
fn whole_texts_and_patterns_are_translated() {
    let t = polish();
    assert_eq!(t.tr("On"), "Włączone");
    assert_eq!(t.tr("Cursor changed"), "Zmieniono: Kursor");
    assert_eq!(t.tr("was On, now 50%"), "teraz 50%, wcześniej Włączone");
    assert_eq!(t.tr("Saved On"), "Zapisano On", "a name stays as it is");
}

#[test]
fn numbers_choose_their_form() {
    let t = polish();
    let all = ["1", "3", "5", "12", "22", "1,234"].map(|n| t.tr(&format!("{n} minutes ago")));
    assert_eq!(all, ["1 minutę temu", "3 minuty temu", "5 minut temu", "12 minut temu", "22 minuty temu", "1,234 minuty temu"]);
    assert_eq!(t.tr("1 minute ago"), "1 minutę temu");
    assert_eq!((form("ru", 21), form("ru", 11), form("ru", 3), form("fr", 0), form("de", 0), form("ja", 9)), (0, 2, 1, 0, 1, 0));
}

#[test]
fn numbers_only_stand_for_numbers() {
    assert_eq!(polish().tr("3 of 12"), "3 z 12");
    assert_eq!(polish().tr("The end of the world"), "The end of the world");
}

#[test]
fn joined_texts_are_taken_apart() {
    let t = polish();
    assert_eq!(t.tr("Could not save the sky."), "Nie udało się zapisać nieba.");
    assert_eq!(t.tr("Could not save the sky: os error 5"), "Nie udało się zapisać nieba: os error 5");
    assert_eq!(t.tr("It is gone. Pick it again"), "Nie ma tego. Wybierz ponownie");
    assert_eq!(t.tr("Unknown words. Could not save the sky"), "Unknown words. Nie udało się zapisać nieba");
    assert_eq!(t.tr("Nothing here is known"), "Nothing here is known");
}

#[test]
fn windows_languages_find_theirs() {
    assert_eq!(resolve("de"), "de");
    assert_eq!(resolve("nonsense"), "en");
    assert_eq!(["de-AT", "pt-PT", "en-GB", "zh-Hans-SG", "zh-CN"].map(closest), [Some("de"), Some("pt-BR"), Some("en"), Some("zh-CN"), Some("zh-CN")]);
    assert_eq!(["zh-TW", "zh-Hant-HK", "nl-NL"].map(closest), [None, None, None]);
}

#[test]
fn letters_compare_without_accents() {
    assert_eq!(plain("İmleç Função ŁÓDŹ"), "imlec funcao lodz");
}

/// Every hole of the pattern, sorted, with numbered ones counted by what they stand for.
fn holes(text: &str, of: &[Hole]) -> Vec<String> {
    let (words, own) = split(text);
    let mut all: Vec<String> = own.iter().map(|h| format!("{h:?}")).collect();
    for word in words {
        let mut rest = word;
        while let Some((_, n, after)) = numbered(rest) {
            all.push(of.get(n).map_or("none".into(), |h| format!("{h:?}")));
            rest = after;
        }
    }
    all.sort();
    all
}

#[test]
fn every_language_has_every_text() {
    let template = entries(include_str!("../../../../lang/fastrap.pot"));
    assert!(template.len() > 1000);
    let mut problems = Vec::new();
    for ((language, _), file) in LANGUAGES.iter().skip(1).zip(FILES) {
        let theirs = entries(file);
        let ids = |all: &[Entry]| all.iter().map(|e| e.id.clone()).collect::<BTreeSet<_>>();
        let (wanted, have) = (ids(&template), ids(&theirs));
        problems.extend(wanted.difference(&have).map(|id| format!("{language} has no {id:?}")));
        problems.extend(have.difference(&wanted).map(|id| format!("{language} still has {id:?}")));
        if have.len() != theirs.len() {
            problems.push(format!("{language} has a text twice"));
        }
        let forms = match *language {
            "pl" | "ru" => 3,
            "ja" | "ko" | "zh-CN" => 1,
            _ => 2,
        };
        for entry in theirs.iter().filter(|e| !e.id.is_empty()) {
            let of = split(&entry.id).1;
            if entry.forms.len() != if entry.plural.is_some() { forms } else { 1 } {
                problems.push(format!("{language} has {} forms of {:?}", entry.forms.len(), entry.id));
            }
            for text in &entry.forms {
                if text.is_empty() {
                    problems.push(format!("{language} leaves {:?} empty", entry.id));
                } else if holes(text, &of) != holes(&entry.id, &of) {
                    problems.push(format!("{language} changes the holes of {:?}: {text:?}", entry.id));
                }
            }
        }
    }
    assert!(problems.is_empty(), "{} problems:\n{}", problems.len(), problems.iter().take(60).cloned().collect::<Vec<_>>().join("\n"));
}

/// The settings list is the largest source of texts, and easy to add to without noticing.
#[test]
fn every_setting_is_in_the_catalog() {
    let known: BTreeSet<String> = entries(include_str!("../../../../lang/fastrap.pot")).into_iter().map(|e| e.id).collect();
    let missing: Vec<String> = setting_texts().into_iter().map(|(text, _)| text).filter(|t| !known.contains(t)).collect();
    assert!(missing.is_empty(), "add these to lang/fastrap.pot and every language: {missing:#?}");
}

/// Every text of the settings list, with a word about where it is.
fn setting_texts() -> Vec<(String, String)> {
    use crate::settings::{ITEMS, Kind, Page, Tab};
    let mut all: Vec<(String, String)> = Page::all().map(|p| (p.title().into(), "Name of a page".into())).collect();
    all.extend(Tab::ALL.map(|t| (t.title().into(), "Name of a tab in the sidebar".into())));
    for item in ITEMS.iter() {
        let at = format!("page \"{}\", section \"{}\"", item.page.title(), item.section);
        all.push((item.section.into(), format!("Heading on the page \"{}\"", item.page.title())));
        all.push((item.title.into(), format!("Name of a setting: {at}")));
        all.push((item.help.into(), format!("Explains \"{}\": {at}", item.title)));
        if let Kind::Choice(options) = item.kind {
            // Languages go by their own names everywhere.
            let options = if item.id == "language" { &options[..1] } else { options };
            all.extend(options.iter().map(|(_, label)| ((*label).into(), format!("Choice of \"{}\": {at}", item.title))));
        }
        if let Kind::Text { hint } = item.kind {
            all.push((hint.into(), format!("Example in the empty box of \"{}\": {at}", item.title)));
        }
    }
    for flag in crate::flags::CATALOG {
        let at = format!("FastFlags picker, {}", flag.name);
        all.push((flag.title.into(), at.clone()));
        all.push((flag.help.into(), at));
    }
    all.retain(|(text, _)| text.as_bytes().windows(2).any(|pair| pair.iter().all(u8::is_ascii_alphabetic)));
    all
}

/// Prints the texts for `tools/texts.py`.
#[test]
#[ignore]
fn list_setting_texts() {
    for (text, at) in setting_texts() {
        println!("TEXT {}", serde_json::to_string(&(text, at)).unwrap());
    }
}

/// Reads lines of text and prints the ones the catalog does not know. For finding texts
/// that were added to the code and forgotten here: FASTRAP_TEXTS=file.
#[test]
#[ignore]
fn find_unknown_texts() {
    let Some(file) = std::env::var_os("FASTRAP_TEXTS") else { return };
    let template = include_str!("../../../../lang/fastrap.pot");
    let mut marked = String::new();
    for entry in entries(template).iter().filter(|e| !e.id.is_empty()) {
        let quoted = |t: &str| t.replace('\\', "\\\\").replace('"', "\\\"");
        marked += &format!("msgid \"{0}\"\nmsgstr \"~{0}\"\n", quoted(&entry.id));
        if let Some(many) = &entry.plural {
            marked += &format!("msgid \"{0}\"\nmsgstr \"~{0}\"\n", quoted(many));
        }
    }
    let table = Table::read("de", &marked);
    for line in std::fs::read_to_string(file).unwrap().lines() {
        let line = unescape(line);
        let shown = table.tr(&line);
        if !shown.starts_with('~') {
            println!("UNKNOWN {line}");
        }
    }
}
