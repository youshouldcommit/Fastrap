//! The languages Fastrap speaks. The engine and its log are English; a text is translated
//! where it is about to be shown. The translations are ordinary `.po` files in `lang/`, the
//! same ones the window's own texts come from.
//!
//! A text put together from pieces is recognised by its pattern in the `.po` file: `{n}`
//! stands for a number, `{t}` for a piece that is translated as well, and `{}` for anything
//! else, such as a name, which stays as it is.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use windows_sys::Win32::Globalization::{GetUserPreferredUILanguages, MUI_LANGUAGE_NAME};

/// Id and own name of every language. English first; it has no file.
pub const LANGUAGES: [(&str, &str); 11] = [
    ("en", "English"),
    ("es", "Español"),
    ("pt-BR", "Português (Brasil)"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("pl", "Polski"),
    ("tr", "Türkçe"),
    ("ru", "Русский"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("zh-CN", "简体中文"),
];

macro_rules! po {
    ($($id:literal),*) => { [$(include_str!(concat!("../../../lang/", $id, "/LC_MESSAGES/fastrap.po"))),*] };
}
/// In the order of `LANGUAGES`, without English.
const FILES: [&str; 10] = po!("es", "pt-BR", "de", "fr", "pl", "tr", "ru", "ja", "ko", "zh-CN");

static TABLES: [OnceLock<Table>; 10] = [const { OnceLock::new() }; 10];
/// Position in `LANGUAGES`.
static CURRENT: AtomicUsize = AtomicUsize::new(0);

/// The language for a saved choice; empty follows Windows.
pub fn resolve(choice: &str) -> &'static str {
    let wanted = if choice.is_empty() { windows() } else { vec![choice.to_string()] };
    wanted.iter().find_map(|name| closest(name)).unwrap_or("en")
}

/// Switches every text shown from now on.
pub fn set(choice: &str) {
    let id = resolve(choice);
    CURRENT.store(LANGUAGES.iter().position(|(l, _)| *l == id).unwrap_or(0), Relaxed);
}

pub fn current() -> &'static str {
    LANGUAGES.get(CURRENT.load(Relaxed)).map_or("en", |(id, _)| id)
}

fn table() -> Option<&'static Table> {
    let at = CURRENT.load(Relaxed).checked_sub(1)?;
    Some(TABLES.get(at)?.get_or_init(|| Table::read(LANGUAGES[at + 1].0, FILES[at])))
}

/// A language's name in that language.
pub fn name(id: &str) -> &'static str {
    LANGUAGES.iter().find(|(l, _)| *l == id).map_or("English", |(_, name)| name)
}

/// Goes between a name and what it is, like `Font: Arial`.
pub fn colon() -> &'static str {
    table().map_or(": ", Table::colon)
}

pub fn is_english() -> bool {
    CURRENT.load(Relaxed) == 0
}

/// The text in the chosen language, or as it is when there is no translation.
pub fn tr(text: &str) -> String {
    table().map_or_else(|| text.into(), |t| t.tr(text))
}

/// What Windows' own menus are in, the most wanted first.
fn windows() -> Vec<String> {
    let mut names = vec![0u16; 512];
    let (mut count, mut size) = (0, names.len() as u32);
    // SAFETY: the buffer is as long as `size` says.
    if unsafe { GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, names.as_mut_ptr(), &mut size) } == 0 {
        return Vec::new();
    }
    names.split(|c| *c == 0).filter(|n| !n.is_empty()).map(String::from_utf16_lossy).collect()
}

/// `de-AT` is German, `pt-PT` the Portuguese there is. Traditional Chinese is another script,
/// so it is not taken for Simplified.
fn closest(name: &str) -> Option<&'static str> {
    let name = name.to_lowercase();
    if name.starts_with("zh") && ["hant", "-tw", "-hk", "-mo"].iter().any(|part| name.contains(part)) {
        return None;
    }
    let base = |id: &str| id.split('-').next().unwrap_or_default().to_lowercase();
    LANGUAGES.iter().map(|(id, _)| *id).find(|id| id.to_lowercase() == name || base(id) == base(&name))
}

/// Which of a language's forms goes with a number.
fn form(language: &str, n: u64) -> usize {
    let few = (2..=4).contains(&(n % 10)) && !(12..=14).contains(&(n % 100));
    match language {
        "ja" | "ko" | "zh-CN" => 0,
        "fr" | "pt-BR" | "tr" => (n > 1).into(),
        "pl" if n == 1 => 0,
        "ru" if n % 10 == 1 && n % 100 != 11 => 0,
        "pl" | "ru" => if few { 1 } else { 2 },
        _ => (n != 1).into(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Hole {
    Any,
    Number,
    Text,
}

/// `"was {t}, now {t}"` as `["was ", ", now ", ""]` and its holes.
fn split(text: &str) -> (Vec<&str>, Vec<Hole>) {
    let (mut words, mut holes, mut rest) = (Vec::new(), Vec::new(), text);
    let marks = [("{}", Hole::Any), ("{n}", Hole::Number), ("{t}", Hole::Text)];
    while let Some((at, mark, hole)) = marks.iter().filter_map(|(m, h)| Some((rest.find(m)?, *m, *h))).min_by_key(|(at, ..)| *at) {
        words.push(&rest[..at]);
        holes.push(hole);
        rest = &rest[at + mark.len()..];
    }
    words.push(rest);
    (words, holes)
}

struct Pattern {
    words: Vec<String>,
    holes: Vec<Hole>,
    /// One translation, or one for each plural form.
    forms: Vec<String>,
}

impl Pattern {
    fn new(id: &str, forms: Vec<String>) -> Pattern {
        let (words, holes) = split(id);
        Pattern { words: words.into_iter().map(String::from).collect(), holes, forms }
    }

    fn length(&self) -> usize {
        self.words.iter().map(String::len).sum()
    }

    /// What stands in the holes, when the text is of this pattern.
    fn fit<'a>(&self, text: &'a str) -> Option<Vec<&'a str>> {
        let (first, last) = (self.words.first()?, self.words.last()?);
        let mut rest = text.strip_prefix(first.as_str())?;
        let middle = self.words.get(1..self.words.len().checked_sub(1)?)?;
        let mut found = Vec::with_capacity(self.holes.len());
        for word in middle {
            let at = rest.find(word.as_str())?;
            found.push(&rest[..at]);
            rest = &rest[at + word.len()..];
        }
        found.push(rest.strip_suffix(last.as_str())?);
        let number = |t: &str| t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '\u{a0}' | '-' | '%'));
        found.iter().zip(&self.holes).all(|(t, hole)| !t.is_empty() && (*hole != Hole::Number || number(t))).then_some(found)
    }
}

/// One language's texts.
pub struct Table {
    language: &'static str,
    exact: HashMap<String, String>,
    /// The most telling first.
    patterns: Vec<Pattern>,
}

impl Table {
    pub fn read(language: &'static str, po: &str) -> Table {
        let mut table = Table { language, exact: HashMap::new(), patterns: Vec::new() };
        for Entry { id, plural, forms } in entries(po) {
            if id.is_empty() || forms.iter().any(String::is_empty) {
                continue;
            }
            if split(&id).1.is_empty() {
                table.exact.extend(forms.into_iter().next().map(|text| (id, text)));
            } else {
                table.patterns.extend(plural.map(|p| Pattern::new(&p, forms.clone())));
                table.patterns.push(Pattern::new(&id, forms));
            }
        }
        table.patterns.sort_by_key(|p| std::cmp::Reverse(p.length()));
        table
    }

    pub fn tr(&self, text: &str) -> String {
        self.find(text).unwrap_or_else(|| text.into())
    }

    fn stop(&self) -> char {
        if matches!(self.language, "ja" | "zh-CN") { '。' } else { '.' }
    }

    fn colon(&self) -> &'static str {
        match self.language {
            "fr" => "\u{a0}: ",
            "zh-CN" => "：",
            _ => ": ",
        }
    }

    fn known(&self, text: &str) -> Option<String> {
        if let Some(found) = self.exact.get(text) {
            return Some(found.clone());
        }
        self.patterns.iter().find_map(|p| Some(self.fill(p, &p.fit(text)?)))
    }

    fn find(&self, text: &str) -> Option<String> {
        if !text.contains(|c: char| c.is_ascii_alphabetic()) && !text.ends_with('%') {
            return None;
        }
        if let Some(found) = self.known(text) {
            return Some(found);
        }
        // Errors come with and without the full stop that ends them.
        if let Some(found) = text.strip_suffix('.').and_then(|bare| self.known(bare)) {
            return Some(format!("{found}{}", self.stop()));
        }
        if let Some(found) = self.known(&format!("{text}.")) {
            return Some(found.trim_end_matches(['.', '。']).into());
        }
        // Texts put together: lines, sentences, what went wrong before why, and lists.
        let halves = |between: &str, after: &str| {
            let (a, b) = text.split_once(between)?;
            let (first, second) = (self.find(a), self.find(b));
            (first.is_some() || second.is_some())
                .then(|| format!("{}{after}{}", first.unwrap_or_else(|| a.into()), second.unwrap_or_else(|| b.into())))
        };
        let next = if self.stop() == '。' { "。" } else { ". " };
        let comma = if self.stop() == '。' { "、" } else { ", " };
        halves("\n", "\n").or_else(|| halves(". ", next)).or_else(|| halves(": ", self.colon())).or_else(|| halves(", ", comma))
    }

    fn fill(&self, pattern: &Pattern, found: &[&str]) -> String {
        let pieces: Vec<String> =
            found.iter().zip(&pattern.holes).map(|(t, hole)| if *hole == Hole::Text { self.tr(t) } else { (*t).into() }).collect();
        let number = found.iter().zip(&pattern.holes).find(|(_, hole)| **hole == Hole::Number);
        let n = number.and_then(|(t, _)| t.replace(',', "").parse().ok()).unwrap_or(2);
        let wanted = if pattern.forms.len() > 1 { form(self.language, n) } else { 0 };
        let Some(text) = pattern.forms.get(wanted).or(pattern.forms.last()) else { return String::new() };
        // A translation may need the pieces in another order, and says so with {0} and {1}.
        let (words, _) = split(text);
        let mut out = String::new();
        for (i, word) in words.iter().enumerate() {
            let mut rest = *word;
            while let Some((before, n, after)) = numbered(rest) {
                out += before;
                out += pieces.get(n).map_or("", String::as_str);
                rest = after;
            }
            out += rest;
            if i + 1 < words.len() {
                out += pieces.get(i).map_or("", String::as_str);
            }
        }
        out
    }
}

/// The text around the first `{0}` to `{9}`, and its number.
fn numbered(text: &str) -> Option<(&str, usize, &str)> {
    let at = text.match_indices('{').map(|(at, _)| at).find(|at| {
        matches!(text.as_bytes().get(at + 1..at + 3), Some([digit, b'}']) if digit.is_ascii_digit())
    })?;
    Some((&text[..at], usize::from(text.as_bytes()[at + 1] - b'0'), &text[at + 3..]))
}

#[derive(Default)]
struct Entry {
    id: String,
    plural: Option<String>,
    forms: Vec<String>,
}

/// The entries of a `.po` file, the header with its empty id included.
fn entries(po: &str) -> Vec<Entry> {
    let mut all: Vec<Entry> = Vec::new();
    for line in po.lines().map(str::trim) {
        let Some((word, quoted)) = line.split_once('"').filter(|(word, _)| !word.starts_with('#')) else { continue };
        let text = unescape(quoted.strip_suffix('"').unwrap_or(quoted));
        if word.trim() == "msgid" {
            all.push(Entry { id: text, ..Default::default() });
            continue;
        }
        let Some(entry) = all.last_mut() else { continue };
        match word.trim() {
            "msgid_plural" => entry.plural = Some(text),
            // A long text goes on in the next line.
            "" => match (entry.forms.last_mut(), &mut entry.plural) {
                (Some(open), _) | (None, Some(open)) => open.push_str(&text),
                (None, None) => entry.id.push_str(&text),
            },
            word if word.starts_with("msgstr") => entry.forms.push(text),
            _ => {}
        }
    }
    all
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some(other) => out.push(other),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

/// Text for comparing with what was typed: small letters, without accents.
pub fn plain(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| *c != '\u{307}')
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' | 'ą' => 'a',
            'ç' | 'ć' => 'c',
            'é' | 'è' | 'ê' | 'ë' | 'ę' => 'e',
            'í' | 'î' | 'ï' | 'ı' => 'i',
            'ğ' => 'g',
            'ł' => 'l',
            'ñ' | 'ń' => 'n',
            'ó' | 'ô' | 'õ' | 'ö' => 'o',
            'ś' | 'ş' => 's',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ź' | 'ż' => 'z',
            'ё' => 'е',
            c => c,
        })
        .collect()
}

#[cfg(test)]
mod tests;
