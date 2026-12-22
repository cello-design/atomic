# Agent Workflows & Best Practices

Agents and humans have opposite failure modes: humans need quiet canvas freedom while exploring; agents need **strict structural rails up front**. Follow these rules whenever generating or editing Atomic projects via `atomic --mcp`.

## 1. Always Enforce the Strict Write → Lint → Inspect Loop
- Pass **`strict: true`** on every `atomic_create` and `atomic_edit` call unless explicitly drafting a scratch frame.
- Leave **`skipDrafts: false`** (the default) on `atomic_lint`. Even if a frame has `draft: true`, agents must not ship broken contrast, overflow, or safe-area violations without declaring them.
- Always inspect the returned inline PNG (`renderPng: true`) before handing artwork to a person or to Slate.

## 2. Apply the 97/3 Frame-Class Rule
- Set **`frameClass: "reading"`** on data slides, lower thirds, UI cards, and spec tables (enforces `4.5:1` WCAG AA text contrast, zero clipping, zero sibling overlap, clearance, and Slate safe margins).
- Set **`frameClass: "message"`** only on covers, posters, and single-statement hero plates (allows decorative non-text edge bleeds and `3.0:1` large display contrast while still catching hard breakage).
- Never silence a real bug with `declaredBreak`. Use **`declaredBreak: "<concrete reason>"`** only for intentional aesthetic exceptions (e.g. `"Deliberate ghosted watermark"`).

## 3. Build Reusable Components + Pass Matrix Lint
- Whenever an element repeats 2+ times (cards, badges, lower thirds, buttons), create a **Component (`create_component`)** with typed `props`, named `slots`, and `codeLink` (`{ package, file, exportName }`) instead of duplicating raw frames.
- Run **`atomic_lint({ lintComponentMatrix: true })`** before finalizing to verify every `variant × StylePack mode` (`Base` / `Night`) passes in `<1 ms`.
- Emit typed React code via `atomic_render({ format: "tsx", componentId })`.

## 4. Slate Video Overlay Recipe (Plain-File Contract)
1. Call `set_slate_hints({ safeMarginPx: 64, aspect: "16:9", lightDeg: 35 })` (or `9:16` / `4:5` for Shorts/Reels).
2. Build the graphic inside a `reading` top-level frame sized to the target aspect with `strict: true` (safe-area intrusions block automatically).
3. Render straight-alpha output (`format: "png"` or `format: "mov"` with `transparent: true`, `scale: 2`, and `slateInbox: "<slate_project>/.slate-inbox"`).
4. Never edit Slate's repo or bypass `style.json` / `.slate-inbox/`.

## 5. Non-Destructive Branches, Taste Pins & User Flows
- Manual GUI edits auto-pin changed properties (`Node.tastePins.props`). Direct `atomic_edit` writes to `main` fail closed with `TASTE_PINNED` instead of overwriting human choices.
- Pass `branch: "<slug>"` and `provenance` on `atomic_edit` to stage proposals in `.atomic-branches/<slug>.json`, and manage them via `atomic_branch` (`list | diff | accept | dismiss`).
- Use `atomic_flow_inspect`, `atomic_flow_edit`, and `atomic_flow_attach_captures` to maintain `flow.json` and export standalone `journey.html` snapshots.
- Use `atomic_source_search`, `atomic_source_import`, and `atomic_inbox_pull` so every sourced reference writes a mandatory `.source-map.json` provenance sidecar.

## 6. Rollback & Live Window Sync
- Every committed `atomic_edit` writes a checkpoint to `.atomic-history/` and hot-reloads cleanly into any open Atomic desktop window (in 1 Undo step when the window is clean, or notifies without stomping when unsaved edits exist).
- If a visual check fails after commit, call **`atomic_rollback`** immediately rather than patching over a broken state.

## 7. Icon & Icon-Set Authoring (`draw-icons` routing)
- Route every icon or icon-set request through the **`draw-icons`** craft rules before drawing: one consistent stroke weight across the set, optical (not mathematical) balance, a shared grid and keyline shapes, and clean joins and caps with no stray nodes.
- Author each icon as **native vector paths** (never a pasted bitmap or an icon-library glyph) inside its own `❖` component, with a clear name (`icon/search`, `icon/close`) and typed `size` / `tone` props.
- Lay the set out on one organized **Icon Sheet** frame: a labelled grid, one row per family, matching artboard size and padding for every icon, so drift is visible at a glance.
- Lint the sheet with `lintComponentMatrix: true` so every icon passes in every StylePack mode, and check the rendered PNG at 1× and 2× before handing the set off.

## 8. Composable Surfaces, Shaders & Wild Exploration
- Stack surfaces in paint order (`Fill → Gradient → Shader`). Tune a shader layer through `shaderParams`:
  - `scale`, `contrast`, `intensity`, `angleDeg`, `grain`, `speed` (numbers; `speed: 0` keeps it still for print and PNG exports).
  - `tint`: a palette role or `#hex`, so the shader follows the active mode.
  - `mask`: `full` | `shadows` | `highlights` | `midtones` | `edges` limits where the shader shows.
  - `blend`: `normal` | `multiply` | `screen` | `overlay` | `softLight` sets how it composites over the layers below.
- To go **out of brand without risk**, duplicate a frame for exploration: the copy sits 80px to the right, gets fresh `uid`s, is titled `"<Title> · Explore"`, carries `explore: true` on every node and drops taste pins. Brand lint stays quiet on explored nodes; the original frame is never touched.
- When an exploration is worth keeping, **Promote** it (clears `explore` on the frame and its descendants) in one of two ways:
  - `adopt-tokens`: records the exploration's raw off-palette `#hex` fills as new `explore-<n>` colour tokens in `style.json`, so the system grows to include them.
  - `snap-to-style`: rewires each raw off-palette `#hex` fill to the nearest existing palette role, so the composition conforms to the current `style.json` immediately.
- Promote, like every other edit, is one Undo step; delete the exploration frame instead if it didn't work out.

## 9. Voice Checks on Presentations & Components
- Every presentation/deck slide AND any user-facing text inside reusable components (`❖`) must pass voice checks before committing or handing off:
  - Avoid AI clichés, marketing filler, contrast crutches ("Not just X, it's Y"), and chained em-dashes.
  - `atomic_lint` automatically flags `voice_tell` violations on deck slides and component text layers when `style.json` sets `guardrails.voice_policy`.
  - When a full prose voice-review tool is available in the session, run it on all deck slides and component copy until it reports zero failures.

## 10. Deep Links (`atomic://`), Recents & Canvas Sections
- Every `atomic_create` and `atomic_edit` commit automatically adds the project to device-local Recents and returns a clickable `atomicUrl` (`atomic://open?path=...`).
- Call `atomic_open({ project, frame?, tab?, proto? })` to focus a project or frame directly inside an open Atomic window (or launch Atomic if closed).
- Group related frames or component variants spatially on the canvas using Canvas Sections (`section: true` on `add_frame` / `update_node`).
- Split related brand deliverables (Logo Redesign, Brand Style Guide, Launch Deck, Motion) into **Pages** inside one project (`create_page` + `page: "<slug>"`) instead of separate project folders so `style.json`, components, `flow.json`, and Lifecycle Threads stay live and shared.
- Before calling `atomic_create` for a new project root, run `atomic_inspect({ action: "discover", query })` to check for an existing local project offline and reuse it via `atomic_page` (new page), `atomic_board` (moodboard reference), `atomic_edit` (canvas frame or shared style token), or `atomic_open` (open in Atomic desktop for local threads). Only pass `allowNewProject: true` when creating a distinct new project root.
- Mark winning exploration frames with `winner: true`, and queue actionable follow-ups into device-local `next-steps.json` so they surface on Atomic's Home screen.

## 11. Combined Frontier + Decision Workflow (When `GEMINI_API_KEY` Is Configured)
Use frontier models for **framing, building, and fixing**, and offload **repetitive visual QA, copy triage, and pairwise picks** to Atomic's batched Decision 2 tools:
1. **Batch inputs into 1 call:** Use `atomic_lint({ visualCheck: true, allPages: true })` to check up to 8 project pages at once, or `atomic_decide` to score dozens of copy strings or media files in one HTTP request (`0` output tokens).
2. **Use `returnPng: "on_fail"` on `atomic_create` / `atomic_edit`:** When all binary visual checks pass at `>= 0.85` confidence, Atomic withholds the inline base64 PNG so raw pixels stay out of your context window. Inspect the returned PNG only when a check fails or before final handoff.
3. **Gate on binary verdicts (`>= 0.85`), never noisy decimals:** Never enter a retry loop trying to push a continuous `overall_craft_score` from `3.97` to `4.00`. Treat `overall_craft_score` as an informational readout only.
4. **Cap polish retries at 1:** If a binary check (`visual_hierarchy_clear`, `no_awkward_crop_or_clip`, `balanced_whitespace_and_alignment`, `looks_polished_not_slop`, `text_readable_at_glance`) fails, make one targeted structural fix, verify once, and move on.
5. **Pairwise picks with `swapVerify: true`:** When comparing two candidate frames or pages via `atomic_decide`, pass `swapVerify: true` so both `(A, B)` and `(B, A)` orders run; only act on order-swap-invariant winners (`>= 0.85` in both orders).
