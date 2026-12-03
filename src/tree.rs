use std::fs::Metadata;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Dir,
    Symlink,
    Other,
}

impl Kind {
    pub fn from_metadata(meta: &Metadata) -> Self {
        let ft = meta.file_type();
        if ft.is_symlink() {
            Kind::Symlink
        } else if ft.is_dir() {
            Kind::Dir
        } else if ft.is_file() {
            Kind::File
        } else {
            Kind::Other
        }
    }
}

/// One line of output. Lines are written children-first, since a directory's
/// size is only known once everything under it has been scanned.
#[derive(Debug, Serialize)]
pub struct Record<'a> {
    pub id: u64,
    /// `None` only for the scan root.
    pub parent: Option<u64>,
    pub kind: Kind,
    /// Bytes on disk, including all descendants for directories.
    pub size: u64,
    pub name: &'a str,
}

/// Space actually allocated on disk, which is what matters for cleanup
/// (sparse files and block rounding make this differ from the apparent length).
#[cfg(unix)]
pub fn disk_size(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks() * 512
}

#[cfg(not(unix))]
pub fn disk_size(meta: &Metadata) -> u64 {
    meta.len()
}
