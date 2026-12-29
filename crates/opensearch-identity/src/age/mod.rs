//! Proof of age without saying who you are, as the European Union's age verification profile
//! lays down (ageverification.dev, Annex A).
//!
//! An issuer that knows the user's age, such as a government or a bank, gives out a batch of
//! small signed documents that say only "over 18". Each belongs to a key of its own and is shown
//! to one website, once, so websites cannot tell that two visits were the same person. An
//! issuer working together with a website still could: hiding that as well needs the profile's
//! zero-knowledge proofs, which are not made here.

mod ask;
mod offer;
mod proof;

use serde::{Deserialize, Serialize};

pub use ask::AgeQuestion;
pub use offer::{authorization_metadata_urls, issuer_metadata_urls, Issuing, Offer};
pub use proof::Proof;

/// The kind of document, and the name space its claims are in.
pub(crate) const PROOF_OF_AGE: &str = "eu.europa.ec.av.1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum AgeError {
    #[error("the link is not one for proofs of age")]
    NotAge,
    #[error("the website asks for more than your age")]
    AsksForMore,
    #[error("the request is not valid")]
    Invalid,
    #[error("the issuer offers something this browser cannot fetch")]
    Unsupported,
    #[error("the issuer sent something that is not a usable proof of age")]
    BadProof,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AgeStore {
    pub proofs: Vec<Proof>,
    /// The issuer's host name.
    pub issuer: String,
}

impl AgeStore {
    pub fn usable(&self, now: u64) -> usize {
        self.proofs.iter().filter(|p| p.is_valid(now)).count()
    }

    /// Takes out a proof that answers `question`, so that it can never be shown again.
    pub fn take(&mut self, question: &AgeQuestion, now: u64) -> Option<Proof> {
        self.proofs.retain(|p| p.valid_until > now);
        let at = self.proofs.iter().position(|p| p.is_valid(now) && question.ages().all(|age| p.shows(age)))?;
        Some(self.proofs.remove(at))
    }
}
