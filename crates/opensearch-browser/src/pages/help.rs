//! Answers from the library, help with one page, comparisons, and the choice of a local model.

use opensearch_assist::model::ModelChoice;
use opensearch_assist::tasks::{ComparisonTable, Source, Support};

use super::{button, field_form, link, note, size, small_button};
use crate::features::{Found, Help, Kind, Models};
use crate::search_page::{escape_html, page_shell};

/// Says what does the work, and offers the other way.
fn helper(model: &str) -> String {
    if model.is_empty() {
        format!(
            r#"<p class="quiet">Without a local model, OpenSearch quotes the pages word for word. {}</p>"#,
            small_button("model_look", "Set up a local model")
        )
    } else {
        format!(
            r#"<p class="quiet">Uses {} on this computer. {}</p>"#,
            escape_html(model),
            small_button("model_look", "Change")
        )
    }
}

fn paragraphs(text: &str) -> String {
    text.split('\n').filter(|p| !p.trim().is_empty()).map(|p| format!("<p>{}</p>", escape_html(p))).collect()
}

fn mark(source: usize) -> String {
    format!(" [{}]", source + 1)
}

fn table(table: &ComparisonTable) -> String {
    if table.rows.is_empty() {
        return "<p>These pages do not state anything that can be compared.</p>".to_string();
    }
    let heads: String = table.sources.iter().map(|s| format!("<th>{}</th>", link(&s.url, &s.title))).collect();
    let rows: String = table
        .rows
        .iter()
        .map(|row| {
            let cells: String = (0..table.sources.len())
                .map(|at| match (row.found_in.contains(&at), row.unsupported.contains(&at)) {
                    (true, _) => "<td>Yes</td>",
                    (_, true) => "<td>Not found on the page</td>",
                    _ => "<td></td>",
                })
                .collect();
            format!("<tr><td>{}</td>{cells}</tr>", escape_html(&row.claim))
        })
        .collect();
    format!("<table><tr><th>Stated</th>{heads}</tr>{rows}</table>")
}

fn found(help: &Help) -> String {
    let body = match &help.found {
        Found::Nothing => String::new(),
        Found::Working(text) => format!(
            r#"<p role="status">Working…</p>{}<div class="actions">{}</div>"#,
            paragraphs(text),
            button("help_stop", "Stop")
        ),
        Found::Failed(why) => note(Some(why)),
        Found::Text(text) => paragraphs(text),
        Found::Points(points) => {
            let points: String = points.iter().map(|p| format!("<li>{}</li>", escape_html(p))).collect();
            format!("<p>The sentences that say the most, word for word:</p><ul>{points}</ul>")
        }
        Found::Quotes(quotes) if quotes.is_empty() => {
            "<p>Nothing in your library answers this.</p>".to_string()
        }
        Found::Quotes(quotes) => quotes
            .iter()
            .map(|q| format!("<p>“{}”{}</p>", escape_html(&q.sentence), mark(q.source)))
            .collect(),
        Found::Answer(answer) => {
            let doubtful = answer.sentences.iter().any(|s| s.support != Support::Supported);
            let sentences: String = answer
                .sentences
                .iter()
                .map(|s| {
                    let marks: String = s.citations.iter().map(|c| mark(*c)).collect();
                    let doubt = if s.support == Support::Supported { "" } else { " (not found in your pages)" };
                    format!("<p>{}{marks}{doubt}</p>", escape_html(&s.text))
                })
                .collect();
            let warning = if doubtful { "Parts of this answer are not in your pages. " } else { "" };
            format!(r#"{sentences}<p class="quiet">{warning}A model can be wrong, so check the pages below.</p>"#)
        }
        Found::Table(found) => table(found),
    };
    format!("{}{body}", note(help.note.as_deref().map(|n| format!("The model did not answer: {n} The pages are quoted instead.")).as_deref()))
}

fn sources(sources: &[Source]) -> String {
    if sources.is_empty() {
        return String::new();
    }
    let list: String = sources.iter().map(|s| format!("<li>{}</li>", link(&s.url, &s.title))).collect();
    format!("<h2>Pages used</h2><ol>{list}</ol>")
}

pub(crate) fn ask(question: &str, help: Option<&Help>, pages: usize, model: &str) -> String {
    let form = field_form("ask", "Your question", question, "What did that article say about sleep?", "Ask");
    let body = match help {
        Some(help) if matches!(help.found, Found::Working(_)) => found(help),
        Some(help) => format!("{}{}", found(help), sources(&help.sources)),
        None if pages == 0 => {
            "<p>Your library is empty, so there is nothing to answer from. Save a page or add a folder first.</p>".to_string()
        }
        None => String::new(),
    };
    page_shell(
        "Ask your library",
        &format!(
            "<h1>Ask your library</h1><p>Answers come only from pages and files you have saved, and nothing leaves this computer.</p>{form}{}{body}",
            helper(model)
        ),
    )
}

/// Help with the website behind this page.
pub(crate) fn page(help: &Help, model: &str) -> String {
    let title = help.sources.first().map(|s| s.title.as_str()).unwrap_or_default();
    let language = match &help.kind {
        Kind::Translate(language) => language.as_str(),
        _ => "",
    };
    let done = match (&help.kind, &help.found) {
        (_, Found::Nothing) => "",
        (Kind::Explain, _) => "<h2>In simpler words</h2>",
        (Kind::Translate(_), _) => "<h2>Translation</h2>",
        _ => "<h2>Summary</h2>",
    };
    page_shell(
        "Help with this page",
        &format!(
            r#"<h1>{}</h1><div class="actions">{}{}{}</div>{}{}{done}{}"#,
            escape_html(title),
            button("help:summarise", "Summarise"),
            button("help:explain", "Explain in simpler words"),
            button("leave_view", "Back to the page"),
            field_form("help:translate", "Translate into", language, "French", "Translate"),
            helper(model),
            found(help),
        ),
    )
}

pub(crate) fn compare(help: Option<&Help>, model: &str) -> String {
    let body = match help {
        None => "<p>Open at least two websites in tabs, then choose Compare open tabs from the This page menu.</p>".to_string(),
        Some(help) => {
            let details = &help.details;
            let stated = if details.rows.is_empty() {
                String::new()
            } else {
                let heads: String = details.columns.iter().map(|c| format!("<th>{}</th>", link(&c.url, &c.title))).collect();
                let rows: String = details
                    .rows
                    .iter()
                    .map(|row| {
                        let cells: String = row
                            .values
                            .iter()
                            .map(|v| format!("<td>{}</td>", escape_html(v.as_deref().unwrap_or_default())))
                            .collect();
                        format!("<tr><td>{}</td>{cells}</tr>", escape_html(&row.name))
                    })
                    .collect();
                format!("<table><tr><th></th>{heads}</tr>{rows}</table><h2>In their text</h2>")
            };
            format!("{stated}{}{}", found(help), helper(model))
        }
    };
    page_shell("Compare tabs", &format!("<h1>Compare tabs</h1>{body}"))
}

pub(crate) fn models(models: &Models, choices: &[ModelChoice], ram: Option<u64>, chosen: &str, notice: Option<&str>) -> String {
    let installed = match models {
        Models::Unknown => format!(r#"<div class="actions">{}</div>"#, button("model_look", "Look for models on this computer")),
        Models::NotRunning => format!(
            r#"<p>Ollama, the free program that runs models on your own computer, is not running. Install it from {}, start it, then look again.</p><div class="actions">{}</div>"#,
            link("https://ollama.com/download", "ollama.com"),
            button("model_look", "Look again"),
        ),
        Models::Installed(list) if list.is_empty() => format!(
            r#"<p>Ollama is running but has no model yet.</p><div class="actions">{}</div>"#,
            button("model_look", "Look again")
        ),
        Models::Installed(list) => {
            let rows: String = list
                .iter()
                .map(|m| {
                    let choice = if m.name == chosen { "In use".to_string() } else { small_button(&format!("model_use:{}", m.name), "Use") };
                    format!("<tr><td>{}</td><td>{}</td><td>{choice}</td></tr>", escape_html(&m.name), size(m.size_bytes))
                })
                .collect();
            format!("<table><tr><th>Model</th><th>Size</th><th></th></tr>{rows}</table>")
        }
    };
    let memory = ram.map(|r| format!(" This computer has {} of memory.", size(r))).unwrap_or_default();
    let suggested: String = choices
        .iter()
        .map(|c| {
            format!(
                "<tr><td>{}</td><td>{}</td><td>ollama pull {}</td></tr>",
                escape_html(c.words),
                size(c.download_bytes),
                escape_html(c.name)
            )
        })
        .collect();
    let suggested = if suggested.is_empty() {
        "<p>It is probably too little for a useful model.</p>".to_string()
    } else {
        format!("<table><tr><th>Model</th><th>Download</th><th>Type this in a terminal</th></tr>{suggested}</table>")
    };
    let stop = if chosen.is_empty() { String::new() } else { format!(r#"<div class="actions">{}</div>"#, button("model_use:", "Stop using a model")) };
    page_shell(
        "Local model",
        &format!(
            "<h1>Local model</h1>{}<p>A model writes answers, explanations and translations, and runs the assistant. It works on this computer, and your pages are never sent anywhere.</p>{installed}{stop}<h2>Models that fit</h2><p>{}</p>{suggested}",
            note(notice),
            memory.trim(),
        ),
    )
}
