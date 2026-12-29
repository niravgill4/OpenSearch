//! Zip-based formats, read with limits against decompression bombs.

use std::io::{Cursor, Read};

use zip::{result::ZipError, ZipArchive};

use crate::DocsError;

const MAX_ENTRY_BYTES: u64 = 32 << 20;
const MAX_TOTAL_BYTES: u64 = 128 << 20;

pub(super) struct Container {
    zip: ZipArchive<Cursor<Vec<u8>>>,
    budget: u64,
}

impl Container {
    pub(super) fn open(bytes: Vec<u8>) -> Result<Self, DocsError> {
        let zip = ZipArchive::new(Cursor::new(bytes)).map_err(DocsError::malformed)?;
        Ok(Self {
            zip,
            budget: MAX_TOTAL_BYTES,
        })
    }

    /// Entries named `<prefix><number>.xml`, in numeric order.
    pub(super) fn numbered(&self, prefix: &str) -> Vec<String> {
        let number = |name: &str| {
            name.strip_prefix(prefix)?
                .strip_suffix(".xml")?
                .parse::<u32>()
                .ok()
        };
        let mut found: Vec<(u32, String)> = self
            .zip
            .file_names()
            .filter_map(Result::ok)
            .filter_map(|n| Some((number(&n)?, n.to_string())))
            .collect();
        found.sort();
        found.into_iter().take(2000).map(|(_, name)| name).collect()
    }

    /// `None` when the entry does not exist. The declared size is not trusted.
    pub(super) fn read(&mut self, name: &str) -> Result<Option<String>, DocsError> {
        let limit = MAX_ENTRY_BYTES.min(self.budget);
        let entry = match self.zip.by_name(name) {
            Ok(entry) => entry,
            Err(ZipError::FileNotFound) => return Ok(None),
            Err(e) => return Err(DocsError::malformed(e)),
        };
        let mut bytes = Vec::new();
        entry
            .take(limit + 1)
            .read_to_end(&mut bytes)
            .map_err(DocsError::malformed)?;
        if bytes.len() as u64 > limit {
            return Err(DocsError::TooLarge("decompressed archive content"));
        }
        self.budget -= bytes.len() as u64;
        super::decode(&bytes).map(Some)
    }

    pub(super) fn require(&mut self, name: &str) -> Result<String, DocsError> {
        self.read(name)?
            .ok_or_else(|| DocsError::Malformed(format!("archive has no {name}")))
    }
}
