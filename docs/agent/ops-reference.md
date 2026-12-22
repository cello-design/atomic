# Atomic ops reference (`atomic_create` / `atomic_edit`)

Every op that `apply_ops` in `src/mcp.rs` accepts: 40 in all. Each one goes in the `ops` array of `atomic_create` or `atomic_edit` and runs inside one transaction. If any op fails, nothing is written.

```json
{ "project": "launch-kit", "strict": true, "ops": [ { "op": "add_frame", "ref": "card", "x": 0, "y": 0, "width": 480, "height": 320 } ] }
```

## Rules every op follows

- **Coordinates are absolute canvas coordinates.** A child of a frame at `x: 440` starts at `x: 464` when it has 24 px padding. For `add_path`, `x`/`y` are added to the coordinates in `d`. To place children relative to their parent instead, pass `relativeToParent: true` on the call or `relative: true` on the op ([mcp-reference.md](mcp-reference.md#parent-relative-coordinates)).
- **Targets** (`target`, `parent`, `nodes`, `targets`, `frame`, `fromFrames`, `targetFrame`) resolve in this order:
  1. a `ref` set earlier in the same `ops` array
  2. a runtime node id (`n100000002`)
  3. a stable 32-hex `uid`
  4. a unique layer label. If two layers share the label, you get an error that names a node id to use instead.
- **`ref`** names the node an op creates, so later ops in the batch can point at it.
- **Colours** anywhere (`fill`, `stroke`, shadow `color`, gradient stops) accept a palette role (`bg`, `surface`, `ink`, `muted`, `accent`, `on_accent`, `border`, `danger`), a custom colour token (`accent_2`), `#RRGGBB`, `#RRGGBBAA`, `transparent` or `none`.
- **Unknown fields:** on `add_frame`, `add_shape`, `add_path`, `add_text`, `update_node`, `set_token` and `import_svg`, any key the op does not read comes back in `warnings` (`ops[0] (add_text) ignored unrecognized field(s): colour`). Other ops ignore unknown keys without a warning.
- Unknown op names fail the batch: `Unsupported op '<name>' at ops[<i>]`.

## Shared appearance fields

`add_frame`, `add_shape`, `add_path`, `add_text`, `add_image` and `update_node` all read these fields (`apply_appearance_props`):

| Field | Type | Notes |
|---|---|---|
| `cornerRadius` / `radius` | number ≥ 0 or `null` | `null` resets to 0 |
| `stroke` | colour string, `{ color, width }`, or `null` | string form uses `strokeWidth` (default `1.5`); width 0–128 |
| `strokeWidth` | number 0–128 | alone, it changes the width of an existing stroke; `0` removes it |
| `opacity` | number | clamped to 0–1 |
| `shadow` | `{ x, y, blur, spread, color, opacity }` or `null` | defaults `x 0, y 8, blur 18, spread 0, color "#000000", opacity 0.24` |
| `rotationDeg` / `rotation` | number | stored modulo 360 |
| `hidden`, `locked` | bool | |
| `clipContent` | bool | frames clip their children |
| `isMask` | bool | ignored on frames |
| `frameClass` | `"reading"`, `"message"` or `null` | lint rules per class |
| `declaredBreak` | string or `null` | the reason for an intentional rule break |
| `draft`, `explore`, `section`, `winner` | bool | workflow flags |
| `gradient` | ramp or `null` | `{ "radial": false, "degrees": 160, "stops": [{ "offset": 0, "color": "…" }, …] }`, 2–6 stops; `angle`/`angleDeg` alias `degrees`, `at`/`position` alias `offset` |
| `trimStart`, `trimEnd` | number 0–1 | partial path draw (line reveals) |
| `protoBind` | object or `null` | `{ textVar, visibleWhen, selectedWhen, stateVar, disabledWhen }` |
| `mesh` | mesh, preset or `null` | `{ "rows": 2, "cols": 2, "points": [{ "x": 0, "y": 0, "color": "accent" }, …] }` (2–4 rows and columns, `rows × cols` points listed row by row, `x`/`y` 0–1), `{ "preset": "liquid_glass" }` or `"synthwave_horizon"`; presets `liquid_glass`, `solarpunk_mist`, `synthwave_horizon` |
| `fills` | array of fill layers | `{ "kind": "solid", "color" }`, `{ "kind": "gradient", "ramp" }`, `{ "kind": "image", "asset" }`, `{ "kind": "mesh", "mesh" }`, `{ "kind": "shader", "finish", "params" }`; each may set `opacity`, `blend`, `visible` |
| `strokes` | array of stroke layers | `{ color, width, align: "inside"\|"center"\|"outside", opacity, visible, dash: [..] }` |
| `effects` | array of effect layers | `{ "kind": "drop-shadow"\|"inner-shadow", x, y, blur, spread, color, opacity }`, `{ "kind": "blur", "radius" }`, `{ "kind": "shader", "finish", "params" }`; `layerOpacity`, `visible` |

The shape ops and `update_node` also read `fill`, `blend`, `shader`/`finish`, `shaderParams` (including `phase` for reflection loops), `wgsl`, `lightDeg` and `clearancePx`. Shader, mesh and motion details: [shaders-and-motion.md](shaders-and-motion.md).

```json
{ "op": "add_shape", "label": "Badge", "kind": "Circle", "x": 0, "y": 0, "width": 96, "height": 96, "mesh": { "preset": "liquid_glass" } }
```

---

## Structure and pages

### `create_page`
Adds a page to the project's page manifest when the batch commits (never on `dryRun`, where it shows up in `plannedPages`). A page with that name already there is skipped with a warning. Needs a saved project folder.

| Field | Type | Default |
|---|---|---|
| `name` | string, required | |
| `kind` | `canvas`, `board`, `deck`, `brand-guide`, `motion` | `canvas` |

```json
{ "op": "create_page", "name": "Launch motion", "kind": "motion" }
```
To create a page and fill it in one call, pass `page` and `pageKind` to `atomic_create` instead ([board-and-flows.md](board-and-flows.md#pages)).

### `apply_preset`
Swaps in a preset's tokens and re-outlines all text.

| Field | Values | Default |
|---|---|---|
| `preset` | `editorial_warm`, `paper_light` (`paper_daylight`, `paper`), `studio_slate` (`slate`), `atomic_brand` (`brand`) | `editorial_warm` |

```json
{ "op": "apply_preset", "preset": "studio_slate" }
```

## Drawing

### `add_frame`
| Field | Type | Default |
|---|---|---|
| `x`, `y` | number | `0` |
| `width`, `height` | number | both needed to set a size |
| `label` | string | frame title |
| `parent` | target (frame) | top level |
| `fill` | colour | |
| `flow` | auto layout object, see `set_flow` | none |
| plus shared appearance fields | | |

```json
{ "op": "add_frame", "ref": "card", "label": "Pricing card", "x": 0, "y": 0, "width": 360, "height": 480,
  "fill": "surface", "radius": 20, "frameClass": "reading",
  "flow": { "axis": "vertical", "gap": 16, "padding": 24 } }
```

### `add_shape`
| Field | Type | Default |
|---|---|---|
| `kind` / `shape` | `Rectangle`, `Circle`, `Ellipse` (`oval`), `Line` | `Rectangle` |
| `x`, `y` | number | `0` |
| `width`, `height` | positive number | both needed to set geometry |
| `label` | string (not `Frame`) | |
| `parent`, `fill`, `blend`, `shader`, `shaderParams`, `lightDeg`, `clearancePx` | | |

`Circle` uses `min(width, height)` as its diameter. `Line` draws from `(0,0)` to `(width,height)`. Use `fill: "none"` with a `stroke` for an outline.

```json
{ "op": "add_shape", "kind": "Circle", "label": "Status dot", "parent": "card", "x": 24, "y": 24, "width": 12, "height": 12, "fill": "accent" }
```

### `add_path`
| Field | Type | Default |
|---|---|---|
| `d` | SVG path data, required | |
| `x`, `y` | number, added to `d` | `0` |
| `scale` | number | `1` |
| `label`, `parent`, `fill`, `blend`, `shader`, `shaderParams`, `lightDeg`, `clearancePx` | | |

```json
{ "op": "add_path", "label": "Underline", "d": "M0 0 C40 -12 120 12 160 0", "x": 120, "y": 300,
  "fill": "none", "stroke": "accent", "strokeWidth": 3, "trimEnd": 1 }
```

### `add_text`
| Field | Type | Default |
|---|---|---|
| `content` | string, required | may hold `{token.<name>}` |
| `role` | type role (`display`, `headline`, `lower_third`, `body`, `caption`, `mono`) | `body` |
| `family` / `fontFamily` | font family | role's family |
| `fontPath` | path to a `.ttf`/`.otf`; registered and copied into `fonts/` | |
| `fontSize` / `sizePx` | 1–2000 | role size |
| `weight` / `fontWeight` | 100–1000 | role weight |
| `lineHeight` | multiplier 0.5–6 | role |
| `letterSpacing` / `tracking` | em, `-0.5..=2.0` (outside is an error) | role |
| `align` | `left`, `center`, `right`, `justify` | `left` |
| `valign` | `top`, `middle`, `bottom` | `top` |
| `decoration` | `none`, `underline`, `strike` | `none` |
| `case` | `none`, `upper`, `lower`, `title` | `none` |
| `boxMode` | `auto-width`, `auto-height`, `fixed` | `auto-width` |
| `maxWidth` / `width` | positive number; switches auto-width to auto-height | |
| `truncate`, `verticalTrim`, `autoOptical`, `detached` | bool | |
| `opticalSize` | positive number or `null` | |
| `label` | string | first 64 chars of `content` |
| `fill` | colour | `ink` |
| `x`, `y`, `parent` | | |

Setting a size, weight, line height or tracking marks the text `detached` from its role.

```json
{ "op": "add_text", "parent": "card", "content": "Pro plan", "role": "headline", "x": 24, "y": 56,
  "width": 312, "align": "left", "fill": "ink" }
```

### `add_image`
Copies a raster file into the project. It renders even during `dryRun`.

| Field | Type | Default |
|---|---|---|
| `path` | file path, required | |
| `x`, `y` | number | `0` |
| `width`, `height` | number | the image's own pixel size |
| `label` | string | `Image` |
| `fill` | colour behind the image | `surface` |
| `parent` | target (frame) | |

```json
{ "op": "add_image", "path": "refs/hero.png", "parent": "card", "x": 24, "y": 120, "width": 312, "height": 180, "radius": 12 }
```

### `import_svg`
| Field | Type | Default |
|---|---|---|
| `svg` or `svgPath` | SVG markup or a file path, one required | |
| `x`, `y` | offset | `0` |
| `width`, `height` | fit the import to this box (aspect kept, strokes scaled) | native size |
| `label` | label; with several layers they become `label 1`, `label 2`, … | |
| `snapToTokens` | snap colours to the nearest palette role | `false` |
| `preserveStrokes` | keep strokes as strokes | `true` |
| `parent` | target | |

```json
{ "op": "import_svg", "svg": "<svg viewBox='0 0 24 24'><path d='M4 12h16' stroke='#000' stroke-width='2'/></svg>",
  "x": 24, "y": 24, "width": 24, "height": 24, "label": "icon/minus", "snapToTokens": true }
```

### `add_isometric`
Builds an isometric drawing inside a new frame. Pass a declarative `spec` (IsoSpec) or an isometric `svg`.

| Field | Type | Default |
|---|---|---|
| `spec` or `svg` | one required | |
| `palette` | iso palette overrides | style.json mapping |
| `parent` / `frame` | target | |
| `frameName` / `label` | frame title | |
| `x`, `y` | offset | `0` |
| `ref` | names the new frame | |

```json
{ "op": "add_isometric", "ref": "server", "frameName": "Rack", "x": 0, "y": 600, "svg": "<svg>…</svg>" }
```
The `atomic_isometric` tool takes the same `spec` and also renders the drawing.

### `register_font`
| Field | Type |
|---|---|
| `path` | font file, required |
| `family` | optional family name override |

```json
{ "op": "register_font", "path": "fonts/Display-Bold.otf", "family": "Display" }
```

### `add_reference`
Adds a reference file to the project with a `.source-map.json` sidecar that records where it came from.

| Field | Default |
|---|---|
| `path` (required) | |
| `title`, `creator` / `credit`, `source`, `note`, `license`, `projectRef` | `""` |
| `mediaKind` | `image` |
| `useBasis` | `design-reference` |
| `adapter` | `inspicado` |
| `tags` | `[]` |
| `taborInboxId` | |

```json
{ "op": "add_reference", "path": "refs/poster.jpg", "title": "Grid poster", "creator": "Studio Example", "source": "https://example.com/poster", "license": "CC BY 4.0", "tags": ["grid"] }
```

## Editing

### `update_node`
| Field | Type | Notes |
|---|---|---|
| `target` / `id` / `uid` | target, required | |
| `x`, `y` | number | absolute |
| `moveBy` | `[dx, dy]` or `{ x, y }` (`dx`/`dy` also read) | moving a frame also moves its children |
| `moveChildren` | bool, default `true` | `false` moves only the frame |
| `cascadeChildren` | bool, default `false` | with `x`/`y` on a frame, moves its children by the same delta |
| `relative` | bool, default `false` | `x`/`y` count from the parent frame's origin |
| `parent` | target, or `null` to unparent | |
| `width`, `height` | number | resizes non-text geometry; text uses `width` as `maxWidth` |
| `label` | string | frame title or layer name |
| `content` / `textContent`, `role` / `textRole`, `family`, `fontPath` | | re-outlines the text |
| all `add_text` type fields | | |
| `d`, `scale`, `shimmer` | | |
| `blend` | `normal`, `multiply`, `screen`, `lighten`, `overlay`, `soft-light` | anything else is an error |
| `lightDeg`, `clearancePx` | number or `null` | |
| all shared appearance fields | | |

```json
{ "op": "update_node", "target": "Pricing card", "moveBy": [0, 40], "fill": "#1A1F2BCC", "shadow": { "x": 0, "y": 0, "blur": 28, "spread": 2, "color": "accent", "opacity": 0.6 } }
```

### `duplicate_node`
Copies a node and all its descendants with fresh `uid`s.

| Field | Type | Default |
|---|---|---|
| `target` | required | |
| `dx`, `dy` | offset | `dx` = width + 48, `dy` = 0 |
| `x`, `y` | absolute position (used when `dx`/`dy` are missing) | |
| `label` | new title or name | |
| `ref` | names the copy | |

```json
{ "op": "duplicate_node", "target": "card", "ref": "card2", "dx": 400, "label": "Team card" }
```

### `delete_node`
Removes the target and everything inside it.

```json
{ "op": "delete_node", "target": "Old badge" }
```

### `set_flow`
Auto layout on a frame. Pass a `flow` object, the same keys directly on the op, or `flow: null` to remove it.

| Field | Values | Default |
|---|---|---|
| `axis` / `direction` | `horizontal` (`row`), `vertical` (`column`) | `vertical` |
| `gap` | number or spacing token (`spacing.m`) | `16` |
| `padding` | number or spacing token | `24` |
| `paddingSides` | `[top, right, bottom, left]` | |
| `align` | `start`, `center`, `end`, `stretch` | `start` |
| `justify` | `start`, `center`, `end`, `space_between` | `start` |
| `hug`, `wrap` | bool | `false` |

```json
{ "op": "set_flow", "target": "card", "axis": "vertical", "gap": "spacing.m", "padding": 24, "align": "stretch" }
```

### `align_nodes`
| Field | Values |
|---|---|
| `targets` | array of targets, required |
| `align` | `left`, `center_x`, `right`, `top`, `center_y`, `bottom`, `distribute_x`, `distribute_y` |

```json
{ "op": "align_nodes", "targets": ["card", "card2", "card3"], "align": "distribute_x" }
```

### `boolean_op`
Merges two or more vector layers (frames are refused) into one new layer, placed where the first one was. The source layers are removed.

| Field | Values |
|---|---|
| `operation` / `mode` | `union`, `subtract`, `intersect`, `exclude` |
| `nodes` / `targets` | array of targets, at least 2 |
| `label` / `name` | default `"<Operation> shape"` |

```json
{ "op": "boolean_op", "operation": "subtract", "nodes": ["Disc", "Hole"], "label": "Ring" }
```

### `outline_node`
Turns text into a filled path, or a stroke into a filled outline. A stroked shape that also has a fill keeps its fill, and the outlined stroke is added as a sibling above it. Running it on a layer that is already a path does nothing.

| Field | |
|---|---|
| `target` / `node` | required |

```json
{ "op": "outline_node", "target": "Logo wordmark" }
```

### `set_mask`
Makes a vector layer a mask. Frames clip with `clipContent` instead.

| Field | Default |
|---|---|
| `target` / `node` | required |
| `isMask` | `true` |

```json
{ "op": "set_mask", "target": "Avatar circle", "isMask": true }
```

## Tokens and Slate

### `set_token`
`role` (or `token`, `name`, `key`) plus `value`.

| Key form | Value | Stored in |
|---|---|---|
| `bg`, `surface`, `ink`, `muted`, `accent`, `on_accent`, `border`, `danger` | `#RRGGBB` | palette |
| `palette.<name>` / `color.<name>` | `#RRGGBB` | palette (custom names go to extras) |
| any other name with a hex value (`accent_2`) | `#RRGGBB` | custom palette colour |
| `spacing.<name>` / `space.<name>` | number | spacing token usable in `gap`/`padding` |
| `typography.<role>.family\|size_px\|weight\|line_height\|tracking` (prefix optional) | string / number | type role; re-outlines all text |
| `layout.radius_px\|stroke_px\|pad_px\|safe_margin_pct\|grain_opacity` (others go to extras) | number | layout |
| `motion.enter_frames\|exit_frames` | integer 1–3600 | motion |
| `motion.spring_stiffness` (10–2000), `motion.spring_damping` (1–200) | number | motion |
| `motion.curve` | `cubic-out`, `spring`, `crisp-step` | motion |
| any other name with a number value | number | layout extras |

Token values must be 6-digit hex. Every `{token.<name>}` text placeholder updates in the same step.

```json
{ "op": "set_token", "role": "accent_2", "value": "#5B8CFF" }
```

### `set_slate_hints`
| Field | |
|---|---|
| `lightDeg` | key light angle |
| `safeMarginPx` | safe area in px |
| `aspect` | `16:9`, `9:16`, `4:5`, `1:1` |

```json
{ "op": "set_slate_hints", "safeMarginPx": 64, "aspect": "16:9", "lightDeg": 35 }
```

## Prototyping and interaction

### `set_proto_vars`
Sets prototype variables. A `null` value deletes that variable.

```json
{ "op": "set_proto_vars", "vars": { "selectedPlan": "Pro", "termsAccepted": false } }
```

### `set_motion`
Attaches an interaction transition to a node. If the node is a component instance, the transition is also added to the component. Send either a full `transitions` (or `motion`) array, which replaces the node's list, or one transition with these fields:

| Field | Values | Default |
|---|---|---|
| `target` | required | |
| `trigger` | `tap` (`click`), `press`, `enter`, `exit`, `focus`, `hover` (any other value) | `hover` |
| `targetFrame` / `targetFrameUid` | frame to navigate to | |
| `fromState`, `toState` | strings | `default`, `hover` |
| `springToken` | string | `snappy` |
| `durationMs`, `delayMs`, `staggerMs` | integers | `240`, `0`, `0` |
| `setVars` | object of variables to set | |
| `toggleVar` | variable to flip | |
| `when` | condition guarding the transition | |
| `setInstanceState` | state name for an instance | |
| `scrollPosition` | `scroll`, `fixed`, `sticky` | |

```json
{ "op": "set_motion", "target": "Continue button", "trigger": "tap", "targetFrame": "Review", "when": "termsAccepted", "setVars": { "step": "review" } }
```
A `targetFrame` transition with `durationMs` on frame A also sets the default length of an A→B video in `atomic_render`.

## Components

### `create_component`
From one frame (`frame` / `target`), or from several frames that become variants (`fromFrames`). The source is replaced by an instance, and `ref` names that instance. The response's `components` list gives the new component `id`.

| Field | Type | Default |
|---|---|---|
| `frame` / `target` or `fromFrames` | target / array of targets | |
| `name` | string | `Component` |
| `variantProp` | variant property name (with `fromFrames`) | `variant` |
| `props` | `[{ "name", "kind": { "type": "text"\|"color"\|"bool"\|"finish"\|"enum", "options"? }, "default" }]` | |
| `variants` | `[{ "when": { prop: value }, "patches": { partId: patch } }]` | |
| `slots` | `[{ "id", "partId", "label" }]` | |
| `codeLink` | `{ "package"?, "file", "exportName" }` or `null` | |
| `frameClass` | `reading`, `message` or `null` | |
| `disqualifier` | string or `null` | |

```json
{ "op": "create_component", "frame": "card", "ref": "cardInst", "name": "PlanCard",
  "props": [{ "name": "title", "kind": { "type": "text" }, "default": "Pro plan" }],
  "codeLink": { "package": "@acme/ui", "file": "src/PlanCard.tsx", "exportName": "PlanCard" } }
```

### `update_component`
| Field | |
|---|---|
| `componentId` / `target` | required |
| `name` | rename |
| `templatePatches` / `patches` | `{ partId: patch }` applied to the template |
| plus any `create_component` metadata field | |

Every instance updates.

```json
{ "op": "update_component", "componentId": "c_plancard", "templatePatches": { "title": { "fill": "accent" } } }
```

### `insert_instance`
| Field | Default |
|---|---|
| `componentId` | required |
| `x`, `y` | `0` |
| `parent` | frame target |
| `props` | `{ name: "text" \| true/false }` |
| `variant` | shortcut for the first variant key |
| `label`, `ref` | |

A text prop fills the template text layer whose label or `partId` matches the prop name (case ignored).

```json
{ "op": "insert_instance", "componentId": "c_plancard", "x": 440, "y": 0, "props": { "title": "Team plan" }, "ref": "team" }
```

### `set_instance_props`
| Field | |
|---|---|
| `target` | instance, required |
| `props` | prop map |
| `declaredBreak` | string or `null` |

```json
{ "op": "set_instance_props", "target": "team", "props": { "title": "Team plan · annual" } }
```

### `reset_instance`, `push_overrides`, `detach_instance`, `reset_slot`
Each takes only `target`.
- `reset_instance` clears the instance's overrides.
- `push_overrides` writes the instance's overrides back to the component.
- `detach_instance` turns the instance into plain layers.
- `reset_slot` restores a slot's default content.

```json
{ "op": "push_overrides", "target": "team" }
```

### `reattach_frame`
Reattaches a detached frame to its component.

| Field | Values | Default |
|---|---|---|
| `target` | required | |
| `mode` | `add-state`, `replace-master` (`replace`), `keep-detached` (`keep`) | `add-state` |
| `state` | state name for `add-state` | `hover` |

```json
{ "op": "reattach_frame", "target": "card (detached)", "mode": "add-state", "state": "pressed" }
```

### `add_component_states`
Adds the standard interactive states to a component.

```json
{ "op": "add_component_states", "component": "c_plancard" }
```

## Vessels, data and decks

### `instantiate_vessel`
| Field | Default |
|---|---|
| `vesselId` | required: `vessel-message-frame`, `vessel-reading-frame`, `vessel-small-multiples`, `vessel-brand-specimen`, `deck-pacing-sequence`, `vessel-landing-poster`, `vessel-landing-panorama`, `vessel-landing-split-lab`, `vessel-landing-ledger`, `vessel-landing-data-field`, `vessel-style-tile`, `vessel-project-lifecycle-row` (see `atomic://docs/vessels`) |
| `x`, `y` | `0` |
| `title`, `subtitle`, `declaredBreak` | |
| `dataset` | Dataset object |
| `csv` | CSV text, rows `series,label,value[,period]` (a `series,label,value` header row is skipped), with `datasetId` (`bound-csv`), `title` (`Bound Data`), `unit` (`units`), `period` (`current`), `aggregationId` (`exact`) |
| `preFlight` | pre-flight contract |
| `ref` | names the first created node |

```json
{ "op": "instantiate_vessel", "vesselId": "vessel-small-multiples", "x": 0, "y": 0, "title": "Weekly signups",
  "csv": "series,label,value\nWeb,Mon,12\nWeb,Tue,18\nApp,Mon,7\nApp,Tue,9", "unit": "signups", "period": "2026-W50", "aggregationId": "sum" }
```

#### Starter layouts
`vesselId` also takes a starter: `brand-kit`, `app-screen`, `settings`, `data-view`, `poster`. A starter is structure with named slots, sized to you. It carries no look: colours are palette tokens and type is the project's roles.

**Use one** when the job is ordinary and you want your effort on the design. **Skip it** when the brief asks for something unusual, or when its layout is the idea. Always change the result to fit the brief: proportions, order, what leads, what is missing. An untouched starter looks like a starter.

| Field | |
|---|---|
| `width`, `height` | required; full extent, including both states |
| `x`, `y`, `parent`, `relative`, `label` | as `add_frame` |
| `slots` | copy and content by slot name; all optional |
| `arrangement` | leave it out and Atomic picks from the project's identity and content, then names its choice |
| `accent` | palette token that marks active states (`accent`) |
| `ref` | prefix for every part (the starter id) |

| Starter | Arrangements | Slots |
|---|---|---|
| `brand-kit` | `mark-led`, `type-led`, `colour-led` | `name`, `tagline`, `logo`, `display`, `headline`, `body`, `mono`, `colors` (token names), `states`, `component` `{title, value, detail, action}` |
| `app-screen` | `rail`, `inspector`, `stack` | `states` (one or two names), `title`, `context`, `status`, `value`, `nav`, `work`, `controls` `[{label, value}]`, `action` |
| `settings` | `split`, `rows` | `title`, `intro`, `fields` `[{label, value, hint?}]` (a boolean draws a switch), `save`, `cancel` |
| `data-view` | `chart-led`, `table-led` | `title`, `note`, `metrics` `[{label, value}]`, `chart`, `columns`, `rows` |
| `poster` | `title-base`, `side-rail` | `title`, `subtitle`, `details`, `art` |

- `logo`, `work`, `chart` and `art` are areas. Pass `"<svg…>"` or leave them out and draw into the empty frame. SVG fills that equal a palette colour become that token.
- In `component` and `app-screen` text, a two-item array gives one value per state.
- Set tokens first, in the same batch if you like. Later `set_token` edits recolour everything.
- Every part is `<ref>.<slot>` in `refs`, and carries the same label for later calls: `kit.name`, `kit.state2.action`, `kit.color.accent`, `kit.field1.value`.
- The reply's `starters` entry gives `arrangement`, `otherArrangements` and `unfilled`. An unfilled slot draws as `[name]` or an empty frame. Fill or delete each one before you finish.
- If the role sizes don't fit, type steps down together and `typeSizes` lists what was used.

```json
{ "op": "instantiate_vessel", "vesselId": "brand-kit", "ref": "kit", "width": 1440, "height": 900,
  "slots": { "name": "Kestrel Audio", "headline": "Flat to twenty hertz",
    "component": { "title": "Left monitor", "value": ["Not measured", "Measuring"], "action": ["Measure", "Stop"] } } }
```

### `bind_dataset`
Adds or replaces a dataset and can link it to a node.

| Field | |
|---|---|
| `csv` + `id` | CSV rows `series,label,value[,period]`; also `title` (defaults to `id`), `unit`, `period`, `aggregationId`, `chartKind` (`bar`, `line`, `small_multiples`, `pie`; default `small_multiples`) |
| `dataset` | full Dataset object (or the op itself is read as one) |
| `target` | node to bind |

`chart_integrity` lint needs `unit`, `period` and `aggregationId`.

```json
{ "op": "bind_dataset", "id": "signups", "csv": "series,label,value\nWeb,Mon,12\nWeb,Tue,18", "unit": "signups", "period": "2026-W50", "aggregationId": "sum", "target": "Chart" }
```

### `set_deck_manifest`
Stores the deck's pre-flight contract (the `preFlight` object or the op body).

| Field | Type |
|---|---|
| `premise` | string, required: the one-line claim |
| `brandBreak3pct` | string, required: the one named deliberate break |
| `disqualifier` | string, required: an input that should rule this template out |
| `frameMap` | array of frame roles (`message`, `rest`, `reading`, …) |
| `dataBindings` | array of strings |

```json
{ "op": "set_deck_manifest", "preFlight": { "premise": "Small teams ship faster with one shared file", "frameMap": ["message", "reading", "reading", "message"], "brandBreak3pct": "Cover title runs off the right edge", "disqualifier": "Decks longer than 30 slides" } }
```

### `sync_taste_bank`
Syncs the project with the local Taste Bank on commit. Needs a saved project.

```json
{ "op": "sync_taste_bank" }
```

### `sync_libraries`
Re-syncs linked libraries. With `addPath`, links a new library first.

| Field | Default |
|---|---|
| `addPath` | |
| `name` | folder name |
| `syncStyle`, `syncComponents` | `true` |
| `syncMoodboard` | `false` |

```json
{ "op": "sync_libraries", "addPath": "../brand-library", "name": "Brand" }
```

## Generated image stacks

### `push_gen_version`
Adds a generated image as a new take on a node.

| Field | Default |
|---|---|
| `target`, `path` | required |
| `provider` | `openai` (also `gemini`, `midjourney`, `import`) |
| `prompt`, `model`, `note` | |

```json
{ "op": "push_gen_version", "target": "Hero image", "path": "gen/hero-v2.png", "provider": "gemini", "prompt": "Soft studio light on brushed metal" }
```

### `step_gen_version`
| Field | |
|---|---|
| `target` | required |
| `index` | pick take N, or |
| `delta` | step by ±N |
| `keep` | bool, mark the stack kept |

```json
{ "op": "step_gen_version", "target": "Hero image", "delta": -1, "keep": true }
```
