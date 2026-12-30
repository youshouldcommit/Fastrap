//! Public Roblox data. No login is ever sent.

use crate::paths::{Paths, write_atomic};
use crate::{Error, Result, countries, link::encode, net};
use serde_json::Value;
use std::fs;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const LIMIT: Duration = Duration::from_secs(10);
const ICON_AGE: Duration = Duration::from_secs(7 * 24 * 3600);
const ICONS: &str = "icons";
const COVERS: &str = "covers";
/// What status.roblox.com itself reads.
const STATUS: &str = "https://4277980205320394.hostedstatus.com/1.0/status/59db90dbcdeb2f04dadcf16d";
/// How many ids one request carries.
const BATCH: usize = 50;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hit {
    pub universe: u64,
    pub place: u64,
    pub name: String,
    pub players: u64,
    /// Share of likes, 0 to 100.
    pub rating: Option<u8>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct GameServer {
    pub job: String,
    pub playing: u32,
    pub max: u32,
    pub ping: Option<u32>,
    pub fps: f32,
}

pub fn search(query: &str) -> Result<Vec<Hit>> {
    let query = query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let session = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_millis();
    let url = format!("https://apis.roblox.com/search-api/omni-search?searchQuery={}&pageType=all&sessionId={session}", encode(query));
    let mut hits = parse_search(&fetch(&url)?)?;
    let missing: Vec<u64> = hits.iter().filter(|h| h.place == 0).map(|h| h.universe).collect();
    if !missing.is_empty() {
        // Search results are still worth showing if this second request fails.
        for found in games(&missing).unwrap_or_default() {
            if let Some(hit) = hits.iter_mut().find(|h| h.universe == found.universe) {
                hit.place = found.place;
            }
        }
        hits.retain(|h| h.place != 0);
    }
    Ok(hits)
}

pub fn games(universes: &[u64]) -> Result<Vec<Hit>> {
    let mut all = Vec::new();
    for batch in universes.chunks(BATCH) {
        let url = format!("https://games.roblox.com/v1/games?universeIds={}", join(batch));
        all.extend(parse_games(&fetch(&url)?)?);
    }
    Ok(all)
}

pub fn universe_of(place: u64) -> Result<u64> {
    parse_universe(&fetch(&format!("https://apis.roblox.com/universes/v1/places/{place}/universe"))?)
}

/// Local PNG files with game icons, downloaded once into the cache.
pub fn icons(paths: &Paths, universes: &[u64]) -> Vec<(u64, PathBuf)> {
    let url = |ids: &str| format!("https://thumbnails.roblox.com/v1/games/icons?universeIds={ids}&size=150x150&format=Png&isCircular=false");
    pictures(paths, ICONS, universes, url, parse_icons)
}

/// The same with the wide pictures of games.
pub fn covers(paths: &Paths, universes: &[u64]) -> Vec<(u64, PathBuf)> {
    let url = |ids: &str| {
        format!("https://thumbnails.roblox.com/v1/games/multiget/thumbnails?universeIds={ids}&countPerUniverse=1&defaults=true&size=768x432&format=Png&isCircular=false")
    };
    pictures(paths, COVERS, universes, url, parse_covers)
}

/// The last picture is usable right away, even if a refresh is due or Roblox is offline.
pub fn cached_cover(paths: &Paths, universe: u64) -> Option<PathBuf> {
    cached_picture(paths, COVERS, universe)
}

/// The square icon already on disk, without a network request.
pub fn cached_icon(paths: &Paths, universe: u64) -> Option<PathBuf> {
    cached_picture(paths, ICONS, universe)
}

fn picture_file(paths: &Paths, folder: &str, id: u64) -> PathBuf {
    paths.cache().join(folder).join(format!("{id}.png"))
}

fn cached_picture(paths: &Paths, folder: &str, id: u64) -> Option<PathBuf> {
    let file = picture_file(paths, folder, id);
    (id != 0 && file.is_file()).then_some(file)
}

type Found = Vec<(u64, String)>;

fn pictures(paths: &Paths, folder: &str, universes: &[u64], url: impl Fn(&str) -> String, parse: fn(&[u8]) -> Result<Found>) -> Vec<(u64, PathBuf)> {
    let file = |id: u64| picture_file(paths, folder, id);
    let mut ids: Vec<_> = universes.iter().copied().filter(|id| *id != 0).collect();
    ids.sort_unstable();
    ids.dedup();
    let stale: Vec<u64> = ids
        .iter()
        .copied()
        .filter(|&id| {
            let age = fs::metadata(file(id)).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
            age.is_none_or(|age| age > ICON_AGE)
        })
        .collect();
    for batch in stale.chunks(BATCH) {
        // Offline or refused: the old pictures stay.
        let Ok(found) = fetch(&url(&join(batch))).and_then(|body| parse(&body)) else { break };
        for (id, url) in found.into_iter().filter(|(id, _)| batch.contains(id)) {
            if let Ok(png) = net::bytes(&url, LIMIT)
                && png.starts_with(b"\x89PNG")
            {
                let _ = write_atomic(&file(id), &png);
            }
        }
    }
    universes.iter().filter_map(|&id| Some((id, cached_picture(paths, folder, id)?))).collect()
}

pub fn servers(place: u64) -> Result<Vec<GameServer>> {
    let url = format!("https://games.roblox.com/v1/games/{place}/servers/Public?sortOrder=Desc&excludeFullGames=true&limit=100");
    parse_servers(&fetch(&url)?)
}

/// The parts of Roblox that have a problem right now, as Roblox's own status page names them.
/// Empty while everything works.
pub fn problems() -> Result<Vec<String>> {
    parse_status(&fetch(STATUS)?)
}

/// Where a game server stands.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Spot {
    /// City and country.
    pub name: String,
    /// Two letters, such as `US`, or empty.
    pub country: String,
    /// Latitude and longitude.
    pub at: Option<(f32, f32)>,
}

pub fn locate(ip: &str) -> Result<Spot> {
    if !ip.parse().is_ok_and(is_public) {
        return Err("That is not a public server address".into());
    }
    let body = net::bytes(&format!("https://ipinfo.io/{ip}/json"), LIMIT).map_err(|e| explain(e, "The location service"))?;
    parse_location(&body)
}

fn fetch(url: &str) -> Result<Vec<u8>> {
    net::bytes(url, LIMIT).map_err(|e| explain(e, "Roblox"))
}

fn explain(error: Error, who: &str) -> Error {
    if error.0.contains("http status: 429") {
        Error(format!("{who} is busy, try again in a minute"))
    } else {
        Error(format!("{who} could not be reached. Check your internet connection ({error})"))
    }
}

fn join(ids: &[u64]) -> String {
    ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

fn answer(body: &[u8]) -> Result<Value> {
    serde_json::from_slice(body).map_err(|_| "Roblox sent an answer Fastrap could not read. Try again later".into())
}

fn list<'a>(value: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    value.get(key).and_then(Value::as_array).into_iter().flatten()
}

fn int(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn small(value: &Value, key: &str) -> u32 {
    u32::try_from(int(value, key)).unwrap_or(u32::MAX)
}

fn string(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().into()
}

fn parse_search(body: &[u8]) -> Result<Vec<Hit>> {
    let value = answer(body)?;
    Ok(list(&value, "searchResults")
        .filter(|group| string(group, "contentGroupType") == "Game")
        .flat_map(|group| list(group, "contents"))
        .filter(|game| game.get("isSponsored").and_then(Value::as_bool) != Some(true))
        .map(|game| {
            let up = int(game, "totalUpVotes");
            let votes = up.saturating_add(int(game, "totalDownVotes"));
            Hit {
                universe: int(game, "universeId"),
                place: int(game, "rootPlaceId"),
                name: string(game, "name"),
                players: int(game, "playerCount"),
                rating: (votes > 0).then(|| (u128::from(up) * 100 / u128::from(votes)) as u8),
            }
        })
        .filter(|hit| hit.universe != 0)
        .collect())
}

fn parse_games(body: &[u8]) -> Result<Vec<Hit>> {
    let value = answer(body)?;
    Ok(list(&value, "data")
        .map(|game| Hit {
            universe: int(game, "id"),
            place: int(game, "rootPlaceId"),
            name: string(game, "name"),
            players: int(game, "playing"),
            rating: None,
        })
        .filter(|hit| hit.universe != 0)
        .collect())
}

fn parse_universe(body: &[u8]) -> Result<u64> {
    match int(&answer(body)?, "universeId") {
        0 => Err("Roblox does not know that place".into()),
        id => Ok(id),
    }
}

/// The address of a finished picture.
fn finished(picture: &Value) -> Option<String> {
    let url = string(picture, "imageUrl");
    (string(picture, "state") == "Completed" && is_roblox_picture(&url)).then_some(url)
}

fn parse_icons(body: &[u8]) -> Result<Found> {
    let value = answer(body)?;
    Ok(list(&value, "data").filter_map(|icon| Some((int(icon, "targetId"), finished(icon)?))).filter(|(id, _)| *id != 0).collect())
}

fn parse_covers(body: &[u8]) -> Result<Found> {
    let value = answer(body)?;
    let one = |game: &Value| Some((int(game, "universeId"), list(game, "thumbnails").find_map(finished)?));
    Ok(list(&value, "data").filter_map(one).filter(|(id, _)| *id != 0).collect())
}

fn parse_status(body: &[u8]) -> Result<Vec<String>> {
    const WORKS: u64 = 100;
    let value = answer(body)?;
    let result = value.get("result").unwrap_or(&Value::Null);
    let code = result.get("status_overall").map_or(0, |all| int(all, "status_code"));
    if code == 0 {
        return Err("Roblox did not say how it is doing".into());
    }
    let mut out: Vec<String> = list(result, "status")
        .flat_map(|group| list(group, "containers"))
        .filter(|part| int(part, "status_code") > WORKS)
        .map(|part| string(part, "name"))
        .filter(|name| !name.is_empty())
        .collect();
    out.sort();
    out.dedup();
    if out.is_empty() && code > WORKS {
        out.push("Roblox".into());
    }
    Ok(out)
}

/// Only Roblox's own picture servers, over https, with no login or port tricks in the address.
fn is_roblox_picture(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|rest| rest.split(['/', '?', '#']).next())
        .is_some_and(|host| {
            host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') && host.ends_with(".rbxcdn.com")
        })
}

fn parse_servers(body: &[u8]) -> Result<Vec<GameServer>> {
    let value = answer(body)?;
    Ok(list(&value, "data")
        .map(|server| GameServer {
            job: string(server, "id"),
            playing: small(server, "playing"),
            max: small(server, "maxPlayers"),
            ping: server.get("ping").and_then(Value::as_u64).and_then(|p| u32::try_from(p).ok()),
            fps: server.get("fps").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        })
        .filter(|server| !server.job.is_empty())
        .collect())
}

fn is_public(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_multicast()
        || ip.is_documentation()
        || a == 0
        || a >= 240
        || (a == 100 && (64..128).contains(&b)))
}

fn parse_location(body: &[u8]) -> Result<Spot> {
    let value = answer(body)?;
    let mut place = string(&value, "city");
    if place.is_empty() {
        place = string(&value, "region");
    }
    let country = string(&value, "country");
    let parts: Vec<String> = [place, country.clone()].into_iter().filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return Err("The server's location is not known".into());
    }
    let at = string(&value, "loc").split_once(',').and_then(|(lat, lon)| Some((lat.parse().ok()?, lon.parse().ok()?)));
    let at = at.filter(|(lat, lon): &(f32, f32)| lat.abs() <= 90.0 && lon.abs() <= 180.0).or_else(|| countries::middle(&country));
    Ok(Spot { name: parts.join(", "), country, at })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_skips_sponsored_and_other_groups() {
        let body = br#"{"searchResults":[
            {"contentGroupType":"User","contents":[{"universeId":9}]},
            {"contentGroupType":"Game","contents":[
                {"universeId":1,"name":"A","playerCount":5,"totalUpVotes":3,"totalDownVotes":1,"rootPlaceId":11,"isSponsored":false,"new":{}},
                {"universeId":2,"isSponsored":true},
                {"universeId":3,"name":null,"playerCount":null,"totalUpVotes":null,"rootPlaceId":null}
            ]},
            {"contentGroupType":"Game","contents":null}
        ],"extra":null}"#;
        let hits = parse_search(body).unwrap();
        assert_eq!(hits[0], Hit { universe: 1, place: 11, name: "A".into(), players: 5, rating: Some(75) });
        assert_eq!(hits[1], Hit { universe: 3, ..Default::default() });
        assert_eq!(hits.len(), 2);
        assert!(parse_search(b"{}").unwrap().is_empty());
        assert!(parse_search(b"<html>").is_err());
    }

    #[test]
    fn games_universe_and_servers() {
        let games = parse_games(br#"{"data":[{"id":1,"rootPlaceId":2,"name":"A","playing":3,"price":null},{"id":null}]}"#).unwrap();
        assert_eq!(games, [Hit { universe: 1, place: 2, name: "A".into(), players: 3, rating: None }]);
        assert_eq!(parse_universe(br#"{"universeId":7}"#).unwrap(), 7);
        assert!(parse_universe(br#"{"universeId":null}"#).is_err());
        let servers = parse_servers(br#"{"data":[{"id":"ab","maxPlayers":10,"playing":4,"fps":59.9,"ping":80},{"id":"cd","ping":null},{"playing":1}]}"#).unwrap();
        assert_eq!(servers[0], GameServer { job: "ab".into(), playing: 4, max: 10, ping: Some(80), fps: 59.9 });
        assert_eq!((servers.len(), servers[1].ping), (2, None));
    }

    #[test]
    fn icons_only_from_roblox() {
        let url = "https://tr.rbxcdn.com/a/150/150/Image/Png";
        let body = format!(r#"{{"data":[{{"targetId":1,"state":"Completed","imageUrl":"{url}"}},{{"targetId":2,"state":"Pending","imageUrl":null}}]}}"#);
        assert_eq!(parse_icons(body.as_bytes()).unwrap(), [(1, url.to_string())]);
        for bad in ["http://tr.rbxcdn.com/a", "https://rbxcdn.com.evil.io/a", "https://evil.io/x.rbxcdn.com", "https://evil.io@tr.rbxcdn.com/a", "https://evilrbxcdn.com/a", "file:///c:/x"] {
            assert!(!is_roblox_picture(bad), "{bad}");
        }
    }

    #[test]
    fn covers_belong_to_their_game() {
        let url = "https://tr.rbxcdn.com/a/768/432/Image/Png/noFilter";
        let body = format!(
            r#"{{"data":[{{"universeId":5,"error":null,"thumbnails":[{{"targetId":9,"state":"Pending","imageUrl":null}},{{"targetId":8,"state":"Completed","imageUrl":"{url}"}}]}},{{"universeId":6,"thumbnails":[]}},{{"universeId":7,"thumbnails":null}}]}}"#
        );
        assert_eq!(parse_covers(body.as_bytes()).unwrap(), [(5, url.to_string())]);
    }

    #[test]
    fn the_status_names_what_does_not_work() {
        let of = |all: u32, avatar: u32| {
            let body = format!(
                r#"{{"result":{{"status_overall":{{"status_code":{all}}},"status":[{{"name":"User","status_code":{all},"containers":[{{"name":"Website","status_code":100}},{{"name":"Avatar","status_code":{avatar}}}]}}]}}}}"#
            );
            parse_status(body.as_bytes()).unwrap()
        };
        assert!(of(100, 100).is_empty());
        assert_eq!(of(300, 400), ["Avatar"]);
        assert_eq!(of(500, 100), ["Roblox"], "something is wrong, but not where");
        assert!(parse_status(b"{}").is_err() && parse_status(br#"{"result":{}}"#).is_err());
    }

    #[test]
    fn cached_icons_are_used_without_a_request() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let file = paths.cache().join("icons/5.png");
        write_atomic(&file, b"x").unwrap();
        assert_eq!(cached_icon(&paths, 5).as_ref(), Some(&file));
        assert_eq!(cached_cover(&paths, 5), None);
        assert_eq!(icons(&paths, &[5]), [(5, file)]);
    }

    #[test]
    fn cached_covers_are_available_before_a_refresh() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::at(dir.path());
        let file = paths.cache().join("covers/5.png");
        write_atomic(&file, b"x").unwrap();
        write_atomic(&paths.cache().join("covers/0.png"), b"x").unwrap();
        assert_eq!(covers(&paths, &[0, 5]), [(5, file.clone())]);
        let old = SystemTime::now() - ICON_AGE - Duration::from_secs(10);
        fs::File::options().write(true).open(&file).unwrap().set_modified(old).unwrap();
        assert_eq!(cached_cover(&paths, 5), Some(file));
        assert_eq!(cached_cover(&paths, 0), None);
        assert_eq!(cached_cover(&paths, 7), None);
    }

    #[test]
    fn location() {
        let body = br#"{"ip":"1.2.3.4","city":"Frankfurt am Main","region":"Hesse","country":"DE","loc":"50.11,8.68"}"#;
        assert_eq!(parse_location(body).unwrap(), Spot { name: "Frankfurt am Main, DE".into(), country: "DE".into(), at: Some((50.11, 8.68)) });
        for odd in ["", "x,y", "91,0", "NaN,1"] {
            let body = format!(r#"{{"city":null,"region":"Hesse","loc":"{odd}"}}"#);
            assert_eq!(parse_location(body.as_bytes()).unwrap(), Spot { name: "Hesse".into(), ..Default::default() });
        }
        let body = br#"{"city":"","region":"","country":"SG","loc":""}"#;
        assert_eq!(parse_location(body).unwrap(), Spot { name: "SG".into(), country: "SG".into(), at: Some((1.4, 103.8)) }, "the country says enough");
        assert!(parse_location(br#"{"bogon":true}"#).is_err());
        for bad in ["10.0.0.1", "192.168.1.1", "127.0.0.1", "100.64.0.1", "0.0.0.0", "255.255.255.255", "1.2.3.4/../x", "::1", ""] {
            assert!(!bad.parse().is_ok_and(is_public), "{bad}");
        }
        assert!(is_public(Ipv4Addr::new(128, 116, 48, 33)));
        assert!(locate("10.0.0.1").is_err());
    }

    #[test]
    fn busy_answers_are_readable() {
        assert_eq!(explain(Error("http status: 429".into()), "Roblox").0, "Roblox is busy, try again in a minute");
    }

    #[test]
    #[ignore = "talks to the real services"]
    fn live() {
        let hits = search("natural disaster survival").unwrap();
        let first = hits.first().expect("search found nothing");
        assert!(first.universe != 0 && first.place != 0 && !first.name.is_empty());
        let found = games(&[first.universe]).unwrap();
        assert_eq!(found[0].universe, first.universe);
        assert_eq!(universe_of(found[0].place).unwrap(), first.universe);
        let dir = tempfile::tempdir().unwrap();
        let icons = icons(&Paths::at(dir.path()), &[first.universe]);
        assert_eq!(icons.len(), 1);
        assert_eq!(covers(&Paths::at(dir.path()), &[first.universe]).len(), 1);
        println!("not working: {:?}", problems().unwrap());
        let servers = servers(found[0].place).unwrap();
        assert!(!servers.is_empty() && servers[0].max > 0);
        let location = locate("128.116.48.33").unwrap();
        println!("{} | {} players, rating {:?} | {} servers | {location:?}", first.name, first.players, first.rating, servers.len());
    }
}
