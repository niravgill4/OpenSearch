use opensearch_guard::adblock::{validate_list, AdBlocker, ListError, ListSource, DAY};

const LIST: &str = "[Adblock Plus 2.0]
! Title: test
||tracker.example^
||thirdonly.example^$third-party
||scripts.example^$script
||mixed.example^
@@||mixed.example/login.js
||gone.example^
||gone.example^$badfilter
/banner-ad/*
@@||tracker.example/allowed.png
news.example##.ad-box
##.generic-promo
##div[data-ad]
example.org##body{}html
example.org##.row:has-text(Sponsored)
";

fn blocker() -> AdBlocker {
    AdBlocker::from_lists(&[LIST])
}

#[test]
fn blocks_and_explains_with_the_matching_rule() {
    let v = blocker().check(
        "https://tracker.example/t.js",
        "https://news.example/",
        "script",
    );
    assert!(v.blocked);
    assert_eq!(v.rule.as_deref(), Some("||tracker.example^"));
    assert_eq!(v.exception, None);
}

#[test]
fn exception_wins_and_is_reported() {
    let v = blocker().check(
        "https://tracker.example/allowed.png",
        "https://news.example/",
        "image",
    );
    assert!(!v.blocked);
    assert_eq!(
        v.exception.as_deref(),
        Some("@@||tracker.example/allowed.png")
    );
}

#[test]
fn ordinary_requests_and_junk_pass() {
    let b = blocker();
    assert!(
        !b.check(
            "https://news.example/app.js",
            "https://news.example/",
            "script"
        )
        .blocked
    );
    assert!(!b.check("not a url", "also not", "nonsense").blocked);
    assert!(!b.check("", "", "").blocked);
}

#[test]
fn builtin_list_works_without_downloads() {
    let b = AdBlocker::builtin();
    assert!(
        b.check(
            "https://ad.doubleclick.net/x.js",
            "https://news.example/",
            "script"
        )
        .blocked
    );
    assert!(b.blocks_host("www.google-analytics.com"));
    assert!(!b.blocks_host("www.google.com"));
    assert!(!b.blocks_host("facebook.com"));
}

#[test]
fn host_blocking_is_limited_to_whole_host_rules() {
    let b = blocker();
    assert!(!b.blocks_host("tracker.example"), "has a path exception");
    assert!(!b.blocks_host("thirdonly.example"), "party restricted");
    assert!(!b.blocks_host("scripts.example"), "type restricted");
    assert!(!b.blocks_host("mixed.example"), "has an exception");
    assert!(!b.blocks_host("gone.example"), "badfiltered");

    let b = AdBlocker::from_lists(&["||whole.example^\n||x.co.uk^$important\n||com^\n||co.uk^\n"]);
    assert!(b.blocks_host("whole.example"));
    assert!(b.blocks_host("CDN.Whole.Example."));
    assert!(b.blocks_host("x.co.uk"));
    assert!(!b.blocks_host("notwhole.example"));
    assert!(!b.blocks_host("other.com"));
    assert!(!b.blocks_host("other.co.uk"));
}

#[test]
fn cosmetic_css_is_per_site_and_cannot_be_injected() {
    let b = blocker();
    let css = b.cosmetic_css("https://www.news.example/story");
    assert!(css.contains(".ad-box{display:none!important}"), "{css}");
    assert!(css.contains("div[data-ad]{"), "{css}");
    let other = b.cosmetic_css("https://example.org/");
    assert!(!other.contains(".ad-box"));
    assert!(!other.contains("body{}"), "{other}");
    let classes = b.cosmetic_css_for_elements("https://example.org/", &["generic-promo"], &[]);
    assert!(classes.contains(".generic-promo{"), "{classes}");
    assert!(b
        .procedural_actions("https://example.org/")
        .iter()
        .any(|a| a.contains("Sponsored")));
}

#[test]
fn scriptlets_come_from_loaded_resources() {
    let mut b = AdBlocker::from_lists(&["news.example##+js(noop)\n"]);
    assert_eq!(b.injected_script("https://news.example/"), "");
    // "function noop() { window.__noop = 1; }"
    let json = r#"[{"name":"noop.js","aliases":["noop"],"kind":{"mime":"application/javascript"},"content":"ZnVuY3Rpb24gbm9vcCgpIHsgd2luZG93Ll9fbm9vcCA9IDE7IH0="}]"#;
    assert_eq!(b.load_resources(json).unwrap(), 1);
    assert!(b
        .injected_script("https://news.example/")
        .contains("__noop"));
    assert!(b.load_resources("<html>").is_err());
}

#[test]
fn serialised_engine_round_trips() {
    let bytes = blocker().serialize();
    let b = AdBlocker::deserialize(&bytes).unwrap();
    assert_eq!(
        b.check(
            "https://tracker.example/t.js",
            "https://news.example/",
            "script"
        )
        .rule
        .as_deref(),
        Some("||tracker.example^")
    );
    assert!(b.blocks_host("ad.doubleclick.net"));
    assert!(b.cosmetic_css("https://news.example/").contains(".ad-box"));
}

#[test]
fn damaged_engine_bytes_are_rejected() {
    let good = blocker().serialize();
    assert!(AdBlocker::deserialize(&[]).is_err());
    assert!(AdBlocker::deserialize(b"garbage garbage garbage").is_err());
    assert!(AdBlocker::deserialize(&good[..good.len() / 2]).is_err());
    for cut in 0..40 {
        assert!(AdBlocker::deserialize(&good[..cut]).is_err());
    }
    let mut flipped = good.clone();
    *flipped.last_mut().unwrap() ^= 0xff;
    assert!(AdBlocker::deserialize(&flipped).is_err());
}

#[test]
fn a_site_can_be_switched_off_and_back_on() {
    let b = blocker();
    b.set_site_enabled("https://www.news.example/", false);
    assert!(
        !b.check(
            "https://tracker.example/t.js",
            "https://sub.news.example/",
            "script"
        )
        .blocked
    );
    assert_eq!(b.cosmetic_css("https://news.example/"), "");
    assert!(
        b.check(
            "https://tracker.example/t.js",
            "https://other.example/",
            "script"
        )
        .blocked
    );
    let saved = b.settings();
    assert!(saved.disabled_sites.contains("news.example"));

    let fresh = blocker();
    fresh.apply_settings(&saved);
    assert!(!fresh.is_site_enabled("https://news.example/x"));
    fresh.set_site_enabled("news.example", true);
    assert!(fresh.is_site_enabled("https://news.example/x"));
}

#[test]
fn switching_a_tracker_host_off_unblocks_it_at_the_proxy() {
    let b = AdBlocker::builtin();
    b.set_site_enabled("criteo.com", false);
    assert!(!b.blocks_host("www.criteo.com"));
}

#[test]
fn counters_add_up_across_threads() {
    let b = std::sync::Arc::new(blocker());
    let threads: Vec<_> = (0..4)
        .map(|_| {
            let b = b.clone();
            std::thread::spawn(move || {
                for _ in 0..50 {
                    b.check(
                        "https://tracker.example/t.js",
                        "https://news.example/",
                        "script",
                    );
                    b.check(
                        "https://tracker.example/allowed.png",
                        "https://news.example/",
                        "image",
                    );
                    b.blocks_host("ad.doubleclick.net");
                }
            })
        })
        .collect();
    threads.into_iter().for_each(|t| t.join().unwrap());
    let c = b.counters();
    assert_eq!(
        (c.checked, c.blocked, c.excepted, c.hosts_blocked),
        (400, 200, 200, 200)
    );
}

#[test]
fn hostile_lists_do_not_panic() {
    let junk = format!(
        "||{}^\n##{}\n$$$$\n||\n@@\n##\n\u{0}\u{1}\n/[/\n{}",
        "a".repeat(50_000),
        "{".repeat(100),
        "é##é\n@@||é^$domain=é\n"
    );
    let b = AdBlocker::from_lists(&[junk.as_str(), "<html><body>404</body></html>"]);
    b.check("https://é.example/é", "https://é.example/", "script");
    b.cosmetic_css("https://é.example/");
    b.blocks_host("é");
}

#[test]
fn default_sources_are_downloaded_not_bundled() {
    let sources = ListSource::defaults();
    let names: Vec<_> = sources.iter().map(|s| s.name.as_str()).collect();
    assert!(names.contains(&"EasyList") && names.contains(&"EasyPrivacy"));
    assert_eq!(sources.len(), 4);
    assert!(sources
        .iter()
        .all(|s| s.enabled && s.url.starts_with("https://") && s.last_updated == 0));
}

#[test]
fn updates_follow_the_expiry_header() {
    let mut s = ListSource::defaults().remove(0);
    assert!(s.needs_update(1_000));
    let text = list_text("! Expires: 2 days (update frequency)\n");
    s.apply_download(&text, Some("\"abc\"".into()), 1_000)
        .unwrap();
    assert_eq!(s.etag.as_deref(), Some("\"abc\""));
    assert!(!s.needs_update(1_000 + 2 * DAY - 1));
    assert!(s.needs_update(1_000 + 2 * DAY));
    s.mark_not_modified(1_000 + 2 * DAY);
    assert!(!s.needs_update(1_000 + 3 * DAY));
    assert!(s.needs_update(5), "clock moved back");
    s.enabled = false;
    assert!(!s.needs_update(u64::MAX));
}

#[test]
fn expiry_is_clamped_and_defaults_to_four_days() {
    let expiry = |header: &str| validate_list(&list_text(header)).unwrap().expires_secs;
    assert_eq!(expiry(""), 4 * DAY);
    assert_eq!(expiry("! Expires: 12 hours\n"), DAY / 2);
    assert_eq!(expiry("! Expires: 5d\n"), 5 * DAY);
    assert_eq!(expiry("! Expires: 0 days\n"), 3600);
    assert_eq!(expiry("! Expires: 99999999999999999999 days\n"), 4 * DAY);
    assert_eq!(expiry("! Expires: 400 days\n"), 14 * DAY);
}

fn list_text(header: &str) -> String {
    let rules: String = (0..20).map(|i| format!("||ads{i}.example^\n")).collect();
    format!("[Adblock Plus 2.0]\n! Title: t\n{header}{rules}")
}

#[test]
fn only_real_lists_are_accepted() {
    assert_eq!(validate_list(&list_text("")).unwrap().rules, 20);
    assert_eq!(validate_list(""), Err(ListError::Empty));
    assert_eq!(
        validate_list("<!DOCTYPE html><html><body>Not found</body></html>\n"),
        Err(ListError::Html)
    );
    assert_eq!(
        validate_list("\n  <html>\n<head></head></html>\n"),
        Err(ListError::Html)
    );
    let full = list_text("");
    assert_eq!(
        validate_list(&full[..full.len() - 5]),
        Err(ListError::Truncated)
    );
    assert_eq!(validate_list("||a.example^\n"), Err(ListError::TooFewRules));
    let prose = "Service unavailable, please try again later.\n".repeat(30);
    assert_eq!(validate_list(&prose), Err(ListError::NotAList));
    let json = "{\"error\": \"rate limited\"}\n".repeat(30);
    assert_eq!(validate_list(&json), Err(ListError::NotAList));
    let mut s = ListSource::default();
    assert!(s.apply_download("<html></html>\n", None, 5).is_err());
    assert_eq!(s.last_updated, 0);
}
