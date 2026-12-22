//! Open Modular Motion & Storyboard Handoff Contract (`motion-manifest.v1.json` + `storyboard.v1.json`).
//!
//! Zero external-tool lock-in: plain JSON files usable by Slate, Remotion, After Effects,
//! Premiere, DaVinci, or live web/Next.js stacks. Neither Atomic nor any downstream video tool
//! needs to shell out to or depend on the other's binary.

use crate::components::{self, ComponentDef, PropKind, PropValue};
use crate::lettering::{MAX_CONTENT_BYTES, Text};
use crate::lint::LintOptions;
use crate::pack::{Curve, StylePack, atomic_write, num};
use crate::preview_server::{
    FrameworkTarget, export_for_framework, export_image_paths, export_page_with_stills, export_tokens_css,
    exported_layers, project_font_files,
};
use crate::scene::{FillKind, Id, Node, Scene};
use kurbo::Rect;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const MOTION_MANIFEST_SCHEMA_VERSION: &str = "motion-manifest.v1";
/// Same limit image import uses.
const MAX_COPIED_FILE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_STORYBOARD_BYTES: u64 = 32 * 1024 * 1024;
pub const STORYBOARD_SCHEMA_VERSION: &str = "storyboard.v1";

pub const VALID_LANES: [&str; 4] = [
    "direct-component",
    "filming-software",
    "hybrid-lens",
    "end-card",
];

/// Reserved `Scene::proto_vars` key storing the base `StoryboardV1` snapshot for lossless round-trip.
pub const STORYBOARD_META_KEY: &str = "_storyboard";

const BEAT_UID_PREFIX: &str = "sb_beat::";
const ROLE_UID_PREFIX: &str = "sb_role::";
const PART_META: &str = "sb_meta";
const PART_TITLE: &str = "sb_title";
const PART_COPY: &str = "sb_copy";
const PART_VISUAL_NOTE: &str = "sb_visual_note";
const PART_COMPONENT: &str = "sb_component";

fn default_fps() -> u32 {
    30
}

fn default_master_lufs() -> f64 {
    -14.0
}

/// Open component & asset handoff manifest (`motion-manifest.v1.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionManifest {
    pub schema_version: String,
    pub project: String,
    pub tokens_path: String,
    #[serde(default)]
    pub assets: BTreeMap<String, String>,
    #[serde(default)]
    pub components: Vec<MotionManifestComponent>,
}

/// Single component entry in `motion-manifest.v1.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionManifestComponent {
    pub id: String,
    pub tsx_path: String,
    #[serde(default)]
    pub states: Vec<String>,
    #[serde(default)]
    pub motion_recipes: Vec<String>,
    pub focus_bounds: [f64; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rendered_clip: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overlay_alpha: Option<String>,
}

/// Open storyboard exchange format (`storyboard.v1.json`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryboardV1 {
    pub schema_version: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub format: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ratio: String,
    #[serde(default = "default_fps")]
    pub fps: u32,
    #[serde(default = "default_master_lufs")]
    pub master_lufs: f64,
    #[serde(default)]
    pub beats: Vec<StoryboardBeat>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Single beat in `storyboard.v1.json`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoryboardBeat {
    pub id: String,
    #[serde(default)]
    pub kind: String,
    pub title: String,
    #[serde(default)]
    pub duration_sec: f64,
    pub lane: String,
    #[serde(default)]
    pub copy: String,
    #[serde(default)]
    pub visual_note: String,
    #[serde(default)]
    pub spoken_vo: String,
    #[serde(default)]
    pub pull_short: Option<String>,
    #[serde(default)]
    pub component_id: Option<String>,
    #[serde(default)]
    pub states: Vec<String>,
    #[serde(default)]
    pub motion_recipes: Vec<String>,
    #[serde(default)]
    pub focus_bounds: Option<[f64; 4]>,
    #[serde(default)]
    pub asset_path: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl StoryboardV1 {
    /// Validates `schemaVersion == "storyboard.v1"` and every beat's `id` and `lane`.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != STORYBOARD_SCHEMA_VERSION {
            return Err(format!(
                "Invalid storyboard schemaVersion '{}' (expected '{}')",
                self.schema_version, STORYBOARD_SCHEMA_VERSION
            ));
        }
        let mut seen_ids = HashSet::new();
        for (idx, beat) in self.beats.iter().enumerate() {
            let id = beat.id.trim();
            if id.is_empty() {
                return Err(format!("Storyboard beat[{idx}] has empty 'id'"));
            }
            if !seen_ids.insert(id.to_owned()) {
                return Err(format!("Duplicate storyboard beat id '{id}'"));
            }
            if !VALID_LANES.contains(&beat.lane.as_str()) {
                return Err(format!(
                    "Storyboard beat '{}' has invalid lane '{}' (expected one of: {})",
                    beat.id,
                    beat.lane,
                    VALID_LANES.join(", ")
                ));
            }
            if let Some([x, y, w, h]) = beat.focus_bounds {
                for v in [x, y, w, h] {
                    if !v.is_finite() || !(0.0..=1.0).contains(&v) {
                        return Err(format!(
                            "Storyboard beat '{}' has out-of-range focusBounds [{x}, {y}, {w}, {h}] (expected 0.0..=1.0)",
                            beat.id
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// Loads and validates a `storyboard.v1.json` file from disk.
pub fn load_storyboard(path: &Path) -> Result<StoryboardV1, String> {
    let raw = crate::encoding::read_file_bounded(path, MAX_STORYBOARD_BYTES)
        .map_err(|e| format!("Failed to read storyboard: {e}"))?;
    let sb: StoryboardV1 = serde_json::from_slice(&raw)
        .map_err(|e| format!("Failed to parse storyboard {}: {e}", path.display()))?;
    sb.validate()?;
    Ok(sb)
}

/// Validates and atomically writes a `storyboard.v1.json` file to disk.
pub fn save_storyboard(path: &Path, sb: &StoryboardV1) -> Result<(), String> {
    sb.validate()?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(sb).map_err(|e| e.to_string())? + "\n";
    atomic_write(path, json.as_bytes())
        .map_err(|e| format!("Failed to write storyboard {}: {e}", path.display()))
}

/// Sidecar path inside `<root>/.atomic-session/` storing the base storyboard for a motion page.
pub fn storyboard_sidecar_path(root: &Path, page_id: &str) -> PathBuf {
    let slug = semantic_slug(page_id);
    let safe = if slug.is_empty() {
        "storyboard".to_owned()
    } else {
        slug
    };
    root.join(".atomic-session")
        .join(format!("storyboard-{safe}.v1.json"))
}

/// Builds a standalone `motion-manifest.v1` structure from `root`, `scene`, and `pack`.
pub fn build_motion_manifest(root: &Path, scene: &Scene, pack: &StylePack) -> MotionManifest {
    let project = derive_project_name(root, scene, pack);
    let assets = collect_semantic_assets(root, scene);

    // Run <1 ms variant x mode matrix lint when components exist to verify states.
    let matrix = if !scene.components.is_empty() {
        Some(components::lint_component_matrix(
            scene,
            pack,
            &LintOptions::default(),
        ))
    } else {
        None
    };

    let scene_bounds = scene.export_bounds();
    let default_recipe = pack_motion_recipe(pack);

    let mut components_out = Vec::with_capacity(scene.components.len());
    for def in &scene.components {
        let slug_pascal = pascal_component_name(&def.name, &def.id);
        let slug_kebab = semantic_slug(&def.id);
        let tsx_path = format!("exports/{slug_pascal}.tsx");

        let states = extract_component_states(def, matrix.as_ref());
        let motion_recipes = extract_component_motion_recipes(def, scene, &default_recipe);
        let focus_bounds = compute_component_focus_bounds(def, scene, scene_bounds);

        let rendered_clip = {
            let rel = format!("renders/{slug_kebab}.mp4");
            root.join(&rel).is_file().then_some(rel)
        };
        let overlay_alpha = {
            let rel = format!("renders/{slug_kebab}-overlay.mov");
            root.join(&rel).is_file().then_some(rel)
        };

        components_out.push(MotionManifestComponent {
            id: def.id.clone(),
            tsx_path,
            states,
            motion_recipes,
            focus_bounds,
            rendered_clip,
            overlay_alpha,
        });
    }

    MotionManifest {
        schema_version: MOTION_MANIFEST_SCHEMA_VERSION.to_owned(),
        project,
        tokens_path: "style.json".to_owned(),
        assets,
        components: components_out,
    }
}

/// Builds and atomically writes `motion-manifest.v1.json` (and optionally each component's TSX).
pub fn export_motion_manifest(
    root: &Path,
    scene: &Scene,
    pack: &StylePack,
    out_path: &Path,
    write_tsx: bool,
) -> Result<MotionManifest, String> {
    let manifest = build_motion_manifest(root, scene, pack);

    if write_tsx {
        for comp in &manifest.components {
            let tsx = export_for_framework(
                FrameworkTarget::ReactTokens,
                scene,
                pack,
                Some(&comp.id),
            );
            let tsx = tsx.replacen(r#"import "./tokens.css";"#, r#"import "../tokens.css";"#, 1);
            let tsx_abs = root.join(&comp.tsx_path);
            if let Some(parent) = tsx_abs.parent()
                && !parent.as_os_str().is_empty()
            {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            atomic_write(&tsx_abs, tsx.as_bytes())
                .map_err(|e| format!("Failed to write {}: {e}", tsx_abs.display()))?;
        }
    }

    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())? + "\n";
    atomic_write(out_path, json.as_bytes())
        .map_err(|e| format!("Failed to write {}: {e}", out_path.display()))?;

    Ok(manifest)
}

/// Summary report returned by `export_handoff_bundle`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandoffBundleReport {
    pub handoff_dir: String,
    pub files_written: Vec<String>,
    pub frameworks: Vec<String>,
    pub font_count: usize,
    pub component_count: usize,
    /// Layers whose finish left as a picture: name and file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stills: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

fn scene_has_storyboard_beats(scene: &Scene) -> bool {
    scene.proto_vars.contains_key(STORYBOARD_META_KEY)
        || scene.nodes.values().any(|n| {
            n.uid
                .as_deref()
                .is_some_and(|u| u.starts_with(BEAT_UID_PREFIX))
        })
}

/// Exports a unified, zero-lock-in cross-stack handoff bundle to `out_dir` combining
/// design tokens, local fonts, 6-framework code exports, per-component TSX, motion manifest,
/// optional storyboard & user-flow journey, and a plain-text `HANDOFF.md` guide.
pub(crate) fn export_handoff_bundle(
    root: &Path,
    scene: &Scene,
    pack: &StylePack,
    out_dir: &Path,
) -> Result<HandoffBundleReport, String> {
    export_handoff_bundle_with(root, scene, pack, out_dir, crate::still::gpu())
}

/// Project text as one plain Markdown line: no markup, links or line breaks.
fn md_line(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.split_whitespace().collect::<Vec<_>>().join(" ").chars() {
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '`' | '[' | ']' | '\\' => out.extend(['\\', c]),
            _ => out.push(c),
        }
    }
    out
}

fn export_handoff_bundle_with(
    root: &Path,
    scene: &Scene,
    pack: &StylePack,
    out_dir: &Path,
    draw: impl FnMut(&Scene, &StylePack) -> Result<image::RgbaImage, String>,
) -> Result<HandoffBundleReport, String> {
    if out_dir.join("atomic.json").exists() {
        return Err(format!(
            "{} is an Atomic project. Choose another folder, so its style.json and HANDOFF.md stay as they are.",
            out_dir.display()
        ));
    }
    fs::create_dir_all(out_dir)
        .map_err(|e| format!("Failed to create handoff dir {}: {e}", out_dir.display()))?;

    let mut files_written: Vec<String> = Vec::new();
    let project_name = derive_project_name(root, scene, pack);
    // Every file in a subfolder goes through here, so a linked folder can't send it elsewhere.
    let put = |rel: &str, bytes: &[u8]| -> Result<(), String> {
        let dst = out_dir.join(rel);
        crate::encoding::reject_symlink_chain(out_dir, &dst)?;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
        }
        atomic_write(&dst, bytes).map_err(|e| format!("Failed to write {}: {e}", dst.display()))
    };

    // 1. style.json
    let style_json = serde_json::to_string_pretty(pack).map_err(|e| e.to_string())? + "\n";
    let style_path = out_dir.join("style.json");
    atomic_write(&style_path, style_json.as_bytes())
        .map_err(|e| format!("Failed to write {}: {e}", style_path.display()))?;
    files_written.push("style.json".to_owned());

    // 2. tokens.css
    let tokens_css = export_tokens_css(root, pack);
    let tokens_path = out_dir.join("tokens.css");
    atomic_write(&tokens_path, tokens_css.as_bytes())
        .map_err(|e| format!("Failed to write {}: {e}", tokens_path.display()))?;
    files_written.push("tokens.css".to_owned());

    // 3. fonts/
    let fonts = project_font_files(root);
    let font_count = fonts.len();
    if !fonts.is_empty() {
        for (_, filename, src_path) in &fonts {
            let bytes = fs::read(src_path)
                .map_err(|e| format!("Failed to read font {}: {e}", src_path.display()))?;
            let rel = format!("fonts/{filename}");
            put(&rel, &bytes)?;
            files_written.push(rel);
        }
    }

    // 3b. images used by the exported layers
    let images = export_image_paths(scene, pack);
    for rel in &images {
        let rel = rel.clone();
        let src = crate::image_asset::safe_relative_path(root, &rel)?;
        put(&rel, &crate::encoding::read_file_bounded(&src, MAX_COPIED_FILE_BYTES)?)?;
        files_written.push(rel);
    }

    // 3c. pictures of the shader layers
    let mut stills = crate::still::render(scene, pack, &exported_layers(scene, pack), &images, draw);
    for (rel, png) in &stills.files {
        put(rel, png)?;
        files_written.push(rel.clone());
    }
    let page = |target, fonts_from: Option<&Path>, prefix: &str| {
        export_page_with_stills(target, scene, pack, fonts_from, prefix, &stills.by_layer)
    };

    // 4. code/ (all 6 framework exports)
    let code_targets: [(&str, &str, String); 6] = [
        (
            "html_css",
            "code/page.html",
            page(FrameworkTarget::HtmlCss, Some(root), "../fonts"),
        ),
        (
            "react_tailwind",
            "code/Page.tailwind.tsx",
            page(FrameworkTarget::ReactTailwind, None, "./fonts"),
        ),
        (
            "react_tokens",
            "code/Page.tokens.tsx",
            page(FrameworkTarget::ReactTokens, None, "./fonts"),
        ),
        (
            "swiftui",
            "code/Page.swift",
            page(FrameworkTarget::SwiftUI, None, "./fonts"),
        ),
        (
            "svelte",
            "code/Page.svelte",
            page(FrameworkTarget::Svelte, None, "./fonts"),
        ),
        (
            "three-js",
            "code/Scene.three.js",
            export_for_framework(FrameworkTarget::ThreeJs, scene, pack, None),
        ),
    ];
    let mut frameworks = Vec::with_capacity(code_targets.len());
    for (fw_id, rel_path, content) in code_targets {
        // tokens.css and images/ sit one folder above code/.
        let content = if rel_path.ends_with(".tsx") || rel_path.ends_with(".svelte") {
            content
                .replace(r#"import "./tokens.css";"#, r#"import "../tokens.css";"#)
                .replace(r#" from "./"#, r#" from "../"#)
        } else {
            content
        };
        put(rel_path, content.as_bytes())?;
        frameworks.push(fw_id.to_owned());
        files_written.push(rel_path.to_owned());
    }

    // 5. motion-manifest.v1.json + per-component TSX in exports/
    let manifest_path = out_dir.join("motion-manifest.v1.json");
    let manifest = export_motion_manifest(root, scene, pack, &manifest_path, false)?;
    files_written.push("motion-manifest.v1.json".to_owned());
    let component_count = manifest.components.len();
    for comp in &manifest.components {
        let tsx = export_for_framework(FrameworkTarget::ReactTokens, scene, pack, Some(&comp.id));
        let tsx = tsx.replacen(r#"import "./tokens.css";"#, r#"import "../tokens.css";"#, 1);
        put(&comp.tsx_path, tsx.as_bytes())?;
        files_written.push(normalize_rel_path(&comp.tsx_path));
        // Component code draws the root's fill and the text, nothing else.
        if let Some(part) = components::find_component(scene, &comp.id).and_then(|d| d.template.first())
            && crate::still::paints_shader(&part.node)
        {
            stills.warnings.push(format!("{} shows '{}' in its flat fill colour, without its finish.", comp.tsx_path, part.node.label()));
        }
    }

    // 6. storyboard.v1.json (if present on disk or scene has storyboard beats)
    let mut has_storyboard = false;
    let src_sb = root.join("storyboard.v1.json");
    let dst_sb = out_dir.join("storyboard.v1.json");
    if src_sb.is_file() {
        let bytes = crate::encoding::read_file_bounded(&src_sb, MAX_COPIED_FILE_BYTES)?;
        atomic_write(&dst_sb, &bytes)
            .map_err(|e| format!("Failed to write {}: {e}", dst_sb.display()))?;
        files_written.push("storyboard.v1.json".to_owned());
        has_storyboard = true;
    } else if scene_has_storyboard_beats(scene) {
        let sb = export_scene_to_storyboard(scene, None);
        save_storyboard(&dst_sb, &sb)?;
        files_written.push("storyboard.v1.json".to_owned());
        has_storyboard = true;
    }

    // 7. flow.json + journey.html (if <root>/flow.json exists)
    let mut has_flow = false;
    let src_flow = crate::journey::flow_path(root);
    if src_flow.is_file() {
        let bytes = crate::encoding::read_file_bounded(&src_flow, MAX_COPIED_FILE_BYTES)?;
        let dst_flow = out_dir.join("flow.json");
        atomic_write(&dst_flow, &bytes)
            .map_err(|e| format!("Failed to write {}: {e}", dst_flow.display()))?;
        files_written.push("flow.json".to_owned());

        let dst_journey = out_dir.join("journey.html");
        crate::journey::write_journey_html(root, scene, pack, &dst_journey)?;
        files_written.push("journey.html".to_owned());
        has_flow = true;
    }

    // 8. HANDOFF.md
    let mut md = String::new();
    md.push_str(&format!("# {project_name} — Atomic Handoff Bundle\n\n"));
    md.push_str("Plain-file, zero-lock-in handoff folder for web builders, iOS developers, and video editors.\n\n");
    md.push_str("## Contents\n\n");
    md.push_str("- `style.json` — Locked design tokens (palette, typography, layout, motion spring).\n");
    md.push_str("- `tokens.css` — Drop-in `@font-face` rules + `:root` `--kit-*` CSS custom properties and baked `linear(...)` spring.\n");
    if font_count > 0 {
        md.push_str(&format!(
            "- `fonts/` — {font_count} local project font file(s) referenced by `tokens.css` and `motion-manifest.v1.json`.\n"
        ));
    }
    md.push_str("- `code/` — Ready-to-paste page exports across 6 stacks:\n");
    md.push_str("  - `code/page.html` (HTML + CSS)\n");
    md.push_str("  - `code/Page.tailwind.tsx` (React / Next.js + Tailwind)\n");
    md.push_str("  - `code/Page.tokens.tsx` (React / Next.js + `--kit-*` tokens)\n");
    md.push_str("  - `code/Page.swift` (SwiftUI for iOS / macOS)\n");
    md.push_str("  - `code/Page.svelte` (Svelte 5 SFC)\n");
    md.push_str("  - `code/Scene.three.js` (Three.js ES module + GLSL shader bridge)\n");
    md.push_str(&format!(
        "- `motion-manifest.v1.json` — Open component & asset contract ({component_count} component(s), {} asset(s)).\n",
        manifest.assets.len()
    ));
    if component_count > 0 {
        md.push_str("- `exports/` — Per-component typed TSX files referenced by `motion-manifest.v1.json`.\n");
    }
    if has_storyboard {
        md.push_str("- `storyboard.v1.json` — Open beat-by-beat video storyboard contract.\n");
    }
    if has_flow {
        md.push_str("- `flow.json` & `journey.html` — User-flow graph and standalone interactive journey viewer.\n");
    }
    if !stills.listed.is_empty() || !stills.warnings.is_empty() {
        md.push_str("\n## Finishes\n\n");
    }
    if !stills.listed.is_empty() {
        md.push_str("These layers have a finish that code can't draw, so each one is a still picture at 2x. Their children and text are live code on top. A frame carries its picture as `border-image`. For SwiftUI, add the files in `stills/` to the asset catalog at 2x under their file names.\n\n");
        for (layer, file) in &stills.listed {
            md.push_str(&format!("- {}: `{file}`\n", md_line(layer)));
        }
    }
    if !stills.warnings.is_empty() {
        md.push_str("\nNot carried over:\n\n");
        for w in &stills.warnings {
            md.push_str(&format!("- {}\n", md_line(w)));
        }
    }
    md.push_str("\n## Quick Start by Tool\n\n");
    md.push_str("- **Web / Next.js / Svelte**: Import `tokens.css` (keep `fonts/` beside it) and drop in `code/Page.tailwind.tsx`, `code/Page.tokens.tsx`, `code/Page.svelte`, or `exports/*.tsx`.\n");
    md.push_str("- **WebGL / Three.js**: Import `createAtomicShaderMaterial` or `mountAtomicStage` from `code/Scene.three.js` for palette-bound GLSL shaders, 3D lighting, and reduced-motion-safe pointer parallax.\n");
    md.push_str("- **iOS / macOS (SwiftUI)**: Drop `code/Page.swift` into your Xcode target and bundle `fonts/` if using custom typefaces.\n");
    md.push_str("- **Video Editors (Slate, Remotion, After Effects, Premiere, DaVinci)**: Point your pipeline at `motion-manifest.v1.json` (and `storyboard.v1.json` when present) for semantic assets, states, focus bounds, and motion recipes.\n");

    let md_path = out_dir.join("HANDOFF.md");
    atomic_write(&md_path, md.as_bytes())
        .map_err(|e| format!("Failed to write {}: {e}", md_path.display()))?;
    files_written.push("HANDOFF.md".to_owned());

    Ok(HandoffBundleReport {
        handoff_dir: out_dir.display().to_string(),
        files_written,
        frameworks,
        font_count,
        component_count,
        stills: stills.listed,
        warnings: stills.warnings,
    })
}

/// Imports a `StoryboardV1` into an Atomic `Scene` arranged as a horizontal strip of beat frames.
///
/// Each beat becomes one top-level frame (`frame: true`) with structured child text nodes
/// (`sb_meta`, `sb_title`, `sb_copy`, `sb_visual_note`, and optional `sb_component`) so reordering
/// frames horizontally on the canvas reorders beats and editing text updates beat copy/title.
pub fn import_storyboard_to_scene(sb: &StoryboardV1, pack: &StylePack) -> Scene {
    let mut scene = Scene::default();
    if let Ok(val) = serde_json::to_value(sb) {
        scene.proto_vars.insert(STORYBOARD_META_KEY.to_owned(), val);
    }

    let (frame_w, frame_h) = match sb.ratio.trim().to_ascii_lowercase().as_str() {
        "vertical" | "9:16" | "short" => (540.0, 960.0),
        "square" | "1:1" => (720.0, 720.0),
        _ => (960.0, 540.0),
    };
    let gap_x = 120.0;
    let start_x = 80.0;
    let start_y = 80.0;
    let pad_x = 40.0;

    for (idx, beat) in sb.beats.iter().enumerate() {
        let fx = start_x + (idx as f64) * (frame_w + gap_x);
        let fy = start_y;

        let mut frame = Node::new("Frame", fx, fy);
        frame.frame = true;
        frame.uid = Some(format!("{BEAT_UID_PREFIX}{}", beat.id));
        frame.name = format!("Beat {:02} · {}", idx + 1, beat.id);
        frame.frame_title = Some(beat.title.clone());
        frame.d = format!("M0 0H{frame_w}V{frame_h}H0Z");
        frame.fill = "bg".to_owned();
        frame.clip_content = true;

        let frame_id = scene.nodes.insert(frame);
        scene.order.push(frame_id);

        // 1. Metadata strip (lane · duration · kind)
        let meta_line = if beat.kind.trim().is_empty() {
            format!("{} · {:.1}s", beat.lane, beat.duration_sec)
        } else {
            format!("{} · {:.1}s · {}", beat.lane, beat.duration_sec, beat.kind)
        };
        insert_beat_text(
            &mut scene,
            pack,
            frame_id,
            &beat.id,
            PART_META,
            "Beat Meta",
            &meta_line,
            "caption",
            "accent",
            fx + pad_x,
            fy + 32.0,
        );

        // 2. Beat title
        insert_beat_text(
            &mut scene,
            pack,
            frame_id,
            &beat.id,
            PART_TITLE,
            "Beat Title",
            &beat.title,
            "headline",
            "ink",
            fx + pad_x,
            fy + 74.0,
        );

        // 3. On-screen copy
        if !beat.copy.trim().is_empty() {
            insert_beat_text(
                &mut scene,
                pack,
                frame_id,
                &beat.id,
                PART_COPY,
                "Beat Copy",
                &beat.copy,
                "lower_third",
                "ink",
                fx + pad_x,
                fy + 160.0,
            );
        }

        // 4. Visual note
        if !beat.visual_note.trim().is_empty() {
            insert_beat_text(
                &mut scene,
                pack,
                frame_id,
                &beat.id,
                PART_VISUAL_NOTE,
                "Visual Note",
                &beat.visual_note,
                "body",
                "muted",
                fx + pad_x,
                fy + 256.0,
            );
        }

        // 5. Optional component + states footer
        if beat.component_id.is_some() || !beat.states.is_empty() {
            let cid = beat.component_id.as_deref().unwrap_or("component");
            let badge = if beat.states.is_empty() {
                cid.to_owned()
            } else {
                format!("{cid} [{}]", beat.states.join(" -> "))
            };
            insert_beat_text(
                &mut scene,
                pack,
                frame_id,
                &beat.id,
                PART_COMPONENT,
                "Component Binding",
                &badge,
                "mono",
                "accent",
                fx + pad_x,
                fy + frame_h - 68.0,
            );
        }
    }

    scene
}

/// Exports a `kind: "motion"` storyboard `Scene` back to `StoryboardV1`.
///
/// Beat frames are sorted left-to-right by their canvas X coordinate (`bounds().x0`, tie-breaking
/// on `y0`). Canvas edits to frame order, title, copy, and visualNote are reflected in the
/// output while `spokenVo`, `pullShort`, `masterLufs`, `motionRecipes`, `focusBounds`,
/// `assetPath`, and unknown `extra` fields are preserved non-destructively from `base` (or the
/// scene's embedded `_storyboard` metadata when `base` is `None`).
pub fn export_scene_to_storyboard(scene: &Scene, base: Option<&StoryboardV1>) -> StoryboardV1 {
    let embedded_base: Option<StoryboardV1> = scene
        .proto_vars
        .get(STORYBOARD_META_KEY)
        .and_then(|v| serde_json::from_value(v.clone()).ok());
    let effective_base = base.or(embedded_base.as_ref());

    let mut base_beats: HashMap<&str, &StoryboardBeat> = HashMap::new();
    if let Some(b) = effective_base {
        for beat in &b.beats {
            base_beats.insert(beat.id.as_str(), beat);
        }
    }

    // Collect top-level frames and sort left-to-right on canvas.
    let mut frames: Vec<(Id, &Node, Rect)> = scene
        .order
        .iter()
        .filter_map(|&id| {
            let n = scene.nodes.get(id)?;
            if n.is_frame() && n.parent.is_none() {
                Some((id, n, n.bounds()))
            } else {
                None
            }
        })
        .collect();

    frames.sort_by(|(_, _, a), (_, _, b)| {
        a.x0.total_cmp(&b.x0).then_with(|| a.y0.total_cmp(&b.y0))
    });

    // Index direct child text nodes per frame.
    let mut children_by_frame: HashMap<Id, Vec<&Node>> = HashMap::new();
    for &id in &scene.order {
        if let Some(n) = scene.nodes.get(id)
            && let Some(parent) = n.parent
        {
            children_by_frame.entry(parent).or_default().push(n);
        }
    }

    let mut used_ids = HashSet::new();
    let mut beats_out = Vec::with_capacity(frames.len());

    for (idx, (frame_id, frame_node, _)) in frames.into_iter().enumerate() {
        let mut beat_id = extract_beat_id(frame_node, &base_beats, idx);
        if !used_ids.insert(beat_id.clone()) {
            let mut n = 2usize;
            while !used_ids.insert(format!("{beat_id}-{n}")) {
                n += 1;
            }
            beat_id = format!("{beat_id}-{n}");
        }

        let kids = children_by_frame
            .get(&frame_id)
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let mut canvas_title: Option<String> = None;
        let mut canvas_copy: Option<String> = None;
        let mut canvas_visual_note: Option<String> = None;
        let mut canvas_meta: Option<String> = None;
        let mut fallback_texts: Vec<String> = Vec::new();

        for child in kids {
            let Some(text) = &child.text else {
                continue;
            };
            let content = text.content.trim().to_owned();
            if content.is_empty() {
                continue;
            }
            match extract_role_tag(child) {
                Some(PART_TITLE) => canvas_title = Some(content),
                Some(PART_COPY) => canvas_copy = Some(content),
                Some(PART_VISUAL_NOTE) => canvas_visual_note = Some(content),
                Some(PART_META) => canvas_meta = Some(content),
                Some(PART_COMPONENT) => {}
                _ => fallback_texts.push(content),
            }
        }

        let frame_title = frame_node
            .frame_title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());

        if let Some(orig) = base_beats.get(beat_id.as_str()) {
            let mut beat = (*orig).clone();

            // Update title if edited either on frame_title or on the sb_title text node.
            if let Some(ft) = frame_title
                && ft != orig.title
            {
                beat.title = ft.to_owned();
            } else if let Some(ct) = canvas_title
                && ct != orig.title
            {
                beat.title = ct;
            }

            if let Some(copy) = canvas_copy {
                beat.copy = copy;
            }
            if let Some(vn) = canvas_visual_note {
                beat.visual_note = vn;
            }
            if let Some(meta_text) = canvas_meta.as_deref() {
                apply_meta_edits(meta_text, &mut beat);
            }
            beats_out.push(beat);
        } else {
            let title = frame_title
                .map(str::to_owned)
                .or(canvas_title)
                .unwrap_or_else(|| frame_node.label().to_owned());
            let copy = canvas_copy
                .or_else(|| fallback_texts.first().cloned())
                .unwrap_or_default();
            let visual_note = canvas_visual_note
                .or_else(|| fallback_texts.get(1).cloned())
                .unwrap_or_default();
            let mut beat = StoryboardBeat {
                id: beat_id,
                kind: "beat".to_owned(),
                title,
                duration_sec: 4.0,
                lane: "direct-component".to_owned(),
                copy,
                visual_note,
                spoken_vo: String::new(),
                pull_short: None,
                component_id: frame_node
                    .instance
                    .as_ref()
                    .map(|i| i.component_id.clone()),
                states: Vec::new(),
                motion_recipes: Vec::new(),
                focus_bounds: None,
                asset_path: None,
                extra: BTreeMap::new(),
            };
            if let Some(meta_text) = canvas_meta.as_deref() {
                apply_meta_edits(meta_text, &mut beat);
            }
            beats_out.push(beat);
        }
    }

    match effective_base {
        Some(b) => StoryboardV1 {
            schema_version: STORYBOARD_SCHEMA_VERSION.to_owned(),
            title: b.title.clone(),
            format: b.format.clone(),
            ratio: b.ratio.clone(),
            fps: b.fps,
            master_lufs: b.master_lufs,
            beats: beats_out,
            extra: b.extra.clone(),
        },
        None => StoryboardV1 {
            schema_version: STORYBOARD_SCHEMA_VERSION.to_owned(),
            title: "Atomic Storyboard".to_owned(),
            format: "launch-video".to_owned(),
            ratio: "wide".to_owned(),
            fps: default_fps(),
            master_lufs: default_master_lufs(),
            beats: beats_out,
            extra: BTreeMap::new(),
        },
    }
}

// ---------------------------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------------------------

fn derive_project_name(root: &Path, scene: &Scene, pack: &StylePack) -> String {
    if !pack.name.trim().is_empty() {
        return pack.name.trim().to_owned();
    }
    if let Some(name) = root.file_name().and_then(|s| s.to_str()) {
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            return trimmed.to_owned();
        }
    }
    if !scene.project_id.trim().is_empty() {
        return scene.project_id.clone();
    }
    "Atomic Project".to_owned()
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn semantic_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    out.trim_matches('-').to_owned()
}

fn pascal_component_name(name: &str, id: &str) -> String {
    let src = if !name.trim().is_empty() { name } else { id };
    let mut out = String::new();
    for part in src.split(|c: char| !c.is_ascii_alphanumeric()) {
        if part.is_empty() {
            continue;
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.push_str(chars.as_str());
        }
    }
    if out.is_empty() {
        "Component".to_owned()
    } else if out.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        format!("C{out}")
    } else {
        out
    }
}

fn normalize_rel_path(raw: &str) -> String {
    raw.replace('\\', "/").trim_start_matches("./").to_owned()
}

fn insert_unique_asset(
    map: &mut BTreeMap<String, String>,
    seen_paths: &mut HashSet<String>,
    preferred_key: &str,
    fallback_prefix: &str,
    rel_path: String,
) {
    let norm = normalize_rel_path(&rel_path);
    if norm.is_empty() || !seen_paths.insert(norm.clone()) {
        return;
    }
    let slug = semantic_slug(preferred_key);
    let base_key = if slug.is_empty() || is_sha256_hex(&slug) {
        format!("{fallback_prefix}-{}", map.len() + 1)
    } else {
        slug
    };
    let mut key = base_key.clone();
    let mut suffix = 2usize;
    while map.contains_key(&key) {
        key = format!("{base_key}-{suffix}");
        suffix += 1;
    }
    map.insert(key, norm);
}

fn readable_stem_from_path(rel: &str) -> Option<String> {
    let stem = Path::new(rel).file_stem()?.to_str()?;
    let trimmed = stem.trim();
    if trimmed.is_empty() || is_sha256_hex(trimmed) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn collect_semantic_assets(root: &Path, scene: &Scene) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let mut seen_paths = HashSet::new();

    // 1. Media references (content-addressed SHA-256 files -> use human title!)
    for (idx, mref) in scene.media_refs.iter().enumerate() {
        let rel = format!("references/{}", mref.file);
        let key = if !mref.title.trim().is_empty() && !is_sha256_hex(mref.title.trim()) {
            mref.title.clone()
        } else {
            format!("reference-{}", idx + 1)
        };
        insert_unique_asset(&mut map, &mut seen_paths, &key, "reference", rel);
    }

    // 2. Scene node images & image fills
    for &id in &scene.order {
        let Some(node) = scene.nodes.get(id) else {
            continue;
        };
        if let Some(rel) = node.image.as_deref() {
            let key = readable_stem_from_path(rel).unwrap_or_else(|| {
                let label = node.label().trim();
                if !label.is_empty()
                    && !matches!(label, "Image" | "Rectangle" | "Frame")
                    && !is_sha256_hex(label)
                {
                    label.to_owned()
                } else {
                    String::new()
                }
            });
            insert_unique_asset(&mut map, &mut seen_paths, &key, "asset", rel.to_owned());
        }
        for fill in &node.fills {
            if let FillKind::Image { asset } = &fill.kind {
                let key = readable_stem_from_path(asset).unwrap_or_else(|| {
                    let label = node.label().trim();
                    if !label.is_empty()
                        && !matches!(label, "Image" | "Rectangle" | "Frame")
                        && !is_sha256_hex(label)
                    {
                        label.to_owned()
                    } else {
                        String::new()
                    }
                });
                insert_unique_asset(&mut map, &mut seen_paths, &key, "asset", asset.clone());
            }
        }
    }

    // 3. Project assets/ directory on disk (e.g. assets/marks/final/mark-dark.svg)
    let assets_dir = root.join("assets");
    if assets_dir.is_dir() {
        collect_disk_assets(root, &assets_dir, 0, &mut map, &mut seen_paths);
    }

    // 4. Project fonts/ directory on disk (e.g. fonts/Custom.ttf)
    for (_, filename, _) in project_font_files(root) {
        let rel = format!("fonts/{filename}");
        let stem = Path::new(&filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(&filename);
        let key = format!("font-{stem}");
        insert_unique_asset(&mut map, &mut seen_paths, &key, "font", rel);
    }

    map
}

fn collect_disk_assets(
    root: &Path,
    dir: &Path,
    depth: usize,
    map: &mut BTreeMap<String, String>,
    seen_paths: &mut HashSet<String>,
) {
    if depth > 4 {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_disk_assets(root, &path, depth + 1, map, seen_paths);
        } else if meta.is_file() {
            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if matches!(
                ext.as_str(),
                "svg" | "png" | "jpg" | "jpeg" | "webp" | "mp4" | "mov" | "webm"
            ) && let Ok(rel) = path.strip_prefix(root)
            {
                let rel_str = normalize_rel_path(&rel.to_string_lossy());
                let key = readable_stem_from_path(&rel_str).unwrap_or_default();
                insert_unique_asset(map, seen_paths, &key, "asset", rel_str);
            }
        }
    }
}

fn push_unique_str(out: &mut Vec<String>, s: &str) {
    let trimmed = s.trim();
    if !trimmed.is_empty() && !out.iter().any(|existing| existing == trimmed) {
        out.push(trimmed.to_owned());
    }
}

fn extract_component_states(
    def: &ComponentDef,
    matrix: Option<&components::MatrixReport>,
) -> Vec<String> {
    let mut states = Vec::new();

    // Prefer explicit state/variant enum props first.
    for prop in &def.props {
        if let PropKind::Enum { options } = &prop.kind {
            for opt in options {
                push_unique_str(&mut states, opt);
            }
        }
    }

    // Variant rules (e.g. when: { state: "active" })
    for rule in &def.variants {
        for val in rule.when.values() {
            if let PropValue::Text(s) = val {
                push_unique_str(&mut states, s);
            }
        }
    }

    // Motion transitions on the component
    for tr in &def.transitions {
        if !tr.from_state.is_empty() {
            push_unique_str(&mut states, &tr.from_state);
        }
        if !tr.to_state.is_empty() {
            push_unique_str(&mut states, &tr.to_state);
        }
        if let Some(st) = tr.set_instance_state.as_deref() {
            push_unique_str(&mut states, st);
        }
    }

    // Cross-check verified combinations from lint_component_matrix.
    if let Some(report) = matrix {
        for cell in &report.cells {
            if cell.component_id != def.id {
                continue;
            }
            for (k, v) in &cell.props {
                match v {
                    PropValue::Text(s) => push_unique_str(&mut states, s),
                    PropValue::Bool(true) if states.is_empty() => push_unique_str(&mut states, k),
                    _ => {}
                }
            }
        }
    }

    if states.is_empty() {
        states.push("default".to_owned());
    }
    states
}

fn pack_motion_recipe(pack: &StylePack) -> String {
    match pack.motion.curve {
        Curve::Spring => {
            let k = num(&pack.motion.spring_stiffness).round() as i64;
            let d = num(&pack.motion.spring_damping).round() as i64;
            format!("spring({k}, {d}, 1)")
        }
        other => other.as_str().to_owned(),
    }
}

fn extract_component_motion_recipes(
    def: &ComponentDef,
    scene: &Scene,
    default_recipe: &str,
) -> Vec<String> {
    let mut recipes = Vec::new();
    let mut push_unique = |s: &str| {
        let trimmed = s.trim();
        if !trimmed.is_empty() && !recipes.iter().any(|r: &String| r == trimmed) {
            recipes.push(trimmed.to_owned());
        }
    };

    for tr in &def.transitions {
        if !tr.spring_token.trim().is_empty() {
            push_unique(&tr.spring_token);
        }
    }

    for node in scene.nodes.values() {
        if node
            .instance
            .as_ref()
            .is_some_and(|inst| inst.component_id == def.id)
        {
            for tr in &node.motion {
                if !tr.spring_token.trim().is_empty() {
                    push_unique(&tr.spring_token);
                }
            }
        }
    }

    if recipes.is_empty() && !default_recipe.is_empty() {
        recipes.push(default_recipe.to_owned());
    }
    recipes
}

fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

fn normalize_rect_in_container(item: Rect, container: Rect) -> [f64; 4] {
    let cw = container.width();
    let ch = container.height();
    if !cw.is_finite() || !ch.is_finite() || cw <= 1e-6 || ch <= 1e-6 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    let x = ((item.x0 - container.x0) / cw).clamp(0.0, 1.0);
    let y = ((item.y0 - container.y0) / ch).clamp(0.0, 1.0);
    let w = (item.width() / cw).clamp(0.0, 1.0 - x);
    let h = (item.height() / ch).clamp(0.0, 1.0 - y);
    if w <= 1e-6 || h <= 1e-6 {
        return [0.0, 0.0, 1.0, 1.0];
    }
    [round4(x), round4(y), round4(w), round4(h)]
}

fn compute_component_focus_bounds(
    def: &ComponentDef,
    scene: &Scene,
    scene_bounds: Rect,
) -> [f64; 4] {
    // Prefer a placed instance of this component in the scene.
    for &id in &scene.order {
        let Some(node) = scene.nodes.get(id) else {
            continue;
        };
        if node
            .instance
            .as_ref()
            .is_some_and(|inst| inst.component_id == def.id)
        {
            let container = node
                .parent
                .and_then(|pid| scene.nodes.get(pid))
                .map(Node::bounds)
                .filter(|r| r.width() > 1e-6 && r.height() > 1e-6)
                .unwrap_or(scene_bounds);
            return normalize_rect_in_container(node.bounds(), container);
        }
    }

    // Fallback: root template part bounds against scene bounds.
    if let Some(root_part) = def.template.first() {
        let b = root_part.node.bounds();
        if b.width() > 1e-6 && b.height() > 1e-6 && scene_bounds.width() > 1e-6 {
            return normalize_rect_in_container(b, scene_bounds);
        }
    }

    [0.0, 0.0, 1.0, 1.0]
}

fn sanitize_text_content(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .map(|ch| {
            if ch.is_control() && ch != '\n' && ch != '\r' {
                ' '
            } else {
                ch
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() <= MAX_CONTENT_BYTES {
        return Some(trimmed.to_owned());
    }
    let mut end = MAX_CONTENT_BYTES;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    let truncated = trimmed[..end].trim();
    if truncated.is_empty() {
        None
    } else {
        Some(truncated.to_owned())
    }
}

#[allow(clippy::too_many_arguments)]
fn insert_beat_text(
    scene: &mut Scene,
    pack: &StylePack,
    parent: Id,
    beat_id: &str,
    role_tag: &str,
    name: &str,
    raw_content: &str,
    role: &str,
    fill: &str,
    x: f64,
    y: f64,
) {
    let Some(content) = sanitize_text_content(raw_content) else {
        return;
    };
    let text = Text {
        content,
        role: role.to_owned(),
        family: None,
        overrides: None,
    };
    let mut node = Node::new("Text", x, y);
    node.uid = Some(format!("{ROLE_UID_PREFIX}{role_tag}::{beat_id}"));
    node.name = name.to_owned();
    node.parent = Some(parent);
    node.fill = fill.to_owned();
    if let Ok((d, tb)) = text.outline_with_box(pack) {
        node.d = d;
        node.text_box = Some(tb);
    }
    node.text = Some(text);
    let id = scene.nodes.insert(node);
    scene.order.push(id);
}

fn extract_role_tag(node: &Node) -> Option<&str> {
    if let Some(uid) = node.uid.as_deref()
        && let Some(rest) = uid.strip_prefix(ROLE_UID_PREFIX)
        && let Some((tag, _)) = rest.split_once("::")
    {
        return Some(tag);
    }
    match node.name.as_str() {
        "Beat Title" => Some(PART_TITLE),
        "Beat Copy" => Some(PART_COPY),
        "Visual Note" => Some(PART_VISUAL_NOTE),
        "Beat Meta" => Some(PART_META),
        "Component Binding" => Some(PART_COMPONENT),
        _ => None,
    }
}

fn extract_beat_id(
    frame_node: &Node,
    base_beats: &HashMap<&str, &StoryboardBeat>,
    idx: usize,
) -> String {
    if let Some(uid) = frame_node.uid.as_deref()
        && let Some(id) = uid.strip_prefix(BEAT_UID_PREFIX)
        && !id.trim().is_empty()
    {
        return id.trim().to_owned();
    }
    if let Some((_, suffix)) = frame_node.name.split_once(" · ") {
        let candidate = suffix.trim();
        if base_beats.contains_key(candidate) {
            return candidate.to_owned();
        }
    }
    let slug = semantic_slug(frame_node.label());
    if slug.is_empty() {
        format!("beat-{:02}", idx + 1)
    } else {
        format!("beat-{:02}-{slug}", idx + 1)
    }
}

fn apply_meta_edits(meta_text: &str, beat: &mut StoryboardBeat) {
    for part in meta_text.split('·').map(str::trim) {
        if VALID_LANES.contains(&part) {
            beat.lane = part.to_owned();
        } else if let Some(sec_str) = part.strip_suffix('s')
            && let Ok(sec) = sec_str.trim().parse::<f64>()
            && sec.is_finite()
            && sec > 0.0
        {
            beat.duration_sec = sec;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::{PropDef, VariantRule};
    use crate::pack;
    use crate::references::Reference;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn tmp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "atomic-motion-handoff-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    fn sample_7_beat_storyboard_json() -> &'static str {
        r#"{
  "schemaVersion": "storyboard.v1",
  "title": "Atomic Launch · Adapting Figma to an Agentic System",
  "format": "launch-video",
  "ratio": "wide",
  "fps": 30,
  "masterLufs": -14.0,
  "customMeta": "roundtrip-preserved",
  "beats": [
    {
      "id": "beat-01-hook-figma-bypass",
      "kind": "hook",
      "title": "Hook · Locked Layer Silently Bypassed",
      "durationSec": 3.5,
      "lane": "filming-software",
      "copy": "Locked in Figma. Silently overwritten.",
      "visualNote": "Real Figma DesignBench Cat 11 capture filmed through a 37mm macro lens.",
      "spokenVo": "Watch what happens when an agent hits a locked Figma layer.",
      "pullShort": "Short 1",
      "componentId": null,
      "states": [],
      "motionRecipes": ["slow-push-in"],
      "focusBounds": [0.16, 0.28, 0.62, 0.36],
      "assetPath": null
    },
    {
      "id": "beat-02-benchmark-external",
      "kind": "premise",
      "title": "Act 1 · Figma & Paper on DesignBench v2.0",
      "durationSec": 5.5,
      "lane": "filming-software",
      "copy": "Real tasks. Real tools. Honest receipts.",
      "visualNote": "Filmed real captures of Figma and Paper side-by-side.",
      "spokenVo": "We ran the exact same benchmark across Figma and Paper.",
      "pullShort": "Short 1",
      "componentId": null,
      "states": [],
      "motionRecipes": ["whip-pan-between-scenes"],
      "focusBounds": [0.10, 0.14, 0.80, 0.72],
      "assetPath": null
    },
    {
      "id": "beat-03-atomic-taste-pins",
      "kind": "proof",
      "title": "Proof 1 · Human Taste Pins & Branch Proposals",
      "durationSec": 6.5,
      "lane": "direct-component",
      "copy": "Touch a layer. Agents branch instead of clobbering.",
      "visualNote": "Animated directly from Atomic TSX component.",
      "spokenVo": "Touch a layer in Atomic and agents branch instead of clobbering.",
      "pullShort": "Short 2",
      "componentId": "cmp_taste_pin_guard",
      "states": ["idle", "human_pinned", "agent_blocked", "branch_proposed"],
      "motionRecipes": ["sheet-rises-bottom", "cut-on-downbeat-hitstop"],
      "focusBounds": [0.14, 0.18, 0.72, 0.64],
      "assetPath": null
    },
    {
      "id": "beat-04-atomic-lint-and-decision",
      "kind": "proof",
      "title": "Act 2 · <1ms Rust Lint + 150ms Decision 2 Gate",
      "durationSec": 7.5,
      "lane": "hybrid-lens",
      "copy": "0 lint errors. Still caught in 150 ms.",
      "visualNote": "Living animated Atomic component filmed through a shallow-DOF lens.",
      "spokenVo": "Zero lint errors, still caught in one hundred fifty milliseconds.",
      "pullShort": "Short 2",
      "componentId": "cmp_decision_gate_ablation",
      "states": ["lint_zero_trap", "decision_flagged", "bounded_polish_win", "cost_receipt"],
      "motionRecipes": ["sheet-rises-bottom", "slow-push-in"],
      "focusBounds": [0.12, 0.20, 0.76, 0.60],
      "assetPath": null
    },
    {
      "id": "beat-05-atomic-plain-files-prores",
      "kind": "proof",
      "title": "Proof 3 · Plain Files, TSX & Straight-Alpha ProRes",
      "durationSec": 5.5,
      "lane": "direct-component",
      "copy": "Plain folder. Native app. Typed TSX & ProRes 4444.",
      "visualNote": "Direct animated component showing Atomic project folder tree.",
      "spokenVo": "Plain folder, native app, typed TSX and straight alpha ProRes.",
      "pullShort": "Short 3",
      "componentId": "cmp_atomic_export_fan",
      "states": ["folder_tree", "tsx_export", "prores_alpha"],
      "motionRecipes": ["sheet-rises-bottom"],
      "focusBounds": [0.15, 0.18, 0.70, 0.64],
      "assetPath": null
    },
    {
      "id": "beat-06-ablation-receipts",
      "kind": "proof",
      "title": "Receipts · 904x Cheaper Gate & Goodhart Lesson",
      "durationSec": 5.0,
      "lane": "direct-component",
      "copy": "Put decision models in front — never in a retry loop.",
      "visualNote": "Clean animated DesignBench v2.1 scorecard.",
      "spokenVo": "Nine hundred four times cheaper when placed in front.",
      "pullShort": "Short 3",
      "componentId": "cmp_ablation_scorecard",
      "states": ["layer1_delta", "goodhart_trap", "architectural_rule"],
      "motionRecipes": ["cut-on-downbeat-hitstop"],
      "focusBounds": [0.12, 0.22, 0.76, 0.56],
      "assetPath": null
    },
    {
      "id": "beat-07-close-atomic",
      "kind": "close",
      "title": "Close · Atomic Lockup",
      "durationSec": 2.8,
      "lane": "end-card",
      "copy": "Atomic",
      "visualNote": "Clean explicit end-card hold with finalized Atomic mark.",
      "spokenVo": "",
      "pullShort": null,
      "componentId": "cmp_atomic_end_card",
      "states": ["lockup"],
      "motionRecipes": [],
      "focusBounds": [0.25, 0.30, 0.50, 0.40],
      "assetPath": "renders/end-card.mov"
    }
  ]
}"#
    }

    #[test]
    fn storyboard_roundtrip_reorder_preserves_metadata() {
        let pack = pack::studio_slate();
        let sb: StoryboardV1 =
            serde_json::from_str(sample_7_beat_storyboard_json()).expect("valid storyboard.v1");
        sb.validate().expect("storyboard passes validation");
        assert_eq!(sb.beats.len(), 7);

        // Verify all 4 lanes are represented.
        let lanes: HashSet<&str> = sb.beats.iter().map(|b| b.lane.as_str()).collect();
        for lane in VALID_LANES {
            assert!(lanes.contains(lane), "missing lane {lane}");
        }

        // Import into a valid Scene.
        let mut scene = import_storyboard_to_scene(&sb, &pack);
        scene.validate().expect("imported storyboard scene is valid");

        // Swap X positions of beat 2 (index 1) and beat 3 (index 2).
        let beat2_id = scene
            .order
            .iter()
            .copied()
            .find(|&id| {
                scene.nodes[id].uid.as_deref() == Some("sb_beat::beat-02-benchmark-external")
            })
            .expect("beat 2 frame");
        let beat3_id = scene
            .order
            .iter()
            .copied()
            .find(|&id| {
                scene.nodes[id].uid.as_deref() == Some("sb_beat::beat-03-atomic-taste-pins")
            })
            .expect("beat 3 frame");

        let x2 = scene.nodes[beat2_id].x;
        let x3 = scene.nodes[beat3_id].x;
        scene.nodes[beat2_id].x = x3;
        scene.nodes[beat3_id].x = x2;

        // Also edit copy text inside beat 3.
        let beat3_copy_id = scene
            .order
            .iter()
            .copied()
            .find(|&id| {
                scene.nodes[id].parent == Some(beat3_id)
                    && extract_role_tag(&scene.nodes[id]) == Some(PART_COPY)
            })
            .expect("beat 3 copy node");
        if let Some(t) = &mut scene.nodes[beat3_copy_id].text {
            t.content = "Pin a layer. Agents branch cleanly.".to_owned();
        }

        // Export back to StoryboardV1.
        let exported = export_scene_to_storyboard(&scene, Some(&sb));
        exported.validate().expect("exported storyboard is valid");
        assert_eq!(exported.beats.len(), 7);
        assert_eq!(exported.master_lufs, -14.0);
        assert_eq!(
            exported.extra.get("customMeta").and_then(Value::as_str),
            Some("roundtrip-preserved")
        );

        // Verify reordered beat IDs.
        assert_eq!(exported.beats[0].id, "beat-01-hook-figma-bypass");
        assert_eq!(exported.beats[1].id, "beat-03-atomic-taste-pins");
        assert_eq!(exported.beats[2].id, "beat-02-benchmark-external");

        // Verify edited copy AND preserved spokenVo / pullShort / motionRecipes / focusBounds.
        assert_eq!(
            exported.beats[1].copy,
            "Pin a layer. Agents branch cleanly."
        );
        assert_eq!(
            exported.beats[1].spoken_vo,
            "Touch a layer in Atomic and agents branch instead of clobbering."
        );
        assert_eq!(exported.beats[1].pull_short.as_deref(), Some("Short 2"));
        assert_eq!(
            exported.beats[1].component_id.as_deref(),
            Some("cmp_taste_pin_guard")
        );
        assert_eq!(
            exported.beats[1].motion_recipes,
            vec!["sheet-rises-bottom", "cut-on-downbeat-hitstop"]
        );
        assert_eq!(exported.beats[1].focus_bounds, Some([0.14, 0.18, 0.72, 0.64]));
        assert_eq!(
            exported.beats[6].asset_path.as_deref(),
            Some("renders/end-card.mov")
        );
    }

    #[test]
    fn storyboard_validation_rejects_bad_schema_and_lane() {
        let mut sb: StoryboardV1 =
            serde_json::from_str(sample_7_beat_storyboard_json()).unwrap();
        sb.schema_version = "storyboard.v99".into();
        assert!(sb.validate().is_err());

        sb.schema_version = STORYBOARD_SCHEMA_VERSION.into();
        sb.beats[0].lane = "static-slideshow".into();
        let err = sb.validate().unwrap_err();
        assert!(err.contains("invalid lane"), "{err}");
    }

    #[test]
    fn motion_manifest_builds_and_exports_clean_assets_and_tsx() {
        let dir = tmp_dir("manifest");
        let pack = pack::studio_slate();

        // Create a readable brand mark under assets/marks/final/mark-dark.svg.
        let mark_dir = dir.join("assets").join("marks").join("final");
        fs::create_dir_all(&mark_dir).unwrap();
        fs::write(mark_dir.join("mark-dark.svg"), "<svg/>").unwrap();

        let mut scene = Scene::default();

        // Add a SHA-256 media reference with a human title (must NEVER emit SHA-256 as key).
        let fake_sha = "a".repeat(64);
        scene.media_refs.push(Reference {
            file: format!("{fake_sha}.png"),
            title: "Figma Bypass Capture".into(),
            ..Default::default()
        });

        // Root stage frame (1000 x 500 at 0,0)
        let mut stage = Node::new("Frame", 0.0, 0.0);
        stage.d = "M0 0H1000V500H0Z".into();
        stage.frame_title = Some("Motion Stage".into());
        let stage_id = scene.nodes.insert(stage);
        scene.order.push(stage_id);

        // Create a component with states and a placed instance inside the stage.
        let mut comp_root = Node::new("Frame", 100.0, 100.0);
        comp_root.d = "M0 0H400V200H0Z".into();
        comp_root.frame_title = Some("Taste Pin Guard".into());
        comp_root.fill = "surface".into();
        let comp_root_id = scene.nodes.insert(comp_root);
        scene.order.push(comp_root_id);

        let (def_id, _) =
            components::create_from_frame(&mut scene, comp_root_id, Some("Taste Pin Guard"), &pack)
                .expect("define component");
        if let Some(def) = scene.components.iter_mut().find(|c| c.id == def_id) {
            def.props.push(PropDef {
                name: "state".into(),
                kind: PropKind::Enum {
                    options: vec!["idle".into(), "human_pinned".into(), "branch_proposed".into()],
                },
                default: PropValue::Text("idle".into()),
                bind: None,
            });
            def.variants.push(VariantRule {
                when: BTreeMap::from([("state".into(), PropValue::Text("human_pinned".into()))]),
                patches: BTreeMap::new(),
            });
        }
        // Attach instance to stage so focusBounds normalizes against stage (1000x500).
        scene.nodes[comp_root_id].parent = Some(stage_id);

        let out_path = dir.join("motion-manifest.v1.json");
        let manifest =
            export_motion_manifest(&dir, &scene, &pack, &out_path, true).expect("export manifest");

        assert_eq!(manifest.schema_version, "motion-manifest.v1");
        assert_eq!(manifest.tokens_path, "style.json");
        assert!(out_path.is_file());

        // Verify semantic asset keys (never raw SHA-256).
        assert_eq!(
            manifest.assets.get("mark-dark").map(String::as_str),
            Some("assets/marks/final/mark-dark.svg")
        );
        assert_eq!(
            manifest.assets.get("figma-bypass-capture").map(String::as_str),
            Some(format!("references/{fake_sha}.png").as_str())
        );
        for key in manifest.assets.keys() {
            assert!(!is_sha256_hex(key), "raw SHA-256 leaked into asset key: {key}");
        }

        // Verify component entry, states, normalized focusBounds, and emitted TSX file.
        assert_eq!(manifest.components.len(), 1);
        let c = &manifest.components[0];
        assert_eq!(c.id, def_id);
        assert_eq!(c.tsx_path, "exports/TastePinGuard.tsx");
        assert_eq!(c.states, vec!["idle", "human_pinned", "branch_proposed"]);
        assert!(!c.motion_recipes.is_empty());
        assert_eq!(c.focus_bounds, [0.1, 0.2, 0.4, 0.4]);
        for v in c.focus_bounds {
            assert!((0.0..=1.0).contains(&v), "focusBounds out of range: {v}");
        }

        let tsx_file = dir.join(&c.tsx_path);
        assert!(tsx_file.is_file(), "TSX file should be written");
        let tsx_src = fs::read_to_string(&tsx_file).unwrap();
        assert!(tsx_src.contains(r#"import "../tokens.css";"#));
        assert!(tsx_src.contains("TastePinGuard"), "TSX should export component");

        let _ = fs::remove_dir_all(dir);
    }

    /// A free poster and an auto layout ticket, the two shapes a page can take.
    #[test]
    fn handoff_refuses_scripts_as_images_and_running_code_in_names() {
        let dir = tmp_dir("handoff-hostile");
        let mut pack = pack::studio_slate();
        pack.typography.body.family = "X{alert(1)}".into();
        fs::create_dir_all(dir.join("images")).unwrap();
        fs::write(dir.join("images/knot.js"), b"alert(1)").unwrap();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.d = "M0 0H400V300H0Z".into();
        frame.frame_title = Some("Card".into());
        frame.vessel_id = Some("v{alert(2)}".into());
        let frame = scene.add(frame);
        let mut art = Node::new("Art", 0.0, 0.0);
        art.d = "M0 0H100V100H0Z".into();
        art.parent = Some(frame);
        art.image = Some("images/knot.js".into());
        scene.add(art);
        let mut copy = Node::new("Copy", 10.0, 150.0);
        copy.d = "M0 0H100V20H0Z".into();
        copy.parent = Some(frame);
        copy.text = Some(Text { content: "Hello".into(), role: "body".into(), family: None, overrides: None });
        scene.add(copy);
        let out = dir.join("handoff");
        let report = export_handoff_bundle(&dir, &scene, &pack, &out).expect("export");
        assert!(!report.files_written.iter().any(|f| f.contains("knot.js")));
        let svelte = fs::read_to_string(out.join("code/Page.svelte")).unwrap();
        assert!(!svelte.contains("knot.js"), "{svelte}");
        // Svelte runs braces in the markup. In the stylesheet they are plain text.
        let (markup, _) = svelte.split_once("<style>").expect("stylesheet");
        assert!(!markup.contains("{alert("), "{markup}");
        assert!(markup.contains("v&#123;alert(2)&#125;") && markup.contains("X&#123;alert(1)&#125;"), "{markup}");
        assert!(!fs::read_to_string(out.join("code/Page.tokens.tsx")).unwrap().contains("knot.js"));
    }

    #[cfg(unix)]
    #[test]
    fn handoff_does_not_write_through_a_linked_folder() {
        let dir = tmp_dir("handoff-link");
        let outside = tmp_dir("handoff-link-outside");
        fs::create_dir_all(dir.join("images")).unwrap();
        fs::write(dir.join("images/knot.png"), b"png").unwrap();
        fs::create_dir_all(dir.join("handoff")).unwrap();
        std::os::unix::fs::symlink(&outside, dir.join("handoff/images")).unwrap();
        let mut scene = Scene::default();
        let mut art = Node::new("Art", 0.0, 0.0);
        art.d = "M0 0H100V100H0Z".into();
        art.image = Some("images/knot.png".into());
        scene.add(art);
        assert!(export_handoff_bundle(&dir, &scene, &pack::studio_slate(), &dir.join("handoff")).is_err());
        assert!(!outside.join("knot.png").exists());
    }

    #[test]
    fn handoff_keeps_images_positions_type_and_fonts() {
        use crate::arrangement::{Axis, Cross, Flow, Justify};
        use crate::lettering::{Text, TextAlign, TextBoxMode, TextOverrides};
        let dir = tmp_dir("handoff-fidelity");
        let mut pack = pack::studio_slate();
        pack.typography.display.family = "Young Serif".into();
        fs::create_dir_all(dir.join("images")).unwrap();
        fs::write(dir.join("images/knot.png"), b"png bytes").unwrap();

        let mut scene = Scene::default();
        let layer = |name: &str, d: &str, x: f64, y: f64, fill: &str, parent| {
            let mut n = Node::new(name, x, y);
            n.d = d.into();
            n.fill = fill.into();
            n.parent = parent;
            n
        };
        let frame = |title: &str, d: &str, x: f64, y: f64, fill: &str, parent, flow| {
            let mut n = layer("Frame", d, x, y, fill, parent);
            n.frame = true;
            n.frame_title = Some(title.into());
            n.flow = flow;
            n
        };
        let flow = |axis, align, padding| {
            Some(Flow { axis, gap: 16.0, padding, align, hug: false, justify: Justify::SpaceBetween, ..Flow::default() })
        };
        let text = |content: &str, role: &str, family: Option<&str>, overrides| {
            Some(Text { content: content.into(), role: role.into(), family: family.map(Into::into), overrides })
        };

        let poster = scene.add(frame("Poster", "M0 0H760V1000H0Z", 100.0, 50.0, "surface", None, None));
        scene.add(layer("Rule", "M0 0H688V2H0Z", 136.0, 83.0, "ink", Some(poster)));
        scene.add(layer("Dot", "M36,18 C36,28 28,36 18,36 C8,36 0,28 0,18 C0,8 8,0 18,0 C28,0 36,8 36,18 Z", 788.0, 971.0, "accent", Some(poster)));
        let mut title = layer("Title", "M0 0H600V120H0Z", 129.0, 119.0, "ink", Some(poster));
        title.text = text("Midnight", "body", Some("Young Serif"), Some(TextOverrides {
            detached: true,
            size_px: Some(136.0),
            letter_spacing: Some(-0.052),
            line_height: Some(1.0),
            align: TextAlign::Center,
            box_mode: TextBoxMode::AutoHeight,
            max_width: Some(702.0),
            ..TextOverrides::default()
        }));
        scene.add(title);

        let ticket = scene.add(frame("Ticket", "M0 0H560V800H0Z", 1500.0, 0.0, "accent", None, flow(Axis::Vertical, Cross::Stretch, 40.0)));
        let mut art = layer("Knot art", "M0 0H480V480H0Z", 1540.0, 195.0, "transparent", Some(ticket));
        art.image = Some("images/knot.png".into());
        scene.add(art);
        let row = scene.add(frame("Details", "M0 0H480V48H0Z", 1540.0, 712.0, "transparent", Some(ticket), flow(Axis::Horizontal, Cross::Center, 0.0)));
        for (word, x) in [("Saturday", 1540.0), ("Doors 10 pm", 1800.0)] {
            let mut n = layer(word, "M0 0H150V40H0Z", x, 712.0, "on_accent", Some(row));
            n.text = text(word, "display", None, None);
            scene.add(n);
        }

        let out = dir.join("handoff");
        let report = export_handoff_bundle(&dir, &scene, &pack, &out).expect("export");
        assert!(report.files_written.iter().any(|f| f == "images/knot.png"));
        assert_eq!(fs::read(out.join("images/knot.png")).unwrap(), b"png bytes");
        let read = |f: &str| fs::read_to_string(out.join("code").join(f)).unwrap();
        let (html, tokens, tw, svelte, swift) = (
            read("page.html"),
            read("Page.tokens.tsx"),
            read("Page.tailwind.tsx"),
            read("Page.svelte"),
            read("Page.swift"),
        );

        // The image is there in every stack.
        assert!(html.contains(r#"<img src="../images/knot.png" alt="Knot art""#), "{html}");
        for code in [&tokens, &tw, &svelte] {
            assert!(code.contains(r#"import knotArt from "../images/knot.png";"#), "{code}");
            assert!(code.contains("src={knotArt}") && code.contains(r#"import "../tokens.css";"#), "{code}");
        }
        assert!(swift.contains("Image(\"knot\")") && !swift.contains("Text(\"Knot art\")"), "{swift}");

        // Free layers keep their place and size; the dot stays a curve.
        assert!(html.contains("left: 36px; top: 33px; width: 688px; height: 2px"), "{html}");
        assert!(tokens.contains("left: 36, top: 33, width: 688, height: 2"), "{tokens}");
        assert!(tw.contains("absolute left-[36px] top-[33px] w-[688px] h-[2px]"), "{tw}");
        assert!(swift.contains(".offset(x: 36, y: 33)"), "{swift}");
        assert!(html.contains("<path d=\"M36,18 C") && swift.contains("p.addCurve("), "{swift}");

        // Type settings on the layer win over its role.
        assert!(html.contains("font-family: 'Young Serif', sans-serif; font-size: 136px"), "{html}");
        assert!(html.contains("letter-spacing: -0.052em; text-align: center"), "{html}");
        assert!(tokens.contains("fontSize: 136") && tw.contains("font-['Young_Serif'] text-[136px]"), "{tw}");
        assert!(swift.contains(".font(.custom(\"Young Serif\", size: 136))"), "{swift}");

        // SwiftUI spreads the row and draws no text or colour that isn't in the design.
        assert!(swift.contains("Spacer(minLength: 16)"), "{swift}");
        for wrong in ["transparent", "Text(\"Rule\")", "Text(\"Dot\")", "Text(\"Details\")"] {
            assert!(!swift.contains(wrong), "{wrong} in {swift}");
        }
        let _ = fs::remove_dir_all(dir);
    }

    /// A card with a finish and copy on it, a glowing dot near its edge, and a plain bar.
    fn finish_scene(finish: crate::finish::Finish) -> Scene {
        let mut scene = Scene::default();
        let mut card = Node::new("Frame", 0.0, 0.0);
        card.d = "M0 0H400V300H0Z".into();
        card.frame_title = Some("Card".into());
        card.finish = finish;
        card.set_corner_radius(24.0);
        let card = scene.add(card);
        let mut dot = Node::new("Circle", 330.0, 20.0);
        dot.name = "Dot".into();
        dot.finish = finish;
        dot.blend = "screen".into();
        dot.opacity = 0.5;
        dot.shadow = Some(crate::scene::ShadowSpec { x: 0.0, y: 0.0, blur: 8.0, spread: 0.0, color: "accent".into(), opacity: 1.0 });
        dot.parent = Some(card);
        scene.add(dot);
        let mut bar = Node::new("Bar", 20.0, 200.0);
        bar.d = "M0 0H100V8H0Z".into();
        bar.parent = Some(card);
        scene.add(bar);
        let mut copy = Node::new("Copy", 20.0, 100.0);
        copy.d = "M0 0H100V20H0Z".into();
        copy.parent = Some(card);
        copy.text = Some(Text { content: "Hello".into(), role: "body".into(), family: None, overrides: None });
        scene.add(copy);
        scene
    }

    #[test]
    fn handoff_draws_finishes_as_stills_under_live_code() {
        let dir = tmp_dir("handoff-stills");
        let scene = finish_scene(crate::finish::Finish::Alloy);
        let out = dir.join("handoff");
        // Every pixel painted when the finish is on, so the picture keeps its whole margin.
        let report = export_handoff_bundle_with(&dir, &scene, &pack::studio_slate(), &out, |s, _| {
            let (w, h, _) = crate::output::size(s, 2.0)?;
            let lit = s.nodes[*s.order.last().unwrap()].shaded();
            Ok(image::RgbaImage::from_pixel(w, h, image::Rgba([90, 20, 200, if lit { 255 } else { 0 }])))
        })
        .expect("export");
        let pairs = [("Card", "stills/card-still.png"), ("Dot", "stills/dot-still.png")];
        assert_eq!(report.stills, pairs.map(|(a, b)| (a.to_owned(), b.to_owned())));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let md = fs::read_to_string(out.join("HANDOFF.md")).unwrap();
        for (layer, file) in pairs {
            assert!(out.join(file).is_file() && report.files_written.iter().any(|f| f == file));
            assert!(md.contains(&format!("- {layer}: `{file}`")), "{md}");
        }
        assert!(!dir.join("stills").exists(), "the project stays as it was");
        assert_eq!(md_line("<img src=x>\n[a](b) `c`"), "&lt;img src=x&gt; \\[a\\](b) \\`c\\`");

        // Another project's folder is refused before anything is written.
        let other = dir.join("other");
        fs::create_dir_all(&other).unwrap();
        fs::write(other.join("atomic.json"), "{}").unwrap();
        let err = export_handoff_bundle_with(&dir, &scene, &pack::studio_slate(), &other, |_, _| Err("unused".into())).unwrap_err();
        assert!(err.contains("Atomic project"), "{err}");
        assert_eq!(fs::read_dir(&other).unwrap().count(), 1);

        let read = |f: &str| fs::read_to_string(out.join("code").join(f)).unwrap();
        let html = read("page.html");
        // The card's margin is 2 px. The dot's is 22 px, so it moves out by that and stays centred.
        assert!(html.contains("background: transparent; border-radius: 24px; overflow: visible;"), "{html}");
        assert!(html.contains("border-image: url('../stills/card-still.png') 0 fill / 0 / 2px 2px 2px 2px stretch;"), "{html}");
        assert!(html.contains(r#"<img src="../stills/dot-still.png" alt="" "#), "{html}");
        assert!(html.contains("mix-blend-mode: screen; position: absolute; left: 308px; top: -2px; width: 164px; height: 164px;"), "{html}");
        assert!(html.contains(">Hello</p>") && !html.contains("opacity:"), "{html}");
        for file in ["Page.tailwind.tsx", "Page.tokens.tsx", "Page.svelte"] {
            let code = read(file);
            assert!(code.contains(r#"import cardImage from "../stills/card-still.png";"#), "{code}");
            assert!(code.contains("src={dotImage}") && code.contains(">Hello</p>"), "{code}");
            let url = if file == "Page.svelte" { "url('{cardImage}')" } else { "url(\"${cardImage}\")" };
            assert!(code.contains(&format!("{url} 0 fill / 0 / 2px")), "{code}");
        }
        let swift = read("Page.swift");
        assert!(swift.contains("Image(\"card-still\").resizable().padding(EdgeInsets(top: -2, leading: -2, bottom: -2, trailing: -2))"), "{swift}");
        assert!(swift.contains("Image(\"dot-still\")") && swift.contains(".blendMode(.screen)") && swift.contains("Text(\"Hello\")"), "{swift}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn handoff_without_a_gpu_or_finishes_writes_todays_code() {
        let dir = tmp_dir("handoff-flat");
        let pack = pack::studio_slate();
        let code = |out: &Path| {
            ["page.html", "Page.tailwind.tsx", "Page.tokens.tsx", "Page.swift", "Page.svelte"]
                .map(|f| fs::read_to_string(out.join("code").join(f)).unwrap())
        };
        // No finish: nothing is drawn, and nothing about stills is said.
        let plain_dir = dir.join("plain");
        let plain = export_handoff_bundle_with(&dir, &finish_scene(crate::finish::Finish::Flat), &pack, &plain_dir, |_, _| {
            panic!("a plain design must not render")
        })
        .expect("export");
        assert!(plain.stills.is_empty() && plain.warnings.is_empty() && !plain_dir.join("stills").exists());
        assert!(!serde_json::to_string(&plain).unwrap().contains("stills"));
        let plain_md = fs::read_to_string(plain_dir.join("HANDOFF.md")).unwrap();
        assert!(!plain_md.contains("Finishes"), "{plain_md}");

        // A failed picture leaves exactly the flat code, and names the layers.
        let flat_dir = dir.join("flat");
        let scene = finish_scene(crate::finish::Finish::Alloy);
        let flat = export_handoff_bundle_with(&dir, &scene, &pack, &flat_dir, |_, _| Err("No GPU available".into())).expect("export");
        assert_eq!(code(&flat_dir), code(&plain_dir));
        assert!(flat.stills.is_empty() && !flat_dir.join("stills").exists());
        assert_eq!(flat.warnings.len(), 2, "{:?}", flat.warnings);
        let md = fs::read_to_string(flat_dir.join("HANDOFF.md")).unwrap();
        for name in ["'Card'", "'Dot'"] {
            assert!(flat.warnings.iter().any(|w| w.contains(name)) && md.contains(name), "{md}");
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn handoff_bundle_exports_all_builder_and_video_artifacts() {
        let dir = tmp_dir("handoff-bundle");
        let pack = pack::studio_slate();

        // Seed a local font in <root>/fonts/.
        let fonts_dir = dir.join("fonts");
        fs::create_dir_all(&fonts_dir).unwrap();
        let fake_ttf: &[u8] = b"\x00\x01\x00\x00HANDOFF_TTF_BYTES";
        fs::write(fonts_dir.join("Custom.ttf"), fake_ttf).unwrap();

        // Build a scene with a frame and a component.
        let mut scene = Scene::default();
        scene.project_id = "handoff-demo-0001".into();
        let mut hero = Node::new("Frame", 0.0, 0.0);
        hero.d = "M0 0H800V450H0Z".into();
        hero.frame_title = Some("Hero Card".into());
        hero.fill = "surface".into();
        let hero_id = scene.nodes.insert(hero);
        scene.order.push(hero_id);

        let (_def_id, _) =
            components::create_from_frame(&mut scene, hero_id, Some("Hero Card"), &pack)
                .expect("define component");

        let out_dir = dir.join("handoff");
        let report = export_handoff_bundle(&dir, &scene, &pack, &out_dir)
            .expect("export handoff bundle");

        assert_eq!(report.font_count, 1);
        assert_eq!(report.component_count, 1);
        assert_eq!(
            report.frameworks,
            vec!["html_css", "react_tailwind", "react_tokens", "swiftui", "svelte", "three-js"]
        );

        for rel in [
            "style.json",
            "tokens.css",
            "fonts/Custom.ttf",
            "code/page.html",
            "code/Page.tailwind.tsx",
            "code/Page.tokens.tsx",
            "code/Page.swift",
            "code/Page.svelte",
            "code/Scene.three.js",
            "exports/HeroCard.tsx",
            "motion-manifest.v1.json",
            "HANDOFF.md",
        ] {
            let p = out_dir.join(rel);
            assert!(p.is_file(), "expected handoff file missing: {rel}");
            assert!(
                report.files_written.iter().any(|f| f == rel),
                "files_written missing {rel}: {:?}",
                report.files_written
            );
        }

        // Verify copied font bytes, tokens.css @font-face, and manifest font asset entry.
        assert_eq!(fs::read(out_dir.join("fonts/Custom.ttf")).unwrap(), fake_ttf);
        let tokens_css = fs::read_to_string(out_dir.join("tokens.css")).unwrap();
        assert!(tokens_css.contains("@font-face") && tokens_css.contains("./fonts/Custom.ttf"));
        let page_html = fs::read_to_string(out_dir.join("code/page.html")).unwrap();
        assert!(page_html.contains("@font-face") && page_html.contains("../fonts/Custom.ttf"));
        let manifest_raw = fs::read_to_string(out_dir.join("motion-manifest.v1.json")).unwrap();
        let manifest: MotionManifest = serde_json::from_str(&manifest_raw).unwrap();
        assert_eq!(
            manifest.assets.get("font-custom").map(String::as_str),
            Some("fonts/Custom.ttf")
        );
        let three_js = fs::read_to_string(out_dir.join("code/Scene.three.js")).unwrap();
        assert!(
            three_js.contains("import * as THREE from 'three';")
                && three_js.contains("createAtomicShaderMaterial")
                && three_js.contains("mountAtomicStage")
        );
        let handoff_md = fs::read_to_string(out_dir.join("HANDOFF.md")).unwrap();
        assert!(
            handoff_md.contains("Slate")
                && handoff_md.contains("Remotion")
                && handoff_md.contains("Next.js")
                && handoff_md.contains("SwiftUI")
                && handoff_md.contains("code/Scene.three.js")
        );

        let _ = fs::remove_dir_all(dir);
    }
}
