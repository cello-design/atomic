use std::collections::{HashMap, HashSet};

use kurbo::{BezPath, Rect, Shape as _};
use serde::{Deserialize, Serialize};
use taffy::TaffyTree;

use crate::scene::{Group, Id, Node, Scene};

const MAX_FLOW_LENGTH: f64 = 4096.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Axis {
    Horizontal,
    Vertical,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Cross {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Justify {
    #[default]
    Start,
    Center,
    End,
    SpaceBetween,
}

fn is_default_justify(j: &Justify) -> bool {
    *j == Justify::Start
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Flow {
    pub axis: Axis,
    pub gap: f64,
    pub padding: f64,
    pub align: Cross,
    pub hug: bool,
    #[serde(default, skip_serializing_if = "is_default_justify")]
    pub justify: Justify,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub wrap: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub padding_sides: Option<[f64; 4]>,
}

impl Default for Flow {
    fn default() -> Self {
        Self {
            axis: Axis::Horizontal,
            gap: 16.0,
            padding: 24.0,
            align: Cross::Center,
            hug: true,
            justify: Justify::Start,
            wrap: false,
            padding_sides: None,
        }
    }
}

impl Flow {
    pub(crate) fn validate(&self) -> Result<(), String> {
        validate_flow_length("gap", self.gap)?;
        validate_flow_length("padding", self.padding)?;
        if let Some(sides) = self.padding_sides {
            for s in sides {
                validate_flow_length("padding_sides", s)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum Align {
    Left,
    CenterX,
    Right,
    Top,
    CenterY,
    Bottom,
    DistributeX,
    DistributeY,
}

struct Unit {
    members: Vec<Id>,
    bounds: Rect,
    parent: Option<Id>,
}

struct ReflowPlan {
    deltas: Vec<(Id, f64, f64)>,
    frame_path: Option<(Id, String)>,
    stretched_paths: Vec<(Id, String)>,
}

impl ReflowPlan {
    fn empty() -> Self {
        Self {
            deltas: Vec::new(),
            frame_path: None,
            stretched_paths: Vec::new(),
        }
    }
}

fn selection_units(scene: &Scene, selection: &[Id]) -> Result<Vec<Unit>, String> {
    if selection.is_empty() {
        return Err("Select at least one layer first".into());
    }
    validate_scene_structure(scene)?;

    let mut selected_set = HashSet::with_capacity(selection.len());
    let mut selected_frames = HashSet::new();
    for &id in selection {
        let node = scene
            .nodes
            .get(id)
            .ok_or_else(|| "Selection contains a missing layer".to_string())?;
        if node.is_frame() {
            selected_frames.insert(id);
        }
        selected_set.insert(id);
    }

    // Ignore layers whose parent frame is also selected; they translate once with the frame.
    let effective_selected: HashSet<Id> = selected_set
        .into_iter()
        .filter(|&id| {
            !scene.nodes[id]
                .parent
                .is_some_and(|parent| selected_frames.contains(&parent))
        })
        .collect();

    let mut units = Vec::new();
    let mut consumed = HashSet::new();
    for &id in &scene.order {
        if !effective_selected.contains(&id) || consumed.contains(&id) {
            continue;
        }
        let node = &scene.nodes[id];
        if node.is_frame() {
            let bounds = validated_node_bounds(node)?;
            let members = scene.scope(&[id]);
            for &child_id in &members[1..] {
                validated_node_bounds(&scene.nodes[child_id])?;
            }
            consumed.insert(id);
            units.push(Unit {
                members,
                bounds,
                parent: node.parent,
            });
            continue;
        }

        // Collapse to the outermost group whose entire membership is in the effective selection.
        let complete_group = node.groups.iter().find(|group| {
            let members = scene.group_members(&group.id);
            !members.is_empty()
                && members
                    .iter()
                    .all(|member| effective_selected.contains(member))
        });

        if let Some(group) = complete_group {
            let members = scene.group_members(&group.id);
            let bounds = union_member_bounds(scene, &members)?;
            for &member in &members {
                consumed.insert(member);
            }
            units.push(Unit {
                members,
                bounds,
                parent: node.parent,
            });
        } else {
            let bounds = validated_node_bounds(node)?;
            consumed.insert(id);
            units.push(Unit {
                members: vec![id],
                bounds,
                parent: node.parent,
            });
        }
    }

    if units.is_empty() {
        return Err("Select at least one layer first".into());
    }
    Ok(units)
}

pub(crate) fn align(scene: &mut Scene, selection: &[Id], action: Align) -> Result<(), String> {
    align_with_key(scene, selection, None, action)
}

pub(crate) fn align_with_key(
    scene: &mut Scene,
    selection: &[Id],
    key_object: Option<Id>,
    action: Align,
) -> Result<(), String> {
    if selection.is_empty() {
        return Err("Select at least one layer to align".into());
    }
    let units = selection_units(scene, selection)?;

    let mut deltas = Vec::new();
    match (action, units.len()) {
        (Align::DistributeX | Align::DistributeY, n) if n < 3 => {
            return Err("Distribute requires at least three items".into());
        }
        (Align::DistributeX, _) => {
            let mut indexed: Vec<(usize, &Unit)> = units.iter().enumerate().collect();
            indexed.sort_by(|(i, a), (j, b)| {
                a.bounds
                    .x0
                    .total_cmp(&b.bounds.x0)
                    .then_with(|| a.bounds.x1.total_cmp(&b.bounds.x1))
                    .then_with(|| i.cmp(j))
            });
            let first = indexed[0].1;
            let last = indexed[indexed.len() - 1].1;
            let total_span = last.bounds.x1 - first.bounds.x0;
            let total_width: f64 = indexed.iter().map(|(_, u)| u.bounds.width()).sum();
            let gap = (total_span - total_width) / (indexed.len() - 1) as f64;
            if !gap.is_finite() {
                return Err("Distribute produced non-finite spacing".into());
            }
            let mut cursor = first.bounds.x0 + first.bounds.width() + gap;
            for &(_, unit) in &indexed[1..indexed.len() - 1] {
                let dx = cursor - unit.bounds.x0;
                record_unit_delta(scene, &unit.members, dx, 0.0, &mut deltas)?;
                cursor += unit.bounds.width() + gap;
            }
        }
        (Align::DistributeY, _) => {
            let mut indexed: Vec<(usize, &Unit)> = units.iter().enumerate().collect();
            indexed.sort_by(|(i, a), (j, b)| {
                a.bounds
                    .y0
                    .total_cmp(&b.bounds.y0)
                    .then_with(|| a.bounds.y1.total_cmp(&b.bounds.y1))
                    .then_with(|| i.cmp(j))
            });
            let first = indexed[0].1;
            let last = indexed[indexed.len() - 1].1;
            let total_span = last.bounds.y1 - first.bounds.y0;
            let total_height: f64 = indexed.iter().map(|(_, u)| u.bounds.height()).sum();
            let gap = (total_span - total_height) / (indexed.len() - 1) as f64;
            if !gap.is_finite() {
                return Err("Distribute produced non-finite spacing".into());
            }
            let mut cursor = first.bounds.y0 + first.bounds.height() + gap;
            for &(_, unit) in &indexed[1..indexed.len() - 1] {
                let dy = cursor - unit.bounds.y0;
                record_unit_delta(scene, &unit.members, 0.0, dy, &mut deltas)?;
                cursor += unit.bounds.height() + gap;
            }
        }
        (_, 1) => {
            let unit = &units[0];
            if let Some(parent_id) = unit.parent {
                let parent = scene
                    .nodes
                    .get(parent_id)
                    .ok_or_else(|| "Parent frame not found".to_string())?;
                if !parent.is_frame() {
                    return Err("Parent layer is not a frame".into());
                }
                let target = validated_node_bounds(parent)?;
                let (dx, dy) = align_delta(unit.bounds, target, action);
                record_unit_delta(scene, &unit.members, dx, dy, &mut deltas)?;
            }
        }
        (_, _) => {
            let key_idx = key_object.and_then(|key_id| {
                units
                    .iter()
                    .position(|unit| unit.members.contains(&key_id))
            });
            let target = if let Some(idx) = key_idx {
                units[idx].bounds
            } else {
                units
                    .iter()
                    .map(|u| u.bounds)
                    .reduce(|a, b| a.union(b))
                    .ok_or_else(|| "Select at least one layer to align".to_string())?
            };
            for (idx, unit) in units.iter().enumerate() {
                if key_idx == Some(idx) {
                    continue;
                }
                let (dx, dy) = align_delta(unit.bounds, target, action);
                record_unit_delta(scene, &unit.members, dx, dy, &mut deltas)?;
            }
        }
    }

    apply_deltas(scene, &deltas);
    Ok(())
}

pub(crate) fn tidy(scene: &mut Scene, selection: &[Id], gap: f64) -> Result<(), String> {
    if !gap.is_finite() || !(0.0..=MAX_FLOW_LENGTH).contains(&gap) {
        return Err("Gap must be between 0 and 4096 px".into());
    }
    let mut units = selection_units(scene, selection)?;
    if units.len() < 2 && selection.len() >= 2 {
        // When all selected layers belong to one group, tidy its members directly.
        units = selection
            .iter()
            .filter_map(|&id| {
                let n = scene.nodes.get(id)?;
                Some(Unit {
                    members: vec![id],
                    bounds: validated_node_bounds(n).ok()?,
                    parent: n.parent,
                })
            })
            .collect();
    }
    if units.len() < 2 {
        return Err("Select at least two layers to tidy".into());
    }
    let overall = units
        .iter()
        .map(|u| u.bounds)
        .reduce(|a, b| a.union(b))
        .unwrap();
    let avg_w = units.iter().map(|u| u.bounds.width()).sum::<f64>() / units.len() as f64;
    let avg_h = units.iter().map(|u| u.bounds.height()).sum::<f64>() / units.len() as f64;
    let mut deltas = Vec::new();
    let is_grid = units.len() >= 4
        && overall.width() > avg_w * 1.35
        && overall.height() > avg_h * 1.35;
    if is_grid {
        let cols = (units.len() as f64).sqrt().ceil() as usize;
        let row_band = (avg_h * 0.6).max(16.0);
        let mut ordered: Vec<(usize, &Unit)> = units.iter().enumerate().collect();
        ordered.sort_by(|(i, a), (j, b)| {
            let ra = ((a.bounds.center().y - overall.y0) / row_band).floor() as i64;
            let rb = ((b.bounds.center().y - overall.y0) / row_band).floor() as i64;
            ra.cmp(&rb)
                .then_with(|| a.bounds.x0.total_cmp(&b.bounds.x0))
                .then_with(|| i.cmp(j))
        });
        let mut cursor_y = overall.y0;
        for chunk in ordered.chunks(cols) {
            let mut cursor_x = overall.x0;
            let row_h = chunk
                .iter()
                .map(|(_, u)| u.bounds.height())
                .fold(0.0_f64, f64::max);
            for &(_, unit) in chunk {
                let dx = cursor_x - unit.bounds.x0;
                let dy = (cursor_y + (row_h - unit.bounds.height()) * 0.5) - unit.bounds.y0;
                record_unit_delta(scene, &unit.members, dx, dy, &mut deltas)?;
                cursor_x += unit.bounds.width() + gap;
            }
            cursor_y += row_h + gap;
        }
    } else if overall.height() > overall.width() * 1.35 {
        let mut ordered: Vec<(usize, &Unit)> = units.iter().enumerate().collect();
        ordered.sort_by(|(i, a), (j, b)| {
            a.bounds
                .y0
                .total_cmp(&b.bounds.y0)
                .then_with(|| a.bounds.x0.total_cmp(&b.bounds.x0))
                .then_with(|| i.cmp(j))
        });
        let center_x = overall.center().x;
        let mut cursor_y = ordered[0].1.bounds.y0;
        for &(_, unit) in &ordered {
            let dx = center_x - unit.bounds.center().x;
            let dy = cursor_y - unit.bounds.y0;
            record_unit_delta(scene, &unit.members, dx, dy, &mut deltas)?;
            cursor_y += unit.bounds.height() + gap;
        }
    } else {
        let mut ordered: Vec<(usize, &Unit)> = units.iter().enumerate().collect();
        ordered.sort_by(|(i, a), (j, b)| {
            a.bounds
                .x0
                .total_cmp(&b.bounds.x0)
                .then_with(|| a.bounds.y0.total_cmp(&b.bounds.y0))
                .then_with(|| i.cmp(j))
        });
        let center_y = overall.center().y;
        let mut cursor_x = ordered[0].1.bounds.x0;
        for &(_, unit) in &ordered {
            let dx = cursor_x - unit.bounds.x0;
            let dy = center_y - unit.bounds.center().y;
            record_unit_delta(scene, &unit.members, dx, dy, &mut deltas)?;
            cursor_x += unit.bounds.width() + gap;
        }
    }
    apply_deltas(scene, &deltas);
    Ok(())
}

pub(crate) fn swap(scene: &mut Scene, selection: &[Id]) -> Result<(), String> {
    let mut units = selection_units(scene, selection)?;
    if units.len() == 1 && selection.len() == 2 {
        units = selection
            .iter()
            .filter_map(|&id| {
                let n = scene.nodes.get(id)?;
                Some(Unit {
                    members: vec![id],
                    bounds: validated_node_bounds(n).ok()?,
                    parent: n.parent,
                })
            })
            .collect();
    }
    if units.len() != 2 {
        return Err("Select exactly two items to swap".into());
    }
    let c0 = units[0].bounds.center();
    let c1 = units[1].bounds.center();
    let mut deltas = Vec::new();
    record_unit_delta(scene, &units[0].members, c1.x - c0.x, c1.y - c0.y, &mut deltas)?;
    record_unit_delta(scene, &units[1].members, c0.x - c1.x, c0.y - c1.y, &mut deltas)?;
    apply_deltas(scene, &deltas);
    Ok(())
}

pub(crate) fn match_size(
    scene: &mut Scene,
    selection: &[Id],
    match_w: bool,
    match_h: bool,
) -> Result<(), String> {
    if selection.len() < 2 {
        return Err("Select at least two layers to match size".into());
    }
    if !match_w && !match_h {
        return Ok(());
    }
    validate_scene_structure(scene)?;
    let target = validated_node_bounds(&scene.nodes[selection[0]])?;
    let target_w = target.width();
    let target_h = target.height();
    for &id in &selection[1..] {
        let b = validated_node_bounds(&scene.nodes[id])?;
        if b.width() <= 0.0 || b.height() <= 0.0 {
            continue;
        }
        let is_text = scene.nodes[id].text.is_some();
        let sx = if match_w { target_w / b.width() } else { 1.0 };
        let sy = if match_h { target_h / b.height() } else { 1.0 };
        let (sx, sy) = if is_text {
            let k = if match_w { sx } else { sy };
            (k, k)
        } else {
            (sx, sy)
        };
        if !(1e-6..=1e6).contains(&sx) || !(1e-6..=1e6).contains(&sy) {
            return Err("Resize ratio out of bounds".into());
        }
        let n = &mut scene.nodes[id];
        if let Some(ref mut flow) = n.flow {
            flow.hug = false;
        }
        if (sx - sy).abs() < 1e-9 {
            n.scale *= sx;
        } else {
            let path = BezPath::from_svg(&n.d).map_err(|_| "Invalid path")?;
            n.d = (kurbo::Affine::scale_non_uniform(sx, sy) * path).to_svg();
        }
    }
    Ok(())
}

pub(crate) fn reflow(scene: &mut Scene, frame: Id) -> Result<(), String> {
    validate_scene_structure(scene)?;
    let plan = plan_reflow(scene, frame)?;
    apply_reflow_plan(scene, plan);
    Ok(())
}

pub(crate) fn reflow_all(scene: &mut Scene) -> Result<(), String> {
    validate_scene_structure(scene)?;

    let mut flow_frames = Vec::new();
    for &id in &scene.order {
        let node = &scene.nodes[id];
        if node.flow.is_some() {
            if !node.is_frame() {
                return Err("Only frames can have flow".into());
            }
            flow_frames.push(id);
        }
    }

    // Plan every frame before mutating so invalid state fails transactionally.
    let mut plans = Vec::with_capacity(flow_frames.len());
    for frame in flow_frames {
        plans.push(plan_reflow(scene, frame)?);
    }

    for plan in plans {
        apply_reflow_plan(scene, plan);
    }
    Ok(())
}

fn plan_reflow(scene: &Scene, frame: Id) -> Result<ReflowPlan, String> {
    let frame_node = scene
        .nodes
        .get(frame)
        .ok_or_else(|| "Frame not found".to_string())?;
    if !frame_node.is_frame() {
        return Err("Layer is not a frame".into());
    }
    let flow = frame_node
        .flow
        .ok_or_else(|| "Frame does not have flow enabled".to_string())?;
    flow.validate()?;
    let frame_bounds = validated_node_bounds(frame_node)?;

    // Collect direct children and complete outer groups in document layer order.
    let mut units = Vec::new();
    let mut seen_groups: HashSet<&str> = HashSet::new();
    for &id in &scene.order {
        let node = &scene.nodes[id];
        if node.parent != Some(frame) {
            continue;
        }
        if let Some(outer) = node.groups.first() {
            if !seen_groups.insert(outer.id.as_str()) {
                continue;
            }
            let members = scene.group_members(&outer.id);
            if members
                .iter()
                .any(|&member| scene.nodes[member].parent != Some(frame))
            {
                return Err("Inconsistent group hierarchy".into());
            }
            let bounds = union_member_bounds(scene, &members)?;
            units.push(Unit {
                members,
                bounds,
                parent: Some(frame),
            });
        } else {
            let bounds = layout_node_bounds(node)?;
            let members = if node.is_frame() {
                scene.scope(&[id])
            } else {
                vec![id]
            };
            units.push(Unit {
                members,
                bounds,
                parent: Some(frame),
            });
        }
    }

    if units.is_empty() {
        return Ok(ReflowPlan::empty());
    }

    let mut taffy: TaffyTree<()> = TaffyTree::new();
    taffy.disable_rounding();

    let mut child_nodes = Vec::with_capacity(units.len());
    let stretch_cross = flow.align == Cross::Stretch && !flow.hug;
    for unit in &units {
        let w = unit.bounds.width() as f32;
        let h = unit.bounds.height() as f32;
        if !w.is_finite() || !h.is_finite() || w < 0.0 || h < 0.0 {
            return Err("Invalid layer bounds for flow layout".into());
        }
        let can_stretch = stretch_cross
            && unit
                .members
                .first()
                .and_then(|&id| scene.nodes.get(id))
                .is_some_and(|n| n.text.is_none() && n.supports_corner_radius());
        let size = if can_stretch {
            match flow.axis {
                Axis::Vertical => taffy::Size {
                    width: taffy::Dimension::auto(),
                    height: taffy::Dimension::length(h),
                },
                Axis::Horizontal => taffy::Size {
                    width: taffy::Dimension::length(w),
                    height: taffy::Dimension::auto(),
                },
            }
        } else {
            taffy::Size {
                width: taffy::Dimension::length(w),
                height: taffy::Dimension::length(h),
            }
        };
        let leaf = taffy
            .new_leaf(taffy::Style {
                size,
                flex_shrink: 0.0,
                ..Default::default()
            })
            .map_err(|e| format!("Layout engine error: {e}"))?;
        child_nodes.push(leaf);
    }

    let gap = taffy::LengthPercentage::length(flow.gap as f32);
    let [pt, pr, pb, pl] = flow.padding_sides.unwrap_or([flow.padding; 4]);
    let flex_direction = match flow.axis {
        Axis::Horizontal => taffy::FlexDirection::Row,
        Axis::Vertical => taffy::FlexDirection::Column,
    };
    let align_items = match flow.align {
        Cross::Start => taffy::AlignItems::FLEX_START,
        Cross::Center => taffy::AlignItems::CENTER,
        Cross::End => taffy::AlignItems::FLEX_END,
        Cross::Stretch => taffy::AlignItems::STRETCH,
    };
    let justify_content = match flow.justify {
        Justify::Start => taffy::JustifyContent::FLEX_START,
        Justify::Center => taffy::JustifyContent::CENTER,
        Justify::End => taffy::JustifyContent::FLEX_END,
        Justify::SpaceBetween => taffy::JustifyContent::SPACE_BETWEEN,
    };
    let flex_wrap = if flow.wrap {
        taffy::FlexWrap::Wrap
    } else {
        taffy::FlexWrap::NoWrap
    };

    let (root_size, available) = if flow.hug {
        (
            taffy::Size::auto(),
            taffy::Size {
                width: taffy::AvailableSpace::MaxContent,
                height: taffy::AvailableSpace::MaxContent,
            },
        )
    } else {
        let fw = frame_bounds.width() as f32;
        let fh = frame_bounds.height() as f32;
        if !fw.is_finite() || !fh.is_finite() || fw < 0.0 || fh < 0.0 {
            return Err("Invalid frame bounds for flow layout".into());
        }
        (
            taffy::Size {
                width: taffy::Dimension::length(fw),
                height: taffy::Dimension::length(fh),
            },
            taffy::Size {
                width: taffy::AvailableSpace::Definite(fw),
                height: taffy::AvailableSpace::Definite(fh),
            },
        )
    };

    let root = taffy
        .new_with_children(
            taffy::Style {
                display: taffy::Display::Flex,
                flex_direction,
                flex_wrap,
                align_items,
                justify_content,
                gap: taffy::Size {
                    width: gap,
                    height: gap,
                },
                padding: taffy::Rect {
                    left: taffy::LengthPercentage::length(pl as f32),
                    right: taffy::LengthPercentage::length(pr as f32),
                    top: taffy::LengthPercentage::length(pt as f32),
                    bottom: taffy::LengthPercentage::length(pb as f32),
                },
                size: root_size,
                ..Default::default()
            },
            &child_nodes,
        )
        .map_err(|e| format!("Layout engine error: {e}"))?;

    taffy
        .compute_layout(root, available)
        .map_err(|e| format!("Layout engine error: {e}"))?;

    let mut deltas = Vec::new();
    let mut stretched_paths = Vec::new();
    let snap_text = (frame_node.scale - 1.0).abs() < 1e-6;
    for (unit, &child_node) in units.iter().zip(child_nodes.iter()) {
        let layout = taffy
            .layout(child_node)
            .map_err(|e| format!("Layout engine error: {e}"))?;
        let mut target_x = frame_bounds.x0 + f64::from(layout.location.x);
        let mut target_y = frame_bounds.y0 + f64::from(layout.location.y);
        let primary_node = unit.members.first().and_then(|&id| scene.nodes.get(id));
        if snap_text && primary_node.is_some_and(|n| n.text.is_some()) {
            target_x = target_x.round();
            target_y = target_y.round();
        }
        let dx = target_x - unit.bounds.x0;
        let dy = target_y - unit.bounds.y0;
        record_unit_delta(scene, &unit.members, dx, dy, &mut deltas)?;

        if stretch_cross
            && let Some(&cid) = unit.members.first()
            && let Some(cnode) = scene.nodes.get(cid)
            && cnode.text.is_none()
            && cnode.supports_corner_radius()
        {
            let new_w = f64::from(layout.size.width);
            let new_h = f64::from(layout.size.height);
            if new_w.is_finite()
                && new_h.is_finite()
                && new_w > 0.0
                && new_h > 0.0
                && ((new_w - unit.bounds.width()).abs() > 0.01
                    || (new_h - unit.bounds.height()).abs() > 0.01)
            {
                let lx0 = (unit.bounds.x0 - cnode.x) / cnode.scale;
                let ly0 = (unit.bounds.y0 - cnode.y) / cnode.scale;
                let lx1 = lx0 + new_w / cnode.scale;
                let ly1 = ly0 + new_h / cnode.scale;
                let new_d = if let Some(cr) = cnode.corner_radius.filter(|&r| r > 0.01) {
                    let max_r = (((lx1 - lx0).abs().min((ly1 - ly0).abs())) * 0.5).max(0.0);
                    kurbo::RoundedRect::new(lx0, ly0, lx1, ly1, cr.min(max_r))
                        .to_path(0.01)
                        .to_svg()
                } else {
                    rect_svg(lx0, ly0, lx1, ly1)
                };
                stretched_paths.push((cid, new_d));
            }
        }
    }

    let frame_path = if flow.hug {
        let root_layout = taffy
            .layout(root)
            .map_err(|e| format!("Layout engine error: {e}"))?;
        let new_w = f64::from(root_layout.size.width);
        let new_h = f64::from(root_layout.size.height);
        if !new_w.is_finite() || !new_h.is_finite() || new_w < 0.0 || new_h < 0.0 {
            return Err("Flow layout produced non-finite frame size".into());
        }
        let lx0 = (frame_bounds.x0 - frame_node.x) / frame_node.scale;
        let ly0 = (frame_bounds.y0 - frame_node.y) / frame_node.scale;
        let lx1 = lx0 + new_w / frame_node.scale;
        let ly1 = ly0 + new_h / frame_node.scale;
        if !lx0.is_finite() || !ly0.is_finite() || !lx1.is_finite() || !ly1.is_finite() {
            return Err("Flow layout produced non-finite frame path".into());
        }
        let new_d = if let Some(cr) = frame_node.corner_radius.filter(|&r| r > 0.01) {
            let max_r = (((lx1 - lx0).abs().min((ly1 - ly0).abs())) * 0.5).max(0.0);
            kurbo::RoundedRect::new(lx0, ly0, lx1, ly1, cr.min(max_r))
                .to_path(0.01)
                .to_svg()
        } else {
            rect_svg(lx0, ly0, lx1, ly1)
        };
        Some((frame, new_d))
    } else {
        None
    };

    Ok(ReflowPlan {
        deltas,
        frame_path,
        stretched_paths,
    })
}

fn validate_flow_length(name: &str, value: f64) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("Flow {name} must be finite"));
    }
    if value < 0.0 {
        return Err(format!("Flow {name} cannot be negative"));
    }
    if value > MAX_FLOW_LENGTH {
        return Err(format!("Flow {name} cannot exceed {MAX_FLOW_LENGTH}"));
    }
    Ok(())
}

fn validate_scene_structure(scene: &Scene) -> Result<(), String> {
    if scene.order.len() != scene.nodes.len() {
        return Err("Invalid layer order".into());
    }
    let mut seen_ids = HashSet::with_capacity(scene.order.len());
    let mut seen_groups: HashMap<&str, (Option<Id>, &[Group])> = HashMap::new();
    for &id in &scene.order {
        if !seen_ids.insert(id) {
            return Err("Invalid layer order".into());
        }
        let node = scene
            .nodes
            .get(id)
            .ok_or_else(|| "Missing layer".to_string())?;
        if let Some(parent) = node.parent {
            let reason = match scene.nodes.get(parent) {
                None => Some("dangling_parent"),
                Some(p) if !p.is_frame() => Some("parent_not_frame"),
                _ => None,
            };
            if let Some(reason) = reason {
                return Err(crate::scene::frame_link_error(node, reason));
            }
            let mut cur = Some(parent);
            let mut depth = 0usize;
            while let Some(anc) = cur {
                if anc == id || depth > 16 {
                    return Err(format!(
                        "Cyclic or overly deep frame nesting: node {}",
                        node.uid_or_dash()
                    ));
                }
                depth += 1;
                cur = scene.nodes.get(anc).and_then(|n| n.parent);
            }
        }
        if node.groups.is_empty() {
            continue;
        }
        if node.is_frame() {
            return Err("Frames cannot belong to a group".into());
        }
        let mut local_ids = HashSet::with_capacity(node.groups.len());
        for (depth, group) in node.groups.iter().enumerate() {
            if group.id.is_empty() || !local_ids.insert(group.id.as_str()) {
                return Err("Invalid group hierarchy".into());
            }
            let prefix = &node.groups[..=depth];
            if let Some(&(expected_parent, expected_prefix)) = seen_groups.get(group.id.as_str()) {
                if expected_parent != node.parent || expected_prefix != prefix {
                    return Err("Inconsistent group hierarchy".into());
                }
            } else {
                seen_groups.insert(group.id.as_str(), (node.parent, prefix));
            }
        }
    }
    Ok(())
}

fn layout_node_bounds(node: &Node) -> Result<Rect, String> {
    if !node.x.is_finite() || !node.y.is_finite() || !node.scale.is_finite() || node.scale <= 0.0 {
        return Err("Invalid vector layer".into());
    }
    if node.text.is_some()
        && node.rotation_deg.abs() < 1e-4
        && let Some([bw, bh]) = node.text_box
        && bw.is_finite()
        && bh.is_finite()
        && bw > 0.0
        && bh > 0.0
    {
        return Ok(Rect::new(
            node.x,
            node.y,
            node.x + bw * node.scale,
            node.y + bh * node.scale,
        ));
    }
    validated_node_bounds(node)
}

fn validated_node_bounds(node: &Node) -> Result<Rect, String> {
    if !node.x.is_finite() || !node.y.is_finite() || !node.scale.is_finite() || node.scale <= 0.0 {
        return Err("Invalid vector layer".into());
    }
    let bounds = node.bounds();
    if !bounds.is_finite() {
        return Err("Invalid vector layer".into());
    }
    Ok(bounds)
}

fn union_member_bounds(scene: &Scene, members: &[Id]) -> Result<Rect, String> {
    let mut iter = members.iter();
    let first = *iter
        .next()
        .ok_or_else(|| "Empty group cannot be arranged".to_string())?;
    let mut union = validated_node_bounds(&scene.nodes[first])?;
    for &id in iter {
        let bounds = validated_node_bounds(&scene.nodes[id])?;
        union = union.union(bounds);
    }
    Ok(union)
}

fn align_delta(bounds: Rect, target: Rect, action: Align) -> (f64, f64) {
    match action {
        Align::Left => (target.x0 - bounds.x0, 0.0),
        Align::CenterX => (target.center().x - bounds.center().x, 0.0),
        Align::Right => (target.x1 - bounds.x1, 0.0),
        Align::Top => (0.0, target.y0 - bounds.y0),
        Align::CenterY => (0.0, target.center().y - bounds.center().y),
        Align::Bottom => (0.0, target.y1 - bounds.y1),
        Align::DistributeX | Align::DistributeY => (0.0, 0.0),
    }
}

fn record_unit_delta(
    scene: &Scene,
    members: &[Id],
    dx: f64,
    dy: f64,
    out: &mut Vec<(Id, f64, f64)>,
) -> Result<(), String> {
    if !dx.is_finite() || !dy.is_finite() {
        return Err("Arrangement produced non-finite translation".into());
    }
    for &id in members {
        let node = &scene.nodes[id];
        if !(node.x + dx).is_finite() || !(node.y + dy).is_finite() {
            return Err("Arrangement produced non-finite coordinates".into());
        }
        out.push((id, dx, dy));
    }
    Ok(())
}

fn apply_deltas(scene: &mut Scene, deltas: &[(Id, f64, f64)]) {
    for &(id, dx, dy) in deltas {
        let node = &mut scene.nodes[id];
        if dx != 0.0 {
            node.x = clean_zero(node.x + dx);
        }
        if dy != 0.0 {
            node.y = clean_zero(node.y + dy);
        }
    }
}

fn apply_reflow_plan(scene: &mut Scene, plan: ReflowPlan) {
    apply_deltas(scene, &plan.deltas);
    for (id, new_d) in plan.stretched_paths {
        if let Some(n) = scene.nodes.get_mut(id) {
            n.d = new_d;
        }
    }
    if let Some((frame, new_d)) = plan.frame_path {
        scene.nodes[frame].d = new_d;
    }
}

fn rect_svg(x0: f64, y0: f64, x1: f64, y1: f64) -> String {
    let x0 = clean_zero(x0);
    let y0 = clean_zero(y0);
    let x1 = clean_zero(x1);
    let y1 = clean_zero(y1);
    format!("M{x0} {y0}H{x1}V{y1}H{x0}Z")
}

fn clean_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn approx(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-4
    }

    fn rect_approx(a: Rect, b: Rect) -> bool {
        approx(a.x0, b.x0) && approx(a.y0, b.y0) && approx(a.x1, b.x1) && approx(a.y1, b.y1)
    }

    fn add_rect(scene: &mut Scene, x: f64, y: f64, w: f64, h: f64, parent: Option<Id>) -> Id {
        let mut node = Node::new("Rect", x, y);
        node.d = rect_svg(0.0, 0.0, w, h);
        node.parent = parent;
        scene.add(node)
    }

    fn add_frame(scene: &mut Scene, x: f64, y: f64, w: f64, h: f64, flow: Option<Flow>) -> Id {
        let mut node = Node::new("Frame", x, y);
        node.d = rect_svg(0.0, 0.0, w, h);
        node.flow = flow;
        scene.add(node)
    }

    #[test]
    fn flow_default_validation_and_serde() {
        let flow = Flow::default();
        assert_eq!(flow.axis, Axis::Horizontal);
        assert_eq!(flow.gap, 16.0);
        assert_eq!(flow.padding, 24.0);
        assert_eq!(flow.align, Cross::Center);
        assert!(flow.hug);
        assert!(flow.validate().is_ok());

        let edge_ok = Flow {
            axis: Axis::Vertical,
            gap: 0.0,
            padding: 4096.0,
            align: Cross::End,
            hug: false,
            ..Flow::default()
        };
        assert!(edge_ok.validate().is_ok());

        let json = serde_json::to_string(&edge_ok).unwrap();
        let decoded: Flow = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, edge_ok);

        for bad in [-0.01, 4096.01, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(Flow { gap: bad, ..flow }.validate().is_err());
            assert!(
                Flow {
                    padding: bad,
                    ..flow
                }
                .validate()
                .is_err()
            );
        }
    }

    #[test]
    fn align_single_item_and_full_group_to_parent_frame() {
        let mut scene = Scene::default();
        let frame = add_frame(&mut scene, 100.0, 200.0, 400.0, 300.0, None);
        let solo = add_rect(&mut scene, 130.0, 240.0, 60.0, 40.0, Some(frame));

        align(&mut scene, &[solo], Align::Left).unwrap();
        assert!(approx(scene.nodes[solo].bounds().x0, 100.0));
        align(&mut scene, &[solo], Align::Right).unwrap();
        assert!(approx(scene.nodes[solo].bounds().x1, 500.0));
        align(&mut scene, &[solo], Align::CenterX).unwrap();
        assert!(approx(scene.nodes[solo].bounds().center().x, 300.0));
        align(&mut scene, &[solo], Align::Top).unwrap();
        assert!(approx(scene.nodes[solo].bounds().y0, 200.0));
        align(&mut scene, &[solo], Align::Bottom).unwrap();
        assert!(approx(scene.nodes[solo].bounds().y1, 500.0));
        align(&mut scene, &[solo], Align::CenterY).unwrap();
        assert!(approx(scene.nodes[solo].bounds().center().y, 350.0));

        // Full group aligns as a single unit to its parent frame, keeping internal offsets intact.
        let g1 = add_rect(&mut scene, 120.0, 220.0, 40.0, 20.0, Some(frame));
        let g2 = add_rect(&mut scene, 180.0, 250.0, 30.0, 30.0, Some(frame));
        scene.new_group(&[g1, g2]).unwrap();

        align(&mut scene, &[g1, g2], Align::Right).unwrap();
        assert!(approx(scene.nodes[g2].bounds().x1, 500.0));
        assert!(approx(
            scene.nodes[g2].bounds().x0 - scene.nodes[g1].bounds().x0,
            60.0
        ));

        // Single root-level item with no parent frame is a clean no-op.
        let loose = add_rect(&mut scene, 15.0, 25.0, 50.0, 50.0, None);
        align(&mut scene, &[loose], Align::Left).unwrap();
        assert!(approx(scene.nodes[loose].x, 15.0));
        assert!(approx(scene.nodes[loose].y, 25.0));
    }

    #[test]
    fn align_multi_union_groups_frames_and_nested_duplicates() {
        let mut scene = Scene::default();
        let f1 = add_frame(&mut scene, 50.0, 50.0, 200.0, 100.0, None);
        let child = add_rect(&mut scene, 80.0, 70.0, 40.0, 40.0, Some(f1));
        let other = add_rect(&mut scene, 300.0, 120.0, 50.0, 50.0, None);

        // Pass frame, its child (nested duplicate), and another layer; child must translate once.
        align(&mut scene, &[f1, child, other, f1], Align::Right).unwrap();
        assert!(approx(scene.nodes[f1].bounds().x1, 350.0));
        assert!(approx(scene.nodes[f1].x, 150.0));
        assert!(approx(scene.nodes[child].x, 180.0));
        assert!(approx(scene.nodes[other].x, 300.0));

        // Idempotent on repeat.
        let before = (
            scene.nodes[f1].x,
            scene.nodes[child].x,
            scene.nodes[other].x,
        );
        align(&mut scene, &[f1, child, other], Align::Right).unwrap();
        assert_eq!(
            (
                scene.nodes[f1].x,
                scene.nodes[child].x,
                scene.nodes[other].x
            ),
            before
        );
    }

    #[test]
    fn align_distribute_spaces_and_transactional_errors() {
        let mut scene = Scene::default();
        let a = add_rect(&mut scene, 0.0, 0.0, 10.0, 20.0, None);
        let b = add_rect(&mut scene, 15.0, 40.0, 40.0, 20.0, None);
        let c = add_rect(&mut scene, 100.0, 100.0, 30.0, 20.0, None);

        // Fewer than 3 units fails without mutating scene.
        assert!(align(&mut scene, &[a, b], Align::DistributeX).is_err());
        assert!(approx(scene.nodes[a].x, 0.0));
        assert!(approx(scene.nodes[b].x, 15.0));

        // DistributeX equalizes spaces: total span 130, total width 80 -> gap 25.
        align(&mut scene, &[c, a, b], Align::DistributeX).unwrap();
        assert!(approx(scene.nodes[a].bounds().x0, 0.0));
        assert!(approx(scene.nodes[b].bounds().x0, 35.0));
        assert!(approx(scene.nodes[c].bounds().x0, 100.0));

        // Idempotent.
        align(&mut scene, &[a, b, c], Align::DistributeX).unwrap();
        assert!(approx(scene.nodes[b].bounds().x0, 35.0));

        // DistributeY: total span 120, total height 60 -> gap 30.
        align(&mut scene, &[a, b, c], Align::DistributeY).unwrap();
        assert!(approx(scene.nodes[a].bounds().y0, 0.0));
        assert!(approx(scene.nodes[b].bounds().y0, 50.0));
        assert!(approx(scene.nodes[c].bounds().y0, 100.0));
    }

    #[test]
    fn reflow_horizontal_hug_preserves_origin_and_is_idempotent() {
        let mut scene = Scene::default();
        let flow = Flow {
            axis: Axis::Horizontal,
            gap: 10.0,
            padding: 20.0,
            align: Cross::Center,
            hug: true,
            ..Flow::default()
        };
        let frame = add_frame(&mut scene, 100.0, 200.0, 440.0, 440.0, Some(flow));
        let a = add_rect(&mut scene, 500.0, 500.0, 50.0, 40.0, Some(frame));
        let b = add_rect(&mut scene, 10.0, 10.0, 30.0, 80.0, Some(frame));

        reflow(&mut scene, frame).unwrap();

        // Width = 20 + 50 + 10 + 30 + 20 = 130, Height = 20 + 80 + 20 = 120.
        assert!(rect_approx(
            scene.nodes[frame].bounds(),
            Rect::new(100.0, 200.0, 230.0, 320.0)
        ));
        assert!(approx(scene.nodes[frame].x, 100.0));
        assert!(approx(scene.nodes[frame].y, 200.0));
        assert!(rect_approx(
            scene.nodes[a].bounds(),
            Rect::new(120.0, 240.0, 170.0, 280.0)
        ));
        assert!(rect_approx(
            scene.nodes[b].bounds(),
            Rect::new(180.0, 220.0, 210.0, 300.0)
        ));

        let snap_a = scene.nodes[a].bounds();
        let snap_b = scene.nodes[b].bounds();
        let snap_f = scene.nodes[frame].bounds();
        reflow(&mut scene, frame).unwrap();
        assert!(rect_approx(scene.nodes[a].bounds(), snap_a));
        assert!(rect_approx(scene.nodes[b].bounds(), snap_b));
        assert!(rect_approx(scene.nodes[frame].bounds(), snap_f));
    }

    #[test]
    fn reflow_vertical_fixed_and_scaled_offset_groups_preserve_order() {
        let mut scene = Scene::default();
        let flow = Flow {
            axis: Axis::Vertical,
            gap: 12.0,
            padding: 16.0,
            align: Cross::End,
            hug: false,
            ..Flow::default()
        };
        let frame = add_frame(&mut scene, 50.0, 40.0, 200.0, 300.0, Some(flow));

        // Node with non-zero path offset and scale 2.0 -> art size 40x30.
        let mut n1 = Node::new("Rect", 0.0, 0.0);
        n1.d = "M10 20H30V35H10Z".into();
        n1.scale = 2.0;
        n1.parent = Some(frame);
        let id1 = scene.add(n1);

        // Group of two nodes whose combined bounds are 60x50.
        let g1 = add_rect(&mut scene, 0.0, 0.0, 20.0, 20.0, Some(frame));
        let g2 = add_rect(&mut scene, 40.0, 30.0, 20.0, 20.0, Some(frame));
        scene.new_group(&[g1, g2]).unwrap();

        let order_before = scene.order.clone();
        reflow(&mut scene, frame).unwrap();
        assert_eq!(scene.order, order_before);

        // Fixed frame retains exact size.
        assert!(rect_approx(
            scene.nodes[frame].bounds(),
            Rect::new(50.0, 40.0, 250.0, 340.0)
        ));
        // End alignment in 200px wide frame with 16px padding -> right edge at 50 + 200 - 16 = 234.
        assert!(rect_approx(
            scene.nodes[id1].bounds(),
            Rect::new(194.0, 56.0, 234.0, 86.0)
        ));
        // Group placed at y = 56 + 30 + 12 = 98, right edge at 234 -> x0 = 174.
        let group_bounds = scene.nodes[g1].bounds().union(scene.nodes[g2].bounds());
        assert!(rect_approx(
            group_bounds,
            Rect::new(174.0, 98.0, 234.0, 148.0)
        ));
        assert!(approx(
            scene.nodes[g2].bounds().x0 - scene.nodes[g1].bounds().x0,
            40.0
        ));
        assert!(approx(
            scene.nodes[g2].bounds().y0 - scene.nodes[g1].bounds().y0,
            30.0
        ));
    }

    #[test]
    fn reflow_all_skips_empty_and_rejects_invalid_transactionally() {
        let mut scene = Scene::default();
        let empty_frame = add_frame(&mut scene, 0.0, 0.0, 300.0, 200.0, Some(Flow::default()));
        let active_frame = add_frame(
            &mut scene,
            400.0,
            0.0,
            300.0,
            200.0,
            Some(Flow {
                axis: Axis::Horizontal,
                gap: 10.0,
                padding: 10.0,
                align: Cross::Start,
                hug: true,
                ..Flow::default()
            }),
        );
        let child = add_rect(&mut scene, 450.0, 50.0, 80.0, 60.0, Some(active_frame));
        let plain_frame = add_frame(&mut scene, 800.0, 0.0, 250.0, 250.0, None);
        let plain_child = add_rect(&mut scene, 820.0, 30.0, 40.0, 40.0, Some(plain_frame));

        reflow_all(&mut scene).unwrap();
        // Empty flow frame stays untouched.
        assert!(rect_approx(
            scene.nodes[empty_frame].bounds(),
            Rect::new(0.0, 0.0, 300.0, 200.0)
        ));
        // Active flow frame hugs its child.
        assert!(rect_approx(
            scene.nodes[active_frame].bounds(),
            Rect::new(400.0, 0.0, 500.0, 80.0)
        ));
        assert!(rect_approx(
            scene.nodes[child].bounds(),
            Rect::new(410.0, 10.0, 490.0, 70.0)
        ));
        // Non-flow frame untouched.
        assert!(approx(scene.nodes[plain_child].x, 820.0));

        // Now add an invalid flow frame and verify reflow_all fails without mutating active_frame.
        scene.nodes[child].x = 499.0;
        let _bad = add_frame(
            &mut scene,
            0.0,
            500.0,
            100.0,
            100.0,
            Some(Flow {
                gap: -5.0,
                ..Flow::default()
            }),
        );
        assert!(reflow_all(&mut scene).is_err());
        assert!(approx(scene.nodes[child].x, 499.0));
    }

    #[test]
    fn align_with_key_locks_key_object_across_all_six_directions() {
        // Horizontal rule at (100, 200) size 200x4 (bounds x: 100..300, y: 200..204)
        // Label at (40, 120) size 80x20 (bounds x: 40..120, y: 120..140)
        // Badge at (340, 260) size 40x30 (bounds x: 340..380, y: 260..290)
        let cases = [
            (Align::Left, (100.0, 120.0), (100.0, 260.0)),
            (Align::CenterX, (160.0, 120.0), (180.0, 260.0)),
            (Align::Right, (220.0, 120.0), (260.0, 260.0)),
            (Align::Top, (40.0, 200.0), (340.0, 200.0)),
            (Align::CenterY, (40.0, 192.0), (340.0, 187.0)),
            (Align::Bottom, (40.0, 184.0), (340.0, 174.0)),
        ];

        for (action, expected_label, expected_badge) in cases {
            let mut scene = Scene::default();
            let rule = add_rect(&mut scene, 100.0, 200.0, 200.0, 4.0, None);
            let label = add_rect(&mut scene, 40.0, 120.0, 80.0, 20.0, None);
            let badge = add_rect(&mut scene, 340.0, 260.0, 40.0, 30.0, None);

            let key_before = (scene.nodes[rule].x, scene.nodes[rule].y);
            align_with_key(&mut scene, &[label, rule, badge], Some(rule), action).unwrap();

            // Key object must remain bit-for-bit stationary.
            assert_eq!(
                (scene.nodes[rule].x, scene.nodes[rule].y),
                key_before,
                "key object moved for {action:?}"
            );
            assert!(
                approx(scene.nodes[label].x, expected_label.0)
                    && approx(scene.nodes[label].y, expected_label.1),
                "label mismatch for {action:?}: got ({}, {}), expected {:?}",
                scene.nodes[label].x,
                scene.nodes[label].y,
                expected_label
            );
            assert!(
                approx(scene.nodes[badge].x, expected_badge.0)
                    && approx(scene.nodes[badge].y, expected_badge.1),
                "badge mismatch for {action:?}: got ({}, {}), expected {:?}",
                scene.nodes[badge].x,
                scene.nodes[badge].y,
                expected_badge
            );
        }

        // Fallback when key_object is not in the selection: behaves like standard align.
        let mut scene = Scene::default();
        let a = add_rect(&mut scene, 20.0, 20.0, 40.0, 20.0, None);
        let b = add_rect(&mut scene, 100.0, 60.0, 40.0, 20.0, None);
        let outsider = add_rect(&mut scene, 500.0, 500.0, 40.0, 20.0, None);
        align_with_key(&mut scene, &[a, b], Some(outsider), Align::Left).unwrap();
        assert!(approx(scene.nodes[a].bounds().x0, 20.0));
        assert!(approx(scene.nodes[b].bounds().x0, 20.0));
        assert!(approx(scene.nodes[outsider].x, 500.0));
    }
}
