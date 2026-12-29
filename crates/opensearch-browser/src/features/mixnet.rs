//! Using a mix network, which is known by its signed list of relays.

use std::sync::Arc;

use opensearch_mixnet::{Directory, MixError, Mixnet, Signed};
use opensearch_net::IsolationPartition;

use super::Form;
use crate::app::{now, Job, OpenSearchApp};
use crate::pages::mixnet;
use crate::tabs::is_web_url;

impl OpenSearchApp {
    pub(super) fn mixnet_command(&mut self, name: &str, value: &str) -> bool {
        match name {
            "mixnet_use" => {
                let form = Form::read(value);
                self.read_relays(form.text("list").trim().to_string(), form.text("publisher").trim().to_string());
            }
            "mixnet_renew" => self.read_relays(self.settings.mixnet_list.clone(), self.settings.mixnet_publisher.clone()),
            "mixnet_forget" => {
                self.settings.mixnet_list.clear();
                self.settings.mixnet_publisher.clear();
                self.save_settings();
                self.mixnet = None;
                let _ = std::fs::remove_file(self.paths.relays());
                self.redraw_own_pages();
            }
            _ => return false,
        }
        true
    }

    pub(super) fn mixnet_page(&self, name: &str) -> Option<String> {
        let list = (!self.settings.mixnet_publisher.is_empty()).then(|| self.kept_relays());
        (name == "mixnet").then(|| mixnet::mixnet(self.tab().notice.as_deref(), list))
    }

    fn kept_relays(&self) -> Result<Directory, MixError> {
        let text = std::fs::read_to_string(self.paths.relays()).map_err(|_| MixError::BadDirectory)?;
        Signed::read(&text)?.check(&self.settings.mixnet_publisher, now())
    }

    /// The network to send websites through.
    pub(crate) fn mixnet(&mut self) -> Result<Arc<Mixnet>, String> {
        if let Some(net) = self.mixnet.as_ref().filter(|net| net.directory().expires > now()) {
            return Ok(Arc::clone(net));
        }
        if self.settings.mixnet_publisher.is_empty() {
            return Err("Choose a mix network on the Mixnet page first.".to_string());
        }
        let relays = self.kept_relays().map_err(|e| format!("The mixnet cannot be used: {e}. Renew the list on the Mixnet page."))?;
        let net = Mixnet::new(relays);
        self.mixnet = Some(Arc::clone(&net));
        Ok(net)
    }

    /// Gets the list at `place`, a web address or a file, and uses it if `publisher` signed it.
    fn read_relays(&mut self, place: String, publisher: String) {
        let tab = self.tab().id;
        let client = if is_web_url(&place) {
            match self.client(self.tab().route, "mixnet-list") {
                Ok(client) => Some(client),
                Err(e) => return self.tell(tab, e),
            }
        } else {
            None
        };
        self.spawn(async move {
            let text = match client {
                Some(client) => {
                    let page = client.fetch_shielded(&place, &IsolationPartition::new(&place, "mixnet")).await;
                    page.ok().filter(|p| p.status == 200).map(|p| p.body)
                }
                None => std::fs::read_to_string(&place).ok(),
            };
            Box::new(move |app: &mut OpenSearchApp| {
                let Some(text) = text else { return app.tell(tab, "The list of relays could not be fetched.") };
                match Signed::read(&text).and_then(|signed| signed.check(&publisher, now())) {
                    Ok(directory) => {
                        if let Err(e) = std::fs::write(app.paths.relays(), text) {
                            return app.tell(tab, format!("The list of relays could not be kept: {e}."));
                        }
                        app.settings.mixnet_list = place;
                        app.settings.mixnet_publisher = publisher;
                        app.save_settings();
                        app.tell(tab, format!("{} is ready. Choose Mixnet under Connection to use it for a tab.", directory.name));
                        app.mixnet = Some(Mixnet::new(directory));
                    }
                    Err(e) => app.tell(tab, format!("The list was not used: {e}.")),
                }
            }) as Job
        });
    }
}
