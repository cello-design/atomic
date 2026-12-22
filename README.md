# Atomic

**A native design app for humans and agents, built in Rust.**

You and your AI agents work on the same canvas, in the same files. Atomic runs on your own GPU, on Mac and Windows, with no account and no browser. It works offline.

[Download](https://atomic.cello.design) · [Manual](docs/manual/index.md) · [Agent reference](docs/agent/mcp-reference.md) · MIT license

## What it does

- **Design.** Frames, vectors, text, images, Auto Layout and components with typed props and slots.
- **Keep a design system.** Color, type, spacing and motion tokens live in `style.json`, with contrast checks as you work.
- **Use shaders.** Pick a built-in GPU finish or write your own in WGSL.
- **Connect flows.** Link screens, play them in the app, or export a clickable HTML prototype.
- **Animate.** Move between two frames and export MP4, MOV, GIF or WebM. MOV and WebM can keep a transparent background. Video needs [FFmpeg](https://ffmpeg.org).
- **Export code.** React, SwiftUI, HTML and Svelte, plus SVG, PNG, WebP, PDF and design tokens. Shader layers export as still pictures.
- **Catch lazy design.** Choose the fonts and phrases to avoid. Atomic flags them when you or an agent use them.

Every project is a plain folder you can read, copy and put in git. Undo works across your edits and your agents' edits.

## Use it with an agent

Atomic has a built-in MCP server. Point any MCP client at the app:

```bash
atomic --mcp /path/to/project
```

Agents can create, edit, check and export designs with the window open or closed. If the project is open, their changes appear on your canvas as one undo step. In strict mode, an edit that fails the checks writes nothing.

[INSTALL_PROMPT.md](INSTALL_PROMPT.md) has a prompt you can paste into your agent to build and connect Atomic.

## Build from source

You need a recent stable Rust (we build with 1.99), and:

- **Mac:** Xcode Command Line Tools (`xcode-select --install`)
- **Windows:** Visual Studio Build Tools with the C++ workload

```bash
cargo test
cargo build --release
./target/release/atomic
```

In PowerShell, run `.\target\release\atomic.exe`. All fonts and the UI framework are in this repository.

Some GPU and video tests are skipped by default, because they need a graphics card or FFmpeg.

## Optional online features

Atomic makes no network calls on its own. These happen only when you ask:

- checking GitHub for a new version
- importing an image or reference from the web
- AI review of a design, which needs your own Gemini API key and stops at a monthly spending limit
- pairing one Mac and one PC over your own network

See [SECURITY.md](SECURITY.md) for how files, imports and shaders are checked, and how to report a problem privately.

## Known limits

- The Windows download isn't signed yet, so Windows may warn you before it opens.
- Mac builds are for Apple Silicon.
- Animations export as video, not as code.
- The Three.js export is a starting point. It doesn't include the whole design.

## Contributing

Bug reports and small, focused pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md), and [AGENTS.md](AGENTS.md) if you or your agent will change the code.

## License

Atomic is [MIT licensed](LICENSE). Bundled fonts, libraries and pictures keep their own licenses, listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [PROVENANCE.md](PROVENANCE.md).
