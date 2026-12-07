use std::cmp::Reverse;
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
    /// Bytes on disk, including all descendants for directories.
    pub size: u64,
    /// The top two bits of its length hold the node's `Kind`, keeping a node
    /// at 24 bytes rather than 32.
    name: Span,
    children: Span,
}

const _: () = assert!(size_of::<Node>() == 24);

const KIND_SHIFT: u32 = 30;
/// Longest name a node can hold. Real names are at most a few hundred bytes.
const MAX_NAME: u32 = (1 << KIND_SHIFT) - 1;

impl Node {
    pub fn kind(&self) -> Kind {
        match self.name.len >> KIND_SHIFT {
            0 => Kind::File,
            1 => Kind::Dir,
            _ => Kind::Other,
        }
    }

    fn name_range(&self) -> Range<usize> {
        Span { start: self.name.start, len: self.name.len & MAX_NAME }.range()
    }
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
/// array, so each node costs a fixed 24 bytes plus its name.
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
        &self.names[self.node(id).name_range()]
    }

    /// Largest first.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        &self.edges[self.node(id).children.range()]
    }

    fn push(&mut self, kind: Kind, size: u64, name: &str, children: &[NodeId]) -> NodeId {
        assert!(name.len() <= MAX_NAME as usize, "name too long for a node");
        let kind_bits = match kind {
            Kind::File => 0,
            Kind::Dir => 1,
            Kind::Other => 2,
        };
        let name_span = Span { start: self.names.len() as u32, len: name.len() as u32 | kind_bits << KIND_SHIFT };
        self.names.push_str(name);
        let children_span = Span { start: self.edges.len() as u32, len: children.len() as u32 };
        self.edges.extend_from_slice(children);
        self.nodes.push(Node { size, name: name_span, children: children_span });
        (self.nodes.len() - 1) as NodeId
    }

    fn push_dir(&mut self, size: u64, name: &str, mut children: Vec<(u64, NodeId)>) -> NodeId {
        children.sort_unstable_by_key(|&(size, _)| Reverse(size));
        let ids: Vec<NodeId> = children.into_iter().map(|(_, id)| id).collect();
        self.push(Kind::Dir, size, name, &ids)
    }

    fn clear(&mut self) {
        self.nodes.clear();
        self.names.clear();
        self.edges.clear();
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

    /// Replaces `live` with the top `LIVE_DEPTH` levels of the tree as it
    /// stands, open directories included with what they've found so far.
    pub fn refresh(&self, live: &mut Live) {
        let state = self.lock();
        live.tree.clear();
        live.root = Snapshot::new(&state).copy_root(&mut live.tree);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }
}

/// Levels below the root a live snapshot holds: as many as any view draws.
const LIVE_DEPTH: usize = 2;

/// The top of a tree still being built, rebuilt by `TreeBuilder::refresh`.
/// Its ids are its own and only last until the next refresh.
#[derive(Default)]
pub struct Live {
    tree: Tree,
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

#[derive(Clone, Copy)]
enum Source {
    Finished(NodeId),
    /// Slot of an open directory.
    Open(usize),
}

/// Reads finished and open directories alike, for copying the top of the
/// tree into a `Live`.
struct Snapshot<'a> {
    state: &'a State,
    root: Option<Source>,
    /// Open subdirectories of each open slot.
    open_kids: Vec<Vec<usize>>,
    /// Each open slot's size including its open subdirectories.
    totals: Vec<u64>,
}

impl<'a> Snapshot<'a> {
    fn new(state: &'a State) -> Self {
        let mut open_kids = vec![Vec::new(); state.open.len()];
        let mut open_root = None;
        for (slot, open) in state.open.iter().enumerate() {
            match open.as_ref().map(|o| o.parent) {
                Some(Some(parent)) => open_kids[parent.0].push(slot),
                Some(None) => open_root = Some(slot),
                None => {}
            }
        }
        let mut snapshot = Snapshot { state, root: None, open_kids, totals: vec![0; state.open.len()] };
        snapshot.root = match open_root {
            Some(slot) => {
                snapshot.total(slot);
                Some(Source::Open(slot))
            }
            // The root is opened before anything is added and closed last.
            None => state.tree.root().map(Source::Finished),
        };
        snapshot
    }

    fn total(&mut self, slot: usize) -> u64 {
        let kids = std::mem::take(&mut self.open_kids[slot]);
        let total = self.state.open(OpenDir(slot)).size + kids.iter().map(|&kid| self.total(kid)).sum::<u64>();
        self.open_kids[slot] = kids;
        self.totals[slot] = total;
        total
    }

    fn copy_root(&self, out: &mut Tree) -> Option<NodeId> {
        self.root.map(|root| self.copy(root, LIVE_DEPTH, out))
    }

    fn copy(&self, source: Source, depth: usize, out: &mut Tree) -> NodeId {
        let tree = &self.state.tree;
        let children = |depth| {
            let mut children: Vec<Source> = Vec::new();
            if depth > 0 {
                match source {
                    Source::Finished(id) => children.extend(tree.children(id).iter().map(|&c| Source::Finished(c))),
                    Source::Open(slot) => {
                        let open = self.state.open(OpenDir(slot));
                        children.extend(open.children.iter().map(|&(_, c)| Source::Finished(c)));
                        children.extend(self.open_kids[slot].iter().map(|&kid| Source::Open(kid)));
                    }
                }
            }
            children
        };
        let copied: Vec<(u64, NodeId)> =
            children(depth).into_iter().map(|c| (self.size(c), self.copy(c, depth - 1, out))).collect();
        match source {
            Source::Finished(id) if tree.node(id).kind() != Kind::Dir => {
                let node = tree.node(id);
                out.push(node.kind(), node.size, tree.name(id), &[])
            }
            Source::Finished(id) => out.push_dir(tree.node(id).size, tree.name(id), copied),
            Source::Open(slot) => out.push_dir(self.totals[slot], &self.state.open(OpenDir(slot)).name, copied),
        }
    }

    fn size(&self, source: Source) -> u64 {
        match source {
            Source::Finished(id) => self.state.tree.node(id).size,
            Source::Open(slot) => self.totals[slot],
        }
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
    fn reuses_slots_of_closed_directories() {
        let builder = TreeBuilder::default();
        let root = builder.open_dir(None, 0, name("root"));
        let first = builder.open_dir(Some(root), 0, name("first"));
        builder.leaf(Some(first), Kind::File, 10, name("a"));
        builder.close_dir(first);
        let second = builder.open_dir(Some(root), 0, name("second"));
        builder.leaf(Some(second), Kind::File, 20, name("b"));
        builder.close_dir(second);
        builder.close_dir(root);

        let tree = builder.finish();
        let root = tree.root().unwrap();
        let names: Vec<_> = tree.children(root).iter().map(|&c| tree.name(c)).collect();
        assert_eq!(names, ["second", "first"]);
        assert_eq!(tree.node(root).size, 30);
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

        let sub_files = live.tree().children(live.tree().children(top)[1]);
        assert_eq!(sub_files.len(), 2, "open and closed directories both show their contents");

        builder.close_dir(root);
        builder.refresh(&mut live);
        let top = live.root().unwrap();
        assert_eq!(live.tree().node(top).size, 148);
        assert_eq!(names(&live, top), ["d", "sub", "a"]);
    }

    #[test]
    fn live_view_stops_below_what_views_draw() {
        let builder = TreeBuilder::default();
        let mut dirs = vec![builder.open_dir(None, 1, name("root"))];
        for depth in 1..=LIVE_DEPTH + 2 {
            let parent = *dirs.last().unwrap();
            dirs.push(builder.open_dir(Some(parent), 1, name(&format!("d{depth}"))));
        }
        builder.close_dir(dirs.pop().unwrap());
        let mut live = Live::default();
        builder.refresh(&mut live);

        let tree = live.tree();
        let mut id = live.root().unwrap();
        assert_eq!(tree.node(id).size, LIVE_DEPTH as u64 + 3);
        for _ in 0..LIVE_DEPTH {
            id = tree.children(id)[0];
        }
        assert!(tree.children(id).is_empty());
        assert_eq!(tree.node(id).size, 3, "sizes still count everything below");
    }
}
