//! Showing what the browser and websites really did: receipts, site reports and the leak check.

use std::sync::Arc;

use opensearch_guard::receipt::{Connection, Outcome as Result_, ReceiptLog};
use opensearch_guard::report::{parse_signals, report_card};
use opensearch_guard::Route as GuardRoute;
use opensearch_net::{ConnectionEvent, Outcome};

use crate::app::{now, OpenSearchApp};
use crate::pages::proof;
use crate::tabs::Route;
use crate::webviews::ContainerKey;

/// Every connection of this run. It is never written to disk.
pub(crate) type Records = Arc<ReceiptLog>;

pub(crate) const RECORDS_KEPT: usize = 50_000;

/// The name a container's port goes by in the records: its route, its site, and its tab if it
/// belongs to one.
pub(crate) fn source_name(key: &ContainerKey) -> String {
    format!("{:?}|{}", key.route, key.name)
}

/// Adds what happened to one connection. `route` is that of the proxy it came through.
pub(crate) fn record_connection(records: &ReceiptLog, route: Route, event: &ConnectionEvent) {
    let (route, name) = match event.source.split_once('|') {
        Some(("Vpn", name)) => (GuardRoute::Vpn, name),
        Some(("Mixnet", name)) => (GuardRoute::Mixnet, name),
        Some((_, name)) => (guard_route(route), name),
        None => (guard_route(route), ""),
    };
    let (site, tab) = name.split_once('#').unwrap_or((name, ""));
    let tab = tab.parse().unwrap_or(0);
    let outcome = match &event.outcome {
        Outcome::Opened => Result_::Allowed,
        Outcome::Closed => {
            records.closed(tab, &event.host, event.bytes_up, event.bytes_down);
            return;
        }
        Outcome::Blocked(reason) => Result_::Blocked { reason: reason.clone() },
        Outcome::Failed(reason) => Result_::Failed { reason: reason.clone() },
    };
    records.record(Connection {
        time: now(),
        tab,
        page_site: site.to_string(),
        host: event.host.clone(),
        port: event.port,
        route,
        outcome,
        bytes_up: 0,
        bytes_down: 0,
    });
}

pub(crate) fn guard_route(route: Route) -> GuardRoute {
    match route {
        Route::Direct => GuardRoute::Direct,
        Route::Tor => GuardRoute::Tor,
        Route::Vpn => GuardRoute::Vpn,
        Route::Mixnet => GuardRoute::Mixnet,
    }
}

impl OpenSearchApp {
    pub(super) fn proof_command(&mut self, name: &str, value: &str) -> bool {
        match name {
            "report" => self.report(),
            "receipt_clear" => {
                self.records.clear();
                self.redraw_own_pages();
            }
            "receipt_save" => self.save_receipt(value),
            _ => return false,
        }
        true
    }

    pub(super) fn proof_page(&self, name: &str) -> Option<String> {
        (name == "receipt").then(|| {
            let site = self.page_argument("site");
            let receipt = match &site {
                Some(site) => self.records.receipt_for_site(site),
                None => opensearch_guard::receipt::Receipt::from_connections(&self.records.entries()),
            };
            proof::receipt(site.as_deref(), &receipt, self.tab().notice.as_deref())
        })
    }

    fn save_receipt(&mut self, kind: &str) {
        let receipt = opensearch_guard::receipt::Receipt::from_connections(&self.records.entries());
        let (text, ending) = match kind {
            "csv" => (receipt.to_csv(), "csv"),
            _ => (receipt.to_text(), "txt"),
        };
        self.save_download(&format!("OpenSearch receipt.{ending}"), text.as_bytes());
    }

    /// Writes a file the user asked for to their downloads folder and says where it is.
    pub(crate) fn save_download(&mut self, name: &str, contents: &[u8]) {
        let tab = self.tab().id;
        let message = match crate::paths::save_new(name, contents) {
            Ok(path) => format!("Saved as {}", path.display()),
            Err(e) => format!("The file could not be saved: {e}"),
        };
        self.tell(tab, message);
    }

    fn report(&mut self) {
        let id = self.tab().id;
        self.read_page(id, move |app, page| {
            let Some(tab) = app.tab_by_id(id) else {
                return;
            };
            let address = tab.url().to_string();
            let connections = app.records.for_site(&address);
            let signals = parse_signals(&page.signals).unwrap_or_default();
            let card = report_card(&address, &connections, &signals);
            let shown = proof::report(&card, &app.records.receipt_for_site(&address));
            if let Some(tab) = app.tab_by_id(id) {
                tab.show_instead(shown);
            }
        });
    }
}
