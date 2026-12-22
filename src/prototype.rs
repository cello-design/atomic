//! Zero-bloat stateful interactive prototype engine & standalone clickable viewer.
//!
//! Drives BOTH:
//! 1. Atomic Desktop's native live Prototype Player (`proto_playing`) — click buttons, toggle
//!    checkboxes, switch component variants, update `{var}` text templates, and navigate frames
//!    directly on the GPU canvas without mutating the saved `atomic.json`.
//! 2. Standalone single-file `prototype_html` export (`atomic_render format: "prototype_html"`) —
//!    crisp vector SVG frames + clickable HTML hit buttons + live state HUD with zero frameworks.

use crate::components::{self, MotionTransition, MotionTrigger, PropValue};
use crate::pack::StylePack;
use crate::scene::{Id, Scene};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Evaluate a lightweight declarative prototype guard expression against `vars`.
/// Supports:
/// - `"varName"` (truthy check)
/// - `"!varName"` (negated truthy check)
/// - `"var == value"` / `"var != value"`
/// - Compound `"a && b"` and `"a || b"`
pub fn eval_condition(expr: &str, vars: &BTreeMap<String, Value>) -> bool {
    let trimmed = expr.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.contains("||") {
        return trimmed.split("||").any(|part| eval_condition(part, vars));
    }
    if trimmed.contains("&&") {
        return trimmed.split("&&").all(|part| eval_condition(part, vars));
    }
    if let Some((lhs, rhs)) = trimmed.split_once("!=") {
        return !val_equals(vars.get(lhs.trim()), rhs.trim());
    }
    if let Some((lhs, rhs)) = trimmed.split_once("==") {
        return val_equals(vars.get(lhs.trim()), rhs.trim());
    }
    if let Some(neg) = trimmed.strip_prefix('!') {
        return !is_truthy(vars.get(neg.trim()));
    }
    is_truthy(vars.get(trimmed))
}

fn is_truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0).abs() > 1e-9,
        Some(Value::String(s)) => {
            let t = s.trim();
            !t.is_empty() && !t.eq_ignore_ascii_case("false") && t != "0"
        }
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}

fn val_equals(v: Option<&Value>, raw_rhs: &str) -> bool {
    let rhs = raw_rhs.trim().trim_matches('"').trim_matches('\'');
    match v {
        None | Some(Value::Null) => rhs.is_empty() || rhs.eq_ignore_ascii_case("null"),
        Some(Value::Bool(b)) => {
            (*b && rhs.eq_ignore_ascii_case("true")) || (!*b && rhs.eq_ignore_ascii_case("false"))
        }
        Some(Value::Number(n)) => n.to_string() == rhs,
        Some(Value::String(s)) => s.trim() == rhs,
        Some(other) => other.to_string() == rhs,
    }
}

pub fn value_to_display(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// Interpolate `{varName}` placeholders in `tpl` using `vars`.
pub fn interpolate_template(tpl: &str, vars: &BTreeMap<String, Value>) -> String {
    let mut out = String::with_capacity(tpl.len());
    let mut rest = tpl;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        if let Some(close) = after.find('}') {
            let key = after[..close].trim();
            if let Some(v) = vars.get(key) {
                out.push_str(&value_to_display(v));
            } else {
                out.push('{');
                out.push_str(key);
                out.push('}');
            }
            rest = &after[close + 1..];
        } else {
            out.push_str(&rest[open..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Execute a single `MotionTransition`'s guard + variable mutations.
/// Returns `true` if the guard passed and actions fired; `false` if blocked by `when`.
pub fn apply_transition_actions(
    tr: &MotionTransition,
    vars: &mut BTreeMap<String, Value>,
) -> bool {
    if let Some(cond) = tr.when.as_deref()
        && !eval_condition(cond, vars)
    {
        return false;
    }
    if let Some(tvar) = tr.toggle_var.as_deref() {
        let next = !is_truthy(vars.get(tvar));
        vars.insert(tvar.to_owned(), Value::Bool(next));
    }
    for (k, v) in &tr.set_vars {
        if v.as_str().is_some_and(|s| s.eq_ignore_ascii_case("!toggle")) {
            let next = !is_truthy(vars.get(k));
            vars.insert(k.clone(), Value::Bool(next));
        } else {
            vars.insert(k.clone(), v.clone());
        }
    }
    true
}

fn apply_visual_binds(
    scene: &mut Scene,
    pack: &StylePack,
    vars: &BTreeMap<String, Value>,
    reflow_parents: &mut Vec<Id>,
) -> Result<(), String> {
    let ids: Vec<Id> = scene.order.clone();
    for id in ids {
        let Some(bind) = scene.nodes.get(id).and_then(|n| n.proto_bind.clone()) else {
            continue;
        };
        if let Some(cond) = bind.visible_when.as_deref()
            && let Some(n) = scene.nodes.get_mut(id)
        {
            n.hidden = !eval_condition(cond, vars);
        }
        if let Some(cond) = bind.disabled_when.as_deref()
            && let Some(n) = scene.nodes.get_mut(id)
        {
            n.opacity = if eval_condition(cond, vars) { 0.42 } else { 1.0 };
        }
        if let Some(tpl) = bind.text_var.as_deref()
            && let Some(n) = scene.nodes.get_mut(id)
            && let Some(t) = n.text.as_mut()
        {
            let next_content = interpolate_template(tpl, vars);
            if t.content != next_content {
                t.content = next_content;
                let (d, tb) = t.outline_with_box(pack)?;
                n.d = d;
                n.text_box = Some(tb);
                if let Some(pid) = n.parent {
                    reflow_parents.push(pid);
                }
            }
        }
    }
    Ok(())
}

/// Apply current `vars` onto all `proto_bind`-annotated nodes in `scene` (in-memory).
/// Updates conditional visibility, disabled opacity, component instance state props, and `{var}` text outlines.
pub fn apply_state_to_scene(
    scene: &mut Scene,
    pack: &StylePack,
    vars: &BTreeMap<String, Value>,
) -> Result<(), String> {
    let mut instances_dirty = false;
    let mut reflow_parents: Vec<Id> = Vec::new();
    let ids: Vec<Id> = scene.order.clone();
    for id in ids {
        let Some(bind) = scene.nodes.get(id).and_then(|n| n.proto_bind.clone()) else {
            continue;
        };
        if let Some(cond) = bind.selected_when.as_deref() {
            let is_sel = eval_condition(cond, vars);
            let target_state = if is_sel { "selected" } else { "default" };
            if let Some(node) = scene.nodes.get_mut(id) {
                if let Some(inst) = node.instance.as_mut() {
                    inst.props
                        .insert("state".into(), PropValue::Text(target_state.into()));
                    instances_dirty = true;
                } else {
                    let w = node.stroke.as_ref().map(|s| s.width).unwrap_or(2.0).max(1.5);
                    node.stroke = Some(crate::scene::StrokeSpec {
                        color: if is_sel { "accent" } else { "border" }.into(),
                        width: if is_sel { w.max(2.0) } else { 1.0 },
                    });
                }
            }
        }
        if let Some(svar) = bind.state_var.as_deref()
            && let Some(v) = vars.get(svar)
            && let Some(inst) = scene.nodes.get_mut(id).and_then(|n| n.instance.as_mut())
        {
            inst.props
                .insert("state".into(), PropValue::Text(value_to_display(v)));
            instances_dirty = true;
        }
    }
    if instances_dirty && !scene.components.is_empty() {
        components::sync_instances(scene, pack)?;
    }
    apply_visual_binds(scene, pack, vars, &mut reflow_parents)?;
    reflow_parents.sort_unstable();
    reflow_parents.dedup();
    for pid in reflow_parents {
        if scene
            .nodes
            .get(pid)
            .is_some_and(|f| f.is_frame() && f.flow.is_some())
        {
            let _ = crate::arrangement::reflow(scene, pid);
        }
    }
    Ok(())
}

pub(crate) fn is_interactive_tap(t: &MotionTransition) -> bool {
    t.visible
        && t.trigger == MotionTrigger::Tap
        && (t.target_frame_uid.is_some()
            || !t.set_vars.is_empty()
            || t.toggle_var.is_some()
            || t.set_instance_state.is_some())
}

/// Handle a tap on `hit_id` inside live prototype playback.
/// Walks up ancestors looking for a `MotionTrigger::Tap` (or disabled blocker).
/// Returns `Ok(Some(dest_frame_uid))` if navigation occurred, `Ok(None)` if state updated in place,
/// or `Err(reason)` if blocked by `disabled_when` / `when`.
pub fn handle_tap(
    scene: &mut Scene,
    pack: &StylePack,
    hit_id: Id,
    vars: &mut BTreeMap<String, Value>,
) -> Result<(bool, Option<String>), String> {
    let mut cur = Some(hit_id);
    for _ in 0..10 {
        let Some(cid) = cur else { break };
        let Some(node) = scene.nodes.get(cid) else { break };
        if let Some(bind) = &node.proto_bind
            && let Some(dcond) = bind.disabled_when.as_deref()
            && eval_condition(dcond, vars)
        {
            return Err("Button is disabled until condition is met".into());
        }
        if let Some(tr) = node.motion.iter().find(|t| is_interactive_tap(t)) {
            let tr_clone = tr.clone();
            if !apply_transition_actions(&tr_clone, vars) {
                return Err("Action blocked by condition".into());
            }
            if let Some(st) = tr_clone.set_instance_state.as_deref()
                && let Some(inst) = scene.nodes.get_mut(cid).and_then(|n| n.instance.as_mut())
            {
                inst.props
                    .insert("state".into(), PropValue::Text(st.to_owned()));
                if !scene.components.is_empty() {
                    let _ = components::sync_instances(scene, pack);
                }
            }
            apply_state_to_scene(scene, pack, vars)?;
            return Ok((true, tr_clone.target_frame_uid));
        }
        cur = node.parent;
    }
    Ok((false, None))
}

/// How long a link's slide takes when it has no duration of its own.
pub const SLIDE_MS: u32 = 240;
/// The slide's timing, the same `cubic-bezier` in the app and in the exported file.
pub const SLIDE_CURVE: [f32; 4] = [0.22, 1.0, 0.36, 1.0];

/// The slide time of the link a tap on `hit_id` follows, by the same walk as [`handle_tap`].
pub fn link_ms(scene: &Scene, hit_id: Id) -> u32 {
    std::iter::successors(scene.nodes.get(hit_id), |n| scene.nodes.get(n.parent?))
        .take(10)
        .find_map(|n| n.motion.iter().find(|t| is_interactive_tap(t)))
        .map_or(SLIDE_MS, slide_ms)
}

fn slide_ms(link: &MotionTransition) -> u32 {
    // A file without `durationMs` reads as 0.
    // The cap keeps a damaged file from leaving a slide on screen for days.
    if link.duration_ms == 0 { SLIDE_MS } else { link.duration_ms.min(3000) }
}

/// Two screens share the page during a slide, so each layer's gradients and clips need their own ids.
fn own_ids(svg: String, frame: usize, layer: usize) -> String {
    svg.replace("id=\"atomic-", &format!("id=\"f{frame}-{layer}-atomic-"))
        .replace("url(#atomic-", &format!("url(#f{frame}-{layer}-atomic-"))
}

fn escape_html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Top-level frames sorted in natural reading order (left-to-right, top-to-bottom),
/// compensating for `Scene::add` prepending new top-level frames at index 0.
pub fn ordered_frames(scene: &Scene) -> Vec<Id> {
    let mut top_frames: Vec<Id> = scene
        .order
        .iter()
        .copied()
        .filter(|&id| scene.nodes[id].is_frame() && scene.nodes[id].parent.is_none())
        .collect();
    top_frames.sort_by_key(|&id| {
        let b = scene.nodes[id].bounds();
        ((b.y0 / 200.0).round() as i64, b.x0.round() as i64)
    });
    top_frames
}

/// Returns the index in `frames` owning `node_id` (either directly or via `parent` chain).
pub fn frame_index_for_node(scene: &Scene, frames: &[Id], node_id: Id) -> Option<usize> {
    let mut cur = Some(node_id);
    for _ in 0..16 {
        let cid = cur?;
        if let Some(ix) = frames.iter().position(|&fid| fid == cid) {
            return Some(ix);
        }
        cur = scene.nodes.get(cid).and_then(|n| n.parent);
    }
    None
}

/// Render a self-contained, zero-dependency clickable HTML prototype viewer string.
pub fn render_prototype_html(scene: &Scene, pack: &StylePack) -> Result<String, String> {
    let top_frames = ordered_frames(scene);
    if top_frames.is_empty() {
        return Err("prototype_html requires at least one top-level Frame".into());
    }

    let mut frame_specs = Vec::with_capacity(top_frames.len());
    for (fi, &fid) in top_frames.iter().enumerate() {
        let fnode = &scene.nodes[fid];
        let fb = fnode.bounds();
        let fuid = fnode
            .uid
            .clone()
            .unwrap_or_else(|| crate::lint::node_id_str(fid));
        let flabel = fnode.label().to_owned();
        let scoped = scene.subset(&[fid]);

        // Collect all layers in this frame with exact relative bounds + SVG path fragments.
        let mut layers_json = Vec::new();
        let mut hotspots_json = Vec::new();

        for (li, &nid) in scoped.order.iter().enumerate() {
            let n = &scoped.nodes[nid];
            let nuid = n
                .uid
                .clone()
                .unwrap_or_else(|| crate::lint::node_id_str(nid));
            let nb = n.bounds();
            let rel_x = nb.x0 - fb.x0;
            let rel_y = nb.y0 - fb.y0;
            let rel_w = nb.width().max(1.0);
            let rel_h = nb.height().max(1.0);

            // Render this single layer as a standalone SVG fragment in frame-local coordinates.
            let layer_svg = if n.proto_bind.as_ref().and_then(|b| b.text_var.as_ref()).is_some() {
                String::new()
            } else {
                let single = scoped.subset(&[nid]);
                own_ids(single.svg_in_order(&[nid], &pack.palette, fb), fi, li)
            };

            // For component instances bound with `selected_when`, pre-render both default & selected
            // visual states so toggling is instant and pixel-identical without a JS layout engine.
            let mut alt_selected_svg = None;
            let mut alt_default_svg = None;
            if let Some(bind) = &n.proto_bind
                && bind.selected_when.is_some()
                && n.instance.is_some()
            {
                let mut sc_def = scoped.clone();
                if let Some(inst) = sc_def.nodes.get_mut(nid).and_then(|x| x.instance.as_mut()) {
                    inst.props
                        .insert("state".into(), PropValue::Text("default".into()));
                }
                let _ = components::sync_instances(&mut sc_def, pack);
                let sub_def = sc_def.subset(&[nid]);
                alt_default_svg = Some(own_ids(sub_def.svg_in_order(&sub_def.order, &pack.palette, fb), fi, li));

                let mut sc_sel = scoped.clone();
                if let Some(inst) = sc_sel.nodes.get_mut(nid).and_then(|x| x.instance.as_mut()) {
                    inst.props
                        .insert("state".into(), PropValue::Text("selected".into()));
                }
                let _ = components::sync_instances(&mut sc_sel, pack);
                let sub_sel = sc_sel.subset(&[nid]);
                alt_selected_svg = Some(own_ids(sub_sel.svg_in_order(&sub_sel.order, &pack.palette, fb), fi, li));
            }

            let text_style = n.text.as_ref().map(|t| {
                let role = pack.typography.role(&t.role).unwrap_or(&pack.typography.body);
                let sz = t
                    .overrides
                    .as_ref()
                    .and_then(|o| o.size_px)
                    .unwrap_or_else(|| role.size_px.as_f64().unwrap_or(16.0) as f32);
                let wt = t
                    .overrides
                    .as_ref()
                    .and_then(|o| o.weight)
                    .unwrap_or_else(|| role.weight.as_f64().unwrap_or(500.0) as f32);
                let fam = t.family.as_deref().unwrap_or(&role.family);
                let col = pack.palette.get(&n.fill).unwrap_or(&n.fill);
                let align = t
                    .overrides
                    .as_ref()
                    .map(|o| match o.align {
                        crate::lettering::TextAlign::Center => "center",
                        crate::lettering::TextAlign::Right => "right",
                        crate::lettering::TextAlign::Justify => "justify",
                        crate::lettering::TextAlign::Left => "left",
                    })
                    .unwrap_or("left");
                json!({
                    "sizePx": sz,
                    "weight": wt,
                    "family": fam,
                    "color": col,
                    "align": align,
                    "content": t.content,
                })
            });

            layers_json.push(json!({
                "uid": nuid,
                "label": n.label(),
                "isFrame": n.is_frame(),
                "hidden": n.hidden,
                "opacity": n.opacity,
                "x": rel_x,
                "y": rel_y,
                "w": rel_w,
                "h": rel_h,
                "svg": layer_svg,
                "defaultSvg": alt_default_svg,
                "selectedSvg": alt_selected_svg,
                "bind": n.proto_bind,
                "textStyle": text_style,
            }));

            for tr in n.motion.iter().filter(|t| is_interactive_tap(t)) {
                hotspots_json.push(json!({
                    "uid": nuid,
                    "label": n.label(),
                    "x": rel_x,
                    "y": rel_y,
                    "w": rel_w,
                    "h": rel_h,
                    "targetFrameUid": tr.target_frame_uid,
                    "durationMs": slide_ms(tr),
                    "setVars": tr.set_vars,
                    "toggleVar": tr.toggle_var,
                    "when": tr.when,
                    "disabledWhen": n.proto_bind.as_ref().and_then(|b| b.disabled_when.clone()),
                }));
            }
        }

        frame_specs.push(json!({
            "uid": fuid,
            "label": flabel,
            "width": fb.width().max(1.0),
            "height": fb.height().max(1.0),
            "bg": pack.palette.get(&fnode.fill).unwrap_or(&pack.palette.bg),
            "layers": layers_json,
            "hotspots": hotspots_json,
        }));
    }

    let data_json = crate::encoding::escape_script_json(
        &serde_json::to_string(&json!({
            "title": if pack.name.is_empty() { "Atomic Prototype" } else { &pack.name },
            "initialVars": scene.proto_vars,
            "frames": frame_specs,
        }))
        .map_err(|e| e.to_string())?,
    );

    let title = escape_html(if pack.name.is_empty() {
        "Atomic Prototype"
    } else {
        &pack.name
    });
    let [x1, y1, x2, y2] = SLIDE_CURVE;
    let html = format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<title>{title} — Interactive Prototype</title>
<style>
  * {{ box-sizing: border-box; margin: 0; padding: 0; }}
  body {{
    font-family: Inter, -apple-system, BlinkMacSystemFont, "Segoe UI", sans-serif;
    background: #0b0d12; color: #f4f5f7; min-height: 100vh;
    display: flex; flex-direction: column; align-items: center;
  }}
  header {{
    width: 100%; padding: 12px 20px; background: #13161f; border-bottom: 1px solid #232836;
    display: flex; align-items: center; justify-content: space-between; gap: 12px; flex-wrap: wrap;
  }}
  .tabs {{ display: flex; gap: 6px; flex-wrap: wrap; }}
  .tab {{
    background: #1d2230; color: #b9c0d4; border: 1px solid #2b3245; border-radius: 8px;
    padding: 6px 12px; font-size: 13px; cursor: pointer; font-weight: 500;
  }}
  .tab.active {{ background: #a8f06b; color: #101218; border-color: #a8f06b; font-weight: 700; }}
  .controls {{ display: flex; gap: 8px; align-items: center; flex-wrap: wrap; }}
  .pill {{
    background: #1a1e29; border: 1px solid #2b3245; border-radius: 999px;
    padding: 4px 10px; font-size: 12px; color: #d6dce8; font-family: ui-monospace, monospace;
  }}
  .btn {{
    background: #232838; color: #f4f5f7; border: 1px solid #353d54; border-radius: 8px;
    padding: 6px 12px; font-size: 12px; cursor: pointer; font-weight: 600;
  }}
  .btn:hover {{ background: #2d3448; }}
  main {{
    flex: 1; display: flex; align-items: center; justify-content: center; padding: 28px 16px;
  }}
  .device {{
    position: relative; border-radius: 28px; overflow: hidden;
    box-shadow: 0 28px 90px rgba(0,0,0,0.65), 0 0 0 1px rgba(255,255,255,0.08);
    background: #101218;
  }}
  .screen {{ position: absolute; left: 0; top: 0; overflow: hidden; pointer-events: none; }}
  .layer-wrap {{ position: absolute; inset: 0; pointer-events: none; }}
  .layer-wrap svg {{ width: 100%; height: 100%; display: block; }}
  .dyn-text {{
    position: absolute; pointer-events: none; white-space: pre-wrap; line-height: 1.25;
  }}
  .hotspot {{
    position: absolute; background: transparent; border: none; padding: 0; cursor: pointer;
    border-radius: 10px; transition: box-shadow 120ms ease;
  }}
  .hotspot:hover:not(:disabled) {{ box-shadow: inset 0 0 0 2px rgba(168,240,107,0.45); }}
  .hotspot:focus-visible {{ outline: 2px solid #a8f06b; outline-offset: 2px; }}
  .hotspot:disabled {{ cursor: not-allowed; }}
</style>
</head>
<body>
<header>
  <div class="tabs" id="tabs"></div>
  <div class="controls">
    <div id="vars" style="display:flex;gap:6px;flex-wrap:wrap"></div>
    <button class="btn" id="backBtn">← Back</button>
    <button class="btn" id="resetBtn">Reset</button>
  </div>
</header>
<main><div class="device" id="stage"></div></main>
<script>
const PROTO = {data_json};
let vars = JSON.parse(JSON.stringify(PROTO.initialVars || {{}}));
let activeUid = PROTO.frames[0].uid;
let historyStack = [];
const calm = matchMedia('(prefers-reduced-motion: reduce)');
let slide = null;

function finishSlide() {{
  if (!slide) return;
  const {{ old, motion }} = slide;
  slide = null;
  motion.onfinish = null;
  old.remove();
  motion.cancel();
}}
// Shows a screen. Going forward it slides in over the last one; going back, the last one slides away.
function go(uid, back, ms) {{
  finishSlide();
  const stage = document.getElementById('stage');
  const old = stage.querySelector('.screen');
  const same = uid === activeUid;
  activeUid = uid;
  render();
  if (same || calm.matches || !old.animate) return;
  const next = stage.querySelector('.screen');
  stage.insertBefore(old, back ? next.nextSibling : next);
  old.setAttribute('aria-hidden', 'true');
  const away = {{ transform: 'translateX(' + (back ? old : next).offsetWidth + 'px)' }};
  const home = {{ transform: 'translateX(0)' }};
  const motion = (back ? old : next).animate(back ? [home, away] : [away, home],
    {{ duration: ms, easing: 'cubic-bezier({x1}, {y1}, {x2}, {y2})', fill: 'forwards' }});
  slide = {{ old, motion }};
  motion.onfinish = finishSlide;
}}

function truthy(v) {{
  if (v === null || v === undefined) return false;
  if (typeof v === 'boolean') return v;
  if (typeof v === 'number') return Math.abs(v) > 1e-9;
  if (typeof v === 'string') {{
    const t = v.trim().toLowerCase();
    return t !== '' && t !== 'false' && t !== '0';
  }}
  return true;
}}
function evalCond(expr) {{
  if (!expr || !expr.trim()) return true;
  const s = expr.trim();
  if (s.includes('||')) return s.split('||').some(evalCond);
  if (s.includes('&&')) return s.split('&&').every(evalCond);
  if (s.includes('!=')) {{
    const [l, r] = s.split('!=');
    return String(vars[l.trim()] ?? '') !== r.trim().replace(/^['"]|['"]$/g, '');
  }}
  if (s.includes('==')) {{
    const [l, r] = s.split('==');
    return String(vars[l.trim()] ?? '') === r.trim().replace(/^['"]|['"]$/g, '');
  }}
  if (s.startsWith('!')) return !truthy(vars[s.slice(1).trim()]);
  return truthy(vars[s]);
}}
function interp(tpl) {{
  return tpl.replace(/\{{([^}}]+)\}}/g, (_, k) => {{
    const key = k.trim();
    return key in vars ? String(vars[key]) : '{{' + key + '}}';
  }});
}}
function render() {{
  finishSlide();
  const frame = PROTO.frames.find(f => f.uid === activeUid) || PROTO.frames[0];
  const tabs = document.getElementById('tabs');
  tabs.innerHTML = '';
  for (const f of PROTO.frames) {{
    const b = document.createElement('button');
    b.className = 'tab' + (f.uid === frame.uid ? ' active' : '');
    b.textContent = f.label;
    b.onclick = () => {{ historyStack.push({{ uid: activeUid, ms: {SLIDE_MS} }}); activeUid = f.uid; render(); }};
    tabs.appendChild(b);
  }}
  const varsEl = document.getElementById('vars');
  varsEl.innerHTML = '';
  for (const [k, v] of Object.entries(vars)) {{
    const p = document.createElement('span');
    p.className = 'pill';
    p.textContent = k + ': ' + String(v);
    varsEl.appendChild(p);
  }}
  const stage = document.getElementById('stage');
  stage.style.width = frame.width + 'px';
  stage.style.height = frame.height + 'px';
  stage.style.background = frame.bg || '#101218';
  stage.innerHTML = '';
  const screen = document.createElement('div');
  screen.className = 'screen';
  screen.style.width = frame.width + 'px';
  screen.style.height = frame.height + 'px';
  screen.style.background = frame.bg || '#101218';
  stage.appendChild(screen);

  for (const layer of frame.layers) {{
    const bind = layer.bind || {{}};
    if (bind.visibleWhen && !evalCond(bind.visibleWhen)) continue;
    if (!bind.visibleWhen && layer.hidden) continue;
    const disabled = bind.disabledWhen ? evalCond(bind.disabledWhen) : false;
    const opacity = disabled ? 0.42 : (layer.opacity ?? 1);

    if (bind.textVar && layer.textStyle) {{
      const d = document.createElement('div');
      d.className = 'dyn-text';
      d.style.left = layer.x + 'px';
      d.style.top = layer.y + 'px';
      d.style.fontSize = layer.textStyle.sizePx + 'px';
      d.style.fontWeight = String(layer.textStyle.weight);
      d.style.fontFamily = layer.textStyle.family + ', Inter, sans-serif';
      d.style.color = layer.textStyle.color;
      d.style.opacity = String(opacity);
      if (layer.textStyle.align === 'center') {{
        d.style.left = (layer.x + layer.w * 0.5) + 'px';
        d.style.transform = 'translateX(-50%)';
        d.style.textAlign = 'center';
      }} else if (layer.textStyle.align === 'right') {{
        d.style.left = (layer.x + layer.w) + 'px';
        d.style.transform = 'translateX(-100%)';
        d.style.textAlign = 'right';
      }}
      d.textContent = interp(bind.textVar);
      screen.appendChild(d);
      continue;
    }}
    let svgMarkup = layer.svg;
    if (bind.selectedWhen && layer.selectedSvg && layer.defaultSvg) {{
      svgMarkup = evalCond(bind.selectedWhen) ? layer.selectedSvg : layer.defaultSvg;
    }}
    if (!svgMarkup) continue;
    const w = document.createElement('div');
    w.className = 'layer-wrap';
    w.style.opacity = String(opacity);
    w.innerHTML = svgMarkup;
    screen.appendChild(w);
  }}

  for (const hs of frame.hotspots) {{
    const btn = document.createElement('button');
    btn.className = 'hotspot';
    btn.title = hs.label;
    btn.setAttribute('aria-label', hs.label);
    btn.style.left = hs.x + 'px';
    btn.style.top = hs.y + 'px';
    btn.style.width = hs.w + 'px';
    btn.style.height = hs.h + 'px';
    const blocked = (hs.disabledWhen && evalCond(hs.disabledWhen)) || (hs.when && !evalCond(hs.when));
    btn.disabled = !!blocked;
    btn.onclick = () => {{
      if (hs.when && !evalCond(hs.when)) return;
      if (hs.toggleVar) vars[hs.toggleVar] = !truthy(vars[hs.toggleVar]);
      if (hs.setVars) {{
        for (const [k, v] of Object.entries(hs.setVars)) {{
          vars[k] = (v === '!toggle') ? !truthy(vars[k]) : v;
        }}
      }}
      if (hs.targetFrameUid && hs.targetFrameUid !== activeUid) {{
        // A link to the screen you came from goes back to it.
        const back = historyStack.at(-1)?.uid === hs.targetFrameUid;
        if (back) historyStack.pop();
        else historyStack.push({{ uid: activeUid, ms: hs.durationMs }});
        go(hs.targetFrameUid, back, hs.durationMs);
      }} else {{
        render();
      }}
    }};
    stage.appendChild(btn);
  }}
}}
document.getElementById('resetBtn').onclick = () => {{
  vars = JSON.parse(JSON.stringify(PROTO.initialVars || {{}}));
  historyStack = [];
  activeUid = PROTO.frames[0].uid;
  render();
}};
document.getElementById('backBtn').onclick = () => {{
  const last = historyStack.pop();
  if (last) go(last.uid, true, last.ms);
}};
// The next screen's buttons are in place from the start, so a tap during a slide lands on them.
document.getElementById('stage').addEventListener('pointerdown', finishSlide);
render();
</script>
</body>
</html>"##
    );

    Ok(html)
}

/// Export a self-contained, zero-dependency clickable HTML prototype viewer (`format: "prototype_html"`).
/// Renders each top-level frame as crisp SVG with interactive hit buttons, live state bindings,
/// component selected/default visual toggles, and a clean floating prototype toolbar.
pub fn write_prototype_html(
    scene: &Scene,
    pack: &StylePack,
    out_path: &Path,
) -> Result<(PathBuf, usize), String> {
    let html = render_prototype_html(scene, pack)?;
    if let Some(parent) = out_path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let bytes = html.as_bytes();
    fs::write(out_path, bytes).map_err(|e| format!("Failed writing prototype HTML: {e}"))?;
    Ok((out_path.to_path_buf(), bytes.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Node, Scene};

    #[test]
    fn prototype_html_escapes_script_breakout_in_json() {
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.frame_title = Some("</script><script>window.__xss=1</script>".into());
        scene.add(frame);
        scene
            .proto_vars
            .insert("k".into(), serde_json::json!("<!--</script>\u{2028}\u{2029}"));
        let mut pack = crate::pack::editorial_warm();
        pack.name = "</script><img src=x onerror=alert(1)>".into();
        let html = render_prototype_html(&scene, &pack).expect("render prototype html");
        assert!(!html.contains("</script><script>window.__xss"));
        assert!(!html.contains("<!--</script>"));
        assert!(!html.contains('\u{2028}'));
        assert!(!html.contains('\u{2029}'));
        assert!(html.contains("\\u003c/script\\u003e"));
    }

    #[test]
    fn ordered_frames_sorts_left_to_right_regardless_of_creation_order() {
        let mut sc = Scene::default();
        // Scene::add prepends top-level frames into scene.order[0], so creating S1(x=0), S2(x=440), S3(x=880)
        // leaves S3 first in scene.order. ordered_frames must return natural left-to-right order [S1, S2, S3].
        let mut n1 = Node::new("Frame", 0.0, 0.0);
        n1.frame_title = Some("Choose Plan".into());
        let mut n2 = Node::new("Frame", 440.0, 0.0);
        n2.frame_title = Some("Review".into());
        let mut n3 = Node::new("Frame", 880.0, 0.0);
        n3.frame_title = Some("Confirmed".into());
        let s1 = sc.add(n1);
        let s2 = sc.add(n2);
        let s3 = sc.add(n3);
        assert_eq!(sc.order[0], s3);
        let frames = ordered_frames(&sc);
        assert_eq!(frames, vec![s1, s2, s3]);

        // Child inside S2 resolves to index 1.
        let mut child = Node::new("rect", 460.0, 20.0);
        child.parent = Some(s2);
        let cid = sc.add(child);
        assert_eq!(frame_index_for_node(&sc, &frames, cid), Some(1));
        assert_eq!(frame_index_for_node(&sc, &frames, s1), Some(0));
    }

    #[test]
    fn links_carry_their_slide_time_and_layers_their_own_ids() {
        let mut scene = Scene::default();
        let ramp: crate::ramp::Ramp = serde_json::from_value(json!({
            "degrees": 0.0, "radial": false,
            "stops": [{"offset": 0.0, "color": "#ff0000"}, {"offset": 1.0, "color": "#0000ff"}]
        }))
        .unwrap();
        for (x, uid, to, ms) in [(0., "one", "two", 700), (600., "two", "one", 0), (1200., "three", "one", u32::MAX)] {
            let mut frame = Node::new("Frame", x, 0.);
            frame.uid = Some(uid.into());
            let fid = scene.add(frame);
            let mut button = Node::new("Rectangle", x + 20., 20.);
            button.parent = Some(fid);
            button.gradient = Some(ramp.clone());
            button.motion.push(
                serde_json::from_value(json!({
                    "id": "go", "trigger": "tap", "targetFrameUid": to, "durationMs": ms
                }))
                .unwrap(),
            );
            let id = scene.add(button);
            assert_eq!(link_ms(&scene, id), if ms == 0 { SLIDE_MS } else { ms.min(3000) });
        }
        let html = render_prototype_html(&scene, &crate::pack::editorial_warm()).unwrap();
        assert!(html.contains(r#""durationMs":700"#) && html.contains(r#""durationMs":240"#));
        assert!(html.contains("cubic-bezier(0.22, 1, 0.36, 1)"));
        let ids: Vec<&str> = html.split("id=\\\"").skip(1).map(|p| p.split('\\').next().unwrap()).collect();
        let unique: std::collections::BTreeSet<_> = ids.iter().collect();
        assert_eq!((ids.len(), unique.len()), (3, 3), "{ids:?}");
        assert!(ids.iter().all(|id| html.contains(&format!("url(#{id})"))));
    }
}
