use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use egui::{Align2, vec2};

use crate::scan;
use crate::tree::{Live, Tree, TreeBuilder};

const REFRESH: Duration = Duration::from_millis(100);

/// A scan running on a background thread.
pub struct Scanning {
    root: PathBuf,
    started: Instant,
    builder: Arc<TreeBuilder>,
    result: Receiver<Tree>,
    live: Live,
    refreshed: Option<Instant>,
}

impl Scanning {
    pub fn start(path: &Path, parallel: bool, ctx: &egui::Context) -> Self {
        // Canonical so the root shows a real name rather than ".".
        let root = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let builder = Arc::new(TreeBuilder::default());
        let (send, result) = mpsc::channel();

        let (scan_root, scan_builder, ctx) = (root.clone(), builder.clone(), ctx.clone());
        thread::spawn(move || {
            scan::scan(&scan_root, parallel, &scan_builder);
            let _ = send.send(scan_builder.finish());
            ctx.request_repaint();
        });

        Scanning { root, started: Instant::now(), builder, result, live: Live::default(), refreshed: None }
    }

    /// The finished scan, once there is one.
    pub fn poll(&self) -> Option<Result<Tree, String>> {
        match self.result.try_recv() {
            Ok(tree) => Some(Ok(tree)),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("scan thread stopped unexpectedly".into())),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The tree as scanned so far, refreshed at most every 100 ms since
    /// each refresh briefly holds up the scanner threads.
    pub fn live(&mut self) -> &Live {
        if self.refreshed.is_none_or(|at| at.elapsed() >= REFRESH) {
            self.builder.refresh(&mut self.live);
            self.refreshed = Some(Instant::now());
        }
        &self.live
    }

    /// Entries found so far, and seconds since the scan started.
    pub fn progress(&self) -> (u64, f32) {
        (self.builder.added(), self.started.elapsed().as_secs_f32())
    }

    pub fn progress_ui(&self, ui: &mut egui::Ui) {
        let (entries, elapsed) = self.progress();
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 2.0 - 50.0);
            ui.add(egui::Spinner::new().size(28.0));
            ui.add_space(10.0);
            ui.heading(format!("Scanning {}", self.root.display()));
            ui.add_space(4.0);
            stats_row(ui, &format!("{} entries", group_digits(entries)), &format!("{elapsed:.1}s"));
        });
        ui.ctx().request_repaint_after(REFRESH);
    }
}

/// Lays out `left · right` around a fixed centre point, so a growing count
/// extends leftward and never pushes the elapsed time around.
fn stats_row(ui: &mut egui::Ui, left: &str, right: &str) {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = ui.visuals().weak_text_color();
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), font.size + 4.0), egui::Sense::hover());
    let center = rect.center();
    let painter = ui.painter();
    painter.text(center - vec2(8.0, 0.0), Align2::RIGHT_CENTER, left, font.clone(), color);
    painter.text(center, Align2::CENTER_CENTER, "·", font.clone(), color);
    painter.text(center + vec2(8.0, 0.0), Align2::LEFT_CENTER, right, font, color);
}

pub(super) fn group_digits(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::group_digits;

    #[test]
    fn groups_thousands() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(1000), "1,000");
        assert_eq!(group_digits(721_240), "721,240");
        assert_eq!(group_digits(1_234_567), "1,234,567");
    }
}
