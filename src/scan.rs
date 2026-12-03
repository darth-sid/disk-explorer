use std::collections::HashSet;
use std::fs::{self, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use rayon::prelude::*;

use crate::tree::{disk_size, Kind, Record};

/// Walks `path` without following symlinks, streaming one JSON record per
/// line to `out` so memory stays bounded by directory depth, not tree size.
/// Entries that can't be read are reported on stderr and skipped.
///
/// With `parallel`, sibling entries are scanned on the current rayon pool.
pub fn scan<W: Write + Send>(path: &Path, parallel: bool, out: W) -> io::Result<W> {
    let scanner = Scanner {
        parallel,
        seen_links: Mutex::new(HashSet::new()),
        next_id: AtomicU64::new(0),
        out: Mutex::new(out),
    };
    scanner.scan(path, None)?;
    Ok(scanner.out.into_inner().unwrap())
}

struct Scanner<W> {
    parallel: bool,
    /// (device, inode) of multiply-linked files already counted, so deleting
    /// one link isn't reported as freeing space it doesn't.
    seen_links: Mutex<HashSet<(u64, u64)>>,
    next_id: AtomicU64,
    out: Mutex<W>,
}

impl<W: Write + Send> Scanner<W> {
    /// Returns the total size of `path`, after emitting it and its descendants.
    fn scan(&self, path: &Path, parent: Option<u64>) -> io::Result<u64> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let name = display_name(path);
        let record = |kind, size| Record { id, parent, kind, size, name: &name };

        let meta = match fs::symlink_metadata(path) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("warning: {}: {e}", path.display());
                self.emit(&record(Kind::Other, 0))?;
                return Ok(0);
            }
        };

        let kind = Kind::from_metadata(&meta);
        if kind != Kind::Dir {
            let size = self.size_of(&meta);
            self.emit(&record(kind, size))?;
            return Ok(size);
        }

        let entries = read_entries(path);
        let children_size = if self.parallel {
            entries
                .par_iter()
                .map(|p| self.scan(p, Some(id)))
                .try_reduce(|| 0, |a, b| Ok(a + b))?
        } else {
            entries
                .iter()
                .try_fold(0, |acc, p| Ok::<_, io::Error>(acc + self.scan(p, Some(id))?))?
        };

        let size = disk_size(&meta) + children_size;
        self.emit(&record(Kind::Dir, size))?;
        Ok(size)
    }

    fn emit(&self, record: &Record) -> io::Result<()> {
        // Serialize before locking so threads only contend on the copy.
        let mut line = serde_json::to_vec(record)?;
        line.push(b'\n');
        self.out.lock().unwrap().write_all(&line)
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
