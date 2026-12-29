//! Proofs of age from the vault, for the websites that ask for one.

use opensearch_identity::age::{
    authorization_metadata_urls, issuer_metadata_urls, AgeError, AgeQuestion, Issuing, Offer, Proof,
};
use opensearch_net::{IsolationPartition, ShieldedClient};
use serde_json::Value;

use super::Form;
use crate::app::{now, Job, OpenSearchApp};
use crate::chrome_ui::Prompt;
use crate::pages::age;
use crate::tabs::host_of;

const FORM: (&str, &str) = ("Content-Type", "application/x-www-form-urlencoded");

/// A website's question about age, waiting for the user.
pub(crate) struct AgeAsk {
    pub tab: u64,
    pub visit: u64,
    /// The website the user sees.
    site: String,
    question: AgeQuestion,
}

impl OpenSearchApp {
    /// A page tried to open a link that a proof of age is asked for or handed out with.
    pub(crate) fn age_link(&mut self, tab: u64, link: &str) {
        if Offer::is_link(link) {
            let route = self.tab().route;
            self.new_tab(route, "opensearch://age");
            return self.read_offer(link);
        }
        let Some((visit, site)) = self.tab_by_id(tab).filter(|t| t.is_website()).map(|t| (t.visit, host_of(t.url())))
        else {
            return;
        };
        match AgeQuestion::read(link) {
            Ok(question) => {
                self.age_asks.retain(|a| a.tab != tab);
                self.age_asks.push(AgeAsk { tab, visit, site: site.unwrap_or_default(), question });
            }
            Err(e) => self.status = format!("This website asked for a proof of age, but {e}. Nothing was sent."),
        }
    }

    fn age_ask(&self) -> Option<&AgeAsk> {
        let tab = self.tab();
        self.age_asks.iter().find(|a| a.tab == tab.id && a.visit == tab.visit)
    }

    /// What to ask the user about the current page.
    pub(crate) fn age_prompt(&self) -> Option<Prompt> {
        let ask = self.age_ask()?;
        let ages: Vec<String> = ask.question.ages().map(|a| a.to_string()).collect();
        let ages = ages.join(" and ");
        let host = ask.question.host();
        let to = if host == ask.site { String::new() } else { format!(" The proof goes to {host}.") };
        let asks = format!("{} wants proof that you are at least {ages}.{to}", ask.site);
        let time = now();
        let has_one = self.private.age.proofs.iter().any(|p| p.is_valid(time) && ask.question.ages().all(|a| p.shows(a)));
        let (text, first) = if self.vault.is_none() {
            (format!("{asks} Your proofs are in your vault, which is locked."), ("Open the vault", "passkey_vault"))
        } else if has_one {
            (format!("{asks} It says nothing else about you."), ("Send the proof", "age_send"))
        } else {
            (format!("{asks} You have none that fits."), ("Get proofs", "go:opensearch://age"))
        };
        let choices = [first, ("Don’t send", "age_refuse")];
        Some(Prompt { text, choices: choices.map(|(a, b)| (a.to_string(), b.to_string())).to_vec() })
    }

    pub(super) fn age_command(&mut self, name: &str, value: &str) -> bool {
        match name {
            "age_offer" => self.read_offer(value.trim()),
            "age_get" => self.get_proofs(Form::read(value).text("pin")),
            "age_drop" => {
                self.age_offer = None;
                self.redraw_own_pages();
            }
            "age_delete" => {
                self.private.age = Default::default();
                self.changed();
                self.redraw_own_pages();
            }
            "age_send" => self.answer_age(true),
            "age_refuse" => self.answer_age(false),
            _ => return false,
        }
        true
    }

    pub(super) fn age_page(&self, name: &str) -> Option<String> {
        let offer = self.age_offer.as_ref();
        (name == "age").then(|| age::age(self.tab().notice.as_deref(), self.vault.is_some(), &self.private.age, offer, now()))
    }

    fn answer_age(&mut self, yes: bool) {
        let Some(ask) = self.age_ask() else { return };
        let (tab, visit, question) = (ask.tab, ask.visit, ask.question.clone());
        let route = self.tab().route;
        let host = question.host();
        let client = match self.client(route, &format!("age-{host}")) {
            Ok(client) => client,
            Err(e) => return self.status = e,
        };
        let form = if yes {
            let Some(proof) = self.private.age.take(&question, now()) else { return };
            // It must be gone from the vault before it is shown, or it might be shown twice.
            self.changed();
            self.save_vault(false);
            match proof.answer(&question) {
                Ok(form) => form,
                Err(e) => return self.status = format!("The proof could not be made: {e}."),
            }
        } else {
            question.refusal()
        };
        self.age_asks.retain(|a| a.tab != tab);
        self.spawn(async move {
            let reply = client.post(&question.answer_to, &[FORM, ("Accept", "application/json")], form).await;
            Box::new(move |app: &mut OpenSearchApp| {
                let next = match reply {
                    Ok((200..=299, body)) => {
                        serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["redirect_uri"].as_str().map(str::to_string))
                    }
                    _ if !yes => None,
                    Ok((status, _)) => return app.status = format!("{host} did not accept the proof (error {status})."),
                    Err(e) => return app.status = format!("The proof could not be sent: {e}."),
                };
                let still_there = app.tab().id == tab && app.tab().visit == visit;
                match next.filter(|n| n.starts_with("https://") && still_there) {
                    Some(next) => app.open(&next),
                    None if yes => app.status = format!("The proof was sent to {host}. Go back to the page."),
                    None => app.status = "No proof was sent.".to_string(),
                }
            }) as Job
        });
    }

    fn read_offer(&mut self, link: &str) {
        let tab = self.tab().id;
        match Offer::read(link) {
            Ok(Ok(offer)) => self.consider(tab, offer),
            Ok(Err(place)) => {
                let client = match self.client(self.tab().route, "age-issuer") {
                    Ok(client) => client,
                    Err(e) => return self.tell(tab, e),
                };
                self.spawn(async move {
                    let offer = get(&client, &place).await.and_then(|text| Ok(Offer::from_json(&text)?));
                    Box::new(move |app: &mut OpenSearchApp| match offer {
                        Ok(offer) => app.consider(tab, offer),
                        Err(e) => app.tell(tab, format!("The offer could not be read: {e}.")),
                    }) as Job
                });
            }
            Err(e) => self.tell(tab, format!("The offer could not be read: {e}.")),
        }
    }

    fn consider(&mut self, tab: u64, offer: Offer) {
        self.age_offer = Some(offer);
        if let Some(tab) = self.tab_by_id(tab) {
            tab.notice = None;
        }
        self.redraw_own_pages();
    }

    fn get_proofs(&mut self, pin: &str) {
        let tab = self.tab().id;
        if self.vault.is_none() {
            return self.tell(tab, "Open your vault first. Proofs of age are kept only there.");
        }
        let Some(offer) = self.age_offer.clone() else { return };
        let client = match self.client(self.tab().route, "age-issuer") {
            Ok(client) => client,
            Err(e) => return self.tell(tab, e),
        };
        let (pin, epoch) = (pin.to_string(), self.vault_epoch);
        let issuer = host_of(&offer.issuer).unwrap_or_default();
        self.tell(tab, format!("Asking {issuer} for proofs…"));
        self.spawn(async move {
            let proofs = fetch(&client, &offer, &pin).await;
            Box::new(move |app: &mut OpenSearchApp| match proofs {
                Ok(proofs) if epoch == app.vault_epoch => {
                    let said = format!("{} proofs from {issuer} are in your vault.", proofs.len());
                    app.private.age.proofs.extend(proofs);
                    app.private.age.issuer = issuer;
                    app.age_offer = None;
                    app.changed();
                    app.save_vault(false);
                    app.redraw_own_pages();
                    app.tell(tab, said);
                }
                Ok(_) => app.tell(tab, "Your vault was closed meanwhile, so the proofs were not kept."),
                Err(e) => app.tell(tab, format!("{issuer} gave no proofs: {e}.")),
            }) as Job
        });
    }
}

#[derive(Debug, thiserror::Error)]
enum Problem {
    #[error("{0}")]
    Age(#[from] AgeError),
    #[error("it did not answer")]
    Network,
    #[error("it refused (error {0})")]
    Refused(u16),
}

async fn get(client: &ShieldedClient, url: &str) -> Result<String, Problem> {
    let page = client.fetch_shielded(url, &IsolationPartition::new(url, "age")).await.map_err(|_| Problem::Network)?;
    if page.status == 200 { Ok(page.body) } else { Err(Problem::Refused(page.status)) }
}

/// The first of `places` that holds a description.
async fn describe(client: &ShieldedClient, places: Vec<String>) -> Result<Value, Problem> {
    let mut problem = Problem::Network;
    for place in places {
        match get(client, &place).await.map(|text| serde_json::from_str(&text)) {
            Ok(Ok(about)) => return Ok(about),
            Ok(Err(_)) => problem = AgeError::Invalid.into(),
            Err(e) => problem = e,
        }
    }
    Err(problem)
}

async fn send(client: &ShieldedClient, url: &str, headers: &[(&str, &str)], body: String) -> Result<Value, Problem> {
    let (status, body) = client.post(url, headers, body).await.map_err(|_| Problem::Network)?;
    if !(200..300).contains(&status) {
        return Err(Problem::Refused(status));
    }
    serde_json::from_slice(&body).map_err(|_| AgeError::Invalid.into())
}

async fn fetch(client: &ShieldedClient, offer: &Offer, pin: &str) -> Result<Vec<Proof>, Problem> {
    let issuing = offer.plan(&describe(client, issuer_metadata_urls(&offer.issuer)).await?)?;
    let server = describe(client, authorization_metadata_urls(&issuing.authorization_server)).await?;
    let token = send(client, &Issuing::token_endpoint(&server)?, &[FORM], offer.token_form(pin)).await?;
    let bearer = token["token_type"].as_str().is_some_and(|t| t.eq_ignore_ascii_case("bearer"));
    let access = token["access_token"].as_str().filter(|_| bearer).ok_or(AgeError::Unsupported)?;
    let nonce = match &issuing.nonce_endpoint {
        Some(place) => send(client, place, &[], String::new()).await?["c_nonce"].as_str().map(str::to_string),
        None => None,
    };
    let access = format!("Bearer {access}");
    let headers = [("Content-Type", "application/json"), ("Authorization", access.as_str())];
    let reply = send(client, &issuing.credential_endpoint, &headers, issuing.request(nonce.as_deref(), now())).await?;
    Ok(issuing.proofs(&reply)?)
}
