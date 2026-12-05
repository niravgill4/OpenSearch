use fst::automaton::Str;
use fst::{Automaton, IntoStreamer, Map, MapBuilder, Streamer};

use crate::error::IndexError;

/// FST-backed term lexicon supporting O(1) term-to-ID lookup and sub-millisecond prefix autocomplete.
pub struct Lexicon {
    map: Map<Vec<u8>>,
}

impl Lexicon {
    /// Builds an empty lexicon.
    pub fn empty() -> Self {
        Self {
            map: Map::default(),
        }
    }

    /// Builds an FST lexicon from sorted `(term, term_id)` pairs.
    pub fn build<'a, I>(entries: I) -> Result<Self, IndexError>
    where
        I: IntoIterator<Item = (&'a str, u64)>,
    {
        let mut sorted: Vec<(&'a str, u64)> = entries.into_iter().collect();
        sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
        sorted.dedup_by(|a, b| a.0 == b.0);

        let mut builder = MapBuilder::memory();
        for (term, id) in sorted {
            builder.insert(term, id)?;
        }
        Ok(Self {
            map: builder.into_map(),
        })
    }

    /// Deserializes a lexicon from raw FST bytes.
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, IndexError> {
        Ok(Self {
            map: Map::new(bytes)?,
        })
    }

    /// Returns the underlying FST bytes for persistence.
    pub fn as_bytes(&self) -> &[u8] {
        self.map.as_fst().as_bytes()
    }

    /// Looks up the exact `term_id` for `term`.
    pub fn get(&self, term: &str) -> Option<u64> {
        self.map.get(term)
    }

    /// Returns up to `limit` `(term, term_id)` pairs matching `prefix`.
    pub fn autocomplete(&self, prefix: &str, limit: usize) -> Vec<(String, u64)> {
        let lower = prefix.to_lowercase();
        let aut = Str::new(&lower).starts_with();
        let mut stream = self.map.search(aut).into_stream();
        let mut results = Vec::with_capacity(limit.min(32));
        while let Some((k, v)) = stream.next() {
            if let Ok(s) = std::str::from_utf8(k) {
                results.push((s.to_string(), v));
                if results.len() >= limit {
                    break;
                }
            }
        }
        results
    }
}
