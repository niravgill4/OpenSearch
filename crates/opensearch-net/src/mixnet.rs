use std::collections::VecDeque;

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use opensearch_vault::{HybridCiphertext, HybridKeypair, HybridPublicKey};
use rand::rngs::OsRng;
use rand::RngCore;
use zeroize::Zeroizing;

use crate::error::NetError;

/// Fixed wire size (in bytes) for every real and dummy cover Sphinx packet.
pub const SPHINX_PACKET_SIZE: usize = 8192;
const KEM_CT_SIZE: usize = 32 + 1568; // X25519 (32B) + ML-KEM-1024 (1568B)
const NONCE_SIZE: usize = 24;
const LEN_MASK_SIZE: usize = 2;
const HEADER_SIZE: usize = KEM_CT_SIZE + NONCE_SIZE + LEN_MASK_SIZE;

/// Fixed-size post-quantum Sphinx onion packet (`SPHINX_PACKET_SIZE` bytes).
#[derive(Debug, Clone)]
pub struct SphinxPacket {
    bytes: Vec<u8>,
}

impl SphinxPacket {
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, NetError> {
        if bytes.len() != SPHINX_PACKET_SIZE {
            return Err(NetError::Mixnet(format!(
                "invalid Sphinx packet size: expected {}, got {}",
                SPHINX_PACKET_SIZE,
                bytes.len()
            )));
        }
        Ok(Self { bytes })
    }

    fn from_prefix_padded(prefix: &[u8]) -> Result<Self, NetError> {
        if prefix.len() > SPHINX_PACKET_SIZE {
            return Err(NetError::Mixnet(format!(
                "Sphinx layer exceeds {} bytes (got {})",
                SPHINX_PACKET_SIZE,
                prefix.len()
            )));
        }
        let mut bytes = vec![0u8; SPHINX_PACKET_SIZE];
        bytes[0..prefix.len()].copy_from_slice(prefix);
        if prefix.len() < SPHINX_PACKET_SIZE {
            OsRng.fill_bytes(&mut bytes[prefix.len()..]);
        }
        Ok(Self { bytes })
    }

    /// Builds a multi-hop post-quantum Sphinx onion packet (`ML-KEM-1024` + `X25519` + `XChaCha20-Poly1305`).
    pub fn build(
        route: &[([u8; 16], &HybridPublicKey)],
        payload: &[u8],
        is_cover: bool,
    ) -> Result<Self, NetError> {
        if route.is_empty() {
            return Err(NetError::Mixnet("mixnet route cannot be empty".to_string()));
        }

        // Innermost plaintext: [0x00 (final), is_cover (1B), payload...]
        let mut inner = Zeroizing::new(Vec::with_capacity(2 + payload.len()));
        inner.push(0x00);
        inner.push(u8::from(is_cover));
        inner.extend_from_slice(payload);

        let mut current_layer = wrap_hop(route.last().unwrap().1, &inner)?;

        // Wrap remaining hops from second-to-last back to entry hop.
        for idx in (0..route.len() - 1).rev() {
            let next_node_id = route[idx + 1].0;
            let mut forward_plain = Zeroizing::new(Vec::with_capacity(1 + 16 + current_layer.len()));
            forward_plain.push(0x01);
            forward_plain.extend_from_slice(&next_node_id);
            forward_plain.extend_from_slice(&current_layer);
            current_layer = wrap_hop(route[idx].1, &forward_plain)?;
        }

        Self::from_prefix_padded(&current_layer)
    }
}

/// Result of peeling one post-quantum Sphinx layer at a mix node.
#[derive(Debug, Clone)]
pub enum PeeledHop {
    Forward {
        next_node_id: [u8; 16],
        packet: SphinxPacket,
    },
    Final {
        is_cover: bool,
        payload: Vec<u8>,
    },
}

/// A post-quantum mixnet relay node (`X25519` + `ML-KEM-1024`).
pub struct MixNode {
    pub id: [u8; 16],
    keypair: HybridKeypair,
}

impl MixNode {
    pub fn generate(id: [u8; 16]) -> Self {
        Self {
            id,
            keypair: HybridKeypair::generate(&mut OsRng),
        }
    }

    pub fn public_key(&self) -> &HybridPublicKey {
        &self.keypair.public
    }

    /// Peels one onion layer, returning either the next hop + re-padded fixed-size packet
    /// or the final decrypted payload.
    pub fn peel(&self, packet: &SphinxPacket) -> Result<PeeledHop, NetError> {
        let raw = packet.as_bytes();
        if raw.len() != SPHINX_PACKET_SIZE {
            return Err(NetError::Mixnet("corrupt Sphinx packet length".to_string()));
        }

        let kem_ct = HybridCiphertext::from_bytes(&raw[0..KEM_CT_SIZE])
            .map_err(|e| NetError::Mixnet(format!("KEM parse failed: {e}")))?;
        let shared = self
            .keypair
            .secret
            .decapsulate(&kem_ct)
            .map_err(|e| NetError::Mixnet(format!("KEM decapsulate failed: {e}")))?;

        let nonce = &raw[KEM_CT_SIZE..KEM_CT_SIZE + NONCE_SIZE];
        let masked_len_bytes = &raw[KEM_CT_SIZE + NONCE_SIZE..HEADER_SIZE];
        let mask = len_mask(shared.as_bytes(), nonce);
        let ct_len = u16::from_be_bytes([
            masked_len_bytes[0] ^ mask[0],
            masked_len_bytes[1] ^ mask[1],
        ]) as usize;

        if ct_len == 0 || HEADER_SIZE + ct_len > SPHINX_PACKET_SIZE {
            return Err(NetError::Mixnet("invalid Sphinx inner length".to_string()));
        }

        let aead_key = blake3::derive_key("opensearch-sphinx-aead-v1", shared.as_bytes());
        let cipher = XChaCha20Poly1305::new(aead_key.as_slice().into());
        let aad = [masked_len_bytes, nonce].concat();
        let plaintext = Zeroizing::new(
            cipher
                .decrypt(
                    XNonce::from_slice(nonce),
                    Payload {
                        msg: &raw[HEADER_SIZE..HEADER_SIZE + ct_len],
                        aad: &aad,
                    },
                )
                .map_err(|_| NetError::Mixnet("Sphinx AEAD authentication failed".to_string()))?,
        );

        if plaintext.is_empty() {
            return Err(NetError::Mixnet("empty Sphinx plaintext".to_string()));
        }

        match plaintext[0] {
            0x01 => {
                if plaintext.len() < 1 + 16 {
                    return Err(NetError::Mixnet("truncated forward header".to_string()));
                }
                let mut next_node_id = [0u8; 16];
                next_node_id.copy_from_slice(&plaintext[1..17]);
                let next_packet = SphinxPacket::from_prefix_padded(&plaintext[17..])?;
                Ok(PeeledHop::Forward {
                    next_node_id,
                    packet: next_packet,
                })
            }
            0x00 => {
                if plaintext.len() < 2 {
                    return Err(NetError::Mixnet("truncated final header".to_string()));
                }
                let is_cover = plaintext[1] != 0;
                Ok(PeeledHop::Final {
                    is_cover,
                    payload: plaintext[2..].to_vec(),
                })
            }
            _ => Err(NetError::Mixnet("unknown Sphinx hop flag".to_string())),
        }
    }
}

/// Constant-rate cover traffic scheduler that emits uniform `SPHINX_PACKET_SIZE` frames
/// at a fixed cadence, substituting indistinguishable dummy packets whenever no real frame is queued.
pub struct CoverTrafficScheduler {
    pub interval_ms: u64,
    pub real_frames_emitted: u64,
    pub cover_frames_emitted: u64,
    queue: VecDeque<SphinxPacket>,
}

impl CoverTrafficScheduler {
    pub fn new(interval_ms: u64) -> Self {
        Self {
            interval_ms: interval_ms.max(10),
            real_frames_emitted: 0,
            cover_frames_emitted: 0,
            queue: VecDeque::new(),
        }
    }

    pub fn enqueue_real(&mut self, packet: SphinxPacket) {
        self.queue.push_back(packet);
    }

    pub fn queued_real_count(&self) -> usize {
        self.queue.len()
    }

    /// Emits the next constant-rate frame: a queued real packet if available,
    /// otherwise an indistinguishable PQ Sphinx cover packet.
    pub fn next_frame(
        &mut self,
        cover_route: &[([u8; 16], &HybridPublicKey)],
    ) -> Result<SphinxPacket, NetError> {
        if let Some(real) = self.queue.pop_front() {
            self.real_frames_emitted += 1;
            return Ok(real);
        }
        let mut noise = [0u8; 256];
        OsRng.fill_bytes(&mut noise);
        let cover = SphinxPacket::build(cover_route, &noise, true)?;
        self.cover_frames_emitted += 1;
        Ok(cover)
    }
}

fn wrap_hop(pk: &HybridPublicKey, plaintext: &[u8]) -> Result<Vec<u8>, NetError> {
    let (kem_ct, shared) = pk
        .encapsulate(&mut OsRng)
        .map_err(|e| NetError::Mixnet(format!("KEM encapsulate failed: {e}")))?;
    let kem_bytes = kem_ct.to_bytes();
    if kem_bytes.len() != KEM_CT_SIZE {
        return Err(NetError::Mixnet("unexpected KEM ciphertext size".to_string()));
    }

    let mut nonce = [0u8; NONCE_SIZE];
    OsRng.fill_bytes(&mut nonce);

    let aead_key = blake3::derive_key("opensearch-sphinx-aead-v1", shared.as_bytes());
    let cipher = XChaCha20Poly1305::new(aead_key.as_slice().into());

    // Reserve 2 bytes for masked length; compute masked length from ciphertext length.
    let expected_ct_len = plaintext.len() + 16;
    if HEADER_SIZE + expected_ct_len > SPHINX_PACKET_SIZE {
        return Err(NetError::Mixnet(format!(
            "Sphinx hop payload too large ({} bytes)",
            expected_ct_len
        )));
    }
    let len_bytes = (expected_ct_len as u16).to_be_bytes();
    let mask = len_mask(shared.as_bytes(), &nonce);
    let masked_len = [len_bytes[0] ^ mask[0], len_bytes[1] ^ mask[1]];
    let aad = [masked_len.as_slice(), nonce.as_slice()].concat();

    let ct = cipher
        .encrypt(
            XNonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad: &aad,
            },
        )
        .map_err(|_| NetError::Mixnet("Sphinx AEAD encryption failed".to_string()))?;

    let mut out = Vec::with_capacity(HEADER_SIZE + ct.len());
    out.extend_from_slice(&kem_bytes);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&masked_len);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn len_mask(shared: &[u8; 32], nonce: &[u8]) -> [u8; 2] {
    let mut hasher = blake3::Hasher::new_keyed(shared);
    hasher.update(b"opensearch-sphinx-len-mask-v1");
    hasher.update(nonce);
    let digest = hasher.finalize();
    let b = digest.as_bytes();
    [b[0], b[1]]
}
