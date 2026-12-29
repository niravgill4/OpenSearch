//! The page probe and what it observed.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::text::clean;

const PLACEHOLDER: &str = "__OS_SECRET__";
const MAX_JSON: usize = 64 * 1024;

/// A document-start script that counts privacy-relevant calls. Build it with [`signal_script`].
///
/// Its function is non-enumerable and randomly named, which stops casual reading only: a page
/// that lists all of `window`'s properties can find it, and a fresh iframe has unwatched
/// originals. Treat its numbers as observations, not proof of absence.
pub const SIGNAL_SCRIPT: &str = include_str!("probe.js");

/// The probe, exposing its report as `window[secret_name]()`. The name must be 4 to 64
/// letters, digits or underscores; the app should use a fresh random one.
pub fn signal_script(secret_name: &str) -> Option<String> {
    let safe = (4..=64).contains(&secret_name.len())
        && secret_name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_');
    safe.then(|| SIGNAL_SCRIPT.replace(PLACEHOLDER, secret_name))
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageSignals {
    pub cookies_set: u32,
    pub storage_keys: u32,
    pub fingerprint_calls: BTreeMap<String, u64>,
    pub permission_requests: Vec<String>,
    pub form_fields: Vec<String>,
    pub has_password_field: bool,
    pub has_card_field: bool,
    pub insecure: bool,
}

/// Reads the probe's answer, which a hostile page may have forged.
pub fn parse_signals(json: &str) -> Option<PageSignals> {
    if json.len() > MAX_JSON {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    if !value.is_object() {
        return None;
    }
    let mut signals: PageSignals = serde_json::from_value(value).ok()?;
    signals.fingerprint_calls = signals
        .fingerprint_calls
        .into_iter()
        .take(32)
        .map(|(k, v)| (clean(&k, 32), v))
        .collect();
    signals.permission_requests = capped(signals.permission_requests, 20, 32);
    signals.form_fields = capped(signals.form_fields, 100, 64);
    Some(signals)
}

fn capped(values: Vec<String>, count: usize, length: usize) -> Vec<String> {
    values
        .into_iter()
        .take(count)
        .map(|v| clean(&v, length))
        .collect()
}
