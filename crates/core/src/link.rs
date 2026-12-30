//! Links from the Roblox website, and links people paste.

/// A launch request. `raw` may hold a one-time login ticket, so it is never printed.
#[derive(Clone, PartialEq, Default)]
pub struct Link {
    raw: String,
    pub kind: Kind,
    pub place: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum Kind {
    #[default]
    Home,
    Game,
    Server,
    PrivateServer,
    FollowUser,
    PlayTogether,
    Other,
}

impl std::fmt::Debug for Link {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.describe())
    }
}

impl Link {
    pub fn home() -> Self {
        Self::default()
    }

    pub fn game(place: u64) -> Self {
        Self { raw: format!("roblox://experiences/start?placeId={place}"), kind: Kind::Game, place: Some(place) }
    }

    /// A page of the Roblox app, such as `avatar`.
    pub fn page(name: &str) -> Self {
        let name: String = name.chars().filter(char::is_ascii_alphanumeric).collect();
        Self { raw: format!("roblox://navigation/{name}"), kind: Kind::Home, place: None }
    }

    /// Whether this only opens the app, on no page in particular.
    pub fn is_plain(&self) -> bool {
        self.raw.is_empty()
    }

    pub fn server(place: u64, job: &str) -> Self {
        let job: String = job.chars().filter(|c| c.is_ascii_hexdigit() || *c == '-').collect();
        Self {
            raw: format!("roblox://experiences/start?placeId={place}&gameInstanceId={job}"),
            kind: Kind::Server,
            place: Some(place),
        }
    }

    /// Accepts only Roblox launch links. Characters that could break out of a single
    /// command line argument are percent-encoded.
    pub fn parse(input: &str) -> Option<Self> {
        let input = input.trim();
        if input.is_empty() {
            return Some(Self::home());
        }
        let lower = input.to_ascii_lowercase();
        if !lower.starts_with("roblox-player:") && !lower.starts_with("roblox:") {
            return None;
        }
        let mut raw = String::with_capacity(input.len());
        for c in input.chars() {
            match c {
                '"' => raw.push_str("%22"),
                '\\' => raw.push_str("%5C"),
                c if c.is_whitespace() => raw.push_str("%20"),
                c if c.is_control() => {}
                c => raw.push(c),
            }
        }
        let query = match field(&raw, "placelauncherurl:") {
            Some(url) => decode(url),
            None => raw.clone(),
        };
        let place = param(&query, "placeId").and_then(|p| p.parse().ok()).filter(|p| *p != 0);
        let kind = match param(&query, "request") {
            Some("RequestGame") => Kind::Game,
            Some("RequestGameJob") => Kind::Server,
            Some("RequestPrivateGame") => Kind::PrivateServer,
            Some("RequestFollowUser") => Kind::FollowUser,
            Some("RequestPlayTogetherGame") => Kind::PlayTogether,
            Some(_) => Kind::Other,
            None if param(&query, "gameInstanceId").is_some() => Kind::Server,
            None if param(&query, "accessCode").or(param(&query, "linkCode")).is_some() => Kind::PrivateServer,
            None if lower.contains("share_links") => Kind::PrivateServer,
            None if place.is_some() => Kind::Game,
            None if lower.contains("navigation/home") || lower.contains("launchmode:app") => Kind::Home,
            None => Kind::Other,
        };
        Some(Self { raw, kind, place })
    }

    /// The same game as a page on roblox.com that starts Roblox by itself, signed in as the
    /// account in the browser. `None` for one particular server, which the website ignores.
    pub fn website(&self) -> Option<String> {
        let code = |name| param(&self.raw, name).filter(|c| c.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)));
        match (self.kind, self.place) {
            (Kind::Game, Some(place)) => Some(format!("https://www.roblox.com/games/{place}")),
            (Kind::PrivateServer, Some(place)) => {
                Some(format!("https://www.roblox.com/games/{place}?privateServerLinkCode={}", code("linkCode")?))
            }
            (Kind::PrivateServer, None) => Some(format!("https://www.roblox.com/share?code={}&type={}", code("code")?, code("type")?)),
            _ => None,
        }
    }

    /// Understands what people copy from a browser: a game page, a private server link,
    /// a share link or a bare place id.
    pub fn from_pasted(text: &str) -> Option<Self> {
        let text = text.trim();
        if let Some(link) = Self::parse(text).filter(|_| !text.is_empty()) {
            return Some(link);
        }
        let rest = text.strip_prefix("https://").or(text.strip_prefix("http://")).unwrap_or(text);
        let (host, path) = rest.split_once('/')?;
        let host = host.to_ascii_lowercase();
        if host != "roblox.com" && !host.ends_with(".roblox.com") {
            return None;
        }
        let safe = |s: &str| s.chars().filter(|c| c.is_ascii_alphanumeric() || "-_".contains(*c)).collect::<String>();
        if let Some(code) = param(path, "code").filter(|_| path.contains("share")) {
            let kind = param(path, "type").unwrap_or("Server");
            return Some(Self {
                raw: format!("roblox://navigation/share_links?code={}&type={}", safe(code), safe(kind)),
                kind: Kind::PrivateServer,
                place: None,
            });
        }
        // The website puts a language in front for some people: /de/games/123
        let place: u64 = path.split_once("games/")?.1.split(['/', '?', '#']).next()?.parse().ok()?;
        match param(path, "privateServerLinkCode") {
            Some(code) => Some(Self {
                raw: format!("roblox://experiences/start?placeId={place}&linkCode={}", safe(code)),
                kind: Kind::PrivateServer,
                place: Some(place),
            }),
            None => Some(Self::game(place)),
        }
    }

    /// The single argument handed to Roblox. Contains secrets: do not log it.
    pub fn argument(&self) -> &str {
        &self.raw
    }

    pub fn describe(&self) -> String {
        match self.place {
            Some(place) => format!("{:?}, place {place}", self.kind),
            None => format!("{:?}", self.kind),
        }
    }
}

/// `+`-separated fields of a `roblox-player:` link.
fn field<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    raw.split('+').find_map(|part| {
        part.get(..name.len()).filter(|p| p.eq_ignore_ascii_case(name)).map(|_| &part[name.len()..])
    })
}

fn param<'a>(url: &'a str, name: &str) -> Option<&'a str> {
    url.split(['?', '&', '#', '+']).find_map(|pair| {
        let (key, value) = pair.split_once('=')?;
        (key.eq_ignore_ascii_case(name) && !value.is_empty()).then_some(value)
    })
}

pub fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes[i] == b'%')
            .then(|| bytes.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn web(query: &str) -> String {
        format!(
            "roblox-player:1+launchmode:play+gameinfo:SECRET-TICKET+launchtime:1+placelauncherurl:{}+browsertrackerid:5+robloxLocale:en_us+gameLocale:en_us+channel:+LaunchExp:InApp",
            encode(&format!("https://www.roblox.com/Game/PlaceLauncher.ashx?{query}"))
        )
    }

    #[test]
    fn games_have_a_page_with_a_play_button() {
        let page = |link: Link| link.website();
        assert_eq!(page(Link::game(5)).unwrap(), "https://www.roblox.com/games/5");
        let private = Link::from_pasted("https://www.roblox.com/games/5/Name?privateServerLinkCode=ab-1").unwrap();
        assert_eq!(page(private).unwrap(), "https://www.roblox.com/games/5?privateServerLinkCode=ab-1");
        let shared = Link::from_pasted("https://www.roblox.com/share?code=ab1&type=Server").unwrap();
        assert_eq!(page(shared).unwrap(), "https://www.roblox.com/share?code=ab1&type=Server");
        assert_eq!(page(Link::server(5, "ab-1")), None);
        assert_eq!(page(Link::home()), None);
        assert_eq!(page(Link::parse("roblox://experiences/start?placeId=5&linkCode=a%26b").unwrap()), None);
    }

    #[test]
    fn website_links() {
        for (query, kind, place) in [
            ("request=RequestGame&browserTrackerId=5&placeId=1818&isPlayTogetherGame=false", Kind::Game, Some(1818)),
            ("request=RequestGameJob&placeId=1818&gameId=ab-1", Kind::Server, Some(1818)),
            ("request=RequestPrivateGame&placeId=1818&accessCode=x&linkCode=y", Kind::PrivateServer, Some(1818)),
            ("request=RequestFollowUser&userId=77", Kind::FollowUser, None),
            ("request=RequestPlayTogetherGame&placeId=5&conversationId=9", Kind::PlayTogether, Some(5)),
        ] {
            let link = Link::parse(&web(query)).unwrap();
            assert_eq!((link.kind, link.place), (kind, place), "{query}");
            assert_eq!(link.argument(), web(query));
        }
    }

    #[test]
    fn tickets_are_never_printed() {
        let link = Link::parse(&web("request=RequestGame&placeId=1")).unwrap();
        assert!(!format!("{link:?} {}", link.describe()).contains("SECRET"));
    }

    #[test]
    fn deep_links() {
        assert_eq!(Link::parse("roblox://experiences/start?placeId=42").unwrap(), Link::game(42));
        assert_eq!(Link::parse("roblox://placeId=42").unwrap().kind, Kind::Other);
        assert_eq!(Link::parse("").unwrap().kind, Kind::Home);
        assert_eq!(Link::parse("roblox-player:1+launchmode:app+LaunchExp:InApp").unwrap().kind, Kind::Home);
    }

    #[test]
    fn a_link_cannot_add_arguments() {
        let link = Link::parse("roblox-player:1\" --evil \"C:\\x").unwrap();
        assert!(!link.argument().contains(['"', ' ', '\\']));
        for bad in ["--evil", "https://roblox.com", "file:///c:/x", "robloxx:1", "\" roblox:"] {
            assert!(Link::parse(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn pasted_links() {
        let game = Link::from_pasted("https://www.roblox.com/games/17625359962/RIVALS?x=1#!/about").unwrap();
        assert_eq!(game, Link::game(17625359962));
        assert_eq!(Link::from_pasted("https://www.roblox.com/de/games/5/A").unwrap().place, Some(5));
        let private = Link::from_pasted("https://www.roblox.com/games/5/A?privateServerLinkCode=123abc").unwrap();
        assert_eq!(private.kind, Kind::PrivateServer);
        assert!(private.argument().ends_with("linkCode=123abc"));
        let share = Link::from_pasted("https://www.roblox.com/share?code=abc123&type=Server").unwrap();
        assert_eq!(share.argument(), "roblox://navigation/share_links?code=abc123&type=Server");
        for bad in ["rivals", "", "https://evil.com/games/5", "https://notroblox.com/games/5", "https://roblox.com.evil.io/games/5"] {
            assert!(Link::from_pasted(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn decode_survives_junk() {
        assert_eq!(decode("a%20b%zz%"), "a b%zz%");
        assert_eq!(decode("%€"), "%€");
    }
}
