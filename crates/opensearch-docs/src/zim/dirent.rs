//! Directory entries.

use std::io::{BufRead, Read};

use crate::DocsError;

const MAX_STRING_BYTES: u64 = 16 << 10;
const REDIRECT: u16 = 0xFFFF;
/// Obsolete "link target" and "deleted" entries.
const NO_CONTENT: [u16; 2] = [0xFFFE, 0xFFFD];

pub(super) enum Target {
    Blob { mime: u16, cluster: u32, blob: u32 },
    Redirect(u32),
    Missing,
}

pub(super) struct Dirent {
    pub namespace: u8,
    pub path: String,
    title: String,
    pub target: Target,
}

fn array<const N: usize>(reader: &mut impl Read) -> Result<[u8; N], DocsError> {
    let mut raw = [0; N];
    reader.read_exact(&mut raw)?;
    Ok(raw)
}

fn string(reader: &mut impl BufRead) -> Result<String, DocsError> {
    let mut raw = Vec::new();
    reader.take(MAX_STRING_BYTES).read_until(0, &mut raw)?;
    if raw.pop() != Some(0) {
        return Err(DocsError::Malformed("unterminated name".into()));
    }
    Ok(String::from_utf8_lossy(&raw).into_owned())
}

impl Dirent {
    pub(super) fn read(reader: &mut impl BufRead) -> Result<Self, DocsError> {
        // MIME type, parameter length, namespace, revision.
        let fixed: [u8; 8] = array(reader)?;
        let mime = u16::from_le_bytes([fixed[0], fixed[1]]);
        let namespace = fixed[3];
        if namespace >= 0x7F {
            return Err(DocsError::Malformed("bad namespace".into()));
        }
        let number = |reader: &mut _| array(reader).map(u32::from_le_bytes);
        let target = match mime {
            REDIRECT => Target::Redirect(number(reader)?),
            m if NO_CONTENT.contains(&m) => Target::Missing,
            _ => Target::Blob {
                mime,
                cluster: number(reader)?,
                blob: number(reader)?,
            },
        };
        let path = string(reader)?;
        let title = string(reader)?;
        Ok(Self {
            namespace,
            path,
            title,
            target,
        })
    }

    /// An empty stored title means the path is the title.
    pub(super) fn title(&self) -> &str {
        if self.title.is_empty() {
            &self.path
        } else {
            &self.title
        }
    }
}
