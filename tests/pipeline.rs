#![cfg(feature = "test-support")]
use easy_nvtt::{self as core, Event, Outcome, Quality, Settings};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(format!(
            "easy-nvtt-integration-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&p).unwrap();
        Self(p)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn fixture(p: &Path) {
    let mut b = vec![0; 144];
    b[..4].copy_from_slice(b"DDS ");
    for (i, v) in [(4, 124u32), (12, 4), (16, 4), (28, 1), (76, 32)] {
        b[i..i + 4].copy_from_slice(&v.to_le_bytes());
    }
    fs::write(p, b).unwrap();
}
fn settings(output: PathBuf) -> Settings {
    Settings {
        exporter: env!("CARGO_BIN_EXE_mock-exporter").into(),
        output,
        quality: Quality::Normal,
        mipmaps: true,
        legacy_effects: true,
    }
}
#[test]
fn process_and_fail_safely() {
    let t = Temp::new();
    let src = t.0.join("textures with spaces");
    let out = t.0.join("output with spaces");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&out).unwrap();
    for n in [
        "a_existing.dds",
        "bad_output.dds",
        "fail.dds",
        "normal_n.dds",
        "z color.dds",
    ] {
        fixture(&src.join(n));
    }
    fs::write(out.join("a_existing.dds"), "keep me").unwrap();
    let (files, w) = core::scan(&src).unwrap();
    assert!(w.is_empty());
    let mut outcomes = vec![];
    core::run(
        &src,
        &files,
        &settings(out.clone()),
        &AtomicBool::new(false),
        |ev| {
            if let Event::Finished(i, res) = ev {
                outcomes.push((i, res));
            }
        },
    )
    .unwrap();
    assert_eq!(outcomes.len(), 5);
    assert!(matches!(outcomes[0].1, Outcome::Skipped));
    assert!(matches!(outcomes[1].1, Outcome::Failed(_)));
    assert!(matches!(outcomes[2].1, Outcome::Failed(_)));
    assert!(matches!(
        outcomes[3].1,
        Outcome::Done {
            before: 144,
            after: 160
        }
    ));
    assert!(matches!(outcomes[4].1, Outcome::Done { .. }));
    assert_eq!(fs::read(out.join("a_existing.dds")).unwrap(), b"keep me");
    assert!(!out.join("fail.dds").exists());
    assert!(!out.join("bad_output.dds").exists());
    assert_eq!(fs::read_dir(&out).unwrap().count(), 3);
    assert_eq!(fs::metadata(src.join("normal_n.dds")).unwrap().len(), 144);
}
#[test]
fn cancel_during_encoding() {
    let t = Temp::new();
    let src = t.0.join("src");
    let out = t.0.join("out");
    fs::create_dir(&src).unwrap();
    fixture(&src.join("slow.dds"));
    fixture(&src.join("z.dds"));
    let (files, _) = core::scan(&src).unwrap();
    let cancel = Arc::new(AtomicBool::new(false));
    let c = cancel.clone();
    let mut result = vec![];
    core::run(
        &src,
        &files,
        &settings(out.clone()),
        &cancel,
        |ev| match ev {
            Event::Started(0) => {
                let c = c.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(500));
                    c.store(true, Ordering::Relaxed);
                });
            }
            Event::Finished(_, o) => result.push(o),
            _ => {}
        },
    )
    .unwrap();
    assert_eq!(result.len(), 1);
    assert!(matches!(result[0], Outcome::Cancelled));
    assert_eq!(fs::read_dir(&out).unwrap().count(), 0);
}
