//! Spoken commands, after something else has turned speech into text, and text to read aloud.
//!
//! A command has to be the whole sentence: "stop" is a command, "why did the bus stop" is not.
//! Give [`parse`] only what the person said, never text from a page.

use crate::agent::Direction;
use crate::text;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Search(String),
    /// A site or page as spoken; the browser decides whether it is an address.
    Open(String),
    Back,
    Forward,
    NewTab,
    CloseTab,
    Scroll(Direction),
    ReadPage,
    Stop,
    SavePage,
    Bookmark,
}

const MAX_SPOKEN: usize = 500;
/// The longest piece handed to a speech voice at once, in characters.
const MAX_PIECE: usize = 250;
const MAX_PIECES: usize = 5000;
const MAX_READ: usize = 400_000;

const BEFORE: &[&str] = &[
    "please",
    "can you",
    "could you",
    "would you",
    "will you",
    "hey",
    "ok",
    "okay",
    "computer",
    "browser",
    "now",
];
const AFTER: &[&str] = &["please", "thanks", "thank you", "for me", "now"];

/// Every phrase that is a whole command, for a recogniser that has to be told what to expect.
pub const FIXED: &[&str] = &[
    "back",
    "go back",
    "previous page",
    "go to the previous page",
    "forward",
    "go forward",
    "next page",
    "go to the next page",
    "new tab",
    "open new tab",
    "open a new tab",
    "close tab",
    "close the tab",
    "close this tab",
    "scroll",
    "scroll down",
    "page down",
    "scroll up",
    "page up",
    "top",
    "scroll to top",
    "scroll to the top",
    "go to the top",
    "bottom",
    "scroll to bottom",
    "scroll to the bottom",
    "go to the bottom",
    "read",
    "read this",
    "read this page",
    "read the page",
    "read aloud",
    "read this page aloud",
    "read it to me",
    "read this to me",
    "read the page to me",
    "stop",
    "stop it",
    "stop reading",
    "cancel",
    "be quiet",
    "quiet",
    "save",
    "save this",
    "save page",
    "save this page",
    "save the page",
    "bookmark",
    "bookmark this",
    "bookmark this page",
    "bookmark the page",
    "add bookmark",
    "add a bookmark",
];

fn fixed(phrase: &str) -> Option<Command> {
    Some(match phrase {
        "back" | "go back" | "previous page" | "go to the previous page" => Command::Back,
        "forward" | "go forward" | "next page" | "go to the next page" => Command::Forward,
        "new tab" | "open new tab" | "open a new tab" => Command::NewTab,
        "close tab" | "close the tab" | "close this tab" => Command::CloseTab,
        "scroll" | "scroll down" | "page down" => Command::Scroll(Direction::Down),
        "scroll up" | "page up" => Command::Scroll(Direction::Up),
        "top" | "scroll to top" | "scroll to the top" | "go to the top" => {
            Command::Scroll(Direction::Top)
        }
        "bottom" | "scroll to bottom" | "scroll to the bottom" | "go to the bottom" => {
            Command::Scroll(Direction::Bottom)
        }
        "read"
        | "read this"
        | "read this page"
        | "read the page"
        | "read aloud"
        | "read this page aloud"
        | "read it to me"
        | "read this to me"
        | "read the page to me" => Command::ReadPage,
        "stop" | "stop it" | "stop reading" | "cancel" | "be quiet" | "quiet" => Command::Stop,
        "save" | "save this" | "save page" | "save this page" | "save the page" => {
            Command::SavePage
        }
        "bookmark" | "bookmark this" | "bookmark this page" | "bookmark the page"
        | "add bookmark" | "add a bookmark" => Command::Bookmark,
        _ => return None,
    })
}

/// Longer beginnings first.
pub const SEARCH: &[&str] = &[
    "search the web for",
    "search online for",
    "search for",
    "search",
    "look up",
    "google",
];
pub const OPEN: &[&str] = &["open up", "open", "go to", "visit", "take me to"];

/// The command a sentence asks for, if it is one.
pub fn parse(spoken: &str) -> Option<Command> {
    if spoken.len() > MAX_SPOKEN {
        return None;
    }
    let cleaned = text::line(spoken, MAX_SPOKEN);
    // Each word as spoken, and in lower case for matching.
    let mut words: Vec<(&str, String)> = cleaned
        .split_whitespace()
        .map(|w| w.trim_matches(|c: char| ",.!?;:\"'“”‘’…".contains(c)))
        .filter(|w| !w.is_empty())
        .map(|w| (w, w.to_lowercase()))
        .collect();

    let matches = |words: &[(&str, String)], phrase: &str| {
        let mut count = 0;
        for (i, part) in phrase.split(' ').enumerate() {
            if words.get(i).map(|w| w.1.as_str()) != Some(part) {
                return None;
            }
            count += 1;
        }
        Some(count)
    };
    while let Some(n) = BEFORE.iter().find_map(|p| matches(&words, p)) {
        words.drain(..n);
    }
    'trailing: loop {
        for phrase in AFTER {
            let n = phrase.split(' ').count();
            if words.len() > n && matches(&words[words.len() - n..], phrase).is_some() {
                words.truncate(words.len() - n);
                continue 'trailing;
            }
        }
        break;
    }

    let said: Vec<&str> = words.iter().map(|w| w.1.as_str()).collect();
    if let Some(command) = fixed(&said.join(" ")) {
        return Some(command);
    }
    let rest = |starts: &[&str]| {
        let n = starts.iter().find_map(|p| matches(&words, p))?;
        let rest: Vec<&str> = words[n..].iter().map(|w| w.0).collect();
        (!rest.is_empty()).then(|| rest.join(" "))
    };
    if let Some(query) = rest(SEARCH) {
        return Some(Command::Search(query));
    }
    let mut target = rest(OPEN)?;
    // "example dot com" is an address said aloud.
    if target.contains(" dot ") {
        target = target
            .replace(" dot ", ".")
            .replace(" slash ", "/")
            .replace(' ', "");
    }
    Some(Command::Open(target))
}

/// Cuts a page into sentences to read aloud one after another, so that reading can be
/// stopped between them. Addresses are said as "link".
pub fn speakable(page_text: &str) -> Vec<String> {
    let cleaned = text::clean(page_text, MAX_READ);
    let mut out = Vec::new();
    for sentence in text::sentences(&cleaned) {
        let spoken: Vec<&str> = sentence
            .split_whitespace()
            .map(|w| {
                let lower = text::truncate(w, 12).to_ascii_lowercase();
                if ["http://", "https://", "www."]
                    .iter()
                    .any(|p| lower.trim_start_matches(['(', '<', '"']).starts_with(p))
                {
                    "link"
                } else {
                    w
                }
            })
            .collect();
        split_long(&spoken.join(" "), &mut out);
        if out.len() >= MAX_PIECES {
            out.truncate(MAX_PIECES);
            break;
        }
    }
    out
}

/// Adds `sentence`, broken at a comma or space if it is very long.
fn split_long(sentence: &str, out: &mut Vec<String>) {
    let mut rest = sentence;
    while out.len() < MAX_PIECES {
        let Some((limit, _)) = rest.char_indices().nth(MAX_PIECE) else {
            break;
        };
        let head = &rest[..limit];
        let cut = head
            .rfind([',', ';', ':'])
            .map(|i| i + 1)
            .filter(|&i| i > head.len() / 3)
            .or_else(|| head.rfind(' ').filter(|&i| i > 0))
            .unwrap_or(limit);
        push(&rest[..cut], out);
        rest = &rest[cut..];
    }
    push(rest, out);
}

fn push(piece: &str, out: &mut Vec<String>) {
    let piece = piece.trim();
    if piece.chars().any(char::is_alphanumeric) {
        out.push(piece.to_string());
    }
}
