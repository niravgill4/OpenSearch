//! Help with pages: summarise, explain, translate, answer and compare.
//!
//! [`prompt`] builds what to send to a model. [`check_answer`] and [`check_comparison`] read
//! what comes back. [`without_model`] does what can honestly be done with no model, using only
//! sentences and facts taken from the pages.

mod check;
mod facts;
mod offline;
mod prompts;

pub use check::{
    check_answer, check_comparison, tidy_reply, CheckedAnswer, CheckedSentence, Support,
};
pub use facts::{compare_facts, FactKind};
pub use offline::{extractive_answer, extractive_summary, Quote};
pub use prompts::{prompt, Prompt};
pub(crate) use prompts::{fence, marker};

use serde::{Deserialize, Serialize};

/// A page, file or note. All of it is untrusted, the title and address too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub title: String,
    pub url: String,
    pub text: String,
}

/// What the person asked for.
#[derive(Debug, Clone, Copy)]
pub enum Task<'a> {
    Summarise(&'a Source),
    Explain(&'a Source),
    Translate {
        page: &'a Source,
        language: &'a str,
    },
    /// Cited as `[1]`, `[2]`, in the order of `sources`.
    Answer {
        question: &'a str,
        sources: &'a [Source],
    },
    Compare(&'a [Source]),
}

/// The most pages one question or comparison can use.
pub const MAX_SOURCES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TaskError {
    #[error("Explaining a page in simpler words needs a local model. Set one up first.")]
    ExplainNeedsModel,
    #[error("Translating needs a local model. Set one up first.")]
    TranslateNeedsModel,
    #[error("There is no text to work with.")]
    NoText,
    #[error("Type a question first.")]
    NoQuestion,
    #[error("Type the name of a language, such as French.")]
    BadLanguage,
    #[error("Choose at least two pages to compare.")]
    NeedTwoPages,
    #[error("Choose at most {MAX_SOURCES} pages.")]
    TooManyPages,
}

/// One page named in a table.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SourceRef {
    pub title: String,
    pub url: String,
}

/// One line of a comparison.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    pub claim: String,
    /// Set for a fact found without a model.
    pub kind: Option<FactKind>,
    /// A sentence from a page that holds the fact, when found without a model.
    pub quote: Option<String>,
    /// The pages that say it, numbered from 1.
    pub found_in: Vec<usize>,
    /// Pages the model named that share no words with the claim.
    pub unsupported: Vec<usize>,
}

/// Claims down the side, pages across the top.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ComparisonTable {
    pub sources: Vec<SourceRef>,
    pub rows: Vec<Row>,
}

impl ComparisonTable {
    pub(crate) fn headed(sources: &[Source]) -> Self {
        Self {
            sources: sources
                .iter()
                .map(|s| SourceRef {
                    title: crate::text::line(&s.title, 200),
                    url: crate::text::line(&s.url, 2048),
                })
                .collect(),
            rows: Vec::new(),
        }
    }
}

/// An answer made without a model. Everything in it is copied from the pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offline {
    /// The most central sentences, in page order.
    Summary(Vec<String>),
    /// Sentences that bear on the question; none if no page does.
    Quotes(Vec<Quote>),
    Table(ComparisonTable),
}

/// Sentences in a summary made without a model.
const SUMMARY_SENTENCES: usize = 5;
const QUOTES: usize = 4;

/// Does a task with no model, where that makes honest sense.
pub fn without_model(task: Task<'_>) -> Result<Offline, TaskError> {
    check_task(task)?;
    match task {
        Task::Summarise(page) => {
            let summary = extractive_summary(&page.text, SUMMARY_SENTENCES);
            if summary.is_empty() {
                return Err(TaskError::NoText);
            }
            Ok(Offline::Summary(summary))
        }
        Task::Explain(_) => Err(TaskError::ExplainNeedsModel),
        Task::Translate { .. } => Err(TaskError::TranslateNeedsModel),
        Task::Answer { question, sources } => Ok(Offline::Quotes(extractive_answer(
            question, sources, QUOTES,
        ))),
        Task::Compare(sources) => Ok(Offline::Table(compare_facts(sources))),
    }
}

/// Refuses a task that has nothing to work with.
fn check_task(task: Task<'_>) -> Result<(), TaskError> {
    let has_text = |s: &Source| s.text.chars().any(char::is_alphanumeric);
    match task {
        Task::Summarise(page) | Task::Explain(page) => {
            if !has_text(page) {
                return Err(TaskError::NoText);
            }
        }
        Task::Translate { page, language } => {
            let language = language.trim();
            let plausible = !language.is_empty()
                && language.chars().count() <= 40
                && language
                    .chars()
                    .all(|c| c.is_alphabetic() || " -()".contains(c));
            if !plausible {
                return Err(TaskError::BadLanguage);
            }
            if !has_text(page) {
                return Err(TaskError::NoText);
            }
        }
        Task::Answer { question, sources } => {
            if !question.chars().any(char::is_alphanumeric) {
                return Err(TaskError::NoQuestion);
            }
            if sources.len() > MAX_SOURCES {
                return Err(TaskError::TooManyPages);
            }
            if !sources.iter().any(has_text) {
                return Err(TaskError::NoText);
            }
        }
        Task::Compare(sources) => {
            if sources.len() < 2 {
                return Err(TaskError::NeedTwoPages);
            }
            if sources.len() > MAX_SOURCES {
                return Err(TaskError::TooManyPages);
            }
            if sources.iter().filter(|s| has_text(s)).count() < 2 {
                return Err(TaskError::NoText);
            }
        }
    }
    Ok(())
}
