//! Add-ons: small WebAssembly programs that may restyle pages, add notes or reorder search
//! results, and can do nothing else.
//!
//! An add-on is a folder or zip holding `addon.json` and a module. It is given only what the
//! person allowed, and what it returns is checked before use. See [`Manifest`] for the file
//! and `sandbox.rs` for the functions a module can call.

mod css;
mod manifest;
mod package;
mod sandbox;

pub use manifest::{Manifest, Permission};

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use crate::text;

const MAX_PAGE_TEXT: usize = 200_000;
const MAX_RESULTS: usize = 100;
const MAX_NOTES: usize = 50;
const MAX_NOTE: usize = 500;

/// Messages are written for the person using the browser.
#[derive(Debug, thiserror::Error)]
pub enum AddonError {
    #[error("The add-on could not be opened.")]
    Unreadable,
    #[error("The add-on file is too large.")]
    TooLarge,
    #[error("The add-on's description file is not right: {0}.")]
    BadManifest(&'static str),
    #[error("The add-on has been changed since it was made, so it was not used.")]
    Altered,
    #[error("The add-on's program could not be read.")]
    BadModule,
    #[error("The add-on asks for abilities the browser does not give add-ons.")]
    WantsMore,
    #[error("The add-on is not for this site.")]
    NotForThisSite,
    #[error("The add-on took too long and was stopped.")]
    TooMuchWork,
    #[error("The add-on stopped working.")]
    Crashed,
    #[error("The add-on gave back something the browser cannot use.")]
    BadOutput,
    #[error("The add-on's page style was not used because {0}.")]
    BadStyle(&'static str),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SearchItem {
    pub title: String,
    pub url: String,
    pub snippet: String,
}

/// What the browser has for the page. The add-on sees only the parts it was allowed.
#[derive(Debug, Clone, Default)]
pub struct PageInput {
    pub url: String,
    pub page_text: String,
    pub search_results: Vec<SearchItem>,
}

/// What an add-on asks the browser to do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AddonOutput {
    /// Style rules that load nothing. Add them as text, never as HTML.
    pub style: Option<String>,
    /// Plain text to show the person.
    pub notes: Vec<String>,
    /// The new order of the search results: every index once.
    pub rerank: Option<Vec<usize>>,
    /// What the add-on logged, for whoever wrote it.
    pub log: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOutput {
    style: Option<String>,
    #[serde(default)]
    notes: Vec<String>,
    rerank: Option<Vec<usize>>,
}

/// A checked add-on, ready to run.
#[derive(Debug, Clone)]
pub struct Addon {
    pub manifest: Manifest,
    wasm: Vec<u8>,
}

impl Addon {
    /// Checks a manifest and module: the form of both, and that the module is the one the
    /// manifest was made for.
    pub fn from_parts(manifest_json: &[u8], wasm: Vec<u8>) -> Result<Self, AddonError> {
        let manifest = Manifest::parse(manifest_json)?;
        let digest: String = Sha256::digest(&wasm)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if digest != manifest.sha256 {
            return Err(AddonError::Altered);
        }
        sandbox::validate(&wasm)?;
        Ok(Self { manifest, wasm })
    }

    /// Runs the add-on once. `granted` is what the person allowed; anything the manifest does
    /// not ask for is ignored. Page text is given only on the add-on's own sites.
    pub fn run(
        &self,
        granted: &[Permission],
        input: &PageInput,
    ) -> Result<AddonOutput, AddonError> {
        let allowed =
            |p: Permission| granted.contains(&p) && self.manifest.permissions.contains(&p);
        let on_site = self.manifest.matches_site(&input.url);
        let reads = on_site && allowed(Permission::PageText);
        let styles = on_site && allowed(Permission::PageStyle);
        let ranks = !input.search_results.is_empty() && allowed(Permission::SearchResults);
        if !on_site && !ranks {
            return Err(AddonError::NotForThisSite);
        }

        let mut given = Map::new();
        if reads {
            given.insert("url".into(), json!(text::truncate(&input.url, 2048)));
            given.insert(
                "page_text".into(),
                json!(text::truncate(&input.page_text, MAX_PAGE_TEXT)),
            );
        }
        let results = input.search_results.len().min(MAX_RESULTS);
        if ranks {
            let items: Vec<SearchItem> = input.search_results[..results]
                .iter()
                .map(|r| SearchItem {
                    title: text::truncate(&r.title, 300).to_string(),
                    url: text::truncate(&r.url, 2048).to_string(),
                    snippet: text::truncate(&r.snippet, 1000).to_string(),
                })
                .collect();
            given.insert("search_results".into(), json!(items));
        }
        let ran = sandbox::run(&self.wasm, Value::Object(given).to_string().into_bytes())?;

        let mut output = AddonOutput {
            log: ran.log,
            ..AddonOutput::default()
        };
        if ran.output.is_empty() {
            return Ok(output);
        }
        // An object only: an array would be read as the fields in order.
        if !ran.output.trim_ascii_start().starts_with(b"{") {
            return Err(AddonError::BadOutput);
        }
        let raw: RawOutput =
            serde_json::from_slice(&ran.output).map_err(|_| AddonError::BadOutput)?;
        output.notes = raw
            .notes
            .iter()
            .take(MAX_NOTES)
            .map(|n| text::line(n, MAX_NOTE))
            .filter(|n| !n.is_empty())
            .collect();
        if styles {
            output.style = match raw.style {
                Some(style) if !style.trim().is_empty() => Some(
                    css::check(&style)
                        .map_err(AddonError::BadStyle)?
                        .to_string(),
                ),
                _ => None,
            };
        }
        if ranks {
            output.rerank = raw
                .rerank
                .map(|order| full_order(&order, input.search_results.len(), results))
                .transpose()?;
        }
        Ok(output)
    }
}

/// The add-on's order followed by whatever it left out, so that it cannot hide results.
/// `shown` is how many it was given.
fn full_order(order: &[usize], total: usize, shown: usize) -> Result<Vec<usize>, AddonError> {
    let mut used = vec![false; total];
    let mut full = Vec::with_capacity(total);
    for &i in order {
        if i >= shown || std::mem::replace(&mut used[i], true) {
            return Err(AddonError::BadOutput);
        }
        full.push(i);
    }
    full.extend((0..total).filter(|&i| !used[i]));
    Ok(full)
}
