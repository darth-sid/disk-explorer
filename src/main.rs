mod export;
mod listing;
mod scan;
#[cfg(test)]
mod testing;
mod tree;
mod ui;

use std::error::Error;
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use clap::Parser;

use tree::TreeBuilder;

/// Scan a directory and browse its disk usage as a treemap.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Directory to scan.
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Write the scanned tree to FILE as JSON instead of opening a window.
    #[arg(long, value_name = "FILE")]
    json: Option<PathBuf>,

    /// Worker threads: 1 scans single-threaded, 0 uses one per CPU core.
    #[arg(short = 'j', long, default_value_t = 0)]
    threads: usize,
}

fn main() -> Result<(), Box<dyn Error>> {
    let args = Args::parse();
    let parallel = args.threads != 1;
    if args.threads > 1 {
        rayon::ThreadPoolBuilder::new().num_threads(args.threads).build_global()?;
    }

    match &args.json {
        Some(out) => dump_json(&args.path, parallel, out),
        None => Ok(ui::run(&args.path, parallel)?),
    }
}

fn dump_json(dir: &Path, parallel: bool, out: &Path) -> Result<(), Box<dyn Error>> {
    // Canonical so the root gets a real name rather than ".".
    let dir = dir.canonicalize()?;
    let builder = TreeBuilder::default();
    scan::scan(&dir, parallel, &builder);

    let mut writer = BufWriter::new(File::create(out)?);
    export::write_json(&builder.finish(), &mut writer)?;
    writer.flush()?;
    Ok(())
}
