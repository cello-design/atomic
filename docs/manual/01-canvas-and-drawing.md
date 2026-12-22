# 01 · Canvas & Drawing

## Core tools & ahead-of-time cursors
Selecting a drawing tool arms its OS cursor immediately (`Crosshair` for shapes/frames/pen, `Text` for type, `Grab` for hand) and shows an inline hint capsule inside the bottom dock. Press `Esc` anytime to return to **Move (`V`)**.

- **Move (`V`) / Hand (`H` or hold `Space`):** Select, drag, marquee-box select on empty canvas (with GPU marching ants), pan with `Space+drag`, zoom with `−`/`+`, pinch/wheel, `⇧1` (fit all), `⇧2` (fit selection), `⇧0` (100%).
- **Frame (`F`), Rectangle (`R`), Ellipse (`O`), Pen (`P`), Text (`T`):** Hold `Shift` while drawing to constrain aspect ratio; hold `Alt`/`Option` to draw from center.
- **Direct selection & hierarchy:** Double-click to step inside a frame/group (`↵`), `⇧↵` to step out to parent, `⌘`/`Ctrl`+click to select the deepest layer directly.

## Precision direct manipulation
- **Resize & corner radius:** Drag any of the 8 selection handles (`Shift` preserves ratio). Drag the inner corner-radius handle on rectangles/frames for live rounded corners (`R` pill, 1-step Undo).
- **Duplicate & nudge:** `Alt+drag` or `⌘D` duplicates in place (regenerating stable UIDs). Arrow keys nudge `1 px` (`⇧+Arrow` nudges `10 px`). Smart alignment snap guides appear automatically during drag.
- **Alt-hover distance guides:** Select any layer and hold `Alt`/`Option` while hovering a sibling or parent frame to see exact pixel spacing redlines.
- **Inline text editing:** Double-click any text layer (or press `↵` when selected) to edit directly on canvas (`↵` applies, `⇧↵` inserts a newline, `Esc` cancels).

## Images
- Press **`⌘⇧K` / `Ctrl+Shift+K`** (or open **Appearance → Image → Place**) to import any PNG, JPEG, WebP, or GIF (up to 32 MiB, 4096 px).
- Paste an image straight from your clipboard with **`⌘V` / `Ctrl+V`**.
- Assets are stored deterministically inside `<project>/images/<sha16>.png` and safely copied during **Save a copy** and **Slate packaging**.

## Deleting & recovery
- Press `Delete` or `Backspace` (or click **`Del`** in the contextual dock or Inspector header) to remove selected frames and layers.
- Every canvas edit is reversible in 1 step via **`⌘Z` / `Ctrl+Z`** (`⇧⌘Z` to redo). Locked layers can be unlocked via `⌘Z` or the Layer tree hover icon.
