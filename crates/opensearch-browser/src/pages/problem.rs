//! Shown under a website's address when the website itself cannot be.

use crate::search_page::{escape_html, page_shell};

pub fn unreachable(url: &str, host: &str, port: u16, reason: &str) -> String {
    let insecure = match url.strip_prefix("https://") {
        Some(rest) if port == 443 => format!(
            r#"<h2>If this is an old website</h2>
<p>It may have no secure connection. Without one, anyone on the network can read or change what you see and send.</p>
<div class="actions"><button data-send="open_insecure:http://{}">Open without a secure connection</button></div>"#,
            escape_html(rest)
        ),
        _ => String::new(),
    };
    page_shell(
        "Page not opened",
        &format!(
            r#"<h1>{host} did not answer</h1>
<p>The address may be mistyped, the website may be down, or you may not be connected to the internet.</p>
<div class="actions"><button class="primary" data-send="reload">Try again</button></div>
{insecure}
<details><summary>What went wrong</summary><p>{reason}</p></details>"#,
            host = escape_html(host),
            reason = escape_html(reason),
        ),
    )
}

pub fn not_secure(url: &str, host: &str) -> String {
    page_shell(
        "Not secure",
        &format!(
            r#"<h1>{host} has no secure connection</h1>
<p>Anyone on the network can read or change what you see and send there. Don't type passwords or anything private.</p>
<div class="actions"><button class="primary" data-send="back">Go back</button><button data-send="open_insecure:{url}">Open anyway</button></div>"#,
            host = escape_html(host),
            url = escape_html(url),
        ),
    )
}
