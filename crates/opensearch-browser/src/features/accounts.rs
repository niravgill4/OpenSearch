//! Saved sign-ins and email aliases.

use opensearch_identity::aliases::{
    addy_create, parse_addy_response, parse_simplelogin_response, plus_address, simplelogin_create,
    AliasRequest, AliasService, NewAlias,
};
use opensearch_identity::passwords::{fill_script_for, generate_passphrase, generate_password, GeneratorOptions, Login};
use opensearch_identity::Secret;

use super::Form;
use crate::app::{now, OpenSearchApp};
use crate::pages::accounts;
use crate::tabs::{host_of, is_web_url};
use crate::webviews::Pane;

/// Sign-ins offered at once for a page.
const OFFERED: usize = 3;

impl OpenSearchApp {
    /// Offers the sign-ins saved for the page in `tab`, which has a password field.
    pub(super) fn offer_sign_in(&mut self, id: u64) {
        let Some(url) = self.tab_by_id(id).map(|t| t.url().to_string()) else {
            return;
        };
        let offer: Vec<(String, String)> = self
            .private
            .passwords
            .matches_for(&url)
            .into_iter()
            .take(OFFERED)
            .map(|login| (login.id.clone(), login.username.clone()))
            .collect();
        if let Some(tab) = self.tab_by_id(id) {
            tab.offer = offer;
        }
    }

    pub(super) fn accounts_command(&mut self, name: &str, value: &str) -> bool {
        let id = self.tab().id;
        match name {
            "password_add" => self.add_password(&Form::read(value)),
            "password_show" => {
                let login = value.to_string();
                self.confirm_person(move |app| app.open_page("passwords", &[("show", &login)]));
            }
            "password_copy" => {
                let login = value.to_string();
                self.confirm_person(move |app| {
                    let Some(password) = app.private.passwords.get(&login).map(|l| l.password.clone()) else {
                        return;
                    };
                    app.copy(password.expose());
                    app.private.passwords.mark_used(&login, now());
                    app.changed();
                    app.tell(app.tab().id, "Password copied. Windows may keep it in the clipboard history.");
                });
            }
            "password_delete" => {
                self.private.passwords.delete(value);
                self.changed();
                self.open("opensearch://passwords");
            }
            "password_fill" => {
                let login = value.to_string();
                self.confirm_person(move |app| app.fill(&login));
            }
            "offer_dismiss" => self.tab_mut().offer.clear(),
            "passwords_find" => self.open_page("passwords", &[("find", value)]),
            "password_generate" => {
                let password = if value == "words" {
                    generate_passphrase(6, "-")
                } else {
                    generate_password(&GeneratorOptions::default())
                };
                if let Ok(password) = password {
                    self.tab_mut().draft = Some(password);
                    self.redraw_own_pages();
                }
            }
            "confirm_person" => {
                self.settings.confirm_person = value == "on";
                self.save_settings();
            }
            "alias_account" => {
                let form = Form::read(value);
                let account = &mut self.private.alias_account;
                account.email = form.text("email").trim().to_string();
                account.addy_domain = form.text("domain").trim().to_string();
                // An empty key field means "leave it as it is", because keys are not shown.
                for (key, field) in [(&mut account.addy_key, "addy"), (&mut account.simplelogin_key, "simplelogin")] {
                    if !form.text(field).trim().is_empty() {
                        *key = Secret::new(form.text(field).trim());
                    }
                }
                self.changed();
                self.tell(id, "Saved.");
            }
            "alias_new" => self.new_alias(&Form::read(value)),
            "alias_remove" => {
                self.private.aliases.remove(value);
                self.changed();
                self.redraw_own_pages();
            }
            "copy" => {
                self.copy(value);
                self.tell(id, "Copied.");
            }
            _ => return false,
        }
        true
    }

    pub(super) fn accounts_page(&self, name: &str) -> Option<String> {
        let notice = self.tab().notice.as_deref();
        Some(match name {
            "passwords" if self.vault.is_none() => accounts::needs_vault("Passwords", "keeps your passwords"),
            "passwords" => accounts::passwords(&accounts::PasswordsView {
                store: &self.private.passwords,
                passkeys: &self.private.passkeys,
                find: &self.page_argument("find").unwrap_or_default(),
                shown: self.page_argument("show").and_then(|id| self.private.passwords.get(&id)),
                site: self.last_website().unwrap_or_default(),
                draft: self.tab().draft.as_ref().map(|d| d.expose()),
                confirm_person: self.settings.confirm_person,
                can_confirm: cfg!(windows),
                now: now(),
                notice,
            }),
            "aliases" if self.vault.is_none() => accounts::needs_vault("Email aliases", "keeps your aliases"),
            "aliases" => accounts::aliases(
                &self.private.aliases,
                &self.private.alias_account,
                &self.last_website().unwrap_or_default(),
                notice,
            ),
            _ => return None,
        })
    }

    /// The host of a website open in some tab, the nearest to the current one first.
    pub(crate) fn last_website(&self) -> Option<String> {
        self.tabs[..self.active].iter().rev().chain(&self.tabs[self.active..]).find(|t| t.is_website()).and_then(|t| host_of(t.url()))
    }

    pub(crate) fn copy(&self, text: &str) {
        if let Some(ctx) = &self.ctx {
            ctx.copy_text(text.to_string());
        }
    }

    fn add_password(&mut self, form: &Form) {
        let id = self.tab().id;
        let password = match form.text("password") {
            "" => match generate_password(&GeneratorOptions::default()) {
                Ok(password) => password,
                Err(e) => return self.tell(id, format!("A password could not be made: {e}")),
            },
            typed => Secret::new(typed),
        };
        let totp = Some(form.text("totp").trim()).filter(|t| !t.is_empty()).map(Secret::new);
        let login = Login {
            site: form.text("site").trim().to_string(),
            username: form.text("username").trim().to_string(),
            password,
            notes: Secret::new(form.text("notes")),
            totp,
            ..Login::default()
        };
        if login.totp.is_some() && login.totp_code(now()).is_none() {
            return self.tell(id, "The one-time code key could not be read. Copy it again from the website.");
        }
        match self.private.passwords.add(login, now()) {
            Ok(login) => {
                self.tab_mut().draft = None;
                self.changed();
                self.open_page("passwords", &[("show", &login)]);
            }
            Err(e) => self.tell(id, format!("The password could not be saved: {e}")),
        }
    }

    /// Fills the sign-in form of the current website.
    fn fill(&mut self, login: &str) {
        let (id, url) = (self.tab().id, self.tab().url().to_string());
        self.tab_mut().offer.clear();
        let script = self.private.passwords.get(login).and_then(|l| fill_script_for(l, &url));
        let (Some(script), Some(webview)) = (script, self.webviews.get(id, Pane::Web)) else {
            self.tab_mut().error = Some("That sign-in belongs to a different website, so it was not filled in.".to_string());
            return;
        };
        let report = self.reporter();
        let _ = webview.evaluate_script_with_callback(&script, move |filled| {
            if filled != "true" {
                report(Box::new(move |app| {
                    if let Some(tab) = app.tab_by_id(id) {
                        tab.error = Some("There is no sign-in form on this page to fill in.".to_string());
                    }
                }));
            }
        });
        self.private.passwords.mark_used(login, now());
        self.changed();
    }

    /// Asks Windows to check that the person at the computer is its user, if they want that.
    pub(crate) fn confirm_person(&mut self, then: impl FnOnce(&mut Self) + Send + 'static) {
        #[cfg(windows)]
        if self.settings.confirm_person {
            let tab = self.tab().id;
            let window = crate::windows_hello::front_window();
            self.spawn_blocking(move || {
                let confirmed = crate::windows_hello::confirm(window, "Use a saved password");
                Box::new(move |app| match confirmed {
                    Ok(true) => then(app),
                    Ok(false) => app.tell(tab, "That was not confirmed, so nothing was shown."),
                    Err(e) => app.tell(tab, format!("Windows Hello is not available: {e}")),
                })
            });
            return;
        }
        then(self);
    }

    fn new_alias(&mut self, form: &Form) {
        let id = self.tab().id;
        let site = form.text("site").trim();
        let page = if is_web_url(site) { site.to_string() } else { format!("https://{site}/") };
        let account = &self.private.alias_account;
        let (service, request) = match form.text("service") {
            "addy" => (AliasService::AddyIo, addy_create(&account.addy_key, &account.addy_domain, &page)),
            "simplelogin" => (AliasService::SimpleLogin, simplelogin_create(&account.simplelogin_key, &page)),
            _ => {
                match plus_address(&account.email, &page) {
                    Ok(alias) => self.alias_made(id, &alias, &page, AliasService::PlusAddress),
                    Err(e) => self.tell(id, format!("The address could not be made: {e}")),
                }
                return;
            }
        };
        let request = match request {
            Ok(request) => request,
            Err(e) => return self.tell(id, format!("The alias could not be made: {e}")),
        };
        let client = match self.client(self.tab().route, "aliases") {
            Ok(client) => client,
            Err(e) => return self.tell(id, e),
        };
        self.tell(id, "Making an alias…");
        self.spawn(async move {
            let made = send_alias_request(&client, service, request).await;
            Box::new(move |app: &mut Self| match made {
                Ok(alias) => app.alias_made(id, &alias.email, &page, service),
                Err(e) => app.tell(id, format!("The alias could not be made: {e}")),
            }) as crate::app::Job
        });
    }

    fn alias_made(&mut self, tab: u64, alias: &str, page: &str, service: AliasService) {
        match self.private.aliases.record(alias, page, service, now()) {
            Ok(()) => {
                self.changed();
                self.copy(alias);
                self.redraw_own_pages();
                self.tell(tab, format!("{alias} is ready and has been copied."));
            }
            Err(e) => self.tell(tab, format!("The alias could not be saved: {e}")),
        }
    }
}

async fn send_alias_request(
    client: &opensearch_net::ShieldedClient,
    service: AliasService,
    request: AliasRequest,
) -> Result<NewAlias, String> {
    let headers: Vec<(&str, &str)> = request.headers.iter().map(|(name, value)| (*name, value.expose())).collect();
    let (status, body) = client.post(&request.url, &headers, request.body).await.map_err(|e| e.to_string())?;
    match service {
        AliasService::AddyIo => parse_addy_response(status, &body),
        _ => parse_simplelogin_response(status, &body),
    }
    .map_err(|e| e.to_string())
}
