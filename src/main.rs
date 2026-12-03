mod scan;
mod tree;

use std::io::{self, BufWriter, Write};
use std::path::Path;

fn main() -> io::Result<()> {
    let root = scan::scan(Path::new("."));
    let mut out = BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut out, &root)?;
    writeln!(out)?;
    out.flush()
}
