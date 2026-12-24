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
    if name.contains("missing") {
        return;
    }
    if name.contains("header_only") {
        let mut bytes = fs::read(&source).unwrap();
        bytes.extend([0; 16]);
        fs::write(&output, bytes).unwrap();
        return;
    }
    let source_bytes = fs::read(&source).unwrap();
    let w = u32::from_le_bytes(source_bytes[16..20].try_into().unwrap());
    let h = u32::from_le_bytes(source_bytes[12..16].try_into().unwrap());
    let requested = a[4].to_str().unwrap();
    let (mut dxgi, block_size) = match requested {
        "bc4" => (80u32, 8),
        "bc5" => (83, 16),
        "bc7" => (98, 16),
        _ => panic!("unexpected format"),
    };
    if name.contains("wrong_format") {
        dxgi = 71;
    }
    let mips = if a.iter().any(|a| a == "--mips") {
        32 - w.max(h).leading_zeros()
    } else {
        1
    };
    let mut bytes = vec![0; 148];
    bytes[..4].copy_from_slice(b"DDS ");
    for (i, v) in [
        (4, 124),
        (8, 0x81007),
        (12, h),
        (16, w),
        (28, mips),
        (76, 32),
        (80, 4),
        (108, 0x1000),
        (128, dxgi),
        (132, 3),
        (140, 1),
    ] {
        bytes[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    bytes[84..88].copy_from_slice(b"DX10");
    for mip in 0..mips {
        for _ in 0..(w >> mip).max(1).div_ceil(4) * (h >> mip).max(1).div_ceil(4) {
            let mut block = vec![0; block_size];
            if requested == "bc7" {
                block[0] = 0x40;
            }
            bytes.extend(block);
        }
    }
    if name.contains("truncated") {
        bytes.pop();
    }
    if name.contains("race") {
        let dest = output
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join(source.file_name().unwrap());
        fs::write(dest, b"concurrent output").unwrap();
    }
    fs::write(output, bytes).unwrap();
}
