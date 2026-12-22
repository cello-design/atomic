use super::*;
use controls::{Target, Tool};
use kurbo::{Affine, BezPath, PathEl, Point, Shape as _, Vec2};

#[derive(Clone, Copy)]
struct Knot {
    point: Point,
    tangent: Vec2,
}
#[derive(Default)]
pub(super) struct Draft {
    knots: Vec<Knot>,
    anchor: Option<Point>,
    pass: bool,
}
fn curve(knots: &[Knot], close: bool) -> BezPath {
    let mut path = BezPath::new();
    let Some(first) = knots.first() else {
        return path;
    };
    path.move_to(first.point);
    let mut last = first;
    for k in knots.iter().skip(1).chain(close.then_some(first)) {
        if k.tangent == Vec2::ZERO && last.tangent == Vec2::ZERO {
            path.line_to(k.point)
        } else {
            path.curve_to(last.point + last.tangent, k.point - k.tangent, k.point)
        }
        last = k;
    }
    if close {
        path.close_path()
    }
    path
}
fn complete(e: &mut Editor) -> Result<String, String> {
    let draft = e.nav.path.as_ref().ok_or("Add at least three points")?;
    if draft.knots.len() < 3 {
        return Err("Add at least three points".into());
    }
    let path = curve(&draft.knots, true);
    let b = path.bounding_box();
    if !path.is_finite() || b.width() < 0.01 || b.height() < 0.01 {
        return Err("Draw an area before closing the path".into());
    }
    let mut n = Node::new("Path", b.x0, b.y0);
    n.d = (Affine::translate(-b.origin().to_vec2()) * path).to_svg();
    n.parent = e
        .scene
        .order
        .iter()
        .rev()
        .find(|&&id| {
            e.scene.nodes[id].is_frame() && e.scene.nodes[id].path().contains(draft.knots[0].point)
        })
        .copied();
    let mut next = e.scene.clone();
    let id = next.add(n);
    e.commit_scene(next)?;
    e.set_tool(Tool::Move);
    e.select_target(Some(Target::Layer(id)), false);
    e.points = true;
    Ok("Path closed  ·  Drag a point or handle to edit".into())
}
pub(super) fn capture(s: &mut State, k: &KeyEvent) -> bool {
    if s.editor.nav.tool != Tool::Pen {
        return false;
    }
    match k.key {
        Key::Enter => {
            let r = complete(&mut s.editor);
            report(s, r);
        }
        Key::Delete | Key::Backspace => {
            let Some(d) = &mut s.editor.nav.path else {
                return false;
            };
            d.knots.pop();
        }
        _ => return false,
    }
    true
}
pub(super) fn pointer(s: &mut State, d: &Drag) -> bool {
    let e = &mut s.editor;
    if e.nav.help || e.nav.space || e.nav.tool != Tool::Pen || e.ask {
        return false;
    }
    let [x, y] = e.point(d.x, d.y);
    e.cursor = [x, y];
    let p = Point::new(x, y);
    let draft = e.nav.path.get_or_insert_with(Draft::default);
    match d.phase {
        Phase::Down => {
            let first = draft.knots.first();
            draft.pass = first.is_some_and(|k| k.point.distance(p) * e.z as f64 <= 8.)
                && draft.knots.len() >= 3;
            draft.anchor = Some(p);
        }
        Phase::Move => {}
        Phase::Up => {
            let Some(a) = draft.anchor.take() else {
                return true;
            };
            if d.cancelled() {
                return true;
            }
            if draft.pass || (d.clicks >= 2 && draft.knots.len() >= 3) {
                let r = complete(e);
                report(s, r)
            } else if draft.knots.len() < 2048 {
                let delta = p - a;
                let tangent = if delta.hypot() * e.z as f64 > 3. {
                    delta
                } else {
                    Vec2::ZERO
                };
                draft.knots.push(Knot { point: a, tangent })
            } else {
                report(s, Err("Close this path before adding more points".into()))
            }
        }
    }
    true
}

fn handles(path: &BezPath) -> Vec<(usize, u8, Point, Point)> {
    let mut list = Vec::new();
    let mut prev = Point::ZERO;
    for (i, el) in path.elements().iter().enumerate() {
        match *el {
            PathEl::MoveTo(p) | PathEl::LineTo(p) => prev = p,
            PathEl::QuadTo(a, b) => {
                list.push((i, 1, a, prev));
                list.push((i, 1, a, b));
                prev = b;
            }
            PathEl::CurveTo(a, b, c) => {
                list.push((i, 1, a, prev));
                list.push((i, 2, b, c));
                prev = c;
            }
            PathEl::ClosePath => {}
        }
    }
    list
}
pub(super) fn handle_at(path: &BezPath, p: Point, r: f64) -> Option<(usize, u8)> {
    handles(path)
        .into_iter()
        .filter(|(_, _, h, a)| h.distance(*a) > r && h.distance(p) < r)
        .min_by(|a, b| a.2.distance(p).total_cmp(&b.2.distance(p)))
        .map(|(i, k, _, _)| (i, k))
}
pub(super) fn move_point(path: &mut BezPath, i: usize, control: u8, delta: Vec2) {
    use PathEl::*;
    if control != 0 {
        match (&mut path.elements_mut()[i], control) {
            (QuadTo(a, _), 1) | (CurveTo(a, _, _), 1) => *a += delta,
            (CurveTo(_, b, _), 2) => *b += delta,
            _ => {}
        }
        return;
    }
    let mut start = i;
    while start > 0 && !matches!(path.elements()[start], MoveTo(_)) {
        start -= 1
    }
    let end = path
        .elements()
        .iter()
        .enumerate()
        .skip(start + 1)
        .find(|(_, e)| matches!(e, MoveTo(_) | ClosePath))
        .map_or(path.elements().len(), |x| x.0);
    let last = end.saturating_sub(1);
    let mut ids = vec![i];
    if start != last
        && (i == start || i == last)
        && let MoveTo(a) = path.elements()[start]
        && let LineTo(b) | QuadTo(_, b) | CurveTo(_, _, b) = path.elements()[last]
        && a.distance(b) < 1e-6
    {
        ids = vec![start, last]
    }
    for index in ids {
        match &mut path.elements_mut()[index] {
            MoveTo(p) | LineTo(p) | QuadTo(_, p) => *p += delta,
            CurveTo(_, b, p) => {
                *b += delta;
                *p += delta
            }
            ClosePath => {}
        }
        if let Some(CurveTo(a, _, _)) = path.elements_mut().get_mut(index + 1) {
            *a += delta;
        }
    }
}
fn dot(p: Point, size: f32, round: bool) -> El {
    el().absolute(p.x as f32 - size / 2., p.y as f32 - size / 2.)
        .size(size, size)
        .radius(if round { size / 2. } else { 1. })
        .border(1., c(0x3288f8))
        .fill(c(if round { 0x9ec9ff } else { INK }))
}
pub(super) fn overlay(mut stage: El, e: &Editor) -> El {
    let t = Affine::translate((e.pan[0] as f64, e.pan[1] as f64)) * Affine::scale(e.z as f64);
    let mut sh = Shape::new();
    let mut points = vec![];
    if let Some(d) = &e.nav.path {
        let mut knots = d.knots.clone();
        let p = Point::new(e.cursor[0], e.cursor[1]);
        if let Some(anchor) = d.anchor {
            knots.push(Knot {
                point: anchor,
                tangent: p - anchor,
            })
        } else if !knots.is_empty() {
            knots.push(Knot {
                point: p,
                tangent: Vec2::ZERO,
            })
        }
        let outline = t * curve(&knots, false);
        let draw = rune::Path::from_svg(&outline.to_svg());
        sh = sh.stroke_path(&draw, 1.5, LineCap::Round, c(BLUE));
        for k in &knots {
            points.push(dot(t * k.point, 7., false));
            if k.tangent != Vec2::ZERO {
                let (a, b) = (t * (k.point - k.tangent), t * (k.point + k.tangent));
                sh = sh.stroke_path(
                    &rune::Path::from_svg(&format!("M{} {}L{} {}", a.x, a.y, b.x, b.y)),
                    1.,
                    LineCap::Round,
                    c(BLUE),
                );
                points.push(dot(a, 6., true));
                points.push(dot(b, 6., true));
            }
        }
    } else if e.points
        && let Some(id) = e.sel
    {
        let path = t * e.scene.nodes[id].path();
        if path.elements().len() > 2048 {
            return stage;
        }
        for (_, _, h, a) in handles(&path) {
            if a.distance(h) < 8. {
                continue;
            }
            sh = sh.stroke_path(
                &rune::Path::from_svg(&format!("M{} {}L{} {}", a.x, a.y, h.x, h.y)),
                1.,
                LineCap::Round,
                c(BLUE),
            );
            points.push(dot(h, 6., true));
        }
    } else {
        return stage;
    }
    stage = stage.child(rune::canvas(sh).absolute(0., 0.).w_full().h_full());
    stage.children(points)
}
