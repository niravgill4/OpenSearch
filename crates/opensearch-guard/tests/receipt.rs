use opensearch_guard::receipt::{company_of, Connection, Outcome, Receipt, ReceiptLog};
use opensearch_guard::Route;

fn conn(tab: u64, page: &str, host: &str, outcome: Outcome) -> Connection {
    Connection {
        time: 100,
        tab,
        page_site: page.into(),
        host: host.into(),
        port: 443,
        route: Route::Direct,
        outcome,
        bytes_up: 10,
        bytes_down: 1000,
    }
}

fn sample() -> ReceiptLog {
    let log = ReceiptLog::new(100);
    log.record(conn(
        1,
        "example.co.uk",
        "www.example.co.uk",
        Outcome::Allowed,
    ));
    log.record(conn(
        1,
        "example.co.uk",
        "www.google-analytics.com",
        Outcome::Blocked {
            reason: "tracker list".into(),
        },
    ));
    log.record(conn(
        1,
        "example.co.uk",
        "www.google-analytics.com",
        Outcome::Blocked {
            reason: "tracker list".into(),
        },
    ));
    log.record(conn(
        1,
        "example.co.uk",
        "fonts.gstatic.com",
        Outcome::Allowed,
    ));
    log.record(conn(
        2,
        "other.example",
        "other.example",
        Outcome::Failed {
            reason: "timed out".into(),
        },
    ));
    log
}

#[test]
fn knows_common_companies() {
    assert_eq!(
        company_of("stats.g.doubleclick.net").map(|c| c.name),
        Some("Google")
    );
    assert_eq!(
        company_of("cdnjs.cloudflare.com").map(|c| c.name),
        Some("Cloudflare")
    );
    assert_eq!(company_of("notdoubleclick.net"), None);
    assert!(company_of("connect.facebook.net")
        .unwrap()
        .category
        .is_tracking());
    assert!(!company_of("fonts.gstatic.com")
        .unwrap()
        .category
        .is_tracking());
}

#[test]
fn receipt_for_a_tab_groups_hosts_and_parties() {
    let r = sample().receipt_for_tab(1);
    assert_eq!(r.contacts.len(), 3);
    assert_eq!((r.requests, r.blocked, r.failed), (4, 2, 0));
    assert_eq!((r.bytes_up, r.bytes_down), (40, 4000));
    assert_eq!(r.routes, vec![Route::Direct]);
    let own = r
        .contacts
        .iter()
        .find(|c| c.host == "www.example.co.uk")
        .unwrap();
    assert!(own.first_party);
    let ga = r
        .contacts
        .iter()
        .find(|c| c.host == "www.google-analytics.com")
        .unwrap();
    assert!(!ga.first_party);
    assert_eq!(ga.company.as_deref(), Some("Google"));
    assert_eq!((ga.blocked, ga.allowed), (2, 0));
    assert_eq!(ga.reasons, vec!["tracker list".to_string()]);
    assert_eq!(
        ga.summary,
        "www.google-analytics.com (Google, analytics), third party: blocked 2 times (tracker list)"
    );
}

#[test]
fn receipt_for_a_site_covers_subdomains() {
    let r = sample().receipt_for_site("https://shop.example.co.uk/basket");
    assert_eq!(r.requests, 4);
    assert_eq!(sample().receipt_for_site("other.example").failed, 1);
}

#[test]
fn log_is_bounded_and_clearable() {
    let log = ReceiptLog::new(3);
    for i in 0..10 {
        log.record(conn(i, "a.example", "a.example", Outcome::Allowed));
    }
    assert_eq!(log.len(), 3);
    assert_eq!(log.entries()[0].tab, 7);
    log.clear_site("a.example");
    assert!(log.is_empty());
    let restored = ReceiptLog::from_entries(2, sample().entries());
    assert_eq!(restored.len(), 2);
    restored.clear();
    assert!(restored.is_empty());
}

#[test]
fn oversized_and_control_characters_are_cleaned() {
    let log = ReceiptLog::new(5);
    let mut c = conn(
        1,
        "a.example",
        &format!("evil\r\n\u{1b}[31m{}", "h".repeat(10_000)),
        Outcome::Allowed,
    );
    c.outcome = Outcome::Failed {
        reason: "r".repeat(10_000),
    };
    log.record(c);
    let stored = &log.entries()[0];
    assert!(stored.host.len() <= 255 && !stored.host.chars().any(char::is_control));
    assert!(matches!(&stored.outcome, Outcome::Failed { reason } if reason.len() <= 200));
}

#[test]
fn text_export_reads_in_plain_words() {
    let text = sample().receipt_for_tab(1).to_text();
    assert!(text.contains("Privacy receipt for example.co.uk"), "{text}");
    assert!(text.contains("2 blocked"), "{text}");
    assert!(text.contains("direct connection"), "{text}");
    assert!(Receipt::from_connections(&[])
        .to_text()
        .contains("Nothing was contacted"));
}

#[test]
fn json_export_round_trips() {
    let r = sample().receipt_for_tab(1);
    let back: Receipt = serde_json::from_str(&r.to_json()).unwrap();
    assert_eq!(back.requests, 4);
    assert_eq!(back.contacts.len(), 3);
}

#[test]
fn csv_export_neutralises_formulas() {
    let log = ReceiptLog::new(10);
    for host in [
        "=HYPERLINK(\"http://x\")",
        "+1",
        "-2",
        "@SUM(A1)",
        "plain.example",
    ] {
        log.record(conn(
            1,
            "a.example",
            host,
            Outcome::Blocked {
                reason: "=cmd|'/c calc'!A1".into(),
            },
        ));
    }
    let csv = log.receipt_for_tab(1).to_csv();
    assert!(csv.starts_with("host,company,category,party,"));
    for line in csv.lines().skip(1) {
        for cell in line.split("\",\"") {
            let cell = cell.trim_start_matches('"');
            assert!(!cell.starts_with(['=', '+', '-', '@']), "{cell}");
        }
    }
    assert!(
        csv.contains("\"'=HYPERLINK(\"\"http://x\"\")\"")
            || csv.contains("\"'=hyperlink(\"\"http://x\"\")\""),
        "{csv}"
    );
}
