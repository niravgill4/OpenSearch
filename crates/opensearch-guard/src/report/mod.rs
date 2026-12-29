//! What a page did, and a grade for it.

mod card;
mod signals;

pub use crate::Severity;
pub use card::{report_card, Finding, Grade, ReportCard};
pub use signals::{parse_signals, signal_script, PageSignals, SIGNAL_SCRIPT};
