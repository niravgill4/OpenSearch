//! Turns a local file into searchable text.

mod container;
mod epub;
mod image;
mod office;
mod pdf;
mod pdf_guard;
mod sink;
mod xml;

use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::DocsError;
use sink::TextSink;

const MAX_FILE_BYTES: u64 = 64 << 20;

pub const SUPPORTED_EXTENSIONS: &[&str] = &[
    "pdf", "docx", "pptx", "xlsx", "odt", "epub", "md", "markdown", "txt", "text", "log", "csv",
    "tsv", "html", "htm", "xhtml", "png", "jpg", "jpeg", "webp", "rs", "py", "js", "ts", "jsx",
    "tsx", "java", "c", "h", "cpp", "hpp", "cs", "go", "rb", "php", "swift", "kt", "scala", "sh",
    "ps1", "sql", "toml", "yaml", "yml", "json", "xml", "css", "scss", "lua", "r",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileKind {
    Pdf,
    Docx,
    Pptx,
    Xlsx,
    Odt,
    Epub,
    Markdown,
    #[default]
    Text,
    Csv,
    Code,
    Html,
    Image,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ExtractedFile {
    pub title: String,
    pub text: String,
    pub kind: FileKind,
}

fn kind_of(extension: &str) -> Option<FileKind> {
    if !SUPPORTED_EXTENSIONS.contains(&extension) {
        return None;
    }
    Some(match extension {
        "pdf" => FileKind::Pdf,
        "docx" => FileKind::Docx,
        "pptx" => FileKind::Pptx,
        "xlsx" => FileKind::Xlsx,
        "odt" => FileKind::Odt,
        "epub" => FileKind::Epub,
        "md" | "markdown" => FileKind::Markdown,
        "txt" | "text" | "log" => FileKind::Text,
        "csv" | "tsv" => FileKind::Csv,
        "html" | "htm" | "xhtml" => FileKind::Html,
        "png" | "jpg" | "jpeg" | "webp" => FileKind::Image,
        _ => FileKind::Code,
    })
}

fn read_capped(path: &Path) -> Result<Vec<u8>, DocsError> {
    let file = std::fs::File::open(path)?;
    if !file.metadata()?.is_file() {
        return Err(DocsError::UnsupportedType("not a regular file".into()));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(DocsError::TooLarge("file size"));
    }
    Ok(bytes)
}

/// Extracts the title and text of a file, chosen by its extension.
pub fn extract_file(path: impl AsRef<Path>) -> Result<ExtractedFile, DocsError> {
    let path = path.as_ref();
    let extension = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let kind = kind_of(&extension).ok_or_else(|| DocsError::UnsupportedType(extension.clone()))?;
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let bytes = read_capped(path)?;
    let mut out = TextSink::default();
    let title = match kind {
        FileKind::Pdf => pdf::extract(&bytes, &mut out)?,
        FileKind::Docx => office::docx(bytes, &mut out)?,
        FileKind::Pptx => office::pptx(bytes, &mut out)?,
        FileKind::Xlsx => office::xlsx(bytes, &mut out)?,
        FileKind::Odt => office::odt(bytes, &mut out)?,
        FileKind::Epub => epub::extract(bytes, &mut out)?,
        FileKind::Image => image::extract(&bytes, &stem, &mut out)?,
        FileKind::Html => html(&decode(&bytes)?, &mut out),
        FileKind::Markdown | FileKind::Text | FileKind::Csv | FileKind::Code => {
            let text = decode(&bytes)?;
            out.push(&text);
            (kind == FileKind::Markdown)
                .then(|| markdown_heading(&text))
                .flatten()
        }
    };
    let title = title
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .unwrap_or(stem);
    Ok(ExtractedFile {
        title: crate::text::truncate_chars(&title, 300).to_string(),
        text: out.finish(),
        kind,
    })
}

/// UTF-8, or UTF-16 with a byte order mark. NUL means it is not text.
fn decode(bytes: &[u8]) -> Result<String, DocsError> {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(
            &rest
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&p| unit(p))
                .collect::<Vec<_>>(),
        )
    };
    let text = match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    };
    if text.contains('\0') {
        return Err(DocsError::Malformed("binary content in a text file".into()));
    }
    Ok(text)
}

fn markdown_heading(text: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix("# "))
        .map(str::to_string)
}

fn html(source: &str, out: &mut TextSink) -> Option<String> {
    let doc = crate::html::parse_document(source);
    out.push(&crate::html::visible_text(*doc.root_element()));
    crate::html::document_title(&doc)
}
