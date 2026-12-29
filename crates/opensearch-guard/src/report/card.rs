//! The site report card: 100 points, less the points of each finding.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::PageSignals;
use crate::receipt::{company_of, Connection, Outcome};
use crate::site::site_of;
use crate::Severity;

/// Calls before a technique counts, its points, and how the finding reads.
const TECHNIQUES: &[(&str, u64, u8, &str)] = &[
    (
        "canvas_read",
        1,
        8,
        "Reads back canvas pixels (a fingerprinting technique)",
    ),
    (
        "audio",
        1,
        8,
        "Renders hidden audio (a fingerprinting technique)",
    ),
    (
        "font_probe",
        30,
        8,
        "Measures many fonts (a fingerprinting technique)",
    ),
    (
        "webgl",
        3,
        6,
        "Queries your graphics card (a fingerprinting technique)",
    ),
    (
        "webrtc",
        1,
        5,
        "Opens a WebRTC channel (can reveal addresses; used in fingerprinting)",
    ),
    (
        "plugins",
        1,
        3,
        "Lists browser plugins (used in fingerprinting)",
    ),
    (
        "navigator",
        10,
        3,
        "Reads many browser details (used in fingerprinting)",
    ),
];
const PERMISSIONS: &[&str] = &[
    "camera",
    "microphone",
    "geolocation",
    "notifications",
    "clipboard",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Grade {
    #[default]
    A,
    B,
    C,
    D,
    F,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Finding {
    pub severity: Severity,
    pub title: String,
    pub detail: String,
    /// Taken off the score. The score is 100 less the sum, and never below zero.
    pub points: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ReportCard {
    pub site: String,
    pub grade: Grade,
    pub score: u8,
    pub findings: Vec<Finding>,
}

/// Grades one page from the connections it made and what the probe saw.
pub fn report_card(page: &str, connections: &[Connection], signals: &PageSignals) -> ReportCard {
    let site = site_of(page);
    let mut findings = Vec::new();
    let trackers_present = network(&site, connections, &mut findings);
    security(signals, trackers_present, &mut findings);
    fingerprinting(signals, &mut findings);
    tracking_state(signals, &mut findings);
    findings.sort_by_key(|f| std::cmp::Reverse((f.severity, f.points)));
    let lost: u32 = findings.iter().map(|f| u32::from(f.points)).sum();
    let score = 100u32.saturating_sub(lost) as u8;
    let grade = match score {
        90.. => Grade::A,
        75.. => Grade::B,
        60.. => Grade::C,
        40.. => Grade::D,
        _ => Grade::F,
    };
    ReportCard {
        site,
        grade,
        score,
        findings,
    }
}

fn add(findings: &mut Vec<Finding>, severity: Severity, points: u8, title: &str, detail: String) {
    findings.push(Finding {
        severity,
        title: title.into(),
        detail,
        points,
    });
}

fn points(count: usize, each: usize, cap: usize) -> u8 {
    u8::try_from(count.saturating_mul(each).min(cap)).unwrap_or(u8::MAX)
}

/// Returns true when a known tracker was actually reached.
fn network(site: &str, connections: &[Connection], findings: &mut Vec<Finding>) -> bool {
    let (mut reached, mut stopped, mut others) =
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
    for c in connections {
        let other = site_of(&c.host);
        if other == site {
            continue;
        }
        let allowed = c.outcome == Outcome::Allowed;
        match company_of(&c.host).filter(|company| company.category.is_tracking()) {
            Some(company) if allowed => reached.insert(company.name),
            Some(company) => stopped.insert(company.name),
            None if allowed => others.insert(other),
            None => false,
        };
    }
    if !reached.is_empty() {
        let severity = if reached.len() >= 3 {
            Severity::High
        } else {
            Severity::Medium
        };
        let detail = format!("Data was sent to: {}.", list(&reached));
        add(
            findings,
            severity,
            points(reached.len(), 5, 30),
            "Contacts tracking companies",
            detail,
        );
    }
    if !stopped.is_empty() {
        let detail = format!("Stopped before reaching: {}.", list(&stopped));
        add(
            findings,
            Severity::Low,
            points(stopped.len(), 2, 10),
            "Tried to contact trackers that were blocked",
            detail,
        );
    }
    if others.len() > 3 {
        let detail = format!("{} other sites received a connection.", others.len());
        add(
            findings,
            Severity::Low,
            points(others.len() - 3, 1, 10),
            "Depends on many other sites",
            detail,
        );
    }
    !reached.is_empty()
}

fn list(names: &BTreeSet<&str>) -> String {
    names.iter().take(8).copied().collect::<Vec<_>>().join(", ")
}

fn security(signals: &PageSignals, trackers: bool, findings: &mut Vec<Finding>) {
    if signals.insecure {
        let detail = "Anyone on the network can read or change this page.".to_string();
        add(
            findings,
            Severity::High,
            30,
            "Connection is not encrypted",
            detail,
        );
        if signals.has_password_field {
            let detail = "A password typed here would travel in the clear.".to_string();
            add(
                findings,
                Severity::High,
                30,
                "Asks for a password without encryption",
                detail,
            );
        }
        if signals.has_card_field {
            let detail = "Card details typed here would travel in the clear.".to_string();
            add(
                findings,
                Severity::High,
                30,
                "Asks for card details without encryption",
                detail,
            );
        }
    }
    if signals.has_card_field && trackers {
        let detail = "Third-party tracking code runs on the page where you pay.".to_string();
        add(
            findings,
            Severity::High,
            10,
            "Payment form shares the page with trackers",
            detail,
        );
    }
}

fn fingerprinting(signals: &PageSignals, findings: &mut Vec<Finding>) {
    let mut used = 0;
    for &(key, threshold, cost, title) in TECHNIQUES {
        let calls = signals.fingerprint_calls.get(key).copied().unwrap_or(0);
        if calls >= threshold {
            used += 1;
            add(
                findings,
                Severity::Medium,
                cost,
                title,
                format!("Seen {calls} times."),
            );
        }
    }
    if used >= 3 {
        let detail = format!(
            "{used} separate techniques together can identify this device without cookies."
        );
        add(
            findings,
            Severity::High,
            10,
            "Looks like device fingerprinting",
            detail,
        );
    }
}

fn tracking_state(signals: &PageSignals, findings: &mut Vec<Finding>) {
    let cookies = signals.cookies_set as usize;
    if cookies > 0 {
        let detail = format!("The page's scripts set {cookies} cookies.");
        let cost = points(cookies / 3, 1, 8);
        let severity = if cost == 0 {
            Severity::Info
        } else {
            Severity::Low
        };
        add(findings, severity, cost, "Sets cookies", detail);
    }
    let keys = signals.storage_keys as usize;
    if keys > 0 {
        let detail = format!("The page saved {keys} items in browser storage.");
        let cost = points(keys / 5, 1, 5);
        let severity = if cost == 0 {
            Severity::Info
        } else {
            Severity::Low
        };
        add(
            findings,
            severity,
            cost,
            "Stores data on your device",
            detail,
        );
    }
    let asked: BTreeSet<&str> = PERMISSIONS
        .iter()
        .copied()
        .filter(|p| signals.permission_requests.iter().any(|r| r == p))
        .collect();
    if !asked.is_empty() {
        let detail = format!("Asked for: {}.", list(&asked));
        add(
            findings,
            Severity::Medium,
            points(asked.len(), 4, 12),
            "Requests device permissions",
            detail,
        );
    }
}
