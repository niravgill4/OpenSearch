//! The browser's own pages beyond search, the vault and the library. Each function returns a
//! whole page made with `page_shell`, and its buttons send the commands `app.rs` and
//! `features/` handle.

pub mod accounts;
pub mod addons;
pub mod assistant;
pub mod bring;
pub mod checks;
pub mod devices;
pub mod erased;
pub mod help;
pub mod maps;
pub mod memory;
pub mod offline;
pub mod organise;
pub mod preferences;
pub mod problem;
pub mod proof;
pub mod age;
pub mod masked;
pub mod mixnet;
pub mod voice;

use crate::search_page::escape_html;

fn note(message: Option<&str>) -> String {
    message
        .map(|m| format!(r#"<p class="note" role="status">{}</p>"#, escape_html(m)))
        .unwrap_or_default()
}

fn link(url: &str, title: &str) -> String {
    let title = if title.is_empty() { url } else { title };
    format!(r#"<a href="{}" data-nav>{}</a>"#, escape_html(url), escape_html(title))
}

fn button(command: &str, label: &str) -> String {
    format!(r#"<button data-send="{}">{}</button>"#, escape_html(command), escape_html(label))
}

/// A quiet button inside a line of text or a table.
fn small_button(command: &str, label: &str) -> String {
    format!(r#"<button class="link" data-send="{}">{}</button>"#, escape_html(command), escape_html(label))
}

/// A checkbox that sends `command:on` or `command:off` as soon as it is changed.
fn switch(command: &str, on: bool, label: &str) -> String {
    let checked = if on { " checked" } else { "" };
    format!(r#"<label><input type="checkbox" data-send="{command}"{checked}>{}</label>"#, escape_html(label))
}

/// A form with one field and its button.
fn field_form(command: &str, label: &str, value: &str, hint: &str, action: &str) -> String {
    format!(
        r#"<form data-send="{command}:"><label for="{command}">{}</label>
<div class="row"><input id="{command}" value="{}" placeholder="{}" spellcheck="false" autocomplete="off"><button>{}</button></div></form>"#,
        escape_html(label),
        escape_html(value),
        escape_html(hint),
        escape_html(action),
    )
}

/// A labelled field of a form sent with `data-send-all`.
fn input(name: &str, label: &str, value: &str, hint: &str) -> String {
    format!(
        r#"<label for="{name}">{}</label><input id="{name}" name="{name}" value="{}" placeholder="{}" spellcheck="false" autocomplete="off">"#,
        escape_html(label),
        escape_html(value),
        escape_html(hint),
    )
}

/// A form for the location of a file, with a button to look for it where the system has one.
fn file_form(command: &str, label: &str, action: &str) -> String {
    let choose = if cfg!(windows) { button(&format!("choose_file:{command}"), "Choose a file…") } else { String::new() };
    let hint = if cfg!(windows) { "C:\\Users\\you\\Downloads\\file" } else { "/home/you/Downloads/file" };
    format!("{}{choose}", field_form(command, label, "", hint, action))
}

/// Shown where something is kept only until the browser closes.
fn not_kept(kept: bool) -> &'static str {
    if kept {
        ""
    } else {
        r#"<p class="note">This is lost when you close OpenSearch, because your vault is not open. <button class="link" data-send="open_vault">Open your vault to keep it</button></p>"#
    }
}

/// How long ago `time` was, or its date.
fn when(now: u64, time: u64) -> String {
    let ago = now.saturating_sub(time);
    let counted = |n: u64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match ago {
        0..60 => "just now".to_string(),
        60..3600 => counted(ago / 60, "minute"),
        3600..86_400 => counted(ago / 3600, "hour"),
        86_400..604_800 => counted(ago / 86_400, "day"),
        _ => date(time),
    }
}

/// `29 December 2026`, in UTC.
fn date(time: u64) -> String {
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    let (day, month, year) = day_month_year(time);
    format!("{day} {} {year}", MONTHS[month as usize - 1])
}

/// The date in UTC, with January as 1.
pub(crate) fn day_month_year(time: u64) -> (u64, u64, u64) {
    // Days are counted from 1 March 0000, so that a leap day ends its year.
    let days = time / 86_400 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era = (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month + 2) / 5 + 1;
    let year = era * 400 + year_of_era + u64::from(month >= 10);
    (day, (month + 2) % 12 + 1, year)
}

/// `412 bytes`, `3.4 MB`.
pub(crate) fn size(bytes: u64) -> String {
    match bytes {
        0..1000 => format!("{bytes} bytes"),
        1000..1_000_000 => format!("{} KB", bytes / 1000),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_and_sizes_are_words() {
        assert_eq!(date(0), "1 January 1970");
        assert_eq!(date(951_782_400), "29 February 2000");
        assert_eq!(date(1_798_502_400), "29 December 2026");
        assert_eq!(when(1000, 990), "just now");
        assert_eq!(when(4000, 340), "1 hour ago");
        assert_eq!(when(900_000, 700_000), "2 days ago");
        assert_eq!((size(412), size(3_400_000)), ("412 bytes".into(), "3.4 MB".into()));
    }
}
