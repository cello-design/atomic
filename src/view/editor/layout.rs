//! One layout pass per committed gesture. All dependent nodes are part of the same undo step.
use super::*;
use crate::arrangement::{self, Align, Axis, Cross, Flow, Justify};
use kurbo::{Affine, BezPath};
use std::collections::HashSet;

impl Editor {
    pub(in crate::view) fn prepare_geometry(&self, next: &mut Scene) -> Result<bool, String> {
        if next.nodes.values().any(|n| n.flow.is_some()) {
            arrangement::reflow_all(next)?;
        }
        next.validate()?;
        let mut changed = next.order != self.scene.order;
        let mut check = HashSet::new();
        for &id in &self.scene.order {
            let before = &self.scene.nodes[id];
            let after = next.nodes.get(id);
            if after == Some(before) {
                continue;
            }
            changed = true;
            check.insert(id);
            if before.parent != after.and_then(|n| n.parent) {
                check.extend(before.parent);
                check.extend(after.and_then(|n| n.parent));
            }
        }
        for &id in &next.order {
            if !self.scene.nodes.contains_key(id) {
                check.extend(next.nodes[id].parent);
            }
        }
        if check.into_iter().any(|id| {
            let unlocking_local = self.scene.nodes.get(id).is_some_and(|b| b.locked)
                && next.nodes.get(id).is_some_and(|a| !a.locked)
                && !self.is_remotely_locked(id);
            !unlocking_local && self.is_locked(id)
        }) {
            return Err("A layer affected by this change is busy".into());
        }
        Ok(changed)
    }

    pub(super) fn commit(&mut self, mut next: Scene, coalesce: bool) -> Result<bool, String> {
        if !self.prepare_geometry(&mut next)? {
            return Ok(false);
        }
        crate::branches::auto_pin_human_edits(&self.scene, &mut next);
        let old = std::mem::replace(&mut self.scene, next);
        if coalesce && matches!(self.undo.last(), Some(Change::Canvas(..))) && self.redo.is_empty()
        {
            self.publish = true;
            self.changed = true;
        } else {
            self.record(old);
        }
        self.nav.hover = None;
        self.nav.field = None;
        self.sequence = None;
        Ok(true)
    }

    pub(in crate::view) fn commit_scene(&mut self, next: Scene) -> Result<bool, String> {
        self.commit(next, false)
    }

    pub(super) fn align_selected(&mut self, action: Align) -> Result<String, String> {
        self.sanitize_key_object();
        let ids = self.selection();
        self.editable(&ids)?;
        if self.flow_controls(&ids) {
            return Err("Use the parent frame’s layout controls to position these layers".into());
        }
        let key = self.active_key_object();
        let mut next = self.scene.clone();
        arrangement::align_with_key(&mut next, &ids, key, action)?;
        Ok(if self.commit_scene(next)? {
            if key.is_some() && !matches!(action, Align::DistributeX | Align::DistributeY) {
                "Aligned to key object"
            } else {
                "Aligned selection"
            }
        } else {
            "Nothing to move"
        }
        .into())
    }

    pub(super) fn tidy_selected(&mut self, gap: f64) -> Result<String, String> {
        let ids = self.selection();
        self.editable(&ids)?;
        if self.flow_controls(&ids) {
            return Err("Use the parent frame’s layout controls to tidy these layers".into());
        }
        let mut next = self.scene.clone();
        arrangement::tidy(&mut next, &ids, gap)?;
        Ok(if self.commit_scene(next)? {
            format!("Tidied {} layers · {:.0} px gap", ids.len(), gap)
        } else {
            "Already tidy".into()
        })
    }

    pub(super) fn swap_selected(&mut self) -> Result<String, String> {
        let ids = self.selection();
        self.editable(&ids)?;
        if self.flow_controls(&ids) {
            return Err("Use the parent frame’s layout controls to reorder these layers".into());
        }
        let mut next = self.scene.clone();
        arrangement::swap(&mut next, &ids)?;
        Ok(if self.commit_scene(next)? {
            "Swapped positions".into()
        } else {
            "Nothing to swap".into()
        })
    }

    pub(super) fn match_selected(&mut self, w: bool, h: bool) -> Result<String, String> {
        let ids = self.selection();
        self.editable(&ids)?;
        let mut next = self.scene.clone();
        arrangement::match_size(&mut next, &ids, w, h)?;
        Ok(if self.commit_scene(next)? {
            match (w, h) {
                (true, true) => "Matched width & height".into(),
                (true, false) => "Matched width".into(),
                _ => "Matched height".into(),
            }
        } else {
            "Already the same size".into()
        })
    }

    pub(super) fn resized_from(
        orig: &Scene,
        ids: &[Id],
        orig_bounds: kurbo::Rect,
        target: kurbo::Rect,
        scale_contents: bool,
    ) -> Result<Scene, String> {
        if orig_bounds.width() <= 0.0 || orig_bounds.height() <= 0.0 {
            return Err("Choose a layer with dimensions".into());
        }
        let sx = (target.width().max(2.0)) / orig_bounds.width();
        let sy = (target.height().max(2.0)) / orig_bounds.height();
        if !(1e-6..=1e6).contains(&sx) || !(1e-6..=1e6).contains(&sy) {
            return Err("Resize in smaller steps".into());
        }
        let resize = Affine::translate(target.origin().to_vec2())
            * Affine::scale_non_uniform(sx, sy)
            * Affine::translate(-orig_bounds.origin().to_vec2());
        let mut next = orig.clone();
        if scale_contents {
            let k_uniform = (sx * sy).sqrt();
            for id in orig.scope(ids) {
                let Some(orig_node) = orig.nodes.get(id) else {
                    continue;
                };
                let orig_nb = orig_node.bounds();
                let desired_tl = resize * orig_nb.origin();
                let n = &mut next.nodes[id];
                if let Some(ref mut flow) = n.flow {
                    flow.hug = false;
                    flow.gap = (flow.gap * k_uniform).max(0.0);
                    flow.padding = (flow.padding * k_uniform).max(0.0);
                }
                if (sx - sy).abs() < 1e-9 || n.text.is_some() {
                    let k = if n.text.is_some() {
                        if (sx - 1.0).abs() >= (sy - 1.0).abs() { sx } else { sy }
                    } else {
                        sx
                    };
                    n.scale *= k;
                } else {
                    let path = BezPath::from_svg(&n.d).map_err(|_| "Invalid path")?;
                    n.d = (Affine::scale_non_uniform(sx, sy) * path).to_svg();
                    if let Some(r) = n.corner_radius {
                        let scaled_r = (r * k_uniform).max(0.0);
                        n.corner_radius = Some(scaled_r);
                        n.set_corner_radius(scaled_r);
                    }
                }
                let new_nb = n.bounds();
                n.x += desired_tl.x - new_nb.x0;
                n.y += desired_tl.y - new_nb.y0;
                if let Some(ref mut st) = n.stroke {
                    st.width = (st.width * k_uniform).max(0.25);
                }
                for sl in &mut n.strokes {
                    sl.width = (sl.width * k_uniform).max(0.25);
                }
            }
            return Ok(next);
        }
        for &id in ids {
            let Some(orig_node) = orig.nodes.get(id) else {
                continue;
            };
            if orig_node.parent.is_some_and(|p| ids.contains(&p)) {
                continue;
            }
            let orig_nb = orig_node.bounds();
            let desired_tl = resize * orig_nb.origin();
            let n = &mut next.nodes[id];
            if let Some(ref mut flow) = n.flow {
                flow.hug = false;
            }
            if (sx - sy).abs() < 1e-9 || n.text.is_some() {
                let k = if n.text.is_some() {
                    if (sx - 1.0).abs() >= (sy - 1.0).abs() { sx } else { sy }
                } else {
                    sx
                };
                n.scale *= k;
            } else {
                let path = BezPath::from_svg(&n.d).map_err(|_| "Invalid path")?;
                n.d = (Affine::scale_non_uniform(sx, sy) * path).to_svg();
                if let Some(r) = n.corner_radius {
                    n.set_corner_radius(r);
                }
            }
            let new_nb = n.bounds();
            n.x += desired_tl.x - new_nb.x0;
            n.y += desired_tl.y - new_nb.y0;
            if orig_node.is_frame() {
                let shift_x = desired_tl.x - orig_nb.x0;
                let shift_y = desired_tl.y - orig_nb.y0;
                for child in orig.scope(&[id]).into_iter().skip(1) {
                    next.nodes[child].x += shift_x;
                    next.nodes[child].y += shift_y;
                }
            }
        }
        Ok(next)
    }

    /// Mirrors the current selection horizontally (`horizontal = true`) or vertically across the
    /// selection bounding box center in one Undo step. Text keeps readable glyphs while mirroring position.
    pub(in crate::view) fn reflect(&mut self, horizontal: bool) -> Result<String, String> {
        let ids = self.selection();
        if ids.is_empty() {
            return Err("Select a layer to reflect".into());
        }
        self.editable(&ids)?;
        let bounds = controls::bounds(&self.scene, &ids).ok_or("Choose a selection first")?;
        let cx = (bounds.x0 + bounds.x1) * 0.5;
        let cy = (bounds.y0 + bounds.y1) * 0.5;
        let mut next = self.scene.clone();
        let scoped = self.scene.scope(&ids);
        for &id in &scoped {
            let Some(orig_node) = self.scene.nodes.get(id) else {
                continue;
            };
            let nb = orig_node.bounds();
            let ncx = (nb.x0 + nb.x1) * 0.5;
            let ncy = (nb.y0 + nb.y1) * 0.5;
            let n = &mut next.nodes[id];
            if horizontal {
                n.x += 2.0 * (cx - ncx);
            } else {
                n.y += 2.0 * (cy - ncy);
            }
            if n.text.is_none() && !n.is_frame() {
                if let Ok(path) = BezPath::from_svg(&n.d) {
                    let lb = n.local_bounds();
                    let lcx = (lb.x0 + lb.x1) * 0.5;
                    let lcy = (lb.y0 + lb.y1) * 0.5;
                    let mirror = if horizontal {
                        Affine::translate((lcx, 0.0))
                            * Affine::scale_non_uniform(-1.0, 1.0)
                            * Affine::translate((-lcx, 0.0))
                    } else {
                        Affine::translate((0.0, lcy))
                            * Affine::scale_non_uniform(1.0, -1.0)
                            * Affine::translate((0.0, -lcy))
                    };
                    n.d = (mirror * path).to_svg();
                }
            }
            if n.rotation_deg.abs() > 1e-6 {
                n.rotation_deg = (-n.rotation_deg).rem_euclid(360.0);
            }
        }
        self.commit_scene(next)?;
        Ok(if horizontal {
            "Flipped horizontal".into()
        } else {
            "Flipped vertical".into()
        })
    }

    /// Rotates the current selection by `delta_deg` (e.g. `±90.0`), orbiting multi-selection
    /// centers around the selection center in one Undo step.
    pub(in crate::view) fn rotate_selection(&mut self, delta_deg: f64) -> Result<String, String> {
        let ids = self.selection();
        if ids.is_empty() {
            return Err("Select a layer to rotate".into());
        }
        self.editable(&ids)?;
        let bounds = controls::bounds(&self.scene, &ids).ok_or("Choose a selection first")?;
        let cx = (bounds.x0 + bounds.x1) * 0.5;
        let cy = (bounds.y0 + bounds.y1) * 0.5;
        let rad = delta_deg.to_radians();
        let (sin_a, cos_a) = rad.sin_cos();
        let mut next = self.scene.clone();
        let scoped = self.scene.scope(&ids);
        let multi = scoped.len() > 1;
        for &id in &scoped {
            let Some(orig_node) = self.scene.nodes.get(id) else {
                continue;
            };
            let nb = orig_node.bounds();
            let ncx = (nb.x0 + nb.x1) * 0.5;
            let ncy = (nb.y0 + nb.y1) * 0.5;
            let n = &mut next.nodes[id];
            if multi {
                let rx = ncx - cx;
                let ry = ncy - cy;
                let nx = cx + rx * cos_a - ry * sin_a;
                let ny = cy + rx * sin_a + ry * cos_a;
                n.x += nx - ncx;
                n.y += ny - ncy;
            }
            n.rotation_deg = (n.rotation_deg + delta_deg).rem_euclid(360.0);
        }
        self.commit_scene(next)?;
        Ok(format!("Rotated {delta_deg:+.0}°"))
    }

    fn flow_controls(&self, ids: &[Id]) -> bool {
        ids.iter().any(|&id| {
            self.scene.nodes[id]
                .parent
                .is_some_and(|p| !ids.contains(&p) && self.scene.nodes[p].flow.is_some())
        })
    }

    pub(super) fn set_flow(&mut self, flow: Option<Flow>) -> Result<String, String> {
        let ids = self.selection();
        self.editable(&ids)?;
        let single = ids.len() == 1 && self.scene.nodes[ids[0]].is_frame();
        if let Some(flow) = flow {
            flow.validate()?
        }
        if !single {
            if flow.is_none() || ids.iter().any(|&id| self.scene.nodes[id].is_frame()) {
                return Err("Choose one frame or a set of layers".into());
            }
            self.wrap_in_frame(flow)?;
        } else {
            let mut next = self.scene.clone();
            next.nodes[ids[0]].flow = flow;
            self.commit_scene(next)?;
        }
        Ok(match flow.map(|f| f.axis) {
            Some(Axis::Horizontal) => "Horizontal auto layout",
            Some(Axis::Vertical) => "Vertical auto layout",
            None => "Free positioning",
        }
        .into())
    }

    pub(in crate::view) fn apply_layout_shortcut(&mut self, remove: bool) -> Result<String, String> {
        let flow = self
            .sel
            .and_then(|id| self.scene.nodes[id].flow)
            .unwrap_or_default();
        self.set_flow((!remove).then_some(flow))
    }

    fn measure(&self, field: Field) -> Option<f64> {
        let rect = controls::bounds(&self.scene, &self.selection())?;
        Some(match field {
            Field::X => rect.x0,
            Field::Y => rect.y0,
            Field::Width => rect.width(),
            Field::Height => rect.height(),
            Field::Gap => self.scene.nodes[self.sel?].flow?.gap,
            Field::Padding => self.scene.nodes[self.sel?].flow?.padding,
        })
    }

    fn transform(&mut self, field: Field, value: f64) -> Result<String, String> {
        if !value.is_finite() || value.abs() > 1_000_000. {
            return Err("Enter a finite value up to 1,000,000".into());
        }
        let ids = self.selection();
        self.editable(&ids)?;
        let bounds = controls::bounds(&self.scene, &ids).ok_or("Choose a selection first")?;
        let mut next = self.scene.clone();
        match field {
            Field::Gap | Field::Padding => {
                let mut flow = next.nodes[ids[0]]
                    .flow
                    .ok_or("Choose an auto layout frame")?;
                if field == Field::Gap {
                    flow.gap = value;
                } else {
                    flow.padding = value;
                }
                return self.set_flow(Some(flow));
            }
            Field::X | Field::Y => {
                if self.flow_controls(&ids) {
                    return Err(
                        "Auto layout positions these layers. Select the parent to adjust it."
                            .into(),
                    );
                }
                let (dx, dy) = if field == Field::X {
                    (value - bounds.x0, 0.)
                } else {
                    (0., value - bounds.y0)
                };
                for id in self.scene.scope(&ids) {
                    next.nodes[id].x += dx;
                    next.nodes[id].y += dy;
                }
            }
            Field::Width | Field::Height => {
                let before = self
                    .measure(field)
                    .ok_or("Choose a layer with dimensions")?;
                if value < 0.01 || before <= 0. {
                    return Err("Enter a positive size".into());
                }
                let factor = value / before;
                if !(1e-6..=1e6).contains(&factor) {
                    return Err("Resize in smaller steps".into());
                }
                let constrained = self.nav.lock_ratio
                    || ids.iter().any(|&id| self.scene.nodes[id].text.is_some());
                let sx = if field == Field::Width || constrained {
                    factor
                } else {
                    1.
                };
                let sy = if field == Field::Height || constrained {
                    factor
                } else {
                    1.
                };
                let resize = Affine::translate(bounds.origin().to_vec2())
                    * Affine::scale_non_uniform(sx, sy)
                    * Affine::translate(-bounds.origin().to_vec2());
                // Resizing a frame resizes its boundary. Moving a frame moves its contents too.
                for &id in &ids {
                    let n = &mut next.nodes[id];
                    if n.parent.is_some_and(|p| ids.contains(&p)) {
                        continue;
                    }
                    if let Some(ref mut flow) = n.flow {
                        flow.hug = false;
                    }
                    let old_origin = kurbo::Point::new(n.x, n.y);
                    let origin = resize * old_origin;
                    if n.is_frame() {
                        for child in self.scene.scope(&[id]).into_iter().skip(1) {
                            next.nodes[child].x += origin.x - old_origin.x;
                            next.nodes[child].y += origin.y - old_origin.y;
                        }
                    }
                    let n = &mut next.nodes[id];
                    n.x = origin.x;
                    n.y = origin.y;
                    if sx == sy {
                        n.scale *= sx;
                    } else {
                        let path = BezPath::from_svg(&n.d).map_err(|_| "Invalid path")?;
                        n.d = (Affine::scale_non_uniform(sx, sy) * path).to_svg()
                    }
                }
            }
        }
        self.commit_scene(next)?;
        Ok("Updated geometry".into())
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Field {
    X,
    Y,
    Width,
    Height,
    Gap,
    Padding,
}
impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Width => "W",
            Self::Height => "H",
            Self::Gap => "Gap",
            Self::Padding => "Pad",
        }
    }
    fn title(self) -> &'static str {
        match self {
            Self::X => "X position",
            Self::Y => "Y position",
            Self::Width => "Width",
            Self::Height => "Height",
            Self::Gap => "Gap",
            Self::Padding => "Padding",
        }
    }
}
pub(super) struct Scrub {
    field: Field,
    original_value: f64,
    original_scene: Scene,
}
pub(super) struct Draft {
    field: Field,
    selection: Vec<Id>,
    original: f64,
    text: TextEdit,
}
fn number(v: f64) -> String {
    format!("{v:.3}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .into()
}
pub(super) fn eval_number(raw: &str, base: f64) -> Option<f64> {
    let s = raw.trim().trim_end_matches("px").trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(v) = s.parse::<f64>() {
        return v.is_finite().then_some(v);
    }
    // Relative shorthand: +16, *2, /2 (note: "-12" is parsed as negative number above)
    if let Some(rest) = s.strip_prefix('*') {
        let v = rest.trim().parse::<f64>().ok()?;
        let out = base * v;
        return out.is_finite().then_some(out);
    }
    if let Some(rest) = s.strip_prefix('/') {
        let v = rest.trim().parse::<f64>().ok()?;
        if v.abs() < 1e-12 {
            return None;
        }
        let out = base / v;
        return out.is_finite().then_some(out);
    }
    // Binary arithmetic: 100+24, 512/2, 40*3, 120-16
    for (op_idx, ch) in s.char_indices().skip(1) {
        if matches!(ch, '+' | '-' | '*' | '/') {
            let lhs = s[..op_idx].trim().parse::<f64>().ok()?;
            let rhs = s[op_idx + 1..].trim().parse::<f64>().ok()?;
            let out = match ch {
                '+' => lhs + rhs,
                '-' => lhs - rhs,
                '*' => lhs * rhs,
                '/' if rhs.abs() >= 1e-12 => lhs / rhs,
                _ => return None,
            };
            return out.is_finite().then_some(out);
        }
    }
    None
}
fn begin(s: &mut State, tx: &mut Tx, field: Field) {
    let e = &mut s.editor;
    let Some(original) = e.measure(field) else {
        return;
    };
    let mut text = TextEdit::new(number(original));
    text.anchor = 0;
    text.focus = text.text.len();
    e.nav.field = Some(Draft {
        field,
        selection: e.selection(),
        original,
        text,
    });
    tx.focus("edit-value", true);
}
fn submit(s: &mut State, tx: &mut Tx) {
    let e = &mut s.editor;
    let Some(d) = &e.nav.field else { return };
    let field = d.field;
    let result = if e.selection() != d.selection || e.measure(d.field) != Some(d.original) {
        Err("Selection changed. Choose the field again.".into())
    } else if number(d.original) == d.text.text {
        Ok("Value unchanged".into())
    } else {
        eval_number(&d.text.text, d.original)
            .ok_or_else(|| String::from("Enter a number or expression (e.g. 120, *2, 512/2)"))
            .and_then(|v| e.transform(field, v))
    };
    if result.is_ok() {
        e.nav.field = None;
        tx.blur()
    } else {
        tx.focus("edit-value", true)
    }
    report(s, result)
}
fn scrub(s: &mut State, field: Field, d: &Drag, tx: &mut Tx) {
    tx.instant();
    let e = &mut s.editor;
    match d.phase {
        Phase::Down => {
            if e.interacting() {
                return;
            }
            let Some(val) = e.measure(field) else {
                return;
            };
            let ids = e.selection();
            if e.editable(&ids).is_err() {
                return;
            }
            e.nav.field = None;
            e.nav.scrub = Some(Scrub {
                field,
                original_value: val,
                original_scene: e.scene.clone(),
            });
        }
        Phase::Move | Phase::Up => {
            let Some(sc) = e.nav.scrub.as_ref().filter(|sc| sc.field == field) else {
                return;
            };
            let orig_val = sc.original_value;
            let step = if d.press_mods().shift {
                2.0
            } else if d.press_mods().alt {
                0.1
            } else {
                0.5
            };
            let mut next_val = (orig_val + d.dx as f64 * step).round();
            if matches!(field, Field::Width | Field::Height) {
                next_val = next_val.max(2.0);
            } else if matches!(field, Field::Gap | Field::Padding) {
                next_val = next_val.clamp(0.0, 4096.0);
            }
            if d.cancelled() {
                if let Some(sc_done) = e.nav.scrub.take() {
                    e.scene = sc_done.original_scene;
                }
                return;
            }
            // Apply live preview from the original scene snapshot (single clone per move, zero triple-clone!).
            let ok = if (next_val - orig_val).abs() > 1e-6 {
                let mut preview = sc.original_scene.clone();
                let applied = apply_field_to_scene(e, &mut preview, field, next_val);
                if applied.is_ok() && e.prepare_geometry(&mut preview).is_ok() {
                    e.scene = preview;
                    true
                } else {
                    false
                }
            } else {
                e.scene = sc.original_scene.clone();
                false
            };
            if d.phase == Phase::Up {
                if let Some(sc_done) = e.nav.scrub.take()
                    && ok
                {
                    let final_scene = std::mem::replace(&mut e.scene, sc_done.original_scene);
                    let res = e
                        .commit_scene(final_scene)
                        .map(|_| format!("{} · {}", field.title(), number(next_val)));
                    report(s, res);
                }
            }
        }
    }
}
fn apply_field_to_scene(
    e: &Editor,
    next: &mut Scene,
    field: Field,
    value: f64,
) -> Result<(), String> {
    let ids = e.selection();
    let bounds = controls::bounds(next, &ids).ok_or("Choose a selection first")?;
    match field {
        Field::Gap | Field::Padding => {
            let mut flow = next.nodes[ids[0]]
                .flow
                .ok_or("Choose an auto layout frame")?;
            if field == Field::Gap {
                flow.gap = value;
            } else {
                flow.padding = value;
            }
            flow.validate()?;
            next.nodes[ids[0]].flow = Some(flow);
        }
        Field::X | Field::Y => {
            if e.flow_controls(&ids) {
                return Err("Auto layout positions these layers".into());
            }
            let (dx, dy) = if field == Field::X {
                (value - bounds.x0, 0.0)
            } else {
                (0.0, value - bounds.y0)
            };
            for id in next.scope(&ids) {
                next.nodes[id].x += dx;
                next.nodes[id].y += dy;
            }
        }
        Field::Width | Field::Height => {
            let before = if field == Field::Width {
                bounds.width()
            } else {
                bounds.height()
            };
            if value < 1.0 || before <= 0.0 {
                return Err("Enter a positive size".into());
            }
            let factor = value / before;
            let constrained =
                e.nav.lock_ratio || ids.iter().any(|&id| next.nodes[id].text.is_some());
            let target_w = if field == Field::Width || constrained {
                bounds.width() * factor
            } else {
                bounds.width()
            };
            let target_h = if field == Field::Height || constrained {
                bounds.height() * factor
            } else {
                bounds.height()
            };
            let target = kurbo::Rect::new(
                bounds.x0,
                bounds.y0,
                bounds.x0 + target_w,
                bounds.y0 + target_h,
            );
            *next = Editor::resized_from(next, &ids, bounds, target, false)?;
        }
    }
    Ok(())
}
fn field(e: &Editor, field: Field) -> El {
    let scrub_label = el()
        .key(format!("scrub-{}", field.label()))
        .h(26.)
        .px(2.)
        .center()
        .hit()
        .cursor(rune::Cursor::ResizeEw)
        .on_drag(move |s: &mut State, d: &mut Drag, tx| scrub(s, field, d, tx))
        .child(mono(field.label(), 12., DIM).a11y_hidden());
    let mut cell = row()
        .center_y()
        .gap(5.)
        .px(6.)
        .h(30.)
        .grow(1.)
        .flex_basis(0.)
        .min_w(0.)
        .radius(6.)
        .fill(c(RAISED))
        .child(scrub_label);
    if let Some(d) = e
        .nav
        .field
        .as_ref()
        .filter(|d| d.field == field && d.selection == e.selection())
    {
        cell = cell.border(1., c(BLUE)).child(
            rune::text_input(&d.text, TextStyle::new(13., 500.))
                .key("edit-value")
                .label(field.title())
                .single_line()
                .grow(1.)
                .min_w(0.)
                .h(26.)
                .color(c(INK))
                .on_edit_opt(|s: &mut State| s.editor.nav.field.as_mut().map(|d| &mut d.text))
                .on_submit(submit),
        );
    } else {
        let v = number(e.measure(field).unwrap_or(0.));
        cell = cell
            .key(format!("value-{}", field.label()))
            .role("button")
            .label(format!("{} {v}", field.title()))
            .focusable(true)
            .hover(c(HOVER))
            .on_press(move |s: &mut State, tx: &mut Tx| begin(s, tx, field))
            .child(mono(v, 12., INK).grow(1.).min_w(0.).truncate());
    }
    cell
}
pub(in crate::view) fn copy_css(s: &mut State, tx: &mut Tx) {
    let e = &s.editor;
    let Some(id) = e.sel else {
        report(s, Err("Select a layer or frame to copy CSS".into()));
        return;
    };
    let n = &e.scene.nodes[id];
    let r = n.bounds();
    let hex = s.pack().palette.get(&n.fill).unwrap_or(&n.fill);
    let mut lines = vec![
        format!("/* {} */", n.label()),
        format!("width: {:.0}px;", r.width()),
        format!("height: {:.0}px;", r.height()),
    ];
    if let Some(flow) = n.flow {
        lines.push("display: flex;".into());
        lines.push(format!(
            "flex-direction: {};",
            match flow.axis {
                Axis::Horizontal => "row",
                Axis::Vertical => "column",
            }
        ));
        lines.push(format!("gap: {:.0}px;", flow.gap));
        lines.push(format!("padding: {:.0}px;", flow.padding));
        lines.push(format!(
            "align-items: {};",
            match flow.align {
                Cross::Start => "flex-start",
                Cross::Center => "center",
                Cross::End => "flex-end",
                Cross::Stretch => "stretch",
            }
        ));
        lines.push(format!(
            "justify-content: {};",
            match flow.justify {
                Justify::Start => "flex-start",
                Justify::Center => "center",
                Justify::End => "flex-end",
                Justify::SpaceBetween => "space-between",
            }
        ));
        if flow.wrap {
            lines.push("flex-wrap: wrap;".into());
        }
    }
    if n.clip_content {
        lines.push("overflow: hidden;".into());
    }
    if let Some(rad) = n.corner_radius
        && rad > 0.01
    {
        lines.push(format!("border-radius: {:.0}px;", rad));
    }
    if let Some(st) = &n.stroke {
        let sc = s.pack().palette.get(&st.color).unwrap_or(&st.color);
        lines.push(format!("border: {:.0}px solid {sc};", st.width));
    }
    if (n.opacity - 1.0).abs() > 1e-4 {
        lines.push(format!("opacity: {:.2};", n.opacity));
    }
    if let Some(sh) = &n.shadow {
        let sc = s.pack().palette.get(&sh.color).unwrap_or(&sh.color);
        lines.push(format!(
            "box-shadow: {:.0}px {:.0}px {:.0}px {sc};",
            sh.x, sh.y, sh.blur
        ));
    }
    if n.rotation_deg.abs() > 1e-3 {
        lines.push(format!("transform: rotate({:.1}deg);", n.rotation_deg));
    }
    if n.text.is_some() {
        lines.push(format!("color: {hex};"));
    } else {
        lines.push(format!("background: {hex};"));
    }
    if n.blend != "normal" {
        lines.push(format!("mix-blend-mode: {};", n.blend));
    }
    let css = lines.join("\n");
    let tab = s.tab_id;
    let offer = rune::ClipboardOffer::new().text(css);
    tx.copy_formats_then(offer, move |s: &mut State, res, _| {
        if s.tab_id != tab {
            return;
        }
        if res.is_ok() {
            report(s, Ok("Copied CSS".into()));
        } else {
            report(s, Err("Clipboard unavailable".into()));
        }
    });
}
pub(super) fn apply_align(s: &mut State, action: Align) {
    let r = s.editor.align_selected(action);
    report(s, r)
}
pub(in crate::view) fn apply_tidy(s: &mut State) {
    let r = s.editor.tidy_selected(16.0);
    report(s, r)
}
pub(in crate::view) fn apply_swap(s: &mut State) {
    let r = s.editor.swap_selected();
    report(s, r)
}
pub(in crate::view) fn apply_match(s: &mut State, w: bool, h: bool) {
    let r = s.editor.match_selected(w, h);
    report(s, r)
}
pub(in crate::view) fn change_flow(s: &mut State, flow: Option<Flow>) {
    let r = s.editor.set_flow(flow);
    report(s, r)
}
pub(super) fn position(e: &Editor) -> El {
    use Field::*;
    let text=e.selection().iter().any(|&id|e.scene.nodes[id].text.is_some());
    let locked=e.nav.lock_ratio||text;
    let name=if text{"Text keeps its proportions"}else if locked{"Unlock proportions"}else{"Lock proportions"};
    let lock=chrome::icon("ratio",name,if locked{chrome::LOCK}else{chrome::UNLOCK},locked,move|s,_|{
        if !text {s.editor.nav.lock_ratio=!s.editor.nav.lock_ratio}
    }).size(30.,30.);
    let align=chrome::icon("align","Alignment and spacing",icon_align(),e.page.alignment_open,|s,_|s.editor.page.alignment_open=!s.editor.page.alignment_open).size(30.,30.);
    col().gap(5.)
        .child(row().gap(4.).child(field(e,X)).child(field(e,Y)).child(align))
        .child(row().gap(4.).child(field(e,Width)).child(field(e,Height)).child(lock))
        .children(e.page.alignment_open.then(||super::tools::alignment(e)))
        .children(key_object_indicator(e))
}
fn key_object_indicator(e: &Editor) -> Option<El> {
    let key_id = e.active_key_object()?;
    let name = e.scene.nodes.get(key_id)?.name.trim();
    let title = if name.is_empty() { "Layer" } else { name };
    Some(
        row()
            .key("key-object-indicator")
            .h(24.)
            .px(7.)
            .gap(6.)
            .center_y()
            .radius(5.)
            .fill(c(0x162436))
            .border(1., c(0x38bdf8).alpha(0.45))
            .child(el().size(6., 6.).radius(3.).fill(c(0x38bdf8)))
            .child(
                label(format!("Key: {title}"), 11., 550., 0xdceaff)
                    .grow(1.)
                    .min_w(0.)
                    .truncate(),
            )
            .child(
                el().key("clear-key-object")
                    .role("button")
                    .label("Clear key object")
                    .focusable(true)
                    .size(16., 16.)
                    .center()
                    .radius(4.)
                    .hover(c(HOVER))
                    .on_press(|s: &mut State| {
                        s.editor.key_object = None;
                    })
                    .child(label("×", 12., 600., DIM)),
            ),
    )
}
fn icon_align()->&'static str{
    include_str!("../../../assets/tools/middle.svg")
}
pub(super) fn flow_panel(e: &Editor) -> El {
    let flow = e.sel.and_then(|id| e.scene.nodes[id].flow);
    let mut panel = col().gap(5.);
    let mut line = row().gap(4.);
    for (label, axis) in [
        ("Free", None),
        ("Row", Some(Axis::Horizontal)),
        ("Column", Some(Axis::Vertical)),
    ] {
        let mode = axis.map(|axis| Flow {
            axis,
            ..flow.unwrap_or_default()
        });
        let selected = flow.map(|f| f.axis) == axis;
        let pv = PreviewEdit::FlowMode(mode);
        let hovered = e.hover_preview.as_ref() == Some(&pv);
        let mut btn = button(
            format!("flow-{label}"),
            label,
            if selected {
                Kind::Selected
            } else {
                Kind::Plain
            },
            true,
            move |s| {
                s.editor.hover_preview = None;
                change_flow(s, mode);
            },
        )
        .px(6.)
        .grow(1.)
        .h(30.);
        if hovered {
            btn = btn.border(1.5, c(0xff5934));
        }
        line = line.child(btn.on_hover_change(move |s: &mut State, over, tx| {
            s.editor.set_hover_preview(over, pv.clone());
            tx.instant();
        }));
    }
    panel = panel.child(line);
    if let Some(flow) = flow {
        panel = panel.child(
            row()
                .gap(5.)
                .child(field(e, Field::Gap))
                .child(field(e, Field::Padding)),
        );
        let mut line = row().gap(4.);
        for (name, align) in [
            ("Start", Cross::Start),
            ("Center", Cross::Center),
            ("End", Cross::End),
        ] {
            line = line.child(
                button(
                    format!("cross-{name}"),
                    name,
                    if flow.align == align {
                        Kind::Selected
                    } else {
                        Kind::Plain
                    },
                    true,
                    move |s| change_flow(s, Some(Flow { align, ..flow })),
                )
                .h(29.)
                .grow(1.)
                .px(6.),
            );
        }
        panel = panel.child(line);
        let mut just_line = row().gap(4.);
        for (name, justify) in [
            ("Start", Justify::Start),
            ("Center", Justify::Center),
            ("Between", Justify::SpaceBetween),
        ] {
            just_line = just_line.child(
                button(
                    format!("justify-{name}"),
                    name,
                    if flow.justify == justify {
                        Kind::Selected
                    } else {
                        Kind::Plain
                    },
                    true,
                    move |s| change_flow(s, Some(Flow { justify, ..flow })),
                )
                .h(28.)
                .grow(1.)
                .px(5.),
            );
        }
        panel = panel
            .child(just_line)
            .child(
                row()
                    .gap(4.)
                    .child(
                        action(
                            "flow-hug",
                            if flow.hug { "Hug · On" } else { "Hug · Off" },
                            move |s| {
                                change_flow(
                                    s,
                                    Some(Flow {
                                        hug: !flow.hug,
                                        ..flow
                                    }),
                                )
                            },
                        )
                        .grow(1.)
                        .h(28.),
                    )
                    .child(
                        action(
                            "flow-wrap",
                            if flow.wrap { "Wrap · On" } else { "Wrap · Off" },
                            move |s| {
                                change_flow(
                                    s,
                                    Some(Flow {
                                        wrap: !flow.wrap,
                                        ..flow
                                    }),
                                )
                            },
                        )
                        .grow(1.)
                        .h(28.),
                    ),
            );
    }
    panel
}
