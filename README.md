<p align="center">
  <img src="assets/brand/Atomic-chromatic.svg" width="150" alt="">
</p>

<h1 align="center">Atomic</h1>

<p align="center">
  <b>Design without a browser.</b><br>
  A native design app where you and your agents work on the same canvas. Built in Rust.
</p>

<p align="center">
  <a href="https://atomic.cello.design/releases/v0.1.2/Atomic-macos-arm64.zip"><img src=".github/readme/download-mac.png" height="44" alt="Download for Mac"></a>&nbsp;
  <a href="https://atomic.cello.design/releases/v0.1.2/Atomic-windows-x64.zip"><img src=".github/readme/download-win.png" height="44" alt="Download for Windows"></a>&nbsp;
  <a href="https://atomic.cello.design/releases/v0.1.2/atomic-0.1.2-x86_64-linux.AppImage"><img src=".github/readme/download-linux.png" height="44" alt="Download for Linux (testing)"></a>
</p>

<p align="center"><sub>The Linux version is for testing and isn't stable yet. There's also a <a href="https://atomic.cello.design/releases/v0.1.2/atomic-0.1.2-x86_64-unknown-linux-gnu.tar.gz">tar.gz</a>.</sub></p>

<p align="center">
  <a href="https://atomic.cello.design">Website</a> ·
  <a href="https://atomic.cello.design/why.html">Why</a> ·
  <a href="https://atomic.cello.design/how-it-works.html">How it works</a> ·
  <a href="docs/manual/index.md">Manual</a> ·
  <a href="docs/agent/mcp-reference.md">Agent reference</a>
</p>

<p align="center">
  <img src=".github/readme/app.webp" width="100%" alt="Two agents fill a poster, a phone screen, a ticket and a story in the Atomic window, each with its own cursor.">
</p>

Atomic runs on your own graphics card, on Mac and Windows. It works offline and you don't need an account. Every project is a plain folder you can read, copy and put in git.

## Try an agent's idea next to yours

Agents can work on a branch while your design stays as it is. Drag the divider to compare, then accept or discard. Undo works across your edits and your agents' edits.

<img src=".github/readme/branch.webp" width="100%" alt="The same poster split down the middle, with the original blue knot on the left and the mint branch on the right.">

## Ban a font

Choose the fonts and phrases you're tired of. Atomic flags them when you or an agent use them.

<img src=".github/readme/xray.webp" width="100%" alt="X-Ray marks the word Saturday with the label banned default font.">

## What you can make

<table>
  <tr><td><b>Designs</b></td><td>Frames, vectors, text, images, Auto Layout, and components with typed props and slots</td></tr>
  <tr><td><b>Design systems</b></td><td>Color, type, spacing and motion tokens in <code>style.json</code>, with contrast checks as you work</td></tr>
  <tr><td><b>Shaders</b></td><td>Built-in GPU finishes, or your own in WGSL</td></tr>
  <tr><td><b>Prototypes</b></td><td>Link screens and play them in the app, or export a clickable HTML version</td></tr>
  <tr><td><b>Animation</b></td><td>Move between two frames and export MP4, MOV, GIF or WebM. MOV and WebM can keep a transparent background. Needs <a href="https://ffmpeg.org">FFmpeg</a></td></tr>
  <tr><td><b>Code</b></td><td>React, SwiftUI, HTML and Svelte. Shader layers export as still pictures</td></tr>
  <tr><td><b>Files</b></td><td>SVG, PNG, WebP, PDF and design tokens</td></tr>
</table>

<p align="center">
  <a href="https://atomic.cello.design/assets/film/atomic-film.mp4"><img src=".github/readme/film.webp" width="100%" alt="Watch the Atomic film, 1 minute 18 seconds."></a>
</p>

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
- **Linux (testing, not stable yet):** a C compiler, a Vulkan driver, and a Wayland or X11 desktop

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
- pairing one Mac and one PC over Tailscale (there is no pairing password, so pair only computers you trust)

See [SECURITY.md](SECURITY.md) for how files, imports and shaders are checked, and how to report a problem privately.

## Known limits

- Mac builds are for Apple Silicon.
- Linux is ready to test, but it isn't stable yet. It needs a 64-bit Intel or AMD PC, glibc 2.35 or newer, a Vulkan or OpenGL driver, and a Wayland or X11 desktop. Install zenity before you use it: without it, Atomic can't ask you to save when you close, and closing twice loses unsaved changes. If you try it, please [tell us what breaks](https://github.com/cello-design/atomic/issues).
- Animations export as video, not as code.
- The Three.js export is a starting point. It doesn't include the whole design.

## Built on open source

Atomic was built with agents running in [T3 Code](https://github.com/pingdotgg/t3code), on top of:

- [Rune](https://github.com/anomalyco/rune) for the native UI
- [wgpu](https://github.com/gfx-rs/wgpu) and [Vello](https://github.com/linebender/vello) for drawing
- [Taffy](https://github.com/DioxusLabs/taffy) for layout
- [Parley](https://github.com/linebender/parley), [Skrifa](https://github.com/googlefonts/fontations) and [Kurbo](https://github.com/linebender/kurbo) for text and curves
- [Paper Shaders](https://github.com/paper-design/shaders) and [GLSL Studies](https://github.com/gokayfem/glsl-studies), which some of the shaders are adapted from

## Contributing

Bug reports and small, focused pull requests are welcome. Start with [CONTRIBUTING.md](CONTRIBUTING.md), and [AGENTS.md](AGENTS.md) if you or your agent will change the code.

## License

Atomic is [MIT licensed](LICENSE). Bundled fonts, libraries and pictures keep their own licenses, listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) and [PROVENANCE.md](PROVENANCE.md).

<p align="center">Designed and built by <a href="https://cello.design">Cello</a> + agents</p>
