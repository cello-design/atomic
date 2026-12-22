# Atomic manual

These guides cover Atomic on its own for macOS, Windows and Linux (testing): drawing, layout, components, design systems, review checks, motion, and export. Each guide starts from a concrete task. In a source checkout, open this index from the Keymap (`⌘/` or `Ctrl+/`) and choose Manual.

Nothing here requires an AI agent or another app. If you are connecting an agent through `atomic --mcp`, start with the [MCP reference](../agent/mcp-reference.md) instead.

## I want to…

| Goal | Guide |
|---|---|
| Draw frames, shapes, paths, text, place images, measure spacing (`⌥` hover) | [01 · Canvas & Drawing](01-canvas-and-drawing.md) |
| Use Auto Layout, Align/Tidy/Swap, build Components (`❖`), Props/Slots/Overrides, copy `@cello-kit` TSX | [02 · Layout & Components](02-layout-and-components.md) |
| Edit Design System modes, WCAG tokens, GPU Finishes/WGSL, Light (`L`), Rehearsal (`M`), Clearance | [03 · Tokens & Horizon](03-tokens-and-horizon.md) |
| Sketch without interruptions, run on-demand checks with `⇧L`, review agent branches, curate moodboards & flows | [04 · Review, Lint & Motion](04-review-lint-motion.md) |
| Export PNG/SVG/PDF/ProRes 4444 MOV, hand off through the Slate Preflight Gate, pair Mac ↔ PC | [05 · Export, Slate & Pairing](05-export-slate-pairing.md) |
| Look up any keyboard shortcut | [06 · Keyboard Shortcuts Keymap](06-keymap.md) |
| Drive Atomic from an AI agent via `atomic --mcp` | [Agent · MCP Reference](../agent/mcp-reference.md) |
| Follow the strict checks, frame classes, and safety rules used by agents | [Agent · Workflows & Safety](../agent/workflows-and-safety.md) |

## Workspace map

Atomic stays in one window. Your canvas, selection, and undo history stay put as you switch between drawing, the design system, moodboard, exports, and version history.
- **Top bar:** Project switcher, tabs (`Ctrl+Tab`), Workspace switcher (`⌘1`–`⌘6`: Design, System, Moodboard, Exports, Versions, Flows), Save (`⌘S`), Settings (`⌘,`).
- **Left rail (`⌘\`):** Icon switcher for **Layers**, **Components (`❖`)**, and **Threads**, plus collapse button.
- **Bottom dock:** Compact frosted-glass core (`Move`, `Hand` | `Frame`, `Shapes`, `Pen`, `Text` | `Ask`, `Comments`, `⌘K`) that morphs contextually to show actions for your current selection or armed tool.
- **Right inspector (`⇧D` Edit / Inspect):** Selection properties, Design System mode, Fill/Gradient/Blend, Finish, Appearance.
- **Bottom status bar:** Active tool or hover hint, quiet idle audit fix pill (only after you pause), `X-Ray` (`⇧L`), and `⌘/` Keymap.
