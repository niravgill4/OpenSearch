//! Side-by-side attributes of several product, paper or listing pages.

mod extract;
mod names;

use serde::{Deserialize, Serialize};

use crate::html::{document_title, meta_content, parse_document};

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Column {
    pub url: String,
    pub title: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Row {
    pub name: String,
    /// One entry per column.
    pub values: Vec<Option<String>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct ComparisonTable {
    pub columns: Vec<Column>,
    pub rows: Vec<Row>,
}

const MAX_PAGES: usize = 20;

/// Builds a table from `(url, html)` pairs. Rows present on most pages come first.
pub fn compare_pages<U: AsRef<str>, H: AsRef<str>>(pages: &[(U, H)]) -> ComparisonTable {
    let pages = &pages[..pages.len().min(MAX_PAGES)];
    let mut table = ComparisonTable::default();
    for (column, (url, html)) in pages.iter().enumerate() {
        let doc = parse_document(html.as_ref());
        let title = meta_content(&doc, &["og:title", "citation_title"])
            .or_else(|| document_title(&doc))
            .unwrap_or_else(|| url.as_ref().to_string());
        table.columns.push(Column {
            url: url.as_ref().to_string(),
            title,
        });
        for (name, value) in extract::attributes(&doc) {
            let at = table
                .rows
                .iter()
                .position(|r| r.name == name)
                .unwrap_or_else(|| {
                    table.rows.push(Row {
                        name,
                        values: vec![None; pages.len()],
                    });
                    table.rows.len() - 1
                });
            table.rows[at].values[column] = Some(value);
        }
    }
    // Stable, so rows shared equally keep the order they were found in.
    table
        .rows
        .sort_by_key(|r| std::cmp::Reverse(r.values.iter().flatten().count()));
    table
}
