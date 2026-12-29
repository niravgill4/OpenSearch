//! Clusters hold several items: an offset table, then the data, optionally
//! compressed as a whole.

use std::io::{BufReader, Read, Seek, SeekFrom};

use liblzma::read::XzDecoder;
use liblzma::stream::Stream;

use super::Zim;
use crate::DocsError;

const MAX_BLOB_BYTES: u64 = 64 << 20;
const MAX_CLUSTER_BYTES: u64 = 256 << 20;
const MAX_BLOBS: u64 = 1 << 20;
const XZ_MEMORY_LIMIT: u64 = 256 << 20;
const ZSTD_WINDOW_LOG_MAX: u32 = 27;
const EXTENDED: u8 = 0x10;

/// The last decompressed cluster.
pub(super) struct Cluster {
    number: u32,
    width: usize,
    body: Vec<u8>,
}

fn offset(bytes: &[u8]) -> u64 {
    let mut raw = [0; 8];
    raw[..bytes.len().min(8)].copy_from_slice(&bytes[..bytes.len().min(8)]);
    u64::from_le_bytes(raw)
}

/// The number of blobs, given the first offset (which is the table's size).
fn blob_count(first: u64, width: usize) -> Result<u64, DocsError> {
    let width = width as u64;
    if !first.is_multiple_of(width) || first < width || first / width > MAX_BLOBS {
        return Err(DocsError::Malformed("bad cluster offset table".into()));
    }
    Ok(first / width - 1)
}

/// Where blob `number` lies, relative to the start of the offset table.
fn blob_span(start: u64, end: u64) -> Result<(u64, u64), DocsError> {
    let length = end
        .checked_sub(start)
        .ok_or_else(|| DocsError::Malformed("bad blob offsets".into()))?;
    if length > MAX_BLOB_BYTES {
        return Err(DocsError::TooLarge("ZIM item size"));
    }
    Ok((start, length))
}

impl Cluster {
    fn blob(&self, number: u32) -> Result<Vec<u8>, DocsError> {
        let missing = || DocsError::Malformed("blob out of range".into());
        let at = |i: usize| {
            self.body
                .get(i * self.width..(i + 1) * self.width)
                .map(offset)
        };
        let first = at(0).ok_or_else(missing)?;
        if u64::from(number) >= blob_count(first, self.width)? {
            return Err(missing());
        }
        let index = number as usize;
        let (start, length) = blob_span(
            at(index).ok_or_else(missing)?,
            at(index + 1).ok_or_else(missing)?,
        )?;
        let start = usize::try_from(start).map_err(|_| missing())?;
        self.body
            .get(start..)
            .and_then(|rest| rest.get(..length as usize))
            .map(<[u8]>::to_vec)
            .ok_or_else(missing)
    }
}

/// Reads exactly `length` more bytes without trusting it for a preallocation.
fn extend(reader: &mut dyn Read, body: &mut Vec<u8>, length: u64) -> Result<(), DocsError> {
    let read = reader
        .take(length)
        .read_to_end(body)
        .map_err(DocsError::malformed)?;
    if read as u64 != length {
        return Err(DocsError::Malformed("cluster ends early".into()));
    }
    Ok(())
}

fn decompress(reader: &mut dyn Read, width: usize) -> Result<Vec<u8>, DocsError> {
    let mut body = Vec::new();
    extend(reader, &mut body, width as u64)?;
    let first = offset(&body);
    let count = blob_count(first, width)?;
    extend(reader, &mut body, first - width as u64)?;
    let end = offset(&body[count as usize * width..]);
    if end < first || end > MAX_CLUSTER_BYTES {
        return Err(DocsError::TooLarge("ZIM cluster size"));
    }
    extend(reader, &mut body, end - first)?;
    Ok(body)
}

impl Zim {
    pub(super) fn blob(&mut self, cluster: u32, blob: u32) -> Result<Vec<u8>, DocsError> {
        if let Some(cached) = self.cluster.as_ref().filter(|c| c.number == cluster) {
            return cached.blob(blob);
        }
        if cluster >= self.header.cluster_count {
            return Err(DocsError::Malformed("cluster out of range".into()));
        }
        let position = self.u64_at(self.header.cluster_ptr_pos + u64::from(cluster) * 8)?;
        let mut info = [0];
        self.file.seek(SeekFrom::Start(position))?;
        self.file.read_exact(&mut info)?;
        let width = if info[0] & EXTENDED != 0 { 8 } else { 4 };
        let body = match info[0] & 0x0F {
            0 | 1 => return self.stored_blob(position + 1, width, blob),
            4 => {
                let stream =
                    Stream::new_stream_decoder(XZ_MEMORY_LIMIT, 0).map_err(DocsError::malformed)?;
                decompress(
                    &mut XzDecoder::new_stream(BufReader::new(&mut self.file), stream),
                    width,
                )?
            }
            5 => {
                let mut decoder = zstd::Decoder::new(&mut self.file)?;
                decoder.window_log_max(ZSTD_WINDOW_LOG_MAX)?;
                decompress(&mut decoder, width)?
            }
            other => {
                return Err(DocsError::UnsupportedType(format!(
                    "ZIM compression {other}"
                )))
            }
        };
        let cached = self.cluster.insert(Cluster {
            number: cluster,
            width,
            body,
        });
        cached.blob(blob)
    }

    /// An uncompressed cluster needs only the two offsets and the item itself.
    fn stored_blob(&mut self, table: u64, width: usize, blob: u32) -> Result<Vec<u8>, DocsError> {
        let mut read_offset = |index: u64| -> Result<u64, DocsError> {
            let mut raw = [0; 8];
            self.file
                .seek(SeekFrom::Start(table.saturating_add(index * width as u64)))?;
            self.file.read_exact(&mut raw[..width])?;
            Ok(u64::from_le_bytes(raw))
        };
        if u64::from(blob) >= blob_count(read_offset(0)?, width)? {
            return Err(DocsError::Malformed("blob out of range".into()));
        }
        let (start, length) = blob_span(
            read_offset(u64::from(blob))?,
            read_offset(u64::from(blob) + 1)?,
        )?;
        let start = table
            .checked_add(start)
            .filter(|s| s.saturating_add(length) <= self.len);
        let start =
            start.ok_or_else(|| DocsError::Malformed("blob beyond the end of the file".into()))?;
        self.file.seek(SeekFrom::Start(start))?;
        let mut data = Vec::new();
        extend(&mut self.file, &mut data, length)?;
        Ok(data)
    }
}
