use opensearch_docs::compare::compare_pages;

const LAPTOP_A: &str = r#"<html><head><title>Aero 13</title>
<script type="application/ld+json">
{"@context":"https://schema.org","@graph":[{"@type":"Product","name":"Aero 13","brand":{"@type":"Brand","name":"Northwind"},
"offers":{"@type":"Offer","price":"999.00","priceCurrency":"EUR","availability":"https://schema.org/InStock"},
"aggregateRating":{"@type":"AggregateRating","ratingValue":4.5,"reviewCount":120},
"additionalProperty":[{"@type":"PropertyValue","name":"Screen size","value":"13.3 in"}]}]}
</script></head><body>
<table><tr><th>Weight:</th><td>1.1 kg</td></tr><tr><th>Colour</th><td>Grey</td></tr></table>
</body></html>"#;

const LAPTOP_B: &str = r#"<html><head><title>Borealis 14 - Shop</title>
<meta property="og:title" content="Borealis 14">
<meta property="product:price:amount" content="849">
<meta property="product:price:currency" content="EUR"></head><body>
<div itemscope itemtype="https://schema.org/Product">
  <span itemprop="brand" itemscope itemtype="https://schema.org/Brand"><span itemprop="name">Contoso</span></span>
</div>
<dl><dt>Item weight</dt><dd>1.4 kg</dd><dt>Display size</dt><dd>14 in</dd><dt>Battery</dt><dd>60 Wh</dd></dl>
<table><tr><td>Color</td><td>Blue</td></tr></table>
</body></html>"#;

fn cell<'a>(
    table: &'a opensearch_docs::compare::ComparisonTable,
    row: &str,
) -> Vec<Option<&'a str>> {
    let found = table.rows.iter().find(|r| r.name == row);
    let found = found.unwrap_or_else(|| panic!("no row {row} in {:?}", table.rows));
    found.values.iter().map(|v| v.as_deref()).collect()
}

#[test]
fn merges_attributes_from_different_markup() {
    let table = compare_pages(&[
        ("https://a.example/p", LAPTOP_A),
        ("https://b.example/p", LAPTOP_B),
    ]);
    let titles: Vec<&str> = table.columns.iter().map(|c| c.title.as_str()).collect();
    assert_eq!(titles, ["Aero 13", "Borealis 14"]);
    assert_eq!(cell(&table, "price"), [Some("999.00 EUR"), Some("849 EUR")]);
    assert_eq!(cell(&table, "brand"), [Some("Northwind"), Some("Contoso")]);
    assert_eq!(cell(&table, "weight"), [Some("1.1 kg"), Some("1.4 kg")]);
    assert_eq!(cell(&table, "color"), [Some("Grey"), Some("Blue")]);
    assert_eq!(
        cell(&table, "screen size"),
        [Some("13.3 in"), Some("14 in")]
    );
    assert_eq!(cell(&table, "availability"), [Some("InStock"), None]);
    assert_eq!(cell(&table, "rating"), [Some("4.5"), None]);
    assert_eq!(cell(&table, "battery"), [None, Some("60 Wh")]);
}

#[test]
fn most_shared_rows_come_first() {
    let table = compare_pages(&[
        ("https://a.example/p", LAPTOP_A),
        ("https://b.example/p", LAPTOP_B),
    ]);
    let shared: Vec<usize> = table
        .rows
        .iter()
        .map(|r| r.values.iter().flatten().count())
        .collect();
    assert!(shared.windows(2).all(|w| w[0] >= w[1]), "{:?}", table.rows);
}

#[test]
fn reads_papers_and_tolerates_junk() {
    let paper = r#"<meta name="citation_title" content="On Tides"><meta name="citation_author" content="Ada One">
<meta name="citation_author" content="Ben Two"><meta name="citation_publication_date" content="2025/03/01">
<meta name="citation_doi" content="10.1000/tides">
<script type="application/ld+json">{ not json</script>"#;
    let table = compare_pages(&[
        ("https://p.example/1", paper),
        ("https://p.example/2", "<<<"),
    ]);
    assert_eq!(cell(&table, "author"), [Some("Ada One, Ben Two"), None]);
    assert_eq!(cell(&table, "date published"), [Some("2025/03/01"), None]);
    assert_eq!(cell(&table, "doi"), [Some("10.1000/tides"), None]);
    assert_eq!(table.columns[0].title, "On Tides");
    assert_eq!(table.columns[1].title, "https://p.example/2");
}

#[test]
fn hostile_structures_are_capped() {
    let deep = format!(
        r#"<script type="application/ld+json">{}{}</script>"#,
        r#"{"@graph":["#.repeat(5000),
        "]}".repeat(5000)
    );
    let wide: String = (0..5000)
        .map(|i| format!("<tr><th>k{i}</th><td>{}</td></tr>", "v".repeat(2000)))
        .collect();
    let html = format!("{deep}<table>{wide}</table>");
    let table = compare_pages(&[("https://x.example/", html.as_str())]);
    assert!(table.rows.len() <= 200);
    assert!(table
        .rows
        .iter()
        .flat_map(|r| r.values.iter().flatten())
        .all(|v| v.chars().count() <= 500));
    assert!(compare_pages::<&str, &str>(&[]).rows.is_empty());
}

#[test]
fn nested_tables_and_lists_do_not_stall() {
    let nested = format!(
        "{}{}",
        "<table><tr><td>k</td><td>".repeat(600),
        "word ".repeat(400_000)
    );
    let terms = "<dl><dt>a</dt></dl>".repeat(50_000);
    let started = std::time::Instant::now();
    let _ = compare_pages(&[("https://x.example/", format!("{nested}{terms}").as_str())]);
    assert!(started.elapsed().as_secs() < 15, "{:?}", started.elapsed());
}
