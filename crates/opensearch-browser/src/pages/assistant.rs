//! The assistant's page: the task to give it, and what it did.

use super::{button, input, note};
use crate::features::Assistant;
use crate::search_page::{escape_html, page_shell};

pub(crate) fn assistant(assistant: Option<&Assistant>, model: &str, notice: Option<&str>) -> String {
    let report = assistant
        .map(|a| {
            let steps: String = a.steps.iter().map(|s| format!("<li>{}</li>", escape_html(s))).collect();
            let steps = if steps.is_empty() { String::new() } else { format!("<h2>What it did</h2><ol>{steps}</ol>") };
            let state = match &a.outcome {
                Some(outcome) => format!("<p>{}</p>", escape_html(outcome)),
                None => format!(r#"<p role="status">Working…</p><div class="actions">{}</div>"#, button("assist_stop", "Stop")),
            };
            format!("<h2>{}</h2>{state}{steps}", escape_html(&a.task))
        })
        .unwrap_or_default();
    let form = if model.is_empty() {
        format!(
            r#"<p>The assistant needs a model that runs on this computer.</p><div class="actions">{}</div>"#,
            button("model_look", "Set up a local model")
        )
    } else {
        format!(
            r#"<form data-send-all="assist:">{}{}<div class="actions"><button>Start</button></div></form>"#,
            input("task", "What should it do?", "", "Find the opening hours of the Dover museum"),
            input("start", "Website to start on, if you know it", "", "example.com"),
        )
    };
    page_shell(
        "Assistant",
        &format!(
            r#"<h1>Assistant</h1>{}<p>Give it a small task, and it opens and reads websites for you. It stops and asks before it signs in, sends, buys, deletes or goes to a website it has not been to, and it never types passwords or card numbers.</p><p class="quiet">It judges a button by its label, and a dishonest website can mislabel one. Do not leave it alone on a website where you are signed in.</p>{form}{report}"#,
            note(notice)
        ),
    )
}
