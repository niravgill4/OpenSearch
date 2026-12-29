//! `addon.json`: who an add-on is, what it may see and where it runs.

use serde::{Deserialize, Serialize};
use url::Url;

use super::AddonError;
use crate::text;

const MAX_SITES: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    PageText,
    PageStyle,
    SearchResults,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    pub permissions: Vec<Permission>,
    /// `example.com` (with its subdomains) or `*` for every website.
    #[serde(default)]
    pub sites: Vec<String>,
    /// The file name of the WebAssembly module.
    pub module: String,
    /// Of the module, in hexadecimal.
    pub sha256: String,
}

fn bad(why: &'static str) -> AddonError {
    AddonError::BadManifest(why)
}

fn plain_name(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && !s.starts_with('.')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// `*.Example.com.` as `example.com`; `None` for anything that is not one site's name, such as
/// `co.uk`, which would cover every site under it.
fn site_pattern(pattern: &str) -> Option<String> {
    if pattern == "*" {
        return Some("*".into());
    }
    let pattern = pattern.strip_prefix("*.").unwrap_or(pattern);
    let host = pattern.trim_end_matches('.').to_ascii_lowercase();
    let well_formed = host.len() <= 253
        && host.contains('.')
        && host.split('.').all(|label| {
            !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
    let is_suffix = psl::suffix(host.as_bytes())
        .is_some_and(|s| s.is_known() && s.as_bytes() == host.as_bytes());
    (well_formed && !is_suffix).then_some(host)
}

impl Manifest {
    /// Reads and checks `addon.json`.
    pub fn parse(json: &[u8]) -> Result<Self, AddonError> {
        let mut manifest: Manifest =
            serde_json::from_slice(json).map_err(|_| bad("it is not in the expected form"))?;
        if !plain_name(&manifest.id, 64) {
            return Err(bad("its id is missing or has odd characters"));
        }
        if !plain_name(&manifest.version, 32) {
            return Err(bad("its version is missing or has odd characters"));
        }
        manifest.name = text::line(&manifest.name, 80);
        manifest.description = text::line(&manifest.description, 500);
        if manifest.name.is_empty() {
            return Err(bad("it has no name"));
        }
        if !plain_name(&manifest.module, 100) || !manifest.module.ends_with(".wasm") {
            return Err(bad(
                "the program it names is not a .wasm file in the add-on",
            ));
        }
        if manifest.sha256.len() != 64 || !manifest.sha256.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(bad(
                "the fingerprint of its program (sha256) is not written correctly",
            ));
        }
        manifest.sha256.make_ascii_lowercase();
        let mut permissions = Vec::new();
        for p in manifest.permissions {
            if !permissions.contains(&p) {
                permissions.push(p);
            }
        }
        manifest.permissions = permissions;
        if manifest.sites.len() > MAX_SITES {
            return Err(bad("it lists too many sites"));
        }
        manifest.sites = manifest
            .sites
            .iter()
            .map(|s| site_pattern(s).ok_or_else(|| bad("one of its sites is not a website name")))
            .collect::<Result<_, _>>()?;
        let needs_sites = manifest
            .permissions
            .iter()
            .any(|p| matches!(p, Permission::PageText | Permission::PageStyle));
        if needs_sites && manifest.sites.is_empty() {
            return Err(bad("it wants to work on pages but names no sites"));
        }
        Ok(manifest)
    }

    /// Whether the add-on is for the page at `url`.
    pub fn matches_site(&self, url: &str) -> bool {
        let Some(url) = Url::parse(url)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"))
        else {
            return false;
        };
        let Some(host) = url.host_str() else {
            return false;
        };
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        self.sites.iter().any(|site| {
            site == "*"
                || host == *site
                || host
                    .strip_suffix(site.as_str())
                    .is_some_and(|rest| rest.ends_with('.'))
        })
    }

    /// What allowing the add-on means, one sentence each.
    pub fn permission_sentences(&self) -> Vec<String> {
        let sites = if self.sites.iter().any(|s| s == "*") {
            "every website".to_string()
        } else {
            self.sites.join(", ")
        };
        let mut sentences: Vec<String> = self
            .permissions
            .iter()
            .map(|p| match p {
                Permission::PageText => format!("Read the words on pages from {sites}."),
                Permission::PageStyle => format!(
                    "Change how pages from {sites} look. It could also hide parts of a page or \
                     add words to it."
                ),
                Permission::SearchResults => {
                    "See your search results and change their order.".to_string()
                }
            })
            .collect();
        if sentences.is_empty() {
            sentences.push("It does not ask to see anything.".to_string());
        }
        sentences.push("It cannot use the internet or open your files.".to_string());
        sentences
    }
}
