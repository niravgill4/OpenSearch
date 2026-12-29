//! What masked windows are, and opening one.

use super::{field_form, link, note};
use crate::search_page::page_shell;

pub fn masked(message: Option<&str>, firefox: bool, open: usize) -> String {
    let start = if firefox {
        let open = match open {
            0 => String::new(),
            1 => "<p>One is open.</p>".to_string(),
            n => format!("<p>{n} are open.</p>"),
        };
        format!("{open}{}", field_form("masked_open", "Website", "", "example.com", "Open"))
    } else {
        format!(
            "<p>They need Firefox on this computer. Get it from {}, then come back here. You don’t have to make it your browser.</p>",
            link("https://www.firefox.com/", "firefox.com"),
        )
    };
    page_shell(
        "Masked windows",
        &format!(
            r#"<h1>Masked windows</h1>{}
<p>Websites can recognise a computer by its time zone, fonts, screen and graphics card. In a masked window they are told the same as everyone else who uses one. The engine itself does this, so a website cannot look behind it.</p>
{start}
<p>The window uses the same connection as the tab you open it from. It has no access to your vault, and forgets everything when you close it. Some websites look different or ask you to prove that you are human.</p>
<p class="quiet">It is Firefox with settings of our own, separate from your own Firefox and its profile. Firefox still asks Mozilla for its security lists, such as revoked certificates, and for a new version of itself, over the same connection. Everything open in one window can be connected by the websites in it, so use a new window for each purpose.</p>"#,
            note(message),
        ),
    )
}
