use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use aes_gcm::{Aes256Gcm, Nonce as AesNonce};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rand::rngs::OsRng;
use rand::RngCore;
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::kdf::{derive_master_key, derive_subkey, Argon2Params, Keyring};
use crate::memory::{harden_process_memory, LockedKey};

pub const SUPERBLOCK_SIZE: usize = 4096;
pub const PAGE_SIZE: usize = 65536;
pub const PAGE_NONCE_SIZE: usize = 24;
pub const AES_GCM_NONCE_SIZE: usize = 12;
pub const PAGE_TAG_SIZE: usize = 16;
/// OS-Cascade overhead: outer AES-256-GCM (12B nonce + 16B tag) + inner XChaCha20-Poly1305 (24B nonce + 16B tag).
pub const CASCADE_OVERHEAD_SIZE: usize =
    AES_GCM_NONCE_SIZE + PAGE_TAG_SIZE + PAGE_NONCE_SIZE + PAGE_TAG_SIZE;
pub const PAGE_PAYLOAD_SIZE: usize = PAGE_SIZE - CASCADE_OVERHEAD_SIZE;

const MAGIC: &[u8; 4] = b"OSV1";
const FORMAT_VERSION: u32 = 1;

/// Encrypted 64 KiB page-aligned local vault (`.osvault`).
pub struct Vault {
    path: PathBuf,
    file: File,
    kek: Option<LockedKey>,
    keyring: Option<Keyring>,
    salt: [u8; 32],
    argon2_params: Argon2Params,
    page_count: u64,
    epoch: u64,
    page_hashes: Vec<[u8; 32]>,
    locked: bool,
}

impl Vault {
    /// Creates a new encrypted `.osvault` file at `path`.
    pub fn create<P: AsRef<Path>>(
        path: P,
        passphrase: &[u8],
        params: Argon2Params,
        tpm_secret: Option<&[u8; 32]>,
    ) -> Result<Self, VaultError> {
        harden_process_memory();

        let mut salt = [0u8; 32];
        OsRng.fill_bytes(&mut salt);

        let mk = derive_master_key(passphrase, &salt, params, tpm_secret)?;
        let kek = derive_subkey(&mk, "opensearch-vault-kek-v1");
        let keyring = Keyring::generate(&mut OsRng);

        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;

        let mut vault = Self {
            path: path.as_ref().to_path_buf(),
            file,
            kek: Some(kek),
            keyring: Some(keyring),
            salt,
            argon2_params: params,
            page_count: 0,
            epoch: 1,
            page_hashes: Vec::new(),
            locked: false,
        };
        vault.write_superblock()?;
        vault.file.sync_all()?;
        Ok(vault)
    }

    /// Opens an existing `.osvault` file, authenticating the superblock and verifying the Merkle root.
    pub fn open<P: AsRef<Path>>(
        path: P,
        passphrase: &[u8],
        tpm_secret: Option<&[u8; 32]>,
    ) -> Result<Self, VaultError> {
        harden_process_memory();

        let mut file = OpenOptions::new().read(true).write(true).open(&path)?;
        let mut sb = [0u8; SUPERBLOCK_SIZE];
        file.seek(SeekFrom::Start(0))?;
        file.read_exact(&mut sb).map_err(|_| VaultError::InvalidFormat)?;

        if &sb[0..4] != MAGIC {
            return Err(VaultError::InvalidFormat);
        }
        let version = u32::from_le_bytes(sb[4..8].try_into().unwrap());
        if version != FORMAT_VERSION {
            return Err(VaultError::InvalidFormat);
        }

        let mut salt = [0u8; 32];
        salt.copy_from_slice(&sb[12..44]);
        let argon2_params = Argon2Params::from_bytes(sb[44..56].try_into().unwrap());

        let mk = derive_master_key(passphrase, &salt, argon2_params, tpm_secret)?;
        let kek = derive_subkey(&mk, "opensearch-vault-kek-v1");

        let mut sb_nonce = [0u8; 24];
        sb_nonce.copy_from_slice(&sb[56..80]);

        let page_count = u64::from_le_bytes(sb[80..88].try_into().unwrap());
        let epoch = u64::from_le_bytes(sb[88..96].try_into().unwrap());
        let mut expected_merkle = [0u8; 32];
        expected_merkle.copy_from_slice(&sb[96..128]);

        let ct_len = Keyring::SERIALIZED_LEN + PAGE_TAG_SIZE;
        let encrypted_keyring = &sb[128..128 + ct_len];

        let cipher = XChaCha20Poly1305::new(kek.as_bytes().into());
        let aad = superblock_aad(version, page_count, epoch, &expected_merkle);
        let keyring_bytes = Zeroizing::new(
            cipher
                .decrypt(
                    XNonce::from_slice(&sb_nonce),
                    Payload {
                        msg: encrypted_keyring,
                        aad: &aad,
                    },
                )
                .map_err(|_| VaultError::AuthenticationFailed)?,
        );
        let keyring = Keyring::from_bytes(&keyring_bytes)?;

        // Verify all encrypted pages on disk against the superblock Merkle root.
        let mut page_hashes = Vec::with_capacity(page_count as usize);
        let mut page_buf = vec![0u8; PAGE_SIZE];
        for page_id in 0..page_count {
            let offset = page_offset(page_id);
            file.seek(SeekFrom::Start(offset))?;
            file.read_exact(&mut page_buf)?;
            page_hashes.push(hash_ciphertext_page(
                keyring.integrity_key.as_bytes(),
                page_id,
                &page_buf,
            ));
        }

        let actual_merkle = compute_merkle_root(keyring.integrity_key.as_bytes(), &page_hashes);
        if actual_merkle != expected_merkle {
            return Err(VaultError::MerkleMismatch);
        }

        Ok(Self {
            path: path.as_ref().to_path_buf(),
            file,
            kek: Some(kek),
            keyring: Some(keyring),
            salt,
            argon2_params,
            page_count,
            epoch,
            page_hashes,
            locked: false,
        })
    }

    /// Returns the number of allocated 64 KiB data pages.
    pub fn page_count(&self) -> u64 {
        self.page_count
    }

    /// Returns `true` if the vault has been locked or wiped.
    pub fn is_locked(&self) -> bool {
        self.locked
    }

    /// Allocates a new zero-initialized encrypted 64 KiB page and returns its `page_id`.
    pub fn allocate_page(&mut self) -> Result<u64, VaultError> {
        self.ensure_unlocked()?;
        let page_id = self.page_count;
        self.page_count += 1;
        self.page_hashes.push([0u8; 32]);
        let zero_payload = Zeroizing::new([0u8; PAGE_PAYLOAD_SIZE]);
        self.write_page(page_id, &zero_payload)?;
        self.commit()?;
        Ok(page_id)
    }

    /// Decrypts and authenticates `page_id` using the 3-layer OS-Cascade
    /// (AES-256-GCM -> XChaCha20-Poly1305 -> BLAKE3 keyed XOF un-whitening).
    pub fn read_page(&mut self, page_id: u64) -> Result<Zeroizing<[u8; PAGE_PAYLOAD_SIZE]>, VaultError> {
        self.ensure_unlocked()?;
        if page_id >= self.page_count {
            return Err(VaultError::PageOutOfBounds { page_id });
        }

        let mut raw = vec![0u8; PAGE_SIZE];
        self.file.seek(SeekFrom::Start(page_offset(page_id)))?;
        self.file.read_exact(&mut raw)?;

        let aad = page_aad(page_id);
        let keyring = self.keyring.as_ref().ok_or(VaultError::Locked)?;
        let (k1_whiten, k2_xchacha, k3_aes) = derive_cascade_keys(&keyring.dek_index);

        // Layer 3 (Outer): AES-256-GCM decrypt
        let aes_nonce = AesNonce::from_slice(&raw[0..AES_GCM_NONCE_SIZE]);
        let aes_cipher = Aes256Gcm::new(k3_aes.as_bytes().into());
        let inner_envelope = Zeroizing::new(
            aes_cipher
                .decrypt(
                    aes_nonce,
                    Payload {
                        msg: &raw[AES_GCM_NONCE_SIZE..PAGE_SIZE],
                        aad: &aad,
                    },
                )
                .map_err(|_| VaultError::TamperedPage { page_id })?,
        );

        if inner_envelope.len() <= PAGE_NONCE_SIZE {
            return Err(VaultError::TamperedPage { page_id });
        }

        // Layer 2 (Middle): XChaCha20-Poly1305 decrypt
        let xnonce_bytes = &inner_envelope[0..PAGE_NONCE_SIZE];
        let xchacha_cipher = XChaCha20Poly1305::new(k2_xchacha.as_bytes().into());
        let whitened = Zeroizing::new(
            xchacha_cipher
                .decrypt(
                    XNonce::from_slice(xnonce_bytes),
                    Payload {
                        msg: &inner_envelope[PAGE_NONCE_SIZE..],
                        aad: &aad,
                    },
                )
                .map_err(|_| VaultError::TamperedPage { page_id })?,
        );

        if whitened.len() != PAGE_PAYLOAD_SIZE {
            return Err(VaultError::TamperedPage { page_id });
        }

        // Layer 1 (Inner): BLAKE3 keyed XOF un-whitening
        let mut out = Zeroizing::new([0u8; PAGE_PAYLOAD_SIZE]);
        out.copy_from_slice(&whitened);
        cascade_xor_whiten(k1_whiten.as_bytes(), page_id, xnonce_bytes, out.as_mut());
        Ok(out)
    }

    /// Encrypts `plaintext` with the 3-layer OS-Cascade
    /// (BLAKE3 keyed XOF whitening -> XChaCha20-Poly1305 -> AES-256-GCM)
    /// and writes it to `page_id`.
    pub fn write_page(
        &mut self,
        page_id: u64,
        plaintext: &[u8; PAGE_PAYLOAD_SIZE],
    ) -> Result<(), VaultError> {
        self.ensure_unlocked()?;
        if page_id >= self.page_count {
            return Err(VaultError::PageOutOfBounds { page_id });
        }

        let mut xnonce_bytes = [0u8; PAGE_NONCE_SIZE];
        let mut aes_nonce_bytes = [0u8; AES_GCM_NONCE_SIZE];
        OsRng.fill_bytes(&mut xnonce_bytes);
        OsRng.fill_bytes(&mut aes_nonce_bytes);
        let aad = page_aad(page_id);

        let keyring = self.keyring.as_ref().ok_or(VaultError::Locked)?;
        let (k1_whiten, k2_xchacha, k3_aes) = derive_cascade_keys(&keyring.dek_index);

        // Layer 1 (Inner): BLAKE3 keyed XOF whitening
        let mut whitened = Zeroizing::new(*plaintext);
        cascade_xor_whiten(k1_whiten.as_bytes(), page_id, &xnonce_bytes, whitened.as_mut());

        // Layer 2 (Middle): XChaCha20-Poly1305 encrypt
        let xchacha_cipher = XChaCha20Poly1305::new(k2_xchacha.as_bytes().into());
        let xchacha_ct = Zeroizing::new(
            xchacha_cipher
                .encrypt(
                    XNonce::from_slice(&xnonce_bytes),
                    Payload {
                        msg: whitened.as_slice(),
                        aad: &aad,
                    },
                )
                .map_err(|_| VaultError::TamperedPage { page_id })?,
        );

        let mut inner_envelope = Zeroizing::new(Vec::with_capacity(PAGE_NONCE_SIZE + xchacha_ct.len()));
        inner_envelope.extend_from_slice(&xnonce_bytes);
        inner_envelope.extend_from_slice(&xchacha_ct);

        // Layer 3 (Outer): AES-256-GCM encrypt
        let aes_cipher = Aes256Gcm::new(k3_aes.as_bytes().into());
        let aes_ct = aes_cipher
            .encrypt(
                AesNonce::from_slice(&aes_nonce_bytes),
                Payload {
                    msg: inner_envelope.as_slice(),
                    aad: &aad,
                },
            )
            .map_err(|_| VaultError::TamperedPage { page_id })?;

        let mut raw = vec![0u8; PAGE_SIZE];
        raw[0..AES_GCM_NONCE_SIZE].copy_from_slice(&aes_nonce_bytes);
        raw[AES_GCM_NONCE_SIZE..PAGE_SIZE].copy_from_slice(&aes_ct);

        self.file.seek(SeekFrom::Start(page_offset(page_id)))?;
        self.file.write_all(&raw)?;

        self.page_hashes[page_id as usize] =
            hash_ciphertext_page(keyring.integrity_key.as_bytes(), page_id, &raw);
        Ok(())
    }

    /// Commits the updated Merkle root and epoch to the encrypted superblock and syncs to disk.
    pub fn commit(&mut self) -> Result<(), VaultError> {
        self.ensure_unlocked()?;
        self.epoch += 1;
        self.write_superblock()?;
        self.file.sync_all()?;
        Ok(())
    }

    /// Replaces everything in the vault with `contents`. The new data is written to a second file
    /// that then takes the first one's place, so a crash part-way leaves the old vault whole.
    pub fn replace_contents(&mut self, contents: &[u8]) -> Result<(), VaultError> {
        self.ensure_unlocked()?;
        let mut next_path = self.path.clone().into_os_string();
        next_path.push(".new");
        let next_path = PathBuf::from(next_path);
        let next_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&next_path)?;

        let old_file = std::mem::replace(&mut self.file, next_file);
        let old_pages = (self.page_count, std::mem::take(&mut self.page_hashes));
        if let Err(e) = self.write_all_pages(contents) {
            self.file = old_file;
            (self.page_count, self.page_hashes) = old_pages;
            let _ = std::fs::remove_file(&next_path);
            return Err(e);
        }
        // Windows does not replace a file that is open.
        drop(old_file);
        self.file = File::open(&next_path)?;
        std::fs::rename(&next_path, &self.path)?;
        self.file = OpenOptions::new().read(true).write(true).open(&self.path)?;
        Ok(())
    }

    fn write_all_pages(&mut self, contents: &[u8]) -> Result<(), VaultError> {
        let chunks = contents.chunks(PAGE_PAYLOAD_SIZE);
        self.page_count = chunks.len() as u64;
        self.page_hashes = vec![[0u8; 32]; chunks.len()];
        for (page_id, chunk) in chunks.enumerate() {
            let mut page = Zeroizing::new([0u8; PAGE_PAYLOAD_SIZE]);
            page[..chunk.len()].copy_from_slice(chunk);
            self.write_page(page_id as u64, &page)?;
        }
        self.commit()
    }

    /// Every page's plaintext in order, padded with zeros to a whole number of pages.
    pub fn read_contents(&mut self) -> Result<Zeroizing<Vec<u8>>, VaultError> {
        let mut out = Zeroizing::new(Vec::with_capacity(self.page_count as usize * PAGE_PAYLOAD_SIZE));
        for page_id in 0..self.page_count {
            out.extend_from_slice(self.read_page(page_id)?.as_slice());
        }
        Ok(out)
    }

    /// Locks the vault, zeroizing all keys in RAM.
    pub fn lock(&mut self) {
        self.kek = None;
        self.keyring = None;
        self.page_hashes.clear();
        self.locked = true;
    }

    /// Instant cryptographic erasure: zeroizes RAM keys and overwrites the superblock with random bytes.
    pub fn panic_wipe(&mut self) -> Result<(), VaultError> {
        self.lock();
        let mut noise = [0u8; SUPERBLOCK_SIZE];
        OsRng.fill_bytes(&mut noise);
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&noise)?;
        self.file.sync_all()?;
        Ok(())
    }

    fn ensure_unlocked(&self) -> Result<(), VaultError> {
        if self.locked || self.kek.is_none() || self.keyring.is_none() {
            return Err(VaultError::Locked);
        }
        Ok(())
    }

    fn write_superblock(&mut self) -> Result<(), VaultError> {
        let kek = self.kek.as_ref().ok_or(VaultError::Locked)?;
        let keyring = self.keyring.as_ref().ok_or(VaultError::Locked)?;

        let merkle_root = compute_merkle_root(keyring.integrity_key.as_bytes(), &self.page_hashes);
        let mut sb_nonce = [0u8; 24];
        OsRng.fill_bytes(&mut sb_nonce);

        let aad = superblock_aad(FORMAT_VERSION, self.page_count, self.epoch, &merkle_root);
        let keyring_bytes = keyring.to_bytes();
        let cipher = XChaCha20Poly1305::new(kek.as_bytes().into());
        let encrypted_keyring = cipher
            .encrypt(
                XNonce::from_slice(&sb_nonce),
                Payload {
                    msg: keyring_bytes.as_slice(),
                    aad: &aad,
                },
            )
            .map_err(|_| VaultError::AuthenticationFailed)?;

        let mut sb = [0u8; SUPERBLOCK_SIZE];
        sb[0..4].copy_from_slice(MAGIC);
        sb[4..8].copy_from_slice(&FORMAT_VERSION.to_le_bytes());
        sb[8..12].copy_from_slice(&0u32.to_le_bytes());
        sb[12..44].copy_from_slice(&self.salt);
        sb[44..56].copy_from_slice(&self.argon2_params.to_bytes());
        sb[56..80].copy_from_slice(&sb_nonce);
        sb[80..88].copy_from_slice(&self.page_count.to_le_bytes());
        sb[88..96].copy_from_slice(&self.epoch.to_le_bytes());
        sb[96..128].copy_from_slice(&merkle_root);
        sb[128..128 + encrypted_keyring.len()].copy_from_slice(&encrypted_keyring);

        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&sb)?;
        Ok(())
    }
}

impl Drop for Vault {
    fn drop(&mut self) {
        self.lock();
    }
}

fn page_offset(page_id: u64) -> u64 {
    SUPERBLOCK_SIZE as u64 + page_id * PAGE_SIZE as u64
}

fn page_aad(page_id: u64) -> [u8; 8] {
    page_id.to_le_bytes()
}

fn superblock_aad(version: u32, page_count: u64, epoch: u64, merkle_root: &[u8; 32]) -> [u8; 52] {
    let mut aad = [0u8; 52];
    aad[0..4].copy_from_slice(&version.to_le_bytes());
    aad[4..12].copy_from_slice(&page_count.to_le_bytes());
    aad[12..20].copy_from_slice(&epoch.to_le_bytes());
    aad[20..52].copy_from_slice(merkle_root);
    aad
}

fn hash_ciphertext_page(integrity_key: &[u8; 32], page_id: u64, raw_page: &[u8]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_keyed(integrity_key);
    hasher.update(&page_id.to_le_bytes());
    hasher.update(raw_page);
    *hasher.finalize().as_bytes()
}

fn compute_merkle_root(integrity_key: &[u8; 32], leaf_hashes: &[[u8; 32]]) -> [u8; 32] {
    if leaf_hashes.is_empty() {
        return *blake3::Hasher::new_keyed(integrity_key).finalize().as_bytes();
    }
    let mut level: Vec<[u8; 32]> = leaf_hashes.to_vec();
    while level.len() > 1 {
        let mut next = Vec::with_capacity((level.len() + 1) / 2);
        for pair in level.chunks(2) {
            let mut hasher = blake3::Hasher::new_keyed(integrity_key);
            hasher.update(&pair[0]);
            if pair.len() == 2 {
                hasher.update(&pair[1]);
            } else {
                hasher.update(&pair[0]);
            }
            next.push(*hasher.finalize().as_bytes());
        }
        level = next;
    }
    level[0]
}

fn derive_cascade_keys(dek: &LockedKey) -> (LockedKey, LockedKey, LockedKey) {
    (
        derive_subkey(dek, "os-cascade-l1-blake3-whitening-v1"),
        derive_subkey(dek, "os-cascade-l2-xchacha20poly1305-v1"),
        derive_subkey(dek, "os-cascade-l3-aes256gcm-v1"),
    )
}

fn cascade_xor_whiten(key: &[u8; 32], page_id: u64, xnonce: &[u8], buf: &mut [u8]) {
    let mut hasher = blake3::Hasher::new_keyed(key);
    hasher.update(&page_id.to_le_bytes());
    hasher.update(xnonce);
    let mut stream = vec![0u8; buf.len()];
    hasher.finalize_xof().fill(&mut stream);
    for (b, s) in buf.iter_mut().zip(stream.iter()) {
        *b ^= *s;
    }
}
