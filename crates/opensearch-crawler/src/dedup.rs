use std::collections::HashSet;

use opensearch_index::Analyzer;

/// Exact (`BLAKE3`) and near-duplicate (`64-bit SimHash`) content deduplicator.
#[derive(Default)]
pub struct ContentDeduplicator {
    exact_hashes: HashSet<[u8; 32]>,
    simhashes: Vec<u64>,
    max_hamming: u32,
}

impl ContentDeduplicator {
    pub fn new(max_hamming: u32) -> Self {
        Self {
            exact_hashes: HashSet::new(),
            simhashes: Vec::new(),
            max_hamming,
        }
    }

    /// Returns `true` if `text` is a duplicate or near-duplicate of previously seen content;
    /// otherwise records its hashes and returns `false`.
    pub fn is_duplicate_and_record(&mut self, text: &str) -> bool {
        let exact = *blake3::hash(text.as_bytes()).as_bytes();
        if !self.exact_hashes.insert(exact) {
            return true;
        }

        let sh = simhash_64(text);
        if self
            .simhashes
            .iter()
            .any(|&existing| (existing ^ sh).count_ones() <= self.max_hamming)
        {
            return true;
        }
        self.simhashes.push(sh);
        false
    }
}

/// Computes a 64-bit SimHash over 3-word shingles using BLAKE3-hashed feature weights.
pub fn simhash_64(text: &str) -> u64 {
    let tokens = Analyzer::tokenize_terms(text);
    if tokens.is_empty() {
        return 0;
    }

    let mut weights = [0i64; 64];
    let window_iter = if tokens.len() >= 3 {
        tokens.windows(3).collect::<Vec<_>>()
    } else {
        vec![tokens.as_slice()]
    };

    for shingle in window_iter {
        let mut hasher = blake3::Hasher::new();
        for (i, w) in shingle.iter().enumerate() {
            if i > 0 {
                hasher.update(b" ");
            }
            hasher.update(w.as_bytes());
        }
        let digest = hasher.finalize();
        let h = u64::from_le_bytes(digest.as_bytes()[0..8].try_into().unwrap());
        for (bit, weight) in weights.iter_mut().enumerate() {
            if (h >> bit) & 1 == 1 {
                *weight += 1;
            } else {
                *weight -= 1;
            }
        }
    }

    let mut out = 0u64;
    for (bit, &w) in weights.iter().enumerate() {
        if w > 0 {
            out |= 1u64 << bit;
        }
    }
    out
}
