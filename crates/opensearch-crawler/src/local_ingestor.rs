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

/// Files larger than this are data rather than something to read.
const MAX_BYTES: u64 = 20 * 1024 * 1024;

/// Recursively ingests local text, Markdown, code, and HTML files into `index`.
pub fn ingest_local_dir(
    root: &Path,
    index: &mut InvertedIndex,
    dedup: &mut ContentDeduplicator,
) -> Result<usize, CrawlerError> {
    fs::read_dir(root)?;
    let documents = collect_local_dir(root, dedup);
    let count = documents.len();
    for document in documents {
        index.add_document(document);
    }
    Ok(count)
}

/// The readable files under `root`. Anything that cannot be opened is passed over.
pub fn collect_local_dir(root: &Path, dedup: &mut ContentDeduplicator) -> Vec<DocumentInput> {
    let mut found = Vec::new();
    collect(root, dedup, &mut found);
    found
}

fn collect(dir: &Path, dedup: &mut ContentDeduplicator, found: &mut Vec<DocumentInput>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        // Links are not followed, because they can lead back to where they came from.
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if !matches!(name, "target" | "node_modules") && !name.starts_with('.') {
                collect(&path, dedup, found);
            }
            continue;
        }
        let too_large = entry.metadata().map_or(true, |m| m.len() > MAX_BYTES);
        if !kind.is_file() || too_large {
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

        let Ok(raw) = fs::read(&path) else { continue };
        let raw = String::from_utf8_lossy(&raw);
        let raw = raw.trim_start_matches('\u{feff}').to_string();
        if raw.trim().is_empty() {
            continue;
        }
        let slashed = path.to_string_lossy().replace('\\', "/");
        let url = format!("file://{}{slashed}", if slashed.starts_with('/') { "" } else { "/" });

        let (title, headings, body) = if ext == "html" || ext == "htm" {
            let extracted = extract_html(&url, &raw);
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

        found.push(DocumentInput {
            url,
            domain: "local".to_string(),
            title,
            headings,
            anchor_text: String::new(),
            body,
            filetype: ext,
            timestamp_unix: ts,
        });
    }
}
