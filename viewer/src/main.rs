use std::path::PathBuf;

use disk_explorer_viewer::Source;

fn main() -> eframe::Result {
    let source = match std::env::args_os().nth(1) {
        Some(path) => Source::File(PathBuf::from(path)),
        None => Source::Nothing,
    };
    disk_explorer_viewer::run(source)
}
