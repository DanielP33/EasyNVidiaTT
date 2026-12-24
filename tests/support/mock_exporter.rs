//! Test double, deliberately NOT a compressor. Never shipped as the product.
use std::{fs, path::PathBuf};
fn main() {
    let a: Vec<_> = std::env::args_os().skip(1).collect();
    assert!(a.len() >= 7);
    assert_eq!(a[1], "--output");
    assert_eq!(a[3], "--format");
    assert_eq!(a[5], "--quality");
    let source = PathBuf::from(&a[0]);
    let output = PathBuf::from(&a[2]);
    let name = source.file_name().unwrap().to_string_lossy();
    if name.contains("fail") {
        fs::write(&output, b"partial").unwrap();
        eprintln!("simulated encoder failure");
        std::process::exit(7);
    }
    if name.contains("bad_output") {
        fs::write(&output, vec![0; 180]).unwrap();
        return;
    }
    if name.contains("slow") {
        std::thread::sleep(std::time::Duration::from_secs(30));
    }
    let mut bytes = fs::read(source).unwrap();
    bytes.extend([0; 16]);
    fs::write(output, bytes).unwrap();
}
