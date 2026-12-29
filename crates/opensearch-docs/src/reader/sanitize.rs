//! The security boundary of the reader view: a strict allow-list.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use ammonia::{Builder, UrlRelative};
use url::Url;

const TAGS: &[&str] = &[
    "a",
    "abbr",
    "b",
    "blockquote",
    "br",
    "caption",
    "cite",
    "code",
    "dd",
    "del",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "hr",
    "i",
    "ins",
    "kbd",
    "li",
    "mark",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "small",
    "strong",
    "sub",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
    "var",
];
/// Removed together with their contents.
const DROPPED: &[&str] = &[
    "applet",
    "audio",
    "button",
    "canvas",
    "embed",
    "frame",
    "frameset",
    "iframe",
    "math",
    "noembed",
    "noframes",
    "noscript",
    "object",
    "plaintext",
    "script",
    "select",
    "style",
    "svg",
    "template",
    "textarea",
    "title",
    "video",
    "xmp",
];

/// Rewrites an already-absolute link; `None` keeps it as it is.
pub(crate) type LinkRewrite = Box<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub(crate) fn web_url(url: &str) -> Option<Url> {
    Url::parse(url)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
}

/// Without a base, relative links are removed.
pub(crate) fn clean(html: &str, base: Option<&Url>, rewrite: Option<LinkRewrite>) -> String {
    let mut builder = Builder::empty();
    builder
        .tags(TAGS.iter().copied().collect())
        .clean_content_tags(DROPPED.iter().copied().collect())
        .generic_attributes(HashSet::new())
        .tag_attributes(HashMap::from([
            ("a", HashSet::from(["href"])),
            ("mark", HashSet::from(["title"])),
            ("td", HashSet::from(["colspan", "rowspan"])),
            ("th", HashSet::from(["colspan", "rowspan"])),
        ]))
        .url_schemes(HashSet::from(["http", "https"]))
        .url_relative(base.map_or(UrlRelative::Deny, |b| {
            UrlRelative::RewriteWithBase(b.clone())
        }))
        .link_rel(Some("noopener noreferrer nofollow"));
    if let Some(rewrite) = rewrite {
        builder.attribute_filter(move |_, attribute, value| {
            let rewritten = (attribute == "href").then(|| rewrite(value)).flatten();
            Some(rewritten.map_or(Cow::Borrowed(value), Cow::Owned))
        });
    }
    builder.clean(html).to_string()
}
