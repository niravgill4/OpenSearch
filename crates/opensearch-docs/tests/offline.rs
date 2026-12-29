use opensearch_docs::offline::OfflineSite;

fn body(text: &str, extra: &str) -> String {
    let filler =
        "This paragraph of documentation is long enough, clearly, to be treated as content. "
            .repeat(3);
    format!("<html><head><title>{text}</title></head><body><article><p>{text}: {filler}</p><p>{filler}{extra}</p></article></body></html>")
}

fn site() -> OfflineSite {
    let mut site = OfflineSite::new("https://docs.example.com/guide/", "Guide", 42);
    let links =
        r##"<a href="install/#linux">install</a> <a href="https://other.example/">other</a>"##;
    assert!(site.add_page("https://docs.example.com/guide/", &body("Start", links)));
    assert!(site.add_page(
        "https://docs.example.com/guide/install",
        &body("Install", "<script>x()</script>")
    ));
    site
}

#[test]
fn lookup_ignores_fragment_and_trailing_slash() {
    let site = site();
    for url in [
        "https://docs.example.com/guide/install",
        "https://docs.example.com/guide/install/",
        "https://docs.example.com/guide/install#top",
        "HTTPS://DOCS.example.com:443/guide/install/#top",
    ] {
        assert_eq!(
            site.lookup(url).map(|p| p.title.as_str()),
            Some("Install"),
            "{url}"
        );
    }
    assert!(site
        .lookup("https://docs.example.com/guide/missing")
        .is_none());
    assert!(site
        .lookup("https://docs.example.com/guide/install?v=2")
        .is_none());
}

#[test]
fn pages_are_sanitized_and_not_duplicated() {
    let mut site = site();
    assert!(!site.pages[1].html.contains("<script"));
    assert!(site.pages[1].text.contains("Install"));
    assert!(site.add_page(
        "https://docs.example.com/guide/install/",
        &body("Install again", "")
    ));
    assert_eq!(site.pages.len(), 2);
    assert_eq!(site.pages[1].title, "Install again");
    assert!(!site.add_page("javascript:alert(1)", "<p>x</p>"));
}

#[test]
fn internal_links_are_rewritten_and_resolvable() {
    let site = site();
    let html = site.render("https://docs.example.com/guide").unwrap();
    assert!(
        html.contains(r#"href="opensearch-offline:1#linux""#),
        "{html}"
    );
    assert!(html.contains(r#"href="https://other.example/""#));
    let target = site.link_target("opensearch-offline:1#linux").unwrap();
    assert_eq!(target.title, "Install");
    assert!(site.link_target("opensearch-offline:99").is_none());
    assert!(site.link_target("https://docs.example.com/").is_none());
}

#[test]
fn index_pages_keep_their_links() {
    let mut site = OfflineSite::new("https://docs.example.com/", "Docs", 1);
    let links: String = (0..8)
        .map(|i| format!("<li><a href=\"c{i}\">Chapter {i}</a></li>"))
        .collect();
    let filler =
        "This introduction is long enough, clearly, to be treated as the main content. ".repeat(3);
    let html = format!(
        "<body><div class=\"content\"><p>{filler}</p><p>{filler}</p><ul>{links}</ul></div></body>"
    );
    assert!(site.add_page("https://docs.example.com/", &html));
    assert!(site.add_page("https://docs.example.com/c3", "<p>three</p>"));
    let rendered = site.render("https://docs.example.com/").unwrap();
    assert!(
        rendered.contains("href=\"opensearch-offline:1\""),
        "{rendered}"
    );
}

#[test]
fn tampered_stored_html_is_sanitized_again_on_render() {
    let mut site = site();
    site.pages[0].html = "<p onclick=x()>hi<script>x()</script></p>".into();
    assert_eq!(
        site.render("https://docs.example.com/guide/").unwrap(),
        "<p>hi</p>"
    );
    let back: OfflineSite = serde_json::from_str(&serde_json::to_string(&site).unwrap()).unwrap();
    assert_eq!(back.pages.len(), 2);
}
