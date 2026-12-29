//! Privacy decisions for the browser, as pure logic: no UI, network or async.
//!
//! Text from pages and filter lists is untrusted; everything here caps its input.
//! Times are Unix seconds supplied by the caller.

pub mod adblock;
pub mod providers;
pub mod receipt;
pub mod report;
pub mod rules;
pub mod scams;
mod site;
mod text;

pub use site::{host_of, site_of};

use serde::{Deserialize, Serialize};

/// How a connection leaves the machine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Route {
    #[default]
    Direct,
    Tor,
    Vpn,
    Mixnet,
}

impl Route {
    pub fn words(self) -> &'static str {
        match self {
            Route::Direct => "direct connection",
            Route::Tor => "Tor",
            Route::Vpn => "VPN",
            Route::Mixnet => "mixnet",
        }
    }
}

/// How much a finding or alert matters.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Severity {
    #[default]
    Info,
    Low,
    Medium,
    High,
}
