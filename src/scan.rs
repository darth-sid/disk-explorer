use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs::{self, DirEntry, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::output::Output;
use crate::tree::{disk_size, Kind};

/// Walks `path`, streaming each node to `out` as soon as its size is known.
/// Only nodes that take space are written: symlinks, repeat links to an
/// already-counted file and anything totalling 0 bytes are skipped. Entries
/// that can't be read are reported on stderr and skipped.
///
/// With `parallel`, subdirectories are scanned on the current rayon pool.
pub fn scan<W: Write + Send>(path: &Path, parallel: bool, out: W) -> io::Result<W> {
    let scanner = Scanner { parallel, seen_links: Mutex::new(HashSet::new()), out: Output::new(out) };
    scanner.scan(path);
    scanner.out.finish()
}

struct Scanned {
    line: u64,
    size: u64,
}

struct Children {
    size: u64,
    lines: Vec<u64>,
}

impl Children {
    fn add(&mut self, child: Scanned) {
        self.size += child.size;
        self.lines.push(child.line);
    }
}

struct Scanner<W> {
    parallel: bool,
    /// (device, inode) of multiply-linked files already counted, so deleting
    /// one link isn't reported as freeing space it doesn't.
    seen_links: Mutex<HashSet<(u64, u64)>>,
    out: Output<W>,
}

impl<W: Write + Send> Scanner<W> {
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
            Err(e) => eprintln!("warning: {}: {e}", path.display()),
        }
    }

    /// Reads entries one at a time, writing non-directories immediately, so
    /// a directory only holds a line number per child while it's open.
    /// Subdirectories are scanned in place, or handed to the rayon pool when
    /// parallel; either way they report back through `children`.
    fn scan_dir(&self, path: &Path, own_size: u64) -> Option<Scanned> {
        let children = Mutex::new(Children { size: own_size, lines: Vec::new() });
        let add = |c: Option<Scanned>| {
            if let Some(c) = c {
                children.lock().unwrap().add(c);
            }
        };

        if self.parallel {
            rayon::scope(|s| {
                for entry in entries(path) {
                    if let Some((subdir, size)) = self.visit(entry, &add) {
                        s.spawn(move |_| add(self.scan_dir(&subdir, size)));
                    }
                }
            });
        } else {
            for entry in entries(path) {
                if let Some((subdir, size)) = self.visit(entry, &add) {
                    add(self.scan_dir(&subdir, size));
                }
            }
        }

        let Children { size, lines } = children.into_inner().unwrap();
        if size == 0 {
            return None;
        }
        let name = path.file_name().unwrap_or(path.as_os_str());
        Some(Scanned { line: self.out.dir(size, lines, name), size })
    }

    /// Writes a non-directory entry and reports it via `add`; returns the
    /// path and own size of a directory entry for the caller to scan.
    fn visit(&self, entry: DirEntry, add: &impl Fn(Option<Scanned>)) -> Option<(PathBuf, u64)> {
        match entry.metadata() {
            Ok(meta) if meta.is_dir() => return Some((entry.path(), disk_size(&meta))),
            Ok(meta) if meta.is_symlink() || self.is_repeat_hardlink(&meta) => {}
            Ok(meta) => add(self.leaf(&meta, &entry.file_name())),
            Err(e) => eprintln!("warning: {}: {e}", entry.path().display()),
        }
        None
    }

    fn leaf(&self, meta: &Metadata, name: &OsStr) -> Option<Scanned> {
        let size = disk_size(meta);
        if size == 0 {
            return None;
        }
        Some(Scanned { line: self.out.leaf(Kind::from_metadata(meta), size, name), size })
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

fn entries(dir: &Path) -> impl Iterator<Item = DirEntry> {
    let entries = fs::read_dir(dir)
        .inspect_err(|e| eprintln!("warning: {}: {e}", dir.display()))
        .ok();
    entries.into_iter().flatten().filter_map(move |entry| {
        entry.inspect_err(|e| eprintln!("warning: {}: {e}", dir.display())).ok()
    })
}
