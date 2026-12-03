mod scan;
mod tree;

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use clap::Parser;

/// Walk a directory and write a JSON tree of on-disk sizes.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Directory to scan.
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Write the JSON tree to this file instead of stdout.
    #[arg(short, long)]
    output: Option<PathBuf>,
}

fn main() -> io::Result<()> {
    let args = Args::parse();
    let root = scan::scan(&args.path);

    let sink: Box<dyn Write> = match &args.output {
        Some(path) => Box::new(File::create(path)?),
        None => Box::new(io::stdout().lock()),
    };
    let mut out = BufWriter::new(sink);
    serde_json::to_writer(&mut out, &root)?;
    writeln!(out)?;
    out.flush()
}
