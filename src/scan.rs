use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::listing::{self, Entry};
use crate::tree::{Kind, OpenDir, TreeBuilder, disk_size};

/// Walks `path`, adding each node to `out` as soon as its size is known.
/// Only nodes that take space are added: symlinks, repeat links to an
/// already-counted file and anything totalling 0 bytes are skipped. Entries
/// that can't be read are skipped and reported on stderr, with permission
/// errors summed into one line since macOS denies whole swathes of ~/Library.
///
/// With `parallel`, subdirectories are scanned on the current rayon pool.
pub fn scan(path: &Path, parallel: bool, out: &TreeBuilder) {
    let scanner = Scanner { parallel, seen_links: Mutex::new(HashSet::new()), denied: AtomicU64::new(0), out };
    scanner.scan(path);
    let denied = scanner.denied.into_inner();
    if denied > 0 {
        eprintln!(
            "warning: skipped {denied} entries without read permission \
             (on macOS, grant your terminal Full Disk Access to include them)"
        );
    }
}

struct Scanner<'a> {
    parallel: bool,
    /// (device, inode) of multiply-linked files already counted, so deleting
    /// one link isn't reported as freeing space it doesn't.
    seen_links: Mutex<HashSet<(u64, u64)>>,
    denied: AtomicU64,
    out: &'a TreeBuilder,
}

impl Scanner<'_> {
    fn scan(&self, path: &Path) {
        // Follows a symlink only for the root, since the user named it.
        match fs::metadata(path) {
            Ok(meta) if meta.is_dir() => self.scan_dir(path, disk_size(&meta), None),
            Ok(meta) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.leaf(None, Kind::from_metadata(&meta), disk_size(&meta), name);
            }
            Err(e) => self.warn(path, &e),
        }
    }

    fn warn(&self, path: &Path, e: &io::Error) {
        if e.kind() == io::ErrorKind::PermissionDenied {
            self.denied.fetch_add(1, Ordering::Relaxed);
        } else {
            eprintln!("warning: {}: {e}", path.display());
        }
    }

    /// Reads entries one at a time, adding non-directories immediately, so
    /// only a (size, id) pair per child is held while a directory is open.
    /// Subdirectories are scanned in place, or handed to the rayon pool when
    /// parallel.
    fn scan_dir(&self, path: &Path, own_size: u64, parent: Option<OpenDir>) {
        let dir = self.out.open_dir(parent, own_size, path.file_name().unwrap_or(path.as_os_str()));
        if self.parallel {
            rayon::scope(|s| {
                for entry in self.entries(path) {
                    if let Some((subdir, size)) = self.visit(entry, dir, path) {
                        s.spawn(move |_| self.scan_dir(&subdir, size, Some(dir)));
                    }
                }
            });
        } else {
            for entry in self.entries(path) {
                if let Some((subdir, size)) = self.visit(entry, dir, path) {
                    self.scan_dir(&subdir, size, Some(dir));
                }
            }
        }
        self.out.close_dir(dir);
    }

    /// Adds a non-directory entry to `dir`; returns the path and own size of
    /// a directory entry for the caller to scan.
    fn visit(&self, entry: Entry, dir: OpenDir, dir_path: &Path) -> Option<(PathBuf, u64)> {
        match entry.kind {
            Some(Kind::Dir) => return Some((dir_path.join(&entry.name), entry.size)),
            None => {}
            Some(_) if entry.shared.is_some_and(|id| !self.seen_links.lock().unwrap().insert(id)) => {}
            Some(kind) => self.leaf(Some(dir), kind, entry.size, &entry.name),
        }
        None
    }

    fn leaf(&self, parent: Option<OpenDir>, kind: Kind, size: u64, name: &OsStr) {
        if size > 0 {
            self.out.leaf(parent, kind, size, name);
        }
    }

    fn entries<'s>(&'s self, dir: &Path) -> impl Iterator<Item = Entry> + 's {
        let entries = listing::read_dir(dir).inspect_err(|e| self.warn(dir, e)).ok();
        entries.into_iter().flatten().filter_map(|entry| entry.inspect_err(|(path, e)| self.warn(path, e)).ok())
    }
}
