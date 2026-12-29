//! A map in a file of its own. A map shows where someone is going, so every part of the file is
//! encrypted, and tiles are decrypted one at a time as they are looked at.
//!
//! Layout: 8 bytes that name the format, the length of the sealed list of tiles as 4 bytes, that
//! list, then each tile sealed by itself. The key belongs to this one file, so counting is
//! enough to never use a nonce twice.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Nonce};
use rand::RngCore;

use super::{Extract, Tile};
use crate::DocsError;

const MAGIC: &[u8; 8] = b"OSMAP\x00\x00\x01";
const MAX_LIST: u32 = 50_000_000;

pub type MapKey = [u8; 32];

/// Where a tile is in the file, and the number of its nonce.
type Listed = (Tile, u64, u32, u64);

pub struct KeptMap {
    file: File,
    cipher: ChaCha20Poly1305,
    tiles: BTreeMap<Tile, (u64, u32, u64)>,
}

fn nonce(number: u64) -> Nonce {
    let mut bytes = [0; 12];
    bytes[4..].copy_from_slice(&number.to_be_bytes());
    bytes.into()
}

/// Writes a map to `path` and returns the key that opens it.
pub fn keep(map: &Extract, path: &Path) -> Result<MapKey, DocsError> {
    let mut key = MapKey::default();
    rand::rngs::OsRng.fill_bytes(&mut key);
    let cipher = ChaCha20Poly1305::new(&key.into());
    let seal = |number, bytes: &[u8]| {
        cipher.encrypt(&nonce(number), bytes).map_err(|_| DocsError::malformed("it could not be encrypted"))
    };
    let mut sealed = Vec::new();
    let mut places: BTreeMap<(u64, u32), (u64, u32, u64)> = BTreeMap::new();
    let mut listed: Vec<Listed> = Vec::new();
    for (tile, (at, len)) in &map.tiles {
        let next = (sealed.len() as u64, places.len() as u64 + 1);
        let place = match places.get(&(*at, *len)) {
            Some(place) => *place,
            None => {
                let from = *at as usize;
                let bytes = map.data.get(from..from + *len as usize).ok_or(DocsError::NotFound)?;
                let bytes = seal(next.1, bytes)?;
                sealed.extend_from_slice(&bytes);
                *places.entry((*at, *len)).or_insert((next.0, bytes.len() as u32, next.1))
            }
        };
        listed.push((*tile, place.0, place.1, place.2));
    }
    let list = seal(0, &serde_json::to_vec(&listed).map_err(DocsError::malformed)?)?;
    let mut file = File::create(path)?;
    file.write_all(MAGIC)?;
    file.write_all(&(list.len() as u32).to_le_bytes())?;
    file.write_all(&list)?;
    file.write_all(&sealed)?;
    file.sync_all()?;
    Ok(key)
}

impl KeptMap {
    pub fn open(path: &Path, key: &MapKey) -> Result<Self, DocsError> {
        let mut file = File::open(path)?;
        let mut head = [0; 12];
        file.read_exact(&mut head)?;
        let len = u32::from_le_bytes(head[8..].try_into().unwrap());
        if &head[..8] != MAGIC || len > MAX_LIST {
            return Err(DocsError::malformed("this is not a map"));
        }
        let mut list = Vec::new();
        (&mut file).take(len.into()).read_to_end(&mut list)?;
        let cipher = ChaCha20Poly1305::new(key.into());
        let list = cipher.decrypt(&nonce(0), list.as_slice()).map_err(|_| DocsError::Signature)?;
        let list: Vec<Listed> = serde_json::from_slice(&list).map_err(DocsError::malformed)?;
        let start = 12 + u64::from(len);
        let tiles = list.into_iter().map(|(tile, at, len, number)| (tile, (start + at, len, number))).collect();
        Ok(Self { file, cipher, tiles })
    }

    /// A tile as it was downloaded, or `None` where the map has nothing.
    pub fn tile(&mut self, tile: Tile) -> Result<Option<Vec<u8>>, DocsError> {
        let Some((at, len, number)) = self.tiles.get(&tile).copied() else {
            return Ok(None);
        };
        self.file.seek(SeekFrom::Start(at))?;
        let mut bytes = vec![0; len as usize];
        self.file.read_exact(&mut bytes)?;
        self.cipher.decrypt(&nonce(number), bytes.as_slice()).map(Some).map_err(|_| DocsError::Signature)
    }

    pub fn max_zoom(&self) -> u8 {
        self.tiles.keys().next_back().map_or(0, |tile| tile.z)
    }

    /// Places and streets whose name has `words` in it, best first.
    pub fn find(&mut self, words: &str, most: usize) -> Result<Vec<super::Named>, DocsError> {
        let words = words.trim().to_lowercase();
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let deepest = self.max_zoom();
        let tiles: Vec<Tile> = self.tiles.keys().filter(|t| t.z == deepest).copied().collect();
        let mut found: Vec<(usize, super::Named)> = Vec::new();
        for tile in tiles {
            let Some(bytes) = self.tile(tile)? else { continue };
            // One broken tile must not hide the others.
            for named in super::names(tile, &bytes).unwrap_or_default() {
                let name = named.name.to_lowercase();
                let rank = match name.find(&words) {
                    Some(0) if name.len() == words.len() => 0,
                    Some(0) => 1,
                    Some(_) => 2,
                    None => continue,
                };
                // A street is in many tiles, in many pieces.
                if !found.iter().any(|(_, f)| f.name == named.name && f.kind == named.kind) {
                    found.push((rank, named));
                }
            }
        }
        found.sort_by(|a, b| (a.0, a.1.name.len(), &a.1.name).cmp(&(b.0, b.1.name.len(), &b.1.name)));
        found.truncate(most);
        Ok(found.into_iter().map(|(_, named)| named).collect())
    }
}
