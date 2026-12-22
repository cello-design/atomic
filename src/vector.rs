//! Pure-Rust Vector Craft engine:
//! - Direct Bezier node/handle editing (smooth/corner toggle, de Casteljau insert, delete, mirrored handles)
//! - Exact planar-arrangement 2D Boolean path ops (`Union`, `Subtract`, `Intersect`, `Exclude`)
//! - Outline Stroke (`kurbo::stroke`) and Convert Text to Path (`crate::lettering`)

use crate::pack::StylePack;
use crate::scene::Node;
use kurbo::{
    Affine, BezPath, Cap, CubicBez, Join, Line, ParamCurve, ParamCurveNearest, PathEl, PathSeg,
    Point, QuadBez, Shape, Stroke, StrokeOpts, Vec2,
};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BooleanOp {
    Union,
    Subtract,
    Intersect,
    Exclude,
}

impl BooleanOp {
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "union" | "add" | "combine" => Some(Self::Union),
            "subtract" | "sub" | "diff" | "difference" | "minus" => Some(Self::Subtract),
            "intersect" | "and" => Some(Self::Intersect),
            "exclude" | "xor" => Some(Self::Exclude),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Union => "Union",
            Self::Subtract => "Subtract",
            Self::Intersect => "Intersect",
            Self::Exclude => "Exclude",
        }
    }
}

// -----------------------------------------------------------------------------
// 1. Direct Bezier Anchor & Handle Editing
// -----------------------------------------------------------------------------

fn subpath_bounds(els: &[PathEl], idx: usize) -> Option<(usize, usize, bool)> {
    if idx >= els.len() {
        return None;
    }
    let mut start = idx;
    while start > 0 && !matches!(els[start], PathEl::MoveTo(_)) {
        start -= 1;
    }
    if !matches!(els[start], PathEl::MoveTo(_)) {
        return None;
    }
    let mut end = start + 1;
    let mut closed = false;
    while end < els.len() {
        match els[end] {
            PathEl::MoveTo(_) => break,
            PathEl::ClosePath => {
                closed = true;
                end += 1;
                break;
            }
            _ => end += 1,
        }
    }
    Some((start, end, closed))
}

fn endpoint_of(el: PathEl) -> Option<Point> {
    match el {
        PathEl::MoveTo(p)
        | PathEl::LineTo(p)
        | PathEl::QuadTo(_, p)
        | PathEl::CurveTo(_, _, p) => Some(p),
        PathEl::ClosePath => None,
    }
}

/// Inserts a new vertex on the closest segment within `max_dist` (exact de Casteljau split).
/// Returns the element index of the newly inserted anchor.
pub fn insert_point_on_path(path: &mut BezPath, pt: Point, max_dist: f64) -> Option<usize> {
    let els = path.elements();
    let mut cur = Point::ZERO;
    let mut sub_start = Point::ZERO;
    let mut best: Option<(usize, f64, f64, PathSeg)> = None;

    for (i, &el) in els.iter().enumerate() {
        let seg_opt = match el {
            PathEl::MoveTo(p) => {
                cur = p;
                sub_start = p;
                None
            }
            PathEl::LineTo(p) => {
                let s = PathSeg::Line(Line::new(cur, p));
                cur = p;
                Some(s)
            }
            PathEl::QuadTo(a, p) => {
                let s = PathSeg::Quad(QuadBez::new(cur, a, p));
                cur = p;
                Some(s)
            }
            PathEl::CurveTo(a, b, p) => {
                let s = PathSeg::Cubic(CubicBez::new(cur, a, b, p));
                cur = p;
                Some(s)
            }
            PathEl::ClosePath => {
                if cur.distance(sub_start) > 1e-4 {
                    let s = PathSeg::Line(Line::new(cur, sub_start));
                    cur = sub_start;
                    Some(s)
                } else {
                    None
                }
            }
        };
        if let Some(seg) = seg_opt {
            let nearest = seg.nearest(pt, 0.25);
            let dist = nearest.distance_sq.sqrt();
            if dist <= max_dist && nearest.t > 0.03 && nearest.t < 0.97 {
                if best.is_none_or(|(_, bd, _, _)| dist < bd) {
                    best = Some((i, dist, nearest.t, seg));
                }
            }
        }
    }

    let (idx, _, t, seg) = best?;
    let (el1, el2) = match seg {
        PathSeg::Line(l) => {
            let mid = l.eval(t);
            (PathEl::LineTo(mid), PathEl::LineTo(l.p1))
        }
        PathSeg::Quad(q) => {
            let a = q.subsegment(0.0..t);
            let b = q.subsegment(t..1.0);
            (PathEl::QuadTo(a.p1, a.p2), PathEl::QuadTo(b.p1, b.p2))
        }
        PathSeg::Cubic(c) => {
            let a = c.subsegment(0.0..t);
            let b = c.subsegment(t..1.0);
            (
                PathEl::CurveTo(a.p1, a.p2, a.p3),
                PathEl::CurveTo(b.p1, b.p2, b.p3),
            )
        }
    };

    let mut out = els.to_vec();
    if matches!(out[idx], PathEl::ClosePath) {
        out.insert(idx, el1);
        out.insert(idx + 1, el2);
    } else {
        out[idx] = el1;
        out.insert(idx + 1, el2);
    }
    *path = BezPath::from_vec(out);
    Some(idx)
}

/// Toggles an anchor between Smooth (balanced cubic handles) and Sharp Corner.
pub fn toggle_smooth_anchor(path: &mut BezPath, anchor_idx: usize) -> bool {
    let mut out = path.elements().to_vec();
    let Some((start, end, closed)) = subpath_bounds(&out, anchor_idx) else {
        return false;
    };
    let last_draw = if closed { end - 2 } else { end - 1 };
    if last_draw <= start {
        return false;
    }

    // Identify seam pair if closed and last_draw lands on MoveTo.
    let seam_pair = closed
        && endpoint_of(out[start])
            .zip(endpoint_of(out[last_draw]))
            .is_some_and(|(a, b)| a.distance(b) < 1e-4);

    let is_seam = seam_pair && (anchor_idx == start || anchor_idx == last_draw);
    let in_idx = if is_seam {
        Some(last_draw)
    } else if anchor_idx > start {
        Some(anchor_idx)
    } else if closed {
        Some(last_draw)
    } else {
        None
    };
    let out_idx = if is_seam {
        (start + 1 <= last_draw).then_some(start + 1)
    } else if anchor_idx < last_draw {
        Some(anchor_idx + 1)
    } else if closed && !seam_pair {
        // Explicit closing segment would need materialization; handle below.
        None
    } else {
        None
    };

    let Some(anchor_pt) = endpoint_of(out[anchor_idx]) else {
        return false;
    };

    // Determine whether this vertex currently has non-trivial curve handles.
    let has_in_handle = in_idx.is_some_and(|ii| match out[ii] {
        PathEl::CurveTo(_, b, p) => b.distance(p) > 0.75,
        PathEl::QuadTo(a, p) => a.distance(p) > 0.75,
        _ => false,
    });
    let has_out_handle = out_idx.is_some_and(|oi| match out[oi] {
        PathEl::CurveTo(a, _, _) => a.distance(anchor_pt) > 0.75,
        PathEl::QuadTo(a, _) => a.distance(anchor_pt) > 0.75,
        _ => false,
    });

    if has_in_handle || has_out_handle {
        // Convert to sharp corner: retract adjacent handles cleanly.
        if let Some(ii) = in_idx {
            out[ii] = match out[ii] {
                PathEl::CurveTo(a, _, p) => {
                    let prev_pt = endpoint_of(out[ii.saturating_sub(1)]).unwrap_or(anchor_pt);
                    if a.distance(prev_pt) <= 0.75 {
                        PathEl::LineTo(p)
                    } else {
                        PathEl::CurveTo(a, p, p)
                    }
                }
                PathEl::QuadTo(_, p) => PathEl::LineTo(p),
                other => other,
            };
        }
        if let Some(oi) = out_idx {
            out[oi] = match out[oi] {
                PathEl::CurveTo(_, b, p) => {
                    if b.distance(p) <= 0.75 {
                        PathEl::LineTo(p)
                    } else {
                        PathEl::CurveTo(anchor_pt, b, p)
                    }
                }
                PathEl::QuadTo(_, p) => PathEl::LineTo(p),
                other => other,
            };
        }
    } else {
        // Convert corner to smooth cubic using Catmull-Rom tangent from neighbors.
        let prev_pt = in_idx
            .and_then(|ii| {
                let pi = if ii > start { ii - 1 } else { last_draw };
                endpoint_of(out[pi])
            })
            .unwrap_or(anchor_pt);
        let next_pt = out_idx
            .and_then(|oi| endpoint_of(out[oi]))
            .unwrap_or(anchor_pt);
        let tangent = (next_pt - prev_pt) * 0.22;
        if tangent.hypot() < 1e-4 {
            return false;
        }
        let h_in = anchor_pt - tangent;
        let h_out = anchor_pt + tangent;
        if let Some(ii) = in_idx {
            let p0 = endpoint_of(out[ii.saturating_sub(1)]).unwrap_or(prev_pt);
            out[ii] = match out[ii] {
                PathEl::LineTo(p) => PathEl::CurveTo(p0.lerp(p, 0.33), h_in, p),
                PathEl::QuadTo(a, p) => PathEl::CurveTo(p0.lerp(a, 2.0 / 3.0), h_in, p),
                PathEl::CurveTo(a, _, p) => PathEl::CurveTo(a, h_in, p),
                other => other,
            };
        }
        if let Some(oi) = out_idx {
            out[oi] = match out[oi] {
                PathEl::LineTo(p) => PathEl::CurveTo(h_out, anchor_pt.lerp(p, 0.67), p),
                PathEl::QuadTo(a, p) => PathEl::CurveTo(h_out, p.lerp(a, 2.0 / 3.0), p),
                PathEl::CurveTo(_, b, p) => PathEl::CurveTo(h_out, b, p),
                other => other,
            };
        }
    }

    *path = BezPath::from_vec(out);
    true
}

/// Deletes an anchor vertex from its subpath cleanly while keeping valid geometry.
pub fn delete_anchor(path: &mut BezPath, anchor_idx: usize) -> bool {
    let mut out = path.elements().to_vec();
    let Some((start, end, closed)) = subpath_bounds(&out, anchor_idx) else {
        return false;
    };
    let last_draw = if closed { end - 2 } else { end - 1 };
    let draw_count = last_draw.saturating_sub(start);
    let min_segments = if closed { 3 } else { 2 };
    if draw_count < min_segments {
        return false;
    }

    let seam_pair = closed
        && endpoint_of(out[start])
            .zip(endpoint_of(out[last_draw]))
            .is_some_and(|(a, b)| a.distance(b) < 1e-4);

    if anchor_idx == start || (seam_pair && anchor_idx == last_draw) {
        // Promote start+1 to new MoveTo and update seam if closed.
        let Some(new_start) = endpoint_of(out[start + 1]) else {
            return false;
        };
        if seam_pair {
            out.remove(last_draw);
        }
        out.remove(start + 1);
        out[start] = PathEl::MoveTo(new_start);
    } else if anchor_idx <= last_draw {
        out.remove(anchor_idx);
    } else {
        return false;
    }

    *path = BezPath::from_vec(out);
    true
}

/// Moves a Bezier tangent handle, mirroring the paired handle across smooth anchors unless
/// `break_mirror` is true (e.g. holding `Alt`).
pub fn move_handle_with_symmetry(
    path: &mut BezPath,
    idx: usize,
    control: u8,
    delta: Vec2,
    break_mirror: bool,
) {
    let els = path.elements_mut();
    if idx >= els.len() || control == 0 {
        return;
    }
    let Some((start, end, closed)) = subpath_bounds(els, idx) else {
        return;
    };
    let last_draw = if closed { end - 2 } else { end - 1 };
    let seam_pair = closed
        && endpoint_of(els[start])
            .zip(endpoint_of(els[last_draw]))
            .is_some_and(|(a, b)| a.distance(b) < 1e-4);

    // Find the anchor & paired handle BEFORE applying delta so we know if the joint was smooth.
    let (anchor, old_h, pair): (Point, Point, Option<(usize, u8)>) = match (els[idx], control) {
        (PathEl::CurveTo(a, _, _), 1) => {
            let prev_idx = idx.saturating_sub(1);
            let anchor = endpoint_of(els[prev_idx]).unwrap_or(Point::ZERO);
            let pair = if prev_idx == start {
                if seam_pair {
                    Some((last_draw, 2))
                } else {
                    None
                }
            } else {
                Some((prev_idx, 2))
            };
            (anchor, a, pair)
        }
        (PathEl::CurveTo(_, b, p), 2) => {
            let pair = if idx == last_draw {
                if seam_pair && start + 1 <= last_draw {
                    Some((start + 1, 1))
                } else {
                    None
                }
            } else if idx + 1 <= last_draw {
                Some((idx + 1, 1))
            } else {
                None
            };
            (p, b, pair)
        }
        (PathEl::QuadTo(_a, _), 1) => {
            if let PathEl::QuadTo(h, _) = &mut els[idx] {
                *h += delta;
            }
            return;
        }
        _ => return,
    };

    let new_h = old_h + delta;
    match (&mut els[idx], control) {
        (PathEl::CurveTo(a, _, _), 1) => *a = new_h,
        (PathEl::CurveTo(_, b, _), 2) => *b = new_h,
        _ => {}
    }

    if break_mirror {
        return;
    }

    if let Some((pi, pc)) = pair {
        let opp = match (els.get(pi).copied(), pc) {
            (Some(PathEl::CurveTo(a, _, _)), 1) => Some(a),
            (Some(PathEl::CurveTo(_, b, _)), 2) => Some(b),
            _ => None,
        };
        if let Some(opp_pt) = opp {
            let v1 = old_h - anchor;
            let v2 = opp_pt - anchor;
            let l1 = v1.hypot();
            let l2 = v2.hypot();
            let new_v1 = new_h - anchor;
            let new_l1 = new_v1.hypot();
            if l1 > 0.5 && l2 > 0.5 && new_l1 > 0.5 {
                let cos_ang = v1.dot(v2) / (l1 * l2);
                // Smooth collinear joint: keep paired handle opposite while preserving its length.
                if cos_ang < -0.95 {
                    let mirrored = anchor - (new_v1 / new_l1) * l2;
                    match (&mut els[pi], pc) {
                        (PathEl::CurveTo(a, _, _), 1) => *a = mirrored,
                        (PathEl::CurveTo(_, b, _), 2) => *b = mirrored,
                        _ => {}
                    }
                }
            }
        }
    }
}

// -----------------------------------------------------------------------------
// 2. Planar-Arrangement 2D Boolean Path Ops (Union / Subtract / Intersect / Exclude)
// -----------------------------------------------------------------------------

const SNAP_SCALE: f64 = 10_000.0;
const EPS: f64 = 1e-6;

type Ring = Vec<Point>;

fn flatten_to_rings(path: &BezPath, tol: f64) -> Vec<Ring> {
    let mut rings: Vec<Ring> = Vec::new();
    let mut cur: Ring = Vec::new();
    let push_pt = |ring: &mut Ring, p: Point| {
        if ring.last().is_none_or(|prev| prev.distance(p) > 1e-4) {
            ring.push(p);
        }
    };
    kurbo::flatten(path.iter(), tol, |el| match el {
        PathEl::MoveTo(p) => {
            if cur.len() >= 3 {
                if cur.first().zip(cur.last()).is_some_and(|(a, b)| a.distance(*b) < 1e-4) {
                    cur.pop();
                }
                if cur.len() >= 3 {
                    rings.push(std::mem::take(&mut cur));
                }
            }
            cur.clear();
            cur.push(p);
        }
        PathEl::LineTo(p) => push_pt(&mut cur, p),
        PathEl::ClosePath => {
            if cur.first().zip(cur.last()).is_some_and(|(a, b)| a.distance(*b) < 1e-4) {
                cur.pop();
            }
            if cur.len() >= 3 {
                rings.push(std::mem::take(&mut cur));
            }
            cur.clear();
        }
        _ => {}
    });
    if cur.first().zip(cur.last()).is_some_and(|(a, b)| a.distance(*b) < 1e-4) {
        cur.pop();
    }
    if cur.len() >= 3 {
        rings.push(cur);
    }
    rings
}

fn signed_area(ring: &[Point]) -> f64 {
    let n = ring.len();
    if n < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    for i in 0..n {
        let a = ring[i];
        let b = ring[(i + 1) % n];
        sum += a.x * b.y - b.x * a.y;
    }
    sum * 0.5
}

fn point_in_rings_nonzero(pt: Point, rings: &[Ring]) -> bool {
    let mut winding = 0i32;
    for ring in rings {
        let n = ring.len();
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            if a.y <= pt.y {
                if b.y > pt.y && cross2(b - a, pt - a) > 0.0 {
                    winding += 1;
                }
            } else if b.y <= pt.y && cross2(b - a, pt - a) < 0.0 {
                winding -= 1;
            }
        }
    }
    winding != 0
}

fn cross2(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}

fn rings_to_edges(rings: &[Ring]) -> Vec<(Point, Point)> {
    let mut edges = Vec::new();
    for ring in rings {
        let n = ring.len();
        for i in 0..n {
            let a = ring[i];
            let b = ring[(i + 1) % n];
            if a.distance(b) > 1e-5 {
                edges.push((a, b));
            }
        }
    }
    edges
}

/// Ensures outer rings are CCW (positive area) and hole rings are CW (negative area)
/// based on containment parity, so nonzero winding matches SVG visual fill cleanly.
fn normalize_ring_orientations(rings: &mut [Ring]) {
    let copy: Vec<Ring> = rings.to_vec();
    for i in 0..rings.len() {
        let Some(&sample) = rings[i].first() else {
            continue;
        };
        let mut depth = 0usize;
        for (j, other) in copy.iter().enumerate() {
            if i == j {
                continue;
            }
            if point_in_rings_nonzero(sample, std::slice::from_ref(other)) {
                depth += 1;
            }
        }
        let area = signed_area(&rings[i]);
        let want_positive = depth % 2 == 0;
        if (want_positive && area < 0.0) || (!want_positive && area > 0.0) {
            rings[i].reverse();
        }
    }
}

fn seg_intersect_params(a0: Point, a1: Point, b0: Point, b1: Point, ts_a: &mut Vec<f64>, ts_b: &mut Vec<f64>) {
    let r = a1 - a0;
    let s = b1 - b0;
    let rxs = cross2(r, s);
    let q_p = b0 - a0;
    let qpxr = cross2(q_p, r);

    if rxs.abs() < 1e-10 {
        if qpxr.abs() < 1e-7 {
            // Collinear overlap: project endpoints onto each other.
            let r2 = r.dot(r);
            let s2 = s.dot(s);
            if r2 > 1e-10 {
                let t0 = (b0 - a0).dot(r) / r2;
                let t1 = (b1 - a0).dot(r) / r2;
                if t0 > EPS && t0 < 1.0 - EPS {
                    ts_a.push(t0);
                }
                if t1 > EPS && t1 < 1.0 - EPS {
                    ts_a.push(t1);
                }
            }
            if s2 > 1e-10 {
                let u0 = (a0 - b0).dot(s) / s2;
                let u1 = (a1 - b0).dot(s) / s2;
                if u0 > EPS && u0 < 1.0 - EPS {
                    ts_b.push(u0);
                }
                if u1 > EPS && u1 < 1.0 - EPS {
                    ts_b.push(u1);
                }
            }
        }
        return;
    }

    let t = cross2(q_p, s) / rxs;
    let u = qpxr / rxs;
    if (-EPS..=1.0 + EPS).contains(&t) && (-EPS..=1.0 + EPS).contains(&u) {
        if t > EPS && t < 1.0 - EPS {
            ts_a.push(t.clamp(0.0, 1.0));
        }
        if u > EPS && u < 1.0 - EPS {
            ts_b.push(u.clamp(0.0, 1.0));
        }
    }
}

fn split_edges(edges: &[(Point, Point)], splits: &[Vec<f64>]) -> Vec<(Point, Point)> {
    let mut out = Vec::with_capacity(edges.len());
    for (&(a, b), ts) in edges.iter().zip(splits.iter()) {
        if ts.is_empty() {
            out.push((a, b));
            continue;
        }
        let mut sorted = ts.clone();
        sorted.sort_by(|x, y| x.total_cmp(y));
        let mut prev_t = 0.0;
        let mut prev_p = a;
        for t in sorted {
            if t - prev_t > 1e-5 && t < 1.0 - 1e-5 {
                let p = a.lerp(b, t);
                if prev_p.distance(p) > 1e-5 {
                    out.push((prev_p, p));
                    prev_p = p;
                    prev_t = t;
                }
            }
        }
        if prev_p.distance(b) > 1e-5 {
            out.push((prev_p, b));
        }
    }
    out
}

fn quant(p: Point) -> (i64, i64) {
    ((p.x * SNAP_SCALE).round() as i64, (p.y * SNAP_SCALE).round() as i64)
}

fn find_coincident_dir(edge: (Point, Point), others: &[(Point, Point)]) -> Option<i8> {
    let (a0, a1) = edge;
    let mid = a0.lerp(a1, 0.5);
    let d = a1 - a0;
    let len = d.hypot();
    if len < 1e-6 {
        return None;
    }
    let qa = quant(a0);
    let qb = quant(a1);
    for &(b0, b1) in others {
        let q0 = quant(b0);
        let q1 = quant(b1);
        if qa == q0 && qb == q1 {
            return Some(1);
        }
        if qa == q1 && qb == q0 {
            return Some(-1);
        }
        // Fallback geometric collinearity check for sub-pixel snapped splits.
        let bd = b1 - b0;
        let blen = bd.hypot();
        if blen < 1e-6 {
            continue;
        }
        let dist = cross2(bd, mid - b0).abs() / blen;
        if dist < 1e-3 {
            let proj = (mid - b0).dot(bd) / (blen * blen);
            if proj > 0.01 && proj < 0.99 && (cross2(d, bd).abs() / (len * blen)) < 1e-3 {
                return Some(if d.dot(bd) >= 0.0 { 1 } else { -1 });
            }
        }
    }
    None
}

fn stitch_loops(edges: &[(Point, Point)]) -> Vec<Ring> {
    if edges.is_empty() {
        return Vec::new();
    }
    let mut outgoing: HashMap<(i64, i64), Vec<usize>> = HashMap::new();
    for (i, &(a, _)) in edges.iter().enumerate() {
        outgoing.entry(quant(a)).or_default().push(i);
    }
    let mut used = vec![false; edges.len()];
    let mut rings = Vec::new();

    for start_idx in 0..edges.len() {
        if used[start_idx] {
            continue;
        }
        let mut ring = Vec::new();
        let mut cur_idx = start_idx;
        let start_key = quant(edges[start_idx].0);
        let mut guard = 0usize;

        while guard <= edges.len() {
            guard += 1;
            used[cur_idx] = true;
            let (p0, p1) = edges[cur_idx];
            ring.push(p0);
            let next_key = quant(p1);
            if next_key == start_key {
                break;
            }
            let prev_dir = p1 - p0;
            let prev_ang = prev_dir.y.atan2(prev_dir.x);
            let next_edge = outgoing.get(&next_key).and_then(|cands| {
                cands
                    .iter()
                    .copied()
                    .filter(|&ei| !used[ei])
                    .min_by(|&e1, &e2| {
                        let d1 = edges[e1].1 - edges[e1].0;
                        let d2 = edges[e2].1 - edges[e2].0;
                        let a1 = (d1.y.atan2(d1.x) - prev_ang).rem_euclid(std::f64::consts::TAU);
                        let a2 = (d2.y.atan2(d2.x) - prev_ang).rem_euclid(std::f64::consts::TAU);
                        a1.total_cmp(&a2)
                    })
            });
            match next_edge {
                Some(ni) => cur_idx = ni,
                None => break,
            }
        }

        if ring.len() >= 3 && signed_area(&ring).abs() > 1e-2 {
            rings.push(ring);
        }
    }
    rings
}

fn push_clean_coord(out: &mut String, v: f64) {
    let r = (v * 100_000.0).round() / 100_000.0;
    let r = if r == 0.0 { 0.0 } else { r };
    let start = out.len();
    use std::fmt::Write as _;
    let _ = write!(out, "{r:.5}");
    if out[start..].contains('.') {
        while out.ends_with('0') {
            out.pop();
        }
        if out.ends_with('.') {
            out.pop();
        }
    }
}

/// Serializes a `BezPath` to a compact SVG `d` string with coordinates rounded to 3 decimals.
pub fn bezpath_to_clean_svg(path: &BezPath) -> String {
    let mut out = String::with_capacity(path.elements().len() * 18);
    let push_pt = |buf: &mut String, p: Point| {
        push_clean_coord(buf, p.x);
        buf.push(',');
        push_clean_coord(buf, p.y);
    };
    for (i, el) in path.elements().iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match *el {
            PathEl::MoveTo(p) => {
                out.push('M');
                push_pt(&mut out, p);
            }
            PathEl::LineTo(p) => {
                out.push('L');
                push_pt(&mut out, p);
            }
            PathEl::QuadTo(p1, p2) => {
                out.push('Q');
                push_pt(&mut out, p1);
                out.push(' ');
                push_pt(&mut out, p2);
            }
            PathEl::CurveTo(p1, p2, p3) => {
                out.push('C');
                push_pt(&mut out, p1);
                out.push(' ');
                push_pt(&mut out, p2);
                out.push(' ');
                push_pt(&mut out, p3);
            }
            PathEl::ClosePath => out.push('Z'),
        }
    }
    out
}

fn unit_vec(v: Vec2) -> Vec2 {
    let len = v.hypot();
    if len > 1e-9 { v / len } else { Vec2::ZERO }
}

fn prune_collinear_ring(ring: &[Point], eps: f64) -> Ring {
    if ring.len() <= 3 {
        return ring.to_vec();
    }
    let mut cur: Ring = ring.to_vec();
    let mut changed = true;
    let mut passes = 0usize;
    while changed && cur.len() > 3 && passes < 4 {
        changed = false;
        passes += 1;
        let n = cur.len();
        let mut next = Vec::with_capacity(n);
        for i in 0..n {
            let prev = cur[(i + n - 1) % n];
            let p = cur[i];
            let nxt = cur[(i + 1) % n];
            let seg = nxt - prev;
            let slen = seg.hypot();
            if slen > 1e-9 {
                let dist = cross2(seg, p - prev).abs() / slen;
                let along = (p - prev).dot(nxt - p);
                if dist <= eps && along >= 0.0 {
                    changed = true;
                    continue;
                }
            }
            next.push(p);
        }
        if next.len() >= 3 {
            cur = next;
        } else {
            break;
        }
    }
    cur
}

fn detect_ring_corners(ring: &[Point]) -> Vec<usize> {
    let n = ring.len();
    if n < 3 {
        return Vec::new();
    }
    let mut corners = Vec::new();
    for i in 0..n {
        let prev = ring[(i + n - 1) % n];
        let p = ring[i];
        let nxt = ring[(i + 1) % n];
        let v_in = p - prev;
        let v_out = nxt - p;
        let l_in = v_in.hypot();
        let l_out = v_out.hypot();
        if l_in < 1e-9 || l_out < 1e-9 {
            continue;
        }
        let cos_ang = (v_in.dot(v_out)) / (l_in * l_out);
        let ratio = l_in.max(l_out) / l_in.min(l_out);
        // Sharp corner (>~28 deg) OR straight-edge-to-curve tangent break.
        if cos_ang < 0.88 || (ratio > 3.5 && cos_ang < 0.992) {
            corners.push(i);
        }
    }
    corners
}

fn chord_length_params(pts: &[Point]) -> Vec<f64> {
    let n = pts.len();
    let mut u = vec![0.0; n];
    for i in 1..n {
        u[i] = u[i - 1] + pts[i].distance(pts[i - 1]);
    }
    let total = u[n - 1];
    if total > 1e-9 {
        for v in &mut u {
            *v /= total;
        }
    }
    u[n - 1] = 1.0;
    u
}

fn eval_cubic(c: [Point; 4], t: f64) -> Point {
    let mt = 1.0 - t;
    let b0 = mt * mt * mt;
    let b1 = 3.0 * mt * mt * t;
    let b2 = 3.0 * mt * t * t;
    let b3 = t * t * t;
    Point::new(
        b0 * c[0].x + b1 * c[1].x + b2 * c[2].x + b3 * c[3].x,
        b0 * c[0].y + b1 * c[1].y + b2 * c[2].y + b3 * c[3].y,
    )
}

fn eval_cubic_d1(c: [Point; 4], t: f64) -> Vec2 {
    let mt = 1.0 - t;
    let d0 = (c[1] - c[0]) * (3.0 * mt * mt);
    let d1 = (c[2] - c[1]) * (6.0 * mt * t);
    let d2 = (c[3] - c[2]) * (3.0 * t * t);
    d0 + d1 + d2
}

fn eval_cubic_d2(c: [Point; 4], t: f64) -> Vec2 {
    let mt = 1.0 - t;
    ((c[2] - c[1]) - (c[1] - c[0])) * (6.0 * mt) + ((c[3] - c[2]) - (c[2] - c[1])) * (6.0 * t)
}

fn generate_cubic(pts: &[Point], u: &[f64], t1: Vec2, t2: Vec2) -> [Point; 4] {
    let p0 = pts[0];
    let p3 = pts[pts.len() - 1];
    let mut c00 = 0.0;
    let mut c01 = 0.0;
    let mut c11 = 0.0;
    let mut x0 = 0.0;
    let mut x1 = 0.0;

    for (i, &p) in pts.iter().enumerate() {
        let t = u[i];
        let mt = 1.0 - t;
        let b0 = mt * mt * mt;
        let b1 = 3.0 * mt * mt * t;
        let b2 = 3.0 * mt * t * t;
        let b3 = t * t * t;
        let a1 = t1 * b1;
        let a2 = t2 * b2;
        c00 += a1.dot(a1);
        c01 += a1.dot(a2);
        c11 += a2.dot(a2);
        let base = Point::new(
            (b0 + b1) * p0.x + (b2 + b3) * p3.x,
            (b0 + b1) * p0.y + (b2 + b3) * p3.y,
        );
        let tmp = p - base;
        x0 += a1.dot(tmp);
        x1 += a2.dot(tmp);
    }

    let det = c00 * c11 - c01 * c01;
    let (mut alpha_l, mut alpha_r) = if det.abs() > 1e-12 {
        ((c11 * x0 - c01 * x1) / det, (c00 * x1 - c01 * x0) / det)
    } else {
        (0.0, 0.0)
    };

    let seg_len = p0.distance(p3);
    let min_alpha = 1e-6 * seg_len;
    let max_alpha = seg_len * 1.5;
    if alpha_l < min_alpha || alpha_r < min_alpha || alpha_l > max_alpha || alpha_r > max_alpha {
        let fallback = seg_len / 3.0;
        alpha_l = fallback;
        alpha_r = fallback;
    }
    [p0, p0 + t1 * alpha_l, p3 + t2 * alpha_r, p3]
}

fn max_cubic_error(pts: &[Point], c: [Point; 4], u: &[f64]) -> (f64, usize) {
    let mut max_d = 0.0;
    let mut split = pts.len() / 2;
    for i in 1..pts.len().saturating_sub(1) {
        let d = eval_cubic(c, u[i]).distance(pts[i]);
        if d > max_d {
            max_d = d;
            split = i;
        }
    }
    (max_d, split)
}

fn reparameterize(pts: &[Point], u: &mut [f64], c: [Point; 4]) {
    for i in 1..pts.len().saturating_sub(1) {
        let t = u[i];
        let q = eval_cubic(c, t) - pts[i];
        let q1 = eval_cubic_d1(c, t);
        let q2 = eval_cubic_d2(c, t);
        let denom = q1.dot(q1) + q.dot(q2);
        if denom.abs() > 1e-12 {
            let next_t = t - q.dot(q1) / denom;
            if next_t > u[i - 1] && next_t < u[i + 1] {
                u[i] = next_t;
            }
        }
    }
}

fn fit_cubic_chain(
    pts: &[Point],
    t1: Vec2,
    t2: Vec2,
    err_tol: f64,
    depth: u8,
    out: &mut BezPath,
) {
    let n = pts.len();
    if n < 2 {
        return;
    }
    if n == 2 {
        out.line_to(pts[1]);
        return;
    }
    // Check if the chain is straight within tolerance.
    let p0 = pts[0];
    let p_end = pts[n - 1];
    let chord = p_end - p0;
    let chord_len = chord.hypot();
    if chord_len > 1e-9 {
        let max_line_err = pts[1..n - 1]
            .iter()
            .map(|&p| cross2(chord, p - p0).abs() / chord_len)
            .fold(0.0_f64, f64::max);
        if max_line_err <= err_tol * 0.45 {
            out.line_to(p_end);
            return;
        }
    }
    if n == 3 && depth >= 4 {
        let mut u = chord_length_params(pts);
        let c = generate_cubic(pts, &u, t1, t2);
        let _ = &mut u;
        out.curve_to(c[1], c[2], c[3]);
        return;
    }

    let mut u = chord_length_params(pts);
    let mut c = generate_cubic(pts, &u, t1, t2);
    let (mut max_err, mut split) = max_cubic_error(pts, c, &u);
    if max_err <= err_tol {
        out.curve_to(c[1], c[2], c[3]);
        return;
    }

    if max_err < err_tol * 4.5 {
        for _ in 0..3 {
            reparameterize(pts, &mut u, c);
            c = generate_cubic(pts, &u, t1, t2);
            let (e, s) = max_cubic_error(pts, c, &u);
            max_err = e;
            split = s;
            if max_err <= err_tol {
                out.curve_to(c[1], c[2], c[3]);
                return;
            }
        }
    }

    if depth >= 7 || n <= 3 {
        out.curve_to(c[1], c[2], c[3]);
        return;
    }

    let split = split.clamp(1, n - 2);
    let t_center = unit_vec(pts[split - 1] - pts[split + 1]);
    if t_center.hypot() < 1e-6 {
        let t_left = unit_vec(pts[split - 1] - pts[split]);
        let t_right = unit_vec(pts[split + 1] - pts[split]);
        fit_cubic_chain(&pts[..=split], t1, t_left, err_tol, depth + 1, out);
        fit_cubic_chain(&pts[split..], t_right, t2, err_tol, depth + 1, out);
    } else {
        fit_cubic_chain(&pts[..=split], t1, t_center, err_tol, depth + 1, out);
        fit_cubic_chain(&pts[split..], -t_center, t2, err_tol, depth + 1, out);
    }
}

fn fit_rings_to_bezpath(rings: &[Ring], err_tol: f64) -> BezPath {
    let mut out = BezPath::new();
    for raw_ring in rings {
        if raw_ring.len() < 3 {
            continue;
        }
        let ring = prune_collinear_ring(raw_ring, err_tol * 0.08);
        let n = ring.len();
        if n < 3 {
            continue;
        }
        let corners = detect_ring_corners(&ring);
        if corners.is_empty() {
            // Smooth closed loop (circle/ellipse/organic): split at axis extrema with cyclic tangents.
            let mut ext = [0usize; 4];
            for (i, &p) in ring.iter().enumerate() {
                if p.x < ring[ext[0]].x { ext[0] = i; }
                if p.y < ring[ext[1]].y { ext[1] = i; }
                if p.x > ring[ext[2]].x { ext[2] = i; }
                if p.y > ring[ext[3]].y { ext[3] = i; }
            }
            let mut splits: Vec<usize> = ext.into_iter().collect();
            splits.sort_unstable();
            splits.dedup();
            if splits.len() < 2 {
                splits = vec![0, n / 2];
            }
            out.move_to(ring[splits[0]]);
            for s in 0..splits.len() {
                let i0 = splits[s];
                let i1 = splits[(s + 1) % splits.len()];
                let mut chain = Vec::new();
                let mut k = i0;
                loop {
                    chain.push(ring[k]);
                    if k == i1 && chain.len() > 1 {
                        break;
                    }
                    k = (k + 1) % n;
                    if chain.len() > n + 1 {
                        break;
                    }
                }
                let t1 = unit_vec(ring[(i0 + 1) % n] - ring[(i0 + n - 1) % n]);
                let t2 = unit_vec(ring[(i1 + n - 1) % n] - ring[(i1 + 1) % n]);
                fit_cubic_chain(&chain, t1, t2, err_tol, 0, &mut out);
            }
            out.close_path();
        } else {
            out.move_to(ring[corners[0]]);
            let m = corners.len();
            for s in 0..m {
                let i0 = corners[s];
                let i1 = corners[(s + 1) % m];
                let mut chain = Vec::new();
                let mut k = i0;
                loop {
                    chain.push(ring[k]);
                    if k == i1 && chain.len() > 1 {
                        break;
                    }
                    k = (k + 1) % n;
                    if chain.len() > n + 1 {
                        break;
                    }
                }
                if chain.len() == 2 {
                    out.line_to(chain[1]);
                } else {
                    let t1 = unit_vec(chain[1] - chain[0]);
                    let t2 = unit_vec(chain[chain.len() - 2] - chain[chain.len() - 1]);
                    fit_cubic_chain(&chain, t1, t2, err_tol, 0, &mut out);
                }
            }
            out.close_path();
        }
    }
    out
}

/// Runs a 2D Boolean operation between two world-space `BezPath` shapes.
pub fn boolean_paths(a: &BezPath, b: &BezPath, op: BooleanOp) -> Result<BezPath, String> {
    let bb = a.bounding_box().union(b.bounding_box());
    let max_dim = bb.width().max(bb.height()).max(1.0);
    // Adaptive curve flattening tolerance keeps small icons (e.g. 24x24) smooth while staying fast on large canvases.
    let tol = (max_dim * 0.0005).clamp(0.004, 0.08);
    let mut rings_a = flatten_to_rings(a, tol);
    let mut rings_b = flatten_to_rings(b, tol);
    if rings_a.is_empty() && rings_b.is_empty() {
        return Err("Boolean operation requires closed vector shapes".into());
    }
    normalize_ring_orientations(&mut rings_a);
    normalize_ring_orientations(&mut rings_b);

    let edges_a = rings_to_edges(&rings_a);
    let edges_b = rings_to_edges(&rings_b);
    let mut splits_a = vec![Vec::new(); edges_a.len()];
    let mut splits_b = vec![Vec::new(); edges_b.len()];

    for (ia, &(a0, a1)) in edges_a.iter().enumerate() {
        for (ib, &(b0, b1)) in edges_b.iter().enumerate() {
            seg_intersect_params(a0, a1, b0, b1, &mut splits_a[ia], &mut splits_b[ib]);
        }
    }

    let sub_a = split_edges(&edges_a, &splits_a);
    let sub_b = split_edges(&edges_b, &splits_b);

    let mut kept: Vec<(Point, Point)> = Vec::new();

    for &(p0, p1) in &sub_a {
        let mid = p0.lerp(p1, 0.5);
        if let Some(dir) = find_coincident_dir((p0, p1), &sub_b) {
            match (op, dir) {
                (BooleanOp::Union, 1) => kept.push((p0, p1)),
                (BooleanOp::Subtract, -1) => kept.push((p0, p1)),
                (BooleanOp::Intersect, 1) => kept.push((p0, p1)),
                _ => {}
            }
        } else {
            let in_b = point_in_rings_nonzero(mid, &rings_b);
            match op {
                BooleanOp::Union if !in_b => kept.push((p0, p1)),
                BooleanOp::Subtract if !in_b => kept.push((p0, p1)),
                BooleanOp::Intersect if in_b => kept.push((p0, p1)),
                BooleanOp::Exclude => {
                    if !in_b {
                        kept.push((p0, p1));
                    } else {
                        kept.push((p1, p0));
                    }
                }
                _ => {}
            }
        }
    }

    for &(p0, p1) in &sub_b {
        if find_coincident_dir((p0, p1), &sub_a).is_some() {
            continue;
        }
        let mid = p0.lerp(p1, 0.5);
        let in_a = point_in_rings_nonzero(mid, &rings_a);
        match op {
            BooleanOp::Union if !in_a => kept.push((p0, p1)),
            BooleanOp::Subtract if in_a => kept.push((p1, p0)),
            BooleanOp::Intersect if in_a => kept.push((p0, p1)),
            BooleanOp::Exclude => {
                if !in_a {
                    kept.push((p0, p1));
                } else {
                    kept.push((p1, p0));
                }
            }
            _ => {}
        }
    }

    let mut result_rings = stitch_loops(&kept);
    if result_rings.is_empty() {
        return Ok(BezPath::new());
    }
    normalize_ring_orientations(&mut result_rings);
    // Fit clean cubic Bezier curves while preserving sharp corners and exact winding for SVG/Vello.
    let fit_tol = (max_dim * 0.0012).clamp(0.015, 0.25);
    Ok(fit_rings_to_bezpath(&result_rings, fit_tol))
}

/// Folds a slice of world-space `BezPath`s left-to-right with `op`, returning `(x, y, local_svg_d)`.
pub fn boolean_many(paths: &[BezPath], op: BooleanOp) -> Result<(f64, f64, String), String> {
    if paths.len() < 2 {
        return Err("Select at least two vector layers for a boolean operation".into());
    }
    let mut acc = paths[0].clone();
    for next in &paths[1..] {
        acc = boolean_paths(&acc, next, op)?;
    }
    let bb = acc.bounding_box();
    if acc.elements().is_empty() || bb.width() < 0.01 || bb.height() < 0.01 {
        return Err("Boolean operation produced an empty shape".into());
    }
    let local = Affine::translate((-bb.x0, -bb.y0)) * acc;
    Ok((bb.x0, bb.y0, bezpath_to_clean_svg(&local)))
}

// -----------------------------------------------------------------------------
// 3. Outline Stroke & Convert Text to Vector Path
// -----------------------------------------------------------------------------

pub fn outline_stroke(node: &Node) -> Result<(f64, f64, String), String> {
    let stroke = node
        .stroke
        .as_ref()
        .filter(|s| s.width > 0.0)
        .ok_or("Selected layer has no stroke to outline")?;
    let world = node.path();
    let style = Stroke::new(stroke.width)
        .with_caps(Cap::Round)
        .with_join(Join::Round);
    let outlined = kurbo::stroke(world.iter(), &style, &StrokeOpts::default(), 0.25);
    let bb = outlined.bounding_box();
    if outlined.elements().is_empty() || bb.width() < 0.01 || bb.height() < 0.01 {
        return Err("Could not expand stroke into a vector outline".into());
    }
    let local = Affine::translate((-bb.x0, -bb.y0)) * outlined;
    Ok((bb.x0, bb.y0, bezpath_to_clean_svg(&local)))
}

pub fn outline_text(node: &Node, pack: &StylePack) -> Result<(f64, f64, String), String> {
    let text = node
        .text
        .as_ref()
        .ok_or("Selected layer is not a text layer")?;
    let d = text.outline(pack)?;
    let parsed = BezPath::from_svg(&d).map_err(|e| format!("Invalid outlined text path: {e}"))?;
    let bb = parsed.bounding_box();
    if parsed.elements().is_empty() || bb.width() < 0.01 || bb.height() < 0.01 {
        return Err("Text has no visible glyph outlines".into());
    }
    let local = Affine::translate((-bb.x0, -bb.y0)) * parsed;
    Ok((node.x + bb.x0, node.y + bb.y0, local.to_svg()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::StrokeSpec;

    fn rect_path(x: f64, y: f64, w: f64, h: f64) -> BezPath {
        BezPath::from_svg(&format!("M{x} {y}H{}V{}H{x}Z", x + w, y + h)).unwrap()
    }

    #[test]
    fn boolean_union_subtract_intersect_exclude_produce_exact_areas() {
        let a = rect_path(0.0, 0.0, 100.0, 100.0);
        let b = rect_path(50.0, 0.0, 100.0, 100.0);

        let union = boolean_paths(&a, &b, BooleanOp::Union).unwrap();
        assert!((union.area().abs() - 15_000.0).abs() < 20.0, "union area {}", union.area());

        let sub = boolean_paths(&a, &b, BooleanOp::Subtract).unwrap();
        assert!((sub.area().abs() - 5_000.0).abs() < 20.0, "sub area {}", sub.area());

        let inter = boolean_paths(&a, &b, BooleanOp::Intersect).unwrap();
        assert!((inter.area().abs() - 5_000.0).abs() < 20.0, "inter area {}", inter.area());

        let xor = boolean_paths(&a, &b, BooleanOp::Exclude).unwrap();
        assert!((xor.area().abs() - 10_000.0).abs() < 20.0, "xor area {}", xor.area());

        // Donut subtraction (hole fully inside outer square)
        let outer = rect_path(0.0, 0.0, 100.0, 100.0);
        let hole = rect_path(25.0, 25.0, 50.0, 50.0);
        let donut = boolean_paths(&outer, &hole, BooleanOp::Subtract).unwrap();
        assert!((donut.area().abs() - 7_500.0).abs() < 20.0, "donut area {}", donut.area());
    }

    #[test]
    fn bezier_insert_smooth_toggle_and_delete_round_trip() {
        let mut p = rect_path(0.0, 0.0, 100.0, 100.0);
        // Insert a midpoint on the top edge (50, 0)
        let inserted = insert_point_on_path(&mut p, Point::new(50.0, 1.0), 6.0)
            .expect("should insert point on top edge");
        assert!(p.elements().len() >= 6);

        // Toggle smooth on inserted vertex -> creates cubic handles
        assert!(toggle_smooth_anchor(&mut p, inserted));
        assert!(p.elements().iter().any(|el| matches!(el, PathEl::CurveTo(..))));

        // Toggle back to corner
        assert!(toggle_smooth_anchor(&mut p, inserted));

        // Delete inserted vertex cleanly
        assert!(delete_anchor(&mut p, inserted));
        assert!(p.bounding_box().width() > 99.0);
    }

    #[test]
    fn outline_stroke_expands_stroke_to_closed_vector_shape() {
        let mut n = Node::new("Stroke Test", 10.0, 20.0);
        n.d = "M0 0L100 0".into();
        n.stroke = Some(StrokeSpec {
            color: "#111111".into(),
            width: 12.0,
        });
        let (x, y, d) = outline_stroke(&n).unwrap();
        // Round cap extends half the stroke width (6 px) past both endpoints.
        assert!((x - 4.0).abs() < 1.0, "expected x ~= 4.0, got {x}");
        assert!((y - 14.0).abs() < 1.0, "expected y ~= 14.0, got {y}");
        let parsed = BezPath::from_svg(&d).unwrap();
        assert!(parsed.area().abs() > 1250.0 && parsed.area().abs() < 1380.0);
    }

    #[test]
    fn boolean_curved_subtract_fits_compact_cubic_beziers() {
        let outer = kurbo::RoundedRect::new(2.0, 2.0, 22.0, 22.0, 5.0).to_path(0.01);
        let hole = kurbo::Circle::new((12.0, 12.0), 2.75).to_path(0.01);
        let sub = boolean_paths(&outer, &hole, BooleanOp::Subtract).unwrap();
        let curves = sub
            .elements()
            .iter()
            .filter(|el| matches!(el, PathEl::CurveTo(..)))
            .count();
        assert!(curves >= 6, "expected fitted cubic curves, got {curves}");
        assert!(
            sub.elements().len() < 36,
            "expected compact Bezier output (<36 els), got {}",
            sub.elements().len()
        );
        let expected_area = outer.area().abs() - hole.area().abs();
        assert!(
            (sub.area().abs() - expected_area).abs() < 1.5,
            "area mismatch: got {}, expected {expected_area}",
            sub.area().abs()
        );
        let svg = bezpath_to_clean_svg(&sub);
        assert!(svg.contains('C'), "expected cubic C commands in SVG: {svg}");
        assert!(!svg.contains("000000000"), "unrounded float noise in SVG: {svg}");
    }
}
