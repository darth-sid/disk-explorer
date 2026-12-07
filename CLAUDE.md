# disk-explorer

A disk-cleanup viewer: one binary that scans a directory and shows where the space goes, as a treemap or an orbit view. The README has usage and the JSON format.

**Stack:** Rust (edition 2024), eframe/egui 0.38 for the window, rayon for parallel scanning, clap for the CLI, libc for macOS syscalls. Shipped via Homebrew.

## Commands

```sh
cargo build --release                          # binary at target/release/disk-explorer
cargo test                                     # unit tests, inline in each module
target/release/disk-explorer [PATH]            # scan and open the window (PATH defaults to .)
target/release/disk-explorer PATH --json FILE  # write the tree as JSON, no window
target/release/disk-explorer PATH -j 1         # single-threaded; -j 0 (default) = one per core
```

Release: bump `version` in `Cargo.toml`, then push a `vX.Y.Z` tag. The autobump in `darth-sid/homebrew-tap` opens the PR for `Formula/disk-explorer.rb`.

## Architecture

Data flows `main.rs` → `scan.rs` → `listing.rs` per directory → `TreeBuilder` → `Tree` → the views or the JSON writer.

- `src/main.rs`: CLI arguments, thread pool setup, the `--json` path.
- `src/scan.rs`: the walker. Recursion (a rayon scope when parallel), the hard-link set, the permission-error total.
- `src/listing.rs`: lists one directory. `getattrlistbulk` on macOS, `read_dir` + `lstat` elsewhere.
- `src/tree.rs`: `Tree` (the compact arena), `TreeBuilder` (open directories, `close_dir`) and `Live` (the scan-time snapshot).
- `src/ui/scanning.rs`: background scan thread, live snapshot refresh, progress display.
- `src/ui/app.rs`: `Viewer` state, top bar, children list, treemap drawing, navigation, reveal in Finder.
- `src/ui/treemap.rs` (squarified layout) and `src/ui/orbit.rs` (orbit layout and drawing). Both read the same `Tree` and share hover highlighting with the list. In the orbit view every circle's area uses one shared scale: the largest at which nothing overlaps.
- `src/ui/fonts.rs`: SF Rounded at weight 600; egui's default font if the file is missing.

## Style & conventions

- Child lists are sorted largest first when a directory closes, and every view relies on that order.
- egui 0.38 uses `App::ui` and `egui::Panel::top`/`right`. Older egui examples call these `App::update` and `TopBottomPanel`/`SidePanel`.
- `libc` lacks some macOS constants. `ATTR_CMN_ERROR` and the vnode type codes are defined in `src/listing.rs`.
- `getattrlistbulk` record layout:
  - A field is present only if its bit is set in the record's returned set.
  - `ATTR_CMN_ERROR` comes right after the returned set, then the rest in bit order: common fields, then directory, then file.
  - Fields are only 4-byte aligned, so read them byte by byte.

## Workflow & gotchas

- **Stage files by path, not with `git add -A`.** Scan outputs written into the repo aren't git-ignored, and a 25 MB one was committed by accident once. Write them somewhere else.
- **The Homebrew formula depends on two outputs.** Keep them stable:
  - The build is `cargo install` at the repo root (`std_cargo_args`).
  - `disk-explorer --version` must print `disk-explorer <version>` (clap reads it from `Cargo.toml`).
  - The formula's offline test runs `disk-explorer DIR --json out.json` on a folder holding one file and expects `"name":"a.txt","kind":"file"` in the output.
- **Scanning `~` brings up macOS privacy prompts** for Desktop, Documents, other apps' data and so on. Each read waits on its dialog. Full Disk Access for the terminal stops them.
- **Verifying a scanner change:** before committing, compare the `--json` output with the previous build's, entry by entry (path, kind, size), single-threaded (`-j 1`).
  - Parallel runs can attribute hard links to different paths.
  - Folders that other programs are writing to, such as other projects under `~/code`, change between runs.
- **Benchmarks:**
  - hyperfine's warm-up run warms the cache. For cold runs, add `--prepare 'sudo -n purge'` after `sudo -v`. A plain `sudo` hangs, because hyperfine hides the password prompt.
  - With `-N`, hyperfine doesn't expand `~` or `$((…))`. Write paths out and use `-L` lists.

## Decisions

- **One binary, GUI by default; `--json FILE` dumps the tree instead of opening a window.** An earlier two-step design (a scanner CLI that wrote a file, then a separate viewer) was dropped. Don't reintroduce an intermediate file format.
- **Sizes are bytes allocated on disk, not file length,** because cleanup is about what deleting frees. On macOS that's `ATTR_FILE_ALLOCSIZE`, elsewhere `st_blocks × 512`. The two have been verified to agree.
- **Hard links are counted once,** under whichever link the scan reaches first, so deleting one link isn't shown as freeing space.
- **Symlinks are skipped,** because a link has no size of its own. A symlinked root is the exception, because the user named it.
- **Anything totalling 0 bytes is dropped,** because it has no use in a space view.
- **The tree is a compact arena,** because the user's requirement is not to hold more than needed:
  - 24-byte nodes with `u32` ids: the kind lives in the top two bits of the name length. All names share one `String`, and all child lists share one `Vec`.
  - Nodes are added post-order, children before parents, so the root is last.
  - While a directory is open, the scanner holds only a (size, id) pair per child.
- **`TreeBuilder` owns open directories,** keeping each one with the children found so far. `close_dir` adds a directory to the tree and to its parent in one step, so the live view never sees it in neither place.
- **The live view is a snapshot of the top `LIVE_DEPTH` (2) levels, rebuilt at most every 100 ms,** because a full copy doubled memory during scans and the views draw only two levels. Snapshot ids change on every refresh, so hover works only after the scan finishes.
- **macOS reads metadata in batches with `getattrlistbulk` (32 KB buffer),** because it was about 2× faster than an `lstat` per entry on `~/code`, warm or cold cache. It falls back to `read_dir` + `lstat` on filesystems without bulk reads and on other platforms.
- **Threads default to one per core.** Benchmarks showed no gain above 8 threads and only a small one from 4 to 8, so don't raise it.
- **`~/Library/Containers` and `Group Containers` are scanned by default,** at the user's choice, even though macOS sandbox checks make them cost about 1–2 ms per entry against microseconds elsewhere.
- **A click opens a folder; a double-click reveals a file in Finder and never opens it,** because the point is to see where the file is, not to use it. Opening an executable, for example, would run it. The reveal uses `open -R`, Explorer `/select`, or the parent folder via `xdg-open`.
  - Double-clicks are checked before plain clicks, because egui also reports a double-click's second click as a click.
  - A reveal within 0.4 s of the view changing is ignored, so a double-click can't land on whatever replaced its target.
