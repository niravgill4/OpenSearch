use opensearch_guard::receipt::{Connection, Outcome};
use opensearch_guard::report::{
    parse_signals, report_card, signal_script, Grade, PageSignals, Severity,
};
use opensearch_guard::Route;

fn conn(host: &str, outcome: Outcome) -> Connection {
    Connection {
        time: 1,
        tab: 1,
        page_site: "shop.example".into(),
        host: host.into(),
        port: 443,
        route: Route::Direct,
        outcome,
        bytes_up: 0,
        bytes_down: 0,
    }
}

#[test]
fn a_quiet_page_scores_full_marks() {
    let card = report_card(
        "shop.example",
        &[conn("shop.example", Outcome::Allowed)],
        &PageSignals::default(),
    );
    assert_eq!((card.score, card.grade), (100, Grade::A));
    assert!(card.findings.is_empty());
}

#[test]
fn score_is_explained_by_the_findings() {
    let signals = PageSignals {
        cookies_set: 12,
        storage_keys: 10,
        fingerprint_calls: [("canvas_read", 2), ("webgl", 8), ("audio", 1)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        permission_requests: vec!["geolocation".into()],
        ..PageSignals::default()
    };
    let conns = [
        conn("www.google-analytics.com", Outcome::Allowed),
        conn(
            "ad.doubleclick.net",
            Outcome::Blocked {
                reason: "list".into(),
            },
        ),
    ];
    let card = report_card("shop.example", &conns, &signals);
    let lost: u32 = card.findings.iter().map(|f| u32::from(f.points)).sum();
    assert_eq!(u32::from(card.score), 100u32.saturating_sub(lost));
    assert!(card
        .findings
        .iter()
        .any(|f| f.title.contains("fingerprint")));
    assert!(card.findings.iter().any(|f| f.detail.contains("Google")));
    assert!(card.score < 75);
    assert_eq!(
        card,
        report_card("shop.example", &conns, &signals),
        "deterministic"
    );
}

#[test]
fn passwords_over_an_insecure_page_are_high_severity() {
    let signals = PageSignals {
        insecure: true,
        has_password_field: true,
        has_card_field: true,
        ..PageSignals::default()
    };
    let card = report_card("shop.example", &[], &signals);
    assert!(
        card.findings
            .iter()
            .filter(|f| f.severity == Severity::High)
            .count()
            >= 2
    );
    assert_eq!(card.grade, Grade::F);
    assert_eq!(card.findings[0].severity, Severity::High, "worst first");
}

#[test]
fn absurd_signals_cannot_overflow() {
    let signals = PageSignals {
        cookies_set: u32::MAX,
        storage_keys: u32::MAX,
        fingerprint_calls: (0..5000).map(|i| (format!("k{i}"), u64::MAX)).collect(),
        permission_requests: vec!["camera".into(); 10_000],
        insecure: true,
        has_card_field: true,
        ..PageSignals::default()
    };
    let conns: Vec<_> = (0..500)
        .map(|i| conn(&format!("t{i}.doubleclick.net"), Outcome::Allowed))
        .collect();
    let card = report_card("shop.example", &conns, &signals);
    assert_eq!(card.grade, Grade::F);
}

#[test]
fn signals_parse_from_hostile_json() {
    let ok = parse_signals(r#"{"cookies_set":2,"fingerprint_calls":{"canvas_read":3},"form_fields":["email","password"],"has_password_field":true}"#).unwrap();
    assert_eq!(ok.cookies_set, 2);
    assert_eq!(ok.fingerprint_calls["canvas_read"], 3);
    assert!(ok.has_password_field);
    assert!(parse_signals("").is_none());
    assert!(parse_signals("null").is_none());
    assert!(parse_signals("[1,2]").is_none());
    assert!(parse_signals(r#"{"cookies_set":-1}"#).is_none());
    assert!(parse_signals(&format!("{{\"x\":\"{}\"}}", "a".repeat(200_000))).is_none());
    let many = format!(
        r#"{{"form_fields":[{}]}}"#,
        vec![format!("\"{}\"", "f".repeat(100)); 400].join(",")
    );
    let capped = parse_signals(&many).unwrap();
    assert!(capped.form_fields.len() <= 100 && capped.form_fields[0].len() <= 64);
}

#[test]
fn probe_script_takes_only_a_safe_name() {
    let script = signal_script("__os_9f3a").unwrap();
    assert!(script.contains("\"__os_9f3a\""));
    assert!(!script.contains("__OS_SECRET__"));
    assert!(signal_script("").is_none());
    assert!(signal_script("a\";alert(1);//").is_none());
    assert!(signal_script(&"a".repeat(200)).is_none());
}
