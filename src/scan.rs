use std::fs;
use std::path::Path;

use crate::tree::{disk_size, Kind, Node};

/// Walks `path` without following symlinks. Entries that can't be read are
/// reported on stderr and skipped so one bad directory doesn't abort the scan.
pub fn scan(path: &Path) -> Node {
    let name = display_name(path);
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) => {
            eprintln!("warning: {}: {e}", path.display());
            return Node::leaf(name, Kind::Other, 0);
        }
    };

    let kind = Kind::from_metadata(&meta);
    if kind != Kind::Dir {
        return Node::leaf(name, kind, disk_size(&meta));
    }

    let children = match fs::read_dir(path) {
        Ok(entries) => entries
            .filter_map(|entry| match entry {
                Ok(entry) => Some(scan(&entry.path())),
                Err(e) => {
                    eprintln!("warning: {}: {e}", path.display());
                    None
                }
            })
            .collect(),
        Err(e) => {
            eprintln!("warning: {}: {e}", path.display());
            Vec::new()
        }
    };

    Node::dir(name, disk_size(&meta), children)
}

pub fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
