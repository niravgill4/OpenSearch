use std::cmp::Ordering;

use opensearch_vault::{Vault, PAGE_PAYLOAD_SIZE};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::AiError;

const AI_INDEX_MAGIC: &[u8; 4] = b"OSA1";

/// 8-bit Scalar Quantized vector (`4x` memory reduction vs `f32`: 384 bytes for 384 dims).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sq8Vector {
    pub doc_id: u32,
    pub min_val: f32,
    pub scale: f32,
    pub quantized: Vec<u8>,
}

impl Sq8Vector {
    pub fn quantize(doc_id: u32, vec: &[f32]) -> Self {
        let mut min_val = f32::INFINITY;
        let mut max_val = f32::NEG_INFINITY;
        for &v in vec {
            if v < min_val {
                min_val = v;
            }
            if v > max_val {
                max_val = v;
            }
        }
        let span = (max_val - min_val).max(1e-8);
        let scale = span / 255.0;
        let quantized = vec
            .iter()
            .map(|&v| ((v - min_val) / scale).round().clamp(0.0, 255.0) as u8)
            .collect();

        Self {
            doc_id,
            min_val,
            scale,
            quantized,
        }
    }

    /// Computes approximate cosine similarity against an L2-normalized `query` vector.
    pub fn cosine_similarity(&self, query: &[f32]) -> f32 {
        let mut dot = 0.0f32;
        let mut norm_v = 0.0f32;
        let mut norm_q = 0.0f32;

        for (&q_byte, &q_val) in self.quantized.iter().zip(query.iter()) {
            let v = self.min_val + (q_byte as f32) * self.scale;
            dot += v * q_val;
            norm_v += v * v;
            norm_q += q_val * q_val;
        }
        let denom = (norm_v.sqrt() * norm_q.sqrt()).max(1e-8);
        dot / denom
    }
}

/// Memory-efficient SQ8 vector index with encrypted `opensearch-vault` persistence.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Sq8VectorIndex {
    dim: usize,
    entries: Vec<Sq8Vector>,
}

impl Sq8VectorIndex {
    pub fn new(dim: usize) -> Self {
        Self {
            dim,
            entries: Vec::new(),
        }
    }

    pub fn dim(&self) -> usize {
        self.dim
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Quantizes and inserts a vector for `doc_id`.
    pub fn insert(&mut self, doc_id: u32, vec: &[f32]) -> Result<(), AiError> {
        if vec.len() != self.dim {
            return Err(AiError::DimensionMismatch {
                expected: self.dim,
                actual: vec.len(),
            });
        }
        self.entries.push(Sq8Vector::quantize(doc_id, vec));
        Ok(())
    }

    pub fn remove(&mut self, doc_ids: &[u32]) {
        self.entries.retain(|e| !doc_ids.contains(&e.doc_id));
    }

    /// Returns top-`k` `(doc_id, cosine_similarity)` pairs.
    pub fn search(&self, query: &[f32], top_k: usize) -> Result<Vec<(u32, f32)>, AiError> {
        if query.len() != self.dim {
            return Err(AiError::DimensionMismatch {
                expected: self.dim,
                actual: query.len(),
            });
        }
        let mut scored: Vec<(u32, f32)> = self
            .entries
            .iter()
            .map(|e| (e.doc_id, e.cosine_similarity(query)))
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
        scored.truncate(top_k);
        Ok(scored)
    }

    /// Encrypts and writes the SQ8 vector index into `vault` starting at `start_page`.
    pub fn save_to_vault(&self, vault: &mut Vault, start_page: u64) -> Result<(), AiError> {
        let payload = Zeroizing::new(bincode::serialize(self)?);
        let total_len = payload.len() as u64;

        let mut framed = Zeroizing::new(Vec::with_capacity(12 + payload.len()));
        framed.extend_from_slice(AI_INDEX_MAGIC);
        framed.extend_from_slice(&total_len.to_le_bytes());
        framed.extend_from_slice(&payload);

        let needed_end = start_page as usize + framed.len().div_ceil(PAGE_PAYLOAD_SIZE);
        while (vault.page_count() as usize) < needed_end {
            vault.allocate_page()?;
        }

        for (i, chunk) in framed.chunks(PAGE_PAYLOAD_SIZE).enumerate() {
            let mut page_buf = Zeroizing::new([0u8; PAGE_PAYLOAD_SIZE]);
            page_buf[..chunk.len()].copy_from_slice(chunk);
            vault.write_page(start_page + i as u64, &page_buf)?;
        }
        vault.commit()?;
        Ok(())
    }

    /// Loads and decrypts an `Sq8VectorIndex` from `vault` starting at `start_page`.
    pub fn load_from_vault(vault: &mut Vault, start_page: u64) -> Result<Self, AiError> {
        if vault.page_count() <= start_page {
            return Err(AiError::CorruptHeader);
        }
        let first = vault.read_page(start_page)?;
        if &first[0..4] != AI_INDEX_MAGIC {
            return Err(AiError::CorruptHeader);
        }
        let total_len = u64::from_le_bytes(first[4..12].try_into().unwrap()) as usize;
        let needed_pages = (12 + total_len).div_ceil(PAGE_PAYLOAD_SIZE);
        if (vault.page_count() as usize) < start_page as usize + needed_pages {
            return Err(AiError::CorruptHeader);
        }

        let mut framed = Zeroizing::new(Vec::with_capacity(needed_pages * PAGE_PAYLOAD_SIZE));
        framed.extend_from_slice(first.as_slice());
        for i in 1..needed_pages {
            let page = vault.read_page(start_page + i as u64)?;
            framed.extend_from_slice(page.as_slice());
        }

        Ok(bincode::deserialize(&framed[12..12 + total_len])?)
    }
}
