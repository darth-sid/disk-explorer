use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rayon::prelude::*;

use crate::tree::{disk_size, Kind, Node};

/// Walks `path` without following symlinks. Entries that can't be read are
/// reported on stderr and skipped so one bad directory doesn't abort the scan.
///
/// With `parallel`, sibling entries are scanned on the current rayon pool.
pub fn scan(path: &Path, parallel: bool) -> Node {
    let scanner = Scanner { parallel, seen_links: Mutex::new(HashSet::new()) };
    scanner.scan(path)
}

struct Scanner {
    parallel: bool,
    /// (device, inode) of multiply-linked files already counted, so deleting
    /// one link isn't reported as freeing space it doesn't.
    seen_links: Mutex<HashSet<(u64, u64)>>,
}

impl Scanner {
    fn scan(&self, path: &Path) -> Node {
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
            return Node::leaf(name, kind, self.size_of(&meta));
        }

        let entries = read_entries(path);
        let children = if self.parallel {
            entries.par_iter().map(|p| self.scan(p)).collect()
        } else {
            entries.iter().map(|p| self.scan(p)).collect()
        };

        Node::dir(name, disk_size(&meta), children)
    }

    fn size_of(&self, meta: &Metadata) -> u64 {
        if self.is_repeat_hardlink(meta) { 0 } else { disk_size(meta) }
    }

    #[cfg(unix)]
    fn is_repeat_hardlink(&self, meta: &Metadata) -> bool {
        use std::os::unix::fs::MetadataExt;
        if meta.nlink() <= 1 {
            return false;
        }
        !self.seen_links.lock().unwrap().insert((meta.dev(), meta.ino()))
    }

    #[cfg(not(unix))]
    fn is_repeat_hardlink(&self, _meta: &Metadata) -> bool {
        false
    }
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
