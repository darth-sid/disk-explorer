# disk-explorer

A disk-cleanup viewer: one binary that scans a directory and shows where the space goes. Usage and the JSON format are in the README.

## Settled decisions

**One binary, GUI by default.** An earlier two-step design (a scanner CLI that wrote a file, then a separate viewer) was dropped. Scanning and viewing happen in one process, and `--json FILE` dumps the tree instead of opening a window. Don't reintroduce an intermediate file format.

**Sizes are bytes allocated on disk, not file length,** because cleanup is about what deleting frees. On macOS that's `ATTR_FILE_ALLOCSIZE`, elsewhere `st_blocks × 512`; the two have been verified to agree.

**What counts:**
- Hard links are counted once, under whichever link the scan reaches first, so deleting one link isn't shown as freeing space.
- Symlinks are skipped, except a symlinked root, since the user named it.
- Anything totalling 0 bytes is dropped; it has no use in a space view.

**Memory over convenience.** The user's requirement is not to hold more than needed. The tree (`tree.rs`) is a compact arena:
- 32-byte nodes with `u32` ids; all names share one `String`, all child lists one `Vec`.
- Nodes are added post-order: children before parents, so the root is last.
- While a directory is open, the scanner holds only a (size, id) pair per child.
- Child lists are sorted largest first when the directory closes. Every view relies on that order.

**The builder owns open directories.** `TreeBuilder` keeps each directory still being scanned with its children found so far. `close_dir` adds the directory to the tree and to its parent in one step, so the live view never sees it in neither place.

**The live view is a small snapshot, not a copy.** While scanning, each refresh (at most every 100 ms) rebuilds only the top `LIVE_DEPTH` (2) levels, which is all the views draw. A full copy doubled memory during scans. Snapshot ids change on every refresh, so the views respond to hover only until the scan finishes.

**macOS reads metadata in batches.** `listing.rs` uses `getattrlistbulk` (32 KB buffer) instead of an `lstat` per entry, falling back to `read_dir` + `lstat` on filesystems without bulk reads and on other platforms. It was about 2× faster on `~/code`, warm or cold cache.

**Threads default to one per core.** Benchmarks showed no gain above 8 threads and only a small one from 4 to 8, so don't raise it.

**Permission errors are totalled into one warning.** macOS denies large parts of `~/Library` without Full Disk Access. `~/Library/Containers` and `Group Containers` cost about 1–2 ms per entry, because of macOS sandbox checks, against microseconds elsewhere. The user chose to keep scanning them rather than skip them by default.

**Interaction rules:**
- A click opens a folder; a double-click shows a file in Finder (`open -R`, Explorer `/select`, or the parent folder via `xdg-open`). It never opens the file itself.
- egui also reports the second click of a double-click as a click, so double-clicks are checked first and only a plain click navigates.
- A reveal is ignored within 0.4 s of the view changing, so a double-click can't land on what replaced its target.

**Views:** a squarified treemap, and an orbit view where every circle's area uses one shared scale, the largest at which nothing overlaps. Both read the same `Tree` and share hover highlighting with the list.

## Changing the scanner

Before committing a scanner change, compare `--json` output on a large real directory against the previous build, entry by entry (path, kind, size), single-threaded. Parallel runs can attribute hard links differently, and folders that other programs are writing to change between runs.
