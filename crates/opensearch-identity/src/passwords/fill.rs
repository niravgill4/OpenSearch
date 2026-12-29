//! The script that fills a login form. Values travel as one JSON literal, which
//! is also a JavaScript literal, so no value can turn into code.

use zeroize::Zeroizing;

use super::{match_rank, secure_page, Login};
use crate::site::Site;

const SCRIPT: &str = include_str!("fill.js");
const DO_NOTHING: &str = "false";

fn script(origin: &str, login: &Login) -> String {
    let data = serde_json::json!({
        "origin": origin,
        "username": login.username,
        "password": login.password.expose(),
    });
    // `<` would matter inside a <script> element, U+2028/9 in old engines.
    let literal = Zeroizing::new(
        data.to_string()
            .replace('<', "\\u003c")
            .replace('\u{2028}', "\\u2028")
            .replace('\u{2029}', "\\u2029"),
    );
    format!("{}({});", SCRIPT.trim_end(), literal.as_str())
}

/// JavaScript that fills the visible login form, only on the https origin of
/// `login.site`. It evaluates to `true` if it filled a password. The result
/// contains the password.
pub fn fill_script(login: &Login) -> String {
    match Site::parse(&login.site) {
        Some(site) => script(&site.https_origin(), login),
        None => DO_NOTHING.to_owned(),
    }
}

/// Like [`fill_script`] for a page that matches the login by registrable domain,
/// such as `accounts.example.com` for `example.com`. The script is pinned to
/// that page's origin. `None` if the login must not be filled there.
pub fn fill_script_for(login: &Login, page_url: &str) -> Option<String> {
    let page = secure_page(page_url)?;
    match_rank(&Site::parse(&login.site)?, &page)?;
    Some(script(&page.origin(), login))
}
