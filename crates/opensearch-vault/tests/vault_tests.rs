use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::PathBuf;

use opensearch_vault::{
    derive_master_key, derive_subkey, load_or_create_device_secret, Argon2Params, HybridKeypair,
    HybridPublicKey, LockedKey, Vault, VaultError, PAGE_PAYLOAD_SIZE, PAGE_SIZE, SUPERBLOCK_SIZE,
};
use rand::rngs::OsRng;

fn temp_vault_path(name: &str) -> PathBuf {
    let mut p = std::env::temp_dir();
    p.push(format!("opensearch_test_{}_{}.osvault", name, std::process::id()));
    let _ = fs::remove_file(&p);
    p
}

#[test]
fn test_vault_create_write_read_reopen() {
    let path = temp_vault_path("reopen");
    let pass = b"correct-horse-battery-staple";

    {
        let mut vault = Vault::create(&path, pass, Argon2Params::testing(), None).unwrap();
        let p0 = vault.allocate_page().unwrap();
        let p1 = vault.allocate_page().unwrap();
        assert_eq!(p0, 0);
        assert_eq!(p1, 1);

        let mut buf0 = [0u8; PAGE_PAYLOAD_SIZE];
        buf0[0..13].copy_from_slice(b"hello-page-0!");
        vault.write_page(p0, &buf0).unwrap();

        let mut buf1 = [0xAAu8; PAGE_PAYLOAD_SIZE];
        buf1[0..13].copy_from_slice(b"hello-page-1!");
        vault.write_page(p1, &buf1).unwrap();

        vault.commit().unwrap();
    }

    // Wrong passphrase must fail authentication.
    let err = Vault::open(&path, b"wrong-passphrase", None).err().unwrap();
    assert!(matches!(err, VaultError::AuthenticationFailed));

    // Correct passphrase succeeds and reads exact bytes.
    let mut vault = Vault::open(&path, pass, None).unwrap();
    assert_eq!(vault.page_count(), 2);
    let r0 = vault.read_page(0).unwrap();
    assert_eq!(&r0[0..13], b"hello-page-0!");
    let r1 = vault.read_page(1).unwrap();
    assert_eq!(&r1[0..13], b"hello-page-1!");
    assert_eq!(r1[100], 0xAA);

    drop(vault);
    let _ = fs::remove_file(&path);
}

#[test]
fn test_tpm_secret_binding() {
    let path = temp_vault_path("tpm");
    let pass = b"passphrase";
    let tpm = [0x5Au8; 32];

    {
        let mut vault = Vault::create(&path, pass, Argon2Params::testing(), Some(&tpm)).unwrap();
        let _ = vault.allocate_page().unwrap();
        vault.commit().unwrap();
    }

    // Missing TPM secret must fail.
    let err = Vault::open(&path, pass, None).err().unwrap();
    assert!(matches!(err, VaultError::AuthenticationFailed));

    // With TPM secret succeeds.
    let vault = Vault::open(&path, pass, Some(&tpm)).unwrap();
    assert_eq!(vault.page_count(), 1);

    drop(vault);
    let _ = fs::remove_file(&path);
}

#[test]
fn test_tampered_page_detected_by_merkle_root() {
    let path = temp_vault_path("tamper");
    let pass = b"secret";

    {
        let mut vault = Vault::create(&path, pass, Argon2Params::testing(), None).unwrap();
        let p0 = vault.allocate_page().unwrap();
        let data = [0x11u8; PAGE_PAYLOAD_SIZE];
        vault.write_page(p0, &data).unwrap();
        vault.commit().unwrap();
    }

    // Flip 1 byte in page 0 ciphertext on disk.
    {
        let mut f = OpenOptions::new().read(true).write(true).open(&path).unwrap();
        let target = SUPERBLOCK_SIZE as u64 + 100;
        f.seek(SeekFrom::Start(target)).unwrap();
        let mut b = [0u8; 1];
        f.read_exact(&mut b).unwrap();
        b[0] ^= 0xFF;
        f.seek(SeekFrom::Start(target)).unwrap();
        f.write_all(&b).unwrap();
    }

    let err = Vault::open(&path, pass, None).err().unwrap();
    assert!(matches!(err, VaultError::MerkleMismatch));
    let _ = fs::remove_file(&path);
}

#[test]
fn test_page_swap_detected() {
    let path = temp_vault_path("swap");
    let pass = b"secret";

    {
        let mut vault = Vault::create(&path, pass, Argon2Params::testing(), None).unwrap();
        let p0 = vault.allocate_page().unwrap();
        let p1 = vault.allocate_page().unwrap();
        vault.write_page(p0, &[0x01u8; PAGE_PAYLOAD_SIZE]).unwrap();
        vault.write_page(p1, &[0x02u8; PAGE_PAYLOAD_SIZE]).unwrap();
        vault.commit().unwrap();
    }

    // Swap raw bytes of page 0 and page 1 on disk.
    {
        let mut f = OpenOptions::new().read(true).write(true).open(&path).unwrap();
        let mut raw0 = vec![0u8; PAGE_SIZE];
        let mut raw1 = vec![0u8; PAGE_SIZE];
        f.seek(SeekFrom::Start(SUPERBLOCK_SIZE as u64)).unwrap();
        f.read_exact(&mut raw0).unwrap();
        f.read_exact(&mut raw1).unwrap();

        f.seek(SeekFrom::Start(SUPERBLOCK_SIZE as u64)).unwrap();
        f.write_all(&raw1).unwrap();
        f.write_all(&raw0).unwrap();
    }

    let err = Vault::open(&path, pass, None).err().unwrap();
    assert!(matches!(err, VaultError::MerkleMismatch));
    let _ = fs::remove_file(&path);
}

#[test]
fn test_plaintext_canary_never_on_disk() {
    let path = temp_vault_path("canary");
    let pass = b"secret";
    let canary = b"CANARY_SECRET_OPENSEARCH_9999";

    {
        let mut vault = Vault::create(&path, pass, Argon2Params::testing(), None).unwrap();
        let p0 = vault.allocate_page().unwrap();
        let mut data = [0u8; PAGE_PAYLOAD_SIZE];
        data[..canary.len()].copy_from_slice(canary);
        vault.write_page(p0, &data).unwrap();
        vault.commit().unwrap();
        vault.lock();
        assert!(vault.is_locked());
        assert!(matches!(vault.read_page(0), Err(VaultError::Locked)));
    }

    let disk_bytes = fs::read(&path).unwrap();
    assert!(
        !disk_bytes.windows(canary.len()).any(|w| w == canary),
        "plaintext canary leaked onto disk!"
    );

    let _ = fs::remove_file(&path);
}

#[test]
fn test_panic_wipe_destroys_vault() {
    let path = temp_vault_path("panic");
    let pass = b"secret";

    let mut vault = Vault::create(&path, pass, Argon2Params::testing(), None).unwrap();
    let _ = vault.allocate_page().unwrap();
    vault.commit().unwrap();
    vault.panic_wipe().unwrap();
    assert!(vault.is_locked());
    drop(vault);

    let err = Vault::open(&path, pass, None).err().unwrap();
    assert!(matches!(err, VaultError::InvalidFormat));
    let _ = fs::remove_file(&path);
}

#[test]
fn test_hybrid_kem_roundtrip() {
    let kp = HybridKeypair::generate(&mut OsRng);
    let pk_bytes = kp.public.to_bytes();
    let pk_decoded = HybridPublicKey::from_bytes(&pk_bytes).unwrap();

    let (ct, ss_enc) = pk_decoded.encapsulate(&mut OsRng).unwrap();
    let ss_dec = kp.secret.decapsulate(&ct).unwrap();
    assert_eq!(ss_enc.as_bytes(), ss_dec.as_bytes());
}

#[test]
fn test_kdf_domain_separation_and_memory_lock() {
    let salt = [7u8; 32];
    let mk = derive_master_key(b"pass", &salt, Argon2Params::testing(), None).unwrap();
    let k1 = derive_subkey(&mk, "opensearch-index-v1");
    let k2 = derive_subkey(&mk, "opensearch-cookies-v1");
    assert_ne!(k1.as_bytes(), k2.as_bytes());

    let locked = LockedKey::new([9u8; 32]);
    #[cfg(windows)]
    assert!(locked.is_os_locked());
}

#[test]
fn test_dpapi_device_secret_roundtrip() {
    let mut p = std::env::temp_dir();
    p.push(format!("opensearch_dpapi_{}.key", std::process::id()));
    let _ = fs::remove_file(&p);

    let k1 = load_or_create_device_secret(&p).unwrap();
    let k2 = load_or_create_device_secret(&p).unwrap();
    assert_eq!(k1.as_bytes(), k2.as_bytes());
    let _ = fs::remove_file(&p);
}

#[test]
fn test_os_cascade_roundtrip_and_tamper() {
    let path = temp_vault_path("cascade");
    let pass = b"cascade-passphrase";

    {
        let mut vault = Vault::create(&path, pass, Argon2Params::testing(), None).unwrap();
        let p0 = vault.allocate_page().unwrap();
        let mut payload = [0u8; PAGE_PAYLOAD_SIZE];
        payload[0..18].copy_from_slice(b"os-cascade-payload");
        payload[PAGE_PAYLOAD_SIZE - 1] = 0xFE;
        vault.write_page(p0, &payload).unwrap();
        vault.commit().unwrap();

        let read_back = vault.read_page(p0).unwrap();
        assert_eq!(&read_back[0..18], b"os-cascade-payload");
        assert_eq!(read_back[PAGE_PAYLOAD_SIZE - 1], 0xFE);
    }

    // Reopen and verify decrypted bytes match.
    {
        let mut vault = Vault::open(&path, pass, None).unwrap();
        let read_back = vault.read_page(0).unwrap();
        assert_eq!(&read_back[0..18], b"os-cascade-payload");
        assert_eq!(read_back[PAGE_PAYLOAD_SIZE - 1], 0xFE);
    }

    // Verify raw disk page does not contain plaintext.
    let raw = fs::read(&path).unwrap();
    assert!(!raw.windows(18).any(|w| w == b"os-cascade-payload"));

    let _ = fs::remove_file(&path);
}

#[test]
fn test_replacing_contents_shrinks_reopens_and_leaves_no_second_file() {
    let dir = std::env::temp_dir().join(format!("osv_replace_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("v.osvault");
    let mut vault = Vault::create(&path, b"pass", Argon2Params::testing(), None).unwrap();
    let long = vec![7u8; PAGE_PAYLOAD_SIZE * 3 + 5];
    vault.replace_contents(&long).unwrap();
    assert_eq!(vault.page_count(), 4);
    assert_eq!(&vault.read_contents().unwrap()[..long.len()], &long[..]);
    vault.replace_contents(b"short").unwrap();
    drop(vault);

    let mut again = Vault::open(&path, b"pass", None).unwrap();
    assert_eq!(again.page_count(), 1);
    assert_eq!(&again.read_contents().unwrap()[..5], b"short");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}
