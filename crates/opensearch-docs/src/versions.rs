//! Page time machine: compressed text snapshots per URL, and diffs between them.

use std::collections::BTreeMap;
use std::io::Read;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use similar::{capture_diff_slices_deadline, Algorithm, DiffOp};
use url::Url;

use crate::text::truncate_bytes;
use crate::DocsError;

const MAX_SNAPSHOT_BYTES: usize = 2 << 20;
const MAX_DIFF_UNITS: usize = 50_000;
const DIFF_DEADLINE: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Snapshot {
    taken: u64,
    hash: String,
    #[serde(with = "base64_bytes")]
    data: Vec<u8>,
}

mod base64_bytes {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use serde::{de::Error, Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(data: &[u8], s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&STANDARD.encode(data))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        STANDARD
            .decode(String::deserialize(d)?)
            .map_err(D::Error::custom)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VersionInfo {
    pub taken: u64,
    /// Size on disk, compressed.
    pub bytes: usize,
}

/// Snapshots per URL, oldest first. Fragments are ignored in URLs.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PageVersions {
    pages: BTreeMap<String, Vec<Snapshot>>,
    pub max_per_page: usize,
    pub max_total_bytes: usize,
}

impl Default for PageVersions {
    fn default() -> Self {
        Self::new(20, 64 << 20)
    }
}

impl PageVersions {
    pub fn new(max_per_page: usize, max_total_bytes: usize) -> Self {
        Self {
            pages: BTreeMap::new(),
            max_per_page,
            max_total_bytes,
        }
    }

    /// Stores `text` unless it equals the latest snapshot or cannot fit the
    /// caps. `taken` is in Unix seconds. Returns whether it was stored.
    pub fn record(&mut self, url: &str, text: &str, taken: u64) -> bool {
        let key = key(url);
        let text = truncate_bytes(text, MAX_SNAPSHOT_BYTES);
        let hash = blake3::hash(text.as_bytes()).to_hex().to_string();
        let latest = self.pages.get(&key).and_then(|s| s.last());
        if self.max_per_page == 0 || latest.is_some_and(|s| s.hash == hash) {
            return false;
        }
        let Ok(data) = zstd::encode_all(text.as_bytes(), 9) else {
            return false;
        };
        if data.len() > self.max_total_bytes {
            return false;
        }
        let snapshots = self.pages.entry(key).or_default();
        snapshots.push(Snapshot { taken, hash, data });
        let excess = snapshots.len().saturating_sub(self.max_per_page);
        snapshots.drain(..excess);
        self.evict();
        true
    }

    fn evict(&mut self) {
        let mut total = self.total_bytes();
        while total > self.max_total_bytes {
            let oldest = self
                .pages
                .iter()
                .min_by_key(|(_, s)| s.first().map(|f| f.taken));
            let Some(key) = oldest.map(|(k, _)| k.clone()) else {
                return;
            };
            let Some(snapshots) = self.pages.get_mut(&key) else {
                return;
            };
            if !snapshots.is_empty() {
                total -= snapshots.remove(0).data.len();
            }
            if snapshots.is_empty() {
                self.pages.remove(&key);
            }
        }
    }

    pub fn list(&self, url: &str) -> Vec<VersionInfo> {
        let snapshots = self.pages.get(&key(url)).into_iter().flatten();
        snapshots
            .map(|s| VersionInfo {
                taken: s.taken,
                bytes: s.data.len(),
            })
            .collect()
    }

    /// The text of the snapshot at `index` in [`list`](Self::list) order.
    pub fn text(&self, url: &str, index: usize) -> Result<String, DocsError> {
        let snapshot = self
            .pages
            .get(&key(url))
            .and_then(|s| s.get(index))
            .ok_or(DocsError::NotFound)?;
        let mut text = String::new();
        zstd::Decoder::new(&snapshot.data[..])?
            .take(MAX_SNAPSHOT_BYTES as u64)
            .read_to_string(&mut text)?;
        Ok(text)
    }

    pub fn forget(&mut self, url: &str) {
        self.pages.remove(&key(url));
    }

    /// Forgets the versions for which `matches` holds, given their address and when they were taken.
    pub fn forget_where(&mut self, matches: impl Fn(&str, u64) -> bool) {
        for (url, versions) in &mut self.pages {
            versions.retain(|v| !matches(url, v.taken));
        }
        self.pages.retain(|_, versions| !versions.is_empty());
    }

    pub fn total_bytes(&self) -> usize {
        self.pages.values().flatten().map(|s| s.data.len()).sum()
    }
}

fn key(url: &str) -> String {
    match Url::parse(url) {
        Ok(mut parsed) => {
            parsed.set_fragment(None);
            parsed.into()
        }
        Err(_) => url.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffKind {
    Same,
    Added,
    Removed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffBlock {
    pub kind: DiffKind,
    pub text: String,
}

#[derive(Clone, Copy)]
struct Unit<'a> {
    sentence: &'a str,
    ends_paragraph: bool,
}

/// Sentence-level differences, with adjacent sentences of one kind merged.
pub fn diff(old: &str, new: &str) -> Vec<DiffBlock> {
    let (old, new) = (units(old), units(new));
    let ops = capture_diff_slices_deadline(
        Algorithm::Myers,
        &old.iter().map(|u| u.sentence).collect::<Vec<_>>(),
        &new.iter().map(|u| u.sentence).collect::<Vec<_>>(),
        Some(Instant::now() + DIFF_DEADLINE),
    );
    let mut blocks = Vec::new();
    for op in ops {
        let (old_range, new_range) = (op.old_range(), op.new_range());
        match op {
            DiffOp::Equal { .. } => push(&mut blocks, DiffKind::Same, &new[new_range]),
            _ => {
                push(&mut blocks, DiffKind::Removed, &old[old_range]);
                push(&mut blocks, DiffKind::Added, &new[new_range]);
            }
        }
    }
    blocks
}

fn push(blocks: &mut Vec<DiffBlock>, kind: DiffKind, units: &[Unit]) {
    if units.is_empty() {
        return;
    }
    let mut text = String::new();
    for (i, unit) in units.iter().enumerate() {
        text.push_str(unit.sentence);
        if i + 1 < units.len() {
            text.push(if unit.ends_paragraph { '\n' } else { ' ' });
        }
    }
    blocks.push(DiffBlock { kind, text });
}

fn units(text: &str) -> Vec<Unit<'_>> {
    let mut units: Vec<Unit> = Vec::new();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let mut start = 0;
        let mut chars = line.char_indices().peekable();
        while let Some((at, c)) = chars.next() {
            let next_is_space = chars.peek().is_some_and(|(_, n)| n.is_whitespace());
            if matches!(c, '。' | '！' | '？') || (matches!(c, '.' | '!' | '?') && next_is_space)
            {
                let end = at + c.len_utf8();
                units.push(Unit {
                    sentence: line[start..end].trim(),
                    ends_paragraph: false,
                });
                start = end;
            }
        }
        let rest = line[start..].trim();
        if !rest.is_empty() {
            units.push(Unit {
                sentence: rest,
                ends_paragraph: true,
            });
        } else if let Some(last) = units.last_mut() {
            last.ends_paragraph = true;
        }
        if units.len() >= MAX_DIFF_UNITS {
            units.truncate(MAX_DIFF_UNITS);
            break;
        }
    }
    units
}
