//! Wording that pressures or deceives. Each rule wants corroboration before it speaks, so
//! that ordinary shop, news and bank pages stay quiet.

use std::sync::LazyLock;

use regex::Regex;

use super::{Alert, AlertKind, HtmlHints};
use crate::Severity;

/// Any run of one sentence; a full stop inside a number does not end it.
const RUN: &str = r"(?:[^.!?\n]|\.\d)";

/// A case-insensitive pattern in which `~` stands for [`RUN`].
fn re(pattern: &str) -> Regex {
    let pattern = pattern.replace('~', RUN);
    Regex::new(&format!("(?i){pattern}")).expect("the patterns are fixed and tested")
}

fn all(patterns: &[&str]) -> Vec<Regex> {
    patterns.iter().map(|p| re(p)).collect()
}

static COUNTDOWN: LazyLock<Regex> = LazyLock::new(|| {
    re(r"\b(offer|deal|sale|price|discount)~{0,30}?\b(ends|expires)( in)? \d{1,2}:\d{2}(:\d{2})?")
});
static URGENCY: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    all(&[
        r"\bhurry\b",
        r"\bact (now|fast|immediately)\b",
        r"\blast chance\b",
        r"\b(offer|deal|sale) (ends|expires) (soon|today|tonight|in \d+ (minutes?|seconds?))",
        r"\bbefore it'?s (too late|gone)\b",
        r"\bdon'?t miss out\b",
    ])
});
static SELLING: LazyLock<Regex> = LazyLock::new(|| {
    re(r"[$£€] ?\d|% off\b|\b(offer|deal|sale|price|discount|order|buy|shop|basket|cart)\b")
});
static SCARCITY: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    all(&[
        r"\bonly \d+ (items? )?(left|remaining)\b",
        r"\b\d+ (other )?(people|shoppers|customers) (are )?(viewing|looking at|watching)\b",
        r"\b(selling fast|almost (gone|sold out)|going fast)\b",
        r"\b\d+ (sold|bought) in the (last|past) \d+",
        r"\b(limited (stock|quantities)|while (stocks?|supplies) last)\b",
    ])
});
static FEES: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    all(&[
        r"\b(service|convenience|processing|booking|handling|resort|platform|activation) fees?\b~{0,30}?\b(added|applied|charged|calculated) ~{0,15}?checkout\b",
        r"\bplus (a )?[$£€] ?\d+(\.\d\d)? (service|convenience|processing|booking|handling) fee",
    ])
});
static PAID_EXTRA: LazyLock<Regex> = LazyLock::new(|| {
    re(r"insurance|protection|warranty|donat|membership|premium|priority|[$£€] ?\d")
});
static TRAP: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    all(&[
        r"\bjust pay ~{0,20}?shipping\b",
        r"\btrial for (just |only )?[$£€] ?[0-5](\.\d\d)?\b",
        r"\byou will (automatically )?be enrolled\b",
    ])
});
static HARD_CANCEL: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    all(&[
        r"\bto cancel,? (you )?(must|need to|have to) (call|phone|mail|write)\b",
        r"\bcancell?(ation)?~{0,20}?\bonly by (phone|mail|post|calling)\b",
    ])
});
static RECURRING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(billed|charged)\b~{0,40}?\b(every|per|a|each) (\d+ )?(day|week|month)s?\b|\bthen ~{0,30}?(per|a|/ ?) ?(month|mo\b|week)",
    )
});
static SHOP: LazyLock<Regex> = LazyLock::new(|| re(r"add to (cart|basket|bag)|buy now|checkout"));
static DISCOUNT: LazyLock<Regex> = LazyLock::new(|| re(r"\b(up to )?[7-9]\d ?% off\b"));
static CONTACT: LazyLock<Regex> = LazyLock::new(|| {
    re(r"contact|returns?\b|refund|customer (service|care)|phone|[\w.+-]+@[\w-]+\.\w+")
});
static IRREVERSIBLE: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(bank transfer|wire transfer|western union|moneygram|crypto(currency)?|bitcoin|gift cards?)~{0,20}?\bonly\b",
    )
});
static INFECTED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\byour (computer|pc|device|system|windows|mac|iphone)\b~{0,30}?\b(infected|compromised|hacked)\b",
    )
});
static LOCKED: LazyLock<Regex> = LazyLock::new(|| {
    re(r"\byour (computer|pc|device|system|windows|mac|iphone)\b~{0,30}?\b(locked|blocked)\b")
});
static PHONE: LazyLock<Regex> =
    LazyLock::new(|| re(r"(\+?\d{1,2}[ .-]?)?\(?\b\d{3}\)?[ .-]?\d{3}[ .-]?\d{4}\b"));
static CALL_NOW: LazyLock<Regex> =
    LazyLock::new(|| re(r"\bcall (microsoft|apple|windows|support|us|now|toll.free)\b"));
static STAY_PUT: LazyLock<Regex> =
    LazyLock::new(|| re(r"\bdo not (shut ?down|close|restart|turn off)\b"));
static SEED: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\b(enter(ing)?|typ(e|ing)|submit(ting)?|import(ing)?|provid(e|ing))\b~{0,25}?\b(seed|recovery|secret) phrase",
    )
});
static NEGATION: LazyLock<Regex> =
    LazyLock::new(|| re(r"\b(never|not|don'?t|won'?t|no one)\b[^.!?]{0,30}$"));
static DOUBLING: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"\bsend ~{0,12}?\b(btc|eth|bitcoin|sol|usdt)\b[^!?]{0,100}?\b(get|receive)\b~{0,25}?\bback\b|\bdouble your (bitcoin|crypto|btc|eth)\b",
    )
});
static WALLET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(bc1[a-z0-9]{25,60}|0x[a-fA-F0-9]{40}|[13][a-km-zA-HJ-NP-Z1-9]{25,34})\b")
        .expect("the patterns are fixed and tested")
});
static RETURNS: LazyLock<Regex> =
    LazyLock::new(|| re(r"\bguaranteed (daily|weekly|monthly) (returns?|profits?)\b"));
static CRYPTO: LazyLock<Regex> = LazyLock::new(|| re(r"\b(crypto|bitcoin|btc|usdt|forex|token)"));

/// The match with a little of what surrounds it, so the person can find it on the page.
fn quote(text: &str, start: usize, end: usize) -> String {
    let before = text[..start]
        .char_indices()
        .rev()
        .nth(14)
        .map_or(0, |(i, _)| i);
    let after = text[end..]
        .char_indices()
        .nth(15)
        .map_or(text.len(), |(i, _)| end + i);
    text[before..after].trim().chars().take(90).collect()
}

fn find(pattern: &Regex, text: &str) -> Option<String> {
    pattern.find(text).map(|m| quote(text, m.start(), m.end()))
}

fn first_of(patterns: &[Regex], text: &str) -> Option<String> {
    patterns.iter().find_map(|p| find(p, text))
}

fn say(
    alerts: &mut Vec<Alert>,
    kind: AlertKind,
    severity: Severity,
    quotes: &[String],
    explanation: &str,
) {
    let evidence = quotes
        .iter()
        .take(2)
        .cloned()
        .collect::<Vec<_>>()
        .join(" | ");
    alerts.push(Alert::new(kind, severity, &evidence, explanation));
}

pub(super) fn check(url_is_risky: bool, text: &str, hints: &HtmlHints, alerts: &mut Vec<Alert>) {
    pressure(text, alerts);
    money(text, hints, alerts);
    fake_shop(url_is_risky, text, alerts);
    tech_support(text, alerts);
    crypto(text, alerts);
}

fn pressure(text: &str, alerts: &mut Vec<Alert>) {
    let countdown = find(&COUNTDOWN, text);
    let timed = countdown.is_some();
    let urgent: Vec<String> = countdown
        .into_iter()
        .chain(URGENCY.iter().filter_map(|p| find(p, text)))
        .collect();
    // News and campaigns also say "act now"; only pressure to buy is reported.
    if urgent.len() >= 2 && SELLING.is_match(text) {
        let severity = if timed {
            Severity::Medium
        } else {
            Severity::Low
        };
        let why = "The page is rushing you. Real offers can usually wait while you check them.";
        say(alerts, AlertKind::Urgency, severity, &urgent, why);
    }
    let scarce: Vec<String> = SCARCITY.iter().filter_map(|p| find(p, text)).collect();
    if scarce.len() >= 2 {
        let why = "Several claims that it is running out. Such counters are often invented.";
        say(alerts, AlertKind::Scarcity, Severity::Low, &scarce, why);
    }
}

fn money(text: &str, hints: &HtmlHints, alerts: &mut Vec<Alert>) {
    if let Some(fee) = first_of(&FEES, text) {
        let why = "An extra fee is added late. Compare the final total, not the advertised price.";
        say(alerts, AlertKind::HiddenFees, Severity::Medium, &[fee], why);
    }
    let ticked: Vec<String> = hints
        .prechecked_labels
        .iter()
        .take(50)
        .map(|label| crate::text::squash(crate::text::truncate(label, 400), 90))
        .filter(|label| PAID_EXTRA.is_match(label))
        .collect();
    if !ticked.is_empty() {
        let why = "A paid extra is already ticked for you. Untick it if you did not choose it.";
        say(
            alerts,
            AlertKind::PreTickedExtras,
            Severity::Medium,
            &ticked,
            why,
        );
    }
    let recurring = find(&RECURRING, text);
    let hard_cancel = first_of(&HARD_CANCEL, text);
    let trap = first_of(&TRAP, text);
    if let (Some(recurring), Some(hook)) = (recurring, trap.or(hard_cancel)) {
        let severity = if hints.has_card_field {
            Severity::High
        } else {
            Severity::Medium
        };
        let why = "A cheap or free start turns into a repeating charge that is made hard to stop.";
        say(
            alerts,
            AlertKind::SubscriptionTrap,
            severity,
            &[hook, recurring],
            why,
        );
    }
}

fn fake_shop(url_is_risky: bool, text: &str, alerts: &mut Vec<Alert>) {
    if !SHOP.is_match(text) {
        return;
    }
    let discounts: Vec<String> = DISCOUNT
        .captures_iter(text)
        .filter(|c| c.get(1).is_none())
        .take(2)
        .filter_map(|c| c.get(0).map(|m| quote(text, m.start(), m.end())))
        .collect();
    let deep_discounts = discounts.len() >= 2;
    let irreversible = find(&IRREVERSIBLE, text);
    let signals = [
        deep_discounts,
        irreversible.is_some(),
        !CONTACT.is_match(text),
        url_is_risky,
    ]
    .into_iter()
    .filter(|&s| s)
    .count();
    if signals < 2 || !(deep_discounts || irreversible.is_some()) {
        return;
    }
    let severity = if signals >= 3 {
        Severity::High
    } else {
        Severity::Medium
    };
    let quotes: Vec<String> = irreversible.into_iter().chain(discounts).collect();
    let why = "This looks like a fake shop: check for a real address and pay only by a method you can dispute.";
    say(alerts, AlertKind::FakeShop, severity, &quotes, why);
}

fn tech_support(text: &str, alerts: &mut Vec<Alert>) {
    // A locked device alone is an ordinary help topic; "do not shut down" is not.
    let stay = STAY_PUT.is_match(text);
    let infected = find(&INFECTED, text).filter(|_| stay || CALL_NOW.is_match(text));
    let claim = infected.or_else(|| find(&LOCKED, text).filter(|_| stay));
    let (Some(claim), Some(phone)) = (claim, find(&PHONE, text)) else {
        return;
    };
    let why =
        "Real security warnings never ask you to phone a number. Close the page and do not call.";
    say(
        alerts,
        AlertKind::TechSupport,
        Severity::High,
        &[claim, phone],
        why,
    );
}

fn crypto(text: &str, alerts: &mut Vec<Alert>) {
    // Only the words just before matter, which also keeps many matches cheap.
    let negated = |at: usize| {
        let from = text[..at]
            .char_indices()
            .rev()
            .nth(59)
            .map_or(0, |(i, _)| i);
        NEGATION.is_match(&text[from..at])
    };
    let asks_for_seed = SEED.find_iter(text).find(|m| !negated(m.start()));
    if let Some(m) = asks_for_seed {
        let why = "Anyone with your recovery phrase owns your wallet. No honest site asks for it.";
        say(
            alerts,
            AlertKind::CryptoScam,
            Severity::High,
            &[quote(text, m.start(), m.end())],
            why,
        );
    } else if let (Some(promise), Some(wallet)) = (find(&DOUBLING, text), find(&WALLET, text)) {
        let why = "Nobody sends back more crypto than you send them. The money will be gone.";
        say(
            alerts,
            AlertKind::CryptoScam,
            Severity::High,
            &[promise, wallet],
            why,
        );
    } else if let (Some(promise), true) = (find(&RETURNS, text), CRYPTO.is_match(text)) {
        let why = "Guaranteed investment returns do not exist.";
        say(
            alerts,
            AlertKind::CryptoScam,
            Severity::Medium,
            &[promise],
            why,
        );
    }
}
