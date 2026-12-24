//! Selection is a view into the editable layers. A group is a set of real layer IDs,
//! so the inspector, lease protocol, history and agent scope all see the same selection.
mod rename;
use crate::headless::Picker as _;
use super::*;
use kurbo::{Rect, Shape as KurboShape};
pub(super) use rename::title;
use std::collections::{HashMap, HashSet};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::view) enum Target {
    Layer(Id), // includes frames
    Group(String),
}
use Target::*;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::view) enum Tool {
    #[default]
    Move,
    Direct,
    Scale,
    Hand,
    Frame,
    Rect,
    Ellipse,
    Line,
    Triangle,
    Diamond,
    Text,
    Pen,
}
impl Tool {
    pub(in crate::view) fn title(self) -> &'static str {
        match self {
            Self::Move => "Move",
            Self::Direct => "Direct select",
            Self::Scale => "Scale",
            Self::Hand => "Hand",
            Self::Frame => "Frame",
            Self::Rect => "Rectangle",
            Self::Ellipse => "Ellipse",
            Self::Line => "Line",
            Self::Triangle => "Triangle",
            Self::Diamond => "Diamond",
            Self::Text => "Text",
            Self::Pen => "Pen",
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Handle {
    Nw,
    N,
    Ne,
    E,
    Se,
    S,
    Sw,
    W,
}
impl Handle {
    // Project the pointer onto the handle's axis or diagonal in document space.
    // Both dimensions share one fixed anchor for the entire selection.
    pub(super) fn target(self, b: Rect, dx: f64, dy: f64, centered: bool, stretch: bool) -> Rect {
        use Handle::*;
        let x = match self { Nw | W | Sw => -1., Ne | E | Se => 1., _ => 0. };
        let y = match self { Nw | N | Ne => -1., Sw | S | Se => 1., _ => 0. };
        let (w, h) = (b.width(), b.height());
        let factor = if centered { 2. } else { 1. };
        let (dw, dh) = (factor * dx * x, factor * dy * y);
        let (nw, nh) = if stretch || w <= 0. || h <= 0. {
            ((w + dw).max(2.), (h + dh).max(2.))
        } else {
            let length_sq = (w*x).powi(2) + (h*y).powi(2);
            let k = (1. + (dw*w + dh*h)/length_sq).max(2./w).max(2./h);
            (w*k, h*k)
        };
        let (ax, ay) = if centered { (0.5, 0.5) } else { ((1.-x)*0.5, (1.-y)*0.5) };
        let left = b.x0 + (w - nw)*ax;
        let top = b.y0 + (h - nh)*ay;
        Rect::new(left, top, left + nw, top + nh)
    }

    pub(super) fn cursor(self) -> rune::Cursor {
        match self {
            Self::Nw | Self::Se => rune::Cursor::ResizeNwse,
            Self::Ne | Self::Sw => rune::Cursor::ResizeNesw,
            Self::E | Self::W => rune::Cursor::ResizeEw,
            Self::N | Self::S => rune::Cursor::ResizeNs,
        }
    }
}
pub(super) struct ResizeDrag {
    pub(super) ids: Vec<Id>,
    pub(super) orig_scene: Scene,
    pub(super) orig_bounds: Rect,
    pub(super) current: Rect,
}
pub(super) struct RadiusDrag {
    pub(super) id: Id,
    pub(super) orig_scene: Scene,
    pub(super) orig_radius: f64,
    pub(super) current: f64,
    pub(super) max_radius: f64,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct MeasureLine {
    pub(super) x0: f64,
    pub(super) y0: f64,
    pub(super) x1: f64,
    pub(super) y1: f64,
    pub(super) distance: f64,
}
/// Computes Alt-hover distance measurement guides between `sel` and `target` in document space.
pub(super) fn measure_guides(sel: Rect, target: Rect) -> Vec<MeasureLine> {
    let mut out = Vec::new();
    let encloses = target.x0 <= sel.x0 + 0.5
        && target.y0 <= sel.y0 + 0.5
        && target.x1 >= sel.x1 - 0.5
        && target.y1 >= sel.y1 - 0.5;
    if encloses {
        let cx = sel.center().x;
        let cy = sel.center().y;
        let dl = sel.x0 - target.x0;
        let dr = target.x1 - sel.x1;
        let dt = sel.y0 - target.y0;
        let db = target.y1 - sel.y1;
        if dl > 0.5 {
            out.push(MeasureLine { x0: target.x0, y0: cy, x1: sel.x0, y1: cy, distance: dl });
        }
        if dr > 0.5 {
            out.push(MeasureLine { x0: sel.x1, y0: cy, x1: target.x1, y1: cy, distance: dr });
        }
        if dt > 0.5 {
            out.push(MeasureLine { x0: cx, y0: target.y0, x1: cx, y1: sel.y0, distance: dt });
        }
        if db > 0.5 {
            out.push(MeasureLine { x0: cx, y0: sel.y1, x1: cx, y1: target.y1, distance: db });
        }
        return out;
    }
    let y_mid = if sel.y1.min(target.y1) > sel.y0.max(target.y0) {
        (sel.y0.max(target.y0) + sel.y1.min(target.y1)) * 0.5
    } else {
        sel.center().y
    };
    let x_mid = if sel.x1.min(target.x1) > sel.x0.max(target.x0) {
        (sel.x0.max(target.x0) + sel.x1.min(target.x1)) * 0.5
    } else {
        sel.center().x
    };
    if target.x0 > sel.x1 + 0.5 {
        out.push(MeasureLine {
            x0: sel.x1,
            y0: y_mid,
            x1: target.x0,
            y1: y_mid,
            distance: target.x0 - sel.x1,
        });
    } else if sel.x0 > target.x1 + 0.5 {
        out.push(MeasureLine {
            x0: target.x1,
            y0: y_mid,
            x1: sel.x0,
            y1: y_mid,
            distance: sel.x0 - target.x1,
        });
    }
    if target.y0 > sel.y1 + 0.5 {
        out.push(MeasureLine {
            x0: x_mid,
            y0: sel.y1,
            x1: x_mid,
            y1: target.y0,
            distance: target.y0 - sel.y1,
        });
    } else if sel.y0 > target.y1 + 0.5 {
        out.push(MeasureLine {
            x0: x_mid,
            y0: target.y1,
            x1: x_mid,
            y1: sel.y0,
            distance: sel.y0 - target.y1,
        });
    }
    out
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SnapGuide {
    pub(super) vertical: bool,
    pub(super) coord: f64,
    pub(super) from: f64,
    pub(super) to: f64,
}
#[derive(Default)]
pub(super) struct Nav {
    rename: Option<rename::Draft>,
    pub(super) field: Option<layout::Draft>,
    pub(super) scrub: Option<layout::Scrub>,
    pub(super) resize: Option<ResizeDrag>,
    pub(super) radius_drag: Option<RadiusDrag>,
    pub(super) marquee: Option<(kurbo::Point, kurbo::Point, bool)>,
    pub(super) marquee_frame: Option<Id>,
    pub(super) guides: Vec<SnapGuide>,
    pub(super) alt_down: bool,
    pub(super) dup_base: Option<Vec<(Id, f64, f64)>>,
    pub(super) key_click_candidate: Option<Id>,
    pub(super) color_wheel: bool,
    pub(super) color_wheel_token: bool,
    pub(super) color_wheel_drag: Option<Scene>,
    pub(super) color_wheel_pack_drag: Option<StylePack>,
    pub(super) color_wheel_l: f32,
    pub(super) hint: Option<&'static str>,
    pub(super) error: Option<String>,
    pub(super) lock_ratio: bool,
    pub(super) sections: u16,
    pub(super) stop: usize,
    pub(super) inspector: bool,
    pub(super) typing: Option<type_tool::Draft>,
    pub(super) path: Option<pen::Draft>,
    pub(super) horizon: horizon::Horizon,
    pub(super) help: bool,
    pub(super) tool: Tool,
    pub(super) space: bool,
    pub(super) deep: bool,
    pub(super) hover: Option<Target>,
    pub(super) listed: Option<Target>,
    pub(super) list_anchor: Option<Target>,
    pub(super) collapsed: HashSet<Target>,
    pub(super) group: Option<String>,
    pub(super) placing: Option<Rect>,
    pub(super) placing_line: Option<([f64; 2], [f64; 2])>,
    pub(super) panning: Option<[f32; 2]>,
    start: Option<[f64; 2]>,
    constrained: bool,
    centered: bool,
}
impl Nav {
    pub(super) fn hover_target(&self) -> Option<&Target> {
        self.listed.as_ref().or(self.hover.as_ref())
    }
    pub(super) fn editing_text(&self) -> bool {
        self.rename.is_some() || self.field.is_some() || self.typing.is_some()
    }
    pub(super) fn hand(&self) -> bool {
        self.tool == Tool::Hand || self.space
    }
    pub(super) fn drawing(&self) -> bool {
        matches!(
            self.tool,
            Tool::Frame | Tool::Rect | Tool::Ellipse | Tool::Line | Tool::Diamond | Tool::Triangle
        )
    }
    pub(super) fn clear(&mut self) {
        self.rename = None;
        self.field = None;
        self.scrub = None;
        self.resize = None;
        self.marquee = None;
        self.marquee_frame = None;
        self.guides.clear();
        self.dup_base = None;
        self.key_click_candidate = None;
        self.color_wheel_drag = None;
        self.color_wheel_pack_drag = None;
        self.typing = None;
        self.path = None;
        self.horizon.clear();
        self.hint = None;
        self.error = None;
        self.hover = None;
        self.listed = None;
        self.list_anchor = None;
        self.group = None;
        self.placing = None;
        self.placing_line = None;
        self.start = None;
        self.panning = None;
        self.tool = Tool::Move;
        self.help = false;
        self.deep = false;
        self.space = false;
    }
}
fn ancestry(scene: &Scene, id: Id) -> Vec<Target> {
    let Some(n) = scene.nodes.get(id) else {
        return vec![];
    };
    let mut frames = Vec::new();
    let mut cur = n.parent;
    let mut depth = 0usize;
    while let Some(frame) = cur {
        if depth > 16 {
            break;
        }
        frames.push(Layer(frame));
        depth += 1;
        cur = scene.nodes.get(frame).and_then(|node| node.parent);
    }
    frames.reverse();
    let mut path = Vec::with_capacity(frames.len() + n.groups.len() + 1);
    path.extend(frames);
    path.extend(n.groups.iter().map(|g| Group(g.id.clone())));
    path.push(Layer(id));
    path
}
impl Target {
    fn ids(&self, scene: &Scene) -> Vec<Id> {
        match self {
            Layer(id) if scene.nodes.contains_key(*id) => vec![*id],
            Group(id) => scene.group_members(id),
            _ => vec![],
        }
    }
    fn frame(&self, scene: &Scene) -> bool {
        matches!(self,Layer(id) if scene.nodes.get(*id).is_some_and(Node::is_frame))
    }
    fn name(&self, scene: &Scene) -> String {
        match self {
            Layer(id) => scene
                .nodes
                .get(*id)
                .map(|n| n.label().to_owned())
                .unwrap_or_default(),
            Group(id) => scene
                .nodes
                .values()
                .find_map(|n| n.groups.iter().find(|g| &g.id == id))
                .map(|g| g.name.clone())
                .unwrap_or_default(),
        }
    }
    fn path(&self, scene: &Scene) -> Vec<Target> {
        let Some(id) = self.ids(scene).first().copied() else {
            return vec![];
        };
        let mut path = ancestry(scene, id);
        if let Some(i) = path.iter().position(|t| t == self) {
            path.truncate(i + 1);
        }
        path
    }
    fn parent(&self, scene: &Scene) -> Option<Target> {
        let mut path = self.path(scene);
        path.pop();
        path.pop()
    }
    fn kind(&self, scene: &Scene) -> &'static str {
        if self.frame(scene) {
            "Frame"
        } else if matches!(self, Group(_)) {
            "Group"
        } else {
            "Layer"
        }
    }
    fn describe(&self, scene: &Scene) -> String {
        let name = self.name(scene);
        let kind = self.kind(scene);
        if name == kind || name.starts_with(&format!("{kind} ")) {
            name
        } else {
            format!("{kind}  ·  {name}")
        }
    }
}
pub(in crate::view) fn bounds(scene: &Scene, ids: &[Id]) -> Option<Rect> {
    ids.iter()
        .filter_map(|&id| scene.nodes.get(id).map(Node::bounds))
        .reduce(|a, b| a.union(b))
}

impl Editor {
    pub(in crate::view) fn current(&self) -> Option<Target> {
        let id = self.sel?;
        let n = self.scene.nodes.get(id)?;
        let ids = self.selection();
        for g in n.groups.iter().rev() {
            if (ids.len() == 1 && self.nav.group.as_ref() != Some(&g.id))
                || self
                    .nav
                    .group
                    .as_ref()
                    .is_some_and(|chosen| chosen != &g.id)
            {
                continue;
            }
            let group = self.scene.group_members(&g.id);
            if ids.len() == group.len() && ids.iter().all(|k| group.contains(k)) {
                return Some(Group(g.id.clone()));
            }
        }
        (ids.len() == 1).then_some(Layer(id))
    }
    pub(in crate::view) fn select_ids(&mut self, ids: Vec<Id>) {
        self.nav.rename = None;
        self.nav.field = None;
        self.nav.typing = None;
        self.nav.stop = 0;
        self.nav.color_wheel_l = 0.0;
        self.page.active_fill_idx = None;
        if ids.is_empty() {
            self.page.inspector_popover = 0;
            self.page.palette_open = false;
            self.page.type_styles_open = false;
            self.page.type_details_tab = None;
        }
        self.sel = ids.first().copied();
        self.extra = ids.into_iter().skip(1).collect();
        self.sanitize_key_object();
        self.anchor = None;
        self.points = false;
        self.nav.group = None;
        self.nav.hover = None;
    }
    pub(in crate::view) fn select_target(&mut self, target: Option<Target>, extend: bool) {
        let ids = target
            .as_ref()
            .map_or_else(Vec::new, |t| t.ids(&self.scene));
        if extend {
            if ids.is_empty() {
                return;
            }
            let mut current = self.selection();
            if ids.iter().all(|id| current.contains(id)) {
                current.retain(|id| !ids.contains(id))
            } else {
                current.retain(|id| !ids.contains(id));
                current.splice(0..0, ids);
            }
            self.select_ids(current);
        } else {
            self.select_ids(ids);
            if let Some(Group(id)) = &target {
                self.nav.group = Some(id.clone());
            }
        }
        if let Some(target) = target {
            let mut path = target.path(&self.scene);
            path.pop();
            for parent in path {
                self.nav.collapsed.remove(&parent);
            }
        }
    }
    pub(super) fn hit_pad(&self) -> f64 {
        (6.0 / self.z as f64).clamp(2.0, 14.0)
    }
    pub(super) fn hit_at(&self, x: f64, y: f64) -> Option<Id> {
        self.scene.hit_with_tolerance(x, y, self.hit_pad())
    }
    // Stay inside the selected object's parent while moving to a sibling. A double
    // press descends exactly one level. Cmd/Ctrl selects the painted leaf directly.
    pub(super) fn target_at(&self, x: f64, y: f64, deep: bool, descend: bool) -> Option<Target> {
        let id = self.hit_at(x, y)?;
        if deep {
            return Some(Layer(id));
        }
        let path = ancestry(&self.scene, id);
        let active = self.current().or_else(|| self.sel.map(Layer));
        if let Some(active) = active {
            if let Some(i) = path.iter().position(|target| target == &active) {
                return Some(path[(i + usize::from(descend)).min(path.len() - 1)].clone());
            }
            let mut branch = active.path(&self.scene);
            branch.pop();
            let shared = branch.iter().zip(&path).take_while(|(a, b)| a == b).count();
            return path.get(shared.min(path.len() - 1)).cloned();
        }
        path.first().cloned()
    }
    pub(in crate::view) fn editing_text(&self) -> bool {
        self.nav.editing_text()
    }
    pub(in crate::view) fn interacting(&self)->bool{
        self.drag.is_some()
            || self.nav.start.is_some()
            || self.nav.panning.is_some()
            || self.nav.resize.is_some()
            || self.nav.radius_drag.is_some()
            || self.nav.marquee.is_some()
            || self.nav.scrub.is_some()
            || self.page.scrub_drag.is_some()
            || self.nav.color_wheel_drag.is_some()
    }
    pub(in crate::view) fn park(&mut self){
        self.nav.hint=None;self.nav.hover=None;self.nav.listed=None;self.nav.space=false;self.nav.deep=false;
    }
    pub(in crate::view) fn focus_target(&mut self,t:Target){
        for a in t.path(&self.scene){self.nav.collapsed.remove(&a);}
        self.set_tool(Tool::Move);
        self.select_target(Some(t),false);
        if self.viewport[0]>0. { self.zoom_selected() }
    }
    pub(in crate::view) fn context_pick(&mut self,x:f64,y:f64,deep:bool){
        if self.interacting(){return}
        let deep = deep || self.nav.tool == Tool::Direct;
        if !deep && self.hit_at(x,y).is_some_and(|id|self.selection().contains(&id)){return}
        let target=self.target_at(x,y,deep,false);
        self.select_target(target,false)
    }
    pub(in crate::view) fn shortcuts(&mut self){
        self.nav.hover=None;
        self.nav.help=!self.nav.help;
    }
    pub(in crate::view) fn inspect(&mut self){self.nav.inspector=true;}
    pub(in crate::view) fn rename_target(s:&mut State,tx:&mut Tx){rename::begin(s,tx);}
    pub(in crate::view) fn show_panel(&mut self,name:&str){
        self.nav.inspector=false;
        self.nav.sections=inspector::show_section(name);
        match name {
            "finish" | "shader" => {
                self.page.inspector_popover = 2;
                self.page.palette_open = false;
            }
            "gradient" | "blend" | "fill" => {
                self.page.inspector_popover = 1;
                self.page.palette_open = true;
            }
            _ => {}
        }
    }
    pub(super) fn hover_canvas(&mut self, x: f32, y: f32, deep: bool) -> bool {
        self.cursor = self.point(x, y);
        let deep = deep || self.nav.tool == Tool::Direct;
        self.nav.deep = deep;
        let hit = if self.drag.is_some() || self.nav.hand() || self.nav.drawing() || self.nav.help {
            None
        } else {
            self.target_at(self.cursor[0], self.cursor[1], deep, false)
        };
        if hit == self.nav.hover {
            return false;
        }
        self.nav.hover = hit;
        true
    }
    pub(super) fn pick(&mut self, x: f64, y: f64, clicks: u32, mods: rune::Mods) -> bool {
        let direct = self.nav.tool == Tool::Direct;
        let deep = mods.cmd || mods.ctrl || direct;
        let descend = clicks >= 2 && !mods.shift;
        let hit = self.target_at(x, y, deep, descend);
        if mods.shift {
            // Cmd/Ctrl + Shift + Click and Tool::Direct + Shift + Click always pass deep = true
            // into target_at(...) and cleanly add/toggle each clicked leaf inside nested frames.
            let target = if deep {
                hit
            } else {
                // Shift+Click on any leaf layer cleanly adds/toggles that leaf without snapping up to a parent Frame,
                // while still respecting explicit Groups.
                let snapped_to_frame =
                    matches!(hit, Some(Layer(fid)) if self.scene.nodes[fid].is_frame());
                if snapped_to_frame {
                    match self.hit_at(x, y) {
                        Some(hit_id) if !self.scene.nodes[hit_id].is_frame() => Some(Layer(hit_id)),
                        _ => hit,
                    }
                } else {
                    hit
                }
            };
            // A frame and its child cannot both be transformed independently.
            // Prefer the directly picked descendant without losing unrelated peers.
            if let Some(Layer(id)) = &target {
                let parents = ancestry(&self.scene, *id);
                let mut old = self.selection();
                old.retain(|other| other == id || !parents.contains(&Layer(*other)));
                if old.len() != self.selection().len() {
                    self.select_ids(old);
                }
            }
            self.select_target(target, true);
            return false;
        }
        if !descend
            && !mods.cmd
            && !mods.ctrl
            && self.selection().len() >= 2
            && let Some(hit_id) = self.hit_at(x, y)
            && self.selection().contains(&hit_id)
        {
            if !mods.alt {
                self.nav.key_click_candidate = Some(hit_id);
            }
            return true;
        }
        let edit = (descend || direct)
            && self.current() == hit
            && matches!(hit,Some(Layer(id)) if !self.scene.nodes[id].is_frame() && self.scene.nodes[id].text.is_none());
        self.select_target(hit, false);
        self.points = edit;
        true
    }
    pub(super) fn visible_list_targets(&self) -> Vec<Target> {
        let mut out = Vec::new();
        let mut stack: Vec<Target> = self.children(None).into_iter().rev().collect();
        while let Some(item) = stack.pop() {
            out.push(item.clone());
            if !self.nav.collapsed.contains(&item) {
                let nested = self.children(Some(&item));
                stack.extend(nested.into_iter().rev());
            }
        }
        out
    }
    pub(in crate::view) fn select_list_row(&mut self, target: Target, mods: rune::Mods) {
        if mods.cmd || mods.ctrl {
            self.select_target(Some(target.clone()), true);
            self.nav.list_anchor = Some(target);
        } else if mods.shift {
            let visible = self.visible_list_targets();
            let anchor = self
                .nav
                .list_anchor
                .clone()
                .or_else(|| self.current())
                .or_else(|| self.sel.map(Layer));
            if let Some(a_idx) = anchor
                .as_ref()
                .and_then(|a| visible.iter().position(|t| t == a))
                && let Some(b_idx) = visible.iter().position(|t| t == &target)
            {
                let (lo, hi) = if a_idx <= b_idx {
                    (a_idx, b_idx)
                } else {
                    (b_idx, a_idx)
                };
                let mut ids = Vec::new();
                for t in &visible[lo..=hi] {
                    for id in t.ids(&self.scene) {
                        if !ids.contains(&id) {
                            ids.push(id);
                        }
                    }
                }
                self.select_ids(ids);
            } else {
                self.select_target(Some(target.clone()), true);
            }
        } else {
            self.select_target(Some(target.clone()), false);
            self.nav.list_anchor = Some(target);
        }
    }
    fn children(&self, parent: Option<&Target>) -> Vec<Target> {
        let mut seen = HashSet::new();
        let mut siblings = vec![];
        for &id in self.scene.order.iter().rev() {
            let path = ancestry(&self.scene, id);
            let depth = match parent {
                Some(t) => match path.iter().position(|p| p == t) {
                    Some(i) => i + 1,
                    None => continue,
                },
                None => 0,
            };
            if let Some(item) = path.get(depth)
                && seen.insert(item.clone())
            {
                siblings.push(item.clone());
            }
        }
        siblings
    }
    pub(in crate::view) fn enter(&mut self, up: bool) {
        if self.points {
            self.points = false;
            return;
        }
        let Some(selected) = self.current().or_else(|| self.sel.map(Layer)) else {
            return;
        };
        if up {
            let parent = selected.parent(&self.scene);
            self.select_target(parent, false);
        } else {
            let children = self.children(Some(&selected));
            if children.is_empty() {
                self.points = !selected.frame(&self.scene) && self.extra.is_empty();
                return;
            }
            let child = self
                .target_at(self.cursor[0], self.cursor[1], false, true)
                .filter(|item| children.contains(item))
                .unwrap_or_else(|| children[0].clone());
            self.select_target(Some(child), false);
        }
    }
    fn sibling(&mut self, previous: bool) {
        let selected = self.current().or_else(|| self.sel.map(Layer));
        let parent = selected.as_ref().and_then(|s| s.parent(&self.scene));
        let siblings = self.children(parent.as_ref());
        if siblings.is_empty() {
            return;
        }
        let count = siblings.len();
        let next = match siblings
            .iter()
            .position(|item| Some(item) == selected.as_ref())
        {
            Some(i) if previous => (i + count - 1) % count,
            Some(i) => (i + 1) % count,
            None if previous => count - 1,
            None => 0,
        };
        self.select_target(Some(siblings[next].clone()), false);
    }
    fn select_all(&mut self) {
        let parent = self.current().and_then(|t| t.parent(&self.scene));
        let ids = self
            .children(parent.as_ref())
            .iter()
            .flat_map(|t| t.ids(&self.scene))
            .collect();
        self.select_ids(ids);
    }
    pub(super) fn editable(&self, ids: &[Id]) -> Result<(), String> {
        if ids.is_empty() {
            return Err("Select a layer first".into());
        }
        if self
            .scene
            .scope(ids)
            .into_iter()
            .any(|id| self.is_locked(id))
        {
            return Err("A selected layer is busy".into());
        }
        Ok(())
    }
    fn group(&mut self, ungroup: bool) -> Result<String, String> {
        let ids = self.selection();
        self.editable(&ids)?;
        let mut next = self.scene.clone();
        let group = if ungroup {
            let Some(Group(id)) = self.current() else {
                return Err("Select a group to ungroup".into());
            };
            next.ungroup(&id)?;
            None
        } else {
            Some(next.new_group(&ids)?)
        };
        self.commit_scene(next)?;
        self.select_ids(ids);
        if let Some(g) = group {
            self.nav.group = Some(g.id);
            Ok(format!("Grouped as {}", g.name))
        } else {
            Ok("Ungrouped the selection".into())
        }
    }
    fn nudge(&mut self, delta: [f64; 2], repeat: bool) -> Result<(), String> {
        let ids = self.selection();
        self.editable(&ids)?;
        let mut next = self.scene.clone();
        for id in self.scene.scope(&ids) {
            next.nodes[id].x += delta[0];
            next.nodes[id].y += delta[1];
        }
        if !self.commit(next, repeat)? {
            return Err("Move the frame or adjust its auto layout".into());
        }
        Ok(())
    }
    pub(in crate::view) fn zoom_selected(&mut self) {
        let Some(r) = bounds(&self.scene, &self.selection()) else {
            self.reset();
            return;
        };
        self.cancel_camera_glide();
        self.cam.lod_pending = false;
        self.cam.settle_lod_at = 0.0;
        let [w, h] = self.viewport;
        self.z = ((w - 104.) / r.width().max(1.) as f32)
            .min((h - 138.) / r.height().max(1.) as f32)
            .clamp(0.001, 20.);
        self.pan = [
            w / 2. - r.center().x as f32 * self.z,
            (h - 38.) / 2. - r.center().y as f32 * self.z,
        ];
        self.cam.lod_z = self.z;
        self.sync_camera_live_for(self.z);
    }
    pub(in crate::view) fn zoom_middle(&mut self, f: f32) {
        self.cancel_camera_glide();
        self.cam.lod_pending = false;
        self.cam.settle_lod_at = 0.0;
        let [w, h] = self.viewport;
        self.zoom(f, w / 2., h / 2.);
        self.cam.lod_z = self.z;
        self.sync_camera_live_for(self.z);
        self.nav.hover = None;
    }
}

// The pointer owns a gesture until Up. Releasing Space midway cannot turn a pan into
// a layer move, and cancelling a rubber-band rectangle never mutates the scene.
impl Editor {
    pub(super) fn placement_drag(&mut self, d: &Drag) -> bool {
        if d.phase == Phase::Down {
            if self.nav.hand() {
                self.nav.panning = Some(self.pan);
            } else if self.nav.drawing() {
                self.nav.start = Some(self.cursor);
                self.nav.constrained = d.press_mods().shift;
                self.nav.centered = d.press_mods().alt;
            }
        }
        if let Some(pan) = self.nav.panning {
            self.cancel_camera_glide();
            self.pan = if d.cancelled() {
                pan
            } else {
                [pan[0] + d.dx, pan[1] + d.dy]
            };
            self.sync_camera_live();
            if d.phase == Phase::Up {
                self.nav.panning = None
            }
            return true;
        }
        let Some([x, y]) = self.nav.start else {
            return false;
        };
        if self.nav.tool == Tool::Line {
            let (mut dx, mut dy) = (self.cursor[0] - x, self.cursor[1] - y);
            if d.press_mods().shift || self.nav.constrained {
                let len = dx.hypot(dy);
                if len > 1e-6 {
                    let angle = dy.atan2(dx);
                    let snapped =
                        (angle / std::f64::consts::FRAC_PI_4).round() * std::f64::consts::FRAC_PI_4;
                    dx = len * snapped.cos();
                    dy = len * snapped.sin();
                }
            }
            let end = [x + dx, y + dy];
            self.nav.placing_line = Some(([x, y], end));
            self.nav.placing = Some(Rect::new(x, y, end[0], end[1]).abs());
            if d.phase == Phase::Up {
                self.nav.placing = None;
                self.nav.placing_line = None;
                self.nav.start = None;
                let _ = std::mem::take(&mut self.nav.tool);
                if d.cancelled() {
                    return true;
                }
                let final_end = if d.dx.abs().max(d.dy.abs()) <= 3. {
                    [x + 120., y]
                } else {
                    end
                };
                if (final_end[0] - x).hypot(final_end[1] - y) >= 1.0 {
                    self.place_line([x, y], final_end);
                }
            }
            return true;
        }
        let (mut dx, mut dy) = (self.cursor[0] - x, self.cursor[1] - y);
        if self.nav.constrained {
            let side = dx.abs().max(dy.abs());
            dx = side.copysign(dx);
            dy = side.copysign(dy);
        }
        let mut r = if self.nav.centered {
            Rect::new(x - dx, y - dy, x + dx, y + dy)
        } else {
            Rect::new(x, y, x + dx, y + dy)
        }
        .abs();
        self.nav.placing = Some(r);
        if d.phase == Phase::Up {
            self.nav.placing = None;
            self.nav.start = None;
            let tool = std::mem::take(&mut self.nav.tool);
            if d.cancelled() {
                return true;
            }
            if d.dx.abs().max(d.dy.abs()) <= 3. {
                let size = if tool == Tool::Frame { 440. } else { 100. };
                r = Rect::new(x, y, x + size, y + size);
            }
            if r.width() >= 0.1 && r.height() >= 0.1 {
                self.place(tool, r, [x, y]);
            }
        }
        true
    }
    fn place(&mut self, tool: Tool, r: Rect, at: [f64; 2]) {
        let frame = tool == Tool::Frame;
        let kind = match tool {
            Tool::Frame => "Frame",
            Tool::Ellipse => "Ellipse",
            Tool::Triangle => "Triangle",
            Tool::Diamond => "Diamond",
            _ => "Rectangle",
        };
        let (w, h) = (r.width(), r.height());
        let mut n = Node::new(kind, r.x0, r.y0);
        n.d = if tool == Tool::Diamond {
            format!("M{} 0L{w} {}L{} {h}L0 {}Z", w / 2., h / 2., w / 2., h / 2.)
        } else if tool == Tool::Triangle {
            format!("M{} 0L{w} {h}H0Z", w / 2.)
        } else if tool == Tool::Ellipse {
            kurbo::Ellipse::new((w / 2., h / 2.), (w / 2., h / 2.), 0.)
                .to_path(0.01)
                .to_svg()
        } else {
            Rect::new(0., 0., w, h).to_path(0.01).to_svg()
        };
        if frame {
            let mut i = 1;
            while self
                .scene
                .nodes
                .values()
                .any(|other| other.label() == format!("Frame {i}"))
            {
                i += 1
            }
            n.frame_title = Some(format!("Frame {i}"));
        } else {
            n.parent = self.scene.order.iter().rev().copied().find(|&id| {
                let node = &self.scene.nodes[id];
                node.is_frame() && node.path().contains((at[0], at[1]).into())
            });
            if n.parent.is_some_and(|id| self.is_locked(id)) {
                return;
            }
        }
        let mut next = self.scene.clone();
        let id = next.add(n);
        match self.commit_scene(next) {
            Ok(true) => self.select_target(Some(Layer(id)), false),
            Err(err) => self.nav.error = Some(err),
            _ => {}
        }
    }
    fn place_line(&mut self, start: [f64; 2], end: [f64; 2]) {
        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let mut n = Node::new("Line", start[0], start[1]);
        n.d = format!("M0 0L{dx:.2} {dy:.2}");
        n.fill = "none".into();
        n.stroke = Some(crate::scene::StrokeSpec {
            color: "ink".into(),
            width: 2.0,
        });
        n.parent = self.scene.order.iter().rev().copied().find(|&id| {
            let node = &self.scene.nodes[id];
            node.is_frame() && node.path().contains((start[0], start[1]).into())
        });
        if n.parent.is_some_and(|id| self.is_locked(id)) {
            return;
        }
        let mut next = self.scene.clone();
        let id = next.add(n);
        match self.commit_scene(next) {
            Ok(true) => self.select_target(Some(Layer(id)), false),
            Err(err) => self.nav.error = Some(err),
            _ => {}
        }
    }
    pub(in crate::view) fn convert_text_to_outlines(
        &mut self,
        pack: &StylePack,
    ) -> Result<String, String> {
        let ids = self.selection();
        self.editable(&ids)?;
        let mut next = self.scene.clone();
        let mut count = 0usize;
        for &id in &ids {
            if let Some(t) = next.nodes[id].text.clone() {
                next.nodes[id].d = t.outline(pack)?;
                next.nodes[id].text = None;
                next.nodes[id].text_box = None;
                count += 1;
            }
        }
        if count == 0 {
            return Err("Select a text layer to convert to outlines".into());
        }
        self.commit_scene(next)?;
        Ok(if count == 1 {
            "Converted 1 text layer to vector outlines".into()
        } else {
            format!("Converted {count} text layers to vector outlines")
        })
    }
    pub(in crate::view) fn toggle_hidden_selection(&mut self) -> Result<String, String> {
        let ids = self.selection();
        self.editable(&ids)?;
        let hide = ids.iter().any(|&id| !self.scene.nodes[id].hidden);
        let mut next = self.scene.clone();
        for &id in &ids {
            next.nodes[id].hidden = hide;
        }
        self.commit_scene(next)?;
        Ok(if hide {
            "Hidden selected layer(s)".into()
        } else {
            "Shown selected layer(s)".into()
        })
    }
    pub(in crate::view) fn toggle_lock_selection(&mut self) -> Result<String, String> {
        let ids = self.selection();
        if ids.is_empty() {
            return Err("Select a layer first".into());
        }
        if self
            .scene
            .scope(&ids)
            .into_iter()
            .any(|id| self.is_remotely_locked(id))
        {
            return Err("A selected layer is busy".into());
        }
        let lock = ids.iter().any(|&id| !self.scene.nodes[id].locked);
        let mut next = self.scene.clone();
        for &id in &ids {
            next.nodes[id].locked = lock;
        }
        self.commit_scene(next)?;
        Ok(if lock {
            "Locked selected layer(s)".into()
        } else {
            "Unlocked selected layer(s)".into()
        })
    }
    pub(in crate::view) fn set_opacity_selection(&mut self, opacity: f64) -> Result<String, String> {
        let ids = self.selection();
        self.editable(&ids)?;
        let opacity = opacity.clamp(0.0, 1.0);
        let mut next = self.scene.clone();
        for &id in &ids {
            next.nodes[id].opacity = opacity;
        }
        self.commit_scene(next)?;
        Ok(format!("Opacity {:.0}%", opacity * 100.0))
    }
    pub(in crate::view) fn set_tool(&mut self, tool: Tool) {
        self.nav.field = None;
        self.nav.rename = None;
        self.nav.typing = None;
        self.nav.path = None;
        self.nav.help = false;
        self.ask = false;
        self.nav.inspector = false;
        self.nav.placing = None;
        self.nav.placing_line = None;
        self.nav.start = None;
        self.sequence = None;
        self.nav.tool = tool;
        self.nav.hover = None;
        self.points = false;
        self.anchor = None;
    }
    pub(in crate::view) fn arrange(&mut self, up: bool, extreme: bool) {
        let selected = self.selection();
        if self.editable(&selected).is_err() {
            return;
        }
        let scope = self
            .scene
            .scope(&selected)
            .into_iter()
            .collect::<HashSet<_>>();
        let mut next = self.scene.order.clone();
        // Work on siblings only. A frame's backdrop stays behind its own contents.
        let owner = |id: Id| (self.scene.nodes[id].parent, self.scene.nodes[id].is_frame());
        let mut families = HashSet::new();
        for &id in &scope {
            families.insert(owner(id));
        }
        for family in families {
            let indices = next
                .iter()
                .enumerate()
                .filter(|(_, id)| owner(**id) == family)
                .map(|(i, _)| i)
                .collect::<Vec<_>>();
            if indices.len() < 2 {
                continue;
            }
            let mut units: Vec<Vec<Id>> = Vec::new();
            for &i in &indices {
                let id = next[i];
                if let Some(last) = units.last_mut()
                    && scope.contains(&last[0]) == scope.contains(&id)
                {
                    last.push(id);
                } else {
                    units.push(vec![id]);
                }
            }
            if extreme {
                units.sort_by_key(|unit| scope.contains(&unit[0]) == up);
            } else if up {
                for i in (1..indices.len()).rev() {
                    let (a, b) = (indices[i - 1], indices[i]);
                    if scope.contains(&next[a]) && !scope.contains(&next[b]) {
                        next.swap(a, b)
                    }
                }
            } else {
                for i in 1..indices.len() {
                    let (a, b) = (indices[i - 1], indices[i]);
                    if !scope.contains(&next[a]) && scope.contains(&next[b]) {
                        next.swap(a, b)
                    }
                }
            }
            if extreme {
                for (i, id) in indices.into_iter().zip(units.into_iter().flatten()) {
                    next[i] = id
                }
            }
        }
        if next == self.scene.order
            || next
                .iter()
                .zip(&self.scene.order)
                .any(|(&a, &b)| a != b && (self.is_locked(a) || self.is_locked(b)))
        {
            return;
        }
        let mut proposed = self.scene.clone();
        proposed.order = next;
        let _ = self.commit_scene(proposed);
    }
}

const CLIP: &str = "application/x-atomic-selection+json";
const CLIP_MAX: usize = 4 * 1024 * 1024;

fn payload(e: &Editor) -> Result<Vec<u8>, String> {
    let selection = e.selection();
    if selection.is_empty() {
        return Err("Select something to copy".into());
    }
    let mut copied = e.scene.subset(&selection);
    copied.media_refs.clear();
    // Clipboard carries only the selected shapes, detached from the project's identity.
    copied.project_id = "0".repeat(32);
    copied.validate()?;
    let data = serde_json::to_vec(&copied).map_err(|err| err.to_string())?;
    if data.len() > CLIP_MAX {
        return Err("Large selection · Export SVG instead".into());
    }
    Ok(data)
}
pub(in crate::view) fn copy(s: &mut State, tx: &mut Tx, cut: bool) {
    let e = &s.editor;
    let selected = e.selection();
    if cut && let Err(err) = e.editable(&selected) {
        report(s, Err(err));
        return;
    }
    let data = match payload(e) {
        Ok(data) => data,
        Err(err) => {
            report(s, Err(err));
            return;
        }
    };
    let svg = e.scene.subset(&selected).svg(&s.doc.pack.palette);
    let tab=s.tab_id;
    let project = e.scene.project_id.clone();
    let offer = rune::ClipboardOffer::new()
        .text(svg.clone())
        .mime("image/svg+xml", svg.into_bytes())
        .mime(CLIP, data.clone());
    tx.copy_formats_then(offer, move |s: &mut State, result, _| {
        if s.tab_id!=tab || s.editor.scene.project_id != project {
            return;
        }
        if result.is_err() {
            report(s, Err("Clipboard unavailable · Artwork kept".into()));
            return;
        }
        if cut {
            let e = &mut s.editor;
            if !e.interacting()
                && e.selection() == selected
                && e.editable(&selected).is_ok()
                && payload(e).ok().as_ref() == Some(&data)
            {
                e.delete();
                report(s, Ok("Cut selection".into()))
            } else {
                report(s, Err("Selection changed · Copied without cutting".into()))
            }
        } else {
            report(s, Ok("Copied selection and SVG".into()))
        }
    });
}
fn paste_content(
    e: &mut Editor,
    pack: Option<&crate::pack::StylePack>,
    bytes: &[u8],
    native: bool,
) -> Result<String, String> {
    if bytes.len() > CLIP_MAX {
        return Err("Clipboard selection exceeds 4 MiB".into());
    }
    let mut snapped_tokens = 0usize;
    let art: Scene = if native {
        serde_json::from_slice(bytes).map_err(|_| "Invalid Atomic selection")?
    } else {
        let svg = std::str::from_utf8(bytes).map_err(|_| "Expected SVG text")?;
        let mut art = Scene::default();
        let (_, snapped) = art.import_figma_or_svg(svg, pack.map(|p| &p.palette), true)?;
        snapped_tokens = snapped;
        art
    };
    art.validate()?;
    if art.order.is_empty() || art.order.len() > 4096 {
        return Err("Select up to 4096 layers to paste".into());
    }
    let mut next = e.scene.clone();
    let owner = e.sel.and_then(|id| {
        next.nodes
            .get(id)
            .and_then(|n| if n.is_frame() { Some(id) } else { n.parent })
    });
    if owner.is_some_and(|id| e.is_locked(id)) {
        return Err("This frame is busy".into());
    }
    let rect = art.export_bounds();
    let mut delta = [16., 16.];
    let has_frame = art.nodes.values().any(Node::is_frame);
    if has_frame {
        delta = [rect.width() + 32., 0.];
    } else if let Some(id) = owner {
        let host = next.nodes[id].bounds();
        if !native || !host.contains(rect.center()) {
            delta = [
                host.center().x - rect.center().x,
                host.center().y - rect.center().y,
            ];
        }
    } else if !native {
        let [x, y] = e.point(e.viewport[0] / 2., e.viewport[1] / 2.);
        delta = [x - rect.center().x, y - rect.center().y];
    }
    let mut mapped = HashMap::new();
    let mut groups = HashMap::new();
    let mut selected = vec![];
    for frame in [true, false] {
        for &key in &art.order {
            let mut node = art.nodes[key].clone();
            if node.is_frame() != frame {
                continue;
            }
            node.uid = Some(crate::scene::new_node_uid());
            let top = node.parent.is_none();
            node.parent = node
                .parent
                .and_then(|id| mapped.get(&id).copied())
                .or(if has_frame { None } else { owner });
            for group in &mut node.groups {
                group.id = groups
                    .entry(group.id.clone())
                    .or_insert_with(|| uuid::Uuid::new_v4().simple().to_string())
                    .clone();
            }
            node.x += delta[0];
            node.y += delta[1];
            let new = next.add(node);
            mapped.insert(key, new);
            if top {
                selected.push(new)
            }
        }
    }
    e.commit_scene(next)?;
    e.select_ids(selected);
    if snapped_tokens > 0 {
        Ok(format!(
            "Pasted {} layers ({snapped_tokens} colors snapped to tokens)",
            art.order.len()
        ))
    } else {
        Ok(format!("Pasted {} layers", art.order.len()))
    }
}
pub(super) fn place_image_bytes(e: &mut Editor, raw: &[u8], label_hint: &str) -> Result<String, String> {
    let dir = crate::pages::project_root_for(&e.file)
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or("Open or save a project before placing an image")?;
    let (rel, iw, ih) = crate::image_asset::import_bytes(&dir, raw)?;
    let mut next = e.scene.clone();
    next.root = Some(dir);
    let owner = e.sel.and_then(|id| {
        next.nodes
            .get(id)
            .and_then(|n| if n.is_frame() { Some(id) } else { n.parent })
    });
    if owner.is_some_and(|id| e.is_locked(id)) {
        return Err("This frame is busy".into());
    }
    let max_dim = 480.0_f64;
    let scale = (max_dim / (iw.max(ih) as f64).max(1.0)).min(1.0);
    let w = ((iw as f64) * scale).round().max(32.0);
    let h = ((ih as f64) * scale).round().max(32.0);
    let (x, y) = if let Some(pid) = owner {
        let host = next.nodes[pid].bounds();
        (host.center().x - w * 0.5, host.center().y - h * 0.5)
    } else {
        let [cx, cy] = e.point(e.viewport[0] * 0.5, e.viewport[1] * 0.5);
        (cx - w * 0.5, cy - h * 0.5)
    };
    let mut node = Node::new("Rectangle", x, y);
    node.name = if label_hint.trim().is_empty() {
        "Image".into()
    } else {
        label_hint.trim().chars().take(48).collect()
    };
    node.d = format!("M0 0H{w}V{h}H0Z");
    node.fill = String::new();
    node.image = Some(rel);
    node.parent = owner;
    let id = next.add(node);
    e.commit_scene(next)?;
    e.select_ids(vec![id]);
    Ok(format!("Placed image ({iw}×{ih})"))
}
pub(super) fn apply_image_to_selection(s: &mut State) {
    let dialog = rfd::FileDialog::new()
        .set_title("Choose image fill")
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"]);
    crate::headless::ask(s, dialog, |d| d.select_file(), move |s, src| {
    let dir = match crate::pages::project_root_for(&s.editor.file)
        .filter(|p| !p.as_os_str().is_empty())
    {
        Some(d) => d,
        None => {
            report(s, Err("Open or save a project before adding an image".into()));
            return;
        }
    };
    let imported = crate::image_asset::import_file(&dir, &src);
    match imported {
        Ok((rel, iw, ih)) => {
            s.editor.scene.root = Some(dir);
            s.editor.edit(|node| {
                node.sync_image_to_fills(&rel);
            });
            report(s, Ok(format!("Applied image fill ({iw}×{ih})")));
        }
        Err(err) => report(s, Err(err)),
    }
    });
}
pub(super) fn place_image_dialog(s: &mut State) {
    let dialog = rfd::FileDialog::new()
        .set_title("Place image into Atomic")
        .add_filter("Images", &["png", "jpg", "jpeg", "webp", "gif"]);
    crate::headless::ask(s, dialog, |d| d.select_file(), move |s, src| {
    let label_hint = src
        .file_stem()
        .map(|st| st.to_string_lossy().to_string())
        .unwrap_or_else(|| "Image".into());
    let res = crate::encoding::read_limited(&src, 32 * 1024 * 1024)
        .map_err(|e| format!("Cannot read image: {e}"))
        .and_then(|bytes| place_image_bytes(&mut s.editor, &bytes, &label_hint));
    report(s, res);
    });
}
pub(in crate::view) fn paste(s: &State, tx: &mut Tx) {
    let tab=s.tab_id;
    let project = s.editor.scene.project_id.clone();
    let project_png = project.clone();
    let selection = s.editor.selection();
    let apply = move |s: &mut State, data: &[u8], native: bool| {
        if s.tab_id!=tab || s.editor.scene.project_id != project
            || s.editor.tab != workspace::Tab::Design
            || s.editor.interacting()
            || s.editor.ask
            || s.editor.selection() != selection
        {
            return;
        }
        let pack = s.pack().clone();
        let result = paste_content(&mut s.editor, Some(&pack), data, native);
        report(s, result);
    };
    let apply_png = move |s: &mut State, data: &[u8]| {
        if s.tab_id != tab
            || s.editor.scene.project_id != project_png
            || s.editor.tab != workspace::Tab::Design
            || s.editor.interacting()
            || s.editor.ask
        {
            return;
        }
        let result = place_image_bytes(&mut s.editor, data, "Pasted image");
        report(s, result);
    };
    tx.read_clipboard_format(CLIP, move |s: &mut State, data, tx| {
        if let Some(data) = data {
            apply(s, &data, true)
        } else {
            tx.read_clipboard_format("image/png", move |s: &mut State, png, tx| {
                if let Some(data) = png {
                    apply_png(s, &data);
                } else {
                    tx.read_clipboard_format("image/svg+xml", move |s: &mut State, svg, tx| {
                        if let Some(data) = svg {
                            apply(s, &data, false)
                        } else {
                            tx.read_clipboard_format("text/html", move |s: &mut State, html, tx| {
                                if let Some(ref data) = html
                                    && std::str::from_utf8(data)
                                        .is_ok_and(|t| t.contains("<svg"))
                                {
                                    apply(s, data, false)
                                } else {
                                    tx.read_clipboard(move |s: &mut State, value, _| {
                                        apply(s, value.text().as_bytes(), false)
                                    })
                                }
                            })
                        }
                    })
                }
            })
        }
    })
}

pub(in crate::view) fn group_action(s: &mut State, ungroup: bool) {
    let result = s.editor.group(ungroup);
    report(s, result);
}
pub(in crate::view) fn shortcut_char(key: &Key) -> Option<char> {
    match key {
        Key::Command(c) => Some(c.to_ascii_lowercase()),
        Key::Text(t) if t.chars().count() == 1 => t.chars().next().map(|c| c.to_ascii_lowercase()),
        _ => None,
    }
}
fn canvas(s: &State) -> bool {
    !s.editor.file.as_os_str().is_empty() && s.editor.tab == workspace::Tab::Design
}
pub(crate) fn release(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    if super::super::board::release(s, k, tx) {
        return true;
    }
    if matches!(k.key, Key::Modifier { .. }) && canvas(s) {
        s.editor.nav.alt_down = k.mods.alt;
        modifiers(&mut s.editor, k.mods.cmd || k.mods.ctrl);
    }
    if shortcut_char(&k.key) == Some(' ') && s.editor.nav.space {
        s.editor.nav.space = false;
        tx.instant();
        return true;
    }
    false
}
fn modifiers(e: &mut Editor, deep: bool) {
    if e.nav.deep != deep && e.nav.hover.is_some() {
        e.nav.deep = deep;
        e.nav.hover = e.target_at(e.cursor[0], e.cursor[1], deep, false);
    }
}

/// Capture canvas traversal before Rune's default Tab and button handling. Text fields
/// retain typing, clipboard, undo, IME, arrows and Tab. Key::Command is Rune's native
/// form, Key::Text with mods.cmd is also used by scripted events.
pub(crate) fn capture(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    if crate::headless::dialog_open() {
        if k.key == Key::Escape {
            crate::headless::forget_dialog();
            tx.instant();
        }
        return true;
    }
    if !s.shell.left.is_empty() && !s.shell.onboarding.open {
        // Escape decides later. The dialog's own buttons get the keys that move to and press them.
        if k.key == Key::Escape {
            s.shell.left.clear();
        }
        return !(matches!(k.key, Key::Tab | Key::Enter) || matches!(&k.key, Key::Text(t) if t == " "));
    }
    if s.shell.update_dialog {
        if k.key == Key::Escape {
            s.shell.update_dialog = false;
        }
        return true;
    }
    if (!s.editor.file.as_os_str().is_empty() || s.shell.no_tabs) && let Some(caught)=navigation::capture(s,k,tx) {return caught;}
    if super::super::board::capture(s, k, tx) {
        return true;
    }
    if let Some(caught) = sequence::capture(s, k, tx) {
        return caught;
    }
    if !canvas(s) {
        return false;
    }
    // The shader switch and Motion slider use these keys themselves.
    if tx.focused().is_some_and(|f| f == "shader-switch" || f == "shader-motion")
        && !(k.mods.cmd || k.mods.ctrl || k.mods.alt)
        && (matches!(k.key, Key::Left | Key::Right | Key::Up | Key::Down | Key::Enter)
            || shortcut_char(&k.key) == Some(' '))
    {
        return false;
    }
    if type_tool::capture(s, k, tx) {
        return true;
    }
    if k.key == Key::Escape
        && (s.editor.page.inspector_popover != 0
            || s.editor.page.palette_open
            || s.editor.page.type_styles_open
            || s.editor.page.type_details_tab.is_some()
            || s.editor.page.new_page_open)
    {
        s.editor.page.inspector_popover = 0;
        s.editor.page.palette_open = false;
        s.editor.page.type_styles_open = false;
        s.editor.page.type_details_tab = None;
        s.editor.page.new_page_open = false;
        tx.blur();
        return true;
    }
    if k.key == Key::Escape && s.editor.page.proto_playing.is_some() {
        super::inspector::stop_prototype(s);
        return true;
    }
    if s.editor.branch_menu && k.key == Key::Escape {
        s.editor.branch_menu = false;
        tx.blur();
        return true;
    }
    if s.editor.pending.is_none() && !tx.text_focused() && k.mods.alt && k.mods.shift
        && shortcut_char(&k.key) == Some('b') {
        workspace::open_next_pending_branch(s);
        return true;
    }
    if s.editor.branch_preview.is_some() && s.editor.pending.is_none() && !tx.text_focused() {
        if k.key == Key::Escape {
            workspace::close_branch_compare(&mut s.editor);
            s.status = "Closed branch compare".into();
            return true;
        }
        if k.key == Key::Tab {
            workspace::toggle_branch_blink(&mut s.editor);
            return true;
        }
        // A preview renders a different scene. Never dispatch editing shortcuts
        // to Main behind it. Focused branch search still owns text input.
        let ch = shortcut_char(&k.key);
        match ch {
            Some('+' | '=') => s.editor.zoom_middle(1.25),
            Some('-' | '_') => s.editor.zoom_middle(0.8),
            Some('0' | ')') => s.editor.zoom_middle(1. / s.editor.z.max(0.001)),
            Some('1' | '!') if k.mods.shift => s.editor.reset(),
            Some('2' | '@') if k.mods.shift => s.editor.zoom_selected(),
            Some(' ') => s.editor.nav.space = true,
            _ if matches!(k.key, Key::Modifier { .. }) => return false,
            _ => {}
        }
        return true;
    }
    if k.key == Key::Escape
        && (s.editor.nav.field.take().is_some() || s.editor.nav.rename.take().is_some())
    {
        tx.blur();
        return true;
    }
    if tx.text_focused() && k.key != Key::Escape {
        return false;
    }
    let cmd = k.mods.cmd || matches!(k.key, Key::Command(_));
    let shift = k.mods.shift;
    let ch = shortcut_char(&k.key);
    if matches!(k.key, Key::Modifier { .. }) {
        s.editor.nav.alt_down = k.mods.alt;
        modifiers(&mut s.editor, k.mods.cmd || k.mods.ctrl);
        return false;
    }
    if s.editor.ask && s.editor.pending.as_ref().is_some_and(agent::Pending::ready) {
        if k.key == Key::Enter && !tx.key_repeat() {
            if s.editor.pending.as_ref().is_some_and(agent::Pending::response_only) {
                agent::acknowledge_ready(s);
            } else {
                agent::apply(s);
            }
            return true;
        }
        if k.key == Key::Escape {
            agent::cancel(s);
            return true;
        }
    }
    let help =
        matches!(k.key, Key::Function(1)) || ch == Some('?') || (ch == Some('/') && (cmd || shift));
    if help && !s.editor.ask {
        if !tx.key_repeat() {
            s.editor.nav.help = !s.editor.nav.help;
        }
        return true;
    }
    if s.editor.nav.help {
        if k.key == Key::Escape {
            s.editor.nav.help = false
        }
        return !cmd;
    }
    if k.key == Key::Escape && s.editor.sequence.take().is_some() {
        s.status = "Back to the original frames".into();
        return true;
    }
    if k.key == Key::Escape && s.editor.ask {
        s.editor.ask = false;
        return true;
    }
    if s.editor.ask
        || s.editor.drag.is_some()
        || s.editor.nav.start.is_some()
        || s.editor.nav.panning.is_some()
    {
        return false;
    }
    if k.key == Key::Function(2) || (cmd && !k.mods.alt && ch == Some('r')) {
        if !tx.key_repeat() {
            rename::begin(s, tx)
        }
        return true;
    }
    if cmd {
        if matches!(k.key, Key::Backspace | Key::Delete) {
            if !tx.key_repeat() {
                let r = s.editor.delete_checked();
                report(s, r);
            }
            return true;
        }
        if k.mods.alt {
            if ch == Some('g') {
                let r = s.editor.frame_selected_checked();
                report(s, r);
                return true;
            }
            if ch == Some('k') {
                if !tx.key_repeat() {
                    create_component_action(s);
                }
                return true;
            }
            if ch == Some('m') {
                if !tx.key_repeat() {
                    let r = s.editor.toggle_mask_selection();
                    report(s, r);
                }
                return true;
            }
            if let Some(align) = match ch {
                Some('l') => Some(crate::lettering::TextAlign::Left),
                Some('t') => Some(crate::lettering::TextAlign::Center),
                Some('r') => Some(crate::lettering::TextAlign::Right),
                Some('j') => Some(crate::lettering::TextAlign::Justify),
                _ => None,
            } {
                if !tx.key_repeat() {
                    let r = type_tool::set_align(s, align);
                    report(s, r);
                }
                return true;
            }
            return false;
        }
        if tx.key_repeat() && matches!(ch, Some('g' | 'd' | 'x' | 'v' | 'n' | 'o' | 'e' | 'h' | 'l' | 'k')) {
            return true;
        }
        match ch {
            Some('a') => {
                tx.instant();
                s.editor.select_all();
            }
            Some('c') if shift => layout::copy_css(s, tx),
            Some('c') => copy(s, tx, false),
            Some('x') => copy(s, tx, true),
            Some('v') => paste(s, tx),
            Some('g') => group_action(s, shift),
            Some('n') => choose(s, true),
            Some('d') => {
                let r = s.editor.duplicate_checked();
                report(s, r);
            }
            Some('e') if shift => {
                s.editor.selected_only = s.editor.sel.is_some();
                workspace::switch(s, workspace::Tab::Exports);
            }
            Some('o') if shift => {
                let pack = s.pack().clone();
                let r = s.editor.convert_text_to_outlines(&pack);
                report(s, r);
            }
            Some('k') if shift => {
                place_image_dialog(s);
            }
            Some('h') if shift => {
                let r = s.editor.toggle_hidden_selection();
                report(s, r);
            }
            Some('l') if shift => {
                let r = s.editor.toggle_lock_selection();
                report(s, r);
            }
            Some('\\') => {
                let hide = !s.shell.rail_hidden;
                s.shell.rail_hidden = hide;
                s.editor.nav.inspector = !hide;
            }
            Some('>' | '.') if shift => {
                let r = type_tool::nudge_font_size(s, 2.0);
                report(s, r);
            }
            Some('<' | ',') if shift => {
                let r = type_tool::nudge_font_size(s, -2.0);
                report(s, r);
            }
            Some('[' | '{') => s.editor.arrange(false, true),
            Some(']' | '}') => s.editor.arrange(true, true),
            Some('+' | '=') => s.editor.zoom_middle(1.25),
            Some('-' | '_') => s.editor.zoom_middle(0.8),
            Some('0') => s.editor.zoom_middle(1. / s.editor.z.max(0.001)),
            _ => return false,
        }
        return true;
    }
    if !k.mods.ctrl && !k.mods.logo {
        let base = tx.key_base().or(ch).map(|c| c.to_ascii_lowercase());
        if shift && base == Some('a') {
            if !tx.key_repeat() {
                let result = s.editor.apply_layout_shortcut(k.mods.alt);
                report(s, result);
            }
            return true;
        }
        if shift && base == Some('f') && !k.mods.alt {
            if !tx.key_repeat() {
                let r = s.editor.frame_selected_checked();
                report(s, r);
            }
            return true;
        }
        if k.mods.alt && shift {
            use crate::arrangement::Align::*;
            let action = match base {
                Some('h') => DistributeX,
                Some('v') => DistributeY,
                _ => return false,
            };
            if !tx.key_repeat() {
                layout::apply_align(s, action);
            }
            return true;
        }
        if k.mods.alt && !shift {
            if base == Some('i') {
                if !tx.key_repeat() {
                    let e = &mut s.editor;
                    e.eyedropper = !e.eyedropper;
                    if !e.eyedropper {
                        e.eyedropper_hex = None;
                    }
                    let active = e.eyedropper;
                    report(
                        s,
                        Ok(if active {
                            "Eyedropper active · Click any color on canvas (Esc to cancel)".into()
                        } else {
                            "Eyedropper cancelled".into()
                        }),
                    );
                }
                return true;
            }
            if horizon::capture(s, k, tx) {
                return true;
            }
            use crate::arrangement::Align::*;
            let action = match base {
                Some('a') => Left,
                Some('h') => CenterX,
                Some('d') => Right,
                Some('w') => Top,
                Some('v') => CenterY,
                Some('s') => Bottom,
                _ => return false,
            };
            if !tx.key_repeat() {
                layout::apply_align(s, action);
            }
            return true;
        }
        if shift && base == Some('d') && !k.mods.alt {
            if !tx.key_repeat() {
                s.editor.nav.inspector = !s.editor.nav.inspector;
            }
            return true;
        }
        if shift && base == Some('l') && !k.mods.alt {
            if !tx.key_repeat() {
                s.editor.xray_lint = !s.editor.xray_lint;
                if s.editor.xray_lint {
                    let pack = s.pack().clone();
                    s.editor.refresh_audit_now(&pack);
                    s.editor.audit_muted = false;
                }
            }
            return true;
        }
    }
    if k.mods.ctrl || k.mods.alt || k.mods.logo {
        return false;
    }
    if shift && matches!(k.key, Key::Text(_)) {
        match tx.key_base().or(ch) {
            Some('1' | '!') => {
                s.editor.reset();
                return true;
            }
            Some('2' | '@') => {
                s.editor.zoom_selected();
                return true;
            }
            Some('0' | ')') => {
                s.editor.zoom_middle(1. / s.editor.z.max(0.001));
                return true;
            }
            _ => {}
        }
    }
    if pen::capture(s, k) {
        return true;
    }
    if horizon::capture(s, k, tx) {
        return true;
    }
    let e = &mut s.editor;
    match &k.key {
        Key::Escape => {
            tx.instant();
            if e.eyedropper {
                e.eyedropper = false;
                e.eyedropper_hex = None;
            } else if e.nav.tool != Tool::Move || e.points {
                e.set_tool(Tool::Move);
                e.sel_anchor = None;
            } else if e.current().is_some_and(|t| t.parent(&e.scene).is_some()) {
                e.key_object = None;
                e.enter(true)
            } else {
                e.key_object = None;
                e.select_target(None, false)
            }
        }
        Key::Enter => {
            if !tx.key_repeat() {
                tx.instant();
                e.enter(shift)
            }
        }
        Key::Tab => {
            tx.instant();
            e.sibling(shift)
        }
        Key::Delete | Key::Backspace => {
            if !tx.key_repeat() {
                if e.points && e.sel_anchor.is_some() {
                    let r = e.delete_selected_anchor();
                    report(s, r);
                } else {
                    let r = e.delete_checked();
                    report(s, r);
                }
            }
        }
        Key::Left | Key::Right | Key::Up | Key::Down => {
            if e.sel.is_none() {
                return false;
            }
            let d = if shift { 10. } else { 1. };
            let delta = match k.key {
                Key::Left => [-d, 0.],
                Key::Right => [d, 0.],
                Key::Up => [0., -d],
                _ => [0., d],
            };
            if let Err(err) = e.nudge(delta, tx.key_repeat()) {
                report(s, Err(err))
            }
        }
        Key::Text(_) => match ch {
            Some(' ') => {
                e.nav.space = true;
                e.nav.hover = None;
            }
            Some('s') if e.points && !shift && !cmd && !k.mods.alt => {
                let r = e.toggle_smooth_selected_anchor();
                report(s, r);
            }
            Some('i') if !shift => {
                if !tx.key_repeat() {
                    e.eyedropper = !e.eyedropper;
                    if !e.eyedropper {
                        e.eyedropper_hex = None;
                    }
                    let active = e.eyedropper;
                    report(
                        s,
                        Ok(if active {
                            "Eyedropper active · Click any color on canvas (Esc to cancel)".into()
                        } else {
                            "Eyedropper cancelled".into()
                        }),
                    );
                }
            }
            Some('v') if shift => {
                let r = e.reflect(false);
                report(s, r);
            }
            Some('h') if shift => {
                let r = e.reflect(true);
                report(s, r);
            }
            Some('v') => e.set_tool(Tool::Move),
            Some('a') => e.set_tool(Tool::Direct),
            Some('k') => e.set_tool(Tool::Scale),
            Some('h') => e.set_tool(Tool::Hand),
            Some('r') => e.set_tool(Tool::Rect),
            Some('o') => e.set_tool(Tool::Ellipse),
            Some('l') => e.set_tool(Tool::Line),
            Some('f') => e.set_tool(Tool::Frame),
            Some('p') => e.set_tool(Tool::Pen),
            Some('t') => e.set_tool(Tool::Text),
            Some(d @ '0'..='9') if !shift && e.sel.is_some() && !e.nav.horizon.active() => {
                if !tx.key_repeat() {
                    let opacity = if d == '0' {
                        1.0
                    } else {
                        ((d as u8 - b'0') as f64) * 0.1
                    };
                    let r = e.set_opacity_selection(opacity);
                    report(s, r);
                }
            }
            Some('[' | '{') => e.arrange(false, shift),
            Some(']' | '}') => e.arrange(true, shift),
            Some('+' | '=') => e.zoom_middle(1.25),
            Some('-' | '_') => e.zoom_middle(0.8),
            _ => return false,
        },
        _ => return false,
    }
    true
}

// Shortcuts that remain available from all workspaces.
pub(super) fn global(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    if !(k.mods.cmd || matches!(k.key, Key::Command(_))) || k.mods.alt {
        return false;
    }
    let Some(ch) = shortcut_char(&k.key) else {
        return false;
    };
    if !k.mods.shift
        && let Some(tab) = workspace::shortcut(&ch.to_string())
    {
        workspace::switch(s, tab);
        return true;
    }
    match ch {
        's' if k.mods.shift => project::save_copy(s),
        's' => save(s),
        'o' if !k.mods.shift => choose(s, false),
        'n' => choose(s, true),
        'z' | 'y' if !tx.text_focused() => { tx.instant(); s.history(k.mods.shift || ch == 'y'); },
        'e' if k.mods.shift => workspace::switch(s, workspace::Tab::Exports),
        'e' if canvas(s) => export(s),
        _ => return false,
    }
    true
}

impl Editor {
    fn geometry(&self, r: Rect) -> [f32; 4] {
        let [px, py] = self.pan;
        [
            px + r.x0 as f32 * self.z,
            py + r.y0 as f32 * self.z,
            (r.width() as f32 * self.z).max(1.),
            (r.height() as f32 * self.z).max(1.),
        ]
    }
    pub(in crate::view) fn selection_name(&self) -> Option<String> {
        if let Some(Group(id)) = self.current() {
            return Some(Group(id).name(&self.scene));
        }
        None
    }
    fn hover_name(&self) -> Option<String> {
        let target = self.nav.hover_target()?;
        let path = target.path(&self.scene);
        if path.is_empty() {
            return None;
        }
        Some(
            path.iter()
                .map(|p| p.name(&self.scene))
                .collect::<Vec<_>>()
                .join("  /  "),
        )
    }
}
pub(super) fn hover_overlay(mut stage: El, e: &Editor) -> El {
    if let Some((a, b)) = e.nav.placing_line
        && e.nav.tool == Tool::Line
    {
        let r = Rect::new(a[0], a[1], b[0], b[1]).abs();
        let [x, y, w, h] = e.geometry(r);
        let sx0 = e.pan[0] + a[0] as f32 * e.z - x;
        let sy0 = e.pan[1] + a[1] as f32 * e.z - y;
        let sx1 = e.pan[0] + b[0] as f32 * e.z - x;
        let sy1 = e.pan[1] + b[1] as f32 * e.z - y;
        let curve = rune::Path::from_svg(&format!("M{sx0:.2} {sy0:.2}L{sx1:.2} {sy1:.2}"));
        let len = (b[0] - a[0]).hypot(b[1] - a[1]);
        return stage
            .child(
                rune::canvas(Shape::new().stroke_path(&curve, 2.0, LineCap::Round, c(BLUE)))
                    .absolute(x, y)
                    .size(w.max(2.), h.max(2.)),
            )
            .child(
                mono(format!("{len:.0} px"), 12., INK)
                    .absolute(x, y + h + 6.)
                    .fill(c(0x175eac))
                    .px(6.)
                    .py(3.)
                    .radius(4.),
            );
    }
    if let Some(r) = e.nav.placing {
        let [x, y, w, h] = e.geometry(r);
        let mut draw = el().absolute(x, y).size(w, h).border(1.5, c(BLUE));
        if e.nav.tool == Tool::Ellipse {
            let path = kurbo::Ellipse::new(
                ((w / 2.) as f64, (h / 2.) as f64),
                ((w / 2.) as f64, (h / 2.) as f64),
                0.,
            )
            .to_path(0.1);
            let curve = rune::Path::from_svg(&path.to_svg());
            draw = draw.child(
                rune::canvas(Shape::new().stroke_path(&curve, 1.5, LineCap::Round, c(BLUE)))
                    .size(w, h),
            );
        }
        return stage.child(draw).child(
            mono(format!("{:.0} × {:.0}", r.width(), r.height()), 12., INK)
                .absolute(x, y + h + 6.)
                .fill(c(0x175eac))
                .px(6.)
                .py(3.)
                .radius(4.),
        );
    }
    if e.drag.is_some() || e.nav.help || e.ask || e.nav.hand() {
        return stage;
    }
    let Some(hover) = e.nav.hover_target() else {
        return stage;
    };
    let ids = hover.ids(&e.scene);
    let Some(r) = bounds(&e.scene, &ids) else {
        return stage;
    };
    let [x, y, w, h] = e.geometry(r);
    let locked = e.is_locked(ids[0]);
    let color = if locked {
        0xf9c481
    } else {
        match hover {
            Group(_) => 0xa78bfa,
            Layer(id) if e.scene.nodes[*id].is_frame() => 0x38bdf8,
            Layer(id) if e.scene.nodes[*id].text.is_some() => 0x38d9c0,
            Layer(_) => BLUE,
        }
    };
    let glow_alpha = if locked { 0.2 } else { 0.24 };
    stage = stage.child(
        el().key("hover-glow")
            .absolute(x - 4., y - 4.)
            .size(w.max(1.) + 8., h.max(1.) + 8.)
            .radius(4.)
            .border(3., c(color).alpha(glow_alpha)),
    );
    match hover {
        Group(_) => {
            stage = stage.child(
                el().key("hover-outline")
                    .absolute(x - 1.5, y - 1.5)
                    .size(w.max(1.) + 3., h.max(1.) + 3.)
                    .border(1.5, c(color))
                    .border_dash(5.0, 3.5),
            );
        }
        Layer(id) if e.scene.nodes[*id].is_frame() => {
            stage = stage.child(
                el().key("hover-outline")
                    .absolute(x - 1.5, y - 1.5)
                    .size(w.max(1.) + 3., h.max(1.) + 3.)
                    .border(1.5, c(color)),
            );
        }
        Layer(id) if e.scene.nodes[*id].text.is_some() => {
            stage = stage
                .child(
                    el().key("hover-outline")
                        .absolute(x - 1., y - 1.)
                        .size(w.max(1.) + 2., h.max(1.) + 2.)
                        .border(1., c(color)),
                )
                .child(
                    el().key("hover-text-baseline")
                        .absolute(x, y + h.max(1.) + 1.5)
                        .size(w.max(2.), 1.5)
                        .fill(c(color).alpha(0.9)),
                );
        }
        Layer(id) => {
            let draw = e.scene.nodes[*id].rune_path(e.z as f64);
            stage = stage.child(
                rune::canvas(Shape::new().stroke_path(&draw, 1.75, LineCap::Round, c(color)))
                    .key("hover-outline")
                    .absolute(x, y)
                    .size(w.max(1.), h.max(1.)),
            );
        }
    }
    // Frames already display their own clickable/renameable title above the top edge;
    // avoid covering it with a blue hover pill that blocks double-click rename.
    if matches!(hover, Layer(id) if e.scene.nodes[*id].is_frame()) {
        return stage;
    }
    let text = hover.describe(&e.scene);
    let width = (text.chars().count() as f32 * 7.5 + 22.)
        .clamp(82., 238.)
        .min(e.viewport[0].max(80.) - 12.);
    let left = x.clamp(6., (e.viewport[0] - width - 6.).max(6.));
    let top = if y > 32. {
        y - 27.
    } else {
        (y + h + 6.).clamp(6., (e.viewport[1] - 30.).max(6.))
    };
    stage.child(
        label(text, 12., 600., 0x081b2a)
            .key("hover-label")
            .absolute(left, top)
            .w(width)
            .h(22.)
            .px(8.)
            .py(3.)
            .fill(c(color))
            .radius(4.)
            .truncate(),
    )
}
pub(super) fn foot(s: &State) -> El {
    let e = &s.editor;
    let hovered = e
        .hover_name()
        .filter(|_| !e.ask && !e.nav.help && !e.nav.hand());
    let active = e.nav.tool != Tool::Move || e.nav.space;
    let msg = if let Some(tip) = e.nav.hint {
        tip.into()
    } else if e.nav.typing.is_some() {
        "Edit text  ·  Enter to apply  ·  Shift Enter for a new line  ·  Esc cancels".into()
    } else if e.nav.tool == Tool::Text {
        "Text  ·  Click to place or edit text  ·  Esc cancels".into()
    } else if e.nav.tool == Tool::Pen {
        "Pen  ·  Click for corners or drag curves  ·  Return to close  ·  Esc cancels".into()
    } else if e.nav.tool == Tool::Direct {
        "Direct select  ·  Click any nested layer or path points  ·  Esc returns to Move".into()
    } else if active {
        if e.nav.hand() {
            "Hand  ·  Drag to pan".into()
        } else {
            format!(
                "{}  ·  Click or drag to draw  ·  Shift constrains  ·  Esc cancels",
                e.nav.tool.title()
            )
        }
    } else if let Some(name) = hovered.as_ref() {
        name.clone()
    } else {
        s.status.clone()
    };
    let color = if active || hovered.is_some() || e.nav.hint.is_some() {
        BLUE
    } else if matches!(s.tone, Tone::Bad) {
        FAIL
    } else {
        DIM
    };
    let mut bar = row()
        .h(32.)
        .center_y()
        .gap(8.)
        .px(14.)
        .fill(c(BG))
        .child(label(msg, 12., 500., color).grow(1.).min_w(0.).truncate());
    // Quiet bottom audit pill: appears only once idle with actionable items; never blocks canvas.
    if !e.interacting()
        && !e.audit_muted
        && let Some(rep) = e.audit_report.as_ref()
        && !rep.findings.is_empty()
    {
        let total = rep.findings.len();
        let idx = e.audit_index.min(total - 1);
        let finding = rep.findings[idx].clone();
        let is_err = finding.severity == crate::lint::Severity::Error;
        let dot_col = if is_err { 0xff5a5f } else { 0xf5b942 };
        let short_msg = if total > 1 {
            format!("{}/{} · {}", idx + 1, total, finding.message)
        } else {
            finding.message.clone()
        };
        let target_id = finding.primary;
        let frame_for_wip = target_id.and_then(|id| crate::lint::owning_frame(&e.scene, id));
        let mut pill = row()
            .key("audit-foot-pill")
            .h(24.)
            .center_y()
            .gap(5.)
            .px(8.)
            .radius(6.)
            .fill(c(0x21242b))
            .border(1., c(dot_col).alpha(0.45))
            .child(el().size(6., 6.).radius(3.).fill(c(dot_col)))
            .child(
                el().key("audit-jump")
                    .role("button")
                    .label("Select issue layer")
                    .focusable(true)
                    .max_w((e.viewport[0] * 0.34).clamp(120., 300.))
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        tx.instant();
                        if let Some(id) = target_id
                            && s.editor.scene.nodes.contains_key(id)
                        {
                            s.editor.select_ids(vec![id]);
                            s.editor.zoom_selected();
                        }
                    })
                    .child(label(short_msg, 11.5, 500., INK).truncate()),
            );
        if finding.fixable {
            let f_clone = finding.clone();
            pill = pill.child(
                el().key("audit-fix")
                    .role("button")
                    .label("Auto-fix issue")
                    .focusable(true)
                    .h(19.)
                    .px(6.)
                    .center()
                    .radius(4.)
                    .fill(c(0x243b55))
                    .hover(c(0x2f4f73))
                    .on_press(move |s: &mut State| fix_finding_action(s, f_clone.clone()))
                    .child(label("Fix", 11., 600., 0xcce4ff)),
            );
        }
        if let Some(tid) = target_id {
            pill = pill.child(
                el().key("audit-3pct")
                    .role("button")
                    .label("Mark intentional 3% break")
                    .focusable(true)
                    .h(19.)
                    .px(5.)
                    .center()
                    .radius(4.)
                    .fill(c(0x2f2544))
                    .hover(c(0x3e3159))
                    .on_press(move |s: &mut State| mark_declared_break_action(s, tid))
                    .child(label("Deliberate", 10.5, 600., 0xdac8ff)),
            );
        }
        if let Some(fid) = frame_for_wip {
            pill = pill.child(
                el().key("audit-wip")
                    .role("button")
                    .label("Mark frame as WIP")
                    .focusable(true)
                    .h(19.)
                    .px(5.)
                    .center()
                    .radius(4.)
                    .fill(c(0x2a2f38))
                    .hover(c(HOVER))
                    .on_press(move |s: &mut State| toggle_frame_draft_action(s, fid))
                    .child(label("WIP", 10.5, 560., DIM)),
            );
        }
        if total > 1 {
            pill = pill.child(
                el().key("audit-next")
                    .role("button")
                    .label("Next audit issue")
                    .focusable(true)
                    .h(19.)
                    .px(5.)
                    .center()
                    .radius(4.)
                    .hover(c(HOVER))
                    .on_press(move |s: &mut State| {
                        let len = s
                            .editor
                            .audit_report
                            .as_ref()
                            .map_or(0, |r| r.findings.len());
                        if len > 0 {
                            s.editor.audit_index = (s.editor.audit_index + 1) % len;
                        }
                    })
                    .child(label("›", 13., 600., DIM)),
            );
        }
        bar = bar.child(pill);
    }
    let xray_label = if e.xray_lint {
        match e.audit_report.as_ref() {
            Some(r) if !r.findings.is_empty() => format!("X-Ray · {}", r.findings.len()),
            _ => "X-Ray · On".into(),
        }
    } else {
        "X-Ray".into()
    };
    bar.child(
        button(
            "xray-toggle",
            &xray_label,
            if e.xray_lint { Kind::Selected } else { Kind::Plain },
            true,
            |s| {
                s.editor.xray_lint = !s.editor.xray_lint;
                if s.editor.xray_lint {
                    let pack = s.pack().clone();
                    s.editor.refresh_audit_now(&pack);
                    s.editor.audit_muted = false;
                }
            },
        )
        .h(24.)
        .px(8.),
    )
    .child(
        action(
            "shortcut-guide",
            if cfg!(target_os = "macos") { "⌘/" } else { "Ctrl /" },
            |s| {
                s.editor.nav.help = !s.editor.nav.help;
                s.editor.nav.hover = None;
            },
        )
        .h(24.)
        .px(8.),
    )
}

/// How long the pointer rests on a layer row before the canvas shows that layer.
pub(super) const LIST_REST: std::time::Duration = std::time::Duration::from_millis(80);

pub(super) fn list_hover(e: &mut Editor, item: &Target, over: bool, tx: &mut Tx) {
    if over {
        e.nav.listed = Some(item.clone());
    } else if e.nav.listed.as_ref() == Some(item) {
        e.nav.listed = None;
    }
    tx.instant();
}

#[cfg(test)]
thread_local! {
    pub(super) static LISTS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static ROWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(super) fn layer_tree(s: &State, mut list: El) -> El {
    #[cfg(test)]
    LISTS_BUILT.with(|n| n.set(n.get() + 1));
    let e = &s.editor;
    let mut children: HashMap<Option<Target>, Vec<Target>> = HashMap::new();
    let mut seen = HashSet::new();
    let mut names = HashMap::new();
    // Keep the order shown in the document, once per parent. Groups are not
    // painted nodes, and some of their children can be separated in paint order.
    for &id in e.scene.order.iter().rev() {
        let n = &e.scene.nodes[id];
        let mut parent = n.parent.map(Layer);
        for g in &n.groups {
            let item = Group(g.id.clone());
            if seen.insert(item.clone()) {
                names.insert(item.clone(), g.name.clone());
                children.entry(parent).or_default().push(item.clone());
            }
            parent = Some(item);
        }
        children.entry(parent).or_default().push(Layer(id));
    }
    let mut items = children
        .remove(&None)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|item| (item, 0))
        .collect::<Vec<_>>();
    let current = e.current();
    // Only what the canvas points at. Rune lights the row under the pointer without a rebuild.
    let hovered = e.nav.hover.as_ref();
    let hover_path = hovered.map(|t| t.path(&e.scene)).unwrap_or_default();
    let selected = e.selection().into_iter().collect::<HashSet<_>>();
    // Precompute primary/master instance per component in O(N) instead of O(N^2) per row.
    let mut master_of: HashMap<&str, Id> = HashMap::with_capacity(e.scene.components.len());
    for &oid in &e.scene.order {
        if let Some(inst) = e.scene.nodes.get(oid).and_then(|n| n.instance.as_ref()) {
            master_of.entry(inst.component_id.as_str()).or_insert(oid);
        }
    }
    while let Some((item, depth)) = items.pop() {
        let nested = children.remove(&Some(item.clone())).unwrap_or_default();
        let collapsed = e.nav.collapsed.contains(&item);
        let expandable = !nested.is_empty();
        if !collapsed {
            items.extend(nested.into_iter().rev().map(|child| (child, depth + 1)));
        }
        let (suffix, name, member, pigment) = match &item {
            Layer(id) => {
                let n = &e.scene.nodes[*id];
                (
                    format!("{id:?}"),
                    n.label().to_owned(),
                    selected.contains(id),
                    Some(hexc(s.pack().palette.get(&n.fill).unwrap_or(&n.fill))),
                )
            }
            Group(id) => (
                id.clone(),
                names.remove(&item).unwrap_or_default(),
                false,
                None,
            ),
        };
        let chosen = current.as_ref() == Some(&item) || (member && current.is_none());
        let over = hovered == Some(&item);
        let container = matches!(item, Group(_)) || item.frame(&e.scene);
        let key = if matches!(item, Group(_)) {
            format!("group-{suffix}")
        } else {
            format!("layer-{suffix}")
        };
        let fill = if chosen {
            0x283c58
        } else if over {
            0x203345
        } else if member {
            0x1b2735
        } else {
            PANEL
        };
        let ink = if over || hover_path.contains(&item) {
            BLUE
        } else if chosen || container || member {
            INK
        } else {
            DIM
        };
        // Each row is kept until something it shows changes, so an edit builds one row, not all.
        let version = workspace::hash_with(|h| {
            use std::hash::Hash;
            (s.tab_id, &item, &name, depth, collapsed, expandable, fill, ink, chosen).hash(h);
            (container, s.shell.prefs.compact_layers).hash(h);
            pigment.map(|p| [p.r, p.g, p.b, p.a].map(f32::to_bits)).hash(h);
            if let Layer(id) = &item {
                let n = &e.scene.nodes[*id];
                workspace::hash_look(n, h);
                n.instance.as_ref().is_some_and(|i| master_of.get(i.component_id.as_str()) == Some(id)).hash(h);
            }
        });
        let build_row = || {
        #[cfg(test)]
        ROWS_BUILT.with(|n| n.set(n.get() + 1));
        let target = item.clone();
        let pick = item.clone();
        let inside = item.clone();
        let context = item.clone();
        let mut line = row()
            .ml(depth.min(5) as f32 * 8.)
            .h(if s.shell.prefs.compact_layers{26.}else{32.})
            .px(5.)
            .gap(5.)
            .center_y()
            .radius(5.)
            .fill(c(fill))
            .hover(c(if chosen { 0x314967 } else { 0x203345 }))
            .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
            .role("button")
            .label(&name)
            // The outline on the canvas waits until the pointer rests, so a sweep costs nothing.
            .hover_delays(LIST_REST, LIST_REST)
            .on_hover_change(move |s: &mut State, over, tx| {
                list_hover(&mut s.editor, &target, over, tx)
            })
            .on_press(move |s: &mut State, tx: &mut Tx| {
                tx.instant();
                s.editor.select_list_row(pick.clone(), tx.mods());
            })
            .on_secondary_press(move|s:&mut State,p,tx|{
                tx.instant();
                if s.editor.interacting(){return}
                let selected=s.editor.selection();
                if !context.ids(&s.editor.scene).iter().all(|id|selected.contains(id)) {
                    s.editor.select_target(Some(context.clone()),false);
                }
                navigation::context(s,[p.x,p.y],tx);
            })
            .on_double_press(move |s: &mut State, tx: &mut Tx| {
                tx.instant();
                s.editor.select_target(Some(inside.clone()), false);
                rename::begin(s, tx);
            });
        if expandable {
            let group = item.clone();
            line = line.child(
                el().key(format!("fold-{suffix}"))
                    .role("button")
                    .label(if collapsed { "Expand" } else { "Collapse" })
                    .focusable(true)
                    .center()
                    .radius(5.)
                    .hover(c(HOVER))
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        tx.instant();
                        let closed = &mut s.editor.nav.collapsed;
                        if !closed.remove(&group) {
                            closed.insert(group.clone());
                        }
                    })
                    .child(label(if collapsed { "›" } else { "⌄" }, 13., 500., INK))
                    .px(3.)
                    .w(17.)
                    .h(22.),
            );
        }
        let row_meta = match &item {
            Layer(id) => {
                let id = *id;
                let node = &e.scene.nodes[id];
                let is_inst = node.instance.is_some();
                let is_slot = node.slot_id.is_some();
                let is_dim_part = node.part_id.is_some() && !is_inst && !is_slot;
                Some((id, node.hidden, node.locked, is_inst, is_slot, is_dim_part))
            }
            Group(_) => None,
        };
        let label_ink = if row_meta.is_some_and(|(_, hidden, _, _, _, _)| hidden) {
            0x5d646d
        } else if row_meta.is_some_and(|(_, _, _, is_inst, _, _)| is_inst) {
            0xb28cff
        } else if row_meta.is_some_and(|(_, _, _, _, is_slot, _)| is_slot) {
            0xdac8ff
        } else if row_meta.is_some_and(|(_, _, _, _, _, is_dim_part)| is_dim_part) {
            0x848d99
        } else {
            ink
        };
        // Crisp Figma-grade Layer Tree type glyphs (# Frame, Auto Layout, violet ❖/◇ Component, T Text, Image, Shape).
        match &item {
            Layer(id) => {
                let node = &e.scene.nodes[*id];
                if let Some(inst) = &node.instance {
                    let is_master = master_of.get(inst.component_id.as_str()) == Some(id);
                    line = line.child(chrome::glyph_sized(
                        if is_master { chrome::COMPONENTS } else { chrome::DIAMOND },
                        0xb28cff,
                        13.,
                    ));
                } else if node.is_frame() {
                    if let Some(flow) = &node.flow {
                        let flow_svg = match flow.axis {
                            crate::arrangement::Axis::Horizontal => chrome::COLUMNS,
                            crate::arrangement::Axis::Vertical => chrome::ROWS,
                        };
                        line = line.child(chrome::glyph_sized(flow_svg, label_ink, 13.));
                    } else {
                        line = line.child(chrome::glyph_sized(chrome::FRAME, label_ink, 14.));
                    }
                } else if node.is_mask {
                    line = line.child(label("◐", 12.5, 650., 0x6ce3ad).w(14.));
                } else if node.text.is_some() {
                    line = line.child(chrome::glyph_sized(chrome::LETTER, label_ink, 13.));
                } else if node.image.is_some() {
                    line = line.child(chrome::glyph_sized(chrome::IMAGES, label_ink, 14.));
                } else {
                    let svg = match node.name.as_str() {
                        "Circle" => chrome::CIRCLE,
                        "Triangle" => chrome::TRIANGLE,
                        "Diamond" => chrome::DIAMOND,
                        "Path" => chrome::NIB,
                        _ => chrome::RECTANGLE,
                    };
                    line = line.child(chrome::glyph_sized(svg, label_ink, 13.));
                    if let Some(color) = pigment {
                        line = line.child(
                            el().size(7., 7.)
                                .border(1., c(0x525c68))
                                .radius(2.)
                                .fill(color),
                        );
                    }
                }
            }
            Group(_) => {
                line = line.child(
                    el().size(13., 13.)
                        .border(1., c(ink))
                        .radius(2.)
                        .px(3.)
                        .center_y()
                        .child(el().size(6., 6.).border(1., c(ink)).radius(1.)),
                );
            }
        }
        let mut title = label(name.clone(), 13., if container { 600. } else { 475. }, label_ink)
            .grow(1.)
            .min_w(0.)
            .truncate();
        if label_ink == ink {
            title = title.group_color(c(BLUE));
        }
        let mut row_el = line.child(title);
        if row_meta.is_some_and(|(_, _, _, _, is_slot, _)| is_slot) {
            row_el = row_el.child(
                label("Slot", 10., 600., 0xd5c4ff)
                    .px(4.)
                    .py(1.)
                    .radius(3.)
                    .fill(c(0x30264a)),
            );
        }
        if let Some((id, _, _, _, _, _)) = row_meta {
            let n = &e.scene.nodes[id];
            if n.explore {
                row_el = row_el.child(
                    label("Explore", 9.5, 600., 0xffb38a)
                        .px(4.)
                        .py(1.)
                        .radius(3.)
                        .fill(c(0x3e261c)),
                );
            } else if n.is_frame()
                && let Some(kind) = crate::lint::frame_draft_kind_fast(n, expandable)
            {
                let txt = if kind == crate::lint::DraftKind::Explicit {
                    "WIP"
                } else {
                    "WIP·"
                };
                row_el = row_el.child(
                    label(txt, 9.5, 600., 0xb8c0cc)
                        .px(4.)
                        .py(1.)
                        .radius(3.)
                        .fill(c(0x2a2f38)),
                );
            } else if n.declared_break.is_some()
                || n.instance
                    .as_ref()
                    .is_some_and(|i| i.declared_break.is_some())
            {
                row_el = row_el.child(
                    label("Delib", 9.5, 600., 0xd5c4ff)
                        .px(4.)
                        .py(1.)
                        .radius(3.)
                        .fill(c(0x362952)),
                );
            }
        }
        if let Some((id, hidden, locked, _, _, _)) = row_meta {
            let mut lck = el()
                .key(format!("lock-{suffix}"))
                .role("button")
                .label(if locked { "Unlock layer" } else { "Lock layer" })
                .size(20., 20.)
                .center()
                .radius(4.)
                .hover(c(HOVER))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.instant();
                    let mut next = s.editor.scene.clone();
                    if let Some(n) = next.nodes.get_mut(id) {
                        n.locked = !n.locked;
                        let msg = if n.locked { "Locked layer" } else { "Unlocked layer" };
                        let old = std::mem::replace(&mut s.editor.scene, next);
                        s.editor.record(old);
                        report(s, Ok(msg.into()));
                    }
                })
                .child(chrome::glyph_sized(
                    if locked { chrome::LOCK } else { chrome::UNLOCK },
                    if locked { 0xff9f68 } else { DIM },
                    13.,
                ));
            if !locked {
                lck = lck.group_opacity(0.0, 1.0);
            }
            let mut vis = el()
                .key(format!("vis-{suffix}"))
                .role("button")
                .label(if hidden { "Show layer" } else { "Hide layer" })
                .size(20., 20.)
                .center()
                .radius(4.)
                .hover(c(HOVER))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.instant();
                    let mut next = s.editor.scene.clone();
                    if let Some(n) = next.nodes.get_mut(id) {
                        n.hidden = !n.hidden;
                        let label = if n.hidden { "Hidden" } else { "Visible" };
                        let res = s.editor.commit_scene(next).map(|_| format!("Layer {label}"));
                        report(s, res);
                    }
                })
                .child(chrome::glyph_sized(
                    chrome::EYE,
                    if hidden { 0x5d646d } else { DIM },
                    13.,
                ));
            if !hidden {
                vis = vis.group_opacity(0.0, 1.0);
            }
            row_el = row_el.hover_group().child(lck).child(vis);
        }
        row_el
        };
        list = list.child(rune::memo(key, version, build_row));
    }
    list
}

pub(in crate::view) fn create_component_action(s: &mut State) {
    let Some(id) = s.editor.sel else {
        report(s, Err("Select a frame to create a component".into()));
        return;
    };
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let res = crate::components::create_from_frame(&mut next, id, None, &pack).and_then(|(cid, inst)| {
        let name = crate::components::find_component(&next, &cid)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| cid.clone());
        s.editor.commit_scene(next)?;
        s.editor.select_ids(vec![inst]);
        Ok(format!("Created component ❖ {name}"))
    });
    report(s, res);
}

pub(super) fn insert_component_action(s: &mut State, comp_id: String) {
    let pack = s.pack().clone();
    let [cx, cy] = s.editor.point(s.editor.viewport[0] * 0.5, s.editor.viewport[1] * 0.5);
    let mut next = s.editor.scene.clone();
    let (w, h) = crate::components::find_component(&next, &comp_id)
        .map(|c| {
            let b = c.template[0].node.bounds();
            (b.width(), b.height())
        })
        .unwrap_or((200.0, 80.0));
    let res = crate::components::insert_instance(
        &mut next,
        &comp_id,
        (cx - w * 0.5).round(),
        (cy - h * 0.5).round(),
        None,
        std::collections::BTreeMap::new(),
        &pack,
    )
    .and_then(|inst_id| {
        s.editor.commit_scene(next)?;
        s.editor.select_ids(vec![inst_id]);
        Ok("Inserted component instance".into())
    });
    report(s, res);
}

pub(super) fn set_component_prop_action(
    s: &mut State,
    id: Id,
    prop_name: String,
    value: crate::components::PropValue,
) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let mut map = std::collections::BTreeMap::new();
    map.insert(prop_name.clone(), value);
    let res = crate::components::set_instance_props(&mut next, id, map, None, &pack).and_then(|_| {
        s.editor.commit_scene(next)?;
        Ok(format!("Updated {prop_name}"))
    });
    report(s, res);
}

pub(super) fn push_overrides_action(s: &mut State, id: Id) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let res = crate::components::push_overrides_to_master(&mut next, id, &pack).and_then(|n| {
        if n == 0 {
            return Ok("No overrides to push".into());
        }
        s.editor.commit_scene(next)?;
        Ok(format!("Pushed {n} override{} to master", plural(n)))
    });
    report(s, res);
}

pub(super) fn reset_instance_action(s: &mut State, id: Id) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let res = crate::components::reset_instance(&mut next, id, &pack).and_then(|_| {
        s.editor.commit_scene(next)?;
        Ok("Reset component overrides".into())
    });
    report(s, res);
}

pub(super) fn detach_instance_action(s: &mut State, id: Id) {
    let mut next = s.editor.scene.clone();
    let res = crate::components::detach_instance(&mut next, id).and_then(|_| {
        s.editor.commit_scene(next)?;
        Ok("Detached component instance".into())
    });
    report(s, res);
}

pub(in crate::view) fn fix_finding_action(s: &mut State, finding: crate::lint::Finding) {
    let pack = s.pack().clone();
    let opts = s.editor.lint_options(&pack, false);
    let mut next = s.editor.scene.clone();
    let res = crate::lint::apply_fix(&mut next, &pack, &finding, &opts).and_then(|msg| {
        s.editor.commit_scene(next)?;
        s.editor.refresh_audit_now(&pack);
        Ok(msg)
    });
    report(s, res);
}

pub(in crate::view) fn mark_declared_break_action(s: &mut State, id: Id) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let Some(n) = next.nodes.get_mut(id) else {
        return;
    };
    let name = n.label().to_owned();
    n.declared_break = Some("Intentional 3% break".into());
    let res = s.editor.commit_scene(next).map(|_| {
        s.editor.refresh_audit_now(&pack);
        format!("Marked '{name}' as intentional 3% break")
    });
    report(s, res);
}

pub(in crate::view) fn clear_declared_break_action(s: &mut State, id: Id) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let Some(n) = next.nodes.get_mut(id) else {
        return;
    };
    let name = n.label().to_owned();
    n.declared_break = None;
    if let Some(inst) = n.instance.as_mut() {
        inst.declared_break = None;
    }
    let res = s.editor.commit_scene(next).map(|_| {
        s.editor.refresh_audit_now(&pack);
        format!("Cleared 3% break on '{name}'")
    });
    report(s, res);
}

pub(in crate::view) fn toggle_frame_draft_action(s: &mut State, id: Id) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let Some(n) = next.nodes.get_mut(id) else {
        return;
    };
    let name = n.label().to_owned();
    n.draft = !n.draft;
    let now_draft = n.draft;
    let res = s.editor.commit_scene(next).map(|_| {
        s.editor.refresh_audit_now(&pack);
        if now_draft {
            format!("Marked '{name}' as WIP (audit quiet)")
        } else {
            format!("Marked '{name}' as Ready")
        }
    });
    report(s, res);
}

pub(in crate::view) fn set_frame_class_action(
    s: &mut State,
    id: Id,
    fc: crate::components::FrameClass,
) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let Some(n) = next.nodes.get_mut(id) else {
        return;
    };
    let name = n.label().to_owned();
    n.frame_class = Some(fc);
    let kind_str = match fc {
        crate::components::FrameClass::Message => "Message",
        crate::components::FrameClass::Reading => "Reading",
    };
    let res = s.editor.commit_scene(next).map(|_| {
        s.editor.refresh_audit_now(&pack);
        format!("Set '{name}' to {kind_str} frame")
    });
    report(s, res);
}

pub(super) fn toggle_slot_action(s: &mut State, id: Id) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let res = crate::components::toggle_slot(&mut next, id, &pack).and_then(|on| {
        s.editor.commit_scene(next)?;
        Ok(if on { "Marked frame as open slot" } else { "Removed slot" }.into())
    });
    report(s, res);
}

pub(super) fn reset_slot_action(s: &mut State, id: Id) {
    let pack = s.pack().clone();
    let mut next = s.editor.scene.clone();
    let res = crate::components::reset_slot(&mut next, id, &pack).and_then(|n| {
        s.editor.commit_scene(next)?;
        Ok(format!("Reset slot (cleared {n} layer{})", plural(n)))
    });
    report(s, res);
}

pub(in crate::view) fn insert_vessel_action(s: &mut State, vessel_id: &'static str, title: &'static str) {
    let pack = s.pack().clone();
    let origin = if s.editor.scene.order.is_empty() {
        (0.0, 0.0)
    } else {
        let b = s.editor.scene.export_bounds();
        ((b.x1 + 160.0).round(), b.y0.round())
    };
    let mut next = s.editor.scene.clone();
    let res = crate::vessels::instantiate_vessel(
        &mut next,
        &pack,
        vessel_id,
        origin,
        Default::default(),
    )
    .and_then(|created| {
        s.editor.commit_scene(next)?;
        if let Some(&first) = created.first() {
            s.editor.select_ids(vec![first]);
            s.editor.zoom_selected();
        }
        Ok(format!("Inserted {title}"))
    });
    report(s, res);
}

pub(super) fn components_rail(s: &State, mut list: El) -> El {
    let e = &s.editor;
    if e.scene.components.is_empty() {
        list = list
            .child(
                label("No components yet", 13., 580., INK)
                    .pt(6.),
            )
            .child(
                label(
                    "Select a frame and press ⌥⌘K to turn it into a reusable component with props, slots, and overrides.",
                    12.,
                    460.,
                    DIM,
                )
                .w_full()
                .wrap(),
            )
            .child(
                button(
                    "rail-create-component",
                    "Create from frame",
                    Kind::Plain,
                    e.sel.is_some_and(|id| e.scene.nodes.get(id).is_some_and(|n| n.is_frame() && n.instance.is_none())),
                    create_component_action,
                )
                .h(30.),
            );
    } else {
        for comp in &e.scene.components {
            let count = crate::components::instance_count(&e.scene, &comp.id);
            let cid = comp.id.clone();
            let meta = match (&comp.code_link, comp.frame_class) {
                (Some(link), _) => format!("rev {} · {count}× · {}", comp.rev, link.export_name),
                (None, Some(crate::components::FrameClass::Message)) => {
                    format!("rev {} · {count}× · message", comp.rev)
                }
                (None, Some(crate::components::FrameClass::Reading)) => {
                    format!("rev {} · {count}× · reading", comp.rev)
                }
                _ => format!("rev {} · {count}×", comp.rev),
            };
            list = list.child(
                col()
                    .key(format!("comp-row-{}", comp.id))
                    .px(8.)
                    .py(8.)
                    .gap(5.)
                    .radius(8.)
                    .fill(c(RAISED))
                    .border(1., c(EDGE))
                    .child(
                        row()
                            .center_y()
                            .gap(4.)
                            .child(label(format!("❖ {}", comp.name), 13., 600., 0xc7afff).grow(1.).min_w(0.).truncate())
                            .child(
                                button(
                                    format!("comp-insert-{}", comp.id),
                                    "+ Insert",
                                    Kind::Plain,
                                    true,
                                    move |s| insert_component_action(s, cid.clone()),
                                )
                                .h(24.)
                                .px(7.),
                            ),
                    )
                    .child(mono(meta, 11., DIM).truncate()),
            );
        }
    }

    // Curated structural Vessels (Wave 8) — 1-click token-bound templates.
    list = list
        .child(el().h(1.).w_full().fill(c(EDGE)).my(4.))
        .child(heading("Vessels").px(2.));
    for (vid, title, role) in [
        ("vessel-message-frame", "Message Frame", "claim"),
        ("vessel-reading-frame", "Reading Frame", "table"),
        ("vessel-small-multiples", "Small Multiples", "chart"),
        ("vessel-brand-specimen", "Brand Specimen", "tokens"),
        ("deck-pacing-sequence", "6-Slide Deck", "paced"),
    ] {
        list = list.child(
            row()
                .key(format!("vessel-insert-{vid}"))
                .h(28.)
                .px(8.)
                .gap(6.)
                .center_y()
                .radius(6.)
                .continuous_corners()
                .hover(c(HOVER))
                .press_scale(0.96)
                .focusable(true)
                .role("button")
                .label(format!("Insert {title} vessel"))
                .on_press(move |s: &mut State| insert_vessel_action(s, vid, title))
                .child(label(title, 12., 540., INK).grow(1.).min_w(0.).truncate())
                .child(mono(role, 10., DIM)),
        );
    }
    list
}

#[cfg(test)]
mod tests;
