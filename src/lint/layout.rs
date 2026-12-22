//! Structural layout, fake placeholder panel, repeated card shell, hierarchy, and off-brand token checks.

use crate::lint::copy::{is_moodboard_or_reference_frame, is_technical_doc_frame, node_is_pinned};
use crate::lint::{
    Finding, LintOptions, Severity, effective_declared_break, is_decorative_chrome, label_looks_wip,
    node_id_str, owning_frame, round2,
};
use crate::pack::{StylePack, num, parse_hex};
use crate::scene::{Id, Node, Scene};
use kurbo::Rect;
use std::collections::{HashMap, HashSet};

fn frame_skips_layout_heuristics(node: &Node) -> bool {
    node.draft
        || node.explore
        || label_looks_wip(node.label())
        || is_moodboard_or_reference_frame(node)
}

fn node_has_rich_visual_fill(n: &Node) -> bool {
    n.active_image_fill().is_some()
        || n.gradient.is_some()
        || n.mesh.is_some()
        || n.shaded()
        || n.fills.iter().any(|f| {
            f.visible
                && f.opacity > 0.0
                && !matches!(f.kind, crate::scene::FillKind::Solid { .. })
        })
}

fn label_signals_screen_or_placeholder(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    const PHRASES: [&str; 22] = [
        "placeholder",
        "mockup",
        "screenshot",
        "screen preview",
        "product preview",
        "app preview",
        "ui preview",
        "product screen",
        "app screen",
        "canvas preview",
        "demo screen",
        "preview panel",
        "product ui",
        "window preview",
        "dashboard preview",
        "screen mockup",
        "device frame",
        "viewport",
        "image slot",
        "media slot",
        "hero visual",
        "product visual",
    ];
    PHRASES.iter().any(|p| lower.contains(p))
}

fn text_signals_fake_screen_stub(text: &str) -> bool {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() || lower.split_whitespace().count() > 12 {
        return false;
    }
    const STUB_PHRASES: [&str; 24] = [
        "product screenshot",
        "app screenshot",
        "ui mockup",
        "product mockup",
        "product preview",
        "app preview",
        "ui preview",
        "screen placeholder",
        "image placeholder",
        "visual placeholder",
        "media placeholder",
        "screenshot here",
        "screenshot goes here",
        "preview goes here",
        "mockup goes here",
        "visual goes here",
        "image goes here",
        "insert screenshot",
        "insert image",
        "insert product",
        "demo screen",
        "product ui preview",
        "product ui",
        "interactive preview",
    ];
    if STUB_PHRASES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    matches!(
        lower.as_str(),
        "screenshot" | "mockup" | "preview" | "product screen" | "app screen" | "coming soon" | "ui here"
    )
}

fn rect_encloses(outer: Rect, inner: Rect) -> bool {
    inner.x0 >= outer.x0 - 2.0
        && inner.y0 >= outer.y0 - 2.0
        && inner.x1 <= outer.x1 + 2.0
        && inner.y1 <= outer.y1 + 2.0
}

/// Detects blank or stubbed placeholder panels standing in for real product screens.
/// Blocking Error for objectively clear fake placeholder panels; preserves real UI screens,
/// image/shader/gradient panels, moodboards, drafts, pinned nodes, and `declaredBreak`.
pub(super) fn check_placeholder_panels(
    scene: &Scene,
    cached_bounds: &[(Id, Rect)],
    bounds_map: &HashMap<Id, Rect>,
    opts: &LintOptions,
    emit: &mut impl FnMut(Finding),
) {
    // Index direct visible children by parent for O(1) lookup.
    let mut children_by_parent: HashMap<Id, Vec<Id>> = HashMap::new();
    for &(id, _) in cached_bounds {
        if let Some(pid) = scene.nodes[id].parent {
            children_by_parent.entry(pid).or_default().push(id);
        }
    }

    let mut flagged: HashSet<Id> = HashSet::new();

    for &(id, b) in cached_bounds {
        let n = &scene.nodes[id];
        if n.is_section() || n.text.is_some() || n.parent.is_none() {
            continue;
        }
        // Only inspect substantial panels (never icons, buttons, pills, dividers, or swatches).
        if b.width() < 200.0 || b.height() < 120.0 || b.width() * b.height() < 24_000.0 {
            continue;
        }
        if node_has_rich_visual_fill(n) || node_is_pinned(scene, id) {
            continue;
        }
        let Some(root_id) = owning_frame(scene, id) else {
            continue;
        };
        if let Some(root) = scene.nodes.get(root_id)
            && frame_skips_layout_heuristics(root)
        {
            continue;
        }

        // Gather visible nodes inside this panel: either descendants (for a child Frame) or
        // later siblings geometrically enclosed within this panel's bounds (for a shape panel).
        let mut inner_text: Vec<Id> = Vec::new();
        let mut inner_visuals: usize = 0;

        if n.is_frame() {
            let mut stack = children_by_parent.get(&id).cloned().unwrap_or_default();
            let mut visited = 0usize;
            while let Some(cid) = stack.pop() {
                visited += 1;
                if visited > 128 {
                    break;
                }
                let Some(cn) = scene.nodes.get(cid) else {
                    continue;
                };
                if cn.hidden {
                    continue;
                }
                if cn.text.is_some() {
                    inner_text.push(cid);
                } else if !cn.is_frame() || node_has_rich_visual_fill(cn) {
                    inner_visuals += 1;
                }
                if let Some(grand) = children_by_parent.get(&cid) {
                    stack.extend_from_slice(grand);
                }
            }
        } else if let Some(pid) = n.parent
            && let Some(sibs) = children_by_parent.get(&pid)
        {
            let mut seen_self = false;
            for &sid in sibs {
                if sid == id {
                    seen_self = true;
                    continue;
                }
                if !seen_self {
                    continue;
                }
                let Some(&sb) = bounds_map.get(&sid) else {
                    continue;
                };
                if !rect_encloses(b, sb) {
                    continue;
                }
                let sn = &scene.nodes[sid];
                if sn.text.is_some() {
                    inner_text.push(sid);
                } else {
                    inner_visuals += 1;
                }
            }
        }

        // If the panel contains substantial real UI structure (>= 3 visual elements or >= 3 text items), it's a real screen.
        if inner_visuals >= 3 || inner_text.len() >= 3 {
            continue;
        }

        let panel_named_like_screen = label_signals_screen_or_placeholder(n.label());
        let has_stub_text = inner_text.iter().any(|&tid| {
            scene.nodes[tid]
                .text
                .as_ref()
                .is_some_and(|t| text_signals_fake_screen_stub(&t.content))
        });

        let blank_named_screen =
            panel_named_like_screen && inner_visuals == 0 && (inner_text.is_empty() || has_stub_text);
        let stubbed_panel = has_stub_text && inner_visuals <= 1 && inner_text.len() <= 2;

        if (blank_named_screen || stubbed_panel) && flagged.insert(id) {
            let reason = if inner_text.is_empty() && inner_visuals == 0 {
                "blank panel with no real UI content or image"
            } else {
                "placeholder stub label standing in for a real product screen"
            };
            let frame_label = scene.nodes[root_id].label().to_owned();
            emit(Finding {
                code: "placeholder_panel",
                severity: if opts.skip_drafts {
                    Severity::Warning
                } else {
                    Severity::Error
                },
                node_ids: vec![node_id_str(id), node_id_str(root_id)],
                labels: vec![n.label().to_owned(), frame_label.clone()],
                message: format!(
                    "Panel '{}' in '{}' is a {}: replace with real UI layers or an actual product capture",
                    n.label(),
                    frame_label,
                    reason
                ),
                metrics: Some(serde_json::json!({
                    "width": round2(b.width()),
                    "height": round2(b.height()),
                    "innerTextCount": inner_text.len(),
                    "innerVisualCount": inner_visuals,
                })),
                fixable: false,
                primary: Some(id),
                secondary: Some(root_id),
            });
        }
    }
}

#[derive(Clone, Debug)]
struct CardRowInfo {
    frame_id: Id,
    frame_label: String,
    card_ids: Vec<Id>,
    card_count: usize,
    centered: bool,
    has_centered_header_above: bool,
    uniform_slots: bool,
    avg_w: f64,
    avg_h: f64,
}

/// Evidence-based advisory check for repeated aligned card shells and the identical centered 3-card template.
/// Always emits `Severity::Warning` (advisory) so intentional pricing/comparison grids are never hard-blocked.
pub(super) fn check_repeated_card_templates(
    scene: &Scene,
    cached_bounds: &[(Id, Rect)],
    bounds_map: &HashMap<Id, Rect>,
    emit: &mut impl FnMut(Finding),
) {
    let mut children_by_parent: HashMap<Id, Vec<Id>> = HashMap::new();
    let mut top_frames: Vec<(Id, Rect)> = Vec::new();
    for &(id, b) in cached_bounds {
        let n = &scene.nodes[id];
        if let Some(pid) = n.parent {
            children_by_parent.entry(pid).or_default().push(id);
        } else if n.is_frame() && !n.is_section() && !frame_skips_layout_heuristics(n) {
            top_frames.push((id, b));
        }
    }

    let mut rows: Vec<CardRowInfo> = Vec::new();

    for &(fid, fb) in &top_frames {
        if fb.width() < 600.0 || fb.height() < 300.0 {
            continue;
        }
        let Some(children) = children_by_parent.get(&fid) else {
            continue;
        };

        // Candidate cards: direct child frames or non-text rectangular shapes of card-like proportions.
        let mut cards: Vec<(Id, Rect)> = Vec::new();
        for &cid in children {
            let cn = &scene.nodes[cid];
            if cn.text.is_some() || cn.is_section() {
                continue;
            }
            let Some(&cb) = bounds_map.get(&cid) else {
                continue;
            };
            if cb.width() >= 140.0
                && cb.height() >= 100.0
                && cb.width() <= fb.width() * 0.45
                && cb.height() <= fb.height() * 0.85
            {
                cards.push((cid, cb));
            }
        }
        if cards.len() < 3 {
            continue;
        }
        cards.sort_by(|a, b| a.1.y0.total_cmp(&b.1.y0).then_with(|| a.1.x0.total_cmp(&b.1.x0)));

        // Group cards into horizontal aligned rows of similarly sized containers.
        let mut used = vec![false; cards.len()];
        for i in 0..cards.len() {
            if used[i] {
                continue;
            }
            let (_, base_b) = cards[i];
            let mut row = vec![cards[i]];
            used[i] = true;
            for j in (i + 1)..cards.len() {
                if used[j] {
                    continue;
                }
                let (_, cand_b) = cards[j];
                let y_aligned = (cand_b.y0 - base_b.y0).abs() <= 16.0;
                let w_close = (cand_b.width() - base_b.width()).abs()
                    <= base_b.width().max(cand_b.width()) * 0.15;
                let h_close = (cand_b.height() - base_b.height()).abs()
                    <= base_b.height().max(cand_b.height()) * 0.15;
                if y_aligned && w_close && h_close {
                    row.push(cards[j]);
                    used[j] = true;
                }
            }
            if row.len() < 3 {
                continue;
            }
            row.sort_by(|a, b| a.1.x0.total_cmp(&b.1.x0));

            // Check horizontal non-overlap and roughly even spacing.
            let mut gaps: Vec<f64> = Vec::with_capacity(row.len() - 1);
            let mut overlapping = false;
            for w in row.windows(2) {
                let gap = w[1].1.x0 - w[0].1.x1;
                if gap < -2.0 {
                    overlapping = true;
                    break;
                }
                gaps.push(gap);
            }
            if overlapping {
                continue;
            }
            let min_gap = gaps.iter().copied().fold(f64::INFINITY, f64::min);
            let max_gap = gaps.iter().copied().fold(0.0_f64, f64::max);
            let evenly_spaced = max_gap <= min_gap.max(8.0) * 1.35 + 6.0;
            if !evenly_spaced {
                continue;
            }

            let row_x0 = row.first().unwrap().1.x0;
            let row_x1 = row.last().unwrap().1.x1;
            let row_y0 = row.iter().map(|(_, r)| r.y0).fold(f64::INFINITY, f64::min);
            let row_cx = (row_x0 + row_x1) * 0.5;
            let frame_cx = (fb.x0 + fb.x1) * 0.5;
            let centered = (row_cx - frame_cx).abs() <= fb.width() * 0.08;

            // Check if there is a centered heading above the card row.
            let has_centered_header_above = children.iter().any(|&cid| {
                let cn = &scene.nodes[cid];
                if cn.text.is_none() {
                    return false;
                }
                let Some(&tb) = bounds_map.get(&cid) else {
                    return false;
                };
                tb.y1 <= row_y0 + 4.0 && (tb.center().x - frame_cx).abs() <= fb.width() * 0.12
            });

            // Check if each card has uniform child/enclosed element counts.
            let slot_counts: Vec<usize> = row
                .iter()
                .map(|&(cid, cb)| {
                    if scene.nodes[cid].is_frame() {
                        children_by_parent.get(&cid).map_or(0, Vec::len)
                    } else {
                        children
                            .iter()
                            .filter(|&&oid| {
                                oid != cid
                                    && bounds_map
                                        .get(&oid)
                                        .is_some_and(|&ob| rect_encloses(cb, ob))
                            })
                            .count()
                    }
                })
                .collect();
            let uniform_slots = slot_counts.first().copied().unwrap_or(0) >= 1
                && slot_counts.iter().all(|&c| c == slot_counts[0]);

            let avg_w = row.iter().map(|(_, r)| r.width()).sum::<f64>() / row.len() as f64;
            let avg_h = row.iter().map(|(_, r)| r.height()).sum::<f64>() / row.len() as f64;

            rows.push(CardRowInfo {
                frame_id: fid,
                frame_label: scene.nodes[fid].label().to_owned(),
                card_ids: row.iter().map(|(id, _)| *id).collect(),
                card_count: row.len(),
                centered,
                has_centered_header_above,
                uniform_slots,
                avg_w,
                avg_h,
            });
            break; // One primary card row per frame is enough.
        }
    }

    // 1. Cross-frame repeated aligned card shells (2+ frames sharing the same N-card row shell).
    let mut by_count: HashMap<usize, Vec<&CardRowInfo>> = HashMap::new();
    for r in &rows {
        by_count.entry(r.card_count).or_default().push(r);
    }
    let mut emitted_frames: HashSet<Id> = HashSet::new();
    for (card_count, group) in &by_count {
        if group.len() < 2 {
            continue;
        }
        let all_frame_ids: Vec<String> = group.iter().map(|r| node_id_str(r.frame_id)).collect();
        let all_frame_labels: Vec<String> = group.iter().map(|r| r.frame_label.clone()).collect();
        for r in group {
            emitted_frames.insert(r.frame_id);
            emit(Finding {
                code: "repeated_card_template",
                severity: Severity::Warning,
                node_ids: all_frame_ids.clone(),
                labels: all_frame_labels.clone(),
                message: format!(
                    "Frame '{}' repeats an aligned {}-card template shared by {} frames ({:.0}×{:.0} cards) — vary composition or show real product structure if not intentional",
                    r.frame_label,
                    card_count,
                    group.len(),
                    r.avg_w,
                    r.avg_h
                ),
                metrics: Some(serde_json::json!({
                    "frameCount": group.len(),
                    "cardCount": card_count,
                    "centered": r.centered,
                    "uniformSlots": r.uniform_slots,
                })),
                fixable: false,
                primary: Some(r.frame_id),
                secondary: None,
            });
        }
    }

    // 2. Single-frame classic centered 3-card cliché (centered headline + centered 3 identical-slot cards).
    for r in &rows {
        if emitted_frames.contains(&r.frame_id) {
            continue;
        }
        if r.card_count == 3 && r.centered && r.has_centered_header_above && r.uniform_slots {
            let mut node_ids = vec![node_id_str(r.frame_id)];
            let mut labels = vec![r.frame_label.clone()];
            for &cid in &r.card_ids {
                node_ids.push(node_id_str(cid));
                labels.push(scene.nodes[cid].label().to_owned());
            }
            emit(Finding {
                code: "repeated_card_template",
                severity: Severity::Warning,
                node_ids,
                labels,
                message: format!(
                    "Frame '{}' uses a centered headline over 3 identical aligned card shells — verify this layout is deliberate rather than a generic template",
                    r.frame_label
                ),
                metrics: Some(serde_json::json!({
                    "frameCount": 1,
                    "cardCount": 3,
                    "centered": true,
                    "uniformSlots": true,
                })),
                fixable: false,
                primary: Some(r.frame_id),
                secondary: None,
            });
        }
    }
}

/// Evidence-based advisory check for flat typographic hierarchy on content-heavy frames.
pub(super) fn check_flat_type_hierarchy(
    scene: &Scene,
    cached_bounds: &[(Id, Rect)],
    pack: &StylePack,
    emit: &mut impl FnMut(Finding),
) {
    let mut text_sizes_by_frame: HashMap<Id, (f64, f64, usize, usize)> = HashMap::new();
    for &(id, _) in cached_bounds {
        let n = &scene.nodes[id];
        let Some(txt) = &n.text else {
            continue;
        };
        let Some(fid) = owning_frame(scene, id) else {
            continue;
        };
        let Some(fnode) = scene.nodes.get(fid) else {
            continue;
        };
        if frame_skips_layout_heuristics(fnode) || is_technical_doc_frame(fnode) {
            continue;
        }
        let fb = fnode.bounds();
        if fb.width() < 400.0 || fb.height() < 300.0 {
            continue;
        }
        let role_spec = pack.typography.role(&txt.role);
        let base_px = txt
            .overrides
            .as_ref()
            .and_then(|o| o.size_px.map(f64::from))
            .unwrap_or_else(|| role_spec.map(|r| num(&r.size_px)).unwrap_or(16.0));
        let eff_px = base_px * n.scale.abs().max(0.01);
        let words = txt.content.split_whitespace().count();
        let entry = text_sizes_by_frame
            .entry(fid)
            .or_insert((f64::INFINITY, 0.0, 0, 0));
        entry.0 = entry.0.min(eff_px);
        entry.1 = entry.1.max(eff_px);
        entry.2 += 1;
        entry.3 += words;
    }

    for (fid, (min_px, max_px, text_count, total_words)) in text_sizes_by_frame {
        if text_count >= 4 && total_words >= 20 && min_px > 0.0 && min_px.is_finite() {
            let ratio = max_px / min_px;
            if ratio < 1.25 {
                let flabel = scene.nodes[fid].label().to_owned();
                emit(Finding {
                    code: "flat_type_hierarchy",
                    severity: Severity::Warning,
                    node_ids: vec![node_id_str(fid)],
                    labels: vec![flabel.clone()],
                    message: format!(
                        "Frame '{}' has flat type scale ({:.0}px–{:.0}px, {:.2}× across {} text layers) — widen display-to-body contrast if hierarchy is intended",
                        flabel, min_px, max_px, ratio, text_count
                    ),
                    metrics: Some(serde_json::json!({
                        "minSizePx": round2(min_px),
                        "maxSizePx": round2(max_px),
                        "ratio": round2(ratio),
                        "textCount": text_count,
                    })),
                    fixable: false,
                    primary: Some(fid),
                    secondary: None,
                });
            }
        }
    }
}

fn palette_rgbs(pack: &StylePack) -> Vec<[u8; 3]> {
    let mut out = Vec::with_capacity(12);
    for key in crate::pack::REQUIRED_PALETTE {
        if let Some(raw) = pack.palette.get(key)
            && let Some(rgb) = parse_hex(raw)
        {
            out.push(rgb);
        }
    }
    for v in pack.palette.extra.values() {
        if let Some(raw) = v.as_str()
            && let Some(rgb) = parse_hex(raw)
        {
            out.push(rgb);
        }
    }
    out
}

fn pack_font_families(pack: &StylePack) -> Vec<String> {
    let mut out = Vec::with_capacity(6);
    for role in crate::pack::REQUIRED_TYPE_ROLES {
        if let Some(spec) = pack.typography.role(role) {
            let fam = spec.family.trim().to_ascii_lowercase();
            if !fam.is_empty() && !out.contains(&fam) {
                out.push(fam);
            }
        }
    }
    out
}

fn is_unresolved_token_name(raw: &str, pack: &StylePack) -> bool {
    let t = raw.trim();
    if t.is_empty()
        || t.starts_with('#')
        || t.eq_ignore_ascii_case("none")
        || t.eq_ignore_ascii_case("transparent")
    {
        return false;
    }
    pack.palette.get(t).is_none()
}

/// Checks for unresolved palette token names (Error) and, outside deck mode, advisory off-brand
/// raw `#hex` drift or hardcoded off-pack font families (`off_brand_token` Warning).
pub(super) fn check_off_brand_tokens(
    scene: &Scene,
    cached_bounds: &[(Id, Rect)],
    pack: &StylePack,
    run_deck_checks: bool,
    emit: &mut impl FnMut(Finding),
) {
    let known_rgbs = palette_rgbs(pack);
    let known_families = pack_font_families(pack);

    // Track per-frame off-palette raw hex layers (advisory when >= 2 on a non-deck frame).
    let mut off_palette_by_frame: HashMap<Option<Id>, Vec<(Id, String, String)>> = HashMap::new();

    for &(id, b) in cached_bounds {
        let n = &scene.nodes[id];
        if n.is_section() || n.explore {
            continue;
        }
        if effective_declared_break(scene, id)
            .is_some_and(|r| r.to_ascii_lowercase().contains("ds-ok:"))
        {
            continue;
        }

        // 1. Unresolved token names in fill/stroke are objectively broken everywhere.
        if is_unresolved_token_name(&n.fill, pack) {
            emit(Finding {
                code: "off_brand_token",
                severity: Severity::Error,
                node_ids: vec![node_id_str(id)],
                labels: vec![n.label().to_owned()],
                message: format!(
                    "'{}' references unknown palette token '{}' (not defined in style.json)",
                    n.label(),
                    n.fill
                ),
                metrics: Some(serde_json::json!({ "token": n.fill, "kind": "unknown_token" })),
                fixable: false,
                primary: Some(id),
                secondary: None,
            });
        }
        if let Some(st) = &n.stroke
            && is_unresolved_token_name(&st.color, pack)
        {
            emit(Finding {
                code: "off_brand_token",
                severity: Severity::Error,
                node_ids: vec![node_id_str(id)],
                labels: vec![n.label().to_owned()],
                message: format!(
                    "'{}' stroke references unknown palette token '{}' (not defined in style.json)",
                    n.label(),
                    st.color
                ),
                metrics: Some(serde_json::json!({ "token": st.color, "kind": "unknown_token" })),
                fixable: false,
                primary: Some(id),
                secondary: None,
            });
        }

        // In deck mode, `raw_token_literal` already enforces strict token usage.
        if run_deck_checks {
            continue;
        }

        let owner = owning_frame(scene, id);
        if let Some(fid) = owner
            && let Some(fnode) = scene.nodes.get(fid)
            && frame_skips_layout_heuristics(fnode)
        {
            continue;
        }

        // 2. Hardcoded off-pack font family (advisory Warning; never bans any font globally,
        // only flags drift away from the active project StylePack).
        if let Some(txt) = &n.text
            && let Some(fam) = txt.family.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && !node_is_pinned(scene, id)
            && !n.taste_pins.props.iter().any(|p| p == "text" || p == "family")
            && !known_families.iter().any(|k| k == &fam.to_ascii_lowercase())
        {
            emit(Finding {
                code: "off_brand_token",
                severity: Severity::Warning,
                node_ids: vec![node_id_str(id)],
                labels: vec![n.label().to_owned()],
                message: format!(
                    "'{}' hardcodes font family '{}' outside active style.json roles — bind to a StylePack role or document an intentional break",
                    n.label(),
                    fam
                ),
                metrics: Some(serde_json::json!({ "family": fam, "role": txt.role, "kind": "off_pack_font" })),
                fixable: false,
                primary: Some(id),
                secondary: None,
            });
        }

        // 3. Collect off-palette raw hex fills (excluding hairlines, rich fills, pinned fills, and hexes matching a real palette token).
        if !node_has_rich_visual_fill(n)
            && !is_decorative_chrome(n, b, pack)
            && !node_is_pinned(scene, id)
            && !n.taste_pins.props.iter().any(|p| p == "fill")
            && n.fill.trim().starts_with('#')
            && let Some(rgb) = parse_hex(n.fill.trim())
            && !known_rgbs.contains(&rgb)
        {
            off_palette_by_frame
                .entry(owner)
                .or_default()
                .push((id, n.label().to_owned(), n.fill.trim().to_owned()));
        }
    }

    for (owner, items) in off_palette_by_frame {
        if items.len() < 2 {
            continue;
        }
        let primary = owner.or(Some(items[0].0));
        let frame_label = owner
            .and_then(|fid| scene.nodes.get(fid))
            .map(|n| n.label().to_owned())
            .unwrap_or_else(|| "Canvas".to_owned());
        let mut node_ids: Vec<String> = Vec::with_capacity(items.len().min(6) + 1);
        let mut labels: Vec<String> = Vec::with_capacity(items.len().min(6) + 1);
        if let Some(fid) = owner {
            node_ids.push(node_id_str(fid));
            labels.push(frame_label.clone());
        }
        let mut sample_hexes: Vec<String> = Vec::new();
        for (cid, clabel, hex) in items.iter().take(6) {
            node_ids.push(node_id_str(*cid));
            labels.push(clabel.clone());
            if !sample_hexes.contains(hex) {
                sample_hexes.push(hex.clone());
            }
        }
        emit(Finding {
            code: "off_brand_token",
            severity: Severity::Warning,
            node_ids,
            labels,
            message: format!(
                "'{}' has {} layers with off-palette raw hex fills ({}) — prefer semantic style.json tokens",
                frame_label,
                items.len(),
                sample_hexes.join(", ")
            ),
            metrics: Some(serde_json::json!({
                "offPaletteCount": items.len(),
                "literals": sample_hexes,
                "kind": "off_palette_hex",
            })),
            fixable: false,
            primary,
            secondary: None,
        });
    }
}
