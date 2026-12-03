use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use disk_explorer::read::{self, Node, Tree};
use disk_explorer::tree::Kind;
use egui::ecolor::Hsva;
use egui::{Align2, Color32, FontId, Key, Painter, Rect, ScrollArea, Sense, Stroke, StrokeKind, vec2};

use crate::treemap::squarify;

pub struct Viewer {
    scan: Option<Scan>,
    error: Option<String>,
}

struct Scan {
    tree: Tree,
    /// Path from the root to the directory being viewed.
    trail: Vec<usize>,
}

impl Scan {
    fn current(&self) -> usize {
        *self.trail.last().unwrap()
    }
}

impl Viewer {
    pub fn new(scan_file: Option<PathBuf>) -> Self {
        let mut viewer = Viewer { scan: None, error: None };
        if let Some(path) = scan_file {
            viewer.open(&path);
        }
        viewer
    }

    fn open(&mut self, path: &Path) {
        match load(path) {
            Ok(scan) => {
                self.scan = Some(scan);
                self.error = None;
            }
            Err(e) => self.error = Some(format!("{}: {e}", path.display())),
        }
    }
}

fn load(path: &Path) -> Result<Scan, String> {
    let file = File::open(path).map_err(|e| e.to_string())?;
    let tree = read::read(BufReader::new(file)).map_err(|e| e.to_string())?;
    let root = tree.root().ok_or("scan is empty")?;
    Ok(Scan { tree, trail: vec![root] })
}

impl eframe::App for Viewer {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let dropped = ui.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
        if let Some(path) = dropped {
            self.open(&path);
        }

        egui::Panel::top("top").show(ui, |ui| {
            if let Some(error) = &self.error {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            if let Some(scan) = &mut self.scan {
                breadcrumb(ui, scan);
            }
        });

        let Some(scan) = &mut self.scan else {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.centered_and_justified(|ui| {
                    ui.label("Drop a scan file here, or pass one as an argument.");
                });
            });
            return;
        };

        let current = scan.current();
        let mut nav = ui.input(|i| i.key_pressed(Key::Backspace)).then_some(Nav::Up);
        egui::Panel::right("list").resizable(true).default_size(340.0).show(ui, |ui| {
            if let Some(child) = children_list(ui, &scan.tree, current) {
                nav = Some(Nav::Open(child));
            }
        });
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(n) = treemap_view(ui, &scan.tree, current) {
                nav = Some(n);
            }
        });

        match nav {
            Some(Nav::Open(child)) => scan.trail.push(child),
            Some(Nav::Up) if scan.trail.len() > 1 => {
                scan.trail.pop();
            }
            _ => {}
        }
    }
}

enum Nav {
    Open(usize),
    Up,
}

/// Draws `dir`'s children as a treemap. Clicking a directory opens it;
/// right-clicking goes up a level.
fn treemap_view(ui: &mut egui::Ui, tree: &Tree, dir: usize) -> Option<Nav> {
    let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click());
    let children = &tree.nodes[dir].children;
    let sizes: Vec<u64> = children.iter().map(|&c| tree.nodes[c].size).collect();
    let rects = squarify(&sizes, response.rect);

    let pointer = response.hover_pos();
    let mut hovered = None;
    let border = Stroke::new(1.0, ui.visuals().extreme_bg_color);
    for (&child, &rect) in children.iter().zip(&rects) {
        // Children are largest first, so everything after this is too small to see.
        if rect.area() < 1.0 {
            break;
        }
        let node = &tree.nodes[child];
        painter.rect(rect, 0.0, tile_color(node), border, StrokeKind::Inside);
        draw_label(&painter, rect, node);
        if pointer.is_some_and(|p| rect.contains(p)) {
            hovered = Some((child, rect));
        }
    }

    let (clicked, up) = (response.clicked(), response.secondary_clicked());
    if let Some((child, rect)) = hovered {
        painter.rect_stroke(rect, 0.0, Stroke::new(2.0, Color32::WHITE), StrokeKind::Inside);
        let node = &tree.nodes[child];
        response.on_hover_text_at_pointer(format!("{}\n{}", node.name, human_size(node.size)));
    }

    if up {
        return Some(Nav::Up);
    }
    match hovered {
        Some((child, _)) if clicked && tree.nodes[child].kind == Kind::Dir => Some(Nav::Open(child)),
        _ => None,
    }
}

fn tile_color(node: &Node) -> Color32 {
    // Hue by kind, nudged per name so neighbouring tiles are distinguishable.
    let hash = node.name.bytes().fold(0u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    let base = if node.kind == Kind::Dir { 0.58 } else { 0.08 };
    let hue = base + (hash % 100) as f32 / 100.0 * 0.08;
    Hsva::new(hue, 0.45, 0.85, 1.0).into()
}

fn draw_label(painter: &Painter, rect: Rect, node: &Node) {
    if rect.width() < 40.0 || rect.height() < 16.0 {
        return;
    }
    let text = if rect.height() >= 32.0 {
        format!("{}\n{}", node.name, human_size(node.size))
    } else {
        node.name.clone()
    };
    painter.with_clip_rect(rect.shrink(2.0)).text(
        rect.left_top() + vec2(4.0, 3.0),
        Align2::LEFT_TOP,
        text,
        FontId::proportional(12.0),
        Color32::BLACK,
    );
}

fn breadcrumb(ui: &mut egui::Ui, scan: &mut Scan) {
    let mut truncate_to = None;
    ui.horizontal_wrapped(|ui| {
        for (depth, &node) in scan.trail.iter().enumerate() {
            if depth > 0 {
                ui.label("/");
            }
            if ui.link(&scan.tree.nodes[node].name).clicked() {
                truncate_to = Some(depth + 1);
            }
        }
        let current = &scan.tree.nodes[scan.current()];
        ui.label(format!("  {}", human_size(current.size)));
    });
    if let Some(len) = truncate_to {
        scan.trail.truncate(len);
    }
}

/// Lists `dir`'s children largest first; returns a subdirectory the user opened.
fn children_list(ui: &mut egui::Ui, tree: &Tree, dir: usize) -> Option<usize> {
    let parent = &tree.nodes[dir];
    let mut opened = None;
    let row_height = ui.text_style_height(&egui::TextStyle::Body) + 4.0;
    ScrollArea::vertical().auto_shrink(false).show_rows(ui, row_height, parent.children.len(), |ui, rows| {
        for &child in &parent.children[rows] {
            let node = &tree.nodes[child];
            ui.horizontal(|ui| {
                let fraction = node.size as f32 / parent.size.max(1) as f32;
                ui.add(egui::ProgressBar::new(fraction).desired_width(80.0));
                ui.add_sized([80.0, row_height], egui::Label::new(human_size(node.size)));
                if node.kind == Kind::Dir {
                    if ui.link(format!("{}/", node.name)).clicked() {
                        opened = Some(child);
                    }
                } else {
                    ui.label(&node.name);
                }
            });
        }
    });
    opened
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
