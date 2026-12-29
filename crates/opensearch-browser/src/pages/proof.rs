//! What was sent, to whom, and what a website tried.

use opensearch_guard::receipt::Receipt;
use opensearch_guard::report::{Grade, ReportCard};

use super::{button, note, size};
use crate::search_page::{count, escape_html, page_shell};

fn contacts(receipt: &Receipt) -> String {
    let rows: String = receipt
        .contacts
        .iter()
        .map(|c| {
            let who = match &c.company {
                Some(company) => format!("{}<br><span class=\"quiet\">{}</span>", escape_html(&c.host), escape_html(company)),
                None => escape_html(&c.host),
            };
            let result = if c.allowed == 0 && c.blocked > 0 {
                "Blocked".to_string()
            } else if c.allowed == 0 {
                "Did not answer".to_string()
            } else {
                let routes: Vec<&str> = c.routes.iter().map(|r| r.words()).collect();
                let moved = if c.bytes_up + c.bytes_down == 0 {
                    "Connected, and still open".to_string()
                } else {
                    format!("Sent {}, received {}", size(c.bytes_up), size(c.bytes_down))
                };
                format!("{moved}<br><span class=\"quiet\">{}</span>", routes.join(", "))
            };
            format!("<tr><td>{who}</td><td>{}</td><td>{result}</td></tr>", c.requests)
        })
        .collect();
    format!("<table><thead><tr><th>Computer contacted</th><th>Connections</th><th>Result</th></tr></thead><tbody>{rows}</tbody></table>")
}

pub fn receipt(site: Option<&str>, receipt: &Receipt, notice: Option<&str>) -> String {
    let title = match site {
        Some(site) => format!("What {} contacted", escape_html(site)),
        None => "Every connection made".to_string(),
    };
    let body = if receipt.contacts.is_empty() {
        "<p>Nothing has been contacted since OpenSearch started.</p>".to_string()
    } else {
        format!(
            "<p>{} to {}, of which {} blocked. {} sent and {} received.</p>{}",
            count(receipt.requests as usize, "connection", "connections"),
            count(receipt.contacts.len(), "computer", "computers"),
            receipt.blocked,
            size(receipt.bytes_up),
            size(receipt.bytes_down),
            contacts(receipt)
        )
    };
    page_shell(
        "Privacy receipt",
        &format!(
            r#"<h1>{title}</h1>
{note}{body}
<div class="actions">{text}{csv}{clear}</div>
<h2>What this covers</h2>
<p>Every connection made through OpenSearch’s own proxy, which all its pages and searches use, since it started. Ads stopped before a connection was needed are not counted. Amounts are added when a connection closes. Connections made by Tor to its own network are not listed. This list is kept in memory and is gone when you close OpenSearch.</p>"#,
            note = note(notice),
            text = button("receipt_save:text", "Save as text"),
            csv = button("receipt_save:csv", "Save as a spreadsheet"),
            clear = button("receipt_clear", "Clear"),
        ),
    )
}

pub fn report(card: &ReportCard, receipt: &Receipt) -> String {
    let words = match card.grade {
        Grade::A => "Asks for little",
        Grade::B => "Some tracking",
        Grade::C => "A fair amount of tracking",
        Grade::D => "A lot of tracking",
        Grade::F => "Very heavy tracking",
    };
    let findings: String = card
        .findings
        .iter()
        .map(|f| format!("<dt>{}</dt><dd>{}</dd>", escape_html(&f.title), escape_html(&f.detail)))
        .collect();
    let findings = if findings.is_empty() {
        "<p>Nothing of note was seen.</p>".to_string()
    } else {
        format!("<dl>{findings}</dl>")
    };
    page_shell(
        "Site report",
        &format!(
            r#"<h1>{site}: {words}</h1>
<p>Grade {grade:?}, {score} out of 100, from what the site did in this visit. Trackers that were blocked still count against it.</p>
<div class="actions">{close}</div>
{findings}
<h2>Computers it contacted</h2>{contacts}
<p class="quiet">A website can hide some of what it does from this report, so a good grade is not a guarantee.</p>"#,
            site = escape_html(&card.site),
            grade = card.grade,
            score = card.score,
            close = button("leave_view", "Back to the page"),
            contacts = contacts(receipt),
        ),
    )
}
