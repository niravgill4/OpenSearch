//! Spoken commands and text read aloud.

use opensearch_assist::agent::Direction;
use opensearch_assist::voice::{parse, speakable, Command};

#[test]
fn commands_are_understood() {
    let search = |q: &str| Command::Search(q.into());
    let open = |t: &str| Command::Open(t.into());
    for (spoken, command) in [
        ("Search for Glass Kettles.", search("Glass Kettles")),
        ("please search the web for rain, please", search("rain")),
        (
            "look up the French Revolution",
            search("the French Revolution"),
        ),
        ("Can you google otters?", search("otters")),
        ("open Wikipedia", open("Wikipedia")),
        ("go to example dot com", open("example.com")),
        ("Go back.", Command::Back),
        ("go forward", Command::Forward),
        ("new tab", Command::NewTab),
        ("Open a new tab", Command::NewTab),
        ("close this tab", Command::CloseTab),
        ("scroll down", Command::Scroll(Direction::Down)),
        ("Scroll up, please", Command::Scroll(Direction::Up)),
        ("go to the top", Command::Scroll(Direction::Top)),
        ("scroll to the bottom", Command::Scroll(Direction::Bottom)),
        ("Read this page", Command::ReadPage),
        ("hey computer read it to me", Command::ReadPage),
        ("Stop!", Command::Stop),
        ("save this page", Command::SavePage),
        ("bookmark this", Command::Bookmark),
    ] {
        assert_eq!(parse(spoken), Some(command), "{spoken}");
    }
}

#[test]
fn other_sentences_are_not_commands() {
    for spoken in [
        "",
        "...",
        "why did the bus stop",
        "I want to go back to school",
        "the new tab is broken",
        "search",
        "open",
        "please",
        "delete everything",
    ] {
        assert_eq!(parse(spoken), None, "{spoken}");
    }
    assert_eq!(parse(&"search for ".repeat(1000)), None);
}

#[test]
fn pages_are_cut_into_sentences_to_read() {
    let text = "Dr. Smith paid $3.50 at 9 a.m. today. It rained!\nA heading\n\n* * *\n\
                See https://example.com/a?b=1 for more.";
    assert_eq!(
        speakable(text),
        [
            "Dr. Smith paid $3.50 at 9 a.m. today.",
            "It rained!",
            "A heading",
            "See link for more.",
        ]
    );
}

#[test]
fn very_long_sentences_are_broken_up() {
    let long = format!("{}, {}.", "word ".repeat(100), "más ".repeat(100));
    let pieces = speakable(&long);
    assert!(pieces.len() > 1);
    assert!(pieces.iter().all(|p| p.chars().count() <= 250));
    let joined: String = pieces.concat().split_whitespace().collect();
    assert_eq!(joined, long.split_whitespace().collect::<String>());
    assert!(speakable(&"é".repeat(1000)).len() == 4);
    assert!(speakable(&"a. ".repeat(100_000)).len() <= 5000);
}

#[test]
fn every_listed_phrase_is_a_command() {
    use opensearch_assist::voice::{parse, FIXED, OPEN, SEARCH};
    for phrase in FIXED {
        assert!(parse(phrase).is_some(), "{phrase}");
    }
    for start in SEARCH.iter().chain(OPEN) {
        assert!(parse(&format!("{start} the tide tables")).is_some(), "{start}");
    }
}
