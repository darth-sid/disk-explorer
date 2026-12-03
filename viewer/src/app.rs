use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use disk_explorer::read::{self, Node, Tree};
use disk_explorer::tree::Kind;
use egui::ecolor::Hsva;
use egui::{
    Align, Align2, Color32, FontId, Key, Layout, Painter, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, vec2,
};

use crate::Source;
use crate::scanning::Scanning;
use crate::treemap::squarify;

pub struct Viewer {
    scan: Option<Scan>,
    scanning: Option<Scanning>,
    error: Option<String>,
}

struct Scan {
    tree: Tree,
    /// Path from the root to the directory being viewed.
    trail: Vec<usize>,
    /// Child under the pointer in either view, highlighted in both.
    hovered: Option<usize>,
}

impl Scan {
    fn new(tree: Tree) -> Result<Self, String> {
        let root = tree.root().ok_or("nothing to show: everything is empty")?;
        Ok(Scan { tree, trail: vec![root], hovered: None })
    }

    fn current(&self) -> usize {
        *self.trail.last().unwrap()
    }
}

impl Viewer {
    pub fn new(source: Source, ctx: &egui::Context) -> Self {
        let mut viewer = Viewer { scan: None, scanning: None, error: None };
        match source {
            Source::Nothing => {}
            Source::File(path) => viewer.open(&path),
            Source::Scan(path) => viewer.start_scan(&path, ctx),
        }
        viewer
    }

    /// Opens a scan file written by the CLI.
    fn open(&mut self, path: &Path) {
        let tree = File::open(path)
            .and_then(|file| read::read(BufReader::new(file)))
            .map_err(|e| e.to_string());
        self.show(tree, path);
    }

    fn start_scan(&mut self, path: &Path, ctx: &egui::Context) {
        self.scan = None;
        self.error = None;
        self.scanning = Some(Scanning::start(path, ctx));
    }

    fn show(&mut self, tree: Result<Tree, String>, source: &Path) {
        match tree.and_then(Scan::new) {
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
        match dropped {
            Some(path) if path.is_dir() => self.start_scan(&path, ui.ctx()),
            Some(path) => self.open(&path),
            None => {}
        }

        if let Some(scanning) = &self.scanning {
            match scanning.poll() {
                Some(tree) => {
                    let root = scanning.root().to_owned();
                    self.scanning = None;
                    self.show(tree, &root);
                }
                None => {
                    egui::CentralPanel::default().show(ui, |ui| scanning.progress_ui(ui));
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
                breadcrumb(ui, scan);
            }
            ui.add_space(4.0);
        });

        let Some(scan) = &mut self.scan else {
            egui::CentralPanel::default().show(ui, empty_state);
            return;
        };

        let current = scan.current();
        let highlight = scan.hovered;
        let mut nav = ui.input(|i| i.key_pressed(Key::Backspace)).then_some(Nav::Up);
        let mut hovered = None;

        egui::Panel::right("list").resizable(true).default_size(360.0).show(ui, |ui| {
            let (opened, list_hover) = children_list(ui, &scan.tree, current, highlight);
            nav = opened.map(Nav::Open).or(nav.take());
            hovered = list_hover;
        });
        egui::CentralPanel::default().show(ui, |ui| {
            let (map_nav, map_hover) = treemap_view(ui, &scan.tree, current, highlight);
            nav = map_nav.or(nav.take());
            hovered = hovered.or(map_hover);
        });

        if hovered != scan.hovered {
            scan.hovered = hovered;
            ui.ctx().request_repaint();
        }
        match nav {
            Some(Nav::Open(child)) => scan.trail.push(child),
            Some(Nav::Up) if scan.trail.len() > 1 => {
                scan.trail.pop();
            }
            _ => return,
        }
        scan.hovered = None;
    }
}

enum Nav {
    Open(usize),
    Up,
}

fn empty_state(ui: &mut egui::Ui) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() / 2.0 - 30.0);
        ui.heading("Drop a folder or scan file here");
        ui.label(RichText::new("folders are scanned, scan files are opened").weak());
    });
}

/// Draws `dir`'s children as a treemap. Clicking a directory opens it;
/// right-clicking goes up a level. Also returns the child under the pointer.
fn treemap_view(ui: &mut egui::Ui, tree: &Tree, dir: usize, highlight: Option<usize>) -> (Option<Nav>, Option<usize>) {
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click());
    let parent = &tree.nodes[dir];
    let sizes: Vec<u64> = parent.children.iter().map(|&c| tree.nodes[c].size).collect();
    let rects = squarify(&sizes, response.rect.shrink(2.0));

    let pointer = response.hover_pos();
    let mut hovered = None;
    for (index, (&child, &rect)) in parent.children.iter().zip(&rects).enumerate() {
        // Children are largest first, so everything after this is too small to see.
        if rect.area() < 1.0 {
            break;
        }
        let node = &tree.nodes[child];
        let under_pointer = pointer.is_some_and(|p| rect.contains(p));
        if under_pointer {
            hovered = Some(child);
        }

        let tile = if rect.width() > 3.0 && rect.height() > 3.0 { rect.shrink(1.0) } else { rect };
        let mut fill = tile_color(index, node.kind);
        if under_pointer || highlight == Some(child) {
            fill = fill.lerp_to_gamma(Color32::WHITE, 0.3);
            painter.rect(tile, 3.0, fill, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
        } else {
            painter.rect_filled(tile, 3.0, fill);
        }
        draw_label(&painter, tile, node);
    }

    let (clicked, up) = (response.clicked(), response.secondary_clicked());
    if let Some(child) = hovered {
        let node = &tree.nodes[child];
        let share = 100.0 * node.size as f64 / parent.size.max(1) as f64;
        response.on_hover_text_at_pointer(format!("{}\n{}  ·  {share:.1}%", node.name, human_size(node.size)));
    }

    let nav = if up {
        Some(Nav::Up)
    } else {
        hovered.filter(|&c| clicked && tree.nodes[c].kind == Kind::Dir).map(Nav::Open)
    };
    (nav, hovered)
}

/// Distinct hues for neighbouring entries (golden-ratio spacing), with
/// alternating brightness so adjacent tiles separate even at similar hues.
/// Directories are vivid and files softer, so structure stands out.
fn tile_color(index: usize, kind: Kind) -> Color32 {
    let hue = (index as f32 * 0.618_034).fract();
    let value_shift = if index % 2 == 0 { 0.0 } else { -0.14 };
    let (saturation, value) = if kind == Kind::Dir { (0.85, 0.66) } else { (0.6, 0.5) };
    Hsva::new(hue, saturation, value + value_shift, 1.0).into()
}

fn draw_label(painter: &Painter, tile: Rect, node: &Node) {
    if tile.width() < 44.0 || tile.height() < 18.0 {
        return;
    }
    let painter = painter.with_clip_rect(tile.shrink(3.0));
    let origin = tile.left_top() + vec2(6.0, 4.0);
    let name = if node.kind == Kind::Dir { format!("{}/", node.name) } else { node.name.clone() };
    painter.text(origin, Align2::LEFT_TOP, name, FontId::proportional(13.0), Color32::from_white_alpha(240));
    if tile.height() >= 36.0 {
        painter.text(
            origin + vec2(0.0, 16.0),
            Align2::LEFT_TOP,
            human_size(node.size),
            FontId::proportional(11.0),
            Color32::from_white_alpha(170),
        );
    }
}

fn breadcrumb(ui: &mut egui::Ui, scan: &mut Scan) {
    let mut truncate_to = None;
    ui.horizontal(|ui| {
        let last = scan.trail.len() - 1;
        for (depth, &node) in scan.trail.iter().enumerate() {
            if depth > 0 {
                ui.label(RichText::new("›").weak());
            }
            let mut text = RichText::new(&scan.tree.nodes[node].name).size(14.0);
            if depth == last {
                text = text.strong();
            }
            if ui.add(egui::Button::new(text).frame(false)).clicked() {
                truncate_to = Some(depth + 1);
            }
        }
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let size = scan.tree.nodes[scan.current()].size;
            ui.label(RichText::new(human_size(size)).size(15.0).strong());
        });
    });
    if let Some(len) = truncate_to {
        scan.trail.truncate(len);
    }
}

/// Lists `dir`'s children largest first. Returns a subdirectory the user
/// opened and the child under the pointer.
fn children_list(ui: &mut egui::Ui, tree: &Tree, dir: usize, highlight: Option<usize>) -> (Option<usize>, Option<usize>) {
    let parent = &tree.nodes[dir];
    let (mut opened, mut hovered) = (None, None);
    let row_height = 30.0;
    let visuals = ui.visuals().clone();

    ScrollArea::vertical().auto_shrink(false).show_rows(ui, row_height, parent.children.len(), |ui, rows| {
        for index in rows {
            let child = parent.children[index];
            let node = &tree.nodes[child];
            let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), row_height), Sense::click());
            let painter = ui.painter_at(rect);

            if response.hovered() || highlight == Some(child) {
                painter.rect_filled(rect, 4.0, visuals.widgets.hovered.weak_bg_fill);
            } else if index % 2 == 1 {
                painter.rect_filled(rect, 4.0, visuals.faint_bg_color);
            }

            let color = tile_color(index, node.kind);
            let swatch = Rect::from_center_size(rect.left_center() + vec2(14.0, -2.0), vec2(10.0, 10.0));
            painter.rect_filled(swatch, 2.0, color);

            let size_text = human_size(node.size);
            let share = node.size as f32 / parent.size.max(1) as f32;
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

            let name = if node.kind == Kind::Dir { format!("{}/", node.name) } else { node.name.clone() };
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
            if response.clicked() && node.kind == Kind::Dir {
                opened = Some(child);
            }
        }
    });
    (opened, hovered)
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 6] = ["B", "KB", "MB", "GB", "TB", "PB"];
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 { format!("{bytes} B") } else { format!("{size:.1} {}", UNITS[unit]) }
}
