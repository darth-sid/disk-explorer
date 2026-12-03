use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rayon::prelude::*;

use crate::output::Output;
use crate::tree::{disk_size, Kind};

/// Walks `path` without following symlinks, streaming each node to `out` as
/// soon as its size is known. Entries that can't be read are reported on
/// stderr and skipped.
///
/// With `parallel`, sibling entries are scanned on the current rayon pool.
pub fn scan<W: Write + Send>(path: &Path, parallel: bool, out: W) -> io::Result<W> {
    let scanner = Scanner { parallel, seen_links: Mutex::new(HashSet::new()), out: Output::new(out) };
    scanner.scan(path);
    scanner.out.finish()
}

struct Scanned {
    line: u64,
    size: u64,
}

struct Scanner<W> {
    parallel: bool,
    /// (device, inode) of multiply-linked files already counted, so deleting
    /// one link isn't reported as freeing space it doesn't.
    seen_links: Mutex<HashSet<(u64, u64)>>,
    out: Output<W>,
}

impl<W: Write + Send> Scanner<W> {
    fn scan(&self, path: &Path) -> Scanned {
        let name = path.file_name().unwrap_or(path.as_os_str());
        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("warning: {}: {e}", path.display());
                return Scanned { line: self.out.leaf(Kind::Other, 0, name), size: 0 };
            }
        };

        let kind = Kind::from_metadata(&meta);
        if kind != Kind::Dir {
            let size = self.size_of(&meta);
            return Scanned { line: self.out.leaf(kind, size, name), size };
        }

        let entries = read_entries(path);
        let children: Vec<Scanned> = if self.parallel {
            entries.par_iter().map(|p| self.scan(p)).collect()
        } else {
            entries.iter().map(|p| self.scan(p)).collect()
        };

        let size = disk_size(&meta) + children.iter().map(|c| c.size).sum::<u64>();
        let lines = children.iter().map(|c| c.line).collect();
        Scanned { line: self.out.dir(size, lines, name), size }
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
