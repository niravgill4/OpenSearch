//! Websites in a window of Firefox's engine, which hides the computer itself.

use opensearch_gecko::{find, Connection, MaskedWindow};

use crate::app::OpenSearchApp;
use crate::pages::masked;
use crate::ipc_guard::new_token;
use crate::tabs::{understand, Route, Typed};
use crate::webviews::ContainerKey;

impl OpenSearchApp {
    pub(super) fn masked_command(&mut self, name: &str, value: &str) -> bool {
        if name != "masked_open" {
            return false;
        }
        let url = match value.trim() {
            "" if self.tab().is_website() => self.tab().url().to_string(),
            "" => return true,
            typed => match understand(typed) {
                Some(Typed::Address(url)) => url,
                _ => {
                    let tab = self.tab().id;
                    self.tell(tab, "That is not the address of a website.");
                    return true;
                }
            },
        };
        if let Err(e) = self.open_masked(&url) {
            let tab = self.tab().id;
            self.tell(tab, e);
        }
        true
    }

    pub(super) fn masked_page(&self, name: &str) -> Option<String> {
        (name == "masked").then(|| masked::masked(self.tab().notice.as_deref(), find().is_some(), self.masked.len()))
    }

    fn open_masked(&mut self, url: &str) -> Result<(), String> {
        if self.is_offline() {
            return Err("You are offline, so nothing was opened.".to_string());
        }
        let Some(firefox) = find() else {
            if self.tab().is_website() {
                let route = self.tab().route;
                self.new_tab(route, "opensearch://masked");
            }
            return Err("Masked windows need Firefox, which is not installed on this computer.".to_string());
        };
        let route = self.tab().route;
        if route == Route::Tor {
            self.wake_tor();
        }
        let name = format!("masked-{}", new_token());
        let port = self.open_port(&ContainerKey { route, name: name.clone(), interpreted: false })?;
        let connection = Connection { proxy_port: port.number(), https_only: true };
        let window = MaskedWindow::open(&firefox, self.session_folder.join(name), &connection, url)
            .map_err(|e| format!("Firefox could not be started: {e}."))?;
        self.masked.push((window, port));
        self.status = "The page opens in a masked window.".to_string();
        self.redraw_own_pages();
        Ok(())
    }

    /// Forgets the windows that the user has closed.
    pub(crate) fn drop_closed_masked(&mut self) {
        let before = self.masked.len();
        self.masked.retain_mut(|(window, _)| window.is_open());
        if self.masked.len() != before {
            self.redraw_own_pages();
        }
    }
}
