use opensearch_guard::providers::{canonical_url, merge, Provider, ProviderError, WebHit};

fn fixture(name: &str) -> String {
    std::fs::read_to_string(format!(
        "{}/tests/fixtures/{name}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn hit(url: &str) -> WebHit {
    WebHit {
        title: "t".into(),
        url: url.into(),
        snippet: "s".into(),
    }
}

#[test]
fn request_urls_encode_the_query_and_page() {
    let q = "rust & tor #1";
    let url = |p: Provider, page| p.request_url(q, page).unwrap();
    assert_eq!(
        url(Provider::DuckDuckGo, 1),
        "https://html.duckduckgo.com/html/?q=rust+%26+tor+%231"
    );
    assert!(url(Provider::DuckDuckGo, 2).contains("&s="));
    assert_eq!(
        url(Provider::Mojeek, 2),
        "https://www.mojeek.com/search?q=rust+%26+tor+%231&s=11"
    );
    assert_eq!(
        url(Provider::Brave, 3),
        "https://search.brave.com/search?q=rust+%26+tor+%231&offset=2"
    );
    assert!(url(Provider::Wikipedia, 2).contains("sroffset=10"));
    assert!(url(Provider::Marginalia, 1)
        .starts_with("https://api.marginalia.nu/public/search/rust%20%26%20tor%20%231"));
    assert!(Provider::Marginalia.request_url(q, 2).is_none());
    let searx = Provider::Searx {
        instance: "https://searx.example/".into(),
    };
    assert_eq!(
        url(searx, 2),
        "https://searx.example/search?q=rust+%26+tor+%231&pageno=2"
    );
    let custom = Provider::Custom {
        template: "https://find.example/?s=%s".into(),
    };
    assert_eq!(url(custom, 1), "https://find.example/?s=rust+%26+tor+%231");
}

#[test]
fn unusable_requests_are_refused() {
    assert!(Provider::Brave.request_url("   ", 1).is_none());
    for template in [
        "no placeholder",
        "javascript:alert('%s')",
        "file:///%s",
        "https://%s.evil.example/",
    ] {
        assert!(
            Provider::Custom {
                template: template.into()
            }
            .request_url("q", 1)
            .is_none(),
            "{template}"
        );
    }
    assert!(Provider::Searx {
        instance: "ftp://x".into()
    }
    .request_url("q", 1)
    .is_none());
    assert!(Provider::Mojeek.request_url("q", u32::MAX).is_some());
}

#[test]
fn duckduckgo_results_are_unwrapped_and_ads_dropped() {
    let hits = Provider::DuckDuckGo
        .parse(&fixture("duckduckgo.html"))
        .unwrap();
    let urls: Vec<_> = hits.iter().map(|h| h.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            "https://www.rust-lang.org/",
            "https://doc.rust-lang.org/book/"
        ]
    );
    assert_eq!(hits[0].title, "Rust Programming Language");
    assert_eq!(hits[0].snippet, "A language empowering everyone.");
}

#[test]
fn mojeek_brave_and_searx_pages_parse() {
    for (provider, file) in [
        (Provider::Mojeek, "mojeek.html"),
        (Provider::Brave, "brave.html"),
        (
            Provider::Searx {
                instance: "https://searx.example".into(),
            },
            "searx.html",
        ),
    ] {
        let hits = provider.parse(&fixture(file)).unwrap();
        assert_eq!(hits.len(), 2, "{file}: {hits:?}");
        assert_eq!(hits[0].url, "https://www.rust-lang.org/", "{file}");
        assert_eq!(hits[0].title, "Rust Programming Language", "{file}");
        assert_eq!(hits[0].snippet, "A language empowering everyone.", "{file}");
    }
}

#[test]
fn json_answers_parse() {
    let wiki = Provider::Wikipedia
        .parse(&fixture("wikipedia.json"))
        .unwrap();
    assert_eq!(
        wiki[0].url,
        "https://en.wikipedia.org/wiki/Rust_(programming_language)"
    );
    assert_eq!(
        wiki[0].snippet,
        "Rust is a systems programming language & more"
    );
    let marginalia = Provider::Marginalia
        .parse(&fixture("marginalia.json"))
        .unwrap();
    assert_eq!(marginalia.len(), 1);
    let searx = Provider::Searx {
        instance: "https://searx.example".into(),
    };
    let hits = searx.parse(r#"{"results":[{"url":"https://a.example/","title":"A","content":"c"},{"url":"javascript:x","title":"bad"}]}"#).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        Provider::Wikipedia
            .parse(r#"{"query":{"search":[]}}"#)
            .unwrap(),
        vec![]
    );
}

#[test]
fn a_changed_layout_still_yields_headline_links() {
    let html = r#"<html><body><nav><a href="https://ads.example/">Menu</a></nav>
        <section><article><h2><a href="https://www.rust-lang.org/">Rust</a></h2><p>Fast and safe.</p></article></section></body></html>"#;
    let hits = Provider::Mojeek.parse(html).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(
        (hits[0].url.as_str(), hits[0].snippet.as_str()),
        ("https://www.rust-lang.org/", "Fast and safe.")
    );
}

#[test]
fn block_pages_are_a_distinct_error() {
    for (provider, body) in [
        (
            Provider::DuckDuckGo,
            r#"<div class="anomaly-modal__title">Unfortunately, bots use DuckDuckGo too.</div><form id="challenge-form"></form>"#,
        ),
        (
            Provider::Brave,
            "<h1>Verifying you're not a bot</h1><div id=\"pow-captcha\"></div>",
        ),
        (
            Provider::Mojeek,
            "<h1>403 Forbidden</h1><p>Your network appears to be sending automated queries.</p>",
        ),
        (
            Provider::Marginalia,
            "Too Many Requests: rate limit exceeded",
        ),
    ] {
        assert!(
            matches!(provider.parse(body), Err(ProviderError::Blocked(_))),
            "{body}"
        );
    }
    assert_eq!(
        Provider::DuckDuckGo.parse("<div class=\"no-results\">No results.</div>"),
        Ok(vec![])
    );
    assert_eq!(
        Provider::DuckDuckGo.parse("<html><body>hello</body></html>"),
        Err(ProviderError::Unrecognised)
    );
    assert_eq!(
        Provider::Wikipedia.parse("<html>oops</html>"),
        Err(ProviderError::Unrecognised)
    );
    let about_captchas = r#"<div class="result"><a class="result__a" href="https://a.example/">What is a captcha?</a></div>"#;
    assert_eq!(Provider::DuckDuckGo.parse(about_captchas).unwrap().len(), 1);
}

#[test]
fn a_lookalike_of_the_service_is_not_its_own_link_and_json_refusals_are_blocks() {
    let html = r#"<div class="result"><a class="result__a" href="https://notduckduckgo.com/">Other site</a></div>"#;
    assert_eq!(Provider::DuckDuckGo.parse(html).unwrap().len(), 1);
    let refusal = r#"{"error": "rate limit exceeded"}"#;
    assert!(matches!(
        Provider::Marginalia.parse(refusal),
        Err(ProviderError::Blocked(_))
    ));
}

#[test]
fn hostile_pages_are_bounded() {
    let huge = "x".repeat(5_000_000);
    assert_eq!(Provider::Brave.parse(&huge), Err(ProviderError::TooLarge));
    let deep = "<div>".repeat(300_000);
    assert_eq!(Provider::Brave.parse(&deep), Err(ProviderError::TooLarge));
    let nested = format!(
        "{}<h2><a href=\"https://a.example/\">t</a></h2>",
        "<div>".repeat(10_000)
    );
    let _ = Provider::DuckDuckGo.parse(&nested);
    let _ = Provider::Wikipedia.parse(&"[".repeat(100_000));
    let many: String = (0..500)
        .map(|i| {
            format!(
                "<h2><a href=\"https://a{i}.example/\">{}</a></h2>",
                "é".repeat(1000)
            )
        })
        .collect();
    let hits = Provider::Mojeek.parse(&many).unwrap();
    assert!(hits.len() <= 50 && hits[0].title.chars().count() <= 300);
}

#[test]
fn canonical_urls_drop_tracking_and_noise() {
    let c = |u| canonical_url(u).unwrap();
    assert_eq!(
        c("HTTP://WWW.Example.com:80/a/?utm_source=x&b=2&a=1&fbclid=z#frag"),
        c("https://example.com/a?a=1&b=2")
    );
    assert_ne!(
        c("https://example.com/a?id=1"),
        c("https://example.com/a?id=2")
    );
    assert_ne!(c("https://example.com:8443/"), c("https://example.com/"));
    assert_eq!(canonical_url("ftp://x/"), None);
}

#[test]
fn merge_fuses_ranks_across_providers() {
    let merged = merge(vec![
        (
            Provider::DuckDuckGo,
            vec![
                hit("https://a.example/"),
                hit("https://b.example/?utm_medium=x"),
                hit("https://b.example/"),
            ],
        ),
        (
            Provider::Mojeek,
            vec![hit("http://www.b.example/"), hit("https://c.example/")],
        ),
    ]);
    assert_eq!(merged.len(), 3);
    assert_eq!(merged[0].hit.url, "https://b.example/");
    assert_eq!(merged[0].providers, ["DuckDuckGo", "Mojeek"]);
    assert_eq!(merged[0].why, "Ranked #2 by DuckDuckGo and #1 by Mojeek");
    assert!((merged[0].score - (1.0 / 62.0 + 1.0 / 61.0)).abs() < 1e-12);
    assert_eq!(merged[1].hit.url, "https://a.example/");
    assert!(merge(vec![]).is_empty());
}
