//! What is kept only inside the encrypted vault, and how it is laid out there.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use opensearch_ai::Embedder;
use opensearch_docs::maps::{Area, MapKey};
use opensearch_docs::offline::OfflineSite;
use opensearch_docs::packs::PackKey;
use opensearch_docs::reader::Highlight;
use opensearch_docs::versions::PageVersions;
use opensearch_guard::adblock::AdBlockSettings;
use opensearch_guard::rules::{ForgetRules, RankingRules, RouteRules, SitePermissions};
use opensearch_identity::aliases::AliasBook;
use opensearch_identity::bookmarks::BookmarkStore;
use opensearch_identity::age::AgeStore;
use opensearch_identity::passkeys::PasskeyStore;
use opensearch_identity::passwords::PasswordStore;
use opensearch_identity::Secret;
use opensearch_vault::Vault;
use serde::{Deserialize, Serialize};

use crate::features::Syncing;
use crate::library::Library;

const MAGIC: &[u8; 4] = b"OSM2";
/// The layout before 0.2, which held the search index alone.
const INDEX_ONLY_MAGIC: &[u8; 4] = b"OSI1";
const HEADER: usize = 12;

const INDEX: &str = "index";
const TEXTS: &str = "texts";
const PRIVATE: &str = "private";

type Sections = BTreeMap<String, Vec<u8>>;

/// A page the user opened.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Visit {
    pub url: String,
    pub title: String,
    pub time: u64,
}

/// Everything private except the library. Unknown and missing fields are tolerated, so that a
/// vault can be opened by a slightly older or newer version.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PrivateData {
    pub history: Vec<Visit>,
    pub permissions: SitePermissions,
    pub forget: ForgetRules,
    pub ranking: RankingRules,
    pub routes: RouteRules,
    pub ads: AdBlockSettings,
    pub bookmarks: BookmarkStore,
    pub passwords: PasswordStore,
    pub passkeys: PasskeyStore,
    /// Not copied to other devices, because each proof may be used only once.
    pub age: AgeStore,
    pub aliases: AliasBook,
    pub alias_account: AliasAccount,
    pub projects: Vec<Project>,
    pub highlights: Vec<Highlight>,
    pub versions: PageVersions,
    pub offline_sites: Vec<OfflineSite>,
    /// Wikipedia and other ZIM files on this computer.
    pub archives: Vec<PathBuf>,
    pub maps: Vec<SavedMap>,
    /// Signs the topic packs this user makes.
    pub pack_key: Option<PackKey>,
    pub syncing: Syncing,
}

/// A map of one area, in an encrypted file of its own.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedMap {
    pub name: String,
    pub area: Area,
    pub saved_at: u64,
    pub bytes: u64,
    /// The file's name, which says nothing about the place.
    pub file: String,
    pub key: MapKey,
}

/// What making email aliases needs.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AliasAccount {
    pub email: String,
    pub addy_key: Secret,
    pub addy_domain: String,
    pub simplelogin_key: Secret,
}

/// Pages, notes and searches kept together for one purpose.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub name: String,
    pub notes: String,
    /// Address and title.
    pub pages: Vec<(String, String)>,
}

impl PrivateData {
    /// Whether anything was gathered before the vault was opened.
    pub fn is_empty(&self) -> bool {
        self.history.is_empty()
            && self.permissions.sites.is_empty()
            && self.forget == ForgetRules::default()
            && self.ranking.sites.is_empty()
            && self.routes.sites.is_empty()
            && self.ads == AdBlockSettings::default()
            && self.bookmarks.bookmarks.is_empty()
            && self.passwords.logins.is_empty()
            && self.aliases.records.is_empty()
            && self.projects.is_empty()
            && self.highlights.is_empty()
            && self.offline_sites.is_empty()
            && self.archives.is_empty()
    }

    /// Adds what was gathered before the vault was opened.
    pub fn merge(&mut self, newer: PrivateData) {
        self.history.extend(newer.history);
        self.permissions.sites.extend(newer.permissions.sites);
        self.forget.never.extend(newer.forget.never);
        self.forget.allowed.extend(newer.forget.allowed);
        self.forget.disabled.extend(newer.forget.disabled);
        self.ranking.sites.extend(newer.ranking.sites);
        self.routes.sites.extend(newer.routes.sites);
        self.ads.disabled_sites.extend(newer.ads.disabled_sites);
        self.bookmarks.import(newer.bookmarks.bookmarks);
        self.passwords.import(newer.passwords.logins, crate::app::now());
        self.passkeys.passkeys.extend(newer.passkeys.passkeys);
        self.aliases.records.extend(newer.aliases.records);
        self.projects.extend(newer.projects);
        self.highlights.extend(newer.highlights);
        self.offline_sites.extend(newer.offline_sites);
        self.archives.extend(newer.archives);
        self.maps.extend(newer.maps);
    }

    pub fn is_bookmarked(&self, url: &str) -> bool {
        self.bookmarks.bookmarks.iter().any(|b| b.url == url)
    }
}

/// Everything a vault holds, serialized and ready to write.
pub struct Snapshot(Vec<u8>);

impl Snapshot {
    pub fn take(library: &Library, private: &PrivateData) -> Result<Self, String> {
        let mut sections = Sections::new();
        sections.insert(INDEX.to_string(), library.index_bytes().map_err(text)?);
        sections.insert(TEXTS.to_string(), bincode::serialize(library.texts()).map_err(text)?);
        sections.insert(PRIVATE.to_string(), serde_json::to_vec(private).map_err(text)?);
        let body = bincode::serialize(&sections).map_err(text)?;
        let packed = zstd::encode_all(body.as_slice(), 3).map_err(text)?;
        let mut framed = Vec::with_capacity(HEADER + packed.len());
        framed.extend_from_slice(MAGIC);
        framed.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        framed.extend_from_slice(&packed);
        Ok(Self(framed))
    }

    pub fn write(&self, vault: &mut Vault) -> Result<(), String> {
        vault.replace_contents(&self.0).map_err(text)
    }
}

/// Reads a vault. A vault that opens but cannot be understood is an error, never an empty
/// result, because an empty result would later be saved over it.
pub fn read(vault: &mut Vault, embedder: Box<dyn Embedder>) -> Result<(Library, PrivateData), String> {
    if vault.page_count() == 0 {
        return Ok((Library::new(embedder), PrivateData::default()));
    }
    let raw = vault.read_contents().map_err(text)?;
    let length = u64::from_le_bytes(raw[4..HEADER].try_into().unwrap()) as usize;
    let body = raw.get(HEADER..HEADER.saturating_add(length)).ok_or("The vault's contents are cut short.")?;
    match &raw[..4] {
        magic if magic == INDEX_ONLY_MAGIC => {
            let library = Library::restore(embedder, body, HashMap::new()).map_err(text)?;
            Ok((library, PrivateData::default()))
        }
        magic if magic == MAGIC => {
            let sections: Sections =
                bincode::deserialize(&zstd::decode_all(body).map_err(text)?).map_err(text)?;
            let section = |name: &str| sections.get(name).ok_or(format!("The vault has no {name}."));
            let texts = bincode::deserialize(section(TEXTS)?).map_err(text)?;
            let library = Library::restore(embedder, section(INDEX)?, texts).map_err(text)?;
            Ok((library, serde_json::from_slice(section(PRIVATE)?).map_err(text)?))
        }
        _ => Err("This vault was made by a version this one does not know.".to_string()),
    }
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use opensearch_ai::LocalHashEmbedder;
    use opensearch_index::{DocumentInput, InvertedIndex};
    use opensearch_vault::Argon2Params;

    fn embedder() -> Box<dyn Embedder> {
        Box::<LocalHashEmbedder>::default()
    }

    fn document(url: &str) -> DocumentInput {
        DocumentInput {
            url: url.to_string(),
            domain: "a.example".to_string(),
            title: "Title".to_string(),
            headings: String::new(),
            anchor_text: String::new(),
            body: "kept words".to_string(),
            filetype: "html".to_string(),
            timestamp_unix: 1,
        }
    }

    fn vault(name: &str) -> (std::path::PathBuf, Vault) {
        let path = std::env::temp_dir().join(format!("os_private_{name}_{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let vault = Vault::create(&path, b"p", Argon2Params::testing(), None).unwrap();
        (path, vault)
    }

    #[test]
    fn a_vault_gives_back_what_was_saved() {
        let (path, mut vault) = vault("round");
        let mut library = Library::new(embedder());
        library.add_all(vec![document("https://a.example/")]);
        let private = PrivateData {
            history: vec![Visit { url: "u".into(), title: "t".into(), time: 9 }],
            ..Default::default()
        };
        Snapshot::take(&library, &private).unwrap().write(&mut vault).unwrap();
        let (library, again) = read(&mut vault, embedder()).unwrap();
        assert_eq!(library.text("https://a.example/"), Some("kept words"));
        assert_eq!(again.history, private.history);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn a_vault_from_before_0_2_still_opens() {
        let (path, mut vault) = vault("old");
        let mut index = InvertedIndex::new();
        index.add_document(document("https://a.example/"));
        index.commit_lexicon().unwrap();
        index.save_to_vault(&mut vault).unwrap();
        let (library, _) = read(&mut vault, embedder()).unwrap();
        assert_eq!(library.search("kept", 5).results.len(), 1);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn an_unreadable_vault_is_an_error_and_not_empty() {
        let (path, mut vault) = vault("bad");
        vault.replace_contents(b"????0000000000000000").unwrap();
        assert!(read(&mut vault, embedder()).is_err());
        std::fs::remove_file(path).unwrap();
    }
}
