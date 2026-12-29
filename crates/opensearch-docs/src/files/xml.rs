//! A flat event walk over XML. Custom entities are never expanded.

use quick_xml::escape::{resolve_predefined_entity, unescape};
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::DocsError;

pub(super) struct Tag<'a>(&'a BytesStart<'a>);

impl Tag<'_> {
    pub(super) fn name(&self) -> &str {
        std::str::from_utf8(self.0.name().into_inner()).unwrap_or("")
    }

    pub(super) fn attr(&self, key: &str) -> Option<String> {
        let attribute = self
            .0
            .attributes()
            .flatten()
            .find(|a| a.key.into_inner() == key.as_bytes())?;
        let raw = std::str::from_utf8(&attribute.value).ok()?;
        unescape(raw).ok().map(|v| v.into_owned())
    }
}

pub(super) enum Token<'a> {
    Open(Tag<'a>),
    Close(&'a str),
    Text(&'a str),
}

/// An empty element is reported as an open followed by a close.
pub(super) fn walk(source: &str, mut visit: impl FnMut(Token)) -> Result<(), DocsError> {
    let mut reader = Reader::from_str(source);
    loop {
        match reader.read_event().map_err(DocsError::malformed)? {
            Event::Start(start) => visit(Token::Open(Tag(&start))),
            Event::Empty(start) => {
                let tag = Tag(&start);
                let name = tag.name().to_string();
                visit(Token::Open(tag));
                visit(Token::Close(&name));
            }
            Event::End(end) => visit(Token::Close(
                std::str::from_utf8(end.name().into_inner()).unwrap_or(""),
            )),
            Event::Text(text) => visit(Token::Text(
                &text.xml10_content().map_err(DocsError::malformed)?,
            )),
            Event::CData(data) => visit(Token::Text(&data.decode().map_err(DocsError::malformed)?)),
            Event::GeneralRef(reference) => {
                if let Some(c) = reference.resolve_char_ref().map_err(DocsError::malformed)? {
                    visit(Token::Text(c.encode_utf8(&mut [0; 4])));
                } else {
                    let name = reference.decode().map_err(DocsError::malformed)?;
                    visit(Token::Text(resolve_predefined_entity(&name).unwrap_or("")));
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

/// The text of the first element called `name`.
pub(super) fn first_text(source: &str, name: &str) -> Result<Option<String>, DocsError> {
    let (mut inside, mut done, mut text) = (false, false, String::new());
    walk(source, |token| match token {
        Token::Open(tag) if !done => inside |= tag.name() == name,
        Token::Close(closed) if inside && closed == name => (inside, done) = (false, true),
        Token::Text(t) if inside => text.push_str(t),
        _ => {}
    })?;
    Ok(Some(text).filter(|t| !t.trim().is_empty()))
}
