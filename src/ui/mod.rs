mod app;
mod fonts;
mod scanning;
mod treemap;

use std::path::Path;

/// Opens the window and starts scanning `dir` in the background.
pub fn run(dir: &Path) -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 700.0]),
        ..Default::default()
    };
    eframe::run_native(
        "disk-explorer",
        options,
        Box::new(|cc| {
            fonts::install(&cc.egui_ctx);
            Ok(Box::new(app::Viewer::new(dir, &cc.egui_ctx)))
        }),
    )
}
