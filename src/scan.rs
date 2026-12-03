use std::fs;
use std::path::{Path, PathBuf};

use rayon::prelude::*;

use crate::tree::{disk_size, Kind, Node};

/// Walks `path` without following symlinks. Entries that can't be read are
/// reported on stderr and skipped so one bad directory doesn't abort the scan.
///
/// With `parallel`, sibling entries are scanned on the current rayon pool.
pub fn scan(path: &Path, parallel: bool) -> Node {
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

    let entries = read_entries(path);
    let children = if parallel {
        entries.par_iter().map(|p| scan(p, true)).collect()
    } else {
        entries.iter().map(|p| scan(p, false)).collect()
    };

    Node::dir(name, disk_size(&meta), children)
}

fn read_entries(dir: &Path) -> Vec<PathBuf> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("warning: {}: {e}", dir.display());
            return Vec::new();
        }
    };
    entries
        .filter_map(|entry| match entry {
            Ok(entry) => Some(entry.path()),
            Err(e) => {
                eprintln!("warning: {}: {e}", dir.display());
                None
            }
        })
        .collect()
}

pub fn display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
