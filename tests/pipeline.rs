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
    let mut b = vec![0; 192];
    b[..4].copy_from_slice(b"DDS ");
    for (i, v) in [
        (4, 124u32),
        (8, 0x100f),
        (12, 4),
        (16, 4),
        (20, 16),
        (28, 1),
        (76, 32),
        (80, 0x41),
        (88, 32),
        (92, 0xff0000),
        (96, 0xff00),
        (100, 0xff),
        (104, 0xff000000),
        (108, 0x1000),
    ] {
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
            before: 192,
            after: 196
        }
    ));
    assert!(matches!(outcomes[4].1, Outcome::Done { .. }));
    assert_eq!(fs::read(out.join("a_existing.dds")).unwrap(), b"keep me");
    assert!(!out.join("fail.dds").exists());
    assert!(!out.join("bad_output.dds").exists());
    assert_eq!(fs::read_dir(&out).unwrap().count(), 3);
    assert_eq!(fs::metadata(src.join("normal_n.dds")).unwrap().len(), 192);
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
#[test]
fn rejects_header_shaped_wrong_output() {
    let t = Temp::new();
    let src = t.0.join("src");
    let out = t.0.join("out");
    fs::create_dir(&src).unwrap();
    fixture(&src.join("header_only.dds"));
    let (files, _) = core::scan(&src).unwrap();
    let mut result = vec![];
    core::run(
        &src,
        &files,
        &settings(out.clone()),
        &AtomicBool::new(false),
        |ev| {
            if let Event::Finished(_, o) = ev {
                result.push(o)
            }
        },
    )
    .unwrap();
    assert!(
        matches!(result[0], Outcome::Failed(_)),
        "non-block-compressed data unexpectedly published: {:?}",
        result
    );
    assert!(!out.join("header_only.dds").exists());
}
#[test]
fn empty_cli_does_not_create_output_or_report_success() {
    let t = Temp::new();
    let src = t.0.join("src");
    let out = t.0.join("out");
    fs::create_dir(&src).unwrap();
    let result = std::process::Command::new(env!("CARGO_BIN_EXE_nvtt-cli"))
        .arg(&src)
        .arg(&out)
        .arg(env!("CARGO_BIN_EXE_mock-exporter"))
        .output()
        .unwrap();
    assert!(
        !result.status.success(),
        "CLI reported success with no textures"
    );
    assert!(!out.exists());
}

#[test]
fn cli_real_entrypoint_dry_run_and_mixed_results() {
    use std::process::Command;
    let t = Temp::new();
    let src = t.0.join("textures é & spaces");
    let out = t.0.join("out");
    fs::create_dir(&src).unwrap();
    for n in [
        "bad_output.dds",
        "header_only.dds",
        "missing.dds",
        "normal_n.dds",
        "race.dds",
        "roughness.dds",
        "truncated.dds",
        "wrong_format.dds",
        "z nice.dds",
    ] {
        fixture(&src.join(n));
    }
    let cli = env!("CARGO_BIN_EXE_nvtt-cli");
    let dry = Command::new(cli)
        .args([
            src.as_os_str(),
            out.as_os_str(),
            Path::new("not-installed").as_os_str(),
        ])
        .arg("--dry-run")
        .output()
        .unwrap();
    assert!(dry.status.success());
    assert!(!out.exists());
    let stdout = String::from_utf8_lossy(&dry.stdout);
    assert!(stdout.contains("bc5  normal_n.dds"));
    assert!(stdout.contains("bc4  roughness.dds"));
    let result = Command::new(cli)
        .arg(&src)
        .arg(&out)
        .arg(env!("CARGO_BIN_EXE_mock-exporter"))
        .output()
        .unwrap();
    assert!(!result.status.success());
    let stdout = String::from_utf8_lossy(&result.stdout);
    for f in [
        "bad_output.dds",
        "header_only.dds",
        "missing.dds",
        "truncated.dds",
        "wrong_format.dds",
    ] {
        assert!(!out.join(f).exists(), "{f} should not publish");
        assert!(stdout.contains(&format!("{f}: Failed")));
    }
    for f in ["normal_n.dds", "roughness.dds", "z nice.dds"] {
        assert!(out.join(f).is_file());
        assert!(stdout.contains(&format!("{f}: Done")));
    }
    assert_eq!(
        fs::read(out.join("race.dds")).unwrap(),
        b"concurrent output"
    );
    assert_eq!(fs::read_dir(&out).unwrap().count(), 4);
    assert_eq!(fs::read_dir(&src).unwrap().count(), 9);
    assert!(!fs::read_dir(&out).unwrap().any(|e| e
        .unwrap()
        .file_name()
        .to_string_lossy()
        .starts_with(".nvtt-stage")));
}
#[test]
fn changed_source_does_not_encode_stale_plan() {
    let t = Temp::new();
    let src = t.0.join("src");
    let out = t.0.join("out");
    fs::create_dir(&src).unwrap();
    fixture(&src.join("changed.dds"));
    fixture(&src.join("z.dds"));
    let (files, _) = core::scan(&src).unwrap();
    let mut bytes = fs::read(src.join("changed.dds")).unwrap();
    bytes.push(1);
    fs::write(src.join("changed.dds"), bytes).unwrap();
    let mut results = vec![];
    core::run(
        &src,
        &files,
        &settings(out.clone()),
        &AtomicBool::new(false),
        |ev| {
            if let Event::Finished(_, o) = ev {
                results.push(o)
            }
        },
    )
    .unwrap();
    assert!(matches!(results[0], Outcome::Failed(_)));
    assert!(matches!(results[1], Outcome::Done { .. }));
    assert!(!out.join("changed.dds").exists());
}
#[test]
fn pre_cancelled_job_does_not_create_output() {
    let t = Temp::new();
    let src = t.0.join("src");
    let out = t.0.join("out");
    fs::create_dir(&src).unwrap();
    fixture(&src.join("a.dds"));
    let (files, _) = core::scan(&src).unwrap();
    let mut events = vec![];
    core::run(
        &src,
        &files,
        &settings(out.clone()),
        &AtomicBool::new(true),
        |e| events.push(e),
    )
    .unwrap();
    assert!(!out.exists());
    assert!(matches!(events.as_slice(), [Event::Complete]));
}
#[cfg(unix)]
#[test]
fn symlink_destination_and_replaced_source_are_safe() {
    use std::os::unix::fs::symlink;
    let t = Temp::new();
    let src = t.0.join("src");
    let out = t.0.join("out");
    fs::create_dir(&src).unwrap();
    fs::create_dir(&out).unwrap();
    fixture(&src.join("a.dds"));
    fixture(&src.join("b.dds"));
    fixture(&src.join("c.dds"));
    let (files, _) = core::scan(&src).unwrap();
    symlink(&src, out.join("source-alias")).unwrap();
    assert!(core::validate(&src, &out.join("source-alias")).is_err());
    fs::remove_file(src.join("a.dds")).unwrap();
    symlink(src.join("b.dds"), src.join("a.dds")).unwrap();
    symlink(src.join("c.dds"), out.join("c.dds")).unwrap();
    let orig = fs::read(src.join("c.dds")).unwrap();
    let mut results = vec![];
    core::run(
        &src,
        &files,
        &settings(out.clone()),
        &AtomicBool::new(false),
        |ev| {
            if let Event::Finished(_, o) = ev {
                results.push(o)
            }
        },
    )
    .unwrap();
    assert!(matches!(results[0], Outcome::Failed(_)));
    assert!(matches!(results[1], Outcome::Done { .. }));
    assert!(matches!(results[2], Outcome::Skipped));
    assert_eq!(orig, fs::read(src.join("c.dds")).unwrap());
}
