use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, DirEntry, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::tree::{NodeId, TreeBuilder, disk_size, Kind};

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

struct Scanned {
    id: NodeId,
    size: u64,
}

struct Children {
    size: u64,
    /// (size, id) of each child, so the builder can order them without
    /// looking sizes up.
    entries: Vec<(u64, NodeId)>,
}

impl Children {
    fn add(&mut self, child: Scanned) {
        self.size += child.size;
        self.entries.push((child.size, child.id));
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
            Ok(meta) if meta.is_dir() => {
                self.scan_dir(path, disk_size(&meta));
            }
            Ok(meta) => {
                let name = path.file_name().unwrap_or(path.as_os_str());
                self.leaf(&meta, name);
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
    /// a directory only holds a (size, id) pair per child while it's open.
    /// Subdirectories are scanned in place, or handed to the rayon pool when
    /// parallel; either way they report back through `children`.
    fn scan_dir(&self, path: &Path, own_size: u64) -> Option<Scanned> {
        let children = Mutex::new(Children { size: own_size, entries: Vec::new() });
        let add = |c: Option<Scanned>| {
            if let Some(c) = c {
                children.lock().unwrap().add(c);
            }
        };

        if self.parallel {
            rayon::scope(|s| {
                for entry in self.entries(path) {
                    if let Some((subdir, size)) = self.visit(entry, &add) {
                        s.spawn(move |_| add(self.scan_dir(&subdir, size)));
                    }
                }
            });
        } else {
            for entry in self.entries(path) {
                if let Some((subdir, size)) = self.visit(entry, &add) {
                    add(self.scan_dir(&subdir, size));
                }
            }
        }

        let Children { size, entries } = children.into_inner().unwrap();
        if size == 0 {
            return None;
        }
        let name = path.file_name().unwrap_or(path.as_os_str());
        Some(Scanned { id: self.out.dir(size, entries, name), size })
    }

    /// Adds a non-directory entry and reports it via `add`; returns the
    /// path and own size of a directory entry for the caller to scan.
    fn visit(&self, entry: DirEntry, add: &impl Fn(Option<Scanned>)) -> Option<(PathBuf, u64)> {
        match entry.metadata() {
            Ok(meta) if meta.is_dir() => return Some((entry.path(), disk_size(&meta))),
            Ok(meta) if meta.is_symlink() || self.is_repeat_hardlink(&meta) => {}
            Ok(meta) => add(self.leaf(&meta, &entry.file_name())),
            Err(e) => self.warn(&entry.path(), &e),
        }
        None
    }

    fn leaf(&self, meta: &Metadata, name: &OsStr) -> Option<Scanned> {
        let size = disk_size(meta);
        if size == 0 {
            return None;
        }
        Some(Scanned { id: self.out.leaf(Kind::from_metadata(meta), size, name), size })
    }

    fn entries<'s>(&'s self, dir: &'s Path) -> impl Iterator<Item = DirEntry> + 's {
        let entries = fs::read_dir(dir).inspect_err(|e| self.warn(dir, e)).ok();
        entries.into_iter().flatten().filter_map(move |entry| entry.inspect_err(|e| self.warn(dir, e)).ok())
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
