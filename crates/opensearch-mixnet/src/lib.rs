//! A mix network: connections go through three relays, run by different people, in cells that
//! all look alike.
//!
//! Tor hides a user from each relay and each website, but someone who watches the lines at both
//! ends can match the amounts and times. Here that is made hard as well:
//!
//! - A connection sends and receives at a constant rate for as long as it lasts, whether or not
//!   there is anything to say. Empty cells are sealed like full ones.
//! - Every relay holds every cell for a random time, so the order changes on the way.
//! - Cells of all connections between two relays share one encrypted link.
//! - Each hop is set up with X25519 and ML-KEM-1024 together, with keys that are used once, so
//!   that a recording is of no use to a later quantum computer or to a thief of a relay's key.
//!
//! What it cannot do: relays see which cells belong together, so if one operator runs both the
//! first and the last relay of a connection, they can match when it starts and ends. That is
//! why a route never has two relays of the same operator. The last relay sees where the
//! connection goes, but not from whom. How much this hides depends on how many people use it.

mod client;
mod directory;
mod handshake;
mod link;
mod mux;
mod relay;

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

pub use client::{Lane, Mixnet};
pub use directory::{Directory, Publisher, RelayEntry, Rhythm, Signed};
pub use handshake::RelayKey;
pub use relay::{ExitPolicy, Relay};

/// How many relays a connection goes through.
pub const HOPS: usize = 3;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum MixError {
    #[error("the list of relays is not valid")]
    BadDirectory,
    #[error("the list of relays was not signed by its publisher")]
    BadSignature,
    #[error("the list of relays has expired")]
    Expired,
    #[error("there are not enough relays run by different people")]
    TooFewRelays,
    #[error("a relay did not answer")]
    Unreachable,
    #[error("a relay did not prove who it is")]
    Impostor,
    #[error("the connection through the relays broke")]
    Broken,
    #[error("the last relay could not reach the website")]
    Refused,
}

/// Whether `ip` is an address on the public internet. Nobody may use the browser or a relay to
/// reach the computer it runs on or the network that is in.
pub fn is_public_address(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_public_v4(v4),
            None => is_public_v6(v6),
        },
    }
}

fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    !(a == 0
        || a >= 224
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        // Carrier-grade NAT, 100.64.0.0/10.
        || (a == 100 && (64..128).contains(&b)))
}

fn is_public_v6(ip: Ipv6Addr) -> bool {
    // Only global unicast, 2000::/3, is public.
    ip.segments()[0] & 0xe000 == 0x2000
}
