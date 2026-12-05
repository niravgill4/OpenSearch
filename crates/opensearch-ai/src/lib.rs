pub mod embedder;
pub mod error;
pub mod hybrid;
pub mod rag;
pub mod vector_index;

pub use embedder::{Embedder, LocalHashEmbedder};
pub use error::AiError;
pub use hybrid::{hybrid_search_rrf, HybridSearchResult};
pub use rag::{
    build_rag_prompt, sanitize_untrusted_context, synthesize_extractive_overview, AiOverview,
    LlmLifecycle,
};
pub use vector_index::{Sq8Vector, Sq8VectorIndex};
