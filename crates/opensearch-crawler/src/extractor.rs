use scraper::{Html, Selector};
use url::Url;

use crate::frontier::canonicalize_url;

/// Clean extracted content and outbound links from an HTML document.
#[derive(Debug, Clone, Default)]
pub struct ExtractedPage {
    pub title: String,
    pub headings: String,
    pub body: String,
    /// `(canonical_target_url, anchor_text)`
    pub outbound_links: Vec<(String, String)>,
}

/// Parses `html` and extracts title, headings (`h1..h3`), clean body text, and resolved links.
pub fn extract_html(base_url: &str, html: &str) -> ExtractedPage {
    let doc = Html::parse_document(html);
    let base = Url::parse(base_url).ok();

    let title_sel = Selector::parse("title").unwrap();
    let heading_sel = Selector::parse("h1, h2, h3").unwrap();
    let link_sel = Selector::parse("a[href]").unwrap();
    let body_sel = Selector::parse("body").unwrap();

    let title = doc
        .select(&title_sel)
        .next()
        .map(|el| collect_clean_text(el))
        .unwrap_or_default();

    let headings = doc
        .select(&heading_sel)
        .map(collect_clean_text)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");

    let body = doc
        .select(&body_sel)
        .next()
        .map(collect_clean_text)
        .unwrap_or_else(|| collect_clean_text(doc.root_element()));

    let mut outbound_links = Vec::new();
    for el in doc.select(&link_sel) {
        let Some(href) = el.value().attr("href") else {
            continue;
        };
        let resolved = if let Some(ref b) = base {
            b.join(href).ok().map(|u| u.to_string())
        } else {
            Some(href.to_string())
        };
        if let Some(raw_target) = resolved {
            if let Some(canon) = canonicalize_url(&raw_target) {
                let anchor = collect_clean_text(el);
                outbound_links.push((canon, anchor));
            }
        }
    }

    ExtractedPage {
        title,
        headings,
        body,
        outbound_links,
    }
}

fn collect_clean_text(el: scraper::ElementRef<'_>) -> String {
    let mut out = String::new();
    collect_recursive(el, &mut out);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn collect_recursive(el: scraper::ElementRef<'_>, out: &mut String) {
    let tag = el.value().name();
    if matches!(tag, "script" | "style" | "noscript" | "svg") {
        return;
    }
    for child in el.children() {
        match child.value() {
            scraper::Node::Text(t) => {
                out.push_str(t);
                out.push(' ');
            }
            scraper::Node::Element(_) => {
                if let Some(child_el) = scraper::ElementRef::wrap(child) {
                    collect_recursive(child_el, out);
                }
            }
            _ => {}
        }
    }
}
