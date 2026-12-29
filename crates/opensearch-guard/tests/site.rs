use opensearch_guard::{host_of, site_of};

#[test]
fn registrable_domain_respects_public_suffixes() {
    assert_eq!(site_of("https://news.example.co.uk/a?b=1"), "example.co.uk");
    assert_eq!(site_of("https://deep.user.github.io/x"), "user.github.io");
    assert_eq!(site_of("WWW.Example.COM."), "example.com");
    assert_eq!(site_of("example.com:8443"), "example.com");
    assert_eq!(
        site_of("example.com/go?to=https://other.org/"),
        "example.com"
    );
}

#[test]
fn addresses_and_single_labels_are_their_own_site() {
    assert_eq!(site_of("http://192.168.1.1/admin"), "192.168.1.1");
    assert_eq!(site_of("http://[::1]:8080/"), "[::1]");
    assert_eq!(site_of("localhost:3000"), "localhost");
}

#[test]
fn things_without_a_host_have_no_site() {
    for input in [
        "",
        "about:blank",
        "data:text/html,hi",
        "javascript:alert(1)",
        "mailto:a@b.com",
        "file:///etc/passwd",
        "http://",
        "not a url",
    ] {
        assert_eq!(site_of(input), "", "{input}");
    }
    assert_eq!(host_of(&"a".repeat(100_000)), None);
}

#[test]
fn hosts_are_normalised_to_ascii() {
    assert_eq!(
        host_of("https://user:pw@Bücher.example/").as_deref(),
        Some("xn--bcher-kva.example")
    );
}
