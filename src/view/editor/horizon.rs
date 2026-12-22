//! Horizon live manipulation: per-layer light-angle handle (`L`), local rehearsal & history
//! wheel (`M`), and pinned clearance constraints (`clearance_px`).

use super::*;
use crate::finish::Finish;
use kurbo::{Point, Rect};
use std::collections::VecDeque;
use std::time::Duration;

const WINDOW_SECS: f64 = 6.5;
const MAX_SAMPLES: usize = 128;
const MAX_MOMENTS: usize = 8;

#[derive(Clone, Debug)]
pub(super) struct Moment {
    captured_at: f64,
    light_deg: f64,
    finish: Finish,
    fill: String,
    x: f64,
    y: f64,
    scale: f64,
}

impl Moment {
    fn from_node(n: &Node, t: f64) -> Self {
        Self {
            captured_at: t,
            light_deg: n.light_deg.unwrap_or(0.0).rem_euclid(360.0),
            finish: n.finish,
            fill: n.fill.clone(),
            x: n.x,
            y: n.y,
            scale: n.scale,
        }
    }

    fn apply_to(&self, n: &mut Node) {
        n.light_deg = Some(self.light_deg.rem_euclid(360.0));
        if !self.finish.flat() || n.material.is_none() {
            n.set_finish(self.finish);
        }
        n.fill = self.fill.clone();
        n.x = self.x;
        n.y = self.y;
        n.scale = self.scale;
    }

    fn same_visual(&self, other: &Self) -> bool {
        (self.light_deg - other.light_deg).abs() < 0.5
            && self.finish == other.finish
            && self.fill == other.fill
            && (self.x - other.x).abs() < 0.25
            && (self.y - other.y).abs() < 0.25
            && (self.scale - other.scale).abs() < 0.001
    }
}

#[derive(Default)]
pub(super) enum Rehearsal {
    #[default]
    Off,
    Recording {
        target: Id,
        origin: Node,
        samples: VecDeque<Moment>,
        last_t: f64,
    },
    Picking {
        target: Id,
        origin: Node,
        moments: Vec<Moment>,
        selected: usize,
    },
}

#[derive(Clone, Debug)]
pub(super) struct ClearanceHit {
    pub blocker: Id,
    pub required_px: f64,
}

#[derive(Default)]
pub(super) struct Horizon {
    pub(super) light_handle: bool,
    light_drag: Option<Scene>,
    pub(super) rehearsal: Rehearsal,
    pub(super) clearance_hit: Option<ClearanceHit>,
}

impl Horizon {
    pub(super) fn clear(&mut self) {
        self.light_handle = false;
        self.light_drag = None;
        self.rehearsal = Rehearsal::Off;
        self.clearance_hit = None;
    }

    pub(super) fn active(&self) -> bool {
        self.light_handle || !matches!(self.rehearsal, Rehearsal::Off)
    }

    pub(super) fn picking(&self) -> bool {
        matches!(self.rehearsal, Rehearsal::Picking { .. })
    }

    pub(super) fn recording(&self) -> bool {
        matches!(self.rehearsal, Rehearsal::Recording { .. })
    }
}

fn single_artwork(e: &Editor) -> Option<Id> {
    let ids = e.selection();
    if ids.len() != 1 {
        return None;
    }
    let id = ids[0];
    e.scene
        .nodes
        .get(id)
        .filter(|n| !n.is_frame())
        .map(|_| id)
}

pub(in crate::view) fn toggle_light(s: &mut State) {
    let Some(id) = single_artwork(&s.editor) else {
        s.status = "Select a single artwork layer to aim its light".into();
        s.tone = Tone::Quiet;
        return;
    };
    let next = !s.editor.nav.horizon.light_handle;
    s.editor.nav.horizon.light_handle = next;
    if next {
        if s.editor.scene.nodes[id].finish.flat() && s.editor.scene.nodes[id].material.is_none() {
            s.editor.edit(|n| {
                n.set_finish(Finish::Alloy);
                if n.light_deg.is_none() {
                    n.light_deg = Some(32.0);
                }
            });
        }
        let deg = s.editor.scene.nodes[id].light_deg.unwrap_or(0.0);
        s.status = format!("Light handle · {deg:.0}° · Arrows 1° / Shift 10° · 1 Alloy 2 Prism 3 Flare");
    } else {
        s.status = "Light handle closed".into();
    }
    s.tone = Tone::Quiet;
}

pub(super) fn nudge_light(s: &mut State, delta_deg: f64) {
    let Some(id) = single_artwork(&s.editor) else {
        return;
    };
    if let Rehearsal::Recording {
        target, samples, last_t, ..
    } = &mut s.editor.nav.horizon.rehearsal
        && *target == id
    {
        let n = &mut s.editor.scene.nodes[id];
        if n.finish.flat() && n.material.is_none() {
            n.set_finish(Finish::Alloy);
        }
        let next = (n.light_deg.unwrap_or(0.0) + delta_deg).rem_euclid(360.0);
        n.light_deg = Some(next);
        let t = *last_t + 0.05;
        *last_t = t;
        push_sample(samples, Moment::from_node(n, t));
        s.status = format!("Rehearsing · {next:.0}°");
        return;
    }
    s.editor.edit(|n| {
        if n.finish.flat() && n.material.is_none() {
            n.set_finish(Finish::Alloy);
        }
        n.light_deg = Some((n.light_deg.unwrap_or(0.0) + delta_deg).rem_euclid(360.0));
    });
    if let Some(n) = s.editor.scene.nodes.get(id) {
        s.status = format!("Light · {:.0}° · {}", n.light_deg.unwrap_or(0.0), n.finish.name());
    }
}

pub(in crate::view) fn audition_finish(s: &mut State, finish: Finish) {
    let Some(id) = single_artwork(&s.editor) else {
        s.status = "Select a single artwork layer to try a finish".into();
        s.tone = Tone::Quiet;
        return;
    };
    if let Rehearsal::Recording {
        target, samples, last_t, ..
    } = &mut s.editor.nav.horizon.rehearsal
        && *target == id
    {
        let n = &mut s.editor.scene.nodes[id];
        n.set_finish(finish);
        let t = *last_t + 0.05;
        *last_t = t;
        push_sample(samples, Moment::from_node(n, t));
        s.status = format!("Rehearsing · {} · {:.0}°", finish.name(), n.light_deg.unwrap_or(0.0));
        return;
    }
    s.editor.edit(|n| n.set_finish(finish));
    if let Some(n) = s.editor.scene.nodes.get(id) {
        s.status = format!("Finish · {} · {:.0}°", finish.name(), n.light_deg.unwrap_or(0.0));
    }
}

fn push_sample(samples: &mut VecDeque<Moment>, m: Moment) {
    let cutoff = m.captured_at - WINDOW_SECS;
    while samples.front().is_some_and(|old| old.captured_at < cutoff) {
        samples.pop_front();
    }
    if samples.len() >= MAX_SAMPLES {
        samples.pop_front();
    }
    samples.push_back(m);
}

fn build_moments(samples: &VecDeque<Moment>, fallback_node: &Node) -> Vec<Moment> {
    let mut distinct: Vec<Moment> = Vec::new();
    for m in samples {
        if distinct.last().is_none_or(|prev| !prev.same_visual(m)) {
            distinct.push(m.clone());
        }
    }
    if distinct.len() <= 1 {
        let base_finish = if fallback_node.finish.flat() {
            Finish::Alloy
        } else {
            fallback_node.finish
        };
        let base_deg = fallback_node.light_deg.unwrap_or(0.0);
        return (0..MAX_MOMENTS)
            .map(|i| {
                let mut m = Moment::from_node(fallback_node, i as f64 * 0.8);
                m.finish = base_finish;
                m.light_deg = (base_deg + i as f64 * 45.0).rem_euclid(360.0);
                m
            })
            .collect();
    }
    if distinct.len() <= MAX_MOMENTS {
        return distinct;
    }
    let last = distinct.len() - 1;
    (0..MAX_MOMENTS)
        .map(|i| {
            let idx = (i * last) / (MAX_MOMENTS - 1);
            distinct[idx].clone()
        })
        .collect()
}

pub(in crate::view) fn toggle_rehearsal(s: &mut State, tx: &mut Tx) {
    match std::mem::take(&mut s.editor.nav.horizon.rehearsal) {
        Rehearsal::Off => {
            let Some(id) = single_artwork(&s.editor) else {
                s.status = "Select a single artwork layer to start a rehearsal".into();
                return;
            };
            let origin = s.editor.scene.nodes[id].clone();
            if s.editor.scene.nodes[id].finish.flat() && s.editor.scene.nodes[id].material.is_none()
            {
                s.editor.scene.nodes[id].set_finish(Finish::Alloy);
            }
            s.editor.nav.horizon.light_handle = true;
            if crate::view::chrome::reduced(s) {
                let moments = build_moments(&VecDeque::new(), &s.editor.scene.nodes[id]);
                moments[0].apply_to(&mut s.editor.scene.nodes[id]);
                s.editor.nav.horizon.rehearsal = Rehearsal::Picking {
                    target: id,
                    origin,
                    moments,
                    selected: 0,
                };
                s.status = "Static light moments · Arrows pick · Enter keeps · Esc cancels".into();
            } else {
                let mut samples = VecDeque::new();
                samples.push_back(Moment::from_node(&s.editor.scene.nodes[id], 0.0));
                s.editor.nav.horizon.rehearsal = Rehearsal::Recording {
                    target: id,
                    origin,
                    samples,
                    last_t: 0.0,
                };
                s.status = "Rehearsing · Press M again to pick a moment · Esc cancels".into();
                tx.wake_after(Duration::from_millis(45));
            }
        }
        Rehearsal::Recording {
            target,
            origin,
            samples,
            ..
        } => {
            if !s.editor.scene.nodes.contains_key(target) {
                return;
            }
            let moments = build_moments(&samples, &s.editor.scene.nodes[target]);
            let selected = moments.len().saturating_sub(1);
            if let Some(m) = moments.get(selected) {
                m.apply_to(&mut s.editor.scene.nodes[target]);
            }
            s.editor.nav.horizon.rehearsal = Rehearsal::Picking {
                target,
                origin,
                moments,
                selected,
            };
            s.status = "Pick a moment · Arrows step · Enter keeps · Esc cancels".into();
        }
        Rehearsal::Picking {
            target, origin, ..
        } => {
            if let Some(n) = s.editor.scene.nodes.get_mut(target) {
                *n = origin;
            }
            s.status = "Rehearsal cancelled".into();
        }
    }
    tx.instant();
}

pub(super) fn pick_moment(s: &mut State, idx: usize) {
    let Rehearsal::Picking {
        target,
        moments,
        selected,
        ..
    } = &mut s.editor.nav.horizon.rehearsal
    else {
        return;
    };
    if moments.is_empty() {
        return;
    }
    let next = idx.min(moments.len() - 1);
    *selected = next;
    let m = &moments[next];
    if let Some(n) = s.editor.scene.nodes.get_mut(*target) {
        m.apply_to(n);
    }
    s.status = format!("Moment {}/{} · {:.0}° · {}", next + 1, moments.len(), m.light_deg, m.finish.name());
}

pub(super) fn commit_moment(s: &mut State) {
    let Rehearsal::Picking {
        target,
        origin,
        moments,
        selected,
    } = std::mem::take(&mut s.editor.nav.horizon.rehearsal)
    else {
        return;
    };
    let Some(chosen) = moments.get(selected) else {
        return;
    };
    if !s.editor.scene.nodes.contains_key(target) {
        return;
    }
    let mut candidate = s.editor.scene.clone();
    chosen.apply_to(&mut candidate.nodes[target]);
    // Restore original node before committing so Undo returns cleanly to pre-rehearsal state.
    s.editor.scene.nodes[target] = origin;
    match s.editor.commit_scene(candidate) {
        Ok(_) => {
            s.status = format!("Applied {:.0}° · {}", chosen.light_deg, chosen.finish.name());
            s.tone = Tone::Good;
        }
        Err(err) => report(s, Err(err)),
    }
}

pub(super) fn cancel_rehearsal(s: &mut State) -> bool {
    match std::mem::take(&mut s.editor.nav.horizon.rehearsal) {
        Rehearsal::Off => false,
        Rehearsal::Recording { target, origin, .. }
        | Rehearsal::Picking { target, origin, .. } => {
            if let Some(n) = s.editor.scene.nodes.get_mut(target) {
                *n = origin;
            }
            s.status = "Rehearsal cancelled".into();
            s.tone = Tone::Quiet;
            true
        }
    }
}

pub(super) fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    let reduced = crate::view::chrome::reduced(s);
    let Rehearsal::Recording {
        target,
        samples,
        last_t,
        ..
    } = &mut s.editor.nav.horizon.rehearsal
    else {
        return false;
    };
    let id = *target;
    if !s.editor.scene.nodes.contains_key(id) {
        s.editor.nav.horizon.rehearsal = Rehearsal::Off;
        return false;
    }
    let dt = if *last_t == 0.0 {
        0.045
    } else {
        (t - *last_t).clamp(0.016, 0.25)
    };
    *last_t = if *last_t == 0.0 { t.max(0.045) } else { t };
    if s.editor.nav.horizon.light_drag.is_none() && s.editor.drag.is_none() && !reduced {
        let n = &mut s.editor.scene.nodes[id];
        let next = (n.light_deg.unwrap_or(0.0) + dt * 36.0).rem_euclid(360.0);
        n.light_deg = Some(next);
        push_sample(samples, Moment::from_node(n, *last_t));
    }
    tx.wake_after(Duration::from_millis(45));
    true
}

pub(super) fn capture(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    let shift = k.mods.shift;
    let ch = controls::shortcut_char(&k.key);
    let plain = !k.mods.cmd && !k.mods.ctrl && !k.mods.alt && !k.mods.logo;

    if s.editor.nav.horizon.picking() {
        match k.key {
            Key::Escape => {
                cancel_rehearsal(s);
                tx.instant();
                return true;
            }
            Key::Enter if !tx.key_repeat() => {
                commit_moment(s);
                tx.instant();
                return true;
            }
            Key::Left => {
                let (cur, len) = match &s.editor.nav.horizon.rehearsal {
                    Rehearsal::Picking { selected, moments, .. } => (*selected, moments.len()),
                    _ => (0, 0),
                };
                if len > 0 {
                    pick_moment(s, if cur == 0 { len - 1 } else { cur - 1 });
                    tx.instant();
                }
                return true;
            }
            Key::Right => {
                let (cur, len) = match &s.editor.nav.horizon.rehearsal {
                    Rehearsal::Picking { selected, moments, .. } => (*selected, moments.len()),
                    _ => (0, 0),
                };
                if len > 0 {
                    pick_moment(s, (cur + 1) % len);
                    tx.instant();
                }
                return true;
            }
            _ => {}
        }
    }

    if k.mods.alt && !k.mods.cmd && !k.mods.ctrl && !k.mods.logo && !shift && matches!(k.key, Key::Text(_)) && !tx.key_repeat() {
        if ch == Some('l') {
            toggle_light(s);
            tx.instant();
            return true;
        }
    }

    if plain && matches!(k.key, Key::Text(_)) && !tx.key_repeat() {
        match ch {
            Some('m') => {
                toggle_rehearsal(s, tx);
                return true;
            }
            Some('1') if s.editor.nav.horizon.active() => {
                audition_finish(s, Finish::Alloy);
                tx.instant();
                return true;
            }
            Some('2') if s.editor.nav.horizon.active() => {
                audition_finish(s, Finish::Prism);
                tx.instant();
                return true;
            }
            Some('3') if s.editor.nav.horizon.active() => {
                audition_finish(s, Finish::Flare);
                tx.instant();
                return true;
            }
            _ => {}
        }
    }

    if s.editor.nav.horizon.recording() && k.key == Key::Escape {
        cancel_rehearsal(s);
        tx.instant();
        return true;
    }

    if s.editor.nav.horizon.light_handle && plain {
        match k.key {
            Key::Escape => {
                s.editor.nav.horizon.light_handle = false;
                s.status = "Light handle closed".into();
                tx.instant();
                return true;
            }
            Key::Left | Key::Down => {
                nudge_light(s, if shift { -10.0 } else { -1.0 });
                tx.instant();
                return true;
            }
            Key::Right | Key::Up => {
                nudge_light(s, if shift { 10.0 } else { 1.0 });
                tx.instant();
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Physically stops dragged layers at any sibling's pinned `clearance_px` boundary (or their own).
pub(super) fn clamp_drag(e: &mut Editor, moved: &[Id]) {
    e.nav.horizon.clearance_hit = None;
    let moved_set: std::collections::HashSet<Id> = moved.iter().copied().collect();
    let Some(moved_bounds) = controls::bounds(&e.scene, moved) else {
        return;
    };
    let moved_parent = moved.first().and_then(|id| e.scene.nodes.get(*id)?.parent);
    let moved_own_gap = moved
        .iter()
        .filter_map(|id| e.scene.nodes.get(*id)?.clearance_px)
        .fold(0.0_f64, f64::max);

    let mut push_x = 0.0_f64;
    let mut push_y = 0.0_f64;
    let mut best_hit: Option<ClearanceHit> = None;

    for &sid in &e.scene.order {
        if moved_set.contains(&sid) {
            continue;
        }
        let sib = &e.scene.nodes[sid];
        if sib.is_frame() || sib.parent != moved_parent {
            continue;
        }
        let req = sib.clearance_px.unwrap_or(0.0).max(moved_own_gap);
        if req <= 0.0 {
            continue;
        }
        let sb = sib.bounds();
        let cur = Rect::new(
            moved_bounds.x0 + push_x,
            moved_bounds.y0 + push_y,
            moved_bounds.x1 + push_x,
            moved_bounds.y1 + push_y,
        );
        let halo = Rect::new(sb.x0 - req, sb.y0 - req, sb.x1 + req, sb.y1 + req);
        if cur.x1 > halo.x0 && cur.x0 < halo.x1 && cur.y1 > halo.y0 && cur.y0 < halo.y1 {
            let left_push = halo.x0 - cur.x1;
            let right_push = halo.x1 - cur.x0;
            let top_push = halo.y0 - cur.y1;
            let bot_push = halo.y1 - cur.y0;
            let candidates = [
                (left_push.abs(), left_push, 0.0),
                (right_push.abs(), right_push, 0.0),
                (top_push.abs(), 0.0, top_push),
                (bot_push.abs(), 0.0, bot_push),
            ];
            let &(_, dx, dy) = candidates
                .iter()
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap();
            push_x += dx;
            push_y += dy;
            best_hit = Some(ClearanceHit {
                blocker: sid,
                required_px: req,
            });
        }
    }

    if push_x != 0.0 || push_y != 0.0 {
        for &id in moved {
            if let Some(n) = e.scene.nodes.get_mut(id) {
                n.x += push_x;
                n.y += push_y;
            }
        }
    }
    e.nav.horizon.clearance_hit = best_hit;
}

pub(super) fn preview_scene(e: &mut Editor, name: &str) {
    let target = e
        .scene
        .order
        .iter()
        .copied()
        .find(|&id| e.scene.nodes[id].label() == "Upper wave" || e.scene.nodes[id].label() == "Arch")
        .or_else(|| {
            e.scene
                .order
                .iter()
                .copied()
                .find(|&id| !e.scene.nodes[id].is_frame())
        });
    let Some(id) = target else {
        return;
    };
    e.select_ids(vec![id]);
    match name {
        "light" => {
            e.scene.nodes[id].set_finish(Finish::Alloy);
            e.scene.nodes[id].light_deg = Some(32.0);
            e.nav.horizon.light_handle = true;
        }
        "wheel" => {
            e.scene.nodes[id].set_finish(Finish::Alloy);
            e.scene.nodes[id].light_deg = Some(32.0);
            let origin = e.scene.nodes[id].clone();
            let moments = build_moments(&VecDeque::new(), &origin);
            moments[2].apply_to(&mut e.scene.nodes[id]);
            e.nav.horizon.light_handle = true;
            e.nav.horizon.rehearsal = Rehearsal::Picking {
                target: id,
                origin,
                moments,
                selected: 2,
            };
        }
        "clearance" => {
            if let Some(nuc) = e
                .scene
                .order
                .iter()
                .copied()
                .find(|&i| e.scene.nodes[i].label() == "Nucleus")
            {
                e.select_ids(vec![nuc]);
                e.scene.nodes[nuc].clearance_px = Some(24.0);
            } else {
                e.scene.nodes[id].clearance_px = Some(24.0);
            }
        }
        _ => {}
    }
}

pub(super) fn overlay(mut stage: El, s: &State) -> El {
    let e = &s.editor;
    let z = e.z;
    let [px, py] = e.pan;
    let at = |x: f64, y: f64| [px + x as f32 * z, py + y as f32 * z];

    // 1. Pinned clearance halos (shown for selected layer if pinned, or active drag blocker).
    let mut shown_clearance: Vec<(Id, f64, bool)> = Vec::new();
    if let Some(id) = e.sel
        && let Some(n) = e.scene.nodes.get(id)
        && let Some(gap) = n.clearance_px.filter(|&g| g > 0.0)
    {
        shown_clearance.push((id, gap, false));
    }
    if let Some(hit) = &e.nav.horizon.clearance_hit
        && !shown_clearance.iter().any(|(id, _, _)| *id == hit.blocker)
    {
        shown_clearance.push((hit.blocker, hit.required_px, true));
    }
    for (id, gap, active_hit) in shown_clearance {
        if let Some(n) = e.scene.nodes.get(id) {
            let r = n.bounds();
            let [x0, y0] = at(r.x0 - gap, r.y0 - gap);
            let [x1, y1] = at(r.x1 + gap, r.y1 + gap);
            let w = (x1 - x0).max(2.0);
            let h = (y1 - y0).max(2.0);
            let edge_col = if active_hit { 0xff5934 } else { 0x69a7ff };
            stage = stage
                .child(
                    el().key(format!("clearance-halo-{id:?}"))
                        .absolute(x0, y0)
                        .size(w, h)
                        .radius(8.)
                        .fill(c(edge_col).alpha(if active_hit { 0.12 } else { 0.06 }))
                        .border(1.5, c(edge_col).alpha(0.8)),
                )
                .child(
                    mono(format!("{gap:.0} px clear"), 11., INK)
                        .key(format!("clearance-badge-{id:?}"))
                        .absolute(x0 + 6., (y0 - 22.).max(6.))
                        .px(7.)
                        .py(3.)
                        .radius(5.)
                        .fill(c(if active_hit { 0x3b1f19 } else { 0x182230 }))
                        .border(1., c(edge_col)),
                );
        }
    }

    // 2. On-canvas interactive light-angle handle (`L`).
    if e.nav.horizon.light_handle
        && let Some(id) = single_artwork(e)
    {
        let n = &e.scene.nodes[id];
        let r = n.bounds();
        let center = r.center();
        let [cx, cy] = at(center.x, center.y);
        let deg = n.light_deg.unwrap_or(0.0).rem_euclid(360.0);
        let rad = deg.to_radians() as f32;
        let radius = ((r.width().max(r.height()) as f32 * z * 0.52) + 26.).clamp(48., 160.);
        let hx = cx + radius * rad.cos();
        let hy = cy + radius * rad.sin();
        let vw = e.viewport[0].max(320.);
        let vh = e.viewport[1].max(240.);

        // Light dial ring + ray indicator drawn with Rune Shape.
        stage = stage.child(
            rune::canvas(
                Shape::new()
                    .stroke_path(
                        &rune::Path::from_svg(&format!(
                            "M {} {} A {} {} 0 1 0 {} {} A {} {} 0 1 0 {} {}",
                            cx - radius,
                            cy,
                            radius,
                            radius,
                            cx + radius,
                            cy,
                            radius,
                            radius,
                            cx - radius,
                            cy
                        )),
                        1.0,
                        LineCap::Round,
                        c(0xffb18f).alpha(0.45),
                    )
                    .stroke_path(
                        &rune::Path::from_svg(&format!("M {cx} {cy} L {hx} {hy}")),
                        1.75,
                        LineCap::Round,
                        c(0xff5934),
                    ),
            )
            .absolute(0., 0.)
            .size(vw, vh),
        );

        // Draggable knob at (hx, hy).
        let center_doc = Point::new(center.x, center.y);
        stage = stage.child(
            el().key("light-handle")
                .role("slider")
                .label(format!("Light angle {deg:.0} degrees"))
                .focusable(true)
                .absolute(hx - 11., hy - 11.)
                .size(22., 22.)
                .radius(11.)
                .fill(c(0xff5934))
                .border(2., c(INK))
                .shadow(2., 8., Color::BLACK.alpha(0.45))
                .hit()
                .on_drag(move |s: &mut State, d: &mut Drag, tx| {
                    tx.instant();
                    let e = &mut s.editor;
                    if !e.scene.nodes.contains_key(id) {
                        return;
                    }
                    match d.phase {
                        Phase::Down => {
                            e.nav.horizon.light_drag = Some(e.scene.clone());
                        }
                        Phase::Move | Phase::Up => {
                            let [wx, wy] = e.point(d.x, d.y);
                            let angle = (wy - center_doc.y)
                                .atan2(wx - center_doc.x)
                                .to_degrees()
                                .rem_euclid(360.0);
                            let snapped = if tx.mods().shift {
                                (angle / 10.0).round() * 10.0
                            } else {
                                angle.round()
                            }
                            .rem_euclid(360.0);
                            e.scene.nodes[id].light_deg = Some(snapped);
                            if let Rehearsal::Recording {
                                target,
                                samples,
                                last_t,
                                ..
                            } = &mut e.nav.horizon.rehearsal
                                && *target == id
                            {
                                *last_t += 0.04;
                                push_sample(samples, Moment::from_node(&e.scene.nodes[id], *last_t));
                            }
                            s.status = format!("Light · {snapped:.0}° · {}", e.scene.nodes[id].finish.name());
                            if d.phase == Phase::Up
                                && let Some(old) = e.nav.horizon.light_drag.take()
                            {
                                if d.cancelled() {
                                    e.scene = old;
                                } else if !matches!(e.nav.horizon.rehearsal, Rehearsal::Recording { .. }) {
                                    let cand = std::mem::replace(&mut e.scene, old);
                                    if let Err(err) = e.commit_scene(cand) {
                                        report(s, Err(err));
                                    }
                                }
                            }
                        }
                    }
                }),
        );

        // Live readout pill above the light handle.
        let pill_x = (cx - 110.).clamp(12., (vw - 236.).max(12.));
        let pill_y = (cy - radius - 38.).clamp(10., (vh - 140.).max(10.));
        stage = stage.child(
            row()
                .key("light-readout")
                .absolute(pill_x, pill_y)
                .h(28.)
                .px(10.)
                .gap(8.)
                .center_y()
                .radius(7.)
                .fill(c(0x161a20))
                .border(1., c(0x3a4350))
                .child(el().size(7., 7.).radius(4.).fill(c(0xff5934)))
                .child(mono(format!("{deg:.0}° · {}", n.finish.name()), 11.5, INK))
                .child(label("1 Alloy · 2 Prism · 3 Flare", 11., 450., DIM)),
        );
    }

    // 3. Local Rehearsal banner or History Wheel (`M`).
    let vw = e.viewport[0].max(320.);
    let vh = e.viewport[1].max(240.);
    match &e.nav.horizon.rehearsal {
        Rehearsal::Off => {}
        Rehearsal::Recording { samples, .. } => {
            stage = stage.child(
                row()
                    .key("rehearsal-banner")
                    .absolute(((vw - 380.) * 0.5).max(12.), 14.)
                    .h(34.)
                    .px(12.)
                    .gap(10.)
                    .center_y()
                    .radius(9.)
                    .fill(c(0x1d181a))
                    .border(1., c(0xff5934))
                    .child(el().size(8., 8.).radius(4.).fill(c(0xff5934)))
                    .child(label(
                        format!("Rehearsing ({} samples) · Press M to pick", samples.len()),
                        12.5,
                        560.,
                        INK,
                    ))
                    .child(
                        button("rehearsal-stop", "Pick", Kind::Primary, true, |s| {
                            // Transition to picking without needing Tx wake
                            if let Rehearsal::Recording {
                                target,
                                origin,
                                samples,
                                ..
                            } = std::mem::take(&mut s.editor.nav.horizon.rehearsal)
                            {
                                if s.editor.scene.nodes.contains_key(target) {
                                    let moments = build_moments(&samples, &s.editor.scene.nodes[target]);
                                    let selected = moments.len().saturating_sub(1);
                                    if let Some(m) = moments.get(selected) {
                                        m.apply_to(&mut s.editor.scene.nodes[target]);
                                    }
                                    s.editor.nav.horizon.rehearsal = Rehearsal::Picking {
                                        target,
                                        origin,
                                        moments,
                                        selected,
                                    };
                                }
                            }
                        })
                        .h(24.)
                        .px(9.),
                    ),
            );
        }
        Rehearsal::Picking {
            moments, selected, ..
        } => {
            let panel_w = (vw - 24.).min(620.);
            let x = ((vw - panel_w) * 0.5).max(12.);
            let y = (vh - 172.).max(16.);
            let mut strip = row().gap(6.).w_full();
            for (i, m) in moments.iter().enumerate() {
                let active = i == *selected;
                strip = strip.child(
                    col()
                        .key(format!("wheel-moment-{i}"))
                        .role("button")
                        .label(format!("Moment {} · {:.0}° {}", i + 1, m.light_deg, m.finish.name()))
                        .focusable(true)
                        .grow(1.)
                        .flex_basis(0.)
                        .min_w(0.)
                        .h(44.)
                        .px(6.)
                        .center()
                        .gap(2.)
                        .radius(7.)
                        .fill(c(if active { 0x2c415f } else { 0x1b2028 }))
                        .border(1., c(if active { 0xff5934 } else { 0x2f3641 }))
                        .hover(c(HOVER))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            pick_moment(s, i);
                            tx.instant();
                        })
                        .child(mono(format!("{:.0}°", m.light_deg), 12., if active { INK } else { 0xc5cdd8 }))
                        .child(label(m.finish.name(), 10.5, 480., DIM).truncate()),
                );
            }
            stage = stage.child(
                col()
                    .key("history-wheel")
                    .role("dialog")
                    .label("Rehearsal moments")
                    .absolute(x, y)
                    .w(panel_w)
                    .px(12.)
                    .py(10.)
                    .gap(8.)
                    .radius(12.)
                    .fill(c(0x161a20))
                    .border(1., c(0x363f4c))
                    .shadow(6., 20., Color::BLACK.alpha(0.5))
                    .child(
                        row()
                            .center_y()
                            .gap(8.)
                            .child(label("Rehearsal moments · last 6.5 s", 12.5, 600., INK))
                            .child(spacer())
                            .child(
                                button("wheel-cancel", "Cancel", Kind::Plain, true, |s| {
                                    cancel_rehearsal(s);
                                })
                                .h(26.)
                                .px(10.),
                            )
                            .child(
                                button("wheel-apply", "Use angle", Kind::Primary, true, commit_moment)
                                    .h(26.)
                                    .px(11.),
                            ),
                    )
                    .child(strip),
            );
        }
    }

    stage
}

pub(super) fn inspector_light(e: &Editor, n: &Node) -> El {
    let deg = n.light_deg.unwrap_or(0.0).rem_euclid(360.0);
    col()
        .gap(4.)
        .child(
            row()
                .center_y()
                .gap(4.)
                .child(label("Light", 12., 520., DIM))
                .child(mono(format!("{deg:.0}°"), 12., INK).grow(1.))
                .child(
                    button(
                        "light-handle-toggle",
                        if e.nav.horizon.light_handle { "Hide · ⌥L" } else { "Handle · ⌥L" },
                        if e.nav.horizon.light_handle {
                            Kind::Selected
                        } else {
                            Kind::Plain
                        },
                        true,
                        toggle_light,
                    )
                    .h(25.)
                    .px(8.),
                ),
        )
        .child(
            row()
                .gap(4.)
                .child(button("light-m10", "−10°", Kind::Plain, true, |s| nudge_light(s, -10.0)).grow(1.).h(26.).px(4.))
                .child(button("light-m1", "−1°", Kind::Plain, true, |s| nudge_light(s, -1.0)).grow(1.).h(26.).px(4.))
                .child(button("light-p1", "+1°", Kind::Plain, true, |s| nudge_light(s, 1.0)).grow(1.).h(26.).px(4.))
                .child(button("light-p10", "+10°", Kind::Plain, true, |s| nudge_light(s, 10.0)).grow(1.).h(26.).px(4.)),
        )
}

pub(super) fn inspector_clearance(n: &Node) -> El {
    let current = n.clearance_px.unwrap_or(0.0);
    let mut line = row().gap(4.);
    for (title, val) in [("Off", None), ("12", Some(12.0)), ("24", Some(24.0)), ("36", Some(36.0))] {
        let active = match val {
            None => current <= 0.0,
            Some(v) => (current - v).abs() < 0.5,
        };
        line = line.child(
            button(
                format!("clearance-{title}"),
                title,
                if active { Kind::Selected } else { Kind::Plain },
                true,
                move |s| s.editor.edit(|node| node.clearance_px = val),
            )
            .grow(1.)
            .flex_basis(0.)
            .h(26.)
            .px(4.),
        );
    }
    col()
        .gap(4.)
        .child(
            row()
                .center_y()
                .child(label("Clearance", 12., 520., DIM))
                .child(spacer())
                .child(mono(
                    if current > 0.0 {
                        format!("{current:.0} px")
                    } else {
                        "Off".into()
                    },
                    11.5,
                    DIM,
                )),
        )
        .child(line)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Mods};

    fn send_key(rt: &mut rune::Runtime<State>, key: Key, mods: Mods) {
        rt.key(KeyEvent { key, mods });
        rt.frame(0.016);
    }

    #[test]
    fn light_handle_nudge_audition_and_rehearsal_wheel_commit_cleanly() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        let wave_id = s
            .editor
            .scene
            .order
            .iter()
            .copied()
            .find(|&id| s.editor.scene.nodes[id].label() == "Upper wave")
            .unwrap();
        s.editor.select_ids(vec![wave_id]);

        let mut app = crate::native_app(s).into_saved_state_runtime((1100., 720.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        rt.frame(0.02);

        // Press Alt+L -> activates light handle and Alloy finish.
        send_key(rt, Key::Text("l".into()), Mods::ALT);
        assert!(rt.state.editor.nav.horizon.light_handle);
        assert!(rt.find("light-handle").is_some());
        assert_eq!(rt.state.editor.scene.nodes[wave_id].finish, Finish::Alloy);
        let deg0 = rt.state.editor.scene.nodes[wave_id].light_deg.unwrap_or(0.0);

        // Shift+Right rotates by +10 deg, 2 auditions Prism.
        send_key(rt, Key::Right, Mods::SHIFT);
        assert!((rt.state.editor.scene.nodes[wave_id].light_deg.unwrap() - (deg0 + 10.0).rem_euclid(360.0)).abs() < 0.01);
        send_key(rt, Key::Text("2".into()), Mods::NONE);
        assert_eq!(rt.state.editor.scene.nodes[wave_id].finish, Finish::Prism);

        // Press M to start rehearsal, advance poll frames, press M again to open wheel, pick & Enter.
        send_key(rt, Key::Text("m".into()), Mods::NONE);
        assert!(rt.state.editor.nav.horizon.recording());
        rt.frame(0.1);
        rt.frame(0.2);
        send_key(rt, Key::Text("m".into()), Mods::NONE);
        assert!(rt.state.editor.nav.horizon.picking());
        assert!(rt.find("history-wheel").is_some());
        send_key(rt, Key::Left, Mods::NONE);
        send_key(rt, Key::Enter, Mods::NONE);
        assert!(!rt.state.editor.nav.horizon.picking());

        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pinned_clearance_physically_clamps_drag_and_triggers_lint() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let frame = scene.add(Node::new("Frame", 0., 0.));
        let mut a = Node::new("Circle", 100., 100.);
        a.name = "Nucleus".into();
        a.parent = Some(frame);
        a.clearance_px = Some(24.0);
        let a_id = scene.add(a);

        let mut b = Node::new("Square", 260., 100.);
        b.name = "Satellite".into();
        b.parent = Some(frame);
        let b_id = scene.add(b);

        // Initial gap is 40 px (>= 24 px) -> lint passes.
        assert!(crate::lint::check(&scene, &pack).ok);

        // Dragging b into a's 24 px clearance halo gets clamped flush to >= 24 px.
        let mut e = Editor {
            scene,
            sel: Some(b_id),
            z: 1.0,
            ..Default::default()
        };
        e.scene.nodes[b_id].x = 230.0; // only 10 px from a.x1 (220) -> violates 24 px
        let violations = crate::lint::check(&e.scene, &pack);
        assert!(violations.findings.iter().any(|f| f.code == "clearance_violation"));

        clamp_drag(&mut e, &[b_id]);
        assert!(e.nav.horizon.clearance_hit.is_some());
        let ba = e.scene.nodes[a_id].bounds();
        let bb = e.scene.nodes[b_id].bounds();
        assert!(bb.x0 >= ba.x1 + 23.9, "expected clamp >= {}, got {}", ba.x1 + 24.0, bb.x0);
        assert!(crate::lint::check(&e.scene, &pack).ok);
    }
}
