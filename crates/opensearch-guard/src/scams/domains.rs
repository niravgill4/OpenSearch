//! Lookalike addresses and password or card forms on doubtful hosts.

use std::net::Ipv4Addr;

use url::Url;

use super::{Alert, AlertKind, HtmlHints};
use crate::site::{host_of, is_ip, site_of};
use crate::Severity;

struct Brand {
    name: &'static str,
    official: &'static [&'static str],
    /// Also owns `name` under country suffixes (`amazon.de`, `google.co.uk`).
    national: bool,
}

const fn brand(name: &'static str, official: &'static [&'static str], national: bool) -> Brand {
    Brand {
        name,
        official,
        national,
    }
}

const BRANDS: &[Brand] = &[
    brand(
        "paypal",
        &["paypal.com", "paypal.me", "paypalobjects.com"],
        true,
    ),
    brand(
        "google",
        &[
            "google.com",
            "googleapis.com",
            "gstatic.com",
            "googleusercontent.com",
        ],
        true,
    ),
    brand(
        "amazon",
        &["amazon.com", "amazonaws.com", "amazon.com.be"],
        true,
    ),
    brand("apple", &["apple.com", "apple.news", "icloud.com"], true),
    brand(
        "microsoft",
        &[
            "microsoft.com",
            "microsoftonline.com",
            "live.com",
            "office.com",
            "windows.com",
        ],
        true,
    ),
    brand("outlook", &["outlook.com"], true),
    brand(
        "facebook",
        &["facebook.com", "fb.com", "messenger.com"],
        true,
    ),
    brand("instagram", &["instagram.com"], false),
    brand("whatsapp", &["whatsapp.com", "whatsapp.net"], false),
    brand("netflix", &["netflix.com"], false),
    brand("ebay", &["ebay.com"], true),
    brand("walmart", &["walmart.com", "walmart.ca"], false),
    brand("linkedin", &["linkedin.com"], false),
    brand("twitter", &["twitter.com", "x.com"], false),
    brand("dropbox", &["dropbox.com"], false),
    brand("adobe", &["adobe.com", "adobelogin.com"], false),
    brand("spotify", &["spotify.com"], false),
    brand("roblox", &["roblox.com"], false),
    brand(
        "steamcommunity",
        &["steamcommunity.com", "steampowered.com"],
        false,
    ),
    brand("coinbase", &["coinbase.com"], false),
    brand("binance", &["binance.com", "binance.us"], false),
    brand("metamask", &["metamask.io"], false),
    brand("chase", &["chase.com"], false),
    brand("wellsfargo", &["wellsfargo.com"], false),
    brand("bankofamerica", &["bankofamerica.com"], false),
    brand("citibank", &["citibank.com", "citi.com"], true),
    brand("hsbc", &["hsbc.com", "hsbc.co.uk"], true),
    brand("barclays", &["barclays.com", "barclays.co.uk"], true),
    brand("santander", &["santander.com", "santander.co.uk"], true),
    brand("lloydsbank", &["lloydsbank.com"], false),
    brand("usps", &["usps.com"], false),
    brand("fedex", &["fedex.com"], true),
    brand("yahoo", &["yahoo.com"], true),
];

/// Words that turn a brand name in someone else's address into bait.
const LURES: &[&str] = &[
    "login",
    "signin",
    "secure",
    "security",
    "verify",
    "verification",
    "account",
    "accounts",
    "update",
    "support",
    "confirm",
    "billing",
    "wallet",
    "unlock",
    "recovery",
    "helpdesk",
    "alert",
];
const RISKY_SUFFIXES: &[&str] = &[
    "zip", "mov", "top", "xyz", "tk", "ml", "ga", "cf", "gq", "icu", "click", "link", "work",
    "rest", "cam", "sbs", "cfd", "buzz", "monster", "quest",
];
/// Sites a login or payment form may reasonably post to from elsewhere.
const FORM_PROVIDERS: &[&str] = &[
    "google.com",
    "microsoftonline.com",
    "live.com",
    "apple.com",
    "facebook.com",
    "paypal.com",
    "stripe.com",
    "okta.com",
    "auth0.com",
    "adyen.com",
    "braintreegateway.com",
];
pub(super) fn risky_suffix(host: &str) -> bool {
    host.rsplit('.')
        .next()
        .is_some_and(|tld| RISKY_SUFFIXES.contains(&tld))
}

pub(super) fn check(url: &str, hints: &HtmlHints, alerts: &mut Vec<Alert>) {
    let Some(host) = host_of(url) else {
        return;
    };
    let lookalike = lookalike(&host);
    if let Some((severity, explanation)) = &lookalike {
        alerts.push(Alert::new(
            AlertKind::LookalikeDomain,
            *severity,
            &host,
            explanation,
        ));
    }
    if hints.has_password_field || hints.has_card_field {
        if let Some(why) = risky_form(url, &host, lookalike.is_some(), hints) {
            let evidence = format!("{host}: {why}");
            let explanation =
                "Do not type a password or card number here unless you are sure who receives it.";
            alerts.push(Alert::new(
                AlertKind::RiskyCredentialForm,
                Severity::High,
                &evidence,
                explanation,
            ));
        }
    }
}

fn risky_form(url: &str, host: &str, lookalike: bool, hints: &HtmlHints) -> Option<String> {
    let local = host == "localhost"
        || host == "[::1]"
        || host
            .parse::<Ipv4Addr>()
            .is_ok_and(|ip| ip.is_private() || ip.is_loopback());
    if local {
        return None;
    }
    if lookalike {
        return Some("the address imitates a well-known name".into());
    }
    if is_ip(host) {
        return Some("the form is on a bare network address".into());
    }
    if Url::parse(url.trim()).is_ok_and(|u| u.scheme() == "http") {
        return Some("the page is not encrypted".into());
    }
    if risky_suffix(host) {
        return Some("the address ending is often used by scams".into());
    }
    if host.split('.').count() >= 5 {
        return Some("the address is unusually deep".into());
    }
    let site = site_of(host);
    let elsewhere = hints
        .form_action_hosts
        .iter()
        .take(20)
        .map(|h| site_of(h))
        .find(|other| {
            !other.is_empty() && *other != site && !FORM_PROVIDERS.contains(&other.as_str())
        });
    elsewhere.map(|other| format!("the form sends what you type to {other}"))
}

/// The registrable domain split into its name and its public suffix.
fn split(site: &str) -> (&str, &str) {
    site.split_once('.').unwrap_or((site, ""))
}

fn is_official(host: &str, site: &str) -> bool {
    let (label, suffix) = split(site);
    // Matched against the host, because some country domains are not listed suffixes.
    let under = |d: &&str| {
        host.strip_suffix(*d)
            .is_some_and(|rest| rest.is_empty() || rest.ends_with('.'))
    };
    let country =
        suffix.rsplit('.').next().is_some_and(|tld| tld.len() == 2) && !suffix.contains("github");
    BRANDS
        .iter()
        .any(|b| b.official.iter().any(under) || (b.national && country && label == b.name))
}

fn lookalike(host: &str) -> Option<(Severity, String)> {
    let site = site_of(host);
    if is_ip(host) || is_official(host, &site) {
        return None;
    }
    let (label, _) = split(&site);
    let imitates = |name: &str, how: &str| {
        Some((
            Severity::High,
            format!("This address {how} \"{name}\", but it is not that company's site."),
        ))
    };
    if label.starts_with("xn--") {
        return foreign_letters(label);
    }
    for word in std::iter::once(label).chain(label.split('-')) {
        if let Some(name) = disguised(word) {
            return imitates(name, "uses look-alike characters to resemble");
        }
    }
    if let Some(name) = misspelt(label) {
        return imitates(name, "is a near-miss spelling of");
    }
    if let Some(b) = BRANDS
        .iter()
        .find(|b| b.official.iter().any(|d| embeds(host, d)))
    {
        return imitates(b.name, "starts like the real domain of");
    }
    if let Some(name) = bait(host, label) {
        return imitates(
            name,
            "puts a familiar name next to sign-in words to suggest",
        );
    }
    let exact = BRANDS
        .iter()
        .find(|b| b.name == label && risky_suffix(&site))?;
    let text = format!(
        "The name \"{}\" is under an unusual ending that the company may not own.",
        exact.name
    );
    Some((Severity::Medium, text))
}

/// `paypal.com.example.net`: the real domain appears, but not at the end.
fn embeds(host: &str, official: &str) -> bool {
    let after = |rest: &str| rest.starts_with('.');
    host.strip_prefix(official).is_some_and(after)
        || host
            .match_indices(official)
            .any(|(i, _)| host[..i].ends_with('.') && after(&host[i + official.len()..]))
}

fn bait(host: &str, label: &str) -> Option<&'static str> {
    let words: Vec<&str> = host.split(['.', '-']).collect();
    let lured = words.iter().any(|w| LURES.contains(w));
    BRANDS.iter().map(|b| b.name).find(|&name| {
        let joined = label
            .strip_prefix(name)
            .is_some_and(|rest| LURES.contains(&rest));
        joined || (lured && label != name && words.contains(&name))
    })
}

/// Digits and letter pairs standing in for letters: `paypa1`, `rnicrosoft`, `g00gle`.
fn disguised(word: &str) -> Option<&'static str> {
    let plain = word
        .replace("rn", "m")
        .replace("vv", "w")
        .replace('0', "o")
        .replace('3', "e")
        .replace('5', "s");
    let variants = [plain.replace('1', "l"), plain.replace('1', "i")];
    BRANDS
        .iter()
        .map(|b| b.name)
        .find(|&name| word != name && variants.iter().any(|v| v == name))
}

/// One slip from a long brand name, or one doubled letter in a shorter one.
fn misspelt(label: &str) -> Option<&'static str> {
    if BRANDS.iter().any(|b| b.name == label) {
        return None;
    }
    BRANDS.iter().map(|b| b.name).find(|&name| {
        let same_start = label.bytes().next() == name.bytes().next();
        let doubled =
            name.len() >= 6 && label.len() == name.len() + 1 && has_extra_double(label, name);
        doubled || (name.len() >= 7 && same_start && one_edit(label.as_bytes(), name.as_bytes()))
    })
}

fn has_extra_double(label: &str, name: &str) -> bool {
    let bytes = label.as_bytes();
    (1..bytes.len()).any(|i| {
        bytes[i] == bytes[i - 1] && [&bytes[..i], &bytes[i + 1..]].concat() == name.as_bytes()
    })
}

/// Exactly one insertion, deletion, substitution or swap of neighbours.
fn one_edit(a: &[u8], b: &[u8]) -> bool {
    if a == b || a.len().abs_diff(b.len()) > 1 {
        return false;
    }
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[prefix..], &b[prefix..]);
    match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => a == &b[1..],
        std::cmp::Ordering::Greater => &a[1..] == b,
        std::cmp::Ordering::Equal => {
            a[1..] == b[1..] || (a.len() > 1 && a[0] == b[1] && a[1] == b[0] && a[2..] == b[2..])
        }
    }
}

/// Internationalised names: letters from other alphabets that pass for Latin ones.
fn foreign_letters(label: &str) -> Option<(Severity, String)> {
    let shown = idna::domain_to_unicode(label).0;
    let skeleton: String = shown.chars().map(latin_twin).collect();
    if let Some(b) = BRANDS
        .iter()
        .find(|b| skeleton.split('-').any(|w| w == b.name))
    {
        let text = format!(
            "This address shows as \"{shown}\" and uses foreign letters to resemble \"{}\".",
            b.name
        );
        return Some((Severity::High, text));
    }
    let latin = shown.chars().any(|c| c.is_ascii_alphabetic());
    let other = shown.chars().any(|c| matches!(c, '\u{370}'..='\u{52f}'));
    let text = format!(
        "This address shows as \"{shown}\" and mixes alphabets, which is used to imitate names."
    );
    (latin && other).then_some((Severity::Medium, text))
}

/// The Latin letter a Cyrillic, Greek or accented letter is easily mistaken for.
fn latin_twin(c: char) -> char {
    match c {
        'а' | 'α' | 'à' | 'á' | 'â' | 'ä' | 'ã' | 'å' | 'ạ' => 'a',
        'с' | 'ç' => 'c',
        'ԁ' => 'd',
        'е' | 'ё' | 'è' | 'é' | 'ê' | 'ë' | 'ẹ' => 'e',
        'ɡ' => 'g',
        'һ' => 'h',
        'і' | 'ї' | 'ι' | 'ı' | 'ì' | 'í' | 'î' | 'ï' => 'i',
        'ј' => 'j',
        'к' | 'κ' => 'k',
        'ӏ' | 'ⅼ' => 'l',
        'м' => 'm',
        'п' | 'ñ' => 'n',
        'о' | 'ο' | 'σ' | 'ò' | 'ó' | 'ô' | 'ö' | 'õ' | 'ø' | 'ọ' => 'o',
        'р' | 'ρ' => 'p',
        'ԛ' => 'q',
        'г' => 'r',
        'ѕ' => 's',
        'т' | 'τ' => 't',
        'υ' | 'ц' | 'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ν' | 'ѵ' => 'v',
        'ԝ' => 'w',
        'х' | 'χ' => 'x',
        'у' | 'ү' | 'ý' => 'y',
        other => other,
    }
}
