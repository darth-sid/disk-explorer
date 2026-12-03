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

#[derive(Clone, Copy)]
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

/// Lengths of a tree's buffers, for undoing later additions.
#[derive(Clone, Copy, Default)]
struct Mark {
    nodes: usize,
    names: usize,
    edges: usize,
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

    fn push_dir(&mut self, size: u64, name: &str, mut children: Vec<(u64, NodeId)>) -> NodeId {
        children.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let ids: Vec<NodeId> = children.into_iter().map(|(_, id)| id).collect();
        self.push(Kind::Dir, size, name, &ids)
    }

    fn mark(&self) -> Mark {
        Mark { nodes: self.nodes.len(), names: self.names.len(), edges: self.edges.len() }
    }

    fn truncate(&mut self, mark: Mark) {
        self.nodes.truncate(mark.nodes);
        self.names.truncate(mark.names);
        self.edges.truncate(mark.edges);
    }

    /// Appends what `other` has beyond this tree, which must be a prefix of it.
    fn catch_up(&mut self, other: &Tree) {
        let mark = self.mark();
        self.nodes.extend_from_slice(&other.nodes[mark.nodes..]);
        self.names.push_str(&other.names[mark.names..]);
        self.edges.extend_from_slice(&other.edges[mark.edges..]);
    }
}

/// A directory the scanner has entered but not finished.
#[derive(Clone, Copy)]
pub struct OpenDir(usize);

struct Open {
    name: String,
    parent: Option<OpenDir>,
    /// Own size plus that of every child added so far.
    size: u64,
    children: Vec<(u64, NodeId)>,
}

#[derive(Default)]
struct State {
    tree: Tree,
    /// Indexed by `OpenDir`; `None` marks a slot free for reuse.
    open: Vec<Option<Open>>,
    free: Vec<usize>,
}

impl State {
    fn open(&self, dir: OpenDir) -> &Open {
        self.open[dir.0].as_ref().expect("directory already closed")
    }

    fn add_to(&mut self, parent: Option<OpenDir>, size: u64, id: NodeId) {
        if let Some(parent) = parent {
            let open = self.open[parent.0].as_mut().expect("directory already closed");
            open.size += size;
            open.children.push((size, id));
        }
    }
}

/// Assembles a `Tree` from scanner threads. Directories are opened when
/// entered and collect their children until closed, when they join the
/// tree; until then `refresh` can show them as they stand.
#[derive(Default)]
pub struct TreeBuilder {
    state: Mutex<State>,
    added: AtomicU64,
}

impl TreeBuilder {
    pub fn open_dir(&self, parent: Option<OpenDir>, own_size: u64, name: &OsStr) -> OpenDir {
        let open = Open { name: name.to_string_lossy().into_owned(), parent, size: own_size, children: Vec::new() };
        let mut state = self.lock();
        match state.free.pop() {
            Some(slot) => {
                state.open[slot] = Some(open);
                OpenDir(slot)
            }
            None => {
                state.open.push(Some(open));
                OpenDir(state.open.len() - 1)
            }
        }
    }

    pub fn leaf(&self, parent: Option<OpenDir>, kind: Kind, size: u64, name: &OsStr) -> NodeId {
        let name = name.to_string_lossy();
        let mut state = self.lock();
        let id = state.tree.push(kind, size, &name, &[]);
        state.add_to(parent, size, id);
        drop(state);
        self.added.fetch_add(1, Ordering::Relaxed);
        id
    }

    /// Adds a directory whose children have all been added, and reports it to
    /// its parent in the same step so no view sees it in neither place. A
    /// directory totalling 0 bytes is dropped.
    pub fn close_dir(&self, dir: OpenDir) -> Option<NodeId> {
        let mut state = self.lock();
        let open = state.open[dir.0].take().expect("directory already closed");
        state.free.push(dir.0);
        if open.size == 0 {
            return None;
        }
        let id = state.tree.push_dir(open.size, &open.name, open.children);
        state.add_to(open.parent, open.size, id);
        drop(state);
        self.added.fetch_add(1, Ordering::Relaxed);
        Some(id)
    }

    /// Nodes added so far, for progress display while a scan runs.
    pub fn added(&self) -> u64 {
        self.added.load(Ordering::Relaxed)
    }

    /// Takes the finished tree, leaving the builder empty.
    pub fn finish(&self) -> Tree {
        std::mem::take(&mut self.lock().tree)
    }

    /// Brings `live` up to date: everything finished so far, plus each open
    /// directory as a provisional node holding what it has found.
    pub fn refresh(&self, live: &mut Live) {
        let state = self.lock();
        live.tree.truncate(live.finished);
        live.tree.catch_up(&state.tree);
        live.finished = live.tree.mark();

        // Deepest first, so each provisional node exists before its parent's.
        let depth = |dir: OpenDir| std::iter::successors(Some(dir), |&d| state.open(d).parent).count();
        let mut order: Vec<(usize, usize)> = (0..state.open.len())
            .filter(|&slot| state.open[slot].is_some())
            .map(|slot| (depth(OpenDir(slot)), slot))
            .collect();
        order.sort_unstable_by(|a, b| b.cmp(a));

        live.root = if order.is_empty() { state.tree.root() } else { None };
        let mut open_children: Vec<Vec<(u64, NodeId)>> = vec![Vec::new(); state.open.len()];
        for (_, slot) in order {
            let open = state.open(OpenDir(slot));
            let mut children = std::mem::take(&mut open_children[slot]);
            let size = open.size + children.iter().map(|&(size, _)| size).sum::<u64>();
            children.extend_from_slice(&open.children);
            let id = live.tree.push_dir(size, &open.name, children);
            match open.parent {
                Some(parent) => open_children[parent.0].push((size, id)),
                None => live.root = Some(id),
            }
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

/// A copy of a tree still being built, kept current by
/// `TreeBuilder::refresh` copying only what's new. Ids of finished nodes stay
/// valid across refreshes; those of open directories don't.
#[derive(Default)]
pub struct Live {
    tree: Tree,
    finished: Mark,
    root: Option<NodeId>,
}

impl Live {
    pub fn tree(&self) -> &Tree {
        &self.tree
    }

    pub fn root(&self) -> Option<NodeId> {
        self.root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(s: &str) -> &OsStr {
        OsStr::new(s)
    }

    #[test]
    fn builds_tree_with_children_largest_first() {
        let builder = TreeBuilder::default();
        let root = builder.open_dir(None, 0, name("root"));
        builder.leaf(Some(root), Kind::File, 100, name("small"));
        let sub = builder.open_dir(Some(root), 0, name("sub"));
        let big = builder.leaf(Some(sub), Kind::File, 300, name("big"));
        let sub = builder.close_dir(sub).unwrap();
        builder.close_dir(root);
        assert_eq!(builder.added(), 4);

        let tree = builder.finish();
        let root = tree.root().unwrap();
        assert_eq!((tree.name(root), tree.node(root).size), ("root", 400));
        let names: Vec<_> = tree.children(root).iter().map(|&c| tree.name(c)).collect();
        assert_eq!(names, ["sub", "small"]);
        assert_eq!(tree.children(sub), [big]);
        assert!(tree.children(big).is_empty());
    }

    #[test]
    fn drops_empty_directories() {
        let builder = TreeBuilder::default();
        let root = builder.open_dir(None, 0, name("root"));
        let empty = builder.open_dir(Some(root), 0, name("empty"));
        assert_eq!(builder.close_dir(empty), None);
        builder.leaf(Some(root), Kind::File, 10, name("f"));
        builder.close_dir(root);

        let tree = builder.finish();
        assert_eq!(tree.children(tree.root().unwrap()).len(), 1);
    }

    #[test]
    fn empty_tree_has_no_root() {
        assert!(TreeBuilder::default().finish().root().is_none());
    }

    #[test]
    fn live_view_shows_open_directories_as_they_fill() {
        let builder = TreeBuilder::default();
        let mut live = Live::default();
        let names = |live: &Live, id| live.tree().children(id).iter().map(|&c| live.tree().name(c).to_owned()).collect::<Vec<_>>();

        let root = builder.open_dir(None, 1, name("root"));
        builder.leaf(Some(root), Kind::File, 10, name("a"));
        let sub = builder.open_dir(Some(root), 2, name("sub"));
        builder.leaf(Some(sub), Kind::File, 30, name("b"));
        builder.refresh(&mut live);
        let top = live.root().unwrap();
        assert_eq!(live.tree().node(top).size, 43);
        assert_eq!(names(&live, top), ["sub", "a"]);

        builder.leaf(Some(sub), Kind::File, 5, name("c"));
        builder.close_dir(sub);
        builder.leaf(Some(root), Kind::File, 100, name("d"));
        builder.refresh(&mut live);
        let top = live.root().unwrap();
        assert_eq!(live.tree().node(top).size, 148);
        assert_eq!(names(&live, top), ["d", "sub", "a"]);

        builder.close_dir(root);
        builder.refresh(&mut live);
        let finished = builder.finish();
        let top = live.root().unwrap();
        assert_eq!(top, finished.root().unwrap());
        assert_eq!(live.tree().node(top).size, 148);
        assert_eq!(names(&live, top), ["d", "sub", "a"]);
    }
}
