//! What the companion asks the web, on a thread of its own so nothing waits for it.

use fastrap_core::{Result, net, web};
use serde_json::Value;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

const LIMIT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Game {
    pub universe: u64,
    pub name: String,
    /// The address of the game's picture, for Discord.
    pub icon: Option<String>,
}

/// Where the answers come from. Tests use their own.
pub trait Source: Send + 'static {
    fn game(&self, universe: u64, place: u64, icon: bool) -> Game;
    fn location(&self, ip: &str) -> Result<web::Spot>;
    fn picture(&self, asset: u64) -> Option<String>;
}

pub struct Online;

impl Source for Online {
    fn game(&self, universe: u64, place: u64, icon: bool) -> Game {
        let universe = if universe == 0 { web::universe_of(place).unwrap_or(0) } else { universe };
        if universe == 0 {
            return Game::default();
        }
        let name = web::games(&[universe]).ok().and_then(|found| found.into_iter().next()).map(|hit| hit.name);
        let url = format!(
            "https://thumbnails.roblox.com/v1/games/icons?universeIds={universe}&size=512x512&format=Png&isCircular=false"
        );
        Game { universe, name: name.unwrap_or_default(), icon: icon.then(|| thumbnail(&url)).flatten() }
    }

    fn location(&self, ip: &str) -> Result<web::Spot> {
        web::locate(ip)
    }

    fn picture(&self, asset: u64) -> Option<String> {
        thumbnail(&format!("https://thumbnails.roblox.com/v1/assets?assetIds={asset}&size=512x512&format=Png"))
    }
}

fn thumbnail(url: &str) -> Option<String> {
    picture_url(&net::json(url, LIMIT).ok()?)
}

/// Only an address on Roblox's own picture servers is passed on to Discord.
fn picture_url(answer: &Value) -> Option<String> {
    let first = answer.get("data")?.get(0)?;
    let url = first.get("imageUrl")?.as_str()?;
    let host = url.strip_prefix("https://")?.split(['/', '?', '#']).next()?;
    let plain = host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    let done = first.get("state").and_then(Value::as_str) == Some("Completed");
    (done && plain && host.ends_with(".rbxcdn.com") && url.len() <= 256).then(|| url.into())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ask {
    Game { universe: u64, place: u64, icon: bool },
    Location(String),
    Picture(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    Game { place: u64, game: Game },
    Location { ip: String, spot: Option<web::Spot> },
    Picture { asset: u64, url: Option<String> },
}

pub struct Lookups {
    ask: Sender<Ask>,
    answers: Receiver<Answer>,
}

impl Lookups {
    pub fn new(source: Box<dyn Source>) -> Self {
        let (ask, questions) = channel::<Ask>();
        let (send, answers) = channel();
        // Not joined: a request still under way must not hold up the end of the companion.
        std::thread::spawn(move || {
            for question in questions {
                let answer = match question {
                    Ask::Game { universe, place, icon } => Answer::Game { place, game: source.game(universe, place, icon) },
                    Ask::Location(ip) => {
                        let spot = source.location(&ip).map_err(fastrap_core::log::line).ok();
                        Answer::Location { ip, spot }
                    }
                    Ask::Picture(asset) => Answer::Picture { asset, url: source.picture(asset) },
                };
                if send.send(answer).is_err() {
                    break;
                }
            }
        });
        Self { ask, answers }
    }

    pub fn ask(&self, question: Ask) {
        // The thread only ends when this is dropped.
        let _ = self.ask.send(question);
    }

    pub fn answers(&self) -> Vec<Answer> {
        self.answers.try_iter().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn only_finished_roblox_pictures_are_used() {
        let answer = |state: &str, url: &str| json!({"data": [{"state": state, "imageUrl": url}]});
        let good = "https://tr.rbxcdn.com/a/512/512/Image/Png";
        assert_eq!(picture_url(&answer("Completed", good)), Some(good.into()));
        assert_eq!(picture_url(&answer("Pending", good)), None);
        for bad in ["http://tr.rbxcdn.com/a", "https://evil.io/a.rbxcdn.com", "https://a@tr.rbxcdn.com/a"] {
            assert_eq!(picture_url(&answer("Completed", bad)), None, "{bad}");
        }
        assert_eq!(picture_url(&json!({"data": []})), None);
        assert_eq!(picture_url(&json!("junk")), None);
    }
}
