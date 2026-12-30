//! What the companion asks the web, on a thread of its own so nothing waits for it.

use fastrap_core::paths::Paths;
use fastrap_core::{Result, net, web};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::Arc;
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
pub trait Source: Send + Sync + 'static {
    fn universe(&self, place: u64) -> u64;
    fn game(&self, universe: u64, place: u64, icon: bool) -> Game;
    fn location(&self, ip: &str) -> Result<web::Spot>;
    fn picture(&self, asset: u64) -> Option<String>;
    /// The game's wide picture as a file.
    fn cover(&self, universe: u64) -> Option<PathBuf>;
}

pub struct Online(pub Paths);

impl Source for Online {
    fn universe(&self, place: u64) -> u64 {
        web::universe_of(place).unwrap_or(0)
    }

    fn game(&self, universe: u64, place: u64, icon: bool) -> Game {
        let universe = if universe == 0 { self.universe(place) } else { universe };
        if universe == 0 {
            return Game::default();
        }
        let name = web::games(&[universe]).ok().and_then(|found| found.into_iter().find(|hit| hit.universe == universe)).map(|hit| hit.name);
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

    fn cover(&self, universe: u64) -> Option<PathBuf> {
        web::covers(&self.0, &[universe]).into_iter().next().map(|(_, file)| file)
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
    Universe { place: u64, universe: u64 },
    Cover { universe: u64, file: PathBuf },
}

pub struct Lookups {
    ask: Sender<Ask>,
    covers: Sender<u64>,
    answers: Receiver<Answer>,
}

impl Lookups {
    pub fn new(source: Box<dyn Source>, with_cover: bool) -> Self {
        let source: Arc<dyn Source> = source.into();
        let (ask, questions) = channel::<Ask>();
        let (covers, artwork) = channel::<u64>();
        let (send, answers) = channel();
        // A slow name, Discord icon or location must not hold up a loading screen, or vice versa.
        // One download at a time, skipping past games the player has already moved on from.
        if with_cover {
            let (source, send) = (source.clone(), send.clone());
            std::thread::spawn(move || {
                fastrap_core::system::yield_to_game();
                while let Ok(first) = artwork.recv() {
                    let universe = artwork.try_iter().last().unwrap_or(first);
                    if let Some(file) = source.cover(universe)
                        && send.send(Answer::Cover { universe, file }).is_err()
                    {
                        break;
                    }
                }
            });
        }
        // Not joined: a request still under way must not hold up the end of the companion.
        std::thread::spawn(move || {
            fastrap_core::system::yield_to_game();
            for question in questions {
                let answer = match question {
                    Ask::Game { mut universe, place, icon } => {
                        if universe == 0 {
                            universe = source.universe(place);
                            if universe != 0 && send.send(Answer::Universe { place, universe }).is_err() {
                                break;
                            }
                        }
                        let game = if universe == 0 { Game::default() } else { source.game(universe, place, icon) };
                        Answer::Game { place, game }
                    }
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
        Self { ask, covers, answers }
    }

    pub fn cover(&self, universe: u64) {
        let _ = self.covers.send(universe);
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
    fn the_cover_does_not_wait_for_the_game_name() {
        use std::sync::Mutex;
        struct Delayed(Mutex<Receiver<()>>);
        impl Source for Delayed {
            fn universe(&self, _: u64) -> u64 {
                5
            }
            fn game(&self, universe: u64, _: u64, _: bool) -> Game {
                let _ = self.0.lock().unwrap().recv_timeout(LIMIT);
                Game { universe, name: "Doors".into(), ..Default::default() }
            }
            fn location(&self, _: &str) -> Result<web::Spot> { unreachable!() }
            fn picture(&self, _: u64) -> Option<String> { unreachable!() }
            fn cover(&self, universe: u64) -> Option<PathBuf> {
                Some(format!("{universe}.png").into())
            }
        }
        let (release, wait) = channel();
        let lookups = Lookups::new(Box::new(Delayed(Mutex::new(wait))), true);
        let next = || lookups.answers.recv_timeout(Duration::from_secs(3)).unwrap();
        lookups.ask(Ask::Game { universe: 0, place: 77, icon: false });
        assert_eq!(next(), Answer::Universe { place: 77, universe: 5 });
        lookups.cover(5);
        assert_eq!(next(), Answer::Cover { universe: 5, file: "5.png".into() });
        release.send(()).unwrap();
        assert!(matches!(next(), Answer::Game { place: 77, .. }));
    }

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
