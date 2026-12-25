# Developer validation

Run local commands from the repository root.

## Verify

```bash
cargo test --locked --no-default-features --features test-support
cargo test --locked --all-features
python3 scripts/demo_assets.py demo-textures
cargo run --locked -- --demo demo-textures
```

The demo uses generated DDS files and disables encoding; it is not a benchmark. Windows/Linux CI runs on pull requests and pushes to main. It also verifies the packaged Windows x64 CLI on generated DDS inputs using a no-write dry run. Regression tests cover original flag ordering, format precedence, literal path handling, stale plans, CLI dry runs and empty inputs, no overwrite including concurrent output creation, successful staging, truncated/wrong-format/missing outputs, continued processing, cancellation and cleanup. The mock emits synthetic structurally valid DDS blocks and does **not** encode the source. The validation checks declared mip payloads and block formats, not the full requested mip chain, exact image dimensions after effects, or visual quality. Real NVIDIA/GPU compatibility and resulting visual quality require hardware validation. Preview limits: ordinary single-layer 2D DDS only, up to 4096 × 4096 and 64 MiB per file. Cubemaps, arrays and volume previews are rejected.
