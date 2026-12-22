use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, PI};

use kurbo::{
    Affine, Arc, BezPath, Cap, Circle, Ellipse, Join, Point, Rect, RoundedRect, Shape, Stroke,
    StrokeOpts,
};
use serde::{Deserialize, Serialize};
use slotmap::{SlotMap, new_key_type};

mod geometry;

new_key_type! {
    pub struct Id;
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StrokeAlign {
    Inside,
    #[default]
    Center,
    Outside,
}

impl StrokeAlign {
    pub fn label(self) -> &'static str {
        match self {
            Self::Inside => "Inside",
            Self::Center => "Center",
            Self::Outside => "Outside",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StrokeSpec {
    pub color: String,
    pub width: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StrokeLayer {
    pub color: String,
    pub width: f64,
    #[serde(default)]
    pub align: StrokeAlign,
    #[serde(default = "default_opacity", skip_serializing_if = "is_opaque")]
    pub opacity: f64,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dash: Option<Vec<f64>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum FillKind {
    Solid {
        color: String,
    },
    Gradient {
        ramp: crate::ramp::Ramp,
    },
    Image {
        asset: String,
    },
    Shader {
        finish: crate::finish::Finish,
        #[serde(default, skip_serializing_if = "ShaderParams::is_default")]
        params: ShaderParams,
    },
    /// 2D mesh gradient (`{ "kind": "mesh", "mesh": { rows, cols, points } | { "preset": .. } }`).
    Mesh {
        mesh: crate::mesh::MeshGradient,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FillLayer {
    #[serde(flatten)]
    pub kind: FillKind,
    #[serde(default = "default_opacity", skip_serializing_if = "is_opaque")]
    pub opacity: f64,
    #[serde(default)]
    pub blend: ShaderBlend,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub visible: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum EffectKind {
    DropShadow(ShadowSpec),
    InnerShadow(ShadowSpec),
    Blur {
        radius: f64,
    },
    Shader {
        finish: crate::finish::Finish,
        #[serde(default, skip_serializing_if = "ShaderParams::is_default")]
        params: ShaderParams,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct EffectLayer {
    pub kind: EffectKind,
    pub opacity: f64,
    pub visible: bool,
}

impl Serialize for EffectLayer {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut obj = match serde_json::to_value(&self.kind).map_err(serde::ser::Error::custom)? {
            serde_json::Value::Object(m) => m,
            _ => serde_json::Map::new(),
        };
        if !is_opaque(&self.opacity) {
            // Avoid colliding with DropShadow/InnerShadow's inner `opacity` field.
            let key = match self.kind {
                EffectKind::DropShadow(_) | EffectKind::InnerShadow(_) => "layerOpacity",
                _ => "opacity",
            };
            obj.insert(key.into(), serde_json::json!(self.opacity));
        }
        if !self.visible {
            obj.insert("visible".into(), serde_json::Value::Bool(false));
        }
        obj.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for EffectLayer {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let mut map = serde_json::Map::<String, serde_json::Value>::deserialize(deserializer)?;
        let visible = map
            .remove("visible")
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let kind_str = map
            .get("kind")
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_shadow = matches!(kind_str.as_str(), "drop-shadow" | "inner-shadow");
        let opacity = if let Some(v) = map.remove("layerOpacity").or_else(|| map.remove("layer_opacity")) {
            v.as_f64().unwrap_or(1.0)
        } else if !is_shadow {
            map.remove("opacity").and_then(|v| v.as_f64()).unwrap_or(1.0)
        } else {
            1.0
        };
        let kind: EffectKind = serde_json::from_value(serde_json::Value::Object(map))
            .map_err(serde::de::Error::custom)?;
        Ok(EffectLayer {
            kind,
            opacity,
            visible,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProtoBinding {
    /// Live text template interpolated from `Scene.proto_vars` (e.g. `"Plan: {selectedPlan} · {selectedPrice}"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_var: Option<String>,
    /// Condition showing/hiding this node during prototype playback (e.g. `"termsAccepted"`, `"selectedPlan == Pro"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_when: Option<String>,
    /// Condition switching a component instance's `state` prop between `"selected"` and `"default"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_when: Option<String>,
    /// Variable name whose string value sets a component instance's `state` prop directly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_var: Option<String>,
    /// Condition dimming opacity and blocking taps when true (e.g. `"!termsAccepted"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disabled_when: Option<String>,
}

impl ProtoBinding {
    pub fn is_empty(&self) -> bool {
        self.text_var.is_none()
            && self.visible_when.is_none()
            && self.selected_when.is_none()
            && self.state_var.is_none()
            && self.disabled_when.is_none()
    }
}

fn default_true() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GenProvider {
    #[default]
    OpenAi,
    Gemini,
    Midjourney,
    Import,
}

impl GenProvider {
    pub fn label(self) -> &'static str {
        match self {
            Self::OpenAi => "OpenAI",
            Self::Gemini => "Gemini",
            Self::Midjourney => "Midjourney",
            Self::Import => "Import",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace(['_', ' ', '-'], "").as_str() {
            "openai" | "gpt" | "codex" | "codeximages" | "dalle" => Some(Self::OpenAi),
            "gemini" | "nanobanana" | "imagen" | "google" => Some(Self::Gemini),
            "midjourney" | "mj" => Some(Self::Midjourney),
            "import" | "file" | "paste" | "drop" => Some(Self::Import),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenVersion {
    pub id: String,
    pub file: String,
    #[serde(default)]
    pub provider: GenProvider,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GenStack {
    #[serde(default)]
    pub provider: GenProvider,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub prompt: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<GenVersion>,
    #[serde(default)]
    pub active_index: usize,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

fn default_shadow_blur() -> f64 {
    16.0
}
fn default_shadow_color() -> String {
    "#000000".into()
}
fn default_shadow_opacity() -> f64 {
    0.35
}
fn default_trim_end() -> f64 {
    1.0
}

/// Returns true when a fill string explicitly means "no fill" (`""`, `"none"`, `"transparent"`).
pub fn is_no_fill(fill: &str) -> bool {
    let t = fill.trim();
    t.is_empty() || t.eq_ignore_ascii_case("none") || t.eq_ignore_ascii_case("transparent")
}

/// Trims a `BezPath` to the normalized arclength interval `[start, end]` (`0.0..=1.0`).
pub fn trim_bezpath(path: &BezPath, start: f64, end: f64) -> BezPath {
    use kurbo::{ParamCurve, ParamCurveArclen};
    let s = start.clamp(0.0, 1.0);
    let e = end.clamp(0.0, 1.0);
    if s <= 1e-4 && e >= 1.0 - 1e-4 {
        return path.clone();
    }
    if e <= s + 1e-5 {
        return BezPath::new();
    }
    let segs: Vec<kurbo::PathSeg> = path.segments().collect();
    if segs.is_empty() {
        return BezPath::new();
    }
    let lengths: Vec<f64> = segs.iter().map(|sg| sg.arclen(0.01)).collect();
    let total: f64 = lengths.iter().sum();
    if total <= 1e-6 {
        return BezPath::new();
    }
    let d0 = total * s;
    let d1 = total * e;
    let mut out = BezPath::new();
    let mut acc = 0.0;
    let mut pen_down = false;
    let mut last_pt = kurbo::Point::ZERO;
    for (seg, len) in segs.into_iter().zip(lengths.into_iter()) {
        let seg_end = acc + len;
        if seg_end > d0 + 1e-6 && acc < d1 - 1e-6 && len > 1e-6 {
            let t0 = if d0 <= acc {
                0.0
            } else {
                seg.inv_arclen(d0 - acc, 0.01).clamp(0.0, 1.0)
            };
            let t1 = if d1 >= seg_end {
                1.0
            } else {
                seg.inv_arclen(d1 - acc, 0.01).clamp(0.0, 1.0)
            };
            if t1 > t0 + 1e-5 {
                let sub = seg.subsegment(t0..t1);
                let sp = sub.start();
                if !pen_down || sp.distance(last_pt) > 1e-2 {
                    out.move_to(sp);
                    pen_down = true;
                }
                match sub {
                    kurbo::PathSeg::Line(l) => {
                        out.line_to(l.p1);
                        last_pt = l.p1;
                    }
                    kurbo::PathSeg::Quad(q) => {
                        out.quad_to(q.p1, q.p2);
                        last_pt = q.p2;
                    }
                    kurbo::PathSeg::Cubic(c) => {
                        out.curve_to(c.p1, c.p2, c.p3);
                        last_pt = c.p3;
                    }
                }
            }
        }
        acc = seg_end;
    }
    out
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShadowSpec {
    #[serde(default)]
    pub x: f64,
    #[serde(default)]
    pub y: f64,
    #[serde(default = "default_shadow_blur")]
    pub blur: f64,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub spread: f64,
    #[serde(default = "default_shadow_color")]
    pub color: String,
    #[serde(default = "default_shadow_opacity")]
    pub opacity: f64,
}

fn default_opacity() -> f64 {
    1.0
}
fn is_opaque(v: &f64) -> bool {
    (*v - 1.0).abs() < 1e-6
}
fn is_zero_f64(v: &f64) -> bool {
    v.abs() < 1e-6
}
pub fn new_node_uid() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderMask {
    #[default]
    Full,
    Shadows,
    Highlights,
    Midtones,
    Edges,
}

impl ShaderMask {
    pub fn index(self) -> f32 {
        match self {
            Self::Full => 0.0,
            Self::Shadows => 1.0,
            Self::Highlights => 2.0,
            Self::Midtones => 3.0,
            Self::Edges => 4.0,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "Full",
            Self::Shadows => "Shadows",
            Self::Highlights => "Lights",
            Self::Midtones => "Mid",
            Self::Edges => "Edges",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace(['_', ' '], "-").as_str() {
            "full" | "all" | "none" => Some(Self::Full),
            "shadows" | "dark" | "darks" => Some(Self::Shadows),
            "highlights" | "lights" | "light" | "bright" => Some(Self::Highlights),
            "midtones" | "mid" | "mids" => Some(Self::Midtones),
            "edges" | "edge" | "rim" | "bevel" => Some(Self::Edges),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderBlend {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    SoftLight,
}

impl ShaderBlend {
    pub fn index(self) -> f32 {
        match self {
            Self::Normal => 0.0,
            Self::Multiply => 1.0,
            Self::Screen => 2.0,
            Self::Overlay => 3.0,
            Self::SoftLight => 4.0,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Overlay => "Overlay",
            Self::SoftLight => "Soft",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace(['_', ' '], "-").as_str() {
            "normal" => Some(Self::Normal),
            "multiply" => Some(Self::Multiply),
            "screen" => Some(Self::Screen),
            "overlay" => Some(Self::Overlay),
            "soft" | "soft-light" | "softlight" => Some(Self::SoftLight),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct ShaderParams {
    pub scale: f32,
    pub contrast: f32,
    pub intensity: f32,
    pub angle_deg: f32,
    pub grain: f32,
    pub speed: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tint: Option<String>,
    #[serde(default)]
    pub mask: ShaderMask,
    pub mask_threshold: f32,
    pub mask_softness: f32,
    #[serde(default)]
    pub blend: ShaderBlend,
    /// Deterministic shader clock offset in loops (`1.0` = one full reflection sweep cycle).
    /// Keyframe `phase` 0 → 1 between two frames for a seamless reflection loop.
    #[serde(default, skip_serializing_if = "is_zero_f32")]
    pub phase: f32,
}

impl Default for ShaderParams {
    fn default() -> Self {
        Self {
            scale: 1.0,
            contrast: 1.0,
            intensity: 1.0,
            angle_deg: 0.0,
            grain: 0.35,
            speed: 1.0,
            tint: None,
            mask: ShaderMask::Full,
            mask_threshold: 0.5,
            mask_softness: 0.18,
            blend: ShaderBlend::Normal,
            phase: 0.0,
        }
    }
}

fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

impl ShaderParams {
    pub fn is_default(&self) -> bool {
        (self.scale - 1.0).abs() < 1e-4
            && (self.contrast - 1.0).abs() < 1e-4
            && (self.intensity - 1.0).abs() < 1e-4
            && self.angle_deg.abs() < 1e-4
            && (self.grain - 0.35).abs() < 1e-4
            && (self.speed - 1.0).abs() < 1e-4
            && self.tint.is_none()
            && self.mask == ShaderMask::Full
            && (self.mask_threshold - 0.5).abs() < 1e-4
            && (self.mask_softness - 0.18).abs() < 1e-4
            && self.blend == ShaderBlend::Normal
            && self.phase.abs() < 1e-6
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Node {
    /// Stable external UUID for Slate `atomic_link` and MCP references (additive).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<String>,
    /// Stable source identity for a side-by-side agent alternative.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative_of: Option<String>,
    pub name: String,
    /// Explicit frame flag. Hydrated from `name == "Frame"` for older files so a
    /// renamed frame keeps its children; renaming never clears it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub frame: bool,
    /// A frame owns explicitly attached layers. Coordinates remain in document space.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<Id>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_title: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<Group>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow: Option<crate::arrangement::Flow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<crate::lettering::Text>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gradient: Option<crate::ramp::Ramp>,
    /// Optional 2D mesh gradient fill, painted like `gradient` (clipped to the node path).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mesh: Option<crate::mesh::MeshGradient>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<crate::material::Material>,
    #[serde(default, skip_serializing_if = "crate::finish::Finish::flat")]
    pub finish: crate::finish::Finish,
    #[serde(default, skip_serializing_if = "ShaderParams::is_default", rename = "shaderParams")]
    pub shader_params: ShaderParams,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub shimmer: bool,
    /// The shader to bring back when its switch goes on again. Older versions ignore it.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "shaderOff")]
    pub shader_off: Option<Box<crate::finish::ShaderOff>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub light_deg: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance_px: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_radius: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stroke: Option<StrokeSpec>,
    #[serde(default = "default_opacity", skip_serializing_if = "is_opaque")]
    pub opacity: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shadow: Option<ShadowSpec>,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub rotation_deg: f64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub clip_content: bool,
    /// When true, this non-frame vector layer clips subsequent sibling layers in the same parent/group scope (Wave 15).
    #[serde(default, skip_serializing_if = "std::ops::Not::not", rename = "isMask")]
    pub is_mask: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// Root binding when this Frame is a synced component instance (Wave 5).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<crate::components::InstanceBinding>,
    /// Lightweight breadcrumb kept after detaching an instance so it can be reattached cleanly (Wave 11C).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "detachedFrom")]
    pub detached_from: Option<crate::components::DetachedFrom>,
    /// Stackable node/frame motion transitions & prototype wires (Wave 11C).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub motion: Vec<crate::components::MotionTransition>,
    /// Prototype scroll behavior (`scroll | fixed | sticky`, Wave 11C).
    #[serde(default, rename = "scrollPosition")]
    pub scroll_position: crate::components::ScrollPosition,
    /// Stable template part identifier inside an owning component instance (`None` for slot-inserted/free nodes).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part_id: Option<String>,
    /// Named open content slot identifier when this Frame is a component slot.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_id: Option<String>,
    /// Optional 97/3 frame class (`message` vs `reading`) controlling lint strictness (Wave 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame_class: Option<crate::components::FrameClass>,
    /// Explicit WIP/draft flag ("still working on it") silencing idle canvas audit (Wave 6).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub draft: bool,
    /// Optional intentional 3% rule-break reason silencing style lint findings on this node/frame (Wave 6).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_break: Option<String>,
    /// Optional curated 97/3 vessel ID (e.g. `vessel-message-frame`, `vessel-reading-frame`, Wave 8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vessel_id: Option<String>,
    /// Optional typed `Dataset` View-Model binding ID (`Scene.datasets`, Wave 8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dataset_id: Option<String>,
    /// Authorship provenance (`human`, `agent`, `branch`, `source`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<crate::branches::NodeProvenance>,
    /// Human-pinned taste properties (`fill`, `position`, `text`, etc.) protected from silent agent overwrites.
    #[serde(default, skip_serializing_if = "crate::branches::TastePins::is_empty")]
    pub taste_pins: crate::branches::TastePins,
    /// Optional scoped stackable fill sublayers (Solid, Gradient, Image, Shader) in paint order (Wave 11A).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fills: Vec<FillLayer>,
    /// Optional scoped stackable stroke sublayers (multi-stroke + inside/center/outside) (Wave 11A).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strokes: Vec<StrokeLayer>,
    /// Optional scoped stackable effect & shader sublayers (Wave 11A).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<EffectLayer>,
    /// Non-destructive out-of-brand exploration flag silencing brand lint until Promote/Merge (Wave 11A).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub explore: bool,
    /// Visual canvas section container grouping related frames or component variants spatially.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub section: bool,
    /// Marks a frame as the chosen winner among explorations on the canvas.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub winner: bool,
    /// Optional specialty Image Generation Stack (OpenAI / Gemini / Midjourney / Import takes, Wave 11B).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "genStack")]
    pub gen_stack: Option<GenStack>,
    /// Normalized stroke trim start (`0.0..=1.0`) for animated path draw-in.
    #[serde(default, skip_serializing_if = "is_zero_f64", rename = "trimStart")]
    pub trim_start: f64,
    /// Normalized stroke trim end (`0.0..=1.0`) for animated path draw-in.
    #[serde(default = "default_trim_end", skip_serializing_if = "is_opaque", rename = "trimEnd")]
    pub trim_end: f64,
    /// Optional interactive prototype state binding (text template, conditional visibility, disabled/selected state).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "protoBind")]
    pub proto_bind: Option<ProtoBinding>,
    /// Cached shaped text layout box `[width, height]` used by `flow` layout for optical/baseline alignment.
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "textBox")]
    pub text_box: Option<[f64; 2]>,
    pub fill: String,
    pub blend: String,
    pub d: String,
    pub x: f64,
    pub y: f64,
    pub scale: f64,
}

impl Node {
    pub fn new(kind: &str, x: f64, y: f64) -> Self {
        let d = match kind {
            "Circle" => Circle::new((60., 60.), 60.).to_path(0.01).to_svg(),
            "Triangle" => "M60 0L120 110H0Z".into(),
            "Frame" => "M0 0H440V440H0Z".into(),
            "Diamond" => "M60 0L120 60L60 120L0 60Z".into(),
            _ => "M0 0H120V120H0Z".into(),
        };
        Self {
            uid: Some(new_node_uid()),
            alternative_of: None,
            name: kind.into(),
            material: None,
            flow: None,
            text: None,
            gradient: None,
            mesh: None,
            finish: Default::default(),
            shader_params: Default::default(),
            shimmer: false,
            shader_off: None,
            light_deg: None,
            clearance_px: None,
            corner_radius: None,
            stroke: None,
            opacity: 1.0,
            shadow: None,
            rotation_deg: 0.0,
            hidden: false,
            locked: false,
            clip_content: false,
            is_mask: false,
            image: None,
            instance: None,
            detached_from: None,
            motion: Vec::new(),
            scroll_position: Default::default(),
            part_id: None,
            slot_id: None,
            frame_class: None,
            draft: false,
            declared_break: None,
            vessel_id: None,
            dataset_id: None,
            provenance: None,
            taste_pins: Default::default(),
            fills: Vec::new(),
            strokes: Vec::new(),
            effects: Vec::new(),
            explore: false,
            section: false,
            winner: false,
            gen_stack: None,
            trim_start: 0.0,
            trim_end: 1.0,
            proto_bind: None,
            text_box: None,
            frame: kind == "Frame",
            parent: None,
            frame_title: None,
            groups: Vec::new(),
            fill: if kind == "Frame" { "surface" } else { "accent" }.into(),
            blend: "normal".into(),
            d,
            x,
            y,
            scale: 1.,
        }
    }

    /// Returns the unscaled local bounding box of this node's path.
    pub fn local_bounds(&self) -> Rect {
        let local = geometry::local_geometry(&self.d);
        if local.has_segments && local.bounds.is_finite() {
            local.bounds
        } else {
            Rect::ZERO
        }
    }

    /// True when this node is a rectangle or rounded rectangle that safely supports
    /// parametric `corner_radius` (never Circles, Triangles, Diamonds, Text, or freeform Pen paths).
    /// Cached in `LocalGeometry` for O(1), zero-allocation checks at 120 Hz.
    pub fn supports_corner_radius(&self) -> bool {
        if self.text.is_some() {
            return false;
        }
        if self.is_frame()
            || self.corner_radius.is_some()
            || matches!(self.name.as_str(), "Square" | "Rectangle")
        {
            return true;
        }
        geometry::local_geometry(&self.d).is_axis_aligned_rect
    }

    /// Rebuilds the node's local rectangle path with the requested corner radius (in local px).
    /// Non-rectangular paths (circles, triangles, diamonds, custom pen paths, text) are left untouched.
    pub fn set_corner_radius(&mut self, radius: f64) {
        if !self.supports_corner_radius() {
            return;
        }
        let clamped = radius.clamp(0.0, 512.0);
        let local = geometry::local_geometry(&self.d);
        if local.has_segments && local.bounds.is_finite() {
            let b = local.bounds;
            let max_r = (b.width().min(b.height()) * 0.5).max(0.0);
            let r = clamped.min(max_r);
            self.d = if r <= 0.01 {
                Rect::new(b.x0, b.y0, b.x1, b.y1).to_path(0.01).to_svg()
            } else {
                RoundedRect::new(b.x0, b.y0, b.x1, b.y1, r)
                    .to_path(0.01)
                    .to_svg()
            };
        }
        self.corner_radius = (clamped > 0.01).then_some(clamped);
    }

    pub fn ensure_uid(&mut self) -> &str {
        self.uid.get_or_insert_with(new_node_uid)
    }

    pub fn shaded(&self) -> bool {
        self.material.is_some() || !self.finish.flat()
    }
    pub fn set_finish(&mut self, f: crate::finish::Finish) {
        self.material = None;
        // Composable Surface Stack: keep self.gradient intact so Fill -> Gradient -> Shader layer cleanly.
        self.finish = f;
        self.shader_off = None;
        if f.flat() {
            self.shimmer = false
        }
    }

    /// Returns the ordered stack of fill sublayers, synthesizing from legacy single-layer fields
    /// whenever `self.fills` has not been explicitly stacked yet.
    /// Order is bottom-to-top paint order: Solid -> Gradient -> Image -> Shader.
    pub fn effective_fills(&self) -> Vec<FillLayer> {
        if !self.fills.is_empty() {
            return self.fills.clone();
        }
        let mut out = Vec::new();
        // Legacy standalone image nodes were seeded with `fill = "surface"` as a placeholder;
        // omit that placeholder so adjusting image opacity reveals the canvas underneath.
        let suppress_default_img_bg = self.image.is_some()
            && !self.is_frame()
            && self.gradient.is_none()
            && self.fill == "surface";
        if !is_no_fill(&self.fill) && !suppress_default_img_bg {
            out.push(FillLayer {
                kind: FillKind::Solid { color: self.fill.clone() },
                opacity: 1.0,
                blend: ShaderBlend::Normal,
                visible: true,
            });
        }
        if let Some(ramp) = &self.gradient {
            out.push(FillLayer {
                kind: FillKind::Gradient { ramp: ramp.clone() },
                opacity: 1.0,
                blend: ShaderBlend::Normal,
                visible: true,
            });
        }
        if let Some(mesh) = &self.mesh {
            out.push(FillLayer {
                kind: FillKind::Mesh { mesh: mesh.clone() },
                opacity: 1.0,
                blend: ShaderBlend::Normal,
                visible: true,
            });
        }
        if let Some(asset) = &self.image {
            out.push(FillLayer {
                kind: FillKind::Image { asset: asset.clone() },
                opacity: 1.0,
                blend: ShaderBlend::Normal,
                visible: true,
            });
        }
        if !self.finish.flat() {
            out.push(FillLayer {
                kind: FillKind::Shader {
                    finish: self.finish,
                    params: self.shader_params.clone(),
                },
                opacity: self.shader_params.intensity.clamp(0.0, 1.0) as f64,
                blend: self.shader_params.blend,
                visible: true,
            });
        }
        out
    }

    /// Returns the topmost visible image fill asset path and its sublayer opacity (`0.0..=1.0`).
    pub fn active_image_fill(&self) -> Option<(&str, f64)> {
        if !self.fills.is_empty() {
            self.fills.iter().rev().find_map(|l| {
                if !l.visible || l.opacity <= 0.001 {
                    return None;
                }
                match &l.kind {
                    FillKind::Image { asset } => Some((asset.as_str(), l.opacity.clamp(0.0, 1.0))),
                    _ => None,
                }
            })
        } else {
            self.image.as_deref().map(|a| (a, 1.0))
        }
    }

    /// Keeps `self.fills` synchronized when `self.image` is assigned or switched (e.g. gen stack).
    pub fn sync_image_to_fills(&mut self, asset: &str) {
        self.image = Some(asset.to_owned());
        if self.fills.is_empty() {
            return;
        }
        if let Some(img) = self
            .fills
            .iter_mut()
            .rev()
            .find(|l| matches!(l.kind, FillKind::Image { .. }))
        {
            img.kind = FillKind::Image {
                asset: asset.to_owned(),
            };
            img.visible = true;
        } else {
            self.fills.push(FillLayer {
                kind: FillKind::Image {
                    asset: asset.to_owned(),
                },
                opacity: 1.0,
                blend: ShaderBlend::Normal,
                visible: true,
            });
        }
        self.sync_legacy_from_fills();
    }

    /// Keeps `self.fills` synchronized when shader finish or `shader_params` are edited directly.
    pub fn sync_shader_to_fills(&mut self) {
        if self.fills.is_empty() {
            return;
        }
        if self.finish.flat() {
            self.fills
                .retain(|l| !matches!(l.kind, FillKind::Shader { .. }));
            return;
        }
        if let Some(layer) = self
            .fills
            .iter_mut()
            .rev()
            .find(|l| matches!(l.kind, FillKind::Shader { .. }))
        {
            layer.kind = FillKind::Shader {
                finish: self.finish,
                params: self.shader_params.clone(),
            };
            layer.opacity = self.shader_params.intensity.clamp(0.0, 1.0) as f64;
            layer.blend = self.shader_params.blend;
        } else {
            self.fills.push(FillLayer {
                kind: FillKind::Shader {
                    finish: self.finish,
                    params: self.shader_params.clone(),
                },
                opacity: self.shader_params.intensity.clamp(0.0, 1.0) as f64,
                blend: self.shader_params.blend,
                visible: true,
            });
        }
    }

    /// The mesh gradient this node paints: topmost visible `Mesh` sublayer, else `self.mesh`.
    pub fn active_mesh(&self) -> Option<&crate::mesh::MeshGradient> {
        if self.fills.is_empty() {
            return self.mesh.as_ref();
        }
        self.fills.iter().rev().find_map(|l| match &l.kind {
            FillKind::Mesh { mesh } if l.visible => Some(mesh),
            _ => None,
        })
    }

    /// Opacity of the fill layer that holds [`Self::active_mesh`] (`1.0` for the legacy field).
    pub fn active_mesh_opacity(&self) -> f64 {
        self.fills
            .iter()
            .rev()
            .find(|l| l.visible && matches!(l.kind, FillKind::Mesh { .. }))
            .map_or(1.0, |l| l.opacity.clamp(0.0, 1.0))
    }

    /// Applies (or with `None` removes) the node's mesh gradient in both the legacy field and the
    /// fill stack, keeping a visible base paint when the mesh is turned off.
    pub fn set_mesh(&mut self, mesh: Option<crate::mesh::MeshGradient>) {
        let removing = mesh.is_none();
        self.mesh = mesh;
        self.sync_mesh_to_fills();
        if removing {
            if !self.fills.is_empty() {
                self.sync_legacy_from_fills();
            }
            if is_no_fill(&self.fill) && self.gradient.is_none() && self.image.is_none() {
                self.fill = if self.is_frame() { "surface" } else { "accent" }.into();
                if !self.fills.is_empty() {
                    self.fills.insert(
                        0,
                        FillLayer {
                            kind: FillKind::Solid { color: self.fill.clone() },
                            opacity: 1.0,
                            blend: ShaderBlend::Normal,
                            visible: true,
                        },
                    );
                }
            }
        }
    }

    /// Keeps the topmost `Mesh` fill sublayer in step with `self.mesh` (animation, inspector).
    /// `None` removes mesh sublayers; a new mesh is inserted below any shader sublayer.
    pub fn sync_mesh_to_fills(&mut self) {
        if self.fills.is_empty() {
            return;
        }
        let Some(mesh) = self.mesh.clone() else {
            self.fills.retain(|l| !matches!(l.kind, FillKind::Mesh { .. }));
            return;
        };
        if let Some(layer) = self
            .fills
            .iter_mut()
            .rev()
            .find(|l| matches!(l.kind, FillKind::Mesh { .. }))
        {
            layer.kind = FillKind::Mesh { mesh };
        } else {
            let at = self
                .fills
                .iter()
                .position(|l| matches!(l.kind, FillKind::Shader { .. }))
                .unwrap_or(self.fills.len());
            self.fills.insert(
                at,
                FillLayer {
                    kind: FillKind::Mesh { mesh },
                    opacity: 1.0,
                    blend: ShaderBlend::Normal,
                    visible: true,
                },
            );
        }
    }

    /// Synchronizes legacy single-layer fields (`fill`, `image`, `gradient`, `finish`, `shader_params`)
    /// from `self.fills` so GPU rendering, contrast lint, TSX export, and older readers stay in parity.
    pub fn sync_legacy_from_fills(&mut self) {
        if self.fills.is_empty() {
            return;
        }
        self.image = None;
        self.gradient = None;
        self.mesh = None;
        self.finish = crate::finish::Finish::Flat;
        let mut saw_shader = false;
        let mut saw_solid = false;
        for layer in self.fills.iter().filter(|l| l.visible && l.opacity > 0.001) {
            match &layer.kind {
                FillKind::Solid { color } => {
                    self.fill = color.clone();
                    saw_solid = true;
                }
                FillKind::Gradient { ramp } => {
                    self.gradient = Some(ramp.clone());
                }
                FillKind::Image { asset } => {
                    self.image = Some(asset.clone());
                }
                FillKind::Mesh { mesh } => {
                    self.mesh = Some(mesh.clone());
                }
                FillKind::Shader { finish, params } => {
                    self.finish = *finish;
                    let mut p = params.clone();
                    p.blend = layer.blend;
                    p.intensity = layer.opacity.clamp(0.0, 1.0) as f32;
                    self.shader_params = p;
                    saw_shader = true;
                }
            }
        }
        if !saw_shader && self.material.is_none() {
            self.shimmer = false;
        }
        if !saw_solid && self.image.is_none() && self.gradient.is_none() && self.mesh.is_none() {
            self.fill.clear();
        }
    }

    /// Zero-allocation visitor over visible strokes (borrows `self.strokes` or legacy `self.stroke`).
    pub fn visit_visible_strokes(&self, mut f: impl FnMut(&str, f64, f64, StrokeAlign)) {
        if !self.strokes.is_empty() {
            for st in &self.strokes {
                if st.visible && st.opacity > 0.001 && st.width > 0.0 {
                    f(&st.color, st.width, st.opacity.clamp(0.0, 1.0), st.align);
                }
            }
        } else if let Some(st) = &self.stroke
            && st.width > 0.0
        {
            f(&st.color, st.width, 1.0, StrokeAlign::Center);
        }
    }

    /// Returns the ordered stack of stroke sublayers, synthesizing from legacy `self.stroke`.
    pub fn effective_strokes(&self) -> Vec<StrokeLayer> {
        if !self.strokes.is_empty() {
            return self.strokes.clone();
        }
        self.stroke
            .as_ref()
            .map(|st| {
                vec![StrokeLayer {
                    color: st.color.clone(),
                    width: st.width,
                    align: StrokeAlign::Center,
                    opacity: 1.0,
                    visible: true,
                    dash: None,
                }]
            })
            .unwrap_or_default()
    }

    /// Synchronizes legacy `self.stroke` from the top visible stroke in `self.strokes`.
    pub fn sync_legacy_from_strokes(&mut self) {
        self.stroke = self
            .strokes
            .iter()
            .rev()
            .find(|st| st.visible && st.opacity > 0.001 && st.width > 0.0)
            .map(|st| StrokeSpec {
                color: st.color.clone(),
                width: st.width,
            });
    }

    /// Returns the ordered stack of effect sublayers, synthesizing from legacy `self.shadow`.
    pub fn effective_effects(&self) -> Vec<EffectLayer> {
        if !self.effects.is_empty() {
            return self.effects.clone();
        }
        self.shadow
            .as_ref()
            .map(|sh| {
                vec![EffectLayer {
                    kind: EffectKind::DropShadow(sh.clone()),
                    opacity: sh.opacity,
                    visible: true,
                }]
            })
            .unwrap_or_default()
    }

    /// Synchronizes legacy `self.shadow` from the first visible DropShadow in `self.effects`.
    pub fn sync_legacy_from_effects(&mut self) {
        self.shadow = self
            .effects
            .iter()
            .find_map(|ef| {
                if !ef.visible || ef.opacity <= 0.001 {
                    return None;
                }
                match &ef.kind {
                    EffectKind::DropShadow(sh) => {
                        let mut s = sh.clone();
                        s.opacity = (s.opacity * ef.opacity).clamp(0.0, 1.0);
                        Some(s)
                    }
                    _ => None,
                }
            });
    }

    /// Enables this node/frame as a specialty Image Generation Stack frame, preserving any existing
    /// `self.image` as take `v1`.
    pub fn enable_gen_stack(&mut self, provider: GenProvider, prompt: impl Into<String>) {
        let prompt = prompt.into();
        let stack = self.gen_stack.get_or_insert_with(|| GenStack {
            provider,
            prompt: prompt.clone(),
            versions: Vec::new(),
            active_index: 0,
            kept: false,
        });
        stack.provider = provider;
        if !prompt.is_empty() {
            stack.prompt = prompt;
        }
        if stack.versions.is_empty()
            && let Some(existing) = self.image.clone()
        {
            stack.versions.push(GenVersion {
                id: new_node_uid(),
                file: existing,
                provider: GenProvider::Import,
                prompt: "Initial image".into(),
                model: None,
                created_at_ms: crate::encoding::now_ms(),
                note: None,
            });
            stack.active_index = 0;
        }
    }

    /// Pushes a new generated/imported image version onto the stack and activates it on `self.image`.
    pub fn push_gen_version(&mut self, version: GenVersion) {
        let file = version.file.clone();
        let provider = version.provider;
        let prompt = version.prompt.clone();
        let stack = self.gen_stack.get_or_insert_with(|| GenStack {
            provider,
            prompt: prompt.clone(),
            versions: Vec::new(),
            active_index: 0,
            kept: false,
        });
        stack.provider = provider;
        if !prompt.is_empty() {
            stack.prompt = prompt;
        }
        stack.versions.push(version);
        stack.active_index = stack.versions.len().saturating_sub(1);
        stack.kept = false;
        self.sync_image_to_fills(&file);
    }

    /// Steps backward (`delta < 0`) or forward (`delta > 0`) through stacked generation versions.
    pub fn step_gen_version(&mut self, delta: isize) -> bool {
        let Some(stack) = &mut self.gen_stack else {
            return false;
        };
        if stack.versions.is_empty() {
            return false;
        }
        let max = (stack.versions.len() - 1) as isize;
        let next = (stack.active_index as isize + delta).clamp(0, max) as usize;
        if next == stack.active_index {
            return false;
        }
        stack.active_index = next;
        let next_file = stack.versions[next].file.clone();
        self.sync_image_to_fills(&next_file);
        true
    }

    /// Selects a specific stacked generation version by index.
    pub fn select_gen_version(&mut self, idx: usize) -> bool {
        let Some(stack) = &mut self.gen_stack else {
            return false;
        };
        let Some(ver) = stack.versions.get(idx) else {
            return false;
        };
        stack.active_index = idx;
        let next_file = ver.file.clone();
        self.sync_image_to_fills(&next_file);
        true
    }

    /// Compact visual DNA string auto-injected for image generation prompts (4 anchor hexes +
    /// lighting angle + frame aspect ratio — keeps prompts punchy without dumping full style.json).
    pub fn gen_context_dna(&self, pack: &crate::pack::StylePack) -> String {
        let b = self.bounds();
        let w = b.width().round().max(1.0) as u32;
        let h = b.height().round().max(1.0) as u32;
        let light = self
            .light_deg
            .map(|d| format!("light {:.0}deg", d))
            .unwrap_or_else(|| format!("key {}K", pack.scene3d.key_temp_k));
        format!(
            "Palette: bg {}, surface {}, ink {}, accent {} · {} · {}×{}px",
            pack.palette.bg,
            pack.palette.surface,
            pack.palette.ink,
            pack.palette.accent,
            light,
            w,
            h
        )
    }
    pub fn label(&self) -> &str {
        self.frame_title.as_deref().unwrap_or(&self.name)
    }
    pub fn is_frame(&self) -> bool {
        self.frame || self.name == "Frame"
    }
    /// The node's uid for error messages and telemetry (`-` when unset).
    pub fn uid_or_dash(&self) -> &str {
        self.uid.as_deref().unwrap_or("-")
    }
    pub fn is_section(&self) -> bool {
        self.is_frame() && self.section
    }
    pub fn path(&self) -> BezPath {
        geometry::node_path(self)
    }

    /// Returns this node's world path trimmed by `[trim_start, trim_end]` when trim is active.
    pub fn trimmed_path(&self) -> BezPath {
        let p = self.path();
        if self.trim_start > 1e-4 || self.trim_end < 1.0 - 1e-4 {
            trim_bezpath(&p, self.trim_start, self.trim_end)
        } else {
            p
        }
    }

    pub fn bounds(&self) -> Rect {
        geometry::node_bounds(self)
    }

    /// Reusable flattened Rune path normalized to `(0, 0)` at `self.scale * zoom`,
    /// matching the editor stage's local-origin transform.
    pub fn rune_path(&self, zoom: f64) -> rune::Path {
        geometry::node_rune_path(self, zoom)
    }
}

fn new_project_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LinkedLibrary {
    pub id: String,
    pub name: String,
    /// Relative or absolute plain-file path to another Atomic project folder (`style.json` / `atomic.json`).
    pub path: String,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub sync_style: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub sync_components: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub sync_moodboard: bool,
    #[serde(default)]
    pub last_synced_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Scene {
    #[serde(default = "new_project_id", rename = "projectId")]
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub media_refs: Vec<crate::references::Reference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<crate::components::ComponentDef>,
    /// Optional cross-project linked Atomic library folders (Wave 11D — plain files, no OS symlinks).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<LinkedLibrary>,
    /// Optional 5-line Pre-Flight Contract for deck/brand-guide projects (Wave 8).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deck_manifest: Option<crate::vessels::PreFlightContract>,
    /// Optional typed View-Model datasets bound to chart/small-multiples frames (Wave 8).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub datasets: Vec<crate::vessels::Dataset>,
    /// Optional interactive prototype variables (`selectedPlan`, `termsAccepted`, etc.).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty", rename = "protoVars")]
    pub proto_vars: std::collections::BTreeMap<String, serde_json::Value>,
    #[serde(deserialize_with = "deserialize_nodes")]
    pub nodes: SlotMap<Id, Node>,
    pub order: Vec<Id>,
    #[serde(skip)]
    pub root: Option<std::path::PathBuf>,
}

/// Deserializes the node map and hydrates `Node::frame` from legacy `name == "Frame"` files.
fn deserialize_nodes<'de, D>(de: D) -> Result<SlotMap<Id, Node>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let mut nodes = SlotMap::<Id, Node>::deserialize(de)?;
    for n in nodes.values_mut() {
        n.frame |= n.name == "Frame";
    }
    Ok(nodes)
}

impl Default for Scene {
    fn default() -> Self {
        Self {
            nodes: SlotMap::with_key(),
            order: vec![],
            media_refs: vec![],
            components: vec![],
            libraries: vec![],
            deck_manifest: None,
            datasets: vec![],
            proto_vars: std::collections::BTreeMap::new(),
            project_id: new_project_id(),
            root: None,
        }
    }
}
/// Deepest parent chain [`Scene::ancestor_index`] follows (guards against a cycle).
const ANCESTOR_DEPTH: usize = 64;

/// Precomputed ancestor facts from [`Scene::ancestor_index`].
pub struct AncestorIndex {
    hidden: slotmap::SecondaryMap<Id, bool>,
    clip_up: slotmap::SecondaryMap<Id, Option<Id>>,
}

impl AncestorIndex {
    /// Whether any ancestor of `id` is hidden.
    pub fn ancestor_hidden(&self, id: Id) -> bool {
        self.hidden.get(id).copied().unwrap_or(false)
    }

    /// Ancestors of `id` with `clip_content`, innermost first.
    pub fn clips(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        let mut cur = self.clip_up.get(id).copied().flatten();
        let mut left = ANCESTOR_DEPTH;
        std::iter::from_fn(move || {
            let id = cur.filter(|_| left > 0)?;
            left -= 1;
            cur = self.clip_up.get(id).copied().flatten();
            Some(id)
        })
    }
}

impl Scene {
    pub fn add(&mut self, n: Node) -> Id {
        let mut n = n;
        n.frame |= n.name == "Frame";
        let back = n.is_frame() && n.parent.is_none();
        let id = self.nodes.insert(n);
        if back {
            self.order.insert(0, id);
        } else {
            self.order.push(id);
        }
        id
    }

    pub fn write_materials(&self, root: &std::path::Path) -> Result<(), String> {
        let mut written = HashSet::new();
        for m in self.nodes.values().filter_map(|n| n.material.as_ref()) {
            if written.insert(m.digest()) {
                m.write_to(root)?
            }
        }
        Ok(())
    }
    pub fn find_by_uid(&self, uid: &str) -> Option<Id> {
        self.order
            .iter()
            .copied()
            .find(|id| self.nodes.get(*id).and_then(|n| n.uid.as_deref()) == Some(uid))
    }

    pub fn hit(&self, x: f64, y: f64) -> Option<Id> {
        let point = Point::new(x, y);
        self.order.iter().rev().copied().find(|id| {
            self.nodes
                .get(*id)
                .is_some_and(|n| !n.hidden && geometry::node_contains(n, point))
        })
    }

    /// Tolerance-aware hit test so thin `1px` dividers and stroked open lines can be
    /// clicked reliably on canvas without missing onto the background frame.
    pub fn hit_with_tolerance(&self, x: f64, y: f64, pad: f64) -> Option<Id> {
        use kurbo::ParamCurveNearest as _;
        let point = Point::new(x, y);
        let pad_sq = pad * pad;
        self.order.iter().rev().copied().find(|id| {
            let Some(n) = self.nodes.get(*id) else {
                return false;
            };
            if n.hidden {
                return false;
            }
            if geometry::node_contains(n, point) {
                return true;
            }
            if pad > 0.0 && !n.is_frame() {
                let b = n.bounds();
                if x >= b.x0 - pad && x <= b.x1 + pad && y >= b.y0 - pad && y <= b.y1 + pad {
                    if b.width() < 8.0 || b.height() < 8.0 {
                        return true;
                    }
                    if (n.stroke.is_some() || !n.strokes.is_empty())
                        && n.path()
                            .segments()
                            .any(|seg| seg.nearest(point, 0.5).distance_sq <= pad_sq)
                    {
                        return true;
                    }
                }
            }
            false
        })
    }

    pub fn scope(&self, chosen: &[Id]) -> Vec<Id> {
        let mut included: HashSet<Id> = chosen.iter().copied().collect();
        // Expand recursively so nested frames include all descendant frames and layers.
        loop {
            let mut grew = false;
            for &id in &self.order {
                if !included.contains(&id)
                    && let Some(n) = self.nodes.get(id)
                    && n.parent.is_some_and(|p| included.contains(&p))
                {
                    included.insert(id);
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        self.order
            .iter()
            .copied()
            .filter(|id| included.contains(id))
            .collect()
    }
    pub fn subset(&self, chosen: &[Id]) -> Self {
        let scoped = self.scope(chosen);
        let keep: HashSet<Id> = scoped.iter().copied().collect();
        let mut retained_groups: HashSet<String> = HashSet::new();
        let mut checked_groups: HashSet<&str> = HashSet::new();
        for &id in &scoped {
            for g in &self.nodes[id].groups {
                if !checked_groups.insert(g.id.as_str()) {
                    continue;
                }
                if self
                    .group_members(&g.id)
                    .into_iter()
                    .all(|member| keep.contains(&member))
                {
                    retained_groups.insert(g.id.clone());
                }
            }
        }
        let mut out = self.clone();
        out.order.retain(|id| keep.contains(id));
        out.nodes.retain(|id, n| {
            if !keep.contains(&id) {
                return false;
            }
            n.parent = n.parent.filter(|p| keep.contains(p));
            n.groups.retain(|g| retained_groups.contains(&g.id));
            true
        });
        out
    }
    pub fn detach_orphans(&mut self) {
        let frames: HashSet<_> = self
            .nodes
            .iter()
            .filter_map(|(id, n)| n.is_frame().then_some(id))
            .collect();
        for n in self.nodes.values_mut() {
            n.parent = n.parent.filter(|id| frames.contains(id))
        }
    }
    pub fn group_members(&self, id: &str) -> Vec<Id> {
        if id.is_empty() {
            return vec![];
        }
        self.order
            .iter()
            .copied()
            .filter(|&node_id| {
                self.nodes
                    .get(node_id)
                    .is_some_and(|n| n.groups.iter().any(|g| g.id == id))
            })
            .collect()
    }

    pub fn new_group(&mut self, selection: &[Id]) -> Result<Group, String> {
        self.validate_groups()?;
        if selection.is_empty() {
            return Err("Select at least one layer to group".into());
        }

        let mut selected_set = HashSet::with_capacity(selection.len());
        let mut target_parent: Option<Option<Id>> = None;
        for &id in selection {
            let n = self
                .nodes
                .get(id)
                .ok_or_else(|| "Selection contains a missing layer".to_string())?;
            if n.is_frame() {
                return Err("Frames cannot be grouped".into());
            }
            if let Some(expected) = target_parent {
                if n.parent != expected {
                    return Err("Grouped layers must share the same frame or root".into());
                }
            } else {
                target_parent = Some(n.parent);
            }
            selected_set.insert(id);
        }

        let selected_in_order: Vec<Id> = self
            .order
            .iter()
            .copied()
            .filter(|id| selected_set.contains(id))
            .collect();
        if selected_in_order.len() != selected_set.len() {
            return Err("Selection contains a layer missing from scene order".into());
        }

        // Longest common group prefix shared by all selected layers.
        let first_groups = &self.nodes[selected_in_order[0]].groups;
        let mut common_prefix_len = first_groups.len();
        for &id in &selected_in_order[1..] {
            let groups = &self.nodes[id].groups;
            let shared = first_groups
                .iter()
                .zip(groups.iter())
                .take_while(|(a, b)| a == b)
                .count();
            common_prefix_len = common_prefix_len.min(shared);
        }

        // If an entire shared ancestor group is selected, wrap it rather than nesting inside it.
        let mut insert_depth = common_prefix_len;
        for depth in 0..common_prefix_len {
            let gid = first_groups[depth].id.as_str();
            if self.group_members(gid).len() == selected_set.len() {
                insert_depth = depth;
                break;
            }
        }

        // Every child group starting at insert_depth must be fully selected (no partial-group splits).
        let mut checked_child_groups: HashSet<&str> = HashSet::new();
        for &id in &selected_in_order {
            let n = &self.nodes[id];
            if n.groups.len() >= MAX_GROUP_DEPTH {
                return Err(format!(
                    "Group nesting exceeds maximum depth ({MAX_GROUP_DEPTH})"
                ));
            }
            if let Some(child_group) = n.groups.get(insert_depth)
                && checked_child_groups.insert(child_group.id.as_str())
            {
                let all_selected = self
                    .group_members(&child_group.id)
                    .into_iter()
                    .all(|member| selected_set.contains(&member));
                if !all_selected {
                    return Err(
                        "Cannot group part of an existing group with layers outside it".into(),
                    );
                }
            }
        }

        let mut existing_ids: HashSet<String> = HashSet::new();
        let mut existing_names: HashSet<String> = HashSet::new();
        for n in self.nodes.values() {
            for g in &n.groups {
                existing_ids.insert(g.id.clone());
                existing_names.insert(g.name.clone());
            }
        }

        let mut id = new_group_id();
        while existing_ids.contains(&id) {
            id = new_group_id();
        }
        let mut index = 1usize;
        let name = loop {
            let candidate = format!("Group {index}");
            if !existing_names.contains(&candidate) {
                break candidate;
            }
            index += 1;
        };
        let group = Group { id, name };

        for id in selected_in_order {
            self.nodes[id].groups.insert(insert_depth, group.clone());
        }

        Ok(group)
    }

    pub fn ungroup(&mut self, group: &str) -> Result<Vec<Id>, String> {
        self.validate_groups()?;
        if !is_valid_group_id(group) {
            return Err("Invalid group identifier".into());
        }
        let members = self.group_members(group);
        if members.is_empty() {
            return Err(format!("Group '{group}' not found"));
        }
        for &id in &members {
            self.nodes[id].groups.retain(|g| g.id != group);
        }
        Ok(members)
    }

    fn validate_groups(&self) -> Result<(), String> {
        let mut seen_groups: std::collections::HashMap<&str, (Option<Id>, &[Group])> =
            std::collections::HashMap::new();
        for &id in &self.order {
            let n = self.nodes.get(id).ok_or("Missing layer")?;
            if n.groups.is_empty() {
                continue;
            }
            if n.is_frame() {
                return Err("Frames cannot belong to a group".into());
            }
            if n.groups.len() > MAX_GROUP_DEPTH {
                return Err(format!(
                    "Group nesting exceeds maximum depth ({MAX_GROUP_DEPTH})"
                ));
            }
            let mut local_ids = HashSet::with_capacity(n.groups.len());
            for (depth, g) in n.groups.iter().enumerate() {
                if !is_valid_group_id(&g.id) {
                    return Err("Invalid group identifier".into());
                }
                if !is_valid_group_name(&g.name) {
                    return Err("Invalid group label".into());
                }
                if !local_ids.insert(g.id.as_str()) {
                    return Err("Repeated group identifier in layer hierarchy".into());
                }
                let prefix = &n.groups[..=depth];
                if let Some(&(expected_parent, expected_prefix)) = seen_groups.get(g.id.as_str()) {
                    if expected_parent != n.parent || expected_prefix != prefix {
                        return Err("Inconsistent group hierarchy".into());
                    }
                } else {
                    seen_groups.insert(g.id.as_str(), (n.parent, prefix));
                }
            }
        }
        Ok(())
    }

    pub fn duplicate(&mut self, selection: &[Id]) -> Vec<Id> {
        let ids = self.scope(selection);
        let Some(b) = ids
            .iter()
            .map(|&i| self.nodes[i].bounds())
            .reduce(|a, b| a.union(b))
        else {
            return vec![];
        };
        let scoped_set: HashSet<Id> = ids.iter().copied().collect();
        let mut group_id_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut existing_group_ids: HashSet<String> = self
            .nodes
            .values()
            .flat_map(|n| n.groups.iter().map(|g| g.id.clone()))
            .collect();
        for &id in &ids {
            for g in &self.nodes[id].groups {
                if group_id_map.contains_key(&g.id) {
                    continue;
                }
                let all_members_selected = self
                    .group_members(&g.id)
                    .into_iter()
                    .all(|member| scoped_set.contains(&member));
                if all_members_selected {
                    let mut fresh = new_group_id();
                    while !existing_group_ids.insert(fresh.clone()) {
                        fresh = new_group_id();
                    }
                    group_id_map.insert(g.id.clone(), fresh);
                }
            }
        }
        let mut copies = std::collections::HashMap::new();
        let mut ordered = ids;
        ordered.sort_by_key(|id| !self.nodes[*id].is_frame());
        for id in ordered {
            let mut n = self.nodes[id].clone();
            n.uid = Some(new_node_uid());
            n.x += b.width() + 32.;
            if n.is_frame() {
                n.frame_title = Some(format!("{} copy", n.label()))
            }
            if let Some(parent) = n.parent {
                n.parent = copies.get(&parent).copied().or(Some(parent))
            }
            n.groups = n
                .groups
                .into_iter()
                .filter_map(|mut g| {
                    let new_id = group_id_map.get(&g.id)?;
                    g.id = new_id.clone();
                    Some(g)
                })
                .collect();
            let copy = self.add(n);
            copies.insert(id, copy);
        }
        selection
            .iter()
            .filter_map(|id| copies.get(id).copied())
            .collect()
    }
    /// Hydrates `frame` from legacy names, then clears dangling or non-frame `parent` links
    /// and `frame_title` on non-frames. Returns how many fixes it made. Cycles are left alone
    /// so [`Scene::validate`] still reports them.
    pub fn repair_frame_links(&mut self) -> usize {
        for n in self.nodes.values_mut() {
            n.frame |= n.name == "Frame";
        }
        let frames: HashSet<Id> = self
            .nodes
            .iter()
            .filter(|(_, n)| n.is_frame())
            .map(|(id, _)| id)
            .collect();
        let mut fixed = 0;
        for (id, n) in self.nodes.iter_mut() {
            if let Some(p) = n.parent
                && p != id
                && !frames.contains(&p)
            {
                n.parent = None;
                fixed += 1;
            }
            if !n.is_frame() && n.frame_title.is_some() {
                n.frame_title = None;
                fixed += 1;
            }
        }
        fixed
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.len() > MAX_SCENE_NODES {
            return Err(format!(
                "Scene exceeds maximum supported layer count ({MAX_SCENE_NODES})"
            ));
        }
        if self.project_id.len() != 32
            || !self
                .project_id
                .bytes()
                .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
        {
            return Err("Invalid project identifier".into());
        }
        crate::references::validate(&self.media_refs)?;
        if self.order.len() != self.nodes.len()
            || self.order.iter().collect::<HashSet<_>>().len() != self.order.len()
        {
            return Err("Invalid layer order".into());
        }
        for &id in &self.order {
            let n = self.nodes.get(id).ok_or("Missing layer")?;
            if let Some(p) = n.parent {
                let reason = match self.nodes.get(p) {
                    None => Some("dangling_parent"),
                    Some(node) if !node.is_frame() => Some("parent_not_frame"),
                    _ => None,
                };
                if let Some(reason) = reason {
                    return Err(frame_link_error(n, reason));
                }
                // Guard against cyclic or excessively deep frame nesting.
                let mut cur = Some(p);
                let mut depth = 0usize;
                while let Some(anc) = cur {
                    if anc == id || depth > MAX_GROUP_DEPTH {
                        return Err(format!(
                            "Cyclic or overly deep frame nesting: node {}",
                            n.uid_or_dash()
                        ));
                    }
                    depth += 1;
                    cur = self.nodes.get(anc).and_then(|node| node.parent);
                }
            }
            if !n.is_frame() && n.frame_title.is_some() {
                return Err(frame_link_error(n, "non_frame_title"));
            }
            if !n.opacity.is_finite() || !(0.0..=1.0).contains(&n.opacity) {
                return Err("Opacity must be between 0 and 1".into());
            }
            if !n.rotation_deg.is_finite() {
                return Err("Rotation must be finite".into());
            }
            if let Some(r) = n.corner_radius
                && (!r.is_finite() || !(0.0..=512.0).contains(&r))
            {
                return Err("Corner radius must be between 0 and 512 px".into());
            }
            if let Some(st) = &n.stroke
                && (!st.width.is_finite() || !(0.0..=256.0).contains(&st.width) || st.width <= 0.0)
            {
                return Err("Stroke width must be between 0 and 256 px".into());
            }
            if let Some(sh) = &n.shadow
                && (!sh.x.is_finite()
                    || !sh.y.is_finite()
                    || !sh.blur.is_finite()
                    || sh.blur < 0.0
                    || !sh.opacity.is_finite()
                    || !(0.0..=1.0).contains(&sh.opacity))
            {
                return Err("Invalid shadow parameters".into());
            }
            if !shader_params_finite(&n.shader_params) || !n.fills.iter().all(FillLayer::finite) {
                return Err("Shader parameters must be finite".into());
            }
            for ef in &n.effects {
                if !ef.opacity.is_finite() || !(0.0..=1.0).contains(&ef.opacity) {
                    return Err("Effect opacity must be between 0 and 1".into());
                }
                match &ef.kind {
                    EffectKind::DropShadow(sh) | EffectKind::InnerShadow(sh) => {
                        if !sh.x.is_finite()
                            || !(-4096.0..=4096.0).contains(&sh.x)
                            || !sh.y.is_finite()
                            || !(-4096.0..=4096.0).contains(&sh.y)
                            || !sh.blur.is_finite()
                            || !(0.0..=512.0).contains(&sh.blur)
                            || !sh.spread.is_finite()
                            || !(-512.0..=512.0).contains(&sh.spread)
                            || !sh.opacity.is_finite()
                            || !(0.0..=1.0).contains(&sh.opacity)
                        {
                            return Err("Invalid effect shadow parameters".into());
                        }
                    }
                    EffectKind::Blur { radius } => {
                        if !radius.is_finite() || !(0.0..=512.0).contains(radius) {
                            return Err("Effect blur radius must be between 0 and 512 px".into());
                        }
                    }
                    EffectKind::Shader { params, .. } => {
                        if !shader_params_finite(params) {
                            return Err("Effect shader parameters must be finite".into());
                        }
                    }
                }
            }
            if let Some(text) = &n.text {
                if n.is_frame() {
                    return Err("Frames cannot be text layers".into());
                }
                text.validate()?;
            }
            if let Some(flow) = n.flow {
                if !n.is_frame() {
                    return Err("Auto layout requires a frame".into());
                }
                flow.validate()?;
            }
            if let Some(g) = &n.gradient {
                g.validate()?;
            }
            for fill in &n.fills {
                if let FillKind::Gradient { ramp } = &fill.kind {
                    ramp.validate()?;
                }
            }
            if n.material.is_some() && !n.finish.flat() {
                return Err("Choose one material for the layer".into());
            }
            if let Some(deg) = n.light_deg
                && !deg.is_finite()
            {
                return Err("Light angle must be finite".into());
            }
            if let Some(gap) = n.clearance_px
                && (!gap.is_finite() || !(0.0..=512.0).contains(&gap))
            {
                return Err("Clearance must be between 0 and 512 px".into());
            }
            if !n.x.is_finite()
                || !n.y.is_finite()
                || !n.scale.is_finite()
                || n.scale <= 0.
                || !is_supported_blend(&n.blend)
                || !geometry::node_geometry_valid(n)
            {
                return Err("Invalid vector layer".into());
            }
        }
        self.validate_groups()?;
        crate::components::validate_components(self)?;
        Ok(())
    }

    /// An individual frame has an explicit crop, including transparent margins.
    /// Loose artwork and multi-frame canvases use their union.
    pub fn export_bounds(&self) -> Rect {
        if let Some(id) = self
            .order
            .iter()
            .copied()
            .find(|&id| self.nodes.get(id).is_some_and(|n| n.is_frame() && n.parent.is_none()))
            && self.scope(&[id]).len() == self.order.len()
        {
            return self.nodes[id].bounds();
        }
        self.order
            .iter()
            .filter_map(|&id| self.nodes.get(id))
            .map(Node::bounds)
            .filter(|r| r.is_finite())
            .reduce(|a, b| a.union(b))
            .unwrap_or(Rect::new(0., 0., 512., 512.))
    }
    /// Returns the active clipping mask sibling for `target_id`, if any.
    /// In Figma/Illustrator bottom-up order, a visible non-frame `is_mask` node clips all
    /// subsequent siblings inside the same `(parent, innermost group)` scope until the next mask.
    /// Reference for [`Self::active_masks_map`], which renderers use (one pass for all nodes).
    #[cfg(test)]
    pub fn active_mask_for(&self, target_id: Id) -> Option<Id> {
        let target = self.nodes.get(target_id)?;
        if target.is_frame() || target.is_mask {
            return None;
        }
        let target_group = target.groups.last().map(|g| g.id.as_str());
        let mut active: Option<Id> = None;
        for &id in &self.order {
            if id == target_id {
                return active;
            }
            let Some(n) = self.nodes.get(id) else {
                continue;
            };
            if n.hidden || n.is_frame() {
                continue;
            }
            if n.parent == target.parent && n.groups.last().map(|g| g.id.as_str()) == target_group {
                if n.is_mask {
                    active = Some(id);
                }
            }
        }
        None
    }

    /// Every node's [`Self::active_mask_for`] in one pass over `order`: the last visible mask
    /// seen in each `(parent, innermost group)` scope clips the nodes that follow it there.
    pub fn active_masks_map(&self) -> HashMap<Id, Id> {
        let mut current: HashMap<(Option<Id>, Option<&str>), Id> = HashMap::new();
        let mut out = HashMap::with_capacity(self.order.len());
        for &id in &self.order {
            let Some(n) = self.nodes.get(id) else {
                continue;
            };
            if n.is_frame() {
                continue;
            }
            let scope = (n.parent, n.groups.last().map(|g| g.id.as_str()));
            if !n.is_mask {
                if let Some(&mask) = current.get(&scope) {
                    out.insert(id, mask);
                }
            } else if !n.hidden {
                current.insert(scope, id);
            }
        }
        out
    }

    /// Per node, in O(N): whether an ancestor is hidden, and the chain of ancestor frames
    /// that clip their content (see [`AncestorIndex`]).
    pub fn ancestor_index(&self) -> AncestorIndex {
        let mut idx = AncestorIndex {
            hidden: slotmap::SecondaryMap::with_capacity(self.nodes.len()),
            clip_up: slotmap::SecondaryMap::with_capacity(self.nodes.len()),
        };
        let mut chain = Vec::new();
        for start in self.nodes.keys() {
            // Climb to the first resolved ancestor (or the root), then resolve top-down.
            let mut cur = Some(start);
            while let Some(id) = cur {
                if idx.hidden.contains_key(id) || chain.len() > ANCESTOR_DEPTH {
                    break;
                }
                chain.push(id);
                cur = self.nodes.get(id).and_then(|n| n.parent);
            }
            while let Some(id) = chain.pop() {
                let parent = self.nodes.get(id).and_then(|n| n.parent);
                let (hidden, clip) = match parent.and_then(|pid| self.nodes.get(pid).map(|p| (pid, p))) {
                    Some((pid, p)) => (
                        p.hidden || idx.hidden.get(pid).copied().unwrap_or(false),
                        if p.clip_content {
                            Some(pid)
                        } else {
                            idx.clip_up.get(pid).copied().flatten()
                        },
                    ),
                    None => (false, None),
                };
                idx.hidden.insert(id, hidden);
                idx.clip_up.insert(id, clip);
            }
        }
        idx
    }

    pub fn svg(&self, p: &crate::pack::Palette) -> String {
        self.svg_in(p, self.export_bounds())
    }
    pub fn svg_in(&self, p: &crate::pack::Palette, bounds: Rect) -> String {
        self.svg_in_order(&self.order, p, bounds)
    }
    pub fn svg_scope(&self, chosen: &[Id], p: &crate::pack::Palette, bounds: Rect) -> String {
        let scoped = self.scope(chosen);
        self.svg_in_order(&scoped, p, bounds)
    }
    pub fn svg_in_order(&self, order: &[Id], p: &crate::pack::Palette, bounds: Rect) -> String {
        let round4 = |v: f64| {
            let r = (v * 10_000.0).round() / 10_000.0;
            if r == 0.0 { 0.0 } else { r }
        };
        let vx = round4(bounds.x0);
        let vy = round4(bounds.y0);
        let vw = round4(bounds.width().max(1.));
        let vh = round4(bounds.height().max(1.));
        let mut out = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="{vx} {vy} {vw} {vh}" fill="none">"#,
        );
        let has_defs = order.iter().any(|&id| {
            self.nodes
                .get(id)
                .is_some_and(|n| {
                    n.gradient.is_some()
                        || (!n.hidden && (n.is_mask || n.active_mesh().is_some()))
                })
        });
        let mut mask_defs: std::collections::HashMap<Id, String> = std::collections::HashMap::new();
        let active_masks = self.active_masks_map();
        let ancestors = self.ancestor_index();
        if has_defs {
            out.push_str("<defs>");
            for (i, &id) in order.iter().enumerate() {
                if let Some(n) = self.nodes.get(id) {
                    if let Some(g) = &n.gradient {
                        out.push_str(&g.svg(p, n.bounds(), &format!("atomic-g{i}")));
                    }
                    if !n.hidden && n.is_mask {
                        let cid = format!("atomic-mask-{i}");
                        let md = n.path().to_svg();
                        out.push_str(&format!(r#"<clipPath id="{cid}"><path d="{md}"/></clipPath>"#));
                        mask_defs.insert(id, cid);
                    }
                    if !n.hidden && n.active_mesh().is_some() {
                        let md = crate::vector::bezpath_to_clean_svg(&n.path());
                        out.push_str(&format!(
                            r#"<clipPath id="atomic-mesh-clip-{i}"><path d="{md}"/></clipPath>"#
                        ));
                    }
                }
            }
            out.push_str("</defs>");
        }
        let mut open_counts: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        let mut first_open_order: Vec<&str> = Vec::new();
        {
            let mut open_groups: Vec<&Group> = Vec::new();
            for &id in order {
                let Some(n) = self.nodes.get(id) else {
                    continue;
                };
                let common = open_groups
                    .iter()
                    .copied()
                    .zip(n.groups.iter())
                    .take_while(|(a, b)| a == b)
                    .count();
                open_groups.truncate(common);
                for g in &n.groups[common..] {
                    let count = open_counts.entry(g.id.as_str()).or_insert(0);
                    if *count == 0 {
                        first_open_order.push(g.id.as_str());
                    }
                    *count += 1;
                    open_groups.push(g);
                }
            }
        }
        let mut split_group_indices: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        for gid in first_open_order {
            if open_counts.get(gid).copied().unwrap_or(0) > 1 {
                let next_idx = split_group_indices.len() + 1;
                split_group_indices.insert(gid, next_idx);
            }
        }
        let mut open_groups: Vec<&Group> = Vec::new();
        for (i, &id) in order.iter().enumerate() {
            let Some(n) = self.nodes.get(id) else {
                continue;
            };
            if n.hidden || ancestors.ancestor_hidden(id) {
                continue;
            }
            let common = open_groups
                .iter()
                .copied()
                .zip(n.groups.iter())
                .take_while(|(a, b)| a == b)
                .count();
            while open_groups.len() > common {
                open_groups.pop();
                out.push_str("</g>");
            }
            for g in &n.groups[common..] {
                let gname = xml_escape_attr(&g.name);
                if let Some(&split_idx) = split_group_indices.get(g.id.as_str()) {
                    out.push_str(&format!(
                        r#"<g data-name="{gname}" data-atomic-group="{split_idx}">"#
                    ));
                } else {
                    out.push_str(&format!(r#"<g data-name="{gname}">"#));
                }
                open_groups.push(g);
            }
            let (fill, fill_opacity) = if !n.fills.is_empty() {
                let top_vis = n.fills.iter().rev().find(|l| {
                    l.visible
                        && l.opacity > 0.001
                        && matches!(l.kind, FillKind::Solid { .. } | FillKind::Gradient { .. })
                });
                match top_vis {
                    Some(fl) => match &fl.kind {
                        FillKind::Gradient { .. } => {
                            (format!("url(#atomic-g{i})"), fl.opacity.clamp(0.0, 1.0))
                        }
                        FillKind::Solid { color } if !is_no_fill(color) => (
                            resolve_palette_fill(color, p),
                            fl.opacity.clamp(0.0, 1.0),
                        ),
                        _ => ("none".into(), 1.0),
                    },
                    None => ("none".into(), 1.0),
                }
            } else if n.gradient.is_some() {
                (format!("url(#atomic-g{i})"), 1.0)
            } else if !is_no_fill(&n.fill) {
                (resolve_palette_fill(&n.fill, p), 1.0)
            } else {
                ("none".into(), 1.0)
            };
            let blend = if is_supported_blend(&n.blend) {
                n.blend.as_str()
            } else {
                "normal"
            };
            let mut top_stroke: Option<(String, f64, f64)> = None;
            n.visit_visible_strokes(|sc_tok, w, op, _| {
                top_stroke = Some((sc_tok.to_owned(), w, op));
            });
            crate::output::vector_shadows(self, order, id, p, |path, width, [r,g,b,a]| {
                let d = crate::vector::bezpath_to_clean_svg(path);
                let color = format!("#{r:02x}{g:02x}{b:02x}");
                let paint = if width > 0. {
                    format!(r#"fill="none" stroke="{color}" stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round""#)
                } else { format!(r#"fill="{color}""#) };
                let mask = active_masks.get(&id).and_then(|m|mask_defs.get(m))
                    .map(|cid| format!(r#" clip-path="url(#{cid})""#)).unwrap_or_default();
                out.push_str(&format!(r#"<path {paint} opacity="{:.5}"{mask} d="{d}"/>"#, f64::from(a)/255.));
            });
            // Skip transparent/unfilled, unstroked Frame containers while preserving viewBox from bounds.
            let mesh = n.active_mesh();
            if n.is_frame() && fill == "none" && top_stroke.is_none() && mesh.is_none() {
                continue;
            }
            let d = crate::vector::bezpath_to_clean_svg(&n.trimmed_path());
            let mut extra_attrs = String::new();
            if (n.opacity - 1.0).abs() > 1e-4 {
                extra_attrs.push_str(&format!(r#" opacity="{:.3}""#, n.opacity));
            }
            if fill != "none" && (fill_opacity - 1.0).abs() > 1e-4 {
                extra_attrs.push_str(&format!(r#" fill-opacity="{:.3}""#, fill_opacity));
            }
            if let Some((sc_tok, w, sop)) = top_stroke {
                let sc = resolve_palette_fill(&sc_tok, p);
                extra_attrs.push_str(&format!(
                    r#" stroke="{sc}" stroke-width="{}""#,
                    clean_zero(w)
                ));
                if (sop - 1.0).abs() > 1e-4 {
                    extra_attrs.push_str(&format!(r#" stroke-opacity="{:.3}""#, sop));
                }
            }
            if let Some(mask_id) = active_masks.get(&id)
                && let Some(cid) = mask_defs.get(mask_id)
            {
                extra_attrs.push_str(&format!(r#" clip-path="url(#{cid})""#));
            }
            let style_attr = if blend == "normal" {
                String::new()
            } else {
                format!(r#" style="mix-blend-mode:{blend}""#)
            };
            if let Some(mesh) = mesh {
                out.push_str(&mesh_svg_group(n, mesh, i, p, &fill, fill_opacity, &d, &extra_attrs, &style_attr));
            } else if n.name.is_empty() {
                out.push_str(&format!(
                    r#"<path fill="{fill}"{extra_attrs}{style_attr} d="{d}"/>"#
                ));
            } else {
                let name = xml_escape_attr(&n.name);
                out.push_str(&format!(
                    r#"<path data-name="{name}" fill="{fill}"{extra_attrs}{style_attr} d="{d}"/>"#
                ));
            }
        }
        while open_groups.pop().is_some() {
            out.push_str("</g>");
        }
        out.push_str("</svg>");
        out
    }

    pub fn import(&mut self, src: &str) -> Result<Id, String> {
        self.import_with_options(src, false)
    }

    pub fn import_with_options(
        &mut self,
        src: &str,
        preserve_strokes: bool,
    ) -> Result<Id, String> {
        self.import_with_options_internal(src, preserve_strokes, false)
    }

    fn import_nodes_internal(
        &self,
        src: &str,
        preserve_strokes: bool,
        lenient_gradients: bool,
    ) -> Result<Vec<(Node, bool)>, String> {
        if src.len() > MAX_SVG_IMPORT_BYTES {
            return Err("SVG exceeds maximum supported size (8 MiB)".into());
        }
        let doc = roxmltree::Document::parse_with_options(
            src,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: MAX_SVG_NODES,
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?;
        let root = doc.root_element();
        if !root.has_tag_name("svg") {
            return Err("Expected an SVG document".into());
        }
        let gradient_defs = collect_gradient_defs(root, lenient_gradients)?;
        let mut batch = Vec::new();
        let mut budget = ImportBudget::new();
        let mut group_stack = Vec::new();
        let existing_group_ids: HashSet<String> = self
            .nodes
            .values()
            .flat_map(|n| n.groups.iter().map(|g| g.id.clone()))
            .collect();
        let mut group_registry = ImportGroupRegistry::new(existing_group_ids);
        let mut visited_elements = 0usize;
        visit_element(
            root,
            Affine::IDENTITY,
            &StyleState::default(),
            &gradient_defs,
            &mut group_stack,
            &mut group_registry,
            &mut batch,
            &mut budget,
            &mut visited_elements,
            0,
            true,
            preserve_strokes,
            lenient_gradients,
        )?;
        if batch.is_empty() {
            return Err("No filled shapes or strokes found in SVG".into());
        }
        Ok(batch)
    }

    fn import_with_options_internal(
        &mut self,
        src: &str,
        preserve_strokes: bool,
        lenient_gradients: bool,
    ) -> Result<Id, String> {
        let batch = self.import_nodes_internal(src, preserve_strokes, lenient_gradients)?;
        batch
            .into_iter()
            .map(|(n, _)| self.add(n))
            .last()
            .ok_or_else(|| "No filled shapes or strokes found in SVG".into())
    }

    /// Lenient SVG / Figma clipboard importer:
    /// - Extracts `<svg ...>...</svg>` even when wrapped in Figma HTML clipboard metadata
    /// - Converts `<clipPath>` groups into native Atomic `is_mask: true` sibling masks
    /// - Preserves element `opacity` / `fill-opacity` onto `Node.opacity`
    /// - Gracefully ignores unsupported `filter` / `backdrop-filter` / `vector-effect` attributes
    /// - Accepts standard Illustrator/Figma sRGB / omitted-`color-interpolation` gradients
    /// - Optionally snaps raw hex fills/strokes within RGB distance `<= 18` to `style.json` palette tokens
    pub fn import_figma_or_svg(
        &mut self,
        raw_input: &str,
        palette: Option<&crate::pack::Palette>,
        snap_tokens: bool,
    ) -> Result<(Vec<Id>, usize), String> {
        self.import_figma_or_svg_with_opts(raw_input, palette, snap_tokens, false)
    }

    pub fn import_figma_or_svg_with_opts(
        &mut self,
        raw_input: &str,
        palette: Option<&crate::pack::Palette>,
        snap_tokens: bool,
        preserve_strokes: bool,
    ) -> Result<(Vec<Id>, usize), String> {
        self.import_figma_or_svg_with_gradient_mode(
            raw_input,
            palette,
            snap_tokens,
            preserve_strokes,
            true,
        )
    }

    pub fn import_figma_or_svg_with_gradient_mode(
        &mut self,
        raw_input: &str,
        palette: Option<&crate::pack::Palette>,
        snap_tokens: bool,
        preserve_strokes: bool,
        allow_srgb_gradients: bool,
    ) -> Result<(Vec<Id>, usize), String> {
        self.import_figma_or_svg_with_options(
            raw_input,
            palette,
            snap_tokens,
            preserve_strokes,
            allow_srgb_gradients,
            false,
        )
    }

    pub fn import_figma_or_svg_with_options(
        &mut self,
        raw_input: &str,
        palette: Option<&crate::pack::Palette>,
        snap_tokens: bool,
        preserve_strokes: bool,
        allow_srgb_gradients: bool,
        strip_backdrop: bool,
    ) -> Result<(Vec<Id>, usize), String> {
        if raw_input.len() > MAX_SVG_IMPORT_BYTES {
            return Err("SVG exceeds maximum supported size (8 MiB)".into());
        }
        let svg = extract_embedded_svg(raw_input)
            .ok_or_else(|| "Expected an SVG document or Figma SVG clipboard".to_owned())?;
        if svg.len() > MAX_SVG_IMPORT_BYTES {
            return Err("SVG exceeds maximum supported size (8 MiB)".into());
        }
        let doc = roxmltree::Document::parse_with_options(
            svg,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                nodes_limit: MAX_SVG_NODES,
                ..Default::default()
            },
        )
        .map_err(|e| format!("Invalid SVG: {e}"))?;
        let root = doc.root_element();
        if !root.has_tag_name("svg") {
            return Err("Expected an SVG document".into());
        }
        let viewbox = parse_svg_viewbox(root);

        // Fast-path: if strict `import_nodes_internal()` succeeds and no clipPath/opacity work is needed, use it directly.
        let temp = Scene::default();
        if let Ok(mut nodes) = temp.import_nodes_internal(svg, preserve_strokes, false)
            && !nodes.is_empty()
        {
            if strip_backdrop && let Some((_, _, vw, vh)) = viewbox {
                strip_leading_backdrop_rects(&mut nodes, vw, vh);
            }
            let mut snapped = 0usize;
            let mut ids = Vec::with_capacity(nodes.len());
            for (mut node, _) in nodes {
                if snap_tokens && let Some(pal) = palette {
                    snapped += snap_node_colors_to_palette(&mut node, pal);
                }
                ids.push(self.add(node));
            }
            return Ok((ids, snapped));
        }

        // Lenient Figma/Illustrator pass: collect <clipPath> definitions & sanitize unsupported attrs.
        let mut clip_paths: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        for node in doc.descendants() {
            if node.is_element()
                && node.has_tag_name("clipPath")
                && let Some(cid) = node.attribute("id")
            {
                let mut shapes = Vec::new();
                for ch in node.children().filter(|c| c.is_element()) {
                    if let Some(d) = svg_shape_to_d(ch) {
                        shapes.push(d);
                    }
                }
                if !shapes.is_empty() {
                    clip_paths.insert(cid.to_owned(), shapes);
                }
            }
        }

        // Rebuild sanitized SVG stripping filter/mask/clip-path/opacity attrs while tagging each
        // element with a stable `data-atomic-op` / `data-atomic-clip` breadcrumb via `data-name`
        // so strict `Scene::import` parses geometry, transforms, gradients, and groups accurately.
        let mut opacity_map: std::collections::HashMap<String, f64> = std::collections::HashMap::new();
        let mut clip_ref_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut counter = 0usize;
        let mut visited_elements = 0usize;
        let sanitized = rewrite_figma_svg_element(
            root,
            1.0,
            None,
            &mut counter,
            &mut visited_elements,
            0,
            &mut opacity_map,
            &mut clip_ref_map,
        )?;

        let staged = Scene::default();
        let mut nodes =
            staged.import_nodes_internal(&sanitized, preserve_strokes, allow_srgb_gradients)?;
        if nodes.is_empty() {
            return Err("No vector shapes found in pasted SVG".into());
        }
        for (node, _) in &mut nodes {
            if let Some(&op) = opacity_map.get(&node.name) {
                node.opacity = op.clamp(0.0, 1.0);
            }
        }
        if strip_backdrop && let Some((_, _, vw, vh)) = viewbox {
            strip_leading_backdrop_rects(&mut nodes, vw, vh);
        }

        let mut snapped = 0usize;
        let mut ids = Vec::new();
        let mut emitted_clip_keys: std::collections::HashSet<(Option<String>, String)> =
            std::collections::HashSet::new();
        for (mut node, _) in nodes {
            let tag = node.name.clone();
            if let Some(clip_id) = clip_ref_map.get(&tag)
                && let Some(mask_ds) = clip_paths.get(clip_id)
            {
                let grp_key = node.groups.last().map(|g| g.id.clone());
                if emitted_clip_keys.insert((grp_key, clip_id.clone())) {
                    for md in mask_ds {
                        if let Ok(bp) = BezPath::from_svg(md) {
                            let bb = bp.bounding_box();
                            if bb.width() > 0.01 && bb.height() > 0.01 {
                                let mut mnode = Node::new(&format!("Clip ({clip_id})"), bb.x0, bb.y0);
                                mnode.d = (Affine::translate((-bb.x0, -bb.y0)) * bp).to_svg();
                                mnode.fill = "surface".into();
                                mnode.is_mask = true;
                                mnode.groups = node.groups.clone();
                                ids.push(self.add(mnode));
                            }
                        }
                    }
                }
            }
            if let Some(clean_name) = tag.split("__aop_").next() {
                node.name = if clean_name.is_empty() {
                    "Vector".into()
                } else {
                    clean_name.to_owned()
                };
            }
            if snap_tokens && let Some(pal) = palette {
                snapped += snap_node_colors_to_palette(&mut node, pal);
            }
            ids.push(self.add(node));
        }
        Ok((ids, snapped))
    }
}

fn extract_embedded_svg(src: &str) -> Option<&str> {
    let start = src.find("<svg")?;
    let end = src[start..].rfind("</svg>")?;
    Some(&src[start..start + end + 6])
}

fn snap_hex_to_palette(hex: &str, palette: &crate::pack::Palette) -> Option<&'static str> {
    let [r, g, b] = crate::pack::parse_hex(hex)?;
    let mut best: Option<(&'static str, f64)> = None;
    for key in crate::pack::REQUIRED_PALETTE {
        if let Some(tok_hex) = palette.get(key)
            && let Some([tr, tg, tb]) = crate::pack::parse_hex(tok_hex)
        {
            let dr = f64::from(r) - f64::from(tr);
            let dg = f64::from(g) - f64::from(tg);
            let db = f64::from(b) - f64::from(tb);
            let dist = (dr * dr + dg * dg + db * db).sqrt();
            if dist <= 18.0 && best.is_none_or(|(_, bd)| dist < bd) {
                best = Some((key, dist));
            }
        }
    }
    best.map(|(k, _)| k)
}

fn parse_svg_viewbox(root: roxmltree::Node<'_, '_>) -> Option<(f64, f64, f64, f64)> {
    if let Some(vb) = root.attribute("viewBox") {
        let nums: Vec<f64> = vb
            .split(|c: char| c.is_ascii_whitespace() || c == ',')
            .filter(|s| !s.is_empty())
            .filter_map(|s| s.parse::<f64>().ok())
            .collect();
        if nums.len() == 4
            && nums.iter().all(|v| v.is_finite())
            && nums[2] > 0.0
            && nums[3] > 0.0
        {
            return Some((nums[0], nums[1], nums[2], nums[3]));
        }
    }
    let parse_dim = |s: &str| -> Option<f64> {
        s.trim()
            .trim_end_matches("px")
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v > 0.0)
    };
    let w = root.attribute("width").and_then(parse_dim)?;
    let h = root.attribute("height").and_then(parse_dim)?;
    Some((0.0, 0.0, w, h))
}

fn is_opaque_full_viewbox_backdrop(node: &Node, vw: f64, vh: f64) -> bool {
    if node.is_mask || node.opacity < 0.95 {
        return false;
    }
    let fill = node.fill.trim();
    let has_fill = (!fill.is_empty()
        && !fill.eq_ignore_ascii_case("none")
        && !fill.eq_ignore_ascii_case("transparent"))
        || node.gradient.is_some();
    if !has_fill {
        return false;
    }
    let b = node.bounds();
    b.width() >= vw * 0.95 && b.height() >= vh * 0.95
}

fn strip_leading_backdrop_rects(nodes: &mut Vec<(Node, bool)>, vw: f64, vh: f64) {
    let mut drop_count = 0usize;
    while drop_count + 1 < nodes.len() {
        let (ref node, is_rect) = nodes[drop_count];
        if is_rect && is_opaque_full_viewbox_backdrop(node, vw, vh) {
            drop_count += 1;
        } else {
            break;
        }
    }
    if drop_count > 0 {
        nodes.drain(0..drop_count);
    }
}

fn snap_node_colors_to_palette(node: &mut Node, palette: &crate::pack::Palette) -> usize {
    let mut count = 0usize;
    if node.fill.starts_with('#')
        && let Some(tok) = snap_hex_to_palette(&node.fill, palette)
    {
        node.fill = tok.into();
        count += 1;
    }
    if let Some(st) = node.stroke.as_mut()
        && st.color.starts_with('#')
        && let Some(tok) = snap_hex_to_palette(&st.color, palette)
    {
        st.color = tok.into();
        count += 1;
    }
    if let Some(grad) = node.gradient.as_mut() {
        for stop in &mut grad.stops {
            if stop.color.starts_with('#')
                && let Some(tok) = snap_hex_to_palette(&stop.color, palette)
            {
                stop.color = tok.into();
                count += 1;
            }
        }
    }
    count
}

fn svg_shape_to_d(el: roxmltree::Node<'_, '_>) -> Option<String> {
    match el.tag_name().name() {
        "path" => el.attribute("d").map(str::to_owned),
        "rect" => {
            let x: f64 = el.attribute("x").and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let y: f64 = el.attribute("y").and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let w: f64 = el.attribute("width").and_then(|v| v.parse().ok())?;
            let h: f64 = el.attribute("height").and_then(|v| v.parse().ok())?;
            if w <= 0.0 || h <= 0.0 {
                return None;
            }
            Some(format!("M{x} {y}H{}V{}H{x}Z", x + w, y + h))
        }
        "circle" => {
            let cx: f64 = el.attribute("cx").and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let cy: f64 = el.attribute("cy").and_then(|v| v.parse().ok()).unwrap_or(0.0);
            let r: f64 = el.attribute("r").and_then(|v| v.parse().ok())?;
            if r <= 0.0 {
                return None;
            }
            Some(Circle::new((cx, cy), r).to_path(0.05).to_svg())
        }
        _ => None,
    }
}

fn parse_url_ref(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let inner = trimmed.strip_prefix("url(")?.strip_suffix(')')?.trim();
    let unquoted = inner.trim_matches(['"', '\'']);
    unquoted.strip_prefix('#').map(str::to_owned)
}

fn rewrite_figma_svg_element(
    node: roxmltree::Node<'_, '_>,
    inherited_opacity: f64,
    inherited_clip: Option<&str>,
    counter: &mut usize,
    visited_elements: &mut usize,
    depth: usize,
    opacity_map: &mut std::collections::HashMap<String, f64>,
    clip_ref_map: &mut std::collections::HashMap<String, String>,
) -> Result<String, String> {
    let tag = node.tag_name().name();
    if (tag == "g" && depth > MAX_GROUP_DEPTH) || depth > MAX_GROUP_DEPTH + 1 {
        return Err(format!(
            "SVG element nesting exceeds maximum supported depth ({MAX_GROUP_DEPTH})"
        ));
    }
    *visited_elements = visited_elements.saturating_add(1);
    if *visited_elements > MAX_SVG_NODES as usize {
        return Err(format!(
            "SVG exceeds maximum supported element count ({MAX_SVG_NODES})"
        ));
    }
    if matches!(tag, "clipPath" | "filter" | "mask" | "metadata" | "title" | "desc") {
        return Ok(String::new());
    }
    let own_op = node
        .attribute("opacity")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);
    let fill_op = node
        .attribute("fill-opacity")
        .and_then(|v| v.trim().parse::<f64>().ok())
        .unwrap_or(1.0)
        .clamp(0.0, 1.0);
    let eff_op = (inherited_opacity * own_op * fill_op).clamp(0.0, 1.0);
    let own_clip = node.attribute("clip-path").and_then(parse_url_ref);
    let active_clip = own_clip.as_deref().or(inherited_clip);

    let is_shape = matches!(tag, "path" | "rect" | "circle" | "ellipse" | "polygon" | "polyline" | "line");
    let mut out = String::new();
    out.push('<');
    out.push_str(tag);

    let mut tagged_name: Option<String> = None;
    if is_shape {
        *counter += 1;
        let base = node
            .attribute("data-name")
            .or_else(|| node.attribute("id"))
            .unwrap_or(tag);
        let key = format!("{base}__aop_{}", *counter);
        if (eff_op - 1.0).abs() > 1e-3 {
            opacity_map.insert(key.clone(), eff_op);
        }
        if let Some(cid) = active_clip {
            clip_ref_map.insert(key.clone(), cid.to_owned());
        }
        tagged_name = Some(key);
    }

    for attr in node.attributes() {
        let name = attr.name();
        if matches!(
            name,
            "clip-path"
                | "clip"
                | "mask"
                | "filter"
                | "backdrop-filter"
                | "vector-effect"
                | "opacity"
                | "fill-opacity"
                | "stroke-opacity"
                | "marker"
                | "marker-start"
                | "marker-mid"
                | "marker-end"
        ) {
            continue;
        }
        if name == "data-name" && tagged_name.is_some() {
            continue;
        }
        let val = if name == "style" {
            attr.value()
                .split(';')
                .filter(|decl| {
                    let k = decl.split(':').next().unwrap_or("").trim().to_ascii_lowercase();
                    !matches!(
                        k.as_str(),
                        "opacity"
                            | "fill-opacity"
                            | "stroke-opacity"
                            | "clip-path"
                            | "mask"
                            | "filter"
                            | "backdrop-filter"
                            | "vector-effect"
                    )
                })
                .collect::<Vec<_>>()
                .join(";")
        } else {
            attr.value().to_owned()
        };
        if name == "style" && val.trim().is_empty() {
            continue;
        }
        out.push(' ');
        out.push_str(name);
        out.push_str("=\"");
        out.push_str(&xml_escape_attr(&val));
        out.push('"');
    }
    if let Some(tname) = tagged_name {
        out.push_str(" data-name=\"");
        out.push_str(&xml_escape_attr(&tname));
        out.push('"');
    }

    let child_els: Vec<_> = node.children().filter(|c| c.is_element()).collect();
    if child_els.is_empty() {
        out.push_str("/>");
    } else {
        out.push('>');
        for ch in child_els {
            out.push_str(&rewrite_figma_svg_element(
                ch,
                eff_op,
                active_clip,
                counter,
                visited_elements,
                depth + 1,
                opacity_map,
                clip_ref_map,
            )?);
        }
        out.push_str("</");
        out.push_str(tag);
        out.push('>');
    }
    Ok(out)
}

const MAX_GROUP_DEPTH: usize = 16;
const MAX_SVG_IMPORT_BYTES: usize = 8 * 1024 * 1024;
const MAX_SVG_NODES: u32 = 10_000;
const MAX_SCENE_NODES: usize = 50_000;

impl ShaderParams {
    pub(crate) fn finite(&self) -> bool {
        shader_params_finite(self)
    }
}

impl FillLayer {
    pub(crate) fn finite(&self) -> bool {
        self.opacity.is_finite()
            && match &self.kind {
                FillKind::Shader { params, .. } => params.finite(),
                _ => true,
            }
    }
}

fn shader_params_finite(p: &ShaderParams) -> bool {
    p.scale.is_finite()
        && p.contrast.is_finite()
        && p.intensity.is_finite()
        && p.angle_deg.is_finite()
        && p.grain.is_finite()
        && p.speed.is_finite()
        && p.mask_threshold.is_finite()
        && p.mask_softness.is_finite()
        && p.phase.is_finite()
}

/// `Broken frame relationship` with the node's uid and a reason code, so telemetry can say
/// which layer broke and why.
pub fn frame_link_error(n: &Node, reason: &str) -> String {
    format!("Broken frame relationship: node {} ({reason})", n.uid_or_dash())
}
const SVG_NS: &str = "http://www.w3.org/2000/svg";
const SHAPE_TOLERANCE: f64 = 0.01;
const STROKE_TOLERANCE: f64 = 0.025;
const MAX_MITER_LIMIT: f64 = 1000.0;
const MAX_STROKE_INPUT_ELEMENTS: usize = 16_384;
const MAX_STROKE_OUTPUT_ELEMENTS: usize = 65_536;
const MAX_TOTAL_IMPORT_ELEMENTS: usize = 200_000;

pub(crate) fn new_group_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

fn is_valid_group_id(id: &str) -> bool {
    !id.is_empty() && id.trim() == id && !id.chars().any(char::is_control)
}

fn is_valid_group_name(name: &str) -> bool {
    !name.trim().is_empty() && !name.chars().any(char::is_control)
}

fn svg_group_name(el: roxmltree::Node<'_, '_>) -> Option<String> {
    [
        el.attribute("data-name"),
        el.attribute("id"),
        el.attribute(("http://www.inkscape.org/namespaces/inkscape", "label")),
    ]
    .into_iter()
    .flatten()
    .map(str::trim)
    .find(|s| !s.is_empty() && !s.chars().any(char::is_control))
    .map(str::to_string)
}

fn parse_atomic_group_key(el: roxmltree::Node<'_, '_>) -> Result<Option<usize>, String> {
    let Some(raw) = el.attribute("data-atomic-group") else {
        return Ok(None);
    };
    if raw.is_empty() || raw.starts_with('0') || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("Invalid data-atomic-group value '{raw}'"));
    }
    let key = raw
        .parse::<usize>()
        .map_err(|_| format!("Invalid data-atomic-group value '{raw}'"))?;
    if key == 0 {
        return Err(format!("Invalid data-atomic-group value '{raw}'"));
    }
    Ok(Some(key))
}

struct RegisteredImportGroup {
    group: Group,
    parent_prefix: Vec<Group>,
}

struct ImportGroupRegistry {
    by_key: std::collections::HashMap<usize, RegisteredImportGroup>,
    existing_ids: HashSet<String>,
}

impl ImportGroupRegistry {
    fn new(existing_ids: HashSet<String>) -> Self {
        Self {
            by_key: std::collections::HashMap::new(),
            existing_ids,
        }
    }

    fn alloc_id(&mut self) -> String {
        let mut id = new_group_id();
        while !self.existing_ids.insert(id.clone()) {
            id = new_group_id();
        }
        id
    }

    fn enter_group(
        &mut self,
        key: Option<usize>,
        name: String,
        group_stack: &[Group],
    ) -> Result<Group, String> {
        if group_stack.len() >= MAX_GROUP_DEPTH {
            return Err(format!(
                "SVG group nesting exceeds maximum supported depth ({MAX_GROUP_DEPTH})"
            ));
        }
        let Some(key) = key else {
            return Ok(Group {
                id: self.alloc_id(),
                name,
            });
        };
        if let Some(reg) = self.by_key.get(&key) {
            if group_stack.iter().any(|g| g.id == reg.group.id) {
                return Err(format!(
                    "Cycle detected in data-atomic-group=\"{key}\" hierarchy"
                ));
            }
            if reg.group.name != name {
                return Err(format!(
                    "Conflicting group name for data-atomic-group=\"{key}\""
                ));
            }
            if reg.parent_prefix != group_stack {
                return Err(format!(
                    "Conflicting group hierarchy for data-atomic-group=\"{key}\""
                ));
            }
            return Ok(reg.group.clone());
        }
        let group = Group {
            id: self.alloc_id(),
            name,
        };
        self.by_key.insert(
            key,
            RegisteredImportGroup {
                group: group.clone(),
                parent_prefix: group_stack.to_vec(),
            },
        );
        Ok(group)
    }
}

pub(crate) fn is_supported_blend(blend: &str) -> bool {
    matches!(
        blend,
        "normal" | "multiply" | "screen" | "lighten" | "overlay" | "soft-light"
    )
}

fn clean_zero(v: f64) -> f64 {
    if v == 0.0 { 0.0 } else { v }
}

fn resolve_palette_fill(fill: &str, palette: &crate::pack::Palette) -> String {
    let raw = palette.get(fill).unwrap_or(fill);
    if let Some(rgb) = crate::pack::parse_hex(raw) {
        return crate::pack::to_hex(rgb);
    }
    if let Ok(PaintValue::Rgb(rgb)) = parse_paint_spec(raw) {
        return crate::pack::to_hex(rgb);
    }
    crate::pack::to_hex([0, 0, 0])
}

/// One mesh-filled node as SVG: a group carrying the node's name, opacity, blend and mask, holding
/// the solid or gradient base (if any), the mesh as a PNG image clipped to the node's outline
/// (`atomic-mesh-clip-{i}` in `<defs>`), then the stroke on top.
#[allow(clippy::too_many_arguments)]
fn mesh_svg_group(
    n: &Node,
    mesh: &crate::mesh::MeshGradient,
    i: usize,
    p: &crate::pack::Palette,
    fill: &str,
    fill_opacity: f64,
    d: &str,
    extra_attrs: &str,
    style_attr: &str,
) -> String {
    // `extra_attrs` holds opacity, fill-opacity, stroke and mask attributes in that order; split
    // the group-level ones (opacity, clip-path) from the per-child ones.
    let attr = |name: &str| -> String {
        let key = format!(" {name}=\"");
        extra_attrs
            .find(&key)
            .and_then(|s| {
                let rest = &extra_attrs[s + key.len()..];
                rest.find('"').map(|e| format!("{key}{}\"", &rest[..e]))
            })
            .unwrap_or_default()
    };
    let name = if n.name.is_empty() {
        String::new()
    } else {
        format!(r#" data-name="{}""#, xml_escape_attr(&n.name))
    };
    let mut out = format!(
        "<g{name}{}{}{style_attr}>",
        attr("opacity"),
        attr("clip-path")
    );
    if fill != "none" {
        let fo = if (fill_opacity - 1.0).abs() > 1e-4 {
            format!(r#" fill-opacity="{fill_opacity:.3}""#)
        } else {
            String::new()
        };
        out.push_str(&format!(r#"<path fill="{fill}"{fo} d="{d}"/>"#));
    }
    let b = n.bounds();
    let (iw, ih) = crate::mesh::MeshGradient::raster_size(b.width(), b.height(), 2.0);
    if let Ok(uri) = mesh.to_png_data_uri(p, iw, ih) {
        let layer_opacity = n.active_mesh_opacity();
        let op = if (layer_opacity - 1.0).abs() > 1e-4 {
            format!(r#" opacity="{layer_opacity:.3}""#)
        } else {
            String::new()
        };
        out.push_str(&format!(
            r#"<image href="{uri}" x="{}" y="{}" width="{}" height="{}" preserveAspectRatio="none" clip-path="url(#atomic-mesh-clip-{i})"{op}/>"#,
            clean_zero(b.x0),
            clean_zero(b.y0),
            clean_zero(b.width()),
            clean_zero(b.height()),
        ));
    }
    let stroke = format!("{}{}{}", attr("stroke"), attr("stroke-width"), attr("stroke-opacity"));
    if !stroke.is_empty() {
        out.push_str(&format!(r#"<path fill="none"{stroke} d="{d}"/>"#));
    }
    out.push_str("</g>");
    out
}

fn xml_escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\'' => out.push_str("&apos;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            _ => out.push(ch),
        }
    }
    out
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PaintValue {
    None,
    CurrentColor,
    Rgb([u8; 3]),
    Url(String),
    Unsupported(String),
}

enum ResolvedFill {
    Solid([u8; 3]),
    Gradient(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GradientUnits {
    UserSpaceOnUse,
    ObjectBoundingBox,
}

#[derive(Clone, Debug)]
enum SvgGradientKind {
    Linear { x1: f64, y1: f64, x2: f64, y2: f64 },
    Radial { cx: f64, cy: f64, r: f64 },
}

#[derive(Clone, Debug)]
struct SvgGradientDef {
    units: GradientUnits,
    kind: SvgGradientKind,
    stops: Vec<crate::ramp::Stop>,
}

impl SvgGradientDef {
    fn resolve_for_bounds(
        &self,
        id: &str,
        b: Rect,
        lenient_gradients: bool,
    ) -> Result<crate::ramp::Ramp, String> {
        if !b.is_finite() {
            return Err(format!("Non-finite bounds for gradient fill url(#{id})"));
        }
        let b = b.abs();
        let bw = b.width();
        let bh = b.height();
        let max_dim = bw.max(bh);
        let tol = (max_dim * 1e-3).max(5e-3);
        let cx_b = (b.x0 + b.x1) * 0.5;
        let cy_b = (b.y0 + b.y1) * 0.5;

        match (&self.units, &self.kind) {
            (GradientUnits::UserSpaceOnUse, SvgGradientKind::Linear { x1, y1, x2, y2 }) => {
                resolve_linear_user_space(
                    id,
                    *x1,
                    *y1,
                    *x2,
                    *y2,
                    b,
                    tol,
                    &self.stops,
                    lenient_gradients,
                )
            }
            (GradientUnits::UserSpaceOnUse, SvgGradientKind::Radial { cx, cy, r }) => {
                let exp_r = (max_dim * 0.5).max(1e-3);
                if !lenient_gradients
                    && ((cx - cx_b).abs() > tol
                        || (cy - cy_b).abs() > tol
                        || (r - exp_r).abs() > tol)
                {
                    return Err(format!(
                        "SVG radialGradient url(#{id}) geometry does not match target shape bounds"
                    ));
                }
                let ramp = crate::ramp::Ramp {
                    radial: true,
                    degrees: 0.0,
                    stops: self.stops.clone(),
                };
                ramp.validate()?;
                Ok(ramp)
            }
            (GradientUnits::ObjectBoundingBox, SvgGradientKind::Linear { x1, y1, x2, y2 }) => {
                if (y2 - y1).abs() <= 1e-6 {
                    let degrees = if (x1 - 0.0).abs() <= 1e-4 && (x2 - 1.0).abs() <= 1e-4 {
                        90.0
                    } else if (x1 - 1.0).abs() <= 1e-4 && (x2 - 0.0).abs() <= 1e-4 {
                        270.0
                    } else if lenient_gradients {
                        if x2 >= x1 { 90.0 } else { 270.0 }
                    } else {
                        return Err(format!(
                            "SVG objectBoundingBox linearGradient url(#{id}) geometry cannot be represented faithfully"
                        ));
                    };
                    let ramp = crate::ramp::Ramp {
                        radial: false,
                        degrees,
                        stops: self.stops.clone(),
                    };
                    ramp.validate()?;
                    Ok(ramp)
                } else if (x2 - x1).abs() <= 1e-6 {
                    let degrees = if (y1 - 0.0).abs() <= 1e-4 && (y2 - 1.0).abs() <= 1e-4 {
                        180.0
                    } else if (y1 - 1.0).abs() <= 1e-4 && (y2 - 0.0).abs() <= 1e-4 {
                        0.0
                    } else if lenient_gradients {
                        if y2 >= y1 { 180.0 } else { 0.0 }
                    } else {
                        return Err(format!(
                            "SVG objectBoundingBox linearGradient url(#{id}) geometry cannot be represented faithfully"
                        ));
                    };
                    let ramp = crate::ramp::Ramp {
                        radial: false,
                        degrees,
                        stops: self.stops.clone(),
                    };
                    ramp.validate()?;
                    Ok(ramp)
                } else if (bw - bh).abs() <= tol && bw > 1e-3 {
                    let ax1 = b.x0 + x1 * bw;
                    let ay1 = b.y0 + y1 * bh;
                    let ax2 = b.x0 + x2 * bw;
                    let ay2 = b.y0 + y2 * bh;
                    resolve_linear_user_space(
                        id,
                        ax1,
                        ay1,
                        ax2,
                        ay2,
                        b,
                        tol,
                        &self.stops,
                        lenient_gradients,
                    )
                } else if lenient_gradients {
                    let vx = (x2 - x1) * bw.max(1.0);
                    let vy = (y2 - y1) * bh.max(1.0);
                    let mut degrees = if vx.hypot(vy) < 1e-6 {
                        90.0
                    } else {
                        vx.atan2(-vy).to_degrees().rem_euclid(360.0)
                    };
                    if degrees.abs() < 1e-7 || (degrees - 360.0).abs() < 1e-7 {
                        degrees = 0.0;
                    }
                    let ramp = crate::ramp::Ramp {
                        radial: false,
                        degrees,
                        stops: self.stops.clone(),
                    };
                    ramp.validate()?;
                    Ok(ramp)
                } else {
                    Err(format!(
                        "SVG objectBoundingBox linearGradient url(#{id}) geometry cannot be represented faithfully"
                    ))
                }
            }
            (GradientUnits::ObjectBoundingBox, SvgGradientKind::Radial { cx, cy, r }) => {
                if lenient_gradients
                    || ((cx - 0.5).abs() <= 1e-4
                        && (cy - 0.5).abs() <= 1e-4
                        && (r - 0.5).abs() <= 1e-4
                        && (bw - bh).abs() <= tol
                        && max_dim > 1e-3)
                {
                    let ramp = crate::ramp::Ramp {
                        radial: true,
                        degrees: 0.0,
                        stops: self.stops.clone(),
                    };
                    ramp.validate()?;
                    Ok(ramp)
                } else {
                    Err(format!(
                        "SVG objectBoundingBox radialGradient url(#{id}) geometry cannot be represented faithfully"
                    ))
                }
            }
        }
    }
}

fn resolve_linear_user_space(
    id: &str,
    x1: f64,
    y1: f64,
    x2: f64,
    y2: f64,
    b: Rect,
    tol: f64,
    stops: &[crate::ramp::Stop],
    lenient_gradients: bool,
) -> Result<crate::ramp::Ramp, String> {
    let bw = b.width();
    let bh = b.height();
    let cx = (b.x0 + b.x1) * 0.5;
    let cy = (b.y0 + b.y1) * 0.5;
    let vx = x2 - x1;
    let vy = y2 - y1;
    let len = vx.hypot(vy);
    if !len.is_finite() || len < 1e-6 {
        return Err(format!(
            "SVG linearGradient url(#{id}) has degenerate zero-length vector"
        ));
    }
    let mut degrees = vx.atan2(-vy).to_degrees().rem_euclid(360.0);
    if degrees.abs() < 1e-7 || (degrees - 360.0).abs() < 1e-7 {
        degrees = 0.0;
    }
    if !lenient_gradients {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let (dx, dy) = (sin, -cos);
        let half = ((dx.abs() * bw + dy.abs() * bh) * 0.5).max(1e-3);
        let exp_x1 = cx - dx * half;
        let exp_y1 = cy - dy * half;
        let exp_x2 = cx + dx * half;
        let exp_y2 = cy + dy * half;
        if (x1 - exp_x1).abs() > tol
            || (y1 - exp_y1).abs() > tol
            || (x2 - exp_x2).abs() > tol
            || (y2 - exp_y2).abs() > tol
        {
            return Err(format!(
                "SVG linearGradient url(#{id}) geometry does not match target shape bounds"
            ));
        }
    }
    let ramp = crate::ramp::Ramp {
        radial: false,
        degrees,
        stops: stops.to_vec(),
    };
    ramp.validate()?;
    Ok(ramp)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PaintOrder {
    FillFirst,
    StrokeFirst,
}

struct ImportBudget {
    total_elements: usize,
}

impl ImportBudget {
    fn new() -> Self {
        Self { total_elements: 0 }
    }

    fn consume(&mut self, count: usize) -> Result<(), String> {
        self.total_elements = self.total_elements.saturating_add(count);
        if self.total_elements > MAX_TOTAL_IMPORT_ELEMENTS {
            return Err(format!(
                "SVG geometry exceeds maximum supported complexity ({MAX_TOTAL_IMPORT_ELEMENTS} total path elements)"
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
struct StyleState {
    fill: PaintValue,
    fill_opacity: f64,
    fill_rule_evenodd: bool,
    stroke: PaintValue,
    stroke_width: f64,
    stroke_opacity: f64,
    stroke_linecap: Cap,
    stroke_linejoin: Join,
    stroke_miterlimit: f64,
    stroke_dashed: bool,
    paint_order: PaintOrder,
    current_color: Result<[u8; 3], String>,
    visible: bool,
}

impl Default for StyleState {
    fn default() -> Self {
        Self {
            fill: PaintValue::Rgb([0, 0, 0]),
            fill_opacity: 1.0,
            fill_rule_evenodd: false,
            stroke: PaintValue::None,
            stroke_width: 1.0,
            stroke_opacity: 1.0,
            stroke_linecap: Cap::Butt,
            stroke_linejoin: Join::Miter,
            stroke_miterlimit: 4.0,
            stroke_dashed: false,
            paint_order: PaintOrder::FillFirst,
            current_color: Ok([0, 0, 0]),
            visible: true,
        }
    }
}

struct ElementStyle {
    inherited: StyleState,
    blend: String,
    display_none: bool,
}

#[derive(Default)]
struct RawProps<'a> {
    display: Option<&'a str>,
    visibility: Option<&'a str>,
    color: Option<&'a str>,
    fill: Option<&'a str>,
    fill_opacity: Option<&'a str>,
    fill_rule: Option<&'a str>,
    stroke: Option<&'a str>,
    stroke_width: Option<&'a str>,
    stroke_opacity: Option<&'a str>,
    stroke_linecap: Option<&'a str>,
    stroke_linejoin: Option<&'a str>,
    stroke_miterlimit: Option<&'a str>,
    stroke_dasharray: Option<&'a str>,
    paint_order: Option<&'a str>,
    vector_effect: Option<&'a str>,
    opacity: Option<&'a str>,
    mix_blend_mode: Option<&'a str>,
    clip_path: Option<&'a str>,
    clip: Option<&'a str>,
    mask: Option<&'a str>,
    filter: Option<&'a str>,
    backdrop_filter: Option<&'a str>,
    marker: Option<&'a str>,
    marker_start: Option<&'a str>,
    marker_mid: Option<&'a str>,
    marker_end: Option<&'a str>,
    css_transform: Option<&'a str>,
    transform_origin: Option<&'a str>,
}

fn is_metadata_namespace(ns: &str) -> bool {
    matches!(
        ns,
        "http://sodipodi.sourceforge.net/DTD/sodipodi-0.dtd"
            | "http://www.inkscape.org/namespaces/inkscape"
            | "http://www.w3.org/1999/02/22-rdf-syntax-ns#"
            | "http://creativecommons.org/ns#"
            | "http://purl.org/dc/elements/1.1/"
            | "http://ns.adobe.com/AdobeIllustrator/10.0/"
            | "http://ns.adobe.com/Extensibility/1.0/"
            | "http://ns.adobe.com/Graphs/1.0/"
            | "http://ns.adobe.com/Variables/1.0/"
            | "http://ns.adobe.com/SaveForWeb/1.0/"
    )
}

fn has_non_empty_text(node: roxmltree::Node<'_, '_>) -> bool {
    node.children()
        .filter(|c| c.is_text())
        .filter_map(|c| c.text())
        .any(|t| !t.trim().is_empty())
}

fn check_defs_for_styles(defs: roxmltree::Node<'_, '_>) -> Result<(), String> {
    for desc in defs.descendants().filter(|n| n.is_element()) {
        if desc.tag_name().name() == "style" && has_non_empty_text(desc) {
            return Err(
                "Embedded <style> stylesheets are not supported; inline fill styles before importing"
                    .into(),
            );
        }
    }
    Ok(())
}

fn is_svg_element(node: roxmltree::Node<'_, '_>) -> bool {
    node.is_element()
        && match node.tag_name().namespace() {
            None => true,
            Some(ns) => ns == SVG_NS,
        }
}

fn collect_gradient_defs(
    root: roxmltree::Node<'_, '_>,
    lenient_gradients: bool,
) -> Result<std::collections::HashMap<String, Result<SvgGradientDef, String>>, String> {
    let mut gradients = std::collections::HashMap::new();
    let mut seen_ids = HashSet::new();
    for node in root.descendants() {
        if !is_svg_element(node) || node.tag_name().name() != "defs" {
            continue;
        }
        let mut inside_defs = false;
        let mut anc = node.parent();
        while let Some(p) = anc {
            if is_svg_element(p) && p.tag_name().name() == "defs" {
                inside_defs = true;
                break;
            }
            anc = p.parent();
        }
        if inside_defs {
            continue;
        }
        for desc in node.descendants().skip(1).filter(|n| n.is_element()) {
            if let Some(id) = desc.attribute("id").filter(|s| !s.is_empty()) {
                if !seen_ids.insert(id.to_string()) {
                    return Err(format!("Duplicate SVG id '{id}' in <defs>"));
                }
                if is_svg_element(desc) {
                    match desc.tag_name().name() {
                        "linearGradient" => {
                            gradients.insert(
                                id.to_string(),
                                parse_linear_gradient_def(desc, id, lenient_gradients),
                            );
                        }
                        "radialGradient" => {
                            gradients.insert(
                                id.to_string(),
                                parse_radial_gradient_def(desc, id, lenient_gradients),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    Ok(gradients)
}

fn effective_color_interpolation(el: roxmltree::Node<'_, '_>) -> Result<Option<String>, String> {
    let mut cur = Some(el);
    while let Some(node) = cur {
        if node.is_element() {
            let mut val: Option<String> = node
                .attribute("color-interpolation")
                .map(|v| v.trim().to_string());
            if let Some(style_str) = node.attribute("style") {
                let cleaned = strip_css_comments(style_str)?;
                for decl in cleaned.split(';') {
                    let decl = decl.trim();
                    if decl.is_empty() {
                        continue;
                    }
                    let Some((k, v)) = decl.split_once(':') else {
                        return Err(format!("Invalid CSS style declaration: {decl:?}"));
                    };
                    if k.trim().eq_ignore_ascii_case("color-interpolation") {
                        val = Some(strip_important(v).to_string());
                    }
                }
            }
            if let Some(v) = val {
                if !v.eq_ignore_ascii_case("inherit") {
                    return Ok(Some(v));
                }
            }
        }
        cur = node.parent();
    }
    Ok(None)
}

fn check_gradient_common(
    el: roxmltree::Node<'_, '_>,
    id: &str,
    lenient_gradients: bool,
) -> Result<GradientUnits, String> {
    if el.attributes().any(|a| a.name() == "href") {
        return Err(format!(
            "Gradient '{id}' uses unsupported href/xlink:href reference"
        ));
    }
    if let Some(gt) = el.attribute("gradientTransform") {
        let trimmed = gt.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("none") {
            return Err(format!(
                "Gradient '{id}' uses unsupported gradientTransform"
            ));
        }
    }
    if let Some(sm) = el.attribute("spreadMethod") {
        let trimmed = sm.trim();
        if trimmed != "pad" {
            return Err(format!(
                "Gradient '{id}' uses unsupported spreadMethod '{trimmed}' (only 'pad' is supported)"
            ));
        }
    }
    if let Some(style_str) = el.attribute("style") {
        let cleaned = strip_css_comments(style_str)?;
        for decl in cleaned.split(';') {
            let decl = decl.trim();
            if decl.is_empty() {
                continue;
            }
            let Some((k, v)) = decl.split_once(':') else {
                return Err(format!(
                    "Invalid CSS style declaration on gradient '{id}': {decl:?}"
                ));
            };
            let key = k.trim().to_ascii_lowercase();
            let val = strip_important(v);
            match key.as_str() {
                "color-interpolation" => {}
                "opacity" => {
                    if !val.eq_ignore_ascii_case("inherit")
                        && parse_alpha_value(val, "opacity")? < 1.0 - 1e-6
                    {
                        return Err(format!("Gradient '{id}' uses unsupported opacity < 1"));
                    }
                }
                _ => {
                    return Err(format!(
                        "Gradient '{id}' uses unsupported CSS style property '{key}'"
                    ));
                }
            }
        }
    }
    match effective_color_interpolation(el)?.as_deref() {
        Some(v) if v.eq_ignore_ascii_case("linearRGB") => {}
        Some(v) if lenient_gradients && (v.eq_ignore_ascii_case("sRGB") || v.eq_ignore_ascii_case("auto")) => {}
        None if lenient_gradients => {}
        Some(v) => {
            return Err(format!(
                "Gradient '{id}' uses unsupported color-interpolation '{v}' (only linearRGB is supported)"
            ));
        }
        None => {
            return Err(format!(
                "Gradient '{id}' must specify color-interpolation=\"linearRGB\""
            ));
        }
    }
    match el.attribute("gradientUnits").map(str::trim) {
        None | Some("objectBoundingBox") => Ok(GradientUnits::ObjectBoundingBox),
        Some("userSpaceOnUse") => Ok(GradientUnits::UserSpaceOnUse),
        Some(other) => Err(format!(
            "Gradient '{id}' uses unsupported gradientUnits '{other}'"
        )),
    }
}

fn req_gradient_length(el: roxmltree::Node<'_, '_>, attr: &str, id: &str) -> Result<f64, String> {
    let raw = el
        .attribute(attr)
        .ok_or_else(|| format!("Gradient '{id}' is missing {attr} attribute"))?;
    parse_length(raw, attr)
}

fn opt_gradient_length(
    el: roxmltree::Node<'_, '_>,
    attr: &str,
    _id: &str,
) -> Result<Option<f64>, String> {
    el.attribute(attr)
        .map(|raw| parse_length(raw, attr))
        .transpose()
}

fn parse_bbox_coord(raw: &str, attr: &str, id: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("Gradient '{id}' has empty {attr} attribute"));
    }
    let val = if let Some(pct) = trimmed.strip_suffix('%') {
        let p: f64 = pct
            .trim()
            .parse()
            .map_err(|_| format!("Gradient '{id}' has invalid {attr} attribute {raw:?}"))?;
        if !p.is_finite() {
            return Err(format!(
                "Gradient '{id}' has non-finite {attr} attribute {raw:?}"
            ));
        }
        p / 100.0
    } else {
        let v: f64 = trimmed
            .parse()
            .map_err(|_| format!("Gradient '{id}' has invalid {attr} attribute {raw:?}"))?;
        if !v.is_finite() {
            return Err(format!(
                "Gradient '{id}' has non-finite {attr} attribute {raw:?}"
            ));
        }
        v
    };
    Ok(val)
}

fn opt_bbox_coord(
    el: roxmltree::Node<'_, '_>,
    attr: &str,
    default: f64,
    id: &str,
) -> Result<f64, String> {
    match el.attribute(attr) {
        Some(raw) => parse_bbox_coord(raw, attr, id),
        None => Ok(default),
    }
}

fn parse_stop_offset(raw: &str, id: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("Gradient '{id}' stop has empty offset"));
    }
    let val = if let Some(pct) = trimmed.strip_suffix('%') {
        let p: f64 = pct
            .trim()
            .parse()
            .map_err(|_| format!("Gradient '{id}' has invalid stop offset {raw:?}"))?;
        if !p.is_finite() {
            return Err(format!(
                "Gradient '{id}' has non-finite stop offset {raw:?}"
            ));
        }
        p / 100.0
    } else {
        let v: f64 = trimmed
            .parse()
            .map_err(|_| format!("Gradient '{id}' has invalid stop offset {raw:?}"))?;
        if !v.is_finite() {
            return Err(format!(
                "Gradient '{id}' has non-finite stop offset {raw:?}"
            ));
        }
        v
    };
    if !(0.0..=1.0).contains(&val) {
        return Err(format!(
            "Gradient '{id}' stop offset {raw:?} must be within 0..=1 (0%..=100%)"
        ));
    }
    Ok(val)
}

fn parse_gradient_stops(
    el: roxmltree::Node<'_, '_>,
    id: &str,
) -> Result<Vec<crate::ramp::Stop>, String> {
    let mut stops = Vec::new();
    let mut prev_offset = 0.0_f64;
    for child in el.children().filter(|c| c.is_element()) {
        if let Some(ns) = child.tag_name().namespace() {
            if ns != SVG_NS {
                if is_metadata_namespace(ns) {
                    continue;
                }
                return Err(format!(
                    "Gradient '{id}' contains unsupported foreign element <{}>",
                    child.tag_name().name()
                ));
            }
        }
        let tag = child.tag_name().name();
        if matches!(tag, "title" | "desc" | "metadata") {
            continue;
        }
        if tag != "stop" {
            return Err(format!(
                "Gradient '{id}' contains unsupported child element <{tag}>"
            ));
        }
        let raw_offset = child
            .attribute("offset")
            .ok_or_else(|| format!("Gradient '{id}' stop is missing offset attribute"))?;
        let offset = parse_stop_offset(raw_offset, id)?;
        if !stops.is_empty() && offset < prev_offset {
            return Err(format!(
                "Gradient '{id}' stop offset ({offset}) precedes previous stop ({prev_offset})"
            ));
        }
        prev_offset = offset;

        let mut stop_color: Option<String> =
            child.attribute("stop-color").map(|v| v.trim().to_string());
        let mut stop_opacity: Option<String> = child
            .attribute("stop-opacity")
            .map(|v| v.trim().to_string());
        let mut opacity: Option<String> = child.attribute("opacity").map(|v| v.trim().to_string());

        if let Some(style_str) = child.attribute("style") {
            let cleaned = strip_css_comments(style_str)?;
            for decl in cleaned.split(';') {
                let decl = decl.trim();
                if decl.is_empty() {
                    continue;
                }
                let Some((k, v)) = decl.split_once(':') else {
                    return Err(format!(
                        "Invalid CSS style declaration on gradient '{id}' stop: {decl:?}"
                    ));
                };
                let key = k.trim().to_ascii_lowercase();
                let val = strip_important(v).to_string();
                match key.as_str() {
                    "stop-color" => stop_color = Some(val),
                    "stop-opacity" => stop_opacity = Some(val),
                    "opacity" => opacity = Some(val),
                    _ => {
                        return Err(format!(
                            "Gradient '{id}' stop uses unsupported CSS style property '{key}'"
                        ));
                    }
                }
            }
        }

        if let Some(v) = stop_opacity.as_deref() {
            if !v.eq_ignore_ascii_case("inherit")
                && parse_alpha_value(v, "stop-opacity")? < 1.0 - 1e-6
            {
                return Err(format!(
                    "Gradient '{id}' stop-opacity < 1 is not supported; use opaque stops"
                ));
            }
        }
        if let Some(v) = opacity.as_deref() {
            if !v.eq_ignore_ascii_case("inherit") && parse_alpha_value(v, "opacity")? < 1.0 - 1e-6 {
                return Err(format!(
                    "Gradient '{id}' stop opacity < 1 is not supported; use opaque stops"
                ));
            }
        }

        let raw_color = stop_color
            .as_deref()
            .ok_or_else(|| format!("Gradient '{id}' stop is missing stop-color"))?;
        let rgb = match parse_paint_spec(raw_color)? {
            PaintValue::Rgb(rgb) => rgb,
            PaintValue::Unsupported(msg) => return Err(msg),
            PaintValue::None | PaintValue::CurrentColor | PaintValue::Url(_) => {
                return Err(format!(
                    "Gradient '{id}' stop uses unsupported stop-color {raw_color:?}"
                ));
            }
        };
        stops.push(crate::ramp::Stop {
            offset,
            color: crate::pack::to_hex(rgb),
        });
    }

    if !(crate::ramp::MIN_STOPS..=crate::ramp::MAX_STOPS).contains(&stops.len()) {
        return Err(format!(
            "Gradient '{id}' requires {}..={} stops (got {})",
            crate::ramp::MIN_STOPS,
            crate::ramp::MAX_STOPS,
            stops.len()
        ));
    }
    Ok(stops)
}

fn parse_linear_gradient_def(
    el: roxmltree::Node<'_, '_>,
    id: &str,
    lenient_gradients: bool,
) -> Result<SvgGradientDef, String> {
    let units = check_gradient_common(el, id, lenient_gradients)?;
    let (x1, y1, x2, y2) = match units {
        GradientUnits::UserSpaceOnUse => (
            req_gradient_length(el, "x1", id)?,
            req_gradient_length(el, "y1", id)?,
            req_gradient_length(el, "x2", id)?,
            req_gradient_length(el, "y2", id)?,
        ),
        GradientUnits::ObjectBoundingBox => (
            opt_bbox_coord(el, "x1", 0.0, id)?,
            opt_bbox_coord(el, "y1", 0.0, id)?,
            opt_bbox_coord(el, "x2", 1.0, id)?,
            opt_bbox_coord(el, "y2", 0.0, id)?,
        ),
    };
    let stops = parse_gradient_stops(el, id)?;
    Ok(SvgGradientDef {
        units,
        kind: SvgGradientKind::Linear { x1, y1, x2, y2 },
        stops,
    })
}

fn parse_radial_gradient_def(
    el: roxmltree::Node<'_, '_>,
    id: &str,
    lenient_gradients: bool,
) -> Result<SvgGradientDef, String> {
    let units = check_gradient_common(el, id, lenient_gradients)?;
    let (cx, cy, r, fx, fy, fr) = match units {
        GradientUnits::UserSpaceOnUse => (
            req_gradient_length(el, "cx", id)?,
            req_gradient_length(el, "cy", id)?,
            req_gradient_length(el, "r", id)?,
            opt_gradient_length(el, "fx", id)?,
            opt_gradient_length(el, "fy", id)?,
            opt_gradient_length(el, "fr", id)?,
        ),
        GradientUnits::ObjectBoundingBox => (
            opt_bbox_coord(el, "cx", 0.5, id)?,
            opt_bbox_coord(el, "cy", 0.5, id)?,
            opt_bbox_coord(el, "r", 0.5, id)?,
            el.attribute("fx")
                .map(|raw| parse_bbox_coord(raw, "fx", id))
                .transpose()?,
            el.attribute("fy")
                .map(|raw| parse_bbox_coord(raw, "fy", id))
                .transpose()?,
            el.attribute("fr")
                .map(|raw| parse_bbox_coord(raw, "fr", id))
                .transpose()?,
        ),
    };
    if r <= 0.0 {
        return Err(format!("Gradient '{id}' radial radius r must be positive"));
    }
    if !lenient_gradients {
        if let Some(fr_val) = fr {
            if fr_val.abs() > 1e-4 {
                return Err(format!("Gradient '{id}' uses unsupported focal radius fr"));
            }
        }
        let focal_tol = match units {
            GradientUnits::UserSpaceOnUse => (r * 1e-3).max(5e-3),
            GradientUnits::ObjectBoundingBox => 1e-4,
        };
        if let Some(fx_val) = fx {
            if (fx_val - cx).abs() > focal_tol {
                return Err(format!(
                    "Gradient '{id}' uses unsupported off-center focal point fx"
                ));
            }
        }
        if let Some(fy_val) = fy {
            if (fy_val - cy).abs() > focal_tol {
                return Err(format!(
                    "Gradient '{id}' uses unsupported off-center focal point fy"
                ));
            }
        }
    }
    let stops = parse_gradient_stops(el, id)?;
    Ok(SvgGradientDef {
        units,
        kind: SvgGradientKind::Radial { cx, cy, r },
        stops,
    })
}

fn visit_element(
    el: roxmltree::Node<'_, '_>,
    parent_transform: Affine,
    parent_style: &StyleState,
    gradient_defs: &std::collections::HashMap<String, Result<SvgGradientDef, String>>,
    group_stack: &mut Vec<Group>,
    group_registry: &mut ImportGroupRegistry,
    batch: &mut Vec<(Node, bool)>,
    budget: &mut ImportBudget,
    visited_elements: &mut usize,
    depth: usize,
    is_root: bool,
    preserve_strokes: bool,
    lenient_gradients: bool,
) -> Result<(), String> {
    if (el.tag_name().name() == "g" && depth > MAX_GROUP_DEPTH) || depth > MAX_GROUP_DEPTH + 1 {
        return Err(format!(
            "SVG element nesting exceeds maximum supported depth ({MAX_GROUP_DEPTH})"
        ));
    }
    *visited_elements = visited_elements.saturating_add(1);
    if *visited_elements > MAX_SVG_NODES as usize {
        return Err(format!(
            "SVG exceeds maximum supported element count ({MAX_SVG_NODES})"
        ));
    }
    if let Some(ns) = el.tag_name().namespace() {
        if ns != SVG_NS {
            if is_metadata_namespace(ns) {
                return Ok(());
            }
            return Err(format!(
                "Unsupported foreign SVG element <{}>",
                el.tag_name().name()
            ));
        }
    }

    let tag = el.tag_name().name();
    match tag {
        "title" | "desc" | "metadata" => return Ok(()),
        "defs" => {
            check_defs_for_styles(el)?;
            return Ok(());
        }
        "style" => {
            if has_non_empty_text(el) {
                return Err(
                    "Embedded <style> stylesheets are not supported; inline fill styles before importing"
                        .into(),
                );
            }
            return Ok(());
        }
        "svg" if !is_root => {
            return Err(
                "Nested <svg> viewports are not supported; flatten into a single <svg>".into(),
            );
        }
        _ => {}
    }

    let is_container = matches!(tag, "svg" | "g");
    let elem_style = resolve_style(el, parent_style, is_container)?;
    if elem_style.display_none {
        return Ok(());
    }

    let local_transform = match el.attribute("transform") {
        Some(t) => parse_transform(t)?,
        None => Affine::IDENTITY,
    };
    let combined_transform = parent_transform * local_transform;
    if !combined_transform.is_finite() {
        return Err("Non-finite SVG transform".into());
    }

    if is_container {
        let pushed_group = if tag == "g" {
            let atomic_key = parse_atomic_group_key(el)?;
            match (atomic_key, svg_group_name(el)) {
                (Some(_), None) => {
                    return Err("SVG <g> with data-atomic-group requires a valid group name".into());
                }
                (key, Some(name)) => {
                    let group = group_registry.enter_group(key, name, group_stack)?;
                    group_stack.push(group);
                    true
                }
                (None, None) => false,
            }
        } else {
            if el.attribute("data-atomic-group").is_some() {
                return Err("data-atomic-group is only valid on <g> elements".into());
            }
            false
        };
        let mut res = Ok(());
        for child in el.children().filter(|c| c.is_element()) {
            if let Err(err) = visit_element(
                child,
                combined_transform,
                &elem_style.inherited,
                gradient_defs,
                group_stack,
                group_registry,
                batch,
                budget,
                visited_elements,
                depth + 1,
                false,
                preserve_strokes,
                lenient_gradients,
            ) {
                res = Err(err);
                break;
            }
        }
        if pushed_group {
            group_stack.pop();
        }
        return res;
    }

    if el.attribute("data-atomic-group").is_some() {
        return Err("data-atomic-group is only valid on <g> elements".into());
    }

    let (local_path, can_fill, close_for_fill) = match tag {
        "path" => {
            let d = el
                .attribute("d")
                .ok_or_else(|| "Missing path d attribute".to_string())?;
            if d.trim().is_empty() {
                return Err("Empty path d attribute".into());
            }
            let p = BezPath::from_svg(d).map_err(|e| format!("Invalid path data: {e}"))?;
            (p, true, false)
        }
        "rect" => (parse_rect_shape(el)?, true, false),
        "circle" => (parse_circle_shape(el)?, true, false),
        "ellipse" => (parse_ellipse_shape(el)?, true, false),
        "polygon" => (parse_polygon_shape(el)?, true, false),
        "line" => (parse_line_shape(el)?, false, false),
        "polyline" => {
            let (p, fillable) = parse_polyline_shape(el)?;
            (p, fillable, true)
        }
        "text" | "tspan" | "textPath" => {
            return Err(format!(
                "Unsupported SVG element <{tag}>: convert text to outlines/paths before importing"
            ));
        }
        "image" => {
            return Err(
                "Unsupported SVG element <image>: raster images cannot be imported as vector paths"
                    .into(),
            );
        }
        "use" | "symbol" => {
            return Err(format!(
                "Unsupported SVG element <{tag}>: expand references to standalone paths before importing"
            ));
        }
        _ => return Err(format!("Unsupported SVG element <{tag}>")),
    };

    if !elem_style.inherited.visible {
        return Ok(());
    }

    let state = &elem_style.inherited;
    let fill_paint = if can_fill {
        match &state.fill {
            PaintValue::None => None,
            PaintValue::Unsupported(msg) => return Err(msg.clone()),
            PaintValue::CurrentColor => Some(ResolvedFill::Solid(state.current_color.clone()?)),
            PaintValue::Rgb(rgb) => Some(ResolvedFill::Solid(*rgb)),
            PaintValue::Url(id) => Some(ResolvedFill::Gradient(id.clone())),
        }
    } else {
        None
    };

    if fill_paint.is_some() {
        if state.fill_opacity < 1.0 - 1e-6 {
            return Err("fill-opacity < 1 is not supported; flatten alpha before importing".into());
        }
        if state.fill_rule_evenodd {
            return Err(
                r#"fill-rule="evenodd" is not supported; convert paths to nonzero winding before importing"#
                    .into(),
            );
        }
    }

    let stroke_rgb = if state.stroke_width > 0.0 {
        match &state.stroke {
            PaintValue::None => None,
            PaintValue::Unsupported(msg) => return Err(msg.clone()),
            PaintValue::Url(id) => {
                return Err(format!(
                    "Gradient stroke paints (url(#{id})) are not supported; use solid stroke colors"
                ));
            }
            PaintValue::CurrentColor => Some(state.current_color.clone()?),
            PaintValue::Rgb(rgb) => Some(*rgb),
        }
    } else {
        None
    };

    if stroke_rgb.is_some() {
        if state.stroke_dashed {
            return Err(
                "Dashed strokes (stroke-dasharray) are not supported; expand dashes before importing"
                    .into(),
            );
        }
        if state.stroke_opacity < 1.0 - 1e-6 {
            return Err(
                "stroke-opacity < 1 is not supported; flatten alpha before importing".into(),
            );
        }
    }

    if fill_paint.is_none() && stroke_rgb.is_none() {
        return Ok(());
    }

    if fill_paint.is_some() && stroke_rgb.is_some() && elem_style.blend != "normal" {
        return Err(
            "mix-blend-mode on shapes with both fill and stroke is not supported; separate fill and stroke before importing"
                .into(),
        );
    }

    if combined_transform.determinant().abs() <= 1e-18 {
        return Err("Degenerate (singular) SVG transform is not supported".into());
    }

    if local_path.is_empty() || !local_path.is_finite() {
        return Err("Empty or non-finite SVG path".into());
    }

    let uniform_scale = {
        let c = combined_transform.as_coeffs();
        let sx2 = c[0] * c[0] + c[1] * c[1];
        let sy2 = c[2] * c[2] + c[3] * c[3];
        let dot = c[0] * c[2] + c[1] * c[3];
        if (sx2 - sy2).abs() <= 1e-4 * sx2.max(1.0) && dot.abs() <= 1e-4 * sx2.max(1.0) {
            Some(sx2.sqrt())
        } else {
            None
        }
    };
    let can_preserve_stroke = preserve_strokes
        && stroke_rgb.is_some()
        && uniform_scale.is_some()
        && (fill_paint.is_none() || state.paint_order == PaintOrder::FillFirst);

    let preserved_stroke_spec = if can_preserve_stroke {
        let rgb = stroke_rgb.unwrap();
        let sc = uniform_scale.unwrap();
        Some(StrokeSpec {
            color: crate::pack::to_hex(rgb),
            width: state.stroke_width * sc,
        })
    } else {
        None
    };

    let stroke_node_data = if let Some(rgb) = stroke_rgb && preserved_stroke_spec.is_none() {
        if local_path.elements().len() > MAX_STROKE_INPUT_ELEMENTS {
            return Err(format!(
                "Stroked SVG path exceeds maximum supported complexity ({MAX_STROKE_INPUT_ELEMENTS} input elements)"
            ));
        }
        let coeffs = combined_transform.as_coeffs();
        let max_scale = coeffs[0].hypot(coeffs[1]).max(coeffs[2].hypot(coeffs[3]));
        let local_tol = (STROKE_TOLERANCE / max_scale)
            .clamp(1e-4 * state.stroke_width, 0.25 * state.stroke_width);
        let stroke_style = Stroke::new(state.stroke_width)
            .with_caps(state.stroke_linecap)
            .with_join(state.stroke_linejoin)
            .with_miter_limit(state.stroke_miterlimit);
        let mut expanded = kurbo::stroke(
            local_path.elements().iter().copied(),
            &stroke_style,
            &StrokeOpts::default(),
            local_tol,
        );
        if expanded.elements().len() > MAX_STROKE_OUTPUT_ELEMENTS {
            return Err(format!(
                "Expanded stroke exceeds maximum supported complexity ({MAX_STROKE_OUTPUT_ELEMENTS} path elements)"
            ));
        }
        if expanded.is_empty() {
            None
        } else {
            if combined_transform != Affine::IDENTITY {
                expanded.apply_affine(combined_transform);
            }
            if !expanded.is_finite() {
                return Err("Non-finite expanded SVG stroke path".into());
            }
            budget.consume(expanded.elements().len())?;
            Some((rgb, expanded))
        }
    } else {
        None
    };

    let fill_node_data = if let Some(fill) = fill_paint {
        budget.consume(local_path.elements().len())?;
        let mut fill_path = local_path;
        if close_for_fill {
            fill_path.close_path();
        }
        match fill {
            ResolvedFill::Solid(rgb) => {
                if combined_transform != Affine::IDENTITY {
                    fill_path.apply_affine(combined_transform);
                }
                if fill_path.is_empty() || !fill_path.is_finite() {
                    return Err("Empty or non-finite SVG path".into());
                }
                Some((crate::pack::to_hex(rgb), None, fill_path, preserved_stroke_spec.clone()))
            }
            ResolvedFill::Gradient(grad_id) => {
                if combined_transform != Affine::IDENTITY {
                    if !lenient_gradients {
                        return Err(format!(
                            "Transformed shapes with gradient fill url(#{grad_id}) are not supported; flatten transforms before importing"
                        ));
                    }
                    fill_path.apply_affine(combined_transform);
                }
                if fill_path.is_empty() || !fill_path.is_finite() {
                    return Err("Empty or non-finite SVG path".into());
                }
                let def = match gradient_defs.get(&grad_id) {
                    Some(Ok(def)) => def,
                    Some(Err(err)) => return Err(err.clone()),
                    None => {
                        return Err(format!(
                            "SVG paint url(#{grad_id}) references an undefined or unsupported gradient"
                        ));
                    }
                };
                let ramp = def.resolve_for_bounds(
                    &grad_id,
                    fill_path.bounding_box(),
                    lenient_gradients,
                )?;
                let fallback_fill = ramp.stops[0].color.clone();
                Some((fallback_fill, Some(ramp), fill_path, preserved_stroke_spec.clone()))
            }
        }
    } else if let Some(st_spec) = preserved_stroke_spec {
        budget.consume(local_path.elements().len())?;
        let mut stroke_center = local_path;
        if combined_transform != Affine::IDENTITY {
            stroke_center.apply_affine(combined_transform);
        }
        if stroke_center.is_empty() || !stroke_center.is_finite() {
            return Err("Empty or non-finite SVG path".into());
        }
        Some(("none".to_owned(), None, stroke_center, Some(st_spec)))
    } else {
        None
    };

    if fill_node_data.is_none() && stroke_node_data.is_none() {
        return Ok(());
    }

    if group_stack.len() > MAX_GROUP_DEPTH {
        return Err(format!(
            "SVG group nesting exceeds maximum supported depth ({MAX_GROUP_DEPTH})"
        ));
    }

    let base_name = el
        .attribute("data-name")
        .or_else(|| el.attribute("id"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(tag)
        .to_string();

    let has_both = fill_node_data.is_some() && stroke_node_data.is_some();
    let make_node = |name: String,
                     fill: String,
                     gradient: Option<crate::ramp::Ramp>,
                     stroke: Option<StrokeSpec>,
                     path: BezPath,
                     blend: String| {
        let is_frame = name == "Frame";
        let groups = if is_frame {
            Vec::new()
        } else {
            group_stack.clone()
        };
        Node {
            uid: Some(new_node_uid()),
            alternative_of: None,
            name,
            material: None,
            flow: None,
            text: None,
            gradient,
            mesh: None,
            finish: Default::default(),
            shader_params: Default::default(),
            shimmer: false,
            shader_off: None,
            light_deg: None,
            clearance_px: None,
            corner_radius: None,
            stroke,
            opacity: 1.0,
            shadow: None,
            rotation_deg: 0.0,
            hidden: false,
            locked: false,
            clip_content: false,
            is_mask: false,
            image: None,
            instance: None,
            detached_from: None,
            motion: Vec::new(),
            scroll_position: Default::default(),
            part_id: None,
            slot_id: None,
            frame_class: None,
            draft: false,
            declared_break: None,
            vessel_id: None,
            dataset_id: None,
            provenance: None,
            taste_pins: Default::default(),
            fills: Vec::new(),
            strokes: Vec::new(),
            effects: Vec::new(),
            explore: false,
            section: false,
            winner: false,
            gen_stack: None,
            trim_start: 0.0,
            trim_end: 1.0,
            proto_bind: None,
            text_box: None,
            frame: is_frame,
            parent: None,
            frame_title: None,
            groups,
            fill,
            blend,
            d: crate::vector::bezpath_to_clean_svg(&path),
            x: 0.,
            y: 0.,
            scale: 1.,
        }
    };

    let fill_node = fill_node_data.map(|(fill, gradient, path, stroke)| {
        make_node(
            base_name.clone(),
            fill,
            gradient,
            stroke,
            path,
            elem_style.blend.clone(),
        )
    });
    let stroke_node = stroke_node_data.map(|(rgb, path)| {
        let name = if has_both {
            format!("{base_name} stroke")
        } else {
            base_name.clone()
        };
        make_node(
            name,
            crate::pack::to_hex(rgb),
            None,
            None,
            path,
            elem_style.blend.clone(),
        )
    });

    match state.paint_order {
        PaintOrder::FillFirst => {
            if let Some(n) = fill_node {
                batch.push((n, tag == "rect"));
            }
            if let Some(n) = stroke_node {
                batch.push((n, false));
            }
        }
        PaintOrder::StrokeFirst => {
            if let Some(n) = stroke_node {
                batch.push((n, false));
            }
            if let Some(n) = fill_node {
                batch.push((n, tag == "rect"));
            }
        }
    }
    Ok(())
}

fn parse_rect_shape(el: roxmltree::Node<'_, '_>) -> Result<BezPath, String> {
    let x = opt_length(el, "x", 0.0)?;
    let y = opt_length(el, "y", 0.0)?;
    let w = opt_length(el, "width", 0.0)?;
    let h = opt_length(el, "height", 0.0)?;
    if w <= 0.0 || h <= 0.0 {
        return Err("Rect width and height must be positive".into());
    }
    let rx_attr = el.attribute("rx");
    let ry_attr = el.attribute("ry");
    let (rx, ry) = match (rx_attr, ry_attr) {
        (None, None) => (0.0, 0.0),
        (Some(raw_rx), None) => {
            let v = parse_length(raw_rx, "rx")?;
            (v, v)
        }
        (None, Some(raw_ry)) => {
            let v = parse_length(raw_ry, "ry")?;
            (v, v)
        }
        (Some(raw_rx), Some(raw_ry)) => (parse_length(raw_rx, "rx")?, parse_length(raw_ry, "ry")?),
    };
    if rx < 0.0 || ry < 0.0 {
        return Err("Rect corner radii rx/ry must be non-negative".into());
    }
    Ok(rounded_rect_path(x, y, w, h, rx, ry))
}

fn rounded_rect_path(x: f64, y: f64, w: f64, h: f64, rx: f64, ry: f64) -> BezPath {
    let rx = rx.min(w * 0.5);
    let ry = ry.min(h * 0.5);
    if rx <= 0.0 || ry <= 0.0 {
        return Rect::from_origin_size((x, y), (w, h)).to_path(SHAPE_TOLERANCE);
    }
    if (rx - ry).abs() <= 1e-9 {
        return RoundedRect::from_origin_size((x, y), (w, h), rx).to_path(SHAPE_TOLERANCE);
    }
    let mut path = BezPath::new();
    path.move_to((x, y + ry));
    for el in Arc::new((x + rx, y + ry), (rx, ry), PI, FRAC_PI_2, 0.0).append_iter(SHAPE_TOLERANCE)
    {
        path.push(el);
    }
    if w > 2.0 * rx + 1e-9 {
        path.line_to((x + w - rx, y));
    }
    for el in Arc::new((x + w - rx, y + ry), (rx, ry), -FRAC_PI_2, FRAC_PI_2, 0.0)
        .append_iter(SHAPE_TOLERANCE)
    {
        path.push(el);
    }
    if h > 2.0 * ry + 1e-9 {
        path.line_to((x + w, y + h - ry));
    }
    for el in Arc::new((x + w - rx, y + h - ry), (rx, ry), 0.0, FRAC_PI_2, 0.0)
        .append_iter(SHAPE_TOLERANCE)
    {
        path.push(el);
    }
    if w > 2.0 * rx + 1e-9 {
        path.line_to((x + rx, y + h));
    }
    for el in Arc::new((x + rx, y + h - ry), (rx, ry), FRAC_PI_2, FRAC_PI_2, 0.0)
        .append_iter(SHAPE_TOLERANCE)
    {
        path.push(el);
    }
    path.close_path();
    path
}

fn parse_circle_shape(el: roxmltree::Node<'_, '_>) -> Result<BezPath, String> {
    let cx = opt_length(el, "cx", 0.0)?;
    let cy = opt_length(el, "cy", 0.0)?;
    let r = opt_length(el, "r", 0.0)?;
    if r <= 0.0 {
        return Err("Circle radius r must be positive".into());
    }
    Ok(Circle::new((cx, cy), r).to_path(SHAPE_TOLERANCE))
}

fn parse_ellipse_shape(el: roxmltree::Node<'_, '_>) -> Result<BezPath, String> {
    let cx = opt_length(el, "cx", 0.0)?;
    let cy = opt_length(el, "cy", 0.0)?;
    let rx = opt_length(el, "rx", 0.0)?;
    let ry = opt_length(el, "ry", 0.0)?;
    if rx <= 0.0 || ry <= 0.0 {
        return Err("Ellipse radii rx and ry must be positive".into());
    }
    let mut path = Ellipse::new((cx, cy), (rx, ry), 0.0).to_path(SHAPE_TOLERANCE);
    path.close_path();
    Ok(path)
}

fn parse_polygon_shape(el: roxmltree::Node<'_, '_>) -> Result<BezPath, String> {
    let raw = el
        .attribute("points")
        .ok_or_else(|| "Missing polygon points attribute".to_string())?;
    let coords = parse_number_list(raw)?;
    if coords.len() % 2 != 0 {
        return Err("Polygon points must have an even number of coordinates".into());
    }
    if coords.len() < 6 {
        return Err("Polygon requires at least 3 coordinate pairs".into());
    }
    let mut path = BezPath::new();
    path.move_to(Point::new(coords[0], coords[1]));
    for pair in coords[2..].chunks_exact(2) {
        path.line_to(Point::new(pair[0], pair[1]));
    }
    path.close_path();
    Ok(path)
}

fn parse_line_shape(el: roxmltree::Node<'_, '_>) -> Result<BezPath, String> {
    let x1 = opt_length(el, "x1", 0.0)?;
    let y1 = opt_length(el, "y1", 0.0)?;
    let x2 = opt_length(el, "x2", 0.0)?;
    let y2 = opt_length(el, "y2", 0.0)?;
    let mut path = BezPath::new();
    path.move_to(Point::new(x1, y1));
    path.line_to(Point::new(x2, y2));
    Ok(path)
}

fn parse_polyline_shape(el: roxmltree::Node<'_, '_>) -> Result<(BezPath, bool), String> {
    let raw = el
        .attribute("points")
        .ok_or_else(|| "Missing polyline points attribute".to_string())?;
    let coords = parse_number_list(raw)?;
    if coords.len() % 2 != 0 {
        return Err("Polyline points must have an even number of coordinates".into());
    }
    if coords.len() < 4 {
        return Err("Polyline requires at least 2 coordinate pairs".into());
    }
    let mut path = BezPath::new();
    path.move_to(Point::new(coords[0], coords[1]));
    for pair in coords[2..].chunks_exact(2) {
        path.line_to(Point::new(pair[0], pair[1]));
    }
    Ok((path, coords.len() >= 6))
}

fn opt_length(el: roxmltree::Node<'_, '_>, attr: &str, default: f64) -> Result<f64, String> {
    match el.attribute(attr) {
        Some(raw) => parse_length(raw, attr),
        None => Ok(default),
    }
}

fn parse_length(raw: &str, attr: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("Empty {attr} attribute"));
    }
    let num_str = if trimmed.len() >= 2
        && trimmed.as_bytes()[trimmed.len() - 2..].eq_ignore_ascii_case(b"px")
    {
        &trimmed[..trimmed.len() - 2]
    } else if trimmed.ends_with('%')
        || trimmed
            .as_bytes()
            .last()
            .is_some_and(u8::is_ascii_alphabetic)
    {
        return Err(format!(
            "Unsupported unit in {attr} attribute {raw:?} (use user units or px)"
        ));
    } else {
        trimmed
    };
    let val: f64 = num_str
        .parse()
        .map_err(|_| format!("Invalid {attr} attribute: {raw:?}"))?;
    if !val.is_finite() {
        return Err(format!("Non-finite {attr} attribute: {raw:?}"));
    }
    Ok(val)
}

fn parse_alpha_value(raw: &str, prop: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("Empty {prop} value"));
    }
    let val = if let Some(pct) = trimmed.strip_suffix('%') {
        let p: f64 = pct
            .trim()
            .parse()
            .map_err(|_| format!("Invalid {prop} percentage: {raw:?}"))?;
        if !p.is_finite() {
            return Err(format!("Non-finite {prop} value: {raw:?}"));
        }
        p / 100.0
    } else {
        let v: f64 = trimmed
            .parse()
            .map_err(|_| format!("Invalid {prop} value: {raw:?}"))?;
        if !v.is_finite() {
            return Err(format!("Non-finite {prop} value: {raw:?}"));
        }
        v
    };
    Ok(val.clamp(0.0, 1.0))
}

fn parse_number_list(s: &str) -> Result<Vec<f64>, String> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut nums = Vec::new();

    let skip_ws = |idx: &mut usize| {
        while *idx < len && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };

    skip_ws(&mut i);
    while i < len {
        let start = i;
        if bytes[i] == b'+' || bytes[i] == b'-' {
            i += 1;
        }
        let mut has_digits = false;
        while i < len && bytes[i].is_ascii_digit() {
            has_digits = true;
            i += 1;
        }
        if i < len && bytes[i] == b'.' {
            i += 1;
            while i < len && bytes[i].is_ascii_digit() {
                has_digits = true;
                i += 1;
            }
        }
        if !has_digits {
            return Err(format!("Invalid number list: {s:?}"));
        }
        if i < len && (bytes[i] == b'e' || bytes[i] == b'E') {
            i += 1;
            if i < len && (bytes[i] == b'+' || bytes[i] == b'-') {
                i += 1;
            }
            let mut exp_digits = false;
            while i < len && bytes[i].is_ascii_digit() {
                exp_digits = true;
                i += 1;
            }
            if !exp_digits {
                return Err(format!("Invalid exponent in number list: {s:?}"));
            }
        }
        let val: f64 = s[start..i]
            .parse()
            .map_err(|_| format!("Invalid number in {s:?}"))?;
        if !val.is_finite() {
            return Err("Non-finite number in SVG".into());
        }
        nums.push(val);

        let after_num = i;
        skip_ws(&mut i);
        if i < len && bytes[i] == b',' {
            i += 1;
            skip_ws(&mut i);
            if i >= len {
                return Err(format!("Trailing comma in number list: {s:?}"));
            }
            if bytes[i] == b',' {
                return Err(format!("Unexpected comma in number list: {s:?}"));
            }
        } else if i == after_num && i < len && !matches!(bytes[i], b'+' | b'-' | b'.') {
            return Err(format!("Unexpected character in number list: {s:?}"));
        }
    }
    Ok(nums)
}

fn parse_transform(s: &str) -> Result<Affine, String> {
    let trimmed = s.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return Ok(Affine::IDENTITY);
    }
    let bytes = trimmed.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut out = Affine::IDENTITY;

    let skip_ws = |idx: &mut usize| {
        while *idx < len && bytes[*idx].is_ascii_whitespace() {
            *idx += 1;
        }
    };

    while i < len {
        skip_ws(&mut i);
        if i >= len {
            break;
        }
        let name_start = i;
        while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'-' || bytes[i] == b'_')
        {
            i += 1;
        }
        if i == name_start {
            return Err(format!("Invalid SVG transform: {s:?}"));
        }
        let name = &trimmed[name_start..i];
        skip_ws(&mut i);
        if i >= len || bytes[i] != b'(' {
            return Err(format!("Expected '(' after transform '{name}'"));
        }
        i += 1;
        let args_start = i;
        while i < len && bytes[i] != b')' {
            i += 1;
        }
        if i >= len {
            return Err(format!("Unclosed '(' in transform '{name}'"));
        }
        let args_str = &trimmed[args_start..i];
        i += 1;

        let args = parse_number_list(args_str)
            .map_err(|_| format!("Invalid arguments for transform '{name}({args_str})'"))?;

        let step = match name.to_ascii_lowercase().as_str() {
            "matrix" => {
                if args.len() != 6 {
                    return Err(format!(
                        "transform matrix() expects 6 values, got {}",
                        args.len()
                    ));
                }
                Affine::new([args[0], args[1], args[2], args[3], args[4], args[5]])
            }
            "translate" => match args.as_slice() {
                [tx] => Affine::translate((*tx, 0.0)),
                [tx, ty] => Affine::translate((*tx, *ty)),
                _ => {
                    return Err(format!(
                        "transform translate() expects 1 or 2 values, got {}",
                        args.len()
                    ));
                }
            },
            "scale" => match args.as_slice() {
                [sx] => Affine::scale(*sx),
                [sx, sy] => Affine::scale_non_uniform(*sx, *sy),
                _ => {
                    return Err(format!(
                        "transform scale() expects 1 or 2 values, got {}",
                        args.len()
                    ));
                }
            },
            "rotate" => match args.as_slice() {
                [deg] => Affine::rotate(deg.to_radians()),
                [deg, cx, cy] => Affine::rotate_about(deg.to_radians(), (*cx, *cy)),
                _ => {
                    return Err(format!(
                        "transform rotate() expects 1 or 3 values, got {}",
                        args.len()
                    ));
                }
            },
            "skewx" => match args.as_slice() {
                [deg] => {
                    let rad = deg.to_radians();
                    if rad.cos().abs() < 1e-12 {
                        return Err(format!("Degenerate skewX angle: {deg}"));
                    }
                    Affine::skew(rad.tan(), 0.0)
                }
                _ => {
                    return Err(format!(
                        "transform skewX() expects 1 value, got {}",
                        args.len()
                    ));
                }
            },
            "skewy" => match args.as_slice() {
                [deg] => {
                    let rad = deg.to_radians();
                    if rad.cos().abs() < 1e-12 {
                        return Err(format!("Degenerate skewY angle: {deg}"));
                    }
                    Affine::skew(0.0, rad.tan())
                }
                _ => {
                    return Err(format!(
                        "transform skewY() expects 1 value, got {}",
                        args.len()
                    ));
                }
            },
            _ => return Err(format!("Unsupported SVG transform function: {name}")),
        };
        if !step.is_finite() {
            return Err(format!("Non-finite transform '{name}'"));
        }
        out = out * step;

        skip_ws(&mut i);
        if i < len && bytes[i] == b',' {
            i += 1;
            skip_ws(&mut i);
            if i >= len {
                return Err(format!("Trailing comma in transform: {s:?}"));
            }
        }
    }

    if !out.is_finite() {
        return Err("Non-finite combined SVG transform".into());
    }
    Ok(out)
}

fn strip_css_comments(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("/*") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let end = after
            .find("*/")
            .ok_or_else(|| "Unclosed CSS comment in style attribute".to_string())?;
        rest = &after[end + 2..];
    }
    out.push_str(rest);
    Ok(out)
}

fn strip_important(v: &str) -> &str {
    let t = v.trim();
    if t.len() >= 9 && t.as_bytes()[t.len() - 9..].eq_ignore_ascii_case(b"important") {
        let prefix = t[..t.len() - 9].trim_end();
        if let Some(before_bang) = prefix.strip_suffix('!') {
            return before_bang.trim_end();
        }
    }
    t
}

fn set_raw_prop<'a>(raw: &mut RawProps<'a>, key: &str, value: &'a str, from_style: bool) {
    match key {
        "display" => raw.display = Some(value),
        "visibility" => raw.visibility = Some(value),
        "color" => raw.color = Some(value),
        "fill" => raw.fill = Some(value),
        "fill-opacity" => raw.fill_opacity = Some(value),
        "fill-rule" => raw.fill_rule = Some(value),
        "stroke" => raw.stroke = Some(value),
        "stroke-width" => raw.stroke_width = Some(value),
        "stroke-opacity" => raw.stroke_opacity = Some(value),
        "stroke-linecap" => raw.stroke_linecap = Some(value),
        "stroke-linejoin" => raw.stroke_linejoin = Some(value),
        "stroke-miterlimit" => raw.stroke_miterlimit = Some(value),
        "stroke-dasharray" => raw.stroke_dasharray = Some(value),
        "paint-order" => raw.paint_order = Some(value),
        "vector-effect" => raw.vector_effect = Some(value),
        "opacity" => raw.opacity = Some(value),
        "mix-blend-mode" => raw.mix_blend_mode = Some(value),
        "clip-path" => raw.clip_path = Some(value),
        "clip" => raw.clip = Some(value),
        "mask" => raw.mask = Some(value),
        "filter" => raw.filter = Some(value),
        "backdrop-filter" => raw.backdrop_filter = Some(value),
        "marker" => raw.marker = Some(value),
        "marker-start" => raw.marker_start = Some(value),
        "marker-mid" => raw.marker_mid = Some(value),
        "marker-end" => raw.marker_end = Some(value),
        "transform" if from_style => raw.css_transform = Some(value),
        "transform-origin" => raw.transform_origin = Some(value),
        _ => {}
    }
}

fn resolve_style(
    el: roxmltree::Node<'_, '_>,
    parent: &StyleState,
    is_container: bool,
) -> Result<ElementStyle, String> {
    let cleaned_style = match el.attribute("style") {
        Some(s) => Some(strip_css_comments(s)?),
        None => None,
    };

    let mut raw = RawProps::default();
    for attr in el.attributes() {
        if attr.namespace().is_some() {
            continue;
        }
        set_raw_prop(&mut raw, attr.name(), attr.value().trim(), false);
    }
    if let Some(style_str) = &cleaned_style {
        for decl in style_str.split(';') {
            let decl = decl.trim();
            if decl.is_empty() {
                continue;
            }
            let Some((k, v)) = decl.split_once(':') else {
                return Err(format!("Invalid CSS style declaration: {decl:?}"));
            };
            let key = k.trim().to_ascii_lowercase();
            let val = strip_important(v);
            set_raw_prop(&mut raw, &key, val, true);
        }
    }

    if raw.display.is_some_and(|v| v.eq_ignore_ascii_case("none")) {
        return Ok(ElementStyle {
            inherited: parent.clone(),
            blend: "normal".into(),
            display_none: true,
        });
    }

    if let Some(v) = raw.transform_origin {
        let norm: String = v
            .split_ascii_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .to_ascii_lowercase();
        if !matches!(norm.as_str(), "0" | "0px" | "0 0" | "0px 0px") {
            return Err(
                "transform-origin is not supported; flatten transforms before importing".into(),
            );
        }
    }
    if let Some(v) = raw.css_transform {
        if !v.eq_ignore_ascii_case("none") {
            return Err(
                "CSS style transform is not supported; use the SVG transform attribute".into(),
            );
        }
    }
    if let Some(v) = raw.clip_path {
        if !v.eq_ignore_ascii_case("none") {
            return Err("clip-path is not supported; apply clipping before importing".into());
        }
    }
    if let Some(v) = raw.clip {
        if !v.eq_ignore_ascii_case("auto") {
            return Err("clip is not supported; apply clipping before importing".into());
        }
    }
    if let Some(v) = raw.mask {
        if !v.eq_ignore_ascii_case("none") {
            return Err("mask is not supported; flatten masks before importing".into());
        }
    }
    if let Some(v) = raw.filter {
        if !v.eq_ignore_ascii_case("none") {
            return Err("filter effects are not supported".into());
        }
    }
    if let Some(v) = raw.backdrop_filter {
        if !v.eq_ignore_ascii_case("none") {
            return Err("backdrop-filter effects are not supported".into());
        }
    }
    if let Some(v) = raw.vector_effect {
        if !v.eq_ignore_ascii_case("none") {
            return Err(
                "vector-effect is not supported; expand vector effects before importing".into(),
            );
        }
    }
    for marker in [raw.marker, raw.marker_start, raw.marker_mid, raw.marker_end]
        .into_iter()
        .flatten()
    {
        if !marker.eq_ignore_ascii_case("none") {
            return Err(
                "SVG markers are not supported; expand markers to paths before importing".into(),
            );
        }
    }
    if let Some(v) = raw.opacity {
        if !v.eq_ignore_ascii_case("inherit") {
            let alpha = parse_alpha_value(v, "opacity")?;
            if alpha < 1.0 - 1e-6 {
                return Err("Opacity < 1 is not supported; flatten alpha before importing".into());
            }
        }
    }

    let mut state = parent.clone();

    if let Some(v) = raw.visibility {
        if !v.eq_ignore_ascii_case("inherit") {
            match v.to_ascii_lowercase().as_str() {
                "visible" => state.visible = true,
                "hidden" | "collapse" => state.visible = false,
                _ => return Err(format!("Invalid visibility value: {v:?}")),
            }
        }
    }
    if let Some(v) = raw.color {
        if !v.eq_ignore_ascii_case("inherit") {
            state.current_color = match parse_paint_spec(v)? {
                PaintValue::Rgb(rgb) => Ok(rgb),
                PaintValue::Unsupported(msg) => Err(msg),
                PaintValue::None | PaintValue::CurrentColor | PaintValue::Url(_) => {
                    Err(format!("Invalid color property value: {v:?}"))
                }
            };
        }
    }
    if let Some(v) = raw.fill {
        if !v.eq_ignore_ascii_case("inherit") {
            state.fill = parse_paint_spec(v)?;
        }
    }
    if let Some(v) = raw.fill_opacity {
        if !v.eq_ignore_ascii_case("inherit") {
            state.fill_opacity = parse_alpha_value(v, "fill-opacity")?;
        }
    }
    if let Some(v) = raw.fill_rule {
        if !v.eq_ignore_ascii_case("inherit") {
            match v.to_ascii_lowercase().as_str() {
                "nonzero" => state.fill_rule_evenodd = false,
                "evenodd" => state.fill_rule_evenodd = true,
                _ => return Err(format!("Unsupported fill-rule: {v:?}")),
            }
        }
    }
    if let Some(v) = raw.stroke {
        if !v.eq_ignore_ascii_case("inherit") {
            state.stroke = parse_paint_spec(v)?;
        }
    }
    if let Some(v) = raw.stroke_width {
        if !v.eq_ignore_ascii_case("inherit") {
            let w = parse_length(v, "stroke-width")?;
            if w < 0.0 {
                return Err("Negative stroke-width is not valid".into());
            }
            state.stroke_width = w;
        }
    }
    if let Some(v) = raw.stroke_opacity {
        if !v.eq_ignore_ascii_case("inherit") {
            state.stroke_opacity = parse_alpha_value(v, "stroke-opacity")?;
        }
    }
    if let Some(v) = raw.stroke_linecap {
        if !v.eq_ignore_ascii_case("inherit") {
            state.stroke_linecap = match v.to_ascii_lowercase().as_str() {
                "butt" => Cap::Butt,
                "round" => Cap::Round,
                "square" => Cap::Square,
                _ => return Err(format!("Unsupported stroke-linecap: {v:?}")),
            };
        }
    }
    if let Some(v) = raw.stroke_linejoin {
        if !v.eq_ignore_ascii_case("inherit") {
            state.stroke_linejoin = match v.to_ascii_lowercase().as_str() {
                "miter" => Join::Miter,
                "round" => Join::Round,
                "bevel" => Join::Bevel,
                _ => return Err(format!("Unsupported stroke-linejoin: {v:?}")),
            };
        }
    }
    if let Some(v) = raw.stroke_miterlimit {
        if !v.eq_ignore_ascii_case("inherit") {
            let limit: f64 = v
                .trim()
                .parse()
                .map_err(|_| format!("Invalid stroke-miterlimit: {v:?}"))?;
            if !limit.is_finite() || limit < 1.0 {
                return Err(format!(
                    "Invalid stroke-miterlimit: {v:?} (must be finite and >= 1)"
                ));
            }
            if limit > MAX_MITER_LIMIT {
                return Err(format!(
                    "stroke-miterlimit {limit} exceeds maximum supported limit ({MAX_MITER_LIMIT})"
                ));
            }
            state.stroke_miterlimit = limit;
        }
    }
    if let Some(v) = raw.stroke_dasharray {
        if !v.eq_ignore_ascii_case("inherit") {
            state.stroke_dashed = !v.eq_ignore_ascii_case("none");
        }
    }
    if let Some(v) = raw.paint_order {
        if !v.eq_ignore_ascii_case("inherit") {
            state.paint_order = parse_paint_order(v)?;
        }
    }

    let blend = match raw.mix_blend_mode {
        Some(v) => {
            let mode = v.to_ascii_lowercase();
            if !matches!(mode.as_str(), "normal" | "multiply" | "screen" | "lighten") {
                return Err(format!(
                    "Unsupported mix-blend-mode: {v} (supported: normal, multiply, screen, lighten)"
                ));
            }
            if is_container && mode != "normal" {
                return Err(
                    "Group-level mix-blend-mode is not supported; apply mix-blend-mode to individual shapes"
                        .into(),
                );
            }
            mode
        }
        None => "normal".into(),
    };

    Ok(ElementStyle {
        inherited: state,
        blend,
        display_none: false,
    })
}

fn parse_paint_order(raw: &str) -> Result<PaintOrder, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Empty paint-order value".into());
    }
    if trimmed.eq_ignore_ascii_case("normal") {
        return Ok(PaintOrder::FillFirst);
    }
    let tokens: Vec<&str> = trimmed.split_ascii_whitespace().collect();
    if tokens.is_empty() || tokens.len() > 3 {
        return Err(format!("Unsupported paint-order: {raw:?}"));
    }
    let mut fill_pos: Option<usize> = None;
    let mut stroke_pos: Option<usize> = None;
    let mut seen_markers = false;
    for (idx, tok) in tokens.iter().enumerate() {
        match tok.to_ascii_lowercase().as_str() {
            "fill" => {
                if fill_pos.is_some() {
                    return Err(format!("Unsupported paint-order (duplicate fill): {raw:?}"));
                }
                fill_pos = Some(idx);
            }
            "stroke" => {
                if stroke_pos.is_some() {
                    return Err(format!(
                        "Unsupported paint-order (duplicate stroke): {raw:?}"
                    ));
                }
                stroke_pos = Some(idx);
            }
            "markers" => {
                if seen_markers {
                    return Err(format!(
                        "Unsupported paint-order (duplicate markers): {raw:?}"
                    ));
                }
                seen_markers = true;
            }
            _ => return Err(format!("Unsupported paint-order: {raw:?}")),
        }
    }
    let stroke_first = match (stroke_pos, fill_pos) {
        (Some(s), Some(f)) => s < f,
        (Some(_), None) => true,
        (None, _) => false,
    };
    Ok(if stroke_first {
        PaintOrder::StrokeFirst
    } else {
        PaintOrder::FillFirst
    })
}

fn parse_paint_spec(raw: &str) -> Result<PaintValue, String> {
    let s = raw.trim();
    if s.is_empty() {
        return Err("Empty paint color".into());
    }
    let lower = s.to_ascii_lowercase();
    if lower == "none" {
        return Ok(PaintValue::None);
    }
    if lower == "currentcolor" {
        return Ok(PaintValue::CurrentColor);
    }
    if lower == "transparent" {
        return Ok(PaintValue::Unsupported(
            "Transparent colors are not supported; use opaque solid colors".into(),
        ));
    }
    if s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("url(")) {
        return Ok(parse_url_paint_ref(s));
    }
    if lower == "context-fill" || lower == "context-stroke" {
        return Ok(PaintValue::Unsupported(format!(
            "Unsupported SVG paint: {s}"
        )));
    }
    if s.starts_with('#') {
        return parse_hex_color(s);
    }
    if let Some(inner) = strip_func(&lower, "rgb").or_else(|| strip_func(&lower, "rgba")) {
        return parse_rgb_func(inner, raw);
    }
    if let Some(inner) = strip_func(&lower, "hsl").or_else(|| strip_func(&lower, "hsla")) {
        return parse_hsl_func(inner, raw);
    }
    if let Some(rgb) = named_svg_color(&lower) {
        return Ok(PaintValue::Rgb(rgb));
    }
    Err(format!("Unsupported paint color: {raw:?}"))
}

fn parse_url_paint_ref(s: &str) -> PaintValue {
    let Some(inner_raw) = s[4..].strip_suffix(')') else {
        return PaintValue::Unsupported(format!(
            "Unsupported SVG paint reference {s:?}: only local url(#id) gradients without fallback are supported"
        ));
    };
    let inner = inner_raw.trim();
    let unquoted = if inner.len() >= 2
        && ((inner.starts_with('"') && inner.ends_with('"'))
            || (inner.starts_with('\'') && inner.ends_with('\'')))
    {
        inner[1..inner.len() - 1].trim()
    } else {
        inner
    };
    if unquoted.contains(')') {
        return PaintValue::Unsupported(format!(
            "Unsupported SVG paint reference {s:?}: complex url(...) with fallback is not supported"
        ));
    }
    let Some(id) = unquoted.strip_prefix('#') else {
        return PaintValue::Unsupported(format!(
            "External SVG paint reference {s:?} is not supported; use local url(#id) gradients"
        ));
    };
    if id.is_empty() || id.chars().any(|c| c.is_ascii_whitespace() || c == '#') {
        return PaintValue::Unsupported(format!(
            "Invalid SVG paint reference {s:?}: expected local url(#id)"
        ));
    }
    PaintValue::Url(id.to_string())
}

fn strip_func<'a>(lower: &'a str, name: &str) -> Option<&'a str> {
    let rest = lower.strip_prefix(name)?;
    let rest = rest.strip_prefix('(')?;
    rest.strip_suffix(')')
}

fn parse_hex_color(s: &str) -> Result<PaintValue, String> {
    let b = s.as_bytes();
    if !b[1..].iter().all(u8::is_ascii_hexdigit) {
        return Err(format!("Invalid hex color: {s:?}"));
    }
    let hex_byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).ok();
    let hex_nibble = |i: usize| u8::from_str_radix(&s[i..i + 1], 16).ok().map(|v| v * 17);
    match b.len() {
        7 => Ok(PaintValue::Rgb([
            hex_byte(1).unwrap(),
            hex_byte(3).unwrap(),
            hex_byte(5).unwrap(),
        ])),
        4 => Ok(PaintValue::Rgb([
            hex_nibble(1).unwrap(),
            hex_nibble(2).unwrap(),
            hex_nibble(3).unwrap(),
        ])),
        9 => {
            let a = hex_byte(7).unwrap();
            if a < 255 {
                return Ok(PaintValue::Unsupported(
                    "Semi-transparent colors are not supported; use opaque solid colors".into(),
                ));
            }
            Ok(PaintValue::Rgb([
                hex_byte(1).unwrap(),
                hex_byte(3).unwrap(),
                hex_byte(5).unwrap(),
            ]))
        }
        5 => {
            let a = hex_nibble(4).unwrap();
            if a < 255 {
                return Ok(PaintValue::Unsupported(
                    "Semi-transparent colors are not supported; use opaque solid colors".into(),
                ));
            }
            Ok(PaintValue::Rgb([
                hex_nibble(1).unwrap(),
                hex_nibble(2).unwrap(),
                hex_nibble(3).unwrap(),
            ]))
        }
        _ => Err(format!("Invalid hex color: {s:?}")),
    }
}

fn split_css_color_args<'a>(
    inner: &'a str,
    raw: &str,
) -> Result<([&'a str; 3], Option<&'a str>), String> {
    if inner.contains(',') {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if !(parts.len() == 3 || parts.len() == 4) || parts.iter().any(|p| p.is_empty()) {
            return Err(format!("Invalid CSS color syntax: {raw:?}"));
        }
        Ok(([parts[0], parts[1], parts[2]], parts.get(3).copied()))
    } else {
        let mut slash = inner.split('/');
        let channels_str = slash.next().unwrap_or("").trim();
        let alpha = slash.next().map(str::trim);
        if slash.next().is_some() || alpha == Some("") {
            return Err(format!("Invalid CSS color syntax: {raw:?}"));
        }
        let channels: Vec<&str> = channels_str.split_ascii_whitespace().collect();
        if channels.len() != 3 {
            return Err(format!("Invalid CSS color syntax: {raw:?}"));
        }
        Ok(([channels[0], channels[1], channels[2]], alpha))
    }
}

fn parse_rgb_func(inner: &str, raw: &str) -> Result<PaintValue, String> {
    let ([rs, gs, bs], alpha_opt) = split_css_color_args(inner, raw)?;
    let parse_chan = |c: &str| -> Result<u8, String> {
        if let Some(pct) = c.strip_suffix('%') {
            let v: f64 = pct
                .trim()
                .parse()
                .map_err(|_| format!("Invalid RGB channel in {raw:?}"))?;
            if !v.is_finite() {
                return Err(format!("Non-finite RGB channel in {raw:?}"));
            }
            Ok(((v / 100.0) * 255.0).clamp(0.0, 255.0).round() as u8)
        } else {
            let v: f64 = c
                .parse()
                .map_err(|_| format!("Invalid RGB channel in {raw:?}"))?;
            if !v.is_finite() {
                return Err(format!("Non-finite RGB channel in {raw:?}"));
            }
            Ok(v.clamp(0.0, 255.0).round() as u8)
        }
    };
    let r = parse_chan(rs)?;
    let g = parse_chan(gs)?;
    let b = parse_chan(bs)?;
    if let Some(alpha_str) = alpha_opt {
        let alpha = parse_alpha_value(alpha_str, "color alpha")?;
        if alpha < 1.0 - 1e-6 {
            return Ok(PaintValue::Unsupported(
                "Semi-transparent colors are not supported; use opaque solid colors".into(),
            ));
        }
    }
    Ok(PaintValue::Rgb([r, g, b]))
}

fn parse_hsl_func(inner: &str, raw: &str) -> Result<PaintValue, String> {
    let ([hs, ss, ls], alpha_opt) = split_css_color_args(inner, raw)?;
    let h_deg = parse_hue_degrees(hs, raw)?;
    let s = parse_percent_unit(ss, raw)?.clamp(0.0, 100.0) / 100.0;
    let l = parse_percent_unit(ls, raw)?.clamp(0.0, 100.0) / 100.0;
    if let Some(alpha_str) = alpha_opt {
        let alpha = parse_alpha_value(alpha_str, "color alpha")?;
        if alpha < 1.0 - 1e-6 {
            return Ok(PaintValue::Unsupported(
                "Semi-transparent colors are not supported; use opaque solid colors".into(),
            ));
        }
    }
    let h = h_deg.rem_euclid(360.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = if hp < 1.0 {
        (c, x, 0.0)
    } else if hp < 2.0 {
        (x, c, 0.0)
    } else if hp < 3.0 {
        (0.0, c, x)
    } else if hp < 4.0 {
        (0.0, x, c)
    } else if hp < 5.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    let m = l - c / 2.0;
    let to_u8 = |v: f64| ((v + m) * 255.0).clamp(0.0, 255.0).round() as u8;
    Ok(PaintValue::Rgb([to_u8(r1), to_u8(g1), to_u8(b1)]))
}

fn parse_hue_degrees(s: &str, raw: &str) -> Result<f64, String> {
    let (num_str, mult) = if let Some(p) = s.strip_suffix("deg") {
        (p, 1.0)
    } else if let Some(p) = s.strip_suffix("grad") {
        (p, 0.9)
    } else if let Some(p) = s.strip_suffix("rad") {
        (p, 180.0 / PI)
    } else if let Some(p) = s.strip_suffix("turn") {
        (p, 360.0)
    } else {
        (s, 1.0)
    };
    let v: f64 = num_str
        .parse()
        .map_err(|_| format!("Invalid HSL hue in {raw:?}"))?;
    if !v.is_finite() {
        return Err(format!("Non-finite HSL hue in {raw:?}"));
    }
    Ok(v * mult)
}

fn parse_percent_unit(s: &str, raw: &str) -> Result<f64, String> {
    let pct = s
        .strip_suffix('%')
        .ok_or_else(|| format!("Expected percentage in {raw:?}"))?;
    let v: f64 = pct
        .trim()
        .parse()
        .map_err(|_| format!("Invalid percentage in {raw:?}"))?;
    if !v.is_finite() {
        return Err(format!("Non-finite percentage in {raw:?}"));
    }
    Ok(v)
}

fn named_svg_color(name: &str) -> Option<[u8; 3]> {
    Some(match name {
        "aliceblue" => [0xf0, 0xf8, 0xff],
        "antiquewhite" => [0xfa, 0xeb, 0xd7],
        "aqua" | "cyan" => [0x00, 0xff, 0xff],
        "aquamarine" => [0x7f, 0xff, 0xd4],
        "azure" => [0xf0, 0xff, 0xff],
        "beige" => [0xf5, 0xf5, 0xdc],
        "bisque" => [0xff, 0xe4, 0xc4],
        "black" => [0x00, 0x00, 0x00],
        "blanchedalmond" => [0xff, 0xeb, 0xcd],
        "blue" => [0x00, 0x00, 0xff],
        "blueviolet" => [0x8a, 0x2b, 0xe2],
        "brown" => [0xa5, 0x2a, 0x2a],
        "burlywood" => [0xde, 0xb8, 0x87],
        "cadetblue" => [0x5f, 0x9e, 0xa0],
        "chartreuse" => [0x7f, 0xff, 0x00],
        "chocolate" => [0xd2, 0x69, 0x1e],
        "coral" => [0xff, 0x7f, 0x50],
        "cornflowerblue" => [0x64, 0x95, 0xed],
        "cornsilk" => [0xff, 0xf8, 0xdc],
        "crimson" => [0xdc, 0x14, 0x3c],
        "darkblue" => [0x00, 0x00, 0x8b],
        "darkcyan" => [0x00, 0x8b, 0x8b],
        "darkgoldenrod" => [0xb8, 0x86, 0x0b],
        "darkgray" | "darkgrey" => [0xa9, 0xa9, 0xa9],
        "darkgreen" => [0x00, 0x64, 0x00],
        "darkkhaki" => [0xbd, 0xb7, 0x6b],
        "darkmagenta" => [0x8b, 0x00, 0x8b],
        "darkolivegreen" => [0x55, 0x6b, 0x2f],
        "darkorange" => [0xff, 0x8c, 0x00],
        "darkorchid" => [0x99, 0x32, 0xcc],
        "darkred" => [0x8b, 0x00, 0x00],
        "darksalmon" => [0xe9, 0x96, 0x7a],
        "darkseagreen" => [0x8f, 0xbc, 0x8f],
        "darkslateblue" => [0x48, 0x3d, 0x8b],
        "darkslategray" | "darkslategrey" => [0x2f, 0x4f, 0x4f],
        "darkturquoise" => [0x00, 0xce, 0xd1],
        "darkviolet" => [0x94, 0x00, 0xd3],
        "deeppink" => [0xff, 0x14, 0x93],
        "deepskyblue" => [0x00, 0xbf, 0xff],
        "dimgray" | "dimgrey" => [0x69, 0x69, 0x69],
        "dodgerblue" => [0x1e, 0x90, 0xff],
        "firebrick" => [0xb2, 0x22, 0x22],
        "floralwhite" => [0xff, 0xfa, 0xf0],
        "forestgreen" => [0x22, 0x8b, 0x22],
        "fuchsia" | "magenta" => [0xff, 0x00, 0xff],
        "gainsboro" => [0xdc, 0xdc, 0xdc],
        "ghostwhite" => [0xf8, 0xf8, 0xff],
        "gold" => [0xff, 0xd7, 0x00],
        "goldenrod" => [0xda, 0xa5, 0x20],
        "gray" | "grey" => [0x80, 0x80, 0x80],
        "green" => [0x00, 0x80, 0x00],
        "greenyellow" => [0xad, 0xff, 0x2f],
        "honeydew" => [0xf0, 0xff, 0xf0],
        "hotpink" => [0xff, 0x69, 0xb4],
        "indianred" => [0xcd, 0x5c, 0x5c],
        "indigo" => [0x4b, 0x00, 0x82],
        "ivory" => [0xff, 0xff, 0xf0],
        "khaki" => [0xf0, 0xe6, 0x8c],
        "lavender" => [0xe6, 0xe6, 0xfa],
        "lavenderblush" => [0xff, 0xf0, 0xf5],
        "lawngreen" => [0x7c, 0xfc, 0x00],
        "lemonchiffon" => [0xff, 0xfa, 0xcd],
        "lightblue" => [0xad, 0xd8, 0xe6],
        "lightcoral" => [0xf0, 0x80, 0x80],
        "lightcyan" => [0xe0, 0xff, 0xff],
        "lightgoldenrodyellow" => [0xfa, 0xfa, 0xd2],
        "lightgray" | "lightgrey" => [0xd3, 0xd3, 0xd3],
        "lightgreen" => [0x90, 0xee, 0x90],
        "lightpink" => [0xff, 0xb6, 0xc1],
        "lightsalmon" => [0xff, 0xa0, 0x7a],
        "lightseagreen" => [0x20, 0xb2, 0xaa],
        "lightskyblue" => [0x87, 0xce, 0xfa],
        "lightslategray" | "lightslategrey" => [0x77, 0x88, 0x99],
        "lightsteelblue" => [0xb0, 0xc4, 0xde],
        "lightyellow" => [0xff, 0xff, 0xe0],
        "lime" => [0x00, 0xff, 0x00],
        "limegreen" => [0x32, 0xcd, 0x32],
        "linen" => [0xfa, 0xf0, 0xe6],
        "maroon" => [0x80, 0x00, 0x00],
        "mediumaquamarine" => [0x66, 0xcd, 0xaa],
        "mediumblue" => [0x00, 0x00, 0xcd],
        "mediumorchid" => [0xba, 0x55, 0xd3],
        "mediumpurple" => [0x93, 0x70, 0xdb],
        "mediumseagreen" => [0x3c, 0xb3, 0x71],
        "mediumslateblue" => [0x7b, 0x68, 0xee],
        "mediumspringgreen" => [0x00, 0xfa, 0x9a],
        "mediumturquoise" => [0x48, 0xd1, 0xcc],
        "mediumvioletred" => [0xc7, 0x15, 0x85],
        "midnightblue" => [0x19, 0x19, 0x70],
        "mintcream" => [0xf5, 0xff, 0xfa],
        "mistyrose" => [0xff, 0xe4, 0xe1],
        "moccasin" => [0xff, 0xe4, 0xb5],
        "navajowhite" => [0xff, 0xde, 0xad],
        "navy" => [0x00, 0x00, 0x80],
        "oldlace" => [0xfd, 0xf5, 0xe6],
        "olive" => [0x80, 0x80, 0x00],
        "olivedrab" => [0x6b, 0x8e, 0x23],
        "orange" => [0xff, 0xa5, 0x00],
        "orangered" => [0xff, 0x45, 0x00],
        "orchid" => [0xda, 0x70, 0xd6],
        "palegoldenrod" => [0xee, 0xe8, 0xaa],
        "palegreen" => [0x98, 0xfb, 0x98],
        "paleturquoise" => [0xaf, 0xee, 0xee],
        "palevioletred" => [0xdb, 0x70, 0x93],
        "papayawhip" => [0xff, 0xef, 0xd5],
        "peachpuff" => [0xff, 0xda, 0xb9],
        "peru" => [0xcd, 0x85, 0x3f],
        "pink" => [0xff, 0xc0, 0xcb],
        "plum" => [0xdd, 0xa0, 0xdd],
        "powderblue" => [0xb0, 0xe0, 0xe6],
        "purple" => [0x80, 0x00, 0x80],
        "rebeccapurple" => [0x66, 0x33, 0x99],
        "red" => [0xff, 0x00, 0x00],
        "rosybrown" => [0xbc, 0x8f, 0x8f],
        "royalblue" => [0x41, 0x69, 0xe1],
        "saddlebrown" => [0x8b, 0x45, 0x13],
        "salmon" => [0xfa, 0x80, 0x72],
        "sandybrown" => [0xf4, 0xa4, 0x60],
        "seagreen" => [0x2e, 0x8b, 0x57],
        "seashell" => [0xff, 0xf5, 0xee],
        "sienna" => [0xa0, 0x52, 0x2d],
        "silver" => [0xc0, 0xc0, 0xc0],
        "skyblue" => [0x87, 0xce, 0xeb],
        "slateblue" => [0x6a, 0x5a, 0xcd],
        "slategray" | "slategrey" => [0x70, 0x80, 0x90],
        "snow" => [0xff, 0xfa, 0xfa],
        "springgreen" => [0x00, 0xff, 0x7f],
        "steelblue" => [0x46, 0x82, 0xb4],
        "tan" => [0xd2, 0xb4, 0x8c],
        "teal" => [0x00, 0x80, 0x80],
        "thistle" => [0xd8, 0xbf, 0xd8],
        "tomato" => [0xff, 0x63, 0x47],
        "turquoise" => [0x40, 0xe0, 0xd0],
        "violet" => [0xee, 0x82, 0xee],
        "wheat" => [0xf5, 0xde, 0xb3],
        "white" => [0xff, 0xff, 0xff],
        "whitesmoke" => [0xf5, 0xf5, 0xf5],
        "yellow" => [0xff, 0xff, 0x00],
        "yellowgreen" => [0x9a, 0xcd, 0x32],
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_palette() -> crate::pack::Palette {
        crate::pack::editorial_warm().palette
    }

    fn assert_rect_near(actual: Rect, expected: Rect, eps: f64) {
        assert!(
            (actual.x0 - expected.x0).abs() <= eps
                && (actual.y0 - expected.y0).abs() <= eps
                && (actual.x1 - expected.x1).abs() <= eps
                && (actual.y1 - expected.y1).abs() <= eps,
            "rect mismatch: actual={actual:?}, expected={expected:?} (eps={eps})"
        );
    }

    #[test]
    fn scene_add_order_hit_and_validate() {
        let mut s = Scene::default();
        let rect = s.add(Node::new("Rect", 10.0, 10.0));
        let frame = s.add(Node::new("Frame", 0.0, 0.0));
        let mut circle = Node::new("Circle", 40.0, 40.0);
        circle.scale = 1.5;
        let circle = s.add(circle);

        assert_eq!(s.order, vec![frame, rect, circle]);
        assert!(s.validate().is_ok());

        // Topmost layer wins hit testing.
        assert_eq!(s.hit(130.0, 130.0), Some(circle));
        assert_eq!(s.hit(20.0, 20.0), Some(rect));
        assert_eq!(s.hit(400.0, 400.0), Some(frame));
        assert_eq!(s.hit(500.0, 500.0), None);

        // Validation catches bad order, duplicates, non-finite coords, bad scale, bad blend, bad d.
        let mut dup = s.clone();
        dup.order.push(rect);
        assert!(dup.validate().is_err());

        let mut dup_same_len = s.clone();
        dup_same_len.order[0] = rect;
        assert!(dup_same_len.validate().is_err());

        let mut bad_scale = s.clone();
        bad_scale.nodes[rect].scale = 0.0;
        assert!(bad_scale.validate().is_err());

        let mut bad_coord = s.clone();
        bad_coord.nodes[rect].x = f64::NAN;
        assert!(bad_coord.validate().is_err());

        let mut bad_blend = s.clone();
        bad_blend.nodes[rect].blend = "bogus-blend".into();
        assert!(bad_blend.validate().is_err());

        let mut bad_path = s.clone();
        bad_path.nodes[rect].d = "Z".into();
        assert!(bad_path.validate().is_err());
    }

    #[test]
    fn svg_round_trip_preserves_geometry_names_fills_blends_and_order() {
        let pal = test_palette();
        let mut orig = Scene::default();
        let frame_id = orig.add(Node::new("Frame", 0.0, 0.0));

        let mut circle = Node::new("Circle", 50.0, 60.0);
        circle.scale = 1.25;
        circle.blend = "multiply".into();
        let circle_id = orig.add(circle);

        let mut custom = Node::new("Diamond", 200.0, 100.0);
        custom.name = r#"Hero & "Tag" <1>"#.into();
        custom.fill = "#22aacc".into();
        custom.blend = "screen".into();
        let custom_id = orig.add(custom);

        let mut tri = Node::new("Triangle", 10.0, 280.0);
        tri.fill = "danger".into();
        tri.blend = "lighten".into();
        let tri_id = orig.add(tri);

        let svg1 = orig.svg(&pal);
        let mut imported = Scene::default();
        let last_id = imported.import(&svg1).expect("round-trip import failed");
        assert!(imported.validate().is_ok());
        assert_eq!(imported.order.len(), orig.order.len());
        assert_eq!(last_id, *imported.order.last().unwrap());

        let expected_ids = [frame_id, circle_id, custom_id, tri_id];
        let expected_fills = [
            pal.surface.as_str(),
            pal.accent.as_str(),
            "#22aacc",
            pal.danger.as_str(),
        ];
        for ((&orig_id, &imp_id), &exp_fill) in expected_ids
            .iter()
            .zip(imported.order.iter())
            .zip(expected_fills.iter())
        {
            let a = &orig.nodes[orig_id];
            let b = &imported.nodes[imp_id];
            assert_eq!(b.name, a.name);
            assert_eq!(b.fill, exp_fill);
            assert_eq!(b.blend, a.blend);
            assert_rect_near(b.bounds(), a.bounds(), 1e-4);
        }

        // Hit testing matches at representative points.
        for pt in [
            (125.0, 135.0),
            (260.0, 160.0),
            (70.0, 350.0),
            (420.0, 420.0),
        ] {
            let orig_name = orig.hit(pt.0, pt.1).map(|id| orig.nodes[id].name.clone());
            let imp_name = imported
                .hit(pt.0, pt.1)
                .map(|id| imported.nodes[id].name.clone());
            assert_eq!(imp_name, orig_name, "hit mismatch at {pt:?}");
        }

        // Second export is idempotent.
        let svg2 = imported.svg(&pal);
        assert_eq!(svg2, svg1);
    }

    #[test]
    fn import_nested_and_chained_transforms() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 400">
            <g transform="translate(100, 50)">
                <g transform="scale(2)">
                    <rect id="nested" x="5" y="10" width="10" height="20"
                          transform="translate(5, 0)" fill="#ff0000"/>
                </g>
            </g>
            <g transform="translate(200, 200) rotate(90)">
                <rect id="rotated" x="0" y="0" width="40" height="10" fill="#00ff00"/>
            </g>
            <rect id="pivot" x="10" y="20" width="20" height="10"
                  transform="rotate(180, 20, 25)" fill="#0000ff"/>
            <rect id="skewed" x="0" y="0" width="10" height="10"
                  transform="matrix(1, 0, 0, 1, 10, 20) skewX(45)" fill="#112233"/>
            <rect id="flipped" x="0" y="0" width="20" height="10"
                  transform="translate(50-10) scale(-1, 1)" fill="#445566"/>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(svg).expect("nested transforms should import");
        assert!(s.validate().is_ok());
        assert_eq!(s.order.len(), 5);

        // nested: (x=5..15, y=10..30) -> +5 => (10..20, 10..30) -> *2 => (20..40, 20..60) -> +(100,50) => (120..140, 70..110)
        assert_eq!(s.nodes[s.order[0]].name, "nested");
        assert_rect_near(
            s.nodes[s.order[0]].bounds(),
            Rect::new(120.0, 70.0, 140.0, 110.0),
            1e-6,
        );

        // rotated: (0..40, 0..10) rotated +90 deg CW around origin => (-10..0, 0..40) + (200, 200) => (190..200, 200..240)
        assert_eq!(s.nodes[s.order[1]].name, "rotated");
        assert_rect_near(
            s.nodes[s.order[1]].bounds(),
            Rect::new(190.0, 200.0, 200.0, 240.0),
            1e-6,
        );

        // pivot: 180 deg around its own center (20, 25) leaves bounds invariant (10..30, 20..30)
        assert_eq!(s.nodes[s.order[2]].name, "pivot");
        assert_rect_near(
            s.nodes[s.order[2]].bounds(),
            Rect::new(10.0, 20.0, 30.0, 30.0),
            1e-6,
        );

        // skewed: skewX(45) maps (0..10, 0..10) to x in 0..20, y in 0..10; translated by (10, 20) => (10..30, 20..30)
        assert_eq!(s.nodes[s.order[3]].name, "skewed");
        assert_rect_near(
            s.nodes[s.order[3]].bounds(),
            Rect::new(10.0, 20.0, 30.0, 30.0),
            1e-6,
        );

        // flipped: scale(-1, 1) on (0..20, 0..10) => (-20..0, 0..10), translate(50, -10) => (30..50, -10..0)
        assert_eq!(s.nodes[s.order[4]].name, "flipped");
        assert_rect_near(
            s.nodes[s.order[4]].bounds(),
            Rect::new(30.0, -10.0, 50.0, 0.0),
            1e-6,
        );
    }

    #[test]
    fn import_fill_styles_colors_inheritance_and_precedence() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" fill="none" color="#336699">
            <title>Test Icon</title>
            <desc>Metadata should be ignored</desc>
            <metadata><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"/></metadata>
            <defs><linearGradient id="unused"/></defs>
            <!-- Invisible spacer should be skipped cleanly -->
            <rect width="100" height="100" fill="none"/>
            <g display="none"><rect width="50" height="50" fill="url(#unused)" opacity="0.2"/></g>

            <rect id="short_hex" x="0" y="0" width="10" height="10" fill="#Fc5"/>
            <rect id="hex8_opaque" x="0" y="0" width="10" height="10" fill="#123456ff"/>
            <rect id="rgb_comma" x="0" y="0" width="10" height="10" style="fill: rgb(255, 128, 0); /* comment */ mix-blend-mode: multiply;"/>
            <rect id="rgb_modern" x="0" y="0" width="10" height="10" style="mix-blend-mode: screen; fill: rgb(100% 0% 50% / 100%) !important"/>
            <rect id="hsl_color" x="0" y="0" width="10" height="10" fill="hsl(120, 100%, 50%)"/>
            <rect id="named_color" x="0" y="0" width="10" height="10" fill="RebeccaPurple"/>
            <rect id="current_color" x="0" y="0" width="10" height="10" fill="currentColor"/>

            <g style="fill: #112233; stroke: #000000; fill-rule: evenodd; fill-opacity: 0.5">
                <rect id="override_all" x="0" y="0" width="10" height="10"
                      fill="#445566" stroke="none" stroke-width="2"
                      fill-rule="nonzero" fill-opacity="1" opacity="100%"
                      clip-path="none" mask="none" filter="none"
                      style="fill: #778899; mix-blend-mode: lighten"/>
            </g>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(svg).expect("valid fill styles should import");
        assert!(s.validate().is_ok());

        let got: Vec<(&str, &str, &str)> = s
            .order
            .iter()
            .map(|&id| {
                let n = &s.nodes[id];
                (n.name.as_str(), n.fill.as_str(), n.blend.as_str())
            })
            .collect();

        assert_eq!(
            got,
            vec![
                ("short_hex", "#ffcc55", "normal"),
                ("hex8_opaque", "#123456", "normal"),
                ("rgb_comma", "#ff8000", "multiply"),
                ("rgb_modern", "#ff0080", "screen"),
                ("hsl_color", "#00ff00", "normal"),
                ("named_color", "#663399", "normal"),
                ("current_color", "#336699", "normal"),
                ("override_all", "#778899", "lighten"),
            ]
        );
    }

    #[test]
    fn import_polygon_ellipse_rounded_rect_and_path() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 300">
            <polygon id="tri" points="0,0 100,0 50,100" fill="#ff0000"/>
            <ellipse id="oval" cx="100" cy="50" rx="40" ry="20" fill="#00ff00"/>
            <g transform="rotate(90, 100, 50)">
                <ellipse id="rot_oval" cx="100" cy="50" rx="40" ry="20" fill="#0000ff"/>
            </g>
            <rect id="pill" x="0px" y="0px" width="100px" height="60px" rx="20" ry="10" fill="#ffce58"/>
            <rect id="round_uni" x="10" y="10" width="80" height="40" rx="10" fill="#abcdef"/>
            <path id="arc_shape" d="M 10 80 A 30 30 0 0 1 70 80 L 70 110 L 10 110 Z" fill="#223344"/>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(svg).expect("shapes should import");
        assert!(s.validate().is_ok());
        assert_eq!(s.order.len(), 6);

        // Polygon triangle
        let tri = &s.nodes[s.order[0]];
        assert_eq!(tri.name, "tri");
        assert_rect_near(tri.bounds(), Rect::new(0.0, 0.0, 100.0, 100.0), 1e-6);
        assert!(tri.path().contains(Point::new(50.0, 40.0)));
        assert!(!tri.path().contains(Point::new(5.0, 90.0)));

        // Axis-aligned ellipse
        let oval = &s.nodes[s.order[1]];
        assert_eq!(oval.name, "oval");
        assert_rect_near(oval.bounds(), Rect::new(60.0, 30.0, 140.0, 70.0), 0.1);
        assert!(oval.path().contains(Point::new(100.0, 50.0)));
        assert!(!oval.path().contains(Point::new(62.0, 32.0)));

        // 90-degree rotated ellipse swaps rx/ry extent around (100, 50)
        let rot_oval = &s.nodes[s.order[2]];
        assert_eq!(rot_oval.name, "rot_oval");
        assert_rect_near(rot_oval.bounds(), Rect::new(80.0, 10.0, 120.0, 90.0), 0.1);
        assert!(rot_oval.path().contains(Point::new(100.0, 85.0)));
        assert!(!rot_oval.path().contains(Point::new(65.0, 50.0)));

        // Elliptical rounded rect cuts out sharp corners
        let pill = &s.nodes[s.order[3]];
        assert_eq!(pill.name, "pill");
        assert_rect_near(pill.bounds(), Rect::new(0.0, 0.0, 100.0, 60.0), 0.1);
        assert!(pill.path().contains(Point::new(50.0, 30.0)));
        assert!(!pill.path().contains(Point::new(1.0, 1.0)));

        // Uniform rounded rect
        let round_uni = &s.nodes[s.order[4]];
        assert_rect_near(round_uni.bounds(), Rect::new(10.0, 10.0, 90.0, 50.0), 0.1);
        assert!(!round_uni.path().contains(Point::new(11.0, 11.0)));

        // Arc path
        let arc_shape = &s.nodes[s.order[5]];
        assert!(arc_shape.path().contains(Point::new(40.0, 90.0)));
    }

    #[test]
    fn rejects_unsupported_or_lossy_features_with_meaningful_errors_and_no_mutation() {
        let cases: &[(&str, &str)] = &[
            (r##"<html></html>"##, "svg"),
            (r##"<svg></svg>"##, "no filled shapes"),
            (
                r##"<svg><rect width="10" height="10" fill="none"/></svg>"##,
                "no filled shapes",
            ),
            (
                r##"<svg><svg><rect width="10" height="10"/></svg></svg>"##,
                "nested",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="none" stroke="#000" stroke-dasharray="4 2"/></svg>"##,
                "dashed",
            ),
            (
                r##"<svg><g stroke-dasharray="5,5"><line x1="0" y1="0" x2="10" y2="0" stroke="#000"/></g></svg>"##,
                "dashed",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-opacity="0.5"/></svg>"##,
                "stroke-opacity",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="#ff000080"/></svg>"##,
                "semi-transparent",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="rgba(0,0,0,0.5)"/></svg>"##,
                "semi-transparent",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="transparent"/></svg>"##,
                "transparent",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="none" stroke="url(#grad)"/></svg>"##,
                "url(",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="none" stroke="#000" vector-effect="non-scaling-stroke"/></svg>"##,
                "vector-effect",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="#fff" stroke="#000" paint-order="reverse"/></svg>"##,
                "paint-order",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="#fff" stroke="#000" paint-order="fill fill"/></svg>"##,
                "paint-order",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="#fff" stroke="#000" style="mix-blend-mode:multiply"/></svg>"##,
                "mix-blend-mode",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-linecap="triangle"/></svg>"##,
                "stroke-linecap",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-linejoin="arcs"/></svg>"##,
                "stroke-linejoin",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-miterlimit="0.5"/></svg>"##,
                "stroke-miterlimit",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-miterlimit="5000"/></svg>"##,
                "stroke-miterlimit",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-width="-2"/></svg>"##,
                "stroke-width",
            ),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="0" stroke="#000" stroke-width="5%"/></svg>"##,
                "unit",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="url(#g)"/></svg>"##,
                "url(",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="transparent"/></svg>"##,
                "transparent",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="#ff000080"/></svg>"##,
                "semi-transparent",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="#f008"/></svg>"##,
                "semi-transparent",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="rgba(255,0,0,0.5)"/></svg>"##,
                "semi-transparent",
            ),
            (
                r##"<svg><rect width="10" height="10" fill="hsl(0 100% 50% / 50%)"/></svg>"##,
                "semi-transparent",
            ),
            (
                r##"<svg><rect width="10" height="10" opacity="0.5"/></svg>"##,
                "opacity",
            ),
            (
                r##"<svg><g opacity="0.5"><rect width="10" height="10"/></g></svg>"##,
                "opacity",
            ),
            (
                r##"<svg><rect width="10" height="10" fill-opacity="0.75"/></svg>"##,
                "fill-opacity",
            ),
            (
                r##"<svg><path d="M0 0H10V10H0Z" fill-rule="evenodd"/></svg>"##,
                "evenodd",
            ),
            (
                r##"<svg><g fill-rule="evenodd"><path d="M0 0H10V10H0Z"/></g></svg>"##,
                "evenodd",
            ),
            (
                r##"<svg><rect width="10" height="10" clip-path="url(#c)"/></svg>"##,
                "clip-path",
            ),
            (
                r##"<svg><rect width="10" height="10" mask="url(#m)"/></svg>"##,
                "mask",
            ),
            (
                r##"<svg><rect width="10" height="10" filter="url(#f)"/></svg>"##,
                "filter",
            ),
            (
                r##"<svg><path d="M0 0H10V10H0Z" marker-end="url(#a)"/></svg>"##,
                "marker",
            ),
            (
                r##"<svg><rect width="10" height="10" style="mix-blend-mode:overlay"/></svg>"##,
                "mix-blend-mode",
            ),
            (
                r##"<svg><g style="mix-blend-mode:multiply"><rect width="10" height="10"/></g></svg>"##,
                "group-level mix-blend-mode",
            ),
            (
                r##"<svg><style>.a{fill:#f00}</style><rect class="a" width="10" height="10"/></svg>"##,
                "<style>",
            ),
            (
                r##"<svg><defs><style>.a{fill:#f00}</style></defs><rect class="a" width="10" height="10"/></svg>"##,
                "<style>",
            ),
            (r##"<svg><text x="0" y="10">Hi</text></svg>"##, "<text>"),
            (
                r##"<svg><image href="a.png" width="10" height="10"/></svg>"##,
                "<image>",
            ),
            (r##"<svg><use href="#p"/></svg>"##, "<use>"),
            (
                r##"<svg><line x1="0" y1="0" x2="10" y2="10"/></svg>"##,
                "no filled shapes",
            ),
            (
                r##"<svg><polyline points="0,0"/></svg>"##,
                "2 coordinate pairs",
            ),
            (r##"<svg><polyline points="0,0 10"/></svg>"##, "even"),
            (
                r##"<svg><rect width="10" height="10" transform="perspective(200)"/></svg>"##,
                "transform",
            ),
            (
                r##"<svg><rect width="10" height="10" transform="translate(1,2,3)"/></svg>"##,
                "translate",
            ),
            (
                r##"<svg><rect width="10" height="10" transform="scale(0)"/></svg>"##,
                "degenerate",
            ),
            (
                r##"<svg><rect width="10" height="10" transform="skewX(90)"/></svg>"##,
                "skewx",
            ),
            (
                r##"<svg><rect width="10" height="10" style="transform:translate(10px)"/></svg>"##,
                "transform",
            ),
            (
                r##"<svg><rect width="10" height="10" transform-origin="50% 50%"/></svg>"##,
                "transform-origin",
            ),
            (r##"<svg><rect width="100%" height="10"/></svg>"##, "unit"),
            (r##"<svg><rect width="-5" height="10"/></svg>"##, "positive"),
            (r##"<svg><circle cx="10" cy="10" r="0"/></svg>"##, "radius"),
            (
                r##"<svg><ellipse cx="10" cy="10" rx="5" ry="0"/></svg>"##,
                "ellipse",
            ),
            (
                r##"<svg><polygon points="0,0 10,0"/></svg>"##,
                "3 coordinate pairs",
            ),
            (r##"<svg><polygon points="0,0 10,0 5"/></svg>"##, "even"),
            (r##"<svg><path d=""/></svg>"##, "empty"),
        ];

        for &(svg, needle) in cases {
            let mut s = Scene::default();
            let err = s
                .import(svg)
                .expect_err(&format!("expected rejection for: {svg}"));
            assert!(
                err.to_ascii_lowercase().contains(needle),
                "error {err:?} did not mention {needle:?} for SVG: {svg}"
            );
            assert!(s.nodes.is_empty() && s.order.is_empty());
        }

        // Atomicity: a failure on the second element must not leave the first element in the scene.
        let mut existing = Scene::default();
        let kept = existing.add(Node::new("Rect", 0.0, 0.0));
        let partial = r##"<svg><rect width="10" height="10" fill="#ff0000"/><rect width="10" height="10" fill="url(#bad)"/></svg>"##;
        assert!(existing.import(partial).is_err());
        assert_eq!(existing.order, vec![kept]);
        assert_eq!(existing.nodes.len(), 1);
    }

    #[test]
    fn import_stroked_line_polyline_caps_joins_and_miterlimit() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200">
            <line id="butt_line" x1="10" y1="20" x2="50" y2="20"
                  stroke="#112233" stroke-width="10" stroke-linecap="butt"/>
            <line id="square_line" x1="10" y1="50" x2="50" y2="50"
                  stroke="#223344" stroke-width="10" stroke-linecap="square"/>
            <line id="round_line" x1="10" y1="80" x2="50" y2="80"
                  stroke="#334455" stroke-width="10" stroke-linecap="round"/>

            <polyline id="miter_join" points="0,0 40,0 40,40" fill="none"
                      stroke="#445566" stroke-width="10" stroke-linejoin="miter" stroke-miterlimit="4"/>
            <polyline id="bevel_join" points="0,0 40,0 40,40" fill="none"
                      stroke="#556677" stroke-width="10" stroke-linejoin="bevel"/>
            <polyline id="round_join" points="0,0 40,0 40,40" fill="none"
                      stroke="#667788" stroke-width="10" stroke-linejoin="round"/>
            <polyline id="miter_clamped" points="0,0 40,0 40,40" fill="none"
                      stroke="#778899" stroke-width="10" stroke-linejoin="miter" stroke-miterlimit="1.2"/>
            <polyline id="filled_poly" points="0,0 20,20 40,0" fill="#aa0000"/>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(svg)
            .expect("stroked lines and polylines should import");
        assert!(s.validate().is_ok());
        assert_eq!(s.order.len(), 8);

        // Butt cap stops flush at endpoints.
        let butt = &s.nodes[s.order[0]];
        assert_eq!(butt.name, "butt_line");
        assert_eq!(butt.fill, "#112233");
        assert_rect_near(butt.bounds(), Rect::new(10.0, 15.0, 50.0, 25.0), 1e-4);
        assert!(butt.path().contains(Point::new(30.0, 20.0)));
        assert!(!butt.path().contains(Point::new(8.0, 20.0)));

        // Square cap extends half-width beyond endpoints with sharp corners.
        let square = &s.nodes[s.order[1]];
        assert_eq!(square.name, "square_line");
        assert_eq!(square.fill, "#223344");
        assert_rect_near(square.bounds(), Rect::new(5.0, 45.0, 55.0, 55.0), 1e-4);
        assert!(square.path().contains(Point::new(6.0, 46.0)));
        assert!(square.path().contains(Point::new(54.0, 54.0)));

        // Round cap extends half-width with semicircular ends.
        let round = &s.nodes[s.order[2]];
        assert_eq!(round.name, "round_line");
        assert_eq!(round.fill, "#334455");
        assert_rect_near(round.bounds(), Rect::new(5.0, 75.0, 55.0, 85.0), 0.1);
        assert!(round.path().contains(Point::new(6.0, 80.0)));
        assert!(!round.path().contains(Point::new(5.5, 75.5)));

        // Right-angle polyline joins at outer corner (40, 0), half-width = 5.
        let miter = &s.nodes[s.order[3]];
        let bevel = &s.nodes[s.order[4]];
        let round_j = &s.nodes[s.order[5]];
        let clamped = &s.nodes[s.order[6]];

        // Outer corner tip (44.5, -4.5) is only inside miter (with limit 4 > sqrt(2)).
        assert!(miter.path().contains(Point::new(44.5, -4.5)));
        assert!(!bevel.path().contains(Point::new(44.5, -4.5)));
        assert!(!round_j.path().contains(Point::new(44.5, -4.5)));
        assert!(!clamped.path().contains(Point::new(44.5, -4.5)));

        // Arc interior point (43.0, -3.0) is inside round and miter, outside bevel and miter-clamped.
        assert!(miter.path().contains(Point::new(43.0, -3.0)));
        assert!(round_j.path().contains(Point::new(43.0, -3.0)));
        assert!(!bevel.path().contains(Point::new(43.0, -3.0)));
        assert!(!clamped.path().contains(Point::new(43.0, -3.0)));

        // Filled polyline without stroke imports as a closed fill.
        let filled_poly = &s.nodes[s.order[7]];
        assert_eq!(filled_poly.name, "filled_poly");
        assert_eq!(filled_poly.fill, "#aa0000");
        assert!(filled_poly.path().contains(Point::new(20.0, 10.0)));
    }

    #[test]
    fn import_closed_loop_hole_hit_and_svg_roundtrip() {
        let pal = test_palette();
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200">
            <circle id="ring" cx="100" cy="100" r="50" fill="none" stroke="#cc3300" stroke-width="20"/>
        </svg>
        "##;

        let mut s = Scene::default();
        let ring_id = s.import(svg).expect("stroked circle should import");
        assert!(s.validate().is_ok());
        assert_eq!(s.order, vec![ring_id]);
        assert_eq!(s.nodes[ring_id].name, "ring");
        assert_eq!(s.nodes[ring_id].fill, "#cc3300");
        assert_rect_near(
            s.nodes[ring_id].bounds(),
            Rect::new(40.0, 40.0, 160.0, 160.0),
            0.2,
        );

        // Interior hole must NOT hit; stroke ring MUST hit; outside must NOT hit.
        assert_eq!(s.hit(100.0, 100.0), None);
        assert_eq!(s.hit(120.0, 100.0), None);
        assert_eq!(s.hit(150.0, 100.0), Some(ring_id));
        assert_eq!(s.hit(100.0, 50.0), Some(ring_id));
        assert_eq!(s.hit(170.0, 100.0), None);

        // Round-trip exported SVG preserves ring geometry, hole hit-testing, and idempotence.
        let exported = s.svg(&pal);
        let mut s2 = Scene::default();
        let ring_id2 = s2.import(&exported).expect("round-trip import failed");
        assert!(s2.validate().is_ok());
        assert_eq!(s2.order, vec![ring_id2]);
        assert_eq!(s2.nodes[ring_id2].name, "ring");
        assert_eq!(s2.nodes[ring_id2].fill, "#cc3300");
        assert_rect_near(s2.nodes[ring_id2].bounds(), s.nodes[ring_id].bounds(), 1e-4);
        assert_eq!(s2.hit(100.0, 100.0), None);
        assert_eq!(s2.hit(150.0, 100.0), Some(ring_id2));
        assert_eq!(s2.svg(&pal), exported);
    }

    #[test]
    fn import_fill_and_stroke_stacking_order_and_paint_order() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 100">
            <rect id="normal_box" x="10" y="10" width="40" height="40"
                  fill="#ff0000" stroke="#0000ff" stroke-width="10"/>
            <rect id="stroke_behind" x="100" y="10" width="40" height="40"
                  fill="#00ff00" stroke="#ff00ff" stroke-width="10" paint-order="stroke fill"/>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(svg).expect("fill+stroke shapes should import");
        assert!(s.validate().is_ok());

        let layers: Vec<(&str, &str)> = s
            .order
            .iter()
            .map(|&id| (s.nodes[id].name.as_str(), s.nodes[id].fill.as_str()))
            .collect();
        assert_eq!(
            layers,
            vec![
                ("normal_box", "#ff0000"),
                ("normal_box stroke", "#0000ff"),
                ("stroke_behind stroke", "#ff00ff"),
                ("stroke_behind", "#00ff00"),
            ]
        );

        let hit_name = |x: f64, y: f64| s.hit(x, y).map(|id| s.nodes[id].name.as_str());
        // Default paint-order: stroke is on top of fill along overlap, fill shows through hole.
        assert_eq!(hit_name(12.0, 30.0), Some("normal_box stroke"));
        assert_eq!(hit_name(7.0, 30.0), Some("normal_box stroke"));
        assert_eq!(hit_name(30.0, 30.0), Some("normal_box"));

        // paint-order="stroke fill": fill is on top of inner half of stroke, outer half still hits stroke.
        assert_eq!(hit_name(102.0, 30.0), Some("stroke_behind"));
        assert_eq!(hit_name(97.0, 30.0), Some("stroke_behind stroke"));
    }

    #[test]
    fn import_stroked_transforms_local_units_and_inherited_overrides() {
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200"
             color="#123456" stroke="currentColor" stroke-width="6"
             stroke-linecap="round" stroke-dasharray="4 2" stroke-opacity="0.4">
            <g transform="translate(100, 50)" stroke-dasharray="none" stroke-opacity="1">
                <g transform="scale(2, 4)">
                    <rect id="scaled_stroke" x="0" y="0" width="10" height="10"
                          fill="none" stroke="#111111" stroke-width="2"/>
                </g>
            </g>
            <g color="#abcdef" stroke-dasharray="none" stroke-opacity="1">
                <line id="inherited_current" x1="0" y1="0" x2="20" y2="0"/>
                <line id="override_color" x1="0" y1="20" x2="20" y2="20"
                      stroke="#ff8800" stroke-width="2" stroke-linecap="butt"/>
                <rect id="override_no_stroke" x="0" y="40" width="10" height="10"
                      fill="#00aa00" stroke="none"/>
            </g>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(svg)
            .expect("transformed and inherited strokes should import");
        assert!(s.validate().is_ok());
        assert_eq!(s.order.len(), 4);

        // Local rect 0..10 with stroke-width=2 -> -1..11; scale(2,4) -> (-2..22, -4..44); translate(100,50) -> (98..122, 46..94).
        let scaled = &s.nodes[s.order[0]];
        assert_eq!(scaled.name, "scaled_stroke");
        assert_eq!(scaled.fill, "#111111");
        assert_rect_near(scaled.bounds(), Rect::new(98.0, 46.0, 122.0, 94.0), 0.1);
        assert!(scaled.path().contains(Point::new(100.0, 70.0)));
        assert!(scaled.path().contains(Point::new(110.0, 48.0)));
        assert!(!scaled.path().contains(Point::new(110.0, 70.0)));

        // Inherited currentColor overridden on <g>, plus inherited stroke-width=6 & round cap.
        let inherited = &s.nodes[s.order[1]];
        assert_eq!(inherited.name, "inherited_current");
        assert_eq!(inherited.fill, "#abcdef");
        assert_rect_near(inherited.bounds(), Rect::new(-3.0, -3.0, 23.0, 3.0), 0.1);

        // Direct override of stroke color, width, and cap.
        let overridden = &s.nodes[s.order[2]];
        assert_eq!(overridden.name, "override_color");
        assert_eq!(overridden.fill, "#ff8800");
        assert_rect_near(overridden.bounds(), Rect::new(0.0, 19.0, 20.0, 21.0), 1e-4);

        // Child overriding stroke="none" produces fill only.
        let no_stroke = &s.nodes[s.order[3]];
        assert_eq!(no_stroke.name, "override_no_stroke");
        assert_eq!(no_stroke.fill, "#00aa00");
        assert_rect_near(no_stroke.bounds(), Rect::new(0.0, 40.0, 10.0, 50.0), 1e-4);
    }

    #[test]
    fn import_real_stroked_logo_mark() {
        let pal = test_palette();
        let logo_svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128" color="#0f172a">
            <rect id="badge" x="8" y="8" width="112" height="112" rx="24"
                  fill="#f8fafc" stroke="currentColor" stroke-width="6"/>
            <g fill="none" stroke="#2563eb" stroke-width="6" stroke-linecap="round" stroke-linejoin="round">
                <ellipse id="orbit_a" cx="64" cy="64" rx="40" ry="16" transform="rotate(30, 64, 64)"/>
                <ellipse id="orbit_b" cx="64" cy="64" rx="40" ry="16" transform="rotate(-30, 64, 64)"/>
                <polyline id="monogram" points="42,84 42,44 64,66 86,44 86,84"
                          stroke="currentColor" stroke-width="5"/>
                <line id="rule" x1="36" y1="98" x2="92" y2="98" stroke="#dc2626" stroke-width="4"/>
            </g>
            <circle id="core" cx="64" cy="64" r="6" fill="#dc2626"/>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(logo_svg).expect("real stroked logo should import");
        assert!(s.validate().is_ok());

        let layers: Vec<(&str, &str)> = s
            .order
            .iter()
            .map(|&id| (s.nodes[id].name.as_str(), s.nodes[id].fill.as_str()))
            .collect();
        assert_eq!(
            layers,
            vec![
                ("badge", "#f8fafc"),
                ("badge stroke", "#0f172a"),
                ("orbit_a", "#2563eb"),
                ("orbit_b", "#2563eb"),
                ("monogram", "#0f172a"),
                ("rule", "#dc2626"),
                ("core", "#dc2626"),
            ]
        );

        let hit_name = |x: f64, y: f64| s.hit(x, y).map(|id| s.nodes[id].name.as_str());
        assert_eq!(hit_name(64.0, 64.0), Some("core"));
        assert_eq!(hit_name(64.0, 98.0), Some("rule"));
        assert_eq!(hit_name(42.0, 64.0), Some("monogram"));
        assert_eq!(hit_name(98.64, 84.0), Some("orbit_a"));
        assert_eq!(hit_name(98.64, 44.0), Some("orbit_b"));
        assert_eq!(hit_name(8.0, 64.0), Some("badge stroke"));
        assert_eq!(hit_name(24.0, 64.0), Some("badge"));
        assert_eq!(hit_name(2.0, 2.0), None);

        // Export and re-import roundtrip is lossless and idempotent.
        let exported = s.svg(&pal);
        let mut s2 = Scene::default();
        s2.import(&exported)
            .expect("exported logo should re-import");
        assert!(s2.validate().is_ok());
        assert_eq!(s2.order.len(), s.order.len());
        assert_eq!(s2.svg(&pal), exported);
    }

    #[test]
    fn rejects_stroke_dos_complexity_without_mutating_scene() {
        let mut points = String::new();
        for i in 0..=(MAX_STROKE_INPUT_ELEMENTS + 10) {
            if i > 0 {
                points.push(' ');
            }
            points.push_str(&format!("{},{}", i, (i % 2) * 10));
        }
        let svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg"><polyline points="{points}" fill="none" stroke="#000" stroke-width="2"/></svg>"##
        );

        let mut existing = Scene::default();
        let kept = existing.add(Node::new("Rect", 0.0, 0.0));
        let err = existing
            .import(&svg)
            .expect_err("oversized stroked polyline should be rejected");
        assert!(
            err.to_ascii_lowercase().contains("complexity"),
            "unexpected error: {err:?}"
        );
        assert_eq!(existing.order, vec![kept]);
        assert_eq!(existing.nodes.len(), 1);
    }

    #[test]
    fn group_save_reload_and_flat_schema_compat() {
        let mut s = Scene::default();
        let frame = s.add(Node::new("Frame", 0.0, 0.0));
        let mut n_a = Node::new("Rect", 10.0, 10.0);
        n_a.parent = Some(frame);
        let a = s.add(n_a);
        let mut n_b = Node::new("Circle", 40.0, 40.0);
        n_b.parent = Some(frame);
        let b = s.add(n_b);
        let mut n_c = Node::new("Triangle", 80.0, 80.0);
        n_c.parent = Some(frame);
        let c = s.add(n_c);
        let loose = s.add(Node::new("Diamond", 200.0, 200.0));

        let inner = s.new_group(&[a, b]).expect("inner group");
        assert_eq!(inner.name, "Group 1");
        assert_eq!(inner.id.len(), 32);
        assert!(
            inner
                .id
                .bytes()
                .all(|ch| ch.is_ascii_hexdigit() && !ch.is_ascii_uppercase())
        );

        let outer = s.new_group(&[a, b, c]).expect("outer group");
        assert_eq!(outer.name, "Group 2");
        assert_ne!(outer.id, inner.id);
        assert!(s.validate().is_ok());

        let loose_json = serde_json::to_string(&s.nodes[loose]).expect("serialize ungrouped node");
        assert!(!loose_json.contains("groups"));

        let json = serde_json::to_string(&s).expect("serialize grouped scene");
        let reloaded: Scene = serde_json::from_str(&json).expect("reload grouped scene");
        assert!(reloaded.validate().is_ok());
        assert_eq!(reloaded.order, s.order);
        assert_eq!(reloaded.nodes[a].groups, vec![outer.clone(), inner.clone()]);
        assert_eq!(reloaded.nodes[b].groups, vec![outer.clone(), inner.clone()]);
        assert_eq!(reloaded.nodes[c].groups, vec![outer.clone()]);
        assert!(reloaded.nodes[loose].groups.is_empty());
        assert_eq!(reloaded.group_members(&outer.id), vec![a, b, c]);
        assert_eq!(reloaded.group_members(&inner.id), vec![a, b]);

        // Old flat scene JSON without any "groups" field loads cleanly.
        let mut flat = Scene::default();
        let flat_rect = flat.add(Node::new("Rect", 5.0, 5.0));
        let flat_json = serde_json::to_string(&flat).expect("serialize flat scene");
        assert!(!flat_json.contains("groups"));
        let flat_loaded: Scene = serde_json::from_str(&flat_json).expect("reload flat scene");
        assert!(flat_loaded.validate().is_ok());
        assert!(flat_loaded.nodes[flat_rect].groups.is_empty());
    }

    #[test]
    fn group_nesting_subgroup_edits_ungroup_and_scope() {
        let mut s = Scene::default();
        let a = s.add(Node::new("Rect", 0.0, 0.0));
        let b = s.add(Node::new("Circle", 20.0, 0.0));
        let c = s.add(Node::new("Triangle", 40.0, 0.0));
        let d = s.add(Node::new("Diamond", 60.0, 0.0));
        let initial_order = vec![a, b, c, d];
        assert_eq!(s.order, initial_order);

        let outer = s.new_group(&[a, b, c]).expect("outer group");
        assert_eq!(s.order, initial_order);
        // Scoped targeting of a single child targets only that child.
        assert_eq!(s.scope(&[a]), vec![a]);

        // Grouping sibling leaves inside an existing group creates a nested subgroup without touching c.
        let inner = s.new_group(&[a, b]).expect("inner subgroup");
        assert_eq!(s.nodes[a].groups, vec![outer.clone(), inner.clone()]);
        assert_eq!(s.nodes[b].groups, vec![outer.clone(), inner.clone()]);
        assert_eq!(s.nodes[c].groups, vec![outer.clone()]);
        assert!(s.nodes[d].groups.is_empty());

        // Wrapping a fully selected group plus a sibling keeps the existing group nested.
        let wrapper = s.new_group(&[a, b, c, d]).expect("wrap outer + sibling");
        assert_eq!(
            s.nodes[a].groups,
            vec![wrapper.clone(), outer.clone(), inner.clone()]
        );
        assert_eq!(s.nodes[c].groups, vec![wrapper.clone(), outer.clone()]);
        assert_eq!(s.nodes[d].groups, vec![wrapper.clone()]);

        // Selecting a single full subgroup wraps that subgroup in place without pulling in c.
        let inner_wrap = s.new_group(&[a, b]).expect("wrap inner group");
        assert_eq!(
            s.nodes[a].groups,
            vec![
                wrapper.clone(),
                outer.clone(),
                inner_wrap.clone(),
                inner.clone(),
            ]
        );
        assert_eq!(s.nodes[c].groups, vec![wrapper.clone(), outer.clone()]);
        assert!(s.validate().is_ok());

        // Ungrouping a middle group lifts its nested subgroups and leaves while keeping stacking order.
        let lifted = s.ungroup(&outer.id).expect("ungroup outer");
        assert_eq!(lifted, vec![a, b, c]);
        assert!(s.group_members(&outer.id).is_empty());
        assert_eq!(
            s.nodes[a].groups,
            vec![wrapper.clone(), inner_wrap.clone(), inner.clone()]
        );
        assert_eq!(s.nodes[c].groups, vec![wrapper.clone()]);
        assert!(s.validate().is_ok());

        let inner_members = s.ungroup(&inner.id).expect("ungroup inner");
        assert_eq!(inner_members, vec![a, b]);
        assert_eq!(s.nodes[a].groups, vec![wrapper, inner_wrap]);
        assert_eq!(s.order, initial_order);
        assert!(s.validate().is_ok());
    }

    #[test]
    fn duplicate_groups_and_lone_child() {
        let mut s = Scene::default();
        let frame = s.add(Node::new("Frame", 0.0, 0.0));
        let mut na = Node::new("Rect", 10.0, 10.0);
        na.parent = Some(frame);
        let a = s.add(na);
        let mut nb = Node::new("Circle", 40.0, 10.0);
        nb.parent = Some(frame);
        let b = s.add(nb);
        let mut nc = Node::new("Triangle", 70.0, 10.0);
        nc.parent = Some(frame);
        let c = s.add(nc);

        let inner = s.new_group(&[a, b]).expect("inner");
        let outer = s.new_group(&[a, b, c]).expect("outer");

        // Copying a lone child must not regroup originals or add the copy to the original group.
        let lone_copies = s.duplicate(&[a]);
        assert_eq!(lone_copies.len(), 1);
        let a_copy = lone_copies[0];
        assert!(s.nodes[a_copy].groups.is_empty());
        assert_eq!(s.nodes[a_copy].parent, Some(frame));
        assert_eq!(s.group_members(&inner.id), vec![a, b]);
        assert_eq!(s.group_members(&outer.id), vec![a, b, c]);
        assert!(s.validate().is_ok());

        // Duplicating a full subgroup allocates a fresh ID for it without mutating the outer group.
        let inner_copies = s.duplicate(&[a, b]);
        assert_eq!(inner_copies.len(), 2);
        assert_eq!(s.nodes[inner_copies[0]].groups.len(), 1);
        assert_eq!(
            s.nodes[inner_copies[0]].groups,
            s.nodes[inner_copies[1]].groups
        );
        assert_ne!(s.nodes[inner_copies[0]].groups[0].id, inner.id);
        assert_eq!(s.nodes[inner_copies[0]].groups[0].name, inner.name);
        assert_eq!(s.group_members(&outer.id), vec![a, b, c]);
        assert!(s.validate().is_ok());

        // Duplicating a full nested group allocates fresh IDs for every level.
        let full_copies = s.duplicate(&[a, b, c]);
        assert_eq!(full_copies.len(), 3);
        let (fa, fb, fc) = (full_copies[0], full_copies[1], full_copies[2]);
        assert_eq!(s.nodes[fa].groups.len(), 2);
        assert_eq!(s.nodes[fa].groups, s.nodes[fb].groups);
        assert_eq!(s.nodes[fc].groups.len(), 1);
        assert_eq!(s.nodes[fa].groups[0], s.nodes[fc].groups[0]);
        assert_ne!(s.nodes[fa].groups[0].id, outer.id);
        assert_ne!(s.nodes[fa].groups[1].id, inner.id);
        assert_eq!(s.group_members(&outer.id), vec![a, b, c]);
        assert!(s.validate().is_ok());

        // Duplicating a frame containing a group gives the copied frame fresh group IDs.
        let mut s2 = Scene::default();
        let f = s2.add(Node::new("Frame", 0.0, 0.0));
        let mut nx = Node::new("Rect", 10.0, 10.0);
        nx.parent = Some(f);
        let x = s2.add(nx);
        let mut ny = Node::new("Circle", 40.0, 10.0);
        ny.parent = Some(f);
        let y = s2.add(ny);
        let g = s2.new_group(&[x, y]).expect("frame group");
        let f_copy = s2.duplicate(&[f])[0];
        let copied_children: Vec<Id> = s2
            .order
            .iter()
            .copied()
            .filter(|&id| s2.nodes[id].parent == Some(f_copy))
            .collect();
        assert_eq!(copied_children.len(), 2);
        assert_eq!(
            s2.nodes[copied_children[0]].groups,
            s2.nodes[copied_children[1]].groups
        );
        assert_ne!(s2.nodes[copied_children[0]].groups[0].id, g.id);
        assert_eq!(s2.group_members(&g.id), vec![x, y]);
        assert!(s2.validate().is_ok());
    }

    #[test]
    fn svg_named_groups_import_export_and_nested_transforms() {
        let pal = test_palette();
        let svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 200">
            <g data-name="Ghost"><rect x="0" y="0" width="10" height="10" fill="none"/></g>
            <g data-name="Hidden" display="none"><rect x="0" y="0" width="10" height="10" fill="#000"/></g>
            <g data-name="Card" transform="translate(100, 50)">
                <g id="Badge" transform="scale(2)">
                    <rect id="dot" x="5" y="10" width="10" height="10" fill="#ff0000"/>
                </g>
                <g transform="translate(10, 0)">
                    <rect id="bar" x="0" y="0" width="20" height="10" fill="#00ff00"/>
                </g>
            </g>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(svg).expect("named groups SVG should import");
        assert!(s.validate().is_ok());
        assert_eq!(s.order.len(), 2);

        let dot = &s.nodes[s.order[0]];
        let bar = &s.nodes[s.order[1]];
        assert_eq!(dot.name, "dot");
        assert_eq!(bar.name, "bar");
        let dot_names: Vec<&str> = dot.groups.iter().map(|g| g.name.as_str()).collect();
        let bar_names: Vec<&str> = bar.groups.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(dot_names, vec!["Card", "Badge"]);
        assert_eq!(bar_names, vec!["Card"]);
        assert_eq!(dot.groups[0].id, bar.groups[0].id);
        assert_rect_near(dot.bounds(), Rect::new(110.0, 70.0, 130.0, 90.0), 1e-6);
        assert_rect_near(bar.bounds(), Rect::new(110.0, 50.0, 130.0, 60.0), 1e-6);

        let exported = s.svg(&pal);
        assert!(exported.contains(r#"<g data-name="Card"><g data-name="Badge">"#));
        assert!(!exported.contains("Ghost"));
        assert!(!exported.contains("Hidden"));
        assert!(!exported.contains(&dot.groups[0].id));

        let mut s2 = Scene::default();
        s2.import(&exported).expect("re-import exported groups");
        assert!(s2.validate().is_ok());
        assert_eq!(s2.order.len(), 2);
        let dot2 = &s2.nodes[s2.order[0]];
        let bar2 = &s2.nodes[s2.order[1]];
        assert_eq!(
            dot2.groups
                .iter()
                .map(|g| g.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Card", "Badge"]
        );
        assert_eq!(
            bar2.groups
                .iter()
                .map(|g| g.name.as_str())
                .collect::<Vec<_>>(),
            vec!["Card"]
        );
        assert_ne!(dot2.groups[0].id, dot.groups[0].id);
        assert_rect_near(dot2.bounds(), dot.bounds(), 1e-4);
        assert_rect_near(bar2.bounds(), bar.bounds(), 1e-4);
        assert_eq!(s2.svg(&pal), exported);

        // Non-contiguous grouped layers preserve stacking order on export.
        let mut s3 = Scene::default();
        let r1 = s3.add(Node::new("Rect", 0.0, 0.0));
        let r2 = s3.add(Node::new("Circle", 10.0, 0.0));
        let r3 = s3.add(Node::new("Triangle", 20.0, 0.0));
        s3.new_group(&[r1, r3]).expect("non-contiguous group");
        assert_eq!(s3.order, vec![r1, r2, r3]);
        let svg3 = s3.svg(&pal);
        let mut s4 = Scene::default();
        s4.import(&svg3).expect("re-import non-contiguous");
        let names4: Vec<&str> = s4
            .order
            .iter()
            .map(|&id| s4.nodes[id].name.as_str())
            .collect();
        assert_eq!(names4, vec!["Rect", "Circle", "Triangle"]);
    }

    #[test]
    fn group_validation_robustness_and_transactional_failures() {
        let mut s = Scene::default();
        let frame1 = s.add(Node::new("Frame", 0.0, 0.0));
        let frame2 = s.add(Node::new("Frame", 500.0, 0.0));
        let mut na = Node::new("Rect", 10.0, 10.0);
        na.parent = Some(frame1);
        let a = s.add(na);
        let mut nb = Node::new("Circle", 40.0, 10.0);
        nb.parent = Some(frame1);
        let b = s.add(nb);
        let mut nc = Node::new("Triangle", 510.0, 10.0);
        nc.parent = Some(frame2);
        let c = s.add(nc);
        let root_leaf = s.add(Node::new("Diamond", 200.0, 200.0));

        // Empty selection, missing layer, frame in selection, and cross-frame/root selections fail transactionally.
        assert!(s.new_group(&[]).is_err());
        let removed_id = s.add(Node::new("Rect", 0.0, 0.0));
        s.nodes.remove(removed_id);
        s.order.retain(|&id| id != removed_id);
        assert!(s.new_group(&[removed_id]).is_err());
        assert!(s.new_group(&[frame1]).is_err());
        assert!(s.new_group(&[frame1, a]).is_err());
        assert!(s.new_group(&[a, c]).is_err());
        assert!(s.new_group(&[a, root_leaf]).is_err());
        assert!(s.nodes[a].groups.is_empty());

        // Partial existing group + outside sibling fails transactionally.
        let mut n_d = Node::new("Rect", 70.0, 10.0);
        n_d.parent = Some(frame1);
        let d = s.add(n_d);
        let g1 = s.new_group(&[a, b]).expect("group a+b");
        assert!(s.new_group(&[a, d]).is_err());
        assert_eq!(s.nodes[a].groups, vec![g1.clone()]);
        assert_eq!(s.nodes[b].groups, vec![g1.clone()]);
        assert!(s.nodes[d].groups.is_empty());

        // Ungroup error cases fail transactionally.
        assert!(s.ungroup("").is_err());
        assert!(s.ungroup("nonexistent").is_err());
        assert_eq!(s.group_members(&g1.id), vec![a, b]);

        // Max depth 16 is allowed; 17th level is rejected transactionally.
        let mut depth_scene = Scene::default();
        let leaf = depth_scene.add(Node::new("Rect", 0.0, 0.0));
        for _ in 0..MAX_GROUP_DEPTH {
            depth_scene.new_group(&[leaf]).expect("within max depth");
        }
        assert_eq!(depth_scene.nodes[leaf].groups.len(), MAX_GROUP_DEPTH);
        assert!(depth_scene.validate().is_ok());
        assert!(depth_scene.new_group(&[leaf]).is_err());
        assert_eq!(depth_scene.nodes[leaf].groups.len(), MAX_GROUP_DEPTH);

        // validate() catches frame in group, repeated id, excess depth, invalid labels/ids, and inconsistent hierarchy.
        let mut bad_frame = s.clone();
        bad_frame.nodes[frame1].groups.push(g1.clone());
        assert!(bad_frame.validate().is_err());

        let mut bad_repeat = s.clone();
        bad_repeat.nodes[a].groups.push(g1.clone());
        assert!(bad_repeat.validate().is_err());

        let mut bad_depth = depth_scene.clone();
        bad_depth.nodes[leaf].groups.push(Group {
            id: new_group_id(),
            name: "Too Deep".into(),
        });
        assert!(bad_depth.validate().is_err());

        for bad_name in ["", "   ", "Line\nBreak"] {
            let mut bad_label = s.clone();
            bad_label.nodes[a].groups[0].name = bad_name.into();
            bad_label.nodes[b].groups[0].name = bad_name.into();
            assert!(bad_label.validate().is_err());
        }

        let mut bad_id = s.clone();
        bad_id.nodes[a].groups[0].id = "".into();
        bad_id.nodes[b].groups[0].id = "".into();
        assert!(bad_id.validate().is_err());

        let mut bad_parent = s.clone();
        bad_parent.nodes[c].groups.push(g1.clone());
        assert!(bad_parent.validate().is_err());

        let mut bad_name_mismatch = s.clone();
        bad_name_mismatch.nodes[b].groups[0].name = "Different".into();
        assert!(bad_name_mismatch.validate().is_err());

        let mut bad_prefix = s.clone();
        bad_prefix.nodes[a].groups.insert(
            0,
            Group {
                id: new_group_id(),
                name: "Extra".into(),
            },
        );
        assert!(bad_prefix.validate().is_err());

        // SVG import rejects excess group depth > 16 atomically.
        let mut deep_svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg">"#);
        for i in 0..=MAX_GROUP_DEPTH {
            deep_svg.push_str(&format!(r#"<g data-name="L{i}">"#));
        }
        deep_svg.push_str(r##"<rect x="0" y="0" width="10" height="10" fill="#000"/>"##);
        for _ in 0..=MAX_GROUP_DEPTH {
            deep_svg.push_str("</g>");
        }
        deep_svg.push_str("</svg>");
        let before_len = s.order.len();
        assert!(s.import(&deep_svg).is_err());
        assert_eq!(s.order.len(), before_len);
    }

    #[test]
    fn svg_split_groups_preserve_identity_order_and_idempotency() {
        let pal = test_palette();

        // Single non-contiguous group split by an intervening layer.
        let mut s = Scene::default();
        let r1 = s.add(Node::new("Rect", 0.0, 0.0));
        let _r2 = s.add(Node::new("Circle", 20.0, 0.0));
        let r3 = s.add(Node::new("Triangle", 40.0, 0.0));
        let split_g = s.new_group(&[r1, r3]).expect("non-contiguous group");

        let svg = s.svg(&pal);
        assert!(svg.contains(r#"<g data-name="Group 1" data-atomic-group="1">"#));
        assert!(!svg.contains(&split_g.id));

        let mut s2 = Scene::default();
        s2.import(&svg).expect("re-import split group");
        assert!(s2.validate().is_ok());
        let names2: Vec<&str> = s2
            .order
            .iter()
            .map(|&id| s2.nodes[id].name.as_str())
            .collect();
        assert_eq!(names2, vec!["Rect", "Circle", "Triangle"]);
        assert_eq!(s2.nodes[s2.order[0]].groups.len(), 1);
        assert!(s2.nodes[s2.order[1]].groups.is_empty());
        assert_eq!(s2.nodes[s2.order[0]].groups, s2.nodes[s2.order[2]].groups);
        assert_ne!(s2.nodes[s2.order[0]].groups[0].id, split_g.id);
        assert_eq!(
            s2.group_members(&s2.nodes[s2.order[0]].groups[0].id),
            vec![s2.order[0], s2.order[2]]
        );
        assert_eq!(s2.svg(&pal), svg);

        // Importing the same SVG twice keeps each import's groups isolated.
        s2.import(&svg).expect("second import of same SVG");
        assert!(s2.validate().is_ok());
        assert_eq!(s2.order.len(), 6);
        assert_ne!(
            s2.nodes[s2.order[0]].groups[0].id,
            s2.nodes[s2.order[3]].groups[0].id
        );
        assert_eq!(s2.nodes[s2.order[3]].groups, s2.nodes[s2.order[5]].groups);

        // Unrelated contiguous groups with the same name must not get split indices or merge.
        let mut same_name = Scene::default();
        let u1 = same_name.add(Node::new("Rect", 0.0, 0.0));
        let _u2 = same_name.add(Node::new("Circle", 20.0, 0.0));
        let u3 = same_name.add(Node::new("Triangle", 40.0, 0.0));
        same_name.nodes[u1].groups.push(Group {
            id: new_group_id(),
            name: "Same".into(),
        });
        same_name.nodes[u3].groups.push(Group {
            id: new_group_id(),
            name: "Same".into(),
        });
        assert!(same_name.validate().is_ok());
        let svg_same = same_name.svg(&pal);
        assert!(!svg_same.contains("data-atomic-group"));
        let mut same_re = Scene::default();
        same_re
            .import(&svg_same)
            .expect("re-import same-name unsplit groups");
        assert!(same_re.validate().is_ok());
        assert_ne!(
            same_re.nodes[same_re.order[0]].groups[0].id,
            same_re.nodes[same_re.order[2]].groups[0].id
        );
        assert_eq!(same_re.nodes[same_re.order[0]].groups[0].name, "Same");
        assert_eq!(same_re.nodes[same_re.order[2]].groups[0].name, "Same");
        assert_eq!(same_re.svg(&pal), svg_same);

        // Two interleaved split groups with the same name stay distinct.
        let mut same_split = Scene::default();
        let sa = same_split.add(Node::new("Rect", 0.0, 0.0));
        let sb = same_split.add(Node::new("Circle", 20.0, 0.0));
        let sc = same_split.add(Node::new("Triangle", 40.0, 0.0));
        let sd = same_split.add(Node::new("Diamond", 60.0, 0.0));
        let ga = Group {
            id: new_group_id(),
            name: "Same".into(),
        };
        let gb = Group {
            id: new_group_id(),
            name: "Same".into(),
        };
        same_split.nodes[sa].groups.push(ga.clone());
        same_split.nodes[sc].groups.push(ga);
        same_split.nodes[sb].groups.push(gb.clone());
        same_split.nodes[sd].groups.push(gb);
        assert!(same_split.validate().is_ok());
        let svg_same_split = same_split.svg(&pal);
        assert!(svg_same_split.contains(r#"<g data-name="Same" data-atomic-group="1">"#));
        assert!(svg_same_split.contains(r#"<g data-name="Same" data-atomic-group="2">"#));
        let mut same_split_re = Scene::default();
        same_split_re
            .import(&svg_same_split)
            .expect("re-import interleaved same-name split groups");
        assert!(same_split_re.validate().is_ok());
        assert_eq!(
            same_split_re.nodes[same_split_re.order[0]].groups,
            same_split_re.nodes[same_split_re.order[2]].groups
        );
        assert_eq!(
            same_split_re.nodes[same_split_re.order[1]].groups,
            same_split_re.nodes[same_split_re.order[3]].groups
        );
        assert_ne!(
            same_split_re.nodes[same_split_re.order[0]].groups[0].id,
            same_split_re.nodes[same_split_re.order[1]].groups[0].id
        );
        assert_eq!(same_split_re.svg(&pal), svg_same_split);

        // Nested non-contiguous siblings inside a contiguous outer group.
        let mut nested = Scene::default();
        let n0 = nested.add(Node::new("Rect", 0.0, 0.0));
        let n1 = nested.add(Node::new("Circle", 20.0, 0.0));
        let n2 = nested.add(Node::new("Triangle", 40.0, 0.0));
        let n3 = nested.add(Node::new("Diamond", 60.0, 0.0));
        let n4 = nested.add(Node::new("Rect", 80.0, 0.0));
        nested.new_group(&[n0, n3]).expect("sub1");
        nested.new_group(&[n2, n4]).expect("sub2");
        nested.new_group(&[n0, n1, n2, n3, n4]).expect("outer");
        let svg_nested = nested.svg(&pal);
        assert!(svg_nested.contains(r#"<g data-name="Group 3">"#));
        assert!(svg_nested.contains(r#"<g data-name="Group 1" data-atomic-group="1">"#));
        assert!(svg_nested.contains(r#"<g data-name="Group 2" data-atomic-group="2">"#));
        let mut nested_re = Scene::default();
        nested_re
            .import(&svg_nested)
            .expect("re-import nested non-contiguous siblings");
        assert!(nested_re.validate().is_ok());
        assert_eq!(nested_re.order.len(), 5);
        let outer_id = nested_re.nodes[nested_re.order[0]].groups[0].id.clone();
        assert_eq!(nested_re.group_members(&outer_id), nested_re.order);
        let sub1_id = nested_re.nodes[nested_re.order[0]].groups[1].id.clone();
        let sub2_id = nested_re.nodes[nested_re.order[2]].groups[1].id.clone();
        assert_ne!(sub1_id, sub2_id);
        assert_eq!(
            nested_re.group_members(&sub1_id),
            vec![nested_re.order[0], nested_re.order[3]]
        );
        assert_eq!(
            nested_re.group_members(&sub2_id),
            vec![nested_re.order[2], nested_re.order[4]]
        );
        assert_eq!(nested_re.svg(&pal), svg_nested);

        // Split outer group with split nested siblings separated by an outside layer.
        let mut split_nested = Scene::default();
        let m0 = split_nested.add(Node::new("Rect", 0.0, 0.0));
        let _outside = split_nested.add(Node::new("Circle", 20.0, 0.0));
        let m2 = split_nested.add(Node::new("Triangle", 40.0, 0.0));
        let m3 = split_nested.add(Node::new("Diamond", 60.0, 0.0));
        let m4 = split_nested.add(Node::new("Rect", 80.0, 0.0));
        split_nested.new_group(&[m0, m3]).expect("split sub1");
        split_nested.new_group(&[m2, m4]).expect("split sub2");
        split_nested
            .new_group(&[m0, m2, m3, m4])
            .expect("split outer");
        let svg_split_nested = split_nested.svg(&pal);
        assert!(svg_split_nested.contains(r#"<g data-name="Group 3" data-atomic-group="1">"#));
        assert!(svg_split_nested.contains(r#"<g data-name="Group 1" data-atomic-group="2">"#));
        assert!(svg_split_nested.contains(r#"<g data-name="Group 2" data-atomic-group="3">"#));
        let mut split_nested_re = Scene::default();
        split_nested_re
            .import(&svg_split_nested)
            .expect("re-import split outer + split nested siblings");
        assert!(split_nested_re.validate().is_ok());
        assert_eq!(split_nested_re.order.len(), 5);
        assert!(
            split_nested_re.nodes[split_nested_re.order[1]]
                .groups
                .is_empty()
        );
        let o_id = split_nested_re.nodes[split_nested_re.order[0]].groups[0]
            .id
            .clone();
        let s1_id = split_nested_re.nodes[split_nested_re.order[0]].groups[1]
            .id
            .clone();
        let s2_id = split_nested_re.nodes[split_nested_re.order[2]].groups[1]
            .id
            .clone();
        assert_eq!(
            split_nested_re.group_members(&o_id),
            vec![
                split_nested_re.order[0],
                split_nested_re.order[2],
                split_nested_re.order[3],
                split_nested_re.order[4],
            ]
        );
        assert_eq!(
            split_nested_re.group_members(&s1_id),
            vec![split_nested_re.order[0], split_nested_re.order[3]]
        );
        assert_eq!(
            split_nested_re.group_members(&s2_id),
            vec![split_nested_re.order[2], split_nested_re.order[4]]
        );
        assert_eq!(split_nested_re.svg(&pal), svg_split_nested);
    }

    #[test]
    fn svg_import_rejects_malformed_atomic_group_metadata_transactionally() {
        let mut s = Scene::default();
        let kept = s.add(Node::new("Rect", 0.0, 0.0));

        let invalid_cases = [
            // Malformed attribute values.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group=""><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group="0"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group="01"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group="-1"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group=" 1"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group="abc"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group="550e8400e29b41d4a716446655440000"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group="999999999999999999999999999999"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            // Missing or invalid group name on keyed <g>.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="   " data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="Bad&#10;Name" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g></svg>"##,
            // Misplaced attribute on non-<g>.
            r##"<svg xmlns="http://www.w3.org/2000/svg" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><rect data-atomic-group="1" width="10" height="10" fill="#000"/></svg>"##,
            // Conflicting name for the same key.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="Alpha" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g><g data-name="Beta" data-atomic-group="1"><rect x="20" width="10" height="10" fill="#000"/></g></svg>"##,
            // Conflicting parent group for the same key.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="P1"><g data-name="Child" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g></g><g data-name="P2"><g data-name="Child" data-atomic-group="1"><rect x="20" width="10" height="10" fill="#000"/></g></g></svg>"##,
            // Conflicting unkeyed parent even when parent has the same label.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="Parent"><g data-name="Child" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g></g><g data-name="Parent"><g data-name="Child" data-atomic-group="1"><rect x="20" width="10" height="10" fill="#000"/></g></g></svg>"##,
            // Depth squashing: nested then root, and root then nested.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="Outer"><g data-name="Inner" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g></g><g data-name="Inner" data-atomic-group="1"><rect x="20" width="10" height="10" fill="#000"/></g></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="Inner" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g><g data-name="Outer"><g data-name="Inner" data-atomic-group="1"><rect x="20" width="10" height="10" fill="#000"/></g></g></svg>"##,
            // Direct self-nesting cycle.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="Loop" data-atomic-group="1"><g data-name="Loop" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g></g></svg>"##,
            // Indirect cycle within a subtree.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group="1"><g data-name="B" data-atomic-group="2"><g data-name="A" data-atomic-group="1"><rect width="10" height="10" fill="#000"/></g></g></g></svg>"##,
            // Mutual cycle across split occurrences.
            r##"<svg xmlns="http://www.w3.org/2000/svg"><g data-name="A" data-atomic-group="1"><g data-name="B" data-atomic-group="2"><rect width="10" height="10" fill="#000"/></g></g><g data-name="B" data-atomic-group="2"><g data-name="A" data-atomic-group="1"><rect x="20" width="10" height="10" fill="#000"/></g></g></svg>"##,
        ];

        for (idx, svg) in invalid_cases.iter().enumerate() {
            assert!(
                s.import(svg).is_err(),
                "expected hostile case #{idx} to be rejected: {svg}"
            );
            assert_eq!(s.order, vec![kept], "scene order mutated on case #{idx}");
            assert_eq!(s.nodes.len(), 1, "scene nodes mutated on case #{idx}");
            assert!(s.validate().is_ok());
        }
    }

    #[test]
    fn subset_retains_only_complete_groups_and_duplicate_noncontiguous_siblings() {
        let mut s = Scene::default();
        let frame = s.add(Node::new("Frame", 0.0, 0.0));
        let mut na = Node::new("Rect", 10.0, 10.0);
        na.parent = Some(frame);
        let a = s.add(na);
        let mut nb = Node::new("Circle", 40.0, 10.0);
        nb.parent = Some(frame);
        let b = s.add(nb);
        let mut nc = Node::new("Triangle", 70.0, 10.0);
        nc.parent = Some(frame);
        let c = s.add(nc);
        let mut nd = Node::new("Diamond", 100.0, 10.0);
        nd.parent = Some(frame);
        let d = s.add(nd);
        let loose = s.add(Node::new("Rect", 200.0, 200.0));

        let inner = s.new_group(&[a, b]).expect("inner");
        let outer = s.new_group(&[a, b, c]).expect("outer");

        // Single selected leaf inside nested groups drops both outer and inner (no ghost parent).
        let leaf_sub = s.subset(&[a]);
        assert!(leaf_sub.validate().is_ok());
        assert_eq!(leaf_sub.order, vec![a]);
        assert_eq!(leaf_sub.nodes[a].parent, None);
        assert!(leaf_sub.nodes[a].groups.is_empty());

        // Selected full subgroup retains its own complete group and drops the partial outer parent.
        let inner_sub = s.subset(&[a, b]);
        assert!(inner_sub.validate().is_ok());
        assert_eq!(inner_sub.order, vec![a, b]);
        assert_eq!(inner_sub.nodes[a].parent, None);
        assert_eq!(inner_sub.nodes[b].parent, None);
        assert_eq!(inner_sub.nodes[a].groups, vec![inner.clone()]);
        assert_eq!(inner_sub.nodes[b].groups, vec![inner.clone()]);

        // Selected full outer group retains both outer and inner in original order.
        let outer_sub = s.subset(&[a, b, c]);
        assert!(outer_sub.validate().is_ok());
        assert_eq!(outer_sub.order, vec![a, b, c]);
        assert_eq!(
            outer_sub.nodes[a].groups,
            vec![outer.clone(), inner.clone()]
        );
        assert_eq!(
            outer_sub.nodes[b].groups,
            vec![outer.clone(), inner.clone()]
        );
        assert_eq!(outer_sub.nodes[c].groups, vec![outer.clone()]);

        // Selected frame retains original layer order, frame parenting, and complete groups inside it.
        let frame_sub = s.subset(&[frame]);
        assert!(frame_sub.validate().is_ok());
        assert_eq!(frame_sub.order, vec![frame, a, b, c, d]);
        assert!(!frame_sub.nodes.contains_key(loose));
        for &child in &[a, b, c, d] {
            assert_eq!(frame_sub.nodes[child].parent, Some(frame));
        }
        assert_eq!(
            frame_sub.nodes[a].groups,
            vec![outer.clone(), inner.clone()]
        );
        assert_eq!(frame_sub.nodes[c].groups, vec![outer]);
        assert!(frame_sub.nodes[d].groups.is_empty());

        // Non-contiguous nested siblings: subset and duplicate.
        let mut s2 = Scene::default();
        let f2 = s2.add(Node::new("Frame", 0.0, 0.0));
        let mut add_child = |kind: &str, x: f64| {
            let mut n = Node::new(kind, x, 10.0);
            n.parent = Some(f2);
            s2.add(n)
        };
        let x0 = add_child("Rect", 10.0);
        let x1 = add_child("Circle", 40.0);
        let x2 = add_child("Triangle", 70.0);
        let x3 = add_child("Diamond", 100.0);
        let x4 = add_child("Rect", 130.0);
        let sub1 = s2.new_group(&[x0, x3]).expect("sub1");
        let sub2 = s2.new_group(&[x2, x4]).expect("sub2");
        let all = s2.new_group(&[x0, x1, x2, x3, x4]).expect("all");

        let sub1_only = s2.subset(&[x0, x3]);
        assert!(sub1_only.validate().is_ok());
        assert_eq!(sub1_only.order, vec![x0, x3]);
        assert_eq!(sub1_only.nodes[x0].groups, vec![sub1.clone()]);
        assert_eq!(sub1_only.nodes[x3].groups, vec![sub1.clone()]);

        let partial_cross = s2.subset(&[x0, x2]);
        assert!(partial_cross.validate().is_ok());
        assert_eq!(partial_cross.order, vec![x0, x2]);
        assert!(partial_cross.nodes[x0].groups.is_empty());
        assert!(partial_cross.nodes[x2].groups.is_empty());

        let dup_sub1 = s2.duplicate(&[x0, x3]);
        assert!(s2.validate().is_ok());
        assert_eq!(dup_sub1.len(), 2);
        assert_eq!(s2.nodes[dup_sub1[0]].parent, Some(f2));
        assert_eq!(s2.nodes[dup_sub1[1]].parent, Some(f2));
        assert_eq!(s2.nodes[dup_sub1[0]].groups.len(), 1);
        assert_eq!(s2.nodes[dup_sub1[0]].groups, s2.nodes[dup_sub1[1]].groups);
        assert_ne!(s2.nodes[dup_sub1[0]].groups[0].id, sub1.id);
        assert_eq!(s2.nodes[dup_sub1[0]].groups[0].name, sub1.name);
        assert_eq!(s2.group_members(&all.id), vec![x0, x1, x2, x3, x4]);

        let dup_all = s2.duplicate(&[x0, x1, x2, x3, x4]);
        assert!(s2.validate().is_ok());
        assert_eq!(dup_all.len(), 5);
        let dup_all_id = s2.nodes[dup_all[0]].groups[0].id.clone();
        let dup_s1_id = s2.nodes[dup_all[0]].groups[1].id.clone();
        let dup_s2_id = s2.nodes[dup_all[2]].groups[1].id.clone();
        assert_ne!(dup_all_id, all.id);
        assert_ne!(dup_s1_id, sub1.id);
        assert_ne!(dup_s2_id, sub2.id);
        assert_ne!(dup_s1_id, dup_s2_id);
        assert_eq!(s2.group_members(&dup_all_id), dup_all);
        assert_eq!(s2.group_members(&dup_s1_id), vec![dup_all[0], dup_all[3]]);
        assert_eq!(s2.group_members(&dup_s2_id), vec![dup_all[2], dup_all[4]]);
        assert_eq!(s2.group_members(&sub1.id), vec![x0, x3]);
        assert_eq!(s2.group_members(&sub2.id), vec![x2, x4]);
    }

    #[test]
    fn svg_gradient_roundtrip_linear_radial_groups_and_stacking() {
        let pal = test_palette();
        let mut orig = Scene::default();
        let frame_id = orig.add(Node::new("Frame", 0.0, 0.0));

        let mut hero = Node::new("Rect", 20.0, 30.0);
        hero.name = "Hero".into();
        hero.blend = "multiply".into();
        hero.gradient = Some(crate::ramp::Ramp {
            radial: false,
            degrees: 45.0,
            stops: vec![
                crate::ramp::Stop {
                    offset: 0.0,
                    color: "accent".into(),
                },
                crate::ramp::Stop {
                    offset: 0.4,
                    color: "#12ab34".into(),
                },
                crate::ramp::Stop {
                    offset: 1.0,
                    color: "ink".into(),
                },
            ],
        });
        let hero_id = orig.add(hero);

        let mut divider = Node::new("Triangle", 160.0, 40.0);
        divider.name = "Divider".into();
        divider.fill = "#334455".into();
        let divider_id = orig.add(divider);

        let mut glow = Node::new("Circle", 220.0, 80.0);
        glow.name = "Glow".into();
        glow.scale = 1.5;
        glow.blend = "screen".into();
        glow.gradient = Some(crate::ramp::Ramp {
            radial: true,
            degrees: 0.0,
            stops: vec![
                crate::ramp::Stop {
                    offset: 0.0,
                    color: "surface".into(),
                },
                crate::ramp::Stop {
                    offset: 0.5,
                    color: "#ff8800".into(),
                },
                crate::ramp::Stop {
                    offset: 1.0,
                    color: "bg".into(),
                },
            ],
        });
        let glow_id = orig.add(glow);

        let mut banner = Node::new("Rect", 40.0, 200.0);
        banner.name = "Banner".into();
        banner.d = "M0 0H200V100H0Z".into();
        banner.gradient = Some(crate::ramp::Ramp {
            radial: false,
            degrees: 135.0,
            stops: vec![
                crate::ramp::Stop {
                    offset: 0.0,
                    color: "#000000".into(),
                },
                crate::ramp::Stop {
                    offset: 1.0,
                    color: "#ffffff".into(),
                },
            ],
        });
        let banner_id = orig.add(banner);

        let grp = orig
            .new_group(&[hero_id, glow_id])
            .expect("split group with gradient layers");
        assert!(orig.validate().is_ok());

        let svg1 = orig.svg(&pal);
        assert!(svg1.contains("<defs>"));
        assert!(svg1.contains("<linearGradient"));
        assert!(svg1.contains("<radialGradient"));
        assert!(svg1.contains("url(#atomic-g"));

        let mut imported = Scene::default();
        let last_id = imported
            .import(&svg1)
            .expect("exported gradient SVG should import");
        assert!(imported.validate().is_ok());
        assert_eq!(imported.order.len(), orig.order.len());
        assert_eq!(last_id, *imported.order.last().unwrap());

        let names: Vec<&str> = imported
            .order
            .iter()
            .map(|&id| imported.nodes[id].name.as_str())
            .collect();
        assert_eq!(names, vec!["Frame", "Hero", "Divider", "Glow", "Banner"]);

        let imp_hero = &imported.nodes[imported.order[1]];
        let imp_divider = &imported.nodes[imported.order[2]];
        let imp_glow = &imported.nodes[imported.order[3]];
        let imp_banner = &imported.nodes[imported.order[4]];

        assert_eq!(imp_hero.groups.len(), 1);
        assert_eq!(imp_hero.groups, imp_glow.groups);
        assert_eq!(imp_hero.groups[0].name, grp.name);
        assert_ne!(imp_hero.groups[0].id, grp.id);
        assert!(imp_divider.groups.is_empty());
        assert!(imp_banner.groups.is_empty());

        let hero_ramp = imp_hero.gradient.as_ref().expect("hero ramp preserved");
        assert!(!hero_ramp.radial);
        assert!((hero_ramp.degrees - 45.0).abs() <= 1e-4);
        assert_eq!(
            hero_ramp.stops,
            vec![
                crate::ramp::Stop {
                    offset: 0.0,
                    color: crate::pack::to_hex(pal.rgb("accent")),
                },
                crate::ramp::Stop {
                    offset: 0.4,
                    color: "#12ab34".into(),
                },
                crate::ramp::Stop {
                    offset: 1.0,
                    color: crate::pack::to_hex(pal.rgb("ink")),
                },
            ]
        );
        assert_eq!(imp_hero.fill, crate::pack::to_hex(pal.rgb("accent")));
        assert_eq!(imp_hero.blend, "multiply");

        assert!(imp_divider.gradient.is_none());
        assert_eq!(imp_divider.fill, "#334455");

        let glow_ramp = imp_glow.gradient.as_ref().expect("glow ramp preserved");
        assert!(glow_ramp.radial);
        assert_eq!(
            glow_ramp.stops,
            vec![
                crate::ramp::Stop {
                    offset: 0.0,
                    color: crate::pack::to_hex(pal.rgb("surface")),
                },
                crate::ramp::Stop {
                    offset: 0.5,
                    color: "#ff8800".into(),
                },
                crate::ramp::Stop {
                    offset: 1.0,
                    color: crate::pack::to_hex(pal.rgb("bg")),
                },
            ]
        );
        assert_eq!(imp_glow.blend, "screen");

        let banner_ramp = imp_banner.gradient.as_ref().expect("banner ramp preserved");
        assert!(!banner_ramp.radial);
        assert!((banner_ramp.degrees - 135.0).abs() <= 1e-4);

        for (&orig_id, &imp_id) in [frame_id, hero_id, divider_id, glow_id, banner_id]
            .iter()
            .zip(imported.order.iter())
        {
            assert_rect_near(
                imported.nodes[imp_id].bounds(),
                orig.nodes[orig_id].bounds(),
                1e-3,
            );
        }

        // Round-trip re-export is idempotent and imported ramps remain editable.
        assert_eq!(imported.svg(&pal), svg1);
        let edit_id = imported.order[1];
        imported.nodes[edit_id].gradient.as_mut().unwrap().degrees = 90.0;
        assert!(imported.validate().is_ok());
        assert_ne!(imported.svg(&pal), svg1);
    }

    #[test]
    fn svg_gradient_import_object_bounding_box_faithful_and_rejects_unfaithful() {
        let faithful = r##"
        <svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 300 300">
            <defs>
                <linearGradient id="h" color-interpolation="linearRGB" x1="0%" y1="50%" x2="100%" y2="50%">
                    <stop offset="0%" stop-color="#112233"/>
                    <stop offset="100%" stop-color="#ddeeff"/>
                </linearGradient>
                <linearGradient id="v" gradientUnits="objectBoundingBox" color-interpolation="linearRGB" x1="0" y1="1" x2="0" y2="0">
                    <stop offset="0" stop-color="#ff0000"/>
                    <stop offset="1" stop-color="#0000ff"/>
                </linearGradient>
                <radialGradient id="sq_rad" color-interpolation="linearRGB" cx="50%" cy="50%" r="50%">
                    <stop offset="0" stop-color="#ffffff"/>
                    <stop offset="1" stop-color="#000000"/>
                </radialGradient>
            </defs>
            <rect id="horiz" x="10" y="10" width="200" height="80" fill="url(#h)"/>
            <rect id="vert" x="10" y="100" width="200" height="80" fill="url(#v)"/>
            <rect id="square" x="10" y="190" width="100" height="100" fill="url(#sq_rad)"/>
        </svg>
        "##;

        let mut s = Scene::default();
        s.import(faithful)
            .expect("faithful objectBoundingBox gradients should import");
        assert!(s.validate().is_ok());
        assert_eq!(s.order.len(), 3);

        let h_ramp = s.nodes[s.order[0]].gradient.as_ref().unwrap();
        assert!(!h_ramp.radial);
        assert!((h_ramp.degrees - 90.0).abs() <= 1e-6);

        let v_ramp = s.nodes[s.order[1]].gradient.as_ref().unwrap();
        assert!(!v_ramp.radial);
        assert!(v_ramp.degrees.abs() <= 1e-6);

        let r_ramp = s.nodes[s.order[2]].gradient.as_ref().unwrap();
        assert!(r_ramp.radial);

        // Unfaithful objectBoundingBox gradients must be rejected rather than misrendered.
        let unfaithful = [
            // Elliptical radial on non-square rect
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><radialGradient id="g" color-interpolation="linearRGB" cx="50%" cy="50%" r="50%"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></radialGradient></defs><rect width="200" height="100" fill="url(#g)"/></svg>"##,
            // Sheared diagonal linear on non-square rect
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" color-interpolation="linearRGB" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="200" height="100" fill="url(#g)"/></svg>"##,
            // Partial span linear
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" color-interpolation="linearRGB" x1="0.2" y1="0" x2="0.8" y2="0"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="100" height="100" fill="url(#g)"/></svg>"##,
        ];
        for svg in unfaithful {
            let mut tmp = Scene::default();
            assert!(tmp.import(svg).is_err(), "expected rejection for: {svg}");
            assert!(tmp.nodes.is_empty());
        }
    }

    #[test]
    fn svg_gradient_import_rejects_unsupported_and_rolls_back_transactionally() {
        let mut existing = Scene::default();
        let kept = existing.add(Node::new("Rect", 0.0, 0.0));

        let invalid_cases = [
            // Missing gradient id
            r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#missing)"/></svg>"##,
            // Duplicate gradient id in defs
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="dup" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient><linearGradient id="dup" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#dup)"/></svg>"##,
            // External url reference
            r##"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(other.svg#g)"/></svg>"##,
            // Gradient href inheritance
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="base" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient><linearGradient id="ref" href="#base"/></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#ref)"/></svg>"##,
            // Gradient xlink:href inheritance
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink"><defs><linearGradient id="base" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient><linearGradient id="ref" xlink:href="#base"/></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#ref)"/></svg>"##,
            // gradientTransform
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" gradientTransform="rotate(45)" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Shape transform on gradient fill
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" transform="translate(10, 0)" fill="url(#g)"/></svg>"##,
            // Parent group transform on gradient fill
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><g transform="scale(2)"><rect width="100" height="100" fill="url(#g)"/></g></svg>"##,
            // spreadMethod != pad
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" spreadMethod="repeat" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Missing color-interpolation (defaults to sRGB)
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Explicit sRGB color-interpolation
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="sRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Semi-transparent stop
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000" stop-opacity="0.5"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Mismatched userSpaceOnUse linear bounds
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="20" y1="50" x2="80" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Mismatched userSpaceOnUse radial center/radius
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><radialGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" cx="30" cy="50" r="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></radialGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Off-center focal point fx
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><radialGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" cx="50" cy="50" r="50" fx="20" fy="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></radialGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Non-zero focal radius fr
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><radialGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" cx="50" cy="50" r="50" fr="10"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></radialGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g)"/></svg>"##,
            // Complex paint fallback after url(...)
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="url(#g) #ff0000"/></svg>"##,
            // Gradient stroke paint
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><linearGradient id="g" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="0" y1="50" x2="100" y2="50"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs><rect width="10" height="10" fill="#112233"/><rect width="100" height="100" fill="none" stroke="url(#g)" stroke-width="4"/></svg>"##,
        ];

        for (idx, svg) in invalid_cases.iter().enumerate() {
            assert!(
                existing.import(svg).is_err(),
                "expected gradient case #{idx} to be rejected: {svg}"
            );
            assert_eq!(
                existing.order,
                vec![kept],
                "scene order mutated on case #{idx}"
            );
            assert_eq!(
                existing.nodes.len(),
                1,
                "scene nodes mutated on case #{idx}"
            );
            assert!(existing.validate().is_ok());
        }
    }

    #[test]
    fn wave12_shader_opacity_sync_winner_and_telemetry_default() {
        let mut n = Node::new("Frame", 0.0, 0.0);
        n.set_finish(crate::finish::Finish::Prism);
        n.shader_params.intensity = 0.7;
        n.fills = n.effective_fills();
        let sh_idx = n
            .fills
            .iter()
            .position(|l| matches!(l.kind, FillKind::Shader { .. }))
            .expect("shader fill sublayer");
        assert!((n.fills[sh_idx].opacity - 0.7).abs() < 1e-4);

        // Scrubbing sublayer opacity updates live GPU shader_params.intensity
        n.fills[sh_idx].opacity = 0.35;
        n.sync_legacy_from_fills();
        assert!((n.shader_params.intensity - 0.35).abs() < 1e-4);

        // Scrubbing Shader Studio opacity syncs back to the FillLayer row
        n.shader_params.intensity = 0.85;
        n.sync_shader_to_fills();
        assert!((n.fills[sh_idx].opacity - 0.85).abs() < 1e-4);

        // Winner flag serializes cleanly and omits when false
        assert!(!n.winner);
        assert!(!serde_json::to_string(&n).unwrap().contains("winner"));
        n.winner = true;
        let round: Node = serde_json::from_str(&serde_json::to_string(&n).unwrap()).unwrap();
        assert!(round.winner);

        // Local diagnostic telemetry is strictly OFF by default
        assert!(!crate::recent::Preferences::default().telemetry_enabled);
    }

    #[test]
    fn audit_per_fill_opacity_and_stack_order_render_distinctly() {
        let pack = crate::pack::editorial_warm();
        let make_scene = |fills: Vec<FillLayer>| {
            let mut s = Scene::default();
            let mut n = Node::new("Rectangle", 0.0, 0.0);
            n.d = "M0 0H40V40H0Z".into();
            n.fill = "accent".into();
            n.fills = fills;
            n.sync_legacy_from_fills();
            s.add(n);
            s
        };
        // Single fill at 17% opacity must render semi-transparent (alpha ~ 43), NOT 255!
        let s_17 = make_scene(vec![FillLayer {
            kind: FillKind::Solid { color: "accent".into() },
            opacity: 0.17,
            blend: ShaderBlend::Normal,
            visible: true,
        }]);
        let png_17 = crate::output::png_bytes(&s_17, &pack, 1.0, true).unwrap();
        let img_17 = image::load_from_memory(&png_17).unwrap().to_rgba8();
        let center_17 = img_17.get_pixel(20, 20).0;
        assert!(center_17[3] > 20 && center_17[3] < 80, "expected ~17% alpha, got {:?}", center_17);

        // Stack order: surface bottom + accent 50% top MUST differ from accent 50% bottom + surface 100% top!
        let s_accent_top = make_scene(vec![
            FillLayer { kind: FillKind::Solid { color: "surface".into() }, opacity: 1.0, blend: ShaderBlend::Normal, visible: true },
            FillLayer { kind: FillKind::Solid { color: "accent".into() }, opacity: 0.5, blend: ShaderBlend::Normal, visible: true },
        ]);
        let s_surface_top = make_scene(vec![
            FillLayer { kind: FillKind::Solid { color: "accent".into() }, opacity: 0.5, blend: ShaderBlend::Normal, visible: true },
            FillLayer { kind: FillKind::Solid { color: "surface".into() }, opacity: 1.0, blend: ShaderBlend::Normal, visible: true },
        ]);
        let px_a = image::load_from_memory(&crate::output::png_bytes(&s_accent_top, &pack, 1.0, true).unwrap()).unwrap().to_rgba8().get_pixel(20, 20).0;
        let px_s = image::load_from_memory(&crate::output::png_bytes(&s_surface_top, &pack, 1.0, true).unwrap()).unwrap().to_rgba8().get_pixel(20, 20).0;
        assert_ne!(px_a, px_s, "top fill order must change rendered pixel");
    }

    #[test]
    fn audit_image_fill_opacity_stacked_fills_material_and_svg_parity() {
        let pack = crate::pack::editorial_warm();
        let tmp = std::env::temp_dir().join(format!("atomic-img-op-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(tmp.join("assets")).unwrap();
        let mut red = image::RgbaImage::new(16, 16);
        for p in red.pixels_mut() {
            *p = image::Rgba([240, 20, 20, 255]);
        }
        let rel = "assets/red.png".to_owned();
        red.save(tmp.join(&rel)).unwrap();

        let render_center = |fills: Vec<FillLayer>, node_op: f64| -> [u8; 4] {
            let mut s = Scene::default();
            s.root = Some(tmp.clone());
            let mut n = Node::new("Rectangle", 0.0, 0.0);
            n.d = "M0 0H40V40H0Z".into();
            n.fill.clear();
            n.opacity = node_op;
            n.fills = fills;
            n.sync_legacy_from_fills();
            s.add(n);
            let png = crate::output::png_bytes(&s, &pack, 1.0, true).unwrap();
            image::load_from_memory(&png).unwrap().to_rgba8().get_pixel(20, 20).0
        };

        // Continuous image fill opacity (NOT binary on/off!): 25% < 60% < 100%, and composes with node.opacity.
        let p25 = render_center(
            vec![FillLayer {
                kind: FillKind::Image { asset: rel.clone() },
                opacity: 0.25,
                blend: ShaderBlend::Normal,
                visible: true,
            }],
            1.0,
        );
        let p60 = render_center(
            vec![FillLayer {
                kind: FillKind::Image { asset: rel.clone() },
                opacity: 0.60,
                blend: ShaderBlend::Normal,
                visible: true,
            }],
            1.0,
        );
        let p50x50 = render_center(
            vec![FillLayer {
                kind: FillKind::Image { asset: rel.clone() },
                opacity: 0.50,
                blend: ShaderBlend::Normal,
                visible: true,
            }],
            0.50,
        );
        assert!(p25[3] > 40 && p25[3] < 90, "25% image fill alpha expected ~64, got {:?}", p25);
        assert!(p60[3] > 125 && p60[3] < 180, "60% image fill alpha expected ~153, got {:?}", p60);
        assert!(p50x50[3] > 40 && p50x50[3] < 90, "50%x50% image alpha expected ~64, got {:?}", p50x50);
        assert!(p25[3] < p60[3], "image fill opacity must increase smoothly");

        // Stacked fills with Image: solid blue bottom + 50% red image top produces blended purple.
        let stacked = render_center(
            vec![
                FillLayer {
                    kind: FillKind::Solid { color: "#0000ff".into() },
                    opacity: 1.0,
                    blend: ShaderBlend::Normal,
                    visible: true,
                },
                FillLayer {
                    kind: FillKind::Image { asset: rel.clone() },
                    opacity: 0.50,
                    blend: ShaderBlend::Normal,
                    visible: true,
                },
            ],
            1.0,
        );
        assert!(stacked[0] > 80 && stacked[2] > 80 && stacked[3] > 240, "expected blended purple, got {:?}", stacked);

        // Legacy standalone image suppresses placeholder "surface" bg; Frame keeps bg behind Image.
        let mut img_node = Node::new("Rectangle", 0.0, 0.0);
        img_node.fill = "surface".into();
        img_node.image = Some(rel.clone());
        let ef_standalone = img_node.effective_fills();
        assert_eq!(ef_standalone.len(), 1);
        assert!(matches!(ef_standalone[0].kind, FillKind::Image { .. }));

        let mut img_frame = Node::new("Frame", 0.0, 0.0);
        img_frame.fill = "bg".into();
        img_frame.image = Some(rel.clone());
        let ef_frame = img_frame.effective_fills();
        assert_eq!(ef_frame.len(), 2);
        assert!(matches!(ef_frame[0].kind, FillKind::Solid { .. }));
        assert!(matches!(ef_frame[1].kind, FillKind::Image { .. }));

        // Custom WGSL material survives fill edits through sync_legacy_from_fills().
        let mut mat_node = Node::new("Rectangle", 0.0, 0.0);
        mat_node.material = Some(
            crate::material::Material::new(
                "fn material(uv:vec2<f32>, normal:vec3<f32>, color:vec3<f32>, time:f32) -> vec3<f32> { return color; }",
            )
            .unwrap(),
        );
        mat_node.fills = mat_node.effective_fills();
        mat_node.fills[0].opacity = 0.7;
        mat_node.sync_legacy_from_fills();
        assert!(mat_node.material.is_some(), "editing fills must not wipe custom WGSL material");

        // Gen stack push/step keeps fills Image asset synchronized.
        let mut gen_node = Node::new("Frame", 0.0, 0.0);
        gen_node.image = Some(rel.clone());
        gen_node.fills = gen_node.effective_fills();
        gen_node.push_gen_version(GenVersion {
            id: "v2".into(),
            file: "assets/v2.png".into(),
            provider: GenProvider::Import,
            prompt: "v2".into(),
            model: None,
            created_at_ms: 0,
            note: None,
        });
        assert_eq!(gen_node.active_image_fill(), Some(("assets/v2.png", 1.0)));

        // SVG export: stroke-only node gets fill="none" (never #000000) and emits stroke-opacity + fill-opacity.
        let mut svg_scene = Scene::default();
        let mut stroke_only = Node::new("Rectangle", 0.0, 0.0);
        stroke_only.d = "M0 0H20V20H0Z".into();
        stroke_only.fill.clear();
        stroke_only.strokes = vec![StrokeLayer {
            color: "#ff0000".into(),
            width: 2.0,
            align: StrokeAlign::Center,
            opacity: 0.4,
            visible: true,
            dash: None,
        }];
        stroke_only.sync_legacy_from_strokes();
        svg_scene.add(stroke_only);

        let mut half_fill = Node::new("Rectangle", 30.0, 0.0);
        half_fill.d = "M0 0H20V20H0Z".into();
        half_fill.fills = vec![FillLayer {
            kind: FillKind::Solid { color: "#00ff00".into() },
            opacity: 0.5,
            blend: ShaderBlend::Normal,
            visible: true,
        }];
        half_fill.sync_legacy_from_fills();
        svg_scene.add(half_fill);

        let svg = svg_scene.svg(&pack.palette);
        assert!(svg.contains(r#"fill="none""#), "stroke-only node must export fill=\"none\": {svg}");
        assert!(svg.contains(r#"stroke-opacity="0.400""#), "stroke opacity missing in SVG: {svg}");
        assert!(svg.contains(r#"fill-opacity="0.500""#), "fill opacity missing in SVG: {svg}");

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn frame_links_rename_keeps_frame() {
        let mut s = Scene::default();
        let f = s.add(Node::new("Frame", 0.0, 0.0));
        let mut child = Node::new("Rect", 10.0, 10.0);
        child.parent = Some(f);
        s.add(child);
        assert!(s.nodes[f].frame && s.nodes[f].is_frame());
        s.nodes[f].name = "Hero".into();
        assert!(s.nodes[f].is_frame(), "renaming a frame must keep it a frame");
        assert!(s.validate().is_ok());
        let reloaded: Scene = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert!(reloaded.nodes.values().any(|n| n.name == "Hero" && n.is_frame()));
        assert!(reloaded.validate().is_ok());
    }

    #[test]
    fn frame_links_legacy_json_hydrates_frame() {
        let mut s = Scene::default();
        s.add(Node::new("Frame", 0.0, 0.0));
        let mut v = serde_json::to_value(&s).unwrap();
        let raw = v.to_string();
        assert!(raw.contains("\"frame\":true"));
        // Drop the explicit flag, as in legacy files without explicit frame booleans.
        fn strip(v: &mut serde_json::Value) {
            match v {
                serde_json::Value::Object(m) => {
                    m.remove("frame");
                    m.values_mut().for_each(strip);
                }
                serde_json::Value::Array(a) => a.iter_mut().for_each(strip),
                _ => {}
            }
        }
        strip(&mut v);
        let legacy: Scene = serde_json::from_value(v).unwrap();
        assert!(legacy.nodes.values().all(|n| n.frame && n.is_frame()));
    }

    #[test]
    fn frame_links_repair_fixes_dangling_and_titles() {
        let mut s = Scene::default();
        s.add(Node::new("Frame", 0.0, 0.0));
        let mut rect = Node::new("Rect", 0.0, 0.0);
        rect.uid = Some("rect-uid".into());
        let r = s.add(rect);
        let mut kid = Node::new("Rect", 0.0, 0.0);
        kid.uid = Some("kid-uid".into());
        kid.parent = Some(r);
        let k = s.add(kid);
        let err = s.validate().unwrap_err();
        assert!(err.contains("Broken frame relationship") && err.contains("kid-uid") && err.contains("parent_not_frame"), "{err}");

        // Dangling parent: point at a removed node.
        let mut temp = Node::new("Frame", 0.0, 0.0);
        temp.uid = Some("temp".into());
        let gone = s.add(temp);
        s.nodes.remove(gone);
        s.order.retain(|&i| i != gone);
        let mut orphan = Node::new("Rect", 0.0, 0.0);
        orphan.uid = Some("orphan-uid".into());
        orphan.parent = Some(gone);
        let o = s.add(orphan);
        s.nodes[r].frame_title = Some("Not a frame".into());

        assert_eq!(s.repair_frame_links(), 3);
        assert_eq!(s.nodes[k].parent, None);
        assert_eq!(s.nodes[o].parent, None);
        assert_eq!(s.nodes[r].frame_title, None);
        assert!(s.validate().is_ok());
        assert_eq!(s.repair_frame_links(), 0);

        let mut titled = Scene::default();
        let mut t = Node::new("Rect", 0.0, 0.0);
        t.uid = Some("t-uid".into());
        t.frame_title = Some("x".into());
        titled.add(t);
        let err = titled.validate().unwrap_err();
        assert!(err.contains("t-uid") && err.contains("non_frame_title"), "{err}");

        let mut dangling = Scene::default();
        let tmp_id = dangling.add(Node::new("Frame", 0.0, 0.0));
        dangling.nodes.remove(tmp_id);
        dangling.order.clear();
        let mut d = Node::new("Rect", 0.0, 0.0);
        d.uid = Some("d-uid".into());
        d.parent = Some(tmp_id);
        dangling.add(d);
        let err = dangling.validate().unwrap_err();
        assert!(err.contains("d-uid") && err.contains("dangling_parent"), "{err}");
    }

    #[test]
    fn frame_links_repair_leaves_cycles() {
        let mut s = Scene::default();
        let a = s.add(Node::new("Frame", 0.0, 0.0));
        let b = s.add(Node::new("Frame", 500.0, 0.0));
        s.nodes[a].parent = Some(b);
        s.nodes[b].parent = Some(a);
        assert_eq!(s.repair_frame_links(), 0);
        let err = s.validate().unwrap_err();
        assert!(err.starts_with("Cyclic or overly deep frame nesting"), "{err}");
    }

    #[test]
    fn svg_lenient_import_accepts_standard_srgb_and_illustrator_gradients() {
        let real_world_svg = r##"
        <svg xmlns="http://www.w3.org/2000/svg" width="512" height="512" viewBox="0 0 512 512" fill="none">
          <defs>
            <radialGradient id="tile-bg" cx="50%" cy="50%" r="55%">
              <stop offset="0%" stop-color="#2c3742"/>
              <stop offset="65%" stop-color="#171d24"/>
              <stop offset="100%" stop-color="#101419"/>
            </radialGradient>
            <linearGradient id="wave-grad" x1="48" y1="340" x2="462" y2="70" gradientUnits="userSpaceOnUse">
              <stop offset="0%" stop-color="#b8bd6c"/>
              <stop offset="44%" stop-color="#c974b6"/>
              <stop offset="100%" stop-color="#c0da94"/>
            </linearGradient>
            <radialGradient id="core-glow" color-interpolation="sRGB" cx="62%" cy="38%" r="64%" fx="64%" fy="34%">
              <stop offset="0%" stop-color="#ffe56e"/>
              <stop offset="100%" stop-color="#9b5614"/>
            </radialGradient>
          </defs>
          <rect width="512" height="512" fill="url(#tile-bg)"/>
          <rect x="60" y="90" width="380" height="220" fill="url(#wave-grad)"/>
          <circle cx="256" cy="256" r="39" fill="url(#core-glow)"/>
        </svg>
        "##;

        // Strict round-trip importer still rejects omitted/sRGB color-interpolation.
        let mut strict_scene = Scene::default();
        assert!(strict_scene.import(real_world_svg).is_err());

        // Lenient importer with allow_srgb_gradients=false also rejects.
        let mut strict_opt_scene = Scene::default();
        assert!(strict_opt_scene
            .import_figma_or_svg_with_gradient_mode(real_world_svg, None, false, true, false)
            .is_err());

        // Default lenient importer (used by MCP import_svg) imports all 3 gradient shapes cleanly.
        let mut lenient_scene = Scene::default();
        let (ids, _) = lenient_scene
            .import_figma_or_svg_with_opts(real_world_svg, None, false, true)
            .expect("standard Illustrator/Figma SVG gradients should import cleanly");
        assert_eq!(ids.len(), 3);
        assert!(lenient_scene.validate().is_ok());

        let bg_ramp = lenient_scene.nodes[ids[0]]
            .gradient
            .as_ref()
            .expect("tile-bg radial ramp");
        assert!(bg_ramp.radial);
        assert_eq!(bg_ramp.stops.len(), 3);

        let wave_ramp = lenient_scene.nodes[ids[1]]
            .gradient
            .as_ref()
            .expect("wave-grad linear ramp");
        assert!(!wave_ramp.radial);
        assert_eq!(wave_ramp.stops.len(), 3);

        let core_ramp = lenient_scene.nodes[ids[2]]
            .gradient
            .as_ref()
            .expect("core-glow radial ramp");
        assert!(core_ramp.radial);
        assert_eq!(core_ramp.stops.len(), 2);

        // strip_backdrop=true drops the leading full-viewBox opaque <rect> (tile-bg) while keeping the icon shapes.
        let mut stripped_scene = Scene::default();
        let (stripped_ids, _) = stripped_scene
            .import_figma_or_svg_with_options(real_world_svg, None, false, true, true, true)
            .expect("strip_backdrop should keep icon shapes");
        assert_eq!(stripped_ids.len(), 2);

        // snap_tokens=true also snaps palette-near gradient stop colors.
        let pack = crate::pack::paper_daylight();
        let snap_svg = format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100">
              <defs>
                <linearGradient id="g" x1="0" y1="0" x2="100" y2="0" gradientUnits="userSpaceOnUse">
                  <stop offset="0%" stop-color="{}"/>
                  <stop offset="100%" stop-color="#00d4ff"/>
                </linearGradient>
              </defs>
              <rect width="100" height="100" fill="{}"/>
              <path d="M10 10 C40 10 60 90 90 90 Z" fill="url(#g)"/>
            </svg>"##,
            pack.palette.accent, pack.palette.bg
        );
        let mut snapped_scene = Scene::default();
        let (snapped_ids, snapped_count) = snapped_scene
            .import_figma_or_svg_with_options(&snap_svg, Some(&pack.palette), true, true, true, true)
            .expect("snap_tokens + strip_backdrop should succeed");
        assert_eq!(snapped_ids.len(), 1);
        assert!(snapped_count >= 1);
        let grad = snapped_scene.nodes[snapped_ids[0]]
            .gradient
            .as_ref()
            .expect("snapped gradient");
        assert_eq!(grad.stops[0].color, "accent");
        assert_eq!(grad.stops[1].color, "#00d4ff");
    }

    #[test]
    fn svg_import_rejects_deeply_nested_anonymous_groups_without_stack_overflow() {
        let depth = 500;
        let mut svg = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg">"#);
        for _ in 0..depth {
            svg.push_str("<g>");
        }
        svg.push_str(r##"<rect width="10" height="10" fill="#000"/>"##);
        for _ in 0..depth {
            svg.push_str("</g>");
        }
        svg.push_str("</svg>");
        let mut scene = Scene::default();
        assert!(scene.import(&svg).is_err());
        assert!(scene.import_figma_or_svg(&svg, None, false).is_err());
    }

    #[test]
    fn scene_validate_rejects_extreme_effects_and_non_finite_shader_params() {
        let mut scene = Scene::default();
        let mut n = Node::new("Rectangle", 0.0, 0.0);
        n.effects.push(EffectLayer {
            kind: EffectKind::Blur { radius: 1e300 },
            opacity: 1.0,
            visible: true,
        });
        scene.add(n);
        assert!(scene.validate().is_err());

        let mut scene2 = Scene::default();
        let mut n2 = Node::new("Rectangle", 0.0, 0.0);
        n2.shader_params.scale = f32::NAN;
        scene2.add(n2);
        assert!(scene2.validate().is_err());
    }
}
