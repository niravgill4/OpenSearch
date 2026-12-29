//! Merging state between a user's own devices without an account.
//!
//! Every record carries a hybrid logical clock stamp. For each record the larger
//! `(stamp, device, deleted, value)` wins, which is a total order, so merging is
//! commutative, associative and idempotent. A device's clock never falls behind
//! anything it has seen, so an edit made after a sync beats what was synced even
//! if that device's wall clock is wrong. Two devices editing the same record
//! without syncing in between is still last-writer-wins: one edit is dropped.

use std::cmp::Ordering;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result};

/// How long to keep deletions. A device offline longer than this can bring a
/// deleted record back.
pub const TOMBSTONE_TTL_MS: u64 = 180 * 24 * 60 * 60 * 1000;
/// Stamps beyond this (about the year 5000) are rejected as corrupt.
const MAX_WALL_MS: u64 = 100_000_000_000_000;
const MAX_KEY: usize = 256;
const MAX_VALUE: usize = 1024 * 1024;
const MAX_STATE: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(default)]
pub struct Hlc {
    pub wall_ms: u64,
    pub counter: u32,
}

impl Hlc {
    fn tick(&mut self, now_ms: u64) {
        let now_ms = now_ms.min(MAX_WALL_MS);
        if now_ms > self.wall_ms {
            *self = Hlc {
                wall_ms: now_ms,
                counter: 0,
            };
        } else if let Some(next) = self.counter.checked_add(1) {
            self.counter = next;
        } else {
            *self = Hlc {
                wall_ms: self.wall_ms.saturating_add(1),
                counter: 0,
            };
        }
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Record {
    pub kind: String,
    pub id: String,
    pub value: Value,
    pub updated: Hlc,
    pub device: String,
    pub deleted: bool,
}

/// Values can hold passwords, so they are not printed.
impl std::fmt::Debug for Record {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Record")
            .field("kind", &self.kind)
            .field("id", &self.id)
            .field("updated", &self.updated)
            .field("device", &self.device)
            .field("deleted", &self.deleted)
            .finish_non_exhaustive()
    }
}

impl Record {
    /// Bounds on a record from another device.
    fn check(&self) -> Result<()> {
        // The margin below the limit keeps local edits able to move past it.
        if self.updated.wall_ms >= MAX_WALL_MS {
            return Err(Error::Invalid("sync record"));
        }
        self.check_content()
    }

    fn check_content(&self) -> Result<()> {
        let keys_ok = (1..=MAX_KEY).contains(&self.kind.len())
            && (1..=MAX_KEY).contains(&self.id.len())
            && self.device.len() <= MAX_KEY;
        if !keys_ok {
            return Err(Error::Invalid("sync record"));
        }
        if serde_json::to_vec(&self.value).map_or(true, |v| v.len() > MAX_VALUE) {
            return Err(Error::TooLarge("sync record"));
        }
        Ok(())
    }

    fn beats(&self, other: &Record) -> bool {
        (self.updated, &self.device, self.deleted)
            .cmp(&(other.updated, &other.device, other.deleted))
            .then_with(|| compare_values(&self.value, &other.value))
            == Ordering::Greater
    }
}

/// A total order on JSON values that ignores the order of object keys.
fn compare_values(a: &Value, b: &Value) -> Ordering {
    let rank = |v: &Value| match v {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    };
    match (a, b) {
        (Value::Bool(a), Value::Bool(b)) => a.cmp(b),
        (Value::Number(a), Value::Number(b)) => a.to_string().cmp(&b.to_string()),
        (Value::String(a), Value::String(b)) => a.cmp(b),
        (Value::Array(a), Value::Array(b)) => a
            .iter()
            .zip(b)
            .map(|(a, b)| compare_values(a, b))
            .find(|o| o.is_ne())
            .unwrap_or_else(|| a.len().cmp(&b.len())),
        (Value::Object(a), Value::Object(b)) => {
            let sorted = |m: &serde_json::Map<String, Value>| {
                let mut entries: Vec<_> = m.clone().into_iter().collect();
                entries.sort_by(|x, y| x.0.cmp(&y.0));
                entries
            };
            let (a, b) = (sorted(a), sorted(b));
            a.iter()
                .zip(&b)
                .map(|(x, y)| x.0.cmp(&y.0).then_with(|| compare_values(&x.1, &y.1)))
                .find(|o| o.is_ne())
                .unwrap_or_else(|| a.len().cmp(&b.len()))
        }
        _ => rank(a).cmp(&rank(b)),
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MergeReport {
    /// Records that changed this state.
    pub applied: usize,
    /// Records from the other side that were malformed.
    pub rejected: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncState {
    pub device: String,
    clock: Hlc,
    /// By kind, then id.
    records: BTreeMap<String, BTreeMap<String, Record>>,
}

impl SyncState {
    /// `device` must differ between devices; an empty one is replaced by a random id.
    pub fn new(device: impl Into<String>) -> Self {
        SyncState {
            device: device.into(),
            ..SyncState::default()
        }
    }

    /// Parses state received from another device.
    pub fn from_json(bytes: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_STATE {
            return Err(Error::TooLarge("sync state"));
        }
        serde_json::from_slice(bytes).map_err(|_| Error::Invalid("sync state"))
    }

    pub fn put(&mut self, kind: &str, id: &str, value: Value, now_ms: u64) -> Result<()> {
        self.write(kind, id, value, false, now_ms)
    }

    /// Returns false if there was no live record to delete.
    pub fn delete(&mut self, kind: &str, id: &str, now_ms: u64) -> bool {
        self.get(kind, id).is_some() && self.write(kind, id, Value::Null, true, now_ms).is_ok()
    }

    fn write(
        &mut self,
        kind: &str,
        id: &str,
        value: Value,
        deleted: bool,
        now_ms: u64,
    ) -> Result<()> {
        if self.device.is_empty() {
            self.device = crate::random_id();
        }
        let mut clock = self.clock;
        if let Some(existing) = self.record(kind, id) {
            clock = clock.max(existing.updated);
        }
        clock.tick(now_ms);
        let record = Record {
            kind: kind.to_owned(),
            id: id.to_owned(),
            value,
            updated: clock,
            device: self.device.clone(),
            deleted,
        };
        record.check_content()?;
        self.clock = clock;
        self.insert(record);
        Ok(())
    }

    fn insert(&mut self, record: Record) {
        let kind = self.records.entry(record.kind.clone()).or_default();
        kind.insert(record.id.clone(), record);
    }

    fn record(&self, kind: &str, id: &str) -> Option<&Record> {
        self.records.get(kind)?.get(id)
    }

    pub fn get(&self, kind: &str, id: &str) -> Option<&Value> {
        self.record(kind, id)
            .filter(|r| !r.deleted)
            .map(|r| &r.value)
    }

    /// Records of one kind that are not deleted, ordered by id.
    pub fn live<'a>(&'a self, kind: &str) -> impl Iterator<Item = &'a Record> {
        let records = self.records.get(kind).into_iter().flat_map(|k| k.values());
        records.filter(|r| !r.deleted)
    }

    /// Everything, deletions included, ordered by kind and id.
    pub fn records(&self) -> impl Iterator<Item = &Record> {
        self.records.values().flat_map(|k| k.values())
    }

    pub fn merge(&mut self, other: &SyncState) -> MergeReport {
        let mut report = MergeReport::default();
        for theirs in other.records() {
            if theirs.check().is_err() {
                report.rejected += 1;
                continue;
            }
            self.clock = self.clock.max(theirs.updated);
            let newer = self
                .record(&theirs.kind, &theirs.id)
                .is_none_or(|mine| theirs.beats(mine));
            if newer {
                self.insert(theirs.clone());
                report.applied += 1;
            }
        }
        report
    }

    /// Forgets deletions older than `ttl_ms`. Returns how many.
    pub fn expire_tombstones(&mut self, now_ms: u64, ttl_ms: u64) -> usize {
        let mut removed = 0;
        self.records.retain(|_, records| {
            let before = records.len();
            records.retain(|_, r| !r.deleted || r.updated.wall_ms.saturating_add(ttl_ms) > now_ms);
            removed += before - records.len();
            !records.is_empty()
        });
        removed
    }
}
