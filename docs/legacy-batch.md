# EasyNvidiaTT

A lightweight Windows utility for batch-compressing DDS textures with NVIDIA Texture Tools Exporter. It selects a compression format by filename, keeps originals separate from outputs, and shows a summary of what happened.

## Requirements

- Windows with Windows PowerShell 5.1
- [NVIDIA Texture Tools Exporter](https://developer.nvidia.com/texture-tools-exporter), including its standalone **nvtt_export.exe** (not needed for dry runs)

Keep **batch_compression.bat** and **Compress-Textures.ps1** together. No administrator access or system-wide PowerShell policy changes are required by the utility. If your environment blocks script execution, review the script and follow your local execution policy instead of lowering it system-wide.

## Quick start

From a Command Prompt in the downloaded repository, preview the selected formats before compressing:

```bat
batch_compression.bat -InputDirectory "C:\textures" -OutputDirectory "C:\compressed" -DryRun
```

Dry runs do not call NVTT, create the destination directory, or write textures. When ready, remove **-DryRun** and, if NVTT is not on PATH or next to the scripts, supply its installed path:

```bat
batch_compression.bat -InputDirectory "C:\textures" -OutputDirectory "C:\compressed" -ExporterPath "C:\Program Files\NVIDIA Corporation\NVIDIA Texture Tools\nvtt_export.exe"
```

The exporter path above is an example; use your installed location. In PowerShell, prefix the batch file with `.\`. Run **batch_compression.bat -Help** to see command usage.

Only DDS files directly inside the input directory are processed (not subdirectories). Choose a separate output directory. Output filenames are retained; existing destination files are skipped, not overwritten. New exports are staged in a temporary DDS file and moved to the final name only when the exporter returns success and its DDS header, requested block format and declared mip payload are structurally valid.

## Compression decisions

The original filename-based rules remain unchanged. Matching is case-insensitive, and rules listed later override earlier rules.

| Rule | Example file | Output |
|---|---|---|
| Default | material_color.dds | BC7 |
| Normal or bump | rock_normal.dds | BC5 |
| Roughness, metalness, AO or other grayscale naming | rock_roughness.dds | BC4 |
| UI or crosshair (last override) | hud_icon_normal.dds | BC7 |

These are literal substring heuristics, not image analysis. Some broad tokens may match unrelated filenames, and normal maps can need different channel layouts. Review the dry run and use NVTT directly for exceptions. Results depend on source texture, settings, and exporter version.

The old defaults (normal quality, mipmap generation, box mip filter, zcmp setting, and serialized-effects options) are retained. The exporter flag set may be version-dependent: check **nvtt_export.exe --help** if your installed version rejects a flag.

## Status and verification

- **PLAN:** would be compressed with the listed format.
- **PROCESS:** actual export attempted.
- **SKIP:** destination already exists.
- **FAILED:** export or final file move did not succeed. Remaining files continue; the summary counts failures, and the script returns a nonzero exit code.

Exit status **0** means the run completed without detected errors, including intentionally skipped files. Exit **1** means an error occurred; exit **2** means required arguments are missing.

First test with copies of a few representative textures in a disposable folder; inspect the resulting DDS files in the exporter or target application. A structurally valid DDS output does not guarantee visually correct channels or compression quality. The utility does not overwrite your source files or validate rendered textures.

A no-dependency Windows smoke test can be run with **powershell.exe -NoProfile -File .\tests\Test-DryRun.ps1** (it requires PowerShell, not NVTT).
