//! Street maps of one area, for reading without a connection.
//!
//! The data is OpenStreetMap's, in the vector tiles Protomaps publishes as one very large
//! PMTiles file. [`extract`] reads only the parts of that file an area needs, through whatever
//! connection the caller gives it.

mod gazetteer;
mod kept;
mod pmtiles;
mod shapes;

use std::collections::BTreeMap;
use std::future::Future;
use std::io::Read;

use serde::{Deserialize, Serialize};

pub use gazetteer::{find as find_place, find_in as find_place_in, Place};
pub use kept::{keep, KeptMap, MapKey};
pub use pmtiles::{Archive, HEADER_LEN};
pub use shapes::{names, shapes, Named, Shape};

use crate::DocsError;

/// The most one map may take, in bytes.
pub const MAX_MAP: u64 = 150_000_000;
const MAX_TILE: u64 = 20_000_000;

/// A square of the map at one zoom level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Tile {
    pub z: u8,
    pub x: u32,
    pub y: u32,
}

impl Tile {
    /// `14/7759/6256`
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('/');
        let tile = Self {
            z: parts.next()?.parse().ok()?,
            x: parts.next()?.parse().ok()?,
            y: parts.next()?.parse().ok()?,
        };
        let inside = tile.z <= 15 && tile.x < 1 << tile.z && tile.y < 1 << tile.z;
        (inside && parts.next().is_none()).then_some(tile)
    }

    /// The tile that has this place in it.
    pub fn at(lat: f64, lon: f64, z: u8) -> Self {
        let (x, y) = position(lat, lon, z);
        let last = (1u32 << z) - 1;
        Self { z, x: (x.max(0.0) as u32).min(last), y: (y.max(0.0) as u32).min(last) }
    }
}

/// Where a place is, counted in tiles.
pub(crate) fn position(lat: f64, lon: f64, z: u8) -> (f64, f64) {
    let n = f64::from(1u32 << z);
    let lat = lat.clamp(-85.05, 85.05).to_radians();
    ((lon + 180.0) / 360.0 * n, (1.0 - lat.tan().asinh() / std::f64::consts::PI) / 2.0 * n)
}

/// The place at a position counted in tiles.
pub(crate) fn place(x: f64, y: f64, z: u8) -> (f64, f64) {
    let n = f64::from(1u32 << z);
    let lat = (std::f64::consts::PI * (1.0 - 2.0 * y / n)).sinh().atan().to_degrees();
    (lat, x / n * 360.0 - 180.0)
}

/// The land round a place, and how closely it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Area {
    pub lat: f64,
    pub lon: f64,
    /// Kilometres from the place to each side.
    pub reach: f64,
    pub max_zoom: u8,
}

impl Area {
    /// `town`, `city` or `region`.
    pub fn round(lat: f64, lon: f64, size: &str) -> Option<Self> {
        let (reach, max_zoom) = match size {
            "town" => (5.0, 15),
            "city" => (15.0, 14),
            "region" => (60.0, 12),
            _ => return None,
        };
        let valid = lat.abs() <= 85.0 && lon.abs() <= 180.0;
        valid.then_some(Self { lat, lon, reach, max_zoom })
    }

    fn tiles(&self, z: u8) -> Vec<Tile> {
        let up = self.reach / 111.0;
        let side = up / self.lat.to_radians().cos().max(0.05);
        let first = Tile::at(self.lat + up, (self.lon - side).max(-180.0), z);
        let last = Tile::at(self.lat - up, (self.lon + side).min(180.0), z);
        (first.y..=last.y).flat_map(|y| (first.x..=last.x).map(move |x| Tile { z, x, y })).collect()
    }
}

/// A downloaded map: where each tile is in `data`, which stays compressed.
pub struct Extract {
    pub tiles: BTreeMap<Tile, (u64, u32)>,
    pub data: Vec<u8>,
}

/// Reads the tiles of `area` out of the PMTiles file behind `fetch`, which returns the bytes from
/// an offset, of a length. `progress` hears how many bytes of how many have been read.
pub async fn extract<F, E>(
    area: &Area,
    fetch: impl Fn(u64, u64) -> F,
    progress: impl Fn(u64, u64),
) -> Result<Extract, E>
where
    F: Future<Output = Result<Vec<u8>, E>>,
    E: From<DocsError>,
{
    let mut archive = Archive::read(&fetch(0, HEADER_LEN).await?)?;
    let (at, len) = archive.root();
    archive.add_root(&fetch(at, len).await?)?;

    // The world down to the area, and then the area itself.
    let zooms = archive.min_zoom..=area.max_zoom.min(archive.max_zoom);
    let wanted: Vec<Tile> = zooms.flat_map(|z| area.tiles(z)).collect();
    // The directory is a tree of three levels at most.
    for _ in 0..3 {
        let leaves = archive.leaves_for(&wanted);
        if leaves.is_empty() {
            break;
        }
        for (at, len) in leaves {
            archive.add_leaf(at, &fetch(at, len).await?)?;
        }
    }

    let mut places: Vec<(u64, u32, Tile)> = Vec::new();
    for tile in wanted {
        if let Some((at, len)) = archive.find(tile) {
            places.push((at, len, tile));
        }
    }
    places.sort_unstable();
    let runs = runs(&places);
    let total: u64 = runs.iter().map(|(_, len)| len).sum();
    if places.is_empty() {
        return Err(DocsError::NotFound.into());
    }
    if total > MAX_MAP {
        return Err(DocsError::TooLarge("map size").into());
    }

    let mut out = Extract { tiles: BTreeMap::new(), data: Vec::new() };
    let mut written: BTreeMap<u64, u64> = BTreeMap::new();
    let mut places = places.into_iter().peekable();
    let mut done = 0;
    for (start, len) in runs {
        let bytes = fetch(start, len).await?;
        if bytes.len() as u64 != len {
            return Err(DocsError::malformed("the map file ended early").into());
        }
        while let Some((at, size, tile)) = places.next_if(|p| p.0 < start + len) {
            // Empty sea is one tile that many places share.
            let to = *written.entry(at).or_insert_with(|| {
                let from = (at - start) as usize;
                let to = out.data.len() as u64;
                out.data.extend_from_slice(&bytes[from..from + size as usize]);
                to
            });
            out.tiles.insert(tile, (to, size));
        }
        done += len;
        progress(done, total);
    }
    Ok(out)
}

/// Joins tiles that lie close together, so that few requests are needed.
fn runs(places: &[(u64, u32, Tile)]) -> Vec<(u64, u64)> {
    const GAP: u64 = 100_000;
    const LONGEST: u64 = 3_000_000;
    let mut runs: Vec<(u64, u64)> = Vec::new();
    for (at, len, _) in places {
        let end = at + u64::from(*len);
        match runs.last_mut() {
            Some((start, run)) if *at <= *start + *run + GAP && end - *start <= LONGEST => {
                *run = (*run).max(end - *start);
            }
            // Within what has been asked for already.
            Some((start, run)) if end <= *start + *run => {}
            _ => runs.push((*at, u64::from(*len))),
        }
    }
    runs
}

/// Undoes the compression of a tile or directory.
pub fn unpack(bytes: &[u8]) -> Result<Vec<u8>, DocsError> {
    let mut out = Vec::new();
    if bytes.starts_with(&[0x1f, 0x8b]) {
        flate2::read::GzDecoder::new(bytes).take(MAX_TILE + 1).read_to_end(&mut out)?;
    } else {
        out.extend_from_slice(bytes);
    }
    if out.len() as u64 > MAX_TILE {
        return Err(DocsError::TooLarge("tile size"));
    }
    Ok(out)
}

/// Reads protocol buffers' and PMTiles' variable-length numbers, never past the end.
pub(crate) struct Bytes<'a>(pub &'a [u8]);

impl<'a> Bytes<'a> {
    pub fn number(&mut self) -> Result<u64, DocsError> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (byte, rest) = self.0.split_first().ok_or_else(|| DocsError::malformed("it ends early"))?;
            self.0 = rest;
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err(DocsError::malformed("a number is too long"))
    }

    pub fn take(&mut self, len: u64) -> Result<&'a [u8], DocsError> {
        let len = usize::try_from(len).ok().filter(|len| *len <= self.0.len());
        let (taken, rest) = self.0.split_at(len.ok_or_else(|| DocsError::malformed("it ends early"))?);
        self.0 = rest;
        Ok(taken)
    }
}
