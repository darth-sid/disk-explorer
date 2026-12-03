use std::io::{self, BufRead};

use crate::tree::Kind;

pub struct Node {
    pub kind: Kind,
    pub size: u64,
    /// Lossily decoded for display.
    pub name: String,
    /// Indices into `Tree::nodes`, largest first.
    pub children: Vec<usize>,
}

pub struct Tree {
    pub nodes: Vec<Node>,
}

impl Tree {
    /// The scan root is always written last. `None` for an empty scan.
    pub fn root(&self) -> Option<usize> {
        self.nodes.len().checked_sub(1)
    }
}

/// Parses the line format written by [`crate::output::Output`].
pub fn read(input: impl BufRead) -> io::Result<Tree> {
    let mut nodes = Vec::new();
    for (line_no, line) in input.split(b'\n').enumerate() {
        let node = parse_line(&line?, line_no)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("bad line {}", line_no + 1)))?;
        nodes.push(node);
    }
    for i in 0..nodes.len() {
        let mut children = std::mem::take(&mut nodes[i].children);
        children.sort_unstable_by_key(|&c| std::cmp::Reverse(nodes[c].size));
        nodes[i].children = children;
    }
    Ok(Tree { nodes })
}

fn parse_line(line: &[u8], line_no: usize) -> Option<Node> {
    let space = line.iter().position(|&b| b == b' ')?;
    let (head, name) = (&line[..space], &line[space + 1..]);
    let kind = match head.first()? {
        b'f' => Kind::File,
        b'd' => Kind::Dir,
        b'o' => Kind::Other,
        _ => return None,
    };
    let rest = std::str::from_utf8(&head[1..]).ok()?;
    let (size, gaps) = rest.split_once(':').unwrap_or((rest, ""));

    let mut children = Vec::new();
    let mut prev = line_no;
    for gap in gaps.split(',').filter(|g| !g.is_empty()) {
        prev = prev.checked_sub(gap.parse().ok()?)?;
        children.push(prev);
    }

    Some(Node { kind, size: size.parse().ok()?, name: unescape(name), children })
}

fn unescape(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len());
    let mut iter = bytes.iter();
    while let Some(&b) = iter.next() {
        out.push(match (b, iter.as_slice().first()) {
            (b'\\', Some(b'n')) => { iter.next(); b'\n' }
            (b'\\', Some(b'\\')) => { iter.next(); b'\\' }
            _ => b,
        });
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;
    use crate::output::Output;

    #[test]
    fn round_trips_output() {
        let out = Output::new(Vec::new());
        let a = out.leaf(Kind::File, 100, OsStr::new("small"));
        let b = out.leaf(Kind::File, 300, OsStr::new("odd\nname\\x"));
        let sub = out.dir(300, vec![b], OsStr::new("sub"));
        out.dir(400, vec![a, sub], OsStr::new("root"));

        let tree = read(&out.finish().unwrap()[..]).unwrap();
        let root = &tree.nodes[tree.root().unwrap()];
        assert_eq!((root.name.as_str(), root.size), ("root", 400));
        let names: Vec<_> = root.children.iter().map(|&c| tree.nodes[c].name.as_str()).collect();
        assert_eq!(names, ["sub", "small"]);
        assert_eq!(tree.nodes[tree.nodes[sub as usize].children[0]].name, "odd\nname\\x");
    }
}
