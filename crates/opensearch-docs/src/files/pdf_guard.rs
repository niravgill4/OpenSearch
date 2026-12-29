//! Edits a loaded PDF to remove two things lopdf trusts too much: a page tree's
//! `/Count`, which it preallocates from, and a ToUnicode range of billions of
//! codes, which it walks one by one.

use std::collections::BTreeSet;

use lopdf::{Dictionary, Document, Object, ObjectId, Stream};

const MAX_CMAP_BYTES: usize = 1 << 20;
/// Real fonts map at most the 65,536 two-byte codes.
const MAX_CMAP_CODES: u64 = 1 << 17;

pub(super) fn defuse(doc: &mut Document) {
    let mut cmaps = BTreeSet::new();
    for object in doc.objects.values_mut() {
        if let Ok(dictionary) = object.as_dict_mut() {
            if dictionary.has_type(b"Pages") {
                dictionary.remove(b"Count");
            }
        }
    }
    for object in doc.objects.values() {
        collect_cmaps(object, &mut cmaps);
    }
    for reference in cmaps {
        let target = Object::Reference(reference);
        let Ok((Some(id), Object::Stream(stream))) = doc.dereference(&target) else {
            continue;
        };
        let content = stream.get_plain_content_with_limit(MAX_CMAP_BYTES);
        if !content.is_ok_and(|c| is_reasonable(&c)) {
            doc.objects.insert(
                id,
                Object::Stream(Stream::new(Dictionary::new(), Vec::new())),
            );
        }
    }
}

/// Font dictionaries may be written inline, so every level is searched. The
/// parser has already bounded the nesting.
fn collect_cmaps(object: &Object, found: &mut BTreeSet<ObjectId>) {
    let dictionary = match object {
        Object::Array(items) => return items.iter().for_each(|i| collect_cmaps(i, found)),
        Object::Dictionary(dictionary) => dictionary,
        Object::Stream(stream) => &stream.dict,
        _ => return,
    };
    for (key, value) in dictionary.iter() {
        match value {
            Object::Reference(id) if key == b"ToUnicode" => {
                found.insert(*id);
            }
            _ => collect_cmaps(value, found),
        }
    }
}

/// Whether the `bfrange` sections together cover a plausible number of codes.
fn is_reasonable(cmap: &[u8]) -> bool {
    let text: String = String::from_utf8_lossy(cmap)
        .lines()
        .map(|l| l.split('%').next().unwrap_or(""))
        .collect::<Vec<_>>()
        .join(" ");
    let mut codes = 0u64;
    for section in text.split("beginbfrange").skip(1) {
        let section = section.split("endbfrange").next().unwrap_or("");
        let mut rest = section;
        let mut low = None;
        let mut expect_target = false;
        while let Some(at) = rest.find(['<', '[']) {
            let array = rest.as_bytes()[at] == b'[';
            let Some(length) = rest[at..].find(if array { ']' } else { '>' }) else {
                return false;
            };
            let token: String = rest[at + 1..at + length].split_whitespace().collect();
            rest = &rest[at + length + 1..];
            if expect_target {
                expect_target = false;
                continue;
            }
            let Ok(code) = u64::from_str_radix(&token, 16) else {
                return false;
            };
            match low.take() {
                None => low = Some(code),
                Some(low) => {
                    codes = codes.saturating_add(code.saturating_sub(low) + 1);
                    expect_target = true;
                }
            }
        }
    }
    codes <= MAX_CMAP_CODES
}
