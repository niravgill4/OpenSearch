//! The `<!DOCTYPE NETSCAPE-Bookmark-file-1>` export every browser can write.
//! It is not well-formed HTML, so it is read as a flat stream of tags and text.

use crate::bookmarks::{Bookmark, MAX_BOOKMARKS, MAX_FOLDER_DEPTH};

const MAX_OPEN_LISTS: usize = 256;

enum Token<'a> {
    /// Tag contents without the angle brackets.
    Tag(&'a str),
    Text(&'a str),
}

fn next_token<'a>(input: &mut &'a str) -> Option<Token<'a>> {
    if input.is_empty() {
        return None;
    }
    if let Some(rest) = input.strip_prefix('<') {
        let mut quote = None;
        let end = rest.char_indices().find(|&(_, c)| match quote {
            Some(open) => {
                if c == open {
                    quote = None;
                }
                false
            }
            None => {
                if c == '"' || c == '\'' {
                    quote = Some(c);
                }
                c == '>'
            }
        });
        // An unterminated tag ends the document.
        let (end, _) = end?;
        *input = &rest[end + 1..];
        return Some(Token::Tag(&rest[..end]));
    }
    let end = input.find('<').unwrap_or(input.len());
    let (text, rest) = input.split_at(end);
    *input = rest;
    Some(Token::Text(text))
}

/// Splits a tag into its lowercase name and the attribute text.
fn split_tag(tag: &str) -> (String, &str) {
    let end = tag.find(char::is_whitespace).unwrap_or(tag.len());
    (tag[..end].to_ascii_lowercase(), &tag[end..])
}

fn attributes(mut text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    while found.len() < 32 {
        text = text.trim_start();
        let Some(equals) = text.find('=') else {
            break;
        };
        let name = text[..equals].split_whitespace().last().unwrap_or("");
        let name = name.to_ascii_lowercase();
        let rest = text[equals + 1..].trim_start();
        let (value, after) = match rest.chars().next() {
            Some(quote @ ('"' | '\'')) => rest[1..].split_once(quote).unwrap_or((&rest[1..], "")),
            _ => rest.split_at(rest.find(char::is_whitespace).unwrap_or(rest.len())),
        };
        found.push((name, decode(value)));
        text = after;
    }
    found
}

fn decode(text: &str) -> String {
    html_escape::decode_html_entities(text).into_owned()
}

#[derive(Default)]
struct Reader {
    lists: Vec<Option<String>>,
    /// Lists nested beyond the limit, counted so that closing stays balanced.
    overflow: usize,
    pending_folder: Option<String>,
    /// The `<H3>` or `<A>` whose text is being collected.
    open: Option<(Option<Bookmark>, String)>,
    found: Vec<Bookmark>,
}

impl Reader {
    fn tag(&mut self, tag: &str) {
        let (name, rest) = split_tag(tag);
        match name.as_str() {
            "h3" => self.open = Some((None, String::new())),
            "a" => self.open = Some((Some(self.bookmark(rest)), String::new())),
            "/h3" => {
                if let Some((None, title)) = self.open.take() {
                    self.pending_folder = Some(decode(title.trim()));
                }
            }
            "/a" => self.finish_link(),
            "dl" => {
                let folder = self.pending_folder.take();
                if self.lists.len() < MAX_OPEN_LISTS {
                    self.lists.push(folder);
                } else {
                    self.overflow += 1;
                }
            }
            "/dl" if self.overflow > 0 => self.overflow -= 1,
            "/dl" => {
                self.lists.pop();
            }
            _ => {}
        }
    }

    fn bookmark(&self, attribute_text: &str) -> Bookmark {
        let folders = self.lists.iter().flatten().take(MAX_FOLDER_DEPTH);
        let mut bookmark = Bookmark {
            folder: folders.cloned().collect(),
            ..Bookmark::default()
        };
        for (name, value) in attributes(attribute_text) {
            match name.as_str() {
                "href" => bookmark.url = value,
                "add_date" => bookmark.added = value.parse().unwrap_or(0),
                "tags" => bookmark.tags = value.split(',').map(str::to_owned).collect(),
                _ => {}
            }
        }
        bookmark
    }

    fn finish_link(&mut self) {
        if let Some((Some(mut bookmark), title)) = self.open.take() {
            bookmark.title = decode(title.trim());
            if !bookmark.url.is_empty() && self.found.len() < MAX_BOOKMARKS {
                self.found.push(bookmark);
            }
        }
    }
}

pub(super) fn parse(mut html: &str) -> Vec<Bookmark> {
    let mut reader = Reader::default();
    while let Some(token) = next_token(&mut html) {
        match token {
            Token::Tag(tag) => reader.tag(tag),
            Token::Text(text) => {
                if let Some((_, collected)) = reader.open.as_mut() {
                    collected.push_str(text);
                }
            }
        }
    }
    reader.found
}
