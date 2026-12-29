//! A bounded, thread-safe record of recent connections.

use std::collections::VecDeque;
use std::sync::{Mutex, MutexGuard, PoisonError};

use super::{Connection, Outcome, Receipt};
use crate::site::site_of;
use crate::text::clean;

const MAX_CAPACITY: usize = 100_000;
const MAX_HOST: usize = 255;
const MAX_REASON: usize = 200;

#[derive(Debug)]
pub struct ReceiptLog {
    entries: Mutex<VecDeque<Connection>>,
    capacity: usize,
}

impl ReceiptLog {
    pub fn new(capacity: usize) -> Self {
        ReceiptLog {
            entries: Mutex::default(),
            capacity: capacity.clamp(1, MAX_CAPACITY),
        }
    }

    /// Restores a saved log, keeping the newest entries that fit.
    pub fn from_entries(capacity: usize, entries: Vec<Connection>) -> Self {
        let log = Self::new(capacity);
        entries.into_iter().for_each(|c| log.record(c));
        log
    }

    pub fn record(&self, mut c: Connection) {
        c.page_site = clean(&c.page_site, MAX_HOST);
        c.host = clean(&c.host, MAX_HOST)
            .trim_end_matches('.')
            .to_ascii_lowercase();
        if let Outcome::Blocked { reason } | Outcome::Failed { reason } = &mut c.outcome {
            *reason = clean(reason, MAX_REASON);
        }
        let mut entries = self.lock();
        if entries.len() == self.capacity {
            entries.pop_front();
        }
        entries.push_back(c);
    }

    /// Adds the size of a connection that has closed to its earlier record.
    pub fn closed(&self, tab: u64, host: &str, bytes_up: u64, bytes_down: u64) {
        let host = host.trim_end_matches('.');
        let mut entries = self.lock();
        let open = entries.iter_mut().rev().find(|c| {
            c.tab == tab
                && c.outcome == Outcome::Allowed
                && c.bytes_up == 0
                && c.bytes_down == 0
                && c.host.eq_ignore_ascii_case(host)
        });
        if let Some(open) = open {
            open.bytes_up = bytes_up;
            open.bytes_down = bytes_down;
        }
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    pub fn entries(&self) -> Vec<Connection> {
        self.lock().iter().cloned().collect()
    }

    pub fn for_tab(&self, tab: u64) -> Vec<Connection> {
        self.lock()
            .iter()
            .filter(|c| c.tab == tab)
            .cloned()
            .collect()
    }

    /// Connections made by pages of the site that `url` belongs to.
    pub fn for_site(&self, url: &str) -> Vec<Connection> {
        let site = site_of(url);
        self.lock()
            .iter()
            .filter(|c| !site.is_empty() && site_of(&c.page_site) == site)
            .cloned()
            .collect()
    }

    pub fn receipt_for_tab(&self, tab: u64) -> Receipt {
        Receipt::from_connections(&self.for_tab(tab))
    }

    pub fn receipt_for_site(&self, url: &str) -> Receipt {
        Receipt::from_connections(&self.for_site(url))
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    pub fn clear_site(&self, url: &str) {
        let site = site_of(url);
        self.lock()
            .retain(|c| site.is_empty() || site_of(&c.page_site) != site);
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<Connection>> {
        self.entries.lock().unwrap_or_else(PoisonError::into_inner)
    }
}
