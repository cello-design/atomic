//! Native stdio JSON-RPC 2.0 MCP server (`atomic --mcp [project]`).
//! Transactional validate-before-commit edits + <1 ms structural lint + single-turn
//! write -> bounds -> lint -> PNG loop, fully offline and deterministic.

#[cfg(test)]
mod guard_tests;
mod outcome;
mod voice;

use crate::arrangement::{self, Align, Axis, Cross, Flow, Justify};
use crate::components::{
    self, CodeLink, FrameClass, NodePatch, PropDef, PropValue, SlotDef, VariantRule,
};
use crate::finish::Finish;
use crate::lettering::{
    Text, TextAlign, TextBoxMode, TextCase, TextDecoration, TextOverrides, TextVAlign,
};
use crate::lint::{self, BoundsRect, LintOptions, node_id_str};
use crate::output;
use crate::pack::{Document, StylePack, atomic_write, float, int, parse_hex, to_hex};
use crate::scene::{Id, Node, Scene, ShadowSpec, StrokeSpec};
use kurbo::{Affine, BezPath, Circle, Ellipse, Shape as _};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::{Path, PathBuf};

const SERVER_NAME: &str = "atomic";
const SERVER_VERSION: &str = env!("CARGO_PKG_VERSION");

const DOC_INDEX: &str = r#"# Atomic MCP Docs Index

Read ONLY the slice needed for your task.

## Intent Routing
- UX flows pre-pixel: `atomic://docs/board-and-flows` (`FlowScript`, Phase 1 Flow Lint, `atomic_flow_edit`)
- Brand / style onboarding: `atomic://docs/onboarding` (`StyleOnboarding`, 5 axes, live OFL font discovery, `vessel-style-tile`, `checkDivergence`)
- Screens & landing pages: `atomic://docs/vessels` (12 vessels incl. 5 Landing + `vessel-project-lifecycle-row`, `repeated_layout_silhouette`)
- GPU Shaders, Glows & 1,001 MIT GLSL Studies: `atomic://docs/shaders-and-motion` (`shader`, `shaderParams`, 3-tier outer glow `effects`, `glsl_studies`)
- Edits, Pins, Branches & Groups: `atomic://docs/workflows` (`atomic_edit`, `TASTE_PINNED`, `.atomic-branches/`, `PageGroup`, `threadId`)
- Visual QA & 3-Mode Compute: `atomic://docs/review` (`atomic_lint`, `returnPng:"on_fail"`, 1-rev binary gate, `BYO Key`/`Hosted Pass`/`Off`)
- 6-Stack Handoff & Video: `atomic://docs/handoff` (`format:"handoff"`, incl. `three-js`, `fonts/`, `motion-manifest.v1.json`)
- Editable Craft Skills: `atomic://skills/index` (enabled bundled & custom Markdown skills in local `skills/`)
- Ops & full ref: `atomic://docs/ops`, `atomic://docs/mcp-reference`

## Rules
- Offline-safe (no keys). Use `strict:true`, `skipDrafts:false`, one project (`page`/`group`), and `branch` on `TASTE_PINNED`.
"#;

const DOC_ONBOARDING: &str = r#"# Brand & Style Onboarding (`atomic://docs/onboarding`)

Start a non-generic visual system before laying out full screens. Atomic prevents AI mode collapse by locking polarity axes, discovering fresh open-source typography, generating divergent style tiles, and linting against generic defaults.

## Choose Your Intake Path
- **Path A (Project-Type Greenfield Interview from Chat):** Ask 2 to 3 quick project-tailored questions about the product's job, audience, and visual stance, then map the answers to the 5 Polarity Axes + customizable anti-pattern banlist in `style.json` and build 2 to 3 divergent `vessel-style-tile` candidates.
- **Path B (Existing Frontend Intake from Repo):** Call `atomic_inspect({ action: "scan_frontend", path: "/path/to/repo" })` to inspect `package.json`/`Package.swift`/`Cargo.toml`, CSS custom properties, Tailwind/theme tokens, and local font files (`*.ttf`, `*.otf`, `*.woff2`), then register the extracted palette and fonts into `style.json` before designing new screens.

## 1. StyleOnboarding & 5 Polarity Axes
Capture the brand's stance along 5 explicit polarity axes before picking tokens:
1. **Density**: airy editorial vs. compact instrument panel.
2. **Warmth**: tactile paper/warm neutral vs. cool technical slate.
3. **Contrast**: quiet low-chroma hierarchy vs. high-contrast poster impact.
4. **Typographic Voice**: expressive display serif/grotesk vs. utilitarian sans + mono.
5. **Motion Energy**: still print-like vs. responsive spring/shader motion.

## 2. Live Open-Source Font Discovery (No Hardcoded Replacement List)
Never fall back to a static list of default fonts. Instead, discover typography fresh from the 5 Polarity Axes:
1. Describe target display, body, and mono faces by **structural traits** (aperture, x-height, contrast, stroke terminals, optical width, ink-trap character) derived from the axes.
2. Exclude generic AI defaults and any font families already used in the last 2 projects.
3. Fetch fresh **SIL OFL** `.ttf`/`.otf` font files (from Uncut.wtf, Velvetyne, Open Foundry, or Google Fonts OFL) into `<project>/fonts/`, register them via `{ "op": "register_font", "path": "fonts/<file>.ttf", "family": "<Family>" }`, and record license + source URL in `fonts/PROVENANCE.md`.

## 3. Structural + Material Divergence (`vessel-style-tile`)
Generate 2 to 3 distinct directions inside ONE project using `vessel-style-tile` on sibling pages or branches, then verify they genuinely diverge with `atomic_lint({ checkDivergence: true })`:
```json
{
  "name": "atomic_lint",
  "arguments": {
    "project": "launch-kit",
    "checkDivergence": true,
    "tilePages": ["tile-editorial", "tile-instrument", "tile-poster"]
  }
}
```
`checkDivergence: true` rejects identical layout skeletons even when fonts, colors, corner radius, or padding differ. Push candidates apart across **spatial grid**, **type scale ratio**, and **real GPU shader/glow material** (`grain-gradient`, `paper-texture`, `chromatic-glass`, `flare`, `bayer-dither`, or 3-tier outer glow `effects`; see `atomic://docs/shaders-and-motion`).

## 4. Customizable Starter Anti-Pattern Banlist & Guardrails
Fresh projects ship with a customizable starter anti-pattern banlist in `style.json` (`guardrails.anti_slop_banlist`). Atomic does **not** lock you into default fonts or colors — edit or remove any banlist entry in `style.json` to match your brand (or pass `useDefaultBanlist: false` on `atomic_create` to start without it).

`atomic_lint` catches generic AI tells automatically:
- `banned_default_font` & `banned_phrase_slop`: overused default fonts and marketing cliché phrases configured in `style.json`.
- `copy_review` flags redundant interface narration for review. Show the outcome directly. Preserve meaningful labels, risks and recovery. Check loading, empty, failure and success states at narrow widths before handoff.
- `eyebrow_slop`: repetitive uppercase micro-labels stacked above every heading.
- `blanding_scale_ratio` & `blanding_geometry_repeat`: flat display-to-body ratios and cloned card silhouettes.
- `voice_tell` & `prompt_leak`: marketing clichés, contrast crutches, and leaked instructions.
- Prefer semantic palette tokens (`bg`, `surface`, `ink`, `accent`) and bundled/local SIL OFL fonts in `<project>/fonts/`.

## Common Failure Modes
- **Mode collapse**: building 3 style tiles that share one layout skeleton or only swap an accent hex. Fix: vary spatial grid, type scale ratio, surface warmth, and GPU shader/glow material together.
- **Hardcoded hex fills**: bypassing `style.json` tokens breaks dark/light modes and handoff. Fix: register tokens with `set_token`.
- **Eyebrow stacking**: putting tiny pill/uppercase eyebrows above every headline. Fix: let the headline carry the hierarchy.

Next: read `atomic://docs/shaders-and-motion` for GPU shaders/glows, `atomic://docs/vessels` to compose screens, or `atomic://docs/workflows` for safe edits and Taste Pins.
"#;

const DOC_REVIEW: &str = r#"# Visual QA & 3-Mode Decision Compute (`atomic://docs/review`)

Verify geometry locally in `<1 ms`, then optionally layer batched visual checks without bloating agent context.

## 1. Local Structural Lint (Always Offline)
- Run `atomic_lint` with `skipDrafts: false` (default) and `lintComponentMatrix: true` for components.
- Structural checks cover WCAG contrast (`4.5:1` reading / `3.0:1` message), clipping, overlap, safe margins, `repeated_layout_silhouette`, and copy guardrails with zero network calls.

## 2. Context-Light PNGs & 1-Rev Binary Gate
- Pass `returnPng: "on_fail"` on `atomic_create` / `atomic_edit` when `visualCheck: true` is active: passing renders (`>= 0.85` confidence on all binary checks) omit the inline base64 PNG to keep context lean.
- Gate ONLY on binary verdicts (`visual_hierarchy_clear`, `no_awkward_crop_or_clip`, `balanced_whitespace_and_alignment`, `looks_polished_not_slop`, `text_readable_at_glance`). Never loop on noisy decimal scores.
- Cap automatic polish retries at **1 revision**. For A/B picks in `atomic_decide`, pass `swapVerify: true` to require order-swap invariance.

## 3. 3-Mode Decision Compute
Atomic supports three compute modes for `visualCheck` and `atomic_decide`:
- **BYO Key**: uses your OS-sealed API key (Windows DPAPI / macOS Keychain).
- **Hosted Pass**: uses a managed decision pass when configured.
- **Off (SOTA Fallback)**: zero external calls; returns `{ ok: false, fallback: true }` cleanly so the frontier agent inspects the rendered PNG directly.

```json
{
  "name": "atomic_lint",
  "arguments": {
    "project": "launch-kit",
    "lintComponentMatrix": true,
    "visualCheck": true,
    "allPages": true
  }
}
```

## Common Failure Modes
- **Retry loops on decimals**: trying to nudge a `3.9` score to `4.0`. Fix: stop after 1 structural fix once binary checks pass.
- **Ignoring `fallback: true`**: assuming visual QA passed when compute mode is `Off` or offline. Fix: inspect the rendered PNG before handoff.
- **Skipping drafts**: passing `skipDrafts: true` hides real contrast or clipping bugs.

Next: read `atomic://docs/handoff` to export verified screens or `atomic://docs/workflows` for `atomic_rollback`.
"#;

const DOC_HANDOFF: &str = r#"# Cross-Stack Handoff & Exports (`atomic://docs/handoff`)

Export one deterministic, offline-complete bundle from `atomic_render` covering code, local fonts, tokens, motion manifests, and video/interactive outputs.

## 1. Six-Stack Handoff Bundle (`format: "handoff"`)
`atomic_render` with `format: "handoff"` emits all 6 stacks automatically into the output folder (no `stack` argument needed):
1. **`html-css`**: semantic HTML + token-backed CSS variables.
2. **`react-tailwind`**: typed TSX page with Tailwind classes.
3. **`react-tokens`**: typed TSX page wired to `style.json` tokens.
4. **`svelte`**: Svelte components with reactive props and CSS custom properties.
5. **`swiftui`**: native SwiftUI views + color/type token extensions.
6. **`three-js`**: `ShaderMaterial` + `style.json` uniform bindings + pointer/orbit camera rig.

Every handoff bundle includes:
- Local `fonts/` with generated `@font-face` rules (zero CDN links).
- `motion-manifest.v1.json` (durations, easings, stage timings, shader phase params).
- `storyboard.v1.json` (frame sequence, captions, transitions, camera cues).
- Design tokens (`style.json` and optional `format: "dtcg"` W3C tokens).

```json
{
  "name": "atomic_render",
  "arguments": {
    "project": "launch-kit",
    "format": "handoff",
    "outPath": "dist/launch-handoff"
  }
}
```

## 2. Motion, Video & Interactive Formats
- Video: `mp4`, `mov` (ProRes 4444 straight alpha with `transparent: true`), `webm`, `gif`.
- Interactive HTML: `prototype_html`, `deck_html` (with optional `syncedPdf: true`), `journey_html`.
- Vector & raster: `png`, `webp`, `svg`, `tsx`, `dtcg`.

## Common Failure Modes
- **Missing local font files**: referencing a custom font without placing `.ttf`/`.otf` in `<project>/fonts/` or calling `register_font`.
- **Hardcoded colors in shaders/code**: using raw hexes instead of palette roles prevents `three-js` uniform sync and theme switching.
- **Exporting before strict lint**: always pass `strict: true` and `atomic_lint` before generating handoff bundles.

Next: read `atomic://docs/shaders-and-motion` for shader/video recipes or `atomic://docs/mcp-reference` for all format flags.
"#;

const DOC_MCP_REFERENCE: &str = include_str!("../docs/agent/mcp-reference.md");
const DOC_WORKFLOWS: &str = concat!(
    include_str!("../docs/agent/workflows-and-safety.md"),
    "\n\n## 12. Page Groups, Provenance & Offline-First Invariant\n",
    "- **Page Groups (`PageGroup`)**: organize multi-deliverable projects (Brand, Landing, App, Motion) into collapsible sidebar groups via `atomic_page` instead of splitting into separate project folders.\n",
    "- **Thread Provenance & Step Journal**: pass `provenance: { actor, threadId?, summary? }` on edits. Saved non-ephemeral projects append durable step records to `.atomic-journal/steps.jsonl` so every change stays traceable.\n",
    "- **Offline-First Invariant**: drawing, layout, tokens, `<1 ms` lint, live loopback preview, and cross-stack handoff run 100% locally with zero accounts, zero API keys, and zero background network calls.\n"
);
const DOC_OPS_REFERENCE: &str = include_str!("../docs/agent/ops-reference.md");
const DOC_SHADERS_MOTION: &str = include_str!("../docs/agent/shaders-and-motion.md");
const DOC_BOARD_FLOWS: &str = concat!(
    include_str!("../docs/agent/board-and-flows.md"),
    "\n\n## FlowScript & Phase 1 Flow Lint\n",
    "Plan user journeys in `flow.json` as a `FlowScript` before drawing pixels:\n",
    "- Define **places** (`id`, `name`, `job`, `primaryActions`, `affordances`) and transitions (`normal` and `error` paths) via `atomic_flow_edit`.\n",
    "- **Phase 1 Flow Lint** checks the graph pre-pixel for dead-end states, missing error/recovery paths, orphan screens, and weak CTA information scent so structural UX flaws are fixed before layout begins.\n"
);

#[derive(Clone, Serialize, Deserialize)]
struct CheckpointRevision {
    scene: Scene,
    style: StylePack,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    applied: Vec<(Id, Node)>,
}

const MAX_MCP_LINE_BYTES: usize = 32 * 1024 * 1024;
const MAX_PROJECT_JSON_BYTES: u64 = 32 * 1024 * 1024;

pub(crate) fn serve(default_project: Option<PathBuf>) -> Result<(), String> {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut out = stdout.lock();
    let mut server = Server::new(default_project);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = (&mut reader)
            .take((MAX_MCP_LINE_BYTES + 1) as u64)
            .read_until(b'\n', &mut buf)
            .map_err(|e| format!("MCP stdin read error: {e}"))?;
        if n == 0 {
            break;
        }
        if buf.len() > MAX_MCP_LINE_BYTES {
            // Drain the remainder of the oversized line so framing stays synchronized.
            if !buf.ends_with(b"\n") {
                let mut discard = Vec::new();
                loop {
                    discard.clear();
                    let m = (&mut reader)
                        .take(64 * 1024)
                        .read_until(b'\n', &mut discard)
                        .map_err(|e| format!("MCP stdin read error: {e}"))?;
                    if m == 0 || discard.ends_with(b"\n") {
                        break;
                    }
                }
            }
            let reply = err_reply(
                Value::Null,
                -32600,
                format!("MCP request line exceeds {} byte limit", MAX_MCP_LINE_BYTES),
            );
            let text = serde_json::to_string(&reply).map_err(|e| e.to_string())?;
            writeln!(out, "{text}").map_err(|e| format!("MCP stdout write error: {e}"))?;
            out.flush().map_err(|e| format!("MCP stdout flush error: {e}"))?;
            continue;
        }
        let line = match String::from_utf8(std::mem::take(&mut buf)) {
            Ok(s) => s,
            Err(_) => {
                let reply = err_reply(Value::Null, -32700, "Invalid UTF-8 in MCP request".into());
                let text = serde_json::to_string(&reply).map_err(|e| e.to_string())?;
                writeln!(out, "{text}").map_err(|e| format!("MCP stdout write error: {e}"))?;
                out.flush().map_err(|e| format!("MCP stdout flush error: {e}"))?;
                continue;
            }
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(reply) = server.handle_line(trimmed) {
            let text = serde_json::to_string(&reply).map_err(|e| e.to_string())?;
            writeln!(out, "{text}").map_err(|e| format!("MCP stdout write error: {e}"))?;
            out.flush().map_err(|e| format!("MCP stdout flush error: {e}"))?;
        }
    }
    Ok(())
}

pub(crate) struct Server {
    default_project: Option<PathBuf>,
    client_name: Option<String>,
    presence_session_id: String,
    #[cfg(test)]
    pub(crate) test_prefs: Option<crate::recent::Preferences>,
    #[cfg(test)]
    pub(crate) test_allow_temp_prefix: Option<PathBuf>,
    #[cfg(test)]
    pub(crate) test_voice_env: Option<voice::VoiceEnv>,
    #[cfg(test)]
    pub(crate) test_voice_limits: Option<voice::VoiceLimits>,
    #[cfg(test)]
    pub(crate) test_skills_config_dir: Option<PathBuf>,
}

fn friendly_provider(raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("claude") {
        "Claude".into()
    } else if lower.contains("codex") || lower.contains("openai") {
        "Codex".into()
    } else if lower.contains("antigravity") {
        "Antigravity".into()
    } else if lower.contains("gemini") {
        "Gemini".into()
    } else if lower.contains("cursor") {
        "Cursor".into()
    } else if trimmed.is_empty() {
        "Agent".into()
    } else {
        trimmed.chars().take(28).collect()
    }
}

fn project_root_buf(file: &Path) -> PathBuf {
    crate::pages::project_root_for(file)
        .unwrap_or_else(|| file.parent().unwrap_or_else(|| Path::new(".")).to_path_buf())
}

fn page_rel(root: &Path, file: &Path) -> String {
    file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/")
}

fn resolve_page_info(file: &Path) -> (String, String) {
    let root = project_root_buf(file);
    let manifest = crate::pages::load_manifest(&root);
    if let Some(meta) = manifest.find_by_file(&root, file) {
        (meta.id.clone(), meta.name.clone())
    } else {
        // Not listed, or the list can't be read: a file under pages/ is still not the main page.
        match crate::pages::validate_page_file(&page_rel(&root, file)) {
            Ok(()) if file.file_name().is_some_and(|n| n != "atomic.json") => {
                let stem = file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                (stem.clone(), stem)
            }
            _ => ("main".into(), "Canvas".into()),
        }
    }
}

fn run_flow_scent_check(script: &crate::journey::FlowScript) -> Value {
    use crate::decision::{DecideInput, EvalOptions, Question};
    let mut summary = format!("FlowScript: {}\n", script.title);
    let mut questions = Vec::new();
    for place in script.places.iter().take(8) {
        let mut labels: Vec<&str> = Vec::new();
        for a in &place.primary_actions {
            if !a.trim().is_empty() {
                labels.push(a.trim());
            }
        }
        for a in &place.affordances {
            if !a.trim().is_empty() {
                labels.push(a.trim());
            }
        }
        summary.push_str(&format!(
            "- Place '{}' ({}): job='{}'; primaryActions={:?}; affordances={:?}\n",
            place.id, place.name, place.job, place.primary_actions, place.affordances
        ));
        if !labels.is_empty() {
            questions.push(Question::noul(
                &format!("scent_{}", place.id),
                &format!(
                    "For place '{}' (job: '{}'), do all CTA/affordance labels ({}) communicate clear information scent (specific action and outcome) without vague generic wording?",
                    place.id,
                    place.job,
                    labels.join(", ")
                ),
            ));
        }
    }
    if questions.is_empty() {
        return json!({
            "ok": true,
            "fallback": false,
            "reason": "no_cta_labels",
            "questionCount": 0
        });
    }
    let inputs = [DecideInput::Text {
        label: Some("flow_script".into()),
        text: summary,
    }];
    crate::decision::run_decide(
        &inputs,
        &questions,
        false,
        &crate::decision::resolve_keys(),
        &EvalOptions::default(),
        &crate::decision::CurlTransport,
    )
}

impl Server {
    pub(crate) fn new(default_project: Option<PathBuf>) -> Self {
        let nonce = uuid::Uuid::new_v4().simple().to_string();
        Self {
            default_project,
            client_name: None,
            presence_session_id: format!("p{}-{}", std::process::id(), &nonce[..6]),
            #[cfg(test)]
            test_prefs: None,
            #[cfg(test)]
            test_allow_temp_prefix: None,
            #[cfg(test)]
            test_voice_env: None,
            #[cfg(test)]
            test_voice_limits: None,
            #[cfg(test)]
            test_skills_config_dir: None,
        }
    }

    fn run_voice_check(
        &self,
        scene: &Scene,
        pack: &StylePack,
        scope: voice::VoiceScope,
        baseline: Option<&voice::BaselineCopy>,
        skip_drafts: bool,
    ) -> voice::VoiceCheckReport {
        #[cfg(test)]
        {
            let env = self.test_voice_env.clone().unwrap_or(voice::VoiceEnv {
                explicit_cli: None,
            });
            let limits = self.test_voice_limits.unwrap_or_default();
            voice::check_scene_with(scene, pack, scope, baseline, skip_drafts, &env, limits)
        }
        #[cfg(not(test))]
        {
            voice::check_scene(scene, pack, scope, baseline, skip_drafts)
        }
    }

    fn lookup_scope(&self, explicit_project: Option<PathBuf>) -> crate::project_lookup::LookupScope {
        #[cfg(test)]
        {
            crate::project_lookup::LookupScope {
                bound_project: self.default_project.clone(),
                explicit_project,
                prefs: self.test_prefs.clone().unwrap_or_default(),
                allow_temp_prefix: self.test_allow_temp_prefix.clone(),
                check_bench_env: false,
            }
        }
        #[cfg(not(test))]
        {
            crate::project_lookup::LookupScope::for_mcp(self.default_project.clone(), explicit_project)
        }
    }

    fn provider_label(&self, prov: Option<&crate::branches::ActorProvenance>) -> String {
        if let Some(p) = prov
            && !p.actor.trim().is_empty()
        {
            return friendly_provider(&p.actor);
        }
        if let Some(name) = self.client_name.as_deref() {
            return friendly_provider(name);
        }
        "Agent".into()
    }

    fn resolve_presence_identity(
        &self,
        args: &Value,
        prov: Option<&crate::branches::ActorProvenance>,
    ) -> (String, String, String, u8) {
        let p_obj = args.get("presence").and_then(Value::as_object);
        let raw_provider = p_obj
            .and_then(|o| o.get("actor").or_else(|| o.get("provider")))
            .and_then(Value::as_str)
            .map(friendly_provider)
            .unwrap_or_else(|| self.provider_label(prov));
        let run_id = p_obj
            .and_then(|o| o.get("runId").or_else(|| o.get("run_id")))
            .and_then(Value::as_str)
            .or_else(|| {
                args.get("runId")
                    .or_else(|| args.get("run_id"))
                    .and_then(Value::as_str)
            })
            .or_else(|| prov.and_then(|p| p.run_id.as_deref()));
        let ticket = p_obj
            .and_then(|o| o.get("ticket"))
            .and_then(Value::as_str)
            .or_else(|| prov.and_then(|p| p.ticket.as_deref()));
        let task_name = p_obj
            .and_then(|o| o.get("taskName").or_else(|| o.get("task_name")).or_else(|| o.get("name")))
            .and_then(Value::as_str)
            .or_else(|| {
                args.get("taskName")
                    .or_else(|| args.get("task_name"))
                    .and_then(Value::as_str)
            });
        crate::agent_presence::resolve_actor_identity_scoped(
            Some(&self.presence_session_id),
            &raw_provider,
            run_id,
            ticket,
            task_name,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn commit_presence(
        &self,
        scene: &Scene,
        page_id: &str,
        args: &Value,
        prov: Option<&crate::branches::ActorProvenance>,
        mode: crate::agent_presence::PresenceMode,
        branch_id: Option<&str>,
        action: crate::agent_presence::PresenceAction,
        direct: &[Id],
        before: Option<&Scene>,
        revision: Option<(Option<&str>, String)>,
    ) -> crate::agent_presence::AgentPresenceRecord {
        let (actor_key, actor_id, display_name, color_index) =
            self.resolve_presence_identity(args, prov);
        let (ids, added_count, changed_count) =
            crate::agent_presence::changes(before, scene, direct);
        let (target_ids, targets) = crate::agent_presence::summarize_targets(scene, &ids);
        let bounds = targets.first().map(|t| t.bounds);
        let ttl_ms = args
            .get("presence")
            .and_then(|v| v.get("ttlMs").or_else(|| v.get("ttl_ms")))
            .and_then(Value::as_u64)
            .unwrap_or(crate::agent_presence::DEFAULT_COMMIT_TTL_MS)
            .clamp(
                crate::agent_presence::MIN_TTL_MS,
                crate::agent_presence::MAX_TTL_MS,
            );
        let now = crate::agent_presence::now_ms();
        let receipts = revision
            .map(|(before, after)| crate::agent_presence::Receipt {
                id: uuid::Uuid::new_v4().simple().to_string(),
                at_ms: now,
                expires_ms: now.saturating_add(ttl_ms),
                before: before.map(str::to_owned),
                after,
                targets: targets.clone(),
            })
            .into_iter()
            .collect();
        crate::agent_presence::AgentPresenceRecord {
            ephemeral: true,
            schema_version: crate::agent_presence::SCHEMA_VERSION,
            actor_key,
            actor_id,
            display_name,
            color_index,
            project_id: scene.project_id.clone(),
            page_id: page_id.to_owned(),
            mode,
            branch_id: branch_id.map(str::to_owned),
            action,
            target_ids,
            targets,
            receipts,
            target_label: None,
            bounds,
            point: None,
            added_count,
            changed_count,
            updated_at_ms: now,
            expires_at_ms: now.saturating_add(ttl_ms),
        }
    }

    pub(crate) fn handle_line(&mut self, line: &str) -> Option<Value> {
        let req: Value = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(err) => {
                return Some(json!({
                    "jsonrpc": "2.0",
                    "id": Value::Null,
                    "error": { "code": -32700, "message": format!("Parse error: {err}") }
                }));
            }
        };
        let id = req.get("id").cloned();
        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
        let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

        // JSON-RPC notifications omit `id` and must not emit a response.
        let Some(id) = id else {
            return None;
        };

        match method {
            "initialize" => {
                if let Some(cname) = params
                    .get("clientInfo")
                    .and_then(|ci| ci.get("name"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    self.client_name = Some(cname.to_owned());
                }
                let requested = params
                    .get("protocolVersion")
                    .and_then(Value::as_str)
                    .unwrap_or("2024-11-05");
                let protocol = match requested {
                    "2025-03-26" | "2024-11-05" => requested,
                    _ => "2024-11-05",
                };
                Some(ok_reply(
                    id,
                    json!({
                        "protocolVersion": protocol,
                        "capabilities": { "tools": {}, "resources": {} },
                        "serverInfo": {
                            "name": SERVER_NAME,
                            "version": SERVER_VERSION
                        },
                        "instructions": "Atomic is a native local-first design app that runs offline-safe with zero accounts or API keys required. Use these MCP tools (never hand-edit project JSON); committed edits land in an open window as one undo step. Before creating a new project, call atomic_inspect with action:'discover' to reuse an existing local project; keep related deliverables inside ONE project using `page` (+ `group` / `pageKind`) unless allowNewProject:true is passed. Pass strict:true on atomic_create/atomic_edit, keep skipDrafts:false on atomic_lint, and pass provenance:{ actor, runId } for live multi-agent cursors (optional expectedStateHash for CAS). Saved != ready for external handoff; fix LINT_BLOCKED/VOICE_POLICY_BLOCKED targets directly. Start by reading `atomic://docs/index` to pull ONLY the doc slice needed for your current task."
                    }),
                ))
            }
            "ping" => Some(ok_reply(id, json!({}))),
            "resources/list" => Some(ok_reply(id, json!({ "resources": resource_list() }))),
            "resources/read" => {
                let uri = params.get("uri").and_then(Value::as_str).unwrap_or("");
                #[cfg(test)]
                let skills_cfg = self.test_skills_config_dir.as_deref();
                #[cfg(not(test))]
                let skills_cfg: Option<&Path> = None;
                match read_resource_with_skills_dir(uri, skills_cfg) {
                    Ok(contents) => Some(ok_reply(id, json!({ "contents": contents }))),
                    Err(msg) => Some(err_reply(id, -32602, msg)),
                }
            }
            "tools/list" => Some(ok_reply(id, json!({ "tools": tool_schemas() }))),
            "tools/call" => {
                let name = params.get("name").and_then(Value::as_str).unwrap_or("");
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                #[cfg(not(test))]
                let started = std::time::Instant::now();
                let (result, classified) = self.call_tool_classified(name, &args);
                #[cfg(not(test))]
                crate::diagnostics::tool(
                    name,
                    classified.diagnostic_status(),
                    classified.code,
                    started.elapsed(),
                );
                #[cfg(test)]
                let _ = classified;
                Some(ok_reply(id, result))
            }
            other => Some(err_reply(id, -32601, format!("Method not found: {other}"))),
        }
    }

    fn resolve_root_file(&self, args: &Value) -> Result<PathBuf, String> {
        let raw = args
            .get("project")
            .and_then(Value::as_str)
            .map(crate::recent::normalize_platform_path)
            .or_else(|| self.default_project.clone())
            .ok_or_else(|| "Missing 'project' path (pass path/to/atomic.json or project directory)".to_string())?;
        if raw.as_os_str().is_empty() {
            return Err("Project path cannot be empty".into());
        }
        if crate::encoding::is_unc_or_device_path(&raw) {
            return Err(format!("UNC or device project path rejected: {}", raw.display()));
        }
        if is_sensitive_os_path(&raw) {
            return Err(format!("Sensitive system path rejected: {}", raw.display()));
        }
        if fs::symlink_metadata(&raw).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("Refusing symlink project path: {}", raw.display()));
        }
        if fs::canonicalize(&raw).is_ok_and(|real| is_sensitive_os_path(&real)) {
            return Err(format!("Sensitive system path rejected: {}", raw.display()));
        }
        if raw.file_name().is_some_and(|n| n == "atomic.json") {
            Ok(raw)
        } else if !raw.is_dir() && (raw.extension().is_some() || raw.is_file()) {
            Err("Project path must be a folder or an atomic.json file".into())
        } else {
            Ok(raw.join("atomic.json"))
        }
    }

    /// A second project argument as a directory, held to the same rules as `project`.
    fn project_dir_arg(&self, raw: &str) -> Result<PathBuf, String> {
        self.resolve_root_file(&json!({ "project": raw })).map(|file| project_root_buf(&file))
    }

    fn resolve_project(&self, args: &Value) -> Result<PathBuf, String> {
        let file = self.resolve_root_file(args)?;
        if let Some(page) = args
            .get("page")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(root) = crate::pages::project_root_for(&file)
        {
            let manifest = crate::pages::read_manifest(&root)?;
            let target = manifest
                .page_path(&root, page)
                .ok_or_else(|| format!("Page '{page}' not found in {}", root.display()))?;
            return Ok(target);
        }
        Ok(file)
    }

    fn call_tool_classified(&mut self, name: &str, args: &Value) -> (Value, outcome::ToolOutcome) {
        let normalized_args = normalize_path_args(args);
        let args = &normalized_args;
        if let Err(err) = validate_mcp_path_args(args) {
            return outcome::error_reply(err);
        }
        let result = match name {
            "atomic_inspect" => self.tool_inspect(args),
            "atomic_lint" => self.tool_lint(args),
            "atomic_create" => self.tool_create(args),
            "atomic_edit" => self.tool_edit(args),
            "atomic_render" => self.tool_render(args),
            "atomic_rollback" => self.tool_rollback(args),
            "atomic_branch" => self.tool_branch(args),
            "atomic_flow_inspect" => self.tool_flow_inspect(args),
            "atomic_flow_edit" => self.tool_flow_edit(args),
            "atomic_flow_attach_captures" => self.tool_flow_attach_captures(args),
            "atomic_source_search" => self.tool_source_search(args),
            "atomic_source_import" => self.tool_source_import(args),
            "atomic_open" => self.tool_open(args),
            "atomic_isometric" => self.tool_isometric(args),
            "atomic_board" => self.tool_board(args),
            "atomic_page" => self.tool_page(args),
            "atomic_decide" => self.tool_decide(args),
            _ => Err(format!("Unknown tool: {name}")),
        };
        match result {
            Ok(ToolOut { mut payload, png }) => {
                let classified = outcome::classify_ok(name, &payload);
                outcome::attach_to_payload(&mut payload, classified);
                if payload["voiceCheck"]["status"] == "not_configured"
                    && let Some(map) = payload.as_object_mut()
                {
                    map.remove("voiceCheck");
                }
                let mut text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".into());
                // `isError` stays false, as documented, so the refusal has to be the first thing read.
                if let Some(said) = outcome::refusal(&payload, classified) {
                    text = format!("{{\"notSaved\":{},\n{}", json!(said), &text[1..]);
                }
                let mut content = vec![json!({ "type": "text", "text": text })];
                if let Some(bytes) = png {
                    content.push(json!({
                        "type": "image",
                        "mimeType": "image/png",
                        "data": crate::encoding::base64_encode(&bytes)
                    }));
                }
                // No `structuredContent`: Claude Code shows the model that field alone and drops the
                // text, so the layer ids, findings and warnings would never be read. The text
                // carries the same outcome fields.
                (json!({ "content": content, "isError": false }), classified)
            }
            Err(err) => outcome::error_reply(err),
        }
    }

    fn tool_inspect(&self, args: &Value) -> Result<ToolOut, String> {
        let action_str = args
            .get("action")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let wants_discover = action_str.eq_ignore_ascii_case("discover")
            || args
                .get("discover")
                .and_then(Value::as_bool)
                .unwrap_or(false);
        if wants_discover {
            let explicit_project = args
                .get("project")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(crate::recent::normalize_platform_path);
            let scope = self.lookup_scope(explicit_project);
            let query = crate::project_lookup::LookupQuery {
                query: args
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                project_id: args
                    .get("projectId")
                    .or_else(|| args.get("project_id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                limit: args.get("limit").and_then(Value::as_u64).map(|v| v as usize),
            };
            let result = crate::project_lookup::discover_projects(&scope, &query);
            let payload = serde_json::to_value(&result).map_err(|e| e.to_string())?;
            return Ok(ToolOut { payload, png: None });
        }

        if action_str.eq_ignore_ascii_case("scan_frontend") {
            let raw = args
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "action:'scan_frontend' requires a non-empty 'path' directory".to_string())?;
            let target = crate::recent::normalize_platform_path(raw);
            let payload = scan_frontend_repo(&target)?;
            return Ok(ToolOut { payload, png: None });
        }

        if action_str.eq_ignore_ascii_case("presence")
            || action_str.eq_ignore_ascii_case("heartbeat")
        {
            if args
                .get("dryRun")
                .or_else(|| args.get("dry_run"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                return Err("Presence is ephemeral and does not support dryRun".into());
            }
            let file = self.resolve_project(args)?;
            let (scene, _doc) = load_project(&file)?;
            let root = project_root_buf(&file);
            let (page_id, _page_name) = resolve_page_info(&file);
            let provenance = parse_provenance(args)?;
            let (actor_key, actor_id, display_name, color_index) =
                self.resolve_presence_identity(args, provenance.as_ref());
            let clear = args.get("clear").and_then(Value::as_bool).unwrap_or(false);
            if clear {
                crate::agent_presence::clear_actor(&root, &actor_key);
                return Ok(ToolOut {
                    payload: json!({
                        "ok": true,
                        "cleared": true,
                        "actorKey": actor_key,
                        "page": page_id,
                        "projectId": scene.project_id,
                    }),
                    png: None,
                });
            }
            let branch_id = args
                .get("branch")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("main"))
                .map(crate::branches::sanitize_branch_id)
                .transpose()?;
            let branch = branch_id
                .as_deref()
                .map(|id| crate::branches::load_branch(&root, id))
                .transpose()?;
            if branch.as_ref().is_some_and(|b| {
                b.base_project_id != scene.project_id
                    || b.status != crate::branches::BranchStatus::Pending
            }) {
                return Err("Focus requires a pending branch of this project".into());
            }
            let focus = branch.as_ref().map_or(&scene, |b| &b.scene);
            let ids = selected_ids(focus, args.get("select"))?.unwrap_or_default();
            let (target_ids, targets) = crate::agent_presence::summarize_targets(focus, &ids);
            let mut bounds = targets.first().map(|t| t.bounds);
            let mut point = None;
            if bounds.is_none()
                && let Some(arr) = args.get("bounds").and_then(Value::as_array)
                && arr.len() == 4
            {
                let vals: Vec<f64> = arr.iter().filter_map(Value::as_f64).collect();
                if vals.len() == 4
                    && vals.iter().all(|v| v.is_finite())
                    && vals[2] >= vals[0]
                    && vals[3] >= vals[1]
                {
                    bounds = Some([vals[0], vals[1], vals[2], vals[3]]);
                    point = Some([vals[2], vals[1]]);
                }
            }
            if let Some(arr) = args.get("point").and_then(Value::as_array)
                && arr.len() == 2
                && let (Some(x), Some(y)) = (arr[0].as_f64(), arr[1].as_f64())
                && x.is_finite()
                && y.is_finite()
            {
                point = Some([x, y]);
            }
            let action = args
                .get("operation")
                .or_else(|| args.get("actionKind"))
                .or_else(|| args.get("action_kind"))
                .and_then(Value::as_str)
                .and_then(crate::agent_presence::PresenceAction::parse)
                .unwrap_or(crate::agent_presence::PresenceAction::Select);
            if action == crate::agent_presence::PresenceAction::Applied {
                return Err("Only a successful write can report applied".into());
            }
            let mode = crate::agent_presence::PresenceMode::Working;
            let ttl_ms = args
                .get("ttlMs")
                .or_else(|| args.get("ttl_ms"))
                .or_else(|| {
                    args.get("presence")
                        .and_then(|v| v.get("ttlMs").or_else(|| v.get("ttl_ms")))
                })
                .and_then(Value::as_u64)
                .unwrap_or(crate::agent_presence::DEFAULT_HEARTBEAT_TTL_MS)
                .clamp(
                    crate::agent_presence::MIN_TTL_MS,
                    crate::agent_presence::MAX_TTL_MS,
                );
            let now = crate::agent_presence::now_ms();
            let rec = crate::agent_presence::AgentPresenceRecord {
                ephemeral: true,
                schema_version: crate::agent_presence::SCHEMA_VERSION,
                actor_key: actor_key.clone(),
                actor_id,
                display_name: display_name.clone(),
                color_index,
                project_id: scene.project_id.clone(),
                page_id: page_id.clone(),
                mode,
                branch_id,
                action,
                target_ids,
                target_label: None,
                targets,
                receipts: vec![],
                bounds,
                point,
                added_count: 0,
                changed_count: 0,
                updated_at_ms: now,
                expires_at_ms: now.saturating_add(ttl_ms),
            };
            if !rec.is_valid_at(now) || rec.anchor_world().is_none() {
                return Err("Report an actual focus with select, bounds or point".into());
            }
            crate::agent_presence::write_record(&root, &rec)?;
            return Ok(ToolOut {
                payload: json!({
                    "ok": true,
                    "published": true,
                    "actorKey": actor_key,
                    "displayName": display_name,
                    "page": page_id,
                    "projectId": scene.project_id,
                    "mode": mode,
                    "action": action,
                    "expiresAtMs": rec.expires_at_ms,
                }),
                png: None,
            });
        }

        let file = self.resolve_project(args)?;
        let (scene, doc) = load_project(&file)?;
        let root = crate::pages::project_root_for(&file)
            .unwrap_or_else(|| file.parent().unwrap_or_else(|| Path::new(".")).to_path_buf());
        let scoped = maybe_subset(&scene, args.get("select"))?;
        let target = scoped.as_ref().unwrap_or(&scene);
        let summary_only = args
            .get("summaryOnly")
            .or_else(|| args.get("summary_only"))
            .or_else(|| args.get("compact"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let view = parse_nodes_view(
            args.get("nodes"),
            if summary_only { NodesView::Summary } else { NodesView::All },
        )?;
        let offset = args.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
        let limit = args.get("limit").and_then(Value::as_u64).map(|v| v as usize);
        let report = lint::check_with_options(
            target,
            &doc.pack,
            &lint::slate_lint_options(&doc.pack, None, false),
        );
        let (page_id, _page_name) = resolve_page_info(&file);
        let include_provenance = args
            .get("includeProvenance")
            .or_else(|| args.get("include_provenance"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let state_hash = compute_state_hash(&file, &root);
        // summaryOnly alone answers with counts and token names; asking for rows too (nodes,
        // limit or offset) keeps the paged summary-row view.
        let wants_rows = ["nodes", "limit", "offset"].iter().any(|k| args.get(*k).is_some());
        if summary_only && !wants_rows {
            let token_names: Vec<String> = serde_json::to_value(&doc.pack.palette)
                .ok()
                .and_then(|v| v.as_object().map(|o| o.keys().cloned().collect()))
                .unwrap_or_default();
            let frame_count = target
                .order
                .iter()
                .filter(|&&id| target.nodes[id].is_frame() && target.nodes[id].parent.is_none())
                .count();
            let mut payload = json!({
                "project": file.display().to_string(),
                "page": page_id,
                "projectId": scene.project_id,
                "stateHash": state_hash,
                "packName": doc.pack.name,
                "mode": crate::system_tokens::active(&doc.pack),
                "tokens": token_names,
                "frameCount": frame_count,
                "totalNodes": target.order.len(),
                "componentCount": target.components.len(),
                "branchCount": crate::branches::list_branches(&root).len(),
                "hasFlow": crate::journey::flow_path(&root).is_file(),
                "pages": crate::pages::list_pages(&root)?,
                "lint": {
                    "ok": report.ok,
                    "errorCount": report.error_count,
                    "warningCount": report.warning_count,
                },
            });
            if include_provenance {
                payload["provenance"] = serde_json::to_value(
                    crate::journal::summarize_provenance(&root, 64),
                )
                .map_err(|e| e.to_string())?;
            }
            return Ok(ToolOut { payload, png: None });
        }
        let mut payload = json!({
            "project": file.display().to_string(),
            "page": page_id,
            "projectId": scene.project_id,
            "stateHash": state_hash,
            "packId": doc.pack.id,
            "packName": doc.pack.name,
            "mode": crate::system_tokens::active(&doc.pack),
            "palette": doc.pack.palette,
            "typography": doc.pack.typography,
            "layout": doc.pack.layout,
            "motion": doc.pack.motion,
            "protoVars": scene.proto_vars,
            "exportBounds": BoundsRect::from(target.export_bounds()),
            "totalNodes": target.order.len(),
            "pages": crate::pages::read_manifest(&root)?,
            "deckManifest": scene.deck_manifest,
            "datasets": scene.datasets,
            "availableVessels": crate::vessels::builtin_vessels().into_iter().map(|v| v.id).collect::<Vec<_>>(),
            "availableStarters": crate::starter_layouts::ids(),
            "branches": crate::branches::list_branches(&root),
            "hasFlow": crate::journey::flow_path(&root).is_file(),
            "components": describe_components(target),
            "nodes": describe_nodes_filtered(target, &doc.pack, view, None, offset, limit),
            "lint": report,
        });
        if include_provenance {
            payload["provenance"] = serde_json::to_value(
                crate::journal::summarize_provenance(&root, 64),
            )
            .map_err(|e| e.to_string())?;
        }
        Ok(ToolOut { payload, png: None })
    }

    fn tool_lint(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let (scene, doc) = load_project(&file)?;
        let scoped = maybe_subset(&scene, args.get("select"))?;
        let opts = parse_lint_options(args, &doc.pack);
        let target = scoped.as_ref().unwrap_or(&scene);
        let mut report = lint::check_with_options(target, &doc.pack, &opts);
        let voice_scope = if scoped.is_some() {
            voice::VoiceScope::Selection
        } else {
            voice::VoiceScope::Scene
        };
        let voice_report = self.run_voice_check(target, &doc.pack, voice_scope, None, opts.skip_drafts);
        report.review_coverage.apply_voice_outcome(
            voice_report.is_configured(),
            voice_report.is_full_scene_verified(),
            voice_report.is_delta_verified(),
        );
        let mut payload = serde_json::to_value(&report).map_err(|e| e.to_string())?;
        if voice_report.is_blocking() {
            payload["ok"] = Value::Bool(false);
        }
        payload["voiceCheck"] = serde_json::to_value(&voice_report).map_err(|e| e.to_string())?;
        if args
            .get("lintComponentMatrix")
            .or_else(|| args.get("lint_component_matrix"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            let matrix = components::lint_component_matrix(&scene, &doc.pack, &opts);
            if !matrix.ok {
                payload["ok"] = Value::Bool(false);
            }
            payload["componentMatrix"] = serde_json::to_value(matrix).map_err(|e| e.to_string())?;
        }
        let check_divergence = args
            .get("checkDivergence")
            .or_else(|| args.get("check_divergence"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tile_pages: Vec<String> = args
            .get("tilePages")
            .or_else(|| args.get("tile_pages"))
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        if check_divergence || !tile_pages.is_empty() {
            let root = project_root_buf(&file);
            let manifest = crate::pages::read_manifest(&root)?;
            let target = scoped.as_ref().unwrap_or(&scene);
            let mut tile_data: Vec<(Scene, StylePack)> = Vec::new();
            if !tile_pages.is_empty() {
                for name in &tile_pages {
                    if let Some(meta) = manifest.find(name) {
                        let sc = crate::pages::read_page_scene(&root, meta)?;
                        tile_data.push((sc, doc.pack.clone()));
                    } else if let Ok(bid) = crate::branches::sanitize_branch_id(name)
                        && let Ok(bf) = crate::branches::load_branch(&root, &bid)
                    {
                        tile_data.push((bf.scene, bf.style));
                    } else {
                        return Err(format!("Style tile page or branch '{name}' not found"));
                    }
                }
            } else {
                let top_frames: Vec<crate::scene::Id> = target
                    .order
                    .iter()
                    .copied()
                    .filter(|&id| target.nodes[id].is_frame() && target.nodes[id].parent.is_none())
                    .collect();
                if (2..=3).contains(&top_frames.len()) {
                    for fid in top_frames {
                        let mut sub = Scene::default();
                        crate::pages::copy_subtree(target, fid, &mut sub, 0.0, 0.0);
                        tile_data.push((sub, doc.pack.clone()));
                    }
                } else if manifest.pages.len() >= 2 {
                    for meta in manifest.pages.iter().take(3) {
                        if let Ok(sc) = crate::pages::read_page_scene(&root, meta) {
                            tile_data.push((sc, doc.pack.clone()));
                        }
                    }
                } else {
                    tile_data.push((target.clone(), doc.pack.clone()));
                }
            }
            let refs: Vec<(&Scene, &StylePack)> =
                tile_data.iter().map(|(s, p)| (s, p)).collect();
            let div = crate::lint::check_style_tile_divergence(&refs);
            payload["divergence"] = serde_json::to_value(div).map_err(|e| e.to_string())?;
        }
        if args
            .get("visualCheck")
            .or_else(|| args.get("visual_check"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            // Opt-in, advisory only: never changes `ok` / `errorCount`.
            let all_pages = args
                .get("allPages")
                .or_else(|| args.get("all_pages"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if all_pages && scoped.is_none() {
                let root = project_root_buf(&file);
                let manifest = crate::pages::read_manifest(&root)?;
                let mut borderline_all: Vec<String> = Vec::new();
                let mut page_targets: Vec<(String, String, PathBuf)> = Vec::new();
                for pm in &manifest.pages {
                    let pfile = root.join(&pm.file);
                    if pfile.is_file() {
                        page_targets.push((pm.id.clone(), pm.name.clone(), pfile));
                    }
                }
                if page_targets.is_empty() {
                    let (pid, pname) = resolve_page_info(&file);
                    page_targets.push((pid, pname, file.clone()));
                }
                for (_, _, pfile) in &page_targets {
                    if let Ok((pscene, pdoc)) = load_project(pfile) {
                        let prep = lint::check_with_options(&pscene, &pdoc.pack, &opts);
                        for s in borderline_lint_strings(&pscene, &prep) {
                            if !borderline_all.contains(&s) {
                                borderline_all.push(s);
                            }
                        }
                    }
                }
                payload["visualCheck"] = crate::decision::visual_check_batch(
                    || {
                        let mut rendered = Vec::new();
                        for (pid, pname, pfile) in &page_targets {
                            let (pscene, pdoc) = load_project(pfile)?;
                            if pscene.nodes.is_empty() {
                                continue;
                            }
                            let img = output::render_rgba(&pscene, &pdoc.pack, 1.0, false, true)?;
                            let mut buf = Vec::new();
                            image::DynamicImage::ImageRgba8(img)
                                .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
                                .map_err(|e| e.to_string())?;
                            rendered.push(crate::decision::BatchVisualPage {
                                id: pid.clone(),
                                name: pname.clone(),
                                png: buf,
                            });
                        }
                        Ok(rendered)
                    },
                    &borderline_all,
                    &crate::decision::resolve_keys(),
                    &crate::decision::EvalOptions::default(),
                    &crate::decision::CurlTransport,
                );
            } else {
                let target = scoped.as_ref().unwrap_or(&scene);
                let borderline = borderline_lint_strings(target, &report);
                payload["visualCheck"] = crate::decision::visual_check(
                    || {
                        let img = output::render_rgba(target, &doc.pack, 1.0, false, true)?;
                        let mut buf = Vec::new();
                        image::DynamicImage::ImageRgba8(img)
                            .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
                            .map_err(|e| e.to_string())?;
                        Ok(buf)
                    },
                    &borderline,
                    &crate::decision::resolve_keys(),
                    &crate::decision::EvalOptions::default(),
                    &crate::decision::CurlTransport,
                );
            }
        }
        Ok(ToolOut { payload, png: None })
    }

    fn tool_decide(&self, args: &Value) -> Result<ToolOut, String> {
        use crate::decision::{DecideInput, EvalOptions, MediaKind, Question};

        let raw_inputs = args
            .get("inputs")
            .and_then(Value::as_array)
            .ok_or_else(|| "atomic_decide requires an 'inputs' array".to_string())?;
        if raw_inputs.is_empty() {
            return Err("atomic_decide 'inputs' must not be empty".to_string());
        }
        if raw_inputs.len() > 64 {
            return Err("atomic_decide supports at most 64 inputs per batch".to_string());
        }

        let raw_questions = args
            .get("questions")
            .and_then(Value::as_array)
            .ok_or_else(|| "atomic_decide requires a 'questions' array".to_string())?;
        if raw_questions.is_empty() {
            return Err("atomic_decide 'questions' must not be empty".to_string());
        }
        if raw_questions.len() > 64 {
            return Err("atomic_decide supports at most 64 questions per batch".to_string());
        }

        let mut inputs = Vec::with_capacity(raw_inputs.len());
        for (i, item) in raw_inputs.iter().enumerate() {
            let kind = item
                .get("type")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("inputs[{i}] missing 'type' (text | page | file)"))?
                .trim()
                .to_ascii_lowercase();
            let label = item
                .get("label")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            match kind.as_str() {
                "text" => {
                    let text = item
                        .get("text")
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("inputs[{i}] (text) missing 'text'"))?;
                    inputs.push(DecideInput::Text {
                        label,
                        text: text.to_owned(),
                    });
                }
                "page" => {
                    let page_name = item
                        .get("page")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("main");
                    let mut page_args = serde_json::Map::new();
                    if let Some(p) = item.get("project").or_else(|| args.get("project")) {
                        page_args.insert("project".into(), p.clone());
                    }
                    page_args.insert("page".into(), Value::String(page_name.to_owned()));
                    let file = self.resolve_project(&Value::Object(page_args))?;
                    let (scene, doc) = load_project(&file)?;
                    if scene.nodes.is_empty() {
                        return Err(format!("inputs[{i}] page '{page_name}' has no layers"));
                    }
                    let img = output::render_rgba(&scene, &doc.pack, 1.0, false, true)?;
                    let mut buf = Vec::new();
                    image::DynamicImage::ImageRgba8(img)
                        .write_to(&mut std::io::Cursor::new(&mut buf), image::ImageFormat::Png)
                        .map_err(|e| format!("inputs[{i}] PNG encode failed: {e}"))?;
                    inputs.push(DecideInput::Media {
                        label: label.or_else(|| Some(page_name.to_owned())),
                        kind: MediaKind::Image,
                        mime_type: "image/png".into(),
                        bytes: buf,
                    });
                }
                "file" => {
                    let path_str = item
                        .get("path")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .ok_or_else(|| format!("inputs[{i}] (file) missing 'path'"))?;
                    // The file leaves this computer, so it has to belong to the project.
                    let in_project = |e: String| {
                        format!("inputs[{i}] {e}. Only files inside the project can be sent. Import the file into the project first.")
                    };
                    let mut project_args = serde_json::Map::new();
                    if let Some(p) = item.get("project").or_else(|| args.get("project")) {
                        project_args.insert("project".into(), p.clone());
                    }
                    let file = self.resolve_root_file(&Value::Object(project_args)).map_err(in_project)?;
                    if !file.is_file() {
                        return Err(in_project(format!("No Atomic project at {}", file.display())));
                    }
                    let root = project_root_buf(&file);
                    let safe_path = resolve_mcp_input_file(Some(&root), path_str, 20 * 1024 * 1024)
                        .and_then(|p| crate::encoding::confine_existing_file(&root, &p))
                        .map_err(in_project)?;
                    let ext = safe_path.extension().and_then(|e| e.to_str()).unwrap_or("");
                    let (mkind, mime) = MediaKind::from_extension(ext).ok_or_else(|| {
                        format!("inputs[{i}] unsupported media extension '.{ext}'")
                    })?;
                    let bytes = crate::encoding::read_file_bounded(&safe_path, 20 * 1024 * 1024)
                        .map_err(|e| format!("inputs[{i}] {e}"))?;
                    inputs.push(DecideInput::Media {
                        label: label.or_else(|| {
                            safe_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(str::to_owned)
                        }),
                        kind: mkind,
                        mime_type: mime.into(),
                        bytes,
                    });
                }
                other => {
                    return Err(format!(
                        "inputs[{i}] unknown type '{other}' (use 'text', 'page', or 'file')"
                    ));
                }
            }
        }

        let mut questions = Vec::with_capacity(raw_questions.len());
        for (i, q) in raw_questions.iter().enumerate() {
            let id = q
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("questions[{i}] missing 'id'"))?;
            let qtype = q
                .get("type")
                .and_then(Value::as_str)
                .ok_or_else(|| format!("questions[{i}] missing 'type' (noul | choice | score)"))?
                .trim()
                .to_ascii_lowercase();
            let instructions = q
                .get("instructions")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| format!("questions[{i}] missing 'instructions'"))?;
            match qtype.as_str() {
                "noul" => questions.push(Question::noul(id, instructions)),
                "choice" => {
                    let opts_arr = q
                        .get("options")
                        .and_then(Value::as_array)
                        .ok_or_else(|| format!("questions[{i}] (choice) missing 'options' array"))?;
                    let opts_vec: Vec<&str> =
                        opts_arr.iter().filter_map(Value::as_str).collect();
                    if opts_vec.len() < 2 {
                        return Err(format!(
                            "questions[{i}] (choice) needs at least 2 string options"
                        ));
                    }
                    questions.push(Question::choice(id, instructions, &opts_vec));
                }
                "score" => {
                    let min_i = q.get("min").and_then(Value::as_i64).unwrap_or(1);
                    let max_i = q.get("max").and_then(Value::as_i64).unwrap_or(5);
                    if min_i < 0 || max_i > 100 || max_i <= min_i || (max_i - min_i) > 10 {
                        return Err(format!(
                            "questions[{i}] (score) requires 0 <= min < max <= 100 and span <= 10"
                        ));
                    }
                    questions.push(Question::score(id, instructions, min_i as u8, max_i as u8));
                }
                other => {
                    return Err(format!(
                        "questions[{i}] unknown type '{other}' (use 'noul', 'choice', or 'score')"
                    ));
                }
            }
        }

        let swap_verify = args
            .get("swapVerify")
            .or_else(|| args.get("swap_verify"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut opts = EvalOptions::default();
        if let Some(mc) = args
            .get("minConfidence")
            .or_else(|| args.get("min_confidence"))
            .and_then(Value::as_f64)
            && mc.is_finite()
        {
            opts.min_confidence = mc.clamp(0.0, 1.0);
        }

        let payload = crate::decision::run_decide(
            &inputs,
            &questions,
            swap_verify,
            &crate::decision::resolve_keys(),
            &opts,
            &crate::decision::CurlTransport,
        );
        Ok(ToolOut { payload, png: None })
    }

    fn tool_create(&self, args: &Value) -> Result<ToolOut, String> {
        let root_file = self.resolve_root_file(args)?;
        let root = project_root_buf(&root_file);
        optional_png_path(&root, args)?;
        let overwrite = args.get("overwrite").and_then(Value::as_bool).unwrap_or(false);
        let page_arg = args
            .get("page")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let page_kind = args
            .get("pageKind")
            .or_else(|| args.get("page_kind"))
            .and_then(Value::as_str)
            .map(crate::pages::PageKind::parse)
            .unwrap_or(crate::pages::PageKind::Canvas);
        let ephemeral = create_is_ephemeral(args)?;
        let dry_run_early = args
            .get("dryRun")
            .or_else(|| args.get("dry_run"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let allow_new_project = args
            .get("allowNewProject")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !root_file.exists() && !dry_run_early && !ephemeral && !allow_new_project {
            let scope = self.lookup_scope(None);
            let target_excluded = crate::project_lookup::is_excluded_project_path(
                &root_file,
                scope.allow_temp_prefix.as_deref(),
                scope.check_bench_env,
            );
            if !target_excluded {
                let name_arg = args.get("name").and_then(Value::as_str);
                let requested_pid = args
                    .get("projectId")
                    .or_else(|| args.get("project_id"))
                    .and_then(Value::as_str);
                let dupes = crate::project_lookup::find_duplicate_project_candidates(
                    &scope,
                    &root,
                    name_arg,
                    requested_pid,
                );
                if !dupes.is_empty() {
                    let reason = if dupes.len() == 1 {
                        format!(
                            "Likely duplicate of existing local project '{}' (zero files written). Reuse it by adding a page (atomic_page), moodboard reference (atomic_board), canvas frame or style token change (atomic_edit), or opening it in Atomic desktop for local threads (atomic_open; no MCP thread write tool) — or retry with allowNewProject: true for a distinct new project root.",
                            dupes[0].name
                        )
                    } else {
                        format!(
                            "{} existing local projects match '{}' (zero files written; no automatic choice made). Inspect candidates to choose which project to reuse, or retry with allowNewProject: true for a distinct new project root.",
                            dupes.len(),
                            dupes[0].name
                        )
                    };
                    let choices = crate::project_lookup::duplicate_guard_choices(
                        &dupes,
                        page_arg.or(name_arg),
                    );
                    let payload = json!({
                        "committed": false,
                        "dryRun": false,
                        "blockedBy": "duplicate_project_guard",
                        "reason": reason,
                        "requestedProject": root.display().to_string(),
                        "candidates": dupes,
                        "choices": choices,
                        "override": {
                            "param": "allowNewProject",
                            "value": true,
                            "note": "Pass allowNewProject: true only when you explicitly intend to create a distinct new project root."
                        },
                        "writeConsentInferred": false,
                    });
                    return Ok(ToolOut { payload, png: None });
                }
            }
        }

        // What the new page builds on: whether the project exists, and its shared style.
        let shared_state = || (root_file.is_file(), fs::read(root.join("style.json")).ok());
        let loaded_state = shared_state();
        let mut pending_page: Option<crate::pages::PageMeta> = None;
        let mut init_main_scene: Option<Scene> = None;
        let (file, mut scene, mut pack, page_id, page_name, is_fresh_project) =
            if let Some(pname) = page_arg {
            let manifest = crate::pages::read_manifest(&root)?;
            let (existing_project_id, existing_pack, fresh_root) = if root_file.is_file() {
                let (s0, d0) = load_project(&root_file)?;
                (s0.project_id, d0.pack, false)
            } else {
                let preset_name = args
                    .get("preset")
                    .and_then(Value::as_str)
                    .unwrap_or("editorial_warm");
                let p = match preset_name {
                    "paper_daylight" | "paper_light" | "paper" => crate::pack::paper_daylight(),
                    "studio_slate" | "slate" => crate::pack::studio_slate(),
                    "atomic_brand" | "brand" => crate::brand::style()?,
                    _ => crate::pack::editorial_warm(),
                };
                let mut main_sc = Scene::default();
                main_sc.root = Some(root.clone());
                let pid = main_sc.project_id.clone();
                init_main_scene = Some(main_sc);
                (pid, p, true)
            };

            if let Some(existing) = manifest.find(pname).cloned() {
                let target = root.join(&existing.file);
                if !overwrite && target.exists() {
                    return Err(format!(
                        "Page '{}' already exists at {} (pass overwrite=true or use atomic_edit with page='{}')",
                        existing.name,
                        target.display(),
                        existing.id
                    ));
                }
                let mut sc = Scene::default();
                sc.project_id = existing_project_id;
                sc.root = Some(root.clone());
                (target, sc, existing_pack, existing.id, existing.name, fresh_root)
            } else {
                let base = crate::pages::slugify(pname);
                let mut slug = base.clone();
                let mut n = 2usize;
                while manifest.pages.iter().any(|p| p.id == slug)
                    || root.join(format!("pages/{slug}.json")).exists()
                {
                    slug = format!("{base}-{n}");
                    n += 1;
                }
                let rel = format!("pages/{slug}.json");
                crate::pages::validate_page_file(&rel)?;
                let target = root.join(&rel);
                pending_page = Some(crate::pages::PageMeta {
                    id: slug.clone(),
                    name: pname.to_owned(),
                    kind: page_kind,
                    file: rel,
                    group: args
                        .get("group")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                });
                let mut sc = Scene::default();
                sc.project_id = existing_project_id;
                sc.root = Some(root.clone());
                (target, sc, existing_pack, slug, pname.to_owned(), fresh_root)
            }
        } else {
            if !overwrite && root_file.exists() {
                return Err(format!(
                    "Project already exists at {} (pass overwrite=true, pass page='...' to add a page, or use atomic_edit)",
                    root_file.display()
                ));
            }
            let preset_name = args
                .get("preset")
                .and_then(Value::as_str)
                .unwrap_or("editorial_warm");
            let (mut sc, pk) = match preset_name {
                "paper_daylight" | "paper_light" | "paper" => (Scene::default(), crate::pack::paper_daylight()),
                "studio_slate" | "slate" => (Scene::default(), crate::pack::studio_slate()),
                "atomic_brand" | "brand" => (
                    crate::brand::board()?,
                    crate::brand::style()?,
                ),
                _ => (Scene::default(), crate::pack::editorial_warm()),
            };
            sc.root = Some(root.clone());
            (root_file.clone(), sc, pk, "main".to_owned(), "Canvas".to_owned(), true)
        };
        let disable_default_banlist = args
            .get("disableDefaultBanlist")
            .or_else(|| args.get("disable_default_banlist"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || args
                .get("useDefaultBanlist")
                .or_else(|| args.get("use_default_banlist"))
                .and_then(Value::as_bool)
                == Some(false);
        if is_fresh_project && !disable_default_banlist {
            let guardrails = pack.guardrails.get_or_insert_with(Default::default);
            if guardrails.anti_slop_banlist.is_none() {
                guardrails.anti_slop_banlist =
                    Some(crate::pack::default_starter_anti_slop_banlist());
            }
        }
        crate::lettering::register_project_fonts(&root);
        if let Some(name) = args.get("name").and_then(Value::as_str)
            && !name.trim().is_empty()
        {
            pack.name = name.trim().to_owned();
        }
        let mut refs = HashMap::new();
        let mut staged_images: Vec<(String, Vec<u8>)> = Vec::new();
        let mut staged_fonts: Vec<(String, Vec<u8>)> = Vec::new();
        let mut sync_bank = false;
        let mut touched: Vec<Id> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        let orig_empty = scene.clone();
        let mut ops_ctx = OpsCtx::from_args(args);
        let had_ops = args
            .get("ops")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty());
        if let Some(ops) = args.get("ops").and_then(Value::as_array) {
            apply_ops(
                &mut scene,
                &mut pack,
                ops,
                &mut refs,
                &mut staged_images,
                &mut staged_fonts,
                &mut sync_bank,
                &mut touched,
                &mut warnings,
                &mut ops_ctx,
            )?;
        }
        let provenance = parse_provenance(args)?;
        if let Some(ref prov) = provenance {
            crate::branches::stamp_agent_provenance(&orig_empty, &mut scene, prov, None);
        }
        scene.validate().map_err(blame_ops_for_orphan_part)?;
        let mut lint_report = lint::check_with_options(
            &scene,
            &pack,
            &lint::slate_lint_options(&pack, None, false),
        );
        let voice_report = self.run_voice_check(&scene, &pack, voice::VoiceScope::Scene, None, false);
        lint_report.review_coverage.apply_voice_outcome(
            voice_report.is_configured(),
            voice_report.is_full_scene_verified(),
            voice_report.is_delta_verified(),
        );
        let dry_run = args
            .get("dryRun")
            .or_else(|| args.get("dry_run"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let default_strict = page_kind != crate::pages::PageKind::Board;
        let strict = parse_strict_flag(args, default_strict);
        let is_draft = !strict;
        let default_view = if had_ops { NodesView::Changed } else { NodesView::All };
        let nodes_view = parse_nodes_view(args.get("nodes"), default_view)?;
        let nodes_json = describe_nodes_filtered(
            &scene,
            &pack,
            nodes_view,
            Some(&touched),
            0,
            None,
        );
        let lint_blocked = strict && !lint_report.ok;
        let voice_blocked = strict && voice_report.is_blocking();
        if lint_blocked || voice_blocked {
            let error_code = if lint_blocked {
                "LINT_BLOCKED"
            } else {
                "VOICE_POLICY_BLOCKED"
            };
            let reason = match (lint_blocked, voice_blocked) {
                (true, true) => "Blocked by strict lint and voice policy gates (zero files written). Fix the blocking lint and voice issues before saving.",
                (true, false) => "Blocked by strict lint gate (zero files written).",
                (false, true) => "Blocked by strict voice policy gate (zero files written). Rewrite the flagged copy before saving (or pass draft: true only for unverified WIP drafts).",
                (false, false) => unreachable!(),
            };
            let mut payload = json!({
                "committed": false,
                "saved": false,
                "draft": is_draft,
                "readyForExternalHandoff": false,
                "reviewRequirements": build_handoff_status(false, lint_report.ok, false, is_draft, Some(&voice_report)),
                "dryRun": dry_run,
                "strictBlocked": true,
                "errorCode": error_code,
                "reason": reason,
                "exportBounds": BoundsRect::from(scene.export_bounds()),
                "totalNodes": scene.order.len(),
                "nodes": nodes_json,
                "lint": lint_report,
                "voiceCheck": voice_report,
            });
            if !warnings.is_empty() {
                payload["warnings"] = json!(warnings);
            }
            return Ok(ToolOut { payload, png: None });
        }
        let mut created_pages: Vec<crate::pages::PageMeta> = Vec::new();
        let mut presence = None;
        let checkpoint = if dry_run {
            None
        } else {
            fs::create_dir_all(&root).map_err(|e| e.to_string())?;
            // Drawing and checking can take a while, so the lock starts here. If someone saved in
            // the meantime, stop before writing over it.
            let lock = acquire_mcp_save_lock(&root)?;
            if shared_state() != loaded_state {
                return Err("CONFLICT: the project changed on disk while this page was being made. Re-inspect and retry.".into());
            }
            if let Some(page) = &pending_page {
                let manifest = crate::pages::read_manifest(&root)?;
                if manifest.pages.iter().any(|p| p.id == page.id) || manifest.find(&page.name).is_some() || file.exists() {
                    return Err(format!("CONFLICT: a page named '{}' was just added. Re-inspect and retry.", page.name));
                }
            }
            // Before any commit records the project, so it lands in the bench list, not Home.
            if ephemeral {
                crate::recent::write_ephemeral_session_meta(&root)?;
            }
            if let Some(main_sc) = init_main_scene.as_ref()
                && !root_file.exists()
            {
                commit_project_meta_locked(
                    &root_file,
                    main_sc,
                    &pack,
                    "mcp-init-main",
                    None,
                    None,
                    0,
                    None,
                    None,
                    &lock,
                    None,
                )?;
            }
            if let Some(parent) = file.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            for (rel, bytes) in &staged_images {
                crate::image_asset::commit_staged(&root, rel, bytes)?;
            }
            for (rel, bytes) in &staged_fonts {
                atomic_write(&root.join(rel), bytes)
                    .map_err(|e| format!("Write staged file '{rel}' failed: {e}"))?;
            }
            if sync_bank {
                let diff =
                    crate::vessels::diff_taste_bank(&root, &crate::vessels::builtin_vessels());
                if !diff.added.is_empty() || !diff.updated.is_empty() {
                    let _ = crate::vessels::write_taste_bank_cache(&root)?;
                }
            }
            if let Some(meta) = pending_page {
                crate::pages::register_page(&root, meta)?;
            }
            created_pages =
                commit_staged_pages(&root, &scene.project_id, &ops_ctx.staged_pages, &mut warnings)?;
            let prov_label = self.provider_label(provenance.as_ref());
            let summary = provenance
                .as_ref()
                .and_then(|p| p.summary.clone())
                .unwrap_or_else(|| format!("Created page {page_name} ({} layers)", scene.order.len()));
            let (ckpt, after) = commit_project_meta_locked(
                &file,
                &scene,
                &pack,
                "mcp-create",
                Some(&prov_label),
                Some(&summary),
                touched.len(),
                arg_thread_id(args),
                None,
                &lock,
                None,
            )?;
            drop(lock);
            let ops_slice: &[Value] = args
                .get("ops")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let action = if ops_slice.is_empty() {
                crate::agent_presence::PresenceAction::Draw
            } else {
                crate::agent_presence::classify_ops_action(ops_slice)
            };
            presence = Some(self.commit_presence(
                &scene,
                &page_id,
                args,
                provenance.as_ref(),
                crate::agent_presence::PresenceMode::MainCommit,
                None,
                action,
                &touched,
                None,
                Some((None, after)),
            ));
            Some(ckpt)
        };
        let return_mode = parse_return_png_mode(args);
        let want_visual = !dry_run
            && args
                .get("visualCheck")
                .or_else(|| args.get("visual_check"))
                .and_then(Value::as_bool)
                .unwrap_or(return_mode == ReturnPngMode::OnFail);
        let render_png = args
            .get("renderPng")
            .or_else(|| args.get("render_png"))
            .and_then(Value::as_bool)
            .unwrap_or((!scene.order.is_empty() && !dry_run) || want_visual);
        let scale = args.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
        let clear = args
            .get("transparent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let allow_flat = parse_allow_flat_fallback(args);
        let (png, png_path, shaded_fallback) = if (render_png || want_visual) && !scene.order.is_empty() {
            let mut preview_scene;
            let render_src = if !scene.proto_vars.is_empty()
                && scene.nodes.values().any(|n| n.proto_bind.is_some())
            {
                preview_scene = scene.clone();
                let vars = preview_scene.proto_vars.clone();
                let _ = crate::prototype::apply_state_to_scene(&mut preview_scene, &pack, &vars);
                &preview_scene
            } else {
                &scene
            };
            let (bytes, fb) = output::png_bytes_with_fallback(render_src, &pack, scale, clear, allow_flat)?;
            let written = if dry_run { None } else { write_optional_png(&root, args, &bytes)? };
            (Some(bytes), written, fb)
        } else {
            (None, None, None)
        };
        let visual_check_val = if want_visual {
            if let Some(ref png_bytes) = png {
                let borderline = borderline_lint_strings(&scene, &lint_report);
                Some(crate::decision::visual_check(
                    || Ok(png_bytes.clone()),
                    &borderline,
                    &crate::decision::resolve_keys(),
                    &crate::decision::EvalOptions::default(),
                    &crate::decision::CurlTransport,
                ))
            } else {
                None
            }
        } else {
            None
        };
        let mut png_suppressed = false;
        let png = match return_mode {
            ReturnPngMode::Never => None,
            ReturnPngMode::Always => png.filter(|_| include_png_base64(args)),
            ReturnPngMode::OnFail => {
                if visual_check_val
                    .as_ref()
                    .is_some_and(|vc| crate::decision::visual_check_passed(vc, crate::decision::DEFAULT_MIN_CONFIDENCE))
                {
                    png_suppressed = png.is_some();
                    None
                } else {
                    png.filter(|_| include_png_base64(args))
                }
            }
        };
        let state_hash = if dry_run {
            Value::Null
        } else {
            json!(compute_state_hash(&file, &root))
        };
        let mut payload = json!({
            "committed": !dry_run,
            "saved": !dry_run,
            "draft": is_draft,
            "readyForExternalHandoff": false,
            "reviewRequirements": build_handoff_status(!dry_run, lint_report.ok, false, is_draft, Some(&voice_report)),
            "dryRun": dry_run,
            "project": file.display().to_string(),
            "page": page_id,
            "atomicUrl": crate::recent::format_atomic_url_with_page(&root_file, Some(&page_id), None, None),
            "projectId": scene.project_id,
            "stateHash": state_hash,
            "checkpoint": checkpoint,
            "refs": refs_to_json(&refs),
            "components": if scene.components.is_empty() { Value::Null } else { json!(describe_components(&scene)) },
            "exportBounds": BoundsRect::from(scene.export_bounds()),
            "totalNodes": scene.order.len(),
            "nodes": nodes_json,
            "lint": compact_lint_json(&lint_report, &touched, 20),
            "voiceCheck": voice_report,
            "pngPath": png_path,
            "shadedFallback": shaded_fallback,
        });
        if let Some(vc) = visual_check_val {
            payload["visualCheck"] = vc;
            if png_suppressed {
                payload["pngSuppressedByVisualCheck"] = Value::Bool(true);
            }
        }
        attach_staged_pages(&mut payload, dry_run, &ops_ctx, &created_pages);
        if !ops_ctx.starters.is_empty() {
            payload["starters"] = json!(ops_ctx.starters);
        }
        if !warnings.is_empty() {
            payload["warnings"] = json!(warnings);
        }
        if let Some(rec) = presence {
            let _ = crate::agent_presence::write_record(&root, &rec);
        }
        Ok(ToolOut { payload, png })
    }

    fn tool_edit(&self, args: &Value) -> Result<ToolOut, String> {
        let dry_run = args
            .get("dryRun")
            .or_else(|| args.get("dry_run"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let ops = args
            .get("ops")
            .and_then(Value::as_array)
            .ok_or_else(|| "Missing 'ops' array".to_string())?;
        let branch_arg = args
            .get("branch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("main"));
        let branch_id = branch_arg
            .map(crate::branches::sanitize_branch_id)
            .transpose()?;
        let provenance = parse_provenance(args)?;
        let expected_state_hash = parse_expected_state_hash(args);

        // For live main writes, acquire the bounded project SaveLock BEFORE reading page + style.json
        // so concurrent headless writers serialize cleanly without silently losing edits or nesting locks.
        // A branch has its own lock, held the same way.
        let mut save_lock: Option<crate::pack::SaveLock> = None;
        let mut branch_lock: Option<crate::pack::SaveLock> = None;
        let (file, orig_scene, orig_doc, simulated_page) = match self.resolve_project(args) {
            Ok(f) => {
                if !dry_run && branch_id.is_some() {
                    branch_lock = Some(acquire_mcp_branch_lock(&project_root_buf(&f))?);
                }
                if !dry_run && branch_id.is_none() {
                    let lock_root = project_root_buf(&f);
                    optional_png_path(&lock_root, args)?;
                    save_lock = Some(acquire_mcp_save_lock(&lock_root)?);
                }
                let (sc, doc) = load_project(&f)?;
                (f, sc, doc, None)
            }
            Err(err) if dry_run => {
                let Some(page) = args
                    .get("page")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                else {
                    return Err(err);
                };
                let root_file = self.resolve_root_file(args)?;
                let (main_scene, doc) = load_project(&root_file)?;
                let root = project_root_buf(&root_file);
                let slug = crate::pages::slugify(page);
                let mut sc = Scene::default();
                sc.project_id = main_scene.project_id;
                sc.root = Some(root.clone());
                (root.join("pages").join(format!("{slug}.json")), sc, doc, Some(slug))
            }
            Err(err) => return Err(err),
        };
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let loaded_state_hash = if simulated_page.is_none() {
            Some(compute_state_hash(&file, root))
        } else {
            None
        };
        if let (Some(exp), Some(cur)) = (expected_state_hash.as_deref(), loaded_state_hash.as_deref())
            && exp != cur
        {
            drop(save_lock.take());
            let page_id = resolve_page_info(&file).0;
            return Ok(ToolOut {
                payload: json!({
                    "committed": false,
                    "saved": false,
                    "readyForExternalHandoff": false,
                    "reviewRequirements": build_handoff_status(false, false, branch_id.is_some(), false, None),
                    "dryRun": dry_run,
                    "errorCode": "CONFLICT",
                    "retryable": true,
                    "reason": "Page or shared style.json changed since expectedStateHash; re-inspect and retry.",
                    "expectedStateHash": exp,
                    "currentStateHash": cur,
                    "project": file.display().to_string(),
                    "page": page_id,
                    "projectId": orig_scene.project_id,
                }),
                png: None,
            });
        }

        // When targeting a branch, continue from the existing branch file if present, else fork main.
        // On main, borrow &orig_scene directly so we only clone once into candidate_scene!
        let existing_branch = match branch_id.as_deref() {
            Some(bid) => crate::branches::load_existing(root, bid)?,
            None => None,
        };
        let (base_scene, base_pack): (&Scene, &StylePack) = match existing_branch.as_ref() {
            Some(bf) => (&bf.scene, &bf.style),
            None => (&orig_scene, &orig_doc.pack),
        };

        // Transactional clone: mutate, reflow, validate, and lint completely in memory first.
        let mut candidate_scene = base_scene.clone();
        if candidate_scene.root.is_none() {
            candidate_scene.root = Some(root.to_path_buf());
        }
        let mut candidate_pack = base_pack.clone();
        let mut refs = HashMap::new();
        let mut staged_images: Vec<(String, Vec<u8>)> = Vec::new();
        let mut staged_fonts: Vec<(String, Vec<u8>)> = Vec::new();
        let mut sync_bank = false;
        let mut touched: Vec<Id> = Vec::new();
        let mut warnings: Vec<String> = Vec::new();
        let mut ops_ctx = OpsCtx::from_args(args);
        apply_ops(
            &mut candidate_scene,
            &mut candidate_pack,
            ops,
            &mut refs,
            &mut staged_images,
            &mut staged_fonts,
            &mut sync_bank,
            &mut touched,
            &mut warnings,
            &mut ops_ctx,
        )?;
        candidate_scene.validate().map_err(blame_ops_for_orphan_part)?;
        // Resolve `select` and `nodes` mode BEFORE committing so a bad selector never writes partial state.
        let render_target = maybe_subset(&candidate_scene, args.get("select"))?;
        let nodes_view = parse_nodes_view(args.get("nodes"), NodesView::Changed)?;

        let mut lint_report = lint::check_with_options(
            &candidate_scene,
            &candidate_pack,
            &lint::slate_lint_options(&candidate_pack, None, false),
        );
        let voice_baseline = voice::BaselineCopy::from_scene_ids(base_scene, base_pack, false);
        let voice_report = self.run_voice_check(
            &candidate_scene,
            &candidate_pack,
            voice::VoiceScope::ChangedCopy,
            Some(&voice_baseline),
            false,
        );
        lint_report.review_coverage.apply_voice_outcome(
            voice_report.is_configured(),
            voice_report.is_full_scene_verified(),
            voice_report.is_delta_verified(),
        );
        let taste_conflicts = crate::branches::detect_taste_conflicts(&orig_scene, &candidate_scene);
        // Strict by default on both main and branch edits unless explicitly drafting (`strict: false` or `draft: true`).
        let strict = parse_strict_flag(args, true);
        let is_draft = !strict;
        let user_directed = args
            .get("userDirected")
            .or_else(|| args.get("user_directed"))
            .or_else(|| args.get("overridePinned"))
            .or_else(|| args.get("override_pinned"))
            .and_then(Value::as_bool)
            .unwrap_or(false);

        // Hard guard: autonomous headless writes to `main` fail closed when human taste pins
        // would be overwritten, unless the human is directly driving (`userDirected: true`).
        if branch_id.is_none() && !user_directed && !taste_conflicts.is_empty() {
            drop(save_lock.take());
            return Ok(ToolOut {
                payload: json!({
                    "committed": false,
                    "saved": false,
                    "draft": is_draft,
                    "readyForExternalHandoff": false,
                    "reviewRequirements": build_handoff_status(false, lint_report.ok, false, is_draft, Some(&voice_report)),
                    "dryRun": dry_run,
                    "errorCode": "TASTE_PINNED",
                    "reason": "Human-pinned properties cannot be overwritten on main by autonomous agents; pass 'branch' to propose an alternative, or 'userDirected: true' when the user explicitly asked for this edit.",
                    "tasteConflicts": taste_conflicts,
                    "project": file.display().to_string(),
                    "projectId": orig_scene.project_id,
                    "lint": lint_report,
                    "voiceCheck": voice_report,
                }),
                png: None,
            });
        }

        if let Some(ref bid) = branch_id {
            let eff_prov = provenance.clone().unwrap_or(crate::branches::ActorProvenance {
                actor: "agent".into(),
                ticket: None,
                run_id: None,
                summary: None,
            });
            crate::branches::stamp_agent_provenance(
                base_scene,
                &mut candidate_scene,
                &eff_prov,
                Some(bid),
            );
        } else if let Some(ref prov) = provenance {
            crate::branches::stamp_agent_provenance(&orig_scene, &mut candidate_scene, prov, None);
        }

        let lint_blocked = strict && !lint_report.ok;
        let voice_blocked = strict && voice_report.is_blocking();
        let strict_blocked = lint_blocked || voice_blocked;
        let committed = !dry_run && !strict_blocked;
        let mut checkpoint: Option<String> = None;
        let mut branch_path_str: Option<String> = None;
        let mut created_pages: Vec<crate::pages::PageMeta> = Vec::new();
        let mut presence = None;
        let page_id = simulated_page
            .clone()
            .unwrap_or_else(|| resolve_page_info(&file).0);
        if committed {
            if branch_id.is_none() {
                created_pages = commit_staged_pages(
                    root,
                    &candidate_scene.project_id,
                    &ops_ctx.staged_pages,
                    &mut warnings,
                )?;
            } else if !ops_ctx.staged_pages.is_empty() {
                warnings.push("create_page ops are ignored on branch edits; create pages on main or with atomic_page".into());
            }
            if let Some(root_dir) = candidate_scene.root.as_deref() {
                for (rel, bytes) in &staged_images {
                    crate::image_asset::commit_staged(root_dir, rel, bytes)?;
                }
                for (rel, bytes) in &staged_fonts {
                    atomic_write(&root_dir.join(rel), bytes)
                        .map_err(|e| format!("Write staged file '{rel}' failed: {e}"))?;
                }
                if sync_bank {
                    let diff = crate::vessels::diff_taste_bank(root_dir, &crate::vessels::builtin_vessels());
                    if !diff.added.is_empty() || !diff.updated.is_empty() {
                        let _ = crate::vessels::write_taste_bank_cache(root_dir)?;
                    }
                }
            }
            if let Some(ref bid) = branch_id {
                let bf = crate::branches::BranchFile {
                    schema_version: 1,
                    id: bid.clone(),
                    status: crate::branches::BranchStatus::Pending,
                    base_project_id: orig_scene.project_id.clone(),
                    provenance: provenance.clone(),
                    scene: candidate_scene.clone(),
                    style: candidate_pack.clone(),
                    taste_conflicts: taste_conflicts.clone(),
                    updated_at_ms: crate::branches::now_ms(),
                };
                let lock = branch_lock.take().ok_or("Internal error: missing branch lock")?;
                let saved_p = crate::branches::save_branch_locked(root, &bf, &lock)?;
                drop(lock);
                branch_path_str = Some(saved_p.display().to_string());
                presence = Some(self.commit_presence(
                    &candidate_scene,
                    &page_id,
                    args,
                    provenance.as_ref(),
                    crate::agent_presence::PresenceMode::BranchProposal,
                    Some(bid),
                    crate::agent_presence::classify_ops_action(ops),
                    &touched,
                    Some(base_scene),
                    None,
                ));
            } else {
                let prov_label = self.provider_label(provenance.as_ref());
                let (_, page_name) = resolve_page_info(&file);
                let summary = provenance
                    .as_ref()
                    .and_then(|p| p.summary.clone())
                    .unwrap_or_else(|| format!("Updated {page_name} ({} ops)", ops.len()));
                let lock = save_lock
                    .as_ref()
                    .ok_or_else(|| "Internal error: missing SaveLock for main edit".to_string())?;
                let (saved, after) = commit_project_meta_locked(
                    &file,
                    &candidate_scene,
                    &candidate_pack,
                    "mcp-edit",
                    Some(&prov_label),
                    Some(&summary),
                    touched.len(),
                    arg_thread_id(args),
                    Some(base_scene),
                    lock,
                    loaded_state_hash.as_deref(),
                )?;
                checkpoint = Some(saved);
                // Release SaveLock immediately after disk commit so PNG rendering never blocks peers.
                drop(save_lock.take());
                presence = Some(self.commit_presence(
                    &candidate_scene,
                    &page_id,
                    args,
                    provenance.as_ref(),
                    crate::agent_presence::PresenceMode::MainCommit,
                    None,
                    crate::agent_presence::classify_ops_action(ops),
                    &touched,
                    Some(base_scene),
                    Some((loaded_state_hash.as_deref(), after)),
                ));
            }
        } else {
            drop(save_lock.take());
        }

        let has_png_path = args
            .get("pngPath")
            .or_else(|| args.get("png_path"))
            .or_else(|| args.get("outPath"))
            .or_else(|| args.get("out_path"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
        let return_mode = parse_return_png_mode(args);
        let want_visual = !strict_blocked
            && !dry_run
            && args
                .get("visualCheck")
                .or_else(|| args.get("visual_check"))
                .and_then(Value::as_bool)
                .unwrap_or(return_mode == ReturnPngMode::OnFail);
        // A strict-blocked reply stays small: no render, no inline image.
        let render_png = !strict_blocked
            && (args
                .get("renderPng")
                .or_else(|| args.get("render_png"))
                .and_then(Value::as_bool)
                .unwrap_or(has_png_path)
                || want_visual);
        let scale = args.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
        let clear = args
            .get("transparent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let allow_flat = parse_allow_flat_fallback(args);
        let target_scene = render_target.as_ref().unwrap_or(&candidate_scene);
        let (png, png_path, shaded_fallback) = if render_png && !target_scene.order.is_empty() {
            let mut preview_scene;
            let render_src = if !target_scene.proto_vars.is_empty()
                && target_scene.nodes.values().any(|n| n.proto_bind.is_some())
            {
                preview_scene = target_scene.clone();
                let vars = preview_scene.proto_vars.clone();
                let _ = crate::prototype::apply_state_to_scene(&mut preview_scene, &candidate_pack, &vars);
                &preview_scene
            } else {
                target_scene
            };
            let (bytes, fb) = output::png_bytes_with_fallback(
                render_src,
                &candidate_pack,
                scale,
                clear,
                allow_flat,
            )?;
            let written = if committed {
                write_optional_png(root, args, &bytes)?
            } else {
                None
            };
            (Some(bytes), written, fb)
        } else {
            (None, None, None)
        };

        let visual_check_val = if want_visual {
            if let Some(ref png_bytes) = png {
                let borderline = borderline_lint_strings(target_scene, &lint_report);
                Some(crate::decision::visual_check(
                    || Ok(png_bytes.clone()),
                    &borderline,
                    &crate::decision::resolve_keys(),
                    &crate::decision::EvalOptions::default(),
                    &crate::decision::CurlTransport,
                ))
            } else {
                None
            }
        } else {
            None
        };

        let touched_components = ops.iter().any(|op| {
            matches!(
                op.get("op").and_then(Value::as_str),
                Some(
                    "create_component"
                        | "update_component"
                        | "add_component_states"
                        | "insert_instance"
                        | "set_instance_props"
                        | "reset_instance"
                        | "push_overrides"
                        | "detach_instance"
                        | "reattach_frame"
                )
            )
        });
        let state_hash = if simulated_page.is_none() {
            json!(compute_state_hash(&file, root))
        } else {
            Value::Null
        };
        let mut png_suppressed = false;
        let png = match return_mode {
            ReturnPngMode::Never => None,
            ReturnPngMode::Always => png.filter(|_| include_png_base64(args)),
            ReturnPngMode::OnFail => {
                if visual_check_val
                    .as_ref()
                    .is_some_and(|vc| crate::decision::visual_check_passed(vc, crate::decision::DEFAULT_MIN_CONFIDENCE))
                {
                    png_suppressed = png.is_some();
                    None
                } else {
                    png.filter(|_| include_png_base64(args))
                }
            }
        };
        let mut payload = json!({
            "committed": committed,
            "saved": committed,
            "draft": is_draft,
            "readyForExternalHandoff": false,
            "reviewRequirements": build_handoff_status(committed, lint_report.ok, branch_id.is_some(), is_draft, Some(&voice_report)),
            "dryRun": dry_run,
            "strictBlocked": strict_blocked,
            "branch": branch_id,
            "branchPath": branch_path_str,
            "tasteConflicts": taste_conflicts,
            "project": file.display().to_string(),
            "page": page_id,
            "atomicUrl": crate::recent::format_atomic_url_with_page(&root.join("atomic.json"), Some(&page_id), None, None),
            "projectId": candidate_scene.project_id,
            "stateHash": state_hash,
            "checkpoint": checkpoint,
            "refs": refs_to_json(&refs),
            "components": if !touched_components || candidate_scene.components.is_empty() { Value::Null } else { json!(describe_components(&candidate_scene)) },
            "exportBounds": BoundsRect::from(target_scene.export_bounds()),
            "totalNodes": candidate_scene.order.len(),
            "nodes": describe_nodes_filtered(
                target_scene,
                &candidate_pack,
                nodes_view,
                Some(&touched),
                0,
                None,
            ),
            "lint": compact_lint_json(&lint_report, &touched, 20),
            "voiceCheck": voice_report,
            "shadedFallback": shaded_fallback,
        });
        if strict_blocked {
            payload["errorCode"] = json!(if lint_blocked { "LINT_BLOCKED" } else { "VOICE_POLICY_BLOCKED" });
            payload["reason"] = json!(match (lint_blocked, voice_blocked) {
                (true, true) => "Blocked by strict lint and voice policy gates (no changes written). Fix the blocking lint and voice issues before saving.",
                (true, false) => "Blocked by strict lint gate (no changes written).",
                (false, true) => "Blocked by strict voice policy gate (no changes written). Rewrite the newly flagged copy before saving (or pass draft: true only for unverified WIP drafts).",
                (false, false) => unreachable!(),
            });
        }
        if let Some(vc) = visual_check_val {
            payload["visualCheck"] = vc;
            if png_suppressed {
                payload["pngSuppressedByVisualCheck"] = Value::Bool(true);
            }
        }
        if let Some(p) = png_path {
            payload["pngPath"] = json!(p);
        }
        if simulated_page.is_some() {
            payload["simulatedPage"] = json!(true);
        }
        attach_staged_pages(&mut payload, dry_run, &ops_ctx, &created_pages);
        if !ops_ctx.starters.is_empty() {
            payload["starters"] = json!(ops_ctx.starters);
        }
        if !warnings.is_empty() {
            payload["warnings"] = json!(warnings);
        }
        if let Some(rec) = presence {
            let _ = crate::agent_presence::write_record(root, &rec);
        }
        Ok(ToolOut { payload, png })
    }

    fn tool_render(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let branch_arg = args
            .get("branch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("main"));
        let (mut scene, pack) = if let Some(raw_b) = branch_arg {
            let bid = crate::branches::sanitize_branch_id(raw_b)?;
            let bf = crate::branches::load_branch(root, &bid)?;
            (bf.scene, bf.style)
        } else {
            let (s, d) = load_project(&file)?;
            (s, d.pack)
        };
        if let Some(ps_obj) = args
            .get("protoState")
            .or_else(|| args.get("proto_state"))
            .and_then(Value::as_object)
        {
            let mut vars = scene.proto_vars.clone();
            for (k, v) in ps_obj {
                vars.insert(k.clone(), v.clone());
            }
            crate::prototype::apply_state_to_scene(&mut scene, &pack, &vars)?;
        } else if !scene.proto_vars.is_empty()
            && scene.nodes.values().any(|n| n.proto_bind.is_some())
        {
            let vars = scene.proto_vars.clone();
            crate::prototype::apply_state_to_scene(&mut scene, &pack, &vars)?;
        }
        let empty = HashMap::new();
        let scoped = maybe_subset(&scene, args.get("select"))?;
        let target = scoped.as_ref().unwrap_or(&scene);
        let format = args
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("png")
            .to_ascii_lowercase();
        let scale = args.get("scale").and_then(Value::as_f64).unwrap_or(1.0);
        let clear = args
            .get("transparent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let allow_flat = parse_allow_flat_fallback(args);
        let allow_draft_export = args
            .get("allowDraftExport")
            .or_else(|| args.get("allow_draft_export"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let opts = parse_lint_options(args, &pack);
        if matches!(
            format.as_str(),
            "handoff" | "deck_html" | "deck" | "html" | "prototype_html" | "prototype" | "proto_html"
        ) && !allow_draft_export
        {
            let mut gate_opts = opts.clone();
            gate_opts.skip_drafts = false;
            let gate_report = lint::check_with_options(target, &pack, &gate_opts);
            if gate_report.error_count > 0 {
                let mut blocking_codes: Vec<&'static str> = Vec::new();
                for f in &gate_report.findings {
                    if f.severity == lint::Severity::Error && !blocking_codes.contains(&f.code) {
                        blocking_codes.push(f.code);
                    }
                }
                return Ok(ToolOut {
                    payload: json!({
                        "ok": false,
                        "exported": false,
                        "strictBlocked": true,
                        "errorCode": "LINT_BLOCKED",
                        "format": format,
                        "errorCount": gate_report.error_count,
                        "blockingCodes": blocking_codes,
                        "reason": format!(
                            "Production export '{}' blocked by {} lint error(s): {}. Fix these findings before exporting, or pass allowDraftExport: true for a WIP preview.",
                            format,
                            gate_report.error_count,
                            blocking_codes.join(", ")
                        ),
                        "lint": gate_report,
                    }),
                    png: None,
                });
            }
        }
        let primary_id = args
            .get("select")
            .and_then(|v| match v {
                Value::String(s) if !s.trim().is_empty() => Some(s.as_str()),
                Value::Array(arr) => arr.first().and_then(Value::as_str),
                _ => None,
            })
            .and_then(|tok| resolve_target(&scene, &empty, tok).ok());
        let primary_node = primary_id.and_then(|id| scene.nodes.get(id));
        let slate_inbox = args
            .get("slateInbox")
            .or_else(|| args.get("slate_inbox"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| resolve_mcp_output_path(root, s))
            .transpose()?;

        match format.as_str() {
            "png" => {
                let (bytes, shaded_fallback) =
                    output::png_bytes_with_fallback(target, &pack, scale, clear, allow_flat)?;
                let written = write_optional_png(root, args, &bytes)?;
                let sha256 = written
                    .as_deref()
                    .map(|p| crate::slate::file_sha256(Path::new(p)))
                    .transpose()?;
                let (w, h, _) = output::size(target, scale)?;
                let inbox_manifest = if let (Some(inbox), Some(out_p)) = (&slate_inbox, &written) {
                    Some(
                        crate::slate::write_inbox_drop(
                            inbox,
                            &file,
                            &scene.project_id,
                            primary_node.and_then(|n| n.uid.as_deref()),
                            primary_node.map(|n| n.label()),
                            None,
                            Path::new(out_p),
                            "png",
                            [w, h],
                            1,
                            scale,
                            clear,
                        )?
                        .display()
                        .to_string(),
                    )
                } else {
                    None
                };
                let lint_report = lint::check_with_options(target, &pack, &opts);
                Ok(ToolOut {
                    payload: json!({
                        "format": "png",
                        "bytes": bytes.len(),
                        "pngPath": written,
                        "sha256": sha256,
                        "size": [w, h],
                        "frames": 1,
                        "alphaMode": "straight",
                        "shadedFallback": shaded_fallback,
                        "inboxManifest": inbox_manifest,
                        "exportBounds": BoundsRect::from(target.export_bounds()),
                        "lint": lint_report,
                    }),
                    png: Some(bytes),
                })
            }
            "mov" | "mp4" | "gif" | "webm" => {
                let out_path_str = render_out_path_arg(args)
                    .ok_or_else(|| format!("Video render format '{format}' requires 'outPath'"))?;
                let out_path_buf = resolve_export_path(root, out_path_str, &[&format])?;
                let out_path = out_path_buf.as_path();
                if let Some(parent) = out_path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                let fps_opt = args
                    .get("fps")
                    .and_then(Value::as_u64)
                    .map(|v| (v as u32).clamp(1, 120));
                let duration_ms_opt = args
                    .get("durationMs")
                    .or_else(|| args.get("duration_ms"))
                    .and_then(Value::as_u64)
                    .map(|v| v.clamp(16, 120_000));
                let hold_ms_opt = args
                    .get("holdMs")
                    .or_else(|| args.get("hold_ms"))
                    .and_then(Value::as_u64)
                    .map(|v| v.clamp(0, 60_000));
                let easing_opt = args
                    .get("easing")
                    .and_then(Value::as_str)
                    .map(crate::animation::ClipEasing::parse);
                let sequence_val = args.get("sequence").and_then(Value::as_array);
                let to_tok = args
                    .get("to")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty());
                let (dims, frames, clip_fps, clip_duration_ms, to_label) = if let Some(seq_arr) =
                    sequence_val
                {
                    let mut steps = Vec::with_capacity(seq_arr.len());
                    let mut last_label: Option<String> = None;
                    for (si, step_v) in seq_arr.iter().enumerate() {
                        let from_tok = step_v
                            .get("from")
                            .and_then(Value::as_str)
                            .ok_or_else(|| format!("sequence[{si}] missing 'from' frame"))?;
                        let to_tok_s = step_v
                            .get("to")
                            .and_then(Value::as_str)
                            .unwrap_or(from_tok);
                        let from_id = resolve_target(&scene, &empty, from_tok)?;
                        let to_id = resolve_target(&scene, &empty, to_tok_s)?;
                        let step_ms = step_v
                            .get("durationMs")
                            .or_else(|| step_v.get("duration_ms"))
                            .and_then(Value::as_u64)
                            .ok_or_else(|| format!("sequence[{si}] missing 'durationMs'"))?
                            .clamp(16, 120_000);
                        let step_easing = match step_v.get("easing").and_then(Value::as_str) {
                            Some(es) => crate::animation::ClipEasing::parse(es),
                            None => easing_opt.unwrap_or(crate::animation::ClipEasing::PackDefault),
                        };
                        last_label = Some(scene.nodes[to_id].label().to_owned());
                        steps.push(crate::animation::SequenceStep {
                            from: from_id,
                            to: to_id,
                            duration_ms: step_ms,
                            easing: step_easing,
                        });
                    }
                    let fps = fps_opt.unwrap_or(30);
                    let clip = crate::animation::Clip::from_sequence(&scene, &steps, fps, &pack)?;
                    let (w, h, _) = output::size(&clip.sample(0)?, scale)?;
                    let frame_total = clip.frames();
                    let dur_ms = clip.duration_ms();
                    output::transition(&clip, &pack, out_path, &format, scale, clear)?;
                    ([w, h], frame_total, clip.fps(), dur_ms, last_label)
                } else if let Some(to_name) = to_tok {
                    let start_id = primary_id.ok_or_else(|| {
                        "Motion transition ('to') requires 'select' pointing to the start Frame"
                            .to_string()
                    })?;
                    let end_id = resolve_target(&scene, &empty, to_name)?;
                    let opts = crate::animation::ClipOptions {
                        duration_ms: duration_ms_opt,
                        hold_ms: hold_ms_opt.or_else(|| duration_ms_opt.map(|_| 0)),
                        fps: fps_opt,
                        easing: easing_opt.unwrap_or(crate::animation::ClipEasing::PackDefault),
                    };
                    let clip = crate::animation::Clip::new_with_options(
                        &scene, start_id, end_id, &pack, opts,
                    )?;
                    let (w, h, _) = output::size(&clip.sample(0)?, scale)?;
                    let frame_total = clip.frames();
                    let dur_ms = clip.duration_ms();
                    output::transition(&clip, &pack, out_path, &format, scale, clear)?;
                    (
                        [w, h],
                        frame_total,
                        clip.fps(),
                        dur_ms,
                        Some(scene.nodes[end_id].label().to_owned()),
                    )
                } else {
                    let (w, h, _) = output::size(target, scale)?;
                    let frame_total = output::frame_count(target, &pack);
                    output::file(target, &pack, out_path, &format, scale, clear)?;
                    let dur_ms = ((frame_total as f64 / 30.0) * 1000.0).round() as u64;
                    ([w, h], frame_total, 30, dur_ms, None)
                };
                let sha256 = crate::slate::file_sha256(out_path)?;
                let inbox_manifest = if let Some(inbox) = &slate_inbox {
                    Some(
                        crate::slate::write_inbox_drop(
                            inbox,
                            &file,
                            &scene.project_id,
                            primary_node.and_then(|n| n.uid.as_deref()),
                            primary_node.map(|n| n.label()),
                            to_label.as_deref(),
                            out_path,
                            &format,
                            dims,
                            frames,
                            scale,
                            clear,
                        )?
                        .display()
                        .to_string(),
                    )
                } else {
                    None
                };
                let lint_report = lint::check_with_options(target, &pack, &opts);
                Ok(ToolOut {
                    payload: json!({
                        "format": format,
                        "outPath": out_path.display().to_string(),
                        "sha256": sha256,
                        "size": dims,
                        "frames": frames,
                        "fps": clip_fps,
                        "durationMs": clip_duration_ms,
                        "alphaMode": if format == "mp4" { "opaque" } else { "straight" },
                        "inboxManifest": inbox_manifest,
                        "exportBounds": BoundsRect::from(target.export_bounds()),
                        "lint": lint_report,
                    }),
                    png: None,
                })
            }
            "webp" => {
                let out_path_str = render_out_path_arg(args)
                    .ok_or_else(|| "Format 'webp' requires 'outPath'".to_string())?;
                let out_path_buf = resolve_export_path(root, out_path_str, &["webp"])?;
                let out_path = out_path_buf.as_path();
                if let Some(parent) = out_path.parent()
                    && !parent.as_os_str().is_empty()
                {
                    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                output::file(target, &pack, out_path, "webp", scale, clear)?;
                let (w, h, _) = output::size(target, scale)?;
                let sha256 = crate::slate::file_sha256(out_path)?;
                Ok(ToolOut {
                    payload: json!({
                        "format": "webp",
                        "outPath": out_path.display().to_string(),
                        "sha256": sha256,
                        "size": [w, h],
                        "exportBounds": BoundsRect::from(target.export_bounds()),
                    }),
                    png: None,
                })
            }
            "txt" | "ansi" | "ascii_svg" => {
                let cols = args
                    .get("asciiCols")
                    .or_else(|| args.get("ascii_cols"))
                    .and_then(Value::as_u64)
                    .unwrap_or(72)
                    .clamp(16, 240) as u32;
                let style = args
                    .get("asciiStyle")
                    .or_else(|| args.get("ascii_style"))
                    .and_then(Value::as_str)
                    .map(output::AsciiStyle::parse)
                    .unwrap_or_default();
                let img = output::render_rgba(target, &pack, scale, clear, false)?;
                let content = match format.as_str() {
                    "ansi" => output::ascii_art(&img, cols, style, true),
                    "ascii_svg" => output::ascii_svg(
                        &img,
                        cols,
                        style,
                        (!clear).then_some(pack.palette.bg.as_str()),
                    ),
                    _ => output::ascii_art(&img, cols, style, false),
                };
                let rows = content.lines().count();
                let extensions: &[&str] = match format.as_str() {
                    "ansi" => &["ansi", "ans", "txt"],
                    "ascii_svg" => &["svg"],
                    _ => &["txt"],
                };
                let written = write_optional_text(root, args, &content, extensions)?;
                Ok(ToolOut {
                    payload: json!({
                        "format": format,
                        "asciiStyle": style.name(),
                        "cols": cols,
                        "rows": rows,
                        "outPath": written,
                        "ascii": if written.is_none() { Value::String(content) } else { Value::Null },
                        "exportBounds": BoundsRect::from(target.export_bounds()),
                    }),
                    png: None,
                })
            }
            "svg" => {
                let svg = target.svg(&pack.palette);
                let written = write_optional_text(root, args, &svg, &["svg"])?;
                Ok(ToolOut {
                    payload: json!({
                        "format": "svg",
                        "outPath": written,
                        "svg": if written.is_none() { Value::String(svg) } else { Value::Null },
                        "exportBounds": BoundsRect::from(target.export_bounds()),
                    }),
                    png: None,
                })
            }
            "tsx" => {
                let comp_def = args
                    .get("componentId")
                    .or_else(|| args.get("component_id"))
                    .and_then(Value::as_str)
                    .and_then(|cid| components::find_component(&scene, cid))
                    .or_else(|| {
                        primary_node
                            .and_then(|n| n.instance.as_ref())
                            .and_then(|i| components::find_component(&scene, &i.component_id))
                    });
                let tsx = if let Some(def) = comp_def {
                    components::export_tsx(def, &pack)
                } else {
                    output::component(target, &pack, target.export_bounds())
                };
                let written = write_optional_text(root, args, &tsx, &["tsx"])?;
                Ok(ToolOut {
                    payload: json!({
                        "format": "tsx",
                        "outPath": written,
                        "componentId": comp_def.map(|c| c.id.as_str()),
                        "codeLink": comp_def.and_then(|c| c.code_link.as_ref()),
                        "tsx": if written.is_none() { Value::String(tsx) } else { Value::Null },
                    }),
                    png: None,
                })
            }
            "json" | "dtcg" => {
                let bytes = crate::system_tokens::export(&pack)?;
                let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
                let written = write_optional_text(root, args, &text, &["json"])?;
                Ok(ToolOut {
                    payload: json!({
                        "format": "dtcg",
                        "outPath": written,
                        "tokens": serde_json::from_str::<Value>(&text).unwrap_or(Value::String(text)),
                    }),
                    png: None,
                })
            }
            "deck_html" | "deck" | "html" => {
                let target_scene = scoped.as_ref().unwrap_or(&scene);
                let out_path = match render_out_path_arg(args) {
                    Some(s) => {
                        let path = resolve_export_path(root, s, &["html", "htm"])?;
                        // The bundle writes these beside it.
                        check_export_target(root, &path.with_extension("pdf"))?;
                        check_export_target(root, &path.with_extension("receipt.json"))?;
                        path
                    }
                    None => root.join(".atomic-generated").join("deck.html"),
                };
                let synced_pdf = args
                    .get("syncedPdf")
                    .or_else(|| args.get("synced_pdf"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let receipt = crate::deck_export::write_deck_bundle(
                    target_scene,
                    &pack,
                    &out_path,
                    synced_pdf,
                )?;
                let lint_rep = lint::check_with_options(target_scene, &pack, &opts);
                Ok(ToolOut {
                    payload: json!({
                        "format": "deck_html",
                        "receipt": receipt,
                        "lint": lint_rep,
                    }),
                    png: None,
                })
            }
            "journey_html" | "journey" => {
                let out_path = match render_out_path_arg(args) {
                    Some(s) => resolve_export_path(root, s, &["html", "htm"])?,
                    None => root.join(".atomic-generated").join("journey.html"),
                };
                let (written, bytes) =
                    crate::journey::write_journey_html(root, &scene, &pack, &out_path)?;
                let rep = crate::journey::inspect_flow(root, &scene)?;
                Ok(ToolOut {
                    payload: json!({
                        "format": "journey_html",
                        "outPath": written.display().to_string(),
                        "bytes": bytes,
                        "nodeCount": rep.node_count,
                        "edgeCount": rep.edge_count,
                        "branchCount": rep.branch_count,
                        "linkedFrames": rep.linked_frames,
                        "lightCaptures": rep.light_captures,
                        "darkCaptures": rep.dark_captures,
                    }),
                    png: None,
                })
            }
            "prototype_html" | "prototype" | "proto_html" => {
                let target_scene = scoped.as_ref().unwrap_or(&scene);
                let out_path = match render_out_path_arg(args) {
                    Some(s) => resolve_export_path(root, s, &["html", "htm"])?,
                    None => root.join(".atomic-generated").join("prototype.html"),
                };
                let (written, bytes) =
                    crate::prototype::write_prototype_html(target_scene, &pack, &out_path)?;
                Ok(ToolOut {
                    payload: json!({
                        "format": "prototype_html",
                        "outPath": written.display().to_string(),
                        "bytes": bytes,
                        "protoVars": target_scene.proto_vars,
                    }),
                    png: None,
                })
            }
            "motion_manifest" | "motion-manifest" => {
                let out_path = match args
                    .get("outputPath")
                    .or_else(|| args.get("output_path"))
                    .or_else(|| args.get("outPath"))
                    .or_else(|| args.get("out_path"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(s) => resolve_export_path(root, s, &["json"])?,
                    None => root.join("motion-manifest.v1.json"),
                };
                let write_tsx = args
                    .get("writeTsx")
                    .or_else(|| args.get("write_tsx"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let manifest = crate::motion_handoff::export_motion_manifest(
                    root, target, &pack, &out_path, write_tsx,
                )?;
                Ok(ToolOut {
                    payload: json!({
                        "ok": true,
                        "manifestPath": out_path.display().to_string(),
                        "componentCount": manifest.components.len(),
                        "assetCount": manifest.assets.len(),
                        "manifest": manifest,
                    }),
                    png: None,
                })
            }
            "handoff" => {
                let out_dir = match args
                    .get("outputPath")
                    .or_else(|| args.get("output_path"))
                    .or_else(|| args.get("outPath"))
                    .or_else(|| args.get("out_path"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(s) => resolve_handoff_dir(root, s)?,
                    // Same checks as a path the caller names: the project may ship `handoff` as a link.
                    None => resolve_handoff_dir(root, "handoff")?,
                };
                let report =
                    crate::motion_handoff::export_handoff_bundle(root, target, &pack, &out_dir)?;
                let mut payload = json!({
                    "ok": true,
                    "handoffDir": report.handoff_dir,
                    "filesWritten": report.files_written,
                    "frameworks": report.frameworks,
                    "fontCount": report.font_count,
                    "componentCount": report.component_count,
                });
                if !report.stills.is_empty() {
                    payload["stills"] = report.stills.iter().map(|(layer, file)| json!({ "layer": layer, "file": file })).collect();
                }
                if !report.warnings.is_empty() {
                    payload["warnings"] = json!(report.warnings);
                }
                Ok(ToolOut { payload, png: None })
            }
            other => Err(format!(
                "Unsupported render format '{other}' (use png, mov, mp4, gif, webm, webp, svg, tsx, dtcg, deck_html, journey_html, prototype_html, motion_manifest, or handoff)"
            )),
        }
    }

    fn tool_rollback(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let entries = crate::history::list(&file);

        let Some(rev_name) = args.get("checkpoint").and_then(Value::as_str) else {
            let names: Vec<String> = entries
                .iter()
                .take(25)
                .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_owned))
                .collect();
            return Ok(ToolOut {
                payload: json!({
                    "project": file.display().to_string(),
                    "checkpoints": names,
                }),
                png: None,
            });
        };

        if rev_name.contains('/') || rev_name.contains('\\') || rev_name.contains("..") {
            return Err("Invalid checkpoint filename".into());
        }
        let target_path = crate::history::find(&file, rev_name)
            .filter(|path| {
                crate::encoding::confine_existing_file(path.parent().unwrap_or(Path::new("")), path).is_ok()
            })
            .ok_or_else(|| format!("Checkpoint not found or invalid: {rev_name}"))?;
        let raw_bytes = crate::encoding::read_file_bounded(&target_path, MAX_PROJECT_JSON_BYTES)?;
        let text = String::from_utf8(raw_bytes)
            .map_err(|e| format!("Checkpoint {rev_name} is not valid UTF-8: {e}"))?;
        let rev: CheckpointRevision = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        rev.scene.validate()?;
        crate::history::check_page(&file, &target_path, &rev.scene)?;
        let saved = commit_project(&file, &rev.scene, &rev.style, "mcp-rollback")?;
        let lint_report = lint::check(&rev.scene, &rev.style);
        Ok(ToolOut {
            payload: json!({
                "restored": rev_name,
                "checkpoint": saved,
                "exportBounds": BoundsRect::from(rev.scene.export_bounds()),
                "nodes": describe_nodes(&rev.scene, &rev.style),
                "lint": lint_report,
            }),
            png: None,
        })
    }

    fn tool_branch(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .unwrap_or("list")
            .to_ascii_lowercase();

        match action.as_str() {
            "list" => Ok(ToolOut {
                payload: json!({
                    "project": file.display().to_string(),
                    "branches": crate::branches::list_branches(root),
                }),
                png: None,
            }),
            "diff" => {
                let raw_b = args
                    .get("branch")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "atomic_branch action 'diff' requires 'branch'".to_string())?;
                let bid = crate::branches::sanitize_branch_id(raw_b)?;
                let (main_scene, main_doc) = load_project(&file)?;
                let bf = crate::branches::load_branch(root, &bid)?;
                let main_by_uid: HashMap<String, &Node> = main_scene
                    .nodes
                    .values()
                    .filter_map(|n| n.uid.clone().map(|u| (u, n)))
                    .collect();
                let mut added_nodes = Vec::new();
                let mut updated_nodes = Vec::new();
                for &id in &bf.scene.order {
                    let Some(bn) = bf.scene.nodes.get(id) else {
                        continue;
                    };
                    let Some(uid) = bn.uid.as_deref() else {
                        continue;
                    };
                    match main_by_uid.get(uid) {
                        None => added_nodes.push(json!({ "uid": uid, "label": bn.label() })),
                        Some(mn) => {
                            let changed = crate::branches::diff_node_props(mn, bn);
                            if !changed.is_empty() {
                                updated_nodes.push(json!({
                                    "uid": uid,
                                    "label": bn.label(),
                                    "changedProps": changed,
                                }));
                            }
                        }
                    }
                }
                let mut palette_diffs = Vec::new();
                let main_pal = serde_json::to_value(&main_doc.pack.palette).unwrap_or_default();
                let br_pal = serde_json::to_value(&bf.style.palette).unwrap_or_default();
                if let (Some(mo), Some(bo)) = (main_pal.as_object(), br_pal.as_object()) {
                    let mut keys: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
                    for k in mo.keys() {
                        keys.insert(k.as_str());
                    }
                    for k in bo.keys() {
                        keys.insert(k.as_str());
                    }
                    for k in keys {
                        let mv = mo.get(k);
                        let bv = bo.get(k);
                        if mv != bv {
                            palette_diffs.push(json!({
                                "token": k,
                                "main": mv,
                                "branch": bv,
                            }));
                        }
                    }
                }
                let style_changed = main_doc.pack != bf.style;
                let conflicts = crate::branches::detect_taste_conflicts(&main_scene, &bf.scene);
                let lint_rep = lint::check_with_options(
                    &bf.scene,
                    &bf.style,
                    &lint::slate_lint_options(&bf.style, None, false),
                );
                Ok(ToolOut {
                    payload: json!({
                        "branch": bf.id,
                        "status": bf.status,
                        "saved": false,
                        "readyForExternalHandoff": false,
                        "reviewRequirements": build_handoff_status(false, lint_rep.ok, true, false, None),
                        "provenance": bf.provenance,
                        "addedNodes": added_nodes,
                        "updatedNodes": updated_nodes,
                        "styleDiff": {
                            "changed": style_changed,
                            "palette": palette_diffs,
                        },
                        "tasteConflicts": conflicts,
                        "lint": lint_rep,
                    }),
                    png: None,
                })
            }
            "accept" => {
                if args.get("dryRun").or_else(|| args.get("dry_run")).and_then(Value::as_bool) == Some(true) {
                    return Err("Branch accept does not support dryRun".into());
                }
                let raw_b = args
                    .get("branch")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "atomic_branch action 'accept' requires 'branch'".to_string())?;
                let bid = crate::branches::sanitize_branch_id(raw_b)?;
                let accept_pinned = args
                    .get("acceptPinnedOverrides")
                    .or_else(|| args.get("accept_pinned_overrides"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                // Branch acceptance to main cannot silently skip lint or voice checks via draft/strict:false.
                let requested_bypass = args.get("strict").and_then(Value::as_bool) == Some(false)
                    || args.get("draft").and_then(Value::as_bool) == Some(true);
                let expected_state_hash = parse_expected_state_hash(args);
                let provenance = parse_provenance(args)?;

                let save_lock = acquire_mcp_save_lock(root)?;
                let (main_scene, main_doc) = load_project(&file)?;
                let loaded_state_hash = compute_state_hash(&file, root);
                if let Some(exp) = expected_state_hash.as_deref()
                    && exp != loaded_state_hash
                {
                    drop(save_lock);
                    return Ok(ToolOut {
                        payload: json!({
                            "accepted": false,
                            "committed": false,
                            "saved": false,
                            "readyForExternalHandoff": false,
                            "reviewRequirements": build_handoff_status(false, false, true, false, None),
                            "errorCode": "CONFLICT",
                            "retryable": true,
                            "reason": "Page or shared style.json changed since expectedStateHash; re-inspect and retry branch accept.",
                            "expectedStateHash": exp,
                            "currentStateHash": loaded_state_hash,
                            "branch": bid,
                        }),
                        png: None,
                    });
                }
                let branch_lock = acquire_mcp_branch_lock(root)?;
                let mut bf = crate::branches::load_branch(root, &bid)?;
                let (merged, added, updated) =
                    crate::branches::merge_branch_into_main(&main_scene, &bf.scene, accept_pinned)?;
                merged.validate()?;
                let target_pack = if bf.style != main_doc.pack {
                    &bf.style
                } else {
                    &main_doc.pack
                };
                // Evaluate merged scene + target style + branch-delta voice policy BEFORE committing to main.
                let mut lint_rep = lint::check_with_options(
                    &merged,
                    target_pack,
                    &lint::slate_lint_options(target_pack, None, false),
                );
                let voice_baseline = voice::BaselineCopy::from_scene_uids(&main_scene, &main_doc.pack, false);
                let voice_rep = self.run_voice_check(
                    &merged,
                    target_pack,
                    voice::VoiceScope::BranchDelta,
                    Some(&voice_baseline),
                    false,
                );
                lint_rep.review_coverage.apply_voice_outcome(
                    voice_rep.is_configured(),
                    voice_rep.is_full_scene_verified(),
                    voice_rep.is_delta_verified(),
                );
                let lint_blocked = !lint_rep.ok;
                let voice_blocked = voice_rep.is_blocking();
                if lint_blocked || voice_blocked {
                    drop(branch_lock);
                    drop(save_lock);
                    let error_code = if lint_blocked {
                        "LINT_BLOCKED"
                    } else {
                        "VOICE_POLICY_BLOCKED"
                    };
                    let mut reason = match (lint_blocked, voice_blocked) {
                        (true, true) => "Branch merge has lint errors and voice policy failures; main was not mutated and branch remains pending. Fix the issues on the branch and retry accept.".to_owned(),
                        (true, false) => "Branch merge has lint errors; main was not mutated and branch remains pending. Fix the lint errors on the branch and retry accept.".to_owned(),
                        (false, true) => "Branch merge introduces voice policy failures; main was not mutated and branch remains pending. Rewrite the flagged copy on the branch and retry accept.".to_owned(),
                        (false, false) => unreachable!(),
                    };
                    if requested_bypass {
                        reason.push_str(" Branch acceptance cannot skip lint or voice checks via draft or strict:false; keep drafts on the branch until clean.");
                    }
                    let mut payload = json!({
                        "accepted": false,
                        "committed": false,
                        "saved": false,
                        "strictBlocked": true,
                        "errorCode": error_code,
                        "reason": reason,
                        "branch": bid,
                        "status": bf.status,
                        "added": added,
                        "updated": updated,
                        "styleUpdated": bf.style != main_doc.pack,
                        "preservedHumanPins": !accept_pinned,
                        "readyForExternalHandoff": false,
                        "reviewRequirements": build_handoff_status(false, lint_rep.ok, true, false, Some(&voice_rep)),
                        "stateHash": loaded_state_hash,
                        "lint": lint_rep,
                        "voiceCheck": voice_rep,
                    });
                    if requested_bypass {
                        payload["bypassRejected"] = Value::Bool(true);
                    }
                    return Ok(ToolOut {
                        payload,
                        png: None,
                    });
                }
                let eff_prov = provenance.as_ref().or(bf.provenance.as_ref());
                let prov_label = self.provider_label(eff_prov);
                let summary = format!("Accepted branch {bid} (+{added}, {updated} updated)");
                let (checkpoint, after) = commit_project_meta_locked(
                    &file,
                    &merged,
                    target_pack,
                    "mcp-branch-accept",
                    Some(&prov_label),
                    Some(&summary),
                    added + updated,
                    arg_thread_id(args),
                    None,
                    &save_lock,
                    Some(&loaded_state_hash),
                )?;
                bf.status = crate::branches::BranchStatus::Accepted;
                bf.updated_at_ms = crate::branches::now_ms();
                crate::branches::save_branch_locked(root, &bf, &branch_lock)?;
                drop(branch_lock);
                drop(save_lock);
                let (page_id, _) = resolve_page_info(&file);
                let rec = self.commit_presence(
                    &merged,
                    &page_id,
                    args,
                    eff_prov,
                    crate::agent_presence::PresenceMode::MainCommit,
                    None,
                    crate::agent_presence::PresenceAction::Applied,
                    &[],
                    Some(&main_scene),
                    Some((Some(&loaded_state_hash), after)),
                );
                let _ = crate::agent_presence::write_record(root, &rec);
                let next_state_hash = compute_state_hash(&file, root);
                let mut payload = json!({
                    "accepted": true,
                    "committed": true,
                    "saved": true,
                    "strictBlocked": false,
                    "readyForExternalHandoff": false,
                    "reviewRequirements": build_handoff_status(true, lint_rep.ok, false, false, Some(&voice_rep)),
                    "branch": bid,
                    "status": bf.status,
                    "checkpoint": checkpoint,
                    "stateHash": next_state_hash,
                    "added": added,
                    "updated": updated,
                    "styleUpdated": bf.style != main_doc.pack,
                    "preservedHumanPins": !accept_pinned,
                    "nodes": describe_nodes(&merged, target_pack),
                    "lint": lint_rep,
                    "voiceCheck": voice_rep,
                });
                if requested_bypass {
                    payload["warnings"] = json!([
                        "Branch acceptance to main always enforces strict lint and voice checks; draft/strict:false was ignored."
                    ]);
                }
                Ok(ToolOut { payload, png: None })
            }
            "dismiss" => {
                let raw_b = args
                    .get("branch")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "atomic_branch action 'dismiss' requires 'branch'".to_string())?;
                let bid = crate::branches::sanitize_branch_id(raw_b)?;
                let lock = acquire_mcp_branch_lock(root)?;
                let mut bf = crate::branches::load_branch(root, &bid)?;
                bf.status = crate::branches::BranchStatus::Dismissed;
                bf.updated_at_ms = crate::branches::now_ms();
                crate::branches::save_branch_locked(root, &bf, &lock)?;
                Ok(ToolOut {
                    payload: json!({
                        "dismissed": true,
                        "branch": bid,
                        "status": bf.status,
                    }),
                    png: None,
                })
            }
            other => Err(format!(
                "Unsupported atomic_branch action '{other}' (use list, diff, accept, or dismiss)"
            )),
        }
    }

    fn tool_flow_inspect(&self, args: &Value) -> Result<ToolOut, String> {
        let check_scent = args
            .get("checkScent")
            .or_else(|| args.get("check_scent"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Some(script_val) = args.get("script") {
            let script: crate::journey::FlowScript = serde_json::from_value(script_val.clone())
                .map_err(|e| format!("Invalid FlowScript: {e}"))?;
            let mut flow_lint = crate::journey::lint_flow_script(&script);
            if check_scent {
                flow_lint.scent_check = Some(run_flow_scent_check(&script));
            }
            return Ok(ToolOut {
                payload: json!({
                    "dryRun": true,
                    "flowLint": flow_lint,
                }),
                png: None,
            });
        }

        let file = self.resolve_project(args)?;
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let (scene, _doc) = load_project(&file)?;
        let report = crate::journey::inspect_flow(root, &scene)?;
        let lint = args.get("lint").and_then(Value::as_bool).unwrap_or(false);
        let mut payload = serde_json::to_value(&report).map_err(|e| e.to_string())?;
        if lint {
            let mut flow_lint = crate::journey::lint_journey_graph(&report.flow);
            if check_scent && let Some(ref script) = report.flow.script {
                flow_lint.scent_check = Some(run_flow_scent_check(script));
            }
            payload["flowLint"] = serde_json::to_value(flow_lint).map_err(|e| e.to_string())?;
        }
        Ok(ToolOut { payload, png: None })
    }

    fn tool_flow_edit(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let (scene, _doc) = load_project(&file)?;
        let dry_run = args
            .get("dryRun")
            .or_else(|| args.get("dry_run"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        // Held from reading flow.json to writing it. A script replaces the flow and may ask a
        // decision service first, so it locks after that.
        let mut lock = None;
        let check_scent = args
            .get("checkScent")
            .or_else(|| args.get("check_scent"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let (mut flow, script_lint) = if let Some(script_val) = args.get("script") {
            let script: crate::journey::FlowScript = serde_json::from_value(script_val.clone())
                .map_err(|e| format!("Invalid FlowScript: {e}"))?;
            let mut flow_lint = crate::journey::lint_flow_script(&script);
            if check_scent {
                flow_lint.scent_check = Some(run_flow_scent_check(&script));
            }
            let compiled = script.compile_to_journey()?;
            if !dry_run {
                lock = Some(acquire_mcp_save_lock(root)?);
            }
            (compiled, Some(flow_lint))
        } else {
            if !dry_run {
                lock = Some(acquire_mcp_save_lock(root)?);
            }
            (crate::journey::load_flow(root)?, None)
        };

        if let Some(title) = args.get("title").and_then(Value::as_str)
            && !title.trim().is_empty()
        {
            flow.title = title.trim().to_owned();
        }
        if let Some(arr) = args
            .get("upsertBranches")
            .or_else(|| args.get("upsert_branches"))
            .and_then(Value::as_array)
        {
            for item in arr {
                let b: crate::journey::FlowBranchGroup = serde_json::from_value(item.clone())
                    .map_err(|e| format!("Invalid FlowBranchGroup: {e}"))?;
                if let Some(existing) = flow.branches.iter_mut().find(|x| x.id == b.id) {
                    *existing = b;
                } else {
                    flow.branches.push(b);
                }
            }
        }
        if let Some(arr) = args
            .get("removeBranches")
            .or_else(|| args.get("remove_branches"))
            .and_then(Value::as_array)
        {
            let ids: std::collections::HashSet<&str> = arr.iter().filter_map(Value::as_str).collect();
            flow.branches.retain(|b| !ids.contains(b.id.as_str()));
        }
        if let Some(arr) = args
            .get("upsertNodes")
            .or_else(|| args.get("upsert_nodes"))
            .and_then(Value::as_array)
        {
            for item in arr {
                // `label` is accepted as an alias of `title`; `title` wins when both are sent.
                let mut item = item.clone();
                if let Some(obj) = item.as_object_mut()
                    && obj.contains_key("title")
                {
                    obj.remove("label");
                }
                let mut node: crate::journey::FlowNode = serde_json::from_value(item)
                    .map_err(|e| format!("Invalid FlowNode: {e}"))?;
                for rel in [&node.captures.light, &node.captures.dark].into_iter().flatten() {
                    crate::image_asset::validate_relative_lexical(rel)
                        .map_err(|_| format!("Capture '{rel}' must be a path inside the project"))?;
                }
                if let Some(existing) = flow.nodes.iter_mut().find(|x| x.id == node.id) {
                    // Preserve attached captures if omitted in upsert payload.
                    if node.captures.is_empty() && !existing.captures.is_empty() {
                        node.captures = existing.captures.clone();
                    }
                    *existing = node;
                } else {
                    flow.nodes.push(node);
                }
            }
        }
        if let Some(arr) = args
            .get("removeNodes")
            .or_else(|| args.get("remove_nodes"))
            .and_then(Value::as_array)
        {
            let ids: std::collections::HashSet<&str> = arr.iter().filter_map(Value::as_str).collect();
            flow.nodes.retain(|n| !ids.contains(n.id.as_str()));
            flow.edges
                .retain(|e| !ids.contains(e.from.as_str()) && !ids.contains(e.to.as_str()));
            for b in &mut flow.branches {
                b.node_ids.retain(|nid| !ids.contains(nid.as_str()));
            }
            flow.node_aliases.retain(|_, v| !ids.contains(v.as_str()));
        }
        if let Some(arr) = args
            .get("upsertEdges")
            .or_else(|| args.get("upsert_edges"))
            .and_then(Value::as_array)
        {
            for item in arr {
                let edge: crate::journey::FlowEdge = serde_json::from_value(item.clone())
                    .map_err(|e| format!("Invalid FlowEdge: {e}"))?;
                if let Some(existing) = flow.edges.iter_mut().find(|x| x.id == edge.id) {
                    *existing = edge;
                } else {
                    flow.edges.push(edge);
                }
            }
        }
        if let Some(arr) = args
            .get("removeEdges")
            .or_else(|| args.get("remove_edges"))
            .and_then(Value::as_array)
        {
            let ids: std::collections::HashSet<&str> = arr.iter().filter_map(Value::as_str).collect();
            flow.edges.retain(|e| !ids.contains(e.id.as_str()));
        }
        if let Some(obj) = args
            .get("setAliases")
            .or_else(|| args.get("set_aliases"))
            .and_then(Value::as_object)
        {
            for (alias, val) in obj {
                let target = val.as_str().unwrap_or("").trim();
                if target.is_empty() {
                    flow.node_aliases.remove(alias);
                } else {
                    flow.node_aliases.insert(alias.clone(), target.to_owned());
                }
            }
        }

        flow.validate()?;
        let saved_path = match lock.take() {
            Some(lock) => Some(crate::journey::save_flow_locked(root, &flow, &lock)?.display().to_string()),
            None => None,
        };
        let compiled_nodes = flow.nodes.len();
        let compiled_edges = flow.edges.len();
        let report = if dry_run {
            json!({
                "title": flow.title,
                "nodeCount": flow.nodes.len(),
                "edgeCount": flow.edges.len(),
                "branchCount": flow.branches.len(),
                "aliases": flow.node_aliases,
                "flow": flow,
            })
        } else {
            serde_json::to_value(crate::journey::inspect_flow_graph(flow, &scene))
                .map_err(|e| e.to_string())?
        };
        let mut payload = json!({
            "committed": !dry_run,
            "dryRun": dry_run,
            "flowPath": saved_path,
            "report": report,
        });
        if let Some(flow_lint) = script_lint {
            payload["flowLint"] = serde_json::to_value(flow_lint).map_err(|e| e.to_string())?;
            payload["compiledNodes"] = json!(compiled_nodes);
            payload["compiledEdges"] = json!(compiled_edges);
        }
        Ok(ToolOut { payload, png: None })
    }

    fn tool_flow_attach_captures(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let (scene, _doc) = load_project(&file)?;
        let mut items: Vec<(String, String, String)> = Vec::new();
        if let Some(arr) = args.get("captures").and_then(Value::as_array) {
            for item in arr {
                let nid = item
                    .get("nodeId")
                    .or_else(|| item.get("node_id"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| "Capture entry requires 'nodeId'".to_string())?;
                let mode = item
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("light");
                let path = item
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "Capture entry requires 'path'".to_string())?;
                items.push((nid.to_owned(), mode.to_owned(), path.to_owned()));
            }
        } else if let (Some(nid), Some(path)) = (
            args.get("nodeId")
                .or_else(|| args.get("node_id"))
                .and_then(Value::as_str),
            args.get("path").and_then(Value::as_str),
        ) {
            let mode = args.get("mode").and_then(Value::as_str).unwrap_or("light");
            items.push((nid.to_owned(), mode.to_owned(), path.to_owned()));
        } else {
            return Err("atomic_flow_attach_captures requires 'captures' array or ('nodeId', 'path')".into());
        }

        let lock = acquire_mcp_save_lock(root)?;
        let mut flow = crate::journey::load_flow(root)?;
        let mut attached = Vec::new();
        for (nid, mode, src) in items {
            let safe_src = resolve_mcp_input_file(Some(root), &src, 16 * 1024 * 1024)?;
            let rel = crate::journey::attach_capture(root, &mut flow, &nid, &mode, &safe_src)?;
            attached.push(json!({ "nodeId": nid, "mode": mode, "relativePath": rel }));
        }
        let saved_path = crate::journey::save_flow_locked(root, &flow, &lock)?;
        drop(lock);
        let report = crate::journey::inspect_flow_graph(flow, &scene);
        Ok(ToolOut {
            payload: json!({
                "committed": true,
                "flowPath": saved_path.display().to_string(),
                "attached": attached,
                "report": report,
            }),
            png: None,
        })
    }

    /// Moodboard (`board.json`) read/write. Every write action, `batch` included, validates all
    /// ops in memory first and writes `board.json` once (then `atomic.json` when the reference
    /// list changed), so an open Atomic window reloads it live as one undo step.
    fn tool_board(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_root_file(args)?;
        let root = project_root_buf(&file);
        if !root.is_dir() {
            return Err(format!("Project folder not found: {}", root.display()));
        }
        let action = args.get("action").and_then(Value::as_str).map(str::trim).unwrap_or("inspect");
        if action == "inspect" {
            let board = crate::moodboard::load(&root)?;
            let project = if file.is_file() { Some(load_project(&file)?) } else { None };
            let refs = project.as_ref().map_or(&[][..], |(scene, _)| scene.media_refs.as_slice());
            return Ok(ToolOut { payload: board_summary(&root, &board, refs), png: None });
        }
        let ops: Vec<Value> = if action == "batch" {
            args.get("ops").and_then(Value::as_array).cloned().ok_or("batch requires an 'ops' array")?
        } else {
            vec![args.clone()]
        };
        if ops.is_empty() || ops.len() > 512 {
            return Err("batch takes 1 to 512 ops".into());
        }
        let act_of = |op: &'_ Value| -> String {
            if action == "batch" { op.get("action").and_then(Value::as_str).unwrap_or("").to_owned() } else { action.to_owned() }
        };
        let blame = |i: usize, act: &str, e: String| {
            if action == "batch" { format!("ops[{i}] {act}: {e} (nothing was written)") } else { format!("{act}: {e}") }
        };
        // Pictures are read and decoded before the lock. Then the board and the project are read,
        // changed and written while it is held.
        let mut pinned = Vec::with_capacity(ops.len());
        for (i, op) in ops.iter().enumerate() {
            let act = act_of(op);
            let pin = if act == "add_image" {
                Some(pin_board_image(&root, file.is_file(), op).map_err(|e| blame(i, &act, e))?)
            } else {
                None
            };
            pinned.push(pin);
        }
        let lock = acquire_mcp_save_lock(&root)?;
        let mut board = crate::moodboard::load(&root)?;
        let mut project = if file.is_file() { Some(load_project(&file)?) } else { None };
        let mut refs_changed = false;
        let mut results = Vec::with_capacity(ops.len());
        for (i, (op, pin)) in ops.iter().zip(pinned).enumerate() {
            let act = act_of(op);
            let out = board_op(&mut board, &mut project, &mut refs_changed, &act, op, pin).map_err(|e| blame(i, &act, e))?;
            results.push(out);
        }
        board.sanitize();
        crate::moodboard::save(&root, &board)?;
        let mut checkpoint = None;
        if refs_changed && let Some((scene, doc)) = &project {
            let (name, _) = commit_project_meta_locked(
                &file, scene, &doc.pack, "mcp-board", None, None, 0, None, None, &lock, None,
            )?;
            checkpoint = Some(name);
        }
        drop(lock);
        // A single action answers flat ({ id, kind, ... }); a batch lists one result per op.
        let mut payload = if action == "batch" { json!({ "results": results }) } else { results.swap_remove(0) };
        payload["committed"] = json!(true);
        payload["action"] = json!(action);
        payload["checkpoint"] = json!(checkpoint);
        payload["counts"] = board_counts(&board);
        Ok(ToolOut { payload, png: None })
    }

    fn tool_source_search(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let adapter = args
            .get("adapter")
            .and_then(Value::as_str)
            .unwrap_or("taste_bank")
            .trim()
            .to_ascii_lowercase();
        let query = args
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let kind = args.get("kind").and_then(Value::as_str).unwrap_or("");
        let limit = args
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(10)
            .clamp(1, 32) as usize;

        let mut results = Vec::new();
        let mut errors = Vec::new();
        let run_one = |name: &str| -> Result<Vec<crate::inspiration::SourceCandidate>, String> {
            match name {
                "taste_bank" | "taste-bank" | "bank" => {
                    Ok(crate::inspiration::search_taste_bank(root, query, limit))
                }
                "inspicado" | "mobbin" => {
                    crate::inspiration::search_inspicado(root, query, kind, limit)
                }
                "arena" | "are.na" => crate::inspiration::search_arena(query, limit),
                "wikimedia" | "commons" => crate::inspiration::search_wikimedia(query, limit),
                "glsl_studies" | "glsl-studies" | "shaders" => {
                    Ok(crate::inspiration::search_glsl_studies(query, limit))
                }
                other => Err(format!(
                    "Unsupported source adapter '{other}' (use taste_bank, inspicado, arena, wikimedia, glsl_studies, or all)"
                )),
            }
        };

        if adapter == "all" {
            for a in ["taste_bank", "inspicado", "arena", "wikimedia", "glsl_studies"] {
                match run_one(a) {
                    Ok(items) => results.extend(items),
                    Err(err) => errors.push(json!({ "adapter": a, "error": err })),
                }
            }
            results.truncate(limit);
        } else {
            results = run_one(&adapter)?;
        }

        Ok(ToolOut {
            payload: json!({
                "adapter": adapter,
                "query": query,
                "count": results.len(),
                "candidates": results,
                "errors": errors,
            }),
            png: None,
        })
    }

    fn tool_source_import(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let (orig_scene, orig_doc) = load_project(&file)?;
        let dry_run = args
            .get("dryRun")
            .or_else(|| args.get("dry_run"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let save_bank = args
            .get("saveToTasteBank")
            .or_else(|| args.get("save_to_taste_bank"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let drop_on_canvas = args
            .get("dropOnCanvas")
            .or_else(|| args.get("drop_on_canvas"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let branch_id = args
            .get("branch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("main"))
            .map(crate::branches::sanitize_branch_id)
            .transpose()?;
        let provenance = parse_provenance(args)?;

        let sm = args.get("sourceMap").or_else(|| args.get("source_map"));
        let candidate_opt: Option<crate::inspiration::SourceCandidate> = args
            .get("candidate")
            .filter(|v| !v.is_null())
            .map(|v| serde_json::from_value(v.clone()).map_err(|e| format!("Invalid candidate: {e}")))
            .transpose()?;

        // Tier 2 on-demand `glsl_studies` shader import (downloads ONLY requested .glsl,
        // writes mandatory MIT .source-map.json sidecar, validates WGSL via Naga + shader_guard,
        // and optionally applies the validated material to a target node on main or a branch).
        let study_key_opt = args
            .get("study")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                candidate_opt
                    .as_ref()
                    .filter(|c| c.adapter == "glsl_studies")
                    .and_then(|c| {
                        c.local_file
                            .clone()
                            .or_else(|| Some(c.id.trim_start_matches("glsl-study:").to_owned()))
                    })
            });
        if let Some(study_key) = study_key_opt {
            let study = crate::glsl_studies::find_study(&study_key)
                .ok_or_else(|| format!("Study '{study_key}' not found in glsl-studies catalog"))?;
            let imported = if let Some(inline_glsl) = args
                .get("glslSource")
                .or_else(|| args.get("glsl_source"))
                .and_then(Value::as_str)
            {
                crate::glsl_studies::import_study_with_glsl(
                    &study,
                    inline_glsl,
                    None,
                    &orig_doc.pack.name,
                )?
            } else {
                crate::glsl_studies::import_study_on_demand(&study.path, &orig_doc.pack.name)?
            };

            let mut applied_node: Option<String> = None;
            if let Some(target_q) = args
                .get("applyToNode")
                .or_else(|| args.get("apply_to_node"))
                .or_else(|| args.get("target"))
                .and_then(Value::as_str)
            {
                // The download is done: lock, then read the project again before changing it.
                let lock = (!dry_run && branch_id.is_none()).then(|| acquire_mcp_save_lock(root)).transpose()?;
                let branch_lock = (!dry_run && branch_id.is_some()).then(|| acquire_mcp_branch_lock(root)).transpose()?;
                let (orig_scene, orig_doc) = if !dry_run { load_project(&file)? } else { (orig_scene, orig_doc) };
                let existing_branch = match branch_id.as_deref() {
                    Some(bid) => crate::branches::load_existing(root, bid)?,
                    None => None,
                };
                let (base_scene, base_pack): (&Scene, &StylePack) = match existing_branch.as_ref() {
                    Some(bf) => (&bf.scene, &bf.style),
                    None => (&orig_scene, &orig_doc.pack),
                };
                let mut next_scene = base_scene.clone();
                let refs = HashMap::new();
                let tid = resolve_target(&next_scene, &refs, target_q)?;
                if branch_id.is_none()
                    && !args.get("userDirected").and_then(Value::as_bool).unwrap_or(false)
                    && next_scene.nodes[tid]
                        .taste_pins
                        .props
                        .iter()
                        .any(|p| p == "finish" || p == "material")
                {
                    return Err("Target node finish/material is human taste-pinned (pass branch or userDirected: true)".into());
                }
                let mat = crate::material::Material::new(&imported.wgsl)?;
                next_scene.nodes[tid].material = Some(mat);
                next_scene.nodes[tid].finish = crate::finish::Finish::Flat;
                next_scene.validate()?;
                applied_node = Some(
                    next_scene.nodes[tid]
                        .uid
                        .clone()
                        .unwrap_or_else(|| node_id_str(tid)),
                );
                if !dry_run {
                    if let (Some(bid), Some(branch_lock)) = (&branch_id, &branch_lock) {
                        let eff_prov = provenance.clone().unwrap_or(crate::branches::ActorProvenance {
                            actor: "agent".into(),
                            ticket: None,
                            run_id: None,
                            summary: Some(format!("Applied glsl-study '{}'", imported.study.title)),
                        });
                        crate::branches::stamp_agent_provenance(
                            base_scene,
                            &mut next_scene,
                            &eff_prov,
                            Some(bid),
                        );
                        let bf = crate::branches::BranchFile {
                            schema_version: 1,
                            id: bid.clone(),
                            status: crate::branches::BranchStatus::Pending,
                            base_project_id: orig_scene.project_id.clone(),
                            provenance: Some(eff_prov),
                            scene: next_scene,
                            style: base_pack.clone(),
                            taste_conflicts: vec![],
                            updated_at_ms: crate::branches::now_ms(),
                        };
                        crate::branches::save_branch_locked(root, &bf, branch_lock)?;
                    } else if let Some(lock) = &lock {
                        commit_project_meta_locked(
                            &file, &next_scene, base_pack, "mcp-glsl-study", None, None, 0, None, None, lock, None,
                        )?;
                    }
                }
            }

            return Ok(ToolOut {
                payload: json!({
                    "imported": true,
                    "committed": !dry_run,
                    "dryRun": dry_run,
                    "branch": branch_id,
                    "adapter": "glsl_studies",
                    "study": imported.study,
                    "glslPath": imported.glsl_path,
                    "wgslPath": imported.wgsl_path,
                    "sidecarPath": imported.sidecar_path,
                    "transpiledDirect": imported.transpiled_direct,
                    "fallbackReason": imported.fallback_reason,
                    "appliedNode": applied_node,
                    "sourceMap": imported.provenance,
                }),
                png: None,
            });
        }

        let sm_str = |camel: &str, snake: &str| -> String {
            sm.and_then(|o| o.get(camel).or_else(|| o.get(snake)))
                .or_else(|| args.get(camel).or_else(|| args.get(snake)))
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        };

        let mut meta = if let Some(ref c) = candidate_opt {
            crate::inspiration::SourceMapMeta {
                title: c.title.clone(),
                creator: c.creator.clone(),
                source: c.source_url.clone(),
                media_kind: c.media_kind.clone(),
                note: c.attribution_note.clone(),
                tags: c.tags.clone(),
                project_ref: orig_doc.pack.name.clone(),
                use_basis: c.use_basis.clone(),
                license: c.license.clone(),
                adapter: c.adapter.clone(),
            }
        } else {
            let tags = sm
                .and_then(|o| o.get("tags"))
                .or_else(|| args.get("tags"))
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            crate::inspiration::SourceMapMeta {
                title: sm_str("title", "title"),
                creator: sm_str("creator", "creator"),
                source: sm_str("sourceUrl", "source_url"),
                media_kind: sm_str("mediaKind", "media_kind"),
                note: sm_str("attributionNote", "attribution_note"),
                tags,
                project_ref: {
                    let p = sm_str("projectRef", "project_ref");
                    if p.is_empty() { orig_doc.pack.name.clone() } else { p }
                },
                use_basis: sm_str("useBasis", "use_basis"),
                license: sm_str("license", "license"),
                adapter: {
                    let a = sm_str("adapter", "adapter");
                    if a.is_empty() { "local".into() } else { a }
                },
            }
        };

        // Enforce mandatory SourceMapProvenance fields (`title` & `useBasis`).
        if meta.title.trim().is_empty() {
            return Err("atomic_source_import requires sourceMap.title (or candidate.title)".into());
        }
        if meta.use_basis.trim().is_empty() {
            meta.use_basis = "design-reference".into();
        }

        let raw_bytes = if let Some(p) = args
            .get("path")
            .and_then(Value::as_str)
            .or_else(|| candidate_opt.as_ref().and_then(|c| c.local_file.as_deref()))
        {
            let safe_p = resolve_mcp_input_file(Some(root), p, 16 * 1024 * 1024)?;
            crate::references::bytes(&safe_p)?
        } else if let Some(u) = args
            .get("url")
            .and_then(Value::as_str)
            .or_else(|| candidate_opt.as_ref().and_then(|c| c.image_url.as_deref()))
        {
            if meta.source.trim().is_empty() {
                meta.source = u.to_owned();
            }
            // Reuse validated HTTPS URL import via temporary staging check below.
            let valid = crate::inspiration::validate_https_url(u)?;
            crate::encoding::fetch_public(&crate::encoding::WebGet {
                url: &valid,
                accept: "image/*",
                bearer: None,
                max_bytes: 16 * 1024 * 1024,
                own_server: false,
            })?
        } else {
            return Err("atomic_source_import requires 'path', 'url', or 'candidate'".into());
        };

        let (photo, sidecar_obj, sidecar_bytes) =
            crate::inspiration::build_reference_with_sidecar(&raw_bytes, meta)?;
        let sidecar_rel = crate::inspiration::sidecar_rel_path(&photo.file);
        let staged = drop_on_canvas.then(|| crate::image_asset::stage_bytes(&raw_bytes)).transpose()?;

        // The slow part is done: lock, then read the project again before changing it.
        let lock = (!dry_run && branch_id.is_none()).then(|| acquire_mcp_save_lock(root)).transpose()?;
        let branch_lock = (!dry_run && branch_id.is_some()).then(|| acquire_mcp_branch_lock(root)).transpose()?;
        let (orig_scene, orig_doc) = if !dry_run { load_project(&file)? } else { (orig_scene, orig_doc) };
        let existing_branch = match branch_id.as_deref() {
            Some(bid) => crate::branches::load_existing(root, bid)?,
            None => None,
        };
        let (base_scene, base_pack): (&Scene, &StylePack) = match existing_branch.as_ref() {
            Some(bf) => (&bf.scene, &bf.style),
            None => (&orig_scene, &orig_doc.pack),
        };
        let mut next_scene = base_scene.clone();
        if !next_scene.media_refs.iter().any(|r| r.file == photo.file) {
            next_scene.media_refs.push(photo.clone());
        }
        crate::references::validate(&next_scene.media_refs)?;

        let mut canvas_node_id: Option<String> = None;
        let mut staged_canvas_img: Option<(String, Vec<u8>)> = None;
        if let Some((rel, iw, ih, png_bytes)) = staged {
            let max_side = 360.0_f64;
            let scale = (max_side / (iw.max(ih).max(1) as f64)).min(1.0);
            let w = (iw as f64 * scale).max(48.);
            let h = (ih as f64 * scale).max(48.);
            let target_frame = next_scene
                .order
                .iter()
                .rev()
                .copied()
                .find(|&id| next_scene.nodes[id].is_frame());
            let (x, y) = target_frame
                .map(|fid| {
                    let b = next_scene.nodes[fid].bounds();
                    (b.x0 + 24., b.y0 + 24.)
                })
                .unwrap_or((40., 40.));
            let mut node = Node::new("Rectangle", x, y);
            node.name = photo.title.clone();
            node.d = rect_svg(w, h)?;
            node.image = Some(rel.clone());
            node.parent = target_frame;
            let nid = next_scene.add(node);
            canvas_node_id = Some(node_id_str(nid));
            staged_canvas_img = Some((rel, png_bytes));
        }

        let mut checkpoint = None;
        let mut branch_path = None;
        if !dry_run {
            crate::references::accept(root, &photo, &raw_bytes)?;
            atomic_write(&root.join(&sidecar_rel), &sidecar_bytes)
                .map_err(|e| format!("Write Source Map sidecar failed: {e}"))?;
            if save_bank {
                let _ = crate::inspiration::save_to_taste_bank(root, &photo, &raw_bytes)?;
            }
            if let Some((rel, bytes)) = staged_canvas_img {
                crate::image_asset::commit_staged(root, &rel, &bytes)?;
            }
            if let (Some(bid), Some(branch_lock)) = (&branch_id, &branch_lock) {
                let eff_prov = provenance.clone().unwrap_or(crate::branches::ActorProvenance {
                    actor: "agent".into(),
                    ticket: None,
                    run_id: None,
                    summary: Some(format!("Imported reference '{}'", photo.title)),
                });
                crate::branches::stamp_agent_provenance(
                    base_scene,
                    &mut next_scene,
                    &eff_prov,
                    Some(bid),
                );
                let bf = crate::branches::BranchFile {
                    schema_version: 1,
                    id: bid.clone(),
                    status: crate::branches::BranchStatus::Pending,
                    base_project_id: orig_scene.project_id.clone(),
                    provenance: Some(eff_prov),
                    scene: next_scene,
                    style: base_pack.clone(),
                    taste_conflicts: vec![],
                    updated_at_ms: crate::branches::now_ms(),
                };
                branch_path = Some(crate::branches::save_branch_locked(root, &bf, branch_lock)?.display().to_string());
            } else if let Some(lock) = &lock {
                let (name, _) = commit_project_meta_locked(
                    &file, &next_scene, base_pack, "mcp-source-import", None, None, 0, None, None, lock, None,
                )?;
                checkpoint = Some(name);
            }
        }

        Ok(ToolOut {
            payload: json!({
                "committed": !dry_run,
                "dryRun": dry_run,
                "branch": branch_id,
                "branchPath": branch_path,
                "checkpoint": checkpoint,
                "reference": photo,
                "sourceMap": sidecar_obj,
                "sidecarPath": sidecar_rel,
                "savedToTasteBank": save_bank && !dry_run,
                "canvasNodeId": canvas_node_id,
            }),
            png: None,
        })
    }

    fn tool_open(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        if !file.is_file() {
            return Err(format!("Project file not found: {}", file.display()));
        }
        let root_file = project_root_buf(&file).join("atomic.json");
        let open_target = if root_file.is_file() { root_file } else { file.clone() };
        let frame = args
            .get("frame")
            .or_else(|| args.get("select"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let tab = args
            .get("tab")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let page = args
            .get("page")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let proto = args.get("proto").and_then(Value::as_bool).unwrap_or(false);
        let page = page.map(|p| {
            let (id, _) = resolve_page_info(&file);
            if id == "main" { p } else { id }
        });
        let url = crate::recent::format_atomic_url_with_page(
            &open_target,
            page.as_deref(),
            frame.as_deref(),
            tab.as_deref(),
        );
        let req_page = page.clone();
        let req = crate::recent::OpenRequest {
            path: open_target.clone(),
            page,
            frame,
            tab,
            proto,
            ts_ms: crate::encoding::now_ms(),
            ..Default::default()
        };
        #[cfg(not(test))]
        let mode = {
            crate::recent::record_recent(&open_target);
            if crate::recent::try_handoff_to_running_window(&req) {
                "live_window"
            } else {
                let exe = crate::updater::app_exe()
                    .map_err(|e| format!("Cannot locate Atomic executable: {e}"))?;
                crate::encoding::quiet_command(exe)
                    .arg(&url)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                    .map_err(|e| format!("Failed to launch Atomic: {e}"))?;
                "launched"
            }
        };
        #[cfg(test)]
        let mode = {
            let _ = &req;
            "test_noop"
        };
        Ok(ToolOut {
            payload: json!({
                "opened": true,
                "mode": mode,
                "project": file.display().to_string(),
                "page": req_page,
                "atomicUrl": url,
            }),
            png: None,
        })
    }

    fn tool_page(&self, args: &Value) -> Result<ToolOut, String> {
        use crate::pages::{self, PageKind};
        let root_file = self.resolve_root_file(args)?;
        let root = project_root_buf(&root_file);
        if !root_file.is_file() {
            return Err(format!("No Atomic project at {} (atomic.json missing)", root.display()));
        }
        let action = args
            .get("action")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("list");
        let s = |k: &str| {
            args.get(k)
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|v| !v.is_empty())
        };
        let need = |k: &str| s(k).ok_or_else(|| format!("atomic_page '{action}' requires '{k}'"));
        let kind = s("kind").map(PageKind::parse);
        let include_provenance = args
            .get("includeProvenance")
            .or_else(|| args.get("include_provenance"))
            .and_then(Value::as_bool);
        let mut result = json!({});
        // Every change holds the save lock from reading the page list to writing it.
        let lock = || acquire_mcp_save_lock(&root);
        match action {
            "list" => {
                if include_provenance != Some(false) {
                    let prov = crate::journal::summarize_provenance(&root, 64);
                    if include_provenance == Some(true) || prov.steps_scanned > 0 {
                        result = json!({ "provenance": prov });
                    }
                }
            }
            "create" => {
                let name = need("name")?;
                let _lock = lock()?;
                let mut manifest = pages::read_manifest(&root)?;
                if let Some(existing) = manifest.find(name) {
                    return Err(format!("A page named '{}' already exists (id '{}')", existing.name, existing.id));
                }
                let pid = pages::project_id_of(&root).unwrap_or_default();
                let (mut meta, _) = pages::create_page(&root, &mut manifest, name, kind.unwrap_or_default(), &pid)?;
                if let Some(grp) = s("group") {
                    let updated = pages::set_page_group(&root, &meta.id, Some(grp.to_owned()))?;
                    if let Some(m) = updated.find(&meta.id) {
                        meta = m.clone();
                    }
                }
                result = json!({ "page": meta });
            }
            "set_group" => {
                let page_ref = need("page")?;
                let _lock = lock()?;
                let manifest = pages::set_page_group(&root, page_ref, s("group").map(str::to_owned))?;
                let meta = manifest.find(page_ref).cloned();
                result = json!({ "page": meta });
            }
            "rename" => {
                let _lock = lock()?;
                let meta = pages::rename_page(&root, need("page")?, need("name")?)?;
                result = json!({ "page": meta });
            }
            "reorder" => {
                let index = args
                    .get("index")
                    .and_then(Value::as_u64)
                    .ok_or("atomic_page 'reorder' requires 'index' (0-based)")?;
                let _lock = lock()?;
                pages::reorder_page(&root, need("page")?, index as usize)?;
            }
            "duplicate" => {
                let _lock = lock()?;
                let meta = pages::duplicate_page(&root, need("page")?, s("name"))?;
                result = json!({ "page": meta });
            }
            "delete" => {
                let _lock = lock()?;
                let meta = pages::delete_page(&root, need("page")?)?;
                result = json!({ "deleted": meta });
            }
            "move" => {
                let to = self.project_dir_arg(need("toProject")?)?;
                let remove = args.get("removeSource").and_then(Value::as_bool).unwrap_or(false);
                if !to.join("atomic.json").is_file() {
                    return Err(format!("No Atomic project at {} (atomic.json missing)", to.display()));
                }
                let _lock = lock()?;
                let same = fs::canonicalize(&to).is_ok_and(|t| fs::canonicalize(&root).is_ok_and(|r| r == t));
                let _to_lock = if same { None } else { Some(acquire_mcp_save_lock(&to)?) };
                let report = pages::move_page(&root, need("page")?, &to, s("asName"), remove)?;
                result = json!({ "toProject": to.display().to_string(), "transfer": report });
            }
            "import_pass" => {
                let from = self.project_dir_arg(need("fromProject")?)?;
                let source = match (s("fromBranch"), s("fromPage")) {
                    (Some(b), None) => pages::PassSource::Branch(b),
                    (None, Some(p)) => pages::PassSource::Page(p),
                    (None, None) => pages::PassSource::Page("main"),
                    (Some(_), Some(_)) => return Err("Pass either 'fromPage' or 'fromBranch', not both".into()),
                };
                let _lock = lock()?;
                let report = pages::import_pass(&root, &from, source, need("asPage")?, kind)?;
                result = json!({ "fromProject": from.display().to_string(), "transfer": report });
            }
            "synthesize" => {
                let target_page = need("targetPage")?;
                let raw_sources = args
                    .get("sources")
                    .and_then(Value::as_array)
                    .ok_or("atomic_page 'synthesize' requires 'sources' [{ page, frames?, offsetX?, offsetY? }]")?;
                let mut sources = Vec::with_capacity(raw_sources.len());
                for (i, src) in raw_sources.iter().enumerate() {
                    let page = src
                        .get("page")
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("sources[{i}] missing 'page'"))?;
                    let frames = match src.get("frames") {
                        None | Some(Value::Null) => Vec::new(),
                        Some(Value::Array(a)) => a
                            .iter()
                            .map(|f| f.as_str().map(str::to_owned).ok_or_else(|| format!("sources[{i}].frames must be strings")))
                            .collect::<Result<Vec<_>, _>>()?,
                        Some(_) => return Err(format!("sources[{i}].frames must be an array")),
                    };
                    sources.push(pages::SynthSource {
                        page: page.to_owned(),
                        frames,
                        offset_x: src.get("offsetX").and_then(Value::as_f64),
                        offset_y: src.get("offsetY").and_then(Value::as_f64),
                    });
                }
                let gap = args.get("gap").and_then(Value::as_f64).unwrap_or(80.0);
                let replace = args.get("replaceTarget").and_then(Value::as_bool).unwrap_or(false);
                let _lock = lock()?;
                let (meta, frames) = pages::synthesize(&root, target_page, kind, &sources, gap, replace)?;
                result = json!({ "page": meta, "frames": frames });
            }
            "import_storyboard" => {
                let sb_path_str = s("storyboardPath")
                    .or_else(|| s("storyboard_path"))
                    .ok_or("atomic_page 'import_storyboard' requires 'storyboardPath'")?;
                let sb_path = resolve_mcp_input_file(Some(&root), sb_path_str, MAX_PROJECT_JSON_BYTES)?;
                let sb = crate::motion_handoff::load_storyboard(&sb_path)?;
                let _lock = lock()?;
                let doc = Document::open(&root.join("style.json")).map_err(|e| e.to_string())?;
                let mut scene = crate::motion_handoff::import_storyboard_to_scene(&sb, &doc.pack);
                let pid = pages::project_id_of(&root).unwrap_or_default();
                if pid.len() == 32 && pid.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
                    scene.project_id = pid.clone();
                }
                scene.root = Some(root.clone());

                let page_name = s("page").unwrap_or("storyboard");
                let mut manifest = pages::read_manifest(&root)?;
                let meta = if let Some(existing) = manifest.find(page_name).cloned() {
                    pages::write_page_scene(&root, &existing.file, &scene)?;
                    if existing.kind == PageKind::Motion {
                        existing
                    } else {
                        pages::set_page_kind(&root, &existing.id, PageKind::Motion)?
                    }
                } else {
                    let (m, _) = pages::create_page_with_scene(
                        &root,
                        &mut manifest,
                        page_name,
                        PageKind::Motion,
                        &pid,
                        Some(scene),
                    )?;
                    m
                };
                let sidecar = crate::motion_handoff::storyboard_sidecar_path(&root, &meta.id);
                if crate::encoding::reject_symlink_chain(&root, &sidecar).is_ok() {
                    let _ = crate::motion_handoff::save_storyboard(&sidecar, &sb);
                }
                result = json!({
                    "page": meta,
                    "storyboardPath": sb_path.display().to_string(),
                    "beatCount": sb.beats.len(),
                    "title": sb.title,
                });
            }
            "export_storyboard" => {
                let sb_path_str = s("storyboardPath")
                    .or_else(|| s("storyboard_path"))
                    .ok_or("atomic_page 'export_storyboard' requires 'storyboardPath'")?;
                let sb_path = resolve_mcp_output_path(&root, sb_path_str)?;
                let manifest = pages::read_manifest(&root)?;
                let meta = if let Some(page_ref) = s("page") {
                    manifest
                        .find(page_ref)
                        .cloned()
                        .ok_or_else(|| format!("Page '{page_ref}' not found"))?
                } else {
                    manifest
                        .find("storyboard")
                        .cloned()
                        .or_else(|| {
                            manifest
                                .pages
                                .iter()
                                .find(|p| p.kind == PageKind::Motion)
                                .cloned()
                        })
                        .ok_or("No storyboard or motion page found (pass 'page')")?
                };
                let scene = pages::read_page_scene(&root, &meta)?;
                let sidecar = crate::motion_handoff::storyboard_sidecar_path(&root, &meta.id);
                let base = if sb_path.is_file() {
                    crate::motion_handoff::load_storyboard(&sb_path).ok()
                } else {
                    None
                }
                .or_else(|| {
                    if sidecar.is_file() {
                        crate::motion_handoff::load_storyboard(&sidecar).ok()
                    } else {
                        None
                    }
                });
                check_export_extension(&sb_path, &["json"])?;
                // Updating the storyboard this page came from is the point, wherever it is.
                if crate::motion_handoff::load_storyboard(&sb_path).is_err() {
                    check_export_target(&root, &sb_path)?;
                }
                let exported = crate::motion_handoff::export_scene_to_storyboard(&scene, base.as_ref());
                crate::motion_handoff::save_storyboard(&sb_path, &exported)?;
                if crate::encoding::reject_symlink_chain(&root, &sidecar).is_ok() {
                    let _ = crate::motion_handoff::save_storyboard(&sidecar, &exported);
                }
                result = json!({
                    "page": meta,
                    "storyboardPath": sb_path.display().to_string(),
                    "beatCount": exported.beats.len(),
                    "storyboard": exported,
                });
            }
            other => {
                return Err(format!(
                    "Unknown atomic_page action '{other}' (list, create, set_group, rename, reorder, duplicate, delete, move, import_pass, synthesize, import_storyboard, export_storyboard)"
                ));
            }
        }
        let mut payload = json!({
            "action": action,
            "project": root.display().to_string(),
            "pages": pages::list_pages(&root)?,
        });
        if let (Some(dst), Some(src)) = (payload.as_object_mut(), result.as_object()) {
            for (k, v) in src {
                dst.insert(k.clone(), v.clone());
            }
        }
        Ok(ToolOut { payload, png: None })
    }

    fn tool_isometric(&self, args: &Value) -> Result<ToolOut, String> {
        let file = self.resolve_project(args)?;
        let root_buf = project_root_buf(&file);
        let root = root_buf.as_path();
        let branch_arg = args
            .get("branch")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("main"));
        let branch_id = branch_arg
            .map(crate::branches::sanitize_branch_id)
            .transpose()?;
        let dry_run = args
            .get("dryRun")
            .or_else(|| args.get("dry_run"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let lock = (!dry_run && branch_id.is_none()).then(|| acquire_mcp_save_lock(root)).transpose()?;
        let branch_lock = (!dry_run && branch_id.is_some()).then(|| acquire_mcp_branch_lock(root)).transpose()?;
        let (orig_scene, orig_doc) = load_project(&file)?;
        let provenance = parse_provenance(args)?;
        let existing_branch = match branch_id.as_deref() {
            Some(bid) => crate::branches::load_existing(root, bid)?,
            None => None,
        };
        let (base_scene, base_pack): (&Scene, &StylePack) = match existing_branch.as_ref() {
            Some(bf) => (&bf.scene, &bf.style),
            None => (&orig_scene, &orig_doc.pack),
        };

        let mut candidate_scene = base_scene.clone();
        let candidate_pack = base_pack.clone();
        let empty = HashMap::new();
        let target_frame = args
            .get("frame")
            .or_else(|| args.get("targetFrame"))
            .or_else(|| args.get("target_frame"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|tok| resolve_target(&candidate_scene, &empty, tok))
            .transpose()?;
        if let Some(fid) = target_frame
            && !candidate_scene.nodes[fid].is_frame()
        {
            return Err("Target 'frame' must refer to a Frame node".into());
        }
        let frame_name = args
            .get("frameName")
            .or_else(|| args.get("frame_name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let x = args.get("x").and_then(Value::as_f64).unwrap_or(0.0);
        let y = args.get("y").and_then(Value::as_f64).unwrap_or(0.0);
        let overrides: Option<crate::isometric::IsoPaletteOverrides> = match args.get("palette") {
            Some(v) if !v.is_null() => Some(
                serde_json::from_value(v.clone())
                    .map_err(|e| format!("Invalid 'palette' overrides: {e}"))?,
            ),
            _ => None,
        };

        let (mode, mat) = if let Some(spec_val) = args.get("spec").filter(|v| !v.is_null()) {
            let mut spec: crate::isometric::IsoSpec = serde_json::from_value(spec_val.clone())
                .map_err(|e| format!("Invalid isometric 'spec': {e}"))?;
            if let Some(ov) = overrides {
                spec.palette = Some(ov);
            }
            if let Some(fname) = frame_name {
                spec.frame_name = Some(fname.to_owned());
            }
            (
                "spec",
                crate::isometric::materialize_spec(
                    &mut candidate_scene,
                    &candidate_pack,
                    &spec,
                    target_frame,
                    [x, y],
                )?,
            )
        } else if let Some(svg_raw) = if let Some(s) = args.get("svg").and_then(Value::as_str) {
            Some(s.to_owned())
        } else if let Some(p) = args
            .get("svgPath")
            .or_else(|| args.get("svg_path"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        {
            let safe_p = resolve_mcp_input_file(Some(root), p, 4 * 1024 * 1024)?;
            let bytes = crate::encoding::read_file_bounded(&safe_p, 4 * 1024 * 1024)?;
            Some(
                String::from_utf8(bytes)
                    .map_err(|e| format!("SVG file is not valid UTF-8: {e}"))?,
            )
        } else {
            None
        } {
            (
                "svg",
                crate::isometric::materialize_svg(
                    &mut candidate_scene,
                    &candidate_pack,
                    &svg_raw,
                    overrides.as_ref(),
                    target_frame,
                    frame_name,
                    [x, y],
                )?,
            )
        } else {
            return Err("atomic_isometric requires either 'spec' (JSON IsoSpec) or 'svg'/'svgPath'".into());
        };

        candidate_scene.validate()?;
        let mut subset_ids = vec![mat.frame_id];
        subset_ids.extend_from_slice(&mat.node_ids);
        let target_scene = candidate_scene.subset(&subset_ids);
        let opts = parse_lint_options(args, &candidate_pack);
        let lint_report = lint::check_with_options(&target_scene, &candidate_pack, &opts);

        let strict = args.get("strict").and_then(Value::as_bool).unwrap_or(true);
        let committed = !dry_run && (!strict || lint_report.ok);

        if let Some(ref bid) = branch_id {
            let eff_prov = provenance.clone().unwrap_or(crate::branches::ActorProvenance {
                actor: "agent".into(),
                ticket: None,
                run_id: None,
                summary: Some("isometric technical drawing".into()),
            });
            crate::branches::stamp_agent_provenance(
                base_scene,
                &mut candidate_scene,
                &eff_prov,
                Some(bid),
            );
        } else if let Some(ref prov) = provenance {
            crate::branches::stamp_agent_provenance(&orig_scene, &mut candidate_scene, prov, None);
        }

        let mut checkpoint: Option<String> = None;
        let mut branch_path_str: Option<String> = None;
        if committed {
            if let (Some(bid), Some(branch_lock)) = (&branch_id, &branch_lock) {
                let bf = crate::branches::BranchFile {
                    schema_version: 1,
                    id: bid.clone(),
                    status: crate::branches::BranchStatus::Pending,
                    base_project_id: orig_scene.project_id.clone(),
                    provenance: provenance.clone(),
                    scene: candidate_scene.clone(),
                    style: candidate_pack.clone(),
                    taste_conflicts: Vec::new(),
                    updated_at_ms: crate::branches::now_ms(),
                };
                branch_path_str = Some(
                    crate::branches::save_branch_locked(root, &bf, branch_lock)?
                        .display()
                        .to_string(),
                );
            } else if let Some(lock) = &lock {
                let prov_label = self.provider_label(provenance.as_ref());
                let (_, page_name) = resolve_page_info(&file);
                let summary = provenance
                    .as_ref()
                    .and_then(|p| p.summary.clone())
                    .unwrap_or_else(|| format!("Added isometric diagram on {page_name}"));
                let (name, _) = commit_project_meta_locked(
                    &file,
                    &candidate_scene,
                    &candidate_pack,
                    "mcp-isometric",
                    Some(&prov_label),
                    Some(&summary),
                    mat.node_ids.len(),
                    arg_thread_id(args),
                    Some(&orig_scene),
                    lock,
                    None,
                )?;
                checkpoint = Some(name);
            }
        }
        drop(lock);
        drop(branch_lock);

        let svg_path = if let Some(sp) = args
            .get("svgPath")
            .or_else(|| args.get("svg_out"))
            .or_else(|| args.get("svgOut"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .filter(|_| args.get("svg").is_some() || args.get("spec").is_some())
        {
            let p = resolve_export_path(root, sp, &["svg"])?;
            if let Some(parent) = p.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            fs::write(&p, &mat.svg).map_err(|e| format!("Failed writing SVG: {e}"))?;
            Some(p.display().to_string())
        } else {
            None
        };

        let render_png = args
            .get("renderPng")
            .or_else(|| args.get("render_png"))
            .or_else(|| args.get("render"))
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let scale = args.get("scale").and_then(Value::as_f64).unwrap_or(2.0);
        let clear = args
            .get("transparent")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let allow_flat = parse_allow_flat_fallback(args);
        let slate_inbox = args
            .get("slateInbox")
            .or_else(|| args.get("slate_inbox"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(|s| resolve_mcp_output_path(root, s))
            .transpose()?;

        let (w, h, _) = output::size(&target_scene, scale)?;
        let (png, png_path, sha256, inbox_manifest, shaded_fallback) = if render_png {
            let (bytes, fb) = output::png_bytes_with_fallback(
                &target_scene,
                &candidate_pack,
                scale,
                clear,
                allow_flat,
            )?;
            let written = write_optional_png(root, args, &bytes)?;
            let sha = written
                .as_deref()
                .map(|p| crate::slate::file_sha256(Path::new(p)))
                .transpose()?;
            let fnode = candidate_scene.nodes.get(mat.frame_id);
            let manifest = if let (Some(inbox), Some(out_p)) = (&slate_inbox, &written) {
                Some(
                    crate::slate::write_inbox_drop(
                        inbox,
                        &file,
                        &candidate_scene.project_id,
                        fnode.and_then(|n| n.uid.as_deref()),
                        fnode.map(|n| n.label()),
                        None,
                        Path::new(out_p),
                        "png",
                        [w, h],
                        1,
                        scale,
                        clear,
                    )?
                    .display()
                    .to_string(),
                )
            } else {
                None
            };
            (Some(bytes), written, sha, manifest, fb)
        } else {
            (None, None, None, None, None)
        };

        let fnode = candidate_scene.nodes.get(mat.frame_id);
        let frame_label = fnode.map(|n| n.label().to_owned()).unwrap_or_default();
        let frame_uid = fnode.and_then(|n| n.uid.clone());

        let strict_blocked = strict && !lint_report.ok;
        let mut out = ToolOut {
            payload: json!({
                "committed": committed,
                "dryRun": dry_run,
                "strictBlocked": strict_blocked,
                "mode": mode,
                "branch": branch_id,
                "branchPath": branch_path_str,
                "checkpoint": checkpoint,
                "project": file.display().to_string(),
                "atomicUrl": crate::recent::format_atomic_url(&root.join("atomic.json"), Some(&frame_label), None),
                "projectId": candidate_scene.project_id,
                "frameId": mat.frame_id,
                "frameUid": frame_uid,
                "frameName": frame_label,
                "nodeCount": mat.node_ids.len(),
                "viewBox": [mat.width, mat.height],
                "tokenMap": mat.palette.token_map_json(),
                "size": [w, h],
                "transparent": clear,
                "pngPath": png_path,
                "svgPath": svg_path,
                "sha256": sha256,
                "inboxManifest": inbox_manifest,
                "shadedFallback": shaded_fallback,
                "lint": lint_report,
            }),
            png,
        };
        if strict_blocked {
            out.payload["errorCode"] = json!("LINT_BLOCKED");
        }
        Ok(out)
    }
}

/// Argument keys that carry filesystem paths, at any depth (tool args, ops, captures).
const PATH_ARG_KEYS: &[&str] = &[
    "project", "path", "outPath", "out_path", "outputPath", "output_path", "outDir", "out_dir",
    "pngPath", "png_path", "fromProject", "from_project", "toProject", "to_project",
    "sourcePath", "source_path", "svgPath", "svg_path", "svgOut", "svg_out",
    "fontPath", "font_path", "slateInbox", "slate_inbox", "addPath", "image",
    "imagePath", "image_path", "file", "dir", "storyboardPath", "storyboard_path",
];

/// Normalizes every path-like string argument once at the MCP boundary (see
/// [`crate::recent::normalize_platform_str`]): `file://` URLs and, on Windows, WSL `/mnt/<d>/...`.
fn normalize_path_args(args: &Value) -> Value {
    fn walk(v: &mut Value) {
        match v {
            Value::Object(map) => {
                for (k, child) in map.iter_mut() {
                    if let Value::String(s) = child {
                        if PATH_ARG_KEYS.contains(&k.as_str()) {
                            let norm = crate::recent::normalize_platform_str(s);
                            if norm != *s {
                                *s = norm;
                            }
                        }
                    } else {
                        walk(child);
                    }
                }
            }
            Value::Array(items) => items.iter_mut().for_each(walk),
            _ => {}
        }
    }
    let mut out = args.clone();
    walk(&mut out);
    out
}

/// Rejects Windows UNC/device paths and NUL bytes across all MCP path arguments.
fn validate_mcp_path_args(args: &Value) -> Result<(), String> {
    fn walk(v: &Value) -> Result<(), String> {
        match v {
            Value::Object(map) => {
                for (k, child) in map {
                    if let Value::String(s) = child {
                        if PATH_ARG_KEYS.contains(&k.as_str())
                            && crate::encoding::is_unc_or_device_path(Path::new(s))
                        {
                            return Err(format!(
                                "UNC or device path rejected for argument '{k}': {s}"
                            ));
                        }
                    } else {
                        walk(child)?;
                    }
                }
                Ok(())
            }
            Value::Array(items) => {
                for item in items {
                    walk(item)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    walk(args)
}

fn is_sensitive_os_path(p: &Path) -> bool {
    let norm = p.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    let trimmed = norm.trim_end_matches('/');
    if trimmed == "/etc"
        || trimmed.starts_with("/etc/")
        || trimmed == "/proc"
        || trimmed.starts_with("/proc/")
        || trimmed == "/sys"
        || trimmed.starts_with("/sys/")
        || trimmed == "/dev"
        || trimmed.starts_with("/dev/")
        || trimmed == "/root"
        || trimmed.starts_with("/root/")
        || trimmed.starts_with("/private/etc/")
        || trimmed.starts_with("/private/var/db/")
        || trimmed.contains("/windows/system32")
        || trimmed.contains("/windows/syswow64")
        || trimmed.contains("/windows/win.ini")
        || trimmed.contains("start menu/programs/startup")
        || trimmed.contains("/library/keychains")
    {
        return true;
    }
    for seg in trimmed.split('/') {
        if matches!(
            seg,
            ".ssh"
                | ".aws"
                | ".gnupg"
                | ".kube"
                | ".bashrc"
                | ".zshrc"
                | ".profile"
                | ".bash_profile"
                | ".zprofile"
                | "authorized_keys"
                | "id_rsa"
                | "id_ed25519"
                | "id_ecdsa"
                | ".netrc"
                | ".git-credentials"
                | ".npmrc"
                | ".pypirc"
        ) {
            return true;
        }
    }
    false
}

/// Folders that hold sign-ins, mail or browser data. Tools never read from these, even though
/// people may import pictures from other places outside the project.
fn is_private_folder(p: &Path) -> bool {
    let norm = format!("{}/", p.to_string_lossy().replace('\\', "/").to_ascii_lowercase());
    is_sensitive_os_path(p)
        || [
            "/.config/", "/.docker/", "/.azure/", "/.password-store/", "/.mozilla/", "/.thunderbird/",
            "/.env/", "/.git/", "/.local/share/keyrings/",
            "/library/mail/", "/library/messages/", "/library/safari/", "/library/cookies/",
            "/library/application support/google/", "/library/application support/firefox/",
            "/appdata/roaming/microsoft/", "/appdata/local/microsoft/credentials/",
            "/appdata/local/microsoft/edge/", "/appdata/local/google/", "/appdata/roaming/mozilla/",
            "/appdata/roaming/gnupg/",
        ]
        .iter()
        .any(|private| norm.contains(private))
}

/// Checks an absolute path outside the project: no private folder and no link on the way there.
/// The first folder below the root may be a link (`/tmp` on macOS, `/home` on some Linux systems).
fn check_outside_path(path: &Path) -> Result<(), String> {
    use std::path::Component;
    if is_private_folder(path) {
        return Err(format!("Refusing to read private folder: {}", path.display()));
    }
    let mut cur = PathBuf::new();
    let mut depth = 0;
    for comp in path.components() {
        cur.push(comp.as_os_str());
        if !matches!(comp, Component::Normal(_)) {
            continue;
        }
        depth += 1;
        if depth > 1 && fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a link. Use the real path", cur.display()));
        }
    }
    if fs::canonicalize(path).is_ok_and(|real| is_private_folder(&real)) {
        return Err(format!("Refusing to read private folder: {}", path.display()));
    }
    Ok(())
}

fn lexical_clean(path: &Path) -> PathBuf {
    use std::path::Component;
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn nearest_existing_canonical(path: &Path) -> Option<PathBuf> {
    let mut cur = path;
    loop {
        if let Ok(c) = fs::canonicalize(cur) {
            return Some(c);
        }
        cur = cur.parent()?;
    }
}

/// Validates and confines an MCP output path (`outPath`, `pngPath`, `svgPath`, `outDir`, `slateInbox`):
/// - rejects UNC/device paths, NUL/control chars, sensitive OS paths, and symlinks
/// - relative paths must stay inside `project_root` (no `..` escape)
/// - absolute paths must stay inside `project_root` or be a direct sibling in `project_root.parent()`
///   (never arbitrary root filesystem paths or other directories).
fn resolve_mcp_output_path(project_root: &Path, raw: &str) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("Output path cannot be empty or contain control characters".into());
    }
    let p = Path::new(trimmed);
    if crate::encoding::is_unc_or_device_path(p) {
        return Err(format!("UNC or device output path rejected: {trimmed}"));
    }
    if is_sensitive_os_path(p) {
        return Err(format!("Refusing to write to sensitive system path: {trimmed}"));
    }

    // Relative paths resolve against the project root, and missing folders are created.
    let suggestion = format!(
        "use a path inside the project, for example 'exports/{}'",
        p.file_name().map_or("render.png".into(), |n| n.to_string_lossy())
    );
    let resolved = if p.is_relative() {
        let mut depth: isize = 0;
        for comp in p.components() {
            match comp {
                std::path::Component::CurDir => {}
                std::path::Component::Normal(_) => depth += 1,
                std::path::Component::ParentDir => {
                    depth -= 1;
                    if depth < 0 {
                        return Err(format!(
                            "Output path escapes project root: {trimmed}; {suggestion}"
                        ));
                    }
                }
                std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                    return Err(format!("Invalid relative output path: {trimmed}; {suggestion}"));
                }
            }
        }
        let target = project_root.join(p);
        crate::encoding::reject_symlink_chain(project_root, &target)?;
        target
    } else {
        let norm_target = lexical_clean(p);
        if is_sensitive_os_path(&norm_target) {
            return Err(format!("Refusing to write to sensitive system path: {trimmed}"));
        }
        let norm_root = lexical_clean(project_root);
        let in_project = norm_target.starts_with(&norm_root);
        let direct_sibling = norm_root
            .parent()
            .filter(|parent| {
                parent.parent().is_some()
                    && *parent != lexical_clean(&std::env::temp_dir())
            })
            .is_some_and(|parent| norm_target.parent() == Some(parent));
        if !in_project && !direct_sibling {
            return Err(format!(
                "Output path '{trimmed}' is outside project root {}; {suggestion}",
                project_root.display()
            ));
        }
        let check_root = if in_project {
            norm_root.as_path()
        } else {
            norm_root.parent().unwrap_or(norm_root.as_path())
        };
        crate::encoding::reject_symlink_chain(check_root, &norm_target)?;
        if let (Some(canon_root), Some(canon_target_anc)) = (
            nearest_existing_canonical(check_root),
            nearest_existing_canonical(&norm_target),
        ) && !canon_target_anc.starts_with(&canon_root)
        {
            return Err(format!(
                "Output path '{trimmed}' resolves outside project root"
            ));
        }
        norm_target
    };
    if fs::symlink_metadata(&resolved).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("Refusing to write through symlink: {}", resolved.display()));
    }
    Ok(resolved)
}

/// Where an export may go: [`resolve_mcp_output_path`], with an extension that fits the format,
/// never over a file Atomic keeps for itself or a file that already exists outside the project.
fn resolve_export_path(root: &Path, raw: &str, extensions: &[&str]) -> Result<PathBuf, String> {
    let path = resolve_mcp_output_path(root, raw)?;
    check_export_extension(&path, extensions)?;
    check_export_target(root, &path)?;
    Ok(path)
}

fn check_export_extension(path: &Path, extensions: &[&str]) -> Result<(), String> {
    let found = path.extension().and_then(|e| e.to_str()).unwrap_or_default();
    if extensions.iter().any(|ext| found.eq_ignore_ascii_case(ext)) {
        return Ok(());
    }
    Err(format!("Invalid output path '{}': this format needs a name ending in .{}", path.display(), extensions.join(" or .")))
}

fn check_export_target(root: &Path, path: &Path) -> Result<(), String> {
    let (root, path) = (lexical_clean(root), lexical_clean(path));
    let exists = fs::symlink_metadata(&path).is_ok();
    if !path.starts_with(&root) && exists {
        return Err(format!("Refusing to replace {}: it is outside the project. Choose a new name.", path.display()));
    }
    let lower = |p: Option<&std::ffi::OsStr>| p.unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let project = |dir: Option<&Path>| dir.is_some_and(|d| d == root || d.join("atomic.json").exists());
    let (name, dir) = (lower(path.file_name()), path.parent());
    let own = project(dir)
        && matches!(name.as_str(), "atomic.json" | "style.json" | "pages.json" | "flow.json" | "board.json")
        || name.ends_with(".json")
            && lower(dir.and_then(Path::file_name)) == "pages"
            && project(dir.and_then(Path::parent))
        // History, sessions and the like. Only .atomic-generated holds exports.
        || path.strip_prefix(&root).unwrap_or(&path).components().any(|c| {
            let part = lower(Some(c.as_os_str()));
            part.starts_with(".atomic-") && part != ".atomic-generated"
        })
        // Pictures the pages use are stored under the hash of their content.
        || exists
            && matches!(lower(dir.and_then(Path::file_name)).as_str(), "images" | "references")
            && lower(path.file_stem()).len() >= 16
            && lower(path.file_stem()).bytes().all(|b| b.is_ascii_hexdigit());
    if own {
        return Err(format!("Refusing to write an export over {}: Atomic keeps its own data there. Choose another name.", path.display()));
    }
    Ok(())
}

/// A handoff folder: new when outside the project, and never one where Atomic keeps its files.
fn resolve_handoff_dir(root: &Path, raw: &str) -> Result<PathBuf, String> {
    let dir = resolve_mcp_output_path(root, raw)?;
    let outside = !lexical_clean(&dir).starts_with(lexical_clean(root));
    if outside && fs::read_dir(&dir).is_ok_and(|mut entries| entries.next().is_some()) {
        return Err(format!("Refusing to replace files in {}: it is outside the project. Choose a new folder.", dir.display()));
    }
    check_export_target(root, &dir.join("motion-manifest.v1.json"))?;
    Ok(dir)
}

/// Where `write_optional_png` will write. Call it before a commit, so a bad path changes nothing.
fn optional_png_path(root: &Path, args: &Value) -> Result<Option<PathBuf>, String> {
    args.get("pngPath")
        .or_else(|| args.get("png_path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| render_out_path_arg(args))
        .map(|raw| resolve_export_path(root, raw, &["png"]))
        .transpose()
}

/// Validates an MCP input file path against UNC/device paths, symlinks, sensitive OS paths,
/// and byte size caps while preserving legitimate local project and temp/fixture inputs.
fn resolve_mcp_input_file(
    project_root: Option<&Path>,
    raw: &str,
    max_bytes: u64,
) -> Result<PathBuf, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return Err("Input file path cannot be empty or contain control characters".into());
    }
    let p = Path::new(trimmed);
    if crate::encoding::is_unc_or_device_path(p) {
        return Err(format!("UNC or device input path rejected: {trimmed}"));
    }
    if is_sensitive_os_path(p) {
        return Err(format!("Refusing to read sensitive system path: {trimmed}"));
    }
    let resolved = if p.is_relative() {
        if let Some(root) = project_root {
            let mut depth: isize = 0;
            for comp in p.components() {
                match comp {
                    std::path::Component::CurDir => {}
                    std::path::Component::Normal(_) => depth += 1,
                    std::path::Component::ParentDir => {
                        depth -= 1;
                        if depth < 0 {
                            return Err(format!("Input path escapes project root: {trimmed}"));
                        }
                    }
                    std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                        return Err(format!("Invalid relative input path: {trimmed}"));
                    }
                }
            }
            let target = root.join(p);
            crate::encoding::reject_symlink_chain(root, &target)?;
            target
        } else {
            let target = lexical_clean(p);
            check_outside_path(&target)?;
            target
        }
    } else {
        let norm = lexical_clean(p);
        if is_sensitive_os_path(&norm) {
            return Err(format!("Refusing to read sensitive system path: {trimmed}"));
        }
        match project_root.map(lexical_clean) {
            Some(root) if norm.starts_with(&root) => {
                crate::encoding::reject_symlink_chain(&root, &norm)?;
            }
            _ => check_outside_path(&norm)?,
        }
        norm
    };
    let meta = fs::symlink_metadata(&resolved)
        .map_err(|e| format!("Cannot read '{}': {e}", resolved.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!(
            "Input path must be a regular non-symlink file: {}",
            resolved.display()
        ));
    }
    if meta.len() > max_bytes {
        return Err(format!(
            "Input file '{}' exceeds {} byte limit",
            resolved.display(),
            max_bytes
        ));
    }
    if let Ok(canon) = fs::canonicalize(&resolved)
        && is_sensitive_os_path(&canon)
    {
        return Err(format!("Refusing to read sensitive system path: {trimmed}"));
    }
    Ok(resolved)
}

fn parse_provenance(args: &Value) -> Result<Option<crate::branches::ActorProvenance>, String> {
    let Some(v) = args.get("provenance") else {
        return Ok(None);
    };
    if v.is_null() {
        return Ok(None);
    }
    serde_json::from_value(v.clone())
        .map(Some)
        .map_err(|e| format!("Invalid provenance object: {e}"))
}

fn parse_allow_flat_fallback(args: &Value) -> bool {
    args.get("allowFlatFallback")
        .or_else(|| args.get("allow_flat_fallback"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

struct ToolOut {
    payload: Value,
    png: Option<Vec<u8>>,
}

fn ok_reply(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn err_reply(id: Value, code: i32, message: String) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

fn board_counts(b: &crate::moodboard::Board) -> Value {
    json!({
        "placements": b.placements.len(),
        "stickies": b.stickies.len(),
        "sections": b.sections.len(),
        "connectors": b.connectors.len(),
        "strokes": b.strokes.len(),
    })
}

fn board_summary(root: &Path, b: &crate::moodboard::Board, refs: &[crate::references::Reference]) -> Value {
    let title = |f: &str| refs.iter().find(|r| r.file == f).map_or("", |r| r.title.as_str()).to_owned();
    json!({
        "board": root.join(crate::moodboard::FILE).display().to_string(),
        "counts": board_counts(b),
        "placements": b.placements.iter().map(|(f, r)| json!({
            "id": f, "title": title(f), "x": r.x, "y": r.y, "w": r.w, "h": r.h,
        })).collect::<Vec<_>>(),
        "stickies": b.stickies,
        "sections": b.sections,
        "connectors": b.connectors,
        "strokes": b.strokes.len(),
        "strokeList": b.strokes.iter().map(|s| {
            let r = s.bounds().unwrap_or_default();
            json!({ "id": s.id, "color": s.color, "width": s.width, "opacity": s.opacity, "points": s.points.len(), "bounds": [r.x, r.y, r.w, r.h] })
        }).collect::<Vec<_>>(),
        "references": refs.iter().map(|r| json!({
            "file": r.file, "title": r.title, "tags": r.tags, "placed": b.placements.contains_key(&r.file),
        })).collect::<Vec<_>>(),
    })
}

fn board_num(op: &Value, k: &str) -> Option<f32> {
    op.get(k).and_then(Value::as_f64).map(|v| v as f32).filter(|v| v.is_finite())
}

fn board_str<'a>(op: &'a Value, k: &str) -> Option<&'a str> {
    op.get(k).and_then(Value::as_str)
}

/// `#RRGGBB`, or a name for one of the board's own colours.
fn board_color(op: &Value, k: &str) -> Result<Option<String>, String> {
    let Some(raw) = board_str(op, k).map(str::trim) else {
        return Ok(None);
    };
    let named = match raw.to_ascii_lowercase().as_str() {
        "yellow" | "orange" => Some("#FFB84D"),
        "green" => Some("#34E89E"),
        "blue" => Some("#2E90FF"),
        "red" => Some("#FF6B6B"),
        "dark" | "black" => Some("#252A36"),
        "purple" | "violet" => Some("#B38CFF"),
        "white" => Some("#F4F5F7"),
        _ => None,
    };
    if let Some(n) = named {
        return Ok(Some(n.into()));
    }
    if parse_hex(raw).is_none() {
        return Err(format!("'{k}' must be #RRGGBB or a colour name, got '{raw}'"));
    }
    Ok(Some(raw.to_owned()))
}

/// A free spot of `w × h` beside what the board already holds.
fn board_slot(b: &crate::moodboard::Board, op: &Value, w: f32, h: f32) -> [f32; 2] {
    if let (Some(x), Some(y)) = (board_num(op, "x"), board_num(op, "y")) {
        return [x, y];
    }
    let all: Vec<String> = b.placements.keys().cloned().collect();
    let anchor = b.bounds(&all).map_or([0., 0.], |r| [r.x, r.y]);
    b.free_slot(anchor, w, h, 4, &[])
}

fn board_points(op: &Value) -> Result<Vec<[f32; 2]>, String> {
    let arr = op.get("points").and_then(Value::as_array).ok_or("needs 'points': [[x, y], ...]")?;
    arr.iter()
        .map(|p| {
            let xy = match p {
                Value::Array(a) if a.len() == 2 => (a[0].as_f64(), a[1].as_f64()),
                Value::Object(_) => (p.get("x").and_then(Value::as_f64), p.get("y").and_then(Value::as_f64)),
                _ => (None, None),
            };
            match xy {
                (Some(x), Some(y)) => Ok([x as f32, y as f32]),
                _ => Err("each point is [x, y] or {x, y}".to_string()),
            }
        })
        .collect()
}

/// One `atomic_board` write action on the in-memory board (and reference list).
/// A board picture stored in `references/`, with its height over width.
type PinnedImage = (crate::references::Reference, Option<f32>);

fn pin_board_image(root: &Path, saved: bool, op: &Value) -> Result<PinnedImage, String> {
    let path = board_str(op, "path").ok_or("needs 'path' to a local PNG, JPEG, WebP or GIF")?;
    let safe_path = resolve_mcp_input_file(Some(root), path, 16 * 1024 * 1024)?;
    if !saved {
        return Err("add_image needs a saved project (atomic.json)".into());
    }
    let photo = crate::references::pin(root, &safe_path)?;
    let aspect = image::image_dimensions(&safe_path)
        .ok()
        .filter(|(w, h)| *w > 0 && *h > 0)
        .map(|(w, h)| h as f32 / w as f32);
    Ok((photo, aspect))
}

fn board_op(
    board: &mut crate::moodboard::Board,
    project: &mut Option<(Scene, Document)>,
    refs_changed: &mut bool,
    act: &str,
    op: &Value,
    pinned: Option<PinnedImage>,
) -> Result<Value, String> {
    use crate::moodboard::{ItemKind, SECTION_TINTS, STICKY_COLORS, STROKE_COLORS};
    let need_id = || board_str(op, "id").map(str::trim).filter(|s| !s.is_empty()).ok_or("needs 'id'");
    match act {
        "add_sticky" => {
            let (w, h) = (board_num(op, "w").unwrap_or(200.), board_num(op, "h").unwrap_or(200.));
            let [x, y] = board_slot(board, op, w, h);
            let color = board_color(op, "color")?.unwrap_or_else(|| STICKY_COLORS[0].into());
            let id = board.add_sticky(x, y, &color);
            board.resize(&id, w, h);
            board.set_text(&id, board_str(op, "text").unwrap_or(""));
            Ok(json!({ "id": id, "kind": "sticky" }))
        }
        "add_section" => {
            let (w, h) = (board_num(op, "w").unwrap_or(640.), board_num(op, "h").unwrap_or(420.));
            let [x, y] = board_slot(board, op, w, h);
            let id = board.add_section(x, y, w, h);
            if let Some(t) = board_str(op, "title") {
                board.set_text(&id, t);
            }
            let n = board.sections.len();
            let tint = board_color(op, "tint")?.unwrap_or_else(|| SECTION_TINTS[(n - 1) % SECTION_TINTS.len()].into());
            board.set_color(&id, &tint);
            Ok(json!({ "id": id, "kind": "section" }))
        }
        "add_image" => {
            let (photo, aspect) = pinned.ok_or("needs 'path' to a local PNG, JPEG, WebP or GIF")?;
            let (scene, _) = project.as_mut().ok_or("add_image needs a saved project (atomic.json)")?;
            let file = photo.file.clone();
            let imported = !scene.media_refs.iter().any(|r| r.file == file);
            if imported {
                let mut photo = photo;
                if let Some(t) = board_str(op, "title") {
                    photo.title = t.chars().take(88).collect();
                }
                scene.media_refs.push(photo);
                crate::references::validate(&scene.media_refs)?;
                *refs_changed = true;
            }
            let placed = !board.placements.contains_key(&file);
            if placed {
                board.place_missing(std::slice::from_ref(&file), None, |_| aspect);
                if let (Some(w), Some(a)) = (board_num(op, "w"), aspect) {
                    board.resize(&file, w, w * a);
                } else if let Some(w) = board_num(op, "w") {
                    let h = board.rect(&file).map_or(w * 0.75, |r| r.h);
                    board.resize(&file, w, board_num(op, "h").unwrap_or(h));
                }
                if let (Some(x), Some(y)) = (board_num(op, "x"), board_num(op, "y"))
                    && let Some(r) = board.rect(&file)
                {
                    board.shift(std::slice::from_ref(&file), x - r.x, y - r.y);
                }
            }
            let r = board.rect(&file).unwrap_or_default();
            Ok(json!({ "id": file, "kind": "image", "imported": imported, "placed": placed, "x": r.x, "y": r.y, "w": r.w, "h": r.h }))
        }
        "connect" => {
            let from = board_str(op, "from").ok_or("needs 'from'")?;
            let to = board_str(op, "to").ok_or("needs 'to'")?;
            let id = board
                .connect(from, to)
                .ok_or_else(|| format!("'from' and 'to' must be two existing items that are not strokes ({from} → {to})"))?;
            if let Some(l) = board_str(op, "label") {
                board.set_label(&id, l);
            }
            Ok(json!({ "id": id, "kind": "connector" }))
        }
        "add_stroke" => {
            let points = board_points(op)?;
            let color = board_color(op, "color")?.unwrap_or_else(|| STROKE_COLORS[0].into());
            let width = board_num(op, "width").unwrap_or(5.);
            let opacity = board_num(op, "opacity").unwrap_or(1.);
            let id = board.add_stroke(&points, &color, width, opacity).ok_or(
                "a stroke needs at least 2 points 2.5 apart, and a board holds at most 512 strokes",
            )?;
            let n = board.strokes.last().map_or(0, |s| s.points.len());
            Ok(json!({ "id": id, "kind": "stroke", "points": n }))
        }
        "update" => {
            let id = need_id()?;
            let mut changed = Vec::new();
            if board.connectors.iter().any(|c| c.id == id) {
                if let Some(l) = board_str(op, "label").or_else(|| board_str(op, "text")) {
                    board.set_label(id, l);
                    changed.push("label");
                }
            } else {
                let kind = board.kind(id).ok_or_else(|| format!("no item or connector '{id}'"))?;
                if let (Some(r), true) = (board.rect(id), board_num(op, "x").is_some() || board_num(op, "y").is_some()) {
                    let (x, y) = (board_num(op, "x").unwrap_or(r.x), board_num(op, "y").unwrap_or(r.y));
                    board.move_by(id, x - r.x, y - r.y);
                    changed.push("position");
                }
                if board_num(op, "w").is_some() || board_num(op, "h").is_some() {
                    if kind == ItemKind::Stroke {
                        return Err("strokes move but don't resize".into());
                    }
                    let r = board.rect(id).unwrap_or_default();
                    board.resize(id, board_num(op, "w").unwrap_or(r.w), board_num(op, "h").unwrap_or(r.h));
                    changed.push("size");
                }
                let text = match kind {
                    ItemKind::Sticky => board_str(op, "text"),
                    ItemKind::Section => board_str(op, "title").or_else(|| board_str(op, "text")),
                    _ => None,
                };
                if let Some(t) = text {
                    board.set_text(id, t);
                    changed.push("text");
                }
                if let Some(col) = board_color(op, "color")?.or(board_color(op, "tint")?) {
                    if kind == ItemKind::Image {
                        return Err("images have no colour".into());
                    }
                    board.set_color(id, &col);
                    changed.push("color");
                }
            }
            if changed.is_empty() {
                return Err(format!("nothing to change on '{id}' (pass x, y, w, h, text, title, color, tint or label)"));
            }
            Ok(json!({ "id": id, "changed": changed }))
        }
        "delete" => {
            let id = need_id()?;
            if board.disconnect(id) {
                return Ok(json!({ "id": id, "deleted": "connector" }));
            }
            let kind = board.kind(id);
            let mut dropped_ref = false;
            if let Some((scene, _)) = project.as_mut() {
                let before = scene.media_refs.len();
                scene.media_refs.retain(|r| r.file != id);
                dropped_ref = before != scene.media_refs.len();
                *refs_changed |= dropped_ref;
            }
            if !board.remove(id) && !dropped_ref {
                return Err(format!("no item or connector '{id}'"));
            }
            let kind = match kind {
                Some(ItemKind::Sticky) => "sticky",
                Some(ItemKind::Section) => "section",
                Some(ItemKind::Stroke) => "stroke",
                _ => "image",
            };
            Ok(json!({ "id": id, "deleted": kind }))
        }
        "inspect" | "batch" => Err(format!("'{act}' can't run inside a batch")),
        "" => Err("each op needs an 'action'".into()),
        other => Err(format!(
            "unknown action '{other}' (inspect, add_sticky, add_section, add_image, connect, add_stroke, update, delete, batch)"
        )),
    }
}

pub(crate) fn load_project(file: &Path) -> Result<(Scene, Document), String> {
    if crate::encoding::is_unc_or_device_path(file) {
        return Err(format!("UNC or device project path rejected: {}", file.display()));
    }
    let raw_bytes = crate::encoding::read_file_bounded(file, MAX_PROJECT_JSON_BYTES)
        .map_err(|e| format!("Failed reading {}: {e}", file.display()))?;
    let raw = String::from_utf8(raw_bytes)
        .map_err(|e| format!("Project file {} is not valid UTF-8: {e}", file.display()))?;
    let mut scene: Scene = serde_json::from_str(&raw).map_err(|e| format!("Invalid atomic.json: {e}"))?;
    scene.root = crate::pages::project_root_for(file).or_else(|| file.parent().map(Path::to_path_buf));
    if let Some(root) = scene.root.as_deref() {
        crate::lettering::register_project_fonts(root);
    }
    scene.repair_frame_links();
    scene.validate()?;
    let style_path = scene
        .root
        .as_ref()
        .map(|r| r.join("style.json"))
        .unwrap_or_else(|| file.with_file_name("style.json"));
    let doc = if style_path.is_file() {
        Document::open(&style_path).map_err(|e| e.to_string())?
    } else {
        Document::new(&style_path, crate::pack::editorial_warm())
    };
    Ok((scene, doc))
}

fn arg_thread_id(args: &Value) -> Option<&str> {
    args.get("threadId")
        .or_else(|| args.get("thread_id"))
        .or_else(|| {
            args.get("provenance")
                .and_then(|p| p.get("threadId").or_else(|| p.get("thread_id")))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Computes a deterministic SHA-256 hex digest covering BOTH the target page file and the
/// shared project `style.json` so compare-and-swap guards detect concurrent writes to either.
pub(crate) fn compute_state_hash(file: &Path, root: &Path) -> String {
    state_hash_bytes(
        &fs::read(file).unwrap_or_default(),
        &fs::read(root.join("style.json")).unwrap_or_default(),
    )
}

pub(crate) fn state_hash_bytes(page: &[u8], style: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"page\0");
    hasher.update((page.len() as u64).to_le_bytes());
    hasher.update(page);
    hasher.update(b"\0style\0");
    hasher.update((style.len() as u64).to_le_bytes());
    hasher.update(style);
    let digest = hasher.finalize();
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(digest.len() * 2);
    for b in digest {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn parse_expected_state_hash(args: &Value) -> Option<String> {
    args.get("expectedStateHash")
        .or_else(|| args.get("expected_state_hash"))
        .or_else(|| args.get("ifMatch"))
        .or_else(|| args.get("if_match"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_strict_flag(args: &Value, default_strict: bool) -> bool {
    if let Some(s) = args.get("strict").and_then(Value::as_bool) {
        return s;
    }
    if args
        .get("draft")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        return false;
    }
    default_strict
}

/// Distinguishes local saved state from external handoff readiness. Deterministic lint,
/// offline voice checks, and optional Decision visualCheck never certify external handoff by
/// themselves: project-specific references, brand rules, and independent screenshot + copy audit
/// remain required.
fn build_handoff_status(
    saved: bool,
    lint_ok: bool,
    is_branch_proposal: bool,
    is_draft: bool,
    voice: Option<&voice::VoiceCheckReport>,
) -> Value {
    let voice_status = voice.map(voice::VoiceCheckReport::status_str).unwrap_or("not_run");
    let voice_verified = voice.is_some_and(|v| v.verified);
    let voice_version = voice.and_then(|v| v.policy_version.clone());
    let voice_unverified_note = match voice.map(|v| v.status) {
        Some(voice::VoiceCheckStatus::Unavailable) => {
            " Trusted local voice CLI was unavailable; external voice policy is NOT verified."
        }
        Some(voice::VoiceCheckStatus::Malformed) => {
            " Trusted local voice CLI returned malformed output; external voice policy is NOT verified."
        }
        Some(voice::VoiceCheckStatus::TimedOut) => {
            " Trusted local voice CLI timed out; external voice policy is NOT verified."
        }
        Some(voice::VoiceCheckStatus::Partial) => {
            " Extracted copy exceeded input cap and was truncated; external voice policy is NOT verified."
        }
        Some(voice::VoiceCheckStatus::PolicyFailure) => {
            " Voice policy failed; rewrite flagged copy before delivery."
        }
        _ => "",
    };
    let base_note = if !saved {
        "Not saved locally (dryRun or blocked). Fix blocking lint/voice issues before saving; external handoff also requires project-specific references, brand rules, and independent screenshot + copy audit."
    } else if is_draft {
        "Saved as an UNVERIFIED DRAFT (strict gate bypassed). Not ready for main acceptance or external handoff; fix all lint/voice issues and run full verification before delivery."
    } else if is_branch_proposal {
        "Saved to branch proposal only (main unchanged). Branch acceptance enforces strict lint and voice checks (cannot be skipped via draft/strict:false); project-specific references, brand rules, and independent screenshot + copy audit are still required before external handoff."
    } else {
        "Saved locally, NOT ready for external handoff by itself. Saving, passing lint/voice checks, or a model liking a render never replaces project-specific reference + brand rule checks and an independent screenshot + copy audit."
    };
    let voice_configured = voice.is_some_and(voice::VoiceCheckReport::is_configured);
    let base_note = if voice_configured {
        base_note.to_owned()
    } else {
        base_note.replace("lint/voice", "lint").replace("lint and voice", "lint")
    };
    let mut out = json!({
        "saved": saved,
        "draft": is_draft,
        "readyForExternalHandoff": false,
        "deterministicLintPassed": lint_ok,
        "requiresProjectRefsAndTokensCheck": true,
        "requiresIndependentVisualReview": true,
        "requiresIndependentCopyReview": true,
        "note": format!("{base_note}{voice_unverified_note}"),
    });
    if voice_configured {
        out["voiceCheckStatus"] = json!(voice_status);
        out["voicePolicyVerified"] = json!(voice_verified);
    }
    if let Some(ver) = voice_version {
        out["voicePolicyVersion"] = json!(ver);
    }
    out
}

/// Bounded lock acquisition around read-modify-commit for concurrent headless MCP writers.
/// Never nested: callers pass `&SaveLock` into `commit_project_meta_locked`.
fn acquire_mcp_save_lock(root: &Path) -> Result<crate::pack::SaveLock, String> {
    let history_dir = root.join(".atomic-history");
    let busy = "Another Atomic process is saving this project (CONCURRENT_EDIT_CONFLICT). Re-inspect and retry shortly.";
    wait_for_lock(busy, || crate::pack::SaveLock::acquire(&history_dir, busy))
}

/// The same for a branch: held from reading it to writing it.
fn acquire_mcp_branch_lock(root: &Path) -> Result<crate::pack::SaveLock, String> {
    wait_for_lock(crate::branches::BUSY, || crate::branches::lock(root))
}

fn wait_for_lock(
    busy: &str,
    acquire: impl Fn() -> Result<crate::pack::SaveLock, String>,
) -> Result<crate::pack::SaveLock, String> {
    for attempt in 0..35u32 {
        match acquire() {
            Ok(lock) => return Ok(lock),
            Err(err) if attempt < 34 && err == busy => {
                let wait_ms = (20 + (attempt as u64) * 10).min(100);
                std::thread::sleep(std::time::Duration::from_millis(wait_ms));
            }
            Err(err) => return Err(err),
        }
    }
    Err(busy.to_owned())
}

pub(crate) fn commit_project(file: &Path, scene: &Scene, pack: &StylePack, kind: &str) -> Result<String, String> {
    commit_project_meta(file, scene, pack, kind, None, None, 0, None, None)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn commit_project_meta(
    file: &Path,
    scene: &Scene,
    pack: &StylePack,
    kind: &str,
    provider: Option<&str>,
    summary: Option<&str>,
    changed_count: usize,
    thread_id: Option<&str>,
    before: Option<&Scene>,
) -> Result<String, String> {
    let root = crate::pages::project_root_for(file)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "Project path must have a parent directory".to_string())?;
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let lock = acquire_mcp_save_lock(&root)?;
    commit_project_meta_locked(
        file,
        scene,
        pack,
        kind,
        provider,
        summary,
        changed_count,
        thread_id,
        before,
        &lock,
        None,
    )
    .map(|(name, _)| name)
}

#[allow(clippy::too_many_arguments)]
fn commit_project_meta_locked(
    file: &Path,
    scene: &Scene,
    pack: &StylePack,
    kind: &str,
    provider: Option<&str>,
    summary: Option<&str>,
    changed_count: usize,
    thread_id: Option<&str>,
    before: Option<&Scene>,
    _lock: &crate::pack::SaveLock,
    expected_state_hash: Option<&str>,
) -> Result<(String, String), String> {
    // Repair dangling/non-frame links before refusing the commit; cycles still fail.
    let repaired;
    let scene = match scene.validate() {
        Err(e) if e.starts_with("Broken frame relationship") => {
            let mut fixed = scene.clone();
            fixed.repair_frame_links();
            fixed.validate()?;
            repaired = fixed;
            &repaired
        }
        Err(e) => return Err(e),
        Ok(()) => scene,
    };
    let root = crate::pages::project_root_for(file)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "Project path must have a parent directory".to_string())?;
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    if let Some(parent) = file.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let history_dir = root.join(".atomic-history");
    fs::create_dir_all(&history_dir).map_err(|e| e.to_string())?;

    if let Some(expected) = expected_state_hash {
        let current = compute_state_hash(file, &root);
        if current != expected {
            return Err(format!(
                "CONFLICT: page or shared style.json changed on disk before commit (expected {expected}, found {current}). Re-inspect and retry."
            ));
        }
    }

    let style_path = root.join("style.json");
    let prev_style = fs::read(&style_path).ok();
    let art_bytes = serde_json::to_vec_pretty(scene).map_err(|e| e.to_string())?;
    let doc = Document::new(&style_path, pack.clone());
    let style_bytes = doc.file_text().into_bytes();

    // Save pre-commit checkpoint inside .atomic-history compatible with Atomic Versions,
    // reusing `art_bytes` to avoid serializing `scene` twice.
    let ckpt_path = crate::history::new_path(file, kind);
    let ckpt_name = ckpt_path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let pack_json = serde_json::to_vec_pretty(pack).map_err(|e| e.to_string())?;
    let mut rev_bytes = Vec::with_capacity(art_bytes.len() + pack_json.len() + 32);
    rev_bytes.extend_from_slice(b"{\"scene\":");
    rev_bytes.extend_from_slice(&art_bytes);
    rev_bytes.extend_from_slice(b",\"style\":");
    rev_bytes.extend_from_slice(&pack_json);
    rev_bytes.push(b'}');
    crate::pack::atomic_write_fast(&ckpt_path, &rev_bytes).map_err(|e| e.to_string())?;

    // Step journal: saved, non-ephemeral project folders (or commits carrying an
    // explicit threadId), so benchmark and scratch runs stay fast.
    let record_journal =
        thread_id.is_some() || !crate::recent::is_benchmark_or_scratch_path(file);
    let journal_before_owned = if record_journal && before.is_none() {
        fs::read(file)
            .ok()
            .and_then(|raw| serde_json::from_slice::<Scene>(&raw).ok())
    } else {
        None
    };

    scene.write_materials(&root)?;
    atomic_write(&style_path, &style_bytes).map_err(|e| e.to_string())?;
    if let Err(err) = atomic_write(file, &art_bytes) {
        let _ = if let Some(old) = prev_style {
            atomic_write(&style_path, &old)
        } else {
            fs::remove_file(&style_path)
        };
        return Err(format!("Atomic write failed (rolled back style.json): {err}"));
    }
    crate::history::prune(file);
    if file == root.join("atomic.json") {
        let _ = crate::article::refresh(&root, scene, pack);
    }
    if record_journal {
        let (page_id, _) = resolve_page_info(file);
        let _ = crate::journal::record_commit(
            &root,
            before.or(journal_before_owned.as_ref()),
            scene,
            pack,
            provider.unwrap_or(""),
            kind,
            &page_id,
            summary.unwrap_or(""),
            &ckpt_name,
            thread_id,
        );
    }
    if let Some(prov) = provider {
        let (page_id, page_name) = resolve_page_info(file);
        let summary_text = summary.unwrap_or("").to_owned();
        let act = crate::recent::ProjectActivity {
            provider: prov.to_owned(),
            page_id: page_id.clone(),
            page_name,
            summary: summary_text.clone(),
            changed_count,
            updated_at_ms: crate::encoding::now_ms(),
            acknowledged: false,
        };
        crate::recent::write_project_activity(&root, &act);
        #[cfg(not(test))]
        {
            crate::recent::save_thumbnail_async(scene.clone(), pack.clone());
            crate::recent::record_agent_build(
                &root,
                &scene.project_id,
                Some(&page_id),
                prov,
                &summary_text,
            );
            crate::vault::push_project_async(root.clone(), Some(prov.to_owned()));
        }
    } else {
        #[cfg(not(test))]
        {
            crate::recent::save_thumbnail_async(scene.clone(), pack.clone());
            crate::recent::record_recent_with_id(&root.join("atomic.json"), Some(&scene.project_id));
            crate::vault::push_project_async(root.clone(), None);
        }
    }
    Ok((ckpt_name, state_hash_bytes(&art_bytes, &style_bytes)))
}

/// `includePngBase64` (default true): false keeps the inline base64 PNG out of the reply, e.g.
/// when `outPath` already writes the image.
fn include_png_base64(args: &Value) -> bool {
    args.get("includePngBase64")
        .or_else(|| args.get("include_png_base64"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReturnPngMode {
    Always,
    Never,
    OnFail,
}

fn parse_return_png_mode(args: &Value) -> ReturnPngMode {
    match args.get("returnPng").or_else(|| args.get("return_png")) {
        Some(Value::Bool(false)) => ReturnPngMode::Never,
        Some(Value::String(s)) if s.eq_ignore_ascii_case("on_fail") || s.eq_ignore_ascii_case("onfail") => {
            ReturnPngMode::OnFail
        }
        Some(Value::String(s)) if s.eq_ignore_ascii_case("never") || s.eq_ignore_ascii_case("false") => {
            ReturnPngMode::Never
        }
        _ => ReturnPngMode::Always,
    }
}

/// Reports `create_page` ops: `plannedPages` on dryRun (nothing written), `createdPages` on commit.
fn attach_staged_pages(
    payload: &mut Value,
    dry_run: bool,
    ctx: &OpsCtx,
    created: &[crate::pages::PageMeta],
) {
    if ctx.staged_pages.is_empty() {
        return;
    }
    if dry_run {
        payload["plannedPages"] = json!(ctx
            .staged_pages
            .iter()
            .map(|(name, kind)| json!({ "name": name, "kind": kind }))
            .collect::<Vec<_>>());
    } else {
        payload["createdPages"] = json!(created);
    }
}

fn render_out_path_arg(args: &Value) -> Option<&str> {
    args.get("outPath")
        .or_else(|| args.get("out_path"))
        .or_else(|| args.get("outputPath"))
        .or_else(|| args.get("output_path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn write_optional_png(root: &Path, args: &Value, bytes: &[u8]) -> Result<Option<String>, String> {
    let Some(p) = optional_png_path(root, args)? else {
        return Ok(None);
    };
    if let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    atomic_write(&p, bytes).map_err(|e| e.to_string())?;
    Ok(Some(p.display().to_string()))
}

fn write_optional_text(root: &Path, args: &Value, text: &str, extensions: &[&str]) -> Result<Option<String>, String> {
    let Some(path_str) = render_out_path_arg(args) else {
        return Ok(None);
    };
    let p = resolve_export_path(root, path_str, extensions)?;
    if let Some(parent) = p.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    atomic_write(&p, text.as_bytes()).map_err(|e| e.to_string())?;
    Ok(Some(p.display().to_string()))
}

fn parse_lint_options(args: &Value, pack: &StylePack) -> LintOptions {
    let base = lint::slate_lint_options(pack, None, false);
    LintOptions {
        safe_margin_px: args
            .get("safeMarginPx")
            .or_else(|| args.get("safe_margin_px"))
            .and_then(Value::as_f64)
            .or(base.safe_margin_px),
        aspect: args
            .get("aspect")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or(base.aspect),
        skip_drafts: args
            .get("skipDrafts")
            .or_else(|| args.get("skip_drafts"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
        check_deck: args
            .get("checkDeck")
            .or_else(|| args.get("check_deck"))
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn resolve_target(scene: &Scene, refs: &HashMap<String, Id>, token: &str) -> Result<Id, String> {
    if let Some(&id) = refs.get(token)
        && scene.nodes.contains_key(id)
    {
        return Ok(id);
    }
    if let Some(&id) = scene.order.iter().find(|&&id| node_id_str(id) == token) {
        return Ok(id);
    }
    if let Some(id) = scene.find_by_uid(token) {
        return Ok(id);
    }
    let matches: Vec<Id> = scene
        .order
        .iter()
        .copied()
        .filter(|&id| scene.nodes[id].label() == token)
        .collect();
    match matches.as_slice() {
        [only] => Ok(*only),
        [] => Err(format!("Node not found: '{token}'")),
        _ => Err(format!(
            "Ambiguous label '{token}' ({} nodes match); pass its nodeId (e.g. {})",
            matches.len(),
            node_id_str(matches[0])
        )),
    }
}

/// Text of nodes the deterministic lint flagged as `prompt_leak`, `voice_tell` or `eyebrow_slop`.
fn borderline_lint_strings(scene: &Scene, report: &lint::Report) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for f in &report.findings {
        if !matches!(f.code, "prompt_leak" | "voice_tell" | "eyebrow_slop") {
            continue;
        }
        let Some(text) = f
            .primary
            .and_then(|id| scene.nodes.get(id))
            .and_then(|n| n.text.as_ref())
            .map(|t| t.content.trim().to_owned())
        else {
            continue;
        };
        if !text.is_empty() && !out.contains(&text) {
            out.push(text);
        }
    }
    out
}

fn maybe_subset(scene: &Scene, select: Option<&Value>) -> Result<Option<Scene>, String> {
    Ok(selected_ids(scene, select)?.map(|ids| scene.subset(&ids)))
}

fn selected_ids(scene: &Scene, select: Option<&Value>) -> Result<Option<Vec<Id>>, String> {
    let Some(val) = select else {
        return Ok(None);
    };
    let empty = HashMap::new();
    let tokens: Vec<&str> = match val {
        Value::Null => return Ok(None),
        Value::String(s) if !s.trim().is_empty() => vec![s.as_str()],
        Value::Array(arr) => arr
            .iter()
            .filter_map(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .collect(),
        _ => return Ok(None),
    };
    if tokens.is_empty() {
        return Ok(None);
    }
    let mut ids = Vec::with_capacity(tokens.len());
    for t in tokens {
        ids.push(resolve_target(scene, &empty, t)?);
    }
    Ok(Some(ids))
}

fn rect_svg(w: f64, h: f64) -> Result<String, String> {
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
        return Err("Width and height must be positive finite numbers".into());
    }
    Ok(format!("M0 0H{w}V{h}H0Z"))
}

fn parse_finish(name: &str) -> Result<Finish, String> {
    Finish::parse(name).ok_or_else(|| {
        format!(
            "Unknown shader '{name}' (valid shaders include: flat, grain-gradient, perlin-noise, simplex-noise, paper-texture, static-radial-gradient, mesh-gradient, risograph, stipple, halftone-dots, bayer-dither, crt-scanlines, chromatic-glass, alloy, prism, flare, ember)"
        )
    })
}

fn apply_shader_params_json(node: &mut Node, raw_op: &Value) -> Result<(), String> {
    if let Some(wgsl_val) = raw_op.get("wgsl") {
        if wgsl_val.is_null() {
            node.material = None;
        } else if let Some(src) = wgsl_val.as_str() {
            let mat = crate::material::Material::new(src)?;
            node.material = Some(mat);
            node.finish = Finish::Flat;
        } else {
            return Err("'wgsl' must be a WGSL source string or null".into());
        }
    }
    if let Some(sp_val) = raw_op.get("shaderParams").or_else(|| raw_op.get("shader_params")) {
        if sp_val.is_null() {
            node.shader_params = crate::scene::ShaderParams::default();
        } else if let Some(obj) = sp_val.as_object() {
            if let Some(v) = obj.get("scale").and_then(Value::as_f64) {
                node.shader_params.scale = (v as f32).clamp(0.25, 4.0);
            }
            if let Some(v) = obj.get("contrast").and_then(Value::as_f64) {
                node.shader_params.contrast = (v as f32).clamp(0.25, 2.5);
            }
            if let Some(v) = obj.get("intensity").and_then(Value::as_f64) {
                node.shader_params.intensity = (v as f32).clamp(0.0, 1.0);
            }
            if let Some(v) = obj
                .get("angleDeg")
                .or_else(|| obj.get("angle_deg"))
                .and_then(Value::as_f64)
            {
                node.shader_params.angle_deg = (v as f32).clamp(-3600.0, 3600.0);
            }
            if let Some(v) = obj.get("grain").and_then(Value::as_f64) {
                node.shader_params.grain = (v as f32).clamp(0.0, 1.0);
            }
            if let Some(v) = obj.get("speed").and_then(Value::as_f64) {
                node.shader_params.speed = (v as f32).clamp(0.0, 3.0);
            }
            if let Some(t) = obj.get("tint") {
                node.shader_params.tint = if t.is_null() {
                    None
                } else {
                    t.as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                };
            }
            if let Some(m) = obj.get("mask").and_then(Value::as_str) {
                node.shader_params.mask = crate::scene::ShaderMask::parse(m)
                    .ok_or_else(|| format!("Unknown shader mask '{m}'"))?;
            }
            if let Some(v) = obj
                .get("maskThreshold")
                .or_else(|| obj.get("mask_threshold"))
                .and_then(Value::as_f64)
            {
                node.shader_params.mask_threshold = (v as f32).clamp(0.05, 0.95);
            }
            if let Some(v) = obj
                .get("maskSoftness")
                .or_else(|| obj.get("mask_softness"))
                .and_then(Value::as_f64)
            {
                node.shader_params.mask_softness = (v as f32).clamp(0.02, 0.5);
            }
            if let Some(b) = obj.get("blend").and_then(Value::as_str) {
                node.shader_params.blend = crate::scene::ShaderBlend::parse(b)
                    .ok_or_else(|| format!("Unknown shader blend '{b}'"))?;
            }
            if let Some(v) = obj.get("phase") {
                let ph = v.as_f64().ok_or("shaderParams.phase must be a number")?;
                if !ph.is_finite() {
                    return Err("shaderParams.phase must be finite".into());
                }
                node.shader_params.phase = (ph as f32).clamp(-1000.0, 1000.0);
            }
        } else {
            return Err("'shaderParams' must be an object or null".into());
        }
        node.sync_shader_to_fills();
    }
    Ok(())
}

fn parse_flow_number(v: Option<&Value>, pack: &StylePack, default: f64) -> Result<f64, String> {
    let Some(val) = v else {
        return Ok(default);
    };
    if let Some(n) = val.as_f64() {
        return Ok(n);
    }
    if let Some(s) = val.as_str() {
        if let Some(resolved) = pack.layout.spacing(s) {
            return Ok(resolved);
        }
        return Err(format!("Unknown spacing token '{s}' in flow"));
    }
    Ok(default)
}

fn parse_flow(v: &Value, pack: &StylePack) -> Result<Option<Flow>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let obj = v.as_object().ok_or("flow must be an object or null")?;
    let axis = match obj
        .get("axis")
        .or_else(|| obj.get("direction"))
        .and_then(Value::as_str)
        .unwrap_or("vertical")
    {
        "horizontal" | "row" => Axis::Horizontal,
        "vertical" | "column" => Axis::Vertical,
        other => return Err(format!("Unknown flow axis '{other}' (use horizontal/row or vertical/column)")),
    };
    let align = match obj.get("align").and_then(Value::as_str).unwrap_or("start") {
        "start" => Cross::Start,
        "center" => Cross::Center,
        "end" => Cross::End,
        "stretch" => Cross::Stretch,
        other => return Err(format!("Unknown flow align '{other}' (use start, center, end, or stretch)")),
    };
    let gap = parse_flow_number(obj.get("gap"), pack, 16.0)?;
    let padding = parse_flow_number(obj.get("padding"), pack, 24.0)?;
    let hug = obj.get("hug").and_then(Value::as_bool).unwrap_or(false);
    let justify = match obj.get("justify").and_then(Value::as_str).unwrap_or("start") {
        "start" => crate::arrangement::Justify::Start,
        "center" => crate::arrangement::Justify::Center,
        "end" => crate::arrangement::Justify::End,
        "space_between" | "space-between" | "between" => crate::arrangement::Justify::SpaceBetween,
        other => return Err(format!("Unknown flow justify '{other}' (use start, center, end, or space_between)")),
    };
    let wrap = obj.get("wrap").and_then(Value::as_bool).unwrap_or(false);
    let padding_sides = match obj.get("paddingSides").or_else(|| obj.get("padding_sides")) {
        Some(Value::Array(arr)) if arr.len() == 4 => {
            let mut sides = [0.0; 4];
            for (i, v) in arr.iter().enumerate() {
                sides[i] = v.as_f64().ok_or("paddingSides must contain 4 numbers")?;
            }
            Some(sides)
        }
        Some(Value::Null) | None => None,
        _ => return Err("paddingSides must be an array of 4 numbers [top, right, bottom, left]".into()),
    };
    Ok(Some(Flow {
        axis,
        gap,
        padding,
        align,
        hug,
        justify,
        wrap,
        padding_sides,
    }))
}

fn apply_appearance_props(node: &mut Node, raw_op: &Value) -> Result<(), String> {
    node.ensure_uid();
    if let Some(v) = raw_op
        .get("cornerRadius")
        .or_else(|| raw_op.get("corner_radius"))
        .or_else(|| raw_op.get("radius"))
    {
        if v.is_null() {
            node.set_corner_radius(0.0);
        } else {
            let r = v.as_f64().ok_or("cornerRadius must be a number or null")?;
            if !r.is_finite() || r < 0.0 {
                return Err("cornerRadius must be a non-negative finite number".into());
            }
            node.set_corner_radius(r);
        }
    }
    let op_stroke_w = raw_op
        .get("strokeWidth")
        .or_else(|| raw_op.get("stroke_width"))
        .and_then(Value::as_f64);
    if let Some(v) = raw_op.get("stroke") {
        if v.is_null() {
            node.stroke = None;
        } else if let Some(color_str) = v.as_str() {
            let width = op_stroke_w
                .or_else(|| node.stroke.as_ref().map(|s| s.width))
                .unwrap_or(1.5);
            if !width.is_finite() || !(0.0..=128.0).contains(&width) {
                return Err("strokeWidth must be between 0 and 128".into());
            }
            node.stroke = (width > 0.0 && !crate::scene::is_no_fill(color_str)).then_some(StrokeSpec {
                color: color_str.to_owned(),
                width,
            });
        } else {
            let obj = v.as_object().ok_or("stroke must be an object {color, width}, a color string, or null")?;
            let color = obj
                .get("color")
                .and_then(Value::as_str)
                .unwrap_or("border")
                .to_owned();
            let width = obj
                .get("width")
                .and_then(Value::as_f64)
                .or(op_stroke_w)
                .unwrap_or(1.5);
            if !width.is_finite() || !(0.0..=128.0).contains(&width) {
                return Err("stroke.width must be between 0 and 128".into());
            }
            node.stroke = (width > 0.0).then_some(StrokeSpec { color, width });
        }
    } else if let Some(width) = op_stroke_w {
        if !width.is_finite() || !(0.0..=128.0).contains(&width) {
            return Err("strokeWidth must be between 0 and 128".into());
        }
        if width <= 0.0 {
            node.stroke = None;
        } else if let Some(st) = node.stroke.as_mut() {
            st.width = width;
        }
    }
    if let Some(op) = raw_op.get("opacity").and_then(Value::as_f64) {
        if !op.is_finite() {
            return Err("opacity must be finite".into());
        }
        node.opacity = op.clamp(0.0, 1.0);
    }
    if let Some(v) = raw_op.get("shadow") {
        if v.is_null() {
            node.shadow = None;
        } else {
            let obj = v
                .as_object()
                .ok_or("shadow must be an object {x, y, blur, color, opacity} or null")?;
            let x = obj.get("x").and_then(Value::as_f64).unwrap_or(0.0);
            let y = obj.get("y").and_then(Value::as_f64).unwrap_or(8.0);
            let blur = obj.get("blur").and_then(Value::as_f64).unwrap_or(18.0);
            let spread = obj.get("spread").and_then(Value::as_f64).unwrap_or(0.0);
            let color = obj
                .get("color")
                .and_then(Value::as_str)
                .unwrap_or("#000000")
                .to_owned();
            let opacity = obj
                .get("opacity")
                .and_then(Value::as_f64)
                .unwrap_or(0.24)
                .clamp(0.0, 1.0);
            if !x.is_finite() || !y.is_finite() || !blur.is_finite() || blur < 0.0 || !spread.is_finite() {
                return Err("shadow metrics must be finite (blur >= 0)".into());
            }
            node.shadow = Some(ShadowSpec {
                x,
                y,
                blur,
                spread,
                color,
                opacity,
            });
        }
    }
    if let Some(rot) = raw_op
        .get("rotationDeg")
        .or_else(|| raw_op.get("rotation_deg"))
        .or_else(|| raw_op.get("rotation"))
        .and_then(Value::as_f64)
    {
        if !rot.is_finite() {
            return Err("rotationDeg must be finite".into());
        }
        node.rotation_deg = rot.rem_euclid(360.0);
    }
    if let Some(hidden) = raw_op.get("hidden").and_then(Value::as_bool) {
        node.hidden = hidden;
    }
    if let Some(locked) = raw_op.get("locked").and_then(Value::as_bool) {
        node.locked = locked;
    }
    if let Some(clip) = raw_op
        .get("clipContent")
        .or_else(|| raw_op.get("clip_content"))
        .and_then(Value::as_bool)
    {
        node.clip_content = clip;
    }
    if let Some(is_mask) = raw_op
        .get("isMask")
        .or_else(|| raw_op.get("is_mask"))
        .and_then(Value::as_bool)
    {
        node.is_mask = is_mask && !node.is_frame();
    }
    if let Some(fc) = raw_op
        .get("frameClass")
        .or_else(|| raw_op.get("frame_class"))
    {
        node.frame_class = if fc.is_null() {
            None
        } else {
            match fc.as_str() {
                Some("message") => Some(components::FrameClass::Message),
                Some("reading") => Some(components::FrameClass::Reading),
                _ => return Err("frameClass must be 'message', 'reading', or null".into()),
            }
        };
    }
    if let Some(draft) = raw_op.get("draft").and_then(Value::as_bool) {
        node.draft = draft;
    }
    if let Some(explore) = raw_op.get("explore").and_then(Value::as_bool) {
        node.explore = explore;
    }
    if let Some(section) = raw_op.get("section").and_then(Value::as_bool) {
        node.section = section;
    }
    if let Some(winner) = raw_op.get("winner").and_then(Value::as_bool) {
        node.winner = winner;
    }
    if let Some(grad_val) = raw_op.get("gradient") {
        if grad_val.is_null() {
            node.gradient = None;
        } else {
            let ramp: crate::ramp::Ramp = serde_json::from_value(grad_val.clone()).map_err(|e| {
                format!(
                    "Invalid 'gradient' ramp: {e}. Expected {{\"radial\": false, \"degrees\": 160, \"stops\": [{{\"offset\": 0, \"color\": \"#101218\"}}, {{\"offset\": 1, \"color\": \"#837AFF\"}}]}}"
                )
            })?;
            node.gradient = Some(ramp);
        }
    }
    if let Some(ts) = raw_op
        .get("trimStart")
        .or_else(|| raw_op.get("trim_start"))
        .and_then(Value::as_f64)
    {
        if !ts.is_finite() {
            return Err("trimStart must be finite".into());
        }
        node.trim_start = ts.clamp(0.0, 1.0);
    }
    if let Some(te) = raw_op
        .get("trimEnd")
        .or_else(|| raw_op.get("trim_end"))
        .and_then(Value::as_f64)
    {
        if !te.is_finite() {
            return Err("trimEnd must be finite".into());
        }
        node.trim_end = te.clamp(0.0, 1.0);
    }
    if let Some(pb) = raw_op
        .get("protoBind")
        .or_else(|| raw_op.get("proto_bind"))
    {
        if pb.is_null() {
            node.proto_bind = None;
        } else {
            let bind: crate::scene::ProtoBinding = serde_json::from_value(pb.clone())
                .map_err(|e| format!("Invalid 'protoBind': {e}"))?;
            node.proto_bind = (!bind.is_empty()).then_some(bind);
        }
    }
    if let Some(fills_val) = raw_op.get("fills") {
        let fills: Vec<crate::scene::FillLayer> = serde_json::from_value(fills_val.clone())
            .map_err(|e| format!("Invalid 'fills' stack: {e}"))?;
        node.fills = fills;
        node.sync_legacy_from_fills();
    }
    if let Some(strokes_val) = raw_op.get("strokes") {
        let strokes: Vec<crate::scene::StrokeLayer> = serde_json::from_value(strokes_val.clone())
            .map_err(|e| format!("Invalid 'strokes' stack: {e}"))?;
        node.strokes = strokes;
        node.sync_legacy_from_strokes();
    }
    if let Some(effects_val) = raw_op.get("effects") {
        let effects: Vec<crate::scene::EffectLayer> = serde_json::from_value(effects_val.clone())
            .map_err(|e| format!("Invalid 'effects' stack: {e}"))?;
        node.effects = effects;
        node.sync_legacy_from_effects();
    }
    if let Some(mesh_val) = raw_op.get("mesh") {
        node.set_mesh(parse_mesh_value(mesh_val)?);
    }
    if let Some(brk) = raw_op
        .get("declaredBreak")
        .or_else(|| raw_op.get("declared_break"))
    {
        node.declared_break = if brk.is_null() {
            None
        } else {
            let s = brk
                .as_str()
                .ok_or_else(|| "declaredBreak must be a string or null".to_string())?
                .trim();
            (!s.is_empty()).then(|| s.to_owned())
        };
    }
    Ok(())
}

/// `mesh`: `{ rows, cols, points: [{ x, y, color }] }`, `{ "preset": "liquid_glass" }`,
/// a bare preset name string, or `null` to remove.
fn parse_mesh_value(v: &Value) -> Result<Option<crate::mesh::MeshGradient>, String> {
    if v.is_null() {
        return Ok(None);
    }
    let parsed = if let Some(name) = v.as_str() {
        crate::mesh::MeshGradient::preset(name).ok_or_else(|| {
            format!(
                "Unknown mesh preset '{name}' (use {})",
                crate::mesh::PRESETS.join(", ")
            )
        })?
    } else {
        serde_json::from_value(v.clone()).map_err(|e| {
            format!(
                "Invalid 'mesh': {e}. Expected {{\"rows\": 2, \"cols\": 2, \"points\": [{{\"x\": 0, \"y\": 0, \"color\": \"accent\"}}, ...]}} or {{\"preset\": \"liquid_glass\"}}"
            )
        })?
    };
    Ok(Some(parsed))
}

fn stage_font_file(
    project_root: Option<&Path>,
    path_str: &str,
    family_override: Option<&str>,
    staged_fonts: &mut Vec<(String, Vec<u8>)>,
) -> Result<Vec<String>, String> {
    let src = resolve_mcp_input_file(project_root, path_str, 16 * 1024 * 1024)?;
    if Path::new(path_str.trim()).is_relative()
        && let Some(root) = project_root
    {
        let _ = crate::encoding::confine_existing_file(root, &src)?;
    }
    let bytes = crate::encoding::read_file_bounded(&src, 16 * 1024 * 1024)
        .map_err(|e| format!("Could not read font {path_str}: {e}"))?;
    let names = crate::lettering::register_font_bytes(family_override, bytes.clone())?;
    let fname = src
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.contains('/') && !n.contains('\\') && !n.contains(".."))
        .unwrap_or("custom-font.ttf");
    let rel = format!("fonts/{fname}");
    if !staged_fonts.iter().any(|(r, _)| r == &rel) {
        staged_fonts.push((rel, bytes));
    }
    Ok(names)
}

fn parse_text_overrides(
    raw_op: &Value,
    base: Option<TextOverrides>,
) -> Result<(Option<TextOverrides>, bool), String> {
    let mut ov = base.clone().unwrap_or_default();
    let mut changed = false;

    if let Some(v) = raw_op
        .get("fontSize")
        .or_else(|| raw_op.get("sizePx"))
        .or_else(|| raw_op.get("size_px"))
        .or_else(|| raw_op.get("font_size"))
    {
        if v.is_null() {
            ov.size_px = None;
        } else {
            let sz = v.as_f64().ok_or("fontSize/sizePx must be a number or null")?;
            if !sz.is_finite() || !(1.0..=2000.0).contains(&sz) {
                return Err("fontSize/sizePx must be between 1 and 2000".into());
            }
            ov.size_px = Some(sz as f32);
            ov.detached = true;
        }
        changed = true;
    }
    if let Some(v) = raw_op
        .get("fontWeight")
        .or_else(|| raw_op.get("weight"))
        .or_else(|| raw_op.get("font_weight"))
    {
        if v.is_null() {
            ov.weight = None;
        } else {
            let w = v.as_f64().ok_or("weight/fontWeight must be a number or null")?;
            if !w.is_finite() || !(100.0..=1000.0).contains(&w) {
                return Err("weight/fontWeight must be between 100 and 1000".into());
            }
            ov.weight = Some(w as f32);
            ov.detached = true;
        }
        changed = true;
    }
    if let Some(v) = raw_op
        .get("lineHeight")
        .or_else(|| raw_op.get("line_height"))
    {
        if v.is_null() {
            ov.line_height = None;
        } else {
            let lh = v.as_f64().ok_or("lineHeight must be a number or null")?;
            if !lh.is_finite() || !(0.5..=6.0).contains(&lh) {
                return Err("lineHeight must be a multiplier between 0.5 and 6.0".into());
            }
            ov.line_height = Some(lh as f32);
            ov.detached = true;
        }
        changed = true;
    }
    if let Some(v) = raw_op
        .get("letterSpacing")
        .or_else(|| raw_op.get("letter_spacing"))
        .or_else(|| raw_op.get("tracking"))
    {
        if v.is_null() {
            ov.letter_spacing = None;
        } else {
            let ls = v.as_f64().ok_or("letterSpacing/tracking must be a number or null")?;
            if !ls.is_finite() || !(-0.5..=2.0).contains(&ls) {
                return Err("letterSpacing/tracking must be between -0.5 and 2.0 (em)".into());
            }
            ov.letter_spacing = Some(ls as f32);
            ov.detached = true;
        }
        changed = true;
    }
    if let Some(v) = raw_op
        .get("align")
        .or_else(|| raw_op.get("textAlign"))
        .or_else(|| raw_op.get("text_align"))
        .and_then(Value::as_str)
    {
        ov.align = match v.trim().to_ascii_lowercase().as_str() {
            "left" | "start" => TextAlign::Left,
            "center" | "middle" => TextAlign::Center,
            "right" | "end" => TextAlign::Right,
            "justify" => TextAlign::Justify,
            other => {
                return Err(format!(
                    "Unknown text align '{other}' (use left, center, right, or justify)"
                ));
            }
        };
        changed = true;
    }
    if let Some(v) = raw_op
        .get("valign")
        .or_else(|| raw_op.get("verticalAlign"))
        .or_else(|| raw_op.get("vertical_align"))
        .and_then(Value::as_str)
    {
        ov.valign = match v.trim().to_ascii_lowercase().as_str() {
            "top" | "start" => TextVAlign::Top,
            "middle" | "center" => TextVAlign::Middle,
            "bottom" | "end" => TextVAlign::Bottom,
            other => {
                return Err(format!(
                    "Unknown verticalAlign '{other}' (use top, middle, or bottom)"
                ));
            }
        };
        changed = true;
    }
    if let Some(v) = raw_op.get("decoration").and_then(Value::as_str) {
        ov.decoration = match v.trim().to_ascii_lowercase().as_str() {
            "none" => TextDecoration::None,
            "underline" => TextDecoration::Underline,
            "strike" | "line-through" | "strikethrough" => TextDecoration::Strike,
            other => {
                return Err(format!(
                    "Unknown text decoration '{other}' (use none, underline, or strike)"
                ));
            }
        };
        changed = true;
    }
    if let Some(v) = raw_op
        .get("case")
        .or_else(|| raw_op.get("textCase"))
        .or_else(|| raw_op.get("text_case"))
        .and_then(Value::as_str)
    {
        ov.case = match v.trim().to_ascii_lowercase().as_str() {
            "none" => TextCase::None,
            "upper" | "uppercase" => TextCase::Upper,
            "lower" | "lowercase" => TextCase::Lower,
            "title" | "capitalize" => TextCase::Title,
            other => {
                return Err(format!(
                    "Unknown textCase '{other}' (use none, upper, lower, or title)"
                ));
            }
        };
        changed = true;
    }
    if let Some(v) = raw_op
        .get("boxMode")
        .or_else(|| raw_op.get("box_mode"))
        .and_then(Value::as_str)
    {
        ov.box_mode = match v.trim().to_ascii_lowercase().as_str() {
            "auto-width" | "auto_width" | "autowidth" => TextBoxMode::AutoWidth,
            "auto-height" | "auto_height" | "autoheight" => TextBoxMode::AutoHeight,
            "fixed" => TextBoxMode::Fixed,
            other => {
                return Err(format!(
                    "Unknown boxMode '{other}' (use auto-width, auto-height, or fixed)"
                ));
            }
        };
        changed = true;
    }
    if let Some(v) = raw_op
        .get("maxWidth")
        .or_else(|| raw_op.get("max_width"))
        .or_else(|| raw_op.get("width"))
    {
        if v.is_null() {
            ov.max_width = None;
        } else {
            let mw = v.as_f64().ok_or("maxWidth/width must be a number or null")?;
            if !mw.is_finite() || mw <= 0.0 {
                return Err("maxWidth/width must be a positive finite number".into());
            }
            ov.max_width = Some(mw as f32);
            if ov.box_mode == TextBoxMode::AutoWidth {
                ov.box_mode = TextBoxMode::AutoHeight;
            }
        }
        changed = true;
    }
    if let Some(tr) = raw_op.get("truncate").and_then(Value::as_bool) {
        ov.truncate = tr;
        changed = true;
    }
    if let Some(vt) = raw_op
        .get("verticalTrim")
        .or_else(|| raw_op.get("vertical_trim"))
        .and_then(Value::as_bool)
    {
        ov.vertical_trim = vt;
        changed = true;
    }
    if let Some(opsz) = raw_op
        .get("opticalSize")
        .or_else(|| raw_op.get("optical_size"))
    {
        if opsz.is_null() {
            ov.optical_size = None;
        } else {
            let v = opsz.as_f64().ok_or("opticalSize must be a number or null")?;
            if !v.is_finite() || v <= 0.0 {
                return Err("opticalSize must be a positive finite number".into());
            }
            ov.optical_size = Some(v as f32);
        }
        changed = true;
    }
    if let Some(ao) = raw_op
        .get("autoOptical")
        .or_else(|| raw_op.get("auto_optical"))
        .and_then(Value::as_bool)
    {
        ov.auto_optical = ao;
        changed = true;
    }
    if let Some(det) = raw_op.get("detached").and_then(Value::as_bool) {
        ov.detached = det;
        changed = true;
    }
    if changed {
        Ok((Some(ov), true))
    } else {
        Ok((base, false))
    }
}

fn resize_node_geometry(node: &mut Node, width: Option<f64>, height: Option<f64>) -> Result<(), String> {
    if width.is_none() && height.is_none() {
        return Ok(());
    }
    let parsed_path = BezPath::from_svg(&node.d).ok();
    let local_bounds = parsed_path.as_ref().map(|p| p.bounding_box());
    let cur_w = local_bounds
        .filter(|b| b.is_finite() && b.width() > 1e-4)
        .map(|b| b.width())
        .unwrap_or(100.0);
    let cur_h = local_bounds
        .filter(|b| b.is_finite() && b.height() > 1e-4)
        .map(|b| b.height())
        .unwrap_or(100.0);
    let new_w = width.unwrap_or(cur_w);
    let new_h = height.unwrap_or(cur_h);
    if !new_w.is_finite() || !new_h.is_finite() || new_w <= 0.0 || new_h <= 0.0 {
        return Err("width and height must be positive finite numbers".into());
    }
    if node.is_frame() || node.supports_corner_radius() {
        let cr = node.corner_radius;
        node.d = rect_svg(new_w, new_h)?;
        if let Some(r) = cr {
            node.set_corner_radius(r);
        }
    } else if node.name.eq_ignore_ascii_case("circle") || node.name.eq_ignore_ascii_case("ellipse") {
        let rx = new_w * 0.5;
        let ry = new_h * 0.5;
        node.d = Ellipse::new((rx, ry), (rx, ry), 0.0).to_path(0.01).to_svg();
    } else if let (Some(mut bp), Some(b)) = (parsed_path, local_bounds)
        && b.is_finite()
        && b.width() > 1e-4
        && b.height() > 1e-4
    {
        let sx = new_w / cur_w;
        let sy = new_h / cur_h;
        let ox = b.x0;
        let oy = b.y0;
        bp.apply_affine(
            Affine::translate((ox, oy))
                * Affine::scale_non_uniform(sx, sy)
                * Affine::translate((-ox, -oy)),
        );
        node.d = bp.to_svg();
    } else {
        node.d = rect_svg(new_w, new_h)?;
    }
    Ok(())
}

fn warn_unknown_op_fields(idx: usize, op: &str, raw_op: &Value, warnings: &mut Vec<String>) {
    let Some(obj) = raw_op.as_object() else {
        return;
    };
    let common_appearance: &[&str] = &[
        "op", "ref", "label", "parent", "x", "y", "fill", "blend", "shader", "finish", "wgsl",
        "shaderParams", "shader_params", "lightDeg", "clearancePx", "cornerRadius", "corner_radius",
        "radius", "stroke", "strokeWidth", "stroke_width", "opacity", "shadow", "rotationDeg", "rotation_deg", "rotation", "hidden", "locked",
        "clipContent", "clip_content", "isMask", "is_mask", "frameClass", "frame_class", "draft",
        "explore", "section", "winner", "gradient", "trimStart", "trim_start", "trimEnd",
        "trim_end", "protoBind", "proto_bind", "fills", "strokes", "effects", "declaredBreak",
        "declared_break", "mesh", "relative",
    ];
    let extra: &[&str] = match op {
        "add_frame" => &["width", "height", "flow"],
        "add_shape" => &["kind", "shape", "width", "height"],
        "add_path" => &["d", "scale"],
        "add_text" => &[
            "content", "role", "family", "fontFamily", "font_family", "fontPath", "font_path",
            "fontSize", "sizePx", "size_px", "font_size", "fontWeight", "weight", "font_weight",
            "lineHeight", "line_height", "letterSpacing", "letter_spacing", "tracking", "align",
            "textAlign", "text_align", "valign", "verticalAlign", "vertical_align", "decoration",
            "case", "textCase", "text_case", "boxMode", "box_mode", "maxWidth", "max_width",
            "width", "truncate", "verticalTrim", "vertical_trim", "opticalSize", "optical_size",
            "autoOptical", "auto_optical", "detached",
        ],
        "update_node" => &[
            "target", "id", "uid", "moveBy", "moveChildren", "move_children", "cascadeChildren", "cascade_children", "scale", "shimmer", "d", "width", "height", "content",
            "textContent", "role", "textRole", "family", "fontFamily", "font_family", "fontPath",
            "font_path", "fontSize", "sizePx", "size_px", "font_size", "fontWeight", "weight",
            "font_weight", "lineHeight", "line_height", "letterSpacing", "letter_spacing",
            "tracking", "align", "textAlign", "text_align", "valign", "verticalAlign",
            "vertical_align", "decoration", "case", "textCase", "text_case", "boxMode", "box_mode",
            "maxWidth", "max_width", "truncate", "verticalTrim", "vertical_trim", "opticalSize",
            "optical_size", "autoOptical", "auto_optical", "detached",
        ],
        "set_token" => &["op", "role", "token", "name", "key", "value"],
        "import_svg" => &["op", "svg", "svgPath", "svg_path", "snapToTokens", "snap_to_tokens", "preserveStrokes", "preserve_strokes", "allowSrgbGradients", "allow_srgb_gradients", "stripBackdrop", "strip_backdrop", "parent", "x", "y", "width", "height", "label", "relative"],
        _ => return,
    };
    let use_common = !matches!(op, "set_token" | "import_svg");
    let unknown: Vec<&str> = obj
        .keys()
        .map(String::as_str)
        .filter(|k| {
            !extra.contains(k) && (!use_common || !common_appearance.contains(k))
        })
        .collect();
    if !unknown.is_empty() {
        warnings.push(format!(
            "ops[{idx}] ({op}) ignored unrecognized field(s): {}",
            unknown.join(", ")
        ));
    }
}

/// Per-batch options and side effects `apply_ops` defers until commit.
#[derive(Default)]
struct OpsCtx {
    /// Top-level `relativeToParent`: creation ops and `update_node` read x/y relative to the parent.
    relative_to_parent: bool,
    /// `create_page` ops, written only when the batch commits.
    staged_pages: Vec<(String, crate::pages::PageKind)>,
    /// One reply entry per starter layout this batch created.
    starters: Vec<Value>,
}

impl OpsCtx {
    fn from_args(args: &Value) -> Self {
        Self {
            relative_to_parent: args
                .get("relativeToParent")
                .or_else(|| args.get("relative_to_parent"))
                .and_then(Value::as_bool)
                .unwrap_or(false),
            staged_pages: Vec::new(),
            starters: Vec::new(),
        }
    }
}

const PARENT_RELATIVE_OPS: [&str; 8] = [
    "add_frame",
    "add_shape",
    "add_path",
    "add_text",
    "add_image",
    "add_isometric",
    "insert_instance",
    "import_svg",
];

/// Rewrites one op before it runs: adds the parent's canvas origin to x/y when the op is
/// parent-relative (`relative: true` or batch `relativeToParent`), and turns an `update_node`
/// x/y move of a Frame with `cascadeChildren: true` into the equivalent cascading `moveBy`.
/// Returns `None` when the op runs unchanged.
fn preprocess_op(
    scene: &Scene,
    refs: &HashMap<String, Id>,
    raw_op: &Value,
    op: &str,
    relative_default: bool,
    idx: usize,
) -> Result<Option<Value>, String> {
    let is_create = PARENT_RELATIVE_OPS.contains(&op);
    let is_update = op == "update_node";
    if !is_create && !is_update {
        return Ok(None);
    }
    let relative = raw_op
        .get("relative")
        .and_then(Value::as_bool)
        .unwrap_or(relative_default);
    let cascade = is_update
        && raw_op
            .get("cascadeChildren")
            .or_else(|| raw_op.get("cascade_children"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
    if !relative && !cascade {
        return Ok(None);
    }
    let update_target = if is_update {
        let tok = raw_op
            .get("target")
            .or_else(|| raw_op.get("id"))
            .or_else(|| raw_op.get("uid"))
            .and_then(Value::as_str)
            .ok_or_else(|| format!("ops[{idx}] update_node missing 'target' (or 'id')"))?;
        Some(resolve_target(scene, refs, tok)?)
    } else {
        None
    };
    let mut out = raw_op.clone();
    let Some(obj) = out.as_object_mut() else {
        return Ok(None);
    };
    if relative {
        let parent = match raw_op.get("parent").and_then(Value::as_str) {
            Some(tok) => Some(resolve_target(scene, refs, tok)?),
            None => update_target.and_then(|t| scene.nodes[t].parent),
        };
        if let Some(pid) = parent {
            let (px, py) = (scene.nodes[pid].x, scene.nodes[pid].y);
            for (key, origin) in [("x", px), ("y", py)] {
                let given = raw_op.get(key).and_then(Value::as_f64);
                match (given, is_create) {
                    (Some(v), _) => {
                        obj.insert(key.into(), json!(v + origin));
                    }
                    (None, true) => {
                        obj.insert(key.into(), json!(origin));
                    }
                    (None, false) => {}
                }
            }
        }
    }
    if cascade
        && let Some(tid) = update_target
        && scene.nodes[tid].is_frame()
        && raw_op.get("moveBy").is_none()
    {
        let node = &scene.nodes[tid];
        let nx = obj.get("x").and_then(Value::as_f64);
        let ny = obj.get("y").and_then(Value::as_f64);
        if nx.is_some() || ny.is_some() {
            let dx = nx.map_or(0.0, |x| x - node.x);
            let dy = ny.map_or(0.0, |y| y - node.y);
            obj.remove("x");
            obj.remove("y");
            obj.insert("moveBy".into(), json!([dx, dy]));
            obj.insert("moveChildren".into(), json!(true));
        }
    }
    Ok(Some(out))
}

/// Writes the `create_page` ops a committed batch staged. A page whose name already exists is
/// skipped with a warning rather than duplicated.
fn commit_staged_pages(
    root: &Path,
    project_id: &str,
    staged: &[(String, crate::pages::PageKind)],
    warnings: &mut Vec<String>,
) -> Result<Vec<crate::pages::PageMeta>, String> {
    let mut created = Vec::new();
    for (name, kind) in staged {
        let mut manifest = crate::pages::read_manifest(root)?;
        if let Some(existing) = manifest.find(name) {
            warnings.push(format!(
                "create_page skipped: page '{}' already exists (id '{}')",
                existing.name, existing.id
            ));
            continue;
        }
        let (meta, _) = crate::pages::create_page(root, &mut manifest, name, *kind, project_id)?;
        created.push(meta);
    }
    Ok(created)
}

/// Ops that move a part out of its component instance are bad input. The same message from a
/// project file, checkpoint or merge stays unprefixed, so it still classifies as internal.
fn blame_ops_for_orphan_part(err: String) -> String {
    if err.ends_with(components::ORPHAN_PART) { format!("Invalid ops: {err}") } else { err }
}

fn apply_ops(
    scene: &mut Scene,
    pack: &mut StylePack,
    ops: &[Value],
    refs: &mut HashMap<String, Id>,
    staged_images: &mut Vec<(String, Vec<u8>)>,
    staged_fonts: &mut Vec<(String, Vec<u8>)>,
    sync_bank: &mut bool,
    touched: &mut Vec<Id>,
    warnings: &mut Vec<String>,
    ctx: &mut OpsCtx,
) -> Result<(), String> {
    let mut typography_dirty = false;
    let mut reflow_frames: Vec<Id> = Vec::new();

    for (idx, raw_op) in ops.iter().enumerate() {
        let op = raw_op
            .get("op")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("ops[{idx}] missing 'op' string"))?;
        warn_unknown_op_fields(idx, op, raw_op, warnings);
        let adjusted = preprocess_op(scene, refs, raw_op, op, ctx.relative_to_parent, idx)?;
        let raw_op: &Value = adjusted.as_ref().unwrap_or(raw_op);
        match op {
            "create_page" => {
                let name = raw_op
                    .get("name")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] create_page missing 'name'"))?;
                let kind = raw_op
                    .get("kind")
                    .and_then(Value::as_str)
                    .map(crate::pages::PageKind::parse)
                    .unwrap_or_default();
                if scene.root.is_none() {
                    return Err("create_page requires a saved project directory".into());
                }
                if name.trim().is_empty() {
                    return Err(format!("ops[{idx}] create_page 'name' cannot be empty"));
                }
                // Staged: the page is written only when the batch commits (never on dryRun).
                ctx.staged_pages.push((name.trim().to_owned(), kind));
            }
            "add_frame" => {
                let x = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let mut node = Node::new("Frame", x, y);
                if let (Some(w), Some(h)) = (
                    raw_op.get("width").and_then(Value::as_f64),
                    raw_op.get("height").and_then(Value::as_f64),
                ) {
                    node.d = rect_svg(w, h)?;
                }
                if let Some(label) = raw_op.get("label").and_then(Value::as_str) {
                    node.frame_title = Some(label.to_owned());
                }
                if let Some(parent_tok) = raw_op.get("parent").and_then(Value::as_str) {
                    let pid = resolve_target(scene, refs, parent_tok)?;
                    if !scene.nodes[pid].is_frame() {
                        return Err(format!("Parent '{parent_tok}' is not a Frame"));
                    }
                    node.parent = Some(pid);
                    if scene.nodes[pid].flow.is_some() {
                        reflow_frames.push(pid);
                    }
                }
                if let Some(fill) = raw_op.get("fill").and_then(Value::as_str) {
                    node.fill = fill.to_owned();
                }
                if let Some(flow_v) = raw_op.get("flow") {
                    node.flow = parse_flow(flow_v, pack)?;
                }
                if let Some(finish) = raw_op
                    .get("shader")
                    .or_else(|| raw_op.get("finish"))
                    .and_then(Value::as_str)
                {
                    node.set_finish(parse_finish(finish)?);
                }
                apply_shader_params_json(&mut node, raw_op)?;
                apply_appearance_props(&mut node, raw_op)?;
                let has_flow = node.flow.is_some();
                let id = scene.add(node);
                touched.push(id);
                if has_flow {
                    reflow_frames.push(id);
                }
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                    refs.insert(r.to_owned(), id);
                }
            }
            "add_shape" => {
                let kind = raw_op
                    .get("kind")
                    .or_else(|| raw_op.get("shape"))
                    .and_then(Value::as_str)
                    .unwrap_or("Rectangle");
                let x = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let mut node = Node::new(kind, x, y);
                if let (Some(w), Some(h)) = (
                    raw_op.get("width").and_then(Value::as_f64),
                    raw_op.get("height").and_then(Value::as_f64),
                ) {
                    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
                        return Err("Width and height must be positive finite numbers".into());
                    }
                    let k_low = kind.trim().to_ascii_lowercase();
                    if k_low == "circle" {
                        let r = (w.min(h) * 0.5).max(0.5);
                        node.d = Circle::new((r, r), r).to_path(0.01).to_svg();
                    } else if k_low == "ellipse" || k_low == "oval" {
                        let rx = (w * 0.5).max(0.5);
                        let ry = (h * 0.5).max(0.5);
                        node.d = Ellipse::new((rx, ry), (rx, ry), 0.0).to_path(0.01).to_svg();
                    } else if k_low == "line" {
                        node.d = format!("M0 0L{w} {h}");
                    } else {
                        node.d = rect_svg(w, h)?;
                    }
                }
                if let Some(label) = raw_op.get("label").and_then(Value::as_str) {
                    if label == "Frame" {
                        return Err("Shape label cannot be reserved name 'Frame'".into());
                    }
                    node.name = label.to_owned();
                }
                if let Some(parent_tok) = raw_op.get("parent").and_then(Value::as_str) {
                    let pid = resolve_target(scene, refs, parent_tok)?;
                    if !scene.nodes[pid].is_frame() {
                        return Err(format!("Parent '{parent_tok}' is not a Frame"));
                    }
                    node.parent = Some(pid);
                    if scene.nodes[pid].flow.is_some() {
                        reflow_frames.push(pid);
                    }
                }
                if let Some(fill) = raw_op.get("fill").and_then(Value::as_str) {
                    node.fill = fill.to_owned();
                }
                if let Some(blend) = raw_op.get("blend").and_then(Value::as_str) {
                    node.blend = blend.to_owned();
                }
                if let Some(finish) = raw_op
                    .get("shader")
                    .or_else(|| raw_op.get("finish"))
                    .and_then(Value::as_str)
                {
                    node.set_finish(parse_finish(finish)?);
                }
                apply_shader_params_json(&mut node, raw_op)?;
                if let Some(deg) = raw_op.get("lightDeg").and_then(Value::as_f64) {
                    if !deg.is_finite() {
                        return Err("lightDeg must be a finite number".into());
                    }
                    node.light_deg = Some(deg.clamp(-3600.0, 3600.0));
                }
                if let Some(gap) = raw_op.get("clearancePx").and_then(Value::as_f64) {
                    node.clearance_px = (gap > 0.0).then_some(gap);
                }
                apply_appearance_props(&mut node, raw_op)?;
                let id = scene.add(node);
                touched.push(id);
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                    refs.insert(r.to_owned(), id);
                }
            }
            "add_path" => {
                let d = raw_op
                    .get("d")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] add_path missing 'd'"))?;
                let x = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let mut node = Node::new("Path", x, y);
                node.d = d.to_owned();
                if let Some(label) = raw_op.get("label").and_then(Value::as_str) {
                    if label == "Frame" {
                        return Err("Path label cannot be reserved name 'Frame'".into());
                    }
                    node.name = label.to_owned();
                }
                if let Some(scale) = raw_op.get("scale").and_then(Value::as_f64) {
                    node.scale = scale;
                }
                if let Some(parent_tok) = raw_op.get("parent").and_then(Value::as_str) {
                    let pid = resolve_target(scene, refs, parent_tok)?;
                    if !scene.nodes[pid].is_frame() {
                        return Err(format!("Parent '{parent_tok}' is not a Frame"));
                    }
                    node.parent = Some(pid);
                    if scene.nodes[pid].flow.is_some() {
                        reflow_frames.push(pid);
                    }
                }
                if let Some(fill) = raw_op.get("fill").and_then(Value::as_str) {
                    node.fill = fill.to_owned();
                }
                if let Some(blend) = raw_op.get("blend").and_then(Value::as_str) {
                    node.blend = blend.to_owned();
                }
                if let Some(finish) = raw_op
                    .get("shader")
                    .or_else(|| raw_op.get("finish"))
                    .and_then(Value::as_str)
                {
                    node.set_finish(parse_finish(finish)?);
                }
                apply_shader_params_json(&mut node, raw_op)?;
                if let Some(deg) = raw_op.get("lightDeg").and_then(Value::as_f64) {
                    if !deg.is_finite() {
                        return Err("lightDeg must be a finite number".into());
                    }
                    node.light_deg = Some(deg.clamp(-3600.0, 3600.0));
                }
                if let Some(gap) = raw_op.get("clearancePx").and_then(Value::as_f64) {
                    node.clearance_px = (gap > 0.0).then_some(gap);
                }
                apply_appearance_props(&mut node, raw_op)?;
                let id = scene.add(node);
                touched.push(id);
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                    refs.insert(r.to_owned(), id);
                }
            }
            "register_font" => {
                let path_str = raw_op
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] register_font missing 'path'"))?;
                let family = raw_op.get("family").and_then(Value::as_str);
                let _ = stage_font_file(scene.root.as_deref(), path_str, family, staged_fonts)?;
            }
            "add_reference" => {
                let path_str = raw_op
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] add_reference missing 'path'"))?;
                let safe_path =
                    resolve_mcp_input_file(scene.root.as_deref(), path_str, 16 * 1024 * 1024)?;
                let data = crate::references::bytes(&safe_path)?;
                let tags = raw_op
                    .get("tags")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let (photo, _prov, sidecar) = crate::inspiration::build_reference_with_sidecar(
                    &data,
                    crate::inspiration::SourceMapMeta {
                        title: raw_op.get("title").and_then(Value::as_str).unwrap_or("").into(),
                        creator: raw_op
                            .get("creator")
                            .or_else(|| raw_op.get("credit"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .into(),
                        source: raw_op.get("source").and_then(Value::as_str).unwrap_or("").into(),
                        media_kind: raw_op
                            .get("mediaKind")
                            .or_else(|| raw_op.get("media_kind"))
                            .and_then(Value::as_str)
                            .unwrap_or("image")
                            .into(),
                        note: raw_op.get("note").and_then(Value::as_str).unwrap_or("").into(),
                        tags,
                        project_ref: raw_op
                            .get("projectRef")
                            .or_else(|| raw_op.get("project_ref"))
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .into(),
                        use_basis: raw_op
                            .get("useBasis")
                            .or_else(|| raw_op.get("use_basis"))
                            .and_then(Value::as_str)
                            .unwrap_or("design-reference")
                            .into(),
                        license: raw_op.get("license").and_then(Value::as_str).unwrap_or("").into(),
                        adapter: raw_op
                            .get("adapter")
                            .and_then(Value::as_str)
                            .unwrap_or("inspicado")
                            .into(),
                    },
                )?;
                let file = photo.file.clone();
                let sidecar_rel = crate::inspiration::sidecar_rel_path(&file);
                if !scene.media_refs.iter().any(|r| r.file == photo.file) {
                    scene.media_refs.push(photo);
                }
                crate::references::validate(&scene.media_refs)?;
                staged_fonts.push((format!("references/{file}"), data));
                staged_fonts.push((sidecar_rel, sidecar));
            }
            "add_text" => {
                let content = raw_op
                    .get("content")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] add_text missing 'content'"))?;
                let role = raw_op
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("body");
                let mut family = raw_op
                    .get("family")
                    .or_else(|| raw_op.get("fontFamily"))
                    .or_else(|| raw_op.get("font_family"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let Some(fp) = raw_op
                    .get("fontPath")
                    .or_else(|| raw_op.get("font_path"))
                    .and_then(Value::as_str)
                {
                    let registered =
                        stage_font_file(scene.root.as_deref(), fp, family.as_deref(), staged_fonts)?;
                    if family.is_none() {
                        family = registered.into_iter().next();
                    }
                }
                let (overrides, _) = parse_text_overrides(raw_op, None)?;
                let text = Text {
                    content: content.to_owned(),
                    role: role.to_owned(),
                    family,
                    overrides,
                };
                let (d, tb) = text.outline_with_box(pack)?;
                let x = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let mut node = Node::new("Text", x, y);
                node.name = raw_op
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or(content)
                    .chars()
                    .take(64)
                    .collect();
                if node.name == "Frame" {
                    node.name = "Text".into();
                }
                node.fill = raw_op
                    .get("fill")
                    .and_then(Value::as_str)
                    .unwrap_or("ink")
                    .to_owned();
                node.d = d;
                node.text_box = Some(tb);
                node.text = Some(text);
                if let Some(parent_tok) = raw_op.get("parent").and_then(Value::as_str) {
                    let pid = resolve_target(scene, refs, parent_tok)?;
                    if !scene.nodes[pid].is_frame() {
                        return Err(format!("Parent '{parent_tok}' is not a Frame"));
                    }
                    node.parent = Some(pid);
                    if scene.nodes[pid].flow.is_some() {
                        reflow_frames.push(pid);
                    }
                }
                apply_appearance_props(&mut node, raw_op)?;
                let id = scene.add(node);
                touched.push(id);
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                    refs.insert(r.to_owned(), id);
                }
            }
            "update_node" => {
                let target_tok = raw_op
                    .get("target")
                    .or_else(|| raw_op.get("id"))
                    .or_else(|| raw_op.get("uid"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] update_node missing 'target' (or 'id')"))?;
                let id = resolve_target(scene, refs, target_tok)?;
                let mut new_parent_opt: Option<Option<Id>> = None;
                if let Some(pv) = raw_op.get("parent") {
                    if pv.is_null() {
                        new_parent_opt = Some(None);
                    } else if let Some(ptok) = pv.as_str() {
                        let pid = resolve_target(scene, refs, ptok)?;
                        if !scene.nodes[pid].is_frame() {
                            return Err(format!("Parent '{ptok}' is not a Frame"));
                        }
                        new_parent_opt = Some(Some(pid));
                    }
                }
                let old_parent = scene.nodes[id].parent;
                let move_delta = match raw_op.get("moveBy") {
                    Some(Value::Array(arr)) if arr.len() == 2 => {
                        match (arr[0].as_f64(), arr[1].as_f64()) {
                            (Some(dx), Some(dy)) if dx.is_finite() && dy.is_finite() => Some((dx, dy)),
                            _ => return Err(format!("ops[{idx}] moveBy array must be [dx, dy] numbers")),
                        }
                    }
                    Some(Value::Object(obj)) => {
                        let dx = obj.get("x").or_else(|| obj.get("dx")).and_then(Value::as_f64).unwrap_or(0.0);
                        let dy = obj.get("y").or_else(|| obj.get("dy")).and_then(Value::as_f64).unwrap_or(0.0);
                        if !dx.is_finite() || !dy.is_finite() {
                            return Err(format!("ops[{idx}] moveBy object numbers must be finite"));
                        }
                        Some((dx, dy))
                    }
                    Some(Value::Null) | None => None,
                    _ => return Err(format!("ops[{idx}] moveBy must be [dx, dy] or {{x, y}}")),
                };
                let move_children = raw_op
                    .get("moveChildren")
                    .or_else(|| raw_op.get("move_children"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let frame_descendants: Vec<Id> = if move_delta.is_some() && move_children && scene.nodes[id].is_frame() {
                    scene
                        .order
                        .iter()
                        .copied()
                        .filter(|&cid| {
                            if cid == id {
                                return false;
                            }
                            let mut cur = scene.nodes.get(cid).and_then(|cn| cn.parent);
                            let mut hops = 0usize;
                            while let Some(pid) = cur {
                                if pid == id {
                                    return true;
                                }
                                hops += 1;
                                if hops > 32 {
                                    break;
                                }
                                cur = scene.nodes.get(pid).and_then(|pn| pn.parent);
                            }
                            false
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                if let Some((dx, dy)) = move_delta {
                    for cid in &frame_descendants {
                        if let Some(cn) = scene.nodes.get_mut(*cid) {
                            cn.x += dx;
                            cn.y += dy;
                        }
                    }
                }
                let n = &mut scene.nodes[id];
                if let Some(np) = new_parent_opt {
                    n.parent = np;
                }
                if let Some(label) = raw_op.get("label").and_then(Value::as_str) {
                    if n.is_frame() {
                        n.frame_title = Some(label.to_owned());
                    } else if label == "Frame" {
                        return Err("Cannot rename non-frame layer to 'Frame'".into());
                    } else {
                        n.name = label.to_owned();
                    }
                }
                if let Some(x) = raw_op.get("x").and_then(Value::as_f64) {
                    n.x = x;
                }
                if let Some(y) = raw_op.get("y").and_then(Value::as_f64) {
                    n.y = y;
                }
                if let Some((dx, dy)) = move_delta {
                    n.x += dx;
                    n.y += dy;
                }
                if let Some(scale) = raw_op.get("scale").and_then(Value::as_f64) {
                    n.scale = scale;
                }
                if let Some(fill) = raw_op.get("fill").and_then(Value::as_str) {
                    n.fill = fill.to_owned();
                }
                if let Some(blend) = raw_op.get("blend").and_then(Value::as_str) {
                    let norm = blend.trim().to_ascii_lowercase();
                    if !crate::scene::is_supported_blend(&norm) {
                        return Err(format!(
                            "Unsupported blend mode '{blend}' (supported: normal, multiply, screen, lighten, overlay, soft-light)"
                        ));
                    }
                    n.blend = norm;
                }
                if let Some(finish) = raw_op
                    .get("shader")
                    .or_else(|| raw_op.get("finish"))
                    .and_then(Value::as_str)
                {
                    n.set_finish(parse_finish(finish)?);
                }
                apply_shader_params_json(n, raw_op)?;
                if let Some(shimmer) = raw_op.get("shimmer").and_then(Value::as_bool) {
                    n.shimmer = shimmer;
                }
                if let Some(v) = raw_op.get("lightDeg") {
                    n.light_deg = if v.is_null() {
                        None
                    } else {
                        let deg = v.as_f64().ok_or("lightDeg must be a number or null")?;
                        if !deg.is_finite() {
                            return Err("lightDeg must be a finite number".into());
                        }
                        Some(deg.clamp(-3600.0, 3600.0))
                    };
                }
                if let Some(v) = raw_op.get("clearancePx") {
                    n.clearance_px = if v.is_null() {
                        None
                    } else {
                        let gap = v.as_f64().ok_or("clearancePx must be a number or null")?;
                        (gap > 0.0).then_some(gap)
                    };
                }
                if let Some(d) = raw_op.get("d").and_then(Value::as_str) {
                    n.d = d.to_owned();
                }
                let resize_w = raw_op.get("width").and_then(Value::as_f64);
                let resize_h = raw_op.get("height").and_then(Value::as_f64);
                if (resize_w.is_some() || resize_h.is_some()) && n.text.is_none() {
                    resize_node_geometry(n, resize_w, resize_h)?;
                }
                let next_content = raw_op
                    .get("textContent")
                    .or_else(|| raw_op.get("content"))
                    .and_then(Value::as_str);
                let next_role = raw_op
                    .get("textRole")
                    .or_else(|| raw_op.get("role"))
                    .and_then(Value::as_str);
                let mut next_family = raw_op
                    .get("family")
                    .or_else(|| raw_op.get("fontFamily"))
                    .or_else(|| raw_op.get("font_family"))
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let Some(fp) = raw_op
                    .get("fontPath")
                    .or_else(|| raw_op.get("font_path"))
                    .and_then(Value::as_str)
                {
                    let registered = stage_font_file(
                        scene.root.as_deref(),
                        fp,
                        next_family.as_deref(),
                        staged_fonts,
                    )?;
                    if next_family.is_none() {
                        next_family = registered.into_iter().next();
                    }
                }
                let base_ov = n.text.as_ref().and_then(|t| t.overrides.clone());
                let (next_ov, ov_changed) = parse_text_overrides(raw_op, base_ov)?;
                if let Some(content) = next_content {
                    let role = next_role
                        .map(str::to_owned)
                        .or_else(|| n.text.as_ref().map(|t| t.role.clone()))
                        .unwrap_or_else(|| "body".into());
                    let family = next_family
                        .or_else(|| n.text.as_ref().and_then(|t| t.family.clone()));
                    let next_text = Text {
                        content: content.to_owned(),
                        role,
                        family,
                        overrides: next_ov,
                    };
                    let (d, tb) = next_text.outline_with_box(pack)?;
                    n.d = d;
                    n.text_box = Some(tb);
                    n.text = Some(next_text);
                } else if (next_role.is_some() || next_family.is_some() || ov_changed)
                    && let Some(t) = &mut n.text
                {
                    if let Some(role) = next_role {
                        t.role = role.to_owned();
                    }
                    if let Some(fam) = next_family {
                        t.family = Some(fam);
                    }
                    if ov_changed {
                        t.overrides = next_ov;
                    }
                    let (d, tb) = t.outline_with_box(pack)?;
                    n.d = d;
                    n.text_box = Some(tb);
                }
                apply_appearance_props(n, raw_op)?;
                let updated_parent = n.parent;
                let was_part = n.part_id.is_some();
                let is_flow_frame = n.is_frame() && n.flow.is_some();
                touched.push(id);
                if was_part {
                    components::capture_part_overrides(scene, &[id], pack);
                }
                if is_flow_frame && (resize_w.is_some() || resize_h.is_some()) {
                    reflow_frames.push(id);
                }
                if let Some(p) = old_parent
                    && scene.nodes.get(p).is_some_and(|f| f.flow.is_some())
                {
                    reflow_frames.push(p);
                }
                if let Some(p) = updated_parent
                    && scene.nodes.get(p).is_some_and(|f| f.flow.is_some())
                {
                    reflow_frames.push(p);
                }
            }
            "delete_node" => {
                let target_tok = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] delete_node missing 'target'"))?;
                let id = resolve_target(scene, refs, target_tok)?;
                let old_parent = scene.nodes[id].parent;
                for drop_id in scene.scope(&[id]) {
                    scene.nodes.remove(drop_id);
                }
                scene.order.retain(|x| scene.nodes.contains_key(*x));
                scene.detach_orphans();
                if let Some(p) = old_parent
                    && scene.nodes.get(p).is_some_and(|f| f.flow.is_some())
                {
                    reflow_frames.push(p);
                }
            }
            "set_flow" => {
                let target_tok = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] set_flow missing 'target'"))?;
                let id = resolve_target(scene, refs, target_tok)?;
                if !scene.nodes[id].is_frame() {
                    return Err(format!("Target '{target_tok}' is not a Frame"));
                }
                let flow_v = if let Some(f) = raw_op.get("flow") {
                    f
                } else if raw_op.get("axis").is_some()
                    || raw_op.get("direction").is_some()
                    || raw_op.get("gap").is_some()
                    || raw_op.get("padding").is_some()
                    || raw_op.get("align").is_some()
                    || raw_op.get("justify").is_some()
                {
                    raw_op
                } else {
                    &Value::Null
                };
                let flow = parse_flow(flow_v, pack)?;
                scene.nodes[id].flow = flow;
                touched.push(id);
                if flow.is_some() {
                    reflow_frames.push(id);
                }
            }
            "align_nodes" => {
                let targets = raw_op
                    .get("targets")
                    .and_then(Value::as_array)
                    .ok_or_else(|| format!("ops[{idx}] align_nodes missing 'targets' array"))?;
                let mut ids = Vec::with_capacity(targets.len());
                for t in targets {
                    let s = t.as_str().ok_or("align_nodes targets must be strings")?;
                    ids.push(resolve_target(scene, refs, s)?);
                }
                let mode = match raw_op.get("align").and_then(Value::as_str).unwrap_or("") {
                    "left" => Align::Left,
                    "center_x" => Align::CenterX,
                    "right" => Align::Right,
                    "top" => Align::Top,
                    "center_y" => Align::CenterY,
                    "bottom" => Align::Bottom,
                    "distribute_x" => Align::DistributeX,
                    "distribute_y" => Align::DistributeY,
                    other => return Err(format!("Unknown align mode '{other}'")),
                };
                arrangement::align(scene, &ids, mode)?;
                touched.extend_from_slice(&ids);
            }
            "set_token" => {
                let role = raw_op
                    .get("role")
                    .or_else(|| raw_op.get("token"))
                    .or_else(|| raw_op.get("name"))
                    .or_else(|| raw_op.get("key"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] set_token missing 'role' (or 'token'/'key')"))?;
                let val_v = raw_op
                    .get("value")
                    .ok_or_else(|| format!("ops[{idx}] set_token missing 'value'"))?;
                if let Some(slot) = pack.palette.get_mut(role) {
                    let s = val_v
                        .as_str()
                        .ok_or_else(|| format!("Palette role '{role}' requires a hex string"))?;
                    let rgb = parse_hex(s)
                        .ok_or_else(|| format!("Invalid hex color '{s}' for role '{role}'"))?;
                    *slot = to_hex(rgb);
                } else if let Some(rest) = role.strip_prefix("motion.") {
                    match rest {
                        "enter_frames" | "enterFrames" => {
                            let n = val_v.as_u64().ok_or("motion.enter_frames must be an integer")?;
                            pack.motion.enter_frames = int(n.clamp(1, 3600) as i64);
                        }
                        "exit_frames" | "exitFrames" => {
                            let n = val_v.as_u64().ok_or("motion.exit_frames must be an integer")?;
                            pack.motion.exit_frames = int(n.clamp(1, 3600) as i64);
                        }
                        "spring_stiffness" | "springStiffness" => {
                            let v = val_v.as_f64().ok_or("motion.spring_stiffness must be a number")?;
                            pack.motion.spring_stiffness = float(v.clamp(10.0, 2000.0));
                        }
                        "spring_damping" | "springDamping" => {
                            let v = val_v.as_f64().ok_or("motion.spring_damping must be a number")?;
                            pack.motion.spring_damping = float(v.clamp(1.0, 200.0));
                        }
                        "curve" => {
                            let c = val_v.as_str().ok_or("motion.curve must be a string")?;
                            pack.motion.curve = match c.trim().to_ascii_lowercase().as_str() {
                                "cubic-out" | "cubic_out" | "ease-out" => crate::pack::Curve::CubicOut,
                                "spring" => crate::pack::Curve::Spring,
                                "crisp-step" | "crisp_step" | "step" => crate::pack::Curve::CrispStep,
                                other => return Err(format!("Unknown motion.curve '{other}' (use cubic-out, spring, or crisp-step)")),
                            };
                        }
                        other => return Err(format!("Unknown motion token 'motion.{other}'")),
                    }
                } else if let Some(rest) = role.strip_prefix("layout.") {
                    let v = val_v.as_f64().ok_or_else(|| format!("layout.{rest} must be a number"))?;
                    match rest {
                        "radius_px" | "radiusPx" => pack.layout.radius_px = float(v.clamp(0.0, 512.0)),
                        "stroke_px" | "strokePx" => pack.layout.stroke_px = float(v.clamp(0.0, 128.0)),
                        "pad_px" | "padPx" => pack.layout.pad_px = float(v.clamp(0.0, 512.0)),
                        "safe_margin_pct" | "safeMarginPct" => pack.layout.safe_margin_pct = float(v.clamp(0.0, 0.3)),
                        "grain_opacity" | "grainOpacity" => pack.layout.grain_opacity = float(v.clamp(0.0, 1.0)),
                        other => {
                            pack.layout.extra.insert(other.to_owned(), json!(v));
                        }
                    }
                } else if let Some(rest) = role
                    .strip_prefix("spacing.")
                    .or_else(|| role.strip_prefix("space."))
                {
                    let v = val_v
                        .as_f64()
                        .ok_or_else(|| format!("spacing token '{role}' must be a number"))?;
                    pack.layout.extra.insert(rest.to_owned(), json!(v));
                } else if let Some(rest) = role
                    .strip_prefix("palette.")
                    .or_else(|| role.strip_prefix("color."))
                {
                    let s = val_v
                        .as_str()
                        .ok_or_else(|| format!("color token '{role}' requires a hex string"))?;
                    let rgb = parse_hex(s)
                        .ok_or_else(|| format!("Invalid hex color '{s}' for '{role}'"))?;
                    if let Some(slot) = pack.palette.get_mut(rest) {
                        *slot = to_hex(rgb);
                    } else {
                        pack.palette
                            .extra
                            .insert(rest.to_owned(), Value::String(to_hex(rgb)));
                    }
                } else {
                    let trimmed = role.strip_prefix("typography.").unwrap_or(role);
                    if let Some((type_role_name, field)) = trimmed.split_once('.')
                        && let Some(tr) = pack.typography.role_mut(type_role_name)
                    {
                        match field {
                            "family" | "fontFamily" => {
                                let fam = val_v.as_str().ok_or("typography family must be a string")?;
                                tr.family = fam.to_owned();
                            }
                            "size_px" | "sizePx" | "fontSize" => {
                                let sz = val_v.as_f64().ok_or("typography size_px must be a number")?;
                                tr.size_px = float(sz.clamp(6.0, 2000.0));
                            }
                            "weight" | "fontWeight" => {
                                let w = val_v.as_f64().ok_or("typography weight must be a number")?;
                                tr.weight = int(w.round().clamp(100.0, 1000.0) as i64);
                            }
                            "line_height" | "lineHeight" => {
                                let lh = val_v.as_f64().ok_or("typography line_height must be a number")?;
                                tr.line_height = float(lh.clamp(0.5, 6.0));
                            }
                            "tracking" | "letterSpacing" | "letter_spacing" => {
                                let t = val_v.as_f64().ok_or("typography tracking must be a number")?;
                                tr.tracking = float(t.clamp(-0.5, 2.0));
                            }
                            other => {
                                return Err(format!(
                                    "Unknown typography field '{other}' on '{type_role_name}' (use family, size_px, weight, line_height, or tracking)"
                                ));
                            }
                        }
                        typography_dirty = true;
                    } else if let Some(s) = val_v.as_str()
                        && let Some(rgb) = parse_hex(s)
                    {
                        // Custom named color token stored in palette.extra (e.g. `accent_2`, `icon_primary`).
                        pack.palette
                            .extra
                            .insert(role.to_owned(), Value::String(to_hex(rgb)));
                    } else if let Some(num_v) = val_v.as_f64() {
                        // Custom named spacing/layout numeric token stored in layout.extra (e.g. `space_m`).
                        pack.layout.extra.insert(role.to_owned(), json!(num_v));
                    } else {
                        return Err(format!(
                            "Unknown token '{role}' (palette: bg..danger or custom hex; spacing.<name>; typography.<role>.family|size_px|weight|line_height|tracking; layout.<field>; motion.<field>)"
                        ));
                    }
                }
                crate::lettering::refresh_token_bound_text(scene, pack);
            }
            "set_proto_vars" => {
                let vars_obj = raw_op
                    .get("vars")
                    .and_then(Value::as_object)
                    .ok_or_else(|| format!("ops[{idx}] set_proto_vars missing 'vars' object"))?;
                for (k, v) in vars_obj {
                    if v.is_null() {
                        scene.proto_vars.remove(k);
                    } else {
                        scene.proto_vars.insert(k.clone(), v.clone());
                    }
                }
            }
            "apply_preset" => {
                let name = raw_op
                    .get("preset")
                    .and_then(Value::as_str)
                    .unwrap_or("editorial_warm");
                let preset = match name {
                    "paper_daylight" | "paper_light" | "paper" => crate::pack::paper_daylight(),
                    "studio_slate" | "slate" => crate::pack::studio_slate(),
                    "atomic_brand" | "brand" => crate::brand::style()?,
                    _ => crate::pack::editorial_warm(),
                };
                *pack = pack.with_preset_tokens(&preset);
                typography_dirty = true;
            }
            "add_image" => {
                let src = raw_op
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] add_image missing 'path'"))?;
                let root = scene
                    .root
                    .as_deref()
                    .ok_or("Project root unavailable for image import")?;
                let safe_src = resolve_mcp_input_file(Some(root), src, 16 * 1024 * 1024)?;
                let (rel, iw, ih, png_bytes) = crate::image_asset::stage_file(&safe_src)?;
                crate::image_asset::prime_cache(root, &rel, &png_bytes);
                staged_images.push((rel.clone(), png_bytes));
                let x = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let w = raw_op
                    .get("width")
                    .and_then(Value::as_f64)
                    .unwrap_or(iw as f64);
                let h = raw_op
                    .get("height")
                    .and_then(Value::as_f64)
                    .unwrap_or(ih as f64);
                let mut node = Node::new("Rectangle", x, y);
                node.d = rect_svg(w, h)?;
                node.name = raw_op
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("Image")
                    .to_owned();
                if node.name == "Frame" {
                    node.name = "Image".into();
                }
                node.fill = raw_op
                    .get("fill")
                    .and_then(Value::as_str)
                    .unwrap_or("surface")
                    .to_owned();
                node.image = Some(rel);
                if let Some(parent_tok) = raw_op.get("parent").and_then(Value::as_str) {
                    let pid = resolve_target(scene, refs, parent_tok)?;
                    if !scene.nodes[pid].is_frame() {
                        return Err(format!("Parent '{parent_tok}' is not a Frame"));
                    }
                    node.parent = Some(pid);
                    if scene.nodes[pid].flow.is_some() {
                        reflow_frames.push(pid);
                    }
                }
                apply_appearance_props(&mut node, raw_op)?;
                let id = scene.add(node);
                touched.push(id);
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                    refs.insert(r.to_owned(), id);
                }
            }
            "push_gen_version" => {
                let target = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] push_gen_version missing 'target'"))?;
                let id = resolve_target(scene, refs, target)?;
                let src = raw_op
                    .get("path")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] push_gen_version missing 'path'"))?;
                let root = scene
                    .root
                    .as_deref()
                    .ok_or("Project root unavailable for generation image import")?;
                let safe_src = resolve_mcp_input_file(Some(root), src, 16 * 1024 * 1024)?;
                let (rel, _, _, png_bytes) = crate::image_asset::stage_file(&safe_src)?;
                crate::image_asset::prime_cache(root, &rel, &png_bytes);
                staged_images.push((rel.clone(), png_bytes));
                let provider = raw_op
                    .get("provider")
                    .and_then(Value::as_str)
                    .and_then(crate::scene::GenProvider::parse)
                    .unwrap_or(crate::scene::GenProvider::OpenAi);
                let prompt = raw_op
                    .get("prompt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let model = raw_op
                    .get("model")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let note = raw_op
                    .get("note")
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                let ver = crate::scene::GenVersion {
                    id: crate::scene::new_node_uid(),
                    file: rel,
                    provider,
                    prompt,
                    model,
                    created_at_ms: crate::encoding::now_ms(),
                    note,
                };
                scene.nodes[id].push_gen_version(ver);
                touched.push(id);
            }
            "step_gen_version" => {
                let target = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] step_gen_version missing 'target'"))?;
                let id = resolve_target(scene, refs, target)?;
                let n = &mut scene.nodes[id];
                if let Some(index) = raw_op.get("index").and_then(Value::as_u64) {
                    if !n.select_gen_version(index as usize) {
                        return Err(format!(
                            "ops[{idx}] step_gen_version index {index} out of range"
                        ));
                    }
                } else if let Some(delta) = raw_op.get("delta").and_then(Value::as_i64) {
                    n.step_gen_version(delta as isize);
                }
                if let Some(keep) = raw_op.get("keep").and_then(Value::as_bool)
                    && let Some(gs) = &mut n.gen_stack
                {
                    gs.kept = keep;
                }
                touched.push(id);
            }
            "reattach_frame" => {
                let target = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] reattach_frame missing 'target'"))?;
                let id = resolve_target(scene, refs, target)?;
                let mode_str = raw_op
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("add-state");
                let mode = match mode_str.trim().to_ascii_lowercase().as_str() {
                    "replace-master" | "replace" => crate::components::ReattachMode::ReplaceMaster,
                    "keep-detached" | "keep" => crate::components::ReattachMode::KeepDetached,
                    _ => {
                        let st = raw_op
                            .get("state")
                            .and_then(Value::as_str)
                            .unwrap_or("hover")
                            .to_owned();
                        crate::components::ReattachMode::AddAsState(st)
                    }
                };
                crate::components::reattach_detached_frame(scene, id, mode, pack)?;
                touched.push(id);
            }
            "add_component_states" => {
                let comp = raw_op
                    .get("component")
                    .or_else(|| raw_op.get("componentId"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] add_component_states missing 'component'"))?;
                crate::components::ensure_interactive_states(scene, comp)?;
            }
            "set_motion" => {
                let target = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] set_motion missing 'target'"))?;
                let id = resolve_target(scene, refs, target)?;
                if let Some(list) = raw_op.get("transitions").or_else(|| raw_op.get("motion")) {
                    let trs: Vec<crate::components::MotionTransition> =
                        serde_json::from_value(list.clone())
                            .map_err(|e| format!("ops[{idx}] invalid motion transitions: {e}"))?;
                    scene.nodes[id].motion = trs.clone();
                    let cid = scene.nodes[id].instance.as_ref().map(|i| i.component_id.clone());
                    if let Some(cid) = cid
                        && let Some(def) = crate::components::find_component_mut(scene, &cid)
                    {
                        def.transitions = trs;
                    }
                } else if let Some(trig_s) = raw_op.get("trigger").and_then(Value::as_str) {
                    let trigger = match trig_s.trim().to_ascii_lowercase().as_str() {
                        "tap" | "click" => crate::components::MotionTrigger::Tap,
                        "press" | "pressed" => crate::components::MotionTrigger::Press,
                        "enter" => crate::components::MotionTrigger::Enter,
                        "exit" => crate::components::MotionTrigger::Exit,
                        "focus" => crate::components::MotionTrigger::Focus,
                        _ => crate::components::MotionTrigger::Hover,
                    };
                    let resolved_target_uid = if let Some(u) = raw_op
                        .get("targetFrameUid")
                        .or_else(|| raw_op.get("target_frame_uid"))
                        .and_then(Value::as_str)
                    {
                        Some(u.to_owned())
                    } else if let Some(ftok) = raw_op
                        .get("targetFrame")
                        .or_else(|| raw_op.get("target_frame"))
                        .and_then(Value::as_str)
                    {
                        let fid = resolve_target(scene, refs, ftok)?;
                        Some(scene.nodes[fid].ensure_uid().to_owned())
                    } else {
                        None
                    };
                    let mut set_vars = std::collections::BTreeMap::new();
                    if let Some(sv) = raw_op
                        .get("setVars")
                        .or_else(|| raw_op.get("set_vars"))
                        .and_then(Value::as_object)
                    {
                        for (k, v) in sv {
                            set_vars.insert(k.clone(), v.clone());
                        }
                    }
                    let tr = crate::components::MotionTransition {
                        id: crate::scene::new_node_uid(),
                        trigger,
                        from_state: raw_op.get("fromState").and_then(Value::as_str).unwrap_or("default").into(),
                        to_state: raw_op.get("toState").and_then(Value::as_str).unwrap_or("hover").into(),
                        target_frame_uid: resolved_target_uid,
                        spring_token: raw_op.get("springToken").and_then(Value::as_str).unwrap_or("snappy").into(),
                        duration_ms: raw_op.get("durationMs").and_then(Value::as_u64).unwrap_or(240) as u32,
                        delay_ms: raw_op.get("delayMs").and_then(Value::as_u64).unwrap_or(0) as u32,
                        stagger_ms: raw_op.get("staggerMs").and_then(Value::as_u64).unwrap_or(0) as u32,
                        visible: true,
                        set_vars,
                        toggle_var: raw_op
                            .get("toggleVar")
                            .or_else(|| raw_op.get("toggle_var"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        when: raw_op.get("when").and_then(Value::as_str).map(str::to_owned),
                        set_instance_state: raw_op
                            .get("setInstanceState")
                            .or_else(|| raw_op.get("set_instance_state"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                    };
                    scene.nodes[id].motion.push(tr.clone());
                    let cid = scene.nodes[id].instance.as_ref().map(|i| i.component_id.clone());
                    if let Some(cid) = cid
                        && let Some(def) = crate::components::find_component_mut(scene, &cid)
                    {
                        def.transitions.push(tr);
                    }
                }
                if let Some(sp) = raw_op.get("scrollPosition").and_then(Value::as_str) {
                    scene.nodes[id].scroll_position = match sp.trim().to_ascii_lowercase().as_str() {
                        "fixed" => crate::components::ScrollPosition::Fixed,
                        "sticky" => crate::components::ScrollPosition::Sticky,
                        _ => crate::components::ScrollPosition::Scroll,
                    };
                }
                touched.push(id);
            }
            "boolean_op" => {
                let op_name = raw_op
                    .get("operation")
                    .or_else(|| raw_op.get("mode"))
                    .and_then(Value::as_str)
                    .ok_or("boolean_op requires operation: union|subtract|intersect|exclude")?;
                let bop = crate::vector::BooleanOp::parse(op_name)
                    .ok_or("boolean_op operation must be union, subtract, intersect, or exclude")?;
                let targets = raw_op
                    .get("nodes")
                    .or_else(|| raw_op.get("targets"))
                    .and_then(Value::as_array)
                    .ok_or("boolean_op requires nodes: [uid, ...]")?;
                let mut ids = Vec::with_capacity(targets.len());
                for t in targets {
                    let q = t.as_str().ok_or("boolean_op nodes entries must be strings")?;
                    let id = resolve_target(scene, refs, q)?;
                    if scene.nodes[id].is_frame() {
                        return Err("boolean_op requires non-frame vector layers".into());
                    }
                    if !ids.contains(&id) {
                        ids.push(id);
                    }
                }
                if ids.len() < 2 {
                    return Err("boolean_op requires at least 2 vector layers".into());
                }
                let paths: Vec<kurbo::BezPath> =
                    ids.iter().map(|&id| scene.nodes[id].path()).collect();
                let (x, y, d) = crate::vector::boolean_many(&paths, bop)?;
                let base_id = ids[0];
                let mut merged = scene.nodes[base_id].clone();
                merged.uid = Some(crate::scene::new_node_uid());
                merged.name = raw_op
                    .get("label")
                    .or_else(|| raw_op.get("name"))
                    .and_then(Value::as_str)
                    .unwrap_or(&format!("{} shape", bop.label()))
                    .to_owned();
                merged.d = d;
                merged.x = x;
                merged.y = y;
                merged.scale = 1.0;
                merged.corner_radius = None;
                merged.text = None;
                merged.rotation_deg = 0.0;
                let insert_at = scene
                    .order
                    .iter()
                    .position(|&id| id == base_id)
                    .unwrap_or(scene.order.len());
                let new_id = scene.nodes.insert(merged);
                scene.order.insert(insert_at, new_id);
                touched.push(new_id);
                for old_id in ids {
                    scene.order.retain(|&id| id != old_id);
                    scene.nodes.remove(old_id);
                }
            }
            "outline_node" => {
                let q = raw_op
                    .get("target")
                    .or_else(|| raw_op.get("node"))
                    .and_then(Value::as_str)
                    .ok_or("outline_node requires target")?;
                let id = resolve_target(scene, refs, q)?;
                let node = &scene.nodes[id];
                let has_visible_fill = !node.fill.is_empty()
                    && !node.fill.eq_ignore_ascii_case("none")
                    && !node.fill.eq_ignore_ascii_case("transparent");
                if node.text.is_some() {
                    let (x, y, d) = crate::vector::outline_text(node, pack)?;
                    let fill = node.fill.clone();
                    let target = &mut scene.nodes[id];
                    target.x = x;
                    target.y = y;
                    target.scale = 1.0;
                    target.d = d;
                    target.fill = fill;
                    target.text = None;
                    target.text_box = None;
                    target.stroke = None;
                    target.strokes.clear();
                    target.corner_radius = None;
                    touched.push(id);
                } else if let Some(st) = node.stroke.clone() {
                    let (x, y, d) = crate::vector::outline_stroke(node)?;
                    if has_visible_fill {
                        // Preserve the underlying filled shape and emit the outlined stroke as a sibling above it.
                        let parent = node.parent;
                        let groups = node.groups.clone();
                        let stroke_name = format!("{} stroke", node.name);
                        let target = &mut scene.nodes[id];
                        target.stroke = None;
                        target.strokes.clear();
                        let mut stroke_node = Node::new("Path", x, y);
                        stroke_node.name = stroke_name;
                        stroke_node.parent = parent;
                        stroke_node.groups = groups;
                        stroke_node.fill = st.color;
                        stroke_node.d = d;
                        let insert_at = scene
                            .order
                            .iter()
                            .position(|&oid| oid == id)
                            .map(|p| p + 1)
                            .unwrap_or(scene.order.len());
                        let sid = scene.nodes.insert(stroke_node);
                        scene.order.insert(insert_at, sid);
                        touched.push(id);
                        touched.push(sid);
                    } else {
                        let target = &mut scene.nodes[id];
                        target.x = x;
                        target.y = y;
                        target.scale = 1.0;
                        target.d = d;
                        target.fill = st.color;
                        target.text = None;
                        target.stroke = None;
                        target.strokes.clear();
                        target.corner_radius = None;
                        touched.push(id);
                    }
                } else if !node.is_frame() && !node.d.trim().is_empty() {
                    // Already a filled vector path (e.g. from import_svg): treat idempotently.
                    touched.push(id);
                } else {
                    return Err("outline_node requires a text layer, stroked shape, or vector path".into());
                }
            }
            "set_mask" => {
                let q = raw_op
                    .get("target")
                    .or_else(|| raw_op.get("node"))
                    .and_then(Value::as_str)
                    .ok_or("set_mask requires target")?;
                let id = resolve_target(scene, refs, q)?;
                if scene.nodes[id].is_frame() {
                    return Err("Frames use clipContent; set_mask applies to vector shapes".into());
                }
                let is_mask = raw_op
                    .get("isMask")
                    .or_else(|| raw_op.get("is_mask"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                scene.nodes[id].is_mask = is_mask;
                touched.push(id);
            }
            "import_svg" => {
                let svg_owned = if let Some(s) = raw_op.get("svg").and_then(Value::as_str) {
                    s.to_owned()
                } else if let Some(p) = raw_op
                    .get("svgPath")
                    .or_else(|| raw_op.get("svg_path"))
                    .and_then(Value::as_str)
                {
                    let safe_p =
                        resolve_mcp_input_file(scene.root.as_deref(), p, 4 * 1024 * 1024)?;
                    let bytes = crate::encoding::read_file_bounded(&safe_p, 4 * 1024 * 1024)
                        .map_err(|e| format!("import_svg failed reading '{p}': {e}"))?;
                    String::from_utf8(bytes)
                        .map_err(|e| format!("import_svg '{p}' is not valid UTF-8: {e}"))?
                } else {
                    return Err("import_svg requires 'svg' string or 'svgPath'".into());
                };
                let svg = svg_owned.as_str();
                let snap = raw_op
                    .get("snapToTokens")
                    .or_else(|| raw_op.get("snap_to_tokens"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let preserve_strokes = raw_op
                    .get("preserveStrokes")
                    .or_else(|| raw_op.get("preserve_strokes"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let allow_srgb_gradients = raw_op
                    .get("allowSrgbGradients")
                    .or_else(|| raw_op.get("allow_srgb_gradients"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let strip_backdrop = raw_op
                    .get("stripBackdrop")
                    .or_else(|| raw_op.get("strip_backdrop"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let parent_id = raw_op
                    .get("parent")
                    .and_then(Value::as_str)
                    .map(|p| resolve_target(scene, refs, p))
                    .transpose()?;
                let dx = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let dy = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let target_w = raw_op.get("width").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
                let target_h = raw_op.get("height").and_then(Value::as_f64).filter(|v| v.is_finite() && *v > 0.0);
                let label_prefix = raw_op.get("label").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
                let (ids, _) = scene.import_figma_or_svg_with_options(
                    svg,
                    Some(&pack.palette),
                    snap,
                    preserve_strokes,
                    allow_srgb_gradients,
                    strip_backdrop,
                )?;
                let fit_transform = if target_w.is_some() || target_h.is_some() {
                    let mut u: Option<kurbo::Rect> = None;
                    for &id in &ids {
                        if let Some(n) = scene.nodes.get(id) {
                            let b = n.bounds();
                            u = Some(match u {
                                Some(acc) => acc.union(b),
                                None => b,
                            });
                        }
                    }
                    u.and_then(|rect| {
                        let rw = rect.width().max(1e-4);
                        let rh = rect.height().max(1e-4);
                        let s = match (target_w, target_h) {
                            (Some(w), Some(h)) => (w / rw).min(h / rh),
                            (Some(w), None) => w / rw,
                            (None, Some(h)) => h / rh,
                            (None, None) => 1.0,
                        };
                        (s.is_finite() && s > 0.0).then_some((rect.x0, rect.y0, s))
                    })
                } else {
                    None
                };
                let multi = ids.len() > 1;
                for (i, id) in ids.into_iter().enumerate() {
                    if let Some(n) = scene.nodes.get_mut(id) {
                        if let Some((ux0, uy0, s)) = fit_transform {
                            n.x = (n.x - ux0) * s + dx;
                            n.y = (n.y - uy0) * s + dy;
                            n.scale *= s;
                            if let Some(st) = n.stroke.as_mut() {
                                st.width *= s;
                            }
                        } else {
                            n.x += dx;
                            n.y += dy;
                        }
                        if let Some(lbl) = label_prefix {
                            n.name = if multi { format!("{lbl} {}", i + 1) } else { lbl.to_owned() };
                        }
                        if let Some(pid) = parent_id {
                            n.parent = Some(pid);
                        }
                    }
                    touched.push(id);
                }
            }
            "add_isometric" => {
                let parent_id = raw_op
                    .get("parent")
                    .or_else(|| raw_op.get("frame"))
                    .and_then(Value::as_str)
                    .map(|p| resolve_target(scene, refs, p))
                    .transpose()?;
                let dx = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let dy = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let frame_name = raw_op
                    .get("frameName")
                    .or_else(|| raw_op.get("frame_name"))
                    .or_else(|| raw_op.get("label"))
                    .and_then(Value::as_str);
                let overrides: Option<crate::isometric::IsoPaletteOverrides> =
                    match raw_op.get("palette") {
                        Some(v) if !v.is_null() => Some(
                            serde_json::from_value(v.clone())
                                .map_err(|e| format!("ops[{idx}] add_isometric invalid palette: {e}"))?,
                        ),
                        _ => None,
                    };
                let mat = if let Some(spec_val) = raw_op.get("spec").filter(|v| !v.is_null()) {
                    let mut spec: crate::isometric::IsoSpec =
                        serde_json::from_value(spec_val.clone())
                            .map_err(|e| format!("ops[{idx}] add_isometric invalid spec: {e}"))?;
                    if let Some(ov) = overrides {
                        spec.palette = Some(ov);
                    }
                    if let Some(fname) = frame_name {
                        spec.frame_name = Some(fname.to_owned());
                    }
                    crate::isometric::materialize_spec(scene, pack, &spec, parent_id, [dx, dy])?
                } else if let Some(svg) = raw_op.get("svg").and_then(Value::as_str) {
                    crate::isometric::materialize_svg(
                        scene,
                        pack,
                        svg,
                        overrides.as_ref(),
                        parent_id,
                        frame_name,
                        [dx, dy],
                    )?
                } else {
                    return Err(format!("ops[{idx}] add_isometric requires 'spec' or 'svg'"));
                };
                touched.push(mat.frame_id);
                touched.extend_from_slice(&mat.node_ids);
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                    refs.insert(r.to_owned(), mat.frame_id);
                }
            }
            "sync_libraries" => {
                let root = scene
                    .root
                    .as_deref()
                    .ok_or("Project root unavailable for library sync")?
                    .to_path_buf();
                if let Some(add_path) = raw_op.get("addPath").and_then(Value::as_str) {
                    let lib_name = raw_op
                        .get("name")
                        .and_then(Value::as_str)
                        .map(str::to_owned)
                        .or_else(|| {
                            Path::new(add_path)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                        })
                        .unwrap_or_else(|| "Library".into());
                    if !scene.libraries.iter().any(|l| l.path == add_path) {
                        scene.libraries.push(crate::scene::LinkedLibrary {
                            id: crate::scene::new_node_uid(),
                            name: lib_name,
                            path: add_path.to_owned(),
                            sync_style: raw_op.get("syncStyle").and_then(Value::as_bool).unwrap_or(true),
                            sync_components: raw_op
                                .get("syncComponents")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                            sync_moodboard: raw_op
                                .get("syncMoodboard")
                                .and_then(Value::as_bool)
                                .unwrap_or(false),
                            last_synced_ms: 0,
                        });
                    }
                }
                crate::branches::sync_linked_libraries(&root, scene, pack)?;
            }
            "set_slate_hints" => {
                let light_deg = raw_op
                    .get("lightDeg")
                    .or_else(|| raw_op.get("light_deg"))
                    .and_then(Value::as_f64);
                let safe_margin_px = raw_op
                    .get("safeMarginPx")
                    .or_else(|| raw_op.get("safe_margin_px"))
                    .and_then(Value::as_f64);
                let aspect = raw_op.get("aspect").and_then(Value::as_str);
                pack.set_slate_hints(light_deg, safe_margin_px, aspect);
            }
            "create_component" => {
                let name = raw_op.get("name").and_then(Value::as_str);
                let (comp_id, inst_id) = if let Some(arr) = raw_op
                    .get("fromFrames")
                    .or_else(|| raw_op.get("from_frames"))
                    .and_then(Value::as_array)
                {
                    let mut fids = Vec::with_capacity(arr.len());
                    for tok in arr {
                        let s = tok.as_str().ok_or("fromFrames items must be strings")?;
                        fids.push(resolve_target(scene, refs, s)?);
                    }
                    let vprop = raw_op
                        .get("variantProp")
                        .or_else(|| raw_op.get("variant_prop"))
                        .and_then(Value::as_str)
                        .unwrap_or("variant");
                    components::create_from_frames(
                        scene,
                        &fids,
                        name.unwrap_or("Component"),
                        vprop,
                        pack,
                    )?
                } else {
                    let tok = raw_op
                        .get("frame")
                        .or_else(|| raw_op.get("target"))
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("ops[{idx}] create_component missing 'frame' or 'fromFrames'"))?;
                    let fid = resolve_target(scene, refs, tok)?;
                    components::create_from_frame(scene, fid, name, pack)?
                };
                if let Some(def) = components::find_component_mut(scene, &comp_id) {
                    apply_component_meta(def, raw_op)?;
                    def.rev += 1;
                }
                components::sync_instances(scene, pack)?;
                touched.push(inst_id);
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                    refs.insert(r.to_owned(), inst_id);
                }
            }
            "update_component" => {
                let cid = raw_op
                    .get("componentId")
                    .or_else(|| raw_op.get("component_id"))
                    .or_else(|| raw_op.get("target"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] update_component missing 'componentId'"))?;
                let def = components::find_component_mut(scene, cid)
                    .ok_or_else(|| format!("Component not found: '{cid}'"))?;
                if let Some(name) = raw_op.get("name").and_then(Value::as_str)
                    && !name.trim().is_empty()
                {
                    def.name = name.trim().to_owned();
                }
                apply_component_meta(def, raw_op)?;
                if let Some(patches_v) = raw_op.get("templatePatches").or_else(|| raw_op.get("patches")) {
                    let patches: std::collections::BTreeMap<String, NodePatch> =
                        serde_json::from_value(patches_v.clone())
                            .map_err(|e| format!("Invalid templatePatches: {e}"))?;
                    for (part_id, patch) in &patches {
                        components::patch_part(def, part_id, patch, pack)
                            .map_err(|e| format!("ops[{idx}] update_component: {e}"))?;
                    }
                }
                def.rev += 1;
                components::sync_instances(scene, pack)?;
            }
            "duplicate_node" => {
                let target_tok = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] duplicate_node missing 'target'"))?;
                let src_id = resolve_target(scene, refs, target_tok)?;
                if raw_op.get("asAlternative").and_then(Value::as_bool)==Some(true) {
                    if scene.nodes[src_id].parent.is_some() || !scene.nodes[src_id].is_frame() {
                        return Err("Choose a top-level frame for an alternative".into());
                    }
                    let (mut next, copies, roots) = crate::variation::beside(scene,scene.clone(),&[src_id])?;
                    let root = roots[0];
                    if let Some(label) = raw_op.get("label").and_then(Value::as_str) {
                        next.nodes[root].frame_title = Some(label.to_owned());
                    }
                    if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                        refs.insert(r.to_owned(),root);
                    }
                    *scene = next;
                    touched.extend(copies);
                    continue;
                }
                let scope = scene.scope(&[src_id]);
                let src_root = &scene.nodes[src_id];
                let dx = raw_op
                    .get("dx")
                    .and_then(Value::as_f64)
                    .unwrap_or_else(|| {
                        raw_op
                            .get("x")
                            .and_then(Value::as_f64)
                            .map(|nx| nx - src_root.x)
                            .unwrap_or(src_root.bounds().width() + 48.0)
                    });
                let dy = raw_op
                    .get("dy")
                    .and_then(Value::as_f64)
                    .unwrap_or_else(|| {
                        raw_op
                            .get("y")
                            .and_then(Value::as_f64)
                            .map(|ny| ny - src_root.y)
                            .unwrap_or(0.0)
                    });
                let mut id_map: HashMap<Id, Id> = HashMap::new();
                for &old_id in &scope {
                    let mut cloned = scene.nodes[old_id].clone();
                    cloned.uid = Some(crate::scene::new_node_uid());
                    cloned.x += dx;
                    cloned.y += dy;
                    if old_id == src_id
                        && let Some(lbl) = raw_op.get("label").and_then(Value::as_str)
                    {
                        if cloned.is_frame() {
                            cloned.frame_title = Some(lbl.to_owned());
                        } else if lbl != "Frame" {
                            cloned.name = lbl.to_owned();
                        }
                    }
                    if let Some(old_p) = cloned.parent
                        && let Some(&new_p) = id_map.get(&old_p)
                    {
                        cloned.parent = Some(new_p);
                    }
                    let new_id = scene.add(cloned);
                    id_map.insert(old_id, new_id);
                    touched.push(new_id);
                }
                if let Some(&new_root) = id_map.get(&src_id) {
                    if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                        refs.insert(r.to_owned(), new_root);
                    }
                    if scene.nodes[new_root].flow.is_some() {
                        reflow_frames.push(new_root);
                    }
                }
            }
            "insert_instance" => {
                let cid = raw_op
                    .get("componentId")
                    .or_else(|| raw_op.get("component_id"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] insert_instance missing 'componentId'"))?;
                let x = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let parent = if let Some(ptok) = raw_op.get("parent").and_then(Value::as_str) {
                    let pid = resolve_target(scene, refs, ptok)?;
                    if !scene.nodes[pid].is_frame() {
                        return Err(format!("Parent '{ptok}' is not a Frame"));
                    }
                    Some(pid)
                } else {
                    None
                };
                let mut props = parse_prop_map(raw_op.get("props"))?;
                if let Some(v) = raw_op.get("variant").and_then(Value::as_str) {
                    let vkey = components::find_component(scene, cid)
                        .and_then(|d| {
                            d.variants
                                .first()
                                .and_then(|r| r.when.keys().next().cloned())
                        })
                        .unwrap_or_else(|| "variant".to_owned());
                    props
                        .entry(vkey)
                        .or_insert_with(|| PropValue::Text(v.to_owned()));
                }
                let id = components::insert_instance(scene, cid, x, y, parent, props, pack)?;
                if let Some(lbl) = raw_op.get("label").and_then(Value::as_str)
                    && let Some(n) = scene.nodes.get_mut(id)
                {
                    if n.is_frame() {
                        n.frame_title = Some(lbl.to_owned());
                    } else if lbl != "Frame" {
                        n.name = lbl.to_owned();
                    }
                }
                touched.push(id);
                if let Some(p) = parent
                    && scene.nodes[p].flow.is_some()
                {
                    reflow_frames.push(p);
                }
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str) {
                    refs.insert(r.to_owned(), id);
                }
            }
            "set_instance_props" => {
                let tok = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] set_instance_props missing 'target'"))?;
                let id = resolve_target(scene, refs, tok)?;
                let props = parse_prop_map(raw_op.get("props"))?;
                let declared_break = raw_op.get("declaredBreak").map(|v| {
                    if v.is_null() {
                        None
                    } else {
                        v.as_str().map(str::to_owned)
                    }
                });
                components::set_instance_props(scene, id, props, declared_break, pack)?;
                touched.push(id);
            }
            "reset_instance" => {
                let tok = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] reset_instance missing 'target'"))?;
                let id = resolve_target(scene, refs, tok)?;
                components::reset_instance(scene, id, pack)?;
                touched.push(id);
            }
            "push_overrides" => {
                let tok = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] push_overrides missing 'target'"))?;
                let id = resolve_target(scene, refs, tok)?;
                components::push_overrides_to_master(scene, id, pack)?;
                touched.push(id);
            }
            "detach_instance" => {
                let tok = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] detach_instance missing 'target'"))?;
                let id = resolve_target(scene, refs, tok)?;
                components::detach_instance(scene, id)?;
                touched.push(id);
            }
            "reset_slot" => {
                let tok = raw_op
                    .get("target")
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] reset_slot missing 'target'"))?;
                let id = resolve_target(scene, refs, tok)?;
                components::reset_slot(scene, id, pack)?;
                touched.push(id);
            }
            "instantiate_vessel" => {
                let vessel_id = raw_op
                    .get("vesselId")
                    .or_else(|| raw_op.get("vessel_id"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| format!("ops[{idx}] instantiate_vessel missing 'vesselId'"))?;
                if crate::starter_layouts::is_starter(vessel_id) {
                    let relative = raw_op.get("relative").and_then(Value::as_bool).unwrap_or(ctx.relative_to_parent);
                    let origin = match raw_op.get("parent").and_then(Value::as_str) {
                        Some(tok) if relative => {
                            let pid = resolve_target(scene, refs, tok)?;
                            (scene.nodes[pid].x, scene.nodes[pid].y)
                        }
                        _ => (0.0, 0.0),
                    };
                    let made = crate::starter_layouts::lower(scene, pack, raw_op, origin)
                        .map_err(|e| format!("ops[{idx}] {e}"))?;
                    let applied = apply_ops(
                        scene, pack, &made.ops, refs, staged_images, staged_fonts, sync_bank, touched, warnings, ctx,
                    );
                    // The starter ran its own ops; errors still belong to this one.
                    applied.map_err(|e| format!("ops[{idx}] {vessel_id}: {e}"))?;
                    let accent = raw_op.get("accent").and_then(Value::as_str).unwrap_or("accent");
                    for area in &made.svg_areas {
                        crate::starter_layouts::settle_svg(scene, pack, refs[area], accent);
                    }
                    warnings.extend(made.warnings);
                    ctx.starters.push(made.report);
                    continue;
                }
                let x = raw_op.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let y = raw_op.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let dataset = if let Some(ds_val) = raw_op.get("dataset") {
                    Some(
                        serde_json::from_value::<crate::vessels::Dataset>(ds_val.clone())
                            .map_err(|e| format!("ops[{idx}] invalid dataset: {e}"))?,
                    )
                } else if let Some(csv) = raw_op.get("csv").and_then(Value::as_str) {
                    let id = raw_op
                        .get("datasetId")
                        .and_then(Value::as_str)
                        .unwrap_or("bound-csv");
                    let title = raw_op
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or("Bound Data");
                    let unit = raw_op.get("unit").and_then(Value::as_str).unwrap_or("units");
                    let period = raw_op
                        .get("period")
                        .and_then(Value::as_str)
                        .unwrap_or("current");
                    let agg = raw_op
                        .get("aggregationId")
                        .and_then(Value::as_str)
                        .unwrap_or("exact");
                    Some(crate::vessels::Dataset::from_csv(
                        id,
                        title,
                        unit,
                        period,
                        agg,
                        crate::vessels::ChartKind::SmallMultiples,
                        csv,
                    )?)
                } else {
                    None
                };
                let pre_flight = raw_op
                    .get("preFlight")
                    .or_else(|| raw_op.get("pre_flight"))
                    .map(|v| {
                        serde_json::from_value::<crate::vessels::PreFlightContract>(v.clone())
                            .map_err(|e| format!("ops[{idx}] invalid preFlight: {e}"))
                    })
                    .transpose()?;
                let created = crate::vessels::instantiate_vessel(
                    scene,
                    pack,
                    vessel_id,
                    (x, y),
                    crate::vessels::InstantiateOptions {
                        title: raw_op.get("title").and_then(Value::as_str).map(str::to_owned),
                        subtitle: raw_op
                            .get("subtitle")
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        declared_break: raw_op
                            .get("declaredBreak")
                            .or_else(|| raw_op.get("declared_break"))
                            .and_then(Value::as_str)
                            .map(str::to_owned),
                        dataset,
                        pre_flight,
                    },
                )?;
                touched.extend_from_slice(&created);
                if let Some(r) = raw_op.get("ref").and_then(Value::as_str)
                    && let Some(&first) = created.first()
                {
                    refs.insert(r.to_owned(), first);
                }
            }
            "bind_dataset" => {
                let ds = if let Some(csv) = raw_op.get("csv").and_then(Value::as_str) {
                    let id = raw_op
                        .get("id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| format!("ops[{idx}] bind_dataset missing 'id'"))?;
                    let title = raw_op.get("title").and_then(Value::as_str).unwrap_or(id);
                    let unit = raw_op.get("unit").and_then(Value::as_str).unwrap_or("");
                    let period = raw_op.get("period").and_then(Value::as_str).unwrap_or("");
                    let agg = raw_op
                        .get("aggregationId")
                        .and_then(Value::as_str)
                        .unwrap_or("");
                    let kind = raw_op
                        .get("chartKind")
                        .map(|v| serde_json::from_value::<crate::vessels::ChartKind>(v.clone()))
                        .transpose()
                        .map_err(|e| format!("ops[{idx}] invalid chartKind: {e}"))?
                        .unwrap_or(crate::vessels::ChartKind::SmallMultiples);
                    crate::vessels::Dataset::from_csv(id, title, unit, period, agg, kind, csv)?
                } else {
                    let ds_val = raw_op.get("dataset").unwrap_or(raw_op);
                    serde_json::from_value::<crate::vessels::Dataset>(ds_val.clone())
                        .map_err(|e| format!("ops[{idx}] invalid dataset: {e}"))?
                };
                let ds_id = ds.id.clone();
                crate::vessels::upsert_dataset(scene, ds);
                if let Some(tok) = raw_op.get("target").and_then(Value::as_str) {
                    let id = resolve_target(scene, refs, tok)?;
                    scene.nodes[id].dataset_id = Some(ds_id);
                    touched.push(id);
                }
            }
            "set_deck_manifest" => {
                let contract_val = raw_op.get("preFlight").unwrap_or(raw_op);
                let contract = serde_json::from_value::<crate::vessels::PreFlightContract>(
                    contract_val.clone(),
                )
                .map_err(|e| format!("ops[{idx}] invalid set_deck_manifest: {e}"))?;
                scene.deck_manifest = Some(contract);
            }
            "sync_taste_bank" => {
                if scene.root.is_none() {
                    return Err("sync_taste_bank requires a saved project directory".into());
                }
                *sync_bank = true;
            }
            other => return Err(format!("Unsupported op '{other}' at ops[{idx}]")),
        }
    }

    if typography_dirty {
        for n in scene.nodes.values_mut() {
            if let Some(t) = &n.text {
                let (d, tb) = t.outline_with_box(pack)?;
                n.d = d;
                n.text_box = Some(tb);
            }
        }
    }
    if !scene.components.is_empty() {
        components::sync_instances(scene, pack)?;
    }
    reflow_frames.sort_unstable();
    reflow_frames.dedup();
    for fid in reflow_frames {
        if scene.nodes.get(fid).is_some_and(|n| n.is_frame() && n.flow.is_some()) {
            arrangement::reflow(scene, fid)?;
        }
    }
    Ok(())
}

fn parse_prop_map(v: Option<&Value>) -> Result<std::collections::BTreeMap<String, PropValue>, String> {
    let Some(val) = v else {
        return Ok(std::collections::BTreeMap::new());
    };
    serde_json::from_value(val.clone()).map_err(|e| format!("Invalid component props map: {e}"))
}

fn apply_component_meta(def: &mut components::ComponentDef, raw_op: &Value) -> Result<(), String> {
    if let Some(fc) = raw_op.get("frameClass").or_else(|| raw_op.get("frame_class")) {
        def.frame_class = if fc.is_null() {
            None
        } else {
            Some(match fc.as_str().unwrap_or("") {
                "message" => FrameClass::Message,
                "reading" => FrameClass::Reading,
                other => return Err(format!("Unknown frameClass '{other}' (use message or reading)")),
            })
        };
    }
    if let Some(cl) = raw_op.get("codeLink").or_else(|| raw_op.get("code_link")) {
        def.code_link = if cl.is_null() {
            None
        } else {
            Some(serde_json::from_value::<CodeLink>(cl.clone()).map_err(|e| format!("Invalid codeLink: {e}"))?)
        };
    }
    if let Some(dq) = raw_op.get("disqualifier") {
        def.disqualifier = if dq.is_null() {
            None
        } else {
            dq.as_str().map(str::to_owned)
        };
    }
    if let Some(pv) = raw_op.get("props") {
        def.props = serde_json::from_value::<Vec<PropDef>>(pv.clone())
            .map_err(|e| format!("Invalid component props: {e}"))?;
    }
    if let Some(vv) = raw_op.get("variants") {
        def.variants = serde_json::from_value::<Vec<VariantRule>>(vv.clone())
            .map_err(|e| format!("Invalid component variants: {e}"))?;
    }
    if let Some(sv) = raw_op.get("slots") {
        def.slots = serde_json::from_value::<Vec<SlotDef>>(sv.clone())
            .map_err(|e| format!("Invalid component slots: {e}"))?;
    }
    Ok(())
}

fn describe_components(scene: &Scene) -> Vec<Value> {
    scene
        .components
        .iter()
        .map(|c| {
            json!({
                "id": c.id,
                "name": c.name,
                "rev": c.rev,
                "frameClass": c.frame_class,
                "codeLink": c.code_link,
                "disqualifier": c.disqualifier,
                "props": c.props,
                "variants": c.variants,
                "slots": c.slots,
                "instanceCount": components::instance_count(scene, &c.id),
            })
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NodesView {
    Changed,
    Summary,
    None,
    All,
}

fn parse_nodes_view(val: Option<&Value>, default: NodesView) -> Result<NodesView, String> {
    let Some(v) = val else {
        return Ok(default);
    };
    if v.is_null() {
        return Ok(default);
    }
    if let Some(b) = v.as_bool() {
        return Ok(if b { NodesView::All } else { NodesView::None });
    }
    match v.as_str().map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("changed") | Some("touched") | Some("delta") => Ok(NodesView::Changed),
        Some("summary") | Some("compact") => Ok(NodesView::Summary),
        Some("none") | Some("off") => Ok(NodesView::None),
        Some("all") | Some("full") => Ok(NodesView::All),
        _ => Err("Invalid 'nodes' view (use 'changed', 'summary', 'none', or 'all')".into()),
    }
}

fn describe_node_compact(scene: &Scene, id: Id) -> Option<Value> {
    let n = scene.nodes.get(id)?;
    let kind = if n.is_frame() {
        "frame"
    } else if n.text.is_some() {
        "text"
    } else {
        "shape"
    };
    let mut val = json!({
        "id": node_id_str(id),
        "uid": n.uid,
        "label": n.label(),
        "kind": kind,
        "parent": n.parent.map(node_id_str),
        "bounds": BoundsRect::from(n.bounds()),
    });
    if let Some(t) = &n.text
        && let Some(map) = val.as_object_mut()
    {
        map.insert("role".into(), json!(t.role));
    }
    Some(val)
}

fn describe_nodes_filtered(
    scene: &Scene,
    pack: &StylePack,
    view: NodesView,
    touched: Option<&[Id]>,
    offset: usize,
    limit: Option<usize>,
) -> Vec<Value> {
    match view {
        NodesView::None => Vec::new(),
        NodesView::Summary => {
            let iter = scene.order.iter().copied().skip(offset);
            let ids: Vec<Id> = match limit {
                Some(l) => iter.take(l).collect(),
                None => iter.collect(),
            };
            ids.into_iter()
                .filter_map(|id| describe_node_compact(scene, id))
                .collect()
        }
        NodesView::Changed => {
            let Some(t_ids) = touched else {
                return describe_nodes(scene, pack);
            };
            let set: std::collections::HashSet<Id> = t_ids.iter().copied().collect();
            let iter = scene.order.iter().copied().filter(|id| set.contains(id)).skip(offset);
            let ids: Vec<Id> = match limit {
                Some(l) => iter.take(l).collect(),
                None => iter.collect(),
            };
            ids.into_iter()
                .filter_map(|id| describe_single_node(scene, id, pack))
                .collect()
        }
        NodesView::All => {
            let iter = scene.order.iter().copied().skip(offset);
            let ids: Vec<Id> = match limit {
                Some(l) => iter.take(l).collect(),
                None => iter.collect(),
            };
            ids.into_iter()
                .filter_map(|id| describe_single_node(scene, id, pack))
                .collect()
        }
    }
}

fn describe_nodes(scene: &Scene, pack: &StylePack) -> Vec<Value> {
    scene
        .order
        .iter()
        .filter_map(|&id| describe_single_node(scene, id, pack))
        .collect()
}

fn describe_single_node(scene: &Scene, id: Id, pack: &StylePack) -> Option<Value> {
    let n = scene.nodes.get(id)?;
    let b = BoundsRect::from(n.bounds());
    let resolved = pack.palette.get(&n.fill).unwrap_or(&n.fill);
    let kind = if n.is_frame() {
        "frame"
    } else if n.text.is_some() {
        "text"
    } else {
        "shape"
    };
    let flow_json = n.flow.as_ref().map(|f| {
        json!({
            "axis": match f.axis { Axis::Horizontal => "horizontal", Axis::Vertical => "vertical" },
            "gap": f.gap,
            "padding": f.padding,
            "paddingSides": f.padding_sides,
            "align": match f.align { Cross::Start => "start", Cross::Center => "center", Cross::End => "end", Cross::Stretch => "stretch" },
            "justify": match f.justify {
                Justify::Start => "start",
                Justify::Center => "center",
                Justify::End => "end",
                Justify::SpaceBetween => "space_between",
            },
            "wrap": f.wrap,
            "hug": f.hug,
        })
    });
    let mut val = json!({
        "id": node_id_str(id),
        "uid": n.uid,
        "label": n.label(),
        "kind": kind,
        "parent": n.parent.map(node_id_str),
        "bounds": b,
        "fill": n.fill,
        "resolvedHex": resolved,
        "blend": n.blend,
        "finish": n.finish.name(),
        "shader": n.finish.name(),
        "shaderParams": if n.shader_params.is_default() { Value::Null } else { json!(n.shader_params) },
        "lightDeg": n.light_deg,
        "clearancePx": n.clearance_px,
        "cornerRadius": n.corner_radius,
        "stroke": n.stroke,
        "opacity": n.opacity,
        "shadow": n.shadow,
        "rotationDeg": n.rotation_deg,
        "hidden": n.hidden,
        "locked": n.locked,
        "clipContent": n.clip_content,
        "isMask": n.is_mask,
        "vesselId": n.vessel_id,
        "datasetId": n.dataset_id,
        "provenance": n.provenance,
        "tastePins": if n.taste_pins.is_empty() { Value::Null } else { json!(n.taste_pins) },
        "image": n.image,
        "instance": n.instance,
        "partId": n.part_id,
        "slotId": n.slot_id,
        "frameClass": n.frame_class,
        "draft": n.draft,
        "declaredBreak": n.declared_break,
        "hasFlow": n.flow.is_some(),
        "flow": flow_json,
    });
    if let Some(map) = val.as_object_mut() {
        if let Some(m) = n.active_mesh() {
            map.insert("mesh".into(), m.summary());
        }
        if let Some(t) = &n.text {
            map.insert(
                "text".into(),
                json!({
                    "content": t.content,
                    "role": t.role,
                    "family": t.family,
                    "overrides": t.overrides,
                }),
            );
        }
        if n.trim_start > 1e-4 || n.trim_end < 1.0 - 1e-4 {
            map.insert("trimStart".into(), json!(n.trim_start));
            map.insert("trimEnd".into(), json!(n.trim_end));
        }
        if n.explore {
            map.insert("explore".into(), json!(true));
        }
        if n.section {
            map.insert("section".into(), json!(true));
        }
        if n.winner {
            map.insert("winner".into(), json!(true));
        }
        if let Some(df) = &n.detached_from {
            map.insert("detachedFrom".into(), json!(df));
        }
        if !n.motion.is_empty() {
            map.insert("motion".into(), json!(n.motion));
        }
        if n.scroll_position != crate::components::ScrollPosition::Scroll {
            map.insert("scrollPosition".into(), json!(n.scroll_position));
        }
        if let Some(gs) = &n.gen_stack {
            map.insert("genStack".into(), json!(gs));
        }
        if !n.fills.is_empty() {
            map.insert("fills".into(), json!(n.fills));
        }
        if !n.strokes.is_empty() {
            map.insert("strokes".into(), json!(n.strokes));
        }
        if !n.effects.is_empty() {
            map.insert("effects".into(), json!(n.effects));
        }
    }
    Some(val)
}

fn refs_to_json(refs: &HashMap<String, Id>) -> Value {
    let mut map = serde_json::Map::new();
    for (k, &id) in refs {
        map.insert(k.clone(), Value::String(node_id_str(id)));
    }
    Value::Object(map)
}

fn resource_list() -> Value {
    json!([
        {
            "uri": "atomic://docs/index",
            "name": "Atomic MCP Docs Index (Start Here)",
            "description": "Light 20/80 progressive-disclosure router (<1.2 KB). Read first to pick ONLY the doc slice needed for your task.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://docs/onboarding",
            "name": "Atomic Brand & Style Onboarding",
            "description": "StyleOnboarding, 5 polarity axes, vessel-style-tile, checkDivergence, and de-claude banlist.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://docs/review",
            "name": "Atomic Visual QA & 3-Mode Decision Compute",
            "description": "Local <1 ms lint, returnPng: \"on_fail\", 1-rev binary gate, and BYO Key / Hosted Pass / Off SOTA fallback.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://docs/handoff",
            "name": "Atomic Cross-Stack Handoff & Exports",
            "description": "6-stack handoff bundles (incl. three-js), local fonts/, motion-manifest.v1.json, storyboard.v1.json, and video/interactive exports.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://docs/mcp-reference",
            "name": "Atomic MCP Reference",
            "description": "Complete Atomic MCP tool, operation, and parameter reference embedded in the binary.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://docs/workflows",
            "name": "Atomic Agent Workflows & Safety",
            "description": "Strict authoring loop, Taste Pins, branches, Page Groups, threadId provenance, and offline-first invariants.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://docs/vessels",
            "name": "Atomic 97/3 Structural Vessels Catalog",
            "description": "Machine-readable catalog of the 12 bundled structural vessels including 5 Landing Vessels and project lifecycle rows.",
            "mimeType": "application/json"
        },
        {
            "uri": "atomic://docs/ops",
            "name": "Atomic MCP Ops Reference",
            "description": "Verified JSON field schemas and examples for all 40 atomic_create/atomic_edit ops.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://docs/shaders-and-motion",
            "name": "Atomic Shaders, Glow & Motion Recipes",
            "description": "Verified recipes for GPU glow/bloom, shaders, alpha hex, live {token.*} text, and MP4/ProRes 4444 motion.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://docs/board-and-flows",
            "name": "Atomic Moodboard, Pages, Branches & Flows",
            "description": "Reference for FlowScript, Phase 1 Flow Lint, atomic_board, multi-page projects, taste-pinned branches, prototypes, and exports.",
            "mimeType": "text/markdown"
        },
        {
            "uri": "atomic://skills/index",
            "name": "Atomic Enabled Skills Index",
            "description": "Dynamic Markdown index of currently enabled bundled and custom craft skills in Atomic's local skills folder.",
            "mimeType": "text/markdown"
        }
    ])
}

fn read_resource_with_skills_dir(uri: &str, skills_cfg: Option<&Path>) -> Result<Value, String> {
    let (mime, text) = match uri {
        "atomic://docs/index" => ("text/markdown", DOC_INDEX.to_owned()),
        "atomic://docs/onboarding" => ("text/markdown", DOC_ONBOARDING.to_owned()),
        "atomic://docs/review" => ("text/markdown", DOC_REVIEW.to_owned()),
        "atomic://docs/handoff" => ("text/markdown", DOC_HANDOFF.to_owned()),
        "atomic://docs/mcp-reference" => ("text/markdown", DOC_MCP_REFERENCE.to_owned()),
        "atomic://docs/workflows" => ("text/markdown", DOC_WORKFLOWS.to_owned()),
        "atomic://docs/vessels" => ("application/json", crate::vessels::catalog_json_pretty()),
        "atomic://docs/ops" => ("text/markdown", DOC_OPS_REFERENCE.to_owned()),
        "atomic://docs/shaders-and-motion" => ("text/markdown", DOC_SHADERS_MOTION.to_owned()),
        "atomic://docs/board-and-flows" => ("text/markdown", DOC_BOARD_FLOWS.to_owned()),
        "atomic://skills/index" => {
            let body = match skills_cfg {
                Some(dir) => crate::skills::render_skills_index_in(dir)?,
                None => crate::skills::render_skills_index_in(&crate::skills::config_dir()?)?,
            };
            ("text/markdown", body)
        }
        other if other.starts_with("atomic://skills/") => {
            let id = &other["atomic://skills/".len()..];
            let body = match skills_cfg {
                Some(dir) => crate::skills::read_skill_in(dir, id)?,
                None => crate::skills::read_skill(id)?,
            };
            ("text/markdown", body)
        }
        other => return Err(format!("Unknown resource URI: {other}")),
    };
    Ok(json!([{
        "uri": uri,
        "mimeType": mime,
        "text": text,
    }]))
}

fn scan_frontend_repo(raw_path: &Path) -> Result<Value, String> {
    use std::collections::{BTreeMap, BTreeSet};

    const MAX_DEPTH: usize = 2;
    const MAX_FILES_INSPECTED: usize = 48;
    const MAX_FILE_BYTES: u64 = 256 * 1024;
    const MAX_CSS_VARS: usize = 128;
    const MAX_HEX_COLORS: usize = 64;
    const SKIP_DIRS: &[&str] = &[
        "node_modules",
        ".git",
        "target",
        "dist",
        "build",
        ".next",
        ".nuxt",
        "DerivedData",
    ];
    const STYLE_FILES: &[&str] = &[
        "tokens.css",
        "globals.css",
        "app.css",
        "index.css",
        "styles.css",
        "tailwind.config.js",
        "tailwind.config.ts",
        "tailwind.config.mjs",
        "tailwind.config.cjs",
        "theme.json",
        "style.json",
    ];

    if crate::encoding::is_unc_or_device_path(raw_path) {
        return Err(format!(
            "UNC or device paths are not allowed for scan_frontend: {}",
            raw_path.display()
        ));
    }
    check_outside_path(&lexical_clean(raw_path))?;
    let root_meta = fs::symlink_metadata(raw_path)
        .map_err(|e| format!("Cannot inspect scan_frontend path {}: {e}", raw_path.display()))?;
    if root_meta.file_type().is_symlink() {
        return Err(format!(
            "Refusing symlink root directory for scan_frontend: {}",
            raw_path.display()
        ));
    }
    if !root_meta.is_dir() {
        return Err(format!(
            "scan_frontend path must be a directory: {}",
            raw_path.display()
        ));
    }
    let canonical_root = fs::canonicalize(raw_path)
        .map_err(|e| format!("Cannot canonicalize {}: {e}", raw_path.display()))?;

    let mut stacks: BTreeSet<String> = BTreeSet::new();
    let mut css_variables: BTreeMap<String, String> = BTreeMap::new();
    let mut hex_colors: BTreeSet<String> = BTreeSet::new();
    let mut fonts: Vec<String> = Vec::new();
    let mut scanned_files: Vec<String> = Vec::new();
    let mut saw_css_file = false;

    // Bounded BFS up to MAX_DEPTH with deterministic sorted traversal.
    let mut queue: std::collections::VecDeque<(PathBuf, usize)> = std::collections::VecDeque::new();
    queue.push_back((raw_path.to_path_buf(), 0));

    while let Some((dir, depth)) = queue.pop_front() {
        if scanned_files.len() >= MAX_FILES_INSPECTED {
            break;
        }
        let Ok(rd) = fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();

        for path in entries {
            if scanned_files.len() >= MAX_FILES_INSPECTED {
                break;
            }
            if crate::encoding::is_unc_or_device_path(&path) || is_private_folder(&path) {
                continue;
            }
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if meta.is_dir() {
                if depth < MAX_DEPTH && !SKIP_DIRS.iter().any(|s| s.eq_ignore_ascii_case(name)) {
                    if let Ok(canon_dir) = fs::canonicalize(&path)
                        && canon_dir.starts_with(&canonical_root)
                    {
                        queue.push_back((path, depth + 1));
                    }
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }
            let Ok(canon_file) = fs::canonicalize(&path) else {
                continue;
            };
            if !canon_file.starts_with(&canonical_root) {
                continue;
            }
            let rel = canon_file
                .strip_prefix(&canonical_root)
                .unwrap_or(&canon_file)
                .to_string_lossy()
                .replace('\\', "/");

            let lower_name = name.to_ascii_lowercase();
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|e| e.to_ascii_lowercase())
                .unwrap_or_default();

            if matches!(ext.as_str(), "ttf" | "otf" | "woff2") {
                if fonts.len() < 32 {
                    fonts.push(rel);
                }
                continue;
            }

            let is_manifest =
                depth == 0 && matches!(lower_name.as_str(), "package.json" | "package.swift" | "cargo.toml");
            let is_style_file = STYLE_FILES.iter().any(|f| lower_name == *f)
                || matches!(
                    rel.to_ascii_lowercase().as_str(),
                    "src/index.css" | "src/app.css" | "app/globals.css"
                )
                || ext == "css";

            if !is_manifest && !is_style_file {
                continue;
            }
            if ext == "css" {
                saw_css_file = true;
            }
            if lower_name.starts_with("tailwind.config.") {
                stacks.insert("tailwind".into());
            }

            let Ok(bytes) = crate::encoding::read_file_bounded(&path, MAX_FILE_BYTES) else {
                continue;
            };
            let Ok(text) = String::from_utf8(bytes) else {
                continue;
            };
            scanned_files.push(rel);

            if lower_name == "package.json" {
                if let Ok(pkg) = serde_json::from_str::<Value>(&text) {
                    let has_dep = |k: &str| {
                        pkg.get("dependencies")
                            .and_then(|d| d.get(k))
                            .is_some()
                            || pkg
                                .get("devDependencies")
                                .and_then(|d| d.get(k))
                                .is_some()
                    };
                    if has_dep("react") || has_dep("react-dom") {
                        stacks.insert("react".into());
                    }
                    if has_dep("next") {
                        stacks.insert("nextjs".into());
                    }
                    if has_dep("tailwindcss") {
                        stacks.insert("tailwind".into());
                    }
                    if has_dep("svelte") {
                        stacks.insert("svelte".into());
                    }
                    if has_dep("vue") {
                        stacks.insert("vue".into());
                    }
                    if has_dep("three") {
                        stacks.insert("three".into());
                    }
                }
            } else if lower_name == "package.swift" {
                if text.contains("SwiftUI") || text.contains(".iOS") || text.contains(".macOS") {
                    stacks.insert("swiftui".into());
                }
            } else if is_style_file {
                extract_css_vars_and_hex(&text, &mut css_variables, &mut hex_colors, MAX_CSS_VARS, MAX_HEX_COLORS);
            }
        }
    }

    if stacks.is_empty() && saw_css_file {
        stacks.insert("plain-css".into());
    }

    let mut suggested = serde_json::Map::new();
    let pick_var = |keys: &[&str]| -> Option<String> {
        for wanted in keys {
            if let Some(v) = css_variables.get(*wanted) {
                return Some(v.clone());
            }
        }
        for (k, v) in &css_variables {
            let kl = k.to_ascii_lowercase();
            if keys.iter().any(|w| kl.ends_with(w)) {
                return Some(v.clone());
            }
        }
        None
    };
    for (token, candidates) in [
        ("bg", &["--bg", "--background", "--color-bg", "--color-background"][..]),
        ("surface", &["--surface", "--card", "--panel", "--color-surface"][..]),
        ("ink", &["--ink", "--foreground", "--text", "--color-text"][..]),
        ("dim", &["--dim", "--muted", "--muted-foreground", "--text-muted"][..]),
        ("accent", &["--accent", "--primary", "--brand", "--color-accent"][..]),
        ("border", &["--border", "--line", "--color-border"][..]),
        ("displayFont", &["--font-display", "--font-heading"][..]),
        ("bodyFont", &["--font-sans", "--font-body"][..]),
        ("monoFont", &["--font-mono", "--font-code"][..]),
    ] {
        if let Some(val) = pick_var(candidates) {
            suggested.insert(token.into(), Value::String(val));
        }
    }

    Ok(json!({
        "ok": true,
        "action": "scan_frontend",
        "stacks": stacks.into_iter().collect::<Vec<_>>(),
        "cssVariables": css_variables,
        "hexColors": hex_colors.into_iter().collect::<Vec<_>>(),
        "fonts": fonts,
        "suggestedStyleTokens": Value::Object(suggested),
        "scannedFiles": scanned_files,
    }))
}

fn extract_css_vars_and_hex(
    text: &str,
    vars: &mut std::collections::BTreeMap<String, String>,
    hexes: &mut std::collections::BTreeSet<String>,
    max_vars: usize,
    max_hexes: usize,
) {
    for line in text.lines() {
        let trimmed = line.trim();
        if vars.len() < max_vars
            && let Some(start) = trimmed.find("--")
        {
            let rest = &trimmed[start..];
            if let Some((raw_name, raw_val)) = rest.split_once(':') {
                let name = raw_name.trim();
                let valid_name = name.len() > 2
                    && name.len() <= 64
                    && name.starts_with("--")
                    && name[2..]
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
                if valid_name {
                    let val = raw_val
                        .split([';', '}'])
                        .next()
                        .unwrap_or("")
                        .trim();
                    if !val.is_empty() && val.len() <= 120 {
                        vars.entry(name.to_owned()).or_insert_with(|| val.to_owned());
                    }
                }
            }
        }
        if hexes.len() < max_hexes {
            let bytes = trimmed.as_bytes();
            let mut i = 0;
            while i + 7 <= bytes.len() && hexes.len() < max_hexes {
                if bytes[i] == b'#' {
                    let cand = &bytes[i + 1..i + 7];
                    let next_is_hex = bytes
                        .get(i + 7)
                        .is_some_and(|b| b.is_ascii_hexdigit());
                    if !next_is_hex && cand.iter().all(|b| b.is_ascii_hexdigit()) {
                        let s = std::str::from_utf8(&bytes[i..i + 7])
                            .unwrap_or("")
                            .to_ascii_lowercase();
                        if !s.is_empty() {
                            hexes.insert(s);
                        }
                        i += 7;
                        continue;
                    }
                }
                i += 1;
            }
        }
    }
}

fn compact_lint_json(report: &lint::Report, touched: &[Id], cap: usize) -> Value {
    if report.findings.len() <= cap {
        return json!(report);
    }
    let touched_set: HashSet<Id> = touched.iter().copied().collect();
    let mut ranked: Vec<(u8, usize)> = report
        .findings
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let is_err = matches!(f.severity, lint::Severity::Error);
            let hits_touched = f.primary.is_some_and(|id| touched_set.contains(&id))
                || f.secondary.is_some_and(|id| touched_set.contains(&id));
            let prio = match (is_err, hits_touched) {
                (true, true) => 0,
                (true, false) => 1,
                (false, true) => 2,
                (false, false) => 3,
            };
            (prio, i)
        })
        .collect();
    ranked.sort_unstable();
    let shown: Vec<&lint::Finding> = ranked
        .iter()
        .take(cap)
        .map(|&(_, i)| &report.findings[i])
        .collect();
    let mut counts: std::collections::BTreeMap<&'static str, usize> =
        std::collections::BTreeMap::new();
    for f in &report.findings {
        *counts.entry(f.code).or_insert(0) += 1;
    }
    let mut v = json!(report);
    v["findings"] = json!(shown);
    v["totalFindings"] = json!(report.findings.len());
    v["truncatedCount"] = json!(report.findings.len().saturating_sub(shown.len()));
    v["countsByCode"] = json!(counts);
    v
}

fn tool_schemas() -> Value {
    Value::Array(vec![
        json!({
            "name": "atomic_inspect",
            "description": "Read tokens, pages, computed bounds, stateHash, and <1 ms lint, or pass action:'discover' to search local projects, action:'scan_frontend' to inspect an existing frontend repo's stack/tokens/fonts (read-only), or action:'presence' for an ephemeral focus heartbeat.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "action": { "type": "string", "enum": ["inspect", "discover", "presence", "scan_frontend"], "description": "Default 'inspect'. Use 'discover' for offline read-only lookup of local projects, 'scan_frontend' for read-only frontend stack/token/font intake, or 'presence' for an opt-in ephemeral per-actor focus/working heartbeat." },
                    "path": { "type": "string", "description": "With action:'scan_frontend', local directory path of the frontend repository to inspect (read-only)." },
                    "discover": { "type": "boolean", "description": "Shorthand for action:'discover'." },
                    "query": { "type": "string", "description": "With action:'discover', search query matched deterministically offline against project IDs, names, pages, board sections, frames, and local thread titles." },
                    "projectId": { "type": "string", "description": "With action:'discover', exact stable projectId to look up." },
                    "project": { "type": "string" },
                    "page": { "type": "string", "description": "Page id or name (default 'main')." },
                    "select": { "description": "NodeId, uid, label, or array to scope inspection or target presence bounds." },
                    "operation": { "type": "string", "enum": ["select", "draw", "type", "fill", "resize", "animate", "comment"], "description": "With action:'presence', report only real current focus. Keep one MCP session and actor/runId. For smooth motion, send select with the same target and successive measured world points inside it. Never simulate typing or progress. Applied is reserved for writes." },
                    "branch": { "type": "string", "description": "With action:'presence', optional branch slug if preparing a proposal." },
                    "bounds": { "type": "array", "items": { "type": "number" }, "description": "With action:'presence', optional [x0,y0,x1,y1] world bounds." },
                    "point": { "type": "array", "items": { "type": "number" }, "description": "With action:'presence', optional [x,y] world pointer." },
                    "ttlMs": { "type": "integer", "description": "With action:'presence', ephemeral cursor TTL in ms (1500..30000)." },
                    "clear": { "type": "boolean", "description": "With action:'presence', clear this actor's ephemeral cursor immediately." },
                    "provenance": { "type": "object", "description": "{ actor, runId?, ticket? } identifying the task cursor." },
                    "presence": { "type": "object", "description": "{ actor?, runId?, taskName?, ttlMs? } optional cursor metadata." },
                    "nodes": { "type": "string", "enum": ["all", "summary", "none"] },
                    "summaryOnly": { "type": "boolean", "description": "Compact counts, pages and token names only (add nodes/limit/offset for summary rows)." },
                    "includeProvenance": { "type": "boolean", "description": "Include compact thread ↔ page/frame/component provenance summary (default false)." },
                    "offset": { "type": "integer" },
                    "limit": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "atomic_lint",
            "description": "Run full <1 ms structural lint (bounds, clipping, overflow, overlap, WCAG contrast, safe area, tokens) plus automatic offline trusted local Kit Voice policy check when `ATOMIC_VOICE_CLI` is set.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "page": { "type": "string" },
                    "select": {},
                    "safeMarginPx": { "type": "number" },
                    "aspect": { "type": "string", "enum": ["16:9", "9:16", "4:5", "1:1"] },
                    "skipDrafts": { "type": "boolean", "description": "Skip strict-lint errors on draft frames (default: false)." },
                    "lintComponentMatrix": { "type": "boolean", "description": "Lint every component variant x mode." },
                    "checkDeck": { "type": "boolean", "description": "Enforce 97/3 deck rules." },
                    "checkDivergence": { "type": "boolean", "description": "Compare 2–3 Style Tile candidates on typography, surface, corner radius and density, rejecting colour swaps." },
                    "tilePages": { "type": "array", "items": { "type": "string" }, "description": "Page or branch names to compare for Style Tile divergence." },
                    "visualCheck": { "type": "boolean", "description": "Opt-in advisory model check (default false; the only network call lint makes): renders the frame and asks Gemini Decision 2 six visual checks (hierarchy/grouping, crop, whitespace/alignment, polish, readability, craft 1..5) plus real_ui_vs_slop on borderline voice/leak/eyebrow strings in one call. Never changes errors; returns { ok:false, fallback:true, reason } without a key, over the spend cap, offline or on error." },
                    "allPages": { "type": "boolean", "description": "With visualCheck: true, render up to 8 project pages from pages.json and evaluate all of them plus borderline strings in ONE batched Gemini Decision 2 call." }
                }
            }
        }),
        json!({
            "name": "atomic_create",
            "description": "Create a validated project or a new page inside an existing project with initial ops, bounds, lint, and optional PNG. Intercepts likely duplicate new project roots before writes with structured reuse choices unless allowNewProject:true is passed.",
            "inputSchema": {
                "type": "object",
                "required": ["project"],
                "properties": {
                    "project": { "type": "string", "description": "Project folder or path/to/atomic.json." },
                    "page": { "type": "string", "description": "Create/target a named page inside this project sharing style.json." },
                    "pageKind": { "type": "string", "enum": ["canvas", "board", "deck", "brand-guide", "motion"] },
                    "name": { "type": "string" },
                    "projectId": { "type": "string", "description": "Optional projectId to check against existing local projects before creating a new root." },
                    "allowNewProject": { "type": "boolean", "description": "Explicit override to create a separate new project root when the duplicate-project guard matches an existing local project." },
                    "preset": { "type": "string", "enum": ["editorial_warm", "paper_light", "studio_slate", "atomic_brand"] },
                    "useDefaultBanlist": { "type": "boolean", "description": "Stamp the customizable starter anti-pattern banlist into style.json on fresh projects (default true; pass false to omit)." },
                    "disableDefaultBanlist": { "type": "boolean", "description": "Alias for useDefaultBanlist: false." },
                    "overwrite": { "type": "boolean" },
                    "ephemeral": { "type": "boolean", "description": "Benchmark/scratch run: kept out of Home recents and Vault auto-sync (writes .atomic-session/meta.json)." },
                    "projectKind": { "type": "string", "enum": ["project", "benchmark"], "description": "'benchmark' is the same as ephemeral: true." },
                    "dryRun": { "type": "boolean" },
                    "strict": { "type": "boolean", "description": "Block commit on lint errors (default: true; pass false only for rough WIP drafts)." },
                    "nodes": { "type": "string", "enum": ["changed", "summary", "none", "all"] },
                    "ops": { "type": "array", "items": { "type": "object" }, "description": "Same ops as atomic_edit. Text letterSpacing is em in -0.5..=2.0." },
                    "relativeToParent": { "type": "boolean", "description": "x/y of creation ops with a parent are relative to the parent's origin (per-op 'relative' overrides). Default false." },
                    "provenance": { "type": "object", "description": "{ actor, provider?, ticket?, runId?, summary? }" },
                    "allowFlatFallback": { "type": "boolean" },
                    "renderPng": { "type": "boolean" },
                    "visualCheck": { "type": "boolean", "description": "Opt-in Decision 2 visual check on the rendered PNG after commit. Pairs with returnPng: 'on_fail' to keep raw images out of frontier context when binary checks pass >= 0.85." },
                    "returnPng": { "description": "Inline PNG delivery policy: true (default), false/'never', or 'on_fail' (runs Decision 2 visualCheck and omits inline base64 PNG when all binary checks pass >= 0.85)." },
                    "pngPath": { "type": "string" },
                    "includePngBase64": { "type": "boolean", "description": "Default true; false skips the inline image (use with pngPath)." },
                    "scale": { "type": "number" },
                    "transparent": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "atomic_edit",
            "description": "Transactional edit batch: apply ops, reflow, validate, lint, commit with checkpoint. Docs: atomic://docs/mcp-reference.",
            "inputSchema": {
                "type": "object",
                "required": ["ops"],
                "properties": {
                    "project": { "type": "string" },
                    "page": { "type": "string", "description": "Page id or name (default 'main')." },
                    "ops": {
                        "type": "array",
                        "description": "Ordered ops (child x/y are ABSOLUTE canvas coords): add_frame, add_shape, add_path, add_text, update_node, duplicate_node (for an alternative use asAlternative:true on a top-level frame, then edit the copy by ref. Atomic places it beside the artwork for optional Create component or Replace original), delete_node, set_flow, align_nodes, set_token, register_font (local SIL OFL .ttf/.otf in <project>/fonts/), set_proto_vars, set_motion, import_svg (accepts Illustrator/Figma sRGB gradients by default; stripBackdrop:true drops full-viewBox bg rect; allowSrgbGradients:false for strict), add_isometric, boolean_op, outline_node, set_mask, create_component, update_component, insert_instance, set_instance_props, reset_instance, push_overrides, detach_instance, reattach_frame, add_component_states, instantiate_vessel, bind_dataset. Starter layouts give an ordinary job its structure in one op: { op:'instantiate_vessel', vesselId:'brand-kit'|'app-screen'|'settings'|'data-view'|'poster', width, height, ref:'kit', slots:{ name:'Kestrel Audio' } } makes named parts (kit.name) in your tokens and roles. Skip it when the brief asks for something unusual; always change it to fit the brief and fill or delete every starters[].unfilled part (slots: atomic://docs/ops). GPU materials on add_shape/add_path/update_node: shader ('grain-gradient', 'chromatic-glass', 'prism', 'flare', 'ember', 'mesh-gradient', 'paper-texture', 'alloy', 'risograph', 'bayer-dither', 'halftone-dots', 'crt-scanlines'), shaderParams ({ intensity, scale, angleDeg, phase, tint, speed, blend }), and effects ([{ kind:'drop-shadow', x:0, y:0, blur, spread, color, opacity }] for 3-tier outer glow / drop shadows) — recipes in atomic://docs/shaders-and-motion. Per-op 'relative: true' makes x/y parent-relative; update_node 'cascadeChildren: true' moves a Frame's subtree with its new x/y. Text letterSpacing is em in -0.5..=2.0. Full field ref: atomic://docs/mcp-reference.",
                        "items": {
                            "type": "object",
                            "properties": { "op": { "type": "string" } },
                            "additionalProperties": true
                        }
                    },
                    "dryRun": { "type": "boolean", "description": "Validate, lint and preview with zero bytes written (a missing page is simulated in memory)." },
                    "strict": { "type": "boolean", "description": "Block commit on lint errors (default: true for both main and branch edits; pass false or draft:true only for intentional WIP drafts)." },
                    "draft": { "type": "boolean", "description": "Explicit drafting shorthand (equivalent to strict:false when strict is omitted)." },
                    "expectedStateHash": { "type": "string", "description": "Optional CAS guard from prior inspect/edit stateHash (covers page + style.json); returns CONFLICT if changed." },
                    "relativeToParent": { "type": "boolean", "description": "x/y of creation ops and update_node with a parent are relative to the parent's origin. Default false." },
                    "nodes": { "type": "string", "enum": ["changed", "summary", "none", "all"] },
                    "branch": { "type": "string", "description": "Non-destructive .atomic-branches/<slug>.json proposal target." },
                    "userDirected": { "type": "boolean", "description": "Allow updating human-pinned props on main." },
                    "provenance": { "type": "object", "description": "{ actor, provider?, ticket?, runId?, summary? } (also keys per-actor live task cursors)." },
                    "presence": { "type": "object", "description": "Optional { actor?, runId?, taskName?, ttlMs? } override for the ephemeral live task cursor." },
                    "allowFlatFallback": { "type": "boolean" },
                    "renderPng": { "type": "boolean" },
                    "visualCheck": { "type": "boolean", "description": "Opt-in Decision 2 visual check on the rendered PNG after commit. Pairs with returnPng: 'on_fail' to keep raw images out of frontier context when binary checks pass >= 0.85." },
                    "returnPng": { "description": "Inline PNG delivery policy: true (default), false/'never', or 'on_fail' (runs Decision 2 visualCheck and omits inline base64 PNG when all binary checks pass >= 0.85)." },
                    "pngPath": { "type": "string" },
                    "includePngBase64": { "type": "boolean", "description": "Default true; false skips the inline image (use with pngPath). Never attached when strictBlocked." },
                    "select": {},
                    "scale": { "type": "number" },
                    "transparent": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "atomic_render",
            "description": "Render project, page, selection, transition ('to'), or multi-stage 'sequence' to image, video, SVG, ASCII, TSX, DTCG, interactive HTML, motion_manifest, or unified cross-stack handoff bundle.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "page": { "type": "string" },
                    "branch": { "type": "string" },
                    "format": { "type": "string", "enum": ["png", "mov", "mp4", "gif", "webm", "webp", "svg", "txt", "ansi", "ascii_svg", "tsx", "dtcg", "deck_html", "journey_html", "prototype_html", "motion_manifest", "handoff"] },
                    "outputPath": { "type": "string", "description": "Alias for outPath (for motion_manifest defaults to <root>/motion-manifest.v1.json; for handoff defaults to <root>/handoff)." },
                    "writeTsx": { "type": "boolean", "description": "motion_manifest: write component TSX files beside the manifest (default true)." },
                    "asciiCols": { "type": "integer" },
                    "asciiStyle": { "type": "string", "enum": ["classic", "dense", "blocks", "braille"] },
                    "protoState": { "type": "object" },
                    "syncedPdf": { "type": "boolean" },
                    "allowDraftExport": { "type": "boolean", "description": "Allow exporting production deliverables (handoff, deck_html, prototype_html) even when lint errors exist (WIP preview only)." },
                    "allowFlatFallback": { "type": "boolean" },
                    "select": {},
                    "componentId": { "type": "string" },
                    "to": { "type": "string", "description": "Destination Frame for motion export (interpolates path, transform, style, trim, shaderParams, lightDeg, gradient, shadow)." },
                    "sequence": { "type": "array", "description": "[{ from, to, durationMs, easing? }, ...] (from==to holds).", "items": { "type": "object" } },
                    "durationMs": { "type": "integer" },
                    "holdMs": { "type": "integer" },
                    "fps": { "type": "integer" },
                    "easing": { "type": "string", "enum": ["linear", "ease-out", "ease-in", "ease-in-out", "spring", "crisp-step"] },
                    "outPath": { "type": "string", "description": "Output file or directory path for rendered assets (alias: outputPath)." },
                    "slateInbox": { "type": "string" },
                    "safeMarginPx": { "type": "number" },
                    "aspect": { "type": "string", "enum": ["16:9", "9:16", "4:5", "1:1"] },
                    "scale": { "type": "number" },
                    "transparent": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "atomic_rollback",
            "description": "List or restore .atomic-history checkpoints safely.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "checkpoint": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "atomic_branch",
            "description": "List, diff, accept (always enforces strict lint + branch-delta voice policy on merged scene + target style BEFORE committing, cannot skip via draft/strict:false, and preserves human taste pins), or dismiss .atomic-branches/ proposals.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "page": { "type": "string" },
                    "action": { "type": "string", "enum": ["list", "diff", "accept", "dismiss"] },
                    "branch": { "type": "string" },
                    "expectedStateHash": { "type": "string", "description": "Optional CAS guard from prior inspect/edit stateHash (covers page + style.json)." },
                    "acceptPinnedOverrides": { "type": "boolean" },
                    "provenance": { "type": "object", "description": "{ actor, runId?, ticket? }" }
                }
            }
        }),
        json!({
            "name": "atomic_flow_inspect",
            "description": "Inspect flow.json user-flow graph, linked frame UIDs, aliases, captures, and optional Phase 1 pre-pixel flow lint (lint: true or dry-run script).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "lint": { "type": "boolean" },
                    "script": { "type": "object" },
                    "checkScent": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "atomic_flow_edit",
            "description": "Edit flow.json directly (nodes/edges/branches/nodeAliases) or compile a Fountain-for-UX FlowScript (`script`) 1:1 into JourneyGraph with Phase 1 Flow Lint and optional Decision 2 `checkScent`.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "title": { "type": "string" },
                    "script": { "type": "object" },
                    "checkScent": { "type": "boolean" },
                    "upsertNodes": { "type": "array", "items": { "type": "object" } },
                    "removeNodes": { "type": "array", "items": { "type": "string" } },
                    "upsertEdges": { "type": "array", "items": { "type": "object" } },
                    "removeEdges": { "type": "array", "items": { "type": "string" } },
                    "upsertBranches": { "type": "array", "items": { "type": "object" } },
                    "removeBranches": { "type": "array", "items": { "type": "string" } },
                    "setAliases": { "type": "object" },
                    "dryRun": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "atomic_flow_attach_captures",
            "description": "Attach light/dark built screenshots into .atomic-captures/ for flow.json nodes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "captures": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "required": ["nodeId", "path"],
                            "properties": {
                                "nodeId": { "type": "string" },
                                "mode": { "type": "string", "enum": ["light", "dark"] },
                                "path": { "type": "string" }
                            }
                        }
                    },
                    "nodeId": { "type": "string" },
                    "mode": { "type": "string", "enum": ["light", "dark"] },
                    "path": { "type": "string" }
                }
            }
        }),
        json!({
            "name": "atomic_source_search",
            "description": "Search local Taste Bank or sourcing adapters (incl. 1,001 MIT glsl_studies).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "adapter": { "type": "string", "enum": ["taste_bank", "inspicado", "arena", "wikimedia", "glsl_studies", "all"] },
                    "query": { "type": "string" },
                    "kind": { "type": "string" },
                    "limit": { "type": "integer" }
                }
            }
        }),
        json!({
            "name": "atomic_source_import",
            "description": "Import a sourced reference or glsl-studies MIT shader with SourceMapProvenance sidecar.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "branch": { "type": "string" },
                    "provenance": { "type": "object" },
                    "path": { "type": "string" },
                    "url": { "type": "string" },
                    "study": { "type": "string" },
                    "applyToNode": { "type": "string" },
                    "candidate": { "type": "object" },
                    "sourceMap": { "type": "object" },
                    "saveToTasteBank": { "type": "boolean" },
                    "dropOnCanvas": { "type": "boolean" },
                    "dryRun": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "atomic_open",
            "description": "Open project/page/frame in Atomic desktop and return clickable atomic:// link.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "page": { "type": "string" },
                    "frame": { "type": "string" },
                    "tab": { "type": "string", "enum": ["design", "system", "mood", "flows", "exports", "versions"] },
                    "proto": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "atomic_board",
            "description": "Read or edit the project's Moodboard whiteboard (board.json): stickies, sections, reference images, connectors and pen strokes. Writes land live in an open Atomic window as one undo step; batch applies many ops and writes once. Ids come from inspect or earlier results.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "action": { "type": "string", "enum": ["inspect", "add_sticky", "add_section", "add_image", "connect", "add_stroke", "update", "delete", "batch"] },
                    "ops": { "type": "array", "items": { "type": "object" }, "description": "batch: [{ action, ...fields }], all-or-nothing." },
                    "id": { "type": "string" },
                    "text": { "type": "string" },
                    "title": { "type": "string" },
                    "label": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "w": { "type": "number" },
                    "h": { "type": "number" },
                    "color": { "type": "string", "description": "#RRGGBB or yellow/green/blue/red/dark/purple/white" },
                    "tint": { "type": "string" },
                    "from": { "type": "string" },
                    "to": { "type": "string" },
                    "path": { "type": "string", "description": "add_image: local PNG, JPEG, WebP or GIF" },
                    "points": { "type": "array", "items": { "type": "array", "items": { "type": "number" } } },
                    "width": { "type": "number" },
                    "opacity": { "type": "number" }
                },
                "required": ["action"]
            }
        }),
        json!({
            "name": "atomic_page",
            "description": "Manage pages in a project: list, create, rename, reorder, duplicate, delete; move a page to another project; import_pass pulls a page or branch from another project onto a sibling page; synthesize cherry-picks frames from sibling pages onto one page. Assets, components and missing palette tokens travel with the content.",
            "inputSchema": {
                "type": "object",
                "required": ["action"],
                "properties": {
                    "project": { "type": "string" },
                    "action": { "type": "string", "enum": ["list", "create", "set_group", "rename", "reorder", "duplicate", "delete", "move", "import_pass", "synthesize", "import_storyboard", "export_storyboard"] },
                    "storyboardPath": { "type": "string", "description": "Path to storyboard.v1.json (import_storyboard, export_storyboard)." },
                    "page": { "type": "string", "description": "Page id or name (set_group, rename, reorder, duplicate, delete, move)." },
                    "name": { "type": "string" },
                    "kind": { "type": "string", "enum": ["canvas", "deck", "guide", "motion", "board"] },
                    "group": { "type": "string", "description": "Optional collapsible page group (create, set_group; omit/empty on set_group to clear back to auto)." },
                    "includeProvenance": { "type": "boolean", "description": "list: include compact thread ↔ page/frame/component provenance summary." },
                    "index": { "type": "integer", "description": "reorder: 0-based target index." },
                    "toProject": { "type": "string" },
                    "asName": { "type": "string" },
                    "removeSource": { "type": "boolean" },
                    "fromProject": { "type": "string" },
                    "fromPage": { "type": "string" },
                    "fromBranch": { "type": "string" },
                    "asPage": { "type": "string" },
                    "targetPage": { "type": "string" },
                    "sources": { "type": "array", "items": { "type": "object" }, "description": "[{ page, frames?: [nameOrId], offsetX?, offsetY? }]; frames without an offset are laid out left to right." },
                    "gap": { "type": "number", "description": "synthesize: px between auto-laid frames (default 80)." },
                    "replaceTarget": { "type": "boolean" }
                }
            }
        }),
        json!({
            "name": "atomic_decide",
            "description": "General-purpose single-call batched Decision 2 evaluator for combined frontier+decision workflows: pass text strings, project pages, or local image/audio/video/PDF files plus custom noul/choice/score questions. Runs in one prefill pass (0 output tokens) under the local $10/mo spend cap without loading raw media into the caller's context. Best practice: batch multiple items in one call, gate on high-confidence binary checks (>=0.85), never loop on noisy decimals, and set swapVerify: true for order-swap-invariant 2-item pairwise picks.",
            "inputSchema": {
                "type": "object",
                "required": ["inputs", "questions"],
                "properties": {
                    "project": { "type": "string", "description": "Project folder. Needed when any input has type: 'page' or 'file'." },
                    "inputs": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "type": { "type": "string", "enum": ["text", "page", "file"] },
                                "label": { "type": "string" },
                                "text": { "type": "string" },
                                "page": { "type": "string", "description": "Page id/name to render from project." },
                                "path": { "type": "string", "description": "PNG/JPEG/WebP/GIF/MP3/WAV/MP4/MOV/WebM/PDF inside the project." }
                            },
                            "required": ["type"]
                        }
                    },
                    "questions": {
                        "type": "array",
                        "items": {
                            "type": "object",
                            "properties": {
                                "id": { "type": "string" },
                                "type": { "type": "string", "enum": ["noul", "choice", "score"] },
                                "instructions": { "type": "string" },
                                "options": { "type": "array", "items": { "type": "string" } },
                                "min": { "type": "integer" },
                                "max": { "type": "integer" }
                            },
                            "required": ["id", "type", "instructions"]
                        }
                    },
                    "minConfidence": { "type": "number", "description": "Confidence floor (default 0.85)." },
                    "swapVerify": { "type": "boolean", "description": "For 2-item pairwise choice questions, run both (A,B) and (B,A) and report order-swap invariance." }
                }
            }
        }),
        json!({
            "name": "atomic_isometric",
            "description": "Render and materialize an isometric technical drawing from declarative IsoSpec JSON or external isometric SVG with active style.json token mapping.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "project": { "type": "string" },
                    "page": { "type": "string" },
                    "spec": { "type": "object" },
                    "svg": { "type": "string" },
                    "svgPath": { "type": "string" },
                    "palette": { "type": "object" },
                    "frame": { "type": "string" },
                    "frameName": { "type": "string" },
                    "x": { "type": "number" },
                    "y": { "type": "number" },
                    "branch": { "type": "string" },
                    "provenance": { "type": "object" },
                    "dryRun": { "type": "boolean" },
                    "strict": { "type": "boolean" },
                    "renderPng": { "type": "boolean" },
                    "scale": { "type": "number" },
                    "transparent": { "type": "boolean" },
                    "pngPath": { "type": "string" },
                    "slateInbox": { "type": "string" }
                }
            }
        }),
    ])
}

/// `atomic_create` `ephemeral: true` or `projectKind: "benchmark"` marks the project as a
/// benchmark/scratch run (`.atomic-session/meta.json`), whatever its folder is called.
fn create_is_ephemeral(args: &Value) -> Result<bool, String> {
    let ephemeral = args.get("ephemeral").and_then(Value::as_bool).unwrap_or(false);
    let kind = args
        .get("projectKind")
        .or_else(|| args.get("project_kind"))
        .and_then(Value::as_str)
        .map(str::trim);
    match kind {
        None | Some("") | Some("project") => Ok(ephemeral),
        Some(k) if k.eq_ignore_ascii_case("benchmark") => Ok(true),
        Some(other) => Err(format!(
            "projectKind must be \"project\" or \"benchmark\", got \"{other}\""
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lint_visual_check_is_opt_in_and_falls_back_without_a_key() {
        let dir = temp_project("visual-check");
        fs::create_dir_all(&dir).unwrap();
        let mut server = Server::new(Some(dir.clone()));
        let (created, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Card", "x": 0, "y": 0, "width": 320, "height": 180, "fill": "bg", "frameClass": "reading" },
                    { "op": "add_text", "parent": "f", "label": "Body", "content": "Unreadable", "role": "body", "x": 20, "y": 20, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(created["committed"], true, "{created}");

        let (plain, _) = call(&mut server, "atomic_lint", json!({}));
        assert!(plain.get("visualCheck").is_none(), "no visual check unless asked: {plain}");

        let (visual, _) = call(&mut server, "atomic_lint", json!({ "visualCheck": true }));
        let vc = &visual["visualCheck"];
        assert_eq!(vc["ok"], false, "{visual}");
        assert_eq!(vc["fallback"], true);
        assert_eq!(vc["reason"], "missing_key");
        assert_eq!(vc["advisory"], true);
        // Deterministic lint is unchanged by the advisory block.
        for k in ["ok", "errorCount", "warningCount", "findings"] {
            assert_eq!(visual[k], plain[k], "{k} changed");
        }
        assert_eq!(visual["ok"], false, "low-contrast text still fails deterministically");
        let _ = fs::remove_dir_all(dir);
    }

    fn rpc(server: &mut Server, method: &str, params: Value) -> Value {
        let req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": method,
            "params": params
        });
        server
            .handle_line(&req.to_string())
            .expect("request with id must return reply")
    }

    fn call(server: &mut Server, name: &str, args: Value) -> (Value, Value) {
        let raw = rpc(server, "tools/call", json!({ "name": name, "arguments": args }));
        assert_eq!(raw["result"]["isError"], false, "{name} failed: {raw}");
        let body: Value =
            serde_json::from_str(raw["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        (body, raw)
    }

    fn call_err(server: &mut Server, name: &str, args: Value) -> String {
        let raw = rpc(server, "tools/call", json!({ "name": name, "arguments": args }));
        assert_eq!(raw["result"]["isError"], true, "{name} should fail: {raw}");
        raw["result"]["content"][0]["text"].as_str().unwrap().to_owned()
    }

    #[test]
    fn exports_need_a_fitting_name_and_never_replace_atomic_files() {
        let ps = |p: &Path| p.display().to_string();
        // One level down: files right in the temp folder are refused for another reason.
        let outer = temp_project("export-paths");
        let dir = outer.join("project");
        let mut server = Server::new(Some(dir.clone()));
        call(&mut server, "atomic_create", json!({ "project": ps(&dir), "renderPng": false, "strict": false, "ops": [
            { "op": "add_frame", "label": "Main", "width": 40, "height": 30, "x": 0, "y": 0, "fill": "bg" }] }));
        call(&mut server, "atomic_page", json!({ "project": ps(&dir), "action": "create", "name": "Deck" }));
        let picture = "images/0123456789abcdef.png";
        for rel in ["flow.json", "board.json", ".atomic-exports.json", picture] {
            fs::create_dir_all(dir.join(rel).parent().unwrap()).unwrap();
            fs::write(dir.join(rel), "{}").unwrap();
        }
        let neighbour = outer.join("notes.svg");
        fs::write(&neighbour, "mine").unwrap();
        fs::write(outer.join("talk.pdf"), "mine").unwrap();
        let before = snapshot(&outer);
        let mut refused = |tool: &str, mut args: Value| {
            args["project"] = json!(ps(&dir));
            let err = call_err(&mut server, tool, args.clone());
            assert!(err.contains("Refusing") || err.contains("needs a name ending"), "{args}: {err}");
        };
        for (format, path) in [
            ("png", "atomic.json"), ("png", "shot"), ("png", "shot.svg"), ("svg", "shot.png"), ("tsx", "style.json"),
            ("txt", "notes.md"), ("deck_html", "pages.json"), ("mov", "clip.mp4"), ("webp", "a.png"),
            ("dtcg", "style.json"), ("dtcg", "Style.JSON"), ("dtcg", "out/../atomic.json"), ("dtcg", "pages.json"),
            ("dtcg", "flow.json"), ("dtcg", "board.json"), ("dtcg", "pages/deck.json"), ("dtcg", "pages/new.json"),
            ("dtcg", ".atomic-exports.json"), ("dtcg", ".atomic-history/x.json"), ("motion_manifest", "atomic.json"),
            ("png", picture), ("handoff", "pages"), ("handoff", ".atomic-session/x"),
        ] {
            refused("atomic_render", json!({ "format": format, "outPath": path }));
        }
        refused("atomic_render", json!({ "format": "svg", "outPath": ps(&neighbour) }));
        refused("atomic_render", json!({ "format": "deck_html", "allowDraftExport": true, "syncedPdf": true, "outPath": ps(&outer.join("talk.html")) }));
        refused("atomic_edit", json!({ "strict": false, "pngPath": "atomic.json", "ops": [{ "op": "update_node", "target": "Main", "x": 90 }] }));
        refused("atomic_page", json!({ "action": "export_storyboard", "page": "Deck", "storyboardPath": ps(&dir.join("atomic.json")) }));
        let after = snapshot(&outer);
        assert_eq!(before.keys().collect::<Vec<_>>(), after.keys().collect::<Vec<_>>());
        assert!(before == after, "a refused export changes nothing");

        // Allowed: new names, the same export again, and a new file beside the project.
        for path in ["exports/style.json", "exports/style.json", "tokens.json", ".atomic-generated/tokens.json"] {
            call(&mut server, "atomic_render", json!({ "project": ps(&dir), "format": "dtcg", "outPath": path }));
        }
        call(&mut server, "atomic_render", json!({ "project": ps(&dir), "format": "svg", "outPath": ps(&outer.join("new.SVG")) }));
        let _ = fs::remove_dir_all(outer);
    }

    #[test]
    fn rollback_lists_and_restores_only_this_page() {
        let ps = |p: &Path| p.display().to_string();
        let dir = temp_project("page-rollback");
        let mut server = Server::new(Some(dir.clone()));
        let frame = |label: &str| json!([{ "op": "add_frame", "label": label, "width": 400, "height": 300, "x": 0, "y": 0, "fill": "bg" }]);
        call(&mut server, "atomic_create", json!({ "project": ps(&dir), "renderPng": false, "strict": false, "ops": frame("Main") }));
        call(&mut server, "atomic_create", json!({ "project": ps(&dir), "page": "Deck", "renderPng": false, "strict": false, "ops": frame("Slide") }));
        let list = |server: &mut Server, page: &str| -> Vec<String> {
            let (body, _) = call(server, "atomic_rollback", json!({ "project": ps(&dir), "page": page }));
            serde_json::from_value(body["checkpoints"].clone()).unwrap()
        };
        let (main, deck) = (list(&mut server, "main"), list(&mut server, "deck"));
        assert_eq!((main.len(), deck.len()), (1, 1), "{main:?} {deck:?}");
        let before = (fs::read(dir.join("atomic.json")).unwrap(), fs::read(dir.join("pages/deck.json")).unwrap());

        // The names from before pages were recorded: found by their layers, or by the journal.
        let history = dir.join(".atomic-history");
        fs::rename(history.join(&main[0]), history.join("1700000000000001-7-mcp-create.json")).unwrap();
        fs::copy(history.join(&deck[0]), history.join("1700000000000002-7-mcp-create.json")).unwrap();
        fs::create_dir_all(dir.join(".atomic-journal")).unwrap();
        fs::rename(history.join(&deck[0]), history.join("1700000000000003-7-mcp-create.json")).unwrap();
        fs::write(
            dir.join(".atomic-journal/steps.jsonl"),
            "{\"page\":\"deck\",\"checkpoint\":\"1700000000000003-7-mcp-create.json\"}\n",
        )
        .unwrap();
        assert_eq!(list(&mut server, "deck"), ["1700000000000003-7-mcp-create.json"]);
        assert_eq!(list(&mut server, "main"), ["1700000000000002-7-mcp-create.json", "1700000000000001-7-mcp-create.json"]);
        for (page, n) in [("main", 2), ("main", 3), ("deck", 1)] {
            let args = json!({ "project": ps(&dir), "page": page, "checkpoint": format!("170000000000000{n}-7-mcp-create.json") });
            let err = call_err(&mut server, "atomic_rollback", args);
            assert!(err.contains("belongs to the page"), "{page} {n}: {err}");
        }
        assert_eq!(before, (fs::read(dir.join("atomic.json")).unwrap(), fs::read(dir.join("pages/deck.json")).unwrap()));
        for (page, n) in [("main", 1), ("deck", 2), ("deck", 3)] {
            let args = json!({ "project": ps(&dir), "page": page, "checkpoint": format!("170000000000000{n}-7-mcp-create.json") });
            call(&mut server, "atomic_rollback", args);
        }
        let _ = fs::remove_dir_all(dir);
    }

    fn snapshot(dir: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
        fn walk(base: &Path, dir: &Path, out: &mut std::collections::BTreeMap<String, Vec<u8>>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let p = entry.path();
                let rel = p.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
                if p.is_dir() {
                    out.insert(format!("{rel}/"), Vec::new());
                    walk(base, &p, out);
                } else {
                    out.insert(rel, fs::read(&p).unwrap());
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        walk(dir, dir, &mut out);
        out
    }

    fn temp_project(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("atomic-{tag}-{}", uuid::Uuid::new_v4().simple()))
    }

    #[test]
    fn project_paths_distinguish_directories_from_extensions() {
        let root = temp_project("path-kind");
        let dir = root.join("example.v2");
        std::fs::create_dir_all(&dir).unwrap();
        let server = Server::new(None);
        let resolve = |p: &Path| server.resolve_root_file(&json!({"project": p}));
        assert_eq!(resolve(&dir).unwrap(), dir.join("atomic.json"));
        assert_eq!(resolve(&dir.join("atomic.json")).unwrap(), dir.join("atomic.json"));
        let plain = root.join("plain");
        std::fs::write(&plain, b"file").unwrap();
        assert!(resolve(&plain).is_err());
        assert!(resolve(&root.join("wrong.json")).is_err());
        assert_eq!(resolve(&root.join("new")).unwrap(), root.join("new/atomic.json"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn create_ephemeral_marks_benchmark_and_stays_out_of_recents() {
        let dir = temp_project("ephemeral-create");
        let mut server = Server::new(None);
        call(
            &mut server,
            "atomic_create",
            json!({
                "project": dir.display().to_string(),
                "strict": false,
                "renderPng": false,
                "ephemeral": true,
                "ops": [{ "op": "add_frame", "label": "Run", "x": 0, "y": 0, "width": 200, "height": 120, "fill": "bg" }]
            }),
        );
        let meta: Value =
            serde_json::from_str(&fs::read_to_string(crate::recent::session_meta_file_for(&dir)).unwrap())
                .unwrap();
        assert_eq!(meta["ephemeral"], true);
        assert_eq!(meta["kind"], "benchmark");
        assert!(crate::recent::is_benchmark_or_scratch_path(&dir.join("atomic.json")));

        // Routing the build through preferences sends it to the bench list only.
        let mut prefs = crate::recent::Preferences::default();
        assert!(prefs.note_agent_build(&dir.join("atomic.json"), "run", None, "Bench", "", 1));
        let _ = prefs.note_open(&dir.join("atomic.json"), Some("run"), 2);
        assert!(prefs.recent.is_empty() && prefs.agent_recent.is_empty(), "{prefs:?}");
        assert_eq!(prefs.bench_recent.len(), 1);

        // projectKind "benchmark" marks a project the same way; an unknown kind is refused.
        let dir2 = temp_project("benchmark-kind");
        call(
            &mut server,
            "atomic_create",
            json!({ "project": dir2.display().to_string(), "strict": false, "renderPng": false, "projectKind": "benchmark" }),
        );
        assert!(crate::recent::session_meta_file_for(&dir2).is_file());
        let dir3 = temp_project("plain-kind");
        let err = call_err(
            &mut server,
            "atomic_create",
            json!({ "project": dir3.display().to_string(), "strict": false, "renderPng": false, "projectKind": "demo" }),
        );
        assert!(err.contains("projectKind"), "{err}");
        assert!(!crate::recent::session_meta_file_for(&dir3).exists());
        let _ = fs::remove_dir_all(dir);
        let _ = fs::remove_dir_all(dir2);
        let _ = fs::remove_dir_all(dir3);
    }

    fn seed_project(server: &mut Server, dir: &Path, frame: &str) {
        call(
            server,
            "atomic_create",
            json!({
                "project": dir.display().to_string(),
                "strict": false,
                "renderPng": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": frame, "x": 0, "y": 0, "width": 400, "height": 300, "fill": "bg" },
                    { "op": "add_text", "label": format!("{frame} Title"), "parent": "f", "x": 24, "y": 24, "content": "Hello there", "role": "body", "fill": "ink" }
                ]
            }),
        );
    }

    fn tiny_png(dir: &Path) -> PathBuf {
        let p = dir.join("swatch.png");
        image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 60, 40, 255]))
            .save(&p)
            .unwrap();
        p
    }

    #[test]
    fn dry_run_is_strictly_zero_write_for_new_and_existing_pages() {
        let dir = temp_project("dryrun");
        let mut server = Server::new(Some(dir.clone()));
        seed_project(&mut server, &dir, "Main");
        call(
            &mut server,
            "atomic_create",
            json!({ "page": "Launch Deck", "pageKind": "deck", "strict": false, "renderPng": false,
                    "ops": [{ "op": "add_frame", "label": "Cover", "x": 0, "y": 0, "width": 640, "height": 360, "fill": "bg" }] }),
        );
        let scratch = temp_project("dryrun-assets");
        fs::create_dir_all(&scratch).unwrap();
        let png = tiny_png(&scratch);
        let manifest_before = fs::read(dir.join("pages.json")).unwrap();
        let before = snapshot(&dir);

        // Existing page + a create_page op naming it again (the reported `-2` duplicate case).
        let (body, _) = call(
            &mut server,
            "atomic_edit",
            json!({ "page": "launch-deck", "dryRun": true, "strict": false, "renderPng": true,
                    "pngPath": dir.join("preview.png").display().to_string(),
                    "ops": [
                        { "op": "create_page", "name": "Launch Deck", "kind": "deck" },
                        { "op": "add_frame", "label": "Slide 2", "x": 700, "y": 0, "width": 640, "height": 360, "fill": "bg" },
                        { "op": "add_image", "label": "Swatch", "path": png.display().to_string(), "x": 720, "y": 20, "width": 40, "height": 40 }
                    ] }),
        );
        assert_eq!(body["committed"], false);
        assert_eq!(body["dryRun"], true);
        assert_eq!(body["plannedPages"][0]["name"], "Launch Deck");
        assert_eq!(snapshot(&dir), before, "dryRun edit on an existing page touched disk");

        // A page that doesn't exist yet is simulated in memory.
        let (body, raw) = call(
            &mut server,
            "atomic_edit",
            json!({ "page": "Brand New Page", "dryRun": true, "strict": false, "renderPng": true,
                    "ops": [{ "op": "add_frame", "label": "Draft", "x": 0, "y": 0, "width": 300, "height": 200, "fill": "bg" }] }),
        );
        assert_eq!(body["committed"], false);
        assert_eq!(body["simulatedPage"], true);
        assert_eq!(body["page"], "brand-new-page");
        assert_eq!(raw["result"]["content"][1]["type"], "image", "dryRun still previews");
        assert_eq!(snapshot(&dir), before, "dryRun edit on a new page touched disk");

        // atomic_create dryRun on a new page, with a create_page op.
        let (body, _) = call(
            &mut server,
            "atomic_create",
            json!({ "page": "Another Page", "dryRun": true, "strict": false,
                    "ops": [
                        { "op": "create_page", "name": "Side Page" },
                        { "op": "add_frame", "label": "Draft", "x": 0, "y": 0, "width": 300, "height": 200, "fill": "bg" }
                    ] }),
        );
        assert_eq!(body["committed"], false);
        assert_eq!(snapshot(&dir), before, "dryRun create touched disk");
        assert_eq!(fs::read(dir.join("pages.json")).unwrap(), manifest_before);

        // Committed create_page of an existing name is skipped, never duplicated as `-2`.
        let (body, _) = call(
            &mut server,
            "atomic_edit",
            json!({ "strict": false, "ops": [{ "op": "create_page", "name": "Launch Deck" }, { "op": "create_page", "name": "Side Page", "kind": "board" }] }),
        );
        assert_eq!(body["committed"], true);
        assert_eq!(body["createdPages"][0]["id"], "side-page");
        assert!(body["warnings"].to_string().contains("already exists"));
        assert!(!dir.join("pages/launch-deck-2.json").exists());
        assert!(dir.join("pages/side-page.json").is_file());

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&scratch);
    }

    #[test]
    fn atomic_page_lifecycle_move_import_pass_and_synthesize() {
        let t = temp_project("page-target");
        let a = temp_project("page-pass-a");
        let b = temp_project("page-pass-b");
        let m = temp_project("page-move");
        let mut server = Server::new(None);
        for (dir, frame) in [(&t, "Target Main"), (&a, "A Main"), (&b, "B Main"), (&m, "M Main")] {
            seed_project(&mut server, dir, frame);
        }
        let ps = |d: &PathBuf| d.display().to_string();

        // list / create / rename / reorder / duplicate / delete
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "list" }));
        assert_eq!(body["pages"].as_array().unwrap().len(), 1);
        assert_eq!(body["pages"][0]["isMain"], true);
        assert_eq!(body["pages"][0]["frameCount"], 1);
        assert_eq!(body["pages"][0]["layerCount"], 2);
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "create", "name": "Notes", "kind": "board" }));
        assert_eq!(body["page"]["kind"], "board");
        call_err(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "create", "name": "notes" }));
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "rename", "page": "notes", "name": "Moodboard" }));
        assert_eq!(body["page"]["name"], "Moodboard");
        assert_eq!(body["page"]["id"], "notes");
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "reorder", "page": "Moodboard", "index": 0 }));
        assert_eq!(body["pages"][0]["id"], "notes");
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "duplicate", "page": "main", "name": "Main Copy" }));
        assert_eq!(body["page"]["id"], "main-copy");
        let main_uids: Vec<String> = load_project(&t.join("atomic.json")).unwrap().0.nodes.values().filter_map(|n| n.uid.clone()).collect();
        let copy = crate::pages::read_page_scene(&t, &crate::pages::load_manifest(&t).find("main-copy").unwrap().clone()).unwrap();
        assert_eq!(copy.order.len(), 2);
        assert!(copy.nodes.values().all(|n| n.uid.as_ref().is_none_or(|u| !main_uids.contains(u))));
        let err = call_err(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "delete", "page": "main" }));
        assert!(err.contains("main page"), "{err}");
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "delete", "page": "main-copy" }));
        assert_eq!(body["deleted"]["id"], "main-copy");
        assert!(!t.join("pages/main-copy.json").exists());
        assert!(t.join(".atomic-history/deleted-pages").is_dir());

        // Project A: a branch pass with an image asset and a custom token.
        let scratch = temp_project("page-assets");
        fs::create_dir_all(&scratch).unwrap();
        let png = tiny_png(&scratch);
        call(
            &mut server,
            "atomic_edit",
            json!({ "project": ps(&a), "branch": "alt", "strict": false, "ops": [
                { "op": "set_token", "role": "brand_teal", "value": "#1F8A85" },
                { "op": "add_frame", "ref": "h", "label": "Hero A", "x": 600, "y": 40, "width": 320, "height": 240, "fill": "brand_teal" },
                { "op": "add_image", "label": "Photo A", "parent": "h", "path": png.display().to_string(), "x": 620, "y": 60, "width": 80, "height": 80 },
                { "op": "add_text", "label": "Caption A", "parent": "h", "x": 620, "y": 160, "content": "Pass A", "role": "body", "fill": "ink" }
            ] }),
        );
        // Project B: a page pass.
        call(
            &mut server,
            "atomic_create",
            json!({ "project": ps(&b), "page": "Explore", "strict": false, "ops": [
                { "op": "add_frame", "ref": "e", "label": "Explore B", "x": 0, "y": 0, "width": 300, "height": 200, "fill": "surface" },
                { "op": "add_shape", "label": "Dot B", "parent": "e", "kind": "Circle", "x": 20, "y": 20, "width": 30, "height": 30, "fill": "accent" }
            ] }),
        );
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "import_pass", "fromProject": ps(&a), "fromBranch": "alt", "asPage": "pass-a" }));
        assert_eq!(body["page"].is_null(), true);
        assert_eq!(body["transfer"]["page"]["id"], "pass-a");
        assert_eq!(body["transfer"]["tokens"], json!(["brand_teal"]));
        let asset = body["transfer"]["assets"][0].as_str().unwrap().to_owned();
        assert!(t.join(&asset).is_file(), "asset {asset} copied");
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": format!("file://{}", ps(&t).replace('\\', "/")), "action": "import_pass", "fromProject": ps(&b), "fromPage": "Explore", "asPage": "pass-b" }));
        assert_eq!(body["transfer"]["page"]["id"], "pass-b");
        let style_t = fs::read_to_string(t.join("style.json")).unwrap();
        assert!(style_t.to_ascii_lowercase().contains("#1f8a85"));

        // Synthesize: Hero A from pass-a plus every frame of pass-b, laid out left to right.
        let (body, _) = call(
            &mut server,
            "atomic_page",
            json!({ "project": ps(&t), "action": "synthesize", "targetPage": "Final", "kind": "canvas",
                    "sources": [ { "page": "pass-a", "frames": ["Hero A"] }, { "page": "pass-b" } ] }),
        );
        let frames = body["frames"].as_array().unwrap();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["sourcePage"], "pass-a");
        assert_eq!(frames[0]["x"], 0.0);
        assert_eq!(frames[1]["sourcePage"], "pass-b");
        assert_eq!(frames[1]["x"], 400.0, "320 wide + 80 gap");
        let manifest = crate::pages::load_manifest(&t);
        let fin = crate::pages::read_page_scene(&t, manifest.find("final").unwrap()).unwrap();
        fin.validate().unwrap();
        assert_eq!(fin.order.len(), 5, "2 frames + 3 descendants");
        let uids: HashSet<_> = fin.nodes.values().filter_map(|n| n.uid.clone()).collect();
        assert_eq!(uids.len(), 5, "every node has its own uid");
        for src in ["pass-a", "pass-b"] {
            let sc = crate::pages::read_page_scene(&t, manifest.find(src).unwrap()).unwrap();
            assert!(sc.nodes.values().all(|n| n.uid.as_ref().is_none_or(|u| !uids.contains(u))));
        }
        let photo = fin.nodes.values().find(|n| n.label() == "Photo A").unwrap();
        assert_eq!(photo.image.as_deref(), Some(asset.as_str()));
        let hero = fin.order.iter().copied().find(|&id| fin.nodes[id].label() == "Hero A").unwrap();
        assert_eq!(photo.parent, Some(hero));
        assert_eq!((photo.x, photo.y), (20.0, 20.0), "children shift with their frame");

        // Move Final into project M: assets travel, M's own token value is never overwritten.
        call(&mut server, "atomic_edit", json!({ "project": ps(&m), "strict": false, "ops": [{ "op": "set_token", "role": "brand_teal", "value": "#000080" }] }));
        let (body, _) = call(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "move", "page": "final", "toProject": ps(&m), "asName": "From Target", "removeSource": true }));
        assert_eq!(body["transfer"]["removedSource"], true);
        assert_eq!(body["transfer"]["page"]["id"], "from-target");
        assert!(m.join(&asset).is_file());
        assert!(!t.join("pages/final.json").exists());
        let style_m = fs::read_to_string(m.join("style.json")).unwrap().to_ascii_lowercase();
        assert!(style_m.contains("#000080") && !style_m.contains("#1f8a85"));
        let err = call_err(&mut server, "atomic_page", json!({ "project": ps(&t), "action": "move", "page": "main", "toProject": ps(&m), "removeSource": true }));
        assert!(err.contains("main page"), "{err}");

        for d in [&t, &a, &b, &m, &scratch] {
            let _ = fs::remove_dir_all(d);
        }
    }

    #[test]
    fn page_groups_and_provenance_round_trip() {
        let dir = temp_project("page-groups-prov");
        let mut server = Server::new(None);
        let p = dir.display().to_string();

        call(
            &mut server,
            "atomic_create",
            json!({
                "project": p,
                "threadId": "thr-1",
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Home Screen", "x": 0, "y": 0, "width": 320, "height": 200, "fill": "surface" },
                    { "op": "add_text", "label": "Title", "parent": "f", "x": 20, "y": 20, "content": "Hello", "role": "headline", "fill": "ink" }
                ]
            }),
        );
        let (created, _) = call(
            &mut server,
            "atomic_page",
            json!({ "project": p, "action": "create", "name": "Brand Guide", "kind": "guide" }),
        );
        assert_eq!(created["page"]["id"], "brand-guide");

        let (grouped, _) = call(
            &mut server,
            "atomic_page",
            json!({ "project": p, "action": "set_group", "page": "main", "group": "Core Screens" }),
        );
        assert_eq!(grouped["page"]["group"], "Core Screens");

        let (listed, _) = call(
            &mut server,
            "atomic_page",
            json!({ "project": p, "action": "list", "includeProvenance": true }),
        );
        let pages = listed["pages"].as_array().unwrap();
        let main_row = pages.iter().find(|r| r["id"] == "main").unwrap();
        assert_eq!(main_row["group"], "Core Screens");
        assert_eq!(main_row["effectiveGroup"], "Core Screens");
        let guide_row = pages.iter().find(|r| r["id"] == "brand-guide").unwrap();
        assert_eq!(guide_row["effectiveGroup"], "Brand & System");

        let prov = &listed["provenance"];
        assert!(prov["stepsScanned"].as_u64().unwrap() >= 1);
        let by_thread = prov["byThread"].as_array().unwrap();
        assert_eq!(by_thread[0]["threadId"], "thr-1");
        assert_eq!(by_thread[0]["pages"], json!(["main"]));
        assert!(!by_thread[0]["frames"].as_array().unwrap().is_empty());

        // Normal atomic_inspect stays lean (no provenance unless opted in).
        let (plain_insp, _) = call(&mut server, "atomic_inspect", json!({ "project": p, "summaryOnly": true }));
        assert!(plain_insp.get("provenance").is_none());
        let (prov_insp, _) = call(
            &mut server,
            "atomic_inspect",
            json!({ "project": p, "summaryOnly": true, "includeProvenance": true }),
        );
        assert_eq!(prov_insp["provenance"]["byThread"][0]["threadId"], "thr-1");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn page_lint_style_tile_divergence() {
        let dir = temp_project("page-lint-div");
        let mut server = Server::new(None);
        let p = dir.display().to_string();

        // Two identical style-tile frames (colour-swap / zero divergence) -> ok: false.
        call(
            &mut server,
            "atomic_create",
            json!({
                "project": p,
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "t1", "label": "Tile A", "x": 0, "y": 0, "width": 320, "height": 220, "fill": "bg" },
                    { "op": "add_shape", "label": "Card A", "parent": "t1", "kind": "Rectangle", "x": 24, "y": 24, "width": 120, "height": 80, "fill": "surface", "cornerRadius": 8 },
                    { "op": "add_frame", "ref": "t2", "label": "Tile B", "x": 400, "y": 0, "width": 320, "height": 220, "fill": "bg" },
                    { "op": "add_shape", "label": "Card B", "parent": "t2", "kind": "Rectangle", "x": 424, "y": 24, "width": 120, "height": 80, "fill": "surface", "cornerRadius": 8 }
                ]
            }),
        );
        let (rep, _) = call(
            &mut server,
            "atomic_lint",
            json!({ "project": p, "checkDivergence": true }),
        );
        assert!(rep.get("divergence").is_some(), "divergence report must be included");
        assert_eq!(rep["divergence"]["ok"], false);
        assert_eq!(rep["divergence"]["tiles"].as_array().unwrap().len(), 2);
        assert_eq!(rep["divergence"]["pairs"].as_array().unwrap().len(), 1);

        // Also test explicit `tilePages` comparing sibling pages.
        call(
            &mut server,
            "atomic_create",
            json!({
                "project": p,
                "page": "Tile Two",
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "t2", "label": "Tile Two", "x": 0, "y": 0, "width": 320, "height": 220, "fill": "surface" },
                    { "op": "add_shape", "label": "Pill", "parent": "t2", "kind": "Rectangle", "x": 48, "y": 48, "width": 120, "height": 60, "fill": "accent", "cornerRadius": 20 }
                ]
            }),
        );
        let (rep_pages, _) = call(
            &mut server,
            "atomic_lint",
            json!({ "project": p, "checkDivergence": true, "tilePages": ["main", "Tile Two"] }),
        );
        assert_eq!(rep_pages["divergence"]["tiles"].as_array().unwrap().len(), 2);
        assert_eq!(rep_pages["divergence"]["pairs"].as_array().unwrap().len(), 1);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_to_parent_and_cascade_children() {
        let dir = temp_project("relative");
        let mut server = Server::new(Some(dir.clone()));
        call(
            &mut server,
            "atomic_create",
            json!({ "strict": false, "renderPng": false, "relativeToParent": true, "ops": [
                { "op": "add_frame", "ref": "card", "label": "Card", "x": 100, "y": 200, "width": 400, "height": 300, "fill": "bg" },
                { "op": "add_shape", "label": "Chip", "parent": "card", "kind": "Rectangle", "x": 10, "y": 20, "width": 40, "height": 20, "fill": "accent" },
                { "op": "add_text", "label": "Body", "parent": "card", "x": 16, "y": 60, "content": "Hello", "role": "body", "fill": "ink" }
            ] }),
        );
        call(
            &mut server,
            "atomic_edit",
            json!({ "strict": false, "ops": [
                { "op": "add_shape", "label": "Absolute", "parent": "Card", "kind": "Rectangle", "x": 120, "y": 230, "width": 10, "height": 10, "fill": "accent" },
                { "op": "add_shape", "label": "Relative", "parent": "Card", "relative": true, "kind": "Rectangle", "x": 5, "y": 5, "width": 10, "height": 10, "fill": "accent" },
                { "op": "update_node", "target": "Body", "relative": true, "x": 30 }
            ] }),
        );
        let get = |label: &str| {
            let (sc, _) = load_project(&dir.join("atomic.json")).unwrap();
            let n = sc.nodes.values().find(|n| n.label() == label).unwrap();
            (n.x, n.y)
        };
        assert_eq!(get("Chip"), (110.0, 220.0));
        assert_eq!(get("Body").1, 260.0);
        assert_eq!(get("Body").0, 130.0, "update_node relative x");
        assert_eq!(get("Absolute"), (120.0, 230.0), "default stays absolute");
        assert_eq!(get("Relative"), (105.0, 205.0));

        call(
            &mut server,
            "atomic_edit",
            json!({ "strict": false, "ops": [{ "op": "update_node", "target": "Card", "x": 300, "y": 250, "cascadeChildren": true }] }),
        );
        assert_eq!(get("Card"), (300.0, 250.0));
        assert_eq!(get("Chip"), (310.0, 270.0));
        assert_eq!(get("Relative"), (305.0, 255.0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compact_replies_open_page_links_and_flow_label_alias() {
        let dir = temp_project("compact");
        let mut server = Server::new(Some(dir.clone()));
        seed_project(&mut server, &dir, "Main");

        // strictBlocked: tiny diagnostics, never an inline image.
        let (body, raw) = call(
            &mut server,
            "atomic_edit",
            json!({ "strict": true, "renderPng": true, "ops": [{ "op": "update_node", "target": "Main Title", "fill": "bg" }] }),
        );
        assert_eq!(body["strictBlocked"], true);
        assert_eq!(raw["result"]["content"].as_array().unwrap().len(), 1);
        // The refusal is the first line, and the whole reply is still one JSON object.
        assert_eq!(raw["result"]["isError"], false);
        let first = raw["result"]["content"][0]["text"].as_str().unwrap().lines().next().unwrap();
        assert!(first.starts_with("{\"notSaved\":\"NOT SAVED, nothing was changed. Blocked by strict lint gate"), "{first}");
        assert!(first.contains("error") && first.contains("contrast"), "{first}");
        assert!(raw["result"].get("structuredContent").is_none(), "Claude Code would show only that field");

        // includePngBase64:false writes outPath without the inline image.
        let out = dir.join("out").join("preview.png");
        let (body, raw) = call(
            &mut server,
            "atomic_edit",
            json!({ "strict": false, "renderPng": true, "includePngBase64": false, "outPath": out.display().to_string(),
                    "ops": [{ "op": "update_node", "target": "Main Title", "content": "Hello again" }] }),
        );
        assert_eq!(body["committed"], true);
        assert_eq!(raw["result"]["content"].as_array().unwrap().len(), 1);
        assert!(out.is_file());

        // summaryOnly inspect stays compact.
        let (body, _) = call(&mut server, "atomic_inspect", json!({ "summaryOnly": true }));
        assert!(body["nodes"].is_null() && body["palette"].is_null());
        assert_eq!(body["frameCount"], 1);
        assert!(body["tokens"].as_array().unwrap().iter().any(|t| t == "accent"));

        // atomic_open keeps the page in the link.
        call(&mut server, "atomic_page", json!({ "action": "create", "name": "Launch Deck", "kind": "deck" }));
        let (body, _) = call(&mut server, "atomic_open", json!({ "page": "Launch Deck", "frame": "Cover" }));
        let url = body["atomicUrl"].as_str().unwrap();
        assert!(url.contains("&page=launch-deck"), "{url}");
        assert_eq!(crate::recent::parse_atomic_url(url).unwrap().page.as_deref(), Some("launch-deck"));

        // Flow nodes accept `label` as an alias of `title`.
        let (body, _) = call(
            &mut server,
            "atomic_flow_edit",
            json!({ "upsertNodes": [
                { "id": "start", "kind": "note", "label": "Start here", "x": 0, "y": 0 },
                { "id": "end", "kind": "note", "title": "Done", "label": "ignored", "x": 200, "y": 0 }
            ] }),
        );
        assert_eq!(body["committed"], true);
        let flow = crate::journey::load_flow(&dir).unwrap();
        assert_eq!(flow.nodes.iter().find(|n| n.id == "start").unwrap().title, "Start here");
        assert_eq!(flow.nodes.iter().find(|n| n.id == "end").unwrap().title, "Done");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn mcp_single_turn_create_strict_gate_edit_render_and_rollback() {
        let dir = std::env::temp_dir().join(format!("atomic-mcp-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));

        // 1. Initialize & list tools.
        let init = rpc(&mut server, "initialize", json!({ "protocolVersion": "2024-11-05" }));
        assert_eq!(init["result"]["serverInfo"]["name"], "atomic");
        let list = rpc(&mut server, "tools/list", json!({}));
        assert_eq!(list["result"]["tools"].as_array().unwrap().len(), 17);

        // Notifications return None.
        assert!(server.handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none());

        // 2. Single-turn create with frame + auto-layout + shape + text -> returns bounds, lint, and inline PNG.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "editorial_warm",
                    "strict": true,
                    "renderPng": true,
                    "ops": [
                        {
                            "op": "add_frame",
                            "ref": "card",
                            "label": "Hero Card",
                            "x": 0,
                            "y": 0,
                            "width": 520,
                            "height": 320,
                            "fill": "bg",
                            "flow": { "axis": "vertical", "gap": 18, "padding": 32, "align": "start", "hug": false }
                        },
                        {
                            "op": "add_shape",
                            "ref": "badge",
                            "kind": "Circle",
                            "label": "Mark",
                            "parent": "card",
                            "width": 56,
                            "height": 56,
                            "fill": "accent"
                        },
                        {
                            "op": "add_text",
                            "ref": "heading",
                            "label": "Headline",
                            "parent": "card",
                            "content": "Atomic",
                            "role": "headline",
                            "fill": "ink"
                        }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let content = created["result"]["content"].as_array().unwrap();
        assert_eq!(content.len(), 2, "expected text + inline PNG image block");
        assert_eq!(content[1]["type"], "image");
        assert_eq!(content[1]["mimeType"], "image/png");
        assert!(content[1]["data"].as_str().unwrap().starts_with("iVBORw0KGgo"));

        let body: Value = serde_json::from_str(content[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["committed"], true);
        assert_eq!(body["lint"]["ok"], true);
        let first_ckpt = body["checkpoint"].as_str().unwrap().to_owned();
        let disk_before = fs::read(dir.join("atomic.json")).unwrap();

        // 3. Transactional strict gate: low-contrast overflowing text must NOT touch disk.
        let blocked = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        {
                            "op": "update_node",
                            "target": "Headline",
                            "fill": "bg"
                        }
                    ]
                }
            }),
        );
        assert_eq!(blocked["result"]["isError"], false);
        let blocked_body: Value =
            serde_json::from_str(blocked["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(blocked_body["committed"], false);
        assert_eq!(blocked_body["strictBlocked"], true);
        assert_eq!(fs::read(dir.join("atomic.json")).unwrap(), disk_before);

        // 4. Valid edit commits with checkpoint + inline PNG when requested, then rollback restores clean state.
        let edited = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": true,
                    "renderPng": true,
                    "ops": [
                        { "op": "set_token", "role": "accent", "value": "#FF5934" }
                    ]
                }
            }),
        );
        let edit_body: Value =
            serde_json::from_str(edited["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(edit_body["committed"], true);
        assert_eq!(edited["result"]["content"][1]["type"], "image");

        let rolled = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_rollback",
                "arguments": { "checkpoint": first_ckpt }
            }),
        );
        assert_eq!(rolled["result"]["isError"], false, "{rolled}");
        let inspected = rpc(&mut server, "tools/call", json!({ "name": "atomic_inspect", "arguments": {} }));
        let inspect_body: Value =
            serde_json::from_str(inspected["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_ne!(inspect_body["palette"]["accent"], "#ff5934");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn wave2_and_wave3_nested_frames_appearance_uid_lint_and_slate_contracts() {
        let dir = std::env::temp_dir().join(format!("atomic-w23-{}", uuid::Uuid::new_v4()));
        let inbox = dir.join(".slate-inbox");
        let png_out = dir.join("out-lower-third.png");
        let mut server = Server::new(Some(dir.clone()));

        // Create a 16:9 frame with nested card, appearance props, full flex flow, and Slate hints.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "studio_slate",
                    "renderPng": false,
                    "ops": [
                        {
                            "op": "add_frame",
                            "ref": "stage",
                            "label": "Lower Third",
                            "x": 0,
                            "y": 0,
                            "width": 1280,
                            "height": 720,
                            "fill": "bg",
                            "clipContent": true
                        },
                        {
                            "op": "add_frame",
                            "ref": "badge",
                            "label": "Speaker Pill",
                            "parent": "stage",
                            "x": 96,
                            "y": 540,
                            "width": 420,
                            "height": 96,
                            "fill": "surface",
                            "cornerRadius": 18,
                            "stroke": { "color": "border", "width": 2 },
                            "opacity": 0.94,
                            "shadow": { "x": 0, "y": 10, "blur": 24, "color": "#000000", "opacity": 0.3 },
                            "flow": {
                                "axis": "horizontal",
                                "gap": 16,
                                "padding": 20,
                                "paddingSides": [16, 24, 16, 24],
                                "align": "center",
                                "justify": "space_between",
                                "wrap": false
                            }
                        },
                        {
                            "op": "add_text",
                            "ref": "title",
                            "label": "Speaker Name",
                            "parent": "badge",
                            "content": "Alex Rivera",
                            "role": "headline",
                            "fill": "ink"
                        },
                        {
                            "op": "add_shape",
                            "ref": "dot",
                            "kind": "Circle",
                            "label": "Live Dot",
                            "parent": "badge",
                            "width": 18,
                            "height": 18,
                            "fill": "accent",
                            "rotationDeg": 45
                        },
                        {
                            "op": "set_slate_hints",
                            "lightDeg": 135,
                            "safeMarginPx": 64,
                            "aspect": "16:9"
                        }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let body: Value =
            serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let nodes = body["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 4);
        let stage_uid = nodes[0]["uid"].as_str().expect("stage uid").to_owned();
        let pill_uid = nodes[1]["uid"].as_str().expect("pill uid").to_owned();
        assert_eq!(nodes[0]["clipContent"], true);
        assert_eq!(nodes[1]["cornerRadius"], 18.0);
        assert_eq!(nodes[1]["stroke"]["width"], 2.0);
        assert_eq!(nodes[1]["flow"]["justify"], "space_between");
        assert_eq!(nodes[3]["rotationDeg"], 45.0);

        // Verify additive style.json hints survived commit cleanly.
        let style_json: Value =
            serde_json::from_str(&fs::read_to_string(dir.join("style.json")).unwrap()).unwrap();
        assert_eq!(style_json["lighting"]["azimuthDeg"], 135.0);
        assert_eq!(style_json["safeArea"]["marginPx"], 64.0);
        assert_eq!(style_json["safeArea"]["aspect"], "16:9");

        // Lint passes for 16:9 + 64px safe margin, and fails on 9:16 aspect mismatch.
        let lint_ok = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_lint",
                "arguments": { "select": stage_uid, "safeMarginPx": 64, "aspect": "16:9" }
            }),
        );
        let lint_ok_body: Value =
            serde_json::from_str(lint_ok["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(lint_ok_body["ok"], true, "{lint_ok_body}");

        let lint_bad_aspect = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_lint",
                "arguments": { "select": stage_uid, "aspect": "9:16" }
            }),
        );
        let bad_aspect_body: Value =
            serde_json::from_str(lint_bad_aspect["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(
            bad_aspect_body["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "aspect_mismatch")
        );

        // Move pill into unsafe edge zone via UID targeting -> safe_area_violation error.
        let moved = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": false,
                    "renderPng": false,
                    "ops": [{ "op": "update_node", "target": pill_uid, "x": 8, "y": 8 }]
                }
            }),
        );
        assert_eq!(moved["result"]["isError"], false, "{moved}");
        let lint_unsafe = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_lint",
                "arguments": { "select": stage_uid, "safeMarginPx": 64 }
            }),
        );
        let unsafe_body: Value =
            serde_json::from_str(lint_unsafe["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(
            unsafe_body["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|f| f["code"] == "safe_area_violation")
        );

        // Render PNG by stable UID + drop portable manifest into .slate-inbox.
        let rendered = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "format": "png",
                    "select": stage_uid,
                    "outPath": png_out.display().to_string(),
                    "slateInbox": inbox.display().to_string(),
                    "transparent": true
                }
            }),
        );
        assert_eq!(rendered["result"]["isError"], false, "{rendered}");
        let render_body: Value =
            serde_json::from_str(rendered["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        let sha = render_body["sha256"].as_str().expect("sha256");
        assert_eq!(sha.len(), 64);
        let manifest_path = PathBuf::from(render_body["inboxManifest"].as_str().unwrap());
        let manifest: Value =
            serde_json::from_str(&fs::read_to_string(&manifest_path).unwrap()).unwrap();
        assert_eq!(manifest["sha256"], sha);
        assert_eq!(manifest["atomicLink"]["frameUid"], stage_uid);
        assert_eq!(manifest["atomicLink"]["transparent"], true);

        // Verify SlateContext::load with valid backdrop & rejection of path traversal.
        let ctx_dir = dir.join("slate-ctx");
        fs::create_dir_all(&ctx_dir).unwrap();
        fs::copy(&png_out, ctx_dir.join("backdrop.png")).unwrap();
        let ctx_file = ctx_dir.join("slate-context.json");
        fs::write(
            &ctx_file,
            serde_json::to_vec_pretty(&json!({
                "schemaVersion": 1,
                "size": [1280, 720],
                "safeMarginPx": 64,
                "playheadMs": 12450,
                "backdropFile": "backdrop.png"
            }))
            .unwrap(),
        )
        .unwrap();
        let ctx = crate::slate::SlateContext::load(&ctx_file).expect("valid slate context");
        assert_eq!(ctx.size, [1280, 720]);
        assert_eq!(ctx.safe_margin_px, 64.0);
        assert_eq!(ctx.playhead_ms, Some(12450));
        assert!(ctx.backdrop_pixels.is_some());

        let bad_ctx_file = ctx_dir.join("bad-context.json");
        fs::write(
            &bad_ctx_file,
            serde_json::to_vec_pretty(&json!({
                "schemaVersion": 1,
                "size": [1280, 720],
                "backdropFile": "../out-lower-third.png"
            }))
            .unwrap(),
        )
        .unwrap();
        assert!(crate::slate::SlateContext::load(&bad_ctx_file).is_err());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn wave5_mcp_components_from_frames_instances_overrides_push_matrix_lint_and_tsx() {
        let dir = std::env::temp_dir().join(format!("atomic-w5-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));

        // Create two state frames, consolidate into 1 ComponentDef with codeLink + frameClass, insert 2nd instance, override, push, lint matrix, and render typed TSX.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "editorial_warm",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "p1", "label": "Primary", "x": 0, "y": 0, "width": 200, "height": 52, "fill": "accent", "cornerRadius": 10 },
                        { "op": "add_text", "parent": "p1", "label": "Label", "content": "Publish", "role": "body", "x": 24, "y": 14, "fill": "on_accent" },
                        { "op": "add_frame", "ref": "p2", "label": "Subtle", "x": 260, "y": 0, "width": 200, "height": 52, "fill": "surface", "cornerRadius": 10 },
                        { "op": "add_text", "parent": "p2", "label": "Label", "content": "Publish", "role": "body", "x": 284, "y": 14, "fill": "ink" },
                        {
                            "op": "create_component",
                            "ref": "btn1",
                            "name": "Action Button",
                            "fromFrames": ["p1", "p2"],
                            "variantProp": "tone",
                            "frameClass": "message",
                            "codeLink": { "package": "@cello-kit/ui", "file": "src/ActionButton.tsx", "exportName": "ActionButton" },
                            "disqualifier": "Never use for multi-row tabular actions"
                        },
                        {
                            "op": "insert_instance",
                            "ref": "btn2",
                            "componentId": "cmp_action_button",
                            "x": 0,
                            "y": 90,
                            "props": { "tone": "subtle", "label": "Cancel" }
                        }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let insp = rpc(&mut server, "tools/call", json!({ "name": "atomic_inspect", "arguments": {} }));
        let ibody: Value =
            serde_json::from_str(insp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ibody["components"].as_array().unwrap().len(), 1);
        assert_eq!(ibody["components"][0]["instanceCount"], 2);
        assert_eq!(ibody["components"][0]["codeLink"]["exportName"], "ActionButton");

        // Lint variant × mode matrix in <1 ms!
        let ml = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_lint",
                "arguments": { "lintComponentMatrix": true }
            }),
        );
        let mlbody: Value =
            serde_json::from_str(ml["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(mlbody["componentMatrix"]["combinationsChecked"].as_u64().unwrap() >= 2);
        assert_eq!(mlbody["componentMatrix"]["ok"], true, "{mlbody}");

        // Typed TSX render emits ActionButtonProps + codeLink header + tone union!
        let tsx = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": { "format": "tsx", "componentId": "cmp_action_button" }
            }),
        );
        let tbody: Value =
            serde_json::from_str(tsx["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let src = tbody["tsx"].as_str().unwrap();
        assert!(src.contains("src/ActionButton.tsx#ActionButton"), "{src}");
        assert!(src.contains("export interface ActionButtonProps"), "{src}");
        assert!(src.contains("\"primary\" | \"subtle\""), "{src}");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_wave6_frame_class_draft_and_declared_break_strict_by_default() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-mcp-w6-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        let mut server = Server::new(Some(dir.clone()));

        // Draft frame with low-contrast text: strict MCP lint MUST still block by default!
        let rejected = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Card", "x": 0, "y": 0, "width": 320, "height": 180, "fill": "bg", "draft": true, "frameClass": "reading" },
                        { "op": "add_text", "parent": "f", "label": "Body", "content": "Unreadable", "role": "body", "x": 20, "y": 20, "fill": "bg" }
                    ]
                }
            }),
        );
        let rbody: Value = serde_json::from_str(
            rejected["result"]["content"][0]["text"].as_str().unwrap(),
        )
        .unwrap();
        assert_eq!(rbody["committed"], false, "{rbody}");
        assert_eq!(rbody["lint"]["ok"], false, "{rbody}");

        // Now create with strict: false, verify atomic_lint is strict by default and skipDrafts silences it.
        let saved = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Card", "x": 0, "y": 0, "width": 320, "height": 180, "fill": "bg", "draft": true, "frameClass": "reading" },
                        { "op": "add_text", "ref": "t", "parent": "f", "label": "Body", "content": "Unreadable", "role": "body", "x": 20, "y": 20, "fill": "bg" }
                    ]
                }
            }),
        );
        assert_eq!(saved["result"]["isError"], false, "{saved}");

        let strict_lint = rpc(&mut server, "tools/call", json!({ "name": "atomic_lint", "arguments": {} }));
        let sbody: Value = serde_json::from_str(strict_lint["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(sbody["ok"], false, "{sbody}");

        let quiet_lint = rpc(
            &mut server,
            "tools/call",
            json!({ "name": "atomic_lint", "arguments": { "skipDrafts": true } }),
        );
        let qbody: Value = serde_json::from_str(quiet_lint["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(qbody["ok"], true, "{qbody}");
        assert_eq!(qbody["skippedDraftFrames"], 1);

        // Tag declaredBreak -> strict lint passes with silencedCount == 1.
        let edit = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": true,
                    "ops": [
                        { "op": "update_node", "target": "Body", "declaredBreak": "Deliberate ghosted watermark" }
                    ]
                }
            }),
        );
        assert_eq!(edit["result"]["isError"], false, "{edit}");
        let ebody: Value = serde_json::from_str(edit["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ebody["lint"]["ok"], true);
        assert_eq!(ebody["lint"]["silencedCount"], 1);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_wave7a_delete_instance_and_dry_run_image_zero_write() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-mcp-w7a-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&dir).unwrap();
        let src_png = dir.join("source.png");
        let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([40, 120, 220, 255]));
        img.save(&src_png).unwrap();

        let mut server = Server::new(Some(dir.clone()));
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "Card", "x": 0, "y": 0, "width": 240, "height": 100, "fill": "surface" },
                        { "op": "add_text", "parent": "f1", "label": "Label", "content": "Hello", "role": "body", "x": 20, "y": 24, "fill": "ink" },
                        { "op": "create_component", "ref": "c1", "target": "f1", "name": "Badge" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // dryRun add_image must NOT write to <project>/images/!
        let dry = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "dryRun": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_image", "path": src_png.to_string_lossy(), "x": 300, "y": 0, "width": 64, "height": 64 }
                    ]
                }
            }),
        );
        assert_eq!(dry["result"]["isError"], false, "{dry}");
        assert!(!dir.join("images").exists(), "dryRun must not write staged images");

        // Deleting a component instance removes its synced template children cleanly.
        let del = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": false,
                    "renderPng": false,
                    "ops": [
                        { "op": "delete_node", "target": "Card" }
                    ]
                }
            }),
        );
        assert_eq!(del["result"]["isError"], false, "{del}");
        let dbody: Value = serde_json::from_str(del["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(dbody["committed"], true);
        assert_eq!(dbody["nodes"].as_array().unwrap().len(), 0);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_wave8_resources_vessels_and_paged_deck_html_with_synced_pdf() {
        let dir = std::env::temp_dir().join(format!("atomic-w8-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));

        // 1. Verify embedded MCP Resources (`resources/list` + `resources/read`).
        let init = rpc(&mut server, "initialize", json!({ "protocolVersion": "2024-11-05" }));
        assert!(init["result"]["capabilities"]["resources"].is_object());
        let rlist = rpc(&mut server, "resources/list", json!({}));
        assert_eq!(rlist["result"]["resources"].as_array().unwrap().len(), 11);
        for uri in [
            "atomic://docs/index",
            "atomic://docs/onboarding",
            "atomic://docs/review",
            "atomic://docs/handoff",
            "atomic://docs/mcp-reference",
            "atomic://docs/workflows",
            "atomic://docs/vessels",
            "atomic://docs/ops",
            "atomic://docs/shaders-and-motion",
            "atomic://docs/board-and-flows",
            "atomic://skills/index",
        ] {
            let r = rpc(&mut server, "resources/read", json!({ "uri": uri }));
            let text = r["result"]["contents"][0]["text"].as_str().unwrap();
            assert!(!text.is_empty(), "empty resource {uri}");
            if uri == "atomic://docs/index" {
                assert!(text.len() <= 1500, "index too large: {} bytes", text.len());
                assert!(text.contains("atomic://docs/onboarding"));
                assert!(text.contains("atomic://docs/shaders-and-motion"));
                assert!(text.contains("atomic://docs/review"));
                assert!(text.contains("atomic://docs/handoff"));
                assert!(text.contains("atomic://skills/index"));
            }
        }

        // 2. Instantiate full 6-slide 97/3 deck-pacing-sequence strictly via MCP.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        {
                            "op": "instantiate_vessel",
                            "vesselId": "deck-pacing-sequence",
                            "title": "Q4 Design System Review"
                        },
                        { "op": "sync_taste_bank" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let body: Value =
            serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(body["committed"], true, "{body}");
        assert_eq!(body["lint"]["ok"], true, "{body}");
        assert!(dir.join(".atomic-taste-bank/kit-catalog.cache.json").is_file());

        // 3. Render canonical paged reactive HTML + strictly synced disposable PDF.
        let out_html = dir.join("out/q4-deck.html");
        let rendered = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "format": "deck_html",
                    "outPath": out_html.to_string_lossy(),
                    "syncedPdf": true
                }
            }),
        );
        assert_eq!(rendered["result"]["isError"], false, "{rendered}");
        let rbody: Value =
            serde_json::from_str(rendered["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(rbody["receipt"]["pageCount"], 6);
        assert_eq!(rbody["receipt"]["hasPreFlight"], true);
        assert_eq!(rbody["receipt"]["datasetCount"], 1);
        assert!(out_html.is_file());
        assert!(out_html.with_extension("pdf").is_file());
        assert!(out_html.with_extension("receipt.json").is_file());
        let html_src = fs::read_to_string(&out_html).unwrap();
        assert!(html_src.contains("atomic-model"));
        assert!(html_src.contains("ArrowRight"));
        assert!(html_src.contains("prefers-reduced-motion"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_starter_layout_creates_named_parts_that_later_edits_can_reach() {
        let dir = std::env::temp_dir().join(format!("atomic-starter-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));
        let mut call = |tool: &str, args: Value| {
            let r = rpc(&mut server, "tools/call", json!({ "name": tool, "arguments": args }));
            let text = r["result"]["content"][0]["text"].as_str().unwrap().to_owned();
            serde_json::from_str::<Value>(&text).unwrap_or(json!({ "error": text }))
        };
        let svg = "<svg viewBox='0 0 40 40'><path d='M0 0H40V20H0Z' fill='#0F766E'/></svg>";
        let made = call("atomic_create", json!({ "strict": true, "renderPng": false, "nodes": "none", "relativeToParent": true, "ops": [
            { "op": "set_token", "role": "primary", "value": "#0F766E" },
            { "op": "add_frame", "ref": "sheet", "label": "Sheet", "x": 100, "y": 50, "width": 1500, "height": 960, "fill": "bg" },
            { "op": "instantiate_vessel", "vesselId": "brand-kit", "arrangement": "mark-led", "ref": "kit", "accent": "primary",
              "parent": "sheet", "x": 30, "y": 30, "width": 1440, "height": 900,
              "slots": { "name": "Kestrel Audio", "logo": svg, "colors": ["primary", "ink"] } }
        ] }));
        assert_eq!(made["committed"], true, "{made}");
        assert_eq!(made["lint"]["errorCount"], 0, "{made}");
        assert_eq!(made["starters"][0]["arrangement"], "mark-led");
        assert!(made["starters"][0]["unfilled"].as_array().unwrap().contains(&json!("kit.tagline")));
        assert!(made["refs"]["kit.state2.action"].is_string() && made["refs"]["kit.color.primary"].is_string());

        // A later call reaches a slot by its name, and the logo took the token.
        let edited = call("atomic_edit", json!({ "strict": true, "renderPng": false, "nodes": "none", "ops": [
            { "op": "update_node", "target": "kit.tagline", "content": "Monitor calibration hardware" },
            { "op": "delete_node", "target": "kit.states" }
        ] }));
        assert_eq!(edited["committed"], true, "{edited}");
        let (scene, _) = load_project(&dir.join("atomic.json")).unwrap();
        let by = |l: &str| scene.nodes.values().find(|n| n.label() == l).unwrap_or_else(|| panic!("{l}"));
        assert_eq!((by("kit").x, by("kit").y), (130.0, 80.0));
        assert_eq!(by("kit.logo.art").fill, "primary");
        assert!((by("kit.logo").bounds().center() - by("kit.logo.art").bounds().center()).hypot() < 0.1);
        assert_eq!(by("kit.tagline").text.as_ref().unwrap().content, "Monitor calibration hardware");

        let again = call("atomic_edit", json!({ "ops": [{ "op": "instantiate_vessel", "vesselId": "poster", "ref": "kit", "width": 800, "height": 800 }] }));
        assert!(again.to_string().contains("already names layers"), "{again}");
        let unknown = call("atomic_edit", json!({ "ops": [{ "op": "instantiate_vessel", "vesselId": "moodring" }] }));
        assert!(unknown.to_string().contains("vessel-style-tile") && unknown.to_string().contains("brand-kit"), "{unknown}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_custom_project_font_and_save_lock_reacquire() {
        let dir = std::env::temp_dir().join(format!("atomic-cnt220-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        // Copy a real bundled TTF to a temp custom font file to simulate e.g. `Switchback.ttf`.
        let custom_ttf = dir.join("Switchback.ttf");
        fs::write(&custom_ttf, crate::lettering::rune_fonts()[0]).unwrap();

        let proj = dir.join("proj");
        let mut server = Server::new(Some(proj.clone()));
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "register_font", "path": custom_ttf.to_string_lossy(), "family": "Switchback" },
                        { "op": "add_frame", "ref": "f1", "label": "Hero", "x": 0, "y": 0, "width": 640, "height": 200, "fill": "bg" },
                        { "op": "add_text", "parent": "f1", "label": "Brand", "content": "Switchback Live", "role": "headline", "family": "Switchback", "x": 40, "y": 40, "fill": "ink" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let body: Value =
            serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(body["committed"], true, "{body}");
        assert!(proj.join("fonts/Switchback.ttf").is_file());

        // Subsequent atomic_edit must re-acquire SaveLock cleanly without stale lockup.
        let edited = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "update_node", "target": "Brand", "content": "Switchback Reloaded" }
                    ]
                }
            }),
        );
        assert_eq!(edited["result"]["isError"], false, "{edited}");
        let ebody: Value =
            serde_json::from_str(edited["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(ebody["committed"], true, "{ebody}");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn wave9b_human_auto_pin_blocks_main_and_branch_accept_preserves_pins() {
        let dir = std::env::temp_dir().join(format!("atomic-w9b-branch-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let proj = dir.join("proj");
        let mut server = Server::new(Some(proj.clone()));

        // 1. Agent creates initial frame + headline on main.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "provenance": { "actor": "hive-worker", "ticket": "PROJ-42" },
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "Hero", "x": 0, "y": 0, "width": 640, "height": 280, "fill": "bg" },
                        { "op": "add_text", "parent": "f1", "label": "Title", "content": "Draft Title", "role": "headline", "x": 32, "y": 40, "fill": "ink" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // 2. Simulate Cello manually editing `Title` fill + content in GUI -> auto-pins changed props.
        let main_file = proj.join("atomic.json");
        let (orig_scene, orig_doc) = load_project(&main_file).unwrap();
        let mut human_scene = orig_scene.clone();
        let title_id = *human_scene
            .order
            .iter()
            .find(|&&id| human_scene.nodes[id].label() == "Title")
            .unwrap();
        human_scene.nodes[title_id].fill = "accent".into();
        human_scene.nodes[title_id].text.as_mut().unwrap().content = "Cello Final Copy".into();
        crate::branches::auto_pin_human_edits(&orig_scene, &mut human_scene);
        assert!(human_scene.nodes[title_id].taste_pins.props.iter().any(|p| p == "fill"));
        assert!(human_scene.nodes[title_id].taste_pins.props.iter().any(|p| p == "text"));
        commit_project(&main_file, &human_scene, &orig_doc.pack, "human-gui").unwrap();

        // 3. Headless agent trying to overwrite pinned `Title` on `main` fails closed with TASTE_PINNED.
        let blocked = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "renderPng": false,
                    "ops": [
                        { "op": "update_node", "target": "Title", "fill": "ink", "content": "Agent Overwrite" }
                    ]
                }
            }),
        );
        assert_eq!(blocked["result"]["isError"], false, "{blocked}");
        let bbody: Value =
            serde_json::from_str(blocked["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(bbody["committed"], false, "{bbody}");
        assert_eq!(bbody["errorCode"], "TASTE_PINNED", "{bbody}");
        assert!(!bbody["tasteConflicts"].as_array().unwrap().is_empty());

        // 4. Same agent writes to a named branch + adds a brand new frame cleanly (main untouched!).
        let branched = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "branch": "agent/alt-layout",
                    "provenance": { "actor": "hive-worker", "ticket": "PROJ-42", "summary": "Add secondary frame" },
                    "renderPng": false,
                    "ops": [
                        { "op": "update_node", "target": "Title", "fill": "ink", "content": "Agent Overwrite" },
                        { "op": "add_frame", "ref": "f2", "label": "Detail", "x": 700, "y": 0, "width": 480, "height": 280, "fill": "bg" }
                    ]
                }
            }),
        );
        assert_eq!(branched["result"]["isError"], false, "{branched}");
        let br_body: Value =
            serde_json::from_str(branched["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(br_body["committed"], true, "{br_body}");
        assert_eq!(br_body["branch"], "agent-alt-layout");
        assert!(proj.join(".atomic-branches/agent-alt-layout.json").is_file());

        // Main must still have only 2 nodes (Hero + Title).
        let (still_main, _) = load_project(&main_file).unwrap();
        assert_eq!(still_main.order.len(), 2);

        // 5. Accept branch with default `acceptPinnedOverrides: false` -> adds `Detail` by UID,
        //    preserves Cello's human-pinned fill ("accent") and text ("Cello Final Copy")!
        let accepted = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_branch",
                "arguments": { "action": "accept", "branch": "agent/alt-layout" }
            }),
        );
        assert_eq!(accepted["result"]["isError"], false, "{accepted}");
        let abody: Value =
            serde_json::from_str(accepted["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(abody["accepted"], true, "{abody}");
        assert_eq!(abody["added"], 1);
        assert_eq!(abody["preservedHumanPins"], true);

        let (merged_main, _) = load_project(&main_file).unwrap();
        assert_eq!(merged_main.order.len(), 3);
        let merged_title = merged_main
            .nodes
            .values()
            .find(|n| n.label() == "Title")
            .unwrap();
        assert_eq!(merged_title.fill, "accent");
        assert_eq!(merged_title.text.as_ref().unwrap().content, "Cello Final Copy");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn wave9b_journey_flow_edit_captures_inspect_and_standalone_html() {
        let dir = std::env::temp_dir().join(format!("atomic-w9b-flow-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let proj = dir.join("proj");
        let mut server = Server::new(Some(proj.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "SignIn", "x": 0, "y": 0, "width": 640, "height": 420, "fill": "bg" },
                        { "op": "add_text", "parent": "f1", "label": "Heading", "content": "Welcome back", "role": "headline", "x": 24, "y": 32, "fill": "ink" }
                    ]
                }
            }),
        );
        let cbody: Value =
            serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cbody["committed"], true, "{cbody}");
        let sign_in_uid = cbody["nodes"][0]["uid"].as_str().unwrap().to_string();

        // Build user flow with 4 canonical node kinds, collapsible branch, and deep-link alias.
        let edited = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_flow_edit",
                "arguments": {
                    "title": "Onboarding & Auth Flow",
                    "upsertBranches": [
                        { "id": "b-auth-err", "label": "Auth Failure Branch", "collapsed": false, "nodeIds": ["n-err"] }
                    ],
                    "upsertNodes": [
                        { "id": "n-signin", "kind": "frame", "title": "Sign In", "x": 40, "y": 80, "frameUid": sign_in_uid },
                        { "id": "n-check", "kind": "decision", "title": "Valid Token?", "x": 380, "y": 110 },
                        { "id": "n-err", "kind": "capture", "title": "Inline Error", "x": 700, "y": 240 },
                        { "id": "n-note", "kind": "note", "title": "Retry Policy", "subtitle": "Max 3 attempts before lockout.", "x": 700, "y": 40 }
                    ],
                    "upsertEdges": [
                        { "id": "e1", "from": "n-signin", "to": "n-check", "label": "Submit" },
                        { "id": "e2", "from": "n-check", "to": "n-err", "label": "401", "kind": "error" }
                    ],
                    "setAliases": { "signin": "n-signin", "error": "n-err" }
                }
            }),
        );
        assert_eq!(edited["result"]["isError"], false, "{edited}");
        assert!(proj.join("flow.json").is_file());

        // Attach light + dark captures -> auto-creates gitignored .atomic-captures/.
        let fake_png = dir.join("built-light.png");
        fs::write(&fake_png, b"\x89PNG\r\n\x1a\n").unwrap();
        let attached = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_flow_attach_captures",
                "arguments": {
                    "captures": [
                        { "nodeId": "n-signin", "mode": "light", "path": fake_png.to_string_lossy() },
                        { "nodeId": "n-signin", "mode": "dark", "path": fake_png.to_string_lossy() }
                    ]
                }
            }),
        );
        assert_eq!(attached["result"]["isError"], false, "{attached}");
        assert!(proj.join(".atomic-captures/.gitignore").is_file());

        // Inspect flow confirms linked frame + both captures.
        let inspected = rpc(
            &mut server,
            "tools/call",
            json!({ "name": "atomic_flow_inspect", "arguments": {} }),
        );
        let ibody: Value =
            serde_json::from_str(inspected["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(ibody["linkedFrames"], 1, "{ibody}");
        assert_eq!(ibody["lightCaptures"], 1, "{ibody}");
        assert_eq!(ibody["darkCaptures"], 1, "{ibody}");

        // Export zero-dep standalone journey.html.
        let html_path = dir.join("journey.html");
        let rendered = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": { "format": "journey_html", "outPath": html_path.to_string_lossy() }
            }),
        );
        assert_eq!(rendered["result"]["isError"], false, "{rendered}");
        let html = fs::read_to_string(&html_path).unwrap();
        assert!(html.contains("Onboarding &amp; Auth Flow"));
        assert!(html.contains("data:image/png;base64,"));
        assert!(html.contains("Auth Failure Branch"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn wave10_mcp_add_reference_source_map_dry_run_and_commit() {
        let dir = std::env::temp_dir().join(format!("atomic-w10-ref-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let src_png = dir.join("mood.png");
        image::RgbaImage::from_pixel(24, 24, image::Rgba([30, 144, 255, 255]))
            .save(&src_png)
            .unwrap();
        let proj = dir.join("proj");
        let mut server = Server::new(Some(proj.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "Board", "x": 0, "y": 0, "width": 640, "height": 320, "fill": "bg" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // dryRun must validate Source Map without writing to <project>/references/.
        let dry = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "dryRun": true,
                    "renderPng": false,
                    "ops": [{
                        "op": "add_reference",
                        "path": src_png.to_string_lossy(),
                        "title": "Mobbin Onboarding",
                        "creator": "Linear",
                        "source": "https://mobbin.com/screens/example",
                        "tags": ["Onboarding", "Dark"],
                        "useBasis": "design-reference",
                        "adapter": "inspicado"
                    }]
                }
            }),
        );
        assert_eq!(dry["result"]["isError"], false, "{dry}");
        assert!(!proj.join("references").exists(), "dryRun must not write references/");

        // Commit stores content-addressed image + full Source Map metadata.
        let committed = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "renderPng": false,
                    "ops": [{
                        "op": "add_reference",
                        "path": src_png.to_string_lossy(),
                        "title": "Mobbin Onboarding",
                        "creator": "Linear",
                        "source": "https://mobbin.com/screens/example",
                        "tags": ["Onboarding", "Dark"],
                        "useBasis": "design-reference",
                        "adapter": "inspicado"
                    }]
                }
            }),
        );
        assert_eq!(committed["result"]["isError"], false, "{committed}");
        let (scene, _) = load_project(&proj.join("atomic.json")).unwrap();
        assert_eq!(scene.media_refs.len(), 1);
        assert_eq!(scene.media_refs[0].adapter, "inspicado");
        assert_eq!(scene.media_refs[0].tags, vec!["onboarding", "dark"]);
        assert!(crate::references::resolve(&proj, &scene.media_refs[0]).unwrap().is_file());
        assert!(proj.join(crate::inspiration::sidecar_rel_path(&scene.media_refs[0].file)).is_file());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cnt224_mcp_source_import_sidecar_taste_bank_branch_drop_and_search() {
        let dir = std::env::temp_dir().join(format!("atomic-cnt224-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let src_png = dir.join("screen.png");
        image::RgbaImage::from_pixel(40, 30, image::Rgba([24, 180, 120, 255]))
            .save(&src_png)
            .unwrap();
        let proj = dir.join("proj");
        let mut server = Server::new(Some(proj.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "Ideation", "x": 0, "y": 0, "width": 640, "height": 420, "fill": "bg" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // 1. dryRun writes zero files.
        let dry = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_source_import",
                "arguments": {
                    "dryRun": true,
                    "path": src_png.to_string_lossy(),
                    "sourceMap": {
                        "title": "Stripe Billing Card",
                        "creator": "Stripe",
                        "sourceUrl": "https://stripe.com/billing",
                        "mediaKind": "ui-screen",
                        "tags": ["pricing", "saas"],
                        "useBasis": "design-reference",
                        "adapter": "inspicado"
                    }
                }
            }),
        );
        assert_eq!(dry["result"]["isError"], false, "{dry}");
        assert!(!proj.join("references").exists());

        // 2. Import onto a non-destructive branch + Taste Bank + dropOnCanvas!
        let imp = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_source_import",
                "arguments": {
                    "branch": "moodboard-stripe",
                    "path": src_png.to_string_lossy(),
                    "saveToTasteBank": true,
                    "dropOnCanvas": true,
                    "sourceMap": {
                        "title": "Stripe Billing Card",
                        "creator": "Stripe",
                        "sourceUrl": "https://stripe.com/billing",
                        "mediaKind": "ui-screen",
                        "tags": ["pricing", "saas"],
                        "projectRef": "PROJ-101",
                        "useBasis": "design-reference",
                        "license": "Editorial reference",
                        "attributionNote": "Pricing hierarchy study",
                        "adapter": "inspicado"
                    }
                }
            }),
        );
        assert_eq!(imp["result"]["isError"], false, "{imp}");
        let ibody: Value =
            serde_json::from_str(imp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ibody["committed"], true, "{ibody}");
        assert_eq!(ibody["savedToTasteBank"], true);
        assert!(ibody["canvasNodeId"].is_string());
        assert!(proj.join(ibody["sidecarPath"].as_str().unwrap()).is_file());
        assert!(proj.join(".atomic-branches/moodboard-stripe.json").is_file());

        // Main remains untouched (only 1 frame, 0 refs).
        let (main_scene, _) = load_project(&proj.join("atomic.json")).unwrap();
        assert_eq!(main_scene.order.len(), 1);
        assert_eq!(main_scene.media_refs.len(), 0);

        // 3. Offline Taste Bank search finds the imported item immediately with zero network.
        let searched = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_source_search",
                "arguments": { "adapter": "taste_bank", "query": "stripe", "limit": 5 }
            }),
        );
        assert_eq!(searched["result"]["isError"], false, "{searched}");
        let sbody: Value =
            serde_json::from_str(searched["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(sbody["count"], 1, "{sbody}");
        assert_eq!(sbody["candidates"][0]["title"], "Stripe Billing Card");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_user_directed_and_shader_studio_params() {
        let dir = std::env::temp_dir().join(format!("atomic-user-dir-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let proj = dir.join("proj");
        let mut server = Server::new(Some(proj.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj.to_string_lossy(),
                    "preset": "atomic_brand",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Canvas", "x": 0, "y": 0, "width": 640, "height": 400, "fill": "surface" },
                        {
                            "op": "add_shape",
                            "ref": "wave",
                            "parent": "f",
                            "label": "Hero Wave",
                            "kind": "Rectangle",
                            "x": 60,
                            "y": 60,
                            "width": 240,
                            "height": 180,
                            "fill": "accent",
                            "shader": "bayer-dither",
                            "shaderParams": { "scale": 1.75, "contrast": 1.35, "grain": 0.55, "angleDeg": 30.0, "tint": "ink" }
                        }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let cbody: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cbody["committed"], true);

        // Simulate a human GUI pin on Hero Wave's fill.
        let (mut scene, pack) = load_project(&proj.join("atomic.json")).unwrap();
        let wave_id = scene.order.iter().copied().find(|&id| scene.nodes[id].label() == "Hero Wave").unwrap();
        assert_eq!(scene.nodes[wave_id].finish, Finish::BayerDither);
        assert!((scene.nodes[wave_id].shader_params.scale - 1.75).abs() < 1e-3);
        assert_eq!(scene.nodes[wave_id].shader_params.tint.as_deref(), Some("ink"));
        scene.nodes[wave_id].taste_pins.pin_prop("fill");
        commit_project(&proj.join("atomic.json"), &scene, &pack.pack, "test").unwrap();

        // Autonomous edit without userDirected fails closed with TASTE_PINNED.
        let blocked = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "renderPng": false,
                    "ops": [{ "op": "update_node", "target": "Hero Wave", "fill": "ink" }]
                }
            }),
        );
        let bbody: Value = serde_json::from_str(blocked["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(bbody["committed"], false);
        assert_eq!(bbody["errorCode"], "TASTE_PINNED");

        // Direct user-requested edit (`userDirected: true`) commits directly on main + applies custom WGSL.
        let allowed = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "renderPng": false,
                    "userDirected": true,
                    "ops": [{
                        "op": "update_node",
                        "target": "Hero Wave",
                        "fill": "ink",
                        "wgsl": crate::material::STARTER_TEMPLATES[0].1
                    }]
                }
            }),
        );
        let abody: Value = serde_json::from_str(allowed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(abody["committed"], true, "{abody}");

        let (updated, _) = load_project(&proj.join("atomic.json")).unwrap();
        let wid = updated.order.iter().copied().find(|&id| updated.nodes[id].label() == "Hero Wave").unwrap();
        assert_eq!(updated.nodes[wid].fill, "ink");
        assert!(updated.nodes[wid].material.is_some());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_gen_stack_versions_and_promote_flow_to_canvas() {
        let dir = std::env::temp_dir().join(format!("atomic-w11b-{}", uuid::Uuid::new_v4().simple()));
        let proj = dir.join("gen-demo");
        fs::create_dir_all(&dir).unwrap();

        // Create two tiny distinct valid PNGs for v1 and v2 takes.
        let png1 = dir.join("take1.png");
        let png2 = dir.join("take2.png");
        let img1 = image::RgbaImage::from_pixel(16, 16, image::Rgba([255, 89, 52, 255]));
        let img2 = image::RgbaImage::from_pixel(16, 16, image::Rgba([19, 24, 42, 255]));
        img1.save(&png1).unwrap();
        img2.save(&png2).unwrap();

        let mut server = Server::new(Some(proj.clone()));
        let _ = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj.to_string_lossy(),
                    "name": "Gen Demo",
                    "renderPng": false,
                    "ops": [{ "op": "add_frame", "label": "Hero Gen", "x": 0, "y": 0, "width": 640, "height": 360, "fill": "surface" }]
                }
            }),
        );

        let r1 = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "renderPng": false,
                    "ops": [
                        { "op": "push_gen_version", "target": "Hero Gen", "path": png1.to_string_lossy(), "provider": "openai", "prompt": "v1 warm poster" },
                        { "op": "push_gen_version", "target": "Hero Gen", "path": png2.to_string_lossy(), "provider": "gemini", "prompt": "v2 dark studio" }
                    ]
                }
            }),
        );
        let b1: Value = serde_json::from_str(r1["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(b1["committed"], true, "{b1}");

        let (scene, pack) = load_project(&proj.join("atomic.json")).unwrap();
        let fid = scene.order.iter().copied().find(|&id| scene.nodes[id].label() == "Hero Gen").unwrap();
        let gs = scene.nodes[fid].gen_stack.as_ref().unwrap();
        assert_eq!(gs.versions.len(), 2);
        assert_eq!(gs.active_index, 1);
        assert_eq!(scene.nodes[fid].image.as_deref(), Some(gs.versions[1].file.as_str()));
        assert!(scene.nodes[fid].gen_context_dna(&pack.pack).contains("640×360px"));

        // Step backward to v1 and mark kept.
        let r2 = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "renderPng": false,
                    "ops": [{ "op": "step_gen_version", "target": "Hero Gen", "delta": -1, "keep": true }]
                }
            }),
        );
        let b2: Value = serde_json::from_str(r2["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(b2["committed"], true, "{b2}");

        let (mut scene2, _) = load_project(&proj.join("atomic.json")).unwrap();
        let fid2 = scene2.order.iter().copied().find(|&id| scene2.nodes[id].label() == "Hero Gen").unwrap();
        let gs2 = scene2.nodes[fid2].gen_stack.as_ref().unwrap();
        assert_eq!(gs2.active_index, 0);
        assert!(gs2.kept);
        assert_eq!(scene2.nodes[fid2].image.as_deref(), Some(gs2.versions[0].file.as_str()));

        // Verify Promote Flow -> Canvas frames links unlinked Frame journey steps.
        let mut flow = crate::journey::JourneyGraph::default();
        flow.nodes.push(crate::journey::FlowNode {
            id: "step-1".into(),
            kind: crate::journey::FlowNodeKind::Frame,
            title: "Onboarding".into(),
            subtitle: None,
            frame_uid: None,
            route: None,
            x: 0.0,
            y: 0.0,
            captures: Default::default(),
        });
        let created = crate::journey::promote_flow_to_canvas(&mut scene2, &mut flow).unwrap();
        assert_eq!(created.len(), 1);
        assert!(flow.nodes[0].frame_uid.is_some());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cnt232_mcp_glsl_studies_search_import_and_branch_apply() {
        let dir = std::env::temp_dir().join(format!("atomic-cnt232-{}", uuid::Uuid::new_v4()));
        let proj = dir.join("proj");
        fs::create_dir_all(&proj).unwrap();
        let mut server = Server::new(Some(proj.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "Mark", "x": 0, "y": 0, "width": 400, "height": 400, "fill": "bg" },
                        { "op": "add_shape", "ref": "s1", "kind": "Rectangle", "label": "Tile", "parent": "f1", "x": 40, "y": 40, "width": 320, "height": 320, "fill": "accent" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        let searched = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_source_search",
                "arguments": { "adapter": "glsl_studies", "query": "kintsugi", "limit": 5 }
            }),
        );
        assert_eq!(searched["result"]["isError"], false, "{searched}");
        let spayload: Value =
            serde_json::from_str(searched["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert!(spayload["count"].as_u64().unwrap() >= 1);
        let cand = spayload["candidates"][0].clone();
        assert_eq!(cand["adapter"], "glsl_studies");
        assert_eq!(cand["license"], "MIT");

        let sample_glsl = r#"
            #version 300 es
            precision highp float;
            uniform vec2 uResolution;
            uniform float uTime;
            out vec4 fragColor;
            void main() {
                vec2 p = gl_FragCoord.xy / uResolution;
                float seam = smoothstep(0.45, 0.55, sin(p.x * 12.0 + p.y * 8.0));
                vec3 col = mix(vec3(0.14, 0.16, 0.20), vec3(0.92, 0.74, 0.34), seam);
                fragColor = vec4(col, 1.0);
            }
        "#;
        let imported = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_source_import",
                "arguments": {
                    "candidate": cand,
                    "glslSource": sample_glsl,
                    "applyToNode": "Tile",
                    "branch": "study-kintsugi"
                }
            }),
        );
        assert_eq!(imported["result"]["isError"], false, "{imported}");
        let ipayload: Value =
            serde_json::from_str(imported["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ipayload["imported"], true);
        assert_eq!(ipayload["committed"], true);
        assert_eq!(ipayload["outcome"], "committed");
        assert_eq!(ipayload["changed"], true);
        assert_eq!(ipayload["transpiledDirect"], true);
        assert_eq!(ipayload["branch"], "study-kintsugi");
        assert!(ipayload["appliedNode"].is_string());
        assert_eq!(ipayload["sourceMap"]["license"], "MIT");

        // Verify branch carries the validated WGSL material while main stays untouched.
        let br = crate::branches::load_branch(&proj, "study-kintsugi").unwrap();
        let tile = br.scene.nodes.values().find(|n| n.label() == "Tile").unwrap();
        assert!(tile.material.is_some());
        let (main_scene, _) = load_project(&proj.join("atomic.json")).unwrap();
        let main_tile = main_scene.nodes.values().find(|n| n.label() == "Tile").unwrap();
        assert!(main_tile.material.is_none());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cnt234_mcp_isometric_spec_svg_token_mapping_and_slate_inbox() {
        let dir = std::env::temp_dir().join(format!("atomic-cnt234-{}", uuid::Uuid::new_v4()));
        let proj = dir.join("proj");
        let inbox = dir.join("slate-inbox");
        let png_out = dir.join("cutaway-overlay.png");
        let svg_out = dir.join("cutaway.svg");
        fs::create_dir_all(&proj).unwrap();
        let mut server = Server::new(Some(proj.clone()));

        // Create a dark-mode studio_slate project so we verify dark top-lightest auto-mapping.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "preset": "studio_slate",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f0", "label": "Backdrop", "x": 0, "y": 0, "width": 200, "height": 200, "fill": "bg" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // 1. Declarative spec -> branch + transparent Slate overlay + atomic_link v2 inbox drop.
        let spec_val: Value = serde_json::from_str(
            r#"{
                "width": 640,
                "pad": 44,
                "strokeWidth": 1.25,
                "connectors": [
                    { "name": "Power Bus", "points": [[120, 40, 0], [160, 40, 0], [160, 12, 0]], "role": "etch" }
                ],
                "parts": [
                    {
                        "kind": "openBox",
                        "name": "Chassis",
                        "x": 0, "y": 0, "z": 0, "w": 120, "d": 80, "h": 42,
                        "wall": 4, "floor": 4,
                        "contents": [
                            { "kind": "rising", "name": "Drive 1", "x": 10, "y": 10, "z": 4, "w": 22, "d": 56, "h": 34, "sink": 0.0, "accent": true },
                            { "kind": "rising", "name": "Drive 2", "x": 38, "y": 10, "z": 4, "w": 22, "d": 56, "h": 34, "sink": 0.4, "accent": true },
                            { "kind": "rising", "name": "Drive 3", "x": 66, "y": 10, "z": 4, "w": 22, "d": 56, "h": 34, "sink": 1.0, "accent": false }
                        ]
                    },
                    { "kind": "cylinder", "name": "Replica DB", "x": 160, "y": 12, "z": 0, "radius": 18, "h": 30, "accent": false }
                ],
                "details": [
                    { "kind": "ring", "name": "Intake Fan", "plane": "left", "center": [104, 80, 21], "radius": 10, "role": "etch" },
                    { "kind": "seg", "name": "Vent", "from": [14, 80, 12], "to": [14, 80, 28], "role": "etch" },
                    { "kind": "quad", "name": "LED", "x": 96, "y": 64, "w": 4, "d": 4, "z": 42, "role": "accent" }
                ],
                "labels": [
                    { "anchor": [21, 38, 38], "to": [21, 38, 66], "title": "NVMe Bay", "value": "2 / 3 Active", "accent": true },
                    { "anchor": [160, 12, 30], "to": [160, 12, 62], "title": "Replica", "value": "Synced" }
                ]
            }"#,
        )
        .unwrap();
        let iso_spec = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_isometric",
                "arguments": {
                    "branch": "iso-cutaway",
                    "frameName": "Server Enclosure Cutaway",
                    "strict": true,
                    "transparent": true,
                    "scale": 1.0,
                    "pngPath": png_out.display().to_string(),
                    "svgPath": svg_out.display().to_string(),
                    "slateInbox": inbox.display().to_string(),
                    "spec": spec_val
                }
            }),
        );
        assert_eq!(iso_spec["result"]["isError"], false, "{iso_spec}");
        let sp: Value = serde_json::from_str(iso_spec["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(sp["committed"], true, "{sp}");
        assert_eq!(sp["lint"]["ok"], true, "{sp}");
        assert_eq!(sp["lint"]["errorCount"], 0, "{sp}");
        assert_eq!(sp["mode"], "spec");
        assert_eq!(sp["branch"], "iso-cutaway");
        assert_eq!(sp["tokenMap"]["dark"], true);
        assert!(sp["nodeCount"].as_u64().unwrap() >= 20);
        assert!(sp["inboxManifest"].is_string(), "{sp}");
        assert!(png_out.is_file());
        assert!(svg_out.is_file());
        assert_eq!(iso_spec["result"]["content"][1]["mimeType"], "image/png");
        let manifest_txt = fs::read_to_string(sp["inboxManifest"].as_str().unwrap()).unwrap();
        assert!(manifest_txt.contains("\"atomicLink\""), "{manifest_txt}");
        assert!(manifest_txt.contains("\"frameName\": \"Server Enclosure Cutaway\""), "{manifest_txt}");
        assert!(manifest_txt.contains("\"transparent\": true"), "{manifest_txt}");

        // 2. External SVG with --iso-* custom props, color-mix(), and <text> callouts resolves cleanly.
        let ext_svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 140"><path d="M20 70L100 30L180 70L100 110Z" fill="color-mix(in srgb, var(--iso-surface), var(--iso-ink) 5%)" stroke="var(--iso-accent)" stroke-width="1.5"/><text x="24" y="24" fill="var(--iso-ink)" font-size="13" font-weight="600">Top Deck</text></svg>"#;
        let iso_svg = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_isometric",
                "arguments": {
                    "frameName": "Imported Isometric SVG",
                    "svg": ext_svg,
                    "renderPng": true,
                    "scale": 1.0
                }
            }),
        );
        assert_eq!(iso_svg["result"]["isError"], false, "{iso_svg}");
        let svg_p: Value = serde_json::from_str(iso_svg["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(svg_p["committed"], true, "{svg_p}");
        assert_eq!(svg_p["mode"], "svg");
        assert!(svg_p["nodeCount"].as_u64().unwrap() >= 2, "{svg_p}");
        assert_eq!(iso_svg["result"]["content"][1]["mimeType"], "image/png");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cnt240_mcp_diet_dryrun_select_safety_typography_resize_and_svg_correctness() {
        let dir = std::env::temp_dir().join(format!("atomic-cnt240-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));

        // 1. atomic_create honors dryRun: true (zero files written).
        let dry = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "studio_slate",
                    "dryRun": true,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Dry", "width": 400, "height": 300, "fill": "bg" }
                    ]
                }
            }),
        );
        assert_eq!(dry["result"]["isError"], false, "{dry}");
        let dry_body: Value = serde_json::from_str(dry["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(dry_body["committed"], false);
        assert_eq!(dry_body["dryRun"], true);
        assert!(!dir.join("atomic.json").exists(), "dryRun must not write atomic.json");

        // 2. Create project with ellipse, fill:"none", drop-shadow effect, bundled Inter 220px text, and unknown-field warning.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "studio_slate",
                    "useDefaultBanlist": false,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "poster", "label": "Poster", "width": 1080, "height": 1350, "fill": "none" },
                        {
                            "op": "add_shape",
                            "ref": "ring",
                            "shape": "ellipse",
                            "label": "OrbitalRing",
                            "parent": "poster",
                            "x": 140,
                            "y": 500,
                            "width": 800,
                            "height": 260,
                            "fill": "none",
                            "stroke": { "color": "#A8F06B", "width": 4 },
                            "effects": [{ "kind": "drop-shadow", "blur": 24, "color": "#A8F06B" }],
                            "trimStart": 0.0,
                            "trimEnd": 0.75,
                            "nonExistentField": 123
                        },
                        {
                            "op": "add_text",
                            "ref": "hero",
                            "parent": "poster",
                            "label": "HeroWord",
                            "content": "ORBIT",
                            "role": "display",
                            "family": "Inter",
                            "fontSize": 220,
                            "weight": 800,
                            "align": "center",
                            "x": 120,
                            "y": 140,
                            "fill": "#F4F5F7"
                        }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let cbody: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cbody["committed"], true);
        assert_eq!(cbody["totalNodes"], 3);
        assert_eq!(cbody["nodes"].as_array().unwrap().len(), 3);
        // Warning emitted for unrecognized field
        let warns = cbody["warnings"].as_array().expect("warnings should be present");
        assert!(warns[0].as_str().unwrap().contains("nonExistentField"), "{warns:?}");
        // Hero text actually rendered at ~220px height (far taller than 96px role default)
        let hero_h = cbody["nodes"][2]["bounds"]["height"].as_f64().unwrap();
        assert!(hero_h > 130.0, "expected 220px display text height > 130, got {hero_h}");
        // Ring is an actual ellipse (width ~800, height ~260) with trimEnd 0.75
        let ring_b = &cbody["nodes"][1]["bounds"];
        assert!((ring_b["width"].as_f64().unwrap() - 800.0).abs() < 2.0, "{ring_b}");
        assert!((ring_b["height"].as_f64().unwrap() - 260.0).abs() < 2.0, "{ring_b}");
        assert_eq!(cbody["nodes"][1]["trimEnd"], 0.75);

        // 3. atomic_edit defaults to nodes:"changed" and renderPng:false (no inline image!), and supports width/height resize + typography/motion set_token.
        let edited = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": false,
                    "ops": [
                        { "op": "update_node", "target": "Poster", "width": 360, "cornerRadius": 16 },
                        { "op": "set_token", "role": "typography.display.size_px", "value": 180 },
                        { "op": "set_token", "role": "motion.enter_frames", "value": 45 }
                    ]
                }
            }),
        );
        assert_eq!(edited["result"]["isError"], false, "{edited}");
        assert_eq!(edited["result"]["content"].as_array().unwrap().len(), 1, "default edit must omit inline PNG");
        let ebody: Value = serde_json::from_str(edited["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ebody["totalNodes"], 3);
        assert_eq!(ebody["nodes"].as_array().unwrap().len(), 1, "nodes:'changed' returns only the 1 touched node");
        assert!((ebody["nodes"][0]["bounds"]["width"].as_f64().unwrap() - 360.0).abs() < 1.0);
        assert_eq!(ebody["nodes"][0]["cornerRadius"], 16.0);

        // 4. Transactional select safety: invalid select fails BEFORE writing to disk.
        let disk_before = fs::read(dir.join("atomic.json")).unwrap();
        let bad_sel = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "select": "DoesNotExistFrame",
                    "ops": [
                        { "op": "update_node", "target": "Poster", "width": 999 }
                    ]
                }
            }),
        );
        assert_eq!(bad_sel["result"]["isError"], true);
        assert_eq!(fs::read(dir.join("atomic.json")).unwrap(), disk_before, "bad select must not commit");

        // 5. atomic_inspect summaryOnly + limit/offset works cleanly and returns typography/motion tokens.
        let insp = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": { "summaryOnly": true, "limit": 2 }
            }),
        );
        assert_eq!(insp["result"]["isError"], false, "{insp}");
        let ibody: Value = serde_json::from_str(insp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ibody["totalNodes"], 3);
        assert_eq!(ibody["nodes"].as_array().unwrap().len(), 2);
        assert!(ibody["nodes"][0].get("shaderParams").is_none(), "summary row must stay compact");
        assert_eq!(ibody["typography"]["display"]["size_px"], 180.0);
        assert_eq!(ibody["motion"]["enter_frames"], 45);

        // 6. SVG export omits unfilled Frame backdrop path while keeping viewBox & vector shapes.
        let svg_out = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": { "format": "svg", "select": "Poster" }
            }),
        );
        assert_eq!(svg_out["result"]["isError"], false, "{svg_out}");
        let sbody: Value = serde_json::from_str(svg_out["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let svg_str = sbody["svg"].as_str().unwrap();
        assert!(svg_str.contains("viewBox="), "{svg_str}");
        assert!(!svg_str.contains("fill=\"none\" stroke=\"none\""), "unfilled Frame backdrop should be omitted");

        // 7. Small 24x24 boolean_op subtract preserves smooth circle curves (not an 8-vertex octagon).
        let bool_res = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": false,
                    "ops": [
                        { "op": "add_shape", "ref": "sq", "kind": "Rectangle", "x": 0, "y": 0, "width": 24, "height": 24, "fill": "#A8F06B" },
                        { "op": "add_shape", "ref": "hole", "kind": "Circle", "x": 9.25, "y": 9.25, "width": 5.5, "height": 5.5, "fill": "#837AFF" },
                        { "op": "boolean_op", "operation": "subtract", "name": "SmoothCutout", "nodes": ["sq", "hole"] }
                    ]
                }
            }),
        );
        assert_eq!(bool_res["result"]["isError"], false, "{bool_res}");
        let (sc, _) = load_project(&dir.join("atomic.json")).unwrap();
        let cut = sc.nodes.values().find(|n| n.name == "SmoothCutout").expect("cutout node");
        let cut_path = BezPath::from_svg(&cut.d).unwrap();
        let seg_count = cut_path.segments().count();
        let cubic_count = cut_path
            .elements()
            .iter()
            .filter(|el| matches!(el, kurbo::PathEl::CurveTo(..)))
            .count();
        assert!(
            cubic_count >= 4 && seg_count <= 24,
            "expected smooth compact cubic Bezier cutout (>=4 cubics, <=24 segs), got {cubic_count} cubics / {seg_count} segs: {}",
            cut.d
        );

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cnt240_motion_sequence_exact_duration_and_trim_path_interpolation() {
        let dir = std::env::temp_dir().join(format!("atomic-cnt240-mot-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "studio_slate",
                    "strict": false,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f0", "label": "KF0", "x": 0, "y": 0, "width": 256, "height": 256, "fill": "#101218" },
                        { "op": "add_shape", "parent": "f0", "shape": "circle", "label": "Ring", "x": 48, "y": 48, "width": 160, "height": 160, "fill": "none", "stroke": { "color": "#A8F06B", "width": 10 }, "trimStart": 0.0, "trimEnd": 0.0 },
                        { "op": "add_path", "parent": "f0", "label": "Check", "x": 88, "y": 100, "d": "M0 28L26 54L78 0", "fill": "none", "stroke": { "color": "#A8F06B", "width": 10 }, "trimStart": 0.0, "trimEnd": 0.0, "opacity": 0.0 },

                        { "op": "add_frame", "ref": "f1", "label": "KF1", "x": 320, "y": 0, "width": 256, "height": 256, "fill": "#101218" },
                        { "op": "add_shape", "parent": "f1", "shape": "circle", "label": "Ring", "x": 48, "y": 48, "width": 160, "height": 160, "fill": "none", "stroke": { "color": "#A8F06B", "width": 10 }, "trimStart": 0.0, "trimEnd": 1.0 },
                        { "op": "add_path", "parent": "f1", "label": "Check", "x": 88, "y": 100, "d": "M0 28L26 54L78 0", "fill": "none", "stroke": { "color": "#A8F06B", "width": 10 }, "trimStart": 0.0, "trimEnd": 0.0, "opacity": 0.0 },

                        { "op": "add_frame", "ref": "f2", "label": "KF2", "x": 640, "y": 0, "width": 256, "height": 256, "fill": "#101218" },
                        { "op": "add_shape", "parent": "f2", "shape": "circle", "label": "Ring", "x": 48, "y": 48, "width": 160, "height": 160, "fill": "none", "stroke": { "color": "#A8F06B", "width": 10 }, "trimStart": 0.0, "trimEnd": 1.0 },
                        { "op": "add_path", "parent": "f2", "label": "Check", "x": 88, "y": 100, "d": "M0 28L26 54L78 0", "fill": "none", "stroke": { "color": "#A8F06B", "width": 10 }, "trimStart": 0.0, "trimEnd": 1.0, "opacity": 1.0 }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let (scene, doc) = load_project(&dir.join("atomic.json")).unwrap();
        let empty = HashMap::new();
        let kf0 = resolve_target(&scene, &empty, "KF0").unwrap();
        let kf1 = resolve_target(&scene, &empty, "KF1").unwrap();
        let kf2 = resolve_target(&scene, &empty, "KF2").unwrap();

        // 2.0s @ 60fps = 120 frames across 3 stages (1.2s ring + 0.5s check + 0.3s hold).
        let clip_2s = crate::animation::Clip::from_sequence(
            &scene,
            &[
                crate::animation::SequenceStep { from: kf0, to: kf1, duration_ms: 1200, easing: crate::animation::ClipEasing::EaseOut },
                crate::animation::SequenceStep { from: kf1, to: kf2, duration_ms: 500, easing: crate::animation::ClipEasing::EaseOut },
                crate::animation::SequenceStep { from: kf2, to: kf2, duration_ms: 300, easing: crate::animation::ClipEasing::Linear },
            ],
            60,
            &doc.pack,
        )
        .unwrap();
        assert_eq!(clip_2s.fps(), 60);
        assert_eq!(clip_2s.frames(), 120);
        assert_eq!(clip_2s.duration_ms(), 2000);

        // Mid-ring (frame 36 = 0.6s): ring partially drawn, check still hidden!
        let mid_ring = clip_2s.sample(36).unwrap();
        let r_mid = mid_ring.nodes.values().find(|n| n.name == "Ring").unwrap();
        let c_mid = mid_ring.nodes.values().find(|n| n.name == "Check").unwrap();
        assert!(r_mid.trim_end > 0.5 && r_mid.trim_end < 0.98, "ring trim_end = {}", r_mid.trim_end);
        assert!(c_mid.trim_end < 0.01 && c_mid.opacity < 0.01);

        // Mid-check (frame 86 = 1.43s): ring complete (1.0), check partially drawn + fading in!
        let mid_chk = clip_2s.sample(86).unwrap();
        let r_chk = mid_chk.nodes.values().find(|n| n.name == "Ring").unwrap();
        let c_chk = mid_chk.nodes.values().find(|n| n.name == "Check").unwrap();
        assert!((r_chk.trim_end - 1.0).abs() < 1e-3);
        assert!(c_chk.trim_end > 0.3 && c_chk.trim_end < 0.99, "check trim_end = {}", c_chk.trim_end);
        assert!(c_chk.opacity > 0.3 && c_chk.opacity < 0.99);

        // 1.5s revision @ 60fps = 90 frames!
        let clip_15s = crate::animation::Clip::from_sequence(
            &scene,
            &[
                crate::animation::SequenceStep { from: kf0, to: kf1, duration_ms: 900, easing: crate::animation::ClipEasing::EaseOut },
                crate::animation::SequenceStep { from: kf1, to: kf2, duration_ms: 400, easing: crate::animation::ClipEasing::EaseOut },
                crate::animation::SequenceStep { from: kf2, to: kf2, duration_ms: 200, easing: crate::animation::ClipEasing::Linear },
            ],
            60,
            &doc.pack,
        )
        .unwrap();
        assert_eq!(clip_15s.frames(), 90);
        assert_eq!(clip_15s.duration_ms(), 1500);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cnt240_stateful_prototype_click_and_html_viewer() {
        let dir = std::env::temp_dir().join(format!("atomic-cnt240-proto-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "studio_slate",
                    "strict": false,
                    "renderPng": false,
                    "ops": [
                        { "op": "set_token", "role": "accent_2", "value": "#837AFF" },
                        { "op": "set_token", "role": "spacing.md", "value": 16 },
                        { "op": "set_proto_vars", "vars": { "selectedPlan": "Pro", "selectedPrice": "$24/mo", "termsAccepted": false } },
                        { "op": "add_frame", "ref": "s1", "label": "ChoosePlan", "x": 0, "y": 0, "width": 390, "height": 844, "fill": "bg" },
                        { "op": "add_shape", "ref": "starterBtn", "parent": "s1", "label": "StarterBtn", "x": 24, "y": 120, "width": 342, "height": 72, "fill": "surface", "cornerRadius": 12 },
                        { "op": "add_shape", "ref": "continueBtn", "parent": "s1", "label": "ContinueBtn", "x": 24, "y": 720, "width": 342, "height": 52, "fill": "accent", "cornerRadius": 12 },

                        { "op": "add_frame", "ref": "s2", "label": "Review", "x": 440, "y": 0, "width": 390, "height": 844, "fill": "bg" },
                        { "op": "add_text", "ref": "revSummary", "parent": "s2", "label": "ReviewSummary", "content": "Pro · $24/mo", "role": "headline", "family": "Inter", "fontSize": 22, "x": 24, "y": 100, "fill": "ink", "protoBind": { "textVar": "{selectedPlan} · {selectedPrice}" } },
                        { "op": "add_shape", "ref": "termsBox", "parent": "s2", "label": "TermsBox", "x": 24, "y": 240, "width": 342, "height": 48, "fill": "surface", "cornerRadius": 8 },
                        { "op": "add_shape", "ref": "termsCheck", "parent": "s2", "label": "TermsCheck", "x": 36, "y": 254, "width": 20, "height": 20, "fill": "accent", "cornerRadius": 4, "protoBind": { "visibleWhen": "termsAccepted" } },
                        { "op": "add_shape", "ref": "confirmBtn", "parent": "s2", "label": "ConfirmBtn", "x": 24, "y": 720, "width": 342, "height": 52, "fill": "accent", "cornerRadius": 12, "protoBind": { "disabledWhen": "!termsAccepted" } },

                        { "op": "add_frame", "ref": "s3", "label": "Confirmed", "x": 880, "y": 0, "width": 390, "height": 844, "fill": "bg" },
                        { "op": "add_text", "ref": "doneSummary", "parent": "s3", "label": "ConfirmedSummary", "content": "Confirmed: Pro", "role": "headline", "family": "Inter", "fontSize": 22, "x": 24, "y": 140, "fill": "accent", "protoBind": { "textVar": "Confirmed: {selectedPlan} ({selectedPrice})" } },

                        { "op": "set_motion", "target": "starterBtn", "trigger": "tap", "setVars": { "selectedPlan": "Starter", "selectedPrice": "$9/mo" } },
                        { "op": "set_motion", "target": "continueBtn", "trigger": "tap", "targetFrame": "s2" },
                        { "op": "set_motion", "target": "termsBox", "trigger": "tap", "toggleVar": "termsAccepted" },
                        { "op": "set_motion", "target": "confirmBtn", "trigger": "tap", "when": "termsAccepted", "targetFrame": "s3" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // 1. Live in-app click simulation via prototype::handle_tap
        let (mut sc, doc) = load_project(&dir.join("atomic.json")).unwrap();
        assert_eq!(doc.pack.palette.get("accent_2"), Some("#837aff"));
        assert_eq!(doc.pack.layout.spacing("spacing.md"), Some(16.0));
        let mut vars = sc.proto_vars.clone();
        crate::prototype::apply_state_to_scene(&mut sc, &doc.pack, &vars).unwrap();
        let empty = HashMap::new();
        let starter_id = resolve_target(&sc, &empty, "StarterBtn").unwrap();
        let terms_id = resolve_target(&sc, &empty, "TermsBox").unwrap();
        let check_id = resolve_target(&sc, &empty, "TermsCheck").unwrap();
        let confirm_id = resolve_target(&sc, &empty, "ConfirmBtn").unwrap();
        let rev_txt_id = resolve_target(&sc, &empty, "ReviewSummary").unwrap();
        let done_txt_id = resolve_target(&sc, &empty, "ConfirmedSummary").unwrap();

        // Initially termsAccepted = false -> check is hidden, Confirm is blocked!
        assert!(sc.nodes[check_id].hidden);
        assert!(sc.nodes[confirm_id].opacity < 0.5);
        assert!(crate::prototype::handle_tap(&mut sc, &doc.pack, confirm_id, &mut vars).is_err());

        // Tap Starter card -> updates state & Review/Confirmed text live!
        let (handled, nav) = crate::prototype::handle_tap(&mut sc, &doc.pack, starter_id, &mut vars).unwrap();
        assert!(handled && nav.is_none());
        assert_eq!(vars["selectedPlan"], "Starter");
        assert_eq!(sc.nodes[rev_txt_id].text.as_ref().unwrap().content, "Starter · $9/mo");

        // Tap Terms checkbox -> reveals check mark & unlocks Confirm!
        let (handled, _) = crate::prototype::handle_tap(&mut sc, &doc.pack, terms_id, &mut vars).unwrap();
        assert!(handled);
        assert_eq!(vars["termsAccepted"], true);
        assert!(!sc.nodes[check_id].hidden);
        assert!((sc.nodes[confirm_id].opacity - 1.0).abs() < 1e-3);

        // Tap Confirm -> navigates to Confirmed frame with chosen plan!
        let (handled, nav) = crate::prototype::handle_tap(&mut sc, &doc.pack, confirm_id, &mut vars).unwrap();
        assert!(handled && nav.is_some());
        assert_eq!(
            sc.nodes[done_txt_id].text.as_ref().unwrap().content,
            "Confirmed: Starter ($9/mo)"
        );

        // 2. Export standalone clickable prototype_html viewer & verify protoState PNG render!
        let proto_html = dir.join("prototype.html");
        let rendered = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "format": "prototype_html",
                    "allowDraftExport": true,
                    "outPath": proto_html.display().to_string()
                }
            }),
        );
        assert_eq!(rendered["result"]["isError"], false, "{rendered}");
        let html_txt = fs::read_to_string(&proto_html).unwrap();
        assert!(html_txt.contains("className = 'hotspot'"), "missing clickable hotspot handler");
        assert!(html_txt.contains("\"StarterBtn\""), "missing serialized StarterBtn hotspot");
        assert!(html_txt.contains("termsAccepted"), "missing prototype state machine");

        let state_png = dir.join("review-accepted.png");
        let rendered_png = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "format": "png",
                    "select": "Review",
                    "protoState": { "selectedPlan": "Studio", "selectedPrice": "$59/mo", "termsAccepted": true },
                    "outPath": state_png.display().to_string()
                }
            }),
        );
        assert_eq!(rendered_png["result"]["isError"], false, "{rendered_png}");
        assert!(state_png.is_file());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn create_and_edit_named_page_shares_style_and_writes_activity() {
        let dir = std::env::temp_dir().join(format!("atomic-mcp-pages-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));

        // Simulate Claude MCP client initializing.
        let init = rpc(
            &mut server,
            "initialize",
            json!({
                "protocolVersion": "2024-11-05",
                "clientInfo": { "name": "claude-code", "version": "1.0" }
            }),
        );
        assert!(init["result"]["serverInfo"]["name"] == "atomic");

        // Create main project with a custom accent token.
        let main_res = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "renderPng": false,
                    "ops": [
                        { "op": "set_token", "name": "accent", "value": "#A8F06B" },
                        { "op": "add_frame", "ref": "f1", "label": "Home Screen", "x": 0, "y": 0, "width": 390, "height": 844 }
                    ]
                }
            }),
        );
        assert_eq!(main_res["result"]["isError"], false, "{main_res}");
        let main_json: Value = serde_json::from_str(main_res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let pid = main_json["projectId"].as_str().unwrap().to_owned();
        assert_eq!(main_json["page"], "main");

        // Create a second page inside the SAME project folder.
        let poster_res = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "page": "Launch Poster",
                    "pageKind": "canvas",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "p1", "label": "Poster", "x": 0, "y": 0, "width": 1080, "height": 1350, "fill": "accent" }
                    ]
                }
            }),
        );
        assert_eq!(poster_res["result"]["isError"], false, "{poster_res}");
        let poster_json: Value = serde_json::from_str(poster_res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(poster_json["page"], "launch-poster");
        assert_eq!(poster_json["projectId"], pid, "sub-page must share projectId");
        assert!(dir.join("pages/launch-poster.json").is_file());
        assert!(dir.join("pages.json").is_file());

        // Inspecting the named page shows inherited accent token #A8F06B and both pages in manifest.
        let insp = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": { "page": "Launch Poster", "nodes": "summary" }
            }),
        );
        assert_eq!(insp["result"]["isError"], false, "{insp}");
        let insp_json: Value = serde_json::from_str(insp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(insp_json["page"], "launch-poster");
        assert_eq!(insp_json["palette"]["accent"].as_str().unwrap().to_ascii_uppercase(), "#A8F06B");
        assert_eq!(insp_json["pages"]["pages"].as_array().unwrap().len(), 2);

        // Editing the named page updates activity.json with provider "Claude" and pageId "launch-poster".
        let edit = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "page": "launch-poster",
                    "renderPng": false,
                    "ops": [
                        { "op": "set_token", "name": "accent", "value": "#FF9F43" }
                    ]
                }
            }),
        );
        assert_eq!(edit["result"]["isError"], false, "{edit}");
        let act = crate::recent::read_project_activity(&dir).expect("activity.json written");
        assert_eq!(act.provider, "Claude");
        assert_eq!(act.page_id, "launch-poster");
        assert_eq!(act.page_name, "Launch Poster");

        // Shared style.json propagated to main page automatically!
        let main_insp = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": { "nodes": "summary" }
            }),
        );
        let main_insp_json: Value = serde_json::from_str(main_insp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(main_insp_json["palette"]["accent"].as_str().unwrap().to_ascii_uppercase(), "#FF9F43");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn designbench_v2_mcp_aliases_moveby_cascade_branch_style_diff_and_inner_frame_alpha() {
        let dir = std::env::temp_dir().join(format!("atomic-v2-polish-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));

        // Create root frame with transparent backdrop + inner Icon Tile frame + Card frame with child + stroke/radius aliases.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "renderPng": false,
                    "strict": false,
                    "ops": [
                        { "op": "set_token", "name": "surface_2", "value": "#1A1D26" },
                        { "op": "add_frame", "ref": "root", "label": "Icon Root", "x": 0, "y": 0, "width": 200, "height": 200, "fill": "none" },
                        { "op": "add_frame", "ref": "tile", "parent": "root", "label": "Icon Tile", "x": 20, "y": 20, "width": 160, "height": 160, "fill": "accent", "radius": 32, "stroke": "ink", "strokeWidth": 3 },
                        { "op": "add_shape", "ref": "dot", "parent": "tile", "label": "Dot", "kind": "rect", "x": 60, "y": 60, "width": 40, "height": 40, "gradient": { "radial": false, "degrees": 180, "stops": [{ "offset": 0, "color": "surface_2" }, { "offset": 1, "color": "bg" }] } }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // Render with transparent: true -> corner (0,0) transparent, inner Icon Tile center (100,100) opaque!
        let out_png = dir.join("icon.png");
        let rendered = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "frame": "Icon Root",
                    "transparent": true,
                    "scale": 1.0,
                    "outPath": out_png.display().to_string()
                }
            }),
        );
        assert_eq!(rendered["result"]["isError"], false, "{rendered}");
        let img = image::open(&out_png).unwrap().to_rgba8();
        assert_eq!(img.get_pixel(0, 0)[3], 0, "root corner must remain transparent");
        assert_eq!(img.get_pixel(35, 35)[3], 255, "inner Icon Tile frame fill must be preserved");

        // update_node accepts `id` alias + `moveBy: {x, y}` object and cascades to child Dot.
        let moved = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "renderPng": false,
                    "strict": false,
                    "ops": [
                        { "op": "update_node", "id": "Icon Tile", "moveBy": { "x": 10, "y": 15 } }
                    ]
                }
            }),
        );
        assert_eq!(moved["result"]["isError"], false, "{moved}");
        let insp = rpc(&mut server, "tools/call", json!({ "name": "atomic_inspect", "arguments": { "nodes": "all" } }));
        let insp_v: Value = serde_json::from_str(insp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let nodes = insp_v["nodes"].as_array().unwrap();
        let tile = nodes.iter().find(|n| n["label"] == "Icon Tile").unwrap();
        let dot = nodes.iter().find(|n| n["label"] == "Dot").unwrap();
        assert_eq!(tile["bounds"]["x"], 30.0);
        assert_eq!(tile["bounds"]["y"], 35.0);
        assert_eq!(tile["cornerRadius"], 32.0);
        assert_eq!(dot["bounds"]["x"], 70.0, "child Dot must move with parent Frame");
        assert_eq!(dot["bounds"]["y"], 75.0, "child Dot must move with parent Frame");

        // Branch with set_token surfaces in `atomic_branch diff` styleDiff and applies on `accept`.
        let br = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "branch": "alt-cyan",
                    "renderPng": false,
                    "ops": [
                        { "op": "set_token", "name": "accent", "value": "#00E5FF" }
                    ]
                }
            }),
        );
        assert_eq!(br["result"]["isError"], false, "{br}");
        let diff = rpc(
            &mut server,
            "tools/call",
            json!({ "name": "atomic_branch", "arguments": { "action": "diff", "branch": "alt-cyan" } }),
        );
        assert_eq!(diff["result"]["isError"], false, "{diff}");
        let diff_v: Value = serde_json::from_str(diff["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(diff_v["styleDiff"]["changed"], true, "{diff_v}");
        assert!(
            diff_v["styleDiff"]["palette"].as_array().unwrap().iter().any(|p| p["token"] == "accent"),
            "styleDiff must report accent change: {diff_v}"
        );

        let acc = rpc(
            &mut server,
            "tools/call",
            json!({ "name": "atomic_branch", "arguments": { "action": "accept", "branch": "alt-cyan" } }),
        );
        assert_eq!(acc["result"]["isError"], false, "{acc}");
        let acc_v: Value = serde_json::from_str(acc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(acc_v["styleUpdated"], true, "{acc_v}");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn v2_craft_upgrades_glow_token_text_import_svg_fit_and_dry_run_image() {
        let dir = std::env::temp_dir().join(format!("atomic-v2-craft-{}", uuid::Uuid::new_v4()));
        // Write a tiny 4x4 magenta test PNG outside the project dir to verify dryRun live preview.
        let src_png = std::env::temp_dir().join(format!("atomic-v2-src-{}.png", uuid::Uuid::new_v4()));
        let mut img = image::RgbaImage::new(4, 4);
        for p in img.pixels_mut() {
            *p = image::Rgba([255, 0, 180, 255]);
        }
        img.save(&src_png).unwrap();

        let mut server = Server::new(Some(dir.clone()));

        // 1. dryRun: true with add_image renders the real magenta photo inline without writing to images/.
        let dry = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "dryRun": true,
                    "strict": false,
                    "renderPng": true,
                    "scale": 1.0,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Dry Frame", "x": 0, "y": 0, "width": 100, "height": 100, "fill": "#000000" },
                        { "op": "add_image", "parent": "f", "path": src_png.display().to_string(), "x": 10, "y": 10, "width": 80, "height": 80 }
                    ]
                }
            }),
        );
        assert_eq!(dry["result"]["isError"], false, "{dry}");
        assert!(!dir.join("images").exists(), "dryRun must not write staged images to disk");
        let b64 = dry["result"]["content"][1]["data"].as_str().unwrap();
        let decode_b64 = |s: &str| -> Vec<u8> {
            let val = |c: u8| match c {
                b'A'..=b'Z' => Some(c - b'A'),
                b'a'..=b'z' => Some(c - b'a' + 26),
                b'0'..=b'9' => Some(c - b'0' + 52),
                b'+' => Some(62),
                b'/' => Some(63),
                _ => None,
            };
            let mut out = Vec::new();
            let mut buf: u32 = 0;
            let mut bits: u32 = 0;
            for b in s.bytes() {
                if let Some(v) = val(b) {
                    buf = (buf << 6) | (v as u32);
                    bits += 6;
                    if bits >= 8 {
                        bits -= 8;
                        out.push(((buf >> bits) & 0xFF) as u8);
                    }
                }
            }
            out
        };
        let dry_im = image::load_from_memory(&decode_b64(b64)).unwrap().to_rgba8();
        let px = dry_im.get_pixel(50, 50);
        assert!(px[0] > 220 && px[1] < 30 && px[2] > 150, "dryRun must render actual photo pixels, got {px:?}");

        // 2. Commit project with {token.accent} text, spread outer glow on filled frame, and sized import_svg.
        let svg = r##"<svg viewBox="0 0 24 24" width="24" height="24"><rect x="2" y="2" width="20" height="20" fill="#FF4D2E"/></svg>"##;
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": false,
                    "renderPng": false,
                    "ops": [
                        { "op": "set_token", "name": "accent", "value": "#FF4D2E" },
                        { "op": "add_frame", "ref": "root", "label": "Glow & Token", "x": 0, "y": 0, "width": 400, "height": 220, "fill": "#000000" },
                        { "op": "add_frame", "ref": "box", "parent": "root", "label": "Prompt Box", "x": 60, "y": 40, "width": 200, "height": 56, "fill": "#111318", "cornerRadius": 14, "stroke": "#2E90FF", "strokeWidth": 1.5, "shadow": { "x": 0, "y": 0, "blur": 28, "spread": 2, "color": "#2E90FF", "opacity": 0.85 } },
                        { "op": "add_text", "parent": "root", "label": "Hex Label", "content": "{token.accent}", "role": "mono", "x": 60, "y": 130, "fill": "ink" },
                        { "op": "import_svg", "parent": "root", "svg": svg, "x": 300, "y": 40, "width": 60, "height": 60, "label": "Mark" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // Render and verify outer glow shines brightly outside the filled box border (e.g. 8px above top edge at x=160, y=32)!
        let glow_png = dir.join("glow.png");
        let r1 = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": { "frame": "Glow & Token", "scale": 1.0, "outPath": glow_png.display().to_string() }
            }),
        );
        assert_eq!(r1["result"]["isError"], false, "{r1}");
        let g_im = image::open(&glow_png).unwrap().to_rgba8();
        let halo_px = g_im.get_pixel(160, 32);
        assert!(halo_px[2] > 35, "cobalt outer glow must shine outside filled frame border, got {halo_px:?}");

        // Verify import_svg honored target x/y/width/height/label.
        let insp = rpc(&mut server, "tools/call", json!({ "name": "atomic_inspect", "arguments": { "nodes": "all" } }));
        let iv: Value = serde_json::from_str(insp["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let mark = iv["nodes"].as_array().unwrap().iter().find(|n| n["label"] == "Mark").unwrap();
        assert!((mark["bounds"]["x"].as_f64().unwrap() - 300.0).abs() < 1.0);
        assert!((mark["bounds"]["width"].as_f64().unwrap() - 60.0).abs() < 1.5);

        // Verify {token.accent} text auto-reoutlines when accent changes!
        let before_d = fs::read_to_string(dir.join("atomic.json")).unwrap();
        let ed = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": { "strict": false, "renderPng": false, "ops": [{ "op": "set_token", "name": "accent", "value": "#00E5FF" }] }
            }),
        );
        assert_eq!(ed["result"]["isError"], false, "{ed}");
        let after_d = fs::read_to_string(dir.join("atomic.json")).unwrap();
        assert_ne!(before_d, after_d, "set_token must re-outline {{token.accent}} text automatically");

        let _ = fs::remove_file(src_png);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_board_batch_inspect_and_every_action() {
        let dir = std::env::temp_dir().join(format!("atomic-mcp-board-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));
        let made = rpc(&mut server, "tools/call", json!({ "name": "atomic_create", "arguments": { "ops": [] } }));
        assert_eq!(made["result"]["isError"], false, "{made}");
        let call = |server: &mut Server, args: Value| -> Value {
            let r = rpc(server, "tools/call", json!({ "name": "atomic_board", "arguments": args }));
            let text = r["result"]["content"][0]["text"].as_str().unwrap().to_owned();
            if r["result"]["isError"] == true {
                return json!({ "error": text });
            }
            serde_json::from_str(&text).unwrap()
        };
        let list = rpc(&mut server, "tools/list", json!({}));
        assert!(list["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "atomic_board"));

        // Empty board inspects cleanly.
        let empty = call(&mut server, json!({ "action": "inspect" }));
        assert_eq!(empty["counts"]["stickies"], 0);
        assert_eq!(empty["strokes"], 0);

        // Single actions.
        let a = call(&mut server, json!({ "action": "add_sticky", "text": "Hero idea", "color": "green" }));
        let a = a["id"].as_str().unwrap_or_else(|| panic!("{a}")).to_owned();
        let sec = call(&mut server, json!({ "action": "add_section", "title": "Inspiration", "x": -400, "y": -300, "w": 900, "h": 700, "tint": "#B38CFF" }));
        let sec = sec["id"].as_str().unwrap().to_owned();
        let png = dir.join("ref.png");
        image::RgbaImage::from_pixel(80, 40, image::Rgba([200, 60, 20, 255])).save(&png).unwrap();
        let img = call(&mut server, json!({ "action": "add_image", "path": png.display().to_string(), "title": "Warm ref" }));
        assert_eq!(img["imported"], true, "{img}");
        let file = img["id"].as_str().unwrap().to_owned();
        assert!((img["h"].as_f64().unwrap() / img["w"].as_f64().unwrap() - 0.5).abs() < 0.01, "aspect kept: {img}");
        let again = call(&mut server, json!({ "action": "add_image", "path": png.display().to_string() }));
        assert_eq!((again["imported"].as_bool(), again["placed"].as_bool()), (Some(false), Some(false)), "idempotent");
        let link = call(&mut server, json!({ "action": "connect", "from": a, "to": file, "label": "leads to" }));
        let link = link["id"].as_str().unwrap().to_owned();
        let stroke = call(&mut server, json!({ "action": "add_stroke", "points": [[0, 0], [40, 10], { "x": 80, "y": 0 }], "color": "red", "width": 6 }));
        let stroke = stroke["id"].as_str().unwrap().to_owned();
        assert!(call(&mut server, json!({ "action": "connect", "from": a, "to": stroke }))["error"].is_string());
        assert!(call(&mut server, json!({ "action": "add_sticky", "color": "plaid" }))["error"].is_string());

        // The image is a project reference too, and nothing overlaps the sticky.
        let (scene, _) = load_project(&dir.join("atomic.json")).unwrap();
        assert_eq!(scene.media_refs.len(), 1);
        assert_eq!(scene.media_refs[0].title, "Warm ref");
        let board = crate::moodboard::load(&dir).unwrap();
        assert!(!board.rect(&a).unwrap().overlaps(&board.rect(&file).unwrap()));

        // update moves, resizes, retitles, recolours and relabels.
        let up = call(&mut server, json!({ "action": "update", "id": a, "x": 1200, "y": 40, "w": 260, "text": "Hero v2", "color": "#2E90FF" }));
        assert_eq!(up["changed"], json!(["position", "size", "text", "color"]));
        call(&mut server, json!({ "action": "update", "id": sec, "title": "Mood" }));
        call(&mut server, json!({ "action": "update", "id": link, "label": "then" }));
        assert!(call(&mut server, json!({ "action": "update", "id": stroke, "w": 10 }))["error"].is_string());
        assert!(call(&mut server, json!({ "action": "update", "id": "nope", "x": 1 }))["error"].is_string());
        let b = crate::moodboard::load(&dir).unwrap();
        let st = b.stickies.iter().find(|s| s.id == a).unwrap();
        assert_eq!((st.x, st.y, st.w, st.text.as_str(), st.color.as_str()), (1200., 40., 260., "Hero v2", "#2E90FF"));
        assert_eq!(b.sections[0].title, "Mood");
        assert_eq!(b.sections[0].tint, "#B38CFF");
        assert_eq!(b.connectors[0].label.as_deref(), Some("then"));
        assert_eq!(b.strokes[0].color, "#FF6B6B");

        // Batch: all-or-nothing, one write.
        let before = fs::read_to_string(dir.join("board.json")).unwrap();
        let bad = call(&mut server, json!({ "action": "batch", "ops": [
            { "action": "add_sticky", "text": "never lands" },
            { "action": "connect", "from": a, "to": "missing" }
        ] }));
        assert!(bad["error"].as_str().unwrap().contains("ops[1]"), "{bad}");
        assert_eq!(fs::read_to_string(dir.join("board.json")).unwrap(), before, "failed batch writes nothing");
        let ok = call(&mut server, json!({ "action": "batch", "ops": [
            { "action": "add_sticky", "text": "One", "x": 0, "y": 900 },
            { "action": "add_sticky", "text": "Two", "x": 300, "y": 900 },
            { "action": "add_stroke", "points": [[0, 1200], [100, 1250], [200, 1200]], "opacity": 0.4, "width": 18 },
            { "action": "delete", "id": stroke },
            { "action": "update", "id": sec, "tint": "green" }
        ] }));
        assert_eq!(ok["committed"], true, "{ok}");
        assert_eq!(ok["results"].as_array().unwrap().len(), 5);
        assert_eq!(ok["counts"]["stickies"], 3);
        assert_eq!(ok["counts"]["strokes"], 1);

        // Inspect sees it all, with reference titles and placement state.
        let ins = call(&mut server, json!({ "action": "inspect" }));
        assert_eq!(ins["counts"]["stickies"], 3);
        assert_eq!(ins["counts"]["sections"], 1);
        assert_eq!(ins["counts"]["connectors"], 1);
        assert_eq!(ins["strokes"], 1);
        assert_eq!(ins["strokeList"][0]["width"], 18.0);
        assert_eq!(ins["placements"][0]["title"], "Warm ref");
        assert_eq!(ins["references"][0]["placed"], true);
        assert_eq!(ins["connectors"][0]["label"], "then");
        assert_eq!(ins["sections"][0]["tint"], "#34E89E");

        // delete: connector, then the image (board placement and project reference both go).
        assert_eq!(call(&mut server, json!({ "action": "delete", "id": link }))["deleted"], "connector");
        assert_eq!(call(&mut server, json!({ "action": "delete", "id": file }))["deleted"], "image");
        let (scene, _) = load_project(&dir.join("atomic.json")).unwrap();
        assert!(scene.media_refs.is_empty());
        assert!(crate::moodboard::load(&dir).unwrap().placements.is_empty());
        assert!(call(&mut server, json!({ "action": "delete", "id": file }))["error"].is_string());
        assert!(call(&mut server, json!({ "action": "explode" }))["error"].as_str().unwrap().contains("unknown action"));
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn mesh_fills_create_update_inspect_and_render_strict() {
        let dir = std::env::temp_dir().join(format!("atomic-mesh-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "editorial_warm",
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "card", "label": "Mesh Card", "x": 0, "y": 0, "width": 320, "height": 200, "fill": "bg", "frameClass": "message", "mesh": { "preset": "liquid_glass" } },
                        { "op": "add_shape", "ref": "orb", "kind": "Circle", "label": "Orb", "parent": "card", "x": 40, "y": 40, "width": 120, "height": 120,
                          "fills": [{ "kind": "mesh", "mesh": { "rows": 2, "cols": 2, "points": [
                              { "x": 0, "y": 0, "color": "accent" }, { "x": 1, "y": 0, "color": "#ff5934" },
                              { "x": 0, "y": 1, "color": "#2b0f5cff" }, { "x": 1, "y": 1, "color": "ink" } ] } }] },
                        { "op": "add_path", "ref": "wave", "label": "Wave", "parent": "card", "d": "M0 0H80V40H0Z", "x": 200, "y": 40, "mesh": "synthwave_horizon" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let body: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["committed"], true, "{body}");
        assert_eq!(body["lint"]["ok"], true, "{body}");
        assert_eq!(body["lint"]["errorCount"], 0, "{body}");

        let updated = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "strict": true,
                    "renderPng": true,
                    "ops": [
                        { "op": "update_node", "target": "Orb", "mesh": { "preset": "solarpunk_mist" } },
                        { "op": "update_node", "target": "Wave", "mesh": null }
                    ]
                }
            }),
        );
        assert_eq!(updated["result"]["isError"], false, "{updated}");
        let ub: Value = serde_json::from_str(updated["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ub["committed"], true, "{ub}");
        assert_eq!(ub["lint"]["errorCount"], 0, "{ub}");
        assert_eq!(updated["result"]["content"][1]["type"], "image");

        let inspected = rpc(&mut server, "tools/call", json!({ "name": "atomic_inspect", "arguments": { "nodes": "all" } }));
        let ib: Value = serde_json::from_str(inspected["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let nodes = ib["nodes"].as_array().unwrap();
        let find = |label: &str| nodes.iter().find(|n| n["label"] == label).unwrap().clone();
        assert_eq!(find("Mesh Card")["mesh"]["rows"], 3);
        let orb = find("Orb");
        assert_eq!(orb["mesh"]["cols"], 3, "{orb}");
        assert_eq!(orb["mesh"]["colors"][4], "#f2e7a8");
        assert!(find("Wave").get("mesh").is_none());

        // Bad meshes are rejected with a clear error.
        let bad = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": { "renderPng": false, "ops": [
                    { "op": "update_node", "target": "Orb", "mesh": { "rows": 5, "cols": 2, "points": [] } }
                ] }
            }),
        );
        let bad_txt = bad.to_string();
        assert!(bad_txt.contains("2..=4"), "{bad_txt}");

        // The saved project round-trips and renders the mesh on CPU.
        let saved = fs::read_to_string(dir.join("atomic.json")).unwrap();
        assert!(saved.contains("\"mesh\""));
        let out_png = dir.join("mesh.png");
        let rendered = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": { "frame": "Mesh Card", "scale": 1.0, "outPath": out_png.display().to_string() }
            }),
        );
        assert_eq!(rendered["result"]["isError"], false, "{rendered}");
        let img = image::open(&out_png).unwrap().to_rgba8();
        let corner = img.get_pixel(4, 4).0;
        let liquid = crate::pack::parse_hex_rgba("#dff3ff").unwrap();
        for ch in 0..3 {
            assert!((i32::from(corner[ch]) - i32::from(liquid[ch])).abs() <= 16, "{corner:?}");
        }
        let _ = fs::remove_dir_all(dir);
    }
    #[test]
    fn reflection_loop_doc_example_commits_strict_and_keys_phase() {
        let dir = std::env::temp_dir().join(format!("atomic-sweep-{}", uuid::Uuid::new_v4()));
        let mut server = Server::new(Some(dir.clone()));
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "preset": "editorial_warm",
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "s0", "label": "S0", "x": 0, "y": 0, "width": 320, "height": 320, "fill": "bg" },
                        { "op": "add_shape", "label": "Gloss", "parent": "s0", "x": 64, "y": 64, "width": 192, "height": 192, "radius": 48, "fill": "accent",
                          "shader": "chromatic-glass", "shaderParams": { "phase": 0, "angleDeg": 30, "intensity": 0.8, "tint": "accent" } },
                        { "op": "add_frame", "ref": "s1", "label": "S1", "x": 400, "y": 0, "width": 320, "height": 320, "fill": "bg" },
                        { "op": "add_shape", "label": "Gloss", "parent": "s1", "x": 464, "y": 64, "width": 192, "height": 192, "radius": 48, "fill": "accent",
                          "shader": "chromatic-glass", "shaderParams": { "phase": 1, "angleDeg": 30, "intensity": 0.8, "tint": "accent" } }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let body: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["committed"], true, "{body}");
        assert_eq!(body["lint"]["errorCount"], 0, "{body}");
        let (scene, doc) = load_project(&dir.join("atomic.json")).unwrap();
        let empty = HashMap::new();
        let (s0, s1) = (
            resolve_target(&scene, &empty, "S0").unwrap(),
            resolve_target(&scene, &empty, "S1").unwrap(),
        );
        let clip = crate::animation::Clip::new_with_options(
            &scene,
            s0,
            s1,
            &doc.pack,
            crate::animation::ClipOptions {
                duration_ms: Some(2400),
                hold_ms: Some(0),
                fps: Some(30),
                easing: crate::animation::ClipEasing::Linear,
            },
        )
        .unwrap();
        let mid = clip.sample(36).unwrap();
        let gloss = mid.order.iter().copied().find(|&i| mid.nodes[i].label() == "Gloss").unwrap();
        let ph = mid.nodes[gloss].shader_params.phase;
        assert!(ph > 0.45 && ph < 0.55, "phase={ph}");
        assert!(crate::output::needs_gpu(&mid));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_decide_and_return_png_policy_contract() {
        let dir = temp_project("decide-policy");
        let mut server = Server::new(Some(dir.clone()));

        // returnPng: "never" omits inline base64 image even when renderPng is true.
        let (body, raw) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": dir.display().to_string(),
                "strict": false,
                "renderPng": true,
                "returnPng": "never",
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Card", "x": 0, "y": 0, "width": 320, "height": 200, "fill": "bg" },
                    { "op": "add_text", "parent": "f", "label": "Title", "content": "Hello", "role": "headline", "x": 24, "y": 24, "fill": "ink" }
                ]
            }),
        );
        assert_eq!(body["committed"], true);
        assert_eq!(raw["result"]["content"].as_array().unwrap().len(), 1, "returnPng: never suppresses inline PNG");

        // atomic_decide rejects empty inputs/questions and bad question types cleanly.
        let err = call_err(&mut server, "atomic_decide", json!({ "inputs": [], "questions": [] }));
        assert!(err.contains("must not be empty"), "{err}");
        let err2 = call_err(
            &mut server,
            "atomic_decide",
            json!({
                "inputs": [{ "type": "text", "text": "Upgrade plan" }],
                "questions": [{ "id": "q1", "type": "choice", "instructions": "Pick", "options": ["only_one"] }]
            }),
        );
        assert!(err2.contains("at least 2"), "{err2}");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn flow_script_mcp_edit_compile_and_inspect_lint() {
        let dir = std::env::temp_dir().join(format!("atomic-flow-script-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let proj = dir.join("proj");
        let mut server = Server::new(Some(proj.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "strict": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Canvas", "x": 0, "y": 0, "width": 320, "height": 200, "fill": "bg" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        // 1. Edit flow via Fountain-for-UX `script` with checkScent: true (graceful missing_key fallback in tests).
        let script_json = json!({
            "title": "Workspace Invite Flow",
            "entryPlace": "invite",
            "places": [
                {
                    "id": "invite",
                    "name": "Invite Teammates",
                    "job": "Send role-scoped workspace invitations",
                    "maxPrimaryActions": 3,
                    "primaryActions": ["Send workspace invite", "Copy invite link"],
                    "states": {
                        "default": "Email input and role selector ready",
                        "empty": "No pending invites yet",
                        "loading": "Sending invite email...",
                        "error": "Invalid email address banner"
                    },
                    "affordances": ["Pick member role"],
                    "exits": ["back"]
                },
                {
                    "id": "sent",
                    "name": "Invite Sent",
                    "job": "Confirm delivery and offer next invite",
                    "primaryActions": ["Invite another teammate"],
                    "states": {
                        "default": "Confirmation summary",
                        "empty": "No invites sent in this session",
                        "loading": "Updating member list...",
                        "error": "Delivery failed — retry send"
                    },
                    "affordances": ["Revoke pending invite"],
                    "exits": ["done"]
                }
            ],
            "flows": [
                {
                    "id": "b-send",
                    "fromPlace": "invite",
                    "userTrigger": "Send workspace invite",
                    "systemFeedback": "Dispatches invite and opens confirmation",
                    "toPlace": "sent",
                    "undoPath": "invite"
                }
            ]
        });

        let edited = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_flow_edit",
                "arguments": {
                    "script": script_json,
                    "checkScent": true
                }
            }),
        );
        assert_eq!(edited["result"]["isError"], false, "{edited}");
        let ebody: Value =
            serde_json::from_str(edited["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ebody["committed"], true, "{ebody}");
        assert_eq!(ebody["compiledNodes"], 2, "{ebody}");
        assert_eq!(ebody["compiledEdges"], 2, "{ebody}");
        assert_eq!(ebody["flowLint"]["ok"], true, "{ebody}");
        assert_eq!(ebody["flowLint"]["errors"], 0, "{ebody}");
        assert_eq!(ebody["flowLint"]["warnings"], 0, "{ebody}");
        assert_eq!(ebody["flowLint"]["scentCheck"]["fallback"], true, "{ebody}");
        assert_eq!(ebody["flowLint"]["scentCheck"]["reason"], "missing_key", "{ebody}");
        assert!(proj.join("flow.json").is_file());

        // 2. Inspect persisted flow with lint: true.
        let inspected = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_flow_inspect",
                "arguments": { "lint": true }
            }),
        );
        assert_eq!(inspected["result"]["isError"], false, "{inspected}");
        let ibody: Value =
            serde_json::from_str(inspected["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(ibody["nodeCount"], 2, "{ibody}");
        assert_eq!(ibody["edgeCount"], 2, "{ibody}");
        assert_eq!(ibody["flowLint"]["ok"], true, "{ibody}");
        assert_eq!(ibody["flowLint"]["errors"], 0, "{ibody}");

        // 3. Dry-run lint a broken script via atomic_flow_inspect without mutating flow.json.
        let dry_lint = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_flow_inspect",
                "arguments": {
                    "script": {
                        "title": "Draft",
                        "places": [
                            {
                                "id": "start",
                                "name": "Start",
                                "job": "Begin",
                                "primaryActions": ["Submit"],
                                "states": {}
                            }
                        ],
                        "flows": []
                    }
                }
            }),
        );
        assert_eq!(dry_lint["result"]["isError"], false, "{dry_lint}");
        let dbody: Value =
            serde_json::from_str(dry_lint["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(dbody["dryRun"], true, "{dbody}");
        assert_eq!(dbody["flowLint"]["ok"], false, "{dbody}");
        assert!(dbody["flowLint"]["errors"].as_u64().unwrap() >= 1, "{dbody}");
        assert!(dbody["flowLint"]["warnings"].as_u64().unwrap() >= 2, "{dbody}");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn motion_handoff_mcp_render_manifest_and_storyboard_sync() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "atomic-motion-handoff-mcp-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let proj = dir.join("proj");
        let ps = |p: &Path| p.to_string_lossy().into_owned();
        let mut server = Server::new(None);

        // 1. Create a project.
        let (created, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": ps(&proj),
                "preset": "studio_slate",
                "name": "Atomic Launch"
            }),
        );
        assert!(proj.join("atomic.json").is_file(), "{created}");

        // Add a frame via atomic_edit so motion_manifest has a component + TSX to emit.
        let (edited, _) = call(
            &mut server,
            "atomic_edit",
            json!({
                "project": ps(&proj),
                "ops": [
                    { "op": "add_frame", "name": "Pin Card", "x": 100, "y": 80, "w": 400, "h": 220, "fill": "surface" }
                ]
            }),
        );
        assert!(edited.get("nodes").is_some() || edited.get("revision").is_some(), "{edited}");

        // Also define a real component in the scene and place an asset on disk.
        {
            let (mut scene, doc) = load_project(&proj.join("atomic.json")).unwrap();
            let frame_id = scene
                .order
                .iter()
                .copied()
                .find(|&id| scene.nodes[id].is_frame())
                .unwrap();
            let (def_id, _) = crate::components::create_from_frame(
                &mut scene,
                frame_id,
                Some("Taste Pin Guard"),
                &doc.pack,
            )
            .unwrap();
            if let Some(def) = scene.components.iter_mut().find(|c| c.id == def_id) {
                def.props.push(crate::components::PropDef {
                    name: "state".into(),
                    kind: crate::components::PropKind::Enum {
                        options: vec!["idle".into(), "human_pinned".into()],
                    },
                    default: crate::components::PropValue::Text("idle".into()),
                    bind: None,
                });
            }
            crate::pages::write_page_scene(&proj, "atomic.json", &scene).unwrap();
        }
        let mark_dir = proj.join("assets").join("marks");
        fs::create_dir_all(&mark_dir).unwrap();
        fs::write(mark_dir.join("mark-dark.svg"), "<svg/>").unwrap();

        // 2. Call atomic_render with format: "motion_manifest".
        let manifest_out = proj.join("motion-manifest.v1.json");
        let (mbody, _) = call(
            &mut server,
            "atomic_render",
            json!({
                "project": ps(&proj),
                "format": "motion_manifest",
                "outputPath": ps(&manifest_out),
                "writeTsx": true
            }),
        );
        assert_eq!(mbody["ok"], true, "{mbody}");
        assert_eq!(mbody["componentCount"], 1, "{mbody}");
        assert!(mbody["assetCount"].as_u64().unwrap() >= 1, "{mbody}");
        assert_eq!(mbody["manifest"]["schemaVersion"], "motion-manifest.v1");
        assert_eq!(
            mbody["manifest"]["assets"]["mark-dark"],
            "assets/marks/mark-dark.svg"
        );
        assert!(manifest_out.is_file());
        assert!(proj.join("exports/TastePinGuard.tsx").is_file());

        // 3. Call atomic_page import_storyboard.
        let sb_path = dir.join("storyboard.v1.json");
        let sb_json = json!({
            "schemaVersion": "storyboard.v1",
            "title": "Atomic Launch Video",
            "format": "launch-video",
            "ratio": "wide",
            "fps": 30,
            "masterLufs": -14.0,
            "beats": [
                {
                    "id": "beat-01-hook",
                    "kind": "hook",
                    "title": "Hook · Locked Layer",
                    "durationSec": 3.5,
                    "lane": "filming-software",
                    "copy": "Locked in Figma.",
                    "visualNote": "Macro lens push-in.",
                    "spokenVo": "Watch this locked layer get overwritten.",
                    "pullShort": "Short 1",
                    "componentId": null,
                    "states": [],
                    "motionRecipes": ["slow-push-in"],
                    "focusBounds": [0.16, 0.28, 0.62, 0.36],
                    "assetPath": null
                },
                {
                    "id": "beat-02-pins",
                    "kind": "proof",
                    "title": "Proof · Taste Pins",
                    "durationSec": 6.0,
                    "lane": "direct-component",
                    "copy": "Touch a layer. Agents branch.",
                    "visualNote": "Direct TSX animation.",
                    "spokenVo": "In Atomic, agents branch instead of clobbering.",
                    "pullShort": "Short 2",
                    "componentId": "cmp_taste_pin_guard",
                    "states": ["idle", "human_pinned"],
                    "motionRecipes": ["sheet-rises-bottom"],
                    "focusBounds": [0.14, 0.18, 0.72, 0.64],
                    "assetPath": null
                }
            ]
        });
        fs::write(&sb_path, serde_json::to_string_pretty(&sb_json).unwrap()).unwrap();

        let (imp, _) = call(
            &mut server,
            "atomic_page",
            json!({
                "project": ps(&proj),
                "action": "import_storyboard",
                "storyboardPath": ps(&sb_path),
                "page": "storyboard"
            }),
        );
        assert_eq!(imp["beatCount"], 2, "{imp}");
        assert_eq!(imp["page"]["kind"], "motion", "{imp}");

        // Reorder the two beat frames on the storyboard page so beat-02 is left of beat-01.
        {
            let manifest = crate::pages::load_manifest(&proj);
            let meta = manifest.find("storyboard").unwrap();
            let mut sb_scene = crate::pages::read_page_scene(&proj, meta).unwrap();
            let f1 = sb_scene
                .order
                .iter()
                .copied()
                .find(|&id| sb_scene.nodes[id].uid.as_deref() == Some("sb_beat::beat-01-hook"))
                .unwrap();
            let f2 = sb_scene
                .order
                .iter()
                .copied()
                .find(|&id| sb_scene.nodes[id].uid.as_deref() == Some("sb_beat::beat-02-pins"))
                .unwrap();
            let x1 = sb_scene.nodes[f1].x;
            let x2 = sb_scene.nodes[f2].x;
            sb_scene.nodes[f1].x = x2;
            sb_scene.nodes[f2].x = x1;
            crate::pages::write_page_scene(&proj, &meta.file, &sb_scene).unwrap();
        }

        // 4. Call atomic_page export_storyboard and verify reordered beats + preserved spokenVo.
        let (exp, _) = call(
            &mut server,
            "atomic_page",
            json!({
                "project": ps(&proj),
                "action": "export_storyboard",
                "storyboardPath": ps(&sb_path),
                "page": "storyboard"
            }),
        );
        assert_eq!(exp["beatCount"], 2, "{exp}");
        assert_eq!(exp["storyboard"]["beats"][0]["id"], "beat-02-pins", "{exp}");
        assert_eq!(exp["storyboard"]["beats"][1]["id"], "beat-01-hook", "{exp}");
        assert_eq!(
            exp["storyboard"]["beats"][0]["spokenVo"],
            "In Atomic, agents branch instead of clobbering."
        );
        assert_eq!(exp["storyboard"]["masterLufs"], -14.0);

        let on_disk = crate::motion_handoff::load_storyboard(&sb_path).unwrap();
        assert_eq!(on_disk.beats[0].id, "beat-02-pins");
        assert_eq!(on_disk.beats[1].id, "beat-01-hook");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn motion_handoff_mcp_render_handoff_bundle() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "atomic-handoff-mcp-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        let proj = dir.join("proj");
        let ps = |p: &Path| p.to_string_lossy().into_owned();
        let mut server = Server::new(None);

        let (created, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": ps(&proj),
                "preset": "studio_slate",
                "name": "Unified Handoff"
            }),
        );
        assert!(proj.join("atomic.json").is_file(), "{created}");

        let (edited, _) = call(
            &mut server,
            "atomic_edit",
            json!({
                "project": ps(&proj),
                "ops": [
                    { "op": "add_frame", "name": "Hero Card", "x": 40, "y": 40, "w": 420, "h": 240, "fill": "surface" }
                ]
            }),
        );
        assert!(
            edited.get("nodes").is_some() || edited.get("revision").is_some(),
            "{edited}"
        );

        // Seed a local font in <root>/fonts/ and define a component.
        let fonts_dir = proj.join("fonts");
        fs::create_dir_all(&fonts_dir).unwrap();
        let fake_ttf = b"\x00\x01\x00\x00MCP_LOCAL_FONT";
        fs::write(fonts_dir.join("Custom.ttf"), fake_ttf).unwrap();

        {
            let (mut scene, doc) = load_project(&proj.join("atomic.json")).unwrap();
            let frame_id = scene
                .order
                .iter()
                .copied()
                .find(|&id| scene.nodes[id].is_frame())
                .unwrap();
            let _ = crate::components::create_from_frame(
                &mut scene,
                frame_id,
                Some("Hero Card"),
                &doc.pack,
            )
            .unwrap();
            crate::pages::write_page_scene(&proj, "atomic.json", &scene).unwrap();
        }

        let (body, _) = call(
            &mut server,
            "atomic_render",
            json!({
                "project": ps(&proj),
                "format": "handoff"
            }),
        );
        assert_eq!(body["ok"], true, "{body}");
        assert_eq!(body["fontCount"], 1, "{body}");
        assert_eq!(body["componentCount"], 1, "{body}");
        assert_eq!(
            body["frameworks"],
            json!(["html_css", "react_tailwind", "react_tokens", "swiftui", "svelte", "three-js"])
        );

        let handoff_dir = proj.join("handoff");
        assert!(handoff_dir.is_dir());
        for rel in [
            "style.json",
            "tokens.css",
            "fonts/Custom.ttf",
            "code/page.html",
            "code/Page.tailwind.tsx",
            "code/Page.tokens.tsx",
            "code/Page.swift",
            "code/Page.svelte",
            "exports/HeroCard.tsx",
            "motion-manifest.v1.json",
            "HANDOFF.md",
        ] {
            assert!(
                handoff_dir.join(rel).is_file(),
                "missing handoff output file: {rel}"
            );
        }
        assert_eq!(fs::read(handoff_dir.join("fonts/Custom.ttf")).unwrap(), fake_ttf);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn offline_no_ai_end_to_end_works_without_network_or_keys() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-offline-no-ai-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        let proj = dir.join("proj");
        let ps = |p: &Path| p.to_string_lossy().into_owned();

        // Explicit zero-AI configuration: DecisionComputeMode::Off and zero API keys.
        let mut prefs = crate::recent::Preferences::default();
        prefs.decision_mode = crate::recent::DecisionComputeMode::Off;
        assert_eq!(prefs.decision_mode, crate::recent::DecisionComputeMode::Off);
        assert!(prefs.hosted_decision_endpoint.is_none());

        let mut server = Server::new(Some(proj.clone()));

        // 1. atomic_create: build initial frame + headline offline.
        let (created, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": ps(&proj),
                "preset": "studio_slate",
                "name": "Offline Invariant",
                "strict": true,
                "renderPng": false,
                "ops": [
                    { "op": "add_frame", "ref": "f1", "label": "Hero", "x": 0, "y": 0, "width": 640, "height": 360, "fill": "bg" },
                    { "op": "add_text", "parent": "f1", "label": "Title", "content": "Local First", "role": "headline", "x": 32, "y": 40, "fill": "ink" }
                ]
            }),
        );
        assert_eq!(created["committed"], true, "{created}");
        let main_file = proj.join("atomic.json");
        assert!(main_file.is_file());

        // 2. Pin + lock the Title layer (`locked: true` + human taste pin).
        {
            let (orig_scene, orig_doc) = load_project(&main_file).unwrap();
            let mut human_scene = orig_scene.clone();
            let title_id = *human_scene
                .order
                .iter()
                .find(|&&id| human_scene.nodes[id].label() == "Title")
                .unwrap();
            human_scene.nodes[title_id].locked = true;
            human_scene.nodes[title_id].taste_pins.node = true;
            human_scene.nodes[title_id].fill = "accent".into();
            human_scene.nodes[title_id].text.as_mut().unwrap().content =
                "Human Locked Copy".into();
            crate::branches::auto_pin_human_edits(&orig_scene, &mut human_scene);
            commit_project(&main_file, &human_scene, &orig_doc.pack, "human-gui").unwrap();
        }

        // 3. atomic_lint: deterministic offline structural lint passes with 0 errors.
        let (linted, _) = call(
            &mut server,
            "atomic_lint",
            json!({ "project": ps(&proj) }),
        );
        assert_eq!(linted["errorCount"], 0, "{linted}");

        // 4. atomic_edit on main attempting to mutate the pinned layer fails closed with TASTE_PINNED.
        let (blocked, _) = call(
            &mut server,
            "atomic_edit",
            json!({
                "project": ps(&proj),
                "renderPng": false,
                "ops": [
                    { "op": "update_node", "target": "Title", "fill": "ink", "content": "Agent Overwrite" }
                ]
            }),
        );
        assert_eq!(blocked["committed"], false, "{blocked}");
        assert_eq!(blocked["errorCode"], "TASTE_PINNED", "{blocked}");
        assert!(!blocked["tasteConflicts"].as_array().unwrap().is_empty());

        // 5. Agent proposes on a branch + atomic_branch accept preserves human pin & adds new frame.
        let (branched, _) = call(
            &mut server,
            "atomic_edit",
            json!({
                "project": ps(&proj),
                "branch": "offline/proposal",
                "renderPng": false,
                "ops": [
                    { "op": "update_node", "target": "Title", "fill": "ink", "content": "Agent Overwrite" },
                    { "op": "add_frame", "ref": "f2", "label": "Detail", "x": 700, "y": 0, "width": 420, "height": 240, "fill": "surface" }
                ]
            }),
        );
        assert_eq!(branched["committed"], true, "{branched}");

        let (accepted, _) = call(
            &mut server,
            "atomic_branch",
            json!({
                "project": ps(&proj),
                "action": "accept",
                "branch": "offline/proposal"
            }),
        );
        assert_eq!(accepted["accepted"], true, "{accepted}");
        assert_eq!(accepted["preservedHumanPins"], true, "{accepted}");
        let (merged_scene, _) = load_project(&main_file).unwrap();
        let merged_title = merged_scene
            .nodes
            .values()
            .find(|n| n.label() == "Title")
            .unwrap();
        assert!(merged_title.locked);
        assert_eq!(merged_title.text.as_ref().unwrap().content, "Human Locked Copy");

        // 6. atomic_flow_edit with FlowScript -> Phase 1 Flow Lint passes offline with 0 errors.
        let (flow_res, _) = call(
            &mut server,
            "atomic_flow_edit",
            json!({
                "project": ps(&proj),
                "script": {
                    "title": "Offline Review Flow",
                    "entryPlace": "home",
                    "places": [
                        {
                            "id": "home",
                            "name": "Home Feed",
                            "job": "Pick or snooze active local projects",
                            "primaryActions": ["Open project", "Snooze 1d"],
                            "states": {
                                "default": "Active projects visible",
                                "empty": "All projects settled",
                                "loading": "Reading local preferences",
                                "error": "Project folder moved"
                            },
                            "affordances": ["Switch to Snoozed & Settled"],
                            "exits": ["quit"]
                        },
                        {
                            "id": "canvas",
                            "name": "Canvas Editor",
                            "job": "Inspect and approve branched edits",
                            "primaryActions": ["Accept branch"],
                            "states": {
                                "default": "Layers and pins loaded",
                                "empty": "Blank canvas ready",
                                "loading": "Opening atomic.json",
                                "error": "Corrupt JSON recovery"
                            },
                            "affordances": ["Return to Home"],
                            "exits": ["home"]
                        }
                    ],
                    "flows": [
                        {
                            "id": "f-open",
                            "fromPlace": "home",
                            "userTrigger": "Open project",
                            "systemFeedback": "Loads project canvas offline",
                            "toPlace": "canvas",
                            "undoPath": "home"
                        }
                    ]
                },
                "checkScent": false
            }),
        );
        assert_eq!(flow_res["committed"], true, "{flow_res}");
        assert_eq!(flow_res["flowLint"]["ok"], true, "{flow_res}");
        assert_eq!(flow_res["flowLint"]["errors"], 0, "{flow_res}");
        assert!(proj.join("flow.json").is_file());

        // 7. atomic_render({ format: "handoff" }) -> full handoff bundle generated offline.
        let (handoff, _) = call(
            &mut server,
            "atomic_render",
            json!({
                "project": ps(&proj),
                "format": "handoff"
            }),
        );
        assert_eq!(handoff["ok"], true, "{handoff}");
        let handoff_dir = proj.join("handoff");
        for rel in ["style.json", "tokens.css", "code/page.html", "HANDOFF.md"] {
            assert!(
                handoff_dir.join(rel).is_file(),
                "missing offline handoff output: {rel}"
            );
        }

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn mcp_discovery_and_duplicate_guard_protect_existing_projects_offline() {
        let base = temp_project("lookup-e2e");
        let existing_dir = base.join("Nebula Identity");
        let existing_file = existing_dir.join("atomic.json");

        // 1. Seed a real project via atomic_create on an unbound server (no existing recents yet).
        let mut server = Server::new(None);
        server.test_allow_temp_prefix = Some(base.clone());
        let (created, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": existing_dir.display().to_string(),
                "name": "Nebula Identity",
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Brand Cover", "x": 0, "y": 0, "width": 800, "height": 600, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(created["committed"], true);
        let existing_pid = created["projectId"].as_str().unwrap().to_owned();

        // Add a second page inside the existing project (must never be blocked!).
        let (page_created, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": existing_dir.display().to_string(),
                "page": "Launch Deck",
                "pageKind": "deck",
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "s", "label": "Slide 1", "x": 0, "y": 0, "width": 1280, "height": 720, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(page_created["committed"], true);
        assert_eq!(page_created["page"], "launch-deck");

        // Wire existing project into server's test preferences (hermetic, never touches real prefs).
        let mut prefs = crate::recent::Preferences::default();
        prefs.recent.push(existing_file.clone());
        server.test_prefs = Some(prefs.clone());

        // 2. initialize instructions & tools/list expose discovery + duplicate guard.
        let init = rpc(&mut server, "initialize", json!({ "protocolVersion": "2024-11-05" }));
        let instructions = init["result"]["instructions"].as_str().unwrap();
        assert!(instructions.contains("action:'discover'"), "{instructions}");
        assert!(instructions.contains("allowNewProject:true"), "{instructions}");
        let list = rpc(&mut server, "tools/list", json!({}));
        let tools = list["result"]["tools"].as_array().unwrap();
        let inspect_tool = tools.iter().find(|t| t["name"] == "atomic_inspect").unwrap();
        assert!(inspect_tool["inputSchema"]["properties"]["action"].is_object());
        assert!(inspect_tool["inputSchema"]["properties"].get("modelRank").is_none());
        let create_tool = tools.iter().find(|t| t["name"] == "atomic_create").unwrap();
        assert!(create_tool["inputSchema"]["properties"]["allowNewProject"].is_object());

        // 3. Read-only offline discovery via atomic_inspect action:'discover'.
        let (disc, _) = call(
            &mut server,
            "atomic_inspect",
            json!({
                "action": "discover",
                "query": "Nebula"
            }),
        );
        assert_eq!(disc["action"], "discover");
        assert_eq!(disc["offline"], true);
        assert_eq!(disc["rankingMode"], "deterministic");
        assert_eq!(disc["writeConsentInferred"], false);
        assert!(disc.get("modelRankUsed").is_none());
        let cands = disc["candidates"].as_array().unwrap();
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0]["projectId"], existing_pid);
        assert_eq!(cands[0]["pages"].as_array().unwrap().len(), 2);
        assert!(cands[0]["suggestedNext"]["tool"].is_string());

        // 4. Duplicate new-project guard intercepts before ANY writes.
        let dup_dir = base.join("Nebula Identity Deck");
        let (blocked, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": dup_dir.display().to_string(),
                "name": "Nebula Identity",
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Cover", "x": 0, "y": 0, "width": 800, "height": 600, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(blocked["committed"], false);
        assert_eq!(blocked["blockedBy"], "duplicate_project_guard");
        assert_eq!(blocked["writeConsentInferred"], false);
        assert_eq!(blocked["override"]["param"], "allowNewProject");
        assert!(!blocked["choices"].as_array().unwrap().is_empty());
        assert!(!dup_dir.exists(), "duplicate guard must write ZERO files/dirs");

        // 4b. overwrite: true on a different empty folder does NOT bypass the duplicate guard.
        let (blocked_overwrite, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": dup_dir.display().to_string(),
                "name": "Nebula Identity",
                "overwrite": true,
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Cover", "x": 0, "y": 0, "width": 800, "height": 600, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(blocked_overwrite["committed"], false);
        assert_eq!(blocked_overwrite["blockedBy"], "duplicate_project_guard");
        assert!(!dup_dir.exists(), "overwrite:true on empty folder must not bypass duplicate guard");

        // 4c. Undocumented bypass aliases do NOT bypass the duplicate guard.
        for alias in ["allow_new_project", "forceNewProject", "allowDuplicateProject"] {
            let mut req = json!({
                "project": dup_dir.display().to_string(),
                "name": "Nebula Identity",
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Cover", "x": 0, "y": 0, "width": 800, "height": 600, "fill": "bg" }
                ]
            });
            req[alias] = Value::Bool(true);
            let (blocked_alias, _) = call(&mut server, "atomic_create", req);
            assert_eq!(blocked_alias["committed"], false, "alias {alias} must not bypass guard");
            assert_eq!(blocked_alias["blockedBy"], "duplicate_project_guard");
            assert!(!dup_dir.exists());
        }

        // 5. dryRun: true is NOT blocked and writes nothing.
        let (dry, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": dup_dir.display().to_string(),
                "name": "Nebula Identity",
                "dryRun": true,
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Cover", "x": 0, "y": 0, "width": 800, "height": 600, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(dry["dryRun"], true);
        assert!(dry.get("blockedBy").is_none());
        assert!(!dup_dir.exists());

        // 6. Explicit benchmark workflow (projectKind: "benchmark") is NOT blocked.
        let bench_dir = base.join("Nebula Identity Bench");
        let (bench_res, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": bench_dir.display().to_string(),
                "name": "Nebula Identity",
                "projectKind": "benchmark",
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Cover", "x": 0, "y": 0, "width": 800, "height": 600, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(bench_res["committed"], true);
        assert!(crate::recent::session_meta_file_for(&bench_dir).is_file());

        // 7. Explicit override allowNewProject: true succeeds for a genuinely separate root.
        let (override_res, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": dup_dir.display().to_string(),
                "name": "Nebula Identity",
                "allowNewProject": true,
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Cover", "x": 0, "y": 0, "width": 800, "height": 600, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(override_res["committed"], true);
        assert!(dup_dir.join("atomic.json").is_file());

        // 8. Genuine new project with distinct name succeeds without override.
        let fresh_dir = base.join("Solaris Architecture");
        let (fresh_res, _) = call(
            &mut server,
            "atomic_create",
            json!({
                "project": fresh_dir.display().to_string(),
                "name": "Solaris Architecture",
                "strict": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Cover", "x": 0, "y": 0, "width": 800, "height": 600, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(fresh_res["committed"], true);

        // 9. Bound server keeps discovery scope strictly to the bound project.
        let mut bound_server = Server::new(Some(existing_file.clone()));
        bound_server.test_allow_temp_prefix = Some(base.clone());
        let mut wide_prefs = prefs;
        wide_prefs.recent.push(fresh_dir.join("atomic.json"));
        bound_server.test_prefs = Some(wide_prefs);
        let (bound_disc, _) = call(
            &mut bound_server,
            "atomic_inspect",
            json!({ "action": "discover" }),
        );
        assert_eq!(bound_disc["scope"], "bound");
        let bound_cands = bound_disc["candidates"].as_array().unwrap();
        assert_eq!(bound_cands.len(), 1);
        assert_eq!(bound_cands[0]["projectId"], existing_pid);

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn branch_accept_lints_before_commit_and_distinguishes_saved_vs_handoff() {
        let dir = std::env::temp_dir().join(format!("atomic-branch-gate-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("atomic.json");
        let mut server = Server::new(Some(file.clone()));

        // 1. Create clean main page.
        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "name": "Gate Test",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "Card", "x": 0, "y": 0, "width": 400, "height": 260, "fill": "bg" },
                        { "op": "add_text", "parent": "f1", "label": "Title", "x": 24, "y": 24, "content": "Hello world", "role": "headline", "color": "ink" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let created_v: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(created_v["committed"], true);
        assert_eq!(created_v["saved"], true);
        assert_eq!(created_v["readyForExternalHandoff"], false);
        assert_eq!(created_v["reviewRequirements"]["requiresProjectRefsAndTokensCheck"], true);
        assert_eq!(created_v["reviewRequirements"]["requiresIndependentVisualReview"], true);
        assert_eq!(created_v["reviewRequirements"]["requiresIndependentCopyReview"], true);
        let main_before = fs::read(&file).unwrap();

        // 2. Branch edit defaults to strict:true, so a lint error (clipped text outside frame) is blocked.
        let bad_strict = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "branch": "bad-draft",
                    "renderPng": false,
                    "provenance": { "actor": "Claude", "runId": "gate-1" },
                    "ops": [
                        { "op": "add_text", "parent": "Card", "label": "Overflow", "x": 380, "y": 240, "content": "Way outside the card frame bounds", "role": "body", "color": "ink" }
                    ]
                }
            }),
        );
        let bad_strict_v: Value = serde_json::from_str(bad_strict["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(bad_strict_v["committed"], false, "{bad_strict_v}");
        assert_eq!(bad_strict_v["saved"], false);
        assert_eq!(bad_strict_v["strictBlocked"], true);
        // Blocked edit must NOT publish a presence cursor.
        let active_after_block = crate::agent_presence::read_active_for_page(
            &dir,
            created_v["projectId"].as_str().unwrap(),
            "main",
            crate::agent_presence::now_ms(),
        );
        assert!(active_after_block.iter().all(|r| r.actor_id != "gate-1"));

        // 3. Explicit draft:true allows saving the WIP branch proposal.
        let bad_draft = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "branch": "bad-draft",
                    "draft": true,
                    "renderPng": false,
                    "provenance": { "actor": "Claude", "runId": "gate-draft" },
                    "ops": [
                        { "op": "add_text", "parent": "Card", "label": "Overflow", "x": 380, "y": 240, "content": "Way outside the card frame bounds", "role": "body", "color": "ink" }
                    ]
                }
            }),
        );
        let bad_draft_v: Value = serde_json::from_str(bad_draft["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(bad_draft_v["committed"], true, "{bad_draft_v}");
        assert_eq!(bad_draft_v["saved"], true);
        assert_eq!(bad_draft_v["readyForExternalHandoff"], false);

        // 4. Accepting the failing branch MUST block BEFORE committing: main untouched, branch stays pending.
        let blocked_acc = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_branch",
                "arguments": { "action": "accept", "branch": "bad-draft" }
            }),
        );
        assert_eq!(blocked_acc["result"]["isError"], false, "{blocked_acc}");
        let blocked_v: Value = serde_json::from_str(blocked_acc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(blocked_v["accepted"], false, "{blocked_v}");
        assert_eq!(blocked_v["committed"], false);
        assert_eq!(blocked_v["saved"], false);
        assert_eq!(blocked_v["strictBlocked"], true);
        assert_eq!(blocked_v["errorCode"], "LINT_BLOCKED");
        assert_eq!(blocked_v["status"], "pending");
        assert_eq!(blocked_v["lint"]["ok"], false);
        assert_eq!(fs::read(&file).unwrap(), main_before, "main atomic.json must not be mutated on blocked accept");
        let bf_still_pending = crate::branches::load_branch(&dir, "bad-draft").unwrap();
        assert_eq!(bf_still_pending.status, crate::branches::BranchStatus::Pending);

        // 5. Fix the lint error on the branch, then accept succeeds and commits.
        let fixed = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "branch": "bad-draft",
                    "renderPng": false,
                    "provenance": { "actor": "Claude", "runId": "gate-fix" },
                    "ops": [
                        { "op": "update_node", "target": "Overflow", "x": 24, "y": 90, "content": "Clean subhead" }
                    ]
                }
            }),
        );
        let fixed_v: Value = serde_json::from_str(fixed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(fixed_v["committed"], true, "{fixed_v}");

        let ok_acc = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_branch",
                "arguments": {
                    "action": "accept",
                    "branch": "bad-draft",
                    "provenance": { "actor": "Claude", "runId": "gate-accept" }
                }
            }),
        );
        let ok_v: Value = serde_json::from_str(ok_acc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ok_v["accepted"], true, "{ok_v}");
        assert_eq!(ok_v["committed"], true);
        assert_eq!(ok_v["saved"], true);
        assert_eq!(ok_v["strictBlocked"], false);
        assert_eq!(ok_v["readyForExternalHandoff"], false);
        assert_eq!(ok_v["status"], "accepted");
        assert_ne!(fs::read(&file).unwrap(), main_before);
        let records = crate::agent_presence::read_active_for_page(&dir,
            created_v["projectId"].as_str().unwrap(), "main", crate::agent_presence::now_ms());
        let accepted = records.iter().find(|r| r.actor_id == "gate-accept").unwrap();
        assert_eq!(accepted.branch_id, None);
        assert_eq!(accepted.mode, crate::agent_presence::PresenceMode::MainCommit);
        assert_eq!(accepted.targets.len(), 1, "accept must not target unrelated main layers");
        assert_eq!(accepted.receipts[0].after, ok_v["stateHash"]);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cas_guard_presence_heartbeat_and_dry_run_isolation() {
        let dir = std::env::temp_dir().join(format!("atomic-presence-cas-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("atomic.json");
        let mut server = Server::new(Some(file.clone()));

        let created = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "name": "CAS Test",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "Hero", "x": 0, "y": 0, "width": 400, "height": 260, "fill": "bg" }
                    ]
                }
            }),
        );
        let created_v: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let pid = created_v["projectId"].as_str().unwrap().to_owned();
        let h1 = created_v["stateHash"].as_str().unwrap().to_owned();
        assert!(!h1.is_empty());

        // Clear initial create cursor so we can assert isolation cleanly.
        let _ = fs::remove_dir_all(crate::agent_presence::cursors_dir_for(&dir));

        // 1. dryRun must NOT write a cursor.
        let dry = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "dryRun": true,
                    "renderPng": false,
                    "provenance": { "actor": "Codex", "runId": "dry-1" },
                    "ops": [
                        { "op": "add_shape", "parent": "Hero", "kind": "Rectangle", "x": 20, "y": 20, "width": 80, "height": 40, "fill": "accent" }
                    ]
                }
            }),
        );
        let dry_v: Value = serde_json::from_str(dry["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(dry_v["committed"], false);
        assert_eq!(dry_v["saved"], false);
        assert!(crate::agent_presence::read_active_for_page(&dir, &pid, "main", crate::agent_presence::now_ms()).is_empty());

        // 2. Shared style.json edit changes stateHash; stale expectedStateHash must fail with CONFLICT.
        let style_edit = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "expectedStateHash": h1,
                    "renderPng": false,
                    "provenance": { "actor": "Claude", "runId": "style-1" },
                    "ops": [
                        { "op": "set_token", "name": "accent", "value": "#7dd3fc" }
                    ]
                }
            }),
        );
        let style_v: Value = serde_json::from_str(style_edit["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(style_v["committed"], true, "{style_v}");
        let h2 = style_v["stateHash"].as_str().unwrap().to_owned();
        assert_ne!(h1, h2);

        let stale = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "expectedStateHash": h1,
                    "renderPng": false,
                    "provenance": { "actor": "Gemini", "runId": "stale-1" },
                    "ops": [
                        { "op": "add_shape", "parent": "Hero", "kind": "Rectangle", "x": 20, "y": 20, "width": 80, "height": 40, "fill": "accent" }
                    ]
                }
            }),
        );
        let stale_v: Value = serde_json::from_str(stale["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(stale_v["committed"], false, "{stale_v}");
        assert_eq!(stale_v["errorCode"], "CONFLICT");
        assert_eq!(stale_v["retryable"], true);
        let active_now = crate::agent_presence::read_active_for_page(&dir, &pid, "main", crate::agent_presence::now_ms());
        assert!(active_now.iter().all(|r| r.actor_id != "stale-1"));

        // 3. Opt-in presence heartbeat works and clear removes it.
        let hb = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": {
                    "action": "presence",
                    "select": "Hero",
                    "operation": "draw",
                    "provenance": { "actor": "Antigravity", "runId": "hb-1" }
                }
            }),
        );
        let hb_v: Value = serde_json::from_str(hb["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(hb_v["published"], true, "{hb_v}");
        let active_hb = crate::agent_presence::read_active_for_page(&dir, &pid, "main", crate::agent_presence::now_ms());
        assert!(active_hb.iter().any(|r| r.actor_id == "hb-1" && r.mode == crate::agent_presence::PresenceMode::Working));

        let cleared = rpc(
            &mut server,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": {
                    "action": "presence",
                    "clear": true,
                    "provenance": { "actor": "Antigravity", "runId": "hb-1" }
                }
            }),
        );
        let cleared_v: Value = serde_json::from_str(cleared["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cleared_v["cleared"], true);
        let active_after = crate::agent_presence::read_active_for_page(&dir, &pid, "main", crate::agent_presence::now_ms());
        assert!(active_after.iter().all(|r| r.actor_id != "hb-1"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn three_concurrent_writers_in_separate_frames_preserve_all_edits_and_cursors() {
        let dir = std::env::temp_dir().join(format!("atomic-presence-conc3-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("atomic.json");
        let mut setup = Server::new(Some(file.clone()));
        let created = rpc(
            &mut setup,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "name": "Concurrent 3",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "label": "FrameA", "x": 0, "y": 0, "width": 320, "height": 200, "fill": "bg" },
                        { "op": "add_frame", "label": "FrameB", "x": 380, "y": 0, "width": 320, "height": 200, "fill": "bg" },
                        { "op": "add_frame", "label": "FrameC", "x": 760, "y": 0, "width": 320, "height": 200, "fill": "bg" }
                    ]
                }
            }),
        );
        let created_v: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let pid = created_v["projectId"].as_str().unwrap().to_owned();
        let _ = fs::remove_dir_all(crate::agent_presence::cursors_dir_for(&dir));

        let barrier = std::sync::Arc::new(std::sync::Barrier::new(3));
        let specs = [
            ("FrameA", "Claude", "run-a", "BadgeA", 24.0, 24.0),
            ("FrameB", "Codex", "run-b", "BadgeB", 404.0, 24.0),
            ("FrameC", "Gemini", "run-c", "BadgeC", 784.0, 24.0),
        ];
        let mut handles = Vec::new();
        for (frame, actor, run_id, label, x, y) in specs {
            let f = file.clone();
            let b = barrier.clone();
            handles.push(std::thread::spawn(move || {
                let mut srv = Server::new(Some(f));
                b.wait();
                let res = rpc(
                    &mut srv,
                    "tools/call",
                    json!({
                        "name": "atomic_edit",
                        "arguments": {
                            "renderPng": false,
                            "provenance": { "actor": actor, "runId": run_id },
                            "ops": [
                                { "op": "add_shape", "parent": frame, "label": label, "kind": "Rectangle", "x": x, "y": y, "width": 100, "height": 48, "fill": "accent" }
                            ]
                        }
                    }),
                );
                assert_eq!(res["result"]["isError"], false, "{res}");
                let v: Value = serde_json::from_str(res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
                assert_eq!(v["committed"], true, "{v}");
            }));
        }
        for h in handles {
            h.join().unwrap();
        }

        let (final_scene, _) = load_project(&file).unwrap();
        let labels: Vec<&str> = final_scene.nodes.values().map(|n| n.label()).collect();
        assert!(labels.contains(&"BadgeA"), "missing BadgeA: {labels:?}");
        assert!(labels.contains(&"BadgeB"), "missing BadgeB: {labels:?}");
        assert!(labels.contains(&"BadgeC"), "missing BadgeC: {labels:?}");

        let cursors = crate::agent_presence::read_active_for_page(&dir, &pid, "main", crate::agent_presence::now_ms());
        assert_eq!(cursors.len(), 3, "all 3 cursors must coexist: {cursors:?}");

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    fn write_test_voice_cli(dir: &Path, name: &str, script_body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{script_body}\n")).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn voice_mcp_create_edit_branch_accept_and_non_bypassable_gate() {
        let base = std::env::temp_dir().join(format!("atomic-voice-mcp-{}", uuid::Uuid::new_v4()));
        let local_bin = base.join("bin");
        // Deterministic synthetic Kit Voice CLI:
        // fails if stdin contains "BAN_TRIGGER", warns if "WARN_TRIGGER", else passes.
        let cli = write_test_voice_cli(
            &local_bin,
            "kit-work",
            r#"input=$(cat)
if printf '%s' "$input" | grep -q 'BAN_TRIGGER'; then
  printf '{"ok":false,"mode":"longform","wordCount":6,"fails":[{"rule":"voice:test_fail","match":"BAN_TRIGGER sk-secret1234567890abcdef","reason":"banned phrase (line 1)","severity":"fail","lines":[1]}],"warnings":[],"policyVersion":"1.6.1","structure":"markdown","scope":"document"}\n'
  exit 1
fi
if printf '%s' "$input" | grep -q 'WARN_TRIGGER'; then
  printf '{"ok":true,"mode":"longform","wordCount":6,"fails":[],"warnings":[{"rule":"voice:test_warn","match":"WARN_TRIGGER","reason":"soft warning (line 1)","severity":"warn","lines":[1]}],"policyVersion":"1.6.1","structure":"markdown","scope":"document"}\n'
  exit 0
fi
printf '{"ok":true,"mode":"longform","wordCount":6,"fails":[],"warnings":[],"policyVersion":"1.6.1","structure":"markdown","scope":"document"}\n'
exit 0"#,
        );
        let voice_env = voice::VoiceEnv {
            explicit_cli: Some(cli.into_os_string()),
        };

        // 1. Strict atomic_create blocks on concrete voice policy failure BEFORE persistence.
        let blocked_dir = base.join("blocked-proj");
        let mut srv = Server::new(None);
        srv.test_voice_env = Some(voice_env.clone());
        let blocked_create = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": blocked_dir.display().to_string(),
                    "name": "Blocked Voice",
                    "renderPng": false,
                    "nodes": "none",
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Hero", "x": 0, "y": 0, "width": 800, "height": 400, "fill": "bg" },
                        { "op": "add_text", "parent": "f", "label": "Headline", "x": 40, "y": 40, "role": "headline", "content": "BAN_TRIGGER copy for hero." }
                    ]
                }
            }),
        );
        let bc: Value = serde_json::from_str(blocked_create["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(bc["committed"], false, "{bc}");
        assert_eq!(bc["strictBlocked"], true, "{bc}");
        assert_eq!(bc["errorCode"], "VOICE_POLICY_BLOCKED", "{bc}");
        assert_eq!(bc["voiceCheck"]["status"], "policy_failure", "{bc}");
        assert_eq!(bc["voiceCheck"]["policyVersion"], "1.6.1", "{bc}");
        assert_eq!(bc["voiceCheck"]["fails"][0]["labels"], json!(["Headline"]), "{bc}");
        assert_eq!(bc["voiceCheck"]["fails"][0]["matchPreview"], "[redacted]", "{bc}");
        assert!(!blocked_dir.join("atomic.json").exists(), "strict voice block must write zero files");

        // 2. Positive atomic_create commits, records voiceCheck passed + policyVersion, never marks external handoff ready.
        let proj_dir = base.join("main-proj");
        let ok_create = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj_dir.display().to_string(),
                    "name": "Clean Voice",
                    "renderPng": false,
                    "nodes": "none",
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Hero", "x": 0, "y": 0, "width": 800, "height": 400, "fill": "bg" },
                        { "op": "add_text", "parent": "f", "label": "Headline", "x": 40, "y": 40, "role": "headline", "content": "Direct concrete product copy." }
                    ]
                }
            }),
        );
        let oc: Value = serde_json::from_str(ok_create["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(oc["committed"], true, "{oc}");
        assert_eq!(oc["readyForExternalHandoff"], false, "{oc}");
        assert_eq!(oc["voiceCheck"]["status"], "passed", "{oc}");
        assert_eq!(oc["voiceCheck"]["policyVersion"], "1.6.1", "{oc}");
        let unverified = oc["lint"]["reviewCoverage"]["unverified"].as_array().unwrap();
        assert!(!unverified.iter().any(|v| v == "external_voice_policy"), "full scene pass should clear external_voice_policy: {oc}");
        assert!(unverified.iter().any(|v| v == "independent_design_audit"), "unverified dimensions must remain even in compact results: {oc}");

        // 3. Draft atomic_edit allows saving failing copy on a branch, clearly marked as draft.
        let mut proj_srv = Server::new(Some(proj_dir.join("atomic.json")));
        proj_srv.test_voice_env = Some(voice_env.clone());
        let branch_draft = rpc(
            &mut proj_srv,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "branch": "voice-draft",
                    "draft": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_text", "parent": "Hero", "label": "Subhead", "x": 40, "y": 140, "role": "body", "content": "BAN_TRIGGER draft subhead." }
                    ]
                }
            }),
        );
        let bd: Value = serde_json::from_str(branch_draft["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(bd["committed"], true, "{bd}");
        assert_eq!(bd["draft"], true, "{bd}");
        assert_eq!(bd["reviewRequirements"]["draft"], true, "{bd}");
        assert_eq!(bd["voiceCheck"]["status"], "policy_failure", "{bd}");

        // 4. Branch accept CANNOT silently skip voice checks via draft:true or strict:false; main stays untouched.
        let main_before = fs::read_to_string(proj_dir.join("atomic.json")).unwrap();
        let blocked_acc = rpc(
            &mut proj_srv,
            "tools/call",
            json!({
                "name": "atomic_branch",
                "arguments": {
                    "action": "accept",
                    "branch": "voice-draft",
                    "draft": true,
                    "strict": false
                }
            }),
        );
        let ba: Value = serde_json::from_str(blocked_acc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ba["accepted"], false, "{ba}");
        assert_eq!(ba["strictBlocked"], true, "{ba}");
        assert_eq!(ba["bypassRejected"], true, "{ba}");
        assert_eq!(ba["errorCode"], "VOICE_POLICY_BLOCKED", "{ba}");
        assert_eq!(ba["voiceCheck"]["status"], "policy_failure", "{ba}");
        assert_eq!(fs::read_to_string(proj_dir.join("atomic.json")).unwrap(), main_before, "main must remain untouched");
        let bf = crate::branches::load_branch(&proj_dir, "voice-draft").unwrap();
        assert_eq!(bf.status, crate::branches::BranchStatus::Pending);

        // 5. Unrelated edit on the failing branch (adding a shape without changing copy) stays usable via baseline!
        let unrelated = rpc(
            &mut proj_srv,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "branch": "voice-draft",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_shape", "parent": "Hero", "label": "Divider", "kind": "Rectangle", "x": 40, "y": 220, "width": 200, "height": 4, "fill": "accent" }
                    ]
                }
            }),
        );
        let ur: Value = serde_json::from_str(unrelated["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ur["committed"], true, "{ur}");
        assert_eq!(ur["voiceCheck"]["status"], "no_relevant_copy", "{ur}");
        assert!(ur["voiceCheck"]["skipped"]["baselineUnchanged"].as_u64().unwrap_or(0) >= 1, "{ur}");

        // 6. Fixing the copy on the branch allows atomic_branch accept to succeed.
        let fix_br = rpc(
            &mut proj_srv,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "branch": "voice-draft",
                    "renderPng": false,
                    "ops": [
                        { "op": "update_node", "target": "Subhead", "content": "Clear concrete details for teams." }
                    ]
                }
            }),
        );
        let fb: Value = serde_json::from_str(fix_br["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(fb["committed"], true, "{fb}");
        assert_eq!(fb["voiceCheck"]["status"], "passed", "{fb}");

        let ok_acc = rpc(
            &mut proj_srv,
            "tools/call",
            json!({
                "name": "atomic_branch",
                "arguments": { "action": "accept", "branch": "voice-draft" }
            }),
        );
        let oa: Value = serde_json::from_str(ok_acc["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(oa["accepted"], true, "{oa}");
        assert_eq!(oa["readyForExternalHandoff"], false, "{oa}");
        assert_eq!(oa["voiceCheck"]["status"], "passed", "{oa}");

        let _ = fs::remove_dir_all(base);
    }

    #[cfg(unix)]
    #[test]
    fn voice_mcp_unavailable_warnings_malformed_timeout_and_false_positives() {
        let base = std::env::temp_dir().join(format!("atomic-voice-states-{}", uuid::Uuid::new_v4()));
        let proj_dir = base.join("proj");

        // 1. No ATOMIC_VOICE_CLI -> nothing runs and nothing about it reaches the agent.
        let mut srv = Server::new(None);
        srv.test_voice_env = Some(voice::VoiceEnv {
            explicit_cli: None,
        });
        let created = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj_dir.display().to_string(),
                    "name": "Generic User",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Hero", "x": 0, "y": 0, "width": 800, "height": 400, "fill": "bg" },
                        { "op": "add_text", "parent": "f", "label": "Title", "x": 40, "y": 40, "role": "headline", "content": "Direct copy without local CLI." }
                    ]
                }
            }),
        );
        let cv: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cv["committed"], true, "{cv}");
        let said = cv.to_string().to_ascii_lowercase();
        for word in ["voicecheck", "voicepolicyverified", "external_voice", "voice cli", "lint/voice"] {
            assert!(!said.contains(word), "{word} reached a user without a voice CLI: {cv}");
        }

        // 1b. Warnings-only CLI on atomic_lint: verified=true, blocking=false, warnings surfaced.
        let warn_cli = write_test_voice_cli(
            &base,
            "warn-cli",
            r#"cat >/dev/null
printf '{"ok":true,"mode":"longform","wordCount":5,"fails":[],"warnings":[{"rule":"voice:warn1","match":"seamless","reason":"cliche (line 1)","severity":"warn","lines":[1]}],"policyVersion":"1.6.1"}\n'
exit 0"#,
        );
        let mut proj_srv = Server::new(Some(proj_dir.join("atomic.json")));
        proj_srv.test_voice_env = Some(voice::VoiceEnv {
            explicit_cli: Some(warn_cli.into_os_string()),
        });
        let lint_warn = rpc(&mut proj_srv, "tools/call", json!({ "name": "atomic_lint", "arguments": {} }));
        let lw: Value = serde_json::from_str(lint_warn["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(lw["ok"], true, "{lw}");
        assert_eq!(lw["voiceCheck"]["status"], "warnings_only", "{lw}");
        assert_eq!(lw["voiceCheck"]["verified"], true, "{lw}");
        assert_eq!(lw["voiceCheck"]["warningCount"], 1, "{lw}");
        assert_eq!(lw["voiceCheck"]["policyVersion"], "1.6.1", "{lw}");

        // 2. Malformed CLI output on atomic_lint
        let bad_cli = write_test_voice_cli(&base, "bad-cli", "cat >/dev/null\necho 'garbage'\nexit 2");
        proj_srv.test_voice_env = Some(voice::VoiceEnv {
            explicit_cli: Some(bad_cli.into_os_string()),
        });
        let lint_bad = rpc(&mut proj_srv, "tools/call", json!({ "name": "atomic_lint", "arguments": {} }));
        let lb: Value = serde_json::from_str(lint_bad["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(lb["voiceCheck"]["status"], "malformed", "{lb}");
        assert_eq!(lb["voiceCheck"]["verified"], false, "{lb}");

        // 3. Timed-out CLI on atomic_lint
        let slow_cli = write_test_voice_cli(&base, "slow-cli", "sleep 2\necho '{}'");
        proj_srv.test_voice_env = Some(voice::VoiceEnv {
            explicit_cli: Some(slow_cli.into_os_string()),
        });
        proj_srv.test_voice_limits = Some(voice::VoiceLimits {
            timeout: std::time::Duration::from_millis(120),
            ..voice::VoiceLimits::default()
        });
        let lint_slow = rpc(&mut proj_srv, "tools/call", json!({ "name": "atomic_lint", "arguments": {} }));
        let ls: Value = serde_json::from_str(lint_slow["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ls["voiceCheck"]["status"], "timed_out", "{ls}");
        assert_eq!(ls["voiceCheck"]["verified"], false, "{ls}");

        // 4. False-positive resistance: code sample, moodboard frame, and declaredBreak do not invoke fail.
        let strict_fail_cli = write_test_voice_cli(
            &base,
            "always-fail",
            r#"cat >/dev/null
printf '{"ok":false,"mode":"longform","wordCount":3,"fails":[{"rule":"any","match":"x","reason":"fail","severity":"fail","lines":[1]}],"warnings":[],"policyVersion":"1.6.1"}\n'
exit 1"#,
        );
        let fp_dir = base.join("fp-proj");
        let mut fp_srv = Server::new(None);
        fp_srv.test_voice_env = Some(voice::VoiceEnv {
            explicit_cli: Some(strict_fail_cli.into_os_string()),
        });
        let fp_create = rpc(
            &mut fp_srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": fp_dir.display().to_string(),
                    "name": "False Positive Guards",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "m", "label": "Moodboard Notes", "x": 0, "y": 0, "width": 600, "height": 400, "fill": "bg" },
                        { "op": "add_text", "parent": "m", "label": "Note", "x": 20, "y": 20, "role": "body", "content": "Moodboard annotation should be excluded." },
                        { "op": "add_frame", "ref": "c", "label": "UI", "x": 640, "y": 0, "width": 600, "height": 400, "fill": "bg" },
                        { "op": "add_text", "parent": "c", "label": "Code Snippet", "x": 660, "y": 20, "role": "body", "content": "cargo test --release" },
                        { "op": "add_text", "parent": "c", "label": "Exception", "x": 660, "y": 100, "role": "body", "content": "Deliberate exception copy.", "declaredBreak": "Intentional quote" }
                    ]
                }
            }),
        );
        let fpv: Value = serde_json::from_str(fp_create["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(fpv["committed"], true, "{fpv}");
        assert_eq!(fpv["voiceCheck"]["status"], "no_relevant_copy", "{fpv}");

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn voice_mcp_real_trusted_cli_smoke_if_installed() {
        let env = voice::VoiceEnv::from_process();
        let mut probe_scene = Scene::default();
        let pack = crate::pack::editorial_warm();
        let mut fn_node = Node::new("Frame", 0.0, 0.0);
        fn_node.frame_title = Some("Probe".to_owned());
        let f = probe_scene.nodes.insert(fn_node);
        probe_scene.order.push(f);
        let mut t = Node::new("Text", 20.0, 20.0);
        t.frame_title = Some("T".to_owned());
        t.text = Some(Text {
            content: "Direct concrete product copy.".to_owned(),
            role: "body".to_owned(),
            family: None,
            overrides: None,
        });
        t.parent = Some(f);
        let tid = probe_scene.nodes.insert(t);
        probe_scene.order.push(tid);
        let probe = voice::check_scene_with(
            &probe_scene,
            &pack,
            voice::VoiceScope::Scene,
            None,
            false,
            &env,
            voice::VoiceLimits::default(),
        );
        if !probe.is_configured() || probe.status == voice::VoiceCheckStatus::Unavailable {
            return;
        }
        assert_eq!(probe.status, voice::VoiceCheckStatus::Passed, "real CLI positive probe: {probe:?}");
        assert!(probe.policy_version.is_some(), "real CLI should return policyVersion: {probe:?}");

        let base = std::env::temp_dir().join(format!("atomic-voice-real-{}", uuid::Uuid::new_v4()));
        let mut srv = Server::new(None);
        srv.test_voice_env = Some(env);

        // Negative synthetic fixture against real trusted CLI must block strict create.
        let neg = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": base.join("neg").display().to_string(),
                    "name": "Real CLI Negative",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Hero", "x": 0, "y": 0, "width": 900, "height": 400, "fill": "bg" },
                        { "op": "add_text", "parent": "f", "label": "Claim", "x": 40, "y": 40, "role": "body", "content": "It is a revolutionary game-changer that supercharges your workflow." }
                    ]
                }
            }),
        );
        let nv: Value = serde_json::from_str(neg["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(nv["committed"], false, "{nv}");
        assert_eq!(nv["strictBlocked"], true, "{nv}");
        assert_eq!(nv["voiceCheck"]["status"], "policy_failure", "{nv}");
        assert!(nv["voiceCheck"]["failCount"].as_u64().unwrap_or(0) >= 1, "{nv}");
        assert!(nv["voiceCheck"]["policyVersion"].is_string(), "{nv}");

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn presence_prevents_self_asserted_actor_crossing_and_isolates_anonymous_clients() {
        let dir = std::env::temp_dir().join(format!("atomic-presence-iso-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("atomic.json");
        let mut setup = Server::new(Some(file.clone()));
        let created = rpc(
            &mut setup,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": dir.display().to_string(),
                    "name": "Presence Isolation",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "label": "F1", "x": 0, "y": 0, "width": 320, "height": 200, "fill": "bg" },
                        { "op": "add_frame", "label": "F2", "x": 360, "y": 0, "width": 320, "height": 200, "fill": "bg" },
                        { "op": "add_frame", "label": "F3", "x": 720, "y": 0, "width": 320, "height": 200, "fill": "bg" }
                    ]
                }
            }),
        );
        let created_v: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let pid = created_v["projectId"].as_str().unwrap().to_owned();
        let _ = fs::remove_dir_all(crate::agent_presence::cursors_dir_for(&dir));

        // 1. Self-asserted actor crossing: Client B cannot overwrite or clear Client A's cursor.
        let mut client_a = Server::new(Some(file.clone()));
        let mut client_b = Server::new(Some(file.clone()));

        let hb_a = rpc(
            &mut client_a,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": {
                    "action": "presence",
                    "select": "F1",
                    "operation": "draw",
                    "provenance": { "actor": "Claude", "runId": "shared-run" }
                }
            }),
        );
        let hb_a_v: Value = serde_json::from_str(hb_a["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        let key_a = hb_a_v["actorKey"].as_str().unwrap().to_owned();

        // Client B tries to spoof the exact same actor + runId and clear it.
        let spoof_clear = rpc(
            &mut client_b,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": {
                    "action": "presence",
                    "clear": true,
                    "provenance": { "actor": "Claude", "runId": "shared-run" }
                }
            }),
        );
        let spoof_v: Value = serde_json::from_str(spoof_clear["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_ne!(spoof_v["actorKey"].as_str().unwrap(), key_a, "independent sessions must never share actorKey");
        let after_spoof = crate::agent_presence::read_active_for_page(&dir, &pid, "main", crate::agent_presence::now_ms());
        assert!(after_spoof.iter().any(|r| r.actor_key == key_a), "Client B must not clear Client A's cursor");

        // 2. Three independent clients omitting ALL optional actor/provenance info get 3 distinct records.
        let _ = fs::remove_dir_all(crate::agent_presence::cursors_dir_for(&dir));
        let mut c1 = Server::new(Some(file.clone()));
        let mut c2 = Server::new(Some(file.clone()));
        let mut c3 = Server::new(Some(file.clone()));
        for (srv, frame, label, x) in [(&mut c1, "F1", "Box1", 20.0), (&mut c2, "F2", "Box2", 380.0), (&mut c3, "F3", "Box3", 740.0)] {
            let r = rpc(
                srv,
                "tools/call",
                json!({
                    "name": "atomic_edit",
                    "arguments": {
                        "renderPng": false,
                        "ops": [
                            { "op": "add_shape", "parent": frame, "label": label, "kind": "Rectangle", "x": x, "y": 20, "width": 80, "height": 40, "fill": "accent" }
                        ]
                    }
                }),
            );
            let rv: Value = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
            assert_eq!(rv["committed"], true, "{rv}");
        }
        let anon_cursors = crate::agent_presence::read_active_for_page(&dir, &pid, "main", crate::agent_presence::now_ms());
        assert_eq!(anon_cursors.len(), 3, "three anonymous clients must produce 3 distinct cursor records: {anon_cursors:?}");
        let unique_names: std::collections::HashSet<&str> = anon_cursors.iter().map(|r| r.display_name.as_str()).collect();
        assert_eq!(unique_names.len(), 3, "anonymous clients must have healthy distinct fallback names: {anon_cursors:?}");

        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn voice_mcp_truncated_input_never_marks_external_voice_verified() {
        let base = std::env::temp_dir().join(format!("atomic-voice-trunc-{}", uuid::Uuid::new_v4()));
        let local_bin = base.join("bin");
        let cli = write_test_voice_cli(
            &local_bin,
            "kit-work",
            r#"cat >/dev/null
printf '{"ok":true,"mode":"longform","wordCount":5,"fails":[],"warnings":[],"policyVersion":"1.6.1"}\n'"#,
        );
        let mut srv = Server::new(None);
        srv.test_voice_env = Some(voice::VoiceEnv {
            explicit_cli: Some(cli.into_os_string()),
        });
        let mut tiny = voice::VoiceLimits::default();
        tiny.max_input_lines = 1;
        srv.test_voice_limits = Some(tiny);

        let proj = base.join("proj");
        let created = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj.display().to_string(),
                    "name": "Truncated Voice",
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Hero", "x": 0, "y": 0, "width": 900, "height": 400, "fill": "bg" },
                        { "op": "add_text", "parent": "f", "label": "H1", "x": 40, "y": 40, "role": "headline", "content": "First concrete line." },
                        { "op": "add_text", "parent": "f", "label": "P1", "x": 40, "y": 140, "role": "body", "content": "Second concrete line that exceeds one-line cap." }
                    ]
                }
            }),
        );
        let cv: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cv["voiceCheck"]["status"], "partial", "{cv}");
        assert_eq!(cv["voiceCheck"]["verified"], false, "{cv}");
        assert_eq!(cv["voiceCheck"]["inputTruncated"], true, "{cv}");
        assert_eq!(cv["reviewRequirements"]["voicePolicyVerified"], false, "{cv}");
        let unverified = cv["lint"]["reviewCoverage"]["unverified"].as_array().unwrap();
        assert!(
            unverified.iter().any(|u| u.as_str() == Some("external_voice_policy")),
            "truncated voice check must keep external_voice_policy in unverified: {cv}"
        );

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn fresh_atomic_create_stamps_customizable_default_banlist_unless_disabled() {
        let base = std::env::temp_dir().join(format!("atomic-banlist-{}", uuid::Uuid::new_v4()));
        let mut srv = Server::new(None);

        // 1. Fresh project without flags stamps default_starter_anti_slop_banlist into style.json.
        let proj_default = base.join("with-default");
        let created = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj_default.display().to_string(),
                    "name": "Fresh Default",
                    "allowNewProject": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Hero", "x": 0, "y": 0, "width": 900, "height": 500, "fill": "bg" },
                        { "op": "add_text", "parent": "f", "label": "Heading", "x": 40, "y": 40, "role": "headline", "content": "Design without a browser." }
                    ]
                }
            }),
        );
        let cv: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cv["committed"], true, "{cv}");
        let style_raw = fs::read_to_string(proj_default.join("style.json")).unwrap();
        let style_json: Value = serde_json::from_str(&style_raw).unwrap();
        let banlist = &style_json["guardrails"]["anti_slop_banlist"];
        assert!(banlist.is_object(), "expected starter banlist in style.json: {style_raw}");
        let fonts: Vec<&str> = banlist["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(fonts.contains(&"Inter"));
        assert!(fonts.contains(&"Space Grotesk"));
        let phrases: Vec<&str> = banlist["phrases"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(phrases.contains(&"seamlessly"));
        assert!(phrases.contains(&"next-generation"));
        assert!(banlist["note"].as_str().unwrap().contains("style.json"));

        // 2. Passing useDefaultBanlist: false omits anti_slop_banlist from style.json.
        let proj_optout = base.join("without-default");
        let created2 = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj_optout.display().to_string(),
                    "name": "Opt Out",
                    "allowNewProject": true,
                    "useDefaultBanlist": false,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Hero", "x": 0, "y": 0, "width": 900, "height": 500, "fill": "bg" },
                        { "op": "add_text", "parent": "f", "label": "Heading", "x": 40, "y": 40, "role": "headline", "content": "Design without a browser." }
                    ]
                }
            }),
        );
        let cv2: Value = serde_json::from_str(created2["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cv2["committed"], true, "{cv2}");
        let style_raw2 = fs::read_to_string(proj_optout.join("style.json")).unwrap();
        let style_json2: Value = serde_json::from_str(&style_raw2).unwrap();
        assert!(
            style_json2["guardrails"].get("anti_slop_banlist").is_none(),
            "useDefaultBanlist: false must omit anti_slop_banlist: {style_raw2}"
        );

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn atomic_render_handoff_blocks_on_lint_errors_unless_allow_draft_export() {
        let base = std::env::temp_dir().join(format!("atomic-export-gate-{}", uuid::Uuid::new_v4()));
        let proj = base.join("gated");
        let mut srv = Server::new(None);

        // Save a WIP draft (strict: false) that intentionally triggers banned_default_font + voice_tell.
        let created = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj.display().to_string(),
                    "name": "Gated Export",
                    "allowNewProject": true,
                    "strict": false,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f", "label": "Hero", "x": 0, "y": 0, "width": 900, "height": 500, "fill": "bg" },
                        { "op": "add_text", "parent": "f", "label": "Heading", "x": 40, "y": 40, "role": "headline", "family": "Inter", "content": "Native speed. Local files." }
                    ]
                }
            }),
        );
        let cv: Value = serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(cv["committed"], true, "{cv}");

        // 1. Production handoff export blocks with LINT_BLOCKED.
        let blocked = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "project": proj.display().to_string(),
                    "format": "handoff"
                }
            }),
        );
        let bv: Value = serde_json::from_str(blocked["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(bv["errorCode"], "LINT_BLOCKED", "{bv}");
        assert_eq!(bv["exported"], false, "{bv}");
        let codes: Vec<&str> = bv["blockingCodes"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(codes.contains(&"banned_default_font"), "{bv}");
        assert!(codes.contains(&"voice_tell"), "{bv}");
        assert!(!proj.join("handoff").exists(), "blocked handoff must not write files");

        // 2. Passing allowDraftExport: true permits the WIP handoff preview.
        let allowed = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "project": proj.display().to_string(),
                    "format": "handoff",
                    "allowDraftExport": true
                }
            }),
        );
        let av: Value = serde_json::from_str(allowed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(av["ok"], true, "{av}");
        assert!(proj.join("handoff").is_dir());

        // 3. Fix the font + copy errors, then standard handoff succeeds without allowDraftExport.
        let fixed = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "project": proj.display().to_string(),
                    "renderPng": false,
                    "ops": [
                        { "op": "update_node", "target": "Heading", "family": "Source Sans 3", "content": "Design without a browser." }
                    ]
                }
            }),
        );
        let fv: Value = serde_json::from_str(fixed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(fv["committed"], true, "{fv}");

        let clean_out = proj.join("handoff-clean");
        let clean = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "project": proj.display().to_string(),
                    "format": "handoff",
                    "outputPath": clean_out.display().to_string()
                }
            }),
        );
        let clv: Value = serde_json::from_str(clean["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(clv["ok"], true, "{clv}");
        assert!(clean_out.is_dir());

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn mcp_skills_resources_respect_toggles_and_edits() {
        let cfg = std::env::temp_dir().join(format!("atomic-mcp-skills-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&cfg).unwrap();
        let mut srv = Server::new(None);
        srv.test_skills_config_dir = Some(cfg.clone());

        // Initial index lists all 5 bundled enabled skills.
        let idx = rpc(&mut srv, "resources/read", json!({ "uri": "atomic://skills/index" }));
        let idx_text = idx["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(idx_text.contains("atomic://skills/onboard-design-system"));
        assert!(idx_text.contains("atomic://skills/code-handoff"));

        // Edit a skill on disk and verify MCP serves live edited content.
        let edited_path = crate::skills::skills_dir_in(&cfg).unwrap().join("code-handoff.md");
        let custom_md = "# Code Handoff\n\nAlways emit Tailwind v4 CSS variables.\n";
        fs::write(&edited_path, custom_md).unwrap();
        let read_res = rpc(&mut srv, "resources/read", json!({ "uri": "atomic://skills/code-handoff" }));
        assert_eq!(
            read_res["result"]["contents"][0]["text"].as_str().unwrap(),
            custom_md
        );

        // Disable a skill and verify it disappears from index and fails direct read.
        crate::skills::set_skill_enabled_in(&cfg, "code-handoff", false).unwrap();
        let idx2 = rpc(&mut srv, "resources/read", json!({ "uri": "atomic://skills/index" }));
        let idx2_text = idx2["result"]["contents"][0]["text"].as_str().unwrap();
        assert!(!idx2_text.contains("atomic://skills/code-handoff"));
        assert!(idx2_text.contains("atomic://skills/onboard-design-system"));

        let blocked = rpc(&mut srv, "resources/read", json!({ "uri": "atomic://skills/code-handoff" }));
        assert!(blocked.get("error").is_some(), "disabled skill must return RPC error: {blocked}");

        let _ = fs::remove_dir_all(&cfg);
    }

    #[test]
    fn mcp_scan_frontend_detects_stack_tokens_fonts_and_rejects_unsafe_paths() {
        let repo = std::env::temp_dir().join(format!("atomic-scan-fe-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(repo.join("src")).unwrap();
        fs::create_dir_all(repo.join("public/fonts")).unwrap();
        fs::create_dir_all(repo.join("node_modules/ignored-pkg")).unwrap();

        fs::write(
            repo.join("package.json"),
            r#"{"dependencies":{"react":"^19.0.0","tailwindcss":"^4.0.0"}}"#,
        )
        .unwrap();
        fs::write(
            repo.join("src/index.css"),
            ":root {\n  --bg: #111318;\n  --surface: #1b2028;\n  --ink: #f4f6fa;\n  --accent: #3b82f6;\n  --font-sans: 'Plus Jakarta Sans', sans-serif;\n}\n",
        )
        .unwrap();
        fs::write(repo.join("public/fonts/Display.woff2"), b"wOF2dummy").unwrap();
        fs::write(
            repo.join("node_modules/ignored-pkg/styles.css"),
            ":root { --should-ignore: #ff00ff; }\n",
        )
        .unwrap();

        let mut srv = Server::new(None);
        let res = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": {
                    "action": "scan_frontend",
                    "path": repo.display().to_string()
                }
            }),
        );
        assert_eq!(res["result"]["isError"], false, "{res}");
        let body: Value =
            serde_json::from_str(res["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(body["ok"], true);
        assert_eq!(body["action"], "scan_frontend");
        let stacks: Vec<&str> = body["stacks"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(stacks.contains(&"react"), "{stacks:?}");
        assert!(stacks.contains(&"tailwind"), "{stacks:?}");
        assert_eq!(body["cssVariables"]["--bg"], "#111318");
        assert_eq!(body["cssVariables"]["--accent"], "#3b82f6");
        assert!(body["cssVariables"].get("--should-ignore").is_none());
        assert_eq!(body["suggestedStyleTokens"]["bg"], "#111318");
        assert_eq!(body["suggestedStyleTokens"]["accent"], "#3b82f6");
        let fonts: Vec<&str> = body["fonts"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(fonts.contains(&"public/fonts/Display.woff2"), "{fonts:?}");

        // Reject UNC path.
        let unc = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_inspect",
                "arguments": {
                    "action": "scan_frontend",
                    "path": r"\\server\share\frontend"
                }
            }),
        );
        assert_eq!(unc["result"]["isError"], true, "UNC path must fail: {unc}");

        let _ = fs::remove_dir_all(&repo);
    }

    #[test]
    fn mcp_register_font_resolves_relative_path_against_project_root() {
        let base = std::env::temp_dir().join(format!("atomic-atm11-font-{}", uuid::Uuid::new_v4()));
        let proj = base.join("proj");
        fs::create_dir_all(proj.join("fonts")).unwrap();
        fs::write(proj.join("fonts/TestFont.ttf"), crate::lettering::rune_fonts()[0]).unwrap();
        fs::write(base.join("outside.ttf"), crate::lettering::rune_fonts()[0]).unwrap();

        // Process CWD is elsewhere (not `proj`); relative font path must resolve against `proj`.
        let mut srv = Server::new(None);
        let created = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj.display().to_string(),
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "register_font", "path": "fonts/TestFont.ttf", "family": "TestFont" },
                        { "op": "add_frame", "ref": "f1", "label": "Hero", "x": 0, "y": 0, "width": 640, "height": 200, "fill": "bg" },
                        { "op": "add_text", "parent": "f1", "label": "Heading", "content": "Relative Font Works", "role": "headline", "family": "TestFont", "x": 40, "y": 40, "fill": "ink" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");
        let body: Value =
            serde_json::from_str(created["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(body["committed"], true, "{body}");

        // atomic_edit must also resolve relative register_font paths against the project root.
        let edited = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "project": proj.display().to_string(),
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "register_font", "path": "fonts/TestFont.ttf", "family": "TestFontEdit" },
                        { "op": "update_node", "target": "Heading", "family": "TestFontEdit" }
                    ]
                }
            }),
        );
        assert_eq!(edited["result"]["isError"], false, "{edited}");
        let ebody: Value =
            serde_json::from_str(edited["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert_eq!(ebody["committed"], true, "{ebody}");

        // Parent traversal outside project root must be rejected.
        let escaped = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_edit",
                "arguments": {
                    "project": proj.display().to_string(),
                    "strict": true,
                    "renderPng": false,
                    "ops": [
                        { "op": "register_font", "path": "../outside.ttf", "family": "Escape" }
                    ]
                }
            }),
        );
        assert_eq!(escaped["result"]["isError"], true, "parent escape must fail: {escaped}");

        let _ = fs::remove_dir_all(&base);
    }

    /// A refusal must say what would work, and bad ops must not read as Atomic's fault.
    #[test]
    fn mcp_refusals_name_a_working_path_and_blame_ops_for_orphan_parts() {
        let base = std::env::temp_dir().join(format!("atomic-atm42-{}", uuid::Uuid::new_v4()));
        let proj = base.join("proj");
        let mut srv = Server::new(None);
        call(
            &mut srv,
            "atomic_create",
            json!({
                "project": proj.display().to_string(), "allowNewProject": true, "strict": false, "renderPng": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Badge", "x": 0, "y": 0, "width": 200, "height": 60, "fill": "bg" },
                    { "op": "add_text", "ref": "t", "parent": "f", "label": "Word", "content": "Open", "role": "body", "x": 20, "y": 20, "fill": "ink" },
                    { "op": "create_component", "target": "f", "name": "Badge" }
                ]
            }),
        );

        // Refused outside the project, and the path it names then works as given.
        let outside = base.join("elsewhere").join("hero.png");
        for refused in [outside.display().to_string(), "../hero.png".to_owned()] {
            let args = |path: &str| json!({ "project": proj.display().to_string(), "format": "png", "outPath": path });
            let raw = rpc(&mut srv, "tools/call", json!({ "name": "atomic_render", "arguments": args(&refused) }));
            let structured = &raw["result"]["structuredContent"];
            assert_eq!(structured["code"], "INVALID_INPUT", "{raw}");
            let err = structured["error"].as_str().unwrap();
            let suggested = err.split("for example '").nth(1).and_then(|s| s.strip_suffix('\'')).expect(err);
            assert_eq!(suggested, "exports/hero.png");
            call(&mut srv, "atomic_render", args(suggested));
            fs::remove_file(proj.join("exports/hero.png")).expect("suggested path was written");
        }
        assert!(!outside.exists() && !base.join("hero.png").exists());

        // Moving a part out of its instance is bad input, and nothing is written.
        let file = proj.join("atomic.json");
        let before = fs::read(&file).unwrap();
        let orphan = json!({ "op": "update_node", "target": "Word", "parent": null });
        let edit = json!({ "project": proj.display().to_string(), "strict": false, "renderPng": false, "ops": [orphan] });
        let raw = rpc(&mut srv, "tools/call", json!({ "name": "atomic_edit", "arguments": edit }));
        let structured = &raw["result"]["structuredContent"];
        assert!(structured["error"].as_str().unwrap().contains("has no owning component instance"), "{raw}");
        assert_eq!(structured["outcome"], "invalid_input", "{raw}");
        assert_eq!(structured["code"], "INVALID_INPUT");
        assert_eq!(structured["suggestedAction"], "fix_input");
        assert_eq!(fs::read(&file).unwrap(), before);

        // The same fault already in the project file is not the caller's input.
        let mut damaged: Scene = serde_json::from_slice(&before).unwrap();
        for n in damaged.nodes.values_mut() {
            n.instance = None;
        }
        fs::write(&file, serde_json::to_vec(&damaged).unwrap()).unwrap();
        let raw = rpc(&mut srv, "tools/call", json!({ "name": "atomic_inspect", "arguments": { "project": proj.display().to_string() } }));
        let structured = &raw["result"]["structuredContent"];
        assert!(structured["error"].as_str().unwrap().contains("has no owning component instance"), "{raw}");
        assert_eq!(structured["code"], "INTERNAL_ERROR", "{raw}");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn mcp_render_accepts_output_path_alias_and_lint_schema_exposes_skip_drafts() {
        let base =
            std::env::temp_dir().join(format!("atomic-atm11-render-{}", uuid::Uuid::new_v4()));
        let proj = base.join("proj");
        fs::create_dir_all(&proj).unwrap();

        let mut srv = Server::new(None);

        // 1. tools/list schema for atomic_lint must explicitly document skipDrafts.
        let list = rpc(&mut srv, "tools/list", json!({}));
        let tools = list["result"]["tools"].as_array().unwrap();
        let lint_tool = tools
            .iter()
            .find(|t| t["name"] == "atomic_lint")
            .expect("atomic_lint tool in tools/list");
        assert_eq!(
            lint_tool["inputSchema"]["properties"]["skipDrafts"]["type"], "boolean",
            "{lint_tool}"
        );

        // 2. atomic_render must accept outputPath as an alias for outPath across formats.
        let created = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_create",
                "arguments": {
                    "project": proj.display().to_string(),
                    "strict": false,
                    "renderPng": false,
                    "ops": [
                        { "op": "add_frame", "ref": "f1", "label": "Card", "x": 0, "y": 0, "width": 320, "height": 180, "fill": "bg" },
                        { "op": "add_shape", "parent": "f1", "label": "Dot", "kind": "ellipse", "x": 40, "y": 40, "width": 80, "height": 80, "fill": "accent" }
                    ]
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false, "{created}");

        let svg_out = proj.join("out/alias.svg");
        let svg_res = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "project": proj.display().to_string(),
                    "format": "svg",
                    "outputPath": svg_out.display().to_string()
                }
            }),
        );
        assert_eq!(svg_res["result"]["isError"], false, "{svg_res}");
        let svg_body: Value =
            serde_json::from_str(svg_res["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(svg_out.is_file(), "outputPath alias must write svg: {svg_body}");
        assert!(
            svg_body["outPath"].as_str().is_some_and(|p| p.ends_with("alias.svg")),
            "{svg_body}"
        );

        let png_out = proj.join("out/alias.png");
        let png_res = rpc(
            &mut srv,
            "tools/call",
            json!({
                "name": "atomic_render",
                "arguments": {
                    "project": proj.display().to_string(),
                    "format": "png",
                    "outputPath": png_out.display().to_string()
                }
            }),
        );
        assert_eq!(png_res["result"]["isError"], false, "{png_res}");
        let png_body: Value =
            serde_json::from_str(png_res["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap();
        assert!(png_out.is_file(), "outputPath alias must write png: {png_body}");
        assert!(
            png_body["pngPath"].as_str().is_some_and(|p| p.ends_with("alias.png")),
            "{png_body}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn outcome_contract_covers_create_edit_branch_render_and_rollback() {
        let base = temp_project("outcome-contract");
        let proj = base.join("proj");
        fs::create_dir_all(&proj).unwrap();
        let mut srv = Server::new(Some(proj.clone()));

        // 1. atomic_create: strict LINT_BLOCKED policy rejection leaves project untouched.
        let (lint_block_res, lint_block_cls) = srv.call_tool_classified(
            "atomic_create",
            &json!({
                "ephemeral": true,
                "strict": true,
                "renderPng": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Card", "x": 0, "y": 0, "width": 320, "height": 180, "fill": "bg" },
                    { "op": "add_text", "parent": "f", "label": "Heading", "x": 20, "y": 20, "role": "headline", "family": "Inter", "content": "Hello" }
                ]
            }),
        );
        assert_eq!(lint_block_res["isError"], false);
        assert_eq!(lint_block_cls.diagnostic_status(), crate::diagnostics::ToolStatus::Blocked);
        let lint_block_body: Value =
            serde_json::from_str(lint_block_res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(lint_block_body["committed"], false);
        assert_eq!(lint_block_body["errorCode"], "LINT_BLOCKED");
        assert_eq!(lint_block_body["outcome"], "blocked");
        assert_eq!(lint_block_body["code"], "LINT_BLOCKED");
        assert_eq!(lint_block_body["changed"], false);
        assert_eq!(lint_block_body["retryable"], false);
        assert_eq!(lint_block_body["action"], "fix_lint");
        assert_eq!(lint_block_body["suggestedAction"], "fix_lint");
        assert!(lint_block_res.get("structuredContent").is_none());
        assert!(!proj.join("atomic.json").exists());

        // 2. atomic_create: dryRun is read_only with changed=false.
        let (dry_body, dry_raw) = call(
            &mut srv,
            "atomic_create",
            json!({
                "ephemeral": true,
                "dryRun": true,
                "renderPng": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Card", "x": 0, "y": 0, "width": 320, "height": 180, "fill": "bg" }
                ]
            }),
        );
        assert_eq!(dry_body["committed"], false);
        assert_eq!(dry_body["outcome"], "read_only");
        assert_eq!(dry_body["code"], "DRY_RUN");
        assert_eq!(dry_body["changed"], false);
        assert_eq!(dry_body["retryable"], false);
        assert!(dry_raw["result"].get("structuredContent").is_none());

        // 3. atomic_create: valid commit reports committed + changed=true.
        let (created, _) = call(
            &mut srv,
            "atomic_create",
            json!({
                "ephemeral": true,
                "strict": true,
                "renderPng": false,
                "ops": [
                    { "op": "add_frame", "ref": "f", "label": "Card", "x": 0, "y": 0, "width": 320, "height": 180, "fill": "bg" },
                    { "op": "add_shape", "parent": "f", "label": "Badge", "kind": "Rectangle", "x": 20, "y": 20, "width": 80, "height": 40, "fill": "accent" }
                ]
            }),
        );
        assert_eq!(created["committed"], true);
        assert_eq!(created["outcome"], "committed");
        assert_eq!(created["code"], "OK");
        assert_eq!(created["changed"], true);
        assert_eq!(created["retryable"], false);
        assert_eq!(created["action"], "none");
        let h1 = created["stateHash"].as_str().unwrap().to_owned();
        let file = proj.join("atomic.json");

        // Pin `Badge` fill as a human taste pin on disk.
        let (mut sc, doc) = load_project(&file).unwrap();
        let badge_id = sc
            .order
            .iter()
            .copied()
            .find(|&id| sc.nodes[id].label() == "Badge")
            .unwrap();
        sc.nodes[badge_id].taste_pins.pin_prop("fill");
        commit_project(&file, &sc, &doc.pack, "test-pin").unwrap();
        let saved_after_pin = fs::read(&file).unwrap();

        // 4. atomic_edit: stale expectedStateHash -> CONFLICT requires fresh inspection.
        let (conflict_res, conflict_cls) = srv.call_tool_classified(
            "atomic_edit",
            &json!({
                "expectedStateHash": h1,
                "renderPng": false,
                "ops": [{ "op": "update_node", "target": "Badge", "x": 30 }]
            }),
        );
        assert_eq!(conflict_res["isError"], false);
        assert_eq!(conflict_cls.diagnostic_status(), crate::diagnostics::ToolStatus::Blocked);
        let conflict_body: Value =
            serde_json::from_str(conflict_res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(conflict_body["committed"], false);
        assert_eq!(conflict_body["errorCode"], "CONFLICT");
        assert_eq!(conflict_body["outcome"], "blocked");
        assert_eq!(conflict_body["code"], "CONFLICT");
        assert_eq!(conflict_body["changed"], false);
        assert_eq!(conflict_body["retryable"], true);
        assert_eq!(conflict_body["safeToRetry"], false);
        assert_eq!(conflict_body["action"], "inspect_and_retry");
        assert_eq!(fs::read(&file).unwrap(), saved_after_pin);

        // 5. atomic_edit: pinned property -> TASTE_PINNED suggests a branch.
        let (pin_res, pin_cls) = srv.call_tool_classified(
            "atomic_edit",
            &json!({
                "renderPng": false,
                "ops": [{ "op": "update_node", "target": "Badge", "fill": "#ff6600" }]
            }),
        );
        assert_eq!(pin_res["isError"], false);
        assert_eq!(pin_cls.diagnostic_status(), crate::diagnostics::ToolStatus::Blocked);
        let pin_body: Value =
            serde_json::from_str(pin_res["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(pin_body["committed"], false);
        assert_eq!(pin_body["errorCode"], "TASTE_PINNED");
        assert_eq!(pin_body["outcome"], "blocked");
        assert_eq!(pin_body["code"], "TASTE_PINNED");
        assert_eq!(pin_body["changed"], false);
        assert_eq!(pin_body["retryable"], false);
        assert_eq!(pin_body["action"], "use_branch");
        assert_eq!(fs::read(&file).unwrap(), saved_after_pin);

        // 6. atomic_edit: repeating an invalid missing-target op preserves legacy text error
        //    and leaves the file untouched.
        for _ in 0..2 {
            let (err_res, err_cls) = srv.call_tool_classified(
                "atomic_edit",
                &json!({
                    "renderPng": false,
                    "ops": [{ "op": "update_node", "target": "NoSuchLayer", "x": 10 }]
                }),
            );
            assert_eq!(err_res["isError"], true);
            assert_eq!(err_cls.diagnostic_status(), crate::diagnostics::ToolStatus::Error);
            let legacy_text = err_res["content"][0]["text"].as_str().unwrap();
            assert!(!legacy_text.is_empty());
            assert_eq!(err_res["structuredContent"]["outcome"], "invalid_input");
            assert_eq!(err_res["structuredContent"]["code"], "TARGET_NOT_FOUND");
            assert_eq!(err_res["structuredContent"]["changed"], false);
            assert_eq!(err_res["structuredContent"]["retryable"], false);
            assert_eq!(err_res["structuredContent"]["action"], "inspect_and_fix_input");
            assert_eq!(err_res["structuredContent"]["error"], legacy_text);
            assert_eq!(fs::read(&file).unwrap(), saved_after_pin);
        }

        // 7. atomic_branch: branch edit, diff (read_only), stale accept (CONFLICT), clean accept (committed).
        let (br_edit, _) = call(
            &mut srv,
            "atomic_edit",
            json!({
                "branch": "alt-badge",
                "renderPng": false,
                "ops": [{ "op": "update_node", "target": "Badge", "x": 40 }]
            }),
        );
        assert_eq!(br_edit["outcome"], "committed");
        assert_eq!(br_edit["changed"], true);

        let (diff_body, _) = call(
            &mut srv,
            "atomic_branch",
            json!({ "action": "diff", "branch": "alt-badge" }),
        );
        assert_eq!(diff_body["outcome"], "read_only");
        assert_eq!(diff_body["changed"], false);

        let (br_conflict, _) = call(
            &mut srv,
            "atomic_branch",
            json!({ "action": "accept", "branch": "alt-badge", "expectedStateHash": h1 }),
        );
        assert_eq!(br_conflict["outcome"], "blocked");
        assert_eq!(br_conflict["code"], "CONFLICT");
        assert_eq!(br_conflict["changed"], false);
        assert_eq!(br_conflict["retryable"], true);
        assert_eq!(br_conflict["safeToRetry"], false);
        assert_eq!(br_conflict["action"], "inspect_and_retry");

        let (br_accept, _) = call(
            &mut srv,
            "atomic_branch",
            json!({ "action": "accept", "branch": "alt-badge" }),
        );
        assert_eq!(br_accept["outcome"], "committed");
        assert_eq!(br_accept["changed"], true);
        assert_eq!(br_accept["accepted"], true);

        // 8. atomic_render: in-memory PNG is read_only; outPath export is committed.
        let (mem_render, _) = call(&mut srv, "atomic_render", json!({ "format": "png" }));
        assert_eq!(mem_render["outcome"], "read_only");
        assert_eq!(mem_render["changed"], false);

        let svg_out = proj.join("out/card.svg");
        let (file_render, _) = call(
            &mut srv,
            "atomic_render",
            json!({ "format": "svg", "outputPath": svg_out.display().to_string() }),
        );
        assert_eq!(file_render["outcome"], "committed");
        assert_eq!(file_render["code"], "EXPORTED");
        assert_eq!(file_render["changed"], true);

        // 9. atomic_rollback: list (read_only), missing checkpoint (invalid_input), restore (committed).
        let (ckpts, _) = call(&mut srv, "atomic_rollback", json!({}));
        assert_eq!(ckpts["outcome"], "read_only");
        assert_eq!(ckpts["changed"], false);
        let first_ckpt = ckpts["checkpoints"][0].as_str().unwrap().to_owned();

        let (rb_err, rb_cls) = srv.call_tool_classified(
            "atomic_rollback",
            &json!({ "checkpoint": "does-not-exist.json" }),
        );
        assert_eq!(rb_err["isError"], true);
        assert_eq!(rb_cls.diagnostic_status(), crate::diagnostics::ToolStatus::Error);
        assert_eq!(rb_err["structuredContent"]["code"], "TARGET_NOT_FOUND");
        assert_eq!(rb_err["structuredContent"]["changed"], false);
        assert_eq!(rb_err["structuredContent"]["retryable"], false);

        let (rb_ok, _) = call(&mut srv, "atomic_rollback", json!({ "checkpoint": first_ckpt }));
        assert_eq!(rb_ok["outcome"], "committed");
        assert_eq!(rb_ok["changed"], true);

        // 10. atomic_isometric: a strict lint refusal is blocked, not a clean read.
        let before_iso = fs::read(&file).unwrap();
        let (iso, iso_raw) = call(
            &mut srv,
            "atomic_isometric",
            json!({
                "strict": true,
                "renderPng": false,
                "frameName": "Unreadable",
                "svg": r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 140"><rect width="200" height="140" fill="#ffffff"/><text x="24" y="24" fill="#fafafa" font-size="13">Hard to read</text></svg>"##
            }),
        );
        assert_eq!(iso["strictBlocked"], true);
        assert_eq!(iso["errorCode"], "LINT_BLOCKED");
        assert_eq!(iso["outcome"], "blocked");
        assert_eq!(iso["suggestedAction"], "fix_lint");
        assert!(iso_raw["result"].get("structuredContent").is_none());
        assert_eq!(fs::read(&file).unwrap(), before_iso);

        // 11. Transient lock contention is the only automatic-retry error class.
        let transient = outcome::classify_err(
            "Another Atomic process is saving this project (CONCURRENT_EDIT_CONFLICT). Re-inspect and retry shortly.",
        );
        assert_eq!(transient.outcome, outcome::OutcomeKind::TransientError);
        assert_eq!(transient.code, "CONCURRENT_EDIT_CONFLICT");
        assert!(!transient.changed);
        assert!(transient.retryable);
        assert_eq!(transient.to_structured_json("busy")["safeToRetry"], true);
        assert_eq!(transient.action, "retry_shortly");
        assert_eq!(transient.diagnostic_status(), crate::diagnostics::ToolStatus::Error);

        let _ = fs::remove_dir_all(&base);
    }
}
