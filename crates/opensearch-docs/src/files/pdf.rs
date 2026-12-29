//! PDF text through lopdf, which reports damage as errors. Sizes are capped
//! here because page content is decompressed on demand.

use lopdf::{Document, LoadOptions, Object};

use super::pdf_guard::defuse;
use super::sink::TextSink;
use crate::DocsError;

const MAX_STREAM_BYTES: usize = 16 << 20;
const MAX_CONTENT_BYTES: usize = 128 << 20;
const MAX_PAGES: usize = 1000;

fn info_title(doc: &Document) -> Option<String> {
    let info = doc.trailer.get(b"Info").ok()?;
    let info = doc.dereference(info).ok()?.1.as_dict().ok()?;
    let title: &Object = doc.dereference(info.get(b"Title").ok()?).ok()?.1;
    lopdf::decode_text_string(title).ok()
}

pub(super) fn extract(bytes: &[u8], out: &mut TextSink) -> Result<Option<String>, DocsError> {
    let options = LoadOptions {
        max_decompressed_size: Some(MAX_STREAM_BYTES),
        ..LoadOptions::default()
    };
    let mut doc = Document::load_mem_with_options(bytes, options).map_err(DocsError::malformed)?;
    if doc.is_encrypted() {
        return Err(DocsError::UnsupportedType("password-protected PDF".into()));
    }
    defuse(&mut doc);
    let pages: Vec<_> = doc.page_iter().take(MAX_PAGES).collect();
    if pages.is_empty() {
        return Err(DocsError::Malformed("PDF has no readable pages".into()));
    }
    let mut budget = MAX_CONTENT_BYTES;
    for (index, page) in pages.into_iter().enumerate() {
        let Ok(content) = doc.get_page_content_with_limit(page, MAX_STREAM_BYTES.min(budget))
        else {
            continue;
        };
        budget -= content.len().min(budget);
        let chunks = doc.extract_text_chunks_with_limit(&[index as u32 + 1], MAX_STREAM_BYTES);
        // A font this library cannot decode loses its text, not the whole file.
        chunks
            .into_iter()
            .flatten()
            .for_each(|chunk| out.push(&chunk));
        out.end_line();
        if budget == 0 || out.is_full() {
            break;
        }
    }
    Ok(info_title(&doc))
}
