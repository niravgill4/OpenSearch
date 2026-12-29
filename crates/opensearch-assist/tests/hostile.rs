//! Random and nasty input must never make anything panic, and the safety promises must hold
//! for whatever comes in.

use opensearch_ai::Embedder;
use opensearch_assist::addons::{Addon, Manifest};
use opensearch_assist::agent::{parse_action, script_for, Action, Decision, Observation, Policy};
use opensearch_assist::model::OllamaClient;
use opensearch_assist::tasks::{
    check_answer, check_comparison, compare_facts, extractive_answer, extractive_summary, prompt,
    Source, Task,
};
use opensearch_assist::voice::{parse, speakable};
use opensearch_assist::words::StaticEmbedder;
use proptest::prelude::*;

/// Text made of the pieces that parsers trip over, and anything else.
fn nasty() -> impl Strategy<Value = String> {
    let piece = prop_oneof![
        Just("[".to_string()),
        Just("]".to_string()),
        Just("[1".to_string()),
        Just("-99999999999999999999".to_string()),
        Just("<think>".to_string()),
        Just("</think>".to_string()),
        Just("{\"action\":".to_string()),
        Just("```".to_string()),
        Just(". ".to_string()),
        Just("\n".to_string()),
        Just("Dr".to_string()),
        Just("http://".to_string()),
        Just("@".to_string()),
        Just("%".to_string()),
        Just("$".to_string()),
        Just("12 ".to_string()),
        Just("May ".to_string()),
        Just("per cent".to_string()),
        Just("search for ".to_string()),
        Just("\u{202e}\u{0}\u{feff}".to_string()),
        Just("é汉🚗İ".to_string()),
        "\\PC{0,12}",
        any::<char>().prop_map(|c| c.to_string()),
    ];
    proptest::collection::vec(piece, 0..60).prop_map(|v| v.concat())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 400, ..ProptestConfig::default() })]

    #[test]
    fn text_functions_do_not_panic(a in nasty(), b in nasty(), c in nasty()) {
        let sources = [
            Source { title: a.clone(), url: b.clone(), text: c.clone() },
            Source { title: c.clone(), url: a.clone(), text: b.clone() },
        ];
        check_answer(&a, &sources);
        check_answer(&b, &[]);
        check_comparison(&a, &sources);
        compare_facts(&sources);
        extractive_summary(&c, 3);
        extractive_answer(&a, &sources, 3);
        let _ = prompt(Task::Compare(&sources));
        let _ = prompt(Task::Translate { page: &sources[0], language: &b });
        parse(&a);
        for piece in speakable(&c) {
            prop_assert!(piece.chars().count() <= 250);
        }
        StaticEmbedder::new().embed(&a);
        let _ = OllamaClient::new(&a);
        let _ = Manifest::parse(a.as_bytes());
    }

    #[test]
    fn replies_and_pages_do_not_panic(reply in nasty(), label in nasty(), url in nasty()) {
        let _ = parse_action(&reply);
        let _ = Observation::from_json(&url, &reply);
        let json = serde_json::json!({
            "title": label, "text": reply,
            "elements": [{"id": 1, "tag": label, "label": label, "href": url,
                          "type": label, "name": label, "autocomplete": label, "form": true}],
        });
        let page = Observation::from_json(&url, &json.to_string()).unwrap();
        let mut policy = Policy::new(&url);
        for action in [
            Action::OpenPage { url: url.clone() },
            Action::Search { query: reply.clone() },
            Action::Click { selector_id: 1 },
            Action::Type { selector_id: 1, text: reply.clone() },
        ] {
            policy.decide(&action, &page);
            policy.approve(&action, &page);
            script_for(&action);
        }
        page.describe();
    }

    #[test]
    fn only_web_addresses_are_ever_allowed(url in "(https?|javascript|data|file|ftp)?:?/{0,3}\\PC{0,40}") {
        let page = Observation::default();
        let mut policy = Policy::new("https://example.com/");
        if policy.decide(&Action::OpenPage { url: url.clone() }, &page) == Decision::Allow {
            let parsed = url::Url::parse(&url).unwrap();
            prop_assert!(matches!(parsed.scheme(), "http" | "https"));
            prop_assert!(parsed.host_str().unwrap().ends_with("example.com"));
        }
    }

    #[test]
    fn a_password_box_is_never_typed_into(text in nasty(), name in "[a-zA-Z_ -]{0,20}") {
        let json = serde_json::json!({"elements": [
            {"id": 1, "tag": "input", "type": "password", "name": name, "label": name},
        ]});
        let page = Observation::from_json("https://example.com/", &json.to_string()).unwrap();
        let mut policy = Policy::new("https://example.com/");
        let typing = Action::Type { selector_id: 1, text };
        let refused = matches!(policy.decide(&typing, &page), Decision::Refuse(_));
        prop_assert!(refused);
    }

    #[test]
    fn random_bytes_are_not_an_addon(bytes in proptest::collection::vec(any::<u8>(), 0..600)) {
        prop_assert!(Addon::from_zip(&bytes).is_err());
        let _ = Manifest::parse(&bytes);
    }

    #[test]
    fn damaged_archives_do_not_panic(at in 0usize..2000, byte in any::<u8>(), keep in 0usize..2000) {
        use std::io::Write;
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for name in ["addon.json", "main.wasm"] {
            writer.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            writer.write_all(br#"{"id":"a","name":"a","version":"1"}"#).unwrap();
        }
        let mut zip = writer.finish().unwrap().into_inner();
        let at = at % zip.len();
        zip[at] = byte;
        prop_assert!(Addon::from_zip(&zip).is_err());
        zip.truncate(keep % (zip.len() + 1));
        prop_assert!(Addon::from_zip(&zip).is_err());
    }
}

#[test]
fn enormous_input_is_handled_quickly() {
    let start = std::time::Instant::now();
    for text in [
        "a".repeat(3_000_000),
        "[".repeat(300_000),
        "[1]".repeat(100_000),
        "Big Name ".repeat(100_000),
        ". ".repeat(300_000),
        "<think>".repeat(100_000),
        "word. ".repeat(100_000),
    ] {
        let sources = [Source {
            title: "t".into(),
            url: "u".into(),
            text: text.clone(),
        }];
        check_answer(&text, &sources);
        check_comparison(&text, &sources);
        compare_facts(&sources);
        extractive_summary(&text, 5);
        extractive_answer("word name", &sources, 3);
        speakable(&text);
        parse(&text);
        let _ = parse_action(&text);
    }
    assert!(start.elapsed().as_secs() < 120, "{:?}", start.elapsed());
}
