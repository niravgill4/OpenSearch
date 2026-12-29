//! Small helpers for untrusted text.

use std::collections::HashSet;

/// Words that say little about what a text is about.
const STOP_WORDS: &str = "a about above after again against all also am an and any are as at be \
because been before being below between both but by can cannot could did do does doing down \
during each few for from further get got had has have having he her here hers herself him \
himself his how i if in into is it its itself just may me might more most must my myself no nor \
not now of off on once only or other ought our ours ourselves out over own same shall she \
should so some such than that the their theirs them themselves then there these they this \
those through to too under until up us very was we were what when where which while who whom \
why will with would you your yours yourself yourselves";

pub(crate) fn is_stop_word(word: &str) -> bool {
    use std::sync::OnceLock;
    static SET: OnceLock<HashSet<&'static str>> = OnceLock::new();
    word.chars().nth(1).is_none() && !word.chars().all(|c| c.is_numeric())
        || SET
            .get_or_init(|| STOP_WORDS.split_whitespace().collect())
            .contains(word)
}

/// The longest prefix of `s` that fits in `max` bytes without splitting a character.
pub(crate) fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

/// Characters that can reorder or hide what is shown on screen.
fn is_deceptive(c: char) -> bool {
    matches!(c,
        '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{E0000}'..='\u{E007F}')
}

/// Untrusted text made safe to show: at most `max` bytes, no control or invisible
/// direction characters. Line breaks and tabs are kept.
pub(crate) fn clean(s: &str, max: usize) -> String {
    truncate(s, max)
        .chars()
        .filter(|c| !is_deceptive(*c))
        .map(|c| match c {
            '\n' | '\t' => c,
            '\u{2028}' | '\u{2029}' => '\n',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

/// [`clean`] on one line, with runs of white space made into one space.
pub(crate) fn line(s: &str, max: usize) -> String {
    let cleaned = clean(s, max.saturating_mul(2));
    let mut out = String::new();
    for word in cleaned.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
        if out.len() > max {
            break;
        }
    }
    truncate(&out, max).to_string()
}

/// Lower-case runs of letters and digits, each at most 40 characters.
pub(crate) fn words(s: &str) -> impl Iterator<Item = String> + '_ {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.chars().take(40).flat_map(char::to_lowercase).collect())
}

/// A rough stem, so that "prices" meets "price" and "walked" meets "walk".
pub(crate) fn stem(word: &str) -> String {
    let mut stem = word;
    for suffix in ["ing", "ed", "es", "s"] {
        if let Some(rest) = word.strip_suffix(suffix) {
            if rest.chars().count() >= 3 {
                stem = rest;
                break;
            }
        }
    }
    stem.strip_suffix('e')
        .filter(|r| r.chars().count() >= 3)
        .unwrap_or(stem)
        .to_string()
}

/// The stems of the words that carry meaning.
pub(crate) fn content_words(s: &str) -> HashSet<String> {
    words(s)
        .filter(|w| !is_stop_word(w))
        .map(|w| stem(&w))
        .collect()
}

const ABBREVIATIONS: &[&str] = &[
    "mr", "mrs", "ms", "dr", "prof", "st", "sr", "jr", "vs", "etc", "e.g", "i.e", "fig", "no",
    "approx", "inc", "ltd", "co", "jan", "feb", "mar", "apr", "jun", "jul", "aug", "sep", "sept",
    "oct", "nov", "dec",
];

/// Splits text into sentences. Line breaks always end one.
pub(crate) fn sentences(s: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = s.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let end = at + c.len_utf8();
        let ends = match c {
            '\n' | '\r' | '\u{2028}' | '\u{2029}' => true,
            '。' | '！' | '？' => true,
            '.' | '!' | '?' | '…' => {
                let next = chars.peek().map(|p| p.1);
                let space_next = next.is_none_or(|n| n.is_whitespace() || "\"'”’)]".contains(n));
                space_next && !(c == '.' && is_abbreviation(&s[start..at]))
            }
            _ => false,
        };
        if ends {
            // Closing quotes, brackets and citation marks stay with their sentence.
            let mut end = end;
            while let Some(&(i, n)) = chars.peek() {
                if "\"'”’)].!?…".contains(n) {
                    end = i + n.len_utf8();
                    chars.next();
                } else {
                    break;
                }
            }
            push(&mut out, &s[start..end]);
            start = end;
        }
    }
    push(&mut out, &s[start..]);
    out
}

fn push<'a>(out: &mut Vec<&'a str>, piece: &'a str) {
    let piece = piece.trim();
    if piece.chars().any(char::is_alphanumeric) {
        out.push(piece);
    }
}

/// Whether the text before a full stop ends in an abbreviation or an initial.
fn is_abbreviation(before: &str) -> bool {
    let last = before
        .rsplit(|c: char| c.is_whitespace() || c == '(')
        .next()
        .unwrap_or("");
    let letters = last.chars().count();
    if letters > 8 {
        return false;
    }
    let lower = last.to_lowercase();
    ABBREVIATIONS.contains(&lower.as_str())
        || (letters == 1 && last.chars().all(char::is_uppercase))
        // Dotted initials such as "U.S".
        || (lower.contains('.') && lower.split('.').all(|p| p.chars().count() == 1))
}
