//! The parts of a PMTiles 3 file that say where its tiles are.

use std::collections::BTreeMap;

use super::{unpack, Bytes, Tile};
use crate::DocsError;

pub const HEADER_LEN: u64 = 127;
const MAX_ENTRIES: u64 = 2_000_000;
const MAX_DIRECTORY: u64 = 20_000_000;
const GZIP: u8 = 2;
const NOT_COMPRESSED: u8 = 1;
const VECTOR: u8 = 1;

#[derive(Debug, Clone, Copy)]
struct Entry {
    tile: u64,
    offset: u64,
    length: u32,
    /// How many tiles in a row are this one. 0 for a further directory.
    run: u32,
}

pub struct Archive {
    root: (u64, u64),
    leaves: (u64, u64),
    tiles: (u64, u64),
    pub min_zoom: u8,
    pub max_zoom: u8,
    /// Directories read so far, by their place in the file. The first is under 0.
    read: BTreeMap<u64, Vec<Entry>>,
}

impl Archive {
    pub fn read(header: &[u8]) -> Result<Self, DocsError> {
        if header.len() < HEADER_LEN as usize || !header.starts_with(b"PMTiles\x03") {
            return Err(DocsError::malformed("this is not a PMTiles 3 file"));
        }
        let number = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
        let known = |kind: u8| [NOT_COMPRESSED, GZIP].contains(&kind);
        if !known(header[97]) || !known(header[98]) || header[99] != VECTOR {
            return Err(DocsError::UnsupportedType("map".to_string()));
        }
        Ok(Self {
            root: (number(8), number(16)),
            leaves: (number(40), number(48)),
            tiles: (number(56), number(64)),
            min_zoom: header[100].min(15),
            max_zoom: header[101].min(15),
            read: BTreeMap::new(),
        })
    }

    /// Where the first directory is.
    pub fn root(&self) -> (u64, u64) {
        (self.root.0, self.root.1.min(MAX_DIRECTORY))
    }

    pub fn add_root(&mut self, bytes: &[u8]) -> Result<(), DocsError> {
        self.add_leaf(0, bytes)
    }

    pub fn add_leaf(&mut self, at: u64, bytes: &[u8]) -> Result<(), DocsError> {
        self.read.insert(at, directory(&unpack(bytes)?)?);
        Ok(())
    }

    fn entry(&self, directory: u64, tile: u64) -> Option<Entry> {
        let entries = self.read.get(&directory)?;
        let after = entries.partition_point(|e| e.tile <= tile);
        let entry = *entries.get(after.checked_sub(1)?)?;
        (entry.run == 0 || tile - entry.tile < u64::from(entry.run)).then_some(entry)
    }

    fn leaf(&self, entry: &Entry) -> Option<(u64, u64)> {
        let end = entry.offset.checked_add(entry.length.into())?;
        (end <= self.leaves.1).then_some((self.leaves.0.checked_add(entry.offset)?, entry.length.into()))
    }

    /// The directories still to be read before all of `tiles` can be found.
    pub fn leaves_for(&self, tiles: &[Tile]) -> Vec<(u64, u64)> {
        let mut missing: Vec<(u64, u64)> = tiles
            .iter()
            .filter_map(|tile| {
                let (mut at, number) = (0, number(*tile));
                for _ in 0..4 {
                    let entry = self.entry(at, number).filter(|e| e.run == 0)?;
                    let leaf = self.leaf(&entry)?;
                    if !self.read.contains_key(&leaf.0) {
                        return Some(leaf);
                    }
                    at = leaf.0;
                }
                None
            })
            .collect();
        missing.sort_unstable();
        missing.dedup();
        missing
    }

    /// Where `tile` is in the file, if it has one.
    pub fn find(&self, tile: Tile) -> Option<(u64, u32)> {
        let (mut at, number) = (0, number(tile));
        for _ in 0..4 {
            let entry = self.entry(at, number)?;
            if entry.run > 0 {
                let end = entry.offset.checked_add(entry.length.into())?;
                return (end <= self.tiles.1)
                    .then_some((self.tiles.0.checked_add(entry.offset)?, entry.length));
            }
            at = self.leaf(&entry)?.0;
        }
        None
    }
}

fn directory(bytes: &[u8]) -> Result<Vec<Entry>, DocsError> {
    let mut bytes = Bytes(bytes);
    let count = bytes.number()?;
    if count > MAX_ENTRIES || count > bytes.0.len() as u64 {
        return Err(DocsError::TooLarge("map directory"));
    }
    let mut entries = vec![Entry { tile: 0, offset: 0, length: 0, run: 0 }; count as usize];
    let too_big = |_| DocsError::malformed("a number is too large");
    let mut tile = 0u64;
    for entry in &mut entries {
        tile = tile.checked_add(bytes.number()?).ok_or_else(|| DocsError::malformed("tile numbers"))?;
        entry.tile = tile;
    }
    for entry in &mut entries {
        entry.run = bytes.number()?.try_into().map_err(too_big)?;
    }
    for entry in &mut entries {
        entry.length = bytes.number()?.try_into().map_err(too_big)?;
    }
    let mut next = 0u64;
    for (i, entry) in entries.iter_mut().enumerate() {
        entry.offset = match bytes.number()? {
            0 if i > 0 => next,
            0 => return Err(DocsError::malformed("the first tile has no place")),
            n => n - 1,
        };
        next = entry.offset.checked_add(entry.length.into()).ok_or_else(|| DocsError::malformed("offsets"))?;
    }
    Ok(entries)
}

/// A tile's number: all tiles of the levels above, then its place along a Hilbert curve.
pub(super) fn number(tile: Tile) -> u64 {
    let above = ((1u64 << (2 * tile.z)) - 1) / 3;
    let side = 1u64 << tile.z;
    let (mut x, mut y, mut along) = (u64::from(tile.x), u64::from(tile.y), 0);
    let mut s = side / 2;
    while s > 0 {
        let (rx, ry) = (u64::from(x & s > 0), u64::from(y & s > 0));
        along += s * s * ((3 * rx) ^ ry);
        if ry == 0 {
            if rx == 1 {
                x = (side - 1).wrapping_sub(x);
                y = (side - 1).wrapping_sub(y);
            }
            std::mem::swap(&mut x, &mut y);
        }
        s /= 2;
    }
    above + along
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_are_numbered_as_the_standard_says() {
        // From the PMTiles 3 specification.
        for (z, x, y, id) in [(0, 0, 0, 0), (1, 0, 0, 1), (1, 0, 1, 2), (1, 1, 1, 3), (1, 1, 0, 4), (2, 0, 0, 5), (12, 3423, 1763, 19078479)] {
            assert_eq!(number(Tile { z, x, y }), id, "{z}/{x}/{y}");
        }
    }

    #[test]
    fn broken_directories_are_refused() {
        assert!(directory(&[]).is_err());
        assert!(directory(&[0xff, 0xff, 0xff, 0xff, 0x7f, 1]).is_err());
        assert!(directory(&[1, 0, 1, 5, 0]).is_err());
        assert!(Archive::read(&[0; 127]).is_err());
    }
}
