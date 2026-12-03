mod app;
mod fonts;
mod treemap;

use std::path::PathBuf;

use app::Viewer;

fn main() -> eframe::Result {
    let scan_file = std::env::args_os().nth(1).map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1100.0, 700.0]),
        ..Default::default()
    };
    eframe::run_native(
        "disk-explorer",
        options,
        Box::new(|cc| {
            fonts::install(&cc.egui_ctx);
            Ok(Box::new(Viewer::new(scan_file)))
        }),
    )
}
