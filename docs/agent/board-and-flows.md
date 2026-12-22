# Pages, branches, flows, boards, prototypes and exports

How to organise a project and get work out of it. Every field comes from `src/mcp.rs`, `src/pages.rs`, `src/branches.rs`, `src/journey.rs`, `src/prototype.rs` and `src/moodboard.rs`.

## Pages

A project folder holds one `atomic.json` (page id `main`), plus any number of pages in `pages/<slug>.json`. All pages share one `style.json`, its components and `flow.json`. Keep related deliverables as pages of one project rather than separate project folders.

| Page kind | `pageKind` / `kind` values accepted |
|---|---|
| `canvas` (default) | anything not listed below |
| `board` | `board`, `moodboard`, `whiteboard`, `references`, `figjam` |
| `deck` | `deck`, `slides`, `presentation` |
| `brand-guide` | `brand-guide`, `guide`, `style-guide`, `brandguide` |
| `motion` | `motion`, `slate`, `video`, `animation` |

**Create a page and fill it in one call:**
```json
{ "name": "atomic_create", "arguments": { "project": "launch-kit", "page": "Brand guide", "pageKind": "brand-guide", "strict": true,
  "ops": [ { "op": "add_frame", "label": "Colour", "x": 0, "y": 0, "width": 1440, "height": 900, "fill": "bg", "frameClass": "reading" } ] } }
```
The page id is a slug of the name (`brand-guide`). If that id is taken, Atomic adds `-2`, `-3` and so on. Calling it again on an existing page fails unless you pass `overwrite: true`; to change a page that exists, use `atomic_edit` with `page`. When the project does not exist yet, `preset` picks its starting style.

**Edit, inspect, lint, render or open a page:** pass `page` (its id or name) to `atomic_edit`, `atomic_inspect`, `atomic_lint`, `atomic_render`, `atomic_open` or `atomic_isometric`. Without `page`, they work on `main`.

**Manage pages with `atomic_page`:** `list`, `create`, `rename`, `reorder`, `duplicate` and `delete` pages; `move` a page (with its assets, components and missing palette tokens) into another project. To compare and merge passes, `import_pass` pulls a page or branch from another project onto a sibling page, then `synthesize` cherry-picks frames from those pages onto one:
```json
{ "name": "atomic_page", "arguments": { "project": "launch-kit", "action": "import_pass", "fromProject": "launch-kit-alt", "fromBranch": "bold-type", "asPage": "pass-a" } }
{ "name": "atomic_page", "arguments": { "project": "launch-kit", "action": "synthesize", "targetPage": "Final",
  "sources": [ { "page": "pass-a", "frames": ["Hero"] }, { "page": "pass-b", "frames": ["Pricing"] } ] } }
```
Full fields: [mcp-reference.md](mcp-reference.md#atomic_page).

## Taste pins and branches

When a person edits a layer by hand in Atomic, the changed properties are pinned on that node (`tastePins.props`, for example `"fill"` or `"flow.padding"`). A whole node can be pinned too (`tastePins.node`).

An `atomic_edit` on `main` that would overwrite a pinned property is refused and nothing is written:
```text
{ "committed": false, "errorCode": "TASTE_PINNED", "tasteConflicts": [ … ] }
```
You then have two choices:
- **Propose instead:** pass `branch: "<slug>"`. The edit goes to `.atomic-branches/<slug>.json` and `main` stays as it is. Later edits to the same branch build on it. On a branch, `strict` also defaults to `true`; pass `draft: true` to save a rough draft.
- **The person asked for exactly this change:** pass `userDirected: true` to write through the pins.

```json
{ "name": "atomic_edit", "arguments": { "project": "launch-kit", "branch": "warmer-cta",
  "provenance": { "actor": "design-agent", "summary": "Warmer CTA colour and copy" },
  "ops": [ { "op": "update_node", "target": "CTA", "fill": "accent_2" } ] } }
```
`provenance` is `{ actor, ticket?, runId?, summary? }`. When you leave it out, `actor` defaults to `agent`.

### `atomic_branch`
| `action` | Needs | Returns |
|---|---|---|
| `list` (default) | | `branches` |
| `diff` | `branch` | `addedNodes`, `updatedNodes` (with `changedProps`), `styleDiff.palette`, `tasteConflicts`, `lint` |
| `accept` | `branch`; `acceptPinnedOverrides` (default `false`) | merges by node `uid`, writes a `checkpoint`, keeps the person's pinned values unless `acceptPinnedOverrides: true` |
| `dismiss` | `branch` | `dismissed: true` |

```json
{ "name": "atomic_branch", "arguments": { "project": "launch-kit", "action": "diff", "branch": "warmer-cta" } }
```
To look at a branch before accepting it, render it: `atomic_render` with `branch: "warmer-cta"`.

## User flows (`flow.json`)

### `atomic_flow_inspect`
Takes `project`, and optionally `lint`, `script` and `checkScent`. Returns the flow graph, the frames it links to, aliases and capture slots.

### `atomic_flow_edit`
| Argument | Shape |
|---|---|
| `title` | string |
| `upsertNodes` | `[{ id, kind, title, subtitle?, frameUid?, route?, x?, y? }]` (`label` is accepted for `title`); `kind` is `frame`, `capture`, `decision` or `note`. Captures already attached stay when the upsert leaves them out |
| `removeNodes` | `[id]`; aliases that point at removed nodes are dropped too |
| `upsertEdges` | `[{ id, from, to, label?, kind? }]`; `kind` is `normal` (default) or `error` |
| `removeEdges` | `[id]` |
| `upsertBranches` | `[{ id, label, collapsed?, nodeIds? }]`: groups that fold off the main path |
| `removeBranches` | `[id]` |
| `setAliases` | `{ alias: nodeId }`; a `null` value removes the alias |
| `dryRun` | bool |

```json
{ "name": "atomic_flow_edit", "arguments": { "project": "launch-kit", "title": "Checkout",
  "upsertNodes": [
    { "id": "cart", "kind": "frame", "title": "Cart", "frameUid": "3f9c0d6b2a7e4c1d9b8a7f6e5d4c3b2a", "x": 0, "y": 0 },
    { "id": "pay", "kind": "decision", "title": "Card valid?", "x": 320, "y": 0 },
    { "id": "fail", "kind": "note", "title": "Show inline error", "x": 320, "y": 200 } ],
  "upsertEdges": [
    { "id": "e1", "from": "cart", "to": "pay" },
    { "id": "e2", "from": "pay", "to": "fail", "label": "declined", "kind": "error" } ],
  "setAliases": { "checkout": "cart" } } }
```

### `atomic_flow_attach_captures`
Copies screenshots of the built product into `.atomic-captures/` (which git ignores) and attaches them to flow nodes, so the design and the built screen can be compared side by side.

```json
{ "name": "atomic_flow_attach_captures", "arguments": { "project": "launch-kit", "captures": [
  { "nodeId": "cart", "mode": "light", "path": "shots/cart-light.png" },
  { "nodeId": "cart", "mode": "dark", "path": "shots/cart-dark.png" } ] } }
```
For one capture, you can pass `nodeId`, `path` and `mode` directly. `mode` is `light` (default) or `dark`.

Export the whole flow as one HTML file with `atomic_render` and `format: "journey_html"`.

## Boards (`atomic_board`)

Board pages and the Mood tab are a whiteboard stored in `<project>/board.json`. `atomic_board` reads and edits it. Each write shows up in an open Atomic window as one undo step. A `batch` applies many actions and writes once; if any action fails, nothing is written.

| `action` | Fields | Defaults and notes |
|---|---|---|
| `inspect` (default) | | returns `counts`, `placements` (with reference titles), `stickies`, `sections`, `connectors`, `strokeList`, and `references` (with a `placed` flag) |
| `add_sticky` | `text`, `color`, `x`, `y`, `w`, `h` | 200 × 200; colour `#FFB84D` |
| `add_section` | `title`, `tint`, `x`, `y`, `w`, `h` | 640 × 420; tints rotate through `#2E90FF`, `#34E89E`, `#FFB84D`, `#B38CFF` |
| `add_image` | `path` (local PNG, JPEG, WebP or GIF), `title`, `x`, `y`, `w`, `h` | needs a saved project. The image is added to the project's references (title up to 88 chars) and gets a checkpoint. Height follows the image's aspect ratio when only `w` is given. The item's id is the reference file name |
| `connect` | `from`, `to`, `label` | two existing items that are not strokes |
| `add_stroke` | `points` (`[[x,y],…]` or `[{x,y},…]`), `color`, `width`, `opacity` | colour `#F4F5F7`, width 5, opacity 1; at least 2 points 2.5 apart; up to 512 strokes of 512 points |
| `update` | `id` plus any of `x`, `y`, `w`, `h`, `text` (sticky), `title`/`text` (section), `color`/`tint`, `label` (connector) | strokes move but don't resize; images have no colour |
| `delete` | `id` | deleting an image also removes its reference from the project |
| `batch` | `ops: [{ action, …fields }]` | 1–512 actions; `inspect` and `batch` can't go inside a batch |

**Colours** are `#RRGGBB`, or one of the names `yellow` (or `orange`), `green`, `blue`, `red`, `dark` (or `black`), `purple` (or `violet`), `white`.
**Placement:** when `x` and `y` are both missing, the item goes in the next free spot beside what is already on the board.
**Ids** come from `inspect` or from earlier results. Write responses return `committed`, `results` (one per action, with the new `id`), `checkpoint` and `counts`.

```json
{ "name": "atomic_board", "arguments": { "project": "launch-kit", "action": "batch", "ops": [
  { "action": "add_section", "title": "Hero directions", "x": 0, "y": 0, "w": 1200, "h": 700, "tint": "blue" },
  { "action": "add_image", "path": "refs/hero-a.png", "title": "Direction A", "x": 40, "y": 80, "w": 360 },
  { "action": "add_sticky", "text": "Warmer light, less chrome", "color": "yellow", "x": 440, "y": 80 },
  { "action": "add_stroke", "points": [[40, 520], [220, 560], [400, 520]], "color": "red", "width": 6 }
] } }
```
```json
{ "name": "atomic_board", "arguments": { "project": "launch-kit", "action": "connect", "from": "<sticky id>", "to": "<image id>", "label": "prefer" } }
```

When Atomic loads `board.json`, it clamps bad values: numbers that aren't finite, sides under 40 px, text over 4000 characters, links whose ends are gone, and more than 2048 items.

## Interactive prototypes

1. **Variables:** set them with the `set_proto_vars` op.
   ```json
   { "op": "set_proto_vars", "vars": { "selectedPlan": "Pro", "termsAccepted": false } }
   ```
2. **Bindings:** add `protoBind` to any node, frame, text or instance.

   | Key | Effect |
   |---|---|
   | `textVar` | live text template: `"{selectedPlan} · {selectedPrice}"` |
   | `visibleWhen` | shows the node only when the condition is true; on a frame, hides all its children |
   | `disabledWhen` | dims the node and blocks taps |
   | `selectedWhen` | switches an instance's `state` between `selected` and `default` |
   | `stateVar` | a variable whose value sets the instance's `state` |

   ```json
   { "op": "update_node", "target": "Pay button", "protoBind": { "disabledWhen": "!termsAccepted" } }
   ```
3. **Interactions:** use the `set_motion` op with `trigger: "tap"`, plus `targetFrame`, `setVars`, `toggleVar` and `when` ([ops-reference.md](ops-reference.md#set_motion)).
   ```json
   { "op": "set_motion", "target": "Terms checkbox", "trigger": "tap", "toggleVar": "termsAccepted" }
   ```
4. **Conditions** can be `var` (truthy), `!var`, `var == value`, `var != value`, or join those with `&&` or `||`. Values are written without quotes.
5. **Export or check:**
   - `atomic_render` with `format: "prototype_html"` writes one clickable HTML file that opens on the first screen. Default path: `.atomic-generated/prototype.html`.
   - `atomic_render` with `format: "png"` and `protoState: { "termsAccepted": true }` renders one state without saving it.
   - `atomic_open` with `proto: true` opens the live player.

## Exports (`atomic_render` `format`)

| `format` | Output | Key arguments |
|---|---|---|
| `png` (default) | inline PNG, plus a file when `pngPath` is set | `select`, `scale`, `transparent`, `protoState`, `slateInbox`, `allowFlatFallback` |
| `webp` | file | `outPath` required |
| `svg` | inline SVG, or a file at `outPath` | `select` |
| `txt` | plain ASCII art | `asciiCols` 16–240 (default 72), `asciiStyle` `classic`, `dense`, `blocks`, `braille` |
| `ansi` | ASCII art with ANSI colour | same as `txt` |
| `ascii_svg` | ASCII art as SVG | same as `txt`; `transparent` drops the background |
| `tsx` | typed React component | `componentId`, or `select` an instance; falls back to the selection's geometry |
| `dtcg` (`json`) | design tokens (DTCG JSON) | `outPath` |
| `deck_html` | deck bundle | `outPath` (default `.atomic-generated/deck.html`), `syncedPdf` |
| `journey_html` | flow map with captures | `outPath` (default `.atomic-generated/journey.html`) |
| `prototype_html` | clickable prototype | `outPath` (default `.atomic-generated/prototype.html`) |
| `mov`, `mp4`, `gif`, `webm` | video | see [shaders-and-motion.md](shaders-and-motion.md#motion-timelines) |

```json
{ "name": "atomic_render", "arguments": { "project": "launch-kit", "format": "txt", "select": "Pricing card", "asciiCols": 96, "asciiStyle": "braille" } }
```
```json
{ "name": "atomic_render", "arguments": { "project": "launch-kit", "format": "tsx", "componentId": "c_plancard", "outPath": "src/PlanCard.tsx" } }
```
When there is no `outPath`, text formats come back inline (`ascii`, `svg`, `tsx`, `tokens`).

## Opening work in Atomic

`atomic_open` takes `project`, `page`, `frame`, `tab` (`design`, `system`, `mood`, `flows`, `exports`, `versions`) and `proto`. It opens Atomic if needed and returns an `atomicUrl` (`atomic://open?...&page=<pageId>`) that you can give to the person.

```json
{ "name": "atomic_open", "arguments": { "project": "launch-kit", "page": "brand-guide", "frame": "Colour", "tab": "design" } }
```
