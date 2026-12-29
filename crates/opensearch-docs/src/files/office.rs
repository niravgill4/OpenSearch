//! Word, PowerPoint, Excel and OpenDocument text.

use super::container::Container;
use super::sink::TextSink;
use super::xml::{first_text, walk, Token};
use crate::DocsError;

const MAX_SHARED_STRINGS: usize = 1 << 20;

fn title(archive: &mut Container, part: &str) -> Result<Option<String>, DocsError> {
    match archive.read(part)? {
        Some(source) => first_text(&source, "dc:title"),
        None => Ok(None),
    }
}

/// DrawingML and WordprocessingML share a shape: runs of `t` inside paragraphs.
fn runs(source: &str, ns: &str, out: &mut TextSink) -> Result<(), DocsError> {
    let (mut in_text, mut in_tab_stops) = (false, false);
    walk(source, |token| match token {
        Token::Open(tag) => match tag.name().strip_prefix(ns) {
            Some("t") => in_text = true,
            Some("tabs") => in_tab_stops = true,
            Some("tab") if !in_tab_stops => out.push("\t"),
            Some("br" | "cr") => out.push("\n"),
            _ => {}
        },
        Token::Close(name) => match name.strip_prefix(ns) {
            Some("t") => in_text = false,
            Some("tabs") => in_tab_stops = false,
            Some("p") => out.end_line(),
            _ => {}
        },
        Token::Text(text) if in_text => out.push(text),
        Token::Text(_) => {}
    })
}

pub(super) fn docx(bytes: Vec<u8>, out: &mut TextSink) -> Result<Option<String>, DocsError> {
    let mut archive = Container::open(bytes)?;
    runs(&archive.require("word/document.xml")?, "w:", out)?;
    title(&mut archive, "docProps/core.xml")
}

pub(super) fn pptx(bytes: Vec<u8>, out: &mut TextSink) -> Result<Option<String>, DocsError> {
    let mut archive = Container::open(bytes)?;
    let slides = archive.numbered("ppt/slides/slide");
    if slides.is_empty() {
        return Err(DocsError::Malformed("presentation has no slides".into()));
    }
    for slide in slides {
        runs(&archive.require(&slide)?, "a:", out)?;
        out.end_line();
    }
    title(&mut archive, "docProps/core.xml")
}

fn shared_strings(source: &str) -> Result<Vec<String>, DocsError> {
    let mut strings = Vec::new();
    let (mut current, mut in_text, mut in_phonetic) = (String::new(), false, false);
    walk(source, |token| match token {
        Token::Open(tag) => match tag.name() {
            "t" => in_text = !in_phonetic,
            "rPh" => in_phonetic = true,
            _ => {}
        },
        Token::Close("t") => in_text = false,
        Token::Close("rPh") => in_phonetic = false,
        Token::Close("si") if strings.len() < MAX_SHARED_STRINGS => {
            strings.push(std::mem::take(&mut current))
        }
        Token::Text(text) if in_text => current.push_str(text),
        _ => {}
    })?;
    Ok(strings)
}

#[derive(Default)]
struct Cell {
    shared: bool,
    in_value: bool,
    value: String,
}

fn sheet(source: &str, strings: &[String], out: &mut TextSink) -> Result<(), DocsError> {
    let mut cell = Cell::default();
    let mut row_has_cell = false;
    walk(source, |token| match token {
        Token::Open(tag) => match tag.name() {
            "c" => {
                cell = Cell {
                    shared: tag.attr("t").as_deref() == Some("s"),
                    ..Cell::default()
                }
            }
            "v" | "t" => cell.in_value = true,
            _ => {}
        },
        Token::Close("v" | "t") => cell.in_value = false,
        Token::Close("c") => {
            let value = if cell.shared {
                cell.value
                    .trim()
                    .parse()
                    .ok()
                    .and_then(|i: usize| strings.get(i))
                    .map(String::as_str)
            } else {
                Some(cell.value.as_str())
            };
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                if row_has_cell {
                    out.push("\t");
                }
                out.push(value);
                row_has_cell = true;
            }
        }
        Token::Close("row") => {
            out.end_line();
            row_has_cell = false;
        }
        Token::Text(text) if cell.in_value => cell.value.push_str(text),
        _ => {}
    })
}

pub(super) fn xlsx(bytes: Vec<u8>, out: &mut TextSink) -> Result<Option<String>, DocsError> {
    let mut archive = Container::open(bytes)?;
    let strings = match archive.read("xl/sharedStrings.xml")? {
        Some(source) => shared_strings(&source)?,
        None => Vec::new(),
    };
    let sheets = archive.numbered("xl/worksheets/sheet");
    if sheets.is_empty() {
        return Err(DocsError::Malformed("workbook has no sheets".into()));
    }
    for name in sheets {
        if out.is_full() {
            break;
        }
        sheet(&archive.require(&name)?, &strings, out)?;
    }
    title(&mut archive, "docProps/core.xml")
}

pub(super) fn odt(bytes: Vec<u8>, out: &mut TextSink) -> Result<Option<String>, DocsError> {
    let mut archive = Container::open(bytes)?;
    let mut paragraphs = 0usize;
    walk(&archive.require("content.xml")?, |token| match token {
        Token::Open(tag) => match tag.name() {
            "text:p" | "text:h" => paragraphs += 1,
            "text:tab" => out.push("\t"),
            "text:line-break" => out.push("\n"),
            "text:s" => {
                let count = tag
                    .attr("text:c")
                    .and_then(|c| c.parse().ok())
                    .unwrap_or(1usize);
                out.push(&" ".repeat(count.min(1000)));
            }
            _ => {}
        },
        Token::Close("text:p" | "text:h") => {
            paragraphs = paragraphs.saturating_sub(1);
            out.end_line();
        }
        Token::Text(text) if paragraphs > 0 => out.push(text),
        _ => {}
    })?;
    title(&mut archive, "meta.xml")
}
