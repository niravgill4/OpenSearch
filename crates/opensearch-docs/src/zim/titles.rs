//! The list of entries in title order.

use std::io::{Read, Seek, SeekFrom};

use super::dirent::Dirent;
use super::Zim;
use crate::DocsError;

pub(super) enum Titles {
    /// The header's pointer list over every entry, read as needed.
    OnDisk { position: u64, count: u32 },
    /// `X/listing/titleOrdered/v1`: front articles only.
    FrontArticles(Vec<u32>),
}

impl Titles {
    pub(super) fn len(&self) -> u32 {
        match self {
            Titles::OnDisk { count, .. } => *count,
            Titles::FrontArticles(list) => list.len() as u32,
        }
    }

    pub(super) fn front_article_count(&self) -> Option<u32> {
        matches!(self, Titles::FrontArticles(_)).then(|| self.len())
    }
}

impl Zim {
    pub(super) fn titles(&mut self) -> Result<&Titles, DocsError> {
        if self.titles.is_none() {
            let titles = self.load_titles()?;
            self.titles = Some(titles);
        }
        self.titles.as_ref().ok_or(DocsError::NotFound)
    }

    fn load_titles(&mut self) -> Result<Titles, DocsError> {
        if let Some(index) = self.find(b'X', "listing/titleOrdered/v1")? {
            let data = self.entry(index)?.data;
            let list = data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&c| u32::from_le_bytes(c));
            return Ok(Titles::FrontArticles(
                list.take(self.header.entry_count as usize).collect(),
            ));
        }
        let (position, count) = (self.header.title_ptr_pos, self.header.entry_count);
        let fits = position
            .checked_add(u64::from(count) * 4)
            .is_some_and(|end| end <= self.len);
        Ok(Titles::OnDisk {
            position,
            count: if fits { count } else { 0 },
        })
    }

    pub(super) fn title_entry(&mut self, at: u32) -> Result<Dirent, DocsError> {
        let index = match self.titles()? {
            Titles::FrontArticles(list) => {
                list.get(at as usize).copied().ok_or(DocsError::NotFound)?
            }
            &Titles::OnDisk { position, .. } => {
                let mut raw = [0; 4];
                self.file
                    .seek(SeekFrom::Start(position + u64::from(at) * 4))?;
                self.file.read_exact(&mut raw)?;
                u32::from_le_bytes(raw)
            }
        };
        self.dirent(index)
    }
}
