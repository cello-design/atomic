# Shaders, glow and motion

Tested recipes for lit, layered surfaces and for motion video. Every field below comes from `apply_appearance_props`, `apply_shader_params_json` and the `atomic_render` video path in `src/mcp.rs`, plus `src/animation.rs` and `src/gpu.rs`.

## When to Use vs When NOT to Use Shaders (By Medium)

- **Reading and product UI (`frameClass: "reading"`):** Default to flat calibrated surfaces, `1 px` hairlines, and crisp typography on forms, tables, settings, dashboards, docs, and pricing screens. Never place grain, dither, or chromatic fringes behind small or muted text (`< 18 px`), and never stack competing shaders across sibling card grids ("shader soup"). `shader: "flat"` / `None` is a deliberate craft choice.
- **Hero / message plates (`frameClass: "message"`):** Use at most **one** restrained ambient backdrop (`grain-gradient` or `paper-texture` at low intensity) or **one** focal optical centerpiece (`chromatic-glass`, `prism`, `flare`) when light or material actually earns its pixels.
- **Three.js / WebGL sites & animation / video graphics:** Shaders, refraction, lighting, and animated `phase: 0 -> 1` studies *are* the medium. Lean into them freely on Three.js stages, ProRes 4444 overlays, and motion plates while keeping any readable text cleanly separated from busy shader regions.

## Quick-Pick GPU Shader & Glow Recipes

Copy any 3-line op into `atomic_create` / `atomic_edit` to apply real GPU materials in 1 tool call. For 1,001 MIT GLSL studies from the shader catalog, run `atomic_source_search({ "adapter": "glsl_studies", "query": "glass" })`.

| Material | Best for | 3-line JSON op (`add_shape` / `update_node`) |
|---|---|---|
| `chromatic-glass` | Hero glass cards, lenses, spectral badges | `{ "op": "update_node", "target": "Hero Card", "shader": "chromatic-glass",`<br>`  "shaderParams": { "intensity": 0.72, "scale": 1.1, "tint": "accent", "speed": 0 } }` |
| `grain-gradient` | Tactile editorial backgrounds, warm covers | `{ "op": "update_node", "target": "Cover", "shader": "grain-gradient",`<br>`  "shaderParams": { "intensity": 0.65, "grain": 0.45, "angleDeg": 135, "tint": "accent", "speed": 0 } }` |
| `flare` | Optical highlights, launch hero beacons | `{ "op": "update_node", "target": "Beacon", "shader": "flare",`<br>`  "shaderParams": { "intensity": 0.8, "scale": 1.25, "angleDeg": 35, "tint": "accent", "speed": 0 } }` |
| `prism` | Iridescent hardware accents, focal badges | `{ "op": "update_node", "target": "Badge", "shader": "prism",`<br>`  "shaderParams": { "intensity": 0.78, "scale": 1.0, "angleDeg": 45, "tint": "accent", "speed": 0 } }` |
| `ember` | Warm dark-mode energy, glowing coals/sparks | `{ "op": "update_node", "target": "Stage", "shader": "ember",`<br>`  "shaderParams": { "intensity": 0.75, "scale": 1.15, "tint": "accent", "speed": 0 } }` |
| `paper-texture` | Print-like editorial surfaces, tactile cards | `{ "op": "update_node", "target": "Sheet", "shader": "paper-texture",`<br>`  "shaderParams": { "intensity": 0.45, "scale": 1.2, "grain": 0.5, "speed": 0 } }` |
| `alloy` | Brushed metallic hardware plates, bezels | `{ "op": "update_node", "target": "Plate", "shader": "alloy", "lightDeg": 45,`<br>`  "shaderParams": { "intensity": 0.85, "scale": 1.0, "tint": "accent", "mask": "highlights", "speed": 0 } }` |
| `bayer-dither` | Retro-tech posters, crisp graphic halftone | `{ "op": "update_node", "target": "Poster", "shader": "bayer-dither",`<br>`  "shaderParams": { "intensity": 0.7, "scale": 1.0, "tint": "accent", "speed": 0 } }` |
| `mesh-gradient` | Fluid atmospheric backdrops, soft color fields | `{ "op": "update_node", "target": "Backdrop", "shader": "mesh-gradient",`<br>`  "shaderParams": { "intensity": 0.8, "scale": 1.0, "phase": 0.25, "tint": "accent", "speed": 0 } }` |
| 3-tier outer glow | Luminous focal elements, buttons, rings | `{ "op": "update_node", "target": "CTA", "effects": [`<br>`  { "kind": "drop-shadow", "x": 0, "y": 0, "blur": 8, "spread": 1, "color": "accent", "opacity": 0.8 },`<br>`  { "kind": "drop-shadow", "x": 0, "y": 0, "blur": 24, "spread": 3, "color": "accent", "opacity": 0.45 }, { "kind": "drop-shadow", "x": 0, "y": 0, "blur": 56, "spread": 6, "color": "accent", "opacity": 0.22 } ] }` |

> Tip: Search 1,001 MIT GLSL shader studies before writing custom WGSL:
> ```json
> { "name": "atomic_source_search", "arguments": { "adapter": "glsl_studies", "query": "chromatic", "limit": 8 } }
> ```

## Colour values

Wherever Atomic takes a colour (`fill`, `stroke`, shadow and effect `color`, gradient stops, `shaderParams.tint`), you can give:

| Form | Example | Notes |
|---|---|---|
| Palette role | `"accent"` | `bg`, `surface`, `ink`, `muted`, `accent`, `on_accent`, `border`, `danger` |
| Custom colour token | `"accent_2"` | created with `set_token` |
| `#RRGGBB` | `"#5B8CFF"` | |
| `#RRGGBBAA` | `"#5B8CFF66"` | the last two digits are alpha; works in fills, strokes, shadows and gradient stops |
| `transparent` / `none` | `"none"` | `fill: "none"` gives a stroke-only shape |

Tokens set with `set_token` must be 6-digit hex. For a see-through version of a token, put the alpha on the layer (`opacity`, or `opacity` on a fill layer) instead of baking it into the token.

```json
{ "op": "add_shape", "label": "Scrim", "x": 0, "y": 0, "width": 1080, "height": 1080, "fill": "#0B0E14B3" }
```

## Outer glow and bloom

A drop shadow centred on its layer (`|x| < 1`, `|y| < 1`) with `blur ≥ 6` takes the GPU's centred-glow path, which adds a bloom pass. `spread` grows the shape before the blur.

| `shadow` field | Default | Notes |
|---|---|---|
| `x`, `y` | `0`, `8` | set both to `0` for a glow |
| `blur` | `18` | must be ≥ 0 |
| `spread` | `0` | |
| `color` | `"#000000"` | any colour form |
| `opacity` | `0.24` | 0–1, multiplied by the colour's own alpha |

**One glow (legacy `shadow`):**
```json
{ "op": "update_node", "target": "Prompt box", "shadow": { "x": 0, "y": 0, "blur": 28, "spread": 2, "color": "accent", "opacity": 0.72 } }
```

**Layered bloom (`effects`):** every visible `drop-shadow` in the stack is drawn, in order. The first one is also mirrored to `shadow` for older readers.
```json
{ "op": "update_node", "target": "Playhead", "effects": [
  { "kind": "drop-shadow", "x": 0, "y": 0, "blur": 10, "spread": 0, "color": "accent", "opacity": 0.75 },
  { "kind": "drop-shadow", "x": 0, "y": 0, "blur": 40, "spread": 4, "color": "accent", "opacity": 0.45 }
] }
```
In `drop-shadow` and `inner-shadow` effects, `opacity` belongs to the shadow. To fade the whole effect layer, use `layerOpacity`. To hide it, use `visible: false`.

Remove a glow with `"shadow": null`, or `"effects": []`.

## Inner shadow

```json
{ "op": "update_node", "target": "Input well", "effects": [
  { "kind": "inner-shadow", "x": 0, "y": 2, "blur": 6, "color": "#000000", "opacity": 0.35 }
] }
```

## Layer blur

```json
{ "op": "update_node", "target": "Backdrop", "effects": [ { "kind": "blur", "radius": 28 } ] }
```
Values of 0.5 or below are ignored.

## Gradients

A gradient is a ramp with 2–6 stops. Stops interpolate in linear sRGB. You can also write `angle`/`angleDeg` for `degrees`, and `at`/`position` for `offset`.

```json
{ "op": "add_frame", "label": "Cover", "x": 0, "y": 0, "width": 1080, "height": 1350,
  "gradient": { "radial": false, "degrees": 160, "stops": [
    { "offset": 0, "color": "#5B8CFF99" }, { "offset": 1, "color": "transparent" } ] } }
```
Remove it with `"gradient": null`.

## Mesh gradients

A mesh gradient is a grid of 2–4 rows by 2–4 columns of coloured points. Points are listed row by row, top row first, left to right, with `x` and `y` in 0–1 across the layer's bounds (values outside are clamped). Move a point off the regular grid to warp the colour field. Colours take a palette role, a custom token, `#RRGGBB` or `#RRGGBBAA`. The mesh is clipped to the layer's path and follows `opacity` and `blend`.

**On a layer (`mesh`):** `add_frame`, `add_shape`, `add_path` and `update_node` take a mesh object, `{ "preset": "…" }`, a preset name string, or `null` to remove it.
```json
{ "op": "add_shape", "label": "Orb", "kind": "Circle", "x": 40, "y": 40, "width": 240, "height": 240,
  "mesh": { "rows": 2, "cols": 2, "points": [
    { "x": 0, "y": 0, "color": "accent" }, { "x": 1, "y": 0, "color": "#FF5934" },
    { "x": 0, "y": 1, "color": "#2B0F5CCC" }, { "x": 1, "y": 1, "color": "ink" } ] } }
```
```json
{ "op": "update_node", "target": "Orb", "mesh": { "preset": "liquid_glass" } }
```

**In a fill stack:** a `mesh` layer paints in order with the others and takes its own `opacity` and `blend`.
```json
{ "op": "update_node", "target": "Card", "fills": [
  { "kind": "solid", "color": "surface" },
  { "kind": "mesh", "mesh": { "preset": "solarpunk_mist" }, "opacity": 0.8, "blend": "soft-light" }
] }
```

| Preset | Grid | Look |
|---|---|---|
| `liquid_glass` | 3×3 | icy blues and violets with a white centre |
| `solarpunk_mist` | 3×3 | pale yellows, greens and teal |
| `synthwave_horizon` | 3 rows × 2 cols | deep purple sky, pink and orange horizon |

A preset is expanded into its points when saved, so you can edit them afterwards. `atomic_inspect` reports a layer's mesh as `{ rows, cols, points, colors }`. Errors name the problem, for example `mesh rows and cols must each be 2..=4` or `mesh 2x2 needs 4 points`.

Mesh gradients look the same in PNG, JPG and WebP output and in every video format (MP4, MOV and the rest). SVG, PDF and TSX exports carry the mesh as an embedded PNG image clipped to the layer's exact outline, with its opacity and blend; the canvas clips it the same way on any shape, from stars and ellipses to pen paths.

## Shader fills

Set `shader` (or `finish`) on `add_shape`, `add_path` or `update_node`, then tune it with `shaderParams`.

**Studio set:** `flat`, `alloy`, `prism`, `bayer-dither`, `halftone-dots`, `risograph`.

**Accepted names and aliases** (case is ignored; the aliases below also accept `_` or a space in place of `-`): `grain-gradient` (`grain`, `film-grain`), `perlin-noise` (`noise`, `perlin`), `simplex-noise` (`simplex`), `paper-texture` (`paper`), `static-radial-gradient` (`radial`, `radial-gradient`), `mesh-gradient` (`mesh`), `static-mesh-gradient`, `bayer-dither` (`bayer`, `dither`, `bayer-8x8`), `risograph` (`riso`), `stipple` (`blue-noise`), `crt-scanlines` (`crt`, `scanlines`), `ascii-matrix` (`ascii`), `topographic` (`topo`, `contour`), `chromatic-glass` (`chromatic`), `halftone-dots` (`halftone`), `halftone-cmyk` (`cmyk`), `letterpress`, `offset-rosette`, `silk-brocade`, `soap-film`, `knit-weave`, `linen-slub`, `celadon-crackle`, `kintsugi-seam`, `radial-turned` (`brushed-aluminum`), `zinc-spangle`, `fresnel-grooves`, `diffraction-grating`, `scuff-patina`, `verdigris`. Any other display name from the shader library also works with its spaces written as hyphens, for example `liquid-metal`, `fluted-glass`, `god-rays`, `dot-grid`, `voronoi`, `ember`, `flare`.

An unknown name fails the op and lists the valid core names.

| `shaderParams` | Range | Notes |
|---|---|---|
| `scale` | 0.25–4 | |
| `contrast` | 0.25–2.5 | |
| `intensity` | 0–1 | |
| `angleDeg` | −3600–3600 | |
| `grain` | 0–1 | |
| `speed` | 0–3 | `0` freezes the shader for print and PNG |
| `tint` | colour or token | `"accent"` follows the active mode; `null` clears it |
| `mask` | `full`, `shadows`, `highlights`, `midtones`, `edges` | |
| `maskThreshold` | 0.05–0.95 | |
| `maskSoftness` | 0.02–0.5 | |
| `blend` | `normal`, `multiply`, `screen`, `overlay`, `soft-light` | |
| `phase` | −1000–1000 | shader clock offset in loops; `1` is one full reflection cycle, so `0` → `1` between two frames loops seamlessly |

`"shaderParams": null` resets every value.

```json
{ "op": "add_shape", "label": "Metal plate", "x": 0, "y": 0, "width": 640, "height": 360, "radius": 24,
  "fill": "surface", "shader": "alloy", "lightDeg": 45,
  "shaderParams": { "tint": "accent", "intensity": 0.85, "scale": 1.0, "speed": 0, "mask": "highlights", "blend": "screen" } }
```

**Stacked fills:** a fill stack paints in order. Shader layers use `finish` and `params`.
```json
{ "op": "update_node", "target": "Metal plate", "fills": [
  { "kind": "solid", "color": "surface" },
  { "kind": "gradient", "ramp": { "degrees": 90, "stops": [ { "offset": 0, "color": "#FFFFFF22" }, { "offset": 1, "color": "transparent" } ] } },
  { "kind": "shader", "finish": "grain-gradient", "params": { "intensity": 0.4, "tint": "accent" }, "opacity": 0.6, "blend": "overlay" }
] }
```

**Custom WGSL:** `"wgsl": "<source>"` sets a custom material and switches the built-in shader to `flat`. `"wgsl": null` removes it.

**In code export:** `format: "handoff"` draws each page layer with a finish or custom WGSL as a still 2x PNG in `stills/`; its children and text stay live code on top. The reply lists them in `stills`. `warnings` names each layer that kept its flat fill (no GPU, too large), text with a finish, and component files, which stay flat.

## Live token text

In text `content`, `{token.<name>}` is replaced when the text is drawn, and redrawn after every `set_token`.

| Placeholder | Resolves to |
|---|---|
| `{token.accent}`, `{token.accent_2}` | palette hex in upper case (`#5B8CFF`) |
| `{token.palette.<name>}`, `{token.color.<name>}` | the same |
| `{token.spacing.<name>}`, `{token.space.<name>}` | `24px` |
| `{token.layout.radius_px}`, `{token.layout.stroke_px}`, `{token.layout.pad_px}` | `12px` |
| anything else | left as written |

```json
{ "op": "add_text", "content": "Accent  {token.accent}", "role": "mono", "x": 24, "y": 240, "label": "Accent hex" }
```

## Line reveals with `trimStart` / `trimEnd`

`trimStart` and `trimEnd` (0–1) draw only that fraction of a path's length. Set them to different values on the start and end frames and they animate.

```json
{ "op": "add_path", "label": "Underline", "parent": "S0", "d": "M0 0 H320", "x": 40, "y": 400,
  "fill": "none", "stroke": "accent", "strokeWidth": 4, "trimEnd": 0 }
```

---

## Motion timelines

`atomic_render` makes a video by interpolating between frames:

1. **Keep motion work on its own page:** `atomic_create` with `page: "Launch motion"` and `pageKind: "motion"`, or `create_page` with `kind: "motion"`.
2. **Build matching frames.** For example, `S0` is the start state and `S1` is the end state. The two frames must:
   - be the same size
   - contain the same set of uniquely named direct children
   - match per layer: text (content and role), gradient type and stop count, finish, custom material, shimmer and blend mode
   - have the same path command structure, so draw both from the same `d` shape

   Position, size, transform, fill colour (alpha included), opacity, trim, `shaderParams`, `lightDeg`, gradient stops and shadow can all differ.
3. **Render.**

**Two frames (`to`):** `select` is the start frame and `to` is the end frame.
```json
{ "name": "atomic_render", "arguments": { "project": "launch-kit", "page": "launch-motion", "format": "mov",
  "select": "S0", "to": "S1", "durationMs": 900, "holdMs": 0, "fps": 60, "easing": "spring",
  "transparent": true, "scale": 2, "outPath": "renders/lower-third.mov" } }
```

**Several stages (`sequence`):** each step is `{ from, to, durationMs, easing? }`. When `from` equals `to`, the step is a hold.
```json
{ "name": "atomic_render", "arguments": { "project": "launch-kit", "page": "launch-motion", "format": "mp4",
  "sequence": [
    { "from": "S0", "to": "S1", "durationMs": 600, "easing": "ease-out" },
    { "from": "S1", "to": "S1", "durationMs": 1200 },
    { "from": "S1", "to": "S2", "durationMs": 400, "easing": "crisp-step" }
  ], "fps": 30, "outPath": "renders/launch.mp4" } }
```

| Argument | Range / values | Default |
|---|---|---|
| `format` | `mov`, `mp4`, `gif`, `webm` | |
| `outPath` | required for video | |
| `durationMs` | 16–120000 | `set_motion` `durationMs` from the start frame to `to`, else the pack's motion tokens |
| `holdMs` | 0–60000 | `0` when `durationMs` is given |
| `fps` | 1–120 | `30` |
| `easing` | `linear`, `ease-out`, `ease-in`, `ease-in-out`, `spring`, `crisp-step` | pack `motion.curve` |
| `transparent` | bool | `false` |
| `scale` | number | `1` |
| `slateInbox` | folder | writes a Slate inbox manifest next to the file |

| Format | Encoder | Alpha |
|---|---|---|
| `mov` | ProRes 4444 (`prores_ks`, profile 4, `yuva444p10le`) | straight alpha |
| `webm` | VP9 `yuva420p` | straight alpha |
| `gif` | palette-optimised, loops forever | palette only; use `mov` or `webm` for real alpha |
| `mp4` | H.264 `yuv420p`, dimensions padded to even | opaque |

For an overlay that goes into an editor, use `mov` with `transparent: true`. For a preview you share, use `mp4`. Without `select`/`to`/`sequence`, a video render plays the scene's own shimmer and enter animation: 90 frames when a shimmering shader is present, otherwise the pack's `motion.enter_frames` + 15.

The response includes `outPath`, `sha256`, `size`, `frames`, `fps`, `durationMs`, `alphaMode` and `lint`.

### Animated shaders and reflection loops

Every numeric `shaderParams` value (`scale`, `contrast`, `intensity`, `angleDeg`, `grain`, `speed`, `maskThreshold`, `maskSoftness`, `phase`) and `tint` interpolate between the start and end frames, the same way in a still render and in every video format. `tint` blends in OKLab and accepts tokens. `mask` and `blend` switch halfway through. Both frames need the same shader on the layer.

For a glossy sweep that loops, give the layer `phase: 0` in `S0` and `phase: 1` in `S1`. Everything else can stay the same:
```json
"ops": [
  { "op": "add_frame", "ref": "s0", "label": "S0", "x": 0, "y": 0, "width": 320, "height": 320, "fill": "bg" },
  { "op": "add_shape", "label": "Gloss", "parent": "s0", "x": 64, "y": 64, "width": 192, "height": 192, "radius": 48, "fill": "accent",
    "shader": "chromatic-glass", "shaderParams": { "phase": 0, "angleDeg": 30, "intensity": 0.8, "tint": "accent" } },
  { "op": "add_frame", "ref": "s1", "label": "S1", "x": 400, "y": 0, "width": 320, "height": 320, "fill": "bg" },
  { "op": "add_shape", "label": "Gloss", "parent": "s1", "x": 464, "y": 64, "width": 192, "height": 192, "radius": 48, "fill": "accent",
    "shader": "chromatic-glass", "shaderParams": { "phase": 1, "angleDeg": 30, "intensity": 0.8, "tint": "accent" } }
]
```
```json
{ "name": "atomic_render", "arguments": { "select": "S0", "to": "S1", "format": "mp4", "durationMs": 2400, "easing": "linear", "fps": 30, "outPath": "renders/gloss-loop.mp4" } }
```
Use `easing: "linear"` so the loop keeps a steady speed at the seam. To sweep the light's direction too, animate `angleDeg` or `lightDeg`, but the loop then jumps at the seam unless both ends match.

In the app, the Shader popover has a **Phase** field and a **Sweep reflection (S0 → S1)** button. The button copies the layer's frame into a new frame named `<frame> · S1`, with the layer's phase one loop further, and links the two with a 2.4 s transition. If the pair exists already, it updates `S1`. Either way it is one undo step.

Mesh gradients animate too: when both frames have a mesh of the same size, point positions and colours interpolate. If the sizes differ, or one frame has no mesh, it switches halfway through.

A video render checks every keyframe of a transition or sequence before it starts. If any keyframe has a shader, a blurred glow or a layer blur, the whole video renders on the GPU, so a shader or glow that appears only in a later frame still renders.

### Motion tokens

```json
{ "op": "set_token", "role": "motion.curve", "value": "spring" }
```
`motion.enter_frames`, `motion.exit_frames`, `motion.spring_stiffness`, `motion.spring_damping` and `motion.curve` set the defaults that `easing: "spring"` and a missing `easing` use. Ranges are in [ops-reference.md](ops-reference.md#set_token).

### Common errors

| Error | Fix |
|---|---|
| `Incompatible frame sizes` | make both frames the same width and height |
| `Incompatible layer names … missing in end / extra in end` | give both frames the same set of child labels |
| `Duplicate layer name` | each direct child of a frame needs a unique label |
| `Use matching text and type roles in both frames` | a text layer's content and role must be the same in both frames; move or fade it instead of rewriting it |
| `incompatible path topology` | draw both shapes from the same path structure |
| `Motion transition ('to') requires 'select'` | add `select` with the start frame |
