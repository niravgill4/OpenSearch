//! A receipt as text, JSON or CSV.

use super::{Contact, Receipt};
use crate::text::clean;
use crate::Route;

const CSV_HEADER: &str = "host,company,category,party,requests,allowed,blocked,failed,bytes_up,bytes_down,routes,reasons";

impl Receipt {
    pub fn to_text(&self) -> String {
        let subject = match self.pages.as_slice() {
            [] => "this tab".to_string(),
            [one] => one.clone(),
            [first, rest @ ..] => format!("{first} and {} other sites", rest.len()),
        };
        let mut out = format!("Privacy receipt for {subject}\n");
        if self.contacts.is_empty() {
            out.push_str("Nothing was contacted.\n");
            return out;
        }
        out.push_str(&format!(
            "{} requests to {} hosts: {} blocked, {} failed. Sent {} bytes, received {} bytes. Route: {}.\n\n",
            self.requests,
            self.contacts.len(),
            self.blocked,
            self.failed,
            self.bytes_up,
            self.bytes_down,
            route_words(&self.routes),
        ));
        for contact in &self.contacts {
            out.push_str(&format!("- {}\n", clean(&contact.summary, 2_000)));
        }
        out
    }

    pub fn to_json(&self) -> String {
        // Strings and numbers only, so serialisation cannot fail.
        serde_json::to_string_pretty(self).unwrap_or_default()
    }

    pub fn to_csv(&self) -> String {
        let mut out = format!("{CSV_HEADER}\n");
        for contact in &self.contacts {
            let cells: Vec<String> = row(contact).iter().map(|c| cell(c)).collect();
            out.push_str(&cells.join(","));
            out.push('\n');
        }
        out
    }
}

fn route_words(routes: &[Route]) -> String {
    routes
        .iter()
        .map(|r| r.words())
        .collect::<Vec<_>>()
        .join(" and ")
}

fn row(c: &Contact) -> [String; 12] {
    [
        c.host.clone(),
        c.company.clone().unwrap_or_default(),
        c.category
            .map(|k| k.words().to_string())
            .unwrap_or_default(),
        if c.first_party { "first" } else { "third" }.to_string(),
        c.requests.to_string(),
        c.allowed.to_string(),
        c.blocked.to_string(),
        c.failed.to_string(),
        c.bytes_up.to_string(),
        c.bytes_down.to_string(),
        route_words(&c.routes),
        c.reasons.join("; "),
    ]
}

/// Quoted, and prefixed with an apostrophe where a spreadsheet would read a formula.
fn cell(value: &str) -> String {
    let value = clean(value, 2_000);
    let guard = if value.starts_with(['=', '+', '-', '@', '＝', '＋', '－', '＠']) {
        "'"
    } else {
        ""
    };
    format!("\"{guard}{}\"", value.replace('"', "\"\""))
}
