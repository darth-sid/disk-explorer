use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::thread;

use egui::ecolor::Hsva;
use egui::{
    Align, Align2, Color32, FontId, Key, Layout, Painter, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, vec2,
};

use super::orbit;
use super::scanning::{Scanning, group_digits};
use super::treemap::squarify;
use crate::tree::{Kind, NodeId, Tree};

#[derive(Clone, Copy, PartialEq)]
enum View {
    Treemap,
    Orbit,
}

pub struct Viewer {
    parallel: bool,
    view: View,
    scan: Option<Scan>,
    scanning: Option<Scanning>,
    error: Option<String>,
}

struct Scan {
    tree: Tree,
    /// The scanned directory, for turning nodes back into paths.
    root: PathBuf,
    /// Path from the root to the directory being viewed.
    trail: Vec<NodeId>,
    /// Child under the pointer in either view, highlighted in both.
    hovered: Option<NodeId>,
    /// What was last drawn and since when, to animate arriving at a new
    /// directory or view however the user got there.
    shown_since: Option<((NodeId, View), f64)>,
}

impl Scan {
    fn new(tree: Tree, root: PathBuf) -> Result<Self, String> {
        let top = tree.root().ok_or("nothing to show: everything is empty")?;
        Ok(Scan { tree, root, trail: vec![top], hovered: None, shown_since: None })
    }

    /// The path of the entry reached from the current directory via `below`.
    fn path_of(&self, below: &[NodeId]) -> PathBuf {
        let mut path = self.root.clone();
        for &id in self.trail[1..].iter().chain(below) {
            path.push(self.tree.name(id));
        }
        path
    }

    fn current(&self) -> NodeId {
        *self.trail.last().unwrap()
    }
}

impl Viewer {
    pub fn new(dir: &Path, parallel: bool, ctx: &egui::Context) -> Self {
        let mut viewer = Viewer { parallel, view: View::Treemap, scan: None, scanning: None, error: None };
        viewer.start_scan(dir, ctx);
        viewer
    }

    fn start_scan(&mut self, path: &Path, ctx: &egui::Context) {
        self.scan = None;
        self.error = None;
        self.scanning = Some(Scanning::start(path, self.parallel, ctx));
    }

    fn show(&mut self, tree: Result<Tree, String>, source: &Path) {
        match tree.and_then(|tree| Scan::new(tree, source.to_owned())) {
            Ok(scan) => {
                self.scan = Some(scan);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{}: {e}", source.display())),
        }
    }
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
        if let Some(path) = dropped.filter(|p| p.is_dir()) {
            self.start_scan(&path, ui.ctx());
        }

        if let Some(scanning) = &mut self.scanning {
            match scanning.poll() {
                Some(tree) => {
                    let root = scanning.root().to_owned();
                    self.scanning = None;
                    self.show(tree, &root);
                }
                None => {
                    scanning_ui(ui, scanning, &mut self.view);
                    return;
                }
            }
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.add_space(4.0);
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(scan) = &mut self.scan {
                breadcrumb(ui, scan, &mut self.view);
            }
            ui.add_space(4.0);
        });

        let Some(scan) = &mut self.scan else {
            egui::CentralPanel::default().show(ui, empty_state);
            return;
        };

        let current = scan.current();
        let now = ui.input(|i| i.time);
        let shown = (current, self.view);
        if scan.shown_since.map(|(what, _)| what) != Some(shown) {
            scan.shown_since = Some((shown, now));
        }
        let arrival = scan.shown_since.map_or(1.0, |(_, since)| ((now - since) / 0.35).min(1.0) as f32);
        let highlight = scan.hovered;
        let mut nav = ui.input(|i| i.key_pressed(Key::Backspace)).then_some(Nav::Up);
        let mut hovered = None;

        egui::Panel::right("list").resizable(true).default_size(360.0).show(ui, |ui| {
            let (list_nav, list_hover) = children_list(ui, &scan.tree, current, highlight);
            nav = list_nav.or(nav.take());
            hovered = list_hover;
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let (map_nav, map_hover) = match self.view {
                View::Treemap => treemap_view(ui, &scan.tree, current, highlight),
                View::Orbit => orbit::view(ui, &scan.tree, current, highlight, arrival),
            };
            nav = map_nav.or(nav.take());
            hovered = hovered.or(map_hover);
        });

        if hovered != scan.hovered {
            scan.hovered = hovered;
            ui.ctx().request_repaint();
        }
        if let Some(Nav::Reveal(below)) = &nav {
            // A double-click whose first click changed the view would land on
            // whatever replaced the original target.
            let just_changed = scan.shown_since.is_some_and(|(_, since)| now - since < 0.4);
            if just_changed {
                return;
            }
            let file = scan.path_of(below);
            if let Err(e) = reveal(&file) {
                self.error = Some(format!("{}: {e}", file.display()));
            }
            return;
        }
        match nav {
            Some(Nav::Open(path)) => scan.trail.extend(path),
            Some(Nav::Up) if scan.trail.len() > 1 => {
                scan.trail.pop();
            }
            _ => return,
        }
        scan.hovered = None;
    }
}

pub(super) enum Nav {
    /// Descend through these directories, outermost first.
    Open(Vec<NodeId>),
    Up,
    /// Show the file reached via these entries in the file manager.
    Reveal(Vec<NodeId>),
}

/// Shows `path` selected in the system file manager. Linux has no standard
/// way to select a file, so there it opens the containing folder.
fn reveal(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = Command::new("open");
        c.arg("-R").arg(path);
        c
    };
    #[cfg(target_os = "windows")]
    let mut command = {
        use std::os::windows::process::CommandExt;
        // Explorer parses this argument itself, so it can't go through the
        // usual quoting.
        let mut c = Command::new("explorer");
        c.raw_arg(format!("/select,\"{}\"", path.display()));
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut c = Command::new("xdg-open");
        c.arg(path.parent().unwrap_or(path));
        c
    };

    let mut child = command.spawn()?;
    // Reap the opener once it exits rather than leaving a zombie behind.
    thread::spawn(move || child.wait());
    Ok(())
}

/// The tree as scanned so far, in whichever view is selected. Folders still
/// being scanned show what they've found; the view only responds to hover,
/// since their ids change on every refresh.
fn scanning_ui(ui: &mut egui::Ui, scanning: &mut Scanning, view: &mut View) {
    let (entries, elapsed) = scanning.progress();
    let root = scanning.root().to_owned();
    let live = scanning.live();
    let (tree, top) = (live.tree(), live.root());

    egui::Panel::top("top").show(ui, |ui| {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(format!("Scanning {}", root.display())).size(14.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(top) = top {
                    ui.label(RichText::new(human_size(tree.node(top).size)).size(15.0).strong());
                    ui.add_space(12.0);
                }
                ui.selectable_value(view, View::Orbit, "Orbit");
                ui.selectable_value(view, View::Treemap, "Treemap");
                ui.add_space(12.0);
                // Right to left, so the growing count extends away from the time.
                ui.label(RichText::new(format!("{elapsed:.1}s")).weak());
                ui.label(RichText::new("·").weak());
                ui.label(RichText::new(format!("{} entries", group_digits(entries))).weak());
            });
        });
        ui.add_space(4.0);
    });

    let Some(top) = top else {
        egui::CentralPanel::default().show(ui, |ui| scanning.progress_ui(ui));
        return;
    };
    let mut hovered = None;
    egui::Panel::right("list").resizable(true).default_size(360.0).show(ui, |ui| {
        hovered = children_list(ui, tree, top, None).1;
    });
    egui::CentralPanel::default().show(ui, |ui| {
        match *view {
            View::Treemap => treemap_view(ui, tree, top, hovered),
            View::Orbit => orbit::view(ui, tree, top, hovered, 1.0),
        };
    });
    ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
}

fn empty_state(ui: &mut egui::Ui) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() / 2.0 - 30.0);
        ui.heading("Drop a folder here to scan it");
    });
}

/// Draws `dir`'s children as a treemap. Clicking a directory opens it,
/// double-clicking a file reveals it in the file manager and right-clicking
/// goes up a level. Also returns the child under the pointer.
fn treemap_view(
    ui: &mut egui::Ui,
    tree: &Tree,
    dir: NodeId,
    highlight: Option<NodeId>,
) -> (Option<Nav>, Option<NodeId>) {
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click());
    let children = tree.children(dir);
    let sizes: Vec<u64> = children.iter().map(|&c| tree.node(c).size).collect();
    let rects = squarify(&sizes, response.rect.shrink(2.0));

    let pointer = response.hover_pos();
    let mut hovered = None;
    for (index, (&child, &rect)) in children.iter().zip(&rects).enumerate() {
        // Children are largest first, so everything after this is too small to see.
        if rect.area() < 1.0 {
            break;
        }
        let node = tree.node(child);
        let under_pointer = pointer.is_some_and(|p| rect.contains(p));
        if under_pointer {
            hovered = Some(child);
        }

        let tile = if rect.width() > 3.0 && rect.height() > 3.0 { rect.shrink(1.0) } else { rect };
        let mut fill = tile_color(index, node.kind());
        if under_pointer || highlight == Some(child) {
            fill = fill.lerp_to_gamma(Color32::WHITE, 0.3);
            painter.rect(tile, 3.0, fill, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
        } else {
            painter.rect_filled(tile, 3.0, fill);
        }
        draw_label(&painter, tile, &display_name(tree, child), node.size);
    }

    let (clicked, double_clicked, up) = (response.clicked(), response.double_clicked(), response.secondary_clicked());
    if let Some(child) = hovered {
        let size = tree.node(child).size;
        let share = 100.0 * size as f64 / tree.node(dir).size.max(1) as f64;
        response.on_hover_text_at_pointer(format!("{}\n{}  ·  {share:.1}%", tree.name(child), human_size(size)));
    }

    let nav = match hovered {
        _ if up => Some(Nav::Up),
        Some(c) if tree.node(c).kind() == Kind::Dir => (clicked && !double_clicked).then(|| Nav::Open(vec![c])),
        Some(c) => double_clicked.then(|| Nav::Reveal(vec![c])),
        None => None,
    };
    (nav, hovered)
}

/// Distinct hues for neighbouring entries (golden-ratio spacing), with
/// alternating brightness so adjacent tiles separate even at similar hues.
/// Directories are vivid and files softer, so structure stands out.
pub(super) fn tile_color(index: usize, kind: Kind) -> Color32 {
    let hue = (index as f32 * 0.618_034).fract();
    let value_shift = if index.is_multiple_of(2) { 0.0 } else { -0.14 };
    let (saturation, value) = if kind == Kind::Dir { (0.85, 0.66) } else { (0.6, 0.5) };
    Hsva::new(hue, saturation, value + value_shift, 1.0).into()
}

pub(super) fn display_name(tree: &Tree, id: NodeId) -> String {
    let name = tree.name(id);
    if tree.node(id).kind() == Kind::Dir { format!("{name}/") } else { name.to_owned() }
}

fn draw_label(painter: &Painter, tile: Rect, name: &str, size: u64) {
    if tile.width() < 44.0 || tile.height() < 18.0 {
        return;
    }
    let painter = painter.with_clip_rect(tile.shrink(3.0));
    let origin = tile.left_top() + vec2(6.0, 4.0);
    painter.text(origin, Align2::LEFT_TOP, name, FontId::proportional(13.0), Color32::from_white_alpha(240));
    if tile.height() >= 36.0 {
        painter.text(
            origin + vec2(0.0, 16.0),
            Align2::LEFT_TOP,
            human_size(size),
            FontId::proportional(11.0),
            Color32::from_white_alpha(170),
        );
    }
}

fn breadcrumb(ui: &mut egui::Ui, scan: &mut Scan, view: &mut View) {
    let mut truncate_to = None;
    ui.horizontal(|ui| {
        let last = scan.trail.len() - 1;
        for (depth, &node) in scan.trail.iter().enumerate() {
            if depth > 0 {
                ui.label(RichText::new("›").weak());
            }
            let mut text = RichText::new(scan.tree.name(node)).size(14.0);
            if depth == last {
                text = text.strong();
            }
            if ui.add(egui::Button::new(text).frame(false)).clicked() {
                truncate_to = Some(depth + 1);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let size = scan.tree.node(scan.current()).size;
            ui.label(RichText::new(human_size(size)).size(15.0).strong());
            ui.add_space(12.0);
            ui.selectable_value(view, View::Orbit, "Orbit");
            ui.selectable_value(view, View::Treemap, "Treemap");
        });
    });
    if let Some(len) = truncate_to {
        scan.trail.truncate(len);
    }
}

/// Lists `dir`'s children largest first. Clicking a directory opens it;
/// double-clicking a file reveals it. Also returns the child under the pointer.
fn children_list(
    ui: &mut egui::Ui,
    tree: &Tree,
    dir: NodeId,
    highlight: Option<NodeId>,
) -> (Option<Nav>, Option<NodeId>) {
    let parent_size = tree.node(dir).size;
    let children = tree.children(dir);
    let (mut nav, mut hovered) = (None, None);
    let row_height = 30.0;
    let visuals = ui.visuals().clone();

    ScrollArea::vertical().auto_shrink(false).show_rows(ui, row_height, children.len(), |ui, rows| {
        for index in rows {
            let child = children[index];
            let node = tree.node(child);
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::click());
            let painter = ui.painter_at(rect);

            if response.hovered() || highlight == Some(child) {
                painter.rect_filled(rect, 4.0, visuals.widgets.hovered.weak_bg_fill);
            } else if index % 2 == 1 {
                painter.rect_filled(rect, 4.0, visuals.faint_bg_color);
            }

            let color = tile_color(index, node.kind());
            let swatch = Rect::from_center_size(rect.left_center() + vec2(14.0, -2.0), vec2(10.0, 10.0));
            painter.rect_filled(swatch, 2.0, color);

            let size_text = human_size(node.size);
            let share = node.size as f32 / parent_size.max(1) as f32;
            painter.text(
                rect.right_center() + vec2(-10.0, -2.0),
                Align2::RIGHT_CENTER,
                &size_text,
                FontId::proportional(13.0),
                visuals.strong_text_color(),
            );
            painter.text(
                rect.right_center() + vec2(-82.0, -2.0),
                Align2::RIGHT_CENTER,
                format!("{:.0}%", share * 100.0),
                FontId::proportional(11.0),
                visuals.weak_text_color(),
            );

            let name = display_name(tree, child);
            let name_area = Rect::from_min_max(rect.min, rect.max - vec2(120.0, 0.0));
            ui.painter_at(name_area).text(
                rect.left_center() + vec2(28.0, -2.0),
                Align2::LEFT_CENTER,
                name,
                FontId::proportional(13.0),
                visuals.text_color(),
            );

            let bar_left = rect.left() + 28.0;
            let bar_width = (rect.right() - 10.0 - bar_left) * share;
            let bar = Rect::from_min_size(egui::pos2(bar_left, rect.bottom() - 5.0), vec2(bar_width.max(1.0), 2.0));
            painter.rect_filled(bar, 1.0, color);

            if response.hovered() {
                hovered = Some(child);
            }
            if node.kind() == Kind::Dir && response.clicked() && !response.double_clicked() {
                nav = Some(Nav::Open(vec![child]));
            } else if node.kind() != Kind::Dir && response.double_clicked() {
                nav = Some(Nav::Reveal(vec![child]));
            }
        }
    });
    (nav, hovered)
}

pub(super) fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{size:.1} {}", UNITS[unit]) }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;

    use super::*;
    use crate::tree::TreeBuilder;

    #[test]
    fn path_of_follows_trail_then_given_entries() {
        let b = TreeBuilder::default();
        let root = b.open_dir(None, 0, OsStr::new("scanned"));
        let sub = b.open_dir(Some(root), 0, OsStr::new("sub"));
        let inner = b.open_dir(Some(sub), 0, OsStr::new("inner"));
        let file = b.leaf(Some(inner), Kind::File, 10, OsStr::new("notes.txt"));
        let inner = b.close_dir(inner).unwrap();
        let sub = b.close_dir(sub).unwrap();
        b.close_dir(root);

        let mut scan = Scan::new(b.finish(), PathBuf::from("/data/scanned")).unwrap();
        assert_eq!(scan.path_of(&[sub, inner, file]), Path::new("/data/scanned/sub/inner/notes.txt"));
        scan.trail.push(sub);
        assert_eq!(scan.path_of(&[inner, file]), Path::new("/data/scanned/sub/inner/notes.txt"));
    }
}
