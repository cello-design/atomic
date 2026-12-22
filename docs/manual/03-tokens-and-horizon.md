# 03 · Tokens & Horizon

## Design System (`⌘2`) & Modes
- Atomic stores all color, typography, layout, motion, and Slate lighting/safe-area tokens in `style.json` (byte-for-byte compatible with Flatbed/Slate).
- Switch modes (e.g. `Base` / `Night`) directly in the Inspector's **Mode** control; every bound layer and specimen updates immediately and lints against WCAG 2.1 contrast.
- Use **Fill** in the Inspector (clicking expands **Swatches**, **Linear/Radial Gradient**, and **Blend mode** in one unified section) to bind layers to semantic tokens (`bg`, `surface`, `ink`, `muted`, `accent`, `on_accent`, `danger`).

## GPU Finishes & WGSL Materials
- Open **Finish** in the Inspector to apply native GPU compute finishes (`Alloy`, `Prism`, `Flare`, and 35+ presets) or custom WGSL materials.
- Shaded exports preserve images, drop shadows, and nested `clip_content` masks identically to CPU exports.

## Horizon Direct Manipulation
- **Directional Light (`L`):** Select a shaded layer and press **`L`** (or click **`Light`** in the contextual dock) to drag the on-canvas light handle or nudge ±1° / ±10° with Arrow / `⇧+Arrow`. Light azimuth syncs cleanly to `style.json` (`lighting.azimuthDeg`) for Slate's Baku 3D key light.
- **Audition finishes (`1` / `2` / `3`):** While Horizon is active, press `1` (`Alloy`), `2` (`Prism`), or `3` (`Flare`) to preview live.
- **Rehearsal Wheel (`M`):** Press **`M`** to scrub visual history moments with `←`/`→` and commit with `↵`.
- **Pinned Clearance (`clearance_px`):** Open **Appearance** (or the inline chip when already set) to pin a minimum clearance zone around a mark; dragging siblings respects the zone and X-Ray Lint flags any intrusion.
