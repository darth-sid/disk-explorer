use std::io::{self, Write};

use crate::tree::{Kind, NodeId, Tree};

/// Writes `tree` as nested JSON objects of `name`, `kind`, `size` and, for
/// directories, `children` (largest first). An empty tree is `null`.
pub fn write_json(tree: &Tree, out: &mut impl Write) -> io::Result<()> {
    match tree.root() {
        Some(root) => write_node(tree, root, out)?,
        None => out.write_all(b"null")?,
    }
    out.write_all(b"\n")
}

fn write_node(tree: &Tree, id: NodeId, out: &mut impl Write) -> io::Result<()> {
    let node = tree.node(id);
    out.write_all(b"{\"name\":")?;
    write_string(tree.name(id), out)?;
    write!(out, ",\"kind\":\"{}\",\"size\":{}", kind_name(node.kind()), node.size)?;
    if node.kind() == Kind::Dir {
        out.write_all(b",\"children\":[")?;
        for (i, &child) in tree.children(id).iter().enumerate() {
            if i > 0 {
                out.write_all(b",")?;
            }
            write_node(tree, child, out)?;
        }
        out.write_all(b"]")?;
    }
    out.write_all(b"}")
}

fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::File => "file",
        Kind::Dir => "dir",
        Kind::Other => "other",
    }
}

fn write_string(s: &str, out: &mut impl Write) -> io::Result<()> {
    out.write_all(b"\"")?;
    let mut start = 0;
    for (i, c) in s.char_indices() {
        let escaped = match c {
            '"' => "\\\"".to_owned(),
            '\\' => "\\\\".to_owned(),
            '\n' => "\\n".to_owned(),
            c if c < ' ' => format!("\\u{:04x}", c as u32),
            _ => continue,
        };
        out.write_all(&s.as_bytes()[start..i])?;
        out.write_all(escaped.as_bytes())?;
        start = i + c.len_utf8();
    }
    out.write_all(&s.as_bytes()[start..])?;
    out.write_all(b"\"")
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;
    use crate::tree::TreeBuilder;

    fn json(tree: &Tree) -> String {
        let mut out = Vec::new();
        write_json(tree, &mut out).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn writes_nested_tree() {
        let builder = TreeBuilder::default();
        let root = builder.open_dir(None, 0, OsStr::new("root"));
        builder.leaf(Some(root), Kind::File, 100, OsStr::new("a"));
        builder.leaf(Some(root), Kind::File, 300, OsStr::new("say \"hi\"\n\\\t"));
        builder.close_dir(root);

        assert_eq!(
            json(&builder.finish()),
            concat!(
                r#"{"name":"root","kind":"dir","size":400,"children":["#,
                r#"{"name":"say \"hi\"\n\\\u0009","kind":"file","size":300},"#,
                r#"{"name":"a","kind":"file","size":100}]}"#,
                "\n",
            )
        );
    }

    #[test]
    fn names_other_kinds() {
        let builder = TreeBuilder::default();
        builder.leaf(None, Kind::Other, 8, OsStr::new("fifo"));

        assert_eq!(json(&builder.finish()), "{\"name\":\"fifo\",\"kind\":\"other\",\"size\":8}\n");
    }

    #[test]
    fn empty_tree_is_null() {
        assert_eq!(json(&Tree::default()), "null\n");
    }
}
