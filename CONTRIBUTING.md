# Contributing to Atomic

Bug reports, documentation fixes, shader presets, and small, focused pull requests are welcome.

## Prerequisites

- A recent stable Rust (we build with 1.99)
- macOS (Apple Silicon / Metal) or Windows 10/11 (DX12 / Vulkan)
- Optional: `ffmpeg` on `PATH` for MP4, GIF, WebM, and ProRes 4444 MOV export tests

Atomic builds offline from the repository (`deps/rune` and `assets/fonts` are vendored).

## Build and test

```bash
cargo test
cargo build --release
./target/release/atomic --mcp /tmp/atomic-smoke
```

On Windows PowerShell:

```powershell
cargo test
cargo build --release
.\target\release\atomic.exe --mcp "$env:TEMP\atomic-smoke"
```

## Guidelines

- **Zero compiler warnings** in `atomic` across both `cargo test` and `cargo build --release`.
- **Plain-file contract:** Keep `atomic.json`, `style.json`, and `flow.json` additive and human-readable. Never silently drop unknown fields on save.
- **No external runtime bloat:** Keep core lint, rendering, and MCP operations deterministic and fast without adding unnecessary crates or network requirements.
- **No personal data or secrets in git:** Test fixtures must use synthetic names, paths, and sample copy.
- **Tests for behavior:** Add or update unit tests alongside every fix or new MCP operation.
- **Scope:** Keep changes focused on one problem per pull request.
