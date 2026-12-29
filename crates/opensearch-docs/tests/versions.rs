use opensearch_docs::versions::{diff, DiffKind, PageVersions};

const URL: &str = "https://example.com/terms";

#[test]
fn records_changes_and_skips_identical_snapshots() {
    let mut history = PageVersions::default();
    assert!(history.record(URL, "one", 10));
    assert!(!history.record(URL, "one", 20));
    assert!(history.record(&format!("{URL}#section"), "two", 30));
    let listed: Vec<u64> = history.list(URL).iter().map(|v| v.taken).collect();
    assert_eq!(listed, [10, 30]);
    assert_eq!(history.text(URL, 0).unwrap(), "one");
    assert_eq!(history.text(URL, 1).unwrap(), "two");
    assert!(history.text(URL, 2).is_err());
    assert!(history.list("https://example.com/other").is_empty());
}

#[test]
fn caps_count_per_page_and_total_bytes() {
    let mut history = PageVersions::new(3, 1 << 20);
    for i in 0..10u64 {
        history.record(URL, &format!("version {i}"), i);
    }
    assert_eq!(
        history
            .list(URL)
            .iter()
            .map(|v| v.taken)
            .collect::<Vec<_>>(),
        [7, 8, 9]
    );

    let mut small = PageVersions::new(100, 200);
    for i in 0..50u64 {
        small.record(
            &format!("https://example.com/{i}"),
            &format!("some page text number {i}"),
            i,
        );
    }
    assert!(small.total_bytes() <= 200);
    assert!(small.list("https://example.com/0").is_empty());
    assert_eq!(small.list("https://example.com/49").len(), 1);
}

#[test]
fn oversized_snapshot_is_refused() {
    let mut history = PageVersions::new(5, 10);
    assert!(!history.record(URL, "this text does not fit in ten compressed bytes", 1));
    assert_eq!(history.total_bytes(), 0);
}

#[test]
fn survives_json_round_trip() {
    let mut history = PageVersions::default();
    history.record(URL, &"compressible ".repeat(1000), 5);
    assert!(history.total_bytes() < 200);
    let json = serde_json::to_string(&history).unwrap();
    assert!(json.len() < 800, "{}", json.len());
    let back: PageVersions = serde_json::from_str(&json).unwrap();
    assert_eq!(back.text(URL, 0).unwrap(), "compressible ".repeat(1000));
    let empty: PageVersions = serde_json::from_str("{}").unwrap();
    assert!(empty.list(URL).is_empty());
}

#[test]
fn corrupt_stored_data_is_an_error() {
    let json = r#"{"pages":{"https://example.com/terms":[{"taken":1,"hash":"x","data":"AAAA"}]}}"#;
    let history: PageVersions = serde_json::from_str(json).unwrap();
    assert!(history.text(URL, 0).is_err());
}

#[test]
fn diff_reports_sentence_level_changes() {
    let old = "We keep logs for 30 days. We never sell data.\nContact us by post.";
    let new = "We keep logs for 90 days. We never sell data.\nContact us by post.\nWe may share data with partners.";
    let blocks: Vec<(DiffKind, String)> = diff(old, new)
        .into_iter()
        .map(|b| (b.kind, b.text))
        .collect();
    assert_eq!(
        blocks,
        [
            (DiffKind::Removed, "We keep logs for 30 days.".to_string()),
            (DiffKind::Added, "We keep logs for 90 days.".to_string()),
            (
                DiffKind::Same,
                "We never sell data.\nContact us by post.".to_string()
            ),
            (
                DiffKind::Added,
                "We may share data with partners.".to_string()
            ),
        ]
    );
}

#[test]
fn diff_handles_empty_and_huge_inputs() {
    assert!(diff("", "").is_empty());
    assert_eq!(diff("", "a.").len(), 1);
    let old: String = (0..60_000).map(|i| format!("old line {i}.\n")).collect();
    let new: String = (0..60_000).map(|i| format!("new line {i}.\n")).collect();
    let started = std::time::Instant::now();
    assert!(!diff(&old, &new).is_empty());
    assert!(started.elapsed().as_secs() < 30);
}
