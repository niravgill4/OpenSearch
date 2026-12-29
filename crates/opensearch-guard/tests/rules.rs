use opensearch_guard::rules::{
    Access, ForgetCategory, ForgetRules, Permission, RankAction, RankingRules, RouteRules, Setting,
    SitePermissions, SiteReport,
};
use opensearch_guard::Route;

#[test]
fn sensitive_sites_are_not_remembered() {
    let rules = ForgetRules::default();
    for (url, title) in [
        ("https://www.chase.com/", ""),
        ("https://www.usbank.com/", ""),
        ("https://my.example.org/", "Example Online Banking"),
        ("https://www.webmd.com/x", ""),
        ("https://cityclinic.example/", ""),
        ("https://example.org/a", "HIV symptoms and testing"),
        ("https://www.pornhub.com/", ""),
        ("https://site.xxx/", ""),
        ("https://login.gov/", ""),
        ("https://www.irs.gov/account", "Sign in to your account"),
        ("https://user:pw@example.com/", ""),
        ("about:blank", ""),
    ] {
        let d = rules.should_remember(url, title);
        assert!(!d.remember && !d.reason.is_empty(), "{url}: {}", d.reason);
    }
}

#[test]
fn ordinary_pages_are_remembered() {
    let rules = ForgetRules::default();
    for (url, title) in [
        (
            "https://en.wikipedia.org/wiki/Riverbank",
            "Riverbank - Wikipedia",
        ),
        ("https://www.sussex.ac.uk/", "University of Sussex"),
        ("https://www.essex.gov.uk/parks", "Parks and green spaces"),
        ("https://banksy.co.uk/", "Banksy"),
        ("https://recipes.example/chicken", "Healthy chicken recipe"),
    ] {
        assert!(rules.should_remember(url, title).remember, "{url}");
    }
}

#[test]
fn programming_and_history_pages_are_not_mistaken_for_private_ones() {
    let rules = ForgetRules::default();
    for (url, title) in [
        ("https://doc.rust-lang.org/std/vec/", "std::vec - Rust"),
        (
            "https://en.wikipedia.org/wiki/Great_Depression",
            "Great Depression - Wikipedia",
        ),
        (
            "https://www.food.gov.uk/safety",
            "Food hygiene: account for allergens",
        ),
    ] {
        assert!(rules.should_remember(url, title).remember, "{url}");
    }
    assert!(
        !rules
            .should_remember("https://www.gov.uk/account", "")
            .remember
    );
}

#[test]
fn user_choices_override_the_builtins() {
    let mut rules = ForgetRules::default();
    assert!(rules.never_remember("https://www.secret.example/page"));
    assert!(
        !rules
            .should_remember("https://a.secret.example/", "")
            .remember
    );
    assert!(rules.always_remember("webmd.com"));
    assert!(rules.should_remember("https://www.webmd.com/", "").remember);
    rules.disabled.insert(ForgetCategory::Banking);
    assert!(rules.should_remember("https://www.chase.com/", "").remember);
    rules.forget_choice("secret.example");
    assert!(
        rules
            .should_remember("https://secret.example/", "")
            .remember
    );
    assert!(
        !rules.never_remember("co.uk"),
        "a public suffix is not a site"
    );
}

#[test]
fn ranking_rules_adjust_scores_and_explain() {
    let mut r = RankingRules::default();
    r.set("good.example", Some(RankAction::Boost));
    r.set("meh.example", Some(RankAction::Lower));
    r.set("bad.example", Some(RankAction::Block));
    r.set("top.example", Some(RankAction::Pin));
    let up = r.apply(2.0, "https://docs.good.example/x").unwrap();
    assert_eq!(up.score, 4.0);
    assert!(up.why.contains("good.example"), "{}", up.why);
    assert_eq!(r.apply(2.0, "https://meh.example/").unwrap().score, 1.0);
    assert!(r.apply(2.0, "https://www.bad.example/").is_none());
    assert!(r.apply(0.1, "https://top.example/").unwrap().score > 1e9);
    let plain = r.apply(2.0, "https://other.example/").unwrap();
    assert_eq!((plain.score, plain.why.as_str()), (2.0, ""));
    assert_eq!(r.apply(f64::NAN, "junk").unwrap().score, 0.0);
    r.set("bad.example", None);
    assert!(r.apply(2.0, "https://bad.example/").is_some());
}

#[test]
fn the_most_specific_route_wins() {
    let mut r = RouteRules {
        default_route: Route::Tor,
        ..RouteRules::default()
    };
    r.set("example.com", Some(Route::Vpn));
    r.set("direct.example.com", Some(Route::Direct));
    assert_eq!(r.route_for("https://www.example.com/"), Route::Vpn);
    assert_eq!(r.route_for("https://a.direct.example.com/"), Route::Direct);
    assert_eq!(r.route_for("https://other.org/"), Route::Tor);
    assert_eq!(r.route_for("junk"), Route::Tor);
    r.set("example.com", None);
    assert_eq!(r.route_for("https://example.com/"), Route::Tor);
}

#[test]
fn permissions_ask_until_told_and_expire() {
    let mut p = SitePermissions::default();
    let url = "https://www.example.com/call";
    assert_eq!(p.check(url, Permission::Camera, 1, 0), Access::Ask);

    p.set(url, Permission::Camera, Setting::AllowOnce);
    assert_eq!(p.check(url, Permission::Camera, 1, 0), Access::Allow);
    assert_eq!(p.check(url, Permission::Camera, 1, 0), Access::Ask);

    p.set(
        url,
        Permission::Microphone,
        Setting::AllowVisit { visit: 7 },
    );
    assert_eq!(p.check(url, Permission::Microphone, 7, 0), Access::Allow);
    assert_eq!(p.check(url, Permission::Microphone, 8, 0), Access::Ask);
    p.end_visit(7);
    assert_eq!(p.check(url, Permission::Microphone, 7, 0), Access::Ask);

    p.set(
        url,
        Permission::Location,
        Setting::AllowUntil { until: 100 },
    );
    assert_eq!(p.check(url, Permission::Location, 1, 99), Access::Allow);
    assert_eq!(p.check(url, Permission::Location, 1, 100), Access::Ask);

    p.set(url, Permission::Clipboard, Setting::Allow);
    assert_eq!(
        p.check(
            "https://app.example.com/",
            Permission::Clipboard,
            1,
            u64::MAX
        ),
        Access::Allow
    );
    assert_eq!(
        p.check("https://example.com.evil.net/", Permission::Clipboard, 1, 0),
        Access::Ask
    );
    assert_eq!(
        p.check("http://example.com/", Permission::Clipboard, 1, 0),
        Access::Ask,
        "plain http"
    );
    assert_eq!(
        p.check("example.com", Permission::Clipboard, 1, 0),
        Access::Ask,
        "scheme unknown"
    );
    p.set(url, Permission::Notifications, Setting::Block);
    assert_eq!(p.check(url, Permission::Notifications, 1, 0), Access::Block);
    p.set(url, Permission::Notifications, Setting::Ask);
    assert_eq!(p.check(url, Permission::Notifications, 1, 0), Access::Ask);
}

#[test]
fn permissions_survive_storage_without_visit_grants() {
    let mut p = SitePermissions::default();
    p.set(
        "a.example",
        Permission::Camera,
        Setting::AllowVisit { visit: 1 },
    );
    p.set(
        "a.example",
        Permission::Location,
        Setting::AllowUntil { until: 10 },
    );
    p.set("a.example", Permission::Microphone, Setting::Allow);
    p.new_session(20);
    let back: SitePermissions = serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap();
    assert_eq!(back.sites["a.example"].len(), 1);
}

#[test]
fn prompts_are_plain_sentences() {
    let ask = SitePermissions::prompt_sentence;
    assert_eq!(
        ask("https://www.example.com/a", Permission::Camera).as_deref(),
        Some("example.com wants to use your camera")
    );
    assert_eq!(
        ask("https://xn--pple-43d.com/", Permission::Location).as_deref(),
        Some("xn--pple-43d.com wants to know your location")
    );
    assert_eq!(ask("about:blank", Permission::Camera), None);
}

#[test]
fn a_site_report_gathers_every_choice() {
    let mut forget = ForgetRules::default();
    forget.never_remember("example.com");
    let mut rank = RankingRules::default();
    rank.set("example.com", Some(RankAction::Boost));
    let mut route = RouteRules::default();
    route.set("example.com", Some(Route::Tor));
    let mut perms = SitePermissions::default();
    perms.set("example.com", Permission::Camera, Setting::Block);
    let report = SiteReport::build("https://www.example.com/", &forget, &rank, &route, &perms);
    assert_eq!(report.site, "example.com");
    assert_eq!(report.route, Route::Tor);
    assert_eq!(report.ranking, Some(RankAction::Boost));
    assert!(!report.remember.remember);
    assert_eq!(
        report.permissions.get(&Permission::Camera),
        Some(&Setting::Block)
    );
    assert_eq!(report.lines.len(), 4);
}

#[test]
fn old_or_empty_settings_still_load() {
    let _: ForgetRules = serde_json::from_str("{}").unwrap();
    let _: RankingRules = serde_json::from_str("{}").unwrap();
    let _: RouteRules = serde_json::from_str("{}").unwrap();
    let _: SitePermissions = serde_json::from_str("{}").unwrap();
}
