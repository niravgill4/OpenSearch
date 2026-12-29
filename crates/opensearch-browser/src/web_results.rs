//! Reads what search engines answer.

use opensearch_ranker::SearchResult;
use scraper::{Html, Selector};

use crate::search_page::{normalize_snippet, ImageResult};

pub fn extract_vqd(html: &str) -> Option<String> {
    for marker in ["vqd=\"", "vqd='", "vqd="] {
        if let Some(pos) = html.find(marker) {
            let rest = &html[pos + marker.len()..];
            let end = rest
                .find(|c: char| !c.is_alphanumeric() && c != '-')
                .unwrap_or(rest.len());
            let tok = &rest[..end];
            if tok.len() >= 8 {
                return Some(tok.to_string());
            }
        }
    }
    None
}

fn extract_ddg_target_url(href: &str) -> String {
    if let Some(pos) = href.find("uddg=") {
        let rest = &href[pos + 5..];
        let encoded = rest.split('&').next().unwrap_or(rest);
        let decoded: String = url::form_urlencoded::parse(format!("u={encoded}").as_bytes())
            .find(|(k, _)| k == "u")
            .map(|(_, v)| v.into_owned())
            .unwrap_or_default();
        if !decoded.is_empty() {
            return decoded;
        }
    }
    if href.starts_with("//") {
        return format!("https:{href}");
    }
    href.to_string()
}

pub fn parse_ddg_html(
    html_body: &str,
) -> (Vec<SearchResult>, Option<Vec<(String, String)>>) {
    let doc = Html::parse_document(html_body);
    let result_sel = Selector::parse(".result").unwrap();
    let title_sel = Selector::parse("a.result__a").unwrap();
    let snippet_sel = Selector::parse(".result__snippet").unwrap();
    let next_form_sel = Selector::parse(".nav-link form input[type='hidden']").unwrap();

    let next_params: Vec<(String, String)> = doc
        .select(&next_form_sel)
        .filter_map(|inp| {
            let name = inp.value().attr("name")?.to_string();
            let val = inp.value().attr("value").unwrap_or("").to_string();
            Some((name, val))
        })
        .collect();
    let next_form = if next_params.is_empty() {
        None
    } else {
        Some(next_params)
    };

    let mut web_hits = Vec::new();
    for (rank, el) in doc.select(&result_sel).take(30).enumerate() {
        let Some(a) = el.select(&title_sel).next() else {
            continue;
        };
        let title = normalize_snippet(&a.text().collect::<String>());
        let raw_href = a.value().attr("href").unwrap_or("");
        let final_url = extract_ddg_target_url(raw_href);
        if title.is_empty() || !final_url.starts_with("http") {
            continue;
        }
        let snippet = el
            .select(&snippet_sel)
            .next()
            .map(|s| normalize_snippet(&s.text().collect::<String>()))
            .unwrap_or_default();

        web_hits.push(SearchResult {
            doc_id: rank as u32,
            url: final_url,
            title,
            snippet,
            score: 100.0 - rank as f32,
        });
    }

    (web_hits, next_form)
}

pub fn parse_ddg_images(json_str: &str) -> Vec<ImageResult> {
    let mut images = Vec::new();
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return images;
    };
    let Some(arr) = val.get("results").and_then(|r| r.as_array()) else {
        return images;
    };
    for item in arr.iter().take(24) {
        let title = item
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Image")
            .to_string();
        let image_url = item
            .get("image")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_string();
        let thumb_url = item
            .get("thumbnail")
            .and_then(|v| v.as_str())
            .unwrap_or(&image_url)
            .to_string();
        let source_url = item
            .get("url")
            .and_then(|v| v.as_str())
            .unwrap_or(&image_url)
            .to_string();
        let domain = url::Url::parse(&source_url)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
            .unwrap_or_else(|| "web".to_string());
        if !thumb_url.is_empty() && !source_url.is_empty() {
            images.push(ImageResult {
                title,
                image_url,
                thumb_url,
                source_url,
                domain,
            });
        }
    }
    images
}

pub fn parse_wikimedia_images(json_str: &str) -> Vec<ImageResult> {
    let mut images = Vec::new();
    let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str) else {
        return images;
    };
    let Some(pages) = val
        .get("query")
        .and_then(|q| q.get("pages"))
        .and_then(|p| p.as_object())
    else {
        return images;
    };
    for (_id, page) in pages {
        let title = page
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Image")
            .trim_start_matches("File:")
            .to_string();
        if let Some(info) = page
            .get("imageinfo")
            .and_then(|a| a.as_array())
            .and_then(|a| a.first())
        {
            let image_url = info
                .get("url")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let thumb_url = info
                .get("thumburl")
                .and_then(|v| v.as_str())
                .unwrap_or(&image_url)
                .to_string();
            let source_url = info
                .get("descriptionurl")
                .and_then(|v| v.as_str())
                .unwrap_or(&image_url)
                .to_string();
            if !thumb_url.is_empty() {
                images.push(ImageResult {
                    title,
                    image_url,
                    thumb_url,
                    source_url,
                    domain: "commons.wikimedia.org".to_string(),
                });
            }
        }
    }
    images
}
