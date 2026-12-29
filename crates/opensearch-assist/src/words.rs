//! Search by meaning without a model server: "car" finds "automobile".
//!
//! The vector of a text is the weighted average of the vectors of its words (GloVe, see
//! `assets/ATTRIBUTION.md`), with common words counting for little ("smooth inverse
//! frequency"). Words that are not in the list, such as most names, are matched by their
//! spelling in a separate part of the vector.

use std::collections::HashMap;
use std::f32::consts::EULER_GAMMA;
use std::sync::OnceLock;

use opensearch_ai::Embedder;

use crate::text::{is_stop_word, words};

const ASSET: &[u8] = include_bytes!("../assets/words.bin.zst");
/// The unpacked asset is about 5.4 MB.
const MAX_UNPACKED: usize = 8 * 1024 * 1024;

/// Numbers per word in the asset.
const WORD_DIMS: usize = 100;
/// Numbers used for the spelling of unknown words.
const SPELLING_DIMS: usize = 128;
/// How much an unknown word counts beside a known one.
const SPELLING_SHARE: f32 = 0.6;
const STOP_WORD_WEIGHT: f32 = 0.15;
const SIF_A: f32 = 1e-3;
/// Words read from one text.
const MAX_WORDS: usize = 20_000;
/// Chosen on `tests/data/meaning_dev.tsv`: keeps 27 of 30 related pairs and lets through
/// about 2% of unrelated ones. `tests/meaning.rs` prints the figures.
const THRESHOLD: f32 = 0.40;

struct WordModel {
    /// Word to rank: 0 is the most frequent.
    ranks: HashMap<Box<str>, u32>,
    vectors: Vec<i8>,
    /// One over the length of each vector.
    scales: Vec<f32>,
}

impl WordModel {
    fn parse(packed: &[u8]) -> Option<Self> {
        let raw = zstd::bulk::decompress(packed, MAX_UNPACKED).ok()?;
        let number = |at: usize| -> Option<usize> {
            let bytes = raw.get(at..at + 4)?.try_into().ok()?;
            usize::try_from(u32::from_le_bytes(bytes)).ok()
        };
        if raw.get(..4)? != b"OSWV" || number(4)? != 1 || number(12)? != WORD_DIMS {
            return None;
        }
        let count = number(8)?;
        let text_end = 20usize.checked_add(number(16)?)?;
        let text = std::str::from_utf8(raw.get(20..text_end)?).ok()?;
        let body = raw.get(text_end..)?;
        if count.checked_mul(WORD_DIMS)? != body.len() {
            return None;
        }
        let ranks: HashMap<Box<str>, u32> = text
            .split('\n')
            .zip(0u32..)
            .map(|(word, rank)| (word.into(), rank))
            .collect();
        if ranks.len() != count {
            return None;
        }
        let vectors: Vec<i8> = body.iter().map(|&b| i8::from_le_bytes([b])).collect();
        let scales = vectors
            .as_chunks::<WORD_DIMS>()
            .0
            .iter()
            .map(|v| {
                let length = v.iter().map(|&x| f32::from(x).powi(2)).sum::<f32>().sqrt();
                if length > 0.0 {
                    1.0 / length
                } else {
                    0.0
                }
            })
            .collect();
        Some(Self {
            ranks,
            vectors,
            scales,
        })
    }

    /// The word list, unpacked on first use and shared. Empty if the asset is damaged, which
    /// leaves matching by spelling only.
    fn shared() -> &'static WordModel {
        static MODEL: OnceLock<WordModel> = OnceLock::new();
        MODEL.get_or_init(|| {
            Self::parse(ASSET).unwrap_or_else(|| WordModel {
                ranks: HashMap::new(),
                vectors: Vec::new(),
                scales: Vec::new(),
            })
        })
    }
}

/// An [`Embedder`] that knows 50,000 English words. It needs no network and no model server.
#[derive(Clone, Copy)]
pub struct StaticEmbedder {
    model: &'static WordModel,
}

impl Default for StaticEmbedder {
    fn default() -> Self {
        Self::new()
    }
}

impl StaticEmbedder {
    pub fn new() -> Self {
        Self {
            model: WordModel::shared(),
        }
    }

    /// How many words have a meaning vector.
    pub fn vocabulary_len(&self) -> usize {
        self.model.ranks.len()
    }
}

impl Embedder for StaticEmbedder {
    fn dim(&self) -> usize {
        WORD_DIMS + SPELLING_DIMS
    }

    /// A vector of length 1, or all zeros for text with no letters or digits.
    fn embed(&self, text: &str) -> Vec<f32> {
        let mut out = vec![0.0f32; WORD_DIMS + SPELLING_DIMS];
        let (meaning, spelling) = out.split_at_mut(WORD_DIMS);
        // Zipf's law: the word of rank r makes up about 1 / (r * harmonic) of all text.
        let harmonic = (self.model.ranks.len().max(2) as f32).ln() + EULER_GAMMA;
        for word in words(text).take(MAX_WORDS) {
            let stop = is_stop_word(&word);
            match self.model.ranks.get(word.as_str()) {
                Some(&rank) => {
                    let at = rank as usize;
                    let frequency = 1.0 / ((rank + 1) as f32 * harmonic);
                    let mut weight = SIF_A / (SIF_A + frequency);
                    if stop {
                        weight *= STOP_WORD_WEIGHT;
                    }
                    weight *= self.model.scales[at];
                    let vector = &self.model.vectors[at * WORD_DIMS..][..WORD_DIMS];
                    for (sum, &x) in meaning.iter_mut().zip(vector) {
                        *sum += weight * f32::from(x);
                    }
                }
                None if !stop => add_spelling(spelling, &word, SPELLING_SHARE),
                None => {}
            }
        }
        normalise(&mut out);
        out
    }

    fn threshold(&self) -> f32 {
        THRESHOLD
    }
}

fn normalise(vector: &mut [f32]) {
    let length = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
    if length > 1e-8 {
        for x in vector {
            *x /= length;
        }
    }
}

/// Adds `weight` times the unit vector of a word's spelling: the word itself and each run of
/// three characters in it, scattered over the buckets by a fixed hash.
fn add_spelling(sum: &mut [f32], word: &str, weight: f32) {
    let marked: Vec<char> = std::iter::once('<')
        .chain(word.chars())
        .chain(std::iter::once('>'))
        .collect();
    let mut own = [0.0f32; SPELLING_DIMS];
    let mut add = |feature: &[char], amount: f32| {
        let hash = hash(feature);
        let sign = if hash & (1 << 63) == 0 { 1.0 } else { -1.0 };
        own[(hash % SPELLING_DIMS as u64) as usize] += sign * amount;
    };
    add(&marked, 1.0);
    let runs = marked.len().saturating_sub(2);
    for run in marked.windows(3) {
        add(run, 1.0 / (runs as f32).sqrt());
    }
    normalise(&mut own);
    for (s, x) in sum.iter_mut().zip(own) {
        *s += weight * x;
    }
}

/// FNV-1a with a final mix, so that every bit depends on the whole input.
fn hash(chars: &[char]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for c in chars {
        for byte in u32::from(*c).to_le_bytes() {
            h = (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h ^= h >> 32;
    h = h.wrapping_mul(0xd6e8_feb8_6659_fd93);
    h ^ (h >> 32)
}
