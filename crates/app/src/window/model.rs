//! What is on the screen: which cards a page, a search, Favorites or Changes show, in order.

use fastrap_core::config::Config;
use fastrap_core::settings::{ITEMS, Item, Kind, Page, Tab, changes, find, search};

/// How many search results are shown before asking for more letters.
const RESULTS: usize = 30;

pub fn id_of(page: Page) -> String {
    format!("{page:?}")
}

/// The page with this id, or the first one of a tab for `tab:` and its name.
pub fn page_of(id: &str) -> Option<Page> {
    if let Some(name) = id.strip_prefix("tab:") {
        return Tab::ALL.into_iter().find(|t| format!("{t:?}") == name).and_then(|t| t.pages().first().copied());
    }
    Page::all().find(|p| id_of(*p).eq_ignore_ascii_case(id))
}

/// The tools in Activity open from links, without a second row of tabs.
pub fn header(page: Page) -> (&'static str, &'static [Page]) {
    match page.tab() {
        Tab::Activity => (page.title(), &[]),
        tab if tab.pages().len() == 1 => (tab.title(), &[]),
        tab => (tab.title(), tab.pages()),
    }
}

/// Browsing servers and reading past reports do not require turning on tracking.
pub fn main_switch(page: Page) -> Option<&'static Item> {
    match page {
        Page::Servers | Page::Played | Page::Speed => None,
        _ => page.tab().main().and_then(find),
    }
}

#[derive(Debug, Clone)]
pub enum Entry {
    Setting(&'static Item),
    /// Small switches side by side.
    Chips(Vec<&'static Item>),
    /// The world with a server on it, above the settings about it.
    Map,
    Change { item: &'static Item, part_of: Option<&'static Item> },
    /// The part of a page that is not made of settings.
    Servers,
    Played,
    Speed,
    /// A sentence or two, with a button that runs the setting or thing with this id.
    Message { title: &'static str, help: &'static str, button: Option<(&'static str, &'static str)> },
}

impl Entry {
    /// The settings it shows.
    pub fn items(&self) -> &[&'static Item] {
        match self {
            Entry::Setting(item) | Entry::Change { item, .. } => std::slice::from_ref(item),
            Entry::Chips(items) => items,
            _ => &[],
        }
    }
}

/// Settings that belong together, in a box with a name.
#[derive(Debug, Clone)]
pub struct Card {
    /// Empty when the name already stands above the page.
    pub title: &'static str,
    /// Away from its page, a card is named after that and leads there.
    pub page: Option<Page>,
    pub entries: Vec<Entry>,
}

impl Card {
    fn untitled(entry: Entry) -> Card {
        Card { title: "", page: None, entries: vec![entry] }
    }

    /// Pictures and lists need the whole width; so do a lot of settings.
    pub fn wide(&self) -> bool {
        let big = |e: &Entry| match e {
            Entry::Setting(item) => is_tiles(item) || matches!(item.kind, Kind::Apps | Kind::Flags | Kind::Mods),
            Entry::Map | Entry::Change { .. } => false,
            _ => true,
        };
        self.entries.iter().any(big) || self.entries.len() >= 8
    }
}

pub fn visible(config: &Config, item: &Item) -> bool {
    (item.shown)(config) && find(item.parent).is_none_or(|p| (p.shown)(config))
}

pub fn is_tiles(item: &Item) -> bool {
    matches!(item.kind, Kind::CursorTiles | Kind::SkyTiles | Kind::FontTiles | Kind::ScreenTiles | Kind::LookTiles | Kind::HudTiles | Kind::AppTiles | Kind::IconTiles | Kind::LoadingTiles)
}

fn page(config: &Config, page: Page) -> Vec<Card> {
    let mut out: Vec<Card> = Vec::new();
    let mut section = "";
    for item in ITEMS.iter().filter(|i| i.page == page && visible(config, i) && page.tab().main() != Some(i.id)) {
        if item.section != section {
            section = item.section;
            let known = section == page.title() || section == page.tab().title();
            out.push(Card { title: if known { "" } else { section }, page: None, entries: Vec::new() });
        }
        let Some(card) = out.last_mut() else { continue };
        match card.entries.last_mut() {
            Some(Entry::Chips(others)) if item.tile => others.push(item),
            _ if item.tile => card.entries.push(Entry::Chips(vec![item])),
            _ => {
                if item.id == "hud.server" {
                    card.entries.push(Entry::Map);
                }
                card.entries.push(Entry::Setting(item));
            }
        }
    }
    match page {
        Page::Servers => out.push(Card::untitled(Entry::Servers)),
        Page::Played => out.push(Card::untitled(Entry::Played)),
        Page::Speed => out.push(Card::untitled(Entry::Speed)),
        _ if !out.is_empty() && (page != Page::Activity || config.follow_games) => {}
        _ if !config.follow_games => out.push(Card::untitled(Entry::Message {
            title: "Fastrap is not following your games",
            help: "This needs to know which game is running. Fastrap reads that from the log Roblox writes on this PC.",
            button: Some(("Switch it on", "follow-on")),
        })),
        _ => out.push(Card::untitled(Entry::Message {
            title: "The overlay is off",
            help: "Switch it on to change how it looks.",
            button: Some(("Switch it on", "hud-on")),
        })),
    }
    out
}

/// Shown on the first page until the player gives settings of their own a star.
const QUICK: [&str; 6] = ["hud_on", "discord", "roblox.FramerateCap", "roblox.SavedQualityLevel", "renderer_test", "cpu_trial"];
/// More of them would make the first page a list again.
const QUICK_AT_MOST: usize = 8;

/// A few settings on the first page. Large ones, such as pictures to pick from, stay on theirs.
fn quick(config: &Config) -> Vec<Card> {
    let small = |i: &&'static Item| visible(config, i) && !Card::untitled(Entry::Setting(i)).wide() && !matches!(i.kind, Kind::Button(_) | Kind::Order);
    let named = |ids: &mut dyn Iterator<Item = &str>| ids.filter_map(find).filter(small).take(QUICK_AT_MOST).map(Entry::Setting).collect::<Vec<_>>();
    let mut entries = named(&mut config.favorites.iter().map(String::as_str));
    if entries.is_empty() {
        entries = named(&mut QUICK.into_iter());
    }
    vec![Card { title: "Quick settings", page: None, entries }]
}

/// One card for each page, in the order the pages come up.
fn by_page(entries: impl Iterator<Item = (Page, Entry)>) -> Vec<Card> {
    let mut out: Vec<Card> = Vec::new();
    for (page, entry) in entries {
        match out.iter_mut().find(|c| c.page == Some(page)) {
            Some(card) => card.entries.push(entry),
            None => out.push(Card { title: page.title(), page: Some(page), entries: vec![entry] }),
        }
    }
    out
}

fn results(config: &Config, query: &str) -> Vec<Card> {
    let found: Vec<_> = search(query).into_iter().filter(|i| visible(config, i)).collect();
    if found.is_empty() {
        return vec![Card::untitled(Entry::Message {
            title: "No setting matches that",
            help: "Try another word for it, such as fps, font, sky, oof or Discord.",
            button: Some(("Clear the search", "clear-search")),
        })];
    }
    let mut out = by_page(found.iter().take(RESULTS).map(|item| (item.page, Entry::Setting(item))));
    if found.len() > RESULTS {
        out.push(Card::untitled(Entry::Message { title: "There are more matches", help: "Type a few more letters to narrow them down.", button: None }));
    }
    out
}

fn favorites(config: &Config) -> Vec<Card> {
    let all: Vec<_> = config.favorites.iter().filter_map(|id| find(id)).filter(|i| visible(config, i)).collect();
    if all.is_empty() {
        return vec![Card::untitled(Entry::Message {
            title: "No favorites yet",
            help: "Point at any setting, then press the star on the right. Your favorites stay here, one click away.",
            button: None,
        })];
    }
    by_page(all.into_iter().map(|item| (item.page, Entry::Setting(item))))
}

/// Every changed item, followed by the changed parts of it.
pub fn changed(config: &Config) -> Vec<(&'static Item, Option<&'static Item>)> {
    let mut out = Vec::new();
    for item in changes(config) {
        if (item.get)(config) != item.default(config) {
            out.push((item, None));
        }
        out.extend(ITEMS.iter().filter(|i| i.parent == item.id && i.changed(config)).map(|part| (part, Some(item))));
    }
    out
}

fn changes_page(config: &Config) -> Vec<Card> {
    let all = changed(config);
    if all.is_empty() {
        return vec![Card::untitled(Entry::Message {
            title: "Nothing is changed",
            help: "Roblox and Fastrap are as they come. Anything you change shows up here, with a way back.",
            button: None,
        })];
    }
    let mut out = vec![Card::untitled(Entry::Message {
        title: "Everything that differs from the default",
        help: "Put back one at a time below, or everything at once. You can undo either.",
        button: Some(("Put everything back", "reset")),
    })];
    out.extend(by_page(all.into_iter().map(|(item, part_of)| (item.page, Entry::Change { item, part_of }))));
    out
}

pub fn cards(config: &Config, shown: Page, query: &str) -> Vec<Card> {
    if !query.trim().is_empty() {
        return results(config, query);
    }
    match shown {
        Page::Home => quick(config),
        Page::Favorites => favorites(config),
        Page::Changes => changes_page(config),
        shown => page(config, shown),
    }
}

/// Cards side by side, or one across the whole width when the second list is empty.
pub type Band = (Vec<usize>, Vec<usize>);

/// How much further down one column ends than the other.
pub fn uneven(cards: &[(bool, f32)], left: &[usize], right: &[usize]) -> f32 {
    let tall = |all: &[usize]| all.iter().filter_map(|i| cards.get(*i)).map(|c| c.1 + 12.0).sum::<f32>();
    (tall(left) - tall(right)).abs()
}

/// Puts cards of these heights into bands. `wide` ones get one of their own, the others fill
/// two columns that end at about the same height.
pub fn arrange(cards: &[(bool, f32)], columns: usize) -> Vec<Band> {
    let mut out: Vec<Band> = Vec::new();
    let mut at = 0;
    while at < cards.len() {
        let run = cards[at..].iter().take_while(|(wide, _)| !wide && columns > 1).take(10).count();
        if run < 2 {
            out.push((vec![at], Vec::new()));
            at += 1;
            continue;
        }
        // Every way to share out a few cards, with the first one always on the left. Of ways that
        // end about as evenly, the one that reads from side to side.
        let place = |n: usize| {
            let mut best: (Band, f32, f32) = ((Vec::new(), Vec::new()), 0.0, f32::MAX);
            for way in 0..1usize << (n - 1) {
                let (right, left): (Vec<usize>, Vec<usize>) = (at..at + n).partition(|i| *i > at && way >> (i - at - 1) & 1 == 1);
                let off = uneven(cards, &left, &right);
                let same = (at + 1..at + n).filter(|i| left.contains(i) == left.contains(&(i - 1))).count();
                let cost = off + same as f32 * 8.0;
                if cost < best.2 {
                    best = ((left, right), off, cost);
                }
            }
            (best.0, best.1)
        };
        let (all, left) = place(run);
        // A last card that would stand alone beside nothing goes across instead.
        let last = cards[at + run - 1].1;
        if run > 2 && left > last * 0.7 && place(run - 1).1 < left {
            out.push(place(run - 1).0);
            out.push((vec![at + run - 1], Vec::new()));
        } else {
            out.push(all);
        }
        at += run;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(cards: &[Card]) -> Vec<&'static str> {
        cards.iter().flat_map(|c| &c.entries).flat_map(|e| e.items()).map(|i| i.id).collect()
    }

    fn first(cards: &[Card]) -> &Entry {
        &cards[0].entries[0]
    }

    fn set(c: &mut Config, id: &str, value: &str) {
        (find(id).unwrap().set)(c, value);
    }

    #[test]
    fn hidden_settings_leave_the_page() {
        let mut c = Config::default();
        let before = ids(&cards(&c, Page::Cursor, ""));
        assert!(!before.contains(&"cursor.size"), "Roblox's own cursor has no size");
        set(&mut c, "cursor", "Dot");
        let after = ids(&cards(&c, Page::Cursor, ""));
        assert!(after.contains(&"cursor.size") && after.contains(&"cursor.color") && !after.contains(&"cursor.image"));
    }

    #[test]
    fn a_card_does_not_repeat_the_name_above_it() {
        for page in Page::all() {
            let found = cards(&Config::default(), page, "");
            assert!(!found.iter().any(|c| c.title == page.title() || c.title == page.tab().title()), "{page:?}");
        }
    }

    #[test]
    fn what_the_overlay_shows_is_one_group() {
        let found = cards(&Config::default(), Page::Shows, "");
        let chips: Vec<_> = found.iter().flat_map(|c| &c.entries).filter_map(|e| if let Entry::Chips(items) = e { Some(items.len()) } else { None }).collect();
        assert_eq!(chips, [11]);
        assert!(ids(&found).contains(&"hud.server") && ids(&found).contains(&"hud.map"));
    }

    #[test]
    fn every_setting_has_a_place() {
        let mut c = Config::default();
        for (id, value) in [("cursor", "Dot"), ("discord", "true"), ("screen.picture", "C:\\a.png"), ("handle_links", "true")] {
            set(&mut c, id, value);
        }
        let mains: Vec<_> = Tab::ALL.iter().filter_map(|t| t.main()).collect();
        for item in ITEMS.iter().filter(|i| visible(&c, i)) {
            assert!(mains.contains(&item.id) || ids(&cards(&c, item.page, "")).contains(&item.id), "{}", item.id);
        }
        assert!(mains.iter().all(|id| find(id).is_some_and(|i| matches!(i.kind, Kind::Switch))));
    }

    #[test]
    fn cards_fill_two_columns_evenly() {
        let half = |t: f32| (false, t);
        assert_eq!(arrange(&[(true, 200.0), half(300.0), half(120.0), half(150.0)], 2), [(vec![0], vec![]), (vec![1], vec![2, 3])]);
        assert_eq!(arrange(&[half(100.0), (true, 90.0), half(50.0)], 2), [(vec![0], vec![]), (vec![1], vec![]), (vec![2], vec![])]);
        assert_eq!(arrange(&[half(200.0), half(200.0), half(150.0)], 2), [(vec![0], vec![1]), (vec![2], vec![])], "nothing stands beside a hole");
        assert_eq!(arrange(&[half(1.0), half(2.0)], 1).len(), 2);
        assert!(arrange(&[], 2).is_empty());
    }

    #[test]
    fn home_has_no_subtabs_and_its_tools_stay_reachable_without_tracking() {
        assert_eq!(Tab::Home.pages(), &[Page::Home]);
        assert_eq!(header(Page::Home), ("Home", &[][..]));
        assert_eq!(header(Page::Activity), ("Activity", &[][..]));
        let c = Config { follow_games: false, ..Default::default() };
        let activity = cards(&c, Page::Activity, "");
        for page in [Page::Servers, Page::Played, Page::Speed] {
            assert_eq!(page.tab(), Tab::Activity);
            assert!(main_switch(page).is_none());
            assert_eq!(header(page), (page.title(), &[][..]));
            assert_eq!(page_of(&id_of(page)), Some(page));
            let item = ITEMS.iter().find(|item| item.kind == Kind::Button(fastrap_core::settings::Action::OpenPage(page))).unwrap();
            assert!(ids(&activity).contains(&item.id));
            assert!(ids(&cards(&c, Page::Home, page.title())).contains(&item.id));
        }
        assert_eq!(header(Page::Quality).1, Tab::Graphics.pages());
    }

    #[test]
    fn no_page_is_ever_empty() {
        for (follow_games, hud_on) in [(true, true), (true, false), (false, true)] {
            let c = Config { follow_games, hud_on, ..Default::default() };
            for page in Page::all() {
                assert!(!cards(&c, page, "").is_empty(), "{page:?}");
            }
        }
        let off = Config { hud_on: false, ..Default::default() };
        assert!(matches!(first(&cards(&off, Page::Style, "")), Entry::Message { button: Some((_, "hud-on")), .. }));
    }

    #[test]
    fn search_groups_by_page_and_says_when_nothing_matches() {
        let c = Config::default();
        let found = cards(&c, Page::Look, "sound");
        assert_eq!(found[0].page, Some(Page::Sounds));
        assert!(ids(&found).contains(&"sound.death"));
        assert!(matches!(first(&cards(&c, Page::Favorites, "qqqqzz")), Entry::Message { button: Some(_), .. }));
    }

    #[test]
    fn changes_list_parts_under_what_they_belong_to() {
        let mut c = Config::default();
        assert!(matches!(first(&cards(&c, Page::Changes, "")), Entry::Message { .. }));
        set(&mut c, "screen.background", "#112233");
        set(&mut c, "cursor", "Dot");
        let all = changed(&c);
        assert_eq!(all.iter().map(|(i, p)| (i.id, p.map(|p| p.id))).collect::<Vec<_>>(), [("cursor", None), ("screen.background", Some("screen"))]);
    }

    #[test]
    fn every_changed_row_of_the_changes_page_is_counted() {
        let mut c = Config::default();
        set(&mut c, "cursor", "Dot");
        set(&mut c, "cursor.size", "18");
        set(&mut c, "screen.background", "#112233");
        let rows = ids(&cards(&c, Page::Changes, "")).len();
        // The sidebar's badge is this number.
        assert_eq!((changed(&c).len(), rows), (3, 3));
    }

    #[test]
    fn favorites_keep_their_order() {
        let c = Config { favorites: vec!["sky".into(), "cursor".into(), "gone".into()], ..Default::default() };
        assert_eq!(ids(&cards(&c, Page::Favorites, "")), ["sky", "cursor"]);
        assert!(matches!(first(&cards(&Config::default(), Page::Favorites, "")), Entry::Message { .. }));
    }

    #[test]
    fn the_first_page_has_a_few_settings_and_then_the_ones_with_a_star() {
        let mut c = Config::default();
        assert_eq!(ids(&cards(&c, Page::Home, "")), QUICK);
        c.favorites = vec!["cursor".into(), "reset".into(), "version.reinstall".into()];
        assert_eq!(ids(&cards(&c, Page::Home, "")), QUICK, "none of these fits there");
        c.favorites.push("borderless".into());
        assert_eq!(ids(&cards(&c, Page::Home, "")), ["borderless"]);
    }

    #[test]
    fn pages_and_tabs_have_stable_ids() {
        for page in Page::all() {
            assert_eq!(page_of(&id_of(page)), Some(page));
        }
        assert_eq!((page_of("tab:Overlay"), page_of("sky"), page_of("nope")), (Some(Page::Shows), Some(Page::Sky), None));
    }
}
