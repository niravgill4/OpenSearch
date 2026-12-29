//! The leak check and downloads.

use super::{button, field_form, note};
use crate::features::{Check, Download};
use crate::search_page::{escape_html, page_shell};

pub fn leaks(checks: &[Check], notice: Option<&str>) -> String {
    let rows: String = checks
        .iter()
        .map(|c| {
            let result = match c.passed {
                Some(true) => "Yes",
                Some(false) => "No: this is a leak",
                None => "",
            };
            format!("<tr><td>{}</td><td>{result}</td><td>{}</td></tr>", c.what, escape_html(&c.detail))
        })
        .collect();
    let rows = if rows.is_empty() {
        String::new()
    } else {
        format!("<table><thead><tr><th>Check</th><th>Result</th><th>What was seen</th></tr></thead><tbody>{rows}</tbody></table>")
    };
    page_shell(
        "Leak check",
        &format!(
            r#"<h1>Leak check</h1><p>Tries on this computer what OpenSearch promises. It contacts Cloudflare and the Tor Project to see which address they see.</p>{}
<div class="actions"><button class="primary" data-send="leak_check">Check now</button>{}</div>{rows}"#,
            note(notice),
            button("go:opensearch://receipt", "See every connection made"),
        ),
    )
}

pub fn downloads(list: &[Download], notice: Option<&str>) -> String {
    let rows: String = list
        .iter()
        .map(|d| {
            let sum = match (&d.sha256, d.failed) {
                (Some(sum), _) => format!("<code>{sum}</code>"),
                (None, true) => "The download failed".to_string(),
                (None, false) => "Working it out…".to_string(),
            };
            format!(
                "<li>{}<br><span class=\"quiet\">{} from {}</span><br>{sum}</li>",
                escape_html(&d.name),
                escape_html(&d.path),
                escape_html(&d.from)
            )
        })
        .collect();
    let rows = if rows.is_empty() { "<p>Nothing has been downloaded since OpenSearch started.</p>".to_string() } else { format!("<ul>{rows}</ul>") };
    page_shell(
        "Downloads",
        &format!(
            r#"<h1>Downloads</h1>{}{rows}<h2>Check a download</h2><p>Many publishers print a SHA-256 checksum next to a download. Paste it here to see whether you got the right file.</p>{}"#,
            note(notice),
            field_form("download_compare", "Checksum from the website", "", "", "Compare"),
        ),
    )
}
