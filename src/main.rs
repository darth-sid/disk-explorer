mod scan;
mod tree;

use std::path::Path;

fn main() {
    let root = scan::scan(Path::new("."));
    println!("{} bytes", root.size);
}
