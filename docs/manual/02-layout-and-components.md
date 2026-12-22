# 02 · Layout & Components (`❖`)

## Auto Layout & Multi-Select Contextual Dock
- **Add / remove Auto Layout:** Select a frame (or 2+ layers) and press **`⇧A`** (or click **`Auto`** in the contextual dock). Press **`⌥⇧A`** to remove Auto Layout.
- **Nested frames:** Moving, aligning, reflowing, or resizing a parent frame moves all nested frames and grandchildren together; hugging frames preserve `corner_radius`.
- **Multi-select quick actions:** Selecting 2+ layers morphs the bottom dock to show **`Tidy`** (16 px spacing), **`Swap`** (when 2 layers selected), **`Match width`**, **`Auto`**, and **`Group`** (`⌘G`).
- **Align shortcuts:** `Alt+A/H/D` (left / center X / right) and `Alt+W/V/S` (top / center Y / bottom).

## Atomic Components (`Component == Vessel`)
Components keep reusable UI cards, titles, badges, and deck vessels synchronized across your canvas while preserving full direct-manipulation freedom on every instance.

1. **Create a component:** Select any frame and press **`⌥⌘K` / `Ctrl+Alt+K`** (or click **`Component`** in the contextual dock or **`+`** in the left **Components** rail).
2. **Insert instances:** Open the **Components** icon tab in the left rail and click **`+ Insert`**. Instance roots show a violet **`❖`** badge.
3. **Props & Variants:** Select an instance to toggle typed `Enum` / `Bool` props in the violet Inspector card—changes propagate deterministically without combinatorial artboard explosions.
4. **Slots vs. template parts:** Mark any child frame inside a component as a **`Slot`** in the Inspector. In the Layer tree, open slots glow with a bright **`Slot`** pill while template parts stay subtly dimmed. Drop arbitrary layers into a slot; **`Reset slot`** restores the default slot contents.
5. **Overrides, Push to Master, Reset & Detach:** Edit any layer inside an instance freely—overrides survive master updates. Use the contextual dock or Inspector to:
   - **`Push`:** Promote instance overrides back to the master component (updating all instances in 1 Undo step).
   - **`Reset`:** Clear instance overrides back to master defaults.
   - **`Detach`:** Convert an instance back into an independent frame.
6. **Code provenance (`codeLink`) & `@cello-kit` TSX:** Components store optional `{ package, file, exportName }` links. In **Inspect (`⇧D`) → Copy Kit TSX** (or `atomic_render(format: "tsx")`), Atomic emits typed React/TypeScript props matching your component definition.
