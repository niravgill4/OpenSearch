//! Images have no text, so their name, size and EXIF notes are indexed.

use std::io::Cursor;

use exif::{Exif, In, Tag, Value};

use super::sink::TextSink;
use crate::DocsError;

fn is_supported(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || bytes.starts_with(b"\xFF\xD8\xFF")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

fn ascii(exif: &Exif, tag: Tag) -> Option<String> {
    let Value::Ascii(parts) = &exif.get_field(tag, In::PRIMARY)?.value else {
        return None;
    };
    let text = String::from_utf8_lossy(parts.first()?).trim().to_string();
    Some(crate::text::truncate_chars(&text, 1000).to_string()).filter(|t| !t.is_empty())
}

fn date(exif: &Exif) -> Option<String> {
    let text = ascii(exif, Tag::DateTimeOriginal).or_else(|| ascii(exif, Tag::DateTime))?;
    // EXIF writes `YYYY:MM:DD hh:mm:ss`.
    Some(text.replacen(':', "-", 2))
}

pub(super) fn extract(
    bytes: &[u8],
    stem: &str,
    out: &mut TextSink,
) -> Result<Option<String>, DocsError> {
    if !is_supported(bytes) {
        return Err(DocsError::Malformed("not a PNG, JPEG or WebP image".into()));
    }
    let words: Vec<&str> = stem
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    out.push(&words.join(" "));
    out.end_line();
    let size = imagesize::blob_size(bytes).map_err(DocsError::malformed)?;
    out.push(&format!("{}x{} pixels", size.width, size.height));
    out.end_line();
    if let Ok(exif) = exif::Reader::new().read_from_container(&mut Cursor::new(bytes)) {
        for line in [ascii(&exif, Tag::ImageDescription), date(&exif)]
            .into_iter()
            .flatten()
        {
            out.push(&line);
            out.end_line();
        }
    }
    Ok(None)
}
