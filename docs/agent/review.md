# Agent Design Review Workflow

Deterministic local lint catches structural, contrast, copy-leak, placeholder, and token defects in sub-millisecond time, **but passing lint alone never certifies visual craft, brief alignment, or handoff readiness**. Use this compact checklist before starting design work and before delivering output.

## 1. Before Design (Pre-Flight)

1. **Discover and reuse existing local projects:** Run `atomic_inspect({ action: "discover", query })` before creating a new project root. Reuse the existing project via a new page (`atomic_page`), moodboard reference (`atomic_board`), or branch (`atomic_edit` with `branch`) unless a distinct new project root is explicitly needed.
2. **Inspect project context and references:**
   - Read the active `style.json` tokens, typography roles, and `guardrails`.
   - Check `media_refs` / `board.json` for real visual references. If references are required by the brief and none are attached, import or attach real references before designing—never claim references were checked when none are present.
   - Respect human-pinned properties (`tastePins`) and project-specific rules (`declaredBreak`, `frameClass`, `safeArea`, component contracts).
3. **Establish real content and visual structure:**
   - Plan real product screens, real data, and concrete copy before laying out frames.
   - Avoid defaulting to blank placeholder boxes, stubbed "Product Preview" rectangles, or identical centered 3-card shells across every frame.

## 2. Before Delivery (Verification Gate)

1. **Run deterministic `atomic_lint` (`skipDrafts: false`):**
   - Pass `lintComponentMatrix: true` whenever authoring or modifying components (`❖`).
   - Clear all blocking **Errors** and fix any blocked write/accept result (`LINT_BLOCKED` or `VOICE_POLICY_BLOCKED`) rather than bypassing it:
     - Geometry/accessibility: `degenerate_bounds`, `text_overflow`, `frame_clipping`, `low_contrast`, `sibling_overlap`, `clearance_violation`, `safe_area_violation`, `aspect_mismatch`.
     - Copy/process integrity: `prompt_leak` (including internal rule IDs, prompt-boundary instructions, tool-routing narration, and key-handling counts), `voice_tell`, blocking `eyebrow_slop`.
     - Fake screens and broken tokens: `placeholder_panel`, unresolved `off_brand_token` (and `raw_token_literal` / `chart_integrity` in deck mode).
   - Review all advisory **Warnings** (`repeated_card_template`, `flat_type_hierarchy`, off-palette/off-pack `off_brand_token`, `repetitive_voice`, tracked uppercase eyebrows, dot-separated metadata) and either fix them or document deliberate exceptions via `declaredBreak`.
   - Read `reviewCoverage` and `voiceCheck` in the report: confirm which checks ran, whether `evidence.referencesPresent` matches reality, and explicitly name every remaining gap in `unverified`.
2. **Offline trusted Kit voice checks (automatic at MCP boundaries):**
   - When an operator-controlled trusted local voice CLI is available (`ATOMIC_VOICE_CLI` absolute path or user-owned `~/.local/bin/kit-work` / `~/.local/bin/kit`), `atomic_create`, `atomic_edit` (newly added/changed copy), `atomic_branch` `accept` (branch-delta copy, never skippable via `draft`/`strict: false`), and `atomic_lint` run it automatically offline over stdin with fixed args (`voice check --mode longform --json -`).
   - Code samples, human-pinned copy (`tastePins`), moodboard/reference notes, and deliberate `declaredBreak` exceptions are excluded, and `atomic_edit`/`atomic_branch accept` baseline against unchanged copy so unrelated edits stay usable.
   - Strict writes block newly introduced concrete policy failures (`VOICE_POLICY_BLOCKED`) before persistence. Draft writes (`draft: true` / `strict: false`) stay clearly marked as unverified drafts and cannot be accepted to `main` while failing.
   - If `voiceCheck.status` is `unavailable`, `malformed`, or `timed_out`, external voice policy is **NOT verified**—state that missing evidence explicitly in your handoff report.
3. **Check actual project-specific references and brand rules:**
   - Verify the design against the project's real `style.json` tokens, typography roles, guardrails, and attached visual references (`media_refs` / `board.json`). If references or brand rules are missing from the project, name that missing evidence rather than claiming they were checked.
4. **Inspect real rendered states and run an independent screenshot audit:**
   - Render actual PNGs (`atomic_render`) for every deliverable frame and required mode (for example `Base` and `Night` or desktop/mobile states) and visually audit the rendered screenshots against the brief, brand rules, and visual references.
   - Do not self-certify a deliverable just because it saved, passed lint/voice, or a model liked it. Have an independent reviewer pass (or human reviewer) audit the rendered screenshots, brief compliance, reference fidelity, and copy accuracy.
5. **Decision 2 is opt-in and advisory only:**
   - `visualCheck: true` on `atomic_lint` and `atomic_decide` are strictly opt-in, advisory helpers when configured. Never treat Decision 2 output as a substitute for deterministic lint, trusted voice checks, project-specific reference/brand verification, or an independent screenshot audit.
