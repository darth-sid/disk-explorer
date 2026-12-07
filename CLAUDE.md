# disk-explorer

A disk-cleanup viewer: one Rust binary that scans a directory and shows where the space goes, as a treemap or an orbit view. The README has usage and the JSON format.

## Build, test, run

```sh
cargo build --release                          # binary at target/release/disk-explorer
cargo test                                     # unit tests, inline in each module
target/release/disk-explorer [PATH]            # scan and open the window (PATH defaults to .)
target/release/disk-explorer PATH --json FILE  # write the tree as JSON, no window
target/release/disk-explorer PATH -j 1         # single-threaded; -j 0 (default) = one per core
```

## Homebrew

Shipped through `darth-sid/homebrew-tap` (`Formula/disk-explorer.rb`). A release is a `vX.Y.Z` tag pushed here; the tap's autobump opens the formula PR. The formula relies on:
- Build: `cargo install` at the repo root (`std_cargo_args`).
- Version: `disk-explorer --version` prints `disk-explorer <version>`, from `Cargo.toml` via clap. Bump `Cargo.toml` before tagging.
- Test (offline, no window): `disk-explorer DIR --json out.json` on a folder holding one file writes JSON containing `"name":"a.txt","kind":"file"`.

## Where things are

| File | What's in it |
|---|---|
| `src/main.rs` | CLI arguments, thread pool setup, the `--json` path |
| `src/scan.rs` | The walker: recursion (rayon scope when parallel), hard-link set, permission-error total |
| `src/listing.rs` | Listing one directory: `getattrlistbulk` on macOS, `read_dir` + `lstat` elsewhere |
| `src/tree.rs` | `Tree` (the compact arena), `TreeBuilder` (open directories, `close_dir`) and `Live` (the scan-time snapshot) |
| `src/export.rs` | JSON writer |
| `src/ui/mod.rs` | Window setup |
| `src/ui/app.rs` | `Viewer` state, top bar, children list, treemap drawing, navigation, reveal in Finder |
| `src/ui/scanning.rs` | Background scan thread, live snapshot refresh, progress display |
| `src/ui/orbit.rs` | Orbit layout and drawing |
| `src/ui/treemap.rs` | Squarified layout |
| `src/ui/fonts.rs` | SF Rounded at weight 600; egui's default font if the file is missing |

## Gotchas

- **Stage files by path, not with `git add -A`.** Scan outputs written into the repo aren't git-ignored, and a 25 MB one was committed by accident once. Write them somewhere else.
- **egui is 0.38.** It uses `App::ui` and `egui::Panel::top`/`right`, which older egui examples call `App::update` and `TopBottomPanel`/`SidePanel`.
- **`libc` lacks some macOS constants.** `ATTR_CMN_ERROR` and the vnode type codes are defined in `listing.rs`.
- **`getattrlistbulk` record layout:**
  - A field is present only if its bit is set in the record's returned set.
  - `ATTR_CMN_ERROR` comes right after the returned set, then the rest in bit order: common fields, then directory, then file.
  - Fields are only 4-byte aligned, so read them byte by byte.
- **Scanning `~` brings up macOS privacy prompts** for Desktop, Documents, other apps' data and so on. Each read waits on its dialog. Full Disk Access for the terminal stops them.
- **Benchmarks:**
  - hyperfine's warm-up run warms the cache, so add `--prepare 'sudo -n purge'` after `sudo -v` for cold runs. A plain `sudo` hangs, because hyperfine hides the password prompt.
  - With `-N`, hyperfine doesn't expand `~` or `$((…))`; write paths out and use `-L` lists.
- **Comparing output across runs:**
  - Before committing a scanner change, compare `--json` output with the previous build's, entry by entry (path, kind, size), single-threaded.
  - Parallel runs can attribute hard links to different paths.
  - Folders that other programs are writing to, such as other projects under `~/code`, change between runs.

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
