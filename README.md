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
disk-explorer                       # scan current directory, print JSON
disk-explorer ~/Downloads -o dl.jsonl
disk-explorer / -j 1 -o root.jsonl  # single-threaded
```

Unreadable entries are reported on stderr and skipped.

## Output

[JSON Lines](https://jsonlines.org): one node per line. Nodes are streamed as
the scan goes, so memory use doesn't grow with the size of the tree.

```json
{"id":1,"parent":0,"kind":"file","size":4096,"name":"main.rs"}
{"id":2,"parent":0,"kind":"file","size":4096,"name":"scan.rs"}
{"id":0,"parent":null,"kind":"dir","size":12288,"name":"src"}
```

- `id` is unique per node; `parent` is the containing directory's `id`, or `null` for the scan root.
- `kind` is `file`, `dir`, `symlink` or `other`.
- `size` is bytes allocated on disk; for directories it includes everything below.
- `name` is the entry's own name; rebuild full paths by following `parent`.
- Children are written before their parent, since a directory's size is only known once its contents are scanned. Line order is otherwise unspecified.
- Symlinks are not followed.
- Hard-linked files are counted once; other links to the same file show size `0`.

Rebuilding the tree, e.g. in Python:

```python
import json
from collections import defaultdict

nodes, children = {}, defaultdict(list)
with open("out.jsonl") as f:
    for line in f:
        n = json.loads(line)
        nodes[n["id"]] = n
        children[n["parent"]].append(n["id"])

root = nodes[children[None][0]]
```
