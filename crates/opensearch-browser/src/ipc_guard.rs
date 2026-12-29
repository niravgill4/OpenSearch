//! Keeps websites from commanding the browser. A WebView hands every page the same
//! `window.ipc.postMessage`, so only messages carrying this run's secret are obeyed, and only the
//! browser's own pages are given the secret.

use rand::RngCore;

/// A new secret for one run of the browser.
pub fn new_token() -> String {
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Gives one of the browser's own pages `osSend(message)`. Never call this on a website's HTML.
pub fn seal_page(html: &str, token: &str) -> String {
    let script =
        format!("<script>window.osSend=(t=>m=>window.ipc.postMessage(t+m))('{token}');</script>");
    match html.find("<head>") {
        Some(at) => {
            let (head, rest) = html.split_at(at + "<head>".len());
            format!("{head}{script}{rest}")
        }
        None => format!("{script}{html}"),
    }
}

/// The command in `message`, if the browser's own page sent it.
pub fn open_message<'a>(message: &'a str, token: &str) -> Option<&'a str> {
    message.strip_prefix(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_page_holding_the_secret_is_obeyed() {
        let token = new_token();
        assert_eq!(token.len(), 32);
        assert_ne!(token, new_token());
        assert_eq!(open_message(&format!("{token}vault_wipe"), &token), Some("vault_wipe"));
        assert_eq!(open_message("vault_wipe", &token), None);
        assert_eq!(open_message(&format!("{}vault_wipe", new_token()), &token), None);
        let page = seal_page("<html><head><title>t</title></head></html>", &token);
        assert!(page.starts_with("<html><head><script>window.osSend="));
        assert!(page.contains(&token));
    }
}
