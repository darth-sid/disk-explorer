use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

use disk_explorer::read::{self, Tree};
use disk_explorer::scan;
use egui::RichText;

/// A scan running on a background thread.
pub struct Scanning {
    root: PathBuf,
    started: Instant,
    entries: Arc<AtomicU64>,
    result: Receiver<Result<Tree, String>>,
}

impl Scanning {
    pub fn start(path: &Path, ctx: &egui::Context) -> Self {
        // Canonical so the root shows a real name rather than ".".
        let root = path.canonicalize().unwrap_or_else(|_| path.to_owned());
        let entries = Arc::new(AtomicU64::new(0));
        let (send, result) = mpsc::channel();

        let (scan_root, lines, ctx) = (root.clone(), entries.clone(), ctx.clone());
        thread::spawn(move || {
            let out = LineCounter { buf: Vec::new(), lines };
            let tree = scan::scan(&scan_root, true, out)
                .and_then(|out| read::read(&out.buf[..]))
                .map_err(|e| e.to_string());
            let _ = send.send(tree);
            ctx.request_repaint();
        });

        Scanning { root, started: Instant::now(), entries, result }
    }

    /// The finished scan, once there is one.
    pub fn poll(&self) -> Option<Result<Tree, String>> {
        match self.result.try_recv() {
            Ok(result) => Some(result),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err("scan thread stopped unexpectedly".into())),
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn progress_ui(&self, ui: &mut egui::Ui) {
        let entries = self.entries.load(Ordering::Relaxed);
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

/// Keeps scan output in memory, counting lines so the UI can show progress.
struct LineCounter {
    buf: Vec<u8>,
    lines: Arc<AtomicU64>,
}

impl Write for LineCounter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let newlines = data.iter().filter(|&&b| b == b'\n').count() as u64;
        self.lines.fetch_add(newlines, Ordering::Relaxed);
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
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
