# Atomic MCP Reference (`atomic --mcp`)

Atomic ships a native stdio JSON-RPC 2.0 MCP server with **17 transactional tools** that run in-memory (`<1 ms` lint) with compact changed-node payloads by default, full MCP typography & resizing, smooth SVG/boolean geometry, isometric technical drawings, exact multi-stage motion timelines, and an opt-in batched Decision 2 evaluation tier.

## Did the edit land?

Read `outcome` in the reply before reporting that work is saved. A tool can finish successfully while a design rule blocks the write. The reply is one JSON object in `content[0].text`, with the outcome fields next to the layer ids, findings and warnings. A refused write says so first: the text starts with a line `{"notSaved":"NOT SAVED, nothing was changed. …",` and `isError` stays false. Existing fields such as `committed`, `strictBlocked` and `errorCode` remain available. Only a failed call (`isError: true`) also has `structuredContent`, with the same message in `error`.

| Outcome | What to do |
| --- | --- |
| `committed` | The operation wrote its target. Check the target, since a branch or exported file is separate from the original. |
| `read_only` | Use the inspection, preview or dry-run result. |
| `blocked` | Follow `suggestedAction`. For `CONFLICT`, inspect the new revision and reconsider the edit. For `TASTE_PINNED`, propose a branch. For `LINT_BLOCKED`, correct the reported problem. |
| `invalid_input` | Inspect the available targets and correct the request. |
| `transient_error` | Check `safeToRetry` and the latest project revision before a bounded retry. |
| `internal_error` | Check the file state and report the failure. Avoid replaying a write with an uncertain result. |

A conflict keeps the original `retryable: true` because a revised request can succeed after inspection. Only `safeToRetry: true` permits retrying the same request. Every reply carries `outcome`, `code`, `changed`, `retryable` and `suggestedAction`. The original JSON payload can already have an `action` or `changed` field with a tool-specific meaning. Use `outcome`, `code` and `suggestedAction` for consistent meaning. When local diagnostics are enabled, blocked actions count separately from tool errors. Diagnostics record a fixed tool label, a fixed code and elapsed time. They omit paths, prompts and artwork.

## Launch
```bash
# Windows PC
C:\path\to\Atomic-windows-x64.exe --mcp [project_dir]

# Apple Silicon Mac
/Applications/Atomic.app/Contents/MacOS/Atomic --mcp [project_dir]
```

## Embedded MCP Resources (`resources/list`, `resources/read`)
Read directly from any installed binary with zero filesystem path guessing:
- `atomic://docs/index` — the list of all 11 resources; start here
- `atomic://docs/mcp-reference` — this complete MCP tool and operation reference
- `atomic://docs/workflows` — strict agent loop, frame-class rules, components, and Slate recipes
- `atomic://docs/vessels` — JSON catalog of the 12 structural vessels, plus the starter layouts with their arrangements, slots and minimum sizes

## The 17 Tools
| Tool | Purpose | Key Arguments |
|---|---|---|
| `atomic_inspect` | Read scene graph, tokens, bounds, `stateHash`, components, branches, and lint — or pass `action: "discover"` for offline local project lookup, or `action: "presence"` for an opt-in ephemeral focus/working cursor heartbeat | `action?` (`inspect \| discover \| presence`), `discover?`, `query?`, `projectId?`, `project?`, `page?`, `select?`, `operation?`, `branch?`, `bounds?`, `point?`, `ttlMs?`, `clear?`, `provenance?`, `presence?`, `summaryOnly?`, `nodes?` (`all \| summary \| none`), `offset?`, `limit?` |
| `atomic_lint` | Sub-millisecond structural + WCAG + Slate + Component matrix + Deck/Chart + `voice_tell` + offline trusted local Kit Voice policy check | `project?`, `page?`, `select?`, `safeMarginPx?`, `aspect?`, `skipDrafts?` (default `false`), `lintComponentMatrix?`, `checkDeck?`, `visualCheck?` (default `false`), `allPages?` (batch up to 8 pages in 1 call) |
| `atomic_create` | Create a new project or page transactionally (`dryRun`/strict zero-write), guarding against likely duplicate project roots unless `allowNewProject: true` | `project`, `page?`, `pageKind?`, `preset?`, `name?`, `projectId?`, `allowNewProject?`, `ephemeral?`, `projectKind?`, `dryRun?`, `strict?`, `draft?`, `relativeToParent?`, `nodes?` (`changed \| summary \| none \| all`), `ops[]`, `provenance?`, `presence?`, `allowFlatFallback?`, `renderPng?`, `visualCheck?`, `returnPng?` (`true \| false \| "on_fail"`), `pngPath?`, `includePngBase64?`, `scale?`, `transparent?` |
| `atomic_edit` | Transactional batch edit on `main` (or a `page`/`branch`). Serialized under a bounded lock with page + `style.json` CAS (`expectedStateHash`), strict by default on both main and branch edits | `project?`, `page?`, `ops[]`, `nodes?` (`changed \| summary \| none \| all`), `branch?`, `userDirected?`, `provenance?`, `presence?`, `strict?`, `draft?`, `expectedStateHash?`, `dryRun?`, `relativeToParent?`, `allowFlatFallback?`, `renderPng?`, `visualCheck?`, `returnPng?` (`true \| false \| "on_fail"`), `pngPath?`, `includePngBase64?`, `select?`, `scale?`, `transparent?` |
| `atomic_branch` | List, diff, accept (always enforces strict lint + branch-delta voice check on merged scene + target style BEFORE committing, cannot skip via `draft`/`strict: false`, and preserves human taste pins unless `acceptPinnedOverrides: true`), or dismiss agent branches | `project?`, `page?`, `action` (`list \| diff \| accept \| dismiss`), `branch?`, `expectedStateHash?`, `acceptPinnedOverrides?`, `provenance?` |
| `atomic_render` | Export verified PNG, SVG, TSX, JSON/DTCG, WebP, Paged Deck HTML, Journey HTML, Clickable `prototype_html` viewer, a six-stack `handoff` folder, a `motion_manifest`, or exact-duration/multi-stage ProRes 4444 MOV/MP4/GIF/WebM | `project?`, `page?`, `branch?`, `format`, `outPath?`, `select?`, `protoState?` (`{ var: value }` to render any live prototype state!), `to?`, `sequence?` (`[{ from, to, durationMs, easing? }]`), `durationMs?`, `holdMs?`, `fps?`, `easing?` (`linear \| ease-out \| ease-in \| ease-in-out \| spring \| crisp-step`), `scale?`, `transparent?`, `componentId?`, `slateInbox?`, `allowDraftExport?` |
| `atomic_isometric` | Build or import isometric technical drawings (`±30°` kernel, slabs/cylinders/cutaways/labels) mapped to `style.json` tokens | `project?`, `spec?`, `svg?`, `svgPath?`, `palette?`, `frame?`, `frameName?`, `strict?`, `dryRun?`, `renderPng?`, `scale?`, `transparent?`, `pngPath?`, `slateInbox?` |
| `atomic_rollback` | Restore a prior `.atomic-history/` checkpoint safely | `project?`, `checkpoint?` |
| `atomic_open` | Open a project, page, tab, or frame directly in a running Atomic window (or launch Atomic) and return an `atomic://open?...` link | `project?`, `page?`, `frame?`, `tab?`, `proto?` |
| `atomic_flow_inspect` | Inspect native user-flow graph (`flow.json`), linked frame UIDs, aliases, and light/dark built capture slots | `project?` |
| `atomic_flow_edit` | Create/update `flow.json` (4 node kinds: `frame`, `capture`, `decision`, `note`; `normal \| error` edges; collapsible branches; deep-link `nodeAliases`) | `project?`, `title?`, `upsertNodes?`, `removeNodes?`, `upsertEdges?`, `removeEdges?`, `upsertBranches?`, `removeBranches?`, `setAliases?`, `dryRun?` |
| `atomic_flow_attach_captures` | Copy light/dark built screenshots into gitignored `.atomic-captures/` and attach to `flow.json` nodes for Design-vs-Built inspection | `project?`, `captures[]` (`{ nodeId, mode, path }`) or (`nodeId`, `mode?`, `path`) |
| `atomic_source_search` | Search local NVMe Taste Bank, visual/UI adapters, or the compact 1,001-study `glsl_studies` (MIT) catalog (`taste_bank`, `inspicado`, `arena`, `wikimedia`, `glsl_studies`, `all`) | `project?`, `adapter`, `query`, `kind?`, `limit?` |
| `atomic_source_import` | Import a sourced reference OR an on-demand `glsl_studies` MIT shader (`.glsl` -> Naga/`shader_guard` verified `.wgsl` + mandatory `.source-map.json` sidecar), optionally applying to `applyToNode` or dropping onto canvas on `main` or a branch | `project?`, `branch?`, `path \| url \| study \| candidate`, `applyToNode?`, `sourceMap?`, `saveToTasteBank?`, `dropOnCanvas?`, `dryRun?` |
| `atomic_board` | Read or edit the Moodboard whiteboard (`board.json`): stickies, sections, reference images, connectors and pen strokes; lands live in an open window as one undo step | `project?`, `action` (`inspect \| add_sticky \| add_section \| add_image \| connect \| add_stroke \| update \| delete \| batch`), action fields below |
| `atomic_page` | Manage pages: `list`, `create`, `set_group`, `rename`, `reorder`, `duplicate`, `delete`; `move` a page to another project; `import_pass` a page or branch from another project onto a sibling page; `synthesize` frames from sibling pages onto one page; `import_storyboard` and `export_storyboard` | `project?`, `action`, `page?`, `name?`, `kind?`, `index?`, `toProject?`, `asName?`, `removeSource?`, `fromProject?`, `fromPage?`, `fromBranch?`, `asPage?`, `targetPage?`, `sources?`, `gap?`, `replaceTarget?` |
| `atomic_decide` | General-purpose single-call batched Decision 2 evaluator for text, rendered project pages, or local media (`PNG`, `JPEG`, `WebP`, `MP4`, `MOV`, `MP3`, `PDF`) with optional order-swap-invariant pairwise checks | `project?`, `inputs[]` (`{ type: "text"\|"page"\|"file", label?, text?, page?, path? }`), `questions[]` (`{ id, type: "noul"\|"choice"\|"score", instructions, options?, min?, max? }`), `minConfidence?` (default `0.85`), `swapVerify?` |

## Paths, dry runs and compact replies

- Path arguments (`project`, `outPath`, `path`, `fromProject`, `toProject`, `svgPath`, capture paths, ...) accept `file://` URLs; on Windows, WSL paths like `/mnt/c/Users/demo/proj` map to `C:\Users\demo\proj`.
- `dryRun: true` writes nothing: no page files, no `pages.json`, no checkpoints, no previews on disk. `create_page` ops are reported as `plannedPages`; an `atomic_edit` on a page that doesn't exist yet runs against an empty in-memory page (`simulatedPage: true`).
- A `strictBlocked` reply never carries an inline image. `includePngBase64: false` keeps the image out of the reply when `pngPath` already writes it.
- `atomic_inspect` with `summaryOnly: true` returns counts, pages and token names only; add `nodes`, `limit` or `offset` for summary rows.
- `atomic_open` and the `atomicUrl` of create/edit replies carry `&page=<pageId>` for pages other than `main`.
- **Offline Project Discovery (`atomic_inspect` `action: "discover"`):** Read-only, offline deterministic lookup over bounded local recent/agent/bound project metadata, pages, board sections, frames, and local thread titles (ignores missing, scratch, benchmark, ephemeral, history, and generated/sync copies; deduplicates by canonical path and `projectId` while preserving distinct `projectId`s with similar names). Returns ranked candidates with reasons, pages, and structured next-step reuse choices without inferring consent to write.
- **Duplicate New-Project Guard (`atomic_create`):** Before writing a brand-new project root, `atomic_create` checks for exact `projectId` or strong non-generic name matches in local projects. When matched, it returns `committed: false` (`blockedBy: "duplicate_project_guard"`) with zero writes, structured reuse choices (add a page via `atomic_page`, inspect/add moodboard references via `atomic_board`, add canvas frames or update shared style tokens via `atomic_edit`, or open in Atomic desktop via `atomic_open` for local app-only threads; when multiple projects match, requires inspecting candidates rather than auto-picking), and one explicit `allowNewProject: true` override for a distinct new project root. Skipped for `dryRun: true`, `ephemeral: true` / `projectKind: "benchmark"`, and existing projects/pages (creating a different empty folder with `overwrite: true` alone does not bypass the guard).

## Combined Frontier + Decision Tier (`visualCheck`, `returnPng: "on_fail"`, `atomic_decide`)

Atomic stays 100% offline unless you explicitly pass `visualCheck: true`, `returnPng: "on_fail"`, or call `atomic_decide`.

- **`returnPng: "on_fail"` on `atomic_create` & `atomic_edit`:** Renders the committed frame, runs a single batched Gemini Decision 2 check (`visual_hierarchy_clear`, `no_awkward_crop_or_clip`, `balanced_whitespace_and_alignment`, `looks_polished_not_slop`, `text_readable_at_glance`, `overall_craft_score`, plus borderline copy checks), and **suppresses the inline base64 PNG** (`pngSuppressedByVisualCheck: true`) when every binary `noul` check answers `"yes"` at `>= 0.85` confidence and no borderline string is flagged `"slop"`. Continuous `overall_craft_score` decimals are intentionally ignored by the gate so agents never Goodhart noisy decimals (`3.97` vs `4.00`) into extra frontier retry loops. If any binary check fails, confidence is `< 0.85`, or the Decision API is unavailable/unconfigured, the inline PNG is returned as normal.
- **`atomic_lint(visualCheck: true, allPages?: true)`:** Advisory-only visual check (never alters deterministic `ok` / `errorCount`). With `allPages: true`, renders up to 8 project pages from `pages.json` plus borderline strings in **one** batched Decision 2 call.
- **`atomic_decide`:** General-purpose single-call batched evaluator for frontier agents. Pass `inputs` (`text`, `page`, or `file` inside the project up to 20 MB) and custom `questions` (`noul`, `choice`, or `score`). Set `swapVerify: true` on 2-item pairwise `choice` questions to run both `(A, B)` and `(B, A)` and verify order-swap invariance.

Keys come from `GEMINI_DECISION_KEY_FILE` or `GEMINI_API_KEY` and are never logged. Spend is tracked per month in `<app data>/Atomic/decision-usage.json` (or `ATOMIC_DECISION_LEDGER`): warning at `$8`, hard stop at `$10`. Without a key, over cap, offline, or on error, Decision calls return `{ "ok": false, "fallback": true, "reason": "..." }`. `atomic --decision-status` prints key presence and spend; `atomic --decision-shadow manifest.json [--out report.json]` runs a batch and reports agreement against expected answers.

## Parent-relative coordinates

Coordinates are absolute canvas coordinates by default. Pass `relativeToParent: true` on `atomic_create`/`atomic_edit` (or `relative: true` on one op) and `x`/`y` of `add_frame`, `add_shape`, `add_path`, `add_text`, `add_image`, `add_isometric`, `insert_instance`, `import_svg` and `update_node` count from the parent frame's origin (an omitted `x`/`y` on a creation op means the origin):

```json
{ "relativeToParent": true, "ops": [
  { "op": "add_frame", "ref": "card", "x": 400, "y": 200, "width": 320, "height": 200 },
  { "op": "add_text", "parent": "card", "x": 24, "y": 24, "content": "Plan", "role": "headline" } ] }
```

`update_node` with `x`/`y` on a Frame and `cascadeChildren: true` moves its whole subtree by the same delta, like `moveBy`.

## `atomic_page`

| Action | Fields |
|---|---|
| `list` | returns `pages[]`: `id`, `name`, `kind`, `file`, `isMain`, `frameCount`, `layerCount` (every action returns this list) |
| `create` | `name`, `kind?` (`canvas`, `deck`, `guide`, `motion`, `board`) |
| `rename` | `page`, `name` (display name only; the id and file stay) |
| `reorder` | `page`, `index` (0-based) |
| `duplicate` | `page`, `name?` (fresh node uids) |
| `delete` | `page`; never `main` or the last page; a recovery copy goes to `.atomic-history/deleted-pages/` |
| `move` | `page`, `toProject`, `asName?`, `removeSource?` |
| `import_pass` | `fromProject`, `fromPage?` or `fromBranch?`, `asPage`, `kind?` |
| `synthesize` | `targetPage`, `sources: [{ page, frames?, offsetX?, offsetY? }]`, `gap?` (80), `kind?`, `replaceTarget?` |

`move` and `import_pass` bring the page's image assets, the components its instances use, and the source `style.json` custom palette tokens the target lacks (existing target tokens are never overwritten). `synthesize` copies each picked frame with its whole subtree under fresh ids and uids, lays frames without an offset left to right `gap` apart, keeps a source's layout shifted by `offsetX`/`offsetY` when given, and returns `frames[]`: `sourcePage`, `sourceFrame`, `newFrameId`, `newFrameUid`, `x`, `y`.

## `atomic_board` (Moodboard)
World coordinates; omitted `x`/`y` find a free spot. Colours take `#RRGGBB` or `yellow | green | blue | red | dark | purple | white`. Ids come from `inspect` or from earlier results (an image's id is its reference file name).
- `inspect` → `placements`, `stickies`, `sections`, `connectors`, `strokes` (count) + `strokeList`, and `references` (with `placed`).
- `add_sticky` (`text`, `x?`, `y?`, `w?`, `h?`, `color?`) · `add_section` (`title`, `x?`, `y?`, `w?`, `h?`, `tint?`)
- `add_image` (`path` to a local PNG/JPEG/WebP/GIF, `title?`, `x?`, `y?`, `w?`): imports into `references/` + `atomic.json` if new, then places it without overlap at its own aspect ratio.
- `connect` (`from`, `to`, `label?`) · `add_stroke` (`points: [[x, y], …]`, `color?`, `width?` default 5, `opacity?`; decimated to ≥ 2.5 apart, ≤ 512 points, ≤ 512 strokes)
- `update` (`id`, any of `x`, `y`, `w`, `h`, `text`, `title`, `color`, `tint`, `label`): moving a section carries what it encloses; strokes move but don't resize.
- `delete` (`id`): connectors, items, strokes; deleting an image also drops it from the project's references.
- `batch` (`ops: [{ action, … }]`): all-or-nothing, writes `board.json` once. A single action answers flat (`{ id, kind, counts }`), a batch with `results[]`.

## Supported `ops` inside `atomic_create` & `atomic_edit`
- **Coordinate System (IMPORTANT):** All node `x`/`y` coordinates are **absolute canvas coordinates** (NOT parent-relative). If a Frame is at `x: 440, y: 0`, children inside it start at `x: 464, y: 24`. For `add_path`, `x`/`y` are added onto the coordinates in `d` (pass `x: 0, y: 0` when `d` already uses absolute coordinates).
- **Structure, Pages & Content:** `create_page` (`name`, `kind`: `canvas | brand-guide | motion | deck | board`), `add_frame` (inner child frames preserve fills/shaders under `transparent: true`; only top-level root frames become transparent), `add_shape` (`kind`/`shape`: `Rectangle | Circle | Ellipse | Line`, `width`, `height`, `fill: "none"` for stroke-only, `radius`/`cornerRadius`, `stroke`: `{ color, width }` OR `"accent"` + `strokeWidth`), `add_path` (`d`, `trimStart`, `trimEnd`), `add_text` (`content` supports live `{token.<name>}` placeholders like `{token.accent}` that auto-update on `set_token`, `role`, `family` [10 bundled fonts: `DM Sans`, `Fraunces`, `IBM Plex Mono`, `Inter`, `JetBrains Mono`, `Source Code Pro`, `Source Sans 3`, `Source Serif 4`, `Space Grotesk`, `Space Mono`, plus `<project>/fonts/`; a new project's starter rules ban `DM Sans`, `Inter` and `Space Grotesk`; UI symbols a family lacks fall back to the other bundled fonts, and `▾ ▸ ▴ ◂ ✓ ✕` are drawn as vectors when no bundled font has them], `fontSize`, `weight`, `lineHeight`, `letterSpacing` in `em` (`-0.5..=2.0`), `align`, `valign`, `case`, `decoration`, `maxWidth`, `boxMode`), `add_image` (renders live even during `dryRun: true`), `import_svg` (`svg` or `svgPath`, `x?`, `y?`, `width?`, `height?`, `label?`, `snapToTokens` default `false`, `preserveStrokes` default `true`), `add_isometric`, `boolean_op` (`operation`: `union|subtract|intersect|exclude`, `nodes`: `[...]`, `label?`), `outline_node` (idempotent on already-outlined vector paths), `set_mask`, `duplicate_node` (`target`, `label?`, `x?`, `y?`, `dx?`, `dy?`, `ref?`), `update_node` (`target`/`id`/`uid`, `width`, `height`, `x`, `y`, `moveBy`: `[dx, dy]` or `{ x, y }` [cascades to children when moving a Frame], `cascadeChildren` [with `x`/`y` on a Frame, moves its children by the same delta], `fill`, `stroke`, `strokeWidth`, `radius`/`cornerRadius`, `trimStart`, `trimEnd`, `gradient`, `shader`, `fills`, `strokes`, `effects`, `protoBind`, `content`, `role`, `family`, `fontSize`, `weight`, `lineHeight`, `letterSpacing`, `align`, `maxWidth`), `delete_node`, `set_flow` (`axis`/`direction`: `horizontal|vertical`, `gap`/`padding` accept numbers or spacing tokens), `align_nodes`.
- **Gradients, Shaders & High-Craft Glow Recipes (USE THESE FOR DEPTH & LUMINOUS UI):**
  - `gradient`: `{ "radial": false, "degrees": 160, "stops": [{ "offset": 0, "color": "#A8F06B99" }, { "offset": 1, "color": "transparent" }] }` (supports `#RRGGBB`, `#RRGGBBAA` alpha hex, `"transparent"`, core roles, AND custom palette tokens like `surface_2` — works identically in static PNG and 60fps MP4/MOV motion!).
  - `shader` (or `finish`): `flat`, `grain-gradient` (alias `grain`, `film-grain`), `perlin-noise` (alias `noise`), `simplex-noise`, `paper-texture`, `static-radial-gradient`, `mesh-gradient`, `risograph`, `stipple`, `halftone-dots`, `bayer-dither`, `crt-scanlines`, `chromatic-glass`, `alloy`, `prism`, `flare`, `ember`. Pass `shaderParams: { tint: "accent", intensity: 0.85, scale: 1.0, lightDeg: 45 }` (accepts `style.json` color tokens for `tint`, and animates `lightDeg` smoothly across motion keyframes for metallic/glass specular sweeps!).
  - **Luminous Outer Glows (Figma-grade neon halos on UI boxes, buttons, playheads & icons):** Any filled frame, shape, or stroke with `shadow` or `effects: [{ "kind": "drop-shadow", ... }]` automatically routes through Atomic's GPU Gaussian renderer with dual-pass bloom on centered glows (`x: 0, y: 0`). For a glowing Cobalt prompt box or accent playhead, use `effects: [{ "kind": "drop-shadow", "x": 0, "y": 0, "blur": 28, "spread": 2, "color": "accent_2", "opacity": 0.72 }]` (stack two `drop-shadow` layers — e.g. tight `blur: 10, opacity: 0.75` + wide `blur: 40, spread: 4, opacity: 0.45` — for rich cinema-grade bloom without helper rectangles!). Also supports `[{ "kind": "blur", "radius": 28 }]`.
  - **Live Token Captions on Brand Guides:** Set swatch hex text to `"{token.accent}"` (or `"{token.bg}"`, `"{token.accent_2}"`, `"{token.spacing.m}"`) so a single `set_token` edit updates BOTH every fill/stroke/glow AND the printed hex caption across all pages automatically!
- **Text Alignment & Rotation:** Pass `width` (or `maxWidth`) with `align: "center" | "right"` to center/right-align text directly inside that box (e.g. `x: 0, width: 1080, align: "center"` centers cleanly across a 1080px poster!). `rotation` or `rotationDeg` rotates any shape/path/text.
- **Tokens & Slate Hints:** `set_token` (`role` / `token` / `key` + `value`): core palette (`bg..danger`), custom color tokens (`accent_2`, `icon_primary` -> any `#RRGGBB` hex), spacing tokens (`spacing.s`, `spacing.m`, `spacing.l` -> numbers usable in `flow.gap`/`flow.padding`), typography (`typography.<role>.family|size_px|weight|line_height|tracking`), `layout.*`, `motion.enter_frames|curve|spring_*`.
- **Interactive Stateful Prototypes:**
  - `set_proto_vars`: `{ "op": "set_proto_vars", "vars": { "selectedPlan": "Pro", "termsAccepted": false } }`
  - `protoBind` (on any node/frame/text/instance): `{ "textVar"?: "{selectedPlan} · {selectedPrice}", "visibleWhen"?: "termsAccepted", "selectedWhen"?: "selectedPlan == Pro", "stateVar"?: "mode", "disabledWhen"?: "!termsAccepted" }` (`visibleWhen` on a Frame hides all its children cleanly; `textVar` updates auto-reflow parent flow frames).
  - `set_motion`: `{ "op": "set_motion", "target": "...", "trigger": "tap", "targetFrame"?: "Review", "setVars"?: {...}, "toggleVar"?: "termsAccepted", "when"?: "termsAccepted" }`
  - Conditions support `var`, `!var`, `a == b`, `a != b`, `&&`, `||` (unquoted values). Export clickable viewer via `atomic_render(format: "prototype_html")` (opens on Screen 1 automatically) or render any state via `atomic_render(format: "png", protoState: { ... })`.
- **Components (`❖`):** `create_component` (`frame` or `fromFrames: [...]`, `name`, `variantProp?`, `props?: [{ "name": "title", "kind": { "type": "text" }, "default": "..." }]` — returns `components` list with exact `id` in response!), `update_component`, `insert_instance` (`componentId`, `x`, `y`, `parent`, `label?`, `variant?`, `props?` — text props automatically bind to template Text layers whose label or `partId` matches the prop key case-insensitively!), `set_instance_props`, `reset_instance`, `push_overrides`, `detach_instance`, `reset_slot`.
- **Vessels, Datasets & Taste Bank:** `instantiate_vessel`, `bind_dataset`, `set_deck_manifest`, `sync_taste_bank`.
- **Starter layouts:** `{ "op": "instantiate_vessel", "vesselId": "brand-kit", "ref": "kit", "width": 1440, "height": 900, "slots": { "name": "Kestrel Audio" } }`. Starters: `brand-kit`, `app-screen`, `settings`, `data-view`, `poster`. Use one for an ordinary job, then change it to fit the brief. Skip it when the brief asks for something unusual. Fill or delete everything in the reply's `starters[].unfilled`. Slots and arrangements: `atomic://docs/ops` or `atomic://docs/vessels`.
- **Unknown-field diagnostics:** ops with unrecognized keys return actionable `warnings` so mistakes are caught immediately.

## Human Taste Pins, Non-Destructive Branches & Review Gates
- Manual GUI edits automatically pin changed properties in `Node.tastePins.props`.
- Headless `atomic_edit` on `main` fails closed (`committed: false`, `errorCode: "TASTE_PINNED"`) if any human-pinned property would be overwritten.
- Pass `branch: "<slug>"` and `provenance: { actor, ticket?, runId?, summary? }` to propose changes in `.atomic-branches/<slug>.json` without touching `main`, then inspect or accept via `atomic_branch`.
- **Strict by default on branch edits & non-bypassable branch accept:** `atomic_edit` on a branch defaults to `strict: true` unless you explicitly pass `strict: false` or `draft: true` (drafts stay clearly marked `draft: true`). `atomic_branch` `action: "accept"` ALWAYS evaluates deterministic lint AND branch-delta Kit Voice checks on the **merged scene and target style BEFORE committing** and cannot be bypassed via `draft: true` or `strict: false`; if lint or voice policy fails, `main` is not mutated, the branch stays `pending`, and an actionable `LINT_BLOCKED` or `VOICE_POLICY_BLOCKED` payload with `lint` and `voiceCheck` is returned.
- **Offline trusted local Kit Voice integration:** At explicit MCP boundaries (`atomic_create`, `atomic_edit`, `atomic_branch` `accept`, and `atomic_lint` — never during continuous UI lint), Atomic checks eligible user-facing copy offline via the local CLI set in `ATOMIC_VOICE_CLI` (an absolute path; never `PATH`, the home folder, project config, or tool args; nothing runs or is reported when it is not set) with fixed args `voice check --mode longform --json -` over stdin, bounded input/output, hard timeout, and sensitive-match redaction. Code samples, human-pinned copy (`tastePins`), moodboard notes, and `declaredBreak` exceptions are excluded; `atomic_edit` and `atomic_branch` `accept` baseline against unchanged copy so unrelated edits stay usable. `voiceCheck` preserves distinct statuses (`passed`, `warnings_only`, `partial`, `policy_failure`, `no_relevant_copy`, `unavailable`, `malformed`, `timed_out`) plus `policyVersion`, `lines`, `nodeIds`, `labels`, and `reviewCoverage.unverified` even in compact results.
- **Saved != ready for external handoff:** All `atomic_create`, `atomic_edit`, and `atomic_branch` results return `saved`, `readyForExternalHandoff: false`, and `reviewRequirements`. Saving locally, passing lint/voice, or a model liking a render never certifies external handoff — agents must verify actual project-specific references and brand rules, run an independent screenshot audit on rendered PNGs, name any missing evidence (such as unavailable voice CLI or missing references), and fix blocked results.

## Concurrency Guard & Live Per-Actor Presence Cursors
- **Concurrency & CAS (`stateHash` / `expectedStateHash`):** Live `main` edits (`atomic_edit`) and `atomic_branch` `accept` acquire a bounded project `SaveLock` before reading both the target page file and shared `style.json`, and verify a SHA-256 `stateHash` before committing so concurrent headless writers cannot silently overwrite each other. Pass `expectedStateHash` from a prior `atomic_inspect`/`atomic_edit` to fail closed with `errorCode: "CONFLICT"` (`retryable: true`) if either the page or shared `style.json` changed in between.

### Reporting live focus from an external client

Run the editor and `atomic --mcp /path/to/project` from the same build. Keep **one stdio connection per agent** open. Reuse the same `provenance.actor` and `runId` on each call. A new server process starts a new session even with identical names. Use short public labels only. Presence lives in local, expiring `.atomic-session/cursors/` files, independent of Local Session. It does not change project files, undo, exports or Vault.

Use `atomic_inspect` with the following arguments when the agent actually focuses on a layer. Replace the example label with a unique layer label, node ID or UID on the open page.

```json
{"action":"presence","select":"Hero","operation":"type","provenance":{"actor":"Codex","runId":"poster-a"}}
```

If the client knows a real world-space point inside that layer, include `"point":[x,y]` in that call. Send the next measured point when focus changes. Keep `select` and the operation stable during a single interaction. Without a point, Atomic anchors at the top right of the first target. A point alone or `"bounds":[x0,y0,x1,y1]` can report unbound focus and will snap. For a pending branch, pass its `branch` slug. Branch focus snaps. Use `page` for a named page. Operations are `select`, `draw`, `type`, `fill`, `resize`, `animate` and `comment`. Never send invented points, intermediate text or progress calls. A repeated sample only renews its lifetime. Clear focus with the same identity.

```json
{"action":"presence","clear":true,"provenance":{"actor":"Codex","runId":"poster-a"}}
```

- **Working** shows reported focus. The editor uses the native 115 ms arrival duration and cubic ease-out on a straight line between fresh points on the same unchanged single target, within 540 ms and at most 160 world units and 160 screen points apart. Other jumps snap. Focus defaults to 10 seconds and commit records to 12 seconds. `ttlMs` accepts 1500–30000 ms.
- **Proposal** marks a saved branch edit. Accepting it reports only the resulting main changes. Branch comparison suppresses motion and split view hides the overlay.
- **Applied** comes only from successful main `atomic_create`, `atomic_edit` or `atomic_branch` accept calls. The loaded page and style must match the saved revision chain, and the target must still match the saved node. Unsaved local edits hide applied feedback. A batch gets simultaneous fading edges at final world bounds for 540 ms, using the native agent duration and cubic ease-out. Counts distinguish additions from edits. Mixed operations use a generic check. Deletions, hidden layers, no-ops and token-only changes without a changed visible node get no substitute target. Failed, blocked and dry-run writes publish no new cursor. A post-save render error may still leave a saved file.
- **Limits** include eight visible bounds per event, four recent receipts per actor, 24 animated outlines and 12 pointers. Bounds are axis-aligned layer bounds clipped by ancestor frame boxes. They exclude visual effects and do not trace pixels or masks. The active editor checks the directory about every 350 ms, or 60 ms for one second after working samples. Focus samples may coalesce. Only receipts up to one second old can start motion. First observation, reopening, page changes and Reduce Motion use static feedback. There is no replay of missed steps or synthetic activity between reports.

## Node Targeting Priority
Every `target` or `parent` accepts:
1. Batch `ref` from the same `ops` array (e.g. `"hero"`)
2. Runtime `nodeId` (e.g. `"n100000002"`)
3. Stable 32-hex `uid` (survives reloads and Slate `atomic_link`)
4. Unique layer label (errors cleanly with disambiguating `nodeId`s if ambiguous)
