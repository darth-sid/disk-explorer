# disk-explorer

Scans a directory and shows where the space goes as a treemap, for finding
what to clean up.

## Install

```sh
brew install darth-sid/tap/disk-explorer
```

## Build

```sh
cargo build --release
```

The binary is at `target/release/disk-explorer`. To put it on your `PATH`:

```sh
cargo install --path .
```

## Usage

```
disk-explorer [PATH] [--json FILE] [-j N]
```

| Option | Default | Description |
| --- | --- | --- |
| `PATH` | `.` | Directory to scan |
| `--json FILE` | | Write the tree to `FILE` as JSON instead of opening a window |
| `-j`, `--threads N` | `0` | `1` = single-threaded, `0` = one thread per CPU core, otherwise `N` threads |

Without `--json`, scans `PATH` and opens a window with a treemap of it and the
current directory's contents listed by size alongside.

- The view fills in live while the scan runs, with folders still being
  scanned showing what's been found in them so far; navigation is enabled
  once the scan finishes.
- Click a directory tile or list entry to open it; right-click, Backspace or
  the breadcrumb goes back up.
- Double-click a file to show it in Finder (Explorer on Windows; its folder
  on Linux).
- Switch between the treemap and the orbit view (circles sized by disk usage,
  linked to their contents) from the top bar.
- Drop a folder onto the window to scan it instead.

Sizes are bytes allocated on disk; a directory's size includes everything
below it. Symlinks are skipped, hard-linked files are counted once (under
whichever link the scan reaches first, which can vary between parallel runs),
and entries that take no space are left out. Unreadable entries are skipped,
with a warning on stderr; permission errors are totalled into one line. On
macOS, folders such as `~/Library/Containers` are only readable with Full Disk
Access (System Settings › Privacy & Security), granted to your terminal.

## JSON

```sh
disk-explorer ~ --json home.json
```

Writes one nested object per entry, directories' children largest first:

```json
{"name":"src","kind":"dir","size":12288,"children":[
  {"name":"scan.rs","kind":"file","size":8192},
  {"name":"main.rs","kind":"file","size":4096}]}
```

`kind` is `file`, `dir` or `other`; `children` appears only on directories.
Names that aren't valid UTF-8 are written lossily. A tree with nothing in it is
`null`.
