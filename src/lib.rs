//! Safe, independent DDS batch pipeline. The actual encoding is performed by nvtt_export.
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Bc7,
    Bc5,
    Bc4,
}
impl Format {
    pub const ALL: [Format; 3] = [Self::Bc7, Self::Bc5, Self::Bc4];
    pub fn arg(self) -> &'static str {
        match self {
            Self::Bc7 => "bc7",
            Self::Bc5 => "bc5",
            Self::Bc4 => "bc4",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Bc7 => "BC7 / Color",
            Self::Bc5 => "BC5 / Normal",
            Self::Bc4 => "BC4 / Scalar",
        }
    }
}
// Preserve the legacy substring rules and priority; explicit per-file correction is recommended.
pub fn classify(name: &str) -> Format {
    let n = name.to_ascii_lowercase();
    let any = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
    if any(&["ui", "hud", "crosshair", "reticle", "dot", "sight", "icon"]) {
        Format::Bc7
    } else if any(&[
        "rough",
        "roughness",
        "r_",
        "metal",
        "metalness",
        "m_",
        "ao",
        "a_",
    ]) {
        Format::Bc4
    } else if any(&["_n", "_nm", "_normal", "bump", "normal", "norm", "nrm"]) {
        Format::Bc5
    } else {
        Format::Bc7
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DdsInfo {
    pub width: u32,
    pub height: u32,
    pub mips: u32,
}
pub fn dds_info(path: &Path) -> io::Result<DdsInfo> {
    let mut b = [0; 128];
    fs::File::open(path)?.read_exact(&mut b)?;
    let v = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    if &b[..4] != b"DDS " || v(4) != 124 || v(76) != 32 || v(12) == 0 || v(16) == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid DDS header",
        ));
    }
    Ok(DdsInfo {
        width: v(16),
        height: v(12),
        mips: v(28).max(1),
    })
}
/// Verify the requested block-compressed format and complete declared mip payload
/// before publishing an exporter result. This checks structure, not image quality.
/// Layout / format IDs: Microsoft DDS_HEADER_DXT10 and DXGI_FORMAT documentation.
fn validate_encoded(path: &Path, expected: Format) -> io::Result<()> {
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    let mut b = [0u8; 148];
    file.read_exact(&mut b[..128])?;
    if &b[..4] != b"DDS " {
        return Err(err("Output is not DDS"));
    }
    let v = |b: &[u8], i: usize| u32::from_le_bytes(b[i..i + 4].try_into().unwrap());
    if v(&b, 4) != 124 || v(&b, 76) != 32 || v(&b, 80) & 4 == 0 {
        return Err(err("Output is not a block-compressed DDS"));
    }
    let (w, h) = (v(&b, 16), v(&b, 12));
    let mut depth = v(&b, 24).max(1);
    let caps2 = v(&b, 112);
    let mut layers = 1u64;
    let mut header_len = 128u64;
    let format = match &b[84..88] {
        b"DX10" => {
            file.read_exact(&mut b[128..])?;
            header_len = 148;
            let (dimension, misc, array) = (v(&b, 132), v(&b, 136), v(&b, 140));
            if array == 0 {
                return Err(err("DDS array size is zero"));
            }
            layers = u64::from(array);
            match dimension {
                2 if h == 1 && depth == 1 && misc & 4 == 0 => (),
                3 if depth == 1 => {
                    if misc & 4 != 0 {
                        if w != h {
                            return Err(err("DDS cubemap faces must be square"));
                        }
                        layers *= 6;
                    }
                }
                4 if array == 1 && misc & 4 == 0 => (),
                _ => return Err(err("Invalid DDS resource dimensions")),
            }
            match v(&b, 128) {
                79..=81 => Format::Bc4,
                82..=84 => Format::Bc5,
                97..=99 => Format::Bc7,
                _ => return Err(err("Unexpected DXGI output format")),
            }
        }
        code => {
            if caps2 & 0x200 != 0 {
                if w != h || caps2 & 0x200000 != 0 {
                    return Err(err("Invalid legacy DDS cubemap topology"));
                }
                layers = u64::from((caps2 & 0xfc00).count_ones());
                if layers == 0 {
                    return Err(err("DDS cubemap has no faces"));
                }
            }
            if caps2 & 0x200000 == 0 {
                depth = 1;
            }
            match code {
                b"ATI1" | b"BC4U" | b"BC4S" => Format::Bc4,
                b"ATI2" | b"BC5U" | b"BC5S" => Format::Bc5,
                _ => return Err(err("Unexpected legacy DDS output format")),
            }
        }
    };
    if format != expected {
        return Err(err(format!(
            "Exporter produced {} instead of {}",
            format.arg(),
            expected.arg()
        )));
    }
    if w == 0 || h == 0 {
        return Err(err("Invalid output dimensions"));
    }
    let mips = v(&b, 28).max(1);
    let max_mips = 32 - w.max(h).max(depth).leading_zeros();
    if mips > max_mips {
        return Err(err("Output declares too many mip levels"));
    }
    let block = if format == Format::Bc4 { 8u128 } else { 16u128 };
    let mut required = u128::from(header_len);
    for mip in 0..mips {
        let mw = u128::from((w >> mip).max(1));
        let mh = u128::from((h >> mip).max(1));
        let md = u128::from((depth >> mip).max(1));
        required += mw.div_ceil(4) * mh.div_ceil(4) * md * block * u128::from(layers);
    }
    if u128::from(len) < required {
        return Err(err(format!(
            "Truncated DDS output: {len} bytes, need at least {required}"
        )));
    }
    Ok(())
}
#[derive(Clone, Debug)]
pub struct Texture {
    pub path: PathBuf,
    pub bytes: u64,
    pub info: DdsInfo,
    pub format: Format,
}
impl Texture {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
}
pub fn scan(dir: &Path) -> io::Result<(Vec<Texture>, Vec<String>)> {
    let mut files = Vec::new();
    let mut warnings = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let p = entry.path();
        if !entry.file_type()?.is_file()
            || !p
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|s| s.eq_ignore_ascii_case("dds"))
        {
            continue;
        }
        match dds_info(&p) {
            Ok(info) => files.push(Texture {
                bytes: entry.metadata()?.len(),
                format: classify(&entry.file_name().to_string_lossy()),
                path: p,
                info,
            }),
            Err(e) => warnings.push(format!("{}: {e}", p.display())),
        }
    }
    files.sort_by_key(|t| t.name().to_ascii_lowercase());
    Ok((files, warnings))
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Quality {
    Fastest,
    #[default]
    Normal,
    Production,
    Highest,
}
impl Quality {
    pub const ALL: [Quality; 4] = [Self::Fastest, Self::Normal, Self::Production, Self::Highest];
    pub fn arg(self) -> &'static str {
        match self {
            Self::Fastest => "fastest",
            Self::Normal => "normal",
            Self::Production => "production",
            Self::Highest => "highest",
        }
    }
}
#[derive(Clone, Debug)]
pub struct Settings {
    pub exporter: PathBuf,
    pub output: PathBuf,
    pub quality: Quality,
    pub mipmaps: bool,
    pub legacy_effects: bool,
}
pub fn exporter_args(src: &Path, dst: &Path, format: Format, settings: &Settings) -> Vec<OsString> {
    let mut a = vec![
        src.as_os_str().into(),
        "--output".into(),
        dst.as_os_str().into(),
        "--format".into(),
        format.arg().into(),
        "--quality".into(),
        settings.quality.arg().into(),
    ];
    if settings.mipmaps {
        a.extend(["--mips", "--mip-filter", "box"].map(OsString::from));
    } else {
        a.push("--no-mips".into());
    }
    if settings.legacy_effects {
        a.extend(
            [
                "--zcmp",
                "22",
                "--serialized-effects-v1",
                "1 22 0 50 1 1 1 0 2 0.5 0.5 0 1 1 0 1",
            ]
            .map(OsString::from),
        );
    }
    a
}
fn err(s: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, s.into())
}
pub fn validate(input: &Path, output: &Path) -> io::Result<()> {
    let input = input.canonicalize()?;
    if !input.is_dir() {
        return Err(err("Input must be a directory"));
    }
    if output.as_os_str().is_empty() {
        return Err(err("Select an output folder"));
    }
    let output = if output.exists() {
        output.canonicalize()?
    } else {
        // Resolve existing ancestors before creating anything; reject parent traversal in missing paths.
        let mut current = output;
        let mut tail = Vec::new();
        while !current.exists() {
            let name = current
                .file_name()
                .ok_or_else(|| err("Invalid output folder"))?;
            tail.push(name.to_os_string());
            current = current
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."));
        }
        let mut p = current.canonicalize()?;
        for component in tail.iter().rev() {
            p.push(component);
        }
        p
    };
    if input == output {
        return Err(err("Input and output must be different folders"));
    }
    if output.exists() && !output.is_dir() {
        return Err(err("Output must be a directory"));
    }
    Ok(())
}
#[derive(Clone, Debug)]
pub enum Outcome {
    Done { before: u64, after: u64 },
    Skipped,
    Failed(String),
    Cancelled,
}
#[derive(Clone, Debug)]
pub enum Event {
    Started(usize),
    Finished(usize, Outcome),
    Complete,
}
static COUNTER: AtomicU64 = AtomicU64::new(0);
struct Stage(PathBuf);
impl Stage {
    fn new(dir: &Path) -> io::Result<Self> {
        for _ in 0..100 {
            let p = dir.join(format!(
                ".nvtt-stage-{}-{}",
                std::process::id(),
                COUNTER.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&p) {
                Ok(()) => return Ok(Self(p)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(err("Could not allocate staging directory"))
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn encode_one(t: &Texture, s: &Settings, cancel: &AtomicBool) -> Outcome {
    let work = || -> io::Result<Outcome> {
        let dest = s.output.join(
            t.path
                .file_name()
                .ok_or_else(|| err("Invalid texture filename"))?,
        );
        match fs::symlink_metadata(&dest) {
            Ok(_) => return Ok(Outcome::Skipped),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (),
            Err(e) => return Err(e),
        }
        let stage = Stage::new(&s.output)?;
        let tmp = stage.0.join("encoded.dds");
        let log = stage.0.join("exporter.log");
        let stderr = fs::File::create(&log)?;
        let mut command = Command::new(&s.exporter);
        command
            .args(exporter_args(&t.path, &tmp, t.format, s))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(stderr));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let mut child = command.spawn()?;
        let started = Instant::now();
        let status = loop {
            if cancel.load(Ordering::Relaxed) || started.elapsed() > Duration::from_secs(600) {
                let _ = child.kill();
                let _ = child.wait();
                return if cancel.load(Ordering::Relaxed) {
                    Ok(Outcome::Cancelled)
                } else {
                    Err(err("Exporter timed out after 10 minutes"))
                };
            }
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => std::thread::sleep(Duration::from_millis(80)),
                Err(e) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(e);
                }
            }
        };
        if !status.success() {
            let mut bytes = Vec::new();
            fs::File::open(&log)?.take(2048).read_to_end(&mut bytes)?;
            return Err(err(format!(
                "Exporter exited {status}: {}",
                String::from_utf8_lossy(&bytes).trim()
            )));
        }
        let meta = fs::symlink_metadata(&tmp)?;
        if !meta.is_file() || meta.len() <= 128 {
            return Err(err("Exporter did not create a valid DDS file"));
        }
        validate_encoded(&tmp, t.format)?;
        if cancel.load(Ordering::Relaxed) {
            return Ok(Outcome::Cancelled);
        }
        // Atomic no-overwrite publication; fail closed on filesystems without hard-link support.
        match fs::hard_link(&tmp, &dest) {
            Ok(()) => Ok(Outcome::Done {
                before: t.bytes,
                after: meta.len(),
            }),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(Outcome::Skipped),
            Err(e) => Err(err(format!(
                "Could not safely publish output (output filesystem must support hard links): {e}"
            ))),
        }
    };
    work().unwrap_or_else(|e| Outcome::Failed(e.to_string()))
}
pub fn run(
    input: &Path,
    textures: &[Texture],
    s: &Settings,
    cancel: &AtomicBool,
    mut event: impl FnMut(Event),
) -> io::Result<()> {
    validate(input, &s.output)?;
    if textures.is_empty() {
        return Err(err("No valid DDS textures to encode"));
    }
    if cancel.load(Ordering::Relaxed) {
        event(Event::Complete);
        return Ok(());
    }
    if !s.exporter.is_file() {
        return Err(err("Select an installed nvtt_export executable"));
    }
    // Canonicalize before processing, including an explicit second safety check after creation.
    fs::create_dir_all(&s.output)?;
    validate(input, &s.output)?;
    let mut settings = s.clone();
    settings.output = settings.output.canonicalize()?;
    settings.exporter = settings.exporter.canonicalize()?;
    let input = input.canonicalize()?;
    for (i, t) in textures.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        event(Event::Started(i));
        let outcome = match t.path.canonicalize() {
            Ok(path)
                if path.parent() == Some(input.as_path())
                    && path.file_name() == t.path.file_name()
                    && fs::symlink_metadata(&t.path)
                        .is_ok_and(|m| m.is_file() && m.len() == t.bytes)
                    && dds_info(&path).is_ok_and(|info| info == t.info) =>
            {
                let mut t = t.clone();
                t.path = path;
                encode_one(&t, &settings, cancel)
            }
            _ => Outcome::Failed(
                "Texture removed, replaced or changed; rescan the source folder".into(),
            ),
        };
        event(Event::Finished(i, outcome));
    }
    event(Event::Complete);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn tmp() -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "nvtt-test-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&p).unwrap();
        p
    }
    fn fixture(p: &Path) {
        let mut b = vec![0; 144];
        b[..4].copy_from_slice(b"DDS ");
        for (i, v) in [(4, 124u32), (12, 4), (16, 4), (28, 1), (76, 32)] {
            b[i..i + 4].copy_from_slice(&v.to_le_bytes());
        }
        fs::write(p, b).unwrap();
    }
    #[test]
    fn rules() {
        assert_eq!(classify("wall.dds"), Format::Bc7);
        assert_eq!(classify("WALL_N.DDS"), Format::Bc5);
        assert_eq!(classify("wall_normal_rough.dds"), Format::Bc4);
        assert_eq!(classify("HUD_rough.dds"), Format::Bc7);
    }
    #[test]
    fn scan_and_guard() {
        let p = tmp();
        fixture(&p.join("wood.DDS"));
        fs::write(p.join("bad.dds"), "bad").unwrap();
        fs::write(p.join("ignore.png"), "bad").unwrap();
        let (t, w) = scan(&p).unwrap();
        assert_eq!(t.len(), 1);
        assert_eq!(w.len(), 1);
        assert_eq!(t[0].info.width, 4);
        assert!(validate(&p, &p.join(".")).is_err());
        assert!(validate(&p, &p.join("new")).is_ok());
        fs::remove_dir_all(p).unwrap();
    }
    #[test]
    fn args_legacy() {
        let s = Settings {
            exporter: "nvtt_export.exe".into(),
            output: "out".into(),
            quality: Quality::Normal,
            mipmaps: true,
            legacy_effects: true,
        };
        let a = exporter_args(Path::new("x y.dds"), Path::new("out.dds"), Format::Bc5, &s);
        assert_eq!(
            a,
            [
                "x y.dds",
                "--output",
                "out.dds",
                "--format",
                "bc5",
                "--quality",
                "normal",
                "--mips",
                "--mip-filter",
                "box",
                "--zcmp",
                "22",
                "--serialized-effects-v1",
                "1 22 0 50 1 1 1 0 2 0.5 0.5 0 1 1 0 1"
            ]
            .map(OsString::from)
        );
    }
    #[test]
    fn disabled_generation_and_effects_are_explicit() {
        let s = Settings {
            exporter: "nvtt_export.exe".into(),
            output: "out".into(),
            quality: Quality::Highest,
            mipmaps: false,
            legacy_effects: false,
        };
        assert_eq!(
            exporter_args(Path::new("x.dds"), Path::new("out.dds"), Format::Bc7, &s),
            [
                "x.dds",
                "--output",
                "out.dds",
                "--format",
                "bc7",
                "--quality",
                "highest",
                "--no-mips"
            ]
            .map(OsString::from)
        );
    }
    #[test]
    fn block_payload_validation_handles_odd_mips_and_cube_arrays() {
        let p = tmp();
        let path = p.join("odd.dds");
        let fixture =
            |dxgi: u32, w: u32, h: u32, mips: u32, array: u32, cube: bool, payload: usize| {
                let mut b = vec![0; 148 + payload];
                b[..4].copy_from_slice(b"DDS ");
                b[84..88].copy_from_slice(b"DX10");
                for (i, v) in [
                    (4, 124),
                    (12, h),
                    (16, w),
                    (28, mips),
                    (76, 32),
                    (80, 4),
                    (128, dxgi),
                    (132, 3),
                    (136, if cube { 4 } else { 0 }),
                    (140, array),
                ] {
                    b[i..i + 4].copy_from_slice(&v.to_le_bytes());
                }
                fs::write(&path, b).unwrap();
            };
        // 7x5 BC4 has four blocks on mip 0, and one on each of mips 1 and 2.
        fixture(80, 7, 5, 3, 1, false, 48);
        assert!(validate_encoded(&path, Format::Bc4).is_ok());
        fixture(80, 7, 5, 3, 1, false, 47);
        assert!(validate_encoded(&path, Format::Bc4).is_err());
        fixture(83, 7, 5, 3, 1, false, 96);
        assert!(validate_encoded(&path, Format::Bc5).is_ok());
        fixture(98, 7, 5, 3, 1, false, 96);
        assert!(validate_encoded(&path, Format::Bc7).is_ok());
        assert!(validate_encoded(&path, Format::Bc5).is_err());
        fixture(98, 4, 4, 1, 2, true, 192);
        assert!(validate_encoded(&path, Format::Bc7).is_ok());
        fixture(98, 4, 4, 1, 2, true, 191);
        assert!(validate_encoded(&path, Format::Bc7).is_err());
        fixture(98, 4, 8, 1, 1, true, 192);
        assert!(validate_encoded(&path, Format::Bc7).is_err());
        fixture(98, 4, 4, 32, 1, false, 64);
        assert!(validate_encoded(&path, Format::Bc7).is_err());
        fixture(98, u32::MAX, u32::MAX, 32, u32::MAX, true, 16);
        assert!(validate_encoded(&path, Format::Bc7).is_err());
        // Common legacy ATI2 normal-map header.
        let mut b = vec![0; 144];
        b[..4].copy_from_slice(b"DDS ");
        b[84..88].copy_from_slice(b"ATI2");
        for (i, v) in [(4, 124u32), (12, 4), (16, 4), (28, 1), (76, 32), (80, 4)] {
            b[i..i + 4].copy_from_slice(&v.to_le_bytes());
        }
        fs::write(&path, b).unwrap();
        assert!(validate_encoded(&path, Format::Bc5).is_ok());
        fs::remove_dir_all(p).unwrap();
    }
    #[test]
    fn staging_is_unique_and_clean() {
        let p = tmp();
        let a = Stage::new(&p).unwrap();
        let b = Stage::new(&p).unwrap();
        assert_ne!(a.0, b.0);
        let path = a.0.clone();
        drop(a);
        assert!(!path.exists());
        drop(b);
        fs::remove_dir_all(p).unwrap();
    }
}
