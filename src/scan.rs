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

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;
    use crate::testing::TempDir;
    use crate::tree::Tree;

    fn scan_tree(path: &Path, parallel: bool) -> Tree {
        let builder = TreeBuilder::default();
        scan(path, parallel, &builder);
        builder.finish()
    }

    /// Every node as (path from the root, kind, size), in tree order.
    fn flatten(tree: &Tree) -> Vec<(String, Kind, u64)> {
        fn walk(tree: &Tree, id: u32, prefix: &str, out: &mut Vec<(String, Kind, u64)>) {
            let path = format!("{prefix}/{}", tree.name(id));
            out.push((path.clone(), tree.node(id).kind(), tree.node(id).size));
            for &child in tree.children(id) {
                walk(tree, child, &path, out);
            }
        }
        let mut out = Vec::new();
        if let Some(root) = tree.root() {
            walk(tree, root, "", &mut out);
        }
        out
    }

    fn names(tree: &Tree, id: u32) -> Vec<&str> {
        tree.children(id).iter().map(|&c| tree.name(c)).collect()
    }

    fn size_on_disk(path: &Path) -> u64 {
        disk_size(&fs::symlink_metadata(path).unwrap())
    }

    #[test]
    fn sums_nested_files_and_drops_empty_ones() {
        let dir = TempDir::new();
        let big = dir.file("big", 100_000);
        let small = dir.file("sub/small", 5_000);
        dir.file("empty", 0);
        fs::create_dir(dir.path().join("empty_dir")).unwrap();

        let tree = scan_tree(dir.path(), false);
        let root = tree.root().unwrap();
        assert_eq!(names(&tree, root), ["big", "sub"]);
        let sub = tree.children(root)[1];
        assert_eq!(names(&tree, sub), ["small"]);
        assert_eq!(tree.node(tree.children(root)[0]).size, size_on_disk(&big));

        let expected = size_on_disk(dir.path())
            + size_on_disk(&big)
            + size_on_disk(&dir.path().join("sub"))
            + size_on_disk(&small)
            + size_on_disk(&dir.path().join("empty_dir"));
        assert_eq!(tree.node(root).size, expected);
    }

    #[test]
    fn counts_hard_links_once() {
        let dir = TempDir::new();
        let original = dir.file("a", 10_000);
        fs::hard_link(&original, dir.path().join("b")).unwrap();

        let tree = scan_tree(dir.path(), false);
        assert_eq!(tree.children(tree.root().unwrap()).len(), 1);
    }

    #[test]
    fn skips_symlinks_but_follows_a_symlinked_root() {
        let dir = TempDir::new();
        let target = dir.file("real/f", 10_000);
        symlink(&target, dir.path().join("real/link")).unwrap();
        let root_link = dir.path().join("root_link");
        symlink(dir.path().join("real"), &root_link).unwrap();

        let tree = scan_tree(&root_link, false);
        let root = tree.root().unwrap();
        assert_eq!(tree.name(root), "root_link");
        assert_eq!(names(&tree, root), ["f"]);
    }

    #[test]
    fn scans_a_file_given_as_the_root() {
        let dir = TempDir::new();
        let file = dir.file("only", 10_000);

        let tree = scan_tree(&file, false);
        let root = tree.root().unwrap();
        assert_eq!((tree.name(root), tree.node(root).kind()), ("only", Kind::File));
        assert_eq!(tree.node(root).size, size_on_disk(&file));
    }

    #[test]
    fn missing_root_gives_an_empty_tree() {
        let dir = TempDir::new();
        assert!(scan_tree(&dir.path().join("missing"), false).root().is_none());
    }

    #[test]
    fn skips_contents_of_unreadable_directories() {
        let dir = TempDir::new();
        dir.file("open/f", 10_000);
        dir.file("locked/secret", 10_000);
        let locked = dir.path().join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let readable_anyway = fs::read_dir(&locked).is_ok();

        let tree = scan_tree(dir.path(), false);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if readable_anyway {
            return; // Running as root, where permissions don't apply.
        }
        let paths: Vec<_> = flatten(&tree).into_iter().map(|(path, ..)| path).collect();
        assert!(paths.iter().any(|p| p.ends_with("/open/f")));
        assert!(!paths.iter().any(|p| p.ends_with("/secret")));
    }

    #[test]
    fn parallel_scan_matches_serial() {
        let dir = TempDir::new();
        for i in 0..5 {
            for j in 0..5 {
                dir.file(&format!("d{i}/e{j}/f"), 1_000 * (i * 5 + j + 1));
            }
        }

        // Siblings of equal size have no set order, so compare as sets.
        let sorted = |tree: &Tree| {
            let mut entries = flatten(tree);
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            entries
        };
        assert_eq!(sorted(&scan_tree(dir.path(), true)), sorted(&scan_tree(dir.path(), false)));
    }
}
