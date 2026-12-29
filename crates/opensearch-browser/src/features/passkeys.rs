//! Passkeys from the vault, for the websites that ask for them.

use std::time::Duration;

use opensearch_identity::passkeys::{answer_script, create, Answer, Asked, Kind, Moment, Refusal, Request};

use crate::app::{now, OpenSearchApp};
use crate::chrome_ui::Prompt;
use crate::webviews::Pane;

/// How long opening the vault counts as proof of who is there.
const FRESH: Duration = Duration::from_secs(15 * 60);
const MOST_CHOICES: usize = 4;

/// A website's request for a passkey, waiting for the user.
pub(crate) struct PasskeyAsk {
    pub tab: u64,
    pub visit: u64,
    asked: Asked,
}

impl OpenSearchApp {
    /// `page` is the address of the page that asks, as the WebView knows it.
    pub(crate) fn passkey_asked(&mut self, tab: u64, page: &str, message: &str) {
        let Some(visit) = self.tab_by_id(tab).filter(|t| t.is_website()).map(|t| t.visit) else {
            return;
        };
        let origin = url::Url::parse(page).map(|u| u.origin().ascii_serialization()).unwrap_or_default();
        let Some(request) = Request::read(message) else { return };
        let asked = match request.check(page) {
            Ok(asked) => asked,
            Err(Refusal::Withdrawn(number)) => {
                self.passkey_asks.retain(|a| a.tab != tab || a.asked.number != number);
                return;
            }
            Err(Refusal::System(number)) => return self.answer_passkey(tab, &origin, number, &Answer::System),
            Err(Refusal::Forbidden(number, error)) => {
                return self.answer_passkey(tab, &origin, number, &Answer::Refused(error));
            }
            Err(Refusal::Unreadable) => return,
        };
        let locked = self.vault.is_none();
        let store = &self.private.passkeys;
        let answer = match asked.kind {
            // Without a vault there is nowhere to keep one.
            _ if locked && (asked.quiet || !self.paths.vault.exists()) => Some(Answer::System),
            _ if locked => None,
            Kind::SignIn if store.matching(&asked).is_empty() => Some(Answer::System),
            Kind::Create if store.excluded(&asked) => Some(Answer::Refused("InvalidStateError")),
            _ => None,
        };
        if let Some(answer) = answer {
            return self.answer_passkey(tab, &origin, asked.number, &answer);
        }
        if let Some(at) = self.passkey_asks.iter().position(|a| a.tab == tab) {
            let old = self.passkey_asks.remove(at);
            self.answer_passkey(tab, &old.asked.origin, old.asked.number, &Answer::Refused("NotAllowedError"));
        }
        self.passkey_asks.push(PasskeyAsk { tab, visit, asked });
    }

    fn answer_passkey(&self, tab: u64, origin: &str, number: u32, answer: &Answer) {
        if let Some(webview) = self.webviews.get(tab, Pane::Web) {
            let _ = webview.evaluate_script(&answer_script(&self.passkeys_name, origin, number, answer));
        }
    }

    fn passkey_ask(&self) -> Option<&PasskeyAsk> {
        let tab = self.tab();
        self.passkey_asks.iter().find(|a| a.tab == tab.id && a.visit == tab.visit)
    }

    /// What to ask the user about the current page.
    pub(crate) fn passkey_prompt(&self) -> Option<Prompt> {
        let asked = &self.passkey_ask()?.asked;
        let site = &asked.rp_id;
        let mut choices: Vec<(String, String)> = Vec::new();
        let mut choose = |label: String, command: String| choices.push((label, command));
        let text = if self.vault.is_none() {
            choose("Open the vault".into(), "passkey_vault".into());
            match asked.kind {
                Kind::Create => format!("{site} wants to make a passkey. Your vault is locked, so it can’t be kept there yet."),
                Kind::SignIn => format!("{site} asks for a passkey. Your vault is locked, so those in it can’t be used yet."),
            }
        } else if asked.kind == Kind::Create {
            choose("Save in the vault".into(), "passkey_save".into());
            match asked.user_name.as_str() {
                "" => format!("Save a passkey for {site}? You can then sign in there without a password."),
                name => format!("Save a passkey for {name} at {site}? You can then sign in there without a password."),
            }
        } else {
            for passkey in self.private.passkeys.matching(asked).into_iter().take(MOST_CHOICES) {
                let label = if passkey.user_name.is_empty() { "Sign in".to_string() } else { format!("Sign in as {}", passkey.user_name) };
                choose(label, format!("passkey_use:{}", passkey.id));
            }
            format!("Sign in to {site} with a passkey from your vault?")
        };
        if !asked.quiet && cfg!(windows) {
            choose("Use Windows instead".into(), "passkey_system".into());
        }
        choose("Not now".into(), "passkey_cancel".into());
        Some(Prompt { text, choices })
    }

    pub(super) fn passkeys_command(&mut self, name: &str, value: &str) -> bool {
        match name {
            "passkey_vault" => {
                let route = self.tab().route;
                self.new_tab(route, "opensearch://vault");
            }
            "passkey_save" => self.prove_then_answer(None),
            "passkey_use" => self.prove_then_answer(Some(value.to_string())),
            "passkey_system" => self.finish_passkey(&Answer::System),
            "passkey_cancel" => self.finish_passkey(&Answer::Refused("NotAllowedError")),
            "passkey_delete" => {
                if self.private.passkeys.delete(value) {
                    self.changed();
                    self.redraw_own_pages();
                }
            }
            _ => return false,
        }
        true
    }

    fn finish_passkey(&mut self, answer: &Answer) {
        let Some(ask) = self.passkey_ask() else { return };
        let (tab, origin, number) = (ask.tab, ask.asked.origin.clone(), ask.asked.number);
        self.passkey_asks.retain(|a| a.tab != tab);
        self.answer_passkey(tab, &origin, number, answer);
    }

    /// Checks who is there, if that is wanted, and then uses passkey `id` or makes a new one.
    fn prove_then_answer(&mut self, id: Option<String>) {
        let Some(ask) = self.passkey_ask() else { return };
        let (must, number) = (ask.asked.must_verify, ask.asked.number);
        let opened_lately = self.vault_opened_at.is_some_and(|at| at.elapsed() < FRESH);
        #[cfg(windows)]
        if must || self.settings.confirm_person {
            let insist = self.settings.confirm_person;
            let window = crate::windows_hello::front_window();
            self.spawn_blocking(move || {
                let confirmed = crate::windows_hello::confirm(window, "Use a passkey from your vault");
                Box::new(move |app| match confirmed {
                    Ok(true) => app.use_passkey(number, id, true, must),
                    Err(_) if !insist => app.use_passkey(number, id, opened_lately, must),
                    _ => app.status = "That was not confirmed, so the passkey was not used.".to_string(),
                })
            });
            return;
        }
        self.use_passkey(number, id, opened_lately, must);
    }

    fn use_passkey(&mut self, number: u32, id: Option<String>, verified: bool, must: bool) {
        // The page may have changed, or the vault been locked, while Windows was asking.
        let Some(ask) = self.passkey_ask().filter(|a| a.asked.number == number) else { return };
        if self.vault.is_none() {
            return;
        }
        if must && !verified {
            self.status = "This website wants proof that it is you. Lock and open your vault again, then sign in within 15 minutes.".to_string();
            return;
        }
        let asked = ask.asked.clone();
        let copied = !self.private.syncing.folder.as_os_str().is_empty();
        let moment = Moment { now: now(), verified, copied };
        let answer = match id {
            None => {
                let (passkey, answer) = create(&asked, moment);
                self.private.passkeys.add(passkey);
                Some(answer)
            }
            Some(id) => {
                let allowed = self.private.passkeys.matching(&asked).iter().any(|p| p.id == id);
                let passkey = self.private.passkeys.passkeys.iter_mut().find(|p| allowed && p.id == id);
                passkey.and_then(|p| p.sign(&asked, moment))
            }
        };
        self.changed();
        if asked.kind == Kind::Create {
            // Losing it now would lock the user out of the account it is for.
            self.save_vault(false);
            self.status = format!("The passkey for {} is in your vault.", asked.rp_id);
        }
        self.finish_passkey(&answer.map_or(Answer::Refused("NotAllowedError"), Answer::Done));
    }
}
