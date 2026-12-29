//! Reading an add-on from a folder or a zip. Nothing is unpacked to disk, and only the two
//! files that are needed are read.

use std::io::{Cursor, Read};
use std::path::Path;

use zip::ZipArchive;

use super::{Addon, AddonError, Manifest};

const MANIFEST: &str = "addon.json";
const MAX_ZIP: u64 = 8 * 1024 * 1024;
const MAX_ENTRIES: usize = 32;
const MAX_MANIFEST: u64 = 64 * 1024;
const MAX_MODULE: u64 = 4 * 1024 * 1024;

fn read_capped(reader: impl Read, cap: u64) -> Result<Vec<u8>, AddonError> {
    let mut bytes = Vec::new();
    reader
        .take(cap + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| AddonError::Unreadable)?;
    if bytes.len() as u64 > cap {
        return Err(AddonError::TooLarge);
    }
    Ok(bytes)
}

/// A file in an add-on folder. Links are refused: they could point anywhere.
fn read_file(path: &Path, cap: u64) -> Result<Vec<u8>, AddonError> {
    let kind = std::fs::symlink_metadata(path).map_err(|_| AddonError::Unreadable)?;
    if !kind.is_file() {
        return Err(AddonError::Unreadable);
    }
    let file = std::fs::File::open(path).map_err(|_| AddonError::Unreadable)?;
    read_capped(file, cap)
}

impl Addon {
    /// Opens a folder or a `.zip` file.
    pub fn load(path: &Path) -> Result<Self, AddonError> {
        let kind = std::fs::metadata(path).map_err(|_| AddonError::Unreadable)?;
        if kind.is_dir() {
            let manifest = read_file(&path.join(MANIFEST), MAX_MANIFEST)?;
            // The name has been checked to be a plain file name.
            let module = Manifest::parse(&manifest)?.module;
            let wasm = read_file(&path.join(module), MAX_MODULE)?;
            Self::from_parts(&manifest, wasm)
        } else if kind.is_file() {
            let file = std::fs::File::open(path).map_err(|_| AddonError::Unreadable)?;
            Self::from_zip(&read_capped(file, MAX_ZIP)?)
        } else {
            Err(AddonError::Unreadable)
        }
    }

    /// Opens a zip held in memory, with the two files at its top level.
    pub fn from_zip(bytes: &[u8]) -> Result<Self, AddonError> {
        if bytes.len() as u64 > MAX_ZIP {
            return Err(AddonError::TooLarge);
        }
        let mut archive =
            ZipArchive::new(Cursor::new(bytes)).map_err(|_| AddonError::Unreadable)?;
        if archive.len() > MAX_ENTRIES {
            return Err(AddonError::TooLarge);
        }
        let mut read = |name: &str, cap: u64| {
            let file = archive.by_name(name).map_err(|_| AddonError::Unreadable)?;
            read_capped(file, cap)
        };
        let manifest = read(MANIFEST, MAX_MANIFEST)?;
        let module = Manifest::parse(&manifest)?.module;
        let wasm = read(&module, MAX_MODULE)?;
        Self::from_parts(&manifest, wasm)
    }
}
