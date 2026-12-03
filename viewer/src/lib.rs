mod app;
mod fonts;
mod scanning;
mod treemap;

use std::path::PathBuf;

/// What the window shows on launch.
pub enum Source {
    Nothing,
    /// A scan file written by the `disk-explorer` CLI.
    File(PathBuf),
    /// A directory to scan on a background thread.
    Scan(PathBuf),
}

pub fn run(source: Source) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 700.0]),
        ..Default::default()
    };
    eframe::run_native(
        "disk-explorer",
        options,
        Box::new(|cc| {
            fonts::install(&cc.egui_ctx);
            Ok(Box::new(app::Viewer::new(source, &cc.egui_ctx)))
        }),
    )
}
