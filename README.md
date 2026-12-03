# disk-explorer

Walks a directory and writes a JSON tree of on-disk sizes, for finding what to clean up.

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
disk-explorer [PATH] [-o FILE] [-j N]
```

| Option | Default | Description |
| --- | --- | --- |
| `PATH` | `.` | Directory to scan |
| `-o`, `--output FILE` | stdout | Write the JSON tree to a file |
| `-j`, `--threads N` | `0` | `1` = single-threaded, `0` = one thread per CPU core, otherwise `N` threads |

Examples:

```sh
disk-explorer                       # scan current directory, print JSON
disk-explorer ~/Downloads -o dl.json
disk-explorer / -j 1 -o root.json   # single-threaded
```

Unreadable entries are reported on stderr and skipped.

## Output

Every file and directory becomes a node:

```json
{
  "name": "src",
  "kind": "dir",
  "size": 12288,
  "children": [
    { "name": "main.rs", "kind": "file", "size": 4096 }
  ]
}
```

- `kind` is `file`, `dir`, `symlink` or `other`.
- `size` is bytes allocated on disk; for directories it includes everything below.
- `children` are sorted largest first and omitted when empty.
- Symlinks are not followed.
- Hard-linked files are counted once; other links to the same file show size `0`.
