use roaring::RoaringBitmap;
use serde::{Deserialize, Serialize};

pub const BLOCK_SIZE: usize = 128;

/// Per-document term frequency breakdown across fields, plus body positions for phrase/proximity.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocPosting {
    pub doc_id: u32,
    pub tf_title: u16,
    pub tf_heading: u16,
    pub tf_url: u16,
    pub tf_anchor: u16,
    pub tf_body: u32,
    pub positions: Vec<u32>,
}

impl DocPosting {
    /// Upper-bound weighted term frequency for Block-Max WAND pruning.
    pub fn weighted_tf(&self) -> f32 {
        (self.tf_title as f32) * 5.0
            + (self.tf_heading as f32) * 3.0
            + (self.tf_url as f32) * 2.5
            + (self.tf_anchor as f32) * 2.0
            + (self.tf_body as f32) * 1.0
    }
}

/// A 128-document block with precomputed upper bounds for Block-Max WAND.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PostingBlock {
    pub max_doc_id: u32,
    pub max_weighted_tf: f32,
    pub postings: Vec<DocPosting>,
}

/// Complete postings list for a single term, combining a RoaringBitmap for fast boolean/filter
/// intersection and 128-doc blocks for Block-Max WAND scoring.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TermPostings {
    pub doc_freq: u32,
    pub bitmap: RoaringBitmap,
    pub blocks: Vec<PostingBlock>,
}

impl TermPostings {
    /// Appends a posting for `doc_id` (must be inserted in strictly increasing `doc_id` order).
    pub fn push(&mut self, posting: DocPosting) {
        self.doc_freq += 1;
        self.bitmap.insert(posting.doc_id);
        let wtf = posting.weighted_tf();

        if let Some(last) = self.blocks.last_mut() {
            if last.postings.len() < BLOCK_SIZE {
                last.max_doc_id = posting.doc_id;
                if wtf > last.max_weighted_tf {
                    last.max_weighted_tf = wtf;
                }
                last.postings.push(posting);
                return;
            }
        }

        self.blocks.push(PostingBlock {
            max_doc_id: posting.doc_id,
            max_weighted_tf: wtf,
            postings: vec![posting],
        });
    }

    /// The same postings less those of the documents in `gone`.
    pub fn without(self, gone: &RoaringBitmap) -> Self {
        let mut kept = Self::default();
        for posting in self.blocks.into_iter().flat_map(|b| b.postings) {
            if !gone.contains(posting.doc_id) {
                kept.push(posting);
            }
        }
        kept
    }

    /// Iterates over all postings in ascending `doc_id` order.
    pub fn iter(&self) -> impl Iterator<Item = &DocPosting> {
        self.blocks.iter().flat_map(|b| b.postings.iter())
    }
}
