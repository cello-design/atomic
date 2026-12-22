//! Unified Atomic Components (`Component == Vessel`): materialized synced subtrees with
//! declarative Props, Slots, VariantRules, Overrides, `codeLink` provenance, optional `frameClass`
//! & `disqualifier`, `<1 ms` variant × mode matrix lint, and typed TSX export (unified components).

use crate::arrangement::{self, Flow};
use crate::finish::Finish;
use crate::lettering::{Text, TextOverrides};
use crate::lint::{self, LintOptions, Report};
use crate::output::kit_role;
use crate::pack::StylePack;
use crate::scene::{Id, Node, Scene, ShadowSpec, StrokeSpec, new_node_uid};
use crate::system_tokens::{active as active_mode, modes as pack_modes, switch as switch_mode};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FrameClass {
    Message,
    Reading,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CodeLink {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package: Option<String>,
    pub file: String,
    pub export_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PropKind {
    Text,
    Color,
    Bool,
    Enum { options: Vec<String> },
    Finish,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum PropValue {
    Bool(bool),
    Text(String),
}

impl PropValue {
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Text(s) => Some(s.as_str()),
            Self::Bool(_) => None,
        }
    }
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            Self::Text(_) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PropField {
    TextContent,
    Fill,
    Visible,
    Finish,
    StrokeColor,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropTarget {
    pub part_id: String,
    pub field: PropField,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PropDef {
    pub name: String,
    pub kind: PropKind,
    pub default: PropValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bind: Option<PropTarget>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NodePatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<Option<StrokeSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<Option<ShadowSpec>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opacity: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blend: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<Finish>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_deg: Option<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shimmer: Option<bool>,
    /// The shader an instance layer switched off, or `Some(None)` when it is back on.
    #[serde(default, skip_serializing_if = "Option::is_none", with = "some_or_null")]
    pub shader_off: Option<Option<Box<crate::finish::ShaderOff>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_content: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<Option<Flow>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_content: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_role: Option<String>,
    /// The layer's own font family. An empty string goes back to the role's face.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "fontFamily", alias = "family")]
    pub text_family: Option<String>,
    /// The layer's own size, weight, spacing and alignment. The default goes back to the role's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) text_style: Option<TextOverrides>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_px: Option<Option<f64>>,
}

/// Keeps a written `null` apart from a missing field, so "back on" survives a save.
mod some_or_null {
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    pub fn serialize<T: Serialize, S: Serializer>(v: &Option<T>, s: S) -> Result<S::Ok, S::Error> {
        v.serialize(s)
    }
    pub fn deserialize<'de, T: Deserialize<'de>, D: Deserializer<'de>>(d: D) -> Result<Option<T>, D::Error> {
        T::deserialize(d).map(Some)
    }
}

impl NodePatch {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    pub fn apply(&self, node: &mut Node, pack: &StylePack) -> Result<(), String> {
        if let Some(fill) = &self.fill {
            node.fill = fill.clone();
        }
        if let Some(stroke) = &self.stroke {
            node.stroke = stroke.clone();
        }
        if let Some(shadow) = &self.shadow {
            node.shadow = shadow.clone();
        }
        if let Some(op) = self.opacity {
            node.opacity = op.clamp(0.0, 1.0);
        }
        if let Some(blend) = &self.blend {
            node.blend = blend.clone();
        }
        // Before the finish, so the template's own shader leaves its fill stack too.
        match &self.shader_off {
            Some(Some(_)) => node.turn_shader_off(),
            Some(None) => _ = node.restore_shader(),
            None => {}
        }
        if let Some(finish) = self.finish {
            node.set_finish(finish);
            if matches!(self.shader_off, Some(None)) {
                node.sync_shader_to_fills();
            }
        }
        if let Some(deg) = self.light_deg {
            node.light_deg = deg.map(|v| v.rem_euclid(360.0));
        }
        if let Some(shimmer) = self.shimmer {
            node.shimmer = shimmer;
        }
        if let Some(off) = &self.shader_off {
            node.shader_off = off.clone();
        }
        if let Some(hidden) = self.hidden {
            node.hidden = hidden;
        }
        if let Some(clip) = self.clip_content
            && node.is_frame()
        {
            node.clip_content = clip;
        }
        if let Some(flow) = self.flow
            && node.is_frame()
        {
            node.flow = flow;
        }
        if let Some(gap) = self.clearance_px {
            node.clearance_px = gap.filter(|g| *g > 0.0);
        }
        if self.width.is_some() || self.height.is_some() {
            let b = node.bounds();
            let w = self.width.unwrap_or_else(|| b.width()).max(1.0);
            let h = self.height.unwrap_or_else(|| b.height()).max(1.0);
            node.d = format!("M0 0H{w}V{h}H0Z");
            if let Some(r) = node.corner_radius {
                node.set_corner_radius(r);
            }
        }
        if let Some(rad_opt) = self.corner_radius {
            node.set_corner_radius(rad_opt.unwrap_or(0.0));
        }
        let restyles_text =
            node.text.is_some() && (self.text_family.is_some() || self.text_style.is_some());
        if self.text_content.is_some() || self.text_role.is_some() || restyles_text {
            let role = self
                .text_role
                .clone()
                .or_else(|| node.text.as_ref().map(|t| t.role.clone()))
                .unwrap_or_else(|| "body".into());
            let content = self
                .text_content
                .clone()
                .or_else(|| node.text.as_ref().map(|t| t.content.clone()))
                .unwrap_or_default();
            let family = match &self.text_family {
                Some(f) => Some(f.trim().to_owned()).filter(|f| !f.is_empty()),
                None => node.text.as_ref().and_then(|t| t.family.clone()),
            };
            let overrides = match &self.text_style {
                Some(o) => Some(o.clone()).filter(|o| !o.is_default()),
                None => node.text.as_ref().and_then(|t| t.overrides.clone()),
            };
            let next = Text { content, role, family, overrides };
            let (d, tb) = next.outline_with_box(pack)?;
            node.d = d;
            node.text_box = Some(tb);
            node.text = Some(next);
        }
        Ok(())
    }

    /// Computes a sparse diff from `base` node to `edited` node.
    pub fn diff(base: &Node, edited: &Node) -> Self {
        let mut p = Self::default();
        if base.fill != edited.fill { p.fill = Some(edited.fill.clone()); }
        if base.stroke != edited.stroke { p.stroke = Some(edited.stroke.clone()); }
        if base.shadow != edited.shadow { p.shadow = Some(edited.shadow.clone()); }
        if base.corner_radius != edited.corner_radius { p.corner_radius = Some(edited.corner_radius); }
        if (base.opacity - edited.opacity).abs() > 1e-4 { p.opacity = Some(edited.opacity); }
        if base.blend != edited.blend { p.blend = Some(edited.blend.clone()); }
        if base.finish != edited.finish { p.finish = Some(edited.finish); }
        if base.light_deg != edited.light_deg { p.light_deg = Some(edited.light_deg); }
        if base.shimmer != edited.shimmer { p.shimmer = Some(edited.shimmer); }
        if base.shader_off != edited.shader_off { p.shader_off = Some(edited.shader_off.clone()); }
        // Removed, not switched back on: both ends are flat, so say so.
        if base.shader_off.is_some() && edited.shader_off.is_none() && !edited.shaded() {
            p.finish = Some(edited.finish);
        }
        if base.hidden != edited.hidden { p.hidden = Some(edited.hidden); }
        if base.is_frame() && base.clip_content != edited.clip_content {
            p.clip_content = Some(edited.clip_content);
        }
        if base.is_frame() && base.flow != edited.flow {
            p.flow = Some(edited.flow);
        }
        if base.clearance_px != edited.clearance_px { p.clearance_px = Some(edited.clearance_px); }
        if base.text.is_none() && edited.text.is_none() {
            let bb = base.bounds();
            let eb = edited.bounds();
            if (bb.width() - eb.width()).abs() > 0.25 { p.width = Some(eb.width()); }
            if (bb.height() - eb.height()).abs() > 0.25 { p.height = Some(eb.height()); }
        }
        if let (Some(bt), Some(et)) = (&base.text, &edited.text) {
            if bt.content != et.content { p.text_content = Some(et.content.clone()); }
            if bt.role != et.role { p.text_role = Some(et.role.clone()); }
            if bt.family != et.family { p.text_family = Some(et.family.clone().unwrap_or_default()); }
            let style = |t: &Text| t.overrides.clone().unwrap_or_default();
            if style(bt) != style(et) { p.text_style = Some(style(et)); }
        }
        p
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VariantRule {
    pub when: BTreeMap<String, PropValue>,
    pub patches: BTreeMap<String, NodePatch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SlotDef {
    pub id: String,
    pub part_id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplatePart {
    pub part_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_part_id: Option<String>,
    pub node: Node,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ScrollPosition {
    #[default]
    Scroll,
    Fixed,
    Sticky,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MotionTrigger {
    #[default]
    Hover,
    Press,
    Focus,
    Enter,
    Exit,
    Tap,
    State,
}

impl MotionTrigger {
    pub fn label(self) -> &'static str {
        match self {
            Self::Hover => "Hover",
            Self::Press => "Press",
            Self::Focus => "Focus",
            Self::Enter => "Enter",
            Self::Exit => "Exit",
            Self::Tap => "Tap",
            Self::State => "State",
        }
    }
}

fn default_visible_true() -> bool {
    true
}
fn is_visible_true(v: &bool) -> bool {
    *v
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MotionTransition {
    pub id: String,
    #[serde(default)]
    pub trigger: MotionTrigger,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub from_state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub to_state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target_frame_uid: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub spring_token: String,
    #[serde(default)]
    pub duration_ms: u32,
    #[serde(default)]
    pub delay_ms: u32,
    #[serde(default)]
    pub stagger_ms: u32,
    #[serde(default = "default_visible_true", skip_serializing_if = "is_visible_true")]
    pub visible: bool,
    /// Optional interactive prototype variable assignments applied when this transition fires.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub set_vars: BTreeMap<String, serde_json::Value>,
    /// Optional boolean prototype variable toggled when this transition fires.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub toggle_var: Option<String>,
    /// Optional guard expression (e.g. `"termsAccepted"` or `"selectedPlan == Pro"`); blocks trigger when false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<String>,
    /// Optional component instance state to switch to on trigger.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub set_instance_state: Option<String>,
}

impl std::hash::Hash for MotionTransition {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.id.hash(state);
        self.trigger.hash(state);
        self.from_state.hash(state);
        self.to_state.hash(state);
        self.target_frame_uid.hash(state);
        self.spring_token.hash(state);
        self.duration_ms.hash(state);
        self.delay_ms.hash(state);
        self.stagger_ms.hash(state);
        self.visible.hash(state);
        for (k, v) in &self.set_vars {
            k.hash(state);
            v.to_string().hash(state);
        }
        self.toggle_var.hash(state);
        self.when.hash(state);
        self.set_instance_state.hash(state);
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetachedFrom {
    pub component_id: String,
    pub component_name: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub variant_props: BTreeMap<String, PropValue>,
    /// Preserves `node.uid -> part_id` across detach so reattach diffs & restores children without duplication.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub part_uid_map: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReattachMode {
    AddAsState(String),
    ReplaceMaster,
    KeepDetached,
}

/// Fast zero-allocation settling duration (ms) for a damped harmonic spring, cached by `(stiffness, damping)`.
pub fn spring_settle_ms(stiffness: f64, damping: f64) -> u32 {
    use std::cell::RefCell;
    thread_local! {
        static CACHE: RefCell<HashMap<(u64, u64), u32>> = RefCell::new(HashMap::new());
    }
    let key = (stiffness.to_bits(), damping.to_bits());
    CACHE.with(|c| {
        if let Some(&ms) = c.borrow().get(&key) {
            return ms;
        }
        let k = stiffness.clamp(40.0, 1200.0);
        let d = damping.clamp(4.0, 120.0);
        let dt = 1.0 / 240.0;
        let mut x = 0.0_f64;
        let mut v = 0.0_f64;
        let mut settle_step = 40usize;
        for step in 0..480 {
            let a = -k * (x - 1.0) - d * v;
            v += a * dt;
            x += v * dt;
            if (x - 1.0).abs() > 0.004 || v.abs() > 0.02 {
                settle_step = step + 1;
            }
        }
        let ms = (((settle_step.clamp(28, 360) as f64) * dt) * 1000.0).round() as u32;
        let ms = ms.max(120);
        let mut map = c.borrow_mut();
        if map.len() > 64 {
            map.clear();
        }
        map.insert(key, ms);
        ms
    })
}

/// Bakes a damped harmonic spring (`stiffness`, `damping`) into a standards-compliant CSS
/// `linear(...)` easing curve + settling duration in ms for zero-dependency Web/TSX export.
pub fn bake_css_spring_linear(stiffness: f64, damping: f64) -> (String, u32) {
    use std::fmt::Write as _;
    let k = stiffness.clamp(40.0, 1200.0);
    let c = damping.clamp(4.0, 120.0);
    let dt = 1.0 / 240.0;
    let mut x = 0.0_f64;
    let mut v = 0.0_f64;
    let mut trace = [0.0_f64; 480];
    let mut settle_step = 40usize;
    for (step, slot) in trace.iter_mut().enumerate() {
        let a = -k * (x - 1.0) - c * v;
        v += a * dt;
        x += v * dt;
        *slot = x;
        if (x - 1.0).abs() > 0.004 || v.abs() > 0.02 {
            settle_step = step + 1;
        }
    }
    let total_steps = settle_step.clamp(28, 360);
    let duration_ms = ((total_steps as f64 * dt) * 1000.0).round() as u32;
    let mut out = String::with_capacity(144);
    out.push_str("linear(0");
    for i in 1..16 {
        let idx = (i * (total_steps - 1)) / 16;
        let _ = write!(out, ", {:.3}", trace[idx]);
    }
    out.push_str(", 1)");
    (out, duration_ms.max(120))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComponentDef {
    pub id: String,
    pub name: String,
    pub rev: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_class: Option<FrameClass>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_link: Option<CodeLink>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disqualifier: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub props: Vec<PropDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<VariantRule>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<SlotDef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub transitions: Vec<MotionTransition>,
    pub template: Vec<TemplatePart>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceBinding {
    pub component_id: String,
    pub synced_rev: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub props: BTreeMap<String, PropValue>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: BTreeMap<String, NodePatch>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_break: Option<String>,
}

fn slug(raw: &str, fallback: &str) -> String {
    let mut out = String::new();
    let mut prev_sep = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_sep = false;
        } else if !out.is_empty() && !prev_sep {
            out.push('_');
            prev_sep = true;
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.chars().take(36).collect()
    }
}

fn unique_id(base: &str, used: &mut HashSet<String>) -> String {
    let mut cand = base.to_string();
    let mut n = 2usize;
    while !used.insert(cand.clone()) {
        cand = format!("{base}_{n}");
        n += 1;
    }
    cand
}

pub fn find_component<'a>(scene: &'a Scene, id_or_name: &str) -> Option<&'a ComponentDef> {
    scene
        .components
        .iter()
        .find(|c| c.id == id_or_name)
        .or_else(|| {
            scene
                .components
                .iter()
                .find(|c| c.name.eq_ignore_ascii_case(id_or_name))
        })
}

pub fn find_component_mut<'a>(scene: &'a mut Scene, id_or_name: &str) -> Option<&'a mut ComponentDef> {
    if let Some(pos) = scene.components.iter().position(|c| c.id == id_or_name) {
        return scene.components.get_mut(pos);
    }
    let pos = scene
        .components
        .iter()
        .position(|c| c.name.eq_ignore_ascii_case(id_or_name))?;
    scene.components.get_mut(pos)
}

pub fn owning_instance(scene: &Scene, id: Id) -> Option<Id> {
    let mut cur = Some(id);
    let mut hops = 0usize;
    while let Some(nid) = cur {
        let n = scene.nodes.get(nid)?;
        if n.instance.is_some() {
            return Some(nid);
        }
        cur = n.parent;
        hops += 1;
        if hops > 32 {
            break;
        }
    }
    None
}

pub fn instance_count(scene: &Scene, component_id: &str) -> usize {
    scene
        .order
        .iter()
        .filter(|&&id| {
            scene
                .nodes
                .get(id)
                .and_then(|n| n.instance.as_ref())
                .is_some_and(|i| i.component_id == component_id)
        })
        .count()
}

/// Tail of the error for a part outside any component instance.
pub(crate) const ORPHAN_PART: &str = "has no owning component instance";

/// Validates component definitions, instance references, part ownership, and nesting bounds.
pub fn validate_components(scene: &Scene) -> Result<(), String> {
    let mut comp_ids = HashSet::with_capacity(scene.components.len());
    let mut comp_parts: HashMap<&str, HashSet<&str>> = HashMap::new();
    for c in &scene.components {
        if c.id.trim().is_empty() || c.name.trim().is_empty() {
            return Err("Component id and name cannot be empty".into());
        }
        if !comp_ids.insert(c.id.as_str()) {
            return Err(format!("Duplicate component id '{}'", c.id));
        }
        if c.template.is_empty() || c.template[0].part_id != "root" || !c.template[0].node.is_frame() {
            return Err(format!(
                "Component '{}' template must start with a 'root' Frame part",
                c.name
            ));
        }
        let mut parts = HashSet::with_capacity(c.template.len());
        for p in &c.template {
            if p.part_id.trim().is_empty() || !parts.insert(p.part_id.as_str()) {
                return Err(format!(
                    "Component '{}' has duplicate or empty part_id '{}'",
                    c.name, p.part_id
                ));
            }
            if let Some(pp) = &p.parent_part_id
                && !parts.contains(pp.as_str())
            {
                return Err(format!(
                    "Component '{}' part '{}' references missing parent '{}'",
                    c.name, p.part_id, pp
                ));
            }
        }
        for slot in &c.slots {
            if !parts.contains(slot.part_id.as_str()) {
                return Err(format!(
                    "Component '{}' slot '{}' references missing part '{}'",
                    c.name, slot.id, slot.part_id
                ));
            }
        }
        comp_parts.insert(c.id.as_str(), parts);
    }

    for &id in &scene.order {
        let n = &scene.nodes[id];
        if let Some(inst) = &n.instance {
            if !n.is_frame() {
                return Err("Component instance root must be a Frame".into());
            }
            if !comp_ids.contains(inst.component_id.as_str()) {
                return Err(format!(
                    "Instance '{}' references unknown component '{}'",
                    n.label(),
                    inst.component_id
                ));
            }
            // Check nesting depth & cycles.
            let mut depth = 1usize;
            let mut cur = n.parent;
            while let Some(pid) = cur {
                let Some(pn) = scene.nodes.get(pid) else {
                    break;
                };
                if let Some(pinst) = &pn.instance {
                    if pinst.component_id == inst.component_id {
                        return Err(format!(
                            "Recursive component nesting detected for '{}'",
                            inst.component_id
                        ));
                    }
                    depth += 1;
                    if depth > 8 {
                        return Err("Component instance nesting exceeds depth 8".into());
                    }
                }
                cur = pn.parent;
            }
        }
        if let Some(part_id) = &n.part_id {
            let Some(inst_id) = owning_instance(scene, id) else {
                return Err(format!("Part '{part_id}' {ORPHAN_PART}"));
            };
            let cid = scene.nodes[inst_id]
                .instance
                .as_ref()
                .unwrap()
                .component_id
                .as_str();
            if let Some(valid_parts) = comp_parts.get(cid)
                && !valid_parts.contains(part_id.as_str())
            {
                return Err(format!(
                    "Node '{}' has unknown part_id '{part_id}' for component '{cid}'",
                    n.label()
                ));
            }
        }
    }
    Ok(())
}

/// Converts an existing Frame (and its descendants) into a reusable `ComponentDef` and binds
/// that Frame in place as its first instance (`rev = 1`).
pub fn create_from_frame(
    scene: &mut Scene,
    frame_id: Id,
    name: Option<&str>,
    pack: &StylePack,
) -> Result<(String, Id), String> {
    let root_node = scene
        .nodes
        .get(frame_id)
        .ok_or("Select a frame to create a component")?;
    if !root_node.is_frame() {
        return Err("Only frames can be turned into components".into());
    }
    if root_node.instance.is_some() {
        return Err("This frame is already a component instance".into());
    }
    let comp_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| root_node.label())
        .to_string();
    let mut existing_ids: HashSet<String> = scene.components.iter().map(|c| c.id.clone()).collect();
    let comp_id = unique_id(&format!("cmp_{}", slug(&comp_name, "component")), &mut existing_ids);

    // Collect frame + descendants in topological parent-before-child order.
    let scope_ids = scene.scope(&[frame_id]);
    let origin_x = scene.nodes[frame_id].x;
    let origin_y = scene.nodes[frame_id].y;

    let mut ordered = Vec::with_capacity(scope_ids.len());
    ordered.push(frame_id);
    let mut remaining: Vec<Id> = scope_ids
        .into_iter()
        .filter(|&id| id != frame_id)
        .collect();
    let mut added: HashSet<Id> = HashSet::from([frame_id]);
    for _ in 0..32 {
        if remaining.is_empty() {
            break;
        }
        let mut next_rem = Vec::new();
        for id in remaining {
            if scene.nodes[id].parent.is_some_and(|p| added.contains(&p)) {
                ordered.push(id);
                added.insert(id);
            } else {
                next_rem.push(id);
            }
        }
        remaining = next_rem;
    }

    let mut id_to_part: HashMap<Id, String> = HashMap::new();
    let mut used_parts: HashSet<String> = HashSet::from(["root".into()]);
    let mut template = Vec::with_capacity(ordered.len());
    let mut props = Vec::new();
    let mut prop_names = HashSet::new();

    for &nid in &ordered {
        let orig = &scene.nodes[nid];
        let part_id = if nid == frame_id {
            "root".to_string()
        } else {
            unique_id(&slug(orig.label(), "part"), &mut used_parts)
        };
        id_to_part.insert(nid, part_id.clone());
        let parent_part_id = if nid == frame_id {
            None
        } else {
            orig.parent.and_then(|p| id_to_part.get(&p).cloned())
        };
        let mut tpl = orig.clone();
        tpl.uid = None;
        tpl.alternative_of = None;
        tpl.parent = None;
        tpl.instance = None;
        tpl.part_id = None;
        tpl.groups.clear();
        tpl.x -= origin_x;
        tpl.y -= origin_y;

        // Auto-expose each text layer's content as a clean typed Text prop (Paper ergonomics!).
        if let Some(t) = &orig.text {
            let pname = unique_id(&slug(orig.label(), "text"), &mut prop_names);
            props.push(PropDef {
                name: pname,
                kind: PropKind::Text,
                default: PropValue::Text(t.content.clone()),
                bind: Some(PropTarget {
                    part_id: part_id.clone(),
                    field: PropField::TextContent,
                }),
            });
        }

        template.push(TemplatePart {
            part_id,
            parent_part_id,
            node: tpl,
        });
    }

    let def = ComponentDef {
        id: comp_id.clone(),
        name: comp_name,
        rev: 1,
        frame_class: None,
        code_link: None,
        disqualifier: None,
        props,
        variants: Vec::new(),
        slots: Vec::new(),
        transitions: Vec::new(),
        template,
    };
    scene.components.push(def);

    // Bind original frame as the first synced instance.
    for (&nid, part_id) in &id_to_part {
        let n = &mut scene.nodes[nid];
        n.part_id = Some(part_id.clone());
        if nid == frame_id {
            n.instance = Some(InstanceBinding {
                component_id: comp_id.clone(),
                synced_rev: 1,
                props: BTreeMap::new(),
                overrides: BTreeMap::new(),
                declared_break: None,
            });
        }
    }
    sync_instances(scene, pack)?;
    Ok((comp_id, frame_id))
}

/// Consolidates 2+ designed state Frames into ONE parameterized `ComponentDef` with an Enum
/// variant prop + declarative `VariantRule`s (matching children by label).
pub fn create_from_frames(
    scene: &mut Scene,
    frame_ids: &[Id],
    name: &str,
    variant_prop: &str,
    pack: &StylePack,
) -> Result<(String, Id), String> {
    if frame_ids.len() < 2 {
        return Err("Provide at least 2 frames to consolidate into variants".into());
    }
    let primary = frame_ids[0];
    let primary_label = scene
        .nodes
        .get(primary)
        .ok_or("Primary frame missing")?
        .label()
        .to_string();
    let mut variant_options = vec![slug(&primary_label, "default")];

    // Snapshot variant frames before mutating primary.
    let mut extra_frames: Vec<(String, Node, HashMap<String, Node>)> = Vec::new();
    for &fid in &frame_ids[1..] {
        let fnode = scene
            .nodes
            .get(fid)
            .ok_or("Variant frame missing")?
            .clone();
        if !fnode.is_frame() {
            return Err(format!("'{}' is not a Frame", fnode.label()));
        }
        let opt = slug(fnode.label(), "variant");
        variant_options.push(opt.clone());
        let mut by_label = HashMap::new();
        for cid in scene.scope(&[fid]) {
            if cid != fid {
                let cn = scene.nodes[cid].clone();
                by_label.insert(cn.label().to_string(), cn);
            }
        }
        extra_frames.push((opt, fnode, by_label));
    }

    let (comp_id, inst_id) = create_from_frame(scene, primary, Some(name), pack)?;
    let vprop = slug(variant_prop, "variant");
    let default_opt = variant_options[0].clone();

    let def = find_component_mut(scene, &comp_id).ok_or("Component missing")?;
    def.props.insert(
        0,
        PropDef {
            name: vprop.clone(),
            kind: PropKind::Enum {
                options: variant_options,
            },
            default: PropValue::Text(default_opt),
            bind: None,
        },
    );

    for (opt, fnode, by_label) in extra_frames {
        let mut patches = BTreeMap::new();
        let root_diff = NodePatch::diff(&def.template[0].node, &fnode);
        if !root_diff.is_empty() {
            patches.insert("root".into(), root_diff);
        }
        for part in &def.template[1..] {
            if let Some(other) = by_label.get(part.node.label()) {
                let diff = NodePatch::diff(&part.node, other);
                if !diff.is_empty() {
                    patches.insert(part.part_id.clone(), diff);
                }
            }
        }
        if !patches.is_empty() {
            let mut when = BTreeMap::new();
            when.insert(vprop.clone(), PropValue::Text(opt));
            def.variants.push(VariantRule { when, patches });
        }
    }
    def.rev += 1;
    sync_instances(scene, pack)?;
    Ok((comp_id, inst_id))
}

/// Inserts a new synced component instance at `(x, y)` (optionally inside `parent` frame).
pub fn insert_instance(
    scene: &mut Scene,
    component_id: &str,
    x: f64,
    y: f64,
    parent: Option<Id>,
    props: BTreeMap<String, PropValue>,
    pack: &StylePack,
) -> Result<Id, String> {
    let def = find_component(scene, component_id)
        .ok_or_else(|| format!("Component not found: '{component_id}'"))?
        .clone();
    let mut root = def.template[0].node.clone();
    root.uid = Some(new_node_uid());
    root.x = x;
    root.y = y;
    root.parent = parent;
    root.part_id = Some("root".into());
    root.frame_title = Some(def.name.clone());
    root.instance = Some(InstanceBinding {
        component_id: def.id.clone(),
        synced_rev: 0,
        props,
        overrides: BTreeMap::new(),
        declared_break: None,
    });
    let root_id = scene.add(root);
    sync_instances(scene, pack)?;
    Ok(root_id)
}

fn resolved_props(def: &ComponentDef, inst: &InstanceBinding) -> BTreeMap<String, PropValue> {
    let mut out = BTreeMap::new();
    for p in &def.props {
        out.insert(p.name.clone(), p.default.clone());
    }
    for (k, v) in &inst.props {
        out.insert(k.clone(), v.clone());
    }
    out
}

fn apply_prop_binding(node: &mut Node, field: PropField, val: &PropValue, pack: &StylePack) -> Result<(), String> {
    match field {
        PropField::TextContent => {
            if let Some(s) = val.as_str() {
                let role = node
                    .text
                    .as_ref()
                    .map(|t| t.role.clone())
                    .unwrap_or_else(|| "body".into());
                let family = node.text.as_ref().and_then(|t| t.family.clone());
                let next = Text {
                    content: s.to_owned(),
                    role,
                    family,
                    overrides: node.text.as_ref().and_then(|t| t.overrides.clone()),
                };
                let (d, tb) = next.outline_with_box(pack)?;
                node.d = d;
                node.text_box = Some(tb);
                node.text = Some(next);
            }
        }
        PropField::Fill => {
            if let Some(s) = val.as_str() {
                node.fill = s.to_owned();
            }
        }
        PropField::Visible => {
            if let Some(b) = val.as_bool() {
                node.hidden = !b;
            }
        }
        PropField::Finish => {
            if let Some(name) = val.as_str() {
                for &f in Finish::STUDIO {
                    if f.name().eq_ignore_ascii_case(name) {
                        node.set_finish(f);
                        break;
                    }
                }
                if name.eq_ignore_ascii_case("flat") {
                    node.set_finish(Finish::Flat);
                }
            }
        }
        PropField::StrokeColor => {
            if let Some(s) = val.as_str()
                && let Some(st) = node.stroke.as_mut()
            {
                st.color = s.to_owned();
            }
        }
    }
    Ok(())
}

/// Evaluates the resolved `Node` state for one `TemplatePart` inside an instance (without overrides).
fn evaluate_part_without_overrides(
    def: &ComponentDef,
    part: &TemplatePart,
    props: &BTreeMap<String, PropValue>,
    origin_x: f64,
    origin_y: f64,
    pack: &StylePack,
) -> Result<Node, String> {
    let mut node = part.node.clone();
    node.x += origin_x;
    node.y += origin_y;
    node.part_id = Some(part.part_id.clone());
    node.slot_id = def
        .slots
        .iter()
        .find(|s| s.part_id == part.part_id)
        .map(|s| s.id.clone());

    // 2. Variant rules (single-prop before compound rules for deterministic specificity).
    let mut matching: Vec<&VariantRule> = def
        .variants
        .iter()
        .filter(|r| {
            !r.when.is_empty()
                && r.when
                    .iter()
                    .all(|(k, v)| props.get(k).is_some_and(|actual| actual == v))
        })
        .collect();
    matching.sort_by_key(|r| r.when.len());
    for rule in matching {
        if let Some(patch) = rule.patches.get(&part.part_id) {
            patch.apply(&mut node, pack)?;
        }
    }

    // 3. Direct prop bindings.
    let mut explicitly_bound_text = false;
    for pdef in &def.props {
        if let Some(bind) = &pdef.bind
            && bind.part_id == part.part_id
            && let Some(val) = props.get(&pdef.name)
        {
            if bind.field == PropField::TextContent {
                explicitly_bound_text = true;
            }
            apply_prop_binding(&mut node, bind.field, val, pack)?;
        }
    }
    // 4. Intuitive convention binding: if this part is a Text layer and `props` contains a Text
    // value matching the part's label or `part_id` (case-insensitive), bind its text automatically!
    if !explicitly_bound_text && node.text.is_some() {
        let lbl = node.label().trim().to_ascii_lowercase();
        let pid = part.part_id.trim().to_ascii_lowercase();
        if let Some((_, val)) = props.iter().find(|(k, v)| {
            v.as_str().is_some() && {
                let kl = k.trim().to_ascii_lowercase();
                kl == lbl || kl == pid
            }
        }) {
            apply_prop_binding(&mut node, PropField::TextContent, val, pack)?;
        }
    }
    Ok(node)
}

/// Pure deterministic sync pass: reconciles every component instance's materialized template parts
/// (`part_id: Some(...)`) while preserving user-inserted slot children (`part_id: None`) and
/// surviving instance-level overrides!
pub fn sync_instances(scene: &mut Scene, pack: &StylePack) -> Result<(), String> {
    if scene.components.is_empty() {
        return Ok(());
    }
    let inst_ids: Vec<Id> = scene
        .order
        .iter()
        .copied()
        .filter(|&id| scene.nodes.get(id).is_some_and(|n| n.instance.is_some()))
        .collect();
    if inst_ids.is_empty() {
        return Ok(());
    }
    // Pre-index direct children once in O(N) instead of scanning scene.order per instance frame.
    let mut children_by_parent: HashMap<Id, Vec<Id>> = HashMap::new();
    for &cid in &scene.order {
        if let Some(pid) = scene.nodes.get(cid).and_then(|n| n.parent) {
            children_by_parent.entry(pid).or_default().push(cid);
        }
    }

    let mut reflow_frames: Vec<Id> = Vec::new();
    for inst_id in inst_ids {
        let Some(inst_root) = scene.nodes.get(inst_id).cloned() else {
            continue;
        };
        let Some(mut binding) = inst_root.instance.clone() else {
            continue;
        };
        let Some(def) = find_component(scene, &binding.component_id).cloned() else {
            continue;
        };

        let origin_x = inst_root.x;
        let origin_y = inst_root.y;
        let root_parent = inst_root.parent;
        let root_uid = inst_root.uid.clone().unwrap_or_else(new_node_uid);
        let props = resolved_props(&def, &binding);

        // Map existing direct-template children belonging to THIS instance (stopping at nested instances).
        let mut existing_by_part: HashMap<String, Id> = HashMap::new();
        existing_by_part.insert("root".into(), inst_id);
        let mut stack = vec![inst_id];
        while let Some(cur) = stack.pop() {
            if let Some(kids) = children_by_parent.get(&cur) {
                for &cid in kids {
                    if cid == inst_id {
                        continue;
                    }
                    let Some(cn) = scene.nodes.get(cid) else {
                        continue;
                    };
                    if cn.instance.is_some() {
                        continue;
                    }
                    if let Some(pid) = &cn.part_id {
                        existing_by_part.insert(pid.clone(), cid);
                        if cn.is_frame() {
                            stack.push(cid);
                        }
                    }
                }
            }
        }

        let valid_part_ids: HashSet<&str> = def.template.iter().map(|p| p.part_id.as_str()).collect();
        // Remove obsolete template parts (NEVER touch slot-inserted nodes where part_id is None!).
        let mut to_remove = Vec::new();
        for (pid, &nid) in &existing_by_part {
            if pid != "root" && !valid_part_ids.contains(pid.as_str()) {
                to_remove.push(nid);
            }
        }
        for nid in to_remove {
            scene.nodes.remove(nid);
            scene.order.retain(|&x| x != nid);
        }

        let mut part_to_id: HashMap<String, Id> = HashMap::new();
        for part in &def.template {
            let mut resolved = evaluate_part_without_overrides(
                &def,
                part,
                &props,
                origin_x,
                origin_y,
                pack,
            )?;
            if let Some(ov) = binding.overrides.get(&part.part_id) {
                ov.apply(&mut resolved, pack)?;
            }

            if part.part_id == "root" {
                resolved.uid = Some(root_uid.clone());
                resolved.parent = root_parent;
                if let Some(custom_title) = inst_root.frame_title.as_deref()
                    && !custom_title.trim().is_empty()
                    && resolved.frame_title.as_deref() != Some(custom_title)
                {
                    resolved.frame_title = Some(custom_title.to_owned());
                }
                binding.synced_rev = def.rev;
                resolved.instance = Some(binding.clone());
                if resolved.flow.is_some() {
                    reflow_frames.push(inst_id);
                }
                scene.nodes[inst_id] = resolved;
                part_to_id.insert("root".into(), inst_id);
            } else {
                let parent_id = part
                    .parent_part_id
                    .as_deref()
                    .and_then(|pp| part_to_id.get(pp).copied())
                    .unwrap_or(inst_id);
                resolved.parent = Some(parent_id);
                let nid = if let Some(&existing_id) = existing_by_part.get(&part.part_id)
                    && scene.nodes.contains_key(existing_id)
                {
                    let old_uid = scene.nodes[existing_id].uid.clone().unwrap_or_else(new_node_uid);
                    resolved.uid = Some(old_uid);
                    scene.nodes[existing_id] = resolved;
                    existing_id
                } else {
                    resolved.uid = Some(new_node_uid());
                    scene.add(resolved)
                };
                if scene.nodes[nid].is_frame() && scene.nodes[nid].flow.is_some() {
                    reflow_frames.push(nid);
                }
                part_to_id.insert(part.part_id.clone(), nid);
            }
        }
    }

    reflow_frames.sort_unstable();
    reflow_frames.dedup();
    for fid in reflow_frames {
        if scene
            .nodes
            .get(fid)
            .is_some_and(|n| n.is_frame() && n.flow.is_some())
        {
            let _ = arrangement::reflow(scene, fid);
        }
    }
    Ok(())
}

/// Captures any direct edit made to a materialized template part inside an instance as a sparse
/// override on its owning `InstanceBinding`, so the edit survives future master syncs!
pub fn capture_part_overrides(scene: &mut Scene, edited_ids: &[Id], pack: &StylePack) {
    for &nid in edited_ids {
        let Some(part_id) = scene.nodes.get(nid).and_then(|n| n.part_id.clone()) else {
            continue;
        };
        let Some(inst_id) = owning_instance(scene, nid) else {
            continue;
        };
        let Some(inst_root) = scene.nodes.get(inst_id).cloned() else {
            continue;
        };
        let Some(binding) = inst_root.instance.clone() else {
            continue;
        };
        let Some(def) = find_component(scene, &binding.component_id).cloned() else {
            continue;
        };
        let Some(part) = def.template.iter().find(|p| p.part_id == part_id) else {
            continue;
        };
        let props = resolved_props(&def, &binding);
        let Ok(base) = evaluate_part_without_overrides(
            &def,
            part,
            &props,
            inst_root.x,
            inst_root.y,
            pack,
        ) else {
            continue;
        };
        let diff = NodePatch::diff(&base, &scene.nodes[nid]);
        if let Some(inst_mut) = scene.nodes[inst_id].instance.as_mut() {
            if diff.is_empty() {
                inst_mut.overrides.remove(&part_id);
            } else {
                inst_mut.overrides.insert(part_id, diff);
            }
        }
    }
}

pub fn set_instance_props(
    scene: &mut Scene,
    instance_id: Id,
    updates: BTreeMap<String, PropValue>,
    declared_break: Option<Option<String>>,
    pack: &StylePack,
) -> Result<(), String> {
    let inst_id = owning_instance(scene, instance_id)
        .ok_or("Select a component instance first")?;
    let binding = scene.nodes[inst_id]
        .instance
        .as_mut()
        .ok_or("Target is not a component instance")?;
    for (k, v) in updates {
        binding.props.insert(k, v);
    }
    if let Some(brk) = declared_break {
        binding.declared_break = brk;
    }
    sync_instances(scene, pack)
}

pub fn reset_instance(scene: &mut Scene, instance_id: Id, pack: &StylePack) -> Result<(), String> {
    let inst_id = owning_instance(scene, instance_id)
        .ok_or("Select a component instance first")?;
    let binding = scene.nodes[inst_id]
        .instance
        .as_mut()
        .ok_or("Target is not a component instance")?;
    binding.overrides.clear();
    binding.declared_break = None;
    sync_instances(scene, pack)
}

/// Removes user-inserted children (`part_id: None`) from inside a slot frame.
pub fn reset_slot(scene: &mut Scene, slot_frame_id: Id, pack: &StylePack) -> Result<usize, String> {
    let n = scene.nodes.get(slot_frame_id).ok_or("Slot frame not found")?;
    if n.slot_id.is_none() {
        return Err("Selected frame is not a component slot".into());
    }
    let children: Vec<Id> = scene
        .scope(&[slot_frame_id])
        .into_iter()
        .filter(|&id| id != slot_frame_id && scene.nodes[id].part_id.is_none())
        .collect();
    let count = children.len();
    for id in children {
        scene.nodes.remove(id);
        scene.order.retain(|&x| x != id);
    }
    scene.detach_orphans();
    sync_instances(scene, pack)?;
    Ok(count)
}

/// Applies `patch` to one part of the main component. A property bound to a field the patch sets
/// takes the new value as its default: the default is written over the part on every sync, so
/// leaving it alone would silently undo the edit.
pub fn patch_part(
    def: &mut ComponentDef,
    part_id: &str,
    patch: &NodePatch,
    pack: &StylePack,
) -> Result<(), String> {
    let Some(part) = def.template.iter_mut().find(|p| p.part_id == part_id) else {
        let known: Vec<&str> = def.template.iter().map(|p| p.part_id.as_str()).collect();
        return Err(format!(
            "Component '{}' has no part '{part_id}'. Its parts: {}",
            def.name,
            known.join(", ")
        ));
    };
    patch.apply(&mut part.node, pack)?;
    let is_text = part.node.text.is_some();
    let label = part.node.label().trim().to_ascii_lowercase();
    let pid = part_id.trim().to_ascii_lowercase();
    let text_is_bound = def.props.iter().any(|p| {
        p.bind
            .as_ref()
            .is_some_and(|b| b.part_id == part_id && b.field == PropField::TextContent)
    });
    for p in &mut def.props {
        let field = match &p.bind {
            Some(b) if b.part_id == part_id => b.field,
            // Same name match `evaluate_part_without_overrides` uses for text with no binding.
            _ if is_text && !text_is_bound && p.default.as_str().is_some() => {
                let name = p.name.trim().to_ascii_lowercase();
                if name != label && name != pid {
                    continue;
                }
                PropField::TextContent
            }
            _ => continue,
        };
        let next = match field {
            PropField::TextContent => patch.text_content.clone().map(PropValue::Text),
            PropField::Fill => patch.fill.clone().map(PropValue::Text),
            PropField::Visible => patch.hidden.map(|h| PropValue::Bool(!h)),
            PropField::Finish => patch.finish.map(|f| PropValue::Text(f.name().to_owned())),
            PropField::StrokeColor => patch
                .stroke
                .as_ref()
                .and_then(|s| s.as_ref())
                .map(|s| PropValue::Text(s.color.clone())),
        };
        if let Some(next) = next {
            p.default = next;
        }
    }
    Ok(())
}

/// Native 1-click "Push overrides to master" (beating Paper's beta!): merges sparse overrides
/// from `instance_id` into `ComponentDef.template`, increments `rev`, clears pushed overrides,
/// and syncs every instance on the canvas.
pub fn push_overrides_to_master(
    scene: &mut Scene,
    instance_id: Id,
    pack: &StylePack,
) -> Result<usize, String> {
    let inst_id = owning_instance(scene, instance_id)
        .ok_or("Select a component instance first")?;
    let binding = scene.nodes[inst_id]
        .instance
        .clone()
        .ok_or("Target is not a component instance")?;
    if binding.overrides.is_empty() {
        return Ok(0);
    }
    let pushed = binding.overrides.len();
    let def = find_component_mut(scene, &binding.component_id)
        .ok_or("Owning component definition missing")?;
    for (part_id, patch) in &binding.overrides {
        if def.template.iter().any(|p| &p.part_id == part_id) {
            patch_part(def, part_id, patch, pack)?;
        }
    }
    def.rev += 1;
    if let Some(inst_mut) = scene.nodes[inst_id].instance.as_mut() {
        inst_mut.overrides.clear();
    }
    sync_instances(scene, pack)?;
    Ok(pushed)
}

/// Detaches an instance into a plain independent frame + editable layers, leaving a
/// lightweight `detached_from` breadcrumb so it can later be reattached as a new state or
/// replace the master component cleanly.
pub fn detach_instance(scene: &mut Scene, instance_id: Id) -> Result<(), String> {
    let inst_id = owning_instance(scene, instance_id)
        .ok_or("Select a component instance first")?;
    let mut part_uid_map = BTreeMap::new();
    let mut stack = vec![inst_id];
    let mut subtree = Vec::new();
    while let Some(cur) = stack.pop() {
        subtree.push(cur);
        if let Some(n) = scene.nodes.get_mut(cur)
            && let Some(pid) = n.part_id.clone()
        {
            let uid = n.ensure_uid().to_owned();
            part_uid_map.insert(uid, pid);
        }
        let children: Vec<Id> = scene
            .order
            .iter()
            .copied()
            .filter(|&cid| {
                cid != inst_id
                    && scene
                        .nodes
                        .get(cid)
                        .is_some_and(|cn| cn.parent == Some(cur) && cn.instance.is_none())
            })
            .collect();
        stack.extend(children);
    }
    let breadcrumb = scene.nodes[inst_id].instance.as_ref().map(|b| {
        let cname = find_component(scene, &b.component_id)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| b.component_id.clone());
        DetachedFrom {
            component_id: b.component_id.clone(),
            component_name: cname,
            variant_props: b.props.clone(),
            part_uid_map,
        }
    });
    for cur in subtree {
        if let Some(n) = scene.nodes.get_mut(cur) {
            if cur == inst_id {
                n.instance = None;
                n.detached_from = breadcrumb.clone();
            }
            n.part_id = None;
            n.slot_id = None;
        }
    }
    Ok(())
}

/// Adds standard interactive component states (`default | hover | pressed | focus | disabled`)
/// to a component if no `state` enum prop exists yet.
pub fn ensure_interactive_states(scene: &mut Scene, component_id: &str) -> Result<bool, String> {
    let def = find_component_mut(scene, component_id)
        .ok_or("Component definition not found")?;
    if def.props.iter().any(|p| p.name == "state") {
        return Ok(false);
    }
    def.props.push(PropDef {
        name: "state".into(),
        kind: PropKind::Enum {
            options: vec![
                "default".into(),
                "hover".into(),
                "pressed".into(),
                "focus".into(),
                "disabled".into(),
            ],
        },
        default: PropValue::Text("default".into()),
        bind: None,
    });
    def.rev += 1;
    Ok(true)
}

/// Captures an instance's current overrides as a named `state` VariantRule on its `ComponentDef`,
/// clears the local overrides, increments `rev`, and syncs every instance.
pub fn save_overrides_as_state(
    scene: &mut Scene,
    instance_id: Id,
    state_name: &str,
    pack: &StylePack,
) -> Result<usize, String> {
    let inst_id = owning_instance(scene, instance_id)
        .ok_or("Select a component instance first")?;
    let binding = scene.nodes[inst_id]
        .instance
        .clone()
        .ok_or("Target is not a component instance")?;
    let state_slug = state_name.trim().to_ascii_lowercase();
    if state_slug.is_empty() {
        return Err("State name cannot be empty".into());
    }
    let _ = ensure_interactive_states(scene, &binding.component_id)?;
    let patches = binding.overrides.clone();
    let count = patches.len();
    let def = find_component_mut(scene, &binding.component_id)
        .ok_or("Owning component definition missing")?;
    if let Some(prop) = def.props.iter_mut().find(|p| p.name == "state")
        && let PropKind::Enum { options } = &mut prop.kind
        && !options.iter().any(|o| o == &state_slug)
    {
        options.push(state_slug.clone());
    }
    let mut when = BTreeMap::new();
    when.insert("state".into(), PropValue::Text(state_slug.clone()));
    if let Some(existing) = def.variants.iter_mut().find(|v| v.when == when) {
        for (pid, patch) in patches {
            existing.patches.insert(pid, patch);
        }
    } else {
        def.variants.push(VariantRule { when, patches });
    }
    def.rev += 1;
    if let Some(inst_mut) = scene.nodes[inst_id].instance.as_mut() {
        inst_mut.props.insert("state".into(), PropValue::Text(state_slug));
        inst_mut.overrides.clear();
    }
    sync_instances(scene, pack)?;
    Ok(count)
}

/// Reattaches a detached frame back to its originating `ComponentDef` (as a new state variant,
/// replacing the Master template, or clearing the breadcrumb to keep it detached), preserving
/// and diffing ALL matched child parts without duplicating them.
pub fn reattach_detached_frame(
    scene: &mut Scene,
    frame_id: Id,
    mode: ReattachMode,
    pack: &StylePack,
) -> Result<String, String> {
    let crumb = scene
        .nodes
        .get(frame_id)
        .and_then(|n| n.detached_from.clone())
        .ok_or("Frame was not detached from a component")?;
    match mode {
        ReattachMode::KeepDetached => {
            scene.nodes[frame_id].detached_from = None;
            Ok("Kept frame detached".into())
        }
        ReattachMode::ReplaceMaster => {
            let scope_ids = scene.scope(&[frame_id]);
            let mut matched: Vec<(Id, String, Node)> = Vec::new();
            for &nid in &scope_ids {
                let node = scene.nodes[nid].clone();
                let pid = if nid == frame_id {
                    Some("root".to_owned())
                } else {
                    node.uid
                        .as_deref()
                        .and_then(|u| crumb.part_uid_map.get(u).cloned())
                };
                if let Some(pid) = pid {
                    matched.push((nid, pid, node));
                }
            }
            let def = find_component_mut(scene, &crumb.component_id)
                .ok_or("Originating component no longer exists")?;
            for (_, pid, edited) in &matched {
                if let Some(part) = def.template.iter_mut().find(|p| &p.part_id == pid) {
                    let patch = NodePatch::diff(&part.node, edited);
                    if !patch.is_empty() {
                        patch.apply(&mut part.node, pack)?;
                    }
                }
            }
            def.rev += 1;
            let rev = def.rev;
            let name = def.name.clone();
            for (nid, pid, _) in matched {
                if let Some(n) = scene.nodes.get_mut(nid) {
                    n.part_id = Some(pid);
                }
            }
            scene.nodes[frame_id].detached_from = None;
            scene.nodes[frame_id].instance = Some(InstanceBinding {
                component_id: crumb.component_id,
                synced_rev: rev,
                props: crumb.variant_props,
                overrides: BTreeMap::new(),
                declared_break: None,
            });
            sync_instances(scene, pack)?;
            Ok(format!("Updated master ❖ {name} (rev {rev})"))
        }
        ReattachMode::AddAsState(state_name) => {
            let state_slug = state_name.trim().to_ascii_lowercase();
            if state_slug.is_empty() {
                return Err("State name cannot be empty".into());
            }
            let scope_ids = scene.scope(&[frame_id]);
            let mut matched: Vec<(Id, String, Node)> = Vec::new();
            for &nid in &scope_ids {
                let node = scene.nodes[nid].clone();
                let pid = if nid == frame_id {
                    Some("root".to_owned())
                } else {
                    node.uid
                        .as_deref()
                        .and_then(|u| crumb.part_uid_map.get(u).cloned())
                };
                if let Some(pid) = pid {
                    matched.push((nid, pid, node));
                }
            }
            let _ = ensure_interactive_states(scene, &crumb.component_id)?;
            let def = find_component_mut(scene, &crumb.component_id)
                .ok_or("Originating component no longer exists")?;
            if let Some(prop) = def.props.iter_mut().find(|p| p.name == "state")
                && let PropKind::Enum { options } = &mut prop.kind
                && !options.iter().any(|o| o == &state_slug)
            {
                options.push(state_slug.clone());
            }
            let mut patches = BTreeMap::new();
            for (_, pid, edited) in &matched {
                if let Some(part) = def.template.iter().find(|p| &p.part_id == pid) {
                    let diff = NodePatch::diff(&part.node, edited);
                    if !diff.is_empty() {
                        patches.insert(pid.clone(), diff);
                    }
                }
            }
            let mut when = BTreeMap::new();
            when.insert("state".into(), PropValue::Text(state_slug.clone()));
            if let Some(existing) = def.variants.iter_mut().find(|v| v.when == when) {
                existing.patches.extend(patches);
            } else {
                def.variants.push(VariantRule { when, patches });
            }
            def.rev += 1;
            let rev = def.rev;
            let name = def.name.clone();
            for (nid, pid, _) in matched {
                if let Some(n) = scene.nodes.get_mut(nid) {
                    n.part_id = Some(pid);
                }
            }
            let mut props = crumb.variant_props;
            props.insert("state".into(), PropValue::Text(state_slug.clone()));
            scene.nodes[frame_id].detached_from = None;
            scene.nodes[frame_id].instance = Some(InstanceBinding {
                component_id: crumb.component_id,
                synced_rev: rev,
                props,
                overrides: BTreeMap::new(),
                declared_break: None,
            });
            sync_instances(scene, pack)?;
            Ok(format!("Reattached as '{state_slug}' state on ❖ {name}"))
        }
    }
}

/// Marks or unmarks a child Frame inside a component instance as an open named content Slot.
pub fn toggle_slot(scene: &mut Scene, frame_id: Id, pack: &StylePack) -> Result<bool, String> {
    let node = scene.nodes.get(frame_id).ok_or("Frame not found")?;
    if !node.is_frame() {
        return Err("Only frames can be marked as slots".into());
    }
    let part_id = node
        .part_id
        .clone()
        .ok_or("Select a frame inside a component")?;
    if part_id == "root" {
        return Err("Choose a child frame inside the component as a slot".into());
    }
    let inst_id = owning_instance(scene, frame_id).ok_or("Frame is not inside a component")?;
    let cid = scene.nodes[inst_id]
        .instance
        .as_ref()
        .unwrap()
        .component_id
        .clone();
    let label = node.label().to_string();
    let def = find_component_mut(scene, &cid).ok_or("Component definition missing")?;
    let is_now_slot = if let Some(pos) = def.slots.iter().position(|s| s.part_id == part_id) {
        def.slots.remove(pos);
        false
    } else {
        let mut used: HashSet<String> = def.slots.iter().map(|s| s.id.clone()).collect();
        let sid = unique_id(&slug(&label, "slot"), &mut used);
        def.slots.push(SlotDef {
            id: sid,
            part_id,
            label,
        });
        true
    };
    def.rev += 1;
    sync_instances(scene, pack)?;
    Ok(is_now_slot)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixCell {
    pub component_id: String,
    pub component_name: String,
    pub mode: String,
    pub props: BTreeMap<String, PropValue>,
    pub ok: bool,
    pub error_count: usize,
    pub warning_count: usize,
    pub findings: Vec<lint::Finding>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MatrixReport {
    pub ok: bool,
    pub combinations_checked: usize,
    pub failed_combinations: usize,
    pub elapsed_us: u64,
    pub cells: Vec<MatrixCell>,
}

/// `<1 ms` variant × StylePack mode matrix linter: simulates every discrete enum/bool variant
/// across every `atomicModes` theme and lints contrast, overflow, clearance, and safe area!
pub fn lint_component_matrix(scene: &Scene, pack: &StylePack, opts: &LintOptions) -> MatrixReport {
    let start = Instant::now();
    let modes = pack_modes(pack);
    let mode_list: Vec<String> = if modes.is_empty() {
        vec![active_mode(pack)]
    } else {
        modes
    };

    let mut cells = Vec::new();
    let mut failed = 0usize;

    for def in &scene.components {
        // Build discrete combinations of Enum & Bool props (bounded to 32 combos per component).
        let mut combos: Vec<BTreeMap<String, PropValue>> = vec![BTreeMap::new()];
        for p in &def.props {
            let values: Vec<PropValue> = match &p.kind {
                PropKind::Enum { options } if !options.is_empty() => {
                    options.iter().cloned().map(PropValue::Text).collect()
                }
                PropKind::Bool => vec![PropValue::Bool(false), PropValue::Bool(true)],
                _ => continue,
            };
            let mut next = Vec::new();
            for existing in &combos {
                for v in &values {
                    if next.len() >= 32 {
                        break;
                    }
                    let mut m = existing.clone();
                    m.insert(p.name.clone(), v.clone());
                    next.push(m);
                }
            }
            if !next.is_empty() {
                combos = next;
            }
        }

        for mode_name in &mode_list {
            let mode_pack = switch_mode(pack, mode_name).unwrap_or_else(|_| pack.clone());
            for props in &combos {
                let mut sim = Scene::default();
                sim.components.push(def.clone());
                if insert_instance(&mut sim, &def.id, 0.0, 0.0, None, props.clone(), &mode_pack)
                    .is_ok()
                {
                    let report: Report = lint::check_with_options(&sim, &mode_pack, opts);
                    if !report.ok {
                        failed += 1;
                    }
                    cells.push(MatrixCell {
                        component_id: def.id.clone(),
                        component_name: def.name.clone(),
                        mode: mode_name.clone(),
                        props: props.clone(),
                        ok: report.ok,
                        error_count: report.error_count,
                        warning_count: report.warning_count,
                        findings: report.findings,
                    });
                }
            }
        }
    }

    MatrixReport {
        ok: failed == 0,
        combinations_checked: cells.len(),
        failed_combinations: failed,
        elapsed_us: start.elapsed().as_micros() as u64,
        cells,
    }
}

fn pascal_case(raw: &str) -> String {
    let mut out = String::new();
    for part in raw.split(|c: char| !c.is_ascii_alphanumeric()) {
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            out.push(first.to_ascii_uppercase());
            out.extend(chars);
        }
    }
    if out.is_empty() {
        "AtomicComponent".into()
    } else {
        out
    }
}

fn sanitize_ts_ident(raw: &str, fallback: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(64));
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            out.push(ch);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    let mut ident = if trimmed.is_empty() {
        fallback.to_owned()
    } else if trimmed.as_bytes()[0].is_ascii_digit() {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    };
    const RESERVED: &[&str] = &[
        "async", "await", "break", "case", "catch", "class", "const", "continue", "debugger",
        "default", "delete", "do", "else", "enum", "export", "extends", "false", "finally", "for",
        "function", "if", "implements", "import", "in", "instanceof", "interface", "let", "new",
        "null", "of", "package", "private", "protected", "public", "return", "static", "super",
        "switch", "this", "throw", "true", "try", "type", "typeof", "undefined", "var", "void",
        "while", "with", "yield",
    ];
    if RESERVED.contains(&ident.as_str()) {
        ident.push('_');
    }
    ident
}

fn sanitize_css_hex(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("transparent") {
        return "transparent".to_owned();
    }
    let bytes = trimmed.as_bytes();
    if matches!(bytes.len(), 4 | 7 | 9)
        && bytes[0] == b'#'
        && bytes[1..].iter().all(u8::is_ascii_hexdigit)
    {
        trimmed.to_owned()
    } else {
        fallback.to_owned()
    }
}

fn escape_jsx_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '{' => out.push_str("&#123;"),
            '}' => out.push_str("&#125;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            _ => out.push(ch),
        }
    }
    out
}

fn sanitize_single_line_comment(raw: &str) -> String {
    raw.chars()
        // JavaScript also ends a line at U+2028 and U+2029.
        .map(|c| if matches!(c, '\r' | '\n' | '\0' | '\u{2028}' | '\u{2029}') { ' ' } else { c })
        .collect()
}

fn ts_string_literal(raw: &str) -> String {
    serde_json::to_string(raw).unwrap_or_else(|_| "\"\"".to_owned())
}

fn token_css_var(token: &str, pack: &StylePack) -> String {
    let raw_hex = pack.palette.get(token).unwrap_or(token);
    let hex = sanitize_css_hex(raw_hex, "#000000");
    let role = kit_role(token);
    if role.is_empty() {
        ts_string_literal(&hex)
    } else {
        ts_string_literal(&format!("var(--kit-{role}, {hex})"))
    }
}

// Apply less specific rules first, matching evaluate_part_without_overrides.
// Only declared props can become TS identifiers. All values are serialized literals.
fn tsx_variant(
    def: &ComponentDef,
    part_id: &str,
    fallback: String,
    value: impl Fn(&NodePatch) -> Option<String>,
) -> String {
    let mut cases = Vec::new();
    for rule in &def.variants {
        let Some(result) = rule.patches.get(part_id).and_then(&value) else { continue };
        let mut tests = Vec::new();
        for (name, expected) in &rule.when {
            if !def.props.iter().any(|p| p.name == *name) { break; }
            let literal = match expected {
                PropValue::Bool(b) => b.to_string(),
                PropValue::Text(s) => ts_string_literal(s),
            };
            tests.push(format!("{} === {literal}", sanitize_ts_ident(name, "prop")));
        }
        if !tests.is_empty() && tests.len() == rule.when.len() {
            cases.push((tests.len(), format!("{} ? {result} : ", tests.join(" && "))));
        }
    }
    cases.sort_by_key(|(n, _)| *n);
    let mut expr = String::new();
    for (_, case) in cases.into_iter().rev() { expr.push_str(&case); }
    expr.push_str(&fallback);
    expr
}

/// Generates a typed React TSX component with CSS token variables, named slots,
/// and `codeLink` provenance metadata.
pub fn export_tsx(def: &ComponentDef, pack: &StylePack) -> String {
    let raw_comp_name = def
        .code_link
        .as_ref()
        .map(|l| l.export_name.clone())
        .unwrap_or_else(|| pascal_case(&def.name));
    let comp_name = sanitize_ts_ident(&raw_comp_name, "AtomicComponent");
    let safe_def_id = sanitize_ts_ident(&def.id, "component");
    let mut out = String::new();
    if let Some(link) = &def.code_link {
        let pkg = sanitize_single_line_comment(link.package.as_deref().unwrap_or("local"));
        let file = sanitize_single_line_comment(&link.file);
        let export_name = sanitize_single_line_comment(&link.export_name);
        out.push_str(&format!("// atomic codeLink: {pkg} :: {file}#{export_name}\n"));
    }
    if let Some(fc) = def.frame_class {
        out.push_str(&format!(
            "// atomic frameClass: {}\n",
            match fc {
                FrameClass::Message => "message",
                FrameClass::Reading => "reading",
            }
        ));
    }
    if !def.slots.is_empty() {
        out.push_str("import type { ReactNode } from \"react\";\n");
    }
    out.push_str("import \"./tokens.css\";\n\n");
    out.push_str(&format!("export interface {comp_name}Props {{\n"));
    for p in &def.props {
        let prop_ident = sanitize_ts_ident(&p.name, "prop");
        let ts_type = match &p.kind {
            PropKind::Text | PropKind::Color | PropKind::Finish => "string".into(),
            PropKind::Bool => "boolean".into(),
            PropKind::Enum { options } => options
                .iter()
                .map(|o| ts_string_literal(o))
                .collect::<Vec<_>>()
                .join(" | "),
        };
        out.push_str(&format!("  {prop_ident}?: {ts_type};\n"));
    }
    for slot in &def.slots {
        let slot_ident = sanitize_ts_ident(&slot.id, "slot");
        out.push_str(&format!("  {slot_ident}?: ReactNode;\n"));
    }
    out.push_str("}\n\n");

    let mut params = Vec::new();
    for p in &def.props {
        let prop_ident = sanitize_ts_ident(&p.name, "prop");
        let def_lit = match &p.default {
            PropValue::Bool(b) => if *b { "true" } else { "false" }.into(),
            PropValue::Text(s) => ts_string_literal(s),
        };
        // A caller-supplied label wins. Otherwise allow the variant text to
        // precede the base default, even when the prop was auto-generated.
        let variant_text = p.bind.as_ref().is_some_and(|b| {
            b.field == PropField::TextContent && def.variants.iter().any(|rule|
                rule.patches.get(&b.part_id).is_some_and(|patch| patch.text_content.is_some()))
        });
        params.push(if variant_text { prop_ident } else { format!("{prop_ident} = {def_lit}") });
    }
    for slot in &def.slots {
        params.push(sanitize_ts_ident(&slot.id, "slot"));
    }
    out.push_str(&format!(
        "export function {comp_name}({{ {} }}: {comp_name}Props) {{\n",
        params.join(", ")
    ));
    let root = &def.template[0].node;
    let root_id = &def.template[0].part_id;
    let fill = |patch: &NodePatch| patch.fill.as_ref().map(|v| token_css_var(v, pack));
    let bg = tsx_variant(def, root_id, token_css_var(&root.fill, pack), fill);
    let radius = tsx_variant(def, root_id, root.corner_radius.unwrap_or(0.0).to_string(),
        |patch| patch.corner_radius.map(|v| v.unwrap_or(0.0).to_string()));
    let (display, dir, gap, pad) = if let Some(f) = root.flow {
        (
            "flex",
            match f.axis {
                crate::arrangement::Axis::Horizontal => "row",
                crate::arrangement::Axis::Vertical => "column",
            },
            f.gap,
            f.padding,
        )
    } else {
        ("block", "column", 0.0, 0.0)
    };
    let state_attr = if def.props.iter().any(|p| p.name == "state") {
        "      data-state={state}\n"
    } else {
        ""
    };
    let has_motion = !def.transitions.is_empty();
    let (spring_css, spring_ms) = bake_css_spring_linear(
        crate::pack::num(&pack.motion.spring_stiffness),
        crate::pack::num(&pack.motion.spring_damping),
    );
    if has_motion {
        out.push_str(&format!(
            "const ATOMIC_SPRING = \"{spring_ms}ms {spring_css}\";\n\
             const ATOMIC_MOTION_CSS = `[data-atomic-component=\"{safe_def_id}\"] {{ transition: transform ${{ATOMIC_SPRING}}, background-color ${{ATOMIC_SPRING}}, opacity ${{ATOMIC_SPRING}}, box-shadow ${{ATOMIC_SPRING}}; }} @media (prefers-reduced-motion: reduce) {{ [data-atomic-component=\"{safe_def_id}\"] {{ transition: none !important; animation: none !important; }} }}`;\n\n"
        ));
    }
    out.push_str(&format!(
        "  return (\n{}    <div\n      data-atomic-component=\"{safe_def_id}\"\n{state_attr}      style={{{{\n        display: \"{display}\",\n        flexDirection: \"{dir}\",\n        gap: {gap},\n        padding: {pad},\n        borderRadius: {radius},\n        background: {bg},\n      }}}}\n    >\n",
        if has_motion {
            "    <>\n      <style>{ATOMIC_MOTION_CSS}</style>\n"
        } else {
            ""
        },
    ));
    for part in &def.template[1..] {
        if let Some(slot) = def.slots.iter().find(|s| s.part_id == part.part_id) {
            let slot_ident = sanitize_ts_ident(&slot.id, "slot");
            out.push_str(&format!(
                "      <div data-slot=\"{}\">{{{slot_ident}}}</div>\n",
                crate::encoding::escape_html(&slot.id),
            ));
        } else if let Some(t) = &part.node.text {
            let color = tsx_variant(def, &part.part_id, token_css_var(&part.node.fill, pack), fill);
            let text = |patch: &NodePatch| patch.text_content.as_ref().map(|v| ts_string_literal(v));
            if let Some(pdef) = def.props.iter().find(|p| {
                p.bind
                    .as_ref()
                    .is_some_and(|b| b.part_id == part.part_id && b.field == PropField::TextContent)
            }) {
                let prop_ident = sanitize_ts_ident(&pdef.name, "prop");
                let default = ts_string_literal(pdef.default.as_str().unwrap_or(&t.content));
                let value = tsx_variant(def, &part.part_id, default.clone(), text);
                let prop_ident = if value == default { prop_ident } else { format!("{prop_ident} ?? ({value})") };
                out.push_str(&format!(
                    "      <span style={{{{ color: {color} }}}}>{{{prop_ident}}}</span>\n",
                ));
            } else {
                out.push_str(&format!(
                    "      <span style={{{{ color: {color} }}}}>{}</span>\n",
                    {
                        let default = ts_string_literal(&t.content);
                        let value = tsx_variant(def, &part.part_id, default.clone(), text);
                        if value == default { escape_jsx_text(&t.content) } else { format!("{{{value}}}") }
                    }
                ));
            }
        }
    }
    if has_motion {
        out.push_str("    </div>\n    </>\n  );\n}\n");
    } else {
        out.push_str("    </div>\n  );\n}\n");
    }
    out
}

/// Lays out every option of the primary enum/state prop of `comp_id` side-by-side inside a titled
/// Canvas Section so the user can see, compare, and flip variants spatially on the canvas.
pub(crate) fn spread_variants_on_canvas(
    scene: &mut Scene,
    comp_id: &str,
    pack: &StylePack,
) -> Result<Id, String> {
    let def = find_component(scene, comp_id)
        .ok_or_else(|| format!("Component '{comp_id}' not found"))?
        .clone();
    let prop = def
        .props
        .iter()
        .find(|p| matches!(p.kind, PropKind::Enum { .. }) && p.name == "state")
        .or_else(|| {
            def.props
                .iter()
                .find(|p| matches!(p.kind, PropKind::Enum { .. }))
        })
        .ok_or_else(|| format!("Component '{}' has no enum/state variants to spread", def.name))?;
    let PropKind::Enum { options } = &prop.kind else {
        unreachable!()
    };
    if options.is_empty() {
        return Err("No variant options defined".into());
    }
    let root_bounds = def
        .template
        .first()
        .map(|p| p.node.bounds())
        .unwrap_or_else(|| kurbo::Rect::new(0., 0., 200., 64.));
    let item_w = root_bounds.width().max(64.);
    let item_h = root_bounds.height().max(40.);
    let pad = 40.0;
    let gap = 32.0;
    let total_w = pad * 2.0 + options.len() as f64 * item_w + options.len().saturating_sub(1) as f64 * gap;
    let total_h = pad * 2.0 + item_h;

    let canvas_b = scene.export_bounds();
    let sx = canvas_b.x0;
    let sy = canvas_b.y1 + 120.0;

    let mut sec = Node::new("Frame", sx, sy);
    sec.frame_title = Some(format!("{} · Variants", def.name));
    sec.section = true;
    sec.fill = "surface".into();
    sec.d = format!("M0 0H{total_w}V{total_h}H0Z");
    sec.corner_radius = Some(18.0);
    let sec_id = scene.add(sec);

    for (ix, opt) in options.iter().enumerate() {
        let ix_x = sx + pad + ix as f64 * (item_w + gap);
        let ix_y = sy + pad;
        let mut props = BTreeMap::new();
        props.insert(prop.name.clone(), PropValue::Text(opt.clone()));
        let inst_id = insert_instance(scene, comp_id, ix_x, ix_y, Some(sec_id), props, pack)?;
        if let Some(node) = scene.nodes.get_mut(inst_id) {
            node.frame_title = Some(format!("{} / {opt}", def.name));
        }
    }
    Ok(sec_id)
}

/// Wraps one or more top-level frames in a titled Canvas Section container (`Node.section = true`).
pub(crate) fn wrap_frames_in_section(
    scene: &mut Scene,
    frame_ids: &[Id],
    title: &str,
) -> Result<Id, String> {
    let targets: Vec<Id> = frame_ids
        .iter()
        .copied()
        .filter(|id| scene.nodes.get(*id).is_some_and(|n| n.is_frame() && !n.is_section()))
        .collect();
    if targets.is_empty() {
        return Err("Select one or more frames to group into a section".into());
    }
    let mut union: Option<kurbo::Rect> = None;
    for &fid in &targets {
        let b = scene.nodes[fid].bounds();
        union = Some(match union {
            Some(u) => u.union(b),
            None => b,
        });
    }
    let u = union.unwrap();
    let pad = 48.0;
    let sx = u.x0 - pad;
    let sy = u.y0 - pad;
    let sw = u.width() + pad * 2.0;
    let sh = u.height() + pad * 2.0;

    let mut sec = Node::new("Frame", sx, sy);
    sec.frame_title = Some(if title.trim().is_empty() {
        "Section".into()
    } else {
        title.trim().to_owned()
    });
    sec.section = true;
    sec.fill = "surface".into();
    sec.d = format!("M0 0H{sw}V{sh}H0Z");
    sec.corner_radius = Some(20.0);
    let sec_id = scene.add(sec);

    // Move section behind the earliest wrapped frame in paint order so wrapped frames render on top.
    if let Some(first_pos) = scene.order.iter().position(|id| targets.contains(id))
        && let Some(sec_pos) = scene.order.iter().position(|&id| id == sec_id)
        && sec_pos > first_pos
    {
        scene.order.remove(sec_pos);
        scene.order.insert(first_pos, sec_id);
    }
    for fid in targets {
        if let Some(node) = scene.nodes.get_mut(fid) {
            node.parent = Some(sec_id);
        }
    }
    Ok(sec_id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::editorial_warm;

    #[test]
    fn wave5_components_props_slots_overrides_push_detach_and_matrix_lint() {
        let pack = editorial_warm();
        let mut scene = Scene::default();

        // Build two state frames: Primary and Ghost button.
        let mut f1 = Node::new("Frame", 0.0, 0.0);
        f1.frame_title = Some("Primary".into());
        f1.d = "M0 0H220V56H0Z".into();
        f1.fill = "accent".into();
        f1.set_corner_radius(12.0);
        f1.flow = Some(Flow {
            axis: crate::arrangement::Axis::Horizontal,
            gap: 10.0,
            padding: 16.0,
            align: crate::arrangement::Cross::Center,
            hug: false,
            justify: crate::arrangement::Justify::Center,
            wrap: false,
            padding_sides: None,
        });
        let f1_id = scene.add(f1);

        let mut lbl1 = Node::new("Text", 16.0, 16.0);
        lbl1.name = "Label".into();
        lbl1.parent = Some(f1_id);
        lbl1.fill = "on_accent".into();
        let t1 = Text { content: "Ship it".into(), role: "body".into(), family: None, overrides: None };
        lbl1.d = t1.outline(&pack).unwrap();
        lbl1.text = Some(t1);
        scene.add(lbl1);

        let mut slot_f = Node::new("Frame", 150.0, 12.0);
        slot_f.frame_title = Some("Icon Slot".into());
        slot_f.d = "M0 0H28V28H0Z".into();
        slot_f.fill = "accent".into();
        slot_f.parent = Some(f1_id);
        let slot_id = scene.add(slot_f);

        // Second variant frame: Ghost
        let mut f2 = Node::new("Frame", 300.0, 0.0);
        f2.frame_title = Some("Ghost".into());
        f2.d = "M0 0H220V56H0Z".into();
        f2.fill = "surface".into();
        f2.set_corner_radius(12.0);
        let f2_id = scene.add(f2);

        let mut lbl2 = Node::new("Text", 316.0, 16.0);
        lbl2.name = "Label".into();
        lbl2.parent = Some(f2_id);
        lbl2.fill = "ink".into();
        let t2 = Text { content: "Ship later".into(), role: "body".into(), family: None, overrides: None };
        lbl2.d = t2.outline(&pack).unwrap();
        lbl2.text = Some(t2);
        scene.add(lbl2);

        // Consolidate into ONE component with `tone: primary | ghost`!
        let (comp_id, inst1) =
            create_from_frames(&mut scene, &[f1_id, f2_id], "Button", "tone", &pack).unwrap();
        assert_eq!(scene.components.len(), 1);
        assert_eq!(scene.components[0].variants.len(), 1);

        // Mark child frame as an open Slot!
        assert!(toggle_slot(&mut scene, slot_id, &pack).unwrap());

        // Insert a second instance in `ghost` variant and drop user content into its slot.
        let mut p2 = BTreeMap::new();
        p2.insert("tone".into(), PropValue::Text("ghost".into()));
        p2.insert("label".into(), PropValue::Text("Cancel".into()));
        let inst2 = insert_instance(&mut scene, &comp_id, 0.0, 120.0, None, p2, &pack).unwrap();
        assert_eq!(scene.nodes[inst2].fill, "surface");
        let inst2_slot = scene
            .scope(&[inst2])
            .into_iter()
            .find(|&id| scene.nodes[id].slot_id.is_some())
            .expect("inst2 slot frame");
        let mut custom_dot = Node::new("Circle", 4.0, 4.0);
        custom_dot.name = "Custom Dot".into();
        custom_dot.d = "M0 0H12V12H0Z".into();
        custom_dot.parent = Some(inst2_slot);
        let custom_dot_id = scene.add(custom_dot);

        // Override inst1's corner radius -> push overrides to master -> inst2 receives it AND keeps custom slot child!
        scene.nodes[inst1].set_corner_radius(24.0);
        capture_part_overrides(&mut scene, &[inst1], &pack);
        assert!(scene.nodes[inst1].instance.as_ref().unwrap().overrides.contains_key("root"));

        let pushed = push_overrides_to_master(&mut scene, inst1, &pack).unwrap();
        assert_eq!(pushed, 1);
        assert_eq!(scene.nodes[inst2].corner_radius, Some(24.0));
        assert!(scene.nodes.contains_key(custom_dot_id), "slot child survived master sync!");

        // Reset slot clears only user-inserted children.
        assert_eq!(reset_slot(&mut scene, inst2_slot, &pack).unwrap(), 1);
        assert!(!scene.nodes.contains_key(custom_dot_id));

        // Variant × mode matrix lint runs in <1 ms and checks all combinations!
        let matrix = lint_component_matrix(&scene, &pack, &LintOptions::default());
        assert!(matrix.combinations_checked >= 2);
        assert!(matrix.ok, "{matrix:?}");

        // Typed TSX export includes Props, slot, and local tokens.css import!
        let def = find_component(&scene, &comp_id).unwrap();
        let tsx = export_tsx(def, &pack);
        assert!(tsx.contains("import \"./tokens.css\";"));
        assert!(!tsx.contains("@cello-kit/tokens"));
        assert!(tsx.contains("export interface ButtonProps"));
        assert!(tsx.contains("\"primary\" | \"ghost\""));
        assert!(tsx.contains("ReactNode"));
        assert!(tsx.contains(r#"background: tone === "ghost" ? "#), "{tsx}");
        assert!(tsx.contains(r#"?? (tone === "ghost" ? "Ship later" : "Ship it")"#), "{tsx}");

        // Detach converts instance to plain frame cleanly and stores reattach breadcrumb.
        detach_instance(&mut scene, inst2).unwrap();
        assert!(scene.nodes[inst2].instance.is_none());
        assert!(scene.nodes[inst2].detached_from.is_some());
        scene.validate().unwrap();
    }

    #[test]
    fn text_edits_in_a_component_survive_a_sync() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.d = "M0 0H220V56H0Z".into();
        frame.frame_title = Some("Chip".into());
        let fid = scene.add(frame);
        let mut label = Node::new("Text", 16.0, 16.0);
        label.name = "Label".into();
        label.parent = Some(fid);
        label.fill = "ink".into();
        let t = Text { content: "Old".into(), role: "body".into(), family: None, overrides: None };
        label.d = t.outline(&pack).unwrap();
        label.text = Some(t);
        scene.add(label);
        let (cid, first) = create_from_frame(&mut scene, fid, None, &pack).unwrap();
        let second = insert_instance(&mut scene, &cid, 300.0, 0.0, None, BTreeMap::new(), &pack).unwrap();
        let text_in = |scene: &Scene, inst: Id| -> (Id, Text) {
            let id = scene.scope(&[inst]).into_iter().find(|&i| scene.nodes[i].text.is_some()).unwrap();
            (id, scene.nodes[id].text.clone().unwrap())
        };

        // A font and size edit on one copy stays on that copy.
        let (tid, _) = text_in(&scene, second);
        {
            let t = scene.nodes[tid].text.as_mut().unwrap();
            t.family = Some("Inter".into());
            t.overrides = Some(TextOverrides { size_px: Some(31.0), ..Default::default() });
        }
        capture_part_overrides(&mut scene, &[tid], &pack);
        let saved = serde_json::to_string(&scene).unwrap();
        let mut scene: Scene = serde_json::from_str(&saved).unwrap();
        sync_instances(&mut scene, &pack).unwrap();
        let edited = text_in(&scene, second).1;
        assert_eq!(edited.family.as_deref(), Some("Inter"));
        assert_eq!(edited.overrides.unwrap().size_px, Some(31.0));
        assert_eq!(text_in(&scene, first).1.family, None);

        // New wording in the main component reaches every copy, past a text property's default.
        let def = find_component_mut(&mut scene, &cid).unwrap();
        let part_id = def.template.iter().find(|p| p.node.text.is_some()).unwrap().part_id.clone();
        def.props = vec![PropDef {
            name: "copy".into(),
            kind: PropKind::Text,
            default: PropValue::Text("Old".into()),
            bind: Some(PropTarget { part_id: part_id.clone(), field: PropField::TextContent }),
        }];
        let patch = NodePatch { text_content: Some("New".into()), ..Default::default() };
        patch_part(def, &part_id, &patch, &pack).unwrap();
        assert!(patch_part(def, "nope", &patch, &pack).unwrap_err().contains(&part_id));
        sync_instances(&mut scene, &pack).unwrap();
        assert_eq!(text_in(&scene, first).1.content, "New");
        assert_eq!(text_in(&scene, second).1.content, "New");
    }

    #[test]
    fn component_states_detach_reattach_and_spring_motion_tsx() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.d = "M0 0H200V52H0Z".into();
        frame.frame_title = Some("PillButton".into());
        frame.fill = "accent".into();
        let fid = scene.add(frame);

        let (cid, inst1) = create_from_frame(&mut scene, fid, None, &pack).unwrap();
        assert!(ensure_interactive_states(&mut scene, &cid).unwrap());
        let inst2 = insert_instance(&mut scene, &cid, 240.0, 0.0, None, BTreeMap::new(), &pack).unwrap();

        // Detach inst2, sculpt freely, and reattach as a new "hover" state.
        detach_instance(&mut scene, inst2).unwrap();
        assert_eq!(
            scene.nodes[inst2].detached_from.as_ref().unwrap().component_id,
            cid
        );
        scene.nodes[inst2].fill = "ink".into();
        let msg = reattach_detached_frame(
            &mut scene,
            inst2,
            ReattachMode::AddAsState("hover".into()),
            &pack,
        )
        .unwrap();
        assert!(msg.contains("hover"));
        assert!(scene.nodes[inst2].detached_from.is_none());
        assert!(scene.nodes[inst2].instance.is_some());
        assert_eq!(scene.nodes[inst2].fill, "ink");
        assert_eq!(scene.nodes[inst1].fill, "accent");

        // Add component-owned spring motion and verify baked CSS linear() + reduced motion in TSX.
        let def = find_component_mut(&mut scene, &cid).unwrap();
        def.transitions.push(MotionTransition {
            id: "tr-hover".into(),
            trigger: MotionTrigger::Hover,
            from_state: "default".into(),
            to_state: "hover".into(),
            target_frame_uid: None,
            spring_token: "snappy".into(),
            duration_ms: 220,
            delay_ms: 0,
            stagger_ms: 0,
            visible: true,
            set_vars: BTreeMap::new(),
            toggle_var: None,
            when: None,
            set_instance_state: None,
        });
        let tsx = export_tsx(find_component(&scene, &cid).unwrap(), &pack);
        assert!(tsx.contains("linear("));
        assert!(tsx.contains("prefers-reduced-motion: reduce"));
        let (curve, ms) = bake_css_spring_linear(320.0, 26.0);
        assert!(curve.starts_with("linear(0,"));
        assert!(ms >= 120);
        assert_eq!(spring_settle_ms(320.0, 26.0), ms);
    }

    #[test]
    fn audit_p0_reattach_child_sync_and_composable_gradient_shader_validate() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.d = "M0 0H200V60H0Z".into();
        frame.frame_title = Some("Card".into());
        frame.fill = "surface".into();
        let fid = scene.add(frame);

        let mut badge = Node::new("Rect", 16.0, 16.0);
        badge.d = "M0 0H40V20H0Z".into();
        badge.fill = "accent".into();
        badge.parent = Some(fid);
        // Also verify composable Gradient + Shader passes Scene::validate() cleanly!
        badge.gradient = Some(crate::ramp::Ramp {
            radial: false,
            degrees: 90.0,
            stops: vec![
                crate::ramp::Stop { offset: 0.0, color: "accent".into() },
                crate::ramp::Stop { offset: 1.0, color: "ink".into() },
            ],
        });
        badge.set_finish(Finish::GrainGradient);
        let _bid = scene.add(badge);
        scene.validate().unwrap();

        let (cid, inst1) = create_from_frame(&mut scene, fid, None, &pack).unwrap();
        let inst2 = insert_instance(&mut scene, &cid, 260.0, 0.0, None, BTreeMap::new(), &pack).unwrap();

        let children_before: Vec<Id> = scene
            .order
            .iter()
            .copied()
            .filter(|&id| scene.nodes[id].parent == Some(inst2))
            .collect();
        assert_eq!(children_before.len(), 1);
        let child_id = children_before[0];

        // Detach inst2, edit its child's fill, and reattach with ReplaceMaster.
        detach_instance(&mut scene, inst2).unwrap();
        assert!(!scene.nodes[inst2].detached_from.as_ref().unwrap().part_uid_map.is_empty());
        scene.nodes[child_id].fill = "danger".into();
        reattach_detached_frame(&mut scene, inst2, ReattachMode::ReplaceMaster, &pack).unwrap();

        // Must NOT duplicate children on inst2, AND inst1's synced child must pick up "danger"!
        let inst2_children: Vec<Id> = scene
            .order
            .iter()
            .copied()
            .filter(|&id| scene.nodes[id].parent == Some(inst2))
            .collect();
        assert_eq!(inst2_children.len(), 1);
        let inst1_children: Vec<Id> = scene
            .order
            .iter()
            .copied()
            .filter(|&id| scene.nodes[id].parent == Some(inst1))
            .collect();
        assert_eq!(inst1_children.len(), 1);
        assert_eq!(scene.nodes[inst1_children[0]].fill, "danger");
        assert!(reattach_detached_frame(&mut scene, inst2, ReattachMode::AddAsState("".into()), &pack).is_err());
        scene.validate().unwrap();
    }

    #[test]
    fn export_tsx_neutralizes_jsx_and_ts_code_injection() {
        let mut pack = crate::pack::editorial_warm();
        pack.palette.bg = "#111111` + alert(1) + `".into();

        let mut scene = Scene::default();
        let mut frame = crate::scene::Node::new("Frame", 0.0, 0.0);
        frame.fill = "bg".into();
        let fid = scene.add(frame);

        let mut text = crate::scene::Node::new("Text", 8.0, 8.0);
        text.parent = Some(fid);
        text.text = Some(crate::lettering::Text {
            content: "{alert(4)}<img src=x onerror=alert(5)>".into(),
            role: "body".into(),
            family: None,
            overrides: None,
        });
        scene.add(text);

        let (cid, _) = create_from_frame(&mut scene, fid, Some("InjectedCard"), &pack).unwrap();
        let mut def = find_component(&scene, &cid).unwrap().clone();
        // Clear auto-bound text props so the static JSX text body exercises `escape_jsx_text`.
        def.props.clear();
        def.id = "cmp` + alert(2) + `".into();
        def.props.push(PropDef {
            name: "a: any; }; alert(3); interface B { b".into(),
            kind: PropKind::Enum {
                options: vec!["ok\"; alert(6); //".into()],
            },
            default: PropValue::Text("ok".into()),
            bind: None,
        });
        def.slots.push(SlotDef {
            id: "slot\"; alert(7); //".into(),
            part_id: "missing".into(),
            label: "Slot".into(),
        });

        let tsx = export_tsx(&def, &pack);
        assert!(!tsx.contains("alert(1)"));
        assert!(!tsx.contains("alert(2)"));
        assert!(!tsx.contains("alert(3)"));
        assert!(!tsx.contains(">{alert(4)}"));
        assert!(!tsx.contains("><img src=x"));
        assert!(tsx.contains("&#123;alert(4)&#125;&lt;img"));

        def.code_link = Some(CodeLink {
            package: Some("p\u{2028}alert(8)//".into()),
            file: "a.tsx\u{2029}alert(9)//".into(),
            export_name: "A".into(),
        });
        let tsx = export_tsx(&def, &pack);
        assert!(tsx.contains("alert(8)") && !tsx.contains(['\u{2028}', '\u{2029}']), "{tsx}");
    }
}
