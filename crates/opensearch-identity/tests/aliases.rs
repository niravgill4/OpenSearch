//! The service responses here are hand-written from the services' published
//! source and docs. Nothing has been tried against a live account.

use opensearch_identity::aliases::*;
use opensearch_identity::{Error, Secret};
use proptest::prelude::*;

fn header<'a>(request: &'a AliasRequest, name: &str) -> &'a str {
    let found = request.headers.iter().find(|(n, _)| *n == name);
    found.map_or("", |(_, v)| v.expose())
}

fn body(request: &AliasRequest) -> serde_json::Value {
    serde_json::from_str(&request.body).unwrap()
}

#[test]
fn addy_request() {
    let key = Secret::new("addy-key-123");
    let request = addy_create(&key, "anonaddy.me", "https://shop.example.co.uk/a?t=1").unwrap();
    assert_eq!(request.method, "POST");
    assert_eq!(request.url, "https://app.addy.io/api/v1/aliases");
    assert_eq!(header(&request, "Authorization"), "Bearer addy-key-123");
    assert_eq!(body(&request)["domain"], "anonaddy.me");
    assert_eq!(body(&request)["description"], "example.co.uk");
    assert!(!format!("{request:?}").contains("addy-key-123"));
    assert!(
        !request.body.contains("t=1"),
        "only the site name is shared"
    );
}

#[test]
fn simplelogin_request() {
    let key = Secret::new("sl-key");
    let request = simplelogin_create(&key, "https://www.example.com/signup").unwrap();
    assert_eq!(
        request.url,
        "https://app.simplelogin.io/api/alias/random/new?hostname=example.com"
    );
    assert_eq!(header(&request, "Authentication"), "sl-key");
    assert_eq!(body(&request)["note"], "example.com");
    for bad in ["", "a\r\nX-Evil: 1", "a\n"] {
        assert!(simplelogin_create(&Secret::new(bad), "a.com").is_err());
    }
}

#[test]
fn responses() {
    let addy = br#"{"data":{"id":"50c9e585-e7f5-41c4-9016-9014c15454bc",
        "email":"x1y2@anonaddy.me","active":true,"description":"example.com"}}"#;
    let alias = parse_addy_response(201, addy).unwrap();
    assert_eq!(alias.email, "x1y2@anonaddy.me");
    assert_eq!(alias.remote_id, "50c9e585-e7f5-41c4-9016-9014c15454bc");

    let simple = br#"{"alias":"cat.dog@sl.lan","email":"cat.dog@sl.lan","id":3,"enabled":false}"#;
    let alias = parse_simplelogin_response(201, simple).unwrap();
    assert_eq!((alias.remote_id.as_str(), alias.active), ("3", false));
    let only_alias = br#"{"alias":"cat@sl.lan","id":4}"#;
    assert_eq!(
        parse_simplelogin_response(201, only_alias).unwrap().email,
        "cat@sl.lan"
    );

    assert_eq!(parse_addy_response(401, addy), Err(Error::Service(401)));
    assert!(parse_addy_response(201, b"not json").is_err());
    assert!(parse_addy_response(201, br#"{"data":{"id":1,"email":"<x>@a.b"}}"#).is_err());
    assert!(parse_simplelogin_response(201, &vec![b' '; 100_000]).is_err());
}

#[test]
fn plus_addresses() {
    let made = plus_address("you+old@mail.com", "https://news.example.com/x").unwrap();
    assert_eq!(made, "you+example.com@mail.com");
    let long = format!("{}@mail.com", "a".repeat(60));
    let made = plus_address(&long, "example.com").unwrap();
    assert!(made.split('@').next().unwrap().len() <= 64);
    for (email, url) in [
        ("nope", "a.com"),
        ("+x@mail.com", "a.com"),
        ("a@b.com", "::"),
    ] {
        assert!(plus_address(email, url).is_err(), "{email} {url}");
    }
}

#[test]
fn book_names_the_source_of_a_leak() {
    let mut book = AliasBook::default();
    let service = AliasService::SimpleLogin;
    book.record("a@sl.lan", "https://www.shop.com/x", service, 1)
        .unwrap();
    book.record("a@sl.lan", "https://shop.com", service, 2)
        .unwrap();
    assert_eq!(book.records.len(), 1);
    assert_eq!(book.for_site("https://account.shop.com").len(), 1);
    assert!(book.for_site("https://other.com").is_empty());
    assert_eq!(book.sites_for("A@sl.lan"), ["shop.com"]);
    assert!(book.record("junk", "shop.com", service, 1).is_err());
    let json = serde_json::to_string(&book).unwrap();
    assert_eq!(
        serde_json::from_str::<AliasBook>(&json).unwrap().records,
        book.records
    );
    assert!(book.remove("a@sl.lan"));
}

proptest! {
    #[test]
    fn hostile_text_never_panics(text in ".{0,120}", bytes in prop::collection::vec(any::<u8>(), 0..120)) {
        let key = Secret::new(text.clone());
        let _ = addy_create(&key, &text, &text);
        let _ = simplelogin_create(&key, &text);
        let _ = plus_address(&text, &text);
        let _ = parse_addy_response(201, &bytes);
        let _ = parse_simplelogin_response(201, text.as_bytes());
        let _ = opensearch_identity::registrable_domain(&text);
        let _ = opensearch_identity::passwords::Totp::parse(&text);
        let _ = opensearch_identity::recovery::RecoveryKey::parse(&text);
        let _ = opensearch_identity::recovery::combine(&[&text, &text]);
        let _ = opensearch_identity::sealed::open_with_passphrase(&bytes, &text);
    }
}
