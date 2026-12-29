use opensearch_index::Analyzer;

/// Trait for local CPU/iGPU embedding models (e.g. `bge-small-en-v1.5` ONNX or `LocalHashEmbedder`).
pub trait Embedder: Send + Sync {
    fn dim(&self) -> usize;
    fn embed(&self, text: &str) -> Vec<f32>;
    /// The similarity from which two texts are about the same thing.
    fn threshold(&self) -> f32 {
        0.25
    }
}

/// Zero-dependency, sub-millisecond CPU embedder using BLAKE3 feature hashing over
/// word unigrams, bigrams, and character trigrams (L2-normalized).
pub struct LocalHashEmbedder {
    dim: usize,
}

impl Default for LocalHashEmbedder {
    fn default() -> Self {
        Self { dim: 384 }
    }
}

impl LocalHashEmbedder {
    pub fn new(dim: usize) -> Self {
        Self { dim }
    }

    fn add_feature(&self, vec: &mut [f32], feature: &[u8], weight: f32) {
        let hash = blake3::hash(feature);
        let bytes = hash.as_bytes();
        let idx = (u32::from_le_bytes(bytes[0..4].try_into().unwrap()) as usize) % self.dim;
        let sign = if bytes[4] & 1 == 0 { 1.0 } else { -1.0 };
        vec[idx] += sign * weight;
    }
}

impl Embedder for LocalHashEmbedder {
    fn dim(&self) -> usize {
        self.dim
    }

    fn embed(&self, text: &str) -> Vec<f32> {
        let mut vec = vec![0.0f32; self.dim];
        let tokens = Analyzer::tokenize_terms(text);

        for tok in &tokens {
            self.add_feature(&mut vec, tok.as_bytes(), 1.0);
            // Character 3-grams for morphological / subword similarity
            let chars: Vec<char> = tok.chars().collect();
            if chars.len() >= 3 {
                for tri in chars.windows(3) {
                    let s: String = tri.iter().collect();
                    self.add_feature(&mut vec, s.as_bytes(), 0.4);
                }
            }
        }

        for pair in tokens.windows(2) {
            let bigram = format!("{} {}", pair[0], pair[1]);
            self.add_feature(&mut vec, bigram.as_bytes(), 0.8);
        }

        let norm = vec.iter().map(|x| x * x).sum::<f32>().sqrt();
        if norm > 1e-8 {
            for x in &mut vec {
                *x /= norm;
            }
        }
        vec
    }
}
