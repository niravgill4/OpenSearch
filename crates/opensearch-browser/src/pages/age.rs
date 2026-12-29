//! Proofs of age in the vault, and getting more.

use opensearch_identity::age::{AgeStore, Offer};

use super::{button, date, field_form, input, note};
use crate::search_page::{escape_html, page_shell};
use crate::tabs::host_of;

pub fn age(message: Option<&str>, open: bool, store: &AgeStore, offer: Option<&Offer>, now: u64) -> String {
    let have = match store.usable(now) {
        _ if !open => "<p>Your vault is locked. Proofs of age are kept there.</p>".to_string(),
        0 => "<p>You have no proofs of age.</p>".to_string(),
        left => format!(
            r#"<p>You have {left} proofs from {}. The last one expires on {}.</p><div class="actions"><button data-send="age_delete" data-ask="Delete all your proofs of age?">Delete them</button></div>"#,
            escape_html(&store.issuer),
            date(store.proofs.iter().map(|p| p.valid_until).max().unwrap_or_default()),
        ),
    };
    let get = match offer {
        Some(offer) => {
            let pin = if offer.needs_pin { input("pin", "Code from the issuer", "", "") } else { String::new() };
            format!(
                r#"<p>{} offers proofs of your age.</p><form data-send-all="age_get:">{pin}<div class="actions"><button>Get them</button>{}</div></form>"#,
                escape_html(&host_of(&offer.issuer).unwrap_or_default()),
                r#"<button type="button" data-send="age_drop">No, thanks</button>"#,
            )
        }
        None => field_form("age_offer", "Link from an issuer", "", "openid-credential-offer://…", "Read the offer"),
    };
    page_shell(
        "Proof of age",
        &format!(
            r#"<h1>Proof of age</h1>{}
<p>A website can ask for proof that you are old enough. OpenSearch asks you first, and then sends a signed statement that says only that. Your name, birthday and papers are not in it.</p>
{have}
<h2>Get proofs</h2>
<p>They come from an issuer that knows your age, such as a government or a bank, which must support the European Union’s age verification standard and accept this browser. Few do so far.</p>
{get}
<p class="quiet">Each proof is used once, so websites cannot use it to recognise you. The issuer could still tell where you used one if a website showed it to them.</p>"#,
            note(message),
        ),
    )
}
