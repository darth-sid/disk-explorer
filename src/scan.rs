use std::collections::HashSet;
use std::fs::{self, DirEntry, Metadata};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::output::Output;
use crate::tree::{disk_size, Kind};

/// Walks `path`, streaming each node to `out` as
/// soon as its size is known. Symlinks inside the tree are skipped: they take
/// no space of their own. Entries that can't be read are reported on stderr
/// and skipped.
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
    fn scan(&self, path: &Path) -> Scanned {
        let name = path.file_name().unwrap_or(path.as_os_str());
        // Follows a symlink only for the root, since the user named it.
        match fs::metadata(path) {
            Ok(meta) if meta.is_dir() => self.scan_dir(path, disk_size(&meta)),
            Ok(meta) => {
                let size = self.size_of(&meta);
                Scanned { line: self.out.leaf(Kind::from_metadata(&meta), size, name), size }
            }
            Err(e) => {
                eprintln!("warning: {}: {e}", path.display());
                Scanned { line: self.out.leaf(Kind::Other, 0, name), size: 0 }
            }
        }
    }

    /// Reads entries one at a time, writing non-directories immediately, so
    /// a directory only holds a line number per child while it's open.
    /// Subdirectories are scanned in place, or handed to the rayon pool when
    /// parallel; either way they report back through `children`.
    fn scan_dir(&self, path: &Path, own_size: u64) -> Scanned {
        let children = Mutex::new(Children { size: own_size, lines: Vec::new() });
        let add = |c: Scanned| children.lock().unwrap().add(c);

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
        let name = path.file_name().unwrap_or(path.as_os_str());
        Scanned { line: self.out.dir(size, lines, name), size }
    }

    /// Writes a non-directory entry and reports it via `add`; returns the
    /// path and own size of a directory entry for the caller to scan.
    fn visit(&self, entry: DirEntry, add: &impl Fn(Scanned)) -> Option<(PathBuf, u64)> {
        let name = entry.file_name();
        match entry.metadata() {
            Ok(meta) if meta.is_dir() => return Some((entry.path(), disk_size(&meta))),
            Ok(meta) if meta.is_symlink() => {}
            Ok(meta) => {
                let size = self.size_of(&meta);
                add(Scanned { line: self.out.leaf(Kind::from_metadata(&meta), size, &name), size });
            }
            Err(e) => {
                eprintln!("warning: {}: {e}", entry.path().display());
                add(Scanned { line: self.out.leaf(Kind::Other, 0, &name), size: 0 });
            }
        }
        None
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

fn entries(dir: &Path) -> impl Iterator<Item = DirEntry> {
    let entries = fs::read_dir(dir)
        .inspect_err(|e| eprintln!("warning: {}: {e}", dir.display()))
        .ok();
    entries.into_iter().flatten().filter_map(move |entry| {
        entry.inspect_err(|e| eprintln!("warning: {}: {e}", dir.display())).ok()
    })
}
