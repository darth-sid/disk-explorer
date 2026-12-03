use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use disk_explorer::read::{self, Tree};
use disk_explorer::tree::Kind;
use egui::{Key, ScrollArea};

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

        egui::CentralPanel::default().show(ui, |ui| match &mut self.scan {
            Some(scan) => {
                if ui.input(|i| i.key_pressed(Key::Backspace)) && scan.trail.len() > 1 {
                    scan.trail.pop();
                }
                if let Some(child) = children_list(ui, &scan.tree, scan.current()) {
                    scan.trail.push(child);
                }
            }
            None => {
                ui.centered_and_justified(|ui| {
                    ui.label("Drop a scan file here, or pass one as an argument.");
                });
            }
        });
    }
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
