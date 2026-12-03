mod output;
mod scan;
mod tree;

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

use clap::Parser;

/// Walk a directory and write the on-disk size of every node, one per line.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Directory to scan.
    #[arg(default_value = ".")]
    path: PathBuf,

    /// Write output to this file instead of stdout.
    #[arg(short, long)]
    output: Option<PathBuf>,

    /// Worker threads: 1 scans single-threaded, 0 uses one per CPU core.
    #[arg(short = 'j', long, default_value_t = 0)]
    threads: usize,
}

fn main() -> io::Result<()> {
    let args = Args::parse();
    let sink: Box<dyn Write + Send> = match &args.output {
        Some(path) => Box::new(File::create(path)?),
        None => Box::new(io::stdout()),
    };
    let out = BufWriter::new(sink);

    let mut out = if args.threads == 1 {
        scan::scan(&args.path, false, out)?
    } else {
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(args.threads)
            .build()
            .map_err(io::Error::other)?;
        pool.install(|| scan::scan(&args.path, true, out))?
    };
    out.flush()
}
