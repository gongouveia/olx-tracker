use std::fmt;

use super::models::LocationResult;

/// How many autocomplete names a `City not found` error suggests
const SUGGESTION_LIMIT: usize = 5;

/// Where a `--city` name points: a city or parish (`city_id`) or a district (`region_id`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    City(i64),
    Region(i64),
}

impl Place {
    pub const fn city_id(self) -> Option<i64> {
        match self {
            Self::City(id) => Some(id),
            Self::Region(_) => None,
        }
    }

    pub const fn region_id(self) -> Option<i64> {
        match self {
            Self::Region(id) => Some(id),
            Self::City(_) => None,
        }
    }
}

/// No autocomplete result has a city or region named exactly like the query
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CityNotFound {
    pub name: String,
    pub suggestions: Vec<String>,
}

impl fmt::Display for CityNotFound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "City not found: {}", self.name)?;
        if !self.suggestions.is_empty() {
            write!(f, ". Did you mean: {}?", self.suggestions.join(", "))?;
        }
        Ok(())
    }
}

impl std::error::Error for CityNotFound {}

/// Picks an exact city name first, then an exact region (district) name
pub fn resolve_place(name: &str, results: &[LocationResult]) -> Result<Place, CityNotFound> {
    let wanted = name.trim().to_lowercase();
    let city = results.iter().find_map(|loc| {
        let named = loc.city.name.to_lowercase() == wanted
            || loc.city.normalized_name.as_deref().is_some_and(|n| n.to_lowercase() == wanted);
        named.then_some(loc.city.id).flatten()
    });
    if let Some(id) = city {
        return Ok(Place::City(id));
    }
    let region = results
        .iter()
        .filter_map(|loc| loc.region.as_ref())
        .find_map(|region| (region.name.to_lowercase() == wanted).then_some(region.id).flatten());
    region
        .map(Place::Region)
        .ok_or_else(|| CityNotFound { name: name.to_string(), suggestions: suggestions(results) })
}

fn suggestions(results: &[LocationResult]) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let candidates = results.iter().flat_map(|loc| {
        std::iter::once(loc.city.name.as_str()).chain(loc.region.as_ref().map(|r| r.name.as_str()))
    });
    for candidate in candidates {
        if names.len() == SUGGESTION_LIMIT {
            break;
        }
        if !names.iter().any(|known| known == candidate) {
            names.push(candidate.to_string());
        }
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{LocationCity, LocationRegion};

    fn location(city_id: i64, city: &str, region_id: i64, region: &str) -> LocationResult {
        LocationResult {
            city: LocationCity { id: Some(city_id), name: city.to_string(), normalized_name: None },
            municipality: None,
            region: Some(LocationRegion { id: Some(region_id), name: region.to_string() }),
        }
    }

    /// The first results OLX's autocomplete returned for "Porto" on 2026-12-18
    fn porto_results() -> Vec<LocationResult> {
        vec![
            location(33_555_456, "Porto Santo", 32, "Ilha de Porto Santo"),
            location(11_544_585, "Porto Salvo", 11, "Lisboa"),
            location(13_635_592, "Rio Tinto", 13, "Porto"),
        ]
    }

    #[test]
    fn district_name_resolves_to_its_region() {
        assert_eq!(resolve_place("Porto", &porto_results()), Ok(Place::Region(13)));
        assert_eq!(resolve_place("porto ", &porto_results()), Ok(Place::Region(13)));
    }

    #[test]
    fn exact_city_name_wins_over_a_region_of_the_same_name() {
        let results =
            vec![location(1, "Lisboa Norte", 11, "Lisboa"), location(42, "Lisboa", 11, "Lisboa")];
        assert_eq!(resolve_place("LISBOA", &results), Ok(Place::City(42)));
    }

    #[test]
    fn normalized_city_name_matches() {
        let mut evora = location(7, "Évora", 7, "Évora");
        evora.city.normalized_name = Some("evora".to_string());
        assert_eq!(resolve_place("evora", &[evora]), Ok(Place::City(7)));
    }

    #[test]
    fn partial_name_fails_with_suggestions() {
        let err = resolve_place("Port", &porto_results()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "City not found: Port. Did you mean: Porto Santo, Ilha de Porto Santo, Porto Salvo, \
             Lisboa, Rio Tinto?"
        );
    }

    #[test]
    fn no_results_fail_without_suggestions() {
        let err = resolve_place("Atlantis", &[]).unwrap_err();
        assert_eq!(err.to_string(), "City not found: Atlantis");
    }

    #[test]
    fn place_exposes_one_id() {
        assert_eq!((Place::City(5).city_id(), Place::City(5).region_id()), (Some(5), None));
        assert_eq!((Place::Region(6).city_id(), Place::Region(6).region_id()), (None, Some(6)));
    }
}
