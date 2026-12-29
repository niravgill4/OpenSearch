//! Choosing a mix network.

use std::collections::HashSet;

use opensearch_mixnet::{Directory, MixError};

use super::{button, date, input, note};
use crate::search_page::{escape_html, page_shell};

/// `list` is the list of relays in use, if one was chosen.
pub fn mixnet(message: Option<&str>, list: Option<Result<Directory, MixError>>) -> String {
    let now_used = match list {
        None => "<p>No mix network is set up. OpenSearch does not run one itself.</p>".to_string(),
        Some(list) => {
            let about = match list {
                Ok(list) => {
                    let people: HashSet<String> = list.relays.iter().map(|r| r.operator.trim().to_lowercase()).collect();
                    format!(
                        "<p>{} has {} relays run by {} people or groups. The list is valid until {}.</p>",
                        escape_html(&list.name),
                        list.relays.len(),
                        people.len(),
                        date(list.expires),
                    )
                }
                Err(e) => format!("<p>The mix network you chose cannot be used now: {e}.</p>"),
            };
            format!(r#"{about}<div class="actions">{}{}</div>"#, button("mixnet_renew", "Renew the list"), button("mixnet_forget", "Stop using it"))
        }
    };
    page_shell(
        "Mixnet",
        &format!(
            r#"<h1>Mixnet</h1>{}
<p>A mix network sends your pages through three relays run by different people. Each knows only its neighbours, and holds everything for a random moment. Your computer sends and receives at a steady rate while a page is open, so that someone who watches your line cannot see when you do something.</p>
<p>It is slow, and uses about 1 GB an hour for each website that is open. It protects only as well as its relays are independent, and as many people use it.</p>
{now_used}
<h2>Choose a network</h2>
<form data-send-all="mixnet_use:">{}{}<div class="actions"><button>Use it</button></div></form>
<p class="quiet">You need the address or file of its list of relays, and the key of whoever signs the list. Anyone can run a network with the opensearch-relay program that comes with OpenSearch’s source code.</p>"#,
            note(message),
            input("list", "List of relays", "", "https://example.org/relays.json"),
            input("publisher", "Key of its publisher", "", ""),
        ),
    )
}
