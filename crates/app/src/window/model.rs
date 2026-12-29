//! What is on the screen: which rows a page, a search, Favorites or Changes show, in order.

use fastrap_core::config::Config;
use fastrap_core::settings::{ITEMS, Item, Kind, Page, changes, find, search};

/// How many search results are shown before asking for more letters.
const RESULTS: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Favorites,
    Servers,
    Speed,
    Page(Page),
    Changes,
}

impl View {
    pub fn id(self) -> String {
        match self {
            View::Favorites => "favorites".into(),
            View::Servers => "servers".into(),
            View::Speed => "speed".into(),
            View::Changes => "changes".into(),
            View::Page(page) => format!("{page:?}"),
        }
    }

    pub fn from_id(id: &str) -> Option<View> {
        match id {
            "favorites" => Some(View::Favorites),
            "servers" => Some(View::Servers),
            "speed" => Some(View::Speed),
            "changes" => Some(View::Changes),
            _ => Page::ALL.into_iter().find(|p| format!("{p:?}").eq_ignore_ascii_case(id)).map(View::Page),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            View::Favorites => "Favorites",
            View::Servers => "Find a server",
            View::Speed => "Speed reports",
            View::Page(page) => page.title(),
            View::Changes => "Changes",
        }
    }

    /// What the panel says while no setting is chosen.
    pub fn about(self) -> &'static str {
        match self {
            View::Servers => "The public servers of a game with room for you. The ping is the average of the people playing there, so a low one means they are close to it. Where a server stands is only known once you have been on it. No login is used.",
            View::Speed => "Fastrap counts the frames Windows shows for Roblox while you play and keeps the result on this PC. The 1% low is the speed during the slowest hundredth of the frames. When it is far below the average, you feel stutters.",
            _ => "Click a setting to see what it does.",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub enum Entry {
    /// `item` marks a heading that stands in for a setting's title, and carries its dot.
    Heading { title: &'static str, item: Option<&'static Item>, link: Option<Page>, first: bool },
    /// `titled` is false for tiles whose name is already the heading above them.
    Setting { item: &'static Item, titled: bool },
    Change { item: &'static Item, part_of: Option<&'static Item> },
    /// A page that is not made of settings.
    Servers,
    Speed,
    /// A sentence or two, with a button that runs the setting or thing with this id.
    Message { title: &'static str, help: &'static str, button: Option<(&'static str, &'static str)> },
}

pub fn visible(config: &Config, item: &Item) -> bool {
    (item.shown)(config) && find(item.parent).is_none_or(|p| (p.shown)(config))
}

fn is_tiles(item: &Item) -> bool {
    matches!(item.kind, Kind::CursorTiles | Kind::SkyTiles | Kind::FontTiles | Kind::ScreenTiles | Kind::LookTiles | Kind::HudTiles)
}

fn page(config: &Config, page: Page) -> Vec<Entry> {
    let mut out = Vec::new();
    let mut section = "";
    for item in ITEMS.iter().filter(|i| i.page == page && visible(config, i)) {
        let new = item.section != section;
        section = item.section;
        // A section named like the page would only repeat the title above it.
        let heading = new && (item.section != page.title() || is_tiles(item));
        if heading {
            let tiles = is_tiles(item);
            let title = if tiles { item.title } else { item.section };
            out.push(Entry::Heading { title, item: tiles.then_some(item), link: None, first: out.is_empty() });
        }
        out.push(Entry::Setting { item, titled: !(heading && is_tiles(item)) });
    }
    out
}

fn results(config: &Config, query: &str) -> Vec<Entry> {
    let found: Vec<_> = search(query).into_iter().filter(|i| visible(config, i)).collect();
    if found.is_empty() {
        return vec![Entry::Message {
            title: "No setting matches that",
            help: "Try another word for it, such as fps, font, sky, oof or Discord.",
            button: Some(("Clear the search", "clear-search")),
        }];
    }
    let shown = &found[..found.len().min(RESULTS)];
    let mut pages: Vec<Page> = Vec::new();
    for item in shown {
        if !pages.contains(&item.page) {
            pages.push(item.page);
        }
    }
    let mut out = Vec::new();
    for page in pages {
        out.push(Entry::Heading { title: page.title(), item: None, link: Some(page), first: out.is_empty() });
        out.extend(shown.iter().filter(|i| i.page == page).map(|item| Entry::Setting { item, titled: true }));
    }
    if found.len() > RESULTS {
        out.push(Entry::Message { title: "There are more matches", help: "Type a few more letters to narrow them down.", button: None });
    }
    out
}

fn favorites(config: &Config) -> Vec<Entry> {
    let out: Vec<Entry> = config
        .favorites
        .iter()
        .filter_map(|id| find(id))
        .filter(|i| visible(config, i))
        .map(|item| Entry::Setting { item, titled: true })
        .collect();
    if out.is_empty() {
        return vec![Entry::Message {
            title: "No favorites yet",
            help: "Click any setting, then choose Add to favorites on the right. Your favorites stay here, one click away.",
            button: None,
        }];
    }
    out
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

fn changes_page(config: &Config) -> Vec<Entry> {
    let all = changed(config);
    if all.is_empty() {
        return vec![Entry::Message {
            title: "Nothing is changed",
            help: "Roblox and Fastrap are as they come. Anything you change shows up here, with a way back.",
            button: None,
        }];
    }
    let mut out = vec![Entry::Message {
        title: "Everything that differs from the default",
        help: "Put back one at a time below, or everything at once. You can undo either.",
        button: Some(("Put everything back", "reset")),
    }];
    out.extend(all.into_iter().map(|(item, part_of)| Entry::Change { item, part_of }));
    out
}

pub fn entries(config: &Config, view: View, query: &str) -> Vec<Entry> {
    if !query.trim().is_empty() {
        return results(config, query);
    }
    match view {
        View::Favorites => favorites(config),
        View::Servers => vec![Entry::Servers],
        View::Speed => vec![Entry::Speed],
        View::Page(p) => page(config, p),
        View::Changes => changes_page(config),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(entries: &[Entry]) -> Vec<&'static str> {
        entries
            .iter()
            .filter_map(|e| match e {
                Entry::Setting { item, .. } | Entry::Change { item, .. } => Some(item.id),
                _ => None,
            })
            .collect()
    }

    fn set(c: &mut Config, id: &str, value: &str) {
        (find(id).unwrap().set)(c, value);
    }

    #[test]
    fn hidden_settings_leave_the_page() {
        let mut c = Config::default();
        let before = ids(&entries(&c, View::Page(Page::CursorSky), ""));
        assert!(!before.contains(&"cursor.size"), "Roblox's own cursor has no size");
        set(&mut c, "cursor", "Dot");
        let after = ids(&entries(&c, View::Page(Page::CursorSky), ""));
        assert!(after.contains(&"cursor.size") && after.contains(&"cursor.color") && !after.contains(&"cursor.image"));
    }

    #[test]
    fn tile_sections_use_the_setting_name_as_heading() {
        let found = entries(&Config::default(), View::Page(Page::CursorSky), "");
        assert!(matches!(found[0], Entry::Heading { title: "Cursor", item: Some(_), first: true, .. }));
        assert!(matches!(found[1], Entry::Setting { titled: false, .. }));
    }

    #[test]
    fn search_groups_by_page_and_says_when_nothing_matches() {
        let c = Config::default();
        let found = entries(&c, View::Page(Page::Look), "sound");
        assert!(matches!(found[0], Entry::Heading { link: Some(Page::FontsSounds), .. }));
        assert!(ids(&found).contains(&"sound.death"));
        assert!(matches!(entries(&c, View::Favorites, "qqqqzz")[..], [Entry::Message { button: Some(_), .. }]));
    }

    #[test]
    fn changes_list_parts_under_what_they_belong_to() {
        let mut c = Config::default();
        assert!(matches!(entries(&c, View::Changes, "")[..], [Entry::Message { .. }]));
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
        let rows = ids(&entries(&c, View::Changes, "")).len();
        // The sidebar's badge is this number.
        assert_eq!((changed(&c).len(), rows), (3, 3));
    }

    #[test]
    fn favorites_keep_their_order() {
        let c = Config { favorites: vec!["sky".into(), "cursor".into(), "gone".into()], ..Default::default() };
        assert_eq!(ids(&entries(&c, View::Favorites, "")), ["sky", "cursor"]);
        assert!(matches!(entries(&Config::default(), View::Favorites, "")[..], [Entry::Message { .. }]));
    }

    #[test]
    fn views_have_stable_ids() {
        for view in [View::Favorites, View::Servers, View::Speed, View::Changes, View::Page(Page::Graphics)] {
            assert_eq!(View::from_id(&view.id()), Some(view));
        }
    }
}
