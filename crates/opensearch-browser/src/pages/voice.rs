//! What can be said to the browser.

use super::{button, note};
use crate::search_page::page_shell;

pub fn voice(message: Option<&str>) -> String {
    let rows: String = [
        ("Search for tide tables", "Searches"),
        ("Open example dot com", "Opens a website"),
        ("Go back, go forward", "Moves between pages"),
        ("New tab, close tab", "Opens or closes a tab"),
        ("Scroll down, scroll to the top", "Moves the page"),
        ("Read this page, stop", "Reads aloud, or stops"),
        ("Save this page, bookmark this page", "Keeps it"),
    ]
    .iter()
    .map(|(say, does)| format!("<tr><td>{say}</td><td>{does}</td></tr>"))
    .collect();
    let setup = if cfg!(windows) { button("voice_setup", "Open Windows’ speech settings") } else { String::new() };
    page_shell(
        "Spoken commands",
        &format!(
            r#"<h1>Spoken commands</h1>{}
<p>Choose the button or press Ctrl+Shift+S, then say one command in English. OpenSearch listens until it has heard it, for ten seconds at most, and never by itself.</p>
<div class="actions">{}{setup}</div>
<table><thead><tr><th>Say</th><th>What happens</th></tr></thead><tbody>{rows}</tbody></table>
<p class="quiet">The speech recognition that is part of Windows does this on your computer. What you say is not sent anywhere or kept.</p>"#,
            note(message),
            button("voice", "Speak a command"),
        ),
    )
}
