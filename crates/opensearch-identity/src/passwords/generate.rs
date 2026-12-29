use rand::rngs::OsRng;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};

use crate::{Error, Result, Secret};

const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";
const SYMBOLS: &str = "!#$%&()*+,-./:;<=>?@[]^_{}~|'\"`";
const AMBIGUOUS: &str = "Il1|O0o'\"`";
/// EFF Short Wordlist 1, CC BY 3.0 US; see `assets/ATTRIBUTION.txt`.
const WORDS: &str = include_str!("../../assets/eff_short_wordlist_1.txt");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct GeneratorOptions {
    pub length: usize,
    pub lowercase: bool,
    pub uppercase: bool,
    pub digits: bool,
    pub symbols: bool,
    /// Leave out characters that are easy to misread, such as `l`, `1`, `O` and `0`.
    pub exclude_ambiguous: bool,
}

impl Default for GeneratorOptions {
    fn default() -> Self {
        GeneratorOptions {
            length: 20,
            lowercase: true,
            uppercase: true,
            digits: true,
            symbols: true,
            exclude_ambiguous: true,
        }
    }
}

impl GeneratorOptions {
    fn sets(&self) -> Vec<Vec<char>> {
        let keep = |c: &char| !self.exclude_ambiguous || !AMBIGUOUS.contains(*c);
        [
            (self.lowercase, LOWER),
            (self.uppercase, UPPER),
            (self.digits, DIGITS),
            (self.symbols, SYMBOLS),
        ]
        .iter()
        .filter(|(wanted, _)| *wanted)
        .map(|(_, set)| set.chars().filter(keep).collect())
        .collect()
    }
}

/// A random password containing every requested kind of character.
pub fn generate_password(options: &GeneratorOptions) -> Result<Secret> {
    let sets = options.sets();
    if sets.is_empty() || !(sets.len().max(4)..=256).contains(&options.length) {
        return Err(Error::Invalid("generator options"));
    }
    let alphabet = sets.concat();
    loop {
        let candidate: String = (0..options.length)
            .filter_map(|_| alphabet.choose(&mut OsRng))
            .collect();
        let candidate = Secret::new(candidate);
        // Rejecting whole candidates keeps every valid password equally likely.
        let complete = sets
            .iter()
            .all(|set| candidate.expose().chars().any(|c| set.contains(&c)));
        if complete {
            return Ok(candidate);
        }
    }
}

/// `words` random words (3 to 20) joined by `separator`; about 10.3 bits each.
pub fn generate_passphrase(words: usize, separator: &str) -> Result<Secret> {
    if !(3..=20).contains(&words) || separator.len() > 8 {
        return Err(Error::Invalid("passphrase options"));
    }
    let list: Vec<&str> = WORDS.lines().collect();
    let chosen: Vec<&str> = (0..words)
        .filter_map(|_| list.choose(&mut OsRng).copied())
        .collect();
    Ok(Secret::new(chosen.join(separator)))
}

#[cfg(test)]
mod tests {
    use super::WORDS;

    #[test]
    fn word_list_is_complete_and_distinct() {
        let mut words: Vec<&str> = WORDS.lines().collect();
        assert_eq!(words.len(), 1296);
        words.sort_unstable();
        words.dedup();
        assert_eq!(words.len(), 1296);
    }
}
