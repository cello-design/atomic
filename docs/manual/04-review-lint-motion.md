# 04 · Review, Lint & Motion

Atomic separates **human flow state** from **shipping discipline**: your canvas stays quiet and non-blocking while you explore, while agents and direct Slate exports stay strict.

## Quiet Canvas + Idle Background Audit
- While you drag, type, or resize, Atomic stays completely silent.
- ~1.8 seconds after you pause, the `<1 ms` Rust lint engine audits non-WIP frames in the background.
- If anything needs attention, one compact pill appears in the bottom bar:
  - **Click the message** to jump directly to the offending layer.
  - **`Fix`** applies a deterministic 1-click repair (WCAG contrast, frame overflow/clipping, Slate safe area, clearance, or text overlap) in 1 Undo step.
  - **`Deliberate`** marks an intentional exception (`declaredBreak`), silencing style rules on that layer/frame (inspect or clear anytime in the Inspector).
  - **`WIP`** marks the owning frame as work-in-progress so the idle audit leaves it quiet.

## On-Demand X-Ray Lint (`⇧L`)
- Press **`⇧L`** (or click **`X-Ray`** in the bottom bar) anytime you switch into polish mode.
- Paints spatial red/amber halos and compact badges (`AA 1.0:1`, `Clip +14px`, `Safe -18px`, `Overlap`, `Gap -6px`), dashed **`WIP` / `WIP (auto)`** frame outlines, and violet **`Deliberate`** markers directly on the canvas. Press `⇧L` again to hide.

## The 97/3 Frame-Class Rule (`Reading` vs. `Message`) & WIP
Select any frame to configure its lint posture in the Inspector:
- **`Reading` (default):** Data slides, lower thirds, UI cards, spec sheets. Enforces WCAG AA `4.5:1` text contrast, clipping/overflow, overlap, clearance, and Slate safe margins.
- **`Message`:** Posters, hero covers, expressive title statements. Permits decorative non-text edge bleeds, tonal shapes, and `3.0:1` display/headline contrast while still catching hard breakage.
- **`WIP` / `Ready`:** Explicit **`WIP`** silences idle canvas audit. Atomic also auto-infers **`WIP (auto)`** for empty frames or frames whose title includes `WIP`, `Draft`, `Scratch`, `Rough`, `Sandbox`, or `Explore`. Both are still checked when exporting directly to Slate.

## Comments, Sourcing Moodboard, User Flows & Motion
- **Comments (`C`):** Pin review threads directly on artwork; unread counts pulse gently on the dock icon.
- **Sourcing & Moodboard (`⌘3`):** Open **Curate** to search and import visual/UI references from your local **Taste Bank**, **Tabor Inbox**, **Inspicado**, **Are.na**, **Wikimedia**, or any **HTTPS URL**, toggle preferred sources in **Customize**, pin with mandatory `.source-map.json` provenance sidecars, and drop curated references onto the canvas in one click.
- **User Flows (`⌘6`):** Map screens, decisions, notes, and paired light/dark built captures (`flow.json`) with collapsible branch groups and export a zero-dependency interactive `journey.html`.
- **Human Taste Pins & Agent Branches (`⌘5`):** Manual edits in the canvas auto-pin changed properties so headless agents cannot overwrite your taste on `main`; agent proposals land in `.atomic-branches/` for side-by-side preview and 1-click **Accept (keep pins)**, **Accept all**, or **Dismiss** in **Versions (`⌘5`)**.
- **Motion transitions:** Create two frames with matching layer labels (e.g. `Start` → `End`) to preview and export 30 fps transitions in **Exports (`⌘4`)**. Select both and choose **Animate between frames** to open the Motion bar.
  - Drag the playhead, or with the bar focused use **`←` / `→`** to step one frame, **`Home`** / **`End`** to jump to an end, and **`Space`** to play or pause. Point at the time to see the frame number. The preview never edits the frames.
