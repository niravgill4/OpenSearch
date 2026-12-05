use rand::rngs::OsRng;
use rand::RngCore;
use zeroize::{Zeroize, ZeroizeOnDrop};

use crate::error::NetError;

const STATE_WIRE_LEN: usize = 16 + 32 + 8 + 4; // 60 bytes

/// Session routing state split across non-colluding nodes using k-of-k XOR secret sharing.
#[derive(Debug, Clone, PartialEq, Eq, Zeroize, ZeroizeOnDrop)]
pub struct SessionRoutingState {
    pub session_id: [u8; 16],
    pub destination_hash: [u8; 32],
    pub epoch: u64,
    pub route_flags: u32,
}

impl SessionRoutingState {
    pub fn to_bytes(&self) -> [u8; STATE_WIRE_LEN] {
        let mut out = [0u8; STATE_WIRE_LEN];
        out[0..16].copy_from_slice(&self.session_id);
        out[16..48].copy_from_slice(&self.destination_hash);
        out[48..56].copy_from_slice(&self.epoch.to_le_bytes());
        out[56..60].copy_from_slice(&self.route_flags.to_le_bytes());
        out
    }

    pub fn from_bytes(bytes: &[u8; STATE_WIRE_LEN]) -> Self {
        let mut session_id = [0u8; 16];
        session_id.copy_from_slice(&bytes[0..16]);
        let mut destination_hash = [0u8; 32];
        destination_hash.copy_from_slice(&bytes[16..48]);
        let epoch = u64::from_le_bytes(bytes[48..56].try_into().unwrap());
        let route_flags = u32::from_le_bytes(bytes[56..60].try_into().unwrap());
        Self {
            session_id,
            destination_hash,
            epoch,
            route_flags,
        }
    }
}

/// One information-theoretic secret share of a `SessionRoutingState`.
#[derive(Debug, Clone)]
pub struct ObliviousStateShare {
    pub share_index: usize,
    pub total_shares: usize,
    pub share_bytes: [u8; STATE_WIRE_LEN],
    pub mac: [u8; 32],
}

/// Coordinator for splitting and reconstructing k-of-k XOR secret-shared oblivious session state.
pub struct SplitStateCoordinator;

impl SplitStateCoordinator {
    /// Splits `state` into `num_shares` (`>= 2`) uniform XOR shares authenticated with `integrity_key`.
    pub fn split(
        state: &SessionRoutingState,
        num_shares: usize,
        integrity_key: &[u8; 32],
    ) -> Result<Vec<ObliviousStateShare>, NetError> {
        if num_shares < 2 {
            return Err(NetError::Mixnet(
                "oblivious split-state requires at least 2 shares".to_string(),
            ));
        }

        let mut acc = state.to_bytes();
        let mut raw_shares = Vec::with_capacity(num_shares);

        for _ in 0..(num_shares - 1) {
            let mut r = [0u8; STATE_WIRE_LEN];
            OsRng.fill_bytes(&mut r);
            for (a, b) in acc.iter_mut().zip(r.iter()) {
                *a ^= *b;
            }
            raw_shares.push(r);
        }
        raw_shares.push(acc);

        let shares = raw_shares
            .into_iter()
            .enumerate()
            .map(|(idx, share_bytes)| ObliviousStateShare {
                share_index: idx,
                total_shares: num_shares,
                mac: compute_share_mac(integrity_key, idx, num_shares, &share_bytes),
                share_bytes,
            })
            .collect();

        Ok(shares)
    }

    /// Verifies all `k` shares and reconstructs the original `SessionRoutingState`.
    pub fn reconstruct(
        shares: &[ObliviousStateShare],
        integrity_key: &[u8; 32],
    ) -> Result<SessionRoutingState, NetError> {
        if shares.len() < 2 {
            return Err(NetError::Mixnet(
                "cannot reconstruct oblivious state from fewer than 2 shares".to_string(),
            ));
        }
        let expected_total = shares[0].total_shares;
        if shares.len() != expected_total {
            return Err(NetError::Mixnet(format!(
                "expected {} oblivious shares, got {}",
                expected_total,
                shares.len()
            )));
        }

        let mut seen = vec![false; expected_total];
        let mut acc = [0u8; STATE_WIRE_LEN];

        for share in shares {
            if share.total_shares != expected_total || share.share_index >= expected_total {
                return Err(NetError::Mixnet("invalid oblivious share metadata".to_string()));
            }
            if seen[share.share_index] {
                return Err(NetError::Mixnet("duplicate oblivious share index".to_string()));
            }
            let expected_mac = compute_share_mac(
                integrity_key,
                share.share_index,
                share.total_shares,
                &share.share_bytes,
            );
            if expected_mac != share.mac {
                return Err(NetError::Mixnet(
                    "oblivious share MAC verification failed".to_string(),
                ));
            }
            seen[share.share_index] = true;
            for (a, b) in acc.iter_mut().zip(share.share_bytes.iter()) {
                *a ^= *b;
            }
        }

        Ok(SessionRoutingState::from_bytes(&acc))
    }
}

fn compute_share_mac(
    key: &[u8; 32],
    share_index: usize,
    total_shares: usize,
    share_bytes: &[u8; STATE_WIRE_LEN],
) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_keyed(key);
    hasher.update(b"opensearch-oblivious-share-v1");
    hasher.update(&(share_index as u64).to_le_bytes());
    hasher.update(&(total_shares as u64).to_le_bytes());
    hasher.update(share_bytes);
    *hasher.finalize().as_bytes()
}
