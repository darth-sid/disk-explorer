use std::path::PathBuf;

use disk_explorer_viewer::Source;

/// Scans a directory (default: the current one) and browses it in the viewer.
fn main() -> eframe::Result {
    let dir = std::env::args_os().nth(1).map_or_else(|| PathBuf::from("."), PathBuf::from);
    disk_explorer_viewer::run(Source::Scan(dir))
}
