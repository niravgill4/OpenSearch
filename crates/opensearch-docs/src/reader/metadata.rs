use scraper::Html;
use url::Url;

use super::Article;
use crate::html::{document_title, element_text, meta_content, select};
use crate::text::truncate_chars;

const MAX_FIELD_CHARS: usize = 300;

pub(super) fn read(doc: &Html, base: Option<&Url>) -> Article {
    let first_text = |css: &str| {
        select(doc, css)
            .into_iter()
            .map(element_text)
            .find(|t| !t.is_empty())
    };
    let clip = |s: String| truncate_chars(&s, MAX_FIELD_CHARS).to_string();

    let title = meta_content(doc, &["og:title", "twitter:title", "citation_title"])
        .or_else(|| document_title(doc).map(|t| without_site_suffix(&t)))
        .or_else(|| first_text("h1"))
        .unwrap_or_default();
    let byline = meta_content(doc, &["author", "article:author", "citation_author", "byl"])
        .filter(|a| !a.starts_with("http"))
        .or_else(|| first_text("[rel=author], [itemprop=author], .byline"));
    let site = meta_content(doc, &["og:site_name", "application-name"])
        .or_else(|| base.and_then(|b| b.host_str()).map(str::to_string));
    let published = meta_content(
        doc,
        &[
            "article:published_time",
            "citation_publication_date",
            "date",
        ],
    )
    .or_else(|| {
        select(doc, "[itemprop=datePublished], time[datetime]")
            .into_iter()
            .find_map(|e| {
                e.value()
                    .attr("content")
                    .or(e.value().attr("datetime"))
                    .map(str::to_string)
            })
    });
    let lead_image = meta_content(doc, &["og:image", "twitter:image"])
        .and_then(|src| base.map_or_else(|| Url::parse(&src).ok(), |b| b.join(&src).ok()))
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .map(String::from);

    Article {
        title: clip(title),
        byline: byline.map(clip),
        site: site.map(clip),
        published: published.map(clip),
        lead_image,
        ..Article::default()
    }
}

/// `Story | Site` becomes `Story`, unless what would remain is too short to be a title.
fn without_site_suffix(title: &str) -> String {
    [" | ", " – ", " — ", " - ", " :: "]
        .iter()
        .find_map(|sep| title.rsplit_once(sep))
        .map(|(head, _)| head.trim())
        .filter(|head| head.split_whitespace().count() >= 2)
        .unwrap_or(title)
        .to_string()
}
