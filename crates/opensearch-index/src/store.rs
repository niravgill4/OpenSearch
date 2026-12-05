use std::collections::HashMap;

use opensearch_vault::{Vault, PAGE_PAYLOAD_SIZE};
use roaring::RoaringBitmap;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::analyzer::Analyzer;
use crate::error::IndexError;
use crate::lexicon::Lexicon;
use crate::postings::{DocPosting, TermPostings};

const INDEX_MAGIC: &[u8; 4] = b"OSI1";

/// Input document submitted to the local search index.
#[derive(Debug, Clone)]
pub struct DocumentInput {
    pub url: String,
    pub domain: String,
    pub title: String,
    pub headings: String,
    pub anchor_text: String,
    pub body: String,
    pub filetype: String,
    pub timestamp_unix: u64,
}

/// Stored metadata and field lengths for a single indexed document.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StoredDocument {
    pub doc_id: u32,
    pub url: String,
    pub domain: String,
    pub title: String,
    pub body_preview: String,
    pub filetype: String,
    pub timestamp_unix: u64,
    pub len_title: u32,
    pub len_heading: u32,
    pub len_url: u32,
    pub len_anchor: u32,
    pub len_body: u32,
    pub pagerank: f32,
}

/// Average field lengths across the corpus for BM25F normalization.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CorpusStats {
    pub total_docs: u64,
    pub sum_title: u64,
    pub sum_heading: u64,
    pub sum_url: u64,
    pub sum_anchor: u64,
    pub sum_body: u64,
}

impl CorpusStats {
    pub fn avg_title(&self) -> f32 {
        (self.sum_title as f32 / self.total_docs.max(1) as f32).max(1.0)
    }
    pub fn avg_heading(&self) -> f32 {
        (self.sum_heading as f32 / self.total_docs.max(1) as f32).max(1.0)
    }
    pub fn avg_url(&self) -> f32 {
        (self.sum_url as f32 / self.total_docs.max(1) as f32).max(1.0)
    }
    pub fn avg_anchor(&self) -> f32 {
        (self.sum_anchor as f32 / self.total_docs.max(1) as f32).max(1.0)
    }
    pub fn avg_body(&self) -> f32 {
        (self.sum_body as f32 / self.total_docs.max(1) as f32).max(1.0)
    }
}

#[derive(Serialize, Deserialize)]
struct SerializedIndex {
    stats: CorpusStats,
    docs: Vec<StoredDocument>,
    terms: Vec<String>,
    postings: Vec<TermPostings>,
    domain_bitmaps: HashMap<String, RoaringBitmap>,
    filetype_bitmaps: HashMap<String, RoaringBitmap>,
    lexicon_bytes: Vec<u8>,
}

/// Local encrypted-persistable inverted index with FST lexicon and RoaringBitmap filters.
pub struct InvertedIndex {
    pub stats: CorpusStats,
    pub docs: Vec<StoredDocument>,
    terms: Vec<String>,
    term_to_id: HashMap<String, u64>,
    postings: Vec<TermPostings>,
    domain_bitmaps: HashMap<String, RoaringBitmap>,
    filetype_bitmaps: HashMap<String, RoaringBitmap>,
    lexicon: Lexicon,
}

impl Default for InvertedIndex {
    fn default() -> Self {
        Self::new()
    }
}

impl InvertedIndex {
    pub fn new() -> Self {
        Self {
            stats: CorpusStats::default(),
            docs: Vec::new(),
            terms: Vec::new(),
            term_to_id: HashMap::new(),
            postings: Vec::new(),
            domain_bitmaps: HashMap::new(),
            filetype_bitmaps: HashMap::new(),
            lexicon: Lexicon::empty(),
        }
    }

    /// Indexes a document into memory and updates field statistics and filter bitmaps.
    pub fn add_document(&mut self, input: DocumentInput) -> u32 {
        let doc_id = self.docs.len() as u32;

        let title_tokens = Analyzer::tokenize(&input.title);
        let heading_tokens = Analyzer::tokenize(&input.headings);
        let url_tokens = Analyzer::tokenize(&input.url);
        let anchor_tokens = Analyzer::tokenize(&input.anchor_text);
        let body_tokens = Analyzer::tokenize(&input.body);

        let len_title = title_tokens.len() as u32;
        let len_heading = heading_tokens.len() as u32;
        let len_url = url_tokens.len() as u32;
        let len_anchor = anchor_tokens.len() as u32;
        let len_body = body_tokens.len() as u32;

        self.stats.total_docs += 1;
        self.stats.sum_title += len_title as u64;
        self.stats.sum_heading += len_heading as u64;
        self.stats.sum_url += len_url as u64;
        self.stats.sum_anchor += len_anchor as u64;
        self.stats.sum_body += len_body as u64;

        let mut per_term: HashMap<String, DocPosting> = HashMap::new();

        for t in title_tokens {
            let p = ensure_posting(&mut per_term, t.term, doc_id);
            p.tf_title = p.tf_title.saturating_add(1);
        }
        for t in heading_tokens {
            let p = ensure_posting(&mut per_term, t.term, doc_id);
            p.tf_heading = p.tf_heading.saturating_add(1);
        }
        for t in url_tokens {
            let p = ensure_posting(&mut per_term, t.term, doc_id);
            p.tf_url = p.tf_url.saturating_add(1);
        }
        for t in anchor_tokens {
            let p = ensure_posting(&mut per_term, t.term, doc_id);
            p.tf_anchor = p.tf_anchor.saturating_add(1);
        }
        for t in body_tokens {
            let p = ensure_posting(&mut per_term, t.term, doc_id);
            p.tf_body = p.tf_body.saturating_add(1);
            p.positions.push(t.position);
        }

        for (term, posting) in per_term {
            let term_id = if let Some(&id) = self.term_to_id.get(&term) {
                id as usize
            } else {
                let id = self.terms.len();
                self.terms.push(term.clone());
                self.term_to_id.insert(term, id as u64);
                self.postings.push(TermPostings::default());
                id
            };
            self.postings[term_id].push(posting);
        }

        let domain_lower = input.domain.to_lowercase();
        self.domain_bitmaps
            .entry(domain_lower.clone())
            .or_default()
            .insert(doc_id);

        let filetype_lower = input.filetype.to_lowercase();
        self.filetype_bitmaps
            .entry(filetype_lower.clone())
            .or_default()
            .insert(doc_id);

        let body_preview: String = input.body.chars().take(500).collect();

        self.docs.push(StoredDocument {
            doc_id,
            url: input.url,
            domain: domain_lower,
            title: input.title,
            body_preview,
            filetype: filetype_lower,
            timestamp_unix: input.timestamp_unix,
            len_title,
            len_heading,
            len_url,
            len_anchor,
            len_body,
            pagerank: 0.0,
        });

        doc_id
    }

    /// Rebuilds the FST lexicon from all indexed terms for `< 1 ms` autocomplete & lookup.
    pub fn commit_lexicon(&mut self) -> Result<(), IndexError> {
        let entries = self
            .terms
            .iter()
            .enumerate()
            .map(|(id, term)| (term.as_str(), id as u64));
        self.lexicon = Lexicon::build(entries)?;
        Ok(())
    }

    /// Returns up to `limit` autocomplete suggestions for `prefix`.
    pub fn autocomplete(&self, prefix: &str, limit: usize) -> Vec<String> {
        self.lexicon
            .autocomplete(prefix, limit)
            .into_iter()
            .map(|(term, _)| term)
            .collect()
    }

    /// Looks up postings for `term` via the FST lexicon (falling back to map if uncommitted).
    pub fn lookup_term(&self, term: &str) -> Option<&TermPostings> {
        let id = self
            .lexicon
            .get(term)
            .or_else(|| self.term_to_id.get(term).copied())?;
        self.postings.get(id as usize)
    }

    /// Returns the `RoaringBitmap` of documents matching `domain` (e.g. `site:example.com`).
    pub fn filter_by_domain(&self, domain: &str) -> Option<&RoaringBitmap> {
        self.domain_bitmaps.get(&domain.to_lowercase())
    }

    /// Returns the `RoaringBitmap` of documents matching `filetype` (e.g. `filetype:pdf`).
    pub fn filter_by_filetype(&self, filetype: &str) -> Option<&RoaringBitmap> {
        self.filetype_bitmaps.get(&filetype.to_lowercase())
    }

    /// Updates PageRank scores for all documents.
    pub fn set_pageranks(&mut self, scores: &[f32]) {
        for (doc, &pr) in self.docs.iter_mut().zip(scores.iter()) {
            doc.pagerank = pr;
        }
    }

    /// Serializes the entire index into encrypted 64 KiB pages inside `vault`.
    pub fn save_to_vault(&self, vault: &mut Vault) -> Result<(), IndexError> {
        let snapshot = SerializedIndex {
            stats: self.stats.clone(),
            docs: self.docs.clone(),
            terms: self.terms.clone(),
            postings: self.postings.clone(),
            domain_bitmaps: self.domain_bitmaps.clone(),
            filetype_bitmaps: self.filetype_bitmaps.clone(),
            lexicon_bytes: self.lexicon.as_bytes().to_vec(),
        };
        let payload = Zeroizing::new(bincode::serialize(&snapshot)?);
        let total_len = payload.len() as u64;

        let mut framed = Zeroizing::new(Vec::with_capacity(12 + payload.len()));
        framed.extend_from_slice(INDEX_MAGIC);
        framed.extend_from_slice(&total_len.to_le_bytes());
        framed.extend_from_slice(&payload);

        let needed_pages = framed.len().div_ceil(PAGE_PAYLOAD_SIZE);
        while (vault.page_count() as usize) < needed_pages {
            vault.allocate_page()?;
        }

        for (page_idx, chunk) in framed.chunks(PAGE_PAYLOAD_SIZE).enumerate() {
            let mut page_buf = Zeroizing::new([0u8; PAGE_PAYLOAD_SIZE]);
            page_buf[..chunk.len()].copy_from_slice(chunk);
            vault.write_page(page_idx as u64, &page_buf)?;
        }
        vault.commit()?;
        Ok(())
    }

    /// Loads and decrypts an `InvertedIndex` from `vault`.
    pub fn load_from_vault(vault: &mut Vault) -> Result<Self, IndexError> {
        if vault.page_count() == 0 {
            return Err(IndexError::CorruptHeader);
        }

        let first = vault.read_page(0)?;
        if &first[0..4] != INDEX_MAGIC {
            return Err(IndexError::CorruptHeader);
        }
        let total_len = u64::from_le_bytes(first[4..12].try_into().unwrap()) as usize;
        let needed_pages = (12 + total_len).div_ceil(PAGE_PAYLOAD_SIZE);
        if (vault.page_count() as usize) < needed_pages {
            return Err(IndexError::CorruptHeader);
        }

        let mut framed = Zeroizing::new(Vec::with_capacity(needed_pages * PAGE_PAYLOAD_SIZE));
        framed.extend_from_slice(first.as_slice());
        for page_idx in 1..needed_pages {
            let page = vault.read_page(page_idx as u64)?;
            framed.extend_from_slice(page.as_slice());
        }

        let snapshot: SerializedIndex = bincode::deserialize(&framed[12..12 + total_len])?;
        let mut term_to_id = HashMap::with_capacity(snapshot.terms.len());
        for (i, t) in snapshot.terms.iter().enumerate() {
            term_to_id.insert(t.clone(), i as u64);
        }
        let lexicon = if snapshot.lexicon_bytes.is_empty() {
            Lexicon::empty()
        } else {
            Lexicon::from_bytes(snapshot.lexicon_bytes)?
        };

        Ok(Self {
            stats: snapshot.stats,
            docs: snapshot.docs,
            terms: snapshot.terms,
            term_to_id,
            postings: snapshot.postings,
            domain_bitmaps: snapshot.domain_bitmaps,
            filetype_bitmaps: snapshot.filetype_bitmaps,
            lexicon,
        })
    }
}

fn ensure_posting(
    map: &mut HashMap<String, DocPosting>,
    term: String,
    doc_id: u32,
) -> &mut DocPosting {
    map.entry(term).or_insert_with(|| DocPosting {
        doc_id,
        tf_title: 0,
        tf_heading: 0,
        tf_url: 0,
        tf_anchor: 0,
        tf_body: 0,
        positions: Vec::new(),
    })
}
