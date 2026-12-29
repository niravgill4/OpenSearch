//! Comparing pages without a model: which dates, numbers and names each of them mentions.
//! It reads English writing habits (capital letters, month names).

use std::collections::HashMap;

use serde::Serialize;

use super::{ComparisonTable, Row, Source, MAX_SOURCES};
use crate::text;

const MAX_TEXT: usize = 100_000;
const MAX_ROWS: usize = 120;
const MAX_QUOTE: usize = 400;
const MAX_NAME_WORDS: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub enum FactKind {
    Date,
    Number,
    Name,
}

const MONTHS: [&str; 12] = [
    "january",
    "february",
    "march",
    "april",
    "may",
    "june",
    "july",
    "august",
    "september",
    "october",
    "november",
    "december",
];
const DAYS: [&str; 7] = [
    "monday",
    "tuesday",
    "wednesday",
    "thursday",
    "friday",
    "saturday",
    "sunday",
];
const UNITS: &[&str] = &[
    "million", "billion", "trillion", "thousand", "km", "miles", "metres", "meters", "kg",
    "tonnes", "tons", "years", "months", "weeks", "days", "hours", "minutes", "people", "gb", "mb",
    "tb", "mph", "degrees", "dollars", "euros", "pounds",
];

struct Word<'a> {
    /// Without the punctuation around it.
    core: &'a str,
    lower: String,
    /// Punctuation after it, which ends a name.
    stops: bool,
}

fn split(sentence: &str) -> Vec<Word<'_>> {
    sentence
        .split_whitespace()
        .filter_map(|raw| {
            let core = raw.trim_matches(|c: char| !c.is_alphanumeric() && !"$€£%".contains(c));
            let core = core
                .strip_suffix("'s")
                .or_else(|| core.strip_suffix("’s"))
                .unwrap_or(core);
            (!core.is_empty()).then(|| Word {
                core,
                lower: core.to_lowercase(),
                stops: raw.ends_with([',', ';', ':', ')', '"', '”', '.']),
            })
        })
        .collect()
}

fn month(word: &Word<'_>) -> Option<usize> {
    // Written with a capital, so that "may" and "march" the verbs are not months.
    if !word.core.starts_with(char::is_uppercase) {
        return None;
    }
    MONTHS.iter().position(|m| *m == word.lower).map(|i| i + 1)
}

fn day_of_month(word: &str) -> Option<u32> {
    let digits = word.trim_end_matches(|c: char| c.is_ascii_alphabetic());
    let suffix = &word[digits.len()..];
    let n: u32 = digits.parse().ok()?;
    ((1..=31).contains(&n) && ["", "st", "nd", "rd", "th"].contains(&suffix)).then_some(n)
}

fn year(word: &str) -> Option<u32> {
    let n: u32 = word.parse().ok()?;
    (word.len() == 4 && (1500..2200).contains(&n)).then_some(n)
}

fn iso_date(word: &str) -> bool {
    let parts: Vec<&str> = word.split('-').collect();
    matches!(parts.as_slice(), [y, m, d]
        if year(y).is_some()
            && m.parse::<u32>().is_ok_and(|m| (1..=12).contains(&m))
            && d.parse::<u32>().is_ok_and(|d| (1..=31).contains(&d)))
}

/// A date starting at `at`: how many words it takes and how it is written for comparing.
fn date_at(words: &[Word<'_>], at: usize) -> Option<(usize, String)> {
    let first = &words[at];
    let next = |n: usize| words.get(at + n);
    let word_year = |n: usize| next(n).and_then(|w| year(w.core));
    if iso_date(first.core) {
        return Some((1, first.lower.clone()));
    }
    if let (Some(day), Some(m)) = (day_of_month(&first.lower), next(1).and_then(month)) {
        return Some(match word_year(2) {
            Some(y) => (3, format!("{y}-{m:02}-{day:02}")),
            None => (2, format!("{m:02}-{day:02}")),
        });
    }
    if let Some(m) = month(first) {
        if let Some(day) = next(1).and_then(|w| day_of_month(&w.lower)) {
            return Some(match word_year(2) {
                Some(y) => (3, format!("{y}-{m:02}-{day:02}")),
                None => (2, format!("{m:02}-{day:02}")),
            });
        }
        if let Some(y) = word_year(1) {
            return Some((2, format!("{y}-{m:02}")));
        }
    }
    year(first.core).map(|y| (1, y.to_string()))
}

fn number_at(words: &[Word<'_>], at: usize) -> Option<(usize, String)> {
    let word = &words[at];
    let core = word.core;
    let currency = core.chars().next().filter(|c| "$€£".contains(*c));
    let digits = core.trim_start_matches(['$', '€', '£']);
    let (digits, percent) = match digits.strip_suffix('%') {
        Some(d) => (d, true),
        None => (digits, false),
    };
    let value = digits.replace(',', "");
    if !value.starts_with(|c: char| c.is_ascii_digit()) || value.parse::<f64>().is_err() {
        return None;
    }
    let mut key = String::new();
    key.extend(currency);
    key.push_str(&value);
    let mut used = 1;
    let next = words.get(at + 1).filter(|_| !word.stops);
    if percent || next.is_some_and(|w| w.lower == "percent" || w.lower == "%") {
        key.push('%');
        used += usize::from(!percent);
    } else if next.is_some_and(|w| w.lower == "per")
        && words.get(at + 2).is_some_and(|w| w.lower == "cent")
    {
        key.push('%');
        used += 2;
    } else if let Some(unit) = next.filter(|w| UNITS.contains(&w.lower.as_str())) {
        key.push(' ');
        key.push_str(&unit.lower);
        used += 1;
    } else if currency.is_none() && value.len() < 2 {
        // A lone digit is rarely a fact worth a row.
        return None;
    }
    Some((used, key))
}

fn capitalised(word: &Word<'_>) -> bool {
    word.core.starts_with(char::is_uppercase)
        && !text::is_stop_word(&word.lower)
        && !DAYS.contains(&word.lower.as_str())
        && month(word).is_none()
}

fn name_at(words: &[Word<'_>], at: usize) -> Option<(usize, String)> {
    if !capitalised(&words[at]) {
        return None;
    }
    let mut end = at + 1;
    while end - at < MAX_NAME_WORDS && !words[end - 1].stops {
        match words.get(end) {
            Some(w) if capitalised(w) => end += 1,
            // "Bank of England", "Ursula von der Leyen".
            Some(w)
                if ["of", "de", "van", "von", "der"].contains(&w.lower.as_str())
                    && !w.stops
                    && words.get(end + 1).is_some_and(capitalised) =>
            {
                end += 2;
            }
            _ => break,
        }
    }
    // One capital at the start of a sentence is only grammar.
    if at == 0 && end == 1 {
        return None;
    }
    let name: Vec<&str> = words[at..end].iter().map(|w| w.core).collect();
    Some((end - at, name.join(" ")))
}

/// The facts in one page: kind, key for matching, how it was written, and the sentence.
fn facts(page: &str) -> Vec<(FactKind, String, String, String)> {
    let mut out = Vec::new();
    for sentence in text::sentences(text::truncate(page, MAX_TEXT)) {
        let words = split(sentence);
        let mut at = 0;
        while at < words.len() {
            let found = date_at(&words, at)
                .map(|f| (FactKind::Date, f))
                .or_else(|| number_at(&words, at).map(|f| (FactKind::Number, f)))
                .or_else(|| name_at(&words, at).map(|f| (FactKind::Name, f)));
            let Some((kind, (used, key))) = found else {
                at += 1;
                continue;
            };
            let shown: Vec<&str> = words[at..at + used].iter().map(|w| w.core).collect();
            out.push((
                kind,
                key.to_lowercase(),
                text::line(&shown.join(" "), 120),
                text::line(sentence, MAX_QUOTE),
            ));
            at += used;
        }
    }
    out
}

/// A table of the dates, numbers and names in the pages: first those that several pages
/// share, then those only one has.
pub fn compare_facts(sources: &[Source]) -> ComparisonTable {
    let sources = &sources[..sources.len().min(MAX_SOURCES)];
    let mut table = ComparisonTable::headed(sources);
    let mut index: HashMap<(FactKind, String), usize> = HashMap::new();
    for (i, source) in sources.iter().enumerate() {
        for (kind, key, shown, quote) in facts(&source.text) {
            let row = *index.entry((kind, key)).or_insert_with(|| {
                table.rows.push(Row {
                    claim: shown,
                    kind: Some(kind),
                    quote: Some(quote),
                    found_in: Vec::new(),
                    unsupported: Vec::new(),
                });
                table.rows.len() - 1
            });
            let found = &mut table.rows[row].found_in;
            if !found.contains(&(i + 1)) {
                found.push(i + 1);
            }
        }
    }
    // Stable: ties keep the order in which the pages mention them.
    table
        .rows
        .sort_by_key(|r| (std::cmp::Reverse(r.found_in.len()), r.kind));
    // Keep room for what each page says alone.
    let shared = table
        .rows
        .iter()
        .take_while(|r| r.found_in.len() > 1)
        .count();
    let mut alone = vec![0usize; sources.len()];
    let each = (MAX_ROWS - shared.min(MAX_ROWS / 2)) / sources.len().max(1);
    let mut kept_shared = 0;
    table.rows.retain(|r| match r.found_in.as_slice() {
        [only] => {
            let count = &mut alone[only - 1];
            *count += 1;
            *count <= each
        }
        _ => {
            kept_shared += 1;
            kept_shared <= MAX_ROWS / 2
        }
    });
    table
}
