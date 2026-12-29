use std::fs;
use std::path::Path;

use rand::rngs::OsRng;
use rand::RngCore;
use zeroize::Zeroizing;

use crate::error::VaultError;
use crate::memory::LockedKey;

/// Loads or creates a 32-byte machine/user-bound secret sealed via Windows DPAPI
/// (`CryptProtectData`), binding `.osvault` decryption to this physical Windows user/TPM context.
pub fn load_or_create_device_secret<P: AsRef<Path>>(path: P) -> Result<LockedKey, VaultError> {
    let p = path.as_ref();
    if p.exists() {
        let sealed = fs::read(p)?;
        return unseal_bytes(&sealed);
    }

    let mut raw = Zeroizing::new([0u8; 32]);
    OsRng.fill_bytes(raw.as_mut());
    let sealed = seal_bytes(raw.as_ref())?;
    fs::write(p, &sealed)?;
    Ok(LockedKey::new(*raw))
}

/// Seals a secret from a recovery kit or travel copy for this Windows user.
pub fn store_device_secret<P: AsRef<Path>>(path: P, secret: &[u8; 32]) -> Result<LockedKey, VaultError> {
    fs::write(path, seal_bytes(secret)?)?;
    Ok(LockedKey::new(*secret))
}

fn seal_bytes(plaintext: &[u8]) -> Result<Vec<u8>, VaultError> {
    #[cfg(windows)]
    unsafe {
        use std::ptr::{copy_nonoverlapping, null, null_mut};
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Cryptography::{
            CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };

        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: plaintext.len() as u32,
            pbData: plaintext.as_ptr().cast_mut(),
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };

        let ok = CryptProtectData(
            &in_blob,
            null(),
            null(),
            null_mut(),
            null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pbData.is_null() {
            return Err(VaultError::KeyDerivation(format!(
                "DPAPI CryptProtectData failed: {}",
                std::io::Error::last_os_error()
            )));
        }

        let mut out = vec![0u8; out_blob.cbData as usize];
        copy_nonoverlapping(out_blob.pbData, out.as_mut_ptr(), out.len());
        LocalFree(out_blob.pbData.cast());
        Ok(out)
    }
    #[cfg(not(windows))]
    {
        Ok(plaintext.to_vec())
    }
}

fn unseal_bytes(sealed: &[u8]) -> Result<LockedKey, VaultError> {
    #[cfg(windows)]
    unsafe {
        use std::ptr::{copy_nonoverlapping, null, null_mut};
        use windows_sys::Win32::Foundation::LocalFree;
        use windows_sys::Win32::Security::Cryptography::{
            CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        };

        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: sealed.len() as u32,
            pbData: sealed.as_ptr().cast_mut(),
        };
        let mut out_blob = CRYPT_INTEGER_BLOB {
            cbData: 0,
            pbData: null_mut(),
        };

        let ok = CryptUnprotectData(
            &in_blob,
            null_mut(),
            null(),
            null_mut(),
            null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        );
        if ok == 0 || out_blob.pbData.is_null() {
            return Err(VaultError::AuthenticationFailed);
        }

        if out_blob.cbData != 32 {
            LocalFree(out_blob.pbData.cast());
            return Err(VaultError::InvalidFormat);
        }

        let mut raw = Zeroizing::new([0u8; 32]);
        copy_nonoverlapping(out_blob.pbData, raw.as_mut_ptr(), 32);
        LocalFree(out_blob.pbData.cast());
        Ok(LockedKey::new(*raw))
    }
    #[cfg(not(windows))]
    {
        if sealed.len() != 32 {
            return Err(VaultError::InvalidFormat);
        }
        let mut raw = [0u8; 32];
        raw.copy_from_slice(sealed);
        Ok(LockedKey::new(raw))
    }
}
