# 05 · Export, Slate & Pairing

## Exporting Files (`⌘4` or `⌘E`)
- Open **Exports (`⌘4`)**, pick a format (**SVG**, **PNG**, **PDF**, **HTML**, **TSX**, **MOV ProRes 4444 straight alpha**, **MP4**, **GIF**, **WebM**, **WebP**, or **Tokens JSON**), and choose **Whole canvas** or **Selected frame** (`⇧⌘E` jumps straight to selected export).
- **Movies:** with a movie format chosen or a transition open, **MP4**, **MOV**, **GIF** and **WebM** sit in a row. **See-through background** for MOV and WebM is the same setting as **Frame fill** under Options. MP4 is always solid.
- **FFmpeg:** movie exports need it. If it is missing, the panel says so and shows the install command (Windows: `winget install Gyan.FFmpeg`, Mac: `brew install ffmpeg`, Linux: your distribution's own `ffmpeg` package). Atomic never installs it for you.
- Local file exports never block your workflow—you can always save local proofs freely.

## Direct Slate Handoff & Preflight Gate
- **Design over a Slate frame (`--slate-context`):** Slate can launch Atomic with a non-exporting playhead backdrop (`slate-context.json`), safe-area guide, and opacity toggle in the top-right corner of the canvas.
- **Preflight Gate (blocks only at direct Slate handoff):** Clicking **`Slate PNG`** or **`Slate MOV`** runs a strict preflight check (including `WIP` frames and active `safeArea.marginPx` / `aspect` rules).
  - **Clean:** Exports immediately with zero extra clicks (green `Preflight clean` pill).
  - **Blocking errors:** Pauses the Slate handoff and lists the exact blocking items inline with 1-click **`Fix`**, **`Deliberate`**, **`Open X-Ray`**, and a 1-click **`Ship anyway`** escape hatch so you are never trapped.
- **Portable Assets:** Slate packaging copies `style.json`, `atomic.json`, `images/<sha16>.png`, references, and WGSL materials into a self-contained job folder.

## Mac ↔ PC Pairing & Versions (`⌘5`)
- **Tailscale pairing:** Pairing and Slate controls appear only on a computer where they are set up (a `~/.atomic-devices.json` with both Tailscale addresses, or Slate installed). Design natively on Mac and dispatch GPU/ProRes renders to your Windows PC (`Slate via PC` / `PC Slate MOV`) via Settings → **Paired device**.
- **Version history (`⌘5`):** Every save, export, and MCP commit writes a durable checkpoint in `.atomic-history/` so you can inspect or restore any earlier revision without losing images or tokens.
