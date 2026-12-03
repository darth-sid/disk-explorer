use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use crate::scan;
use crate::tree::{Tree, TreeBuilder};
use egui::RichText;

/// A scan running on a background thread.
pub struct Scanning {
    root: PathBuf,
    started: Instant,
    builder: Arc<TreeBuilder>,
    result: Receiver<Tree>,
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

        Scanning { root, started: Instant::now(), builder, result }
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

    pub fn progress_ui(&self, ui: &mut egui::Ui) {
        let entries = self.builder.added();
        let elapsed = self.started.elapsed().as_secs_f32();
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 2.0 - 50.0);
            ui.add(egui::Spinner::new().size(28.0));
            ui.add_space(10.0);
            ui.heading(format!("Scanning {}", self.root.display()));
            ui.label(RichText::new(format!("{} entries · {elapsed:.1}s", group_digits(entries))).weak());
        });
        ui.ctx().request_repaint_after(Duration::from_millis(100));
    }
}

fn group_digits(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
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
