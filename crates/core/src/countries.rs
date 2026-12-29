//! Every country's name in every language Fastrap speaks, and a point inside it.

use crate::lang::{self, LANGUAGES};

/// From Natural Earth, which is in the public domain; `tools/world.py` makes it. Each line has
/// the code, latitude, longitude and the names in the order of `LANGUAGES`.
const ALL: &str = include_str!("../../../assets/stage/countries.tsv");

fn row(code: &str) -> Option<impl Iterator<Item = &'static str>> {
    ALL.lines().map(|line| line.split('\t')).find_map(|mut parts| (parts.next()?.eq_ignore_ascii_case(code)).then_some(parts))
}

/// The country's name in the language in use, or the code itself for one nobody knows.
pub fn name(code: &str) -> String {
    let at = LANGUAGES.iter().position(|(id, _)| *id == lang::current()).unwrap_or(0);
    row(code).and_then(|mut parts| parts.nth(2 + at)).unwrap_or(code).into()
}

/// Latitude and longitude, for a server whose own are not known.
pub fn middle(code: &str) -> Option<(f32, f32)> {
    let mut parts = row(code)?;
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_country_has_a_name_in_every_language_and_a_place() {
        assert_eq!(ALL.lines().count(), 250);
        for line in ALL.lines() {
            let parts: Vec<&str> = line.split('\t').collect();
            assert_eq!(parts.len(), 3 + LANGUAGES.len(), "{line}");
            assert!(parts.iter().all(|p| !p.trim().is_empty()), "{line}");
            let (lat, lon) = middle(parts[0]).unwrap();
            assert!(lat.abs() <= 90.0 && lon.abs() <= 180.0, "{line}");
        }
    }

    #[test]
    fn codes_nobody_knows_stay_as_they_are() {
        assert_eq!((name("SG").as_str(), name("us").as_str(), name("ZZ").as_str()), ("Singapore", "United States", "ZZ"));
        assert_eq!((middle("ZZ"), middle("")), (None, None));
    }
}
