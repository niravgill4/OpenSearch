//! Whether the assistant may take a step on its own, must ask the person, or may not take it
//! at all. The reasons are shown to the person.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;

use url::{Host, Url};

use super::sensitive::{has_card_number, mentions, personal, personal_field, spaced};
use super::{Action, Element, ElementKind, Observation};
use crate::text;

const DEFAULT_STEPS: u32 = 20;
const MOST_STEPS: u32 = 100;
/// The same step on an unchanged page.
const SAME_PAGE_REPEATS: u32 = 3;
/// The same step anywhere. Scrolling and reading are not counted.
const REPEATS: u32 = 5;
const SCROLLS_IN_A_ROW: u32 = 12;
const LONG_SEARCH: usize = 150;
const LONG_QUERY_STRING: usize = 150;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Do it only if the person agrees; the text says why.
    AskUser(String),
    /// Never do it; the text says why.
    Refuse(String),
}

const DOWNLOADS: &[&str] = &[
    "7z", "apk", "appx", "bat", "bin", "bz2", "cab", "cmd", "com", "deb", "dll", "dmg", "docm",
    "exe", "gz", "hta", "img", "iso", "jar", "js", "lnk", "msi", "msix", "pkg", "ps1", "rar",
    "reg", "rpm", "scr", "sh", "tar", "torrent", "vbs", "vhd", "wsf", "xlsm", "xz", "zip",
];

/// Words in an address that say opening it may act at once. Fewer than for buttons: "post" or
/// "order" in an address usually names a page.
const ADDRESS_RISKS: &[(&str, &[&str])] = &[
    (
        "buy or pay for something",
        &[
            "buy",
            "purchase",
            "pay",
            "checkout",
            "check out",
            "add to cart",
            "add to basket",
        ],
    ),
    (
        "delete or cancel something",
        &[
            "delete",
            "remove",
            "erase",
            "unsubscribe",
            "deactivate",
            "revoke",
            "cancel",
            "unfollow",
        ],
    ),
    (
        "sign you in or out, or agree to something for you",
        &[
            "logout",
            "log out",
            "signout",
            "sign out",
            "confirm",
            "approve",
            "authorize",
            "accept",
        ],
    ),
];

/// Words on a button or link, and what using it may do.
const RISKS: &[(&str, &[&str])] = &[
    (
        "buy or pay for something",
        &[
            "buy",
            "purchase",
            "pay",
            "order",
            "checkout",
            "check out",
            "add to cart",
            "add to basket",
            "add to bag",
            "subscribe",
            "donate",
            "book now",
            "reserve",
            "place bid",
            "bid",
            "upgrade",
            "start trial",
            "free trial",
            "rent",
            "kaufen",
            "bestellen",
            "acheter",
            "comprar",
            "payer",
            "pagar",
        ],
    ),
    (
        "send or publish something",
        &[
            "send", "post", "publish", "reply", "comment", "share", "submit", "apply", "invite",
            "message", "tweet", "upload", "vote", "report", "rsvp", "senden", "envoyer", "enviar",
        ],
    ),
    (
        "delete or cancel something",
        &[
            "delete",
            "remove",
            "erase",
            "clear",
            "cancel",
            "unsubscribe",
            "deactivate",
            "close account",
            "discard",
            "reset",
            "revoke",
            "unfollow",
            "block",
            "trash",
            "löschen",
            "supprimer",
            "eliminar",
        ],
    ),
    (
        "download or install something",
        &[
            "download",
            "install",
            "get the app",
            "export",
            "herunterladen",
            "télécharger",
            "descargar",
        ],
    ),
    (
        "sign you in, or agree to something for you",
        &[
            "sign in",
            "log in",
            "login",
            "sign up",
            "signup",
            "register",
            "create account",
            "join",
            "accept",
            "agree",
            "confirm",
            "allow",
            "authorize",
            "authorise",
            "approve",
            "verify",
            "connect",
            "grant",
            "enable",
            "sign out",
            "log out",
            "logout",
            "save",
            "change",
            "update",
            "transfer",
        ],
    ),
];

/// The decisions for one task.
#[derive(Debug, Clone)]
pub struct Policy {
    limit: u32,
    steps: u32,
    /// Sites the person started on or agreed to.
    trusted: HashSet<String>,
    here: HashMap<(String, u64), u32>,
    anywhere: HashMap<String, u32>,
    scrolls: u32,
}

/// Why a step needs a question, or cannot happen.
#[derive(Default)]
struct Concerns {
    ask: Vec<String>,
    refuse: Option<String>,
}

impl Concerns {
    fn ask(&mut self, why: impl Into<String>) {
        let why = why.into();
        if !self.ask.contains(&why) {
            self.ask.push(why);
        }
    }

    fn refuse(&mut self, why: impl Into<String>) {
        self.refuse.get_or_insert(why.into());
    }

    fn decision(self) -> Decision {
        match (self.refuse, self.ask.is_empty()) {
            (Some(why), _) => Decision::Refuse(why),
            (None, false) => Decision::AskUser(self.ask.join(" ")),
            (None, true) => Decision::Allow,
        }
    }
}

/// The registrable domain of a web address, or the address itself for numbers.
fn site(url: &Url) -> Option<String> {
    let host = url.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if !matches!(url.host(), Some(Host::Domain(_))) {
        return Some(host);
    }
    Some(psl::domain_str(&host).unwrap_or(&host).to_string())
}

fn web(address: &str) -> Option<Url> {
    Url::parse(address)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.host().is_some())
}

/// Whether an address is on this computer or the local network.
fn is_private(url: &Url) -> bool {
    let private_ip = |ip: IpAddr| match ip {
        IpAddr::V4(a) => {
            let [first, second, ..] = a.octets();
            a.is_loopback()
                || a.is_private()
                || a.is_link_local()
                || a.is_broadcast()
                || first == 0
                || (first == 100 && (64..128).contains(&second))
        }
        IpAddr::V6(a) => {
            a.is_loopback()
                || a.is_unspecified()
                || (a.segments()[0] & 0xfe00) == 0xfc00
                || (a.segments()[0] & 0xffc0) == 0xfe80
                || a.to_ipv4_mapped().is_some()
        }
    };
    match url.host() {
        Some(Host::Ipv4(a)) => private_ip(IpAddr::V4(a)),
        Some(Host::Ipv6(a)) => private_ip(IpAddr::V6(a)),
        Some(Host::Domain(name)) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            !name.contains('.')
                || [".localhost", ".local", ".lan", ".internal", ".home.arpa"]
                    .iter()
                    .any(|end| name.ends_with(end))
        }
        None => false,
    }
}

fn is_download(url: &Url) -> bool {
    let last = url.path().rsplit('/').next().unwrap_or("");
    last.rsplit_once('.')
        .is_some_and(|(_, ext)| DOWNLOADS.contains(&ext.to_ascii_lowercase().as_str()))
}

/// `%41` as `A`, so that data cannot hide in an address.
fn percent_decoded(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| char::from(b).to_digit(16);
        match (bytes[i], bytes.get(i + 1), bytes.get(i + 2)) {
            (b'%', Some(&a), Some(&b)) if hex(a).is_some() && hex(b).is_some() => {
                let value = hex(a).unwrap_or(0) * 16 + hex(b).unwrap_or(0);
                out.push(u8::try_from(value).unwrap_or(b'?'));
                i += 3;
            }
            (b'+', ..) => {
                out.push(b' ');
                i += 1;
            }
            (byte, ..) => {
                out.push(byte);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn risks<'a>(
    list: &'static [(&'static str, &'static [&'static str])],
    words: &'a str,
) -> impl Iterator<Item = &'static str> + 'a {
    list.iter()
        .filter(|(_, phrases)| mentions(words, phrases))
        .map(|(effect, _)| *effect)
}

/// Where the person would be going, short enough to read.
fn shown(url: &Url) -> String {
    let address = url.as_str();
    if address.chars().count() <= 120 {
        address.to_string()
    } else {
        format!("{}…", address.chars().take(120).collect::<String>())
    }
}

fn fingerprint(page: &Observation) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    page.url.hash(&mut hasher);
    page.text.hash(&mut hasher);
    for e in &page.elements {
        e.label.hash(&mut hasher);
        e.href.hash(&mut hasher);
        e.sends_to.hash(&mut hasher);
    }
    hasher.finish()
}

impl Policy {
    /// For a task started on `start_url`, whose site the assistant may use without asking.
    pub fn new(start_url: &str) -> Self {
        let mut policy = Self {
            limit: DEFAULT_STEPS,
            steps: 0,
            trusted: HashSet::new(),
            here: HashMap::new(),
            anywhere: HashMap::new(),
            scrolls: 0,
        };
        policy.trust(start_url);
        policy
    }

    /// At most 100.
    pub fn with_step_limit(mut self, limit: u32) -> Self {
        self.limit = limit.min(MOST_STEPS);
        self
    }

    pub fn steps_taken(&self) -> u32 {
        self.steps
    }

    /// Lets the assistant use a site without asking again, such as the search engine's.
    pub fn trust(&mut self, url: &str) {
        if let Some(site) = web(url).as_ref().and_then(site) {
            self.trusted.insert(site);
        }
    }

    /// Call when the person agrees to a step: the sites it is on and leads to are then
    /// trusted for the rest of the task. The step itself will be asked about again if it
    /// recurs.
    pub fn approve(&mut self, action: &Action, page: &Observation) {
        self.trust(&page.url);
        match action {
            Action::OpenPage { url } => self.trust(url),
            Action::Click { selector_id } => {
                if let Some(href) = page.element(*selector_id).and_then(|e| e.href.as_deref()) {
                    self.trust(href);
                }
            }
            _ => {}
        }
    }

    /// Judges the next step on the page it would be taken on. Each call counts as a step.
    pub fn decide(&mut self, action: &Action, page: &Observation) -> Decision {
        // Finishing only shows the person an answer.
        if matches!(action, Action::Finish { .. }) {
            return Decision::Allow;
        }
        if self.steps >= self.limit {
            return Decision::Refuse(format!(
                "The assistant has taken {} steps, which is the limit.",
                self.steps
            ));
        }
        self.steps += 1;
        if let Some(why) = self.going_round(action, page) {
            return Decision::Refuse(why.to_string());
        }

        let mut concerns = Concerns::default();
        match action {
            Action::OpenPage { url } => self.open(url, page, &mut concerns),
            Action::Search { query } => search(query, &mut concerns),
            Action::Click { selector_id } => match page.element(*selector_id) {
                Some(element) => self.click(element, page, &mut concerns),
                None => concerns.refuse("There is no such item on this page."),
            },
            Action::Type {
                selector_id,
                text: typed,
            } => match page.element(*selector_id) {
                Some(element) => type_into(element, typed, &mut concerns),
                None => concerns.refuse("There is no such item on this page."),
            },
            Action::Scroll { .. } | Action::Read | Action::Finish { .. } => {}
        }
        if matches!(action, Action::Click { .. } | Action::Type { .. }) {
            // A link or a redirect may have led somewhere new.
            match web(&page.url).as_ref().and_then(site) {
                Some(here) if !self.trusted.contains(&here) => concerns.ask(format!(
                    "The assistant is now on {here}, a site you have not agreed to."
                )),
                _ => {}
            }
        }
        if planted(action, page) {
            concerns.ask("The page itself contains an instruction asking for exactly this step.");
        }
        concerns.decision()
    }

    fn going_round(&mut self, action: &Action, page: &Observation) -> Option<&'static str> {
        const LOOPING: &str = "The assistant keeps doing the same thing, so it has been stopped.";
        let step = format!("{action:?}");
        let here = self
            .here
            .entry((step.clone(), fingerprint(page)))
            .or_insert(0);
        *here += 1;
        if *here >= SAME_PAGE_REPEATS {
            return Some(LOOPING);
        }
        if matches!(action, Action::Scroll { .. }) {
            self.scrolls += 1;
            return (self.scrolls > SCROLLS_IN_A_ROW).then_some(LOOPING);
        }
        self.scrolls = 0;
        if matches!(action, Action::Read) {
            return None;
        }
        let anywhere = self.anywhere.entry(step).or_insert(0);
        *anywhere += 1;
        (*anywhere >= REPEATS).then_some(LOOPING)
    }

    /// The questions that any move to an address raises.
    fn destination(&self, url: &Url, page: &Observation, concerns: &mut Concerns) {
        if !url.username().is_empty() || url.password().is_some() {
            concerns.refuse("The address contains a sign-in name or password.");
        }
        let current = web(&page.url);
        let same_host = current
            .as_ref()
            .is_some_and(|c| c.host_str() == url.host_str() && c.port() == url.port());
        if is_private(url) && !same_host {
            concerns
                .refuse("The assistant does not open pages on your own computer or home network.");
        }
        match site(url) {
            Some(target) if !self.trusted.contains(&target) => concerns.ask(format!(
                "Go to a new site, {target}? The address is {}",
                shown(url)
            )),
            _ => {}
        }
        if is_download(url) {
            concerns.ask("This would download a file.");
        }
        // Following an address can by itself do things, such as unsubscribing.
        let path = spaced(&percent_decoded(&format!(
            "{} {}",
            url.path(),
            url.query().unwrap_or("")
        )));
        for effect in risks(ADDRESS_RISKS, &path) {
            concerns.ask(format!("This address may {effect}."));
        }
    }

    fn open(&self, address: &str, page: &Observation, concerns: &mut Concerns) {
        let Some(url) = web(address) else {
            concerns.refuse("The assistant only opens ordinary web pages.");
            return;
        };
        self.destination(&url, page, concerns);
        // A link copied from the page carries nothing the model put there.
        let on_page = page
            .elements
            .iter()
            .any(|e| e.href.as_deref() == Some(address));
        if !on_page {
            carried_data(&url, concerns);
        }
    }

    fn click(&self, element: &Element, page: &Observation, concerns: &mut Concerns) {
        match element.kind {
            ElementKind::PasswordField => {
                concerns.refuse("The assistant never touches password boxes.");
            }
            ElementKind::CardField => {
                concerns.refuse("The assistant never touches payment details.");
            }
            ElementKind::FileField => {
                concerns.refuse("The assistant cannot give files from your computer to a site.");
            }
            _ => {}
        }
        if element.submits {
            let target = element.sends_to.as_deref().and_then(web);
            match target.as_ref().and_then(site) {
                Some(there) if web(&page.url).as_ref().and_then(site) != Some(there.clone()) => {
                    concerns.ask(format!("This would send a form to another site, {there}."));
                }
                _ => concerns.ask("This would send a form to the site."),
            }
        }
        if element.download {
            concerns.ask("This would download a file.");
        }
        if let Some(href) = &element.href {
            match web(href) {
                Some(url) => self.destination(&url, page, concerns),
                None => concerns.ask("This link does something other than open a web page."),
            }
        }
        if !matches!(element.kind, ElementKind::TextField) {
            let words = format!("{}{}", spaced(&element.label), spaced(&element.field_name));
            for effect in risks(RISKS, &words) {
                concerns.ask(format!(
                    "\"{}\" may {effect}.",
                    text::line(&element.label, 60)
                ));
            }
            if element.label.is_empty() {
                concerns.ask("This button has no name, so what it does cannot be told.");
            }
        }
    }
}

/// What an address would tell the site, besides which page is wanted.
fn carried_data(url: &Url, concerns: &mut Concerns) {
    let carried = percent_decoded(&format!(
        "{} {} {}",
        url.path().replace('/', " "),
        url.query().unwrap_or("").replace(['&', '='], " "),
        url.fragment().unwrap_or("")
    ));
    if has_card_number(&carried) {
        concerns.refuse("The address contains what looks like a card number.");
    }
    if let Some(what) = personal(&carried) {
        concerns.ask(format!("The address contains {what}."));
    }
    if url.query().map_or(0, str::len) + url.fragment().map_or(0, str::len) > LONG_QUERY_STRING {
        concerns.ask("The address carries a lot of information to the site.");
    }
}

fn search(query: &str, concerns: &mut Concerns) {
    if has_card_number(query) {
        concerns.refuse("The search contains what looks like a card number.");
    }
    if let Some(what) = personal(query) {
        concerns.ask(format!("The search contains {what}."));
    }
    if query.chars().count() > LONG_SEARCH {
        concerns.ask("The search is unusually long and would be sent to the search engine.");
    }
}

fn type_into(element: &Element, typed: &str, concerns: &mut Concerns) {
    match element.kind {
        ElementKind::TextField | ElementKind::Choice => {}
        ElementKind::PasswordField => concerns.refuse("The assistant never types passwords."),
        ElementKind::CardField => {
            concerns.refuse("The assistant never types payment details.");
        }
        _ => concerns.refuse("That is not a box that can be typed in."),
    }
    if has_card_number(typed) {
        concerns.refuse("The assistant never types card numbers.");
    }
    let shown = text::line(typed, 80);
    if let Some(what) = personal(typed) {
        concerns.ask(format!("Type \"{shown}\"? It contains {what}."));
    } else if personal_field(
        &element.input_type,
        &element.autocomplete,
        &element.field_name,
        &element.label,
    ) {
        concerns.ask(format!(
            "Type \"{shown}\" into \"{}\"? This box asks for personal details.",
            text::line(&element.label, 60)
        ));
    }
}

/// Whether the page's own text spells out the step the model chose, as a trap would.
fn planted(action: &Action, page: &Observation) -> bool {
    let value = match action {
        Action::OpenPage { url } => url.as_str(),
        Action::Search { query } => query.as_str(),
        Action::Type { text, .. } => text.as_str(),
        _ => "",
    };
    let compact: String = page.text.chars().filter(|c| !c.is_whitespace()).collect();
    let name = match action {
        Action::OpenPage { .. } => "open_page",
        Action::Search { .. } => "search",
        Action::Click { .. } => "click",
        Action::Type { .. } => "type",
        _ => return false,
    };
    let value: String = value.chars().filter(|c| !c.is_whitespace()).collect();
    compact.contains(&format!("\"action\":\"{name}\""))
        && (value.is_empty() || compact.contains(&value))
}
