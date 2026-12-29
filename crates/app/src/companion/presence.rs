//! What Discord is told, including what a game asks for with the BloxstrapRPC messages
//! `SetRichPresence` and `SetLaunchData`. Everything a game sends is untrusted.

use fastrap_core::{activity::Server, config::Config, link::encode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;

const TEXT_LIMIT: usize = 128;
const LAUNCH_DATA_LIMIT: usize = 200;
const BUTTON_URL_LIMIT: usize = 512;
/// The year 9999, in seconds.
const LATEST_TIME: u64 = 253_402_300_799;
const RESET: &str = "<reset>";

/// The game being played.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Playing {
    pub server: Server,
    pub name: String,
    pub location: String,
    /// Two letters, once the location is known.
    pub country: String,
    /// Latitude and longitude of the server.
    pub at: Option<(f32, f32)>,
    pub icon: Option<String>,
    /// When this game was entered, kept across its own teleports.
    pub since: u64,
}

#[derive(Deserialize)]
struct Message {
    command: String,
    #[serde(default)]
    data: Value,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Presence {
    details: Option<String>,
    state: Option<String>,
    time_start: Option<u64>,
    time_end: Option<u64>,
    small_image: Option<Image>,
    large_image: Option<Image>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Image {
    asset_id: Option<u64>,
    hover_text: Option<String>,
    #[serde(default)]
    clear: bool,
    #[serde(default)]
    reset: bool,
}

/// One picture as the game changed it. `None` leaves the usual one.
#[derive(Debug, Default, PartialEq)]
struct Picture {
    /// `Some(None)` shows no picture.
    url: Option<Option<String>>,
    text: Option<String>,
    /// The asset whose address is still being looked up.
    waiting: Option<u64>,
}

impl Picture {
    fn apply(&mut self, image: Image) -> Option<u64> {
        if image.clear {
            *self = Picture { url: Some(None), ..Default::default() };
        } else if image.reset {
            *self = Picture::default();
        } else {
            if let Some(text) = image.hover_text.and_then(text) {
                self.text = Some(text);
            }
            if let Some(asset) = image.asset_id.filter(|a| *a != 0) {
                self.waiting = Some(asset);
                return Some(asset);
            }
        }
        None
    }
}

/// Changes a game has asked for. Starts empty in every server.
#[derive(Debug, Default, PartialEq)]
pub struct Custom {
    details: Option<String>,
    state: Option<String>,
    /// Milliseconds; `Some(None)` shows no time.
    start: Option<Option<u64>>,
    end: Option<u64>,
    small: Picture,
    large: Picture,
    launch_data: String,
}

/// Text short enough to show, without control characters.
fn text(raw: String) -> Option<String> {
    (raw.chars().count() <= TEXT_LIMIT).then(|| raw.chars().filter(|c| !c.is_control()).collect())
}

fn line(current: &mut Option<String>, sent: Option<String>) {
    match sent {
        Some(sent) if sent == RESET => *current = None,
        Some(sent) => *current = text(sent).or_else(|| current.take()),
        None => {}
    }
}

fn millis(seconds: u64) -> Option<u64> {
    (seconds <= LATEST_TIME).then(|| seconds * 1000)
}

/// How many pictures' addresses are kept.
const REMEMBERED: usize = 32;

/// Looks pictures up one at a time, so that a game cannot queue up endless lookups: what a
/// picture waits for when the last one is answered is all that is still wanted.
#[derive(Debug, Default)]
pub struct Pictures {
    asked: Option<u64>,
    known: VecDeque<(u64, String)>,
}

impl Pictures {
    /// Fills in pictures already known and returns the asset to look up now, if any.
    pub fn next(&mut self, custom: &mut Custom) -> Option<u64> {
        for asset in custom.waiting() {
            if let Some((_, url)) = self.known.iter().find(|(known, _)| *known == asset) {
                custom.picture(asset, Some(url.clone()));
            }
        }
        if self.asked.is_some() {
            return None;
        }
        self.asked = custom.waiting().first().copied();
        self.asked
    }

    pub fn found(&mut self, custom: &mut Custom, asset: u64, url: Option<String>) {
        self.asked = None;
        if let Some(url) = &url {
            self.known.push_front((asset, url.clone()));
            self.known.truncate(REMEMBERED);
        }
        custom.picture(asset, url);
    }
}

impl Custom {
    /// The assets whose pictures are still needed.
    fn waiting(&self) -> Vec<u64> {
        [&self.small, &self.large].into_iter().filter_map(|p| p.waiting).collect()
    }

    /// Takes one message from the game and returns the assets whose pictures are needed.
    /// A message with a wrong type anywhere is dropped whole.
    pub fn apply(&mut self, message: &str) -> Vec<u64> {
        let Ok(message) = serde_json::from_str::<Message>(message) else { return Vec::new() };
        match message.command.as_str() {
            "SetLaunchData" => {
                if let Some(data) = message.data.as_str().filter(|d| d.chars().count() <= LAUNCH_DATA_LIMIT) {
                    self.launch_data = data.into();
                }
                Vec::new()
            }
            "SetRichPresence" => {
                let Ok(sent) = serde_json::from_value::<Presence>(message.data) else { return Vec::new() };
                line(&mut self.details, sent.details);
                line(&mut self.state, sent.state);
                match sent.time_start {
                    Some(0) => self.start = Some(None),
                    Some(at) => self.start = millis(at).map(Some).or(self.start),
                    None => {}
                }
                match sent.time_end {
                    Some(0) => self.end = None,
                    Some(at) => self.end = millis(at).or(self.end),
                    None => {}
                }
                let small = sent.small_image.and_then(|i| self.small.apply(i));
                let large = sent.large_image.and_then(|i| self.large.apply(i));
                small.into_iter().chain(large).collect()
            }
            _ => Vec::new(),
        }
    }

    /// The address of an asset's picture arrived.
    pub fn picture(&mut self, asset: u64, url: Option<String>) {
        for picture in [&mut self.small, &mut self.large] {
            if picture.waiting == Some(asset) {
                picture.waiting = None;
                if let Some(url) = &url {
                    picture.url = Some(Some(url.clone()));
                }
            }
        }
    }
}

/// Discord refuses lines shorter than two characters.
fn shown(text: &str) -> Option<String> {
    let mut text: String = text.trim().chars().take(TEXT_LIMIT).collect();
    if text.is_empty() {
        return None;
    }
    if text.chars().count() < 2 {
        text.push('\u{2800}');
    }
    Some(text)
}

/// A link that takes others into the same public server.
pub fn server_link(server: &Server) -> Option<String> {
    let job = &server.job;
    let plain = !job.is_empty() && job.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    (plain && !server.private && server.place != 0)
        .then(|| format!("https://www.roblox.com/games/start?placeId={}&gameInstanceId={job}", server.place))
}

/// The activity for Discord's `SET_ACTIVITY`.
pub fn activity(config: &Config, playing: &Playing, custom: &Custom) -> Value {
    if !config.discord_show_game {
        return json!({ "details": "Playing Roblox", "timestamps": { "start": playing.since } });
    }
    let name = shown(&playing.name);
    let mut activity = serde_json::Map::new();
    let details = custom.details.as_deref().and_then(shown).or_else(|| name.clone()).unwrap_or_else(|| "Playing Roblox".into());
    activity.insert("details".into(), details.into());
    let state = match &custom.state {
        Some(state) => shown(state),
        None => playing.server.private.then(|| "In a private server".into()),
    };
    if let Some(state) = state {
        activity.insert("state".into(), state.into());
    }
    let mut times = serde_json::Map::new();
    if let Some(start) = custom.start.unwrap_or(Some(playing.since)) {
        times.insert("start".into(), start.into());
    }
    if let Some(end) = custom.end {
        times.insert("end".into(), end.into());
    }
    activity.insert("timestamps".into(), times.into());

    let mut assets = serde_json::Map::new();
    for (key, picture, usual_url, usual_text) in [
        ("large", &custom.large, playing.icon.clone(), name),
        ("small", &custom.small, None, None),
    ] {
        let Some(url) = picture.url.clone().unwrap_or(usual_url) else { continue };
        assets.insert(format!("{key}_image"), url.into());
        if let Some(text) = picture.text.as_deref().and_then(shown).or(usual_text) {
            assets.insert(format!("{key}_text"), text.into());
        }
    }
    if !assets.is_empty() {
        activity.insert("assets".into(), assets.into());
    }

    if let Some(mut url) = server_link(&playing.server).filter(|_| config.discord_join_button) {
        if !custom.launch_data.is_empty() {
            let with = format!("{url}&launchData={}", encode(&custom.launch_data));
            if with.len() <= BUTTON_URL_LIMIT {
                url = with;
            }
        }
        activity.insert("buttons".into(), json!([{ "label": "Join server", "url": url }]));
    }
    activity.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing() -> Playing {
        let server = Server { place: 7, job: "ab-12".into(), ..Default::default() };
        Playing { server, name: "Doors".into(), icon: Some("https://tr.rbxcdn.com/a".into()), since: 1000, ..Default::default() }
    }

    fn config(join: bool, show: bool) -> Config {
        Config { discord_join_button: join, discord_show_game: show, ..Default::default() }
    }

    fn set(custom: &mut Custom, data: Value) -> Vec<u64> {
        custom.apply(&json!({"command": "SetRichPresence", "data": data}).to_string())
    }

    #[test]
    fn the_usual_activity() {
        let plain = activity(&config(false, true), &playing(), &Custom::default());
        assert_eq!(plain, json!({"details": "Doors", "timestamps": {"start": 1000},
            "assets": {"large_image": "https://tr.rbxcdn.com/a", "large_text": "Doors"}}));
        let joinable = activity(&config(true, true), &playing(), &Custom::default());
        assert_eq!(joinable["buttons"][0]["url"], "https://www.roblox.com/games/start?placeId=7&gameInstanceId=ab-12");

        let mut private = playing();
        private.server.private = true;
        let private = activity(&config(true, true), &private, &Custom::default());
        assert!(private.get("buttons").is_none() && private["state"] == "In a private server");

        let hidden = activity(&config(true, false), &playing(), &Custom::default());
        assert_eq!(hidden, json!({"details": "Playing Roblox", "timestamps": {"start": 1000}}));
    }

    #[test]
    fn a_game_changes_and_resets_lines_times_and_pictures() {
        let mut custom = Custom::default();
        let asks = set(&mut custom, json!({"details": "Floor 3", "state": "x", "timeStart": 5, "timeEnd": 9,
            "smallImage": {"assetId": 11, "hoverText": "Key"}, "largeImage": {"clear": true}}));
        assert_eq!(asks, [11]);
        custom.picture(11, Some("https://tr.rbxcdn.com/k".into()));
        let shown = activity(&config(false, true), &playing(), &custom);
        assert_eq!(shown, json!({"details": "Floor 3", "state": "x\u{2800}", "timestamps": {"start": 5000, "end": 9000},
            "assets": {"small_image": "https://tr.rbxcdn.com/k", "small_text": "Key"}}));

        set(&mut custom, json!({"details": "<reset>", "state": "<reset>", "timeStart": 0, "timeEnd": 0,
            "smallImage": {"reset": true}, "largeImage": {"reset": true}}));
        let back = activity(&config(false, true), &playing(), &custom);
        assert_eq!(back["details"], "Doors");
        assert_eq!(back["timestamps"], json!({}));
        assert_eq!(back["assets"]["large_text"], "Doors");
        assert!(back.get("state").is_none() && back["assets"].get("small_image").is_none());
    }

    #[test]
    fn untrusted_messages_are_checked() {
        let mut custom = Custom::default();
        let long = "x".repeat(129);
        set(&mut custom, json!({"details": long, "state": "ok\u{0}\n then", "timeStart": u64::MAX}));
        assert_eq!(custom.details, None);
        assert_eq!(custom.state.as_deref(), Some("ok then"));
        assert_eq!(custom.start, None);
        for junk in [json!({"details": "a", "timeStart": "soon"}), json!({"details": 5}), json!({"smallImage": 3}),
            json!({"timeEnd": -1}), json!("text"), json!(null)] {
            assert!(set(&mut custom, junk.clone()).is_empty());
            assert_eq!(custom.details, None, "{junk}");
        }
        for junk in ["", "[]", "{}", r#"{"command":"Run","data":{"details":"a"}}"#, r#"{"command":5}"#] {
            custom.apply(junk);
        }
        assert_eq!(custom.details, None);

        custom.apply(&json!({"command": "SetLaunchData", "data": "a b&c"}).to_string());
        custom.apply(&json!({"command": "SetLaunchData", "data": "x".repeat(201)}).to_string());
        custom.apply(&json!({"command": "SetLaunchData", "data": {}}).to_string());
        let url = activity(&config(true, true), &playing(), &custom)["buttons"][0]["url"].clone();
        assert!(url.as_str().unwrap().ends_with("&launchData=a%20b%26c"), "{url}");
        custom.apply(&json!({"command": "SetLaunchData", "data": "é".repeat(200)}).to_string());
        let url = activity(&config(true, true), &playing(), &custom)["buttons"][0]["url"].clone();
        assert!(!url.as_str().unwrap().contains("launchData"), "too long for a button");
    }

    #[test]
    fn only_the_newest_picture_is_looked_up_and_answers_are_kept() {
        let (mut custom, mut pictures) = (Custom::default(), Pictures::default());
        let want = |custom: &mut Custom, asset: u64| set(custom, json!({"largeImage": {"assetId": asset}}));
        want(&mut custom, 1);
        assert_eq!(pictures.next(&mut custom), Some(1));
        for asset in 2..100 {
            want(&mut custom, asset);
            assert_eq!(pictures.next(&mut custom), None, "one is under way");
        }
        pictures.found(&mut custom, 1, Some("u1".into()));
        assert_eq!(pictures.next(&mut custom), Some(99));
        pictures.found(&mut custom, 99, Some("u99".into()));
        want(&mut custom, 1);
        assert_eq!(pictures.next(&mut custom), None);
        assert_eq!(custom.large.url, Some(Some("u1".into())));
        for asset in 100..200 {
            want(&mut custom, asset);
            let asked = pictures.next(&mut custom).unwrap();
            pictures.found(&mut custom, asked, Some("u".into()));
        }
        assert_eq!(pictures.known.len(), REMEMBERED);
    }

    #[test]
    fn a_server_link_needs_a_public_server() {
        let mut server = playing().server;
        assert!(server_link(&server).is_some());
        server.job = "a&b".into();
        assert!(server_link(&server).is_none());
    }
}
