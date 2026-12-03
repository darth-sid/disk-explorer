use std::ffi::OsStr;
use std::fs::Metadata;
use std::ops::Range;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    File,
    Dir,
    Other,
}

impl Kind {
    pub fn from_metadata(meta: &Metadata) -> Self {
        let ft = meta.file_type();
        if ft.is_dir() {
            Kind::Dir
        } else if ft.is_file() {
            Kind::File
        } else {
            Kind::Other
        }
    }
}

/// Space actually allocated on disk, which is what matters for cleanup
/// (sparse files and block rounding make this differ from the apparent length).
#[cfg(unix)]
pub fn disk_size(meta: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks() * 512
}

#[cfg(not(unix))]
pub fn disk_size(meta: &Metadata) -> u64 {
    meta.len()
}

pub type NodeId = u32;

pub struct Node {
    pub kind: Kind,
    /// Bytes on disk, including all descendants for directories.
    pub size: u64,
    name: Span,
    children: Span,
}

/// A range in one of `Tree`'s shared buffers.
#[derive(Clone, Copy)]
struct Span {
    start: u32,
    len: u32,
}

impl Span {
    fn range(self) -> Range<usize> {
        self.start as usize..self.start as usize + self.len as usize
    }
}

/// A scanned directory tree. Names share one string and child lists one
/// array, so each node costs a fixed 32 bytes plus its name.
#[derive(Default)]
pub struct Tree {
    nodes: Vec<Node>,
    names: String,
    edges: Vec<NodeId>,
}

impl Tree {
    /// Children are added before their parent, so the scan root comes last.
    /// `None` when nothing in the tree takes space.
    pub fn root(&self) -> Option<NodeId> {
        self.nodes.len().checked_sub(1).map(|i| i as NodeId)
    }

    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub fn name(&self, id: NodeId) -> &str {
        &self.names[self.node(id).name.range()]
    }

    /// Largest first.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.edges[self.node(id).children.range()]
    }

    fn push(&mut self, kind: Kind, size: u64, name: &str, children: &[NodeId]) -> NodeId {
        let name_span = Span { start: self.names.len() as u32, len: name.len() as u32 };
        self.names.push_str(name);
        let children_span = Span { start: self.edges.len() as u32, len: children.len() as u32 };
        self.edges.extend_from_slice(children);
        self.nodes.push(Node { kind, size, name: name_span, children: children_span });
        (self.nodes.len() - 1) as NodeId
    }
}

/// Assembles a `Tree` from scanner threads, which add each node once its
/// size is known.
#[derive(Default)]
pub struct TreeBuilder {
    tree: Mutex<Tree>,
    added: AtomicU64,
}

impl TreeBuilder {
    pub fn leaf(&self, kind: Kind, size: u64, name: &OsStr) -> NodeId {
        self.add(kind, size, name, &[])
    }

    /// `children` are (size, id) pairs of nodes already added.
    pub fn dir(&self, size: u64, mut children: Vec<(u64, NodeId)>, name: &OsStr) -> NodeId {
        children.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let ids: Vec<NodeId> = children.into_iter().map(|(_, id)| id).collect();
        self.add(Kind::Dir, size, name, &ids)
    }

    /// Nodes added so far, for progress display while a scan runs.
    pub fn added(&self) -> u64 {
        self.added.load(Ordering::Relaxed)
    }

    /// Takes the finished tree, leaving the builder empty.
    pub fn finish(&self) -> Tree {
        std::mem::take(&mut *self.tree.lock().unwrap())
    }

    fn add(&self, kind: Kind, size: u64, name: &OsStr, children: &[NodeId]) -> NodeId {
        let name = name.to_string_lossy();
        let id = self.tree.lock().unwrap().push(kind, size, &name, children);
        self.added.fetch_add(1, Ordering::Relaxed);
        id
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_tree_with_children_largest_first() {
        let builder = TreeBuilder::default();
        let small = builder.leaf(Kind::File, 100, OsStr::new("small"));
        let big = builder.leaf(Kind::File, 300, OsStr::new("big"));
        let sub = builder.dir(300, vec![(300, big)], OsStr::new("sub"));
        builder.dir(400, vec![(100, small), (300, sub)], OsStr::new("root"));
        assert_eq!(builder.added(), 4);

        let tree = builder.finish();
        let root = tree.root().unwrap();
        assert_eq!((tree.name(root), tree.node(root).size), ("root", 400));
        let names: Vec<_> = tree.children(root).iter().map(|&c| tree.name(c)).collect();
        assert_eq!(names, ["sub", "small"]);
        assert_eq!(tree.name(tree.children(sub)[0]), "big");
        assert!(tree.children(big).is_empty());
    }

    #[test]
    fn empty_tree_has_no_root() {
        assert!(TreeBuilder::default().finish().root().is_none());
    }
}
