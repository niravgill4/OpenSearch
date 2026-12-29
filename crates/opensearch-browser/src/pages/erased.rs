//! What was erased, and whether each part is really gone.

use std::path::PathBuf;

use crate::search_page::{escape_html, page_shell};

pub fn erased(left_behind: &[PathBuf]) -> String {
    let checks = [
        "The vault’s keys were overwritten and its file was deleted",
        "The key that tied the vault to this computer was destroyed",
        "Your library and history were cleared from memory",
        "Cookies and data kept by websites were deleted",
    ];
    let result = if left_behind.is_empty() {
        let rows: String = checks.iter().map(|c| format!("<li>{c}.</li>")).collect();
        format!("<p>Each file was looked for again afterwards, and none is left.</p><ul>{rows}</ul>")
    } else {
        let rows: String = left_behind
            .iter()
            .map(|path| format!("<li><code>{}</code></li>", escape_html(&path.to_string_lossy())))
            .collect();
        format!(
            r#"<p class="note">These could not be deleted because something is using them. Close OpenSearch and delete them yourself.</p><ul>{rows}</ul>"#
        )
    };
    let title = if left_behind.is_empty() { "Everything is erased" } else { "Some files are left" };
    page_shell(
        title,
        &format!(
            r#"<h1>{title}</h1>
{result}
<h2>What this does not cover</h2>
<p>Copies you made of the vault, such as a backup, are not touched. They still open with their passphrase only on a computer that has the key, and this one no longer does. A recovery kit you printed can still open such a copy.</p>
<div class="actions"><button class="primary" data-send="home">Start again</button></div>"#
        ),
    )
}
