//! Non-destructive headless agent branches (`.atomic-branches/`) and human taste-pin
//! protection (non-destructive branches and taste pins).
//!
//! - Manual GUI edits automatically record changed property keys in `Node.taste_pins.props`.
//! - Headless agents writing to `main` fail closed (`TASTE_PINNED`) on pinned nodes/properties.
//! - Headless agents writing to a named branch write `.atomic-branches/<slug>.json` without
//!   touching `main`, recording any proposed pin overrides in `taste_conflicts`.
//! - Accepting a branch merges strictly by stable `Node.uid` (never raw SlotMap `Id`), keeping
//!   human-pinned properties intact unless explicitly accepted.

use crate::pack::{SaveLock, StylePack, atomic_write};
use crate::scene::{Id, Node, Scene};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};

const BRANCHES_DIR: &str = ".atomic-branches";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodeProvenance {
    pub created_by: String,
    pub last_edited_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TastePins {
    /// Whole frame/node pinned by human — agents may clone into a branch, never mutate on main.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub node: bool,
    /// Property keys pinned automatically on manual GUI edits (e.g. `"fill"`, `"flow.padding"`, `"corner_radius"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<String>,
}

impl TastePins {
    pub fn is_empty(&self) -> bool {
        !self.node && self.props.is_empty()
    }

    pub fn pin_prop(&mut self, key: &str) {
        if !self.props.iter().any(|p| p == key) {
            self.props.push(key.to_owned());
        }
    }

    pub fn clear(&mut self) {
        self.node = false;
        self.props.clear();
    }
}

pub(crate) fn now_ms() -> u64 {
    crate::encoding::now_ms()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActorProvenance {
    pub actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TasteConflict {
    pub uid: String,
    pub label: String,
    pub pinned_props: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BranchStatus {
    Pending,
    Accepted,
    Dismissed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchFile {
    pub schema_version: u32,
    pub id: String,
    pub status: BranchStatus,
    pub base_project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<ActorProvenance>,
    pub scene: Scene,
    pub style: StylePack,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub taste_conflicts: Vec<TasteConflict>,
    pub updated_at_ms: u64,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchSummary {
    pub id: String,
    pub status: BranchStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provenance: Option<ActorProvenance>,
    pub node_count: usize,
    pub conflict_count: usize,
    pub updated_at_ms: u64,
}

pub(crate) fn sanitize_branch_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("main") {
        return Err("Branch name must be non-empty and not 'main'".into());
    }
    let slug: String = trimmed
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug = slug.trim_matches('.').trim_matches('-').to_owned();
    if slug.is_empty() || slug.contains("..") || slug.len() > 96 {
        return Err(format!("Invalid branch name '{raw}'"));
    }
    Ok(slug)
}

pub(crate) fn branch_path(root: &Path, id: &str) -> Result<PathBuf, String> {
    let slug = sanitize_branch_id(id)?;
    Ok(root.join(BRANCHES_DIR).join(format!("{slug}.json")))
}

/// Computes the exact set of tracked visual/layout property keys that differ between `before` and `after`.
pub(crate) fn diff_node_props(before: &Node, after: &Node) -> Vec<&'static str> {
    let mut out = Vec::new();
    if (before.x - after.x).abs() > 1e-4 || (before.y - after.y).abs() > 1e-4 {
        out.push("position");
    }
    if (before.scale - after.scale).abs() > 1e-5 || before.d != after.d {
        out.push("geometry");
    }
    if before.fill != after.fill || before.fills != after.fills {
        out.push("fill");
    }
    if before.blend != after.blend {
        out.push("blend");
    }
    if before.gradient != after.gradient {
        out.push("gradient");
    }
    if before.finish != after.finish
        || before.shader_params != after.shader_params
        || before.shader_off != after.shader_off
        || before.material != after.material
        || before.light_deg != after.light_deg
    {
        out.push("finish");
    }
    if before.corner_radius != after.corner_radius {
        out.push("corner_radius");
    }
    if before.stroke != after.stroke || before.strokes != after.strokes {
        out.push("stroke");
    }
    if (before.opacity - after.opacity).abs() > 1e-4 {
        out.push("opacity");
    }
    if before.shadow != after.shadow || before.effects != after.effects {
        out.push("shadow");
    }
    if before.image != after.image || before.gen_stack != after.gen_stack {
        out.push("image");
    }
    if before.motion != after.motion || before.scroll_position != after.scroll_position {
        out.push("motion");
    }
    if (before.rotation_deg - after.rotation_deg).abs() > 1e-4 {
        out.push("rotation");
    }
    if before.text != after.text {
        out.push("text");
    }
    if before.flow.map(|f| f.padding) != after.flow.map(|f| f.padding)
        || before.flow.map(|f| f.padding_sides) != after.flow.map(|f| f.padding_sides)
    {
        out.push("flow.padding");
    }
    if before.flow.map(|f| f.gap) != after.flow.map(|f| f.gap) {
        out.push("flow.gap");
    }
    if before.flow.map(|f| (f.axis, f.align, f.justify, f.wrap, f.hug))
        != after.flow.map(|f| (f.axis, f.align, f.justify, f.wrap, f.hug))
    {
        out.push("flow.layout");
    }
    out
}

/// Auto-pins properties modified by a human GUI edit (taste protection).
pub(crate) fn auto_pin_human_edits(before: &Scene, after: &mut Scene) {
    for (id, curr) in after.nodes.iter_mut() {
        let Some(prev) = before.nodes.get(id) else {
            if curr.provenance.is_none() {
                curr.provenance = Some(NodeProvenance {
                    created_by: "human".into(),
                    last_edited_by: "human".into(),
                    ticket: None,
                    branch: None,
                });
            }
            continue;
        };
        if prev == &*curr {
            continue;
        }
        let changed = diff_node_props(prev, curr);
        if changed.is_empty() {
            continue;
        }
        for key in changed {
            curr.taste_pins.pin_prop(key);
        }
        match &mut curr.provenance {
            Some(p) => p.last_edited_by = "human".into(),
            None => {
                curr.provenance = Some(NodeProvenance {
                    created_by: "human".into(),
                    last_edited_by: "human".into(),
                    ticket: None,
                    branch: None,
                });
            }
        }
    }
}

/// Checks every node in `candidate` against `base` (keyed by `Node.uid`) for violations of
/// human `taste_pins`. Returns all detected conflicts.
pub(crate) fn detect_taste_conflicts(base: &Scene, candidate: &Scene) -> Vec<TasteConflict> {
    let cand_by_uid: HashMap<&str, &Node> = candidate
        .nodes
        .values()
        .filter_map(|n| n.uid.as_deref().map(|u| (u, n)))
        .collect();
    let mut conflicts = Vec::new();
    for &id in &base.order {
        let Some(orig) = base.nodes.get(id) else {
            continue;
        };
        if orig.taste_pins.is_empty() {
            continue;
        }
        let Some(uid) = orig.uid.as_deref() else {
            continue;
        };
        let Some(&next) = cand_by_uid.get(uid) else {
            conflicts.push(TasteConflict {
                uid: uid.to_owned(),
                label: orig.label().to_owned(),
                pinned_props: if orig.taste_pins.node {
                    vec!["node(deleted)".into()]
                } else {
                    orig.taste_pins.props.clone()
                },
            });
            continue;
        };
        let changed = diff_node_props(orig, next);
        if changed.is_empty() {
            continue;
        }
        let mut hit = Vec::new();
        if orig.taste_pins.node {
            hit.push("node".to_owned());
        }
        for prop in changed {
            if orig.taste_pins.props.iter().any(|p| p == prop) {
                hit.push(prop.to_owned());
            }
        }
        if !hit.is_empty() {
            conflicts.push(TasteConflict {
                uid: uid.to_owned(),
                label: orig.label().to_owned(),
                pinned_props: hit,
            });
        }
    }
    conflicts
}

/// Tags newly added or mutated nodes in `candidate` with agent provenance metadata.
pub(crate) fn stamp_agent_provenance(
    base: &Scene,
    candidate: &mut Scene,
    prov: &ActorProvenance,
    branch: Option<&str>,
) {
    let base_by_uid: HashMap<&str, &Node> = base
        .nodes
        .values()
        .filter_map(|n| n.uid.as_deref().map(|u| (u, n)))
        .collect();
    for (id, n) in candidate.nodes.iter_mut() {
        let prev = base
            .nodes
            .get(id)
            .filter(|b| b.uid.is_some() && b.uid == n.uid)
            .or_else(|| n.uid.as_deref().and_then(|u| base_by_uid.get(u).copied()));
        let changed = match prev {
            None => true,
            Some(old) => old != &*n && !diff_node_props(old, n).is_empty(),
        };
        if !changed {
            continue;
        }
        match &mut n.provenance {
            Some(p) => {
                p.last_edited_by = prov.actor.clone();
                if prov.ticket.is_some() {
                    p.ticket = prov.ticket.clone();
                }
                p.branch = branch.map(str::to_owned);
            }
            None => {
                n.provenance = Some(NodeProvenance {
                    created_by: prov.actor.clone(),
                    last_edited_by: prov.actor.clone(),
                    ticket: prov.ticket.clone(),
                    branch: branch.map(str::to_owned),
                });
            }
        }
    }
}

pub(crate) const BUSY: &str = "Another Atomic process is updating branches. Retry shortly.";

/// Held from reading a branch to writing it, so nobody's edit in between is lost. Take the save
/// lock first when both are needed.
pub(crate) fn lock(root: &Path) -> Result<SaveLock, String> {
    let dir = root.join(BRANCHES_DIR);
    crate::encoding::reject_symlink_chain(root, &dir)?;
    SaveLock::acquire(&dir, BUSY)
}

#[cfg(test)]
pub(crate) fn save_branch(root: &Path, branch: &BranchFile) -> Result<PathBuf, String> {
    save_branch_locked(root, branch, &lock(root)?)
}

/// For callers that took the lock before they read the branch.
pub(crate) fn save_branch_locked(root: &Path, branch: &BranchFile, _lock: &SaveLock) -> Result<PathBuf, String> {
    let path = branch_path(root, &branch.id)?;
    crate::encoding::reject_symlink_chain(root, &path)?;
    write_locked_branch(&path, branch)?;
    Ok(path)
}

fn write_locked_branch(path: &Path, branch: &BranchFile) -> Result<(), String> {
    let bytes = serde_json::to_vec(branch).map_err(|e| e.to_string())?;
    if bytes.len() > 128 * 1024 * 1024 { return Err("Branch exceeds 128 MiB".into()); }
    atomic_write(path, &bytes).map_err(|e| format!("Write branch failed: {e}"))
}

pub(crate) fn load_branch(root: &Path, id: &str) -> Result<BranchFile, String> {
    read_review(root, id).map(|(branch, _)| branch)
}

/// The branch `id` if it exists. A damaged one is an error, so it is never taken for a new branch
/// and written over.
pub(crate) fn load_existing(root: &Path, id: &str) -> Result<Option<BranchFile>, String> {
    if fs::symlink_metadata(branch_path(root, id)?).is_err() {
        return Ok(None);
    }
    load_branch(root, id).map(Some)
}

pub(crate) fn read_review(root: &Path, id: &str) -> Result<(BranchFile, [u8; 32]), String> {
    use sha2::{Digest, Sha256};
    let path = branch_path(root, id)?;
    if !path.is_file() {
        return Err(format!("Branch not found: '{id}'"));
    }
    crate::encoding::reject_symlink_chain(root, &path)?;
    let raw = crate::encoding::read_file_bounded(&path, 128 * 1024 * 1024)?;
    let mut bf: BranchFile =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid branch JSON: {e}"))?;
    bf.scene.root = Some(root.to_path_buf());
    bf.scene.repair_frame_links();
    bf.scene.validate().map_err(|e| format!("Branch '{id}' is damaged: {e}"))?;
    Ok((bf, Sha256::digest(&raw).into()))
}

/// Compare the exact bytes shown in the editor under the same lock used by agent saves.
/// Timestamps alone cannot distinguish proposals written in the same millisecond.
pub(crate) fn resolve_review(
    root: &Path, id: &str, expected: [u8; 32], status: BranchStatus,
) -> Result<(), String> {
    let path = branch_path(root, id)?;
    crate::encoding::reject_symlink_chain(root, &path)?;
    let _lock = SaveLock::acquire(&root.join(BRANCHES_DIR), "Branch is being updated. Try again.")?;
    let (mut branch, current) = read_review(root, id)?;
    if current != expected || branch.id != id || branch.status != BranchStatus::Pending {
        return Err("Proposal changed. Reopen it to review the latest edits.".into());
    }
    branch.status = status;
    branch.updated_at_ms = now_ms();
    write_locked_branch(&path, &branch)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BranchSceneHeader {
    #[serde(default)]
    order: Vec<serde::de::IgnoredAny>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BranchHeader {
    id: String,
    status: BranchStatus,
    #[serde(default)]
    provenance: Option<ActorProvenance>,
    scene: BranchSceneHeader,
    #[serde(default)]
    taste_conflicts: Vec<serde::de::IgnoredAny>,
    updated_at_ms: u64,
}

pub(crate) fn list_branches(root: &Path) -> Vec<BranchSummary> {
    let dir = root.join(BRANCHES_DIR);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let p = entry.path();
        if p.extension().is_some_and(|e| e == "json")
            && crate::encoding::reject_symlink_chain(root,&p).is_ok()
            && let Ok(raw) = crate::encoding::read_file_bounded(&p, 128 * 1024 * 1024)
            && let Ok(bh) = serde_json::from_slice::<BranchHeader>(&raw)
        {
            out.push(BranchSummary {
                id: bh.id,
                status: bh.status,
                provenance: bh.provenance,
                node_count: bh.scene.order.len(),
                conflict_count: bh.taste_conflicts.len(),
                updated_at_ms: bh.updated_at_ms,
            });
        }
    }
    out.sort_by(|a, b| b.updated_at_ms.cmp(&a.updated_at_ms).then_with(|| a.id.cmp(&b.id)));
    out
}

/// Restores any human-pinned properties from `orig` onto `cand` so a branch accept never
/// silently overwrites Cello's taste unless `accept_pinned_overrides` is explicitly true.
fn preserve_human_pins(orig: &Node, cand: &mut Node) {
    if orig.taste_pins.node {
        let uid = cand.uid.clone();
        let parent = cand.parent;
        *cand = orig.clone();
        cand.uid = uid;
        cand.parent = parent;
        return;
    }
    for prop in &orig.taste_pins.props {
        match prop.as_str() {
            "position" => {
                cand.x = orig.x;
                cand.y = orig.y;
            }
            "geometry" => {
                cand.d = orig.d.clone();
                cand.scale = orig.scale;
            }
            "fill" => {
                cand.fill = orig.fill.clone();
                cand.fills = orig.fills.clone();
            }
            "blend" => cand.blend = orig.blend.clone(),
            "gradient" => cand.gradient = orig.gradient.clone(),
            "finish" => {
                cand.finish = orig.finish;
                cand.shader_params = orig.shader_params.clone();
                cand.shader_off = orig.shader_off.clone();
                cand.material = orig.material.clone();
                cand.light_deg = orig.light_deg;
            }
            "corner_radius" => cand.corner_radius = orig.corner_radius,
            "stroke" => cand.stroke = orig.stroke.clone(),
            "opacity" => cand.opacity = orig.opacity,
            "shadow" => cand.shadow = orig.shadow.clone(),
            "rotation" => cand.rotation_deg = orig.rotation_deg,
            "text" => cand.text = orig.text.clone(),
            "flow.padding" => {
                if let (Some(of), Some(cf)) = (&orig.flow, &mut cand.flow) {
                    cf.padding = of.padding;
                    cf.padding_sides = of.padding_sides;
                }
            }
            "flow.gap" => {
                if let (Some(of), Some(cf)) = (&orig.flow, &mut cand.flow) {
                    cf.gap = of.gap;
                }
            }
            "flow.layout" => {
                if let (Some(of), Some(cf)) = (&orig.flow, &mut cand.flow) {
                    cf.axis = of.axis;
                    cf.align = of.align;
                    cf.justify = of.justify;
                    cf.wrap = of.wrap;
                    cf.hug = of.hug;
                }
            }
            _ => {}
        }
    }
    let pinned = |p: &str| orig.taste_pins.props.iter().any(|x| x == p);
    if pinned("fill")
        && !pinned("finish")
        && (cand.finish != orig.finish || cand.shader_params != orig.shader_params)
    {
        // The kept stack still holds the old shader; the next fill edit would bring it back.
        cand.sync_shader_to_fills();
    }
    cand.taste_pins = orig.taste_pins.clone();
}

/// Merges `branch.scene` onto `main_scene` strictly by `Node.uid` (never colliding SlotMap `Id`s),
/// preserving all human-pinned properties unless `accept_pinned_overrides` is true.
pub(crate) fn merge_branch_into_main(
    main_scene: &Scene,
    branch_scene: &Scene,
    accept_pinned_overrides: bool,
) -> Result<(Scene, usize, usize), String> {
    let mut merged = main_scene.clone();
    let mut uid_to_main_id: HashMap<String, Id> = merged
        .order
        .iter()
        .copied()
        .filter_map(|id| merged.nodes.get(id)?.uid.clone().map(|u| (u, id)))
        .collect();

    // Build parent UID lookup from branch_scene (borrowed &str — zero String clones).
    let branch_parent_uid: HashMap<Id, Option<&str>> = branch_scene
        .order
        .iter()
        .copied()
        .map(|bid| {
            let puid = branch_scene
                .nodes
                .get(bid)
                .and_then(|n| n.parent)
                .and_then(|pid| branch_scene.nodes.get(pid))
                .and_then(|p| p.uid.as_deref());
            (bid, puid)
        })
        .collect();

    let mut added = 0usize;
    let mut updated = 0usize;
    let mut pending_parents: Vec<(Id, &str)> = Vec::new();

    for &bid in &branch_scene.order {
        let Some(bnode) = branch_scene.nodes.get(bid) else {
            continue;
        };
        let Some(uid) = bnode.uid.as_deref() else {
            continue;
        };
        let puid = branch_parent_uid.get(&bid).copied().flatten();

        if let Some(&mid) = uid_to_main_id.get(uid) {
            let orig = &merged.nodes[mid];
            let node_pinned = orig.taste_pins.node;
            if orig != bnode {
                let mut next = bnode.clone();
                next.parent = orig.parent;
                if !accept_pinned_overrides && !orig.taste_pins.is_empty() {
                    preserve_human_pins(orig, &mut next);
                }
                if next != *orig {
                    merged.nodes[mid] = next;
                    updated += 1;
                }
            }
            if let Some(pu) = puid
                && (accept_pinned_overrides || !node_pinned)
            {
                pending_parents.push((mid, pu));
            }
        } else {
            let mut next = bnode.clone();
            next.parent = None;
            let new_id = merged.add(next);
            uid_to_main_id.insert(uid.to_owned(), new_id);
            if let Some(pu) = puid {
                pending_parents.push((new_id, pu));
            }
            added += 1;
        }
    }

    // Reconnect parent pointers strictly by UID.
    for (nid, puid) in pending_parents {
        if let Some(&pid) = uid_to_main_id.get(puid)
            && pid != nid
        {
            merged.nodes[nid].parent = Some(pid);
        }
    }

    // Merge additive components & datasets by ID.
    let mut existing_comps: BTreeSet<String> = merged.components.iter().map(|c| c.id.clone()).collect();
    for c in &branch_scene.components {
        if existing_comps.insert(c.id.clone()) {
            merged.components.push(c.clone());
        }
    }
    for ds in &branch_scene.datasets {
        crate::vessels::upsert_dataset(&mut merged, ds.clone());
    }
    if merged.deck_manifest.is_none() && branch_scene.deck_manifest.is_some() {
        merged.deck_manifest = branch_scene.deck_manifest.clone();
    }

    merged.validate()?;
    Ok((merged, added, updated))
}

/// Applies a branch's design-token changes onto `main`: each palette role, extra palette
/// token, and the typography / layout / motion / 3D / shader sections the branch changed.
/// Main's identity (id, name, guardrails, unknown keys) stays. `None` when nothing changed.
pub(crate) fn merge_branch_style(main: &StylePack, branch: &StylePack) -> Option<StylePack> {
    let mut next = main.clone();
    {
        let (np, bp) = (&mut next.palette, &branch.palette);
        for (dst, src) in [
            (&mut np.bg, &bp.bg),
            (&mut np.surface, &bp.surface),
            (&mut np.ink, &bp.ink),
            (&mut np.muted, &bp.muted),
            (&mut np.accent, &bp.accent),
            (&mut np.on_accent, &bp.on_accent),
            (&mut np.border, &bp.border),
            (&mut np.danger, &bp.danger),
        ] {
            if dst != src {
                dst.clone_from(src);
            }
        }
        for (k, v) in &bp.extra {
            if np.extra.get(k) != Some(v) {
                np.extra.insert(k.clone(), v.clone());
            }
        }
    }
    if next.typography != branch.typography {
        next.typography = branch.typography.clone();
    }
    if next.layout != branch.layout {
        next.layout = branch.layout.clone();
    }
    if next.motion != branch.motion {
        next.motion = branch.motion.clone();
    }
    if next.scene3d != branch.scene3d {
        next.scene3d = branch.scene3d.clone();
    }
    if next.shader != branch.shader {
        next.shader = branch.shader.clone();
    }
    (next != *main).then_some(next)
}

// ---------------------------------------------------------------------------------------------
// Non-destructive wild exploration (`Node.explore`)
// ---------------------------------------------------------------------------------------------

/// How an explored frame rejoins the brand when it is promoted.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExplorePromoteMode {
    /// Record the exploration's raw off-palette colours as new `style.json` tokens.
    AdoptTokens,
    /// Snap the exploration's raw off-palette colours to the nearest existing palette role.
    SnapToStyle,
}

const EXPLORE_GAP_PX: f64 = 80.;
const PALETTE_ROLES: [&str; 8] =
    ["bg", "surface", "ink", "muted", "accent", "on_accent", "border", "danger"];

fn frame_or_err(scene: &Scene, frame_id: Id) -> Result<&Node, String> {
    let n = scene.nodes.get(frame_id).ok_or_else(|| "Frame not found".to_owned())?;
    if !n.is_frame() {
        return Err(format!("'{}' is not a frame", n.label()));
    }
    Ok(n)
}

/// Clones `frame_id` and all its descendants to the right of the original (+80px gap) with
/// fresh `uid`s, marks the copy `explore = true`, titles it `"<Title> · Explore"` and clears
/// its taste pins, so the exploration can go off-brand without touching the original.
pub(crate) fn duplicate_frame_for_explore(scene: &mut Scene, frame_id: Id) -> Result<Id, String> {
    let title = frame_or_err(scene, frame_id)?.label().to_owned();
    let originals: Vec<Id> = scene.scope(&[frame_id]);
    let before: std::collections::HashSet<Id> = scene.nodes.keys().collect();
    let copy = scene
        .duplicate(&[frame_id])
        .first()
        .copied()
        .ok_or_else(|| "Duplicate produced no frame".to_owned())?;
    let copies = scene.scope(&[copy]);
    debug_assert_eq!(copies.len(), originals.len());
    for id in copies {
        if before.contains(&id) {
            continue;
        }
        let n = &mut scene.nodes[id];
        // `Scene::duplicate` leaves a 32px gap; widen it to the exploration gap.
        n.x += EXPLORE_GAP_PX - 32.;
        n.explore = true;
        n.taste_pins.clear();
        if id == copy {
            n.frame_title = Some(format!("{title} · Explore"));
        } else if n.is_frame()
            && let Some(t) = n.frame_title.take()
        {
            // Nested frames keep their own titles, not `Scene::duplicate`'s "copy" suffix.
            let restored = t.strip_suffix(" copy").unwrap_or(&t).to_owned();
            n.frame_title = (restored != n.name).then_some(restored);
        }
    }
    scene.validate()?;
    Ok(copy)
}

fn raw_hex(fill: &str) -> Option<[u8; 3]> {
    crate::pack::parse_hex(fill)
}

fn palette_has(pack: &StylePack, rgb: [u8; 3]) -> bool {
    PALETTE_ROLES
        .iter()
        .any(|r| pack.palette.get(r).and_then(crate::pack::parse_hex) == Some(rgb))
        || pack
            .palette
            .extra
            .values()
            .any(|v| v.as_str().and_then(crate::pack::parse_hex) == Some(rgb))
}

fn nearest_role(pack: &StylePack, rgb: [u8; 3]) -> Option<&'static str> {
    let dist = |o: [u8; 3]| -> u32 {
        (0..3).map(|i| (i32::from(rgb[i]) - i32::from(o[i])).pow(2) as u32).sum()
    };
    PALETTE_ROLES
        .iter()
        .filter_map(|&r| Some((r, dist(pack.palette.get(r).and_then(crate::pack::parse_hex)?))))
        .min_by_key(|&(_, d)| d)
        .map(|(r, _)| r)
}

/// Promotes an explored frame back into the brand: clears `explore` on it and its descendants,
/// then either adopts its raw off-palette `#hex` fills as `explore-<n>` palette tokens
/// (returns how many tokens were added) or snaps them to the nearest palette role by RGB
/// distance (returns how many nodes were snapped).
pub(crate) fn promote_explore_frame(
    scene: &mut Scene,
    pack: &mut StylePack,
    frame_id: Id,
    mode: ExplorePromoteMode,
) -> Result<usize, String> {
    frame_or_err(scene, frame_id)?;
    let ids = scene.scope(&[frame_id]);
    let mut count = 0usize;
    for &id in &ids {
        let n = &mut scene.nodes[id];
        n.explore = false;
        let Some(rgb) = raw_hex(&n.fill) else {
            continue;
        };
        if palette_has(pack, rgb) {
            continue;
        }
        match mode {
            ExplorePromoteMode::AdoptTokens => {
                let mut i = 1usize;
                while pack.palette.extra.contains_key(&format!("explore-{i}")) {
                    i += 1;
                }
                pack.palette.extra.insert(
                    format!("explore-{i}"),
                    serde_json::Value::String(crate::pack::to_hex(rgb)),
                );
                count += 1;
            }
            ExplorePromoteMode::SnapToStyle => {
                if let Some(role) = nearest_role(pack, rgb) {
                    n.fill = role.to_owned();
                    count += 1;
                }
            }
        }
    }
    Ok(count)
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibrarySyncReport {
    pub libraries_checked: usize,
    pub styles_updated: usize,
    pub components_updated: usize,
    pub refs_added: usize,
}

/// Pulls tokens, components (`rev`-checked + validated), and optional moodboard references from
/// every plain-file `LinkedLibrary` folder declared in `scene.libraries` (strictly non-symlink).
pub(crate) fn sync_linked_libraries(
    project_dir: &Path,
    scene: &mut Scene,
    pack: &mut StylePack,
) -> Result<LibrarySyncReport, String> {
    let mut rep = LibrarySyncReport::default();
    let canon_proj = fs::canonicalize(project_dir)
        .map_err(|e| format!("Cannot resolve project folder {}: {e}", project_dir.display()))?;
    let workspace_root = project_dir
        .parent()
        .filter(|p| p.parent().is_some())
        .unwrap_or(project_dir);
    let canon_workspace = fs::canonicalize(workspace_root).ok();
    let libs = scene.libraries.clone();
    for (idx, lib) in libs.iter().enumerate() {
        if lib.path.trim().is_empty()
            || lib.path.len() > 512
            || lib.path.chars().any(char::is_control)
        {
            return Err(format!("Linked library '{}' has an invalid path", lib.name));
        }
        let raw = Path::new(&lib.path);
        if crate::encoding::is_unc_or_device_path(raw) {
            return Err(format!(
                "Linked library '{}' cannot use UNC or device paths",
                lib.name
            ));
        }
        let lib_dir = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            let mut parent_hops = 0usize;
            let mut seen_normal = false;
            for comp in raw.components() {
                match comp {
                    std::path::Component::CurDir => {}
                    std::path::Component::ParentDir => {
                        if seen_normal || parent_hops >= 1 {
                            return Err(format!(
                                "Linked library '{}' cannot traverse outside immediate workspace",
                                lib.name
                            ));
                        }
                        parent_hops += 1;
                    }
                    std::path::Component::Normal(_) => {
                        seen_normal = true;
                    }
                    std::path::Component::RootDir | std::path::Component::Prefix(_) => {
                        return Err(format!(
                            "Linked library '{}' has an invalid path prefix",
                            lib.name
                        ));
                    }
                }
            }
            project_dir.join(raw)
        };
        crate::encoding::reject_symlink_chain(workspace_root, &lib_dir).map_err(|_| {
            format!(
                "Linked library '{}' must not traverse symlinks",
                lib.name
            )
        })?;
        let meta = fs::symlink_metadata(&lib_dir).map_err(|_| {
            format!("Linked library '{}' folder missing: {}", lib.name, lib_dir.display())
        })?;
        if meta.file_type().is_symlink() || !meta.is_dir() {
            return Err(format!(
                "Linked library '{}' must be a regular non-symlink folder",
                lib.name
            ));
        }
        let canon_lib = fs::canonicalize(&lib_dir).map_err(|e| {
            format!("Linked library '{}' cannot be resolved: {e}", lib.name)
        })?;
        if canon_proj == canon_lib {
            return Err(format!("Linked library '{}' cannot point to this same project", lib.name));
        }
        let in_project = canon_lib.starts_with(&canon_proj);
        let in_workspace = canon_workspace
            .as_ref()
            .is_some_and(|cw| canon_lib.starts_with(cw) && canon_lib != *cw);
        if !in_project && !in_workspace {
            return Err(format!(
                "Linked library '{}' must stay within the project or its immediate parent workspace",
                lib.name
            ));
        }
        rep.libraries_checked += 1;
        let style_path = lib_dir.join("style.json");
        if lib.sync_style
            && fs::symlink_metadata(&style_path)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
        {
            let doc = crate::pack::Document::open(&style_path)
                .map_err(|e| format!("Library '{}' style.json invalid: {e}", lib.name))?;
            if doc.pack.palette != pack.palette
                || doc.pack.typography != pack.typography
                || doc.pack.layout != pack.layout
                || doc.pack.motion != pack.motion
                || doc.pack.shader != pack.shader
            {
                pack.palette = doc.pack.palette;
                pack.typography = doc.pack.typography;
                pack.layout = doc.pack.layout;
                pack.motion = doc.pack.motion;
                pack.shader = doc.pack.shader;
                if let Some(modes) = doc.pack.extra.get("modes") {
                    pack.extra.insert("modes".into(), modes.clone());
                }
                rep.styles_updated += 1;
            }
        }
        let art_path = lib_dir.join("atomic.json");
        if (lib.sync_components || lib.sync_moodboard)
            && fs::symlink_metadata(&art_path)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
        {
            let bytes = crate::encoding::read_file_bounded(&art_path, 32 * 1024 * 1024)
                .map_err(|e| format!("Cannot read library '{}' atomic.json: {e}", lib.name))?;
            let lib_scene: Scene = serde_json::from_slice(&bytes)
                .map_err(|e| format!("Library '{}' atomic.json invalid: {e}", lib.name))?;
            lib_scene
                .validate()
                .map_err(|e| format!("Library '{}' failed validation: {e}", lib.name))?;
            if lib.sync_components {
                for comp in lib_scene.components {
                    if comp.template.is_empty() {
                        continue;
                    }
                    // Copy any project-local image assets referenced inside component template parts.
                    for part in &comp.template {
                        if let Some(rel) = part.node.image.as_deref()
                            && let Ok(src_img) = crate::image_asset::safe_relative_path(&lib_dir, rel)
                            && let Ok(img_bytes) = fs::read(&src_img)
                        {
                            let _ = crate::image_asset::commit_staged(project_dir, rel, &img_bytes);
                        }
                    }
                    if let Some(existing) = scene.components.iter_mut().find(|c| c.id == comp.id) {
                        if comp.rev > existing.rev || existing.template != comp.template {
                            *existing = comp;
                            rep.components_updated += 1;
                        }
                    } else {
                        scene.components.push(comp);
                        rep.components_updated += 1;
                    }
                }
            }
            if lib.sync_moodboard {
                for mref in lib_scene.media_refs {
                    if scene.media_refs.len() >= crate::references::LIMIT {
                        break;
                    }
                    if !scene.media_refs.iter().any(|r| r.file == mref.file)
                        && let Ok(raw_img) = crate::references::read(&lib_dir, &mref)
                    {
                        let dst_dir = project_dir.join("references");
                        if fs::create_dir_all(&dst_dir).is_ok() {
                            let dst = dst_dir.join(&mref.file);
                            if !dst.is_file() && atomic_write(&dst, &raw_img).is_err() {
                                continue;
                            }
                            scene.media_refs.push(mref);
                            rep.refs_added += 1;
                        }
                    }
                }
            }
        }
        if let Some(entry) = scene.libraries.get_mut(idx) {
            entry.last_synced_ms = now_ms();
        }
    }
    if rep.components_updated > 0 || rep.styles_updated > 0 {
        crate::components::sync_instances(scene, pack)?;
    }
    Ok(rep)
}

#[cfg(test)]
mod explore_tests {
    use super::*;

    fn pack() -> StylePack {
        let mut p = crate::pack::studio_slate();
        p.palette.extra.clear();
        p.palette.bg = "#000000".into();
        p.palette.surface = "#202020".into();
        p.palette.ink = "#ffffff".into();
        p.palette.muted = "#888888".into();
        p.palette.accent = "#ff0000".into();
        p.palette.on_accent = "#ffffff".into();
        p.palette.border = "#404040".into();
        p.palette.danger = "#cc0000".into();
        p
    }

    fn scene_with_frame() -> (Scene, Id, Id) {
        let mut s = Scene::default();
        let mut f = Node::new("Frame", 0., 0.);
        f.frame_title = Some("Hero".into());
        f.taste_pins.node = true;
        let fid = s.add(f);
        let mut child = Node::new("Rect", 20., 20.);
        child.parent = Some(fid);
        child.fill = "#fe1010".into();
        child.taste_pins.pin_prop("fill");
        let cid = s.add(child);
        (s, fid, cid)
    }

    #[test]
    fn duplicate_for_explore_clones_subtree_beside_original() {
        let (mut s, fid, cid) = scene_with_frame();
        let orig_frame = s.nodes[fid].clone();
        let orig_child = s.nodes[cid].clone();
        let copy = duplicate_frame_for_explore(&mut s, fid).unwrap();
        assert_ne!(copy, fid);
        assert_eq!(s.nodes[fid], orig_frame);
        assert_eq!(s.nodes[cid], orig_child);
        let f = &s.nodes[copy];
        assert!(f.explore);
        assert_eq!(f.frame_title.as_deref(), Some("Hero · Explore"));
        assert!(f.taste_pins.is_empty());
        assert_ne!(f.uid, orig_frame.uid);
        assert!(f.x >= orig_frame.bounds().x1 + 80. - 1e-6);
        let kids: Vec<Id> = s.scope(&[copy]).into_iter().filter(|&i| i != copy).collect();
        assert_eq!(kids.len(), 1);
        let k = &s.nodes[kids[0]];
        assert_eq!(k.parent, Some(copy));
        assert!(k.explore && k.taste_pins.is_empty());
        assert_eq!(k.fill, "#fe1010");
        assert_ne!(k.uid, orig_child.uid);
        assert!(duplicate_frame_for_explore(&mut s, cid).is_err());
    }

    #[test]
    fn promote_adopt_tokens_records_off_palette_colours() {
        let (mut s, fid, _) = scene_with_frame();
        let copy = duplicate_frame_for_explore(&mut s, fid).unwrap();
        let mut extra = Node::new("Rect", 0., 0.);
        extra.parent = Some(copy);
        extra.fill = "#ff0000".into(); // already the accent: not adopted
        s.add(extra);
        let mut p = pack();
        let n = promote_explore_frame(&mut s, &mut p, copy, ExplorePromoteMode::AdoptTokens).unwrap();
        assert_eq!(n, 1);
        assert_eq!(p.palette.extra.get("explore-1").and_then(|v| v.as_str()), Some("#fe1010"));
        assert!(s.scope(&[copy]).iter().all(|&i| !s.nodes[i].explore));
        // A second promote finds the colour already adopted.
        assert_eq!(
            promote_explore_frame(&mut s, &mut p, copy, ExplorePromoteMode::AdoptTokens).unwrap(),
            0
        );
    }

    #[test]
    fn promote_snap_to_style_rewires_to_nearest_role() {
        let (mut s, fid, _) = scene_with_frame();
        let copy = duplicate_frame_for_explore(&mut s, fid).unwrap();
        let mut grey = Node::new("Rect", 0., 0.);
        grey.parent = Some(copy);
        grey.fill = "#858585".into();
        let gid = s.add(grey);
        let mut p = pack();
        let before = p.clone();
        let n = promote_explore_frame(&mut s, &mut p, copy, ExplorePromoteMode::SnapToStyle).unwrap();
        assert_eq!(n, 2);
        assert_eq!(p, before);
        assert_eq!(s.nodes[gid].fill, "muted");
        let red = s.scope(&[copy]).into_iter().find(|&i| i != copy && i != gid).unwrap();
        assert_eq!(s.nodes[red].fill, "accent");
        assert!(!s.nodes[copy].explore);
        // Original frame is untouched.
        let orig_kid = s.scope(&[fid]).into_iter().find(|&i| i != fid).unwrap();
        assert_eq!(s.nodes[orig_kid].fill, "#fe1010");
    }

    #[test]
    fn promote_mode_serializes_kebab_case() {
        assert_eq!(serde_json::to_string(&ExplorePromoteMode::AdoptTokens).unwrap(), "\"adopt-tokens\"");
        assert_eq!(serde_json::to_string(&ExplorePromoteMode::SnapToStyle).unwrap(), "\"snap-to-style\"");
    }

    #[test]
    fn linked_library_sync_pulls_style_and_components() {
        let base = std::env::temp_dir().join(format!("atomic-lib-sync-{}", uuid::Uuid::new_v4().simple()));
        let lib_dir = base.join("brand-lib");
        let app_dir = base.join("app-proj");
        fs::create_dir_all(&lib_dir).unwrap();
        fs::create_dir_all(&app_dir).unwrap();

        let mut lib_pack = pack();
        lib_pack.palette.accent = "#00cc88".into();
        let lib_doc = crate::pack::Document::new(&lib_dir.join("style.json"), lib_pack.clone());
        atomic_write(&lib_dir.join("style.json"), lib_doc.file_text().as_bytes()).unwrap();

        let mut lib_scene = Scene::default();
        let mut f = Node::new("Frame", 0., 0.);
        f.d = "M0 0H180V48H0Z".into();
        f.frame_title = Some("SharedCTA".into());
        f.fill = "accent".into();
        let fid = lib_scene.add(f);
        let (cid, _) = crate::components::create_from_frame(&mut lib_scene, fid, None, &lib_pack).unwrap();
        atomic_write(
            &lib_dir.join("atomic.json"),
            &serde_json::to_vec_pretty(&lib_scene).unwrap(),
        )
        .unwrap();

        let mut app_scene = Scene::default();
        app_scene.libraries.push(crate::scene::LinkedLibrary {
            id: "lib-1".into(),
            name: "Brand Lib".into(),
            path: "../brand-lib".into(),
            sync_style: true,
            sync_components: true,
            sync_moodboard: false,
            last_synced_ms: 0,
        });
        let mut app_pack = pack();
        assert_ne!(app_pack.palette.accent, "#00cc88");

        let rep = sync_linked_libraries(&app_dir, &mut app_scene, &mut app_pack).unwrap();
        assert_eq!(rep.libraries_checked, 1);
        assert_eq!(rep.styles_updated, 1);
        assert_eq!(rep.components_updated, 1);
        assert_eq!(app_pack.palette.accent, "#00cc88");
        assert!(crate::components::find_component(&app_scene, &cid).is_some());
        assert!(app_scene.libraries[0].last_synced_ms > 0);

        let _ = fs::remove_dir_all(base);
    }
}

#[cfg(test)]
mod compare_tests {
    use super::*;

    fn pinned_main() -> (Scene, Id, Id) {
        let mut s = Scene::default();
        let mut mark = Node::new("Brand Mark", 0., 0.);
        mark.uid = Some("mark".into());
        mark.fill = "accent".into();
        mark.taste_pins.pin_prop("fill");
        let mid = s.add(mark);
        let mut body = Node::new("Body", 40., 40.);
        body.uid = Some("body".into());
        let bid = s.add(body);
        (s, mid, bid)
    }

    #[test]
    fn merge_branch_style_applies_only_changed_tokens() {
        let main = crate::pack::editorial_warm();
        assert!(merge_branch_style(&main, &main).is_none());
        let mut branch = main.clone();
        branch.name = "renamed elsewhere".into();
        branch.palette.accent = "#123456".into();
        branch
            .palette
            .extra
            .insert("highlight".into(), serde_json::Value::String("#abcdef".into()));
        let merged = merge_branch_style(&main, &branch).expect("token change");
        assert_eq!(merged.palette.accent, "#123456");
        assert_eq!(merged.palette.extra.get("highlight"), branch.palette.extra.get("highlight"));
        assert_eq!(merged.palette.ink, main.palette.ink);
        assert_eq!(merged.name, main.name, "main keeps its identity");
    }

    #[test]
    fn pinned_conflict_is_detected_and_kept_on_accept() {
        let (main, mid, bid) = pinned_main();
        let mut branch = main.clone();
        branch.nodes[mid].fill = "#ff00ff".into();
        branch.nodes[bid].x = 90.;
        let conflicts = detect_taste_conflicts(&main, &branch);
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].label, "Brand Mark");
        assert_eq!(conflicts[0].pinned_props, vec!["fill".to_owned()]);
        let (kept, _, updated) = merge_branch_into_main(&main, &branch, false).unwrap();
        assert_eq!(kept.nodes[mid].fill, "accent");
        assert_eq!(kept.nodes[bid].x, 90.);
        assert_eq!(updated, 1);
        let (all, _, _) = merge_branch_into_main(&main, &branch, true).unwrap();
        assert_eq!(all.nodes[mid].fill, "#ff00ff");
    }

    #[test]
    fn a_pinned_fill_does_not_bring_back_the_shader_a_branch_changed() {
        use crate::finish::Finish;
        for next in [Finish::ChromaticGlass, Finish::Flat] {
            let (mut main, mid, _) = pinned_main();
            main.nodes[mid].set_finish(Finish::Prism);
            main.nodes[mid].fills = main.nodes[mid].effective_fills();
            let mut branch = main.clone();
            branch.nodes[mid].set_finish(next);
            branch.nodes[mid].sync_shader_to_fills();
            let (mut kept, ..) = merge_branch_into_main(&main, &branch, false).unwrap();
            let n = &mut kept.nodes[mid];
            assert_eq!((n.fill.as_str(), n.finish), ("accent", next));
            n.sync_legacy_from_fills(); // what the next fill edit does
            assert_eq!(n.finish, next);
        }
    }
}
