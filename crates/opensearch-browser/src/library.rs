//! Everything the user has saved: pages read, files and notes, searchable by word and by meaning.

use std::collections::HashMap;

use opensearch_ai::{hybrid_search_rrf, AiError, Embedder, HybridSearchResult, Sq8VectorIndex};
use opensearch_index::{DocumentInput, IndexError, InvertedIndex, StoredDocument};
use opensearch_ranker::{Ranker, SearchResponse, SearchResult};

/// Text kept per document, so that answers can quote it.
const MAX_TEXT: usize = 400_000;

pub struct Library {
    index: InvertedIndex,
    vectors: Sq8VectorIndex,
    embedder: Box<dyn Embedder>,
    /// Full text by address.
    texts: HashMap<String, String>,
}

impl Library {
    pub fn new(embedder: Box<dyn Embedder>) -> Self {
        Self {
            index: InvertedIndex::new(),
            vectors: Sq8VectorIndex::new(embedder.dim()),
            embedder,
            texts: HashMap::new(),
        }
    }

    /// Saves documents, each replacing any earlier one with the same address.
    pub fn add_all(&mut self, documents: Vec<DocumentInput>) {
        if documents.is_empty() {
            return;
        }
        let replaced: std::collections::HashSet<&str> = documents
            .iter()
            .map(|d| d.url.as_str())
            .filter(|url| self.texts.contains_key(*url))
            .collect();
        if !replaced.is_empty() {
            let gone = self.index.remove_documents(|d| replaced.contains(d.url.as_str()));
            self.vectors.remove(&gone);
        }
        for document in documents {
            let text: String = document.body.chars().take(MAX_TEXT).collect();
            let opening: String = text.chars().take(4000).collect();
            let vector = self.embedder.embed(&format!("{} {} {opening}", document.title, document.headings));
            self.texts.insert(document.url.clone(), text);
            let id = self.index.add_document(document);
            let _ = self.vectors.insert(id, &vector);
        }
        let _ = self.index.commit_lexicon();
    }

    /// Erases every document that `matches`, and returns how many there were.
    pub fn forget(&mut self, matches: impl Fn(&StoredDocument) -> bool) -> usize {
        let addresses: Vec<String> =
            self.index.live_docs().filter(|d| matches(d)).map(|d| d.url.clone()).collect();
        let gone = self.index.remove_documents(matches);
        self.vectors.remove(&gone);
        for url in &addresses {
            self.texts.remove(url);
        }
        gone.len()
    }

    pub fn len(&self) -> usize {
        self.index.live_docs().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn text(&self, url: &str) -> Option<&str> {
        self.texts.get(url).map(String::as_str)
    }

    /// Saved documents, newest first.
    pub fn recent(&self) -> Vec<&StoredDocument> {
        let mut docs: Vec<_> = self.index.live_docs().collect();
        docs.sort_by_key(|d| std::cmp::Reverse(d.timestamp_unix));
        docs
    }

    pub fn words(&self, prefix: &str, limit: usize) -> Vec<String> {
        self.index.autocomplete(prefix, limit)
    }

    /// Documents with the words of `query`, then those that mean something similar.
    pub fn search(&self, query: &str, limit: usize) -> SearchResponse {
        let mut found = Ranker::search(&self.index, query, limit);
        // Operators such as site: ask for exact matches only.
        let is_plain = !query.contains([':', '"']) && !query.split_whitespace().any(|w| w.starts_with('-'));
        if is_plain {
            for near in self.near(query, 10) {
                if found.results.len() < limit && !found.results.iter().any(|r| r.url == near.url) {
                    found.results.push(SearchResult {
                        doc_id: near.doc_id,
                        url: near.url,
                        title: near.title,
                        snippet: near.snippet,
                        score: near.rrf_score,
                    });
                }
            }
        }
        found.total_hits = found.total_hits.max(found.results.len());
        found
    }

    /// The best documents for `query` by word and meaning together.
    pub fn near(&self, query: &str, limit: usize) -> Vec<HybridSearchResult> {
        let Ok(close) = self.vectors.search(&self.embedder.embed(query), limit * 3) else {
            return Vec::new();
        };
        let alike: Vec<u32> = close
            .into_iter()
            .filter(|(_, similarity)| *similarity >= self.embedder.threshold())
            .map(|(id, _)| id)
            .collect();
        hybrid_search_rrf(&self.index, &self.vectors, self.embedder.as_ref(), query, limit * 3)
            .unwrap_or_default()
            .into_iter()
            .filter(|r| alike.contains(&r.doc_id) || r.snippet.contains("<b>"))
            .take(limit)
            .collect()
    }

    /// Adds what `other` holds and this does not.
    pub fn merge(&mut self, other: Library) {
        if self.is_empty() {
            let embedder = std::mem::replace(&mut self.embedder, other.embedder);
            drop(embedder);
            self.index = other.index;
            self.vectors = other.vectors;
            self.texts = other.texts;
            return;
        }
        let missing: Vec<DocumentInput> = other
            .index
            .live_docs()
            .filter(|d| !self.texts.contains_key(&d.url))
            .map(|d| DocumentInput {
                url: d.url.clone(),
                domain: d.domain.clone(),
                title: d.title.clone(),
                headings: String::new(),
                anchor_text: String::new(),
                body: other.texts.get(&d.url).unwrap_or(&d.body_preview).clone(),
                filetype: d.filetype.clone(),
                timestamp_unix: d.timestamp_unix,
            })
            .collect();
        self.add_all(missing);
    }

    pub fn index_bytes(&self) -> Result<Vec<u8>, IndexError> {
        self.index.to_bytes().map(|b| b.to_vec())
    }

    pub fn texts(&self) -> &HashMap<String, String> {
        &self.texts
    }

    /// Rebuilds a library from its saved index and texts. Vectors are made again, which also
    /// brings documents saved by an older version up to date.
    pub fn restore(
        embedder: Box<dyn Embedder>,
        index: &[u8],
        texts: HashMap<String, String>,
    ) -> Result<Self, IndexError> {
        let mut library = Self::new(embedder);
        library.index = InvertedIndex::from_bytes(index)?;
        library.texts = texts;
        let documents: Vec<StoredDocument> = library.index.live_docs().cloned().collect();
        for doc in documents {
            // Versions before 0.2 kept only the opening of each document.
            let text = library.texts.entry(doc.url.clone()).or_insert(doc.body_preview);
            let opening: String = text.chars().take(4000).collect();
            let vector = library.embedder.embed(&format!("{} {opening}", doc.title));
            let _: Result<(), AiError> = library.vectors.insert(doc.doc_id, &vector);
        }
        Ok(library)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensearch_ai::LocalHashEmbedder;

    fn library() -> Library {
        Library::new(Box::<LocalHashEmbedder>::default())
    }

    fn page(url: &str, body: &str) -> DocumentInput {
        DocumentInput {
            url: url.to_string(),
            domain: crate::tabs::host_of(url).unwrap(),
            title: "Page".to_string(),
            headings: String::new(),
            anchor_text: String::new(),
            body: body.to_string(),
            filetype: "html".to_string(),
            timestamp_unix: 5,
        }
    }

    #[test]
    fn reading_a_page_again_replaces_it() {
        let mut lib = library();
        lib.add_all(vec![page("https://a.example/", "old words about otters")]);
        lib.add_all(vec![page("https://a.example/", "new words about badgers")]);
        assert_eq!(lib.len(), 1);
        assert_eq!(lib.search("badgers", 5).results.len(), 1);
        assert!(!lib.search("otters", 5).results.iter().any(|r| r.snippet.contains("otters")));
    }

    #[test]
    fn forgetting_erases_the_text() {
        let mut lib = library();
        lib.add_all(vec![page("https://a.example/", "alpha"), page("https://b.example/", "beta")]);
        assert_eq!(lib.forget(|d| d.domain == "a.example"), 1);
        assert_eq!(lib.text("https://a.example/"), None);
        assert_eq!(lib.len(), 1);
    }

    #[test]
    fn opening_the_vault_keeps_what_was_already_saved() {
        let mut stored = library();
        stored.add_all(vec![page("https://a.example/", "alpha")]);
        let stored = Library::restore(
            Box::<LocalHashEmbedder>::default(),
            &stored.index_bytes().unwrap(),
            stored.texts().clone(),
        )
        .unwrap();
        let mut current = library();
        current.add_all(vec![page("https://b.example/", "beta")]);
        current.merge(stored);
        assert_eq!(current.len(), 2);
        assert_eq!(current.search("alpha", 5).results[0].url, "https://a.example/");
        assert_eq!(current.search("beta", 5).results[0].url, "https://b.example/");
    }
}
