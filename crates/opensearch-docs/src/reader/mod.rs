//! Readability-style article extraction. The `html` it returns passes a strict
//! allow-list, so it can be shown without contacting the original site.

mod highlight;
mod metadata;
mod readability;
pub(crate) mod sanitize;

use ego_tree::NodeRef;
use scraper::Node;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::html::{self, Visit};

pub use highlight::{apply_highlights, Highlight};

/// Images are never emitted as `<img>`: loading one would contact its server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImagePolicy {
    #[default]
    Omit,
    /// Replace each image with a link to it.
    Links,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Article {
    pub title: String,
    pub byline: Option<String>,
    pub site: Option<String>,
    pub published: Option<String>,
    pub html: String,
    pub text: String,
    pub word_count: usize,
    /// A remote URL; fetching it is the caller's decision.
    pub lead_image: Option<String>,
}

pub fn extract_article(base_url: &str, html: &str) -> Article {
    extract_article_with(base_url, html, ImagePolicy::Omit)
}

pub fn extract_article_with(base_url: &str, html: &str, images: ImagePolicy) -> Article {
    extract(base_url, html, images, false)
}

pub(crate) fn extract(
    base_url: &str,
    html: &str,
    images: ImagePolicy,
    keep_link_lists: bool,
) -> Article {
    let doc = html::parse_document(html);
    let base = sanitize::web_url(base_url);
    let mut article = metadata::read(&doc, base.as_ref());
    let selection = readability::select(&doc, keep_link_lists);
    let mut raw = String::new();
    for &node in &selection.nodes {
        html::serialize(node, &mut raw, &mut |n| {
            if selection.is_clutter(n) || is_repeated_title(n, &article.title) {
                Visit::Skip
            } else {
                image(n, base.as_ref(), images)
            }
        });
    }
    article.html = sanitize::clean(&raw, base.as_ref(), None)
        .trim()
        .to_string();
    article.text = html::visible_text(*html::parse_fragment(&article.html).root_element());
    article.word_count = article.text.split_whitespace().count();
    article
}

/// Sanitizes a whole fragment without looking for an article in it.
pub fn sanitize_html(base_url: &str, html: &str, images: ImagePolicy) -> String {
    let base = sanitize::web_url(base_url);
    let fragment = html::parse_fragment(html);
    let mut raw = String::new();
    html::serialize(*fragment.root_element(), &mut raw, &mut |n| {
        image(n, base.as_ref(), images)
    });
    sanitize::clean(&raw, base.as_ref(), None)
}

fn is_repeated_title(node: NodeRef<Node>, title: &str) -> bool {
    scraper::ElementRef::wrap(node)
        .is_some_and(|e| e.value().name() == "h1" && html::element_text(e) == title)
}

fn image(node: NodeRef<Node>, base: Option<&Url>, policy: ImagePolicy) -> Visit {
    let Some(img) = node.value().as_element().filter(|e| e.name() == "img") else {
        return Visit::Keep;
    };
    // Lazy loaders put a placeholder in `src` and the real address in `data-src`.
    let source = [img.attr("data-src"), img.attr("src")]
        .into_iter()
        .flatten()
        .filter_map(|src| base.map_or_else(|| Url::parse(src).ok(), |b| b.join(src).ok()))
        .find(|u| matches!(u.scheme(), "http" | "https"));
    let (ImagePolicy::Links, Some(source)) = (policy, source) else {
        return Visit::Skip;
    };
    let label = img
        .attr("alt")
        .map(str::trim)
        .filter(|a| !a.is_empty())
        .unwrap_or("image");
    let mut markup = String::from("<a href=\"");
    html::escape(source.as_str(), &mut markup);
    markup.push_str("\">");
    html::escape(label, &mut markup);
    markup.push_str("</a>");
    Visit::Replace(markup)
}
