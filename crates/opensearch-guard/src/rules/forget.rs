//! Pages that are never written to history or the search index.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::site::{chain, host_of, site_key};
use crate::text::truncate;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum ForgetCategory {
    #[default]
    Banking,
    Health,
    Adult,
    Government,
}

struct Builtin {
    category: ForgetCategory,
    reason: &'static str,
    domains: &'static [&'static str],
    /// Words or phrases looked for in the path and title.
    words: &'static [&'static str],
}

const BUILTINS: &[Builtin] = &[
    Builtin {
        category: ForgetCategory::Banking,
        reason: "banking and money",
        domains: &[
            "chase.com",
            "bankofamerica.com",
            "wellsfargo.com",
            "citi.com",
            "capitalone.com",
            "hsbc.com",
            "hsbc.co.uk",
            "barclays.co.uk",
            "lloydsbank.com",
            "natwest.com",
            "santander.co.uk",
            "paypal.com",
            "americanexpress.com",
            "fidelity.com",
            "schwab.com",
            "vanguard.com",
            "monzo.com",
            "revolut.com",
            "wise.com",
            "rbc.com",
            "ing.com",
            "deutsche-bank.de",
        ],
        words: &[
            "online banking",
            "internet banking",
            "bank account",
            "bank statement",
        ],
    },
    Builtin {
        category: ForgetCategory::Health,
        reason: "health",
        domains: &[
            "webmd.com",
            "mayoclinic.org",
            "healthline.com",
            "nhs.uk",
            "medlineplus.gov",
            "drugs.com",
            "zocdoc.com",
            "plannedparenthood.org",
            "betterhelp.com",
            "talkspace.com",
            "goodrx.com",
        ],
        words: &[
            "symptoms",
            "diagnosis",
            "hiv",
            "std test",
            "std testing",
            "pregnancy test",
            "abortion",
            "depression treatment",
            "therapy",
            "mental health",
            "cancer treatment",
        ],
    },
    Builtin {
        category: ForgetCategory::Adult,
        reason: "adult content",
        domains: &[
            "pornhub.com",
            "xvideos.com",
            "xnxx.com",
            "xhamster.com",
            "redtube.com",
            "youporn.com",
            "onlyfans.com",
            "chaturbate.com",
            "stripchat.com",
        ],
        words: &["porn", "nsfw", "xxx"],
    },
    Builtin {
        category: ForgetCategory::Government,
        reason: "government sign-in",
        domains: &["login.gov", "id.me"],
        words: &[],
    },
];

const SIGN_IN_WORDS: &[&str] = &[
    "login",
    "log in",
    "signin",
    "sign in",
    "my account",
    "your account",
];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Decision {
    pub remember: bool,
    /// Why not; empty when the page is remembered.
    pub reason: String,
}

fn skip(reason: &str) -> Decision {
    Decision {
        remember: false,
        reason: reason.to_string(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ForgetRules {
    /// Built-in categories the user has switched off. All are on by default.
    pub disabled: BTreeSet<ForgetCategory>,
    pub never: BTreeSet<String>,
    /// Sites the user wants remembered despite a built-in category.
    pub allowed: BTreeSet<String>,
}

impl ForgetRules {
    /// Returns false if the input is not a site.
    pub fn never_remember(&mut self, site: &str) -> bool {
        let Some(key) = site_key(site) else {
            return false;
        };
        self.allowed.remove(&key);
        self.never.insert(key);
        true
    }

    /// Returns false if the input is not a site.
    pub fn always_remember(&mut self, site: &str) -> bool {
        let Some(key) = site_key(site) else {
            return false;
        };
        self.never.remove(&key);
        self.allowed.insert(key);
        true
    }

    /// Drops the user's own rule for a site.
    pub fn forget_choice(&mut self, site: &str) {
        if let Some(key) = site_key(site) {
            self.never.remove(&key);
            self.allowed.remove(&key);
        }
    }

    pub fn should_remember(&self, url: &str, title: &str) -> Decision {
        let parsed = Url::parse(url.trim())
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https"));
        let (Some(parsed), Some(host)) = (parsed, host_of(url)) else {
            return skip("not a web page");
        };
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return skip("the address contains sign-in details");
        }
        for level in chain(&host) {
            if self.never.contains(level) {
                return skip("you asked never to remember this site");
            }
            if self.allowed.contains(level) {
                return Decision {
                    remember: true,
                    reason: String::new(),
                };
            }
        }
        let path = truncate(parsed.path(), 2_000);
        let account_page = path
            .split('/')
            .any(|part| part.eq_ignore_ascii_case("account"));
        let words = words_of(&format!(
            "{path} {} {}",
            truncate(title, 1_000),
            if account_page { "your account" } else { "" }
        ));
        let found = BUILTINS
            .iter()
            .filter(|b| !self.disabled.contains(&b.category))
            .find(|b| matches(b, &host, &words));
        match found {
            Some(b) => skip(&format!("looks private: {}", b.reason)),
            None => Decision {
                remember: true,
                reason: String::new(),
            },
        }
    }
}

/// Lower-case words separated and surrounded by single spaces, so phrases match whole words.
fn words_of(text: &str) -> String {
    let lower = text.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    format!(" {} ", words.join(" "))
}

fn has_word(words: &str, wanted: &str) -> bool {
    words.contains(&format!(" {wanted} "))
}

fn matches(builtin: &Builtin, host: &str, words: &str) -> bool {
    let listed = chain(host).any(|level| builtin.domains.contains(&level));
    listed
        || builtin.words.iter().any(|w| has_word(words, w))
        || host_matches(builtin.category, host, words)
}

fn host_matches(category: ForgetCategory, host: &str, words: &str) -> bool {
    let labels = || host.split(['.', '-']);
    let tld = host.rsplit('.').next().unwrap_or_default();
    match category {
        ForgetCategory::Banking => labels().any(|l| {
            matches!(l, "bank" | "banking" | "creditunion") || (l.len() >= 6 && l.ends_with("bank"))
        }),
        ForgetCategory::Health => {
            matches!(tld, "health" | "clinic")
                || labels().any(|l| {
                    l == "health"
                        || ["clinic", "hospital", "pharmacy", "therap", "psychiatr"]
                            .iter()
                            .any(|k| l.contains(k))
                })
        }
        ForgetCategory::Adult => {
            matches!(tld, "xxx" | "porn" | "adult" | "sex")
                || labels().any(|l| matches!(l, "xxx" | "nsfw" | "escorts") || l.contains("porn"))
        }
        ForgetCategory::Government => {
            let government = host.split('.').skip(1).any(|l| matches!(l, "gov" | "mil"))
                || host.ends_with(".gc.ca");
            let signing_in = SIGN_IN_WORDS.iter().any(|w| has_word(words, w))
                || labels().any(|l| SIGN_IN_WORDS.contains(&l) || l == "account");
            government && signing_in
        }
    }
}
