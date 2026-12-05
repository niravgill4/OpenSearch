/// Document field categories for BM25F weighting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    Title,
    Heading,
    Url,
    Anchor,
    Body,
}

/// A single normalized token with its ordinal position in the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub term: String,
    pub position: u32,
}

/// Fast, allocation-conscious text analyzer for indexing and query parsing.
pub struct Analyzer;

impl Analyzer {
    /// Tokenizes `text` into lowercase alphanumeric tokens with ordinal positions.
    pub fn tokenize(text: &str) -> Vec<Token> {
        let mut tokens = Vec::new();
        let mut current = String::new();
        let mut pos = 0u32;

        for ch in text.chars() {
            if ch.is_alphanumeric() {
                for lc in ch.to_lowercase() {
                    current.push(lc);
                }
            } else if !current.is_empty() {
                tokens.push(Token {
                    term: std::mem::take(&mut current),
                    position: pos,
                });
                pos += 1;
            }
        }

        if !current.is_empty() {
            tokens.push(Token {
                term: current,
                position: pos,
            });
        }

        tokens
    }

    /// Tokenizes `text` into unique or sequential normalized terms without positions.
    pub fn tokenize_terms(text: &str) -> Vec<String> {
        Self::tokenize(text).into_iter().map(|t| t.term).collect()
    }
}
