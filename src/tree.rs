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

#[derive(Debug, Serialize)]
pub struct Node {
    pub name: String,
    pub kind: Kind,
    /// Bytes on disk, including all descendants for directories.
    pub size: u64,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<Node>,
}

impl Node {
    pub fn leaf(name: String, kind: Kind, size: u64) -> Self {
        Node { name, kind, size, children: Vec::new() }
    }

    /// Builds a directory node, summing child sizes and ordering largest first.
    pub fn dir(name: String, own_size: u64, mut children: Vec<Node>) -> Self {
        children.sort_unstable_by(|a, b| b.size.cmp(&a.size).then_with(|| a.name.cmp(&b.name)));
        let size = own_size + children.iter().map(|c| c.size).sum::<u64>();
        Node { name, kind: Kind::Dir, size, children }
    }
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
