mod output;
mod read;
mod scan;
mod tree;
mod ui;

use std::path::PathBuf;

use clap::Parser;

/// Scan a directory and browse its disk usage as a treemap.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Directory to scan.
    #[arg(default_value = ".")]
    path: PathBuf,
}

fn main() -> eframe::Result {
    let args = Args::parse();
    ui::run(&args.path)
}
