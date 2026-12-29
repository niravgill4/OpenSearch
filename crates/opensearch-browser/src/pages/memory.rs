//! What the user has read: history, earlier versions, warnings and the reading view.

use std::collections::BTreeSet;

use opensearch_docs::reader::{apply_highlights, Article, Highlight};
use opensearch_docs::versions::{diff, DiffKind, VersionInfo};
use opensearch_guard::scams::Alert;

use super::{button, date, field_form, link, not_kept, note, small_button, switch, when};
use crate::private_data::Visit;
use crate::search_page::{count, escape_html, page_shell};

const SHOWN: usize = 200;

pub struct MemoryView<'a> {
    pub visits: &'a [Visit],
    pub find: &'a str,
    pub remember_pages: bool,
    pub never: &'a BTreeSet<String>,
    pub kept: bool,
    pub now: u64,
    pub notice: Option<&'a str>,
}

pub fn memory(view: &MemoryView) -> String {
    let words: Vec<String> = view.find.to_lowercase().split_whitespace().map(str::to_string).collect();
    let matching: Vec<&Visit> = view
        .visits
        .iter()
        .rev()
        .filter(|v| {
            let text = format!("{} {}", v.title, v.url).to_lowercase();
            words.iter().all(|w| text.contains(w))
        })
        .collect();
    let rows: String = matching
        .iter()
        .take(SHOWN)
        .map(|v| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                link(&v.url, &v.title),
                when(view.now, v.time),
                small_button(&format!("forget:page:{}", v.url), "Forget"),
            )
        })
        .collect();
    let list = if rows.is_empty() {
        if view.find.is_empty() {
            "<p>Pages you open appear here. Pages opened in Tor tabs never do.</p>".to_string()
        } else {
            format!("<p>No page you opened has “{}” in its title or address.</p>", escape_html(view.find))
        }
    } else {
        let more = matching.len().saturating_sub(SHOWN);
        let more = if more > 0 {
            format!("<p>{} not shown. Search to find them.</p>", count(more, "older page", "older pages"))
        } else {
            String::new()
        };
        format!("<table><thead><tr><th>Page</th><th>Opened</th><th></th></tr></thead><tbody>{rows}</tbody></table>{more}")
    };
    let never: String = view
        .never
        .iter()
        .map(|site| format!("<li>{} {}</li>", escape_html(site), small_button(&format!("stop_forgetting:{site}"), "Remove")))
        .collect();
    page_shell(
        "Pages you’ve read",
        &format!(
            r#"<h1>Pages you’ve read</h1>
{note}{kept}
{find}
{list}
<h2>Search inside pages you’ve read</h2>
<p>OpenSearch can also remember the words of each page you read, so that a search finds them later, and keep earlier versions so you can see what changed. This stays on this computer.</p>
{remember}
<h2>What is never remembered</h2>
<p>Pages in Tor tabs, pages with a password field, and pages that look like banking, health, adult or government services. The last group is recognised by name and will miss some, so add your own.</p>
<ul>{never}</ul>
{never_form}
<h2>Forget</h2>
<p>This removes the pages from this list, their remembered words and their earlier versions. Pages you saved yourself stay.</p>
<div class="actions">{hour}{day}<button class="danger" data-send="forget:all" data-ask="Forget every page you’ve read? This cannot be undone.">Forget everything</button></div>"#,
            note = note(view.notice),
            kept = not_kept(view.kept),
            find = field_form("find_memory", "Find a page", view.find, "Words in its title or address", "Find"),
            remember = switch("remember_pages", view.remember_pages, "Remember the words of pages I read"),
            never_form = field_form("never_remember", "Never remember this website", "", "example.com", "Add"),
            hour = button("forget:hour", "The last hour"),
            day = button("forget:day", "The last day"),
        ),
    )
}

pub fn forgotten(pages: usize, texts: usize) -> String {
    match (pages, texts) {
        (0, 0) => "There was nothing to forget.".to_string(),
        (pages, 0) => format!("Forgot {}.", count(pages, "page", "pages")),
        (pages, texts) => {
            format!("Forgot {} and the remembered words of {texts}.", count(pages, "page", "pages"))
        }
    }
}

pub fn versions(
    url: &str,
    list: &[VersionInfo],
    chosen: usize,
    before: Option<&str>,
    text: &str,
) -> String {
    if list.is_empty() {
        return page_shell(
            "Earlier versions",
            &format!(
                r#"<h1>No earlier versions yet</h1>
<p>{} has not been saved. A version is kept each time you save a page, and each time you read one while remembering pages is on.</p>
<div class="actions"><button class="primary" data-send="back">Go back</button></div>"#,
                link(url, url)
            ),
        );
    }
    let rows: String = list
        .iter()
        .enumerate()
        .rev()
        .map(|(at, version)| {
            let day = date(version.taken);
            let time = format!("{day}, {:02}:{:02} UTC", version.taken / 3600 % 24, version.taken / 60 % 60);
            if at == chosen {
                format!("<li><b>{time}</b></li>")
            } else {
                let address = crate::features::own_address("versions", &[("url", url), ("at", &at.to_string())]);
                format!("<li>{}</li>", link(&address, &time))
            }
        })
        .collect();
    let body: String = match before {
        None => format!("<p>This is the first version.</p><pre>{}</pre>", escape_html(text)),
        Some(before) => diff(before, text)
            .iter()
            .map(|block| {
                let words = escape_html(block.text.trim());
                match block.kind {
                    DiffKind::Same => format!("<p>{words}</p>"),
                    DiffKind::Added => format!("<p><ins>{words}</ins></p>"),
                    DiffKind::Removed => format!("<p><del>{words}</del></p>"),
                }
            })
            .collect(),
    };
    page_shell(
        "Earlier versions",
        &format!(
            r#"<h1>Earlier versions</h1><p>{}</p><ul>{rows}</ul>
<h2>What changed</h2><p class="quiet">Added words are underlined and removed words are crossed out, compared with the version before.</p>{body}"#,
            link(url, url)
        ),
    )
}

pub fn alerts(alerts: &[Alert]) -> String {
    let items: String = alerts
        .iter()
        .map(|alert| {
            format!(
                "<li>{}<br><span class=\"quiet\">Found on the page: {}</span></li>",
                escape_html(&alert.explanation),
                escape_html(&alert.evidence)
            )
        })
        .collect();
    page_shell(
        "About this warning",
        &format!(
            r#"<h1>Why this page was flagged</h1>
<ul>{items}</ul>
<p>These are signs, not proof. Honest websites are sometimes flagged and dishonest ones missed. If the page asks for money or a password, go to the company’s website by typing its address yourself.</p>
<div class="actions"><button class="primary" data-send="back">Leave this page</button>{}</div>"#,
            button("leave_view", "Continue to the page")
        ),
    )
}

pub fn reader(host: &str, article: &Article, marks: &[Highlight]) -> String {
    let byline: Vec<String> = [Some(host.to_string()), article.byline.clone(), article.published.clone()]
        .into_iter()
        .flatten()
        .map(|part| escape_html(&part))
        .collect();
    let minutes = (article.word_count / 230).max(1);
    let kept: String = marks
        .iter()
        .map(|m| format!("<li>{} {}</li>", escape_html(&m.text), small_button(&format!("unhighlight:{}", m.created), "Remove")))
        .collect();
    let kept = if kept.is_empty() { String::new() } else { format!("<h2>Your highlights</h2><ul>{kept}</ul>") };
    page_shell(
        &article.title,
        &format!(
            r#"<p class="quiet">{byline}, {length}</p><h1>{title}</h1>
<div class="actions"><button data-send-selection="highlight:">Highlight selected words</button>{close}</div>
<div data-nav-all>{body}</div>{kept}"#,
            byline = byline.join(", "),
            length = format_args!("{minutes} minute{} to read", if minutes == 1 { "" } else { "s" }),
            title = escape_html(&article.title),
            close = button("reader", "Show the original page"),
            body = apply_highlights(&article.html, marks),
        ),
    )
}
