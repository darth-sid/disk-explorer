# disk-explorer

Walks a directory and writes the on-disk size of every file and folder, for finding what to clean up.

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
| `-o`, `--output FILE` | stdout | Write output to a file |
| `-j`, `--threads N` | `0` | `1` = single-threaded, `0` = one thread per CPU core, otherwise `N` threads |

Examples:

```sh
disk-explorer                       # scan current directory, print to stdout
disk-explorer ~/Downloads -o dl.txt
disk-explorer / -j 1 -o root.txt    # single-threaded
```

Unreadable entries are reported on stderr and skipped.

## Viewer

Two desktop commands show a scan as a treemap, with the current directory's
contents listed by size alongside:

```sh
# Scan and browse in one step (defaults to the current directory)
cargo run --release -p disk-explorer-viewer --bin disk-explorer-app -- ~

# Browse a scan file written by the CLI
disk-explorer ~ -o home.txt
cargo run --release -p disk-explorer-viewer --bin disk-explorer-viewer -- home.txt
```

Dropping a folder onto either window scans it; dropping a scan file opens it.
Click a directory tile or list entry to open it; right-click, Backspace or the
breadcrumb goes back up.

To install all three commands:

```sh
cargo install --path .
cargo install --path viewer
```

## Output

One node per line, written as soon as the node's size is known, so memory use
doesn't grow with the size of the tree. A node's id is its 0-based line number.

```text
f4096 tree.rs
f4096 main.rs
f4096 scan.rs
d12288:1,1,1 src
```

Each line is `<kind><size>[:<children>] <name>`:

- `kind` is `f` file, `d` directory or `o` other.
- `size` is bytes allocated on disk; for directories it includes everything below.
- `children` (directories only, possibly empty) lists child line numbers as
  gaps, newest first: the first is back from the directory's own line, each
  later one back from the previous child. Above, `src` is line 3 and its
  children are lines 2, 1 and 0.
- `name` is the rest of the line: the entry's own name as raw bytes, with `\`
  and newline escaped as `\\` and `\n`. Full paths come from walking up parents.
- Every child is written before its parent, so the scan root is the last line.
  Order is otherwise unspecified, and parallel scans interleave subtrees.
- Only nodes that take space are written: anything totalling 0 bytes (empty
  files and directories, sockets, ...) is left out, so output is empty if the
  whole tree is.
- Symlinks are skipped, since they take no space of their own. A symlink given
  as the scan path is followed.
- A hard-linked file appears once, under whichever link the scan reaches
  first; in parallel scans that can vary between runs.

Decoding in Python:

```python
def decode(path):
    """Returns nodes as (kind, size, name, child_line_numbers); the root is last."""
    nodes = []
    with open(path, "rb") as f:
        for line_no, line in enumerate(f):
            head, _, name = line.rstrip(b"\n").partition(b" ")
            name = name.replace(b"\\\\", b"\0").replace(b"\\n", b"\n").replace(b"\0", b"\\")
            size, _, gaps = head[1:].partition(b":")
            children, prev = [], line_no
            for gap in filter(None, gaps.split(b",")):
                prev -= int(gap)
                children.append(prev)
            nodes.append((chr(head[0]), int(size), name, children))
    return nodes
```
