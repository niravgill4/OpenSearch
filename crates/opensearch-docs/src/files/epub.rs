//! EPUB: the chapters named by the package's spine, in order.

use std::collections::HashMap;

use percent_encoding::percent_decode_str;

use super::container::Container;
use super::sink::TextSink;
use super::xml::{first_text, walk, Token};
use crate::DocsError;

const MAX_CHAPTERS: usize = 2000;

#[derive(Default)]
struct Package {
    items: HashMap<String, String>,
    spine: Vec<String>,
}

fn package(source: &str) -> Result<Package, DocsError> {
    let mut package = Package::default();
    walk(source, |token| {
        let Token::Open(tag) = token else { return };
        match tag.name().rsplit(':').next() {
            Some("item") => {
                if let (Some(id), Some(href)) = (tag.attr("id"), tag.attr("href")) {
                    package.items.insert(id, href);
                }
            }
            Some("itemref") if package.spine.len() < MAX_CHAPTERS => {
                package.spine.extend(tag.attr("idref"))
            }
            _ => {}
        }
    })?;
    Ok(package)
}

fn root_file(container: &str) -> Result<String, DocsError> {
    let mut found = None;
    walk(container, |token| {
        if let Token::Open(tag) = token {
            if tag.name() == "rootfile" && found.is_none() {
                found = tag.attr("full-path");
            }
        }
    })?;
    found.ok_or_else(|| DocsError::Malformed("EPUB names no package file".into()))
}

/// Resolves `href`, relative to the package file, to an archive entry name.
fn entry_name(package_path: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or("");
    let decoded = percent_decode_str(href).decode_utf8_lossy();
    let mut parts: Vec<&str> = package_path.split('/').collect();
    parts.pop();
    for part in decoded.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    parts.join("/")
}

pub(super) fn extract(bytes: Vec<u8>, out: &mut TextSink) -> Result<Option<String>, DocsError> {
    let mut archive = Container::open(bytes)?;
    let path = root_file(&archive.require("META-INF/container.xml")?)?;
    let source = archive.require(&path)?;
    let package = package(&source)?;
    for href in package.spine.iter().filter_map(|id| package.items.get(id)) {
        if out.is_full() {
            break;
        }
        if let Some(chapter) = archive.read(&entry_name(&path, href))? {
            let doc = crate::html::parse_document(&chapter);
            out.push(&crate::html::visible_text(*doc.root_element()));
            out.end_line();
        }
    }
    first_text(&source, "dc:title")
}
