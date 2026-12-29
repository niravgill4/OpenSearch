//! What is drawn in a vector tile (Mapbox Vector Tile 2), reduced to what the map page shows.

use serde::Serialize;

use super::{place, unpack, Bytes, Tile};
use crate::DocsError;

const MAX_POINTS: usize = 400_000;

/// One thing on the map. Its lines are in 4096ths of the tile, as x, y, x, y…
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shape {
    /// The layer: `water`, `roads`, `buildings`…
    pub l: String,
    /// What sort of thing it is within that layer, such as `highway`.
    pub k: String,
    /// 1 for points, 2 for lines and 3 for areas.
    pub t: u8,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub n: String,
    pub g: Vec<Vec<i32>>,
}

/// Something with a name, and where it is.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Named {
    pub name: String,
    pub kind: String,
    pub lat: f64,
    pub lon: f64,
}

/// Everything in a tile that is worth drawing, in the order the tile has it.
pub fn shapes(tile: &[u8]) -> Result<Vec<Shape>, DocsError> {
    let bytes = unpack(tile)?;
    let mut out = Vec::new();
    let mut points = 0;
    fields(&bytes, |field, value| {
        match (field, value) {
            (3, Value::Bytes(layer)) => read_layer(layer, &mut out, &mut points),
            _ => Ok(()),
        }
    })?;
    Ok(out)
}

/// The named things in a tile.
pub fn names(tile: Tile, bytes: &[u8]) -> Result<Vec<Named>, DocsError> {
    Ok(shapes(bytes)?
        .into_iter()
        .filter(|s| !s.n.is_empty())
        .filter_map(|s| {
            let line = s.g.first()?;
            // The middle of a road, or the only point of a place.
            let middle = line.len() / 4 * 2;
            let (x, y) = (f64::from(*line.get(middle)?), f64::from(*line.get(middle + 1)?));
            // Things past the edge are in the next tile too.
            if !(0.0..4096.0).contains(&x) || !(0.0..4096.0).contains(&y) {
                return None;
            }
            let (lat, lon) = place(f64::from(tile.x) + x / 4096.0, f64::from(tile.y) + y / 4096.0, tile.z);
            Some(Named { name: s.n, kind: if s.k.is_empty() { s.l } else { s.k }, lat, lon })
        })
        .collect())
}

enum Value<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

fn fields<'a>(
    bytes: &'a [u8],
    mut each: impl FnMut(u64, Value<'a>) -> Result<(), DocsError>,
) -> Result<(), DocsError> {
    let mut bytes = Bytes(bytes);
    while !bytes.0.is_empty() {
        let key = bytes.number()?;
        let value = match key & 7 {
            0 => Value::Number(bytes.number()?),
            1 => Value::Bytes(bytes.take(8)?),
            2 => {
                let len = bytes.number()?;
                Value::Bytes(bytes.take(len)?)
            }
            5 => Value::Bytes(bytes.take(4)?),
            _ => return Err(DocsError::malformed("an unknown kind of field")),
        };
        each(key >> 3, value)?;
    }
    Ok(())
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn read_layer(bytes: &[u8], out: &mut Vec<Shape>, points: &mut usize) -> Result<(), DocsError> {
    let (mut name, mut extent) = (String::new(), 4096);
    let (mut features, mut keys, mut values) = (Vec::new(), Vec::new(), Vec::new());
    fields(bytes, |field, value| {
        match (field, value) {
            (1, Value::Bytes(b)) => name = text(b),
            (2, Value::Bytes(b)) => features.push(b),
            (3, Value::Bytes(b)) => keys.push(b),
            (4, Value::Bytes(b)) => {
                let mut said = String::new();
                fields(b, |field, value| {
                    if let (1, Value::Bytes(b)) = (field, value) {
                        said = text(b);
                    }
                    Ok(())
                })?;
                values.push(said);
            }
            (5, Value::Number(n)) => extent = n.clamp(1, 1 << 20) as i64,
            _ => {}
        }
        Ok(())
    })?;
    for feature in features {
        let mut shape = Shape { l: name.clone(), k: String::new(), t: 0, n: String::new(), g: Vec::new() };
        let (mut tags, mut geometry): (&[u8], &[u8]) = (&[], &[]);
        fields(feature, |field, value| {
            match (field, value) {
                (2, Value::Bytes(b)) => tags = b,
                (3, Value::Number(n)) => shape.t = n.min(255) as u8,
                (4, Value::Bytes(b)) => geometry = b,
                _ => {}
            }
            Ok(())
        })?;
        let (mut tags, mut english) = (Bytes(tags), None);
        while !tags.0.is_empty() {
            let (key, value) = (tags.number()? as usize, tags.number()? as usize);
            let (Some(key), Some(value)) = (keys.get(key), values.get(value)) else {
                return Err(DocsError::malformed("a tag that does not exist"));
            };
            match *key {
                b"kind" => shape.k.clone_from(value),
                b"name" => shape.n.clone_from(value),
                b"name:en" => english = Some(value),
                _ => {}
            }
        }
        // People abroad need the name on the signs as well as one they can read.
        if let Some(english) = english.filter(|e| !e.is_empty() && **e != shape.n) {
            shape.n = if shape.n.is_empty() { english.clone() } else { format!("{} ({english})", shape.n) };
        }
        if (1..=3).contains(&shape.t) {
            shape.g = lines(geometry, extent, points)?;
            if !shape.g.is_empty() {
                out.push(shape);
            }
        }
    }
    Ok(())
}

fn lines(bytes: &[u8], extent: i64, points: &mut usize) -> Result<Vec<Vec<i32>>, DocsError> {
    let mut bytes = Bytes(bytes);
    let mut out: Vec<Vec<i32>> = Vec::new();
    let (mut x, mut y) = (0i64, 0i64);
    let step = |n: u64| (n >> 1) as i64 ^ -((n & 1) as i64);
    while !bytes.0.is_empty() {
        let command = bytes.number()?;
        match command & 7 {
            kind @ (1 | 2) => {
                for _ in 0..command >> 3 {
                    x = x.wrapping_add(step(bytes.number()?));
                    y = y.wrapping_add(step(bytes.number()?));
                    *points += 1;
                    if *points > MAX_POINTS {
                        return Err(DocsError::TooLarge("tile detail"));
                    }
                    let scaled = |v: i64| (v.saturating_mul(4096) / extent).clamp(-65_536, 65_536) as i32;
                    match out.last_mut() {
                        Some(line) if kind == 2 => line.extend([scaled(x), scaled(y)]),
                        _ => out.push(vec![scaled(x), scaled(y)]),
                    }
                }
            }
            7 => {}
            _ => return Err(DocsError::malformed("an unknown way to draw")),
        }
    }
    Ok(out)
}
