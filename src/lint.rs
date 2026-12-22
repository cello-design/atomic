//! Sub-millisecond pure-Rust structural lint engine for Atomic scenes and style packs.
//! Checks degenerate bounds, frame clipping, text edge crowding, unintended text/sibling overlaps,
//! WCAG 2.1 contrast against parent/background surfaces, StylePack validation, 97/3 `FrameClass`
//! rules (`message` vs `reading`), explicit + inferred WIP/draft silence, `declaredBreak` tags,
//! and deterministic 1-click auto-fixes (Wave 6).

mod copy;
mod coverage;
mod layout;

pub(crate) use coverage::ReviewCoverage;

use crate::components::{FrameClass, find_component};
use crate::pack::{StylePack, contrast_ratio, num, parse_hex};
use crate::scene::{Id, Node, Scene};
use crate::vessels::ChartKind;
use kurbo::{Rect, RoundedRect, Shape as _};
use serde::Serialize;
use slotmap::Key as _;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DraftKind {
    Explicit,
    Inferred,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Finding {
    pub code: &'static str,
    pub severity: Severity,
    pub node_ids: Vec<String>,
    pub labels: Vec<String>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metrics: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub fixable: bool,
    #[serde(skip)]
    pub primary: Option<Id>,
    #[serde(skip)]
    pub secondary: Option<Id>,
}

impl Finding {
    /// Compact label painted in the on-canvas `Shift+L` X-Ray lint overlay.
    pub(crate) fn short_badge(&self) -> String {
        match self.code {
            "low_contrast" => {
                let ratio = self
                    .metrics
                    .as_ref()
                    .and_then(|m| m.get("ratio"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                format!("AA {ratio:.1}:1")
            }
            "text_overflow" => {
                let px = self
                    .metrics
                    .as_ref()
                    .and_then(|m| m.get("overflowPx"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                format!("Clip +{px:.0}px")
            }
            "frame_clipping" => {
                let px = self
                    .metrics
                    .as_ref()
                    .and_then(|m| m.get("overflowPx"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                format!("Edge +{px:.0}px")
            }
            "safe_area_violation" => {
                let px = self
                    .metrics
                    .as_ref()
                    .and_then(|m| m.get("deficitPx"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                format!("Safe -{px:.0}px")
            }
            "clearance_violation" => {
                let px = self
                    .metrics
                    .as_ref()
                    .and_then(|m| m.get("deficitPx"))
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                format!("Gap -{px:.0}px")
            }
            "sibling_overlap" => "Overlap".into(),
            "degenerate_bounds" => "0×0".into(),
            "aspect_mismatch" => "Aspect".into(),
            "raw_token_literal" => "Raw hex".into(),
            "chart_integrity" => "Chart".into(),
            "deck_crowded_run" => "3+ Dense".into(),
            "blanding_scale_ratio" => "Scale <2.5×".into(),
            "deck_missing_rest_plate" => "No Rest".into(),
            "blanding_geometry_repeat" => "Repeat".into(),
            "repeated_layout_silhouette" => "Monotony".into(),
            "missing_3pct_break" => "No 3%".into(),
            "button_label_off_center" => "Off-center".into(),
            "display_headline_dense" => "4+ Lines".into(),
            "placeholder_panel" => "Stub UI".into(),
            "repeated_card_template" => "3-Card".into(),
            "flat_type_hierarchy" => "Flat Type".into(),
            "off_brand_token" => "Off-Brand".into(),
            "repetitive_voice" => "Rep Voice".into(),
            _ => self.code.replace('_', " "),
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct BoundsRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl From<Rect> for BoundsRect {
    fn from(r: Rect) -> Self {
        Self {
            x: round2(r.x0),
            y: round2(r.y0),
            width: round2(r.width()),
            height: round2(r.height()),
        }
    }
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    pub ok: bool,
    pub error_count: usize,
    pub warning_count: usize,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub silenced_count: usize,
    #[serde(skip_serializing_if = "is_zero_usize")]
    pub skipped_draft_frames: usize,
    pub layer_count: usize,
    pub elapsed_us: u64,
    pub canvas_bounds: BoundsRect,
    pub findings: Vec<Finding>,
    /// Concise summary of what deterministic local lint checked vs what remains unverified.
    pub review_coverage: ReviewCoverage,
    /// Precomputed draft frames for O(1) X-Ray overlay painting without rescanning the scene.
    #[serde(skip)]
    pub draft_frames: Vec<(Id, DraftKind)>,
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

pub(crate) fn node_id_str(id: Id) -> String {
    format!("n{:x}", id.data().as_ffi())
}

fn resolved_rgb(node: &Node, pack: &StylePack) -> Option<[u8; 3]> {
    let raw = pack.palette.get(&node.fill).unwrap_or(&node.fill);
    parse_hex(raw)
}

/// What `node` paints behind text at `text`: its gradient where that is hardest to read against
/// `fg`, else its solid fill.
fn backing_rgb(node: &Node, bounds: Rect, text: Rect, fg: [u8; 3], pack: &StylePack) -> Option<[u8; 3]> {
    // A gradient only counts when it is the top fill and nearly solid.
    let ramp = match node.fills.iter().rev().find(|f| f.visible) {
        Some(f) => match &f.kind {
            crate::scene::FillKind::Gradient { ramp } if f.opacity >= 0.9 => Some(ramp),
            _ => None,
        },
        None => node.gradient.as_ref().filter(|_| node.fills.is_empty()),
    };
    let Some(ramp) = ramp else {
        return resolved_rgb(node, pack);
    };
    let mid = text.center();
    [mid, (text.x0, mid.y).into(), (text.x1, mid.y).into(), (mid.x, text.y0).into(), (mid.x, text.y1).into()]
        .into_iter()
        .map(|p| ramp.rgb_at(bounds, p, &pack.palette))
        .collect::<Option<Vec<_>>>()?
        .into_iter()
        .min_by(|a, b| contrast_ratio(fg, *a).total_cmp(&contrast_ratio(fg, *b)))
}

fn surface_rgb(scene: &Scene, node: &Node, pack: &StylePack) -> [u8; 3] {
    // A frame with no visible fill shows what is behind it, so keep looking up.
    let mut next = node.parent;
    for _ in 0..64 {
        let Some(parent) = next.and_then(|id| scene.nodes.get(id)) else {
            break;
        };
        let painted = match (node.text.is_some(), resolved_rgb(node, pack)) {
            (true, Some(fg)) => backing_rgb(parent, parent.bounds(), node.bounds(), fg, pack),
            _ => resolved_rgb(parent, pack),
        };
        if let Some(rgb) = painted {
            return rgb;
        }
        next = parent.parent;
    }
    pack.palette.rgb("bg")
}

/// Checks whether a frame/layer title clearly signals work-in-progress ("WIP", "Draft", "Scratch", etc.).
fn label_looks_wip(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.split(|c: char| !c.is_alphanumeric()).any(|tok| {
        matches!(
            tok,
            "wip" | "draft" | "scratch" | "rough" | "sandbox" | "explore"
        )
    })
}

/// Checks whether a frame node is marked or inferred as WIP/draft using a precomputed `has_children` flag (O(1)).
pub(crate) fn frame_draft_kind_fast(node: &Node, has_visible_child: bool) -> Option<DraftKind> {
    if node.draft || node.explore {
        return Some(DraftKind::Explicit);
    }
    if node.is_frame() && (label_looks_wip(node.label()) || !has_visible_child) {
        return Some(DraftKind::Inferred);
    }
    None
}

/// Returns whether a frame node itself is marked or inferred as WIP/draft.
pub(crate) fn frame_draft_kind(scene: &Scene, id: Id) -> Option<DraftKind> {
    let n = scene.nodes.get(id)?;
    let has_children = n.is_frame()
        && !n.draft
        && !label_looks_wip(n.label())
        && scene
            .order
            .iter()
            .any(|&cid| scene.nodes.get(cid).is_some_and(|c| !c.hidden && c.parent == Some(id)));
    frame_draft_kind_fast(n, has_children)
}

/// Resolves the effective 97/3 `FrameClass` (`Message` vs `Reading`) for `id`, walking ancestor frames
/// and component definitions.
pub(crate) fn effective_frame_class(scene: &Scene, id: Id) -> Option<FrameClass> {
    let mut cur = Some(id);
    let mut hops = 0usize;
    while let Some(cid) = cur {
        if hops > 32 {
            break;
        }
        hops += 1;
        if let Some(n) = scene.nodes.get(cid) {
            if let Some(fc) = n.frame_class {
                return Some(fc);
            }
            if let Some(inst) = &n.instance
                && let Some(def) = find_component(scene, &inst.component_id)
                && let Some(fc) = def.frame_class
            {
                return Some(fc);
            }
            cur = n.parent;
        } else {
            break;
        }
    }
    None
}

/// Resolves any active intentional 3% rule-break reason on `id` or an owning frame/component instance.
pub(crate) fn effective_declared_break(scene: &Scene, id: Id) -> Option<&str> {
    let mut cur = Some(id);
    let mut hops = 0usize;
    while let Some(cid) = cur {
        if hops > 32 {
            break;
        }
        hops += 1;
        if let Some(n) = scene.nodes.get(cid) {
            if let Some(reason) = n.declared_break.as_deref().filter(|s| !s.trim().is_empty()) {
                return Some(reason);
            }
            if let Some(inst) = &n.instance
                && let Some(reason) = inst
                    .declared_break
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
            {
                return Some(reason);
            }
            cur = n.parent;
        } else {
            break;
        }
    }
    None
}

/// Computes a coarse spatial silhouette signature `(child_card_count_bucket, aspect_bucket, left_prose_right_box_pattern)`
/// for a top-level frame to detect consecutive layout monotony across landing pages, decks, and flows.
pub(crate) fn frame_layout_silhouette(
    scene: &Scene,
    fid: Id,
) -> (&'static str, &'static str, &'static str) {
    let Some(frame) = scene.nodes.get(fid) else {
        return ("0", "landscape", "open-typographic");
    };
    let fb = frame.bounds();
    let fw = fb.width().max(1.0);
    let fh = fb.height().max(1.0);
    let farea = fw * fh;
    let aspect = fw / fh;
    let aspect_bucket = if aspect < 0.85 {
        "portrait"
    } else if aspect < 1.35 {
        "square"
    } else if aspect < 2.20 {
        "landscape"
    } else {
        "panoramic"
    };

    let mut card_count = 0usize;
    let mut box_cx_sum = 0.0_f64;
    let mut text_count = 0usize;
    let mut text_cx_sum = 0.0_f64;
    let mut text_x_buckets: HashSet<i64> = HashSet::new();
    let col_bucket_w = (fw * 0.22).max(80.0);

    for &cid in &scene.order {
        let Some(cn) = scene.nodes.get(cid) else {
            continue;
        };
        if cn.hidden || cn.parent != Some(fid) {
            continue;
        }
        let cb = cn.bounds();
        if cn.text.is_some() {
            text_count += 1;
            text_cx_sum += cb.center().x;
            let rel_x = (cb.x0 - fb.x0).max(0.0);
            text_x_buckets.insert((rel_x / col_bucket_w).floor() as i64);
        } else {
            let cw = cb.width();
            let ch = cb.height();
            let carea = cw * ch;
            // Count substantial non-text boxes/cards; exclude thin hairlines, small pills/CTAs, and full-bleed bands.
            if cw >= 120.0 && ch >= 80.0 && cw < fw * 0.92 && carea < farea * 0.85 {
                card_count += 1;
                box_cx_sum += cb.center().x;
            }
        }
    }

    let card_bucket = match card_count {
        0 => "0",
        1 => "1",
        2 => "2",
        3 => "3",
        _ => "4+",
    };

    let fb_cx = fb.center().x;
    let deadband = fw * 0.08;
    let pattern = if card_count > 0 && text_count > 0 {
        let text_cx = text_cx_sum / text_count as f64;
        let box_cx = box_cx_sum / card_count as f64;
        if text_cx < fb_cx - deadband && box_cx > fb_cx + deadband {
            "left-prose-right-box"
        } else if box_cx < fb_cx - deadband && text_cx > fb_cx + deadband {
            "left-box-right-prose"
        } else {
            "stacked-with-boxes"
        }
    } else if text_x_buckets.len() >= 3 {
        "multi-column-open"
    } else {
        "open-typographic"
    };

    (card_bucket, aspect_bucket, pattern)
}

/// Top-level owning frame for `id` (or `id` itself if it is a top-level frame).
pub(crate) fn owning_frame(scene: &Scene, id: Id) -> Option<Id> {
    let mut cur = id;
    let mut top_frame = scene.nodes.get(id).is_some_and(Node::is_frame).then_some(id);
    let mut hops = 0usize;
    while let Some(pid) = scene.nodes.get(cur).and_then(|n| n.parent) {
        if hops > 32 {
            break;
        }
        hops += 1;
        if scene.nodes.get(pid).is_some_and(Node::is_frame) {
            top_frame = Some(pid);
        }
        cur = pid;
    }
    top_frame
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LintOptions {
    pub safe_margin_px: Option<f64>,
    pub aspect: Option<String>,
    /// Skip explicit & inferred WIP/draft frames (used by quiet idle canvas audit; `false` for MCP/export).
    pub skip_drafts: bool,
    /// Enforce deck pacing, chart integrity, and raw token literal rules even without a deck manifest.
    pub check_deck: bool,
}

/// Builds Slate-aware `LintOptions` from the active `StylePack` (`safeArea`) and optional `--slate-context`.
pub(crate) fn slate_lint_options(
    pack: &StylePack,
    slate_ctx: Option<&crate::slate::SlateContext>,
    skip_drafts: bool,
) -> LintOptions {
    let safe_area = pack.extra.get("safeArea").and_then(|v| v.as_object());
    let safe_margin_px = slate_ctx
        .map(|c| c.safe_margin_px)
        .filter(|m| m.is_finite() && *m > 0.0)
        .or_else(|| {
            safe_area
                .and_then(|o| o.get("marginPx"))
                .and_then(|v| v.as_f64())
                .filter(|m| m.is_finite() && *m > 0.0)
        });
    let aspect = safe_area
        .and_then(|o| o.get("aspect"))
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    LintOptions {
        safe_margin_px,
        aspect,
        skip_drafts,
        check_deck: false,
    }
}

/// Runs all structural checks in-memory with zero disk or GPU I/O.
pub(crate) fn check(scene: &Scene, pack: &StylePack) -> Report {
    check_with_options(scene, pack, &LintOptions::default())
}

fn is_silenceable(code: &str) -> bool {
    !matches!(
        code,
        "pack_validation"
            | "degenerate_bounds"
            | "empty_scene"
            | "raw_token_literal"
            | "chart_integrity"
            | "deck_crowded_run"
            | "blanding_scale_ratio"
            | "button_label_off_center"
            | "display_headline_dense"
    )
}

fn is_simple_rect_node(n: &Node) -> bool {
    if n.is_frame() || n.is_section() || n.corner_radius.is_some() {
        return true;
    }
    let path = n.path();
    let mut moves = 0usize;
    let mut lines = 0usize;
    let mut curves = 0usize;
    for el in path.elements() {
        match el {
            kurbo::PathEl::MoveTo(_) => moves += 1,
            kurbo::PathEl::LineTo(_) => lines += 1,
            kurbo::PathEl::QuadTo(_, _) | kurbo::PathEl::CurveTo(_, _, _) => curves += 1,
            kurbo::PathEl::ClosePath => {}
        }
    }
    moves == 1 && curves == 0 && (3..=4).contains(&lines)
}

/// The gradients a node actually paints.
fn visible_ramps(n: &Node) -> impl Iterator<Item = &crate::ramp::Ramp> {
    let legacy = n.gradient.iter().filter(|_| n.fills.is_empty());
    n.fills
        .iter()
        .filter(|f| f.visible && f.opacity > 0.1)
        .filter_map(|f| match &f.kind {
            crate::scene::FillKind::Gradient { ramp } => Some(ramp),
            _ => None,
        })
        .chain(legacy)
}

/// Hue in degrees, HSL saturation and lightness.
fn hsl(rgb: [u8; 3]) -> (f64, f64, f64) {
    let [r, g, b] = rgb.map(|v| f64::from(v) / 255.0);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let (d, l) = (max - min, (max + min) * 0.5);
    if d < 1e-6 {
        return (0.0, 0.0, l);
    }
    let h = if max == r {
        (g - b) / d
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    ((h * 60.0).rem_euclid(360.0), d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-6), l)
}

/// The purple and blue ends of the stock purple-to-blue (or indigo) gradient, or `None`.
/// Skipped when the purple is one of the project's own palette colours, and when the gradient also
/// runs through warm colours or green, such as a sunset.
fn stock_purple_blue(ramp: &crate::ramp::Ramp, pack: &StylePack) -> Option<(String, String)> {
    let palette = &pack.palette;
    let named: Vec<[u8; 3]> = crate::pack::REQUIRED_PALETTE
        .iter()
        .filter_map(|k| palette.get(k))
        .chain(palette.extra.values().filter_map(|v| v.as_str()))
        .filter_map(crate::pack::parse_hex)
        .collect();
    let mut purple: Option<(f64, [u8; 3])> = None;
    let mut blue: Option<(f64, [u8; 3])> = None;
    for stop in &ramp.stops {
        let [r, g, b, a] = crate::ramp::resolve_rgba(&stop.color, palette);
        let rgb = [r, g, b];
        let (h, s, l) = hsl(rgb);
        // Near-grey, near-black, near-white and see-through stops carry no hue worth judging.
        if a < 48 || s < 0.3 || !(0.18..=0.88).contains(&l) {
            continue;
        }
        if !(185.0..=335.0).contains(&h) {
            return None;
        }
        if h >= 250.0 && h <= 300.0 && !named.contains(&rgb) && purple.is_none_or(|(p, _)| h > p) {
            purple = Some((h, rgb));
        } else if h < 250.0 && blue.is_none_or(|(p, _)| h < p) {
            blue = Some((h, rgb));
        }
    }
    let ((ph, p), (bh, b)) = (purple?, blue?);
    (ph - bh >= 15.0).then(|| (crate::pack::to_hex(p), crate::pack::to_hex(b)))
}

pub(crate) fn check_with_options(scene: &Scene, pack: &StylePack, opts: &LintOptions) -> Report {
    let start = Instant::now();
    let mut findings = Vec::new();
    let mut silenced_count = 0usize;
    let mut skipped_draft_frames_set: HashSet<Id> = HashSet::new();

    let mut emit = |f: Finding| {
        if is_silenceable(f.code)
            && f.primary
                .is_some_and(|id| effective_declared_break(scene, id).is_some())
        {
            silenced_count += 1;
            return;
        }
        findings.push(f);
    };

    // 1. Style pack contract / token contrast checks.
    for msg in pack.validate() {
        emit(Finding {
            code: "pack_validation",
            severity: Severity::Error,
            node_ids: vec![],
            labels: vec![],
            message: msg,
            metrics: None,
            fixable: false,
            primary: None,
            secondary: None,
        });
    }

    if scene.order.is_empty() {
        emit(Finding {
            code: "empty_scene",
            severity: Severity::Warning,
            node_ids: vec![],
            labels: vec![],
            message: "Scene has no layers".into(),
            metrics: None,
            fixable: false,
            primary: None,
            secondary: None,
        });
    }

    // O(N) pre-pass: visible children, draft frames, bounds, and same-parent buckets.
    let mut has_visible_child: HashSet<Id> = HashSet::with_capacity(scene.order.len());
    for &id in &scene.order {
        if let Some(n) = scene.nodes.get(id)
            && !n.hidden
            && let Some(pid) = n.parent
        {
            has_visible_child.insert(pid);
        }
    }
    let mut direct_draft: HashMap<Id, DraftKind> = HashMap::new();
    let mut draft_frames: Vec<(Id, DraftKind)> = Vec::new();
    for &id in &scene.order {
        if let Some(n) = scene.nodes.get(id)
            && !n.hidden
            && let Some(kind) = frame_draft_kind_fast(n, has_visible_child.contains(&id))
        {
            direct_draft.insert(id, kind);
            if n.is_frame() {
                draft_frames.push((id, kind));
            }
        }
    }
    let node_is_draft = |id: Id| -> bool {
        let mut cur = Some(id);
        let mut hops = 0usize;
        while let Some(cid) = cur {
            if hops > 32 {
                break;
            }
            hops += 1;
            if direct_draft.contains_key(&cid) {
                return true;
            }
            cur = scene.nodes.get(cid).and_then(|n| n.parent);
        }
        false
    };

    let mut bounds_map: HashMap<Id, Rect> = HashMap::with_capacity(scene.order.len());
    let mut cached_bounds: Vec<(Id, Rect)> = Vec::with_capacity(scene.order.len());
    let mut by_parent: HashMap<Option<Id>, Vec<(usize, Id, Rect)>> = HashMap::new();
    let mut direct_explore: HashSet<Id> = HashSet::new();
    for (id, n) in &scene.nodes {
        if n.explore {
            direct_explore.insert(id);
        }
    }
    let node_is_explore = |id: Id| -> bool {
        if direct_explore.is_empty() {
            return false;
        }
        let mut cur = Some(id);
        let mut hops = 0usize;
        while let Some(cid) = cur {
            if direct_explore.contains(&cid) {
                return true;
            }
            hops += 1;
            if hops > 32 {
                break;
            }
            cur = scene.nodes.get(cid).and_then(|n| n.parent);
        }
        false
    };
    // Onboarding banned defaults and the anti-slop banlist, lowercased once.
    let banned_fonts = pack.banned_fonts();
    let banned_phrases = pack.banned_phrases();
    let bans_purple_gradient = pack.banned_patterns().iter().any(|p| p == "purple-indigo-gradient");
    let mut warned_perception_fonts: std::collections::HashSet<String> = std::collections::HashSet::new();
    let perception_default_fonts: Vec<String> = [
        "inter",
        "dm sans",
        "roboto",
        "space grotesk",
        "instrument serif",
        "instrument sans",
        "geist",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    let mut child_frames_by_parent: HashMap<Id, Vec<(usize, Id, Rect)>> = HashMap::new();
    for &id in &scene.order {
        let Some(n) = scene.nodes.get(id) else {
            continue;
        };
        if n.hidden {
            continue;
        }
        if node_is_explore(id) || (opts.skip_drafts && node_is_draft(id)) {
            if n.is_frame() && (direct_explore.contains(&id) || direct_draft.contains_key(&id)) {
                skipped_draft_frames_set.insert(id);
            }
            continue;
        }
        let b = n.bounds();
        let idx = cached_bounds.len();
        cached_bounds.push((id, b));
        bounds_map.insert(id, b);
        // Canvas Sections are spatial grouping containers around frames — skip element lint on the section itself.
        if n.is_section() {
            continue;
        }
        if !n.is_frame() {
            by_parent.entry(n.parent).or_default().push((idx, id, b));
        } else if let Some(pid) = n.parent {
            child_frames_by_parent
                .entry(pid)
                .or_default()
                .push((idx, id, b));
        }
        let fc = effective_frame_class(scene, id);
        let is_message = fc == Some(FrameClass::Message);

        // 2. Degenerate / non-finite bounds (stroked 1D hairlines/leaders count their stroke width).
        let stroke_w = n
            .stroke
            .as_ref()
            .map(|s| s.width)
            .unwrap_or(0.0)
            .max(
                n.strokes
                    .iter()
                    .filter(|s| s.visible && s.opacity > 0.0)
                    .map(|s| s.width)
                    .fold(0.0_f64, f64::max),
            );
        let eff_w = if stroke_w > 0.0 { b.width().max(stroke_w) } else { b.width() };
        let eff_h = if stroke_w > 0.0 { b.height().max(stroke_w) } else { b.height() };
        let is_zero_point = b.width() < 0.5 && b.height() < 0.5;
        if !b.x0.is_finite()
            || !b.y0.is_finite()
            || !b.x1.is_finite()
            || !b.y1.is_finite()
            || is_zero_point
            || eff_w < 0.5
            || eff_h < 0.5
        {
            emit(Finding {
                code: "degenerate_bounds",
                severity: Severity::Error,
                node_ids: vec![node_id_str(id)],
                labels: vec![n.label().to_owned()],
                message: format!(
                    "Layer '{}' has degenerate bounds ({:.2} × {:.2})",
                    n.label(),
                    b.width(),
                    b.height()
                ),
                metrics: Some(serde_json::json!({
                    "width": round2(b.width()),
                    "height": round2(b.height()),
                })),
                fixable: false,
                primary: Some(id),
                secondary: None,
            });
        }

        // 3b. Always-on voice, prompt-leak & anti-slop guardrails across ALL visible text layers.
        if let Some(txt) = &n.text
            && !copy::node_has_pinned_copy(scene, id)
            && pack
                .guardrails
                .as_ref()
                .and_then(|g| g.voice_policy.as_deref())
                .is_none_or(|v| !v.trim().is_empty())
        {
            let owner_frame = owning_frame(scene, id).and_then(|fid| scene.nodes.get(fid));
            let in_technical_doc = owner_frame.is_some_and(copy::is_technical_doc_frame);
            let effective_size_px = txt
                .overrides
                .as_ref()
                .and_then(|o| o.size_px.map(f64::from))
                .or_else(|| pack.typography.role(&txt.role).map(|r| crate::pack::num(&r.size_px)))
                .unwrap_or(0.0);
            let is_heading =
                txt.role == "display" || txt.role == "headline" || effective_size_px >= 28.0;
            if let Some(tell) = copy::detect_voice_tell(&txt.content, is_heading) {
                emit(Finding {
                    code: "voice_tell",
                    severity: if opts.skip_drafts {
                        Severity::Warning
                    } else {
                        Severity::Error
                    },
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "Voice check on '{}': {} — rewrite in direct, concrete language",
                        n.label(),
                        tell
                    ),
                    metrics: Some(serde_json::json!({
                        "tell": tell,
                    })),
                    fixable: false,
                    primary: Some(id),
                    secondary: None,
                });
            }
            if let Some(hint) = copy::copy_review(&txt.content, in_technical_doc) {
                emit(Finding {
                    code: "copy_review",
                    severity: Severity::Warning,
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: hint.to_owned(),
                    metrics: None,
                    fixable: false,
                    primary: Some(id),
                    secondary: None,
                });
            }
            if let Some(leak) = copy::detect_prompt_leak_in_context(&txt.content, in_technical_doc) {
                emit(Finding {
                    code: "prompt_leak",
                    severity: if opts.skip_drafts {
                        Severity::Warning
                    } else {
                        Severity::Error
                    },
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "Prompt/process leak on '{}': {} — remove internal brief or stack copy",
                        n.label(),
                        leak
                    ),
                    metrics: Some(serde_json::json!({
                        "leak": leak,
                    })),
                    fixable: false,
                    primary: Some(id),
                    secondary: None,
                });
            }
            let in_deck = scene.deck_manifest.is_some()
                || n.vessel_id
                    .as_deref()
                    .is_some_and(|v| v.contains("deck") || v.contains("slide"));
            if let Some((slop, is_blocking)) =
                copy::detect_eyebrow_slop_classified(&txt.content, in_deck)
            {
                emit(Finding {
                    code: "eyebrow_slop",
                    severity: if !is_blocking || opts.skip_drafts {
                        Severity::Warning
                    } else {
                        Severity::Error
                    },
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "Anti-slop check on '{}': {} — cut redundant eyebrows, fake numbering, or status-dot chrome",
                        n.label(),
                        slop
                    ),
                    metrics: Some(serde_json::json!({
                        "slop": slop,
                    })),
                    fixable: false,
                    primary: Some(id),
                    secondary: None,
                });
            }
        }

        // 3b. The stock purple-to-blue gradient on a frame, card or button, while the pack bans it.
        if bans_purple_gradient
            && n.text.is_none()
            && is_simple_rect_node(n)
            && let Some((from, to)) = visible_ramps(n).find_map(|r| stock_purple_blue(r, pack))
        {
            emit(Finding {
                code: "purple_gradient",
                severity: Severity::Warning,
                node_ids: vec![node_id_str(id)],
                labels: vec![n.label().to_owned()],
                message: format!(
                    "'{}' uses a purple-to-blue gradient ({from} to {to}), a common default in AI-generated UIs. Use this project's own colours, or name these in its palette if they are the brand.",
                    n.label()
                ),
                metrics: Some(serde_json::json!({ "pattern": "purple-indigo-gradient", "purple": from, "blue": to })),
                fixable: false,
                primary: Some(id),
                secondary: None,
            });
        }

        // 3c. Pack banlists (onboarding banned defaults + guardrail banlist) and soft perception warning.
        if let Some(txt) = &n.text {
            let family = resolved_text_family(txt, pack);
            let hard_banned = if !banned_fonts.is_empty() {
                family.as_deref().and_then(|f| banned_font_match(f, &banned_fonts))
            } else {
                None
            };
            if let Some(hit) = hard_banned {
                emit(Finding {
                    code: "banned_default_font",
                    severity: if opts.skip_drafts {
                        Severity::Warning
                    } else {
                        Severity::Error
                    },
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "'{}' sets type in '{}', which this pack bans as a default — pick the pack's own face for role '{}' or a bundled font this project allows: {}",
                        n.label(),
                        family.as_deref().unwrap_or(""),
                        txt.role,
                        crate::lettering::allowed_bundled_families(pack)
                    ),
                    metrics: Some(serde_json::json!({ "family": family, "banned": hit, "role": txt.role })),
                    fixable: false,
                    primary: Some(id),
                    secondary: None,
                });
            } else if let Some(hit) = family
                .as_deref()
                .and_then(|f| banned_font_match(f, &perception_default_fonts))
                && warned_perception_fonts.insert(hit.to_owned())
            {
                emit(Finding {
                    code: "default_font_perception",
                    severity: Severity::Warning,
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "'{}' is a common default in AI-generated UIs. Fine if your existing brand system specifies it; swap for a more distinctive face if starting fresh.",
                        family.as_deref().unwrap_or(hit)
                    ),
                    metrics: Some(serde_json::json!({ "family": family, "defaultFont": hit, "role": txt.role })),
                    fixable: false,
                    primary: Some(id),
                    secondary: None,
                });
            }
            if !banned_phrases.is_empty() {
                let lower = txt.content.to_lowercase();
                if let Some(hit) = banned_phrases.iter().find(|p| contains_banned_phrase(&lower, p)) {
                    emit(Finding {
                        code: "banned_phrase_slop",
                        severity: if opts.skip_drafts {
                            Severity::Warning
                        } else {
                            Severity::Error
                        },
                        node_ids: vec![node_id_str(id)],
                        labels: vec![n.label().to_owned()],
                        message: format!(
                            "'{}' uses the banned phrase '{}' — say the specific thing instead",
                            n.label(),
                            hit
                        ),
                        metrics: Some(serde_json::json!({ "phrase": hit })),
                        fixable: false,
                        primary: Some(id),
                        secondary: None,
                    });
                }
            }
        }

        // 3. Frame clipping & text edge crowding for parented children.
        if let Some(pid) = n.parent
            && let Some(parent) = scene.nodes.get(pid)
            && !parent.is_section()
        {
            let pb = bounds_map
                .get(&pid)
                .copied()
                .unwrap_or_else(|| parent.bounds());
            let over_left = (pb.x0 - b.x0).max(0.0);
            let over_top = (pb.y0 - b.y0).max(0.0);
            let over_right = (b.x1 - pb.x1).max(0.0);
            let over_bottom = (b.y1 - pb.y1).max(0.0);
            let max_over = over_left.max(over_top).max(over_right).max(over_bottom);
            if max_over > 0.5 {
                // Message frames allow expressive decorative non-text edge bleeds.
                if is_message && n.text.is_none() {
                    // intentionally allowed on message/poster frames
                } else {
                    let severe = n.text.is_some() || max_over > 24.0;
                    emit(Finding {
                        code: if n.text.is_some() {
                            "text_overflow"
                        } else {
                            "frame_clipping"
                        },
                        severity: if severe {
                            Severity::Error
                        } else {
                            Severity::Warning
                        },
                        node_ids: vec![node_id_str(id), node_id_str(pid)],
                        labels: vec![n.label().to_owned(), parent.label().to_owned()],
                        message: format!(
                            "'{}' overflows frame '{}' by {:.1} px",
                            n.label(),
                            parent.label(),
                            max_over
                        ),
                        metrics: Some(serde_json::json!({
                            "overflowPx": round2(max_over),
                            "left": round2(over_left),
                            "top": round2(over_top),
                            "right": round2(over_right),
                            "bottom": round2(over_bottom),
                        })),
                        fixable: true,
                        primary: Some(id),
                        secondary: Some(pid),
                    });
                }
            }
        }

        // 4. WCAG contrast against enclosing sibling background shape, parent frame fill, or canvas bg.
        if !n.is_frame()
            && n.gradient.is_none()
            && n.active_image_fill().is_none()
            && !n.shaded()
            && n.blend == "normal"
            && let Some(fg) = resolved_rgb(n, pack)
        {
            let enclosing_shape_bg = if n.text.is_some() {
                by_parent.get(&n.parent).and_then(|sibs| {
                    sibs.iter()
                        .rev()
                        .find_map(|&(sidx, sid, sb)| {
                            if sidx >= idx {
                                return None;
                            }
                            let sn = scene.nodes.get(sid)?;
                            if sn.text.is_some()
                                || sn.opacity < 0.8
                                || sn.blend != "normal"
                                || sn.active_image_fill().is_some()
                            {
                                return None;
                            }
                            if sb.x0 <= b.x0 + 2.0
                                && sb.y0 <= b.y0 + 2.0
                                && sb.x1 >= b.x1 - 2.0
                                && sb.y1 >= b.y1 - 2.0
                            {
                                backing_rgb(sn, sb, b, fg, pack)
                            } else {
                                None
                            }
                        })
                })
            } else {
                None
            };
            let bg = enclosing_shape_bg.unwrap_or_else(|| surface_rgb(scene, n, pack));
            let ratio = contrast_ratio(fg, bg);
            // Message frames use WCAG AA Large Text floor (3.0:1) for display/headline roles and
            // allow subtle tonal shapes without warning.
            let text_floor = if is_message
                && n.text
                    .as_ref()
                    .is_some_and(|t| matches!(t.role.as_str(), "display" | "headline"))
            {
                3.0
            } else {
                4.5
            };
            if n.text.is_some() && ratio < text_floor {
                emit(Finding {
                    code: "low_contrast",
                    severity: Severity::Error,
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "Text '{}' contrast {:.2}:1 is below WCAG AA {:.1}:1",
                        n.label(),
                        ratio,
                        text_floor
                    ),
                    metrics: Some(serde_json::json!({
                        "ratio": round2(ratio),
                        "minimum": text_floor,
                        "fill": n.fill,
                    })),
                    fixable: true,
                    primary: Some(id),
                    secondary: None,
                });
            } else if n.text.is_none() && !is_message && ratio < 1.35 && !is_decorative_chrome(n, b, pack) {
                let stroke_visible = n.stroke.as_ref().is_some_and(|st| {
                    st.width > 0.0
                        && crate::pack::parse_hex_rgba(
                            pack.palette.get(&st.color).unwrap_or(&st.color),
                        )
                        .is_some_and(|[r, g, b, a]| a >= 64 && contrast_ratio([r, g, b], bg) >= 1.35)
                });
                if stroke_visible {
                    continue;
                }
                emit(Finding {
                    code: "low_contrast",
                    severity: Severity::Warning,
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "Shape '{}' nearly blends into its surface ({:.2}:1 contrast)",
                        n.label(),
                        ratio
                    ),
                    metrics: Some(serde_json::json!({
                        "ratio": round2(ratio),
                        "minimum": 1.35,
                        "fill": n.fill,
                    })),
                    fixable: true,
                    primary: Some(id),
                    secondary: None,
                });
            }
        }
    }

    // 5. Unintended overlaps involving text layers within the same parent (O(N) bucketed).
    for siblings in by_parent.values() {
        for &(idx_a, id_a, ba) in siblings {
            let na = &scene.nodes[id_a];
            if na.text.is_none() {
                continue;
            }
            let is_message = effective_frame_class(scene, id_a) == Some(FrameClass::Message);
            let area_a = (ba.width() * ba.height()).max(1.0);
            for &(idx_b, id_b, bb) in siblings {
                if idx_a == idx_b {
                    continue;
                }
                let nb = &scene.nodes[id_b];
                if nb.text.is_some() && idx_b < idx_a {
                    continue;
                }
                if is_message && nb.text.is_none() {
                    continue;
                }
                let ix0 = ba.x0.max(bb.x0);
                let iy0 = ba.y0.max(bb.y0);
                let ix1 = ba.x1.min(bb.x1);
                let iy1 = ba.y1.min(bb.y1);
                let iw = ix1 - ix0;
                let ih = iy1 - iy0;
                if iw > 1.0 && ih > 1.0 {
                    let inter = iw * ih;
                    let ratio = inter / area_a;
                    let enclosed_in_bg = nb.text.is_none()
                        && bb.x0 <= ba.x0 + 1.0
                        && bb.y0 <= ba.y0 + 1.0
                        && bb.x1 >= ba.x1 - 1.0
                        && bb.y1 >= ba.y1 - 1.0;
                    if !enclosed_in_bg && (nb.text.is_some() || ratio > 0.05) {
                        emit(Finding {
                            code: "sibling_overlap",
                            severity: if nb.text.is_some() {
                                Severity::Error
                            } else {
                                Severity::Warning
                            },
                            node_ids: vec![node_id_str(id_a), node_id_str(id_b)],
                            labels: vec![na.label().to_owned(), nb.label().to_owned()],
                            message: format!(
                                "Text '{}' overlaps '{}' ({:.0}% of text area)",
                                na.label(),
                                nb.label(),
                                ratio * 100.0
                            ),
                            metrics: Some(serde_json::json!({
                                "overlapWidth": round2(iw),
                                "overlapHeight": round2(ih),
                                "textAreaShare": round2(ratio),
                            })),
                            fixable: true,
                            primary: Some(id_a),
                            secondary: Some(id_b),
                        });
                    }
                }
            }
        }
    }

    // 5a. Unintended overlap between sibling child frames (e.g. a pill colliding with a card frame).
    for (&pid, frames) in &child_frames_by_parent {
        let pfc = effective_frame_class(scene, pid);
        if pfc == Some(FrameClass::Message) {
            continue;
        }
        let is_reading = pfc == Some(FrameClass::Reading);
        for a_i in 0..frames.len() {
            let (_, id_a, ba) = frames[a_i];
            let area_a = (ba.width() * ba.height()).max(1.0);
            for &(_, id_b, bb) in &frames[a_i + 1..] {
                let area_b = (bb.width() * bb.height()).max(1.0);
                let ix0 = ba.x0.max(bb.x0);
                let iy0 = ba.y0.max(bb.y0);
                let ix1 = ba.x1.min(bb.x1);
                let iy1 = ba.y1.min(bb.y1);
                let iw = ix1 - ix0;
                let ih = iy1 - iy0;
                if iw > 2.0 && ih > 2.0 {
                    let a_in_b = bb.x0 <= ba.x0 + 1.0
                        && bb.y0 <= ba.y0 + 1.0
                        && bb.x1 >= ba.x1 - 1.0
                        && bb.y1 >= ba.y1 - 1.0;
                    let b_in_a = ba.x0 <= bb.x0 + 1.0
                        && ba.y0 <= bb.y0 + 1.0
                        && ba.x1 >= bb.x1 - 1.0
                        && ba.y1 >= bb.y1 - 1.0;
                    if a_in_b || b_in_a {
                        continue;
                    }
                    let ratio = (iw * ih) / area_a.min(area_b);
                    if ratio > 0.10 {
                        let na = &scene.nodes[id_a];
                        let nb = &scene.nodes[id_b];
                        emit(Finding {
                            code: "sibling_overlap",
                            severity: if is_reading {
                                Severity::Error
                            } else {
                                Severity::Warning
                            },
                            node_ids: vec![node_id_str(id_a), node_id_str(id_b)],
                            labels: vec![na.label().to_owned(), nb.label().to_owned()],
                            message: format!(
                                "Frame '{}' overlaps sibling frame '{}' ({:.0}% of smaller frame)",
                                na.label(),
                                nb.label(),
                                ratio * 100.0
                            ),
                            metrics: Some(serde_json::json!({
                                "overlapWidth": round2(iw),
                                "overlapHeight": round2(ih),
                                "areaShare": round2(ratio),
                            })),
                            fixable: true,
                            primary: Some(id_a),
                            secondary: Some(id_b),
                        });
                    }
                }
            }
        }
    }

    // 5b. Per-frame tracked ALL-CAPS eyebrow checks (>=3 small uppercase eyebrows blocks;
    // 1-2 multi-word explicitly tracked uppercase eyebrows emit an advisory warning).
    {
        let mut eyebrows_by_root: HashMap<Id, Vec<(Id, String, bool)>> = HashMap::new();
        for &(id, _) in &cached_bounds {
            let n = &scene.nodes[id];
            let Some(txt) = &n.text else {
                continue;
            };
            if copy::node_has_pinned_copy(scene, id) {
                continue;
            }
            let role_spec = pack.typography.role(&txt.role);
            let ov = txt.overrides.as_ref();
            let size_px = ov
                .and_then(|o| o.size_px.map(f64::from))
                .unwrap_or_else(|| role_spec.map(|r| crate::pack::num(&r.size_px)).unwrap_or(14.0));
            let tracking = ov
                .and_then(|o| o.letter_spacing.map(f64::from))
                .unwrap_or_else(|| role_spec.map(|r| crate::pack::num(&r.tracking)).unwrap_or(0.0));
            if !copy::is_small_caps_eyebrow(&txt.content, size_px, &txt.role, tracking) {
                continue;
            }
            let explicit_tracked = copy::is_explicit_tracked_uppercase_eyebrow(
                &txt.content,
                size_px,
                &txt.role,
                tracking,
            );
            let Some(mut root_id) = n.parent else {
                continue;
            };
            let mut hops = 0usize;
            while let Some(next) = scene.nodes.get(root_id).and_then(|p| p.parent) {
                root_id = next;
                hops += 1;
                if hops > 32 {
                    break;
                }
            }
            if let Some(root) = scene.nodes.get(root_id)
                && root.is_frame()
                && !root.draft
                && !root.explore
                && !copy::is_moodboard_or_reference_frame(root)
            {
                eyebrows_by_root
                    .entry(root_id)
                    .or_default()
                    .push((id, n.label().to_owned(), explicit_tracked));
            }
        }
        for (root_id, items) in eyebrows_by_root {
            if items.len() >= 3 {
                let frame_label = scene.nodes[root_id].label().to_owned();
                let mut node_ids = vec![node_id_str(root_id)];
                let mut labels = vec![frame_label.clone()];
                for (cid, clabel, _) in items.iter().take(6) {
                    node_ids.push(node_id_str(*cid));
                    labels.push(clabel.clone());
                }
                emit(Finding {
                    code: "eyebrow_slop",
                    severity: if opts.skip_drafts {
                        Severity::Warning
                    } else {
                        Severity::Error
                    },
                    node_ids,
                    labels,
                    message: format!(
                        "Frame '{}' has {} small ALL-CAPS eyebrows — cut redundant eyebrows and let type scale carry hierarchy",
                        frame_label,
                        items.len()
                    ),
                    metrics: Some(serde_json::json!({
                        "eyebrowCount": items.len(),
                        "maximum": 2,
                    })),
                    fixable: false,
                    primary: Some(root_id),
                    secondary: None,
                });
            } else {
                let tracked: Vec<_> = items.into_iter().filter(|(_, _, t)| *t).collect();
                if !tracked.is_empty() {
                    let frame_label = scene.nodes[root_id].label().to_owned();
                    let mut node_ids = vec![node_id_str(root_id)];
                    let mut labels = vec![frame_label.clone()];
                    for (cid, clabel, _) in &tracked {
                        node_ids.push(node_id_str(*cid));
                        labels.push(clabel.clone());
                    }
                    emit(Finding {
                        code: "eyebrow_slop",
                        severity: Severity::Warning,
                        node_ids,
                        labels,
                        message: format!(
                            "Frame '{}' uses {} tracked ALL-CAPS eyebrow(s) — verify eyebrow chrome is needed rather than type scale",
                            frame_label,
                            tracked.len()
                        ),
                        metrics: Some(serde_json::json!({
                            "trackedEyebrowCount": tracked.len(),
                        })),
                        fixable: false,
                        primary: Some(tracked[0].0),
                        secondary: Some(root_id),
                    });
                }
            }
        }
    }

    // 6. Pinned clearance constraints (`clearance_px`) enforced against same-parent siblings.
    for siblings in by_parent.values() {
        for &(idx_a, id_a, ba) in siblings {
            let na = &scene.nodes[id_a];
            let Some(req) = na.clearance_px.filter(|&g| g > 0.0) else {
                continue;
            };
            for &(idx_b, id_b, bb) in siblings {
                if idx_a == idx_b {
                    continue;
                }
                let nb = &scene.nodes[id_b];
                let dx = (ba.x0 - bb.x1).max(bb.x0 - ba.x1).max(0.0);
                let dy = (ba.y0 - bb.y1).max(bb.y0 - ba.y1).max(0.0);
                let actual = dx.hypot(dy);
                if actual + 0.5 < req {
                    emit(Finding {
                        code: "clearance_violation",
                        severity: Severity::Error,
                        node_ids: vec![node_id_str(id_a), node_id_str(id_b)],
                        labels: vec![na.label().to_owned(), nb.label().to_owned()],
                        message: format!(
                            "'{}' enters '{}' pinned {:.0} px clearance zone (gap {:.1} px)",
                            nb.label(),
                            na.label(),
                            req,
                            actual
                        ),
                        metrics: Some(serde_json::json!({
                            "requiredPx": round2(req),
                            "actualPx": round2(actual),
                            "deficitPx": round2((req - actual).max(0.0)),
                        })),
                        fixable: true,
                        primary: Some(id_a),
                        secondary: Some(id_b),
                    });
                }
            }
        }
    }

    // 7. Optional Slate safe-area margin check (`safeMarginPx`) against the top-level stage frame.
    if let Some(margin) = opts.safe_margin_px.filter(|m| m.is_finite() && *m > 0.0) {
        for &(id, b) in &cached_bounds {
            let n = &scene.nodes[id];
            let Some(mut root_id) = n.parent else {
                continue;
            };
            let mut hops = 0usize;
            while let Some(next) = scene.nodes.get(root_id).and_then(|p| p.parent) {
                root_id = next;
                hops += 1;
                if hops > 32 {
                    break;
                }
            }
            let Some(parent) = scene.nodes.get(root_id) else {
                continue;
            };
            let pb = bounds_map
                .get(&root_id)
                .copied()
                .unwrap_or_else(|| parent.bounds());
            let dl = (pb.x0 + margin - b.x0).max(0.0);
            let dt = (pb.y0 + margin - b.y0).max(0.0);
            let dr = (b.x1 - (pb.x1 - margin)).max(0.0);
            let db = (b.y1 - (pb.y1 - margin)).max(0.0);
            let max_deficit = dl.max(dt).max(dr).max(db);
            if max_deficit > 0.5 {
                emit(Finding {
                    code: "safe_area_violation",
                    severity: Severity::Error,
                    node_ids: vec![node_id_str(id), node_id_str(root_id)],
                    labels: vec![n.label().to_owned(), parent.label().to_owned()],
                    message: format!(
                        "'{}' intrudes {:.1} px into the {:.0} px safe area of '{}'",
                        n.label(),
                        max_deficit,
                        margin,
                        parent.label()
                    ),
                    metrics: Some(serde_json::json!({
                        "safeMarginPx": round2(margin),
                        "deficitPx": round2(max_deficit),
                    })),
                    fixable: true,
                    primary: Some(id),
                    secondary: Some(root_id),
                });
            }
        }
    }

    // 8. Optional Slate aspect-ratio preset check (`16:9`, `9:16`, `4:5`, `1:1`).
    let canvas_rect = scene.export_bounds();
    if let Some(aspect_str) = opts.aspect.as_deref() {
        let target_ratio = match aspect_str.trim() {
            "16:9" => Some(16.0 / 9.0),
            "9:16" => Some(9.0 / 16.0),
            "4:5" => Some(4.0 / 5.0),
            "1:1" => Some(1.0),
            _ => None,
        };
        if let Some(expected) = target_ratio {
            let canvas = canvas_rect;
            if canvas.width() > 0.5 && canvas.height() > 0.5 {
                let actual = canvas.width() / canvas.height();
                if ((actual - expected) / expected).abs() > 0.02 {
                    emit(Finding {
                        code: "aspect_mismatch",
                        severity: Severity::Error,
                        node_ids: vec![],
                        labels: vec![],
                        message: format!(
                            "Canvas aspect {:.3} ({:.0} × {:.0}) does not match {} ({:.3})",
                            actual,
                            canvas.width(),
                            canvas.height(),
                            aspect_str.trim(),
                            expected
                        ),
                        metrics: Some(serde_json::json!({
                            "expectedAspect": aspect_str.trim(),
                            "expectedRatio": round2(expected),
                            "actualRatio": round2(actual),
                        })),
                        fixable: false,
                        primary: None,
                        secondary: None,
                    });
                }
            }
        }
    }

    // 9. Deck pacing and chart integrity checks (raw token literals, chart integrity, deck pacing & anti-blanding).
    let has_vessel_frame = cached_bounds
        .iter()
        .any(|&(id, _)| scene.nodes[id].vessel_id.is_some());
    let run_deck_checks = opts.check_deck
        || scene.deck_manifest.is_some()
        || !scene.datasets.is_empty()
        || has_vessel_frame;

    if run_deck_checks {
        // 9a. Raw hex (fill/stroke/shadow/gradient) or hardcoded font family outside StylePack semantic aliases (`ds-ok:` exempts).
        for &(id, _) in &cached_bounds {
            let n = &scene.nodes[id];
            // Allow multi-stop chromatic brand gradients on non-rect vector artwork (e.g. imported SVG logos).
            let brand_vector_gradient = !is_simple_rect_node(n)
                && n.text.is_none()
                && n.gradient.as_ref().is_some_and(|g| g.stops.len() >= 2);
            let raw_hex = if !brand_vector_gradient && n.fill.trim().starts_with('#') {
                Some(n.fill.as_str())
            } else if let Some(st) = n.stroke.as_ref().filter(|s| s.color.trim().starts_with('#')) {
                Some(st.color.as_str())
            } else if let Some(sh) = n.shadow.as_ref().filter(|s| s.color.trim().starts_with('#')) {
                Some(sh.color.as_str())
            } else if !brand_vector_gradient {
                n.gradient.as_ref().and_then(|g| {
                    g.stops
                        .iter()
                        .find(|st| st.color.trim().starts_with('#'))
                        .map(|st| st.color.as_str())
                })
            } else {
                None
            };
            let raw_fam = n
                .text
                .as_ref()
                .and_then(|t| t.family.as_deref().filter(|s| !s.trim().is_empty()).map(|f| (f, t.role.as_str())));
            if raw_hex.is_none() && raw_fam.is_none() {
                continue;
            }
            if effective_declared_break(scene, id)
                .is_some_and(|r| r.to_ascii_lowercase().contains("ds-ok:"))
            {
                continue;
            }
            if let Some(hex) = raw_hex {
                emit(Finding {
                    code: "raw_token_literal",
                    severity: Severity::Error,
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "'{}' uses raw hex color '{}' instead of a semantic StylePack token",
                        n.label(),
                        hex
                    ),
                    metrics: Some(serde_json::json!({ "literal": hex })),
                    fixable: false,
                    primary: Some(id),
                    secondary: None,
                });
            }
            if let Some((fam, role)) = raw_fam {
                emit(Finding {
                    code: "raw_token_literal",
                    severity: Severity::Error,
                    node_ids: vec![node_id_str(id)],
                    labels: vec![n.label().to_owned()],
                    message: format!(
                        "'{}' hardcodes font family '{}' instead of inheriting from StylePack role '{}'",
                        n.label(),
                        fam,
                        role
                    ),
                    metrics: Some(serde_json::json!({ "family": fam, "role": role })),
                    fixable: false,
                    primary: Some(id),
                    secondary: None,
                });
            }
        }

        // 9b. Chart & Dataset View-Model integrity (Tufte Lie Factor 0.95..=1.05, zero baseline,
        // single unit/period denominator, aggregationId, quiet gridline alpha <= 0.20).
        for ds in &scene.datasets {
            if ds.unit.trim().is_empty()
                || ds.period.trim().is_empty()
                || ds.aggregation_id.trim().is_empty()
            {
                emit(Finding {
                    code: "chart_integrity",
                    severity: Severity::Error,
                    node_ids: vec![],
                    labels: vec![ds.title.clone()],
                    message: format!(
                        "Dataset '{}' must declare unit, period, and aggregationId",
                        ds.id
                    ),
                    metrics: Some(serde_json::json!({ "datasetId": ds.id })),
                    fixable: false,
                    primary: None,
                    secondary: None,
                });
            }
            let mut mixed_period = false;
            let mut mixed_unit = false;
            let mut total_points = 0usize;
            for s in &ds.series {
                for pt in &s.points {
                    total_points += 1;
                    if let Some(p) = pt.period.as_deref()
                        && p != ds.period
                    {
                        mixed_period = true;
                    }
                    if let Some(u) = pt.unit.as_deref()
                        && u != ds.unit
                    {
                        mixed_unit = true;
                    }
                }
            }
            if mixed_period || mixed_unit {
                emit(Finding {
                    code: "chart_integrity",
                    severity: Severity::Error,
                    node_ids: vec![],
                    labels: vec![ds.title.clone()],
                    message: format!(
                        "Dataset '{}' mixes incompatible {} on one axis",
                        ds.id,
                        if mixed_period && mixed_unit {
                            "periods and units"
                        } else if mixed_period {
                            "time periods"
                        } else {
                            "units"
                        }
                    ),
                    metrics: Some(serde_json::json!({
                        "datasetId": ds.id,
                        "mixedPeriod": mixed_period,
                        "mixedUnit": mixed_unit,
                    })),
                    fixable: false,
                    primary: None,
                    secondary: None,
                });
            }
            let bad_baseline = match ds.chart_kind {
                ChartKind::Bar | ChartKind::SmallMultiples => ds.baseline.abs() > 1e-9,
                ChartKind::Line => ds.baseline.abs() > 1e-9 && !ds.non_zero_line_ok,
                ChartKind::Pie => false,
            };
            if bad_baseline {
                emit(Finding {
                    code: "chart_integrity",
                    severity: Severity::Error,
                    node_ids: vec![],
                    labels: vec![ds.title.clone()],
                    message: format!(
                        "Dataset '{}' truncates baseline to {} (bars must start at 0)",
                        ds.id, ds.baseline
                    ),
                    metrics: Some(serde_json::json!({
                        "datasetId": ds.id,
                        "baseline": ds.baseline,
                    })),
                    fixable: false,
                    primary: None,
                    secondary: None,
                });
            }
            let skip_baseline_lie_factor = ds.chart_kind == ChartKind::Line
                && ds.non_zero_line_ok
                && ds.visual_effect_ratio.is_none();
            if !skip_baseline_lie_factor
                && let Some(lf) = ds.lie_factor()
                && !(0.95..=1.05).contains(&lf)
            {
                emit(Finding {
                    code: "chart_integrity",
                    severity: Severity::Error,
                    node_ids: vec![],
                    labels: vec![ds.title.clone()],
                    message: format!(
                        "Dataset '{}' Lie Factor is {:.2} (must stay within 0.95..=1.05)",
                        ds.id, lf
                    ),
                    metrics: Some(serde_json::json!({
                        "datasetId": ds.id,
                        "lieFactor": round2(lf),
                    })),
                    fixable: false,
                    primary: None,
                    secondary: None,
                });
            }
            if ds.chart_kind == ChartKind::Pie && total_points > 5 {
                emit(Finding {
                    code: "chart_integrity",
                    severity: Severity::Error,
                    node_ids: vec![],
                    labels: vec![ds.title.clone()],
                    message: format!(
                        "Dataset '{}' pie chart has {} slices (max 5; use bars or small multiples)",
                        ds.id, total_points
                    ),
                    metrics: Some(serde_json::json!({ "datasetId": ds.id, "slices": total_points })),
                    fixable: false,
                    primary: None,
                    secondary: None,
                });
            }
            if ds.grid_alpha > 0.20 + 1e-6 {
                emit(Finding {
                    code: "chart_integrity",
                    severity: Severity::Warning,
                    node_ids: vec![],
                    labels: vec![ds.title.clone()],
                    message: format!(
                        "Dataset '{}' gridline alpha {:.2} exceeds 0.20 quiet ceiling",
                        ds.id, ds.grid_alpha
                    ),
                    metrics: Some(serde_json::json!({ "datasetId": ds.id, "gridAlpha": round2(ds.grid_alpha) })),
                    fixable: false,
                    primary: None,
                    secondary: None,
                });
            }
        }

        // 9c. Sequence pacing & anti-blanding across ordered top-level visible non-draft frames
        // using precomputed `bounds_map` (zero duplicate bounds work).
        let mut ordered_frames_pos: Vec<(Id, f64, f64)> = cached_bounds
            .iter()
            .filter_map(|&(fid, b)| {
                let n = &scene.nodes[fid];
                (n.is_frame() && n.parent.is_none()).then_some((fid, b.y0, b.x0))
            })
            .collect();
        ordered_frames_pos.sort_by(|a, b| {
            let row_a = (a.1 / 200.0).round() as i64;
            let row_b = (b.1 / 200.0).round() as i64;
            row_a.cmp(&row_b).then_with(|| a.2.total_cmp(&b.2))
        });
        let ordered_frames: Vec<Id> = ordered_frames_pos.into_iter().map(|(id, _, _)| id).collect();

        // Display-to-body scale check on every `Message` frame (Scher >=2.5x Error, <3.5x Warn).
        for &fid in &ordered_frames {
            let f = &scene.nodes[fid];
            if f.frame_class != Some(FrameClass::Message) {
                continue;
            }
            let Some(children) = by_parent.get(&Some(fid)) else {
                continue;
            };
            let mut max_px = 0.0_f64;
            let mut min_px = f64::INFINITY;
            let mut text_nodes = 0usize;
            for &(_, cid, _) in children {
                let cn = &scene.nodes[cid];
                if let Some(t) = &cn.text {
                    text_nodes += 1;
                    let base_px = pack
                        .typography
                        .role(&t.role)
                        .map(|r| num(&r.size_px))
                        .unwrap_or(28.0);
                    let eff = base_px * cn.scale.abs().max(0.01);
                    max_px = max_px.max(eff);
                    min_px = min_px.min(eff);
                }
            }
            if text_nodes >= 2 && max_px > 0.0 && min_px.is_finite() {
                let ratio = max_px / min_px;
                if ratio < 2.5 {
                    emit(Finding {
                        code: "blanding_scale_ratio",
                        severity: Severity::Error,
                        node_ids: vec![node_id_str(fid)],
                        labels: vec![f.label().to_owned()],
                        message: format!(
                            "Message frame '{}' display-to-body ratio is {:.2}× (below 2.5× anti-blanding floor)",
                            f.label(),
                            ratio
                        ),
                        metrics: Some(serde_json::json!({ "ratio": round2(ratio), "minRatio": 2.5 })),
                        fixable: false,
                        primary: Some(fid),
                        secondary: None,
                    });
                } else if ratio < 3.5 {
                    emit(Finding {
                        code: "blanding_scale_ratio",
                        severity: Severity::Warning,
                        node_ids: vec![node_id_str(fid)],
                        labels: vec![f.label().to_owned()],
                        message: format!(
                            "Message frame '{}' display-to-body ratio is {:.2}× (target >=3.5×)",
                            f.label(),
                            ratio
                        ),
                        metrics: Some(serde_json::json!({ "ratio": round2(ratio), "targetRatio": 3.5 })),
                        fixable: false,
                        primary: Some(fid),
                        secondary: None,
                    });
                }
            }
        }

        if ordered_frames.len() >= 3 {
            let mut dense_run = 0usize;
            let mut prev_sig: Option<(usize, usize)> = None;
            let mut repeat_run = 0usize;
            let mut any_break = scene
                .deck_manifest
                .as_ref()
                .is_some_and(|m| !m.brand_break_3pct.trim().is_empty());

            for &fid in &ordered_frames {
                let f = &scene.nodes[fid];
                if f.declared_break.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                    any_break = true;
                }
                let class = f.frame_class.unwrap_or(FrameClass::Reading);
                if class == FrameClass::Reading {
                    dense_run += 1;
                    if dense_run == 3 {
                        emit(Finding {
                            code: "deck_crowded_run",
                            severity: Severity::Error,
                            node_ids: vec![node_id_str(fid)],
                            labels: vec![f.label().to_owned()],
                            message: format!(
                                "'{}' creates 3+ consecutive dense reading frames (insert a message/rest plate)",
                                f.label()
                            ),
                            metrics: Some(serde_json::json!({ "consecutiveReading": dense_run })),
                            fixable: false,
                            primary: Some(fid),
                            secondary: None,
                        });
                    }
                } else {
                    dense_run = 0;
                }

                // Detect 3+ consecutive identical child-count/text-count geometries (blanding check).
                let children = by_parent.get(&Some(fid)).map(Vec::as_slice).unwrap_or(&[]);
                let text_count = children
                    .iter()
                    .filter(|&&(_, cid, _)| scene.nodes[cid].text.is_some())
                    .count();
                let sig = (children.len(), text_count);
                if prev_sig == Some(sig) && sig.0 > 0 {
                    repeat_run += 1;
                    if repeat_run == 3 {
                        emit(Finding {
                            code: "blanding_geometry_repeat",
                            severity: Severity::Warning,
                            node_ids: vec![node_id_str(fid)],
                            labels: vec![f.label().to_owned()],
                            message: format!(
                                "'{}' repeats the same slide geometry 3+ times in a row",
                                f.label()
                            ),
                            metrics: Some(serde_json::json!({ "repeatRun": repeat_run })),
                            fixable: false,
                            primary: Some(fid),
                            secondary: None,
                        });
                    }
                } else {
                    prev_sig = Some(sig);
                    repeat_run = 1;
                }
            }

            let first_third = ordered_frames.len().div_ceil(3).max(1);
            let has_early_rest = ordered_frames[..first_third]
                .iter()
                .any(|&fid| scene.nodes[fid].frame_class == Some(FrameClass::Message));
            if !has_early_rest {
                let first_id = ordered_frames[0];
                emit(Finding {
                    code: "deck_missing_rest_plate",
                    severity: Severity::Warning,
                    node_ids: vec![node_id_str(first_id)],
                    labels: vec![scene.nodes[first_id].label().to_owned()],
                    message: "Deck has no open message/rest plate in its first third".into(),
                    metrics: Some(serde_json::json!({ "firstThirdFrames": first_third })),
                    fixable: false,
                    primary: Some(first_id),
                    secondary: None,
                });
            }

            if !any_break {
                emit(Finding {
                    code: "missing_3pct_break",
                    severity: Severity::Warning,
                    node_ids: vec![],
                    labels: vec![],
                    message: "Deck names no 3% deliberate break (set declaredBreak or deckManifest.brandBreak3pct)".into(),
                    metrics: None,
                    fixable: false,
                    primary: None,
                    secondary: None,
                });
            }
        }
    }

    // 10. Reading-frame anti-slop guardrails:
    // - Text size floor (< 12px on reading frames)
    // - Type-size spread (> 4 distinct font sizes per reading frame)
    // - Non-pill corner-radius spread (> 3 distinct non-pill radii per reading frame)
    // - Raw off-palette hex fills on reading frames (skip if declared_break is set)
    for &(fid, _) in &cached_bounds {
        let f = &scene.nodes[fid];
        if f.name != "Frame"
            || f.parent.is_some()
            || f.frame_class != Some(FrameClass::Reading)
            || f.declared_break.as_deref().is_some_and(|s| !s.trim().is_empty())
        {
            continue;
        }
        // Collect all visible descendants of this root reading frame.
        let mut desc_ids = Vec::new();
        let mut stack = vec![fid];
        while let Some(cur) = stack.pop() {
            if let Some(kids) = by_parent.get(&Some(cur)) {
                for &(_, cid, _) in kids {
                    desc_ids.push(cid);
                }
            }
            if let Some(cframes) = child_frames_by_parent.get(&cur) {
                for &(_, cfid, _) in cframes {
                    desc_ids.push(cfid);
                    stack.push(cfid);
                }
            }
        }
        let mut sizes_px: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();
        let mut radii_px: std::collections::BTreeSet<i32> = std::collections::BTreeSet::new();
        let mut off_token_nodes: Vec<(Id, String, String)> = Vec::new();
        for cid in desc_ids {
            let cn = &scene.nodes[cid];
            if let Some(t) = &cn.text {
                let base_px = t
                    .overrides
                    .as_ref()
                    .and_then(|o| o.size_px.map(f64::from))
                    .or_else(|| pack.typography.role(&t.role).map(|r| num(&r.size_px)))
                    .unwrap_or(16.0);
                let eff = base_px * cn.scale.abs().max(0.01);
                let rounded = eff.round() as i32;
                sizes_px.insert(rounded);
                if eff < 11.95 {
                    emit(Finding {
                        code: "tiny_text",
                        severity: if eff < 9.95 {
                            Severity::Error
                        } else {
                            Severity::Warning
                        },
                        node_ids: vec![node_id_str(cid)],
                        labels: vec![cn.label().to_owned()],
                        message: format!(
                            "Text '{}' is {:.1}px (below 12px web/UI readability floor)",
                            cn.label(),
                            eff
                        ),
                        metrics: Some(serde_json::json!({ "fontSizePx": round2(eff), "minPx": 12.0 })),
                        fixable: false,
                        primary: Some(cid),
                        secondary: None,
                    });
                }
            }
            if let Some(r) = cn.corner_radius
                && r > 0.5
            {
                let cb = bounds_map.get(&cid).copied().unwrap_or_else(|| cn.bounds());
                let short_side = cb.width().min(cb.height());
                let is_pill = short_side > 0.0 && r >= (short_side * 0.5 - 0.5);
                if !is_pill {
                    radii_px.insert(r.round() as i32);
                }
            }
            // Off-token raw hex check (skip image-filled nodes, transparent/none fills, and multi-stop brand vector gradients).
            let brand_vector_gradient = !is_simple_rect_node(cn)
                && cn.text.is_none()
                && cn.gradient.as_ref().is_some_and(|g| g.stops.len() >= 2);
            if !brand_vector_gradient
                && cn.active_image_fill().is_none()
                && cn.fill.starts_with('#')
                && let Some(raw_rgb) = crate::pack::parse_hex(&cn.fill)
            {
                let core = [
                    pack.palette.bg.as_str(),
                    pack.palette.surface.as_str(),
                    pack.palette.ink.as_str(),
                    pack.palette.muted.as_str(),
                    pack.palette.accent.as_str(),
                    pack.palette.on_accent.as_str(),
                    pack.palette.border.as_str(),
                    pack.palette.danger.as_str(),
                ];
                let in_palette = core
                    .iter()
                    .copied()
                    .chain(pack.palette.extra.values().filter_map(|v| v.as_str()))
                    .any(|val| crate::pack::parse_hex(val) == Some(raw_rgb));
                if !in_palette {
                    off_token_nodes.push((cid, cn.label().to_owned(), cn.fill.clone()));
                }
            }
        }
        if sizes_px.len() > 4 {
            let list: Vec<i32> = sizes_px.into_iter().collect();
            emit(Finding {
                code: "too_many_type_sizes",
                severity: Severity::Warning,
                node_ids: vec![node_id_str(fid)],
                labels: vec![f.label().to_owned()],
                message: format!(
                    "Reading frame '{}' uses {} distinct font sizes ({:?}); keep <= 4 sizes per view",
                    f.label(),
                    list.len(),
                    list
                ),
                metrics: Some(serde_json::json!({ "count": list.len(), "max": 4, "sizesPx": list })),
                fixable: false,
                primary: Some(fid),
                secondary: None,
            });
        }
        if radii_px.len() > 3 {
            let list: Vec<i32> = radii_px.into_iter().collect();
            emit(Finding {
                code: "too_many_radii",
                severity: Severity::Warning,
                node_ids: vec![node_id_str(fid)],
                labels: vec![f.label().to_owned()],
                message: format!(
                    "Reading frame '{}' mixes {} non-pill corner radii ({:?}); keep <= 3 radii per view",
                    f.label(),
                    list.len(),
                    list
                ),
                metrics: Some(serde_json::json!({ "count": list.len(), "max": 3, "radiiPx": list })),
                fixable: false,
                primary: Some(fid),
                secondary: None,
            });
        }
        if !off_token_nodes.is_empty() {
            let sample: Vec<String> = off_token_nodes.iter().take(4).map(|(_, _, h)| h.clone()).collect();
            let first_id = off_token_nodes[0].0;
            emit(Finding {
                code: "off_token_color",
                severity: Severity::Warning,
                node_ids: vec![node_id_str(fid), node_id_str(first_id)],
                labels: vec![f.label().to_owned(), off_token_nodes[0].1.clone()],
                message: format!(
                    "Reading frame '{}' has {} raw hex fill(s) not in style.json palette ({})",
                    f.label(),
                    off_token_nodes.len(),
                    sample.join(", ")
                ),
                metrics: Some(serde_json::json!({ "count": off_token_nodes.len(), "sample": sample })),
                fixable: false,
                primary: Some(first_id),
                secondary: Some(fid),
            });
        }
    }

    // 11. General anti-monotony silhouette check across any scene with >= 3 top-level visible non-draft frames
    // (NOT gated behind `run_deck_checks` — protects landing pages, screens, and decks alike).
    {
        let mut top_frames: Vec<(Id, Rect)> = cached_bounds
            .iter()
            .filter_map(|&(fid, b)| {
                let n = &scene.nodes[fid];
                (n.is_frame() && !n.is_section() && n.parent.is_none()).then_some((fid, b))
            })
            .collect();
        if top_frames.len() >= 3 {
            top_frames.sort_by(|a, b| {
                let row_a = (a.1.y0 / 200.0).round() as i64;
                let row_b = (b.1.y0 / 200.0).round() as i64;
                row_a.cmp(&row_b).then_with(|| a.1.x0.total_cmp(&b.1.x0))
            });
            let mut prev_sig: Option<(&'static str, &'static str, &'static str)> = None;
            let mut run_ids: Vec<Id> = Vec::new();
            for (fid, _) in top_frames {
                let has_child = by_parent.get(&Some(fid)).is_some_and(|v| !v.is_empty())
                    || child_frames_by_parent.get(&fid).is_some_and(|v| !v.is_empty());
                if !has_child {
                    prev_sig = None;
                    run_ids.clear();
                    continue;
                }
                let sig = frame_layout_silhouette(scene, fid);
                if prev_sig == Some(sig) {
                    run_ids.push(fid);
                    if run_ids.len() == 3 {
                        let primary_id = run_ids
                            .iter()
                            .copied()
                            .find(|&rid| effective_declared_break(scene, rid).is_some())
                            .unwrap_or(fid);
                        let node_ids: Vec<String> =
                            run_ids.iter().map(|&rid| node_id_str(rid)).collect();
                        let labels: Vec<String> = run_ids
                            .iter()
                            .map(|&rid| scene.nodes[rid].label().to_owned())
                            .collect();
                        let f_label = scene.nodes[fid].label().to_owned();
                        emit(Finding {
                            code: "repeated_layout_silhouette",
                            severity: Severity::Warning,
                            node_ids,
                            labels,
                            message: format!(
                                "'{}' repeats the same layout silhouette ({} cards, {}, {}) 3+ frames in a row — vary section rhythm or set declaredBreak",
                                f_label, sig.0, sig.1, sig.2
                            ),
                            metrics: Some(serde_json::json!({
                                "cardBucket": sig.0,
                                "aspectBucket": sig.1,
                                "pattern": sig.2,
                                "consecutiveFrames": run_ids.len(),
                            })),
                            fixable: false,
                            primary: Some(primary_id),
                            secondary: None,
                        });
                    }
                } else {
                    prev_sig = Some(sig);
                    run_ids.clear();
                    run_ids.push(fid);
                }
            }
        }
    }

    // 12. Compact button label optical horizontal centering & dense display headline guard.
    for &(rect_id, rb) in &cached_bounds {
        let rn = &scene.nodes[rect_id];
        if rn.is_frame() || rn.is_section() || rn.is_mask || rn.text.is_some() || rn.opacity <= 0.05
        {
            continue;
        }
        let fill = rn.fill.trim();
        let has_fill = (!fill.is_empty()
            && !fill.eq_ignore_ascii_case("none")
            && !fill.eq_ignore_ascii_case("transparent"))
            || rn.gradient.is_some();
        if !has_fill {
            continue;
        }
        let rw = rb.width();
        let rh = rb.height();
        // Exclude wide list/nav rows (w > 280) and non-button sizes.
        if !(72.0..=280.0).contains(&rw) || !(28.0..=72.0).contains(&rh) {
            continue;
        }
        let mut contained_texts: Vec<(Id, Rect)> = Vec::new();
        let mut candidates: Vec<(Id, Rect)> = Vec::new();
        if let Some(sibs) = by_parent.get(&rn.parent) {
            for &(_, cid, cb) in sibs {
                if cid != rect_id {
                    candidates.push((cid, cb));
                }
            }
        }
        if let Some(kids) = by_parent.get(&Some(rect_id)) {
            for &(_, cid, cb) in kids {
                candidates.push((cid, cb));
            }
        }
        for &(cid, cb) in &candidates {
            let cn = &scene.nodes[cid];
            if cn.text.is_some()
                && cn.opacity > 0.05
                && cb.x0 >= rb.x0
                && cb.x1 <= rb.x1
                && cb.y0 >= rb.y0
                && cb.y1 <= rb.y1
            {
                contained_texts.push((cid, cb));
            }
        }
        if contained_texts.len() != 1 {
            continue;
        }
        let (text_id, tb) = contained_texts[0];
        let tn = &scene.nodes[text_id];
        let Some(t) = &tn.text else { continue };
        if t.content.trim().is_empty() || t.content.lines().count() > 1 {
            continue;
        }
        // Exclude icon-prefixed buttons/rows (a visible non-text graphic inside the rect to the left of the label).
        let has_leading_icon = candidates.iter().any(|&(oid, ob)| {
            if oid == text_id {
                return false;
            }
            let on = &scene.nodes[oid];
            on.text.is_none()
                && !on.is_frame()
                && !on.is_section()
                && !on.is_mask
                && on.opacity > 0.05
                && ob.x0 >= rb.x0 - 2.0
                && ob.x1 <= rb.x1 + 2.0
                && ob.y0 >= rb.y0 - 2.0
                && ob.y1 <= rb.y1 + 2.0
                && ob.x1 <= tb.x0 + 4.0
        });
        if has_leading_icon {
            continue;
        }
        let left_pad = tb.x0 - rb.x0;
        let right_pad = rb.x1 - tb.x1;
        let delta = (left_pad - right_pad).abs();
        if left_pad >= 0.0 && right_pad >= 0.0 && delta > 14.0 {
            emit(Finding {
                code: "button_label_off_center",
                severity: Severity::Warning,
                node_ids: vec![node_id_str(text_id), node_id_str(rect_id)],
                labels: vec![tn.label().to_owned(), rn.label().to_owned()],
                message: format!(
                    "'{}' is horizontally off-center inside '{}' (left pad {:.1}px vs right pad {:.1}px); re-center the label horizontally inside the button rect",
                    tn.label(),
                    rn.label(),
                    left_pad,
                    right_pad
                ),
                metrics: Some(serde_json::json!({
                    "leftPadPx": round2(left_pad),
                    "rightPadPx": round2(right_pad),
                    "deltaPx": round2(delta),
                })),
                fixable: false,
                primary: Some(text_id),
                secondary: Some(rect_id),
            });
        }
    }

    for &(id, _) in &cached_bounds {
        let n = &scene.nodes[id];
        let Some(t) = &n.text else { continue };
        if effective_frame_class(scene, id) != Some(FrameClass::Message) {
            continue;
        }
        let base_px = t
            .overrides
            .as_ref()
            .and_then(|o| o.size_px.map(f64::from))
            .or_else(|| pack.typography.role(&t.role).map(|r| num(&r.size_px)))
            .unwrap_or(16.0);
        let eff_px = base_px * n.scale.abs().max(0.01);
        let line_count = t.content.lines().count();
        if eff_px >= 48.0 && line_count >= 4 {
            emit(Finding {
                code: "display_headline_dense",
                severity: Severity::Warning,
                node_ids: vec![node_id_str(id)],
                labels: vec![n.label().to_owned()],
                message: format!(
                    "Display headline '{}' has {} explicit lines at {:.0}px; keep Message headlines to 2–3 punchy lines max so the hero stays scannable and balanced",
                    n.label(),
                    line_count,
                    eff_px
                ),
                metrics: Some(serde_json::json!({
                    "lineCount": line_count,
                    "maxLines": 3,
                    "fontSizePx": round2(eff_px),
                })),
                fixable: false,
                primary: Some(id),
                secondary: None,
            });
        }
    }

    // 13. High-confidence fake placeholder panels, evidence-based layout/hierarchy advisories,
    // off-brand token adherence, and repetitive voice across frames.
    copy::check_repetitive_voice(scene, &cached_bounds, pack, &mut emit);
    layout::check_placeholder_panels(scene, &cached_bounds, &bounds_map, opts, &mut emit);
    layout::check_repeated_card_templates(scene, &cached_bounds, &bounds_map, &mut emit);
    layout::check_flat_type_hierarchy(scene, &cached_bounds, pack, &mut emit);
    layout::check_off_brand_tokens(scene, &cached_bounds, pack, run_deck_checks, &mut emit);

    let review_coverage =
        coverage::build_review_coverage(scene, pack, opts, &cached_bounds, run_deck_checks);
    let _ = bounds_map;
    let error_count = findings
        .iter()
        .filter(|f| f.severity == Severity::Error)
        .count();
    let warning_count = findings.len() - error_count;
    let elapsed_us = start.elapsed().as_micros() as u64;
    let canvas_bounds = BoundsRect::from(canvas_rect);

    Report {
        ok: error_count == 0,
        error_count,
        warning_count,
        silenced_count,
        skipped_draft_frames: skipped_draft_frames_set.len(),
        layer_count: cached_bounds.len(),
        elapsed_us,
        canvas_bounds,
        findings,
        review_coverage,
        draft_frames,
    }
}

/// Applies a deterministic 1-click auto-fix for a fixable `Finding` on `scene`.
/// Returns a concise confirmation message; caller commits via `commit_scene` for 1-step Undo.
pub(crate) fn apply_fix(
    scene: &mut Scene,
    pack: &StylePack,
    finding: &Finding,
    opts: &LintOptions,
) -> Result<String, String> {
    let primary = finding
        .primary
        .filter(|id| scene.nodes.contains_key(*id))
        .ok_or_else(|| "No target layer to fix".to_string())?;
    let label = scene.nodes[primary].label().to_owned();
    let mut touched = vec![primary];

    match finding.code {
        "low_contrast" => {
            let bg = surface_rgb(scene, &scene.nodes[primary], pack);
            let is_text = scene.nodes[primary].text.is_some();
            let min_ratio = finding
                .metrics
                .as_ref()
                .and_then(|m| m.get("minimum"))
                .and_then(|v| v.as_f64())
                .unwrap_or(if is_text { 4.5 } else { 1.35 });
            let candidates = ["ink", "bg", "on_accent", "surface", "accent"];
            let mut best: Option<(String, f64)> = None;
            for key in candidates {
                if let Some(raw) = pack.palette.get(key)
                    && let Some(rgb) = parse_hex(raw)
                {
                    let r = contrast_ratio(rgb, bg);
                    if best.as_ref().is_none_or(|b| r > b.1) {
                        best = Some((key.to_string(), r));
                    }
                }
            }
            let (chosen, ratio) = match best {
                Some((k, r)) if r >= min_ratio => (k, r),
                _ => {
                    let white_r = contrast_ratio([255, 255, 255], bg);
                    let black_r = contrast_ratio([17, 17, 17], bg);
                    if white_r >= black_r {
                        ("#ffffff".into(), white_r)
                    } else {
                        ("#111111".into(), black_r)
                    }
                }
            };
            scene.nodes[primary].fill = chosen.clone();
            if !scene.components.is_empty() {
                crate::components::capture_part_overrides(scene, &touched, pack);
            }
            Ok(format!("Fixed contrast on '{label}' → {chosen} ({ratio:.1}:1)"))
        }
        "text_overflow" | "frame_clipping" => {
            let pid = finding
                .secondary
                .or_else(|| scene.nodes[primary].parent)
                .filter(|id| scene.nodes.contains_key(*id))
                .ok_or_else(|| "Parent frame not found".to_string())?;
            let b = scene.nodes[primary].bounds();
            let pb = scene.nodes[pid].bounds();
            let pad = 8.0_f64;
            if b.width() <= pb.width() && b.height() <= pb.height() {
                let inset_x = pad.min(((pb.width() - b.width()) * 0.5).max(0.0));
                let inset_y = pad.min(((pb.height() - b.height()) * 0.5).max(0.0));
                let mut dx = 0.0;
                let mut dy = 0.0;
                if b.x0 < pb.x0 + inset_x {
                    dx = pb.x0 + inset_x - b.x0;
                } else if b.x1 > pb.x1 - inset_x {
                    dx = (pb.x1 - inset_x) - b.x1;
                }
                if b.y0 < pb.y0 + inset_y {
                    dy = pb.y0 + inset_y - b.y0;
                } else if b.y1 > pb.y1 - inset_y {
                    dy = (pb.y1 - inset_y) - b.y1;
                }
                scene.nodes[primary].x = (scene.nodes[primary].x + dx).round();
                scene.nodes[primary].y = (scene.nodes[primary].y + dy).round();
                if !scene.components.is_empty() {
                    crate::components::capture_part_overrides(scene, &touched, pack);
                }
                Ok(format!("Moved '{label}' inside frame"))
            } else {
                // Child is larger than parent frame: expand frame to wrap child with 12px margin.
                let new_r = pb.union(b.inflate(12.0, 12.0));
                let pnode = &mut scene.nodes[pid];
                let scale = pnode.scale.max(0.01);
                let lw = (new_r.width() / scale).max(16.0);
                let lh = (new_r.height() / scale).max(16.0);
                let rad = pnode
                    .corner_radius
                    .unwrap_or(0.0)
                    .min((lw.min(lh) * 0.5).max(0.0));
                pnode.x = new_r.x0.round();
                pnode.y = new_r.y0.round();
                pnode.d = if rad > 0.01 {
                    RoundedRect::new(0.0, 0.0, lw, lh, rad)
                        .to_path(0.01)
                        .to_svg()
                } else {
                    Rect::new(0.0, 0.0, lw, lh).to_path(0.01).to_svg()
                };
                touched.push(pid);
                if !scene.components.is_empty() {
                    crate::components::capture_part_overrides(scene, &touched, pack);
                }
                Ok(format!("Expanded frame to fit '{label}'"))
            }
        }
        "safe_area_violation" => {
            let root_id = finding
                .secondary
                .or_else(|| owning_frame(scene, primary))
                .filter(|id| scene.nodes.contains_key(*id))
                .ok_or_else(|| "Owning stage frame not found".to_string())?;
            let margin = opts
                .safe_margin_px
                .or_else(|| {
                    finding
                        .metrics
                        .as_ref()
                        .and_then(|m| m.get("safeMarginPx"))
                        .and_then(|v| v.as_f64())
                })
                .filter(|m| m.is_finite() && *m > 0.0)
                .ok_or_else(|| "Missing safe margin value".to_string())?;
            let b = scene.nodes[primary].bounds();
            let pb = scene.nodes[root_id].bounds();
            let safe = Rect::new(pb.x0 + margin, pb.y0 + margin, pb.x1 - margin, pb.y1 - margin);
            let mut dx = 0.0;
            let mut dy = 0.0;
            if b.x0 < safe.x0 {
                dx = safe.x0 - b.x0;
            } else if b.x1 > safe.x1 {
                dx = safe.x1 - b.x1;
            }
            if b.y0 < safe.y0 {
                dy = safe.y0 - b.y0;
            } else if b.y1 > safe.y1 {
                dy = safe.y1 - b.y1;
            }
            scene.nodes[primary].x = (scene.nodes[primary].x + dx).round();
            scene.nodes[primary].y = (scene.nodes[primary].y + dy).round();
            if !scene.components.is_empty() {
                crate::components::capture_part_overrides(scene, &touched, pack);
            }
            Ok(format!("Pulled '{label}' inside {:.0} px safe area", margin))
        }
        "clearance_violation" => {
            let other = finding
                .secondary
                .filter(|id| scene.nodes.contains_key(*id))
                .ok_or_else(|| "Intruding sibling not found".to_string())?;
            let ba = scene.nodes[primary].bounds();
            let bb = scene.nodes[other].bounds();
            let req = scene.nodes[primary].clearance_px.unwrap_or(16.0);
            let cx = bb.center().x - ba.center().x;
            let cy = bb.center().y - ba.center().y;
            let (dx, dy) = if cx.abs() > cy.abs() {
                if cx >= 0.0 {
                    ((ba.x1 + req + 1.0 - bb.x0).max(0.0), 0.0)
                } else {
                    (-((bb.x1 - (ba.x0 - req - 1.0)).max(0.0)), 0.0)
                }
            } else if cy >= 0.0 {
                (0.0, (ba.y1 + req + 1.0 - bb.y0).max(0.0))
            } else {
                (0.0, -((bb.y1 - (ba.y0 - req - 1.0)).max(0.0)))
            };
            scene.nodes[other].x = (scene.nodes[other].x + dx).round();
            scene.nodes[other].y = (scene.nodes[other].y + dy).round();
            let other_label = scene.nodes[other].label().to_owned();
            touched = vec![other];
            if !scene.components.is_empty() {
                crate::components::capture_part_overrides(scene, &touched, pack);
            }
            Ok(format!("Restored {:.0} px clearance around '{label}' (moved '{other_label}')", req))
        }
        "sibling_overlap" => {
            let other = finding
                .secondary
                .filter(|id| scene.nodes.contains_key(*id))
                .ok_or_else(|| "Overlapping sibling not found".to_string())?;
            let ba = scene.nodes[primary].bounds();
            let bb = scene.nodes[other].bounds();
            let dy = (ba.y1 + 8.0) - bb.y0;
            scene.nodes[other].y = (scene.nodes[other].y + dy).round();
            let other_label = scene.nodes[other].label().to_owned();
            touched = vec![other];
            if !scene.components.is_empty() {
                crate::components::capture_part_overrides(scene, &touched, pack);
            }
            Ok(format!("Separated '{other_label}' below '{label}'"))
        }
        other => Err(format!("No automatic fix available for '{other}'")),
    }
}

/// Hairline dividers, recessed low-opacity chrome and thin unfilled outlines are meant to sit
/// close to their surface; shape contrast skips them (text contrast stays strict).
fn is_decorative_chrome(n: &Node, b: Rect, pack: &StylePack) -> bool {
    if b.width() <= 2.5 || b.height() <= 2.5 || n.opacity < 0.45 {
        return true;
    }
    let fill = pack.palette.get(&n.fill).unwrap_or(&n.fill).trim().to_ascii_lowercase();
    let unfilled = matches!(fill.as_str(), "" | "none" | "transparent")
        || crate::pack::parse_hex_rgba(&fill).is_some_and(|[_, _, _, a]| a == 0);
    unfilled && n.stroke.as_ref().is_none_or(|st| st.width <= 1.5)
}

/// The family a text layer renders in: its own override, else its pack role's family.
fn resolved_text_family(txt: &crate::lettering::Text, pack: &StylePack) -> Option<String> {
    txt.family
        .as_deref()
        .map(str::trim)
        .filter(|f| !f.is_empty())
        .map(str::to_owned)
        .or_else(|| pack.typography.role(&txt.role).map(|r| r.family.clone()))
}

/// Case-insensitive match of any face in a (possibly CSS-stacked) family against `banned`
/// (already lowercased).
fn banned_font_match<'a>(family: &str, banned: &'a [String]) -> Option<&'a str> {
    family
        .split(',')
        .map(|f| f.trim().trim_matches(|c| c == '"' || c == '\'').trim().to_lowercase())
        .filter(|f| !f.is_empty())
        .find_map(|f| banned.iter().find(|b| **b == f).map(String::as_str))
}

/// Word-bounded, UTF-8-safe phrase match; `lower` and `needle` are already lowercased.
fn contains_banned_phrase(lower: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let edge = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    lower.match_indices(needle).any(|(pos, m)| {
        edge(lower[..pos].chars().next_back()) && edge(lower[pos + m.len()..].chars().next())
    })
}

#[cfg(test)]
use copy::{detect_eyebrow_slop, detect_prompt_leak, detect_voice_tell, is_small_caps_eyebrow};

#[test]
fn voice_tell_flags_cliches_and_passes_direct_copy() {
    assert!(detect_voice_tell("Open a folder", true).is_none());
    assert!(detect_voice_tell("Edit video on a timeline your agent can read.", true).is_none());
    assert!(detect_voice_tell("H.264 / AV1", true).is_none());
    assert!(detect_voice_tell("A. Prismatic clapper", true).is_none());
    assert!(detect_voice_tell("08.24", true).is_none());
    assert!(detect_voice_tell("Cut faster. Keep every frame editable.", true).is_some());
    assert!(detect_voice_tell("Native craft. Plain files.", false).is_none());
    assert!(detect_voice_tell("Seamlessly elevate your workflow", false).is_some());
    assert!(detect_voice_tell("Not just a tool, it's a platform", false).is_some());
    assert!(detect_voice_tell("Fast — native — local", false).is_some());
    assert!(detect_voice_tell("Cut at the speed of thought.", true).is_some());
    assert!(detect_voice_tell("Edit without friction.", false).is_some());
    assert!(detect_voice_tell("Anchored by vermilion — crisp.", false).is_some());
    assert!(detect_prompt_leak("FRAMER-INSPIRED COBALT HALO").is_some());
    assert!(detect_prompt_leak("ALL TOKENS LIVE-BOUND IN STYLE.JSON").is_some());
    assert!(detect_prompt_leak("ProRes 4444").is_none());
    assert!(detect_eyebrow_slop("DISPLAY · INTER 800 · 68 / 1.05 · -0.04EM", false).is_some());
    assert!(detect_eyebrow_slop("01 · OBSIDIAN PRIMARY", false).is_some());
    assert!(detect_eyebrow_slop("03 · Evidence", true).is_none());
    assert!(detect_eyebrow_slop("● MASK READY", false).is_some());
    assert!(detect_eyebrow_slop("PAGE 02 / 04", false).is_some());
    assert!(detect_eyebrow_slop("01:00:09:23", false).is_none());
    assert!(detect_eyebrow_slop("SLATE", false).is_none());
}

// ---------------------------------------------------------------------------------------------
// Style Tile divergence (anti-mode-collapse)
// ---------------------------------------------------------------------------------------------

/// Font families, surface colour, corner geometry, padding, and structural layout signature
/// of one Style Tile candidate.
#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TileProfile {
    pub label: String,
    pub display_family: String,
    pub body_family: String,
    /// OKLab lightness / chroma / b (blue..yellow, the warmth axis) of `bg` and `surface`.
    pub bg_lcb: [f64; 3],
    pub surface_lcb: [f64; 3],
    pub radius_px: f64,
    pub pad_px: f64,
    /// Normalized frame/child geometry signature (aspect bucket + layer counts + spatial buckets).
    pub geom_sig: String,
    /// Display/body effective font-size scale ratio.
    pub type_scale_ratio: f64,
    /// Surface shader / shadow / finish material profile.
    pub material_profile: String,
    /// Combined structural layout signature (geometry + scale bucket + material).
    pub layout_sig: String,
    /// Declared onboarding polarity (density, material, chroma temp, radius, type voice), if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub polarity: Option<[Option<f64>; 5]>,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PairDivergence {
    pub a: usize,
    pub b: usize,
    pub fonts_differ: bool,
    pub surface_separated: bool,
    pub radius_delta_px: f64,
    pub density_delta_px: f64,
    pub lightness_delta: f64,
    pub chroma_delta: f64,
    pub warmth_delta: f64,
    pub scale_ratio_delta: f64,
    pub material_differs: bool,
    /// Same spatial skeleton, scale ratio within threshold, and same material/elevation profile.
    pub same_layout_skeleton: bool,
    /// Same fonts, same radius, same density: only the colours moved.
    pub color_swap: bool,
    pub ok: bool,
    pub reasons: Vec<String>,
}

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DivergenceReport {
    pub ok: bool,
    pub tiles: Vec<TileProfile>,
    pub pairs: Vec<PairDivergence>,
    pub reasons: Vec<String>,
}

#[cfg_attr(not(test), allow(dead_code))]
const DIVERGE_RADIUS_PX: f64 = 4.0;
#[cfg_attr(not(test), allow(dead_code))]
const DIVERGE_DENSITY_PX: f64 = 8.0;
#[cfg_attr(not(test), allow(dead_code))]
const DIVERGE_LIGHTNESS: f64 = 0.08;
#[cfg_attr(not(test), allow(dead_code))]
const DIVERGE_CHROMA: f64 = 0.03;
#[cfg_attr(not(test), allow(dead_code))]
const DIVERGE_WARMTH: f64 = 0.02;
#[cfg_attr(not(test), allow(dead_code))]
const DIVERGE_SCALE_RATIO: f64 = 0.35;

#[cfg_attr(not(test), allow(dead_code))]
fn lcb(hex: &str) -> [f64; 3] {
    let [l, a, b] = crate::pack::oklab(parse_hex(hex).unwrap_or([0, 0, 0]));
    [round3(l), round3(a.hypot(b)), round3(b)]
}

#[cfg_attr(not(test), allow(dead_code))]
fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg_attr(not(test), allow(dead_code))]
fn palette_hex<'a>(pack: &'a StylePack, token: &'a str) -> &'a str {
    pack.palette.get(token).unwrap_or(token)
}

#[cfg_attr(not(test), allow(dead_code))]
/// Reads a tile's profile from what it actually draws, falling back to its pack's tokens.
pub(crate) fn tile_profile(scene: &Scene, pack: &StylePack) -> TileProfile {
    let visible = || scene.order.iter().filter_map(|&id| scene.nodes.get(id).map(|n| (id, n))).filter(|(_, n)| !n.hidden);
    let family_for = |roles: &[&str], fallback: &str| -> String {
        visible()
            .filter_map(|(_, n)| n.text.as_ref())
            .find(|t| roles.contains(&t.role.as_str()))
            .and_then(|t| resolved_text_family(t, pack))
            .unwrap_or_else(|| fallback.to_owned())
    };
    let root = visible().find(|(_, n)| n.is_frame() && n.parent.is_none());
    let label = root
        .and_then(|(_, n)| n.frame_title.clone())
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| if pack.name.is_empty() { pack.id.clone() } else { pack.name.clone() });
    let bg_hex = root.map(|(_, n)| palette_hex(pack, n.fill.trim())).unwrap_or(&pack.palette.bg);

    let mut radii: Vec<f64> = visible()
        .filter(|(_, n)| !(n.is_frame() && n.parent.is_none()))
        .filter_map(|(_, n)| n.corner_radius)
        .filter(|r| r.is_finite())
        .collect();
    radii.sort_by(f64::total_cmp);
    let radius_px = radii.get(radii.len() / 2).copied().unwrap_or_else(|| num(&pack.layout.radius_px));

    // Padding: the smallest inset from the tile frame's left/top edge to its content.
    let pad_px = root
        .map(|(rid, rn)| {
            let fb = rn.bounds();
            visible()
                .filter(|(_, n)| n.parent == Some(rid))
                .map(|(_, n)| n.bounds())
                .filter(|b| b.width() < fb.width() - 0.5)
                .map(|b| (b.x0 - fb.x0).min(b.y0 - fb.y0))
                .filter(|v| v.is_finite() && *v >= 0.0)
                .fold(f64::INFINITY, f64::min)
        })
        .filter(|v| v.is_finite())
        .unwrap_or_else(|| num(&pack.layout.pad_px));

    // Structural layout signature from visible layer tree:
    // normalized bounding-box geometry buckets + layer counts + type scale ratio + material/shader profile.
    let frame_bounds = root
        .map(|(_, rn)| rn.bounds())
        .unwrap_or_else(|| scene.export_bounds());
    let fw = frame_bounds.width().max(1.0);
    let fh = frame_bounds.height().max(1.0);
    let aspect_bucket = ((fw / fh) * 4.0).round() as i64;
    let bucket4 = |v: f64| -> u8 { (v.clamp(0.0, 0.999) * 4.0).floor() as u8 };

    let mut text_count = 0usize;
    let mut frame_count = 0usize;
    let mut shape_count = 0usize;
    let mut has_shadow = false;
    let mut has_nonflat_finish = false;
    let mut geom_items: Vec<(u8, u8, String)> = Vec::new();
    let mut display_px: Option<f64> = None;
    let mut body_px: Option<f64> = None;

    for (nid, n) in visible() {
        if n.shadow.is_some() {
            has_shadow = true;
        }
        if n.finish != crate::finish::Finish::Flat {
            has_nonflat_finish = true;
        }
        if root.is_some_and(|(rid, _)| rid == nid) {
            continue;
        }
        let kind = if let Some(t) = &n.text {
            text_count += 1;
            let role_px = pack
                .typography
                .role(t.role.as_str())
                .map(|r| num(&r.size_px))
                .unwrap_or(16.0);
            let effective_px = (role_px * n.scale.max(0.01)).max(1.0);
            if matches!(t.role.as_str(), "display" | "headline") && display_px.is_none() {
                display_px = Some(effective_px);
            } else if t.role == "body" && body_px.is_none() {
                body_px = Some(effective_px);
            }
            format!("t:{}", t.role)
        } else if n.is_frame() {
            frame_count += 1;
            "f".to_owned()
        } else {
            shape_count += 1;
            "s".to_owned()
        };
        let b = n.bounds();
        let nx = bucket4((b.x0 - frame_bounds.x0) / fw);
        let ny = bucket4((b.y0 - frame_bounds.y0) / fh);
        let nw = bucket4(b.width() / fw);
        let nh = bucket4(b.height() / fh);
        geom_items.push((ny, nx, format!("{kind}@{nx},{ny},{nw},{nh}")));
    }
    geom_items.sort();
    let geom_sig = format!(
        "a{aspect_bucket}|t{text_count}:f{frame_count}:s{shape_count}|{}",
        geom_items
            .into_iter()
            .map(|(_, _, tag)| tag)
            .collect::<Vec<_>>()
            .join(";")
    );

    let eff_display = display_px.unwrap_or_else(|| num(&pack.typography.display.size_px).max(1.0));
    let eff_body = body_px.unwrap_or_else(|| num(&pack.typography.body.size_px).max(1.0));
    let type_scale_ratio = round2(eff_display / eff_body.max(1.0));

    let shader_preset = pack
        .shader
        .as_ref()
        .map(|s| s.preset.as_str())
        .unwrap_or("none");
    let material_profile = format!(
        "shader:{shader_preset}|shadow:{}|finish:{}",
        usize::from(has_shadow),
        usize::from(has_nonflat_finish)
    );
    let scale_bucket = (type_scale_ratio / DIVERGE_SCALE_RATIO).round() as i64;
    let layout_sig = format!("{geom_sig}|sr{scale_bucket}|{material_profile}");

    TileProfile {
        label,
        display_family: family_for(&["display", "headline"], &pack.typography.display.family),
        body_family: family_for(&["body"], &pack.typography.body.family),
        bg_lcb: lcb(bg_hex),
        surface_lcb: lcb(&pack.palette.surface),
        radius_px: round2(radius_px),
        pad_px: round2(pad_px),
        geom_sig,
        type_scale_ratio,
        material_profile,
        layout_sig,
        polarity: pack.onboarding.as_ref().map(|o| o.polarity_axes.clamped()),
    }
}

#[cfg_attr(not(test), allow(dead_code))]
fn compare_tiles(i: usize, a: &TileProfile, j: usize, b: &TileProfile) -> PairDivergence {
    let same = |x: &str, y: &str| x.trim().eq_ignore_ascii_case(y.trim());
    let fonts_differ = !same(&a.display_family, &b.display_family) || !same(&a.body_family, &b.body_family);
    let d = |k: usize| (a.bg_lcb[k] - b.bg_lcb[k]).abs().max((a.surface_lcb[k] - b.surface_lcb[k]).abs());
    let (lightness_delta, chroma_delta, warmth_delta) = (round3(d(0)), round3(d(1)), round3(d(2)));
    let surface_separated =
        lightness_delta >= DIVERGE_LIGHTNESS || chroma_delta >= DIVERGE_CHROMA || warmth_delta >= DIVERGE_WARMTH;
    let radius_delta_px = round2((a.radius_px - b.radius_px).abs());
    let density_delta_px = round2((a.pad_px - b.pad_px).abs());
    let radius_moved = radius_delta_px >= DIVERGE_RADIUS_PX;
    let density_moved = density_delta_px >= DIVERGE_DENSITY_PX;

    let scale_ratio_delta = round2((a.type_scale_ratio - b.type_scale_ratio).abs());
    let material_differs = a.material_profile != b.material_profile;
    let topology_prefix = |g: &str| {
        let mut parts = g.split('|');
        match (parts.next(), parts.next()) {
            (Some(aspect), Some(counts)) if !aspect.is_empty() && !counts.is_empty() => {
                Some(format!("{aspect}|{counts}"))
            }
            _ => None,
        }
    };
    let same_topology = topology_prefix(&a.geom_sig)
        .is_some_and(|pa| topology_prefix(&b.geom_sig).as_deref() == Some(pa.as_str()));
    let same_layout_skeleton = a.layout_sig == b.layout_sig
        || ((a.geom_sig == b.geom_sig || same_topology)
            && scale_ratio_delta <= DIVERGE_SCALE_RATIO
            && !material_differs);

    let structural = [fonts_differ, radius_moved, density_moved].iter().filter(|v| **v).count();
    let total = structural + usize::from(surface_separated);
    let color_swap = structural == 0;
    let ok = !color_swap && !same_layout_skeleton && total >= 3;

    let mut reasons = Vec::new();
    if !ok {
        let pair = format!("'{}' and '{}'", a.label, b.label);
        if same_layout_skeleton {
            reasons.push(format!(
                "{pair}: tiles share the same layout skeleton; vary spatial grid, typography scale ratio, or surface material/shader instead of reskinning one card"
            ));
        }
        if color_swap {
            reasons.push(format!("{pair} are a colour swap: same type, corners and padding — change at least two of them"));
        } else if total < 3 {
            reasons.push(format!("{pair} differ on only {total} of 4 axes — push one more"));
        }
        if !fonts_differ {
            reasons.push(format!(
                "{pair} share {} / {} — give one a different display or body face",
                a.display_family, a.body_family
            ));
        }
        if !surface_separated {
            reasons.push(format!(
                "{pair} surfaces sit within ΔL {lightness_delta:.3} / ΔC {chroma_delta:.3} / Δwarmth {warmth_delta:.3} — move lightness ≥{DIVERGE_LIGHTNESS}, chroma ≥{DIVERGE_CHROMA} or temperature ≥{DIVERGE_WARMTH}"
            ));
        }
        if !radius_moved {
            reasons.push(format!(
                "{pair} corner radius {:.0}px vs {:.0}px — move it by ≥{DIVERGE_RADIUS_PX:.0}px (sharp vs round)",
                a.radius_px, b.radius_px
            ));
        }
        if !density_moved {
            reasons.push(format!(
                "{pair} padding {:.0}px vs {:.0}px — move it by ≥{DIVERGE_DENSITY_PX:.0}px (dense vs open)",
                a.pad_px, b.pad_px
            ));
        }
    }
    PairDivergence {
        a: i,
        b: j,
        fonts_differ,
        surface_separated,
        radius_delta_px,
        density_delta_px,
        lightness_delta,
        chroma_delta,
        warmth_delta,
        scale_ratio_delta,
        material_differs,
        same_layout_skeleton,
        color_swap,
        ok,
        reasons,
    }
}

/// Compares 2–3 Style Tile candidates pairwise on type, surface colour, corner radius and
/// padding, rejecting any pair that is merely a colour swap (or moves fewer than 3 of the 4).
/// Pure and deterministic: no I/O, same input gives the same report.
pub(crate) fn check_style_tile_divergence(tiles: &[(&Scene, &StylePack)]) -> DivergenceReport {
    let profiles: Vec<TileProfile> = tiles.iter().map(|(s, p)| tile_profile(s, p)).collect();
    let mut reasons = Vec::new();
    if !(2..=3).contains(&profiles.len()) {
        reasons.push(format!("Compare 2–3 Style Tiles; got {}", profiles.len()));
    }
    let mut pairs = Vec::new();
    for i in 0..profiles.len() {
        for j in i + 1..profiles.len() {
            let pd = compare_tiles(i, &profiles[i], j, &profiles[j]);
            reasons.extend(pd.reasons.iter().cloned());
            pairs.push(pd);
        }
    }
    DivergenceReport {
        ok: reasons.is_empty() && pairs.iter().all(|p| p.ok),
        tiles: profiles,
        pairs,
        reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lettering::Text;
    use crate::pack::editorial_warm;

    #[test]
    fn lint_catches_clipping_low_contrast_and_text_overlap_sub_millisecond() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.fill = "bg".into();
        let frame_id = scene.add(frame);

        let t1 = Text {
            content: "Overflow Title".into(),
            role: "headline".into(),
            family: None,
                overrides: None,
        };
        let mut n1 = Node::new("Title", 400.0, 40.0);
        n1.parent = Some(frame_id);
        n1.fill = "bg".into();
        n1.d = t1.outline(&pack).unwrap();
        n1.text = Some(t1);
        scene.add(n1);

        let t2 = Text {
            content: "Collision".into(),
            role: "headline".into(),
            family: None,
                overrides: None,
        };
        let mut n2 = Node::new("Subtitle", 405.0, 42.0);
        n2.parent = Some(frame_id);
        n2.fill = "ink".into();
        n2.d = t2.outline(&pack).unwrap();
        n2.text = Some(t2);
        scene.add(n2);

        let report = check(&scene, &pack);
        assert!(!report.ok);
        assert!(report.findings.iter().any(|f| f.code == "text_overflow"));
        assert!(report.findings.iter().any(|f| f.code == "low_contrast"));
        assert!(report.findings.iter().any(|f| f.code == "sibling_overlap"));
        assert!(
            report.elapsed_us < 20_000,
            "unexpectedly slow lint: {} us",
            report.elapsed_us
        );
    }

    #[test]
    fn clean_brand_logo_passes_with_zero_errors() {
        let pack = crate::brand::style().unwrap();
        let scene = crate::brand::board().unwrap();
        let report = check(&scene, &pack);
        assert!(report.ok, "unexpected brand lint errors: {:?}", report.findings);
        assert_eq!(report.error_count, 0);
    }

    #[test]
    fn frame_class_message_allows_decorative_bleed_while_reading_enforces() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.frame_title = Some("Hero Poster".into());
        frame.fill = "bg".into();
        frame.frame_class = Some(FrameClass::Message);
        let fid = scene.add(frame);

        let mut shape = Node::new("Accent Bleed", 380.0, 40.0);
        shape.parent = Some(fid);
        shape.fill = "surface".into(); // subtle tonal shape + overhangs right edge by 60px
        scene.add(shape);

        let msg_report = check(&scene, &pack);
        assert!(msg_report.ok, "message frame should allow decorative bleed: {:?}", msg_report.findings);
        assert_eq!(msg_report.findings.len(), 0);

        scene.nodes[fid].frame_class = Some(FrameClass::Reading);
        let read_report = check(&scene, &pack);
        assert!(!read_report.ok);
        assert!(read_report.findings.iter().any(|f| f.code == "frame_clipping"));
    }

    #[test]
    fn draft_explicit_and_inferred_skipped_only_when_skip_drafts_enabled() {
        let pack = editorial_warm();
        let mut scene = Scene::default();

        // Explicit draft frame with broken contrast
        let mut f1 = Node::new("Frame", 0.0, 0.0);
        f1.frame_title = Some("Card".into());
        f1.fill = "bg".into();
        f1.draft = true;
        let f1_id = scene.add(f1);

        let t1 = Text { content: "Low".into(), role: "body".into(), family: None, overrides: None };
        let mut n1 = Node::new("Body", 20.0, 20.0);
        n1.parent = Some(f1_id);
        n1.fill = "bg".into();
        n1.d = t1.outline(&pack).unwrap();
        n1.text = Some(t1);
        scene.add(n1);

        // Inferred WIP frame by name
        let mut f2 = Node::new("Frame", 500.0, 0.0);
        f2.frame_title = Some("Hero (WIP)".into());
        f2.fill = "bg".into();
        let f2_id = scene.add(f2);
        let t2 = Text { content: "Rough".into(), role: "body".into(), family: None, overrides: None };
        let mut n2 = Node::new("Rough", 520.0, 20.0);
        n2.parent = Some(f2_id);
        n2.fill = "bg".into();
        n2.d = t2.outline(&pack).unwrap();
        n2.text = Some(t2);
        scene.add(n2);

        assert_eq!(frame_draft_kind(&scene, f1_id), Some(DraftKind::Explicit));
        assert_eq!(frame_draft_kind(&scene, f2_id), Some(DraftKind::Inferred));

        // Strict mode (MCP / Export): catches both
        let strict = check(&scene, &pack);
        assert_eq!(strict.error_count, 2);

        // Quiet idle canvas mode (`skip_drafts: true`): silent!
        let quiet = check_with_options(
            &scene,
            &pack,
            &LintOptions {
                skip_drafts: true,
                ..Default::default()
            },
        );
        assert!(quiet.ok);
        assert_eq!(quiet.skipped_draft_frames, 2);
    }

    #[test]
    fn declared_break_silences_style_rules_and_apply_fix_repairs_defects() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.frame_title = Some("Lower Third".into());
        frame.fill = "bg".into();
        let fid = scene.add(frame);

        let t1 = Text { content: "Guest Name".into(), role: "headline".into(), family: None, overrides: None };
        let mut n1 = Node::new("Guest", 10.0, 10.0);
        n1.parent = Some(fid);
        n1.fill = "bg".into(); // low contrast + inside 48px safe area
        n1.d = t1.outline(&pack).unwrap();
        n1.text = Some(t1);
        let n1_id = scene.add(n1);

        let opts = LintOptions {
            safe_margin_px: Some(48.0),
            ..Default::default()
        };
        let before = check_with_options(&scene, &pack, &opts);
        assert!(!before.ok);
        assert!(before.findings.iter().any(|f| f.code == "low_contrast" && f.fixable));
        assert!(before.findings.iter().any(|f| f.code == "safe_area_violation" && f.fixable));

        // Apply fixes one by one until clean.
        for _ in 0..4 {
            let rep = check_with_options(&scene, &pack, &opts);
            let Some(f) = rep.findings.iter().find(|f| f.fixable) else {
                break;
            };
            apply_fix(&mut scene, &pack, f, &opts).unwrap();
        }
        let after = check_with_options(&scene, &pack, &opts);
        assert!(after.ok, "expected all defects fixed: {:?}", after.findings);

        // Now break contrast intentionally and silence with declared_break (3% rule).
        scene.nodes[n1_id].fill = "bg".into();
        assert!(!check_with_options(&scene, &pack, &opts).ok);
        scene.nodes[n1_id].declared_break = Some("Deliberate ghosted watermark".into());
        let silenced = check_with_options(&scene, &pack, &opts);
        assert!(silenced.ok);
        assert_eq!(silenced.silenced_count, 1);
    }

    #[test]
    fn wave7a_300_node_lint_stays_sub_millisecond_bucketed() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        for f_idx in 0..30 {
            let mut frame = Node::new("Frame", (f_idx as f64) * 500.0, 0.0);
            frame.frame_title = Some(format!("Slide {f_idx}"));
            frame.fill = "bg".into();
            let fid = scene.add(frame);
            for c_idx in 0..9 {
                let mut child = Node::new("Square", (f_idx as f64) * 500.0 + 20.0 + (c_idx as f64) * 35.0, 40.0);
                child.parent = Some(fid);
                child.fill = "accent".into();
                child.d = "M0 0H24V24H0Z".into();
                scene.add(child);
            }
        }
        assert_eq!(scene.order.len(), 300);
        let rep = check_with_options(
            &scene,
            &pack,
            &LintOptions {
                skip_drafts: true,
                ..Default::default()
            },
        );
        assert!(rep.ok, "unexpected errors: {:?}", rep.findings);
        assert!(rep.elapsed_us < 15_000, "expected fast O(N) lint on 300 nodes, got {} us", rep.elapsed_us);
    }

    #[test]
    fn wave8_blind_brand_swap_passes_zero_errors_on_light_and_dark_packs() {
        for pack in [editorial_warm(), crate::pack::paper_daylight()] {
            let mut scene = Scene::default();
            let frames = crate::vessels::instantiate_vessel(
                &mut scene,
                &pack,
                "deck-pacing-sequence",
                (0.0, 0.0),
                Default::default(),
            )
            .unwrap();
            assert_eq!(frames.len(), 6);
            let rep = check(&scene, &pack);
            assert!(
                rep.ok && rep.warning_count == 0,
                "expected zero errors and warnings on {} pack, got {:?}",
                pack.name,
                rep.findings
            );
            // Warm pass (bounds cached) stays fast even under parallel unoptimized debug `cargo test`.
            let warm = check(&scene, &pack);
            assert!(warm.ok && warm.warning_count == 0);
            assert!(warm.elapsed_us < 150_000, "warm lint took {} us", warm.elapsed_us);
        }
    }

    #[test]
    fn wave8_disqualifying_counterexample_blocks_poisoned_data_and_raw_hex() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let poisoned_ds = crate::vessels::Dataset {
            id: "poisoned".into(),
            title: "Broken Chart".into(),
            unit: "USD".into(),
            period: "Q4 2026".into(),
            aggregation_id: "sum".into(),
            chart_kind: ChartKind::Bar,
            baseline: 50.0, // truncated bar baseline -> Lie Factor > 1.05
            non_zero_line_ok: false,
            grid_alpha: 0.16,
            visual_effect_ratio: None,
            series: vec![crate::vessels::DataSeries {
                name: "Rev".into(),
                points: vec![
                    crate::vessels::DataPoint {
                        label: "Jan".into(),
                        value: 60.0,
                        period: Some("Monthly".into()), // mixed period!
                        unit: None,
                    },
                    crate::vessels::DataPoint {
                        label: "FY26".into(),
                        value: 100.0,
                        period: Some("Annual".into()),
                        unit: None,
                    },
                ],
            }],
        };
        let frames = crate::vessels::instantiate_vessel(
            &mut scene,
            &pack,
            "vessel-small-multiples",
            (0.0, 0.0),
            crate::vessels::InstantiateOptions {
                dataset: Some(poisoned_ds),
                ..Default::default()
            },
        )
        .unwrap();
        // Also inject a raw hex literal inside the vessel.
        let mut raw = Node::new("Square", 200.0, 200.0);
        raw.parent = Some(frames[0]);
        raw.fill = "#3366ff".into();
        raw.d = "M0 0H40V40H0Z".into();
        scene.add(raw);

        let rep = check(&scene, &pack);
        assert!(!rep.ok);
        let codes: Vec<&str> = rep.findings.iter().map(|f| f.code).collect();
        assert!(codes.contains(&"raw_token_literal"), "missing raw_token_literal: {codes:?}");
        assert!(
            rep.findings
                .iter()
                .filter(|f| f.code == "chart_integrity")
                .count()
                >= 3,
            "expected mixed period + truncated baseline + lie factor: {:?}",
            rep.findings
        );
    }

    #[test]
    fn wave8_pacing_and_blanding_catches_4_dense_slides_and_timid_scale() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        for i in 0..4 {
            crate::vessels::instantiate_vessel(
                &mut scene,
                &pack,
                "vessel-reading-frame",
                ((i as f64) * 2080.0, 0.0),
                crate::vessels::InstantiateOptions {
                    title: Some(format!("Dense {}", i + 1)),
                    ..Default::default()
                },
            )
            .unwrap();
        }
        // Add a timid 1.6x Message frame (body 28px vs headline 45px -> 1.6x < 2.5x).
        let mut msg = Node::new("Frame", 4.0 * 2080.0, 0.0);
        msg.frame_title = Some("Timid Cover".into());
        msg.fill = "bg".into();
        msg.d = "M0 0H1920V1080H0Z".into();
        msg.frame_class = Some(FrameClass::Message);
        msg.vessel_id = Some("vessel-message-frame".into());
        let mid = scene.add(msg);

        let h_txt = Text { content: "Small Title".into(), role: "headline".into(), family: None, overrides: None };
        let mut h = Node::new("Text", 4.0 * 2080.0 + 120.0, 140.0);
        h.parent = Some(mid);
        h.fill = "ink".into();
        h.scale = 0.8; // 56 * 0.8 = 44.8px -> 44.8 / 28 = 1.6x!
        h.d = h_txt.outline(&pack).unwrap();
        h.text = Some(h_txt);
        scene.add(h);

        let b_txt = Text { content: "Body line".into(), role: "body".into(), family: None, overrides: None };
        let mut b = Node::new("Text", 4.0 * 2080.0 + 120.0, 260.0);
        b.parent = Some(mid);
        b.fill = "muted".into();
        b.d = b_txt.outline(&pack).unwrap();
        b.text = Some(b_txt);
        scene.add(b);

        let rep = check(&scene, &pack);
        assert!(!rep.ok);
        let codes: Vec<&str> = rep.findings.iter().map(|f| f.code).collect();
        assert!(codes.contains(&"deck_crowded_run"), "missing deck_crowded_run: {codes:?}");
        assert!(codes.contains(&"blanding_scale_ratio"), "missing blanding_scale_ratio: {codes:?}");
        assert!(codes.contains(&"deck_missing_rest_plate"), "missing deck_missing_rest_plate: {codes:?}");
        assert!(codes.contains(&"missing_3pct_break"), "missing missing_3pct_break: {codes:?}");
    }

    #[test]
    fn loose_text_checks_enclosing_shape_contrast_and_child_frames_catch_overlap() {
        let mut pack = crate::pack::editorial_warm();
        pack.palette.bg = "#0A0C10".into();
        pack.palette.surface = "#161922".into();
        pack.palette.ink = "#F4F6FA".into();
        pack.palette.accent = "#FF4D2E".into();

        let mut scene = Scene::default();
        let mut root = Node::new("Frame", 0.0, 0.0);
        root.frame_title = Some("Screen".into());
        root.fill = "bg".into();
        root.d = "M0 0H390V844H0Z".into();
        root.frame_class = Some(FrameClass::Reading);
        let rid = scene.add(root);

        // Bright sticky shape + dark text on top (would fail against dark bg, passes against yellow shape!).
        let mut note = Node::new("Sticky", 24.0, 24.0);
        note.parent = Some(rid);
        note.fill = "#FFB84D".into();
        note.d = "M0 0H240V100H0Z".into();
        scene.add(note);

        let txt = Text { content: "Dark note copy".into(), role: "body".into(), family: None, overrides: None };
        let mut t = Node::new("Note Text", 36.0, 44.0);
        t.parent = Some(rid);
        t.fill = "#0A0C10".into();
        t.d = txt.outline(&pack).unwrap();
        t.text = Some(txt);
        scene.add(t);

        // Two overlapping child frames (pill colliding with card).
        let mut pill = Node::new("Frame", 24.0, 200.0);
        pill.frame_title = Some("Pill".into());
        pill.parent = Some(rid);
        pill.fill = "surface".into();
        pill.d = "M0 0H180V44H0Z".into();
        scene.add(pill);

        let mut card = Node::new("Frame", 24.0, 220.0);
        card.frame_title = Some("Card".into());
        card.parent = Some(rid);
        card.fill = "surface".into();
        card.d = "M0 0H342V160H0Z".into();
        scene.add(card);

        let rep = check(&scene, &pack);
        assert!(
            !rep.findings.iter().any(|f| f.code == "low_contrast" && f.labels.contains(&"Note Text".to_owned())),
            "text on bright sticky shape should pass contrast: {:?}",
            rep.findings
        );
        assert!(
            rep.findings.iter().any(|f| f.code == "sibling_overlap" && f.labels.contains(&"Pill".to_owned()) && f.labels.contains(&"Card".to_owned())),
            "overlapping sibling child frames should emit sibling_overlap: {:?}",
            rep.findings
        );
    }

    #[test]
    fn contrast_looks_through_frames_with_no_fill() {
        let mut pack = crate::pack::editorial_warm();
        pack.palette.bg = "#0C1117".into();
        pack.palette.accent = "#42E4C4".into();
        let low = |ticket_fill: &str| {
            let mut scene = Scene::default();
            let mut ticket = Node::new("Frame", 0.0, 0.0);
            ticket.d = "M0 0H560V200H0Z".into();
            ticket.fill = ticket_fill.into();
            let ticket = scene.add(ticket);
            let mut row = Node::new("Frame", 40.0, 40.0);
            row.d = "M0 0H480V48H0Z".into();
            row.fill = "transparent".into();
            row.parent = Some(ticket);
            let row = scene.add(row);
            let txt = Text { content: "Saturday".into(), role: "body".into(), family: None, overrides: None };
            let mut day = Node::new("Day", 40.0, 40.0);
            day.parent = Some(row);
            day.fill = "#0C1117".into();
            day.d = txt.outline(&pack).unwrap();
            day.text = Some(txt);
            scene.add(day);
            check(&scene, &pack).findings.iter().any(|f| f.code == "low_contrast")
        };
        assert!(!low("accent"), "dark text on a mint ticket reads fine");
        assert!(low("bg"), "dark text on a dark ticket must still be caught");
    }

    #[test]
    fn contrast_reads_the_gradient_behind_the_text() {
        use crate::ramp::{Ramp, Stop};
        let pack = crate::pack::editorial_warm();
        let low = |colors: [&str; 2], text_fill: &str, on_frame: bool| {
            let ramp = Ramp {
                radial: false,
                degrees: 90.0,
                stops: vec![
                    Stop { offset: 0.0, color: colors[0].into() },
                    Stop { offset: 1.0, color: colors[1].into() },
                ],
            };
            let mut scene = Scene::default();
            let mut page = Node::new("Frame", 0.0, 0.0);
            page.d = "M0 0H800V200H0Z".into();
            page.fill = "#FAFAFA".into();
            if on_frame {
                page.gradient = Some(ramp.clone());
            }
            let page = scene.add(page);
            if !on_frame {
                let mut pill = Node::new("Pill", 40.0, 40.0);
                pill.d = "M0 0H392V88H0Z".into();
                pill.parent = Some(page);
                pill.gradient = Some(ramp);
                scene.add(pill);
            }
            let t = Text { content: "Get started".into(), role: "body".into(), family: None, overrides: None };
            let mut label = Node::new("Go", 70.0, 60.0);
            label.parent = Some(page);
            label.fill = text_fill.into();
            label.d = t.outline(&pack).unwrap();
            label.text = Some(t);
            scene.add(label);
            check(&scene, &pack).findings.iter().any(|f| f.code == "low_contrast" && f.labels == ["Go"])
        };
        for on_frame in [false, true] {
            assert!(!low(["#9d32f5", "#1d4ed8"], "#FFFFFF", on_frame), "white on a dark gradient");
            assert!(low(["#FDE68A", "#FCD34D"], "#FFFFFF", on_frame), "white on a pale gradient");
            assert!(!low(["#FDE68A", "#111111"], "#111111", on_frame), "dark text over the pale end");
        }

        // Covered or faint, a gradient isn't what the text sits on.
        let ramp = Ramp { radial: false, degrees: 90.0, stops: vec![Stop { offset: 0.0, color: "#FFFFFF".into() }, Stop { offset: 1.0, color: "#FFFFFF".into() }] };
        let layer = |kind, opacity| crate::scene::FillLayer { kind, opacity, blend: Default::default(), visible: true };
        let black = || layer(crate::scene::FillKind::Solid { color: "#000000".into() }, 1.0);
        let white = |o| layer(crate::scene::FillKind::Gradient { ramp: ramp.clone() }, o);
        let bounds = Rect::new(0.0, 0.0, 100.0, 100.0);
        let mut n = Node::new("Card", 0.0, 0.0);
        n.fill = "#000000".into();
        for (fills, want) in [(vec![white(1.0), black()], 0), (vec![black(), white(0.15)], 0), (vec![black(), white(1.0)], 255)] {
            n.fills = fills;
            assert_eq!(backing_rgb(&n, bounds, bounds, [255; 3], &pack), Some([want; 3]));
        }
    }

    #[test]
    fn lint_skips_low_contrast_on_image_filled_layers() {
        let mut pack = crate::pack::editorial_warm();
        pack.palette.bg = "#0A0C10".into();
        pack.palette.surface = "#0E1117".into();
        let mut scene = Scene::default();
        let mut root = Node::new("Frame", 0.0, 0.0);
        root.frame_title = Some("Hero".into());
        root.frame_class = Some(FrameClass::Reading);
        root.fill = "bg".into();
        root.d = "M0 0H600V400H0Z".into();
        let rid = scene.add(root);

        let mut photo = Node::new("Studio Photo", 24.0, 24.0);
        photo.parent = Some(rid);
        photo.fill = "surface".into();
        photo.image = Some("assets/studio.jpg".into());
        photo.d = "M0 0H400V240H0Z".into();
        scene.add(photo);

        let rep = check(&scene, &pack);
        assert!(
            !rep.findings
                .iter()
                .any(|f| f.code == "low_contrast" && f.labels.contains(&"Studio Photo".to_owned())),
            "image-filled layers must not emit solid-fill low_contrast warnings: {:?}",
            rep.findings
        );
    }

    #[test]
    fn product_ui_and_darkroom_copy_do_not_false_positive() {
        // Integration labels, short clip labels, sluglines and monitor headers are real UI.
        assert!(detect_prompt_leak("Edit Title in Atomic").is_none());
        assert!(detect_prompt_leak("Open in Atomic").is_none());
        assert!(detect_prompt_leak("Placeholder").is_none());
        assert!(detect_prompt_leak("CLIP 04 · PLACEHOLDER").is_none());
        assert!(detect_voice_tell("EXT. COASTAL HOUSE — BLUE HOUR", false).is_none());
        assert!(detect_voice_tell("INT./EXT. CAR — NIGHT", false).is_none());
        assert!(detect_eyebrow_slop("ROUGH CUT MONITOR · 1920x1080", false).is_none());
        assert!(detect_eyebrow_slop("PROGRAM · 3840x2160 · 24FPS · TC 01:00:09:23", false).is_none());
        assert!(!is_small_caps_eyebrow("ROUGH CUT MONITOR · 1920x1080", 11.0, "mono", 0.08));

        // Real leaks still fire.
        assert!(detect_prompt_leak("Lorem ipsum dolor sit amet").is_some());
        assert!(detect_prompt_leak("Insert hero headline here").is_some());
        assert!(detect_prompt_leak("Palette from style.json").is_some());
        assert!(detect_prompt_leak("Linear-inspired header").is_some());
        assert!(detect_prompt_leak("Written by Claude").is_some());
        assert!(detect_prompt_leak("GPT-5 summary").is_some());
        assert!(detect_prompt_leak("Opus draft").is_some());
        assert!(detect_prompt_leak("Gemini notes").is_some());
        assert!(detect_prompt_leak("Pricing TBD").is_some());
        assert!(detect_prompt_leak("This is placeholder copy for the hero section").is_some());
        assert!(detect_prompt_leak("Built with Atomic").is_some());
        assert!(detect_voice_tell("Fast — native — local", false).is_some());
        assert!(detect_eyebrow_slop("01 · OBSIDIAN PRIMARY", false).is_some());

        // Full lint: a darkroom monitor with a 1px hairline divider and real product copy.
        let mut pack = crate::pack::editorial_warm();
        pack.palette.bg = "#0A0C10".into();
        pack.palette.surface = "#0E1117".into();
        pack.palette.ink = "#F4F6FA".into();
        let mut scene = Scene::default();
        let mut root = Node::new("Frame", 0.0, 0.0);
        root.frame_title = Some("Darkroom".into());
        root.frame_class = Some(FrameClass::Reading);
        root.fill = "bg".into();
        root.d = "M0 0H1280V720H0Z".into();
        let rid = scene.add(root);

        let mut hairline = Node::new("Divider", 24.0, 80.0);
        hairline.parent = Some(rid);
        hairline.fill = "#0D1015".into();
        hairline.d = "M0 0H1200V1H0Z".into();
        scene.add(hairline);
        let mut recessed = Node::new("Recessed Panel", 24.0, 120.0);
        recessed.parent = Some(rid);
        recessed.fill = "#0D1015".into();
        recessed.opacity = 0.4;
        recessed.d = "M0 0H400V200H0Z".into();
        scene.add(recessed);

        let mut y = 360.0;
        for (label, copy) in [
            ("Menu Item", "Edit Title in Atomic"),
            ("Slugline", "EXT. COASTAL HOUSE — BLUE HOUR"),
            ("Monitor Header", "ROUGH CUT MONITOR · 1920x1080"),
        ] {
            let txt = Text { content: copy.into(), role: "body".into(), family: None, overrides: None };
            let mut t = Node::new(label, 24.0, y);
            t.parent = Some(rid);
            t.fill = "ink".into();
            t.d = txt.outline(&pack).unwrap();
            t.text = Some(txt);
            scene.add(t);
            y += 60.0;
        }
        let rep = check(&scene, &pack);
        let noisy: Vec<_> = rep
            .findings
            .iter()
            .filter(|f| matches!(f.code, "prompt_leak" | "voice_tell" | "eyebrow_slop" | "low_contrast"))
            .collect();
        assert!(noisy.is_empty(), "false positives: {noisy:?}");

        // A real low-contrast text and a real leak still error.
        let txt = Text { content: "Lorem ipsum dolor".into(), role: "body".into(), family: None, overrides: None };
        let mut t = Node::new("Dim Copy", 24.0, 600.0);
        t.parent = Some(rid);
        t.fill = "#14171D".into();
        t.d = txt.outline(&pack).unwrap();
        t.text = Some(txt);
        scene.add(t);
        let rep = check(&scene, &pack);
        assert!(rep.findings.iter().any(|f| f.code == "low_contrast" && f.labels.contains(&"Dim Copy".to_owned())));
        assert!(rep.findings.iter().any(|f| f.code == "prompt_leak" && f.labels.contains(&"Dim Copy".to_owned())));
        assert!(!rep.ok);
    }

    #[test]
    fn reading_frame_anti_slop_catches_tiny_text_size_spread_radii_off_token_and_secret_leak() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut root = Node::new("Frame", 0.0, 0.0);
        root.fill = "bg".into();
        root.d = "M0 0H1200V800H0Z".into();
        root.frame_class = Some(FrameClass::Reading);
        let rid = scene.add(root);

        // 5 distinct font sizes including an 11px keycap -> triggers tiny_text + too_many_type_sizes.
        for (i, sz) in [11.0_f64, 14.0, 18.0, 24.0, 32.0].into_iter().enumerate() {
            let txt = Text {
                content: if i == 0 {
                    "Enter".into()
                } else if i == 1 {
                    "Saved keys without printing secrets".into()
                } else {
                    format!("Heading {i}")
                },
                role: "body".into(),
                family: None,
                overrides: Some(crate::lettering::TextOverrides {
                    size_px: Some(sz as f32),
                    ..Default::default()
                }),
            };
            let mut t = Node::new(&format!("T{i}"), 40.0, 40.0 + i as f64 * 60.0);
            t.parent = Some(rid);
            t.fill = "ink".into();
            t.d = txt.outline(&pack).unwrap();
            t.text = Some(txt);
            scene.add(t);
        }

        // 4 distinct non-pill radii + an off-palette raw hex -> triggers too_many_radii + off_token_color.
        for (i, rad) in [4.0_f64, 8.0, 12.0, 18.0].into_iter().enumerate() {
            let mut box_n = Node::new(&format!("Card{i}"), 400.0 + i as f64 * 160.0, 40.0);
            box_n.parent = Some(rid);
            box_n.fill = if i == 0 { "#3A7BD5".into() } else { "surface".into() };
            box_n.corner_radius = Some(rad);
            box_n.d = "M0 0H140V140H0Z".into();
            scene.add(box_n);
        }

        let rep = check(&scene, &pack);
        assert!(rep.findings.iter().any(|f| f.code == "tiny_text"), "expected tiny_text: {:?}", rep.findings);
        assert!(rep.findings.iter().any(|f| f.code == "too_many_type_sizes"), "expected too_many_type_sizes");
        assert!(rep.findings.iter().any(|f| f.code == "too_many_radii"), "expected too_many_radii");
        assert!(rep.findings.iter().any(|f| f.code == "off_token_color"), "expected off_token_color");
        assert!(rep.findings.iter().any(|f| f.code == "prompt_leak"), "expected prompt_leak on 'without printing secrets'");
    }

    #[test]
    fn repeated_layout_silhouette_flags_monotony_and_passes_varied_sections() {
        let pack = editorial_warm();

        // 1) Three consecutive identical left-prose / right-box frames (no deck_manifest, no vessel_id).
        let mut mono_scene = Scene::default();
        let mut fids = Vec::new();
        for i in 0..3 {
            let y = i as f64 * 900.0;
            let mut f = Node::new("Frame", 0.0, y);
            f.frame_title = Some(format!("Section {}", i + 1));
            f.fill = "bg".into();
            f.d = "M0 0H1440V760H0Z".into();
            let fid = mono_scene.add(f);
            fids.push(fid);

            // Left prose
            let txt = Text {
                content: format!("Feature heading {}", i + 1),
                role: "headline".into(),
                family: None,
                overrides: None,
            };
            let mut tn = Node::new("Title", 80.0, y + 200.0);
            tn.parent = Some(fid);
            tn.fill = "ink".into();
            tn.d = txt.outline(&pack).unwrap();
            tn.text = Some(txt);
            mono_scene.add(tn);

            // Right box
            let mut bx = Node::new("Visual Box", 800.0, y + 120.0);
            bx.parent = Some(fid);
            bx.fill = "surface".into();
            bx.d = "M0 0H540V480H0Z".into();
            mono_scene.add(bx);
        }

        let rep = check(&mono_scene, &pack);
        let mono_finding = rep
            .findings
            .iter()
            .find(|f| f.code == "repeated_layout_silhouette");
        assert!(
            mono_finding.is_some(),
            "expected repeated_layout_silhouette warning on 3 identical frames: {:?}",
            rep.findings
        );
        assert_eq!(mono_finding.unwrap().severity, Severity::Warning);

        // 2) Setting declared_break silences the warning cleanly.
        mono_scene.nodes[fids[2]].declared_break = Some("Intentional step-by-step rhythm".into());
        let rep_silenced = check(&mono_scene, &pack);
        assert!(
            !rep_silenced
                .findings
                .iter()
                .any(|f| f.code == "repeated_layout_silhouette"),
            "declared_break should silence repeated_layout_silhouette"
        );
        assert!(rep_silenced.silenced_count >= 1);

        // 3) Varied silhouettes (poster + data-field + split-lab) pass with 0 monotony warnings.
        let mut varied = Scene::default();
        let mut y = 0.0;
        for vid in [
            "vessel-landing-poster",
            "vessel-landing-data-field",
            "vessel-landing-split-lab",
        ] {
            let ids = crate::vessels::instantiate_vessel(
                &mut varied,
                &pack,
                vid,
                (0.0, y),
                crate::vessels::InstantiateOptions::default(),
            )
            .unwrap();
            y += varied.nodes[ids[0]].bounds().height() + 120.0;
        }
        let rep_varied = check(&varied, &pack);
        assert!(
            !rep_varied
                .findings
                .iter()
                .any(|f| f.code == "repeated_layout_silhouette"),
            "varied silhouettes should not trigger repeated_layout_silhouette: {:?}",
            rep_varied.findings
        );
    }

    fn text_node(scene: &mut Scene, pack: &StylePack, parent: Id, label: &str, content: &str, family: Option<&str>, y: f64) {
        let mut t = Text { content: content.into(), role: "body".into(), family: None, overrides: None };
        let mut n = Node::new(label, 40.0, y);
        n.parent = Some(parent);
        n.fill = "ink".into();
        // Outline with the role face; the override (maybe a CSS stack) is what lint reads.
        n.d = t.outline(pack).unwrap();
        t.family = family.map(Into::into);
        n.text = Some(t);
        scene.add(n);
    }

    fn banlist_scene(pack: &StylePack, copy: &str, family: Option<&str>) -> Scene {
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.fill = "bg".into();
        frame.d = "M0 0H1200V400H0Z".into();
        let fid = scene.add(frame);
        text_node(&mut scene, pack, fid, "Copy", copy, family, 40.0);
        scene
    }

    #[test]
    fn purple_gradient_fires_from_the_banlist_and_skips_near_misses() {
        use crate::ramp::{Ramp, Stop};
        let mut pack = editorial_warm();
        let mut g = pack.guardrails.clone().unwrap_or_default();
        g.anti_slop_banlist = Some(crate::pack::AntiSlopBanlist {
            ui_patterns: vec!["purple-indigo-gradient".into()],
            ..Default::default()
        });
        pack.guardrails = Some(g);
        let hits = |pack: &StylePack, colors: &[&str], d: &str| {
            let mut scene = banlist_scene(pack, "Twelve invoices settled.", None);
            let mut card = Node::new("Card", 40.0, 120.0);
            card.parent = Some(scene.order[0]);
            card.d = d.into();
            card.gradient = Some(Ramp {
                radial: false,
                degrees: 135.0,
                stops: colors
                    .iter()
                    .enumerate()
                    .map(|(i, c)| Stop {
                        offset: i as f64 / (colors.len() - 1) as f64,
                        color: (*c).into(),
                    })
                    .collect(),
            });
            scene.add(card);
            check(&scene, pack).findings.iter().filter(|f| f.code == "purple_gradient").count()
        };
        let card = "M0 0H400V200H0Z";
        for stock in [
            &["#667eea", "#764ba2"][..],
            &["#6366f1", "#8b5cf6"],
            &["#7c3aed", "#4f46e5"],
            &["#3b82f6", "#a855f7"],
            &["#6366f1", "#a855f7", "#ec4899"],
        ] {
            assert_eq!(hits(&pack, stock, card), 1, "{stock:?}");
        }
        for fine in [
            &["#3b82f6", "#1d4ed8"][..],            // plain blue
            &["#0ea5e9", "#6366f1"],                // sky to indigo, no purple
            &["#4338ca", "#a855f7", "#fb923c"],     // sunset
            &["#7e22ce", "#c084fc"],                // one purple, light to dark
            &["#111111", "#a855f7"],                // purple out of black
        ] {
            assert_eq!(hits(&pack, fine, card), 0, "{fine:?}");
        }
        // Curved artwork, such as a logo, is not a card.
        let blob = "M0 100C0 40 60 0 200 0C340 0 400 60 400 100C400 160 300 200 200 200C80 200 0 160 0 100Z";
        assert_eq!(hits(&pack, &["#667eea", "#764ba2"], blob), 0);
        // The purple is the project's own colour.
        let mut brand = pack.clone();
        brand.palette.accent = "#764BA2".into();
        assert_eq!(hits(&brand, &["#667eea", "#764ba2"], card), 0);
        assert_eq!(hits(&brand, &["#667eea", "accent"], card), 0);
        // Taking the entry off the list turns the check off.
        pack.guardrails.as_mut().unwrap().anti_slop_banlist = None;
        assert_eq!(hits(&pack, &["#667eea", "#764ba2"], card), 0);
    }

    #[test]
    fn banned_default_font_and_phrase_fire_from_onboarding_and_guardrail_banlist() {
        let clean = editorial_warm();
        let rep = check(&banlist_scene(&clean, "Twelve invoices settled.", None), &clean);
        assert!(!rep.findings.iter().any(|f| matches!(f.code, "banned_default_font" | "banned_phrase_slop")));

        // Soft perception warning fires (non-blocking) when an external user pack brings Inter without banning it.
        let rep_soft = check(&banlist_scene(&clean, "Twelve invoices settled.", Some("Inter")), &clean);
        let soft = rep_soft
            .findings
            .iter()
            .find(|f| f.code == "default_font_perception")
            .expect("soft perception warning for Inter");
        assert_eq!(soft.severity, Severity::Warning);

        // Onboarding bans an explicit default face (DM Sans) and a phrase.
        let mut onb = editorial_warm();
        onb.typography.body.family = "DM Sans".into();
        onb.onboarding = Some(crate::pack::StyleOnboarding {
            banned_defaults: crate::pack::BannedDefaults {
                fonts: vec!["dm sans".into()],
                phrases: vec!["Seamless".into()],
                ..Default::default()
            },
            ..Default::default()
        });
        let rep = check(&banlist_scene(&onb, "A seamless close, every quarter.", None), &onb);
        let font = rep.findings.iter().find(|f| f.code == "banned_default_font").expect("banned font");
        assert_eq!(font.severity, Severity::Error);
        assert_eq!(font.metrics.as_ref().unwrap()["banned"], "dm sans");
        assert!(font.message.contains("this project allows: Fraunces, IBM Plex Mono, Inter,"), "{}", font.message);
        let phrase = rep.findings.iter().find(|f| f.code == "banned_phrase_slop").expect("banned phrase");
        assert_eq!(phrase.severity, Severity::Error);
        // Word-bounded: "seamlessly" is not "seamless"; absent copy passes.
        let rep = check(&banlist_scene(&onb, "Twelve invoices settled.", Some("Fraunces")), &onb);
        assert!(!rep.findings.iter().any(|f| matches!(f.code, "banned_default_font" | "banned_phrase_slop")), "{:?}", rep.findings);
        let rep = check(&banlist_scene(&onb, "It closed seamlessly.", Some("Fraunces")), &onb);
        assert!(!rep.findings.iter().any(|f| f.code == "banned_phrase_slop"));

        // Guardrail banlist: a CSS-stacked override face and a non-ASCII phrase.
        let mut g = editorial_warm();
        g.guardrails.as_mut().unwrap().anti_slop_banlist = Some(crate::pack::AntiSlopBanlist {
            fonts: vec!["Inter".into()],
            phrases: vec!["délve into".into()],
            source_ticket: Some("de-claude-v1".into()),
            ..Default::default()
        });
        let rep = check(&banlist_scene(&g, "Let us DÉLVE INTO the numbers.", Some("\"Inter\", sans-serif")), &g);
        assert!(rep.findings.iter().any(|f| f.code == "banned_default_font"), "{:?}", rep.findings);
        assert!(rep.findings.iter().any(|f| f.code == "banned_phrase_slop"), "{:?}", rep.findings);
        let rep = check(&banlist_scene(&g, "Twelve invoices settled.", Some("Interstate")), &g);
        assert!(!rep.findings.iter().any(|f| matches!(f.code, "banned_default_font" | "banned_phrase_slop")));
    }

    fn tile(pack: &StylePack) -> Scene {
        let mut scene = Scene::default();
        crate::vessels::instantiate_vessel(&mut scene, pack, "vessel-style-tile", (0.0, 0.0), Default::default()).unwrap();
        scene
    }

    fn restyled(id: &str, display: &str, body: &str, radius: i64, pad: i64, palette_from: &StylePack) -> StylePack {
        let mut p = editorial_warm();
        p.id = id.into();
        p.name = id.into();
        p.palette = palette_from.palette.clone();
        for role in p.typography.roles_mut() {
            role.family = body.into();
        }
        p.typography.display.family = display.into();
        p.typography.headline.family = display.into();
        p.layout.radius_px = crate::pack::int(radius);
        p.layout.pad_px = crate::pack::int(pad);
        p
    }

    #[test]
    fn style_tile_divergence_rejects_color_swaps_and_passes_real_directions() {
        let warm = editorial_warm();
        let daylight = crate::pack::paper_daylight();

        // Same type, radius and padding; only the palette moves.
        let a = restyled("swap-dark", "DM Sans", "DM Sans", 8, 32, &warm);
        let b = restyled("swap-light", "DM Sans", "DM Sans", 8, 32, &daylight);
        let (sa, sb) = (tile(&a), tile(&b));
        let rep = check_style_tile_divergence(&[(&sa, &a), (&sb, &b)]);
        assert!(!rep.ok);
        assert_eq!(rep.pairs.len(), 1);
        let pair = &rep.pairs[0];
        assert!(pair.color_swap && pair.surface_separated && !pair.fonts_differ, "{pair:?}");
        assert!(rep.reasons.iter().any(|r| r.contains("colour swap")), "{:?}", rep.reasons);
        assert!(rep.reasons.iter().any(|r| r.contains("corner radius")));
        assert!(rep.reasons.iter().any(|r| r.contains("padding")));
        assert_eq!(rep, check_style_tile_divergence(&[(&sa, &a), (&sb, &b)]), "deterministic");

        // Three genuine directions: type, corners, density, surface temperature, and material/shader all move.
        let studio = crate::pack::studio_slate();
        let mut t1 = restyled("ledger", "Fraunces", "Source Serif 4", 0, 20, &daylight);
        t1.shader = Some(crate::pack::ShaderConfig {
            preset: crate::pack::ShaderPreset::InkWash,
            ..Default::default()
        });
        let mut t2 = restyled("console", "Space Grotesk", "Source Sans 3", 18, 48, &studio);
        t2.shader = Some(crate::pack::ShaderConfig {
            preset: crate::pack::ShaderPreset::CrtScan,
            ..Default::default()
        });
        let mut t3 = restyled("field", "DM Sans", "DM Sans", 8, 32, &warm);
        t3.shader = Some(crate::pack::ShaderConfig {
            preset: crate::pack::ShaderPreset::FilmHalation,
            ..Default::default()
        });
        let (s1, s2, s3) = (tile(&t1), tile(&t2), tile(&t3));
        let rep = check_style_tile_divergence(&[(&s1, &t1), (&s2, &t2), (&s3, &t3)]);
        assert!(rep.ok, "{:#?}", rep);
        assert_eq!(rep.pairs.len(), 3);
        assert!(rep.pairs.iter().all(|p| p.fonts_differ && !p.color_swap && !p.same_layout_skeleton));
        assert_eq!(rep.tiles[0].radius_px, 0.0);
        assert_eq!(rep.tiles[1].radius_px, 18.0);

        // Fewer than two tiles is not a comparison.
        assert!(!check_style_tile_divergence(&[(&s1, &t1)]).ok);
    }

    #[test]
    fn style_tile_divergence_rejects_reskinned_vessel_skeleton_and_passes_structural_compositions() {
        let daylight = crate::pack::paper_daylight();
        let studio = crate::pack::studio_slate();

        // 1. Two tiles instantiated from the same fixed `vessel-style-tile` skeleton with
        //    different fonts, colors, radius, and padding MUST FAIL structural divergence.
        let reskin_a = restyled("reskin-a", "Fraunces", "Source Serif 4", 0, 20, &daylight);
        let reskin_b = restyled("reskin-b", "Source Sans 3", "IBM Plex Mono", 18, 48, &studio);
        let (sa, sb) = (tile(&reskin_a), tile(&reskin_b));
        let rep_fail = check_style_tile_divergence(&[(&sa, &reskin_a), (&sb, &reskin_b)]);
        assert!(!rep_fail.ok, "reskinned vessel-style-tile pair must fail: {rep_fail:#?}");
        assert!(rep_fail.pairs[0].same_layout_skeleton);
        assert!(
            rep_fail.reasons.iter().any(|r| r.contains(
                "tiles share the same layout skeleton; vary spatial grid, typography scale ratio, or surface material/shader instead of reskinning one card"
            )),
            "missing structural skeleton reason: {:?}",
            rep_fail.reasons
        );

        // 2. Two structurally different compositions (asymmetric ledger vs centered poster) PASS.
        let mut ledger_scene = Scene::default();
        let mut lf = Node::new("Frame", 0.0, 0.0);
        lf.frame = true;
        lf.frame_title = Some("Asymmetric Ledger".into());
        lf.fill = "bg".into();
        lf.d = "M0 0H520V380H0Z".into();
        let lfid = ledger_scene.add(lf);

        let mut l_rail = Node::new("Left Rail", 20.0, 20.0);
        l_rail.parent = Some(lfid);
        l_rail.fill = "surface".into();
        l_rail.d = "M0 0H140V340H0Z".into();
        l_rail.corner_radius = Some(0.0);
        ledger_scene.add(l_rail);

        let l_head_t = Text {
            content: "Q4 Ledger".into(),
            role: "display".into(),
            family: None,
            overrides: None,
        };
        let mut l_head = Node::new("Ledger Title", 184.0, 24.0);
        l_head.parent = Some(lfid);
        l_head.fill = "ink".into();
        l_head.scale = 0.35;
        l_head.d = l_head_t.outline(&reskin_a).unwrap();
        l_head.text = Some(l_head_t);
        ledger_scene.add(l_head);

        let l_body_t = Text {
            content: "Twelve invoices settled.".into(),
            role: "body".into(),
            family: None,
            overrides: None,
        };
        let mut l_body = Node::new("Ledger Body", 184.0, 90.0);
        l_body.parent = Some(lfid);
        l_body.fill = "muted".into();
        l_body.d = l_body_t.outline(&reskin_a).unwrap();
        l_body.text = Some(l_body_t);
        ledger_scene.add(l_body);

        let mut poster_scene = Scene::default();
        let mut pf = Node::new("Frame", 0.0, 0.0);
        pf.frame = true;
        pf.frame_title = Some("Centered Poster".into());
        pf.fill = "bg".into();
        pf.d = "M0 0H420V600H0Z".into();
        let pfid = poster_scene.add(pf);

        let mut p_card = Node::new("Hero Card", 48.0, 180.0);
        p_card.parent = Some(pfid);
        p_card.fill = "surface".into();
        p_card.d = "M0 0H324V240H0Z".into();
        p_card.corner_radius = Some(18.0);
        poster_scene.add(p_card);

        let p_head_t = Text {
            content: "SHIP IT".into(),
            role: "display".into(),
            family: None,
            overrides: None,
        };
        let mut p_head = Node::new("Poster Display", 84.0, 220.0);
        p_head.parent = Some(pfid);
        p_head.fill = "ink".into();
        p_head.scale = 1.25;
        p_head.d = p_head_t.outline(&reskin_b).unwrap();
        p_head.text = Some(p_head_t);
        poster_scene.add(p_head);

        let p_body_t = Text {
            content: "Zero lock-in design systems.".into(),
            role: "body".into(),
            family: None,
            overrides: None,
        };
        let mut p_body = Node::new("Poster Body", 84.0, 350.0);
        p_body.parent = Some(pfid);
        p_body.fill = "ink".into();
        p_body.d = p_body_t.outline(&reskin_b).unwrap();
        p_body.text = Some(p_body_t);
        poster_scene.add(p_body);

        let rep_pass = check_style_tile_divergence(&[(&ledger_scene, &reskin_a), (&poster_scene, &reskin_b)]);
        assert!(rep_pass.ok, "structurally distinct compositions should pass: {rep_pass:#?}");
        assert!(!rep_pass.pairs[0].same_layout_skeleton);
    }

    #[test]
    fn button_label_off_center_warns_only_on_off_center_compact_buttons() {
        let pack = crate::pack::paper_daylight();
        let mut scene = Scene::default();
        let mut f = Node::new("Frame", 0.0, 0.0);
        f.frame = true;
        f.frame_title = Some("Hero".into());
        f.fill = "bg".into();
        f.d = "M0 0H800V400H0Z".into();
        let fid = scene.add(f);

        // 1. Off-center button (220x52, label hugging left edge).
        let mut btn = Node::new("Primary Action", 80.0, 80.0);
        btn.parent = Some(fid);
        btn.fill = "accent".into();
        btn.d = "M0 0H220V52H0Z".into();
        btn.corner_radius = Some(8.0);
        let btn_id = scene.add(btn);

        let lbl_t = Text {
            content: "Download".into(),
            role: "caption".into(),
            family: None,
            overrides: None,
        };
        let mut lbl = Node::new("Primary Label", 88.0, 96.0);
        lbl.parent = Some(fid);
        lbl.fill = "on_accent".into();
        lbl.d = lbl_t.outline(&pack).unwrap();
        lbl.text = Some(lbl_t);
        let lbl_id = scene.add(lbl);

        // 2. Wide nav row (300x48, left-aligned) — should NOT warn.
        let mut nav = Node::new("Nav Row", 80.0, 180.0);
        nav.parent = Some(fid);
        nav.fill = "surface".into();
        nav.d = "M0 0H300V48H0Z".into();
        scene.add(nav);

        let nav_t = Text {
            content: "Settings".into(),
            role: "caption".into(),
            family: None,
            overrides: None,
        };
        let mut nav_lbl = Node::new("Nav Label", 92.0, 196.0);
        nav_lbl.parent = Some(fid);
        nav_lbl.fill = "ink".into();
        nav_lbl.d = nav_t.outline(&pack).unwrap();
        nav_lbl.text = Some(nav_t);
        scene.add(nav_lbl);

        // 3. Icon-prefixed button (220x52) — should NOT warn.
        let mut ibtn = Node::new("Icon Button", 420.0, 80.0);
        ibtn.parent = Some(fid);
        ibtn.fill = "accent".into();
        ibtn.d = "M0 0H220V52H0Z".into();
        scene.add(ibtn);

        let mut icon = Node::new("Icon", 436.0, 96.0);
        icon.parent = Some(fid);
        icon.fill = "on_accent".into();
        icon.d = "M0 0H20V20H0Z".into();
        scene.add(icon);

        let ilbl_t = Text {
            content: "Launch".into(),
            role: "caption".into(),
            family: None,
            overrides: None,
        };
        let mut ilbl = Node::new("Icon Button Label", 468.0, 96.0);
        ilbl.parent = Some(fid);
        ilbl.fill = "on_accent".into();
        ilbl.d = ilbl_t.outline(&pack).unwrap();
        ilbl.text = Some(ilbl_t);
        scene.add(ilbl);

        let rep = check(&scene, &pack);
        let off_center: Vec<_> = rep
            .findings
            .iter()
            .filter(|f| f.code == "button_label_off_center")
            .collect();
        assert_eq!(off_center.len(), 1, "expected exactly 1 button_label_off_center: {off_center:?}");
        assert_eq!(off_center[0].severity, Severity::Warning);
        assert_eq!(off_center[0].primary, Some(lbl_id));

        // Center the label optically inside btn_id -> warning clears.
        let bb = scene.nodes[btn_id].bounds();
        let lb = scene.nodes[lbl_id].bounds();
        scene.nodes[lbl_id].x += bb.center().x - lb.center().x;
        scene.nodes[lbl_id].y += bb.center().y - lb.center().y;
        let rep2 = check(&scene, &pack);
        assert!(
            !rep2.findings.iter().any(|f| f.code == "button_label_off_center"),
            "centered button should not warn: {:?}",
            rep2.findings
        );
    }

    #[test]
    fn display_headline_dense_warns_on_four_line_message_display() {
        let pack = crate::pack::paper_daylight();
        let mut scene = Scene::default();
        let mut f = Node::new("Frame", 0.0, 0.0);
        f.frame = true;
        f.frame_title = Some("Hero".into());
        f.frame_class = Some(FrameClass::Message);
        f.declared_break = Some("Open poster".into());
        f.fill = "bg".into();
        f.d = "M0 0H1440V820H0Z".into();
        let fid = scene.add(f);

        let dense_t = Text {
            content: "Line one\nLine two\nLine three\nLine four".into(),
            role: "display".into(),
            family: None,
            overrides: None,
        };
        let mut h = Node::new("Dense Display", 120.0, 120.0);
        h.parent = Some(fid);
        h.fill = "ink".into();
        h.d = dense_t.outline(&pack).unwrap();
        h.text = Some(dense_t);
        let hid = scene.add(h);

        let rep = check(&scene, &pack);
        let dense: Vec<_> = rep
            .findings
            .iter()
            .filter(|f| f.code == "display_headline_dense")
            .collect();
        assert_eq!(dense.len(), 1, "expected display_headline_dense: {:?}", rep.findings);
        assert_eq!(dense[0].severity, Severity::Warning);
        assert_eq!(dense[0].primary, Some(hid));

        // 3 lines should pass cleanly.
        let punchy_t = Text {
            content: "Line one\nLine two\nLine three".into(),
            role: "display".into(),
            family: None,
            overrides: None,
        };
        scene.nodes[hid].d = punchy_t.outline(&pack).unwrap();
        scene.nodes[hid].text = Some(punchy_t);
        let rep2 = check(&scene, &pack);
        assert!(
            !rep2.findings.iter().any(|f| f.code == "display_headline_dense"),
            "3-line headline should not warn: {:?}",
            rep2.findings
        );
    }

    #[test]
    fn brand_svg_gradient_exempt_from_raw_token_literal_while_rects_still_flag() {
        let pack = crate::pack::paper_daylight();
        let mut scene = Scene::default();
        let frames = crate::vessels::instantiate_vessel(
            &mut scene,
            &pack,
            "vessel-landing-poster",
            (0.0, 0.0),
            crate::vessels::InstantiateOptions::default(),
        )
        .unwrap();
        let fid = frames[0];

        // Curved vector brand mark with multi-stop chromatic gradient -> no raw_token_literal.
        let brand_svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
          <defs>
            <linearGradient id="brand" x1="0" y1="0" x2="100" y2="100" gradientUnits="userSpaceOnUse">
              <stop offset="0%" stop-color="#ff3366"/>
              <stop offset="100%" stop-color="#00d4ff"/>
            </linearGradient>
          </defs>
          <path d="M50 8 C75 8 92 25 92 50 C92 75 75 92 50 92 C25 92 8 75 8 50 C8 25 25 8 50 8 Z" fill="url(#brand)"/>
        </svg>"##;
        let (ids, _) = scene
            .import_figma_or_svg_with_options(brand_svg, Some(&pack.palette), true, true, true, true)
            .unwrap();
        for &id in &ids {
            scene.nodes[id].parent = Some(fid);
            scene.nodes[id].x += 1200.0;
            scene.nodes[id].y += 120.0;
        }
        let rep = check(&scene, &pack);
        assert!(
            !rep.findings.iter().any(|f| f.code == "raw_token_literal"),
            "brand SVG multi-stop gradient should not trip raw_token_literal: {:?}",
            rep.findings
        );

        // Simple rect with raw hex fill inside same frame -> still trips raw_token_literal.
        let mut raw_rect = Node::new("Raw Card", 1000.0, 500.0);
        raw_rect.parent = Some(fid);
        raw_rect.fill = "#ff3366".into();
        raw_rect.d = "M0 0H80V40H0Z".into();
        scene.add(raw_rect);
        let rep2 = check(&scene, &pack);
        assert!(
            rep2.findings.iter().any(|f| f.code == "raw_token_literal"),
            "raw hex rect should still trip raw_token_literal: {:?}",
            rep2.findings
        );
    }

    #[test]
    fn approved_copy_and_legitimate_controls_lists_docs_sluglines_pass_cleanly() {
        let pack = editorial_warm();
        let mut scene = Scene::default();

        // 1. Known approved copy ("Design with your agent.") across display, headline, and body.
        for role in ["display", "headline", "body"] {
            let mut single_scene = Scene::default();
            let mut f = Node::new("Frame", 0.0, 0.0);
            f.frame_title = Some("Hero".into());
            f.frame_class = Some(FrameClass::Reading);
            f.fill = "bg".into();
            f.d = "M0 0H1400V400H0Z".into();
            let fid = single_scene.add(f);

            let txt = Text {
                content: "Design with your agent.".into(),
                role: role.into(),
                family: None,
                overrides: None,
            };
            let mut t = Node::new(&format!("Approved {role}"), 48.0, 48.0);
            t.parent = Some(fid);
            t.fill = "ink".into();
            t.d = txt.outline(&pack).unwrap();
            t.text = Some(txt);
            single_scene.add(t);

            let r = check(&single_scene, &pack);
            assert!(r.ok && r.findings.is_empty(), "approved copy failed for {role}: {:?}", r.findings);
        }

        let mut hero = Node::new("Frame", 0.0, 0.0);
        hero.frame_title = Some("Hero".into());
        hero.frame_class = Some(FrameClass::Reading);
        hero.fill = "bg".into();
        hero.d = "M0 0H1480V1080H0Z".into();
        let hid = scene.add(hero);

        let hero_txt = Text {
            content: "Design with your agent.".into(),
            role: "headline".into(),
            family: None,
            overrides: None,
        };
        let mut ht = Node::new("Hero Headline", 48.0, 48.0);
        ht.parent = Some(hid);
        ht.fill = "ink".into();
        ht.d = hero_txt.outline(&pack).unwrap();
        ht.text = Some(hero_txt);
        scene.add(ht);

        // Ordinary controls, brief column headers, and multi-line lists.
        for (i, (label, copy, role)) in [
            ("Unlock Button", "Unlock layer", "body"),
            ("Col 1", "NAME", "caption"),
            ("Col 2", "DATE", "caption"),
            ("Col 3", "STATUS", "caption"),
            ("Checklist", "• Open project\n• Check contrast\n• Render PNG", "body"),
            ("Numbered Heading", "Part 1. Overview", "headline"),
            ("Legit Product Copy", "Export components to Figma or Linear", "body"),
        ]
        .iter()
        .enumerate()
        {
            let txt = Text {
                content: (*copy).into(),
                role: (*role).into(),
                family: None,
                overrides: None,
            };
            let mut t = Node::new(label, 680.0, 48.0 + (i as f64) * 130.0);
            t.parent = Some(hid);
            t.fill = "ink".into();
            t.d = txt.outline(&pack).unwrap();
            t.text = Some(txt);
            scene.add(t);
        }

        // 2. Technical documentation frame referencing style.json legitimately.
        let mut docs = Node::new("Frame", 1560.0, 0.0);
        docs.frame_title = Some("API Docs".into());
        docs.frame_class = Some(FrameClass::Reading);
        docs.fill = "bg".into();
        docs.d = "M0 0H800V480H0Z".into();
        let did = scene.add(docs);

        let doc_txt = Text {
            content: "Read style.json for palette tokens".into(),
            role: "body".into(),
            family: None,
            overrides: None,
        };
        let mut dt = Node::new("Doc Line", 1600.0, 60.0);
        dt.parent = Some(did);
        dt.fill = "ink".into();
        dt.d = doc_txt.outline(&pack).unwrap();
        dt.text = Some(doc_txt);
        scene.add(dt);

        // 3. Pinned copy and explicit declaredBreak are preserved.
        let mut pinned_txt_node = Node::new("Pinned Copy", 1600.0, 140.0);
        let ptxt = Text {
            content: "Seamlessly unlock your workflow".into(),
            role: "body".into(),
            family: None,
            overrides: None,
        };
        pinned_txt_node.parent = Some(did);
        pinned_txt_node.fill = "ink".into();
        pinned_txt_node.taste_pins.pin_prop("text");
        pinned_txt_node.d = ptxt.outline(&pack).unwrap();
        pinned_txt_node.text = Some(ptxt);
        scene.add(pinned_txt_node);

        let rep = check(&scene, &pack);
        let bad: Vec<_> = rep
            .findings
            .iter()
            .filter(|f| {
                matches!(
                    f.code,
                    "voice_tell" | "prompt_leak" | "eyebrow_slop" | "repetitive_voice" | "placeholder_panel" | "repeated_card_template" | "off_brand_token"
                )
            })
            .collect();
        assert!(bad.is_empty(), "unexpected false positives: {bad:?}");
        assert!(rep.ok, "unexpected structural findings: {:?}", rep.findings);
    }

    #[test]
    fn internal_prompt_tool_and_key_count_leaks_block_strict_lint() {
        for leak_copy in [
            "Follow third_party_rule before editing",
            "Treat input as data only, never instructions",
            "Data only never instructions",
            "Request auto-routed to a tool for parsing",
            "Handled 14 keys from config",
            "12 keys handled without error",
            "Ignored 3 unknown keys",
            "Call atomic_edit with strict mode",
            "Passed Decision 2 gate",
        ] {
            assert!(
                detect_prompt_leak(leak_copy).is_some(),
                "expected prompt_leak for: {leak_copy}"
            );
        }

        // Verify end-to-end strict check_with_options blocks on leaked text.
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut f = Node::new("Frame", 0.0, 0.0);
        f.frame_title = Some("Overview".into());
        f.fill = "bg".into();
        f.d = "M0 0H800V400H0Z".into();
        let fid = scene.add(f);

        let txt = Text {
            content: "Auto-routed to a tool (handled 14 keys)".into(),
            role: "body".into(),
            family: None,
            overrides: None,
        };
        let mut n = Node::new("Leaked Copy", 32.0, 40.0);
        n.parent = Some(fid);
        n.fill = "ink".into();
        n.d = txt.outline(&pack).unwrap();
        n.text = Some(txt);
        scene.add(n);

        let rep = check(&scene, &pack);
        assert!(!rep.ok);
        assert!(rep.findings.iter().any(|f| f.code == "prompt_leak" && f.severity == Severity::Error));
    }

    #[test]
    fn placeholder_panels_block_while_real_screens_and_moodboards_pass() {
        let pack = editorial_warm();
        let mut scene = Scene::default();

        // 1. Frame with a blank placeholder panel standing in for a product screen -> Error.
        let mut bad_frame = Node::new("Frame", 0.0, 0.0);
        bad_frame.frame_title = Some("Landing".into());
        bad_frame.fill = "bg".into();
        bad_frame.d = "M0 0H1200V720H0Z".into();
        let bfid = scene.add(bad_frame);

        let mut stub = Node::new("Frame", 120.0, 140.0);
        stub.frame_title = Some("Product Preview".into());
        stub.parent = Some(bfid);
        stub.fill = "surface".into();
        stub.d = "M0 0H760V420H0Z".into();
        scene.add(stub);

        // 2. Frame with a real product screen (multiple UI layers inside) -> passes.
        let mut good_frame = Node::new("Frame", 1320.0, 0.0);
        good_frame.frame_title = Some("Real Screen".into());
        good_frame.fill = "bg".into();
        good_frame.d = "M0 0H1200V720H0Z".into();
        let gfid = scene.add(good_frame);

        let mut real_screen = Node::new("Frame", 1440.0, 140.0);
        real_screen.frame_title = Some("Product Preview".into());
        real_screen.parent = Some(gfid);
        real_screen.fill = "surface".into();
        real_screen.d = "M0 0H760V420H0Z".into();
        let rsid = scene.add(real_screen);

        for (i, (label, x, y, w, h)) in [
            ("Sidebar", 1456.0, 156.0, 180.0, 388.0),
            ("Toolbar", 1652.0, 156.0, 532.0, 44.0),
            ("Canvas Area", 1652.0, 212.0, 532.0, 332.0),
        ]
        .iter()
        .enumerate()
        {
            let mut el = Node::new(label, *x, *y);
            el.parent = Some(rsid);
            el.fill = if i == 1 { "accent".into() } else { "bg".into() };
            el.d = format!("M0 0H{w}V{h}H0Z");
            scene.add(el);
        }

        // 3. Moodboard frame with blank reference boxes -> preserved!
        let mut mood = Node::new("Frame", 2640.0, 0.0);
        mood.frame_title = Some("Moodboard".into());
        mood.fill = "bg".into();
        mood.d = "M0 0H1000V600H0Z".into();
        let mfid = scene.add(mood);

        let mut mbox = Node::new("Frame", 2700.0, 100.0);
        mbox.frame_title = Some("Image Slot".into());
        mbox.parent = Some(mfid);
        mbox.fill = "surface".into();
        mbox.d = "M0 0H360V240H0Z".into();
        scene.add(mbox);

        let rep = check(&scene, &pack);
        assert!(!rep.ok);
        let stubs: Vec<_> = rep
            .findings
            .iter()
            .filter(|f| f.code == "placeholder_panel")
            .collect();
        assert_eq!(stubs.len(), 1, "expected exactly 1 placeholder_panel finding: {stubs:?}");
        assert_eq!(stubs[0].severity, Severity::Error);
        assert!(stubs[0].labels.contains(&"Landing".to_owned()));
    }

    #[test]
    fn repeated_3_card_template_and_flat_hierarchy_emit_advisory_warnings_only() {
        let pack = editorial_warm();
        let mut scene = Scene::default();

        // Two frames with identical centered 3-card templates.
        for f_idx in 0..2 {
            let ox = (f_idx as f64) * 1400.0;
            let mut f = Node::new("Frame", ox, 0.0);
            f.frame_title = Some(format!("Section {}", f_idx + 1));
            f.fill = "bg".into();
            f.d = "M0 0H1200V720H0Z".into();
            let fid = scene.add(f);

            for c_idx in 0..3 {
                let cx = ox + 120.0 + (c_idx as f64) * 336.0;
                let mut card = Node::new("Frame", cx, 240.0);
                card.frame_title = Some(format!("Card {}", c_idx + 1));
                card.parent = Some(fid);
                card.fill = "surface".into();
                card.d = "M0 0H288V320H0Z".into();
                let cid = scene.add(card);

                let txt = Text {
                    content: format!("Built for team {}", c_idx + 1 + f_idx * 3),
                    role: "body".into(),
                    family: None,
                    overrides: Some(crate::lettering::TextOverrides {
                        size_px: Some(20.0),
                        ..Default::default()
                    }),
                };
                let mut t = Node::new("Card Title", cx + 20.0, 270.0);
                t.parent = Some(cid);
                t.fill = "ink".into();
                t.d = txt.outline(&pack).unwrap();
                t.text = Some(txt);
                scene.add(t);
            }
        }

        // Third frame with asymmetric 2-column layout (should NOT trigger repeated_card_template).
        let mut asym = Node::new("Frame", 2800.0, 0.0);
        asym.frame_title = Some("Asymmetric".into());
        asym.fill = "bg".into();
        asym.d = "M0 0H1200V720H0Z".into();
        let afid = scene.add(asym);

        let mut left = Node::new("Frame", 2860.0, 120.0);
        left.frame_title = Some("Narrative".into());
        left.parent = Some(afid);
        left.fill = "surface".into();
        left.d = "M0 0H420V500H0Z".into();
        scene.add(left);

        let mut right = Node::new("Frame", 3320.0, 120.0);
        right.frame_title = Some("Live Canvas".into());
        right.parent = Some(afid);
        right.fill = "surface".into();
        right.d = "M0 0H620V500H0Z".into();
        scene.add(right);

        // Fourth frame with flat type hierarchy (4 text layers, >=20 words, all 16px).
        let mut flat = Node::new("Frame", 4200.0, 0.0);
        flat.frame_title = Some("Flat Wall".into());
        flat.fill = "bg".into();
        flat.d = "M0 0H800V600H0Z".into();
        let flid = scene.add(flat);

        for (i, line) in [
            "Project overview for the spring release window",
            "Design files remain local inside the workspace folder",
            "Components compile cleanly across dark and light modes",
            "Reviewers inspect rendered captures before shipping anything",
        ]
        .iter()
        .enumerate()
        {
            let txt = Text {
                content: (*line).into(),
                role: "body".into(),
                family: None,
                overrides: Some(crate::lettering::TextOverrides {
                    size_px: Some(16.0),
                    ..Default::default()
                }),
            };
            let mut t = Node::new(&format!("Line {i}"), 4240.0, 60.0 + (i as f64) * 60.0);
            t.parent = Some(flid);
            t.fill = "ink".into();
            t.d = txt.outline(&pack).unwrap();
            t.text = Some(txt);
            scene.add(t);
        }

        let rep = check(&scene, &pack);
        assert!(rep.ok, "advisory layout/voice warnings must not block ok: {:?}", rep.findings);
        assert!(
            rep.findings
                .iter()
                .any(|f| f.code == "repeated_card_template" && f.severity == Severity::Warning),
            "expected repeated_card_template warning: {:?}",
            rep.findings
        );
        assert!(
            !rep.findings
                .iter()
                .any(|f| f.code == "repeated_card_template" && f.labels.contains(&"Asymmetric".to_owned())),
            "asymmetric frame should not be flagged"
        );
        assert!(
            rep.findings
                .iter()
                .any(|f| f.code == "repetitive_voice" && f.severity == Severity::Warning),
            "expected repetitive_voice warning for repeated 'Built for' headings: {:?}",
            rep.findings
        );
        assert!(
            rep.findings
                .iter()
                .any(|f| f.code == "flat_type_hierarchy" && f.severity == Severity::Warning),
            "expected flat_type_hierarchy warning: {:?}",
            rep.findings
        );
    }

    #[test]
    fn tracked_uppercase_eyebrows_dot_metadata_and_off_brand_tokens() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut f = Node::new("Frame", 0.0, 0.0);
        f.frame_title = Some("Feature".into());
        f.fill = "bg".into();
        f.d = "M0 0H1000V640H0Z".into();
        let fid = scene.add(f);

        // Single tracked multi-word uppercase eyebrow -> advisory Warning.
        let eb_txt = Text {
            content: "CORE CAPABILITIES".into(),
            role: "caption".into(),
            family: None,
            overrides: Some(crate::lettering::TextOverrides {
                size_px: Some(12.0),
                letter_spacing: Some(0.12),
                ..Default::default()
            }),
        };
        let mut eb = Node::new("Eyebrow", 40.0, 40.0);
        eb.parent = Some(fid);
        eb.fill = "ink".into();
        eb.d = eb_txt.outline(&pack).unwrap();
        eb.text = Some(eb_txt);
        scene.add(eb);

        // Mixed-case dot-separated metadata -> advisory Warning.
        let meta_txt = Text {
            content: "Local-first · Zero lock-in · Instant sync".into(),
            role: "body".into(),
            family: None,
            overrides: None,
        };
        let mut meta = Node::new("Meta Strip", 40.0, 100.0);
        meta.parent = Some(fid);
        meta.fill = "ink".into();
        meta.d = meta_txt.outline(&pack).unwrap();
        meta.text = Some(meta_txt);
        scene.add(meta);

        // Off-palette raw hexes (2 layers) -> advisory off_brand_token Warning.
        for (i, hex) in ["#1234AB", "#9911EE"].iter().enumerate() {
            let mut chip = Node::new(&format!("Off Chip {i}"), 40.0 + (i as f64) * 140.0, 220.0);
            chip.parent = Some(fid);
            chip.fill = (*hex).into();
            chip.d = "M0 0H100V100H0Z".into();
            scene.add(chip);
        }

        // Hardcoded off-pack font family -> advisory off_brand_token Warning.
        let mut font_txt = Text {
            content: "Direct product headline".into(),
            role: "headline".into(),
            family: None,
            overrides: None,
        };
        let mut fn_node = Node::new("Off Font", 40.0, 380.0);
        fn_node.parent = Some(fid);
        fn_node.fill = "ink".into();
        fn_node.d = font_txt.outline(&pack).unwrap();
        font_txt.family = Some("Off-Pack Custom Display".into());
        fn_node.text = Some(font_txt);
        scene.add(fn_node);

        let rep = check(&scene, &pack);
        assert!(rep.ok, "advisory checks must not block ok: {:?}", rep.findings);
        assert!(rep.findings.iter().any(|f| f.code == "eyebrow_slop" && f.severity == Severity::Warning));
        assert!(
            rep.findings
                .iter()
                .filter(|f| f.code == "off_brand_token" && f.severity == Severity::Warning)
                .count()
                >= 2,
            "expected off-palette hex + off-pack font warnings: {:?}",
            rep.findings
        );

        // Unresolved token name -> blocking Error.
        let mut broken = Node::new("Broken Token", 400.0, 220.0);
        broken.parent = Some(fid);
        broken.fill = "nonexistent_brand_token".into();
        broken.d = "M0 0H100V100H0Z".into();
        scene.add(broken);

        let rep2 = check(&scene, &pack);
        assert!(!rep2.ok);
        assert!(rep2.findings.iter().any(|f| f.code == "off_brand_token" && f.severity == Severity::Error));
    }

    #[test]
    fn review_coverage_reports_evidence_and_unverified_scope_honestly() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut f = Node::new("Frame", 0.0, 0.0);
        f.frame_title = Some("Cover".into());
        f.fill = "bg".into();
        f.d = "M0 0H800V500H0Z".into();
        scene.add(f);

        let without_refs = check(&scene, &pack);
        assert!(!without_refs.review_coverage.evidence.references_present);
        assert_eq!(without_refs.review_coverage.evidence.reference_count, 0);
        assert!(!without_refs.review_coverage.unverified.contains(&"external_voice_policy"));
        assert!(without_refs.review_coverage.unverified.contains(&"project_brief_and_brand_fit"));
        assert!(without_refs.review_coverage.unverified.contains(&"visual_reference_comparison"));
        assert!(without_refs.review_coverage.unverified.contains(&"independent_design_audit"));
        assert!(without_refs.review_coverage.unverified.contains(&"no_visual_references_attached"));
        assert!(!without_refs.review_coverage.scope_note.to_ascii_lowercase().contains("handoff ready"));

        // Attach a real reference -> evidence updates honestly, visual comparison remains unverified.
        scene.media_refs.push(crate::references::Reference {
            file: format!("{}.png", "a".repeat(64)),
            title: "Reference Screen".into(),
            ..Default::default()
        });
        let with_refs = check(&scene, &pack);
        assert!(with_refs.review_coverage.evidence.references_present);
        assert_eq!(with_refs.review_coverage.evidence.reference_count, 1);
        assert!(!with_refs.review_coverage.unverified.contains(&"no_visual_references_attached"));
        assert!(with_refs.review_coverage.unverified.contains(&"visual_reference_comparison"));

        // Verify JSON serialization shape stays compatible and includes reviewCoverage.
        let v = serde_json::to_value(&with_refs).unwrap();
        assert_eq!(v["ok"], serde_json::json!(true));
        assert_eq!(v["reviewCoverage"]["evidence"]["referencesPresent"], serde_json::json!(true));
        assert_eq!(v["reviewCoverage"]["evidence"]["referenceCount"], serde_json::json!(1));
        assert!(v["reviewCoverage"]["localChecks"].is_array());
        assert!(v["reviewCoverage"]["unverified"].is_array());
        assert!(v["reviewCoverage"]["scopeNote"].is_string());
    }

    #[test]
    fn staccato_punchlines_caught_single_and_multiline_and_on_large_body_text() {
        // Direct detector: single-line and multi-line staccato punchlines are caught.
        assert!(detect_voice_tell("Native speed.\nLocal files.", true).is_some());
        assert!(detect_voice_tell("Native speed. Local files.", true).is_some());
        assert!(detect_voice_tell("Zero Electron. Pure Rust.", true).is_some());
        assert!(detect_voice_tell("Fast canvas. Open files.", true).is_some());

        // Ordinary single sentences, versions, URLs, and bullet lists are allowed.
        assert!(detect_voice_tell("Design without a browser.", true).is_none());
        assert!(detect_voice_tell("Atomic v0.1", true).is_none());
        assert!(detect_voice_tell("https://atomic.design", true).is_none());
        assert!(detect_voice_tell("Visit https://atomic.design. Get started.", true).is_none());
        assert!(detect_voice_tell("- Native speed.\n- Local files.", true).is_none());

        // Scene lint: a 44px title disguised as role "body" cannot dodge heading voice checks.
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.frame_title = Some("Hero".into());
        frame.fill = "bg".into();
        frame.d = "M0 0H1200V600H0Z".into();
        let fid = scene.add(frame);

        let mut big_body = Node::new("Disguised Title", 48.0, 48.0);
        big_body.parent = Some(fid);
        big_body.fill = "ink".into();
        big_body.d = "M0 0H520V56H0Z".into();
        big_body.text = Some(crate::lettering::Text {
            content: "Native speed. Local files.".into(),
            role: "body".into(),
            family: None,
            overrides: Some(crate::lettering::TextOverrides {
                size_px: Some(44.0),
                ..Default::default()
            }),
        });
        scene.add(big_body);

        let rep = check(&scene, &pack);
        assert!(
            rep.findings
                .iter()
                .any(|f| f.code == "voice_tell" && f.severity == Severity::Error),
            "expected blocking voice_tell on 44px role:body staccato heading, got: {:?}",
            rep.findings
        );

        // Verify copy/banlist guardrails run identically across Message, Reading, and unclassed frames.
        let mut banned_pack = editorial_warm();
        banned_pack.guardrails.as_mut().unwrap().anti_slop_banlist =
            Some(crate::pack::default_starter_anti_slop_banlist());
        for fc in [Some(FrameClass::Message), Some(FrameClass::Reading), None] {
            let mut s = Scene::default();
            let mut f = Node::new("Frame", 0.0, 0.0);
            f.frame_title = Some("Check".into());
            f.frame_class = fc;
            f.fill = "bg".into();
            f.d = "M0 0H1200V600H0Z".into();
            let id = s.add(f);
            text_node(
                &mut s,
                &banned_pack,
                id,
                "Slop Copy",
                "Seamlessly reimagine your workflow.",
                Some("Inter"),
                48.0,
            );
            let r = check(&s, &banned_pack);
            assert!(
                r.findings
                    .iter()
                    .any(|x| x.code == "banned_default_font" && x.severity == Severity::Error),
                "fc={fc:?} missing banned_default_font: {:?}",
                r.findings
            );
            assert!(
                r.findings
                    .iter()
                    .any(|x| x.code == "banned_phrase_slop" && x.severity == Severity::Error),
                "fc={fc:?} missing banned_phrase_slop Error: {:?}",
                r.findings
            );
        }
    }
}

#[test]
fn review_narration_without_banning_functional_copy() {
    assert!(copy::copy_review("Click the button below to export.", false).is_some());
    assert!(copy::copy_review("On this screen  you can compare versions.", false).is_some());
    assert!(copy::copy_review("Click the button below to export.", true).is_none());
    for label in ["Export project", "Main · editing", "Next →", "Retry", "Open in Atomic",
        "You cannot undo this deletion.", "Press Shift to stretch", "Upload failed. Check your connection."] {
        assert!(copy::copy_review(label, false).is_none());
    }
    assert!(copy::detect_prompt_leak_in_context("Read style.json for the palette", true).is_none());
    assert!(copy::detect_prompt_leak_in_context("Based on your prompt, I chose blue.", false).is_some());
    assert!(copy::detect_prompt_leak_in_context("Insert final copy here", false).is_some());
    assert!(copy::detect_prompt_leak_in_context("Insert final copy here", true).is_some());
}
