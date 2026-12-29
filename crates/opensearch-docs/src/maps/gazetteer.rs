//! Where the world's larger towns are, so that looking one up tells nobody. The list is Natural
//! Earth's, which is in the public domain.

use std::sync::OnceLock;

static PLACES: &[u8] = include_bytes!("../../data/places.tsv.zst");

#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub name: String,
    pub region: String,
    pub country: String,
    pub lat: f64,
    pub lon: f64,
    plain: String,
}

/// Largest first.
fn places() -> &'static [Place] {
    static READ: OnceLock<Vec<Place>> = OnceLock::new();
    READ.get_or_init(|| {
        let text = zstd::decode_all(PLACES).unwrap_or_default();
        let place = |line: &str| {
            let mut parts = line.split('\t');
            let mut next = || parts.next().map(str::to_string);
            let (name, plain, region, country) = (next()?, next()?, next()?, next()?);
            let plain = if plain.is_empty() { name.to_lowercase() } else { plain.to_lowercase() };
            Some(Place { name, region, country, lat: next()?.parse().ok()?, lon: next()?.parse().ok()?, plain })
        };
        String::from_utf8_lossy(&text).lines().filter_map(place).collect()
    })
}

/// The place typed as `Porto`, `Porto, Portugal` or `41.15, -8.61`.
pub fn find(typed: &str) -> Option<Place> {
    if let Some((lat, lon)) = typed.split_once(',') {
        if let (Ok(lat), Ok(lon)) = (lat.trim().parse::<f64>(), lon.trim().parse::<f64>()) {
            let name = format!("{lat:.2}, {lon:.2}");
            let valid = lat.abs() <= 85.0 && lon.abs() <= 180.0;
            return valid.then(|| Place { plain: name.clone(), name, region: String::new(), country: String::new(), lat, lon });
        }
    }
    let typed = typed.to_lowercase();
    let (name, within) = typed.split_once(',').unwrap_or((&typed, ""));
    let (name, within) = (name.trim(), within.trim());
    let fits = |p: &&Place| p.plain == name || p.name.to_lowercase() == name;
    let inside = |p: &&Place| p.country.to_lowercase().starts_with(within) || p.region.to_lowercase().starts_with(within);
    places().iter().filter(fits).find(inside).cloned()
}

/// The place that words such as `Lisbon with children` are about.
pub fn find_in(words: &str) -> Option<Place> {
    let words: Vec<&str> = words.split_whitespace().take(12).map(|w| w.trim_matches(|c: char| ",.!?".contains(c))).collect();
    // Longer names first, so that New York is not York.
    (1..=words.len().min(4)).rev().find_map(|n| {
        words.windows(n).find_map(|part| {
            let capital = part[0].chars().next().is_some_and(char::is_uppercase);
            capital.then(|| find(&part.join(" "))).flatten()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn towns_are_found_by_name_and_by_position() {
        let lisbon = find("lisbon").unwrap();
        assert_eq!(lisbon.country, "Portugal");
        assert!((lisbon.lat - 38.72).abs() < 0.1 && (lisbon.lon + 9.14).abs() < 0.1);
        assert_eq!(find("São Paulo"), find("sao paulo"));
        assert_eq!(find("Paris").unwrap().country, "France");
        assert_eq!(find("Portland, Maine").unwrap().region, "Maine");
        assert_eq!(find("41.15, -8.61").unwrap().lat, 41.15);
        assert!(find("95, 10").is_none() && find("Nowhere at all").is_none() && find("").is_none());
        assert_eq!(find_in("Lisbon with children").unwrap().name, "Lisbon");
        assert_eq!(find_in("a week in New York").unwrap().name, "New York");
        assert!(find_in("sourdough baking").is_none());
    }
}
