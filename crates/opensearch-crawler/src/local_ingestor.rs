use std::fs;
use std::path::Path;
use std::time::UNIX_EPOCH;

use opensearch_index::{DocumentInput, InvertedIndex};

use crate::dedup::ContentDeduplicator;
use crate::error::CrawlerError;
use crate::extractor::extract_html;

const SUPPORTED_EXTS: &[&str] = &[
    "md", "txt", "rs", "toml", "py", "js", "ts", "json", "html", "htm",
];

/// Recursively ingests local text, Markdown, code, and HTML files into `index`.
pub fn ingest_local_dir(
    root: &Path,
    index: &mut InvertedIndex,
    dedup: &mut ContentDeduplicator,
) -> Result<usize, CrawlerError> {
    let mut count = 0;
    ingest_recursive(root, index, dedup, &mut count)?;
    Ok(count)
}

fn ingest_recursive(
    dir: &Path,
    index: &mut InvertedIndex,
    dedup: &mut ContentDeduplicator,
    count: &mut usize,
) -> Result<(), CrawlerError> {
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if matches!(name, ".git" | "target" | "node_modules") {
                continue;
            }
            ingest_recursive(&path, index, dedup, count)?;
            continue;
        }

        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .unwrap_or_default();
        if !SUPPORTED_EXTS.contains(&ext.as_str()) {
            continue;
        }

        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if raw.trim().is_empty() {
            continue;
        }

        let (title, headings, body) = if ext == "html" || ext == "htm" {
            let extracted = extract_html(&format!("file://{}", path.display()), &raw);
            let title = if extracted.title.is_empty() {
                path.file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("Untitled")
                    .to_string()
            } else {
                extracted.title
            };
            (title, extracted.headings, extracted.body)
        } else {
            let title = path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Untitled")
                .to_string();
            (title, String::new(), raw)
        };

        if dedup.is_duplicate_and_record(&body) {
            continue;
        }

        let ts = entry
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);

        index.add_document(DocumentInput {
            url: format!("file://{}", path.to_string_lossy().replace('\\', "/")),
            domain: "local".to_string(),
            title,
            headings,
            anchor_text: String::new(),
            body,
            filetype: ext,
            timestamp_unix: ts,
        });
        *count += 1;
    }
    Ok(())
}
