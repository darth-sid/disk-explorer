# disk-explorer

Scans a directory and shows where the space goes as a treemap, for finding
what to clean up.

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
disk-explorer [PATH]
```

Scans `PATH` (default: the current directory) on all CPU cores, then opens a
window with a treemap of it and the current directory's contents listed by
size alongside.

- Click a directory tile or list entry to open it; right-click, Backspace or
  the breadcrumb goes back up.
- Drop a folder onto the window to scan it instead.

Sizes are bytes allocated on disk; a directory's size includes everything
below it. Symlinks are skipped, hard-linked files are counted once, and
entries that take no space are left out. Unreadable entries are reported on
stderr and skipped.
