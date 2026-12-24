<p align="center"><img src="assets/studio-hero.svg" alt="Texture Studio — Native Rust DDS batch pipeline" width="100%"></p>

# EasyNVTT · Texture Studio

**Turn a folder of DDS textures into an organized compression queue.** A native Rust desktop companion to NVIDIA Texture Tools Exporter, with automatic format suggestions, an inspector, progress, and protected output. No editing scripts or quoting dozens of paths.

[![Rust](https://img.shields.io/badge/Rust-native-97f13d?style=flat-square&logo=rust&labelColor=121a25)](https://www.rust-lang.org/)
[![Platform](https://img.shields.io/badge/Windows-primary-5acbf6?style=flat-square&logo=windows&labelColor=121a25)](#quick-start)
[![CI](https://github.com/DanielP33/EasyNVidiaTT/actions/workflows/rust-studio.yml/badge.svg?branch=main)](https://github.com/DanielP33/EasyNVidiaTT/actions/workflows/rust-studio.yml)

> **Development preview.** Native Rust workflow powered by NVIDIA Texture Tools Exporter. Windows/Linux CI validates the application and packaged CLI; GPU compatibility and compression quality depend on the installed exporter and require hardware testing.

<p align="center"><img src="assets/studio-demo.png" alt="Texture Studio with a five-texture synthetic DDS queue and decoded brick preview" width="100%"></p>

*Native egui interface with a generated DDS demo queue and decoded texture preview.*

## What makes it different

| Studio | What it does |
|---|---|
| **Smart queue** | Drop or browse a folder, inspect DDS dimensions and mip counts, filter filenames, choose BC7, BC5 or BC4 per texture. |
| **Texture inspector** | View decoded original and successfully exported top-level images for supported 2D DDS formats. |
| **Live progress** | See per-file status, completed/skipped/failed counts and actual disk-size change. |
| **Safe by design** | No overwrite, separate destination, temporary staging, DDS format and mip-payload validation, cancellation and timeouts. |
| **Native desktop + CLI** | GUI for artists; a no-GUI CLI and dry run for automated workflows. |

## Quick start

1. Install the official [NVIDIA Texture Tools Exporter](https://developer.nvidia.com/texture-tools-exporter) separately.
2. Download the Windows x64 development preview from [GitHub Releases](https://github.com/DanielP33/EasyNVidiaTT/releases). If a preview is not published yet, open the latest successful [Rust Texture Studio main-branch workflow](https://github.com/DanielP33/EasyNVidiaTT/actions/workflows/rust-studio.yml?query=branch%3Amain) and download the **EasyNVTT-Windows-preview** artifact (GitHub sign-in may be required), or build locally with stable Rust. The workflow artifact contains a ZIP plus its SHA-256 sidecar; extract the outer artifact first. Compare the inner ZIP's hash against the sidecar using `Get-FileHash -Algorithm SHA256 .\EasyNVTT-v0.2.0-preview.1-windows-x64.zip` in PowerShell, then extract the ZIP. This preview is unsigned.
3. Launch `easy-nvtt.exe`. Select the source DDS folder, a separate output directory on a filesystem that supports hard links (e.g. NTFS), and the installed `nvtt_export.exe`.
4. Review the suggested formats, adjust quality/mipmaps/effects if desired, then select **Start compression**. First use disposable copies of a few representative textures.

```powershell
cargo build --locked --release --bins
.\target\release\easy-nvtt.exe
```

CLI (no graphics dependency needed):

```powershell
cargo run --locked --no-default-features --bin nvtt-cli -- "C:\textures" "C:\compressed" "C:\path\nvtt_export.exe" --dry-run
```

Remove `--dry-run` only when ready to create outputs; the CLI uses the original normal-quality, mipmap and serialized-effects options. The desktop defaults to neutral effects and offers a legacy-effects toggle.

## Classification

| Priority (highest first) | Format | Example |
|---|---|---|
| UI / reticle / icon | **BC7** | `hud_icon_normal.dds` |
| Roughness / metalness / AO | **BC4** | `stone_roughness.dds` |
| Normal / bump | **BC5** | `stone_normal.dds` |
| Default color | **BC7** | `stone_color.dds` |

Format suggestions use editable filename-based rules. Packed maps and alpha-channel textures can be adjusted individually. The app does not recurse into subfolders. Output stats describe on-disk file sizes, not GPU memory or objective visual quality.

## Architecture

```mermaid
flowchart LR
  A["DDS folder"] --> B["Scan + inspect"]
  B --> C["Editable queue"]
  C --> D["Rust worker"]
  D --> E["nvtt_export"]
  E --> F["Private staging"]
  F --> G["Validate format + payload"]
  G --> H["Publish without overwrite"]
  H --> I["Preview + size delta"]
```

The desktop uses egui/eframe, previews use image_dds (decode only), and the batch engine is independent of the UI. Native exporter execution passes literal arguments without shell interpolation. Any previously existing destination is left untouched. Output publication uses a hard link on the same filesystem; unsupported filesystems fail safely rather than risk overwriting. On cancellation, completed files remain, and the active temporary output is removed.

## Verify

```bash
cargo test --locked --no-default-features --features test-support
cargo test --locked --all-features
python3 scripts/demo_assets.py demo-textures
cargo run --locked -- --demo demo-textures
```

The demo uses generated DDS files and disables encoding; it is not a benchmark. Windows/Linux CI runs on pull requests and pushes to main. It also verifies the packaged Windows x64 CLI on generated DDS inputs using a no-write dry run. Regression tests cover original flag ordering, format precedence, literal path handling, stale plans, CLI dry runs and empty inputs, no overwrite including concurrent output creation, successful staging, truncated/wrong-format/missing outputs, continued processing, cancellation and cleanup. The mock emits synthetic structurally valid DDS blocks and does **not** encode the source. The validation checks declared mip payloads and block formats, not the full requested mip chain, exact image dimensions after effects, or visual quality. Real NVIDIA/GPU compatibility and resulting visual quality require hardware validation. Preview limits: ordinary single-layer 2D DDS only, up to 4096 × 4096 and 64 MiB per file. Cubemaps, arrays and volume previews are rejected.

The [legacy batch version](docs/legacy-batch.md) remains available in the repository. NVIDIA Texture Tools is not bundled or redistributed. EasyNVTT is an independent companion utility, not an official NVIDIA product.
