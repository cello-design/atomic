//! Standalone frame-to-frame motion interpolation between two Atomic frames.

use std::collections::{HashMap, HashSet};

use kurbo::{BezPath, PathEl, Point};

use crate::pack::{Curve, Palette, StylePack, linear_to_srgb, num, oklab, parse_hex, to_hex};
use crate::ramp::{Ramp, Stop};
use crate::scene::{Id, Node, Scene, ShaderBlend, ShaderMask, ShaderParams, ShadowSpec};

const DEFAULT_FPS: u32 = 30;
const HOLD_FRAMES: u32 = 15;
const SIZE_EPS: f64 = 1e-3;
const DAMPING_EPS: f64 = 1e-6;
const MIN_SCALE: f64 = 1e-4;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipEasing {
    #[default]
    PackDefault,
    Linear,
    EaseOut,
    EaseIn,
    EaseInOut,
    Spring,
    CrispStep,
}

impl ClipEasing {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "linear" => Self::Linear,
            "ease-out" | "ease_out" | "cubic-out" | "cubic_out" => Self::EaseOut,
            "ease-in" | "ease_in" | "cubic-in" | "cubic_in" => Self::EaseIn,
            "ease-in-out" | "ease_in_out" | "cubic-in-out" => Self::EaseInOut,
            "spring" => Self::Spring,
            "crisp-step" | "step" => Self::CrispStep,
            _ => Self::PackDefault,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ClipOptions {
    pub duration_ms: Option<u64>,
    pub hold_ms: Option<u64>,
    pub fps: Option<u32>,
    pub easing: ClipEasing,
}

#[derive(Clone, Copy, Debug)]
pub struct SequenceStep {
    pub from: Id,
    pub to: Id,
    pub duration_ms: u64,
    pub easing: ClipEasing,
}

#[derive(Clone, Debug)]
struct ColorTrack {
    raw: (String, String),
    lab: Option<([f64; 3], [f64; 3])>,
    alpha: (f64, f64),
}

impl ColorTrack {
    fn new(label: &str, start: &str, end: &str, palette: &Palette) -> Result<Self, String> {
        if crate::scene::is_no_fill(start) && crate::scene::is_no_fill(end) {
            return Ok(Self {
                raw: (start.to_owned(), end.to_owned()),
                lab: None,
                alpha: (0.0, 0.0),
            });
        }
        let (sr, sg, sb, sa) = resolve_fill_rgba(label, start, palette)?;
        let (er, eg, eb, ea) = resolve_fill_rgba(label, end, palette)?;
        // When one end is fully transparent, keep the visible end's RGB so fading to `transparent`
        // never passes through muddy black.
        let s_rgb = if sa == 0 && ea > 0 { [er, eg, eb] } else { [sr, sg, sb] };
        let e_rgb = if ea == 0 && sa > 0 { [sr, sg, sb] } else { [er, eg, eb] };
        Ok(Self {
            raw: (start.to_owned(), end.to_owned()),
            lab: Some((oklab(s_rgb), oklab(e_rgb))),
            alpha: (sa as f64, ea as f64),
        })
    }

    fn sample(&self, progress: f64, is_start: bool, is_end: bool) -> String {
        if is_start || (!is_end && self.raw.0 == self.raw.1) {
            return self.raw.0.clone();
        }
        if is_end {
            return self.raw.1.clone();
        }
        let Some((a, b)) = self.lab else {
            return self.raw.0.clone();
        };
        let t = progress.clamp(0.0, 1.0);
        let [r, g, bl] = from_oklab([
            lerp(a[0], b[0], t),
            lerp(a[1], b[1], t),
            lerp(a[2], b[2], t),
        ]);
        let al = lerp(self.alpha.0, self.alpha.1, t).round().clamp(0.0, 255.0) as u8;
        if al == 255 {
            to_hex([r, g, bl])
        } else {
            format!("#{r:02x}{g:02x}{bl:02x}{al:02x}")
        }
    }
}

#[derive(Clone, Debug)]
enum TintTrack {
    None,
    Morph(ColorTrack),
    Step(Option<String>, Option<String>),
}

impl TintTrack {
    fn new(
        label: &str,
        start: Option<&str>,
        end: Option<&str>,
        palette: &Palette,
    ) -> Result<Self, String> {
        match (start, end) {
            (None, None) => Ok(Self::None),
            (Some(a), Some(b)) => Ok(Self::Morph(ColorTrack::new(label, a, b, palette)?)),
            (a, b) => Ok(Self::Step(a.map(str::to_owned), b.map(str::to_owned))),
        }
    }

    fn sample(&self, progress: f64, is_start: bool, is_end: bool) -> Option<String> {
        match self {
            Self::None => None,
            Self::Morph(ct) => Some(ct.sample(progress, is_start, is_end)),
            Self::Step(a, b) => {
                if is_start || (!is_end && progress < 0.5) {
                    a.clone()
                } else {
                    b.clone()
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
struct ShaderParamsTrack {
    scale: (f64, f64),
    contrast: (f64, f64),
    intensity: (f64, f64),
    angle_deg: (f64, f64),
    grain: (f64, f64),
    speed: (f64, f64),
    mask_threshold: (f64, f64),
    mask_softness: (f64, f64),
    mask: (ShaderMask, ShaderMask),
    blend: (ShaderBlend, ShaderBlend),
    phase: (f64, f64),
    tint: TintTrack,
}

impl ShaderParamsTrack {
    fn build(
        label: &str,
        a: &ShaderParams,
        b: &ShaderParams,
        palette: &Palette,
    ) -> Result<Option<Self>, String> {
        if a == b {
            return Ok(None);
        }
        Ok(Some(Self {
            scale: (f64::from(a.scale), f64::from(b.scale)),
            contrast: (f64::from(a.contrast), f64::from(b.contrast)),
            intensity: (f64::from(a.intensity), f64::from(b.intensity)),
            angle_deg: (f64::from(a.angle_deg), f64::from(b.angle_deg)),
            grain: (f64::from(a.grain), f64::from(b.grain)),
            speed: (f64::from(a.speed), f64::from(b.speed)),
            mask_threshold: (f64::from(a.mask_threshold), f64::from(b.mask_threshold)),
            mask_softness: (f64::from(a.mask_softness), f64::from(b.mask_softness)),
            mask: (a.mask, b.mask),
            blend: (a.blend, b.blend),
            phase: (f64::from(a.phase), f64::from(b.phase)),
            tint: TintTrack::new(label, a.tint.as_deref(), b.tint.as_deref(), palette)?,
        }))
    }

    fn sample(&self, p: f64, is_start: bool, is_end: bool) -> ShaderParams {
        let pick = |pair: (f64, f64)| -> f32 {
            if is_start {
                pair.0 as f32
            } else if is_end {
                pair.1 as f32
            } else {
                lerp(pair.0, pair.1, p) as f32
            }
        };
        let use_end = is_end || (!is_start && p >= 0.5);
        ShaderParams {
            scale: pick(self.scale).clamp(0.25, 4.0),
            contrast: pick(self.contrast).clamp(0.25, 2.5),
            intensity: pick(self.intensity).clamp(0.0, 1.0),
            angle_deg: pick(self.angle_deg).clamp(-3600.0, 3600.0),
            grain: pick(self.grain).clamp(0.0, 1.0),
            speed: pick(self.speed).clamp(0.0, 3.0),
            tint: self.tint.sample(p, is_start, is_end),
            mask: if use_end { self.mask.1 } else { self.mask.0 },
            mask_threshold: pick(self.mask_threshold).clamp(0.05, 0.95),
            mask_softness: pick(self.mask_softness).clamp(0.02, 0.5),
            blend: if use_end { self.blend.1 } else { self.blend.0 },
            phase: pick(self.phase).clamp(-1000.0, 1000.0),
        }
    }
}

/// Mesh gradient motion: matching `rows × cols` interpolate point positions and colors;
/// anything else (added, removed or resized mesh) switches at the halfway mark.
#[derive(Clone, Debug)]
struct MeshTrack {
    a: Option<crate::mesh::MeshGradient>,
    b: Option<crate::mesh::MeshGradient>,
    palette: Palette,
}

impl MeshTrack {
    fn build(
        a: Option<&crate::mesh::MeshGradient>,
        b: Option<&crate::mesh::MeshGradient>,
        palette: &Palette,
    ) -> Option<Self> {
        if a == b {
            return None;
        }
        Some(Self {
            a: a.cloned(),
            b: b.cloned(),
            palette: palette.clone(),
        })
    }

    fn sample(&self, p: f64, is_start: bool, is_end: bool) -> Option<crate::mesh::MeshGradient> {
        if is_start {
            return self.a.clone();
        }
        if is_end {
            return self.b.clone();
        }
        if let (Some(a), Some(b)) = (&self.a, &self.b)
            && let Some(m) = crate::mesh::lerp(a, b, &self.palette, p)
        {
            return Some(m);
        }
        if p < 0.5 { self.a.clone() } else { self.b.clone() }
    }
}

#[derive(Clone, Debug)]
struct LightTrack {
    range: (f64, f64),
    start_raw: Option<f64>,
    end_raw: Option<f64>,
}

impl LightTrack {
    fn build(a: Option<f64>, b: Option<f64>) -> Option<Self> {
        if a == b {
            return None;
        }
        Some(Self {
            range: (a.unwrap_or(0.0), b.unwrap_or(0.0)),
            start_raw: a,
            end_raw: b,
        })
    }

    fn sample(&self, p: f64, is_start: bool, is_end: bool) -> Option<f64> {
        if is_start {
            self.start_raw
        } else if is_end {
            self.end_raw
        } else {
            Some(lerp(self.range.0, self.range.1, p))
        }
    }
}

#[derive(Clone, Debug)]
struct ShadowTrack {
    x: (f64, f64),
    y: (f64, f64),
    blur: (f64, f64),
    spread: (f64, f64),
    opacity: (f64, f64),
    color: ColorTrack,
    start_some: bool,
    end_some: bool,
}

impl ShadowTrack {
    fn build(
        label: &str,
        a: Option<&ShadowSpec>,
        b: Option<&ShadowSpec>,
        palette: &Palette,
    ) -> Result<Option<Self>, String> {
        if a == b {
            return Ok(None);
        }
        match (a, b) {
            (Some(sa), Some(sb)) => Ok(Some(Self {
                x: (sa.x, sb.x),
                y: (sa.y, sb.y),
                blur: (sa.blur, sb.blur),
                spread: (sa.spread, sb.spread),
                opacity: (sa.opacity, sb.opacity),
                color: ColorTrack::new(label, &sa.color, &sb.color, palette)?,
                start_some: true,
                end_some: true,
            })),
            (Some(sa), None) => Ok(Some(Self {
                x: (sa.x, sa.x),
                y: (sa.y, sa.y),
                blur: (sa.blur, sa.blur),
                spread: (sa.spread, sa.spread),
                opacity: (sa.opacity, 0.0),
                color: ColorTrack::new(label, &sa.color, &sa.color, palette)?,
                start_some: true,
                end_some: false,
            })),
            (None, Some(sb)) => Ok(Some(Self {
                x: (sb.x, sb.x),
                y: (sb.y, sb.y),
                blur: (sb.blur, sb.blur),
                spread: (sb.spread, sb.spread),
                opacity: (0.0, sb.opacity),
                color: ColorTrack::new(label, &sb.color, &sb.color, palette)?,
                start_some: false,
                end_some: true,
            })),
            (None, None) => Ok(None),
        }
    }

    fn sample(&self, p: f64, is_start: bool, is_end: bool) -> Option<ShadowSpec> {
        if is_start && !self.start_some {
            return None;
        }
        if is_end && !self.end_some {
            return None;
        }
        Some(ShadowSpec {
            x: if is_start {
                self.x.0
            } else if is_end {
                self.x.1
            } else {
                lerp(self.x.0, self.x.1, p)
            },
            y: if is_start {
                self.y.0
            } else if is_end {
                self.y.1
            } else {
                lerp(self.y.0, self.y.1, p)
            },
            blur: if is_start {
                self.blur.0
            } else if is_end {
                self.blur.1
            } else {
                lerp(self.blur.0, self.blur.1, p).max(0.0)
            },
            spread: if is_start {
                self.spread.0
            } else if is_end {
                self.spread.1
            } else {
                lerp(self.spread.0, self.spread.1, p)
            },
            opacity: if is_start {
                self.opacity.0
            } else if is_end {
                self.opacity.1
            } else {
                lerp(self.opacity.0, self.opacity.1, p).clamp(0.0, 1.0)
            },
            color: self.color.sample(p, is_start, is_end),
        })
    }
}

#[derive(Clone, Debug)]
struct RampTrack {
    radial: bool,
    degrees: (f64, f64),
    stops: Vec<((f64, f64), ColorTrack)>,
}

impl RampTrack {
    fn build(
        label: &str,
        a: Option<&Ramp>,
        b: Option<&Ramp>,
        palette: &Palette,
    ) -> Result<Option<Self>, String> {
        let (Some(ga), Some(gb)) = (a, b) else {
            return Ok(None);
        };
        if ga == gb {
            return Ok(None);
        }
        let mut stops = Vec::with_capacity(ga.stops.len());
        for (sa, sb) in ga.stops.iter().zip(gb.stops.iter()) {
            stops.push((
                (sa.offset, sb.offset),
                ColorTrack::new(label, &sa.color, &sb.color, palette)?,
            ));
        }
        Ok(Some(Self {
            radial: ga.radial,
            degrees: (ga.degrees, gb.degrees),
            stops,
        }))
    }

    fn sample(&self, p: f64, is_start: bool, is_end: bool) -> Ramp {
        let degrees = if is_start {
            self.degrees.0
        } else if is_end {
            self.degrees.1
        } else {
            lerp(self.degrees.0, self.degrees.1, p)
        };
        let stops = self
            .stops
            .iter()
            .map(|((o0, o1), ct)| Stop {
                offset: if is_start {
                    *o0
                } else if is_end {
                    *o1
                } else {
                    lerp(*o0, *o1, p).clamp(0.0, 1.0)
                },
                color: ct.sample(p, is_start, is_end),
            })
            .collect();
        Ramp {
            radial: self.radial,
            degrees,
            stops,
        }
    }
}

#[derive(Clone, Debug)]
struct LayerTrack {
    id: Id,
    x: (f64, f64),
    y: (f64, f64),
    scale: (f64, f64),
    opacity: (f64, f64),
    rotation_deg: (f64, f64),
    trim_start: (f64, f64),
    trim_end: (f64, f64),
    stroke: Option<(ColorTrack, (f64, f64))>,
    end_d: String,
    same_path: bool,
    els: (Vec<PathEl>, Vec<PathEl>),
    fill: ColorTrack,
    shader_params: Option<ShaderParamsTrack>,
    light_deg: Option<LightTrack>,
    shadow: Option<ShadowTrack>,
    gradient: Option<RampTrack>,
    mesh: Option<MeshTrack>,
}

#[derive(Clone, Copy, Debug)]
struct Timing {
    curve: Curve,
    easing: ClipEasing,
    enter_frames: u32,
    hold_frames: u32,
    fps: u32,
    omega: f64,
    zeta: f64,
}

impl Timing {
    fn from_pack(pack: &StylePack) -> Self {
        let m = &pack.motion;
        let enter_frames = finite_or(num(&m.enter_frames), 16.0)
            .clamp(2.0, 120.0)
            .round() as u32;
        let k = finite_or(num(&m.spring_stiffness), 260.0).clamp(1.0, 5000.0);
        let c = finite_or(num(&m.spring_damping), 24.0).clamp(0.01, 500.0);
        let omega = k.sqrt();
        Self {
            curve: m.curve,
            easing: ClipEasing::PackDefault,
            enter_frames,
            hold_frames: HOLD_FRAMES,
            fps: DEFAULT_FPS,
            omega,
            zeta: c / (2.0 * omega),
        }
    }

    fn with_options(mut self, opts: ClipOptions) -> Self {
        let fps = opts.fps.unwrap_or(DEFAULT_FPS).clamp(12, 120);
        self.fps = fps;
        self.easing = opts.easing;
        if let Some(ms) = opts.duration_ms {
            let f = ((ms as f64 / 1000.0) * fps as f64).round().clamp(1.0, 1800.0) as u32;
            self.enter_frames = f.max(1);
            // When explicit duration_ms is supplied, hold defaults to 0 unless explicitly set.
            self.hold_frames = opts
                .hold_ms
                .map(|h| ((h as f64 / 1000.0) * fps as f64).round().clamp(0.0, 1800.0) as u32)
                .unwrap_or(0);
        } else if let Some(h) = opts.hold_ms {
            self.hold_frames = ((h as f64 / 1000.0) * fps as f64).round().clamp(0.0, 1800.0) as u32;
        }
        self
    }

    fn total_frames(self) -> u32 {
        self.enter_frames + self.hold_frames
    }

    fn progress(self, index: u32) -> f64 {
        if self.enter_frames <= 1 {
            return 1.0;
        }
        if index == 0 {
            return 0.0;
        }
        if index >= self.enter_frames - 1 {
            return 1.0;
        }
        let u = index as f64 / (self.enter_frames - 1) as f64;
        match self.easing {
            ClipEasing::Linear => u.clamp(0.0, 1.0),
            ClipEasing::EaseOut => (1.0 - (1.0 - u).powi(3)).clamp(0.0, 1.0),
            ClipEasing::EaseIn => u.powi(3).clamp(0.0, 1.0),
            ClipEasing::EaseInOut => {
                if u < 0.5 {
                    (4.0 * u * u * u).clamp(0.0, 1.0)
                } else {
                    (1.0 - (-2.0 * u + 2.0).powi(3) / 2.0).clamp(0.0, 1.0)
                }
            }
            ClipEasing::CrispStep => ((u * 6.0).ceil() / 6.0).clamp(0.0, 1.0),
            ClipEasing::Spring => {
                damped_spring(index as f64 / self.fps as f64, self.omega, self.zeta).clamp(0.0, 2.0)
            }
            ClipEasing::PackDefault => match self.curve {
                Curve::CubicOut => (1.0 - (1.0 - u).powi(3)).clamp(0.0, 1.0),
                Curve::CrispStep => ((u * 6.0).ceil() / 6.0).clamp(0.0, 1.0),
                Curve::Spring => {
                    damped_spring(index as f64 / self.fps as f64, self.omega, self.zeta)
                        .clamp(0.0, 2.0)
                }
            },
        }
    }
}

pub fn entrance(pack: &StylePack, index: u32) -> f64 {
    Timing::from_pack(pack).progress(index)
}

#[derive(Clone, Debug)]
struct ClipSegment {
    base: Scene,
    start_frame: Id,
    frame_fill: ColorTrack,
    frame_shader_params: Option<ShaderParamsTrack>,
    frame_light_deg: Option<LightTrack>,
    frame_gradient: Option<RampTrack>,
    frame_mesh: Option<MeshTrack>,
    tracks: Vec<LayerTrack>,
    timing: Timing,
    is_hold: bool,
}

impl ClipSegment {
    fn build(
        scene: &Scene,
        start: Id,
        end: Id,
        pack: &StylePack,
        timing: Timing,
        allow_same_hold: bool,
    ) -> Result<Self, String> {
        let snode = scene.nodes.get(start).ok_or("Start frame not found")?;
        let enode = scene.nodes.get(end).ok_or("End frame not found")?;
        if !snode.is_frame() {
            return Err(format!("Start layer '{}' is not a frame", snode.label()));
        }
        if !enode.is_frame() {
            return Err(format!("End layer '{}' is not a frame", enode.label()));
        }
        if start == end {
            if !allow_same_hold {
                return Err("Start and end frames must be distinct".into());
            }
            let frame_fill =
                ColorTrack::new(snode.label(), &snode.fill, &snode.fill, &pack.palette)?;
            return Ok(Self {
                base: scene.subset(&[start]),
                start_frame: start,
                frame_fill,
                frame_shader_params: None,
                frame_light_deg: None,
                frame_gradient: None,
                frame_mesh: None,
                tracks: Vec::new(),
                timing,
                is_hold: true,
            });
        }

        let (sb, eb) = (snode.bounds(), enode.bounds());
        if (sb.width() - eb.width()).abs() > SIZE_EPS
            || (sb.height() - eb.height()).abs() > SIZE_EPS
        {
            return Err(format!(
                "Incompatible frame sizes: '{}' is {:.1}x{:.1} while '{}' is {:.1}x{:.1}",
                snode.label(),
                sb.width(),
                sb.height(),
                enode.label(),
                eb.width(),
                eb.height()
            ));
        }
        check_style_compat(snode.label(), snode, enode)?;
        let frame_fill = ColorTrack::new(snode.label(), &snode.fill, &enode.fill, &pack.palette)?;
        let frame_shader_params = ShaderParamsTrack::build(
            snode.label(),
            &snode.shader_params,
            &enode.shader_params,
            &pack.palette,
        )?;
        let frame_light_deg = LightTrack::build(snode.light_deg, enode.light_deg);
        let frame_gradient = RampTrack::build(
            snode.label(),
            snode.gradient.as_ref(),
            enode.gradient.as_ref(),
            &pack.palette,
        )?;
        let frame_mesh = MeshTrack::build(snode.mesh.as_ref(), enode.mesh.as_ref(), &pack.palette);

        let s_kids = collect_layers(scene, start, "start")?;
        let e_kids = collect_layers(scene, end, "end")?;
        let e_map: HashMap<&str, Id> = e_kids.iter().map(|l| (l.key.as_str(), l.id)).collect();
        let s_keys: HashSet<&str> = s_kids.iter().map(|l| l.key.as_str()).collect();

        let missing: Vec<&str> = s_kids
            .iter()
            .filter_map(|l| (!e_map.contains_key(l.key.as_str())).then_some(l.path.as_str()))
            .collect();
        let extra: Vec<&str> = e_kids
            .iter()
            .filter_map(|l| (!s_keys.contains(l.key.as_str())).then_some(l.path.as_str()))
            .collect();
        if !missing.is_empty() || !extra.is_empty() {
            let mut parts = Vec::new();
            if !missing.is_empty() {
                parts.push(format!("missing in end: [{}]", missing.join(", ")));
            }
            if !extra.is_empty() {
                parts.push(format!("extra in end: [{}]", extra.join(", ")));
            }
            return Err(format!(
                "Incompatible layer names between '{}' and '{}' ({})",
                snode.label(),
                enode.label(),
                parts.join("; ")
            ));
        }

        let (dx, dy) = (eb.x0 - sb.x0, eb.y0 - sb.y0);
        let mut tracks = Vec::with_capacity(s_kids.len());
        for layer in &s_kids {
            let (label, sid) = (layer.path.as_str(), layer.id);
            let (sn, en) = (&scene.nodes[sid], &scene.nodes[e_map[layer.key.as_str()]]);
            check_style_compat(label, sn, en)?;
            let els = check_path_compat(label, &sn.d, &en.d)?;
            let fill = ColorTrack::new(label, &sn.fill, &en.fill, &pack.palette)?;
            let stroke = match (&sn.stroke, &en.stroke) {
                (Some(ss), Some(es)) => Some((
                    ColorTrack::new(label, &ss.color, &es.color, &pack.palette)?,
                    (ss.width, es.width),
                )),
                _ => None,
            };
            let shader_params = ShaderParamsTrack::build(
                label,
                &sn.shader_params,
                &en.shader_params,
                &pack.palette,
            )?;
            let light_deg = LightTrack::build(sn.light_deg, en.light_deg);
            let shadow = ShadowTrack::build(
                label,
                sn.shadow.as_ref(),
                en.shadow.as_ref(),
                &pack.palette,
            )?;
            let gradient = RampTrack::build(
                label,
                sn.gradient.as_ref(),
                en.gradient.as_ref(),
                &pack.palette,
            )?;
            let mesh = MeshTrack::build(sn.mesh.as_ref(), en.mesh.as_ref(), &pack.palette);
            tracks.push(LayerTrack {
                id: sid,
                x: (sn.x, en.x - dx),
                y: (sn.y, en.y - dy),
                scale: (sn.scale, en.scale),
                opacity: (sn.opacity, en.opacity),
                rotation_deg: (sn.rotation_deg, en.rotation_deg),
                trim_start: (sn.trim_start, en.trim_start),
                trim_end: (sn.trim_end, en.trim_end),
                stroke,
                end_d: en.d.clone(),
                same_path: sn.d == en.d,
                els,
                fill,
                shader_params,
                light_deg,
                shadow,
                gradient,
                mesh,
            });
        }

        Ok(Self {
            base: scene.subset(&[start]),
            start_frame: start,
            frame_fill,
            frame_shader_params,
            frame_light_deg,
            frame_gradient,
            frame_mesh,
            tracks,
            timing,
            is_hold: false,
        })
    }

    fn sample_local(&self, local_index: u32) -> Scene {
        if self.is_hold {
            return self.base.clone();
        }
        let is_start = local_index == 0;
        let is_end = local_index >= self.timing.enter_frames.saturating_sub(1);
        let p = self.timing.progress(local_index);

        let mut out = self.base.clone();
        {
            let fnode = &mut out.nodes[self.start_frame];
            fnode.fill = self.frame_fill.sample(p, is_start, is_end);
            if let Some(ref spt) = self.frame_shader_params {
                fnode.shader_params = spt.sample(p, is_start, is_end);
                fnode.sync_shader_to_fills();
            }
            if let Some(ref lt) = self.frame_light_deg {
                fnode.light_deg = lt.sample(p, is_start, is_end);
            }
            if let Some(ref gt) = self.frame_gradient {
                fnode.gradient = Some(gt.sample(p, is_start, is_end));
            }
            if let Some(ref mt) = self.frame_mesh {
                fnode.mesh = mt.sample(p, is_start, is_end);
                fnode.sync_mesh_to_fills();
            }
        }
        for track in &self.tracks {
            let node = &mut out.nodes[track.id];
            node.fill = track.fill.sample(p, is_start, is_end);
            if let Some(ref spt) = track.shader_params {
                node.shader_params = spt.sample(p, is_start, is_end);
                node.sync_shader_to_fills();
            }
            if let Some(ref lt) = track.light_deg {
                node.light_deg = lt.sample(p, is_start, is_end);
            }
            if let Some(ref sht) = track.shadow {
                node.shadow = sht.sample(p, is_start, is_end);
            }
            if let Some(ref gt) = track.gradient {
                node.gradient = Some(gt.sample(p, is_start, is_end));
            }
            if let Some(ref mt) = track.mesh {
                node.mesh = mt.sample(p, is_start, is_end);
                node.sync_mesh_to_fills();
            }
            if let Some((ref ct, (sw0, sw1))) = track.stroke {
                let sc = ct.sample(p, is_start, is_end);
                let sw = if is_start {
                    sw0
                } else if is_end {
                    sw1
                } else {
                    lerp(sw0, sw1, p).max(0.0)
                };
                node.stroke = Some(crate::scene::StrokeSpec {
                    color: sc,
                    width: sw,
                });
            }
            if is_start {
                continue;
            }
            if is_end {
                (node.x, node.y, node.scale) = (track.x.1, track.y.1, track.scale.1);
                node.opacity = track.opacity.1.clamp(0.0, 1.0);
                node.rotation_deg = track.rotation_deg.1;
                node.trim_start = track.trim_start.1.clamp(0.0, 1.0);
                node.trim_end = track.trim_end.1.clamp(0.0, 1.0);
                node.d = track.end_d.clone();
            } else {
                node.x = lerp(track.x.0, track.x.1, p);
                node.y = lerp(track.y.0, track.y.1, p);
                node.scale = lerp(track.scale.0, track.scale.1, p).max(MIN_SCALE);
                node.opacity = lerp(track.opacity.0, track.opacity.1, p).clamp(0.0, 1.0);
                node.rotation_deg = lerp(track.rotation_deg.0, track.rotation_deg.1, p);
                node.trim_start = lerp(track.trim_start.0, track.trim_start.1, p).clamp(0.0, 1.0);
                node.trim_end = lerp(track.trim_end.0, track.trim_end.1, p).clamp(0.0, 1.0);
                if !track.same_path {
                    node.d = interpolate_path(&track.els.0, &track.els.1, p).to_svg();
                }
            }
        }
        out
    }
}

/// Pure, immutable motion clip interpolating between two or more compatible Atomic frames.
#[derive(Clone, Debug)]
pub struct Clip {
    segments: Vec<ClipSegment>,
    fps: u32,
}

impl Clip {
    pub fn new(scene: &Scene, start: Id, end: Id, pack: &StylePack) -> Result<Clip, String> {
        Self::new_with_options(scene, start, end, pack, ClipOptions::default())
    }

    pub fn new_with_options(
        scene: &Scene,
        start: Id,
        end: Id,
        pack: &StylePack,
        mut opts: ClipOptions,
    ) -> Result<Clip, String> {
        scene.validate()?;
        // If caller didn't explicitly pass duration_ms, honor matching MotionTransition.duration_ms on start frame!
        if opts.duration_ms.is_none()
            && let (Some(snode), Some(enode)) = (scene.nodes.get(start), scene.nodes.get(end))
            && let Some(euid) = enode.uid.as_deref()
            && let Some(mt) = snode
                .motion
                .iter()
                .find(|m| m.target_frame_uid.as_deref() == Some(euid) && m.duration_ms > 0)
        {
            opts.duration_ms = Some(mt.duration_ms as u64);
        }
        let timing = Timing::from_pack(pack).with_options(opts);
        let seg = ClipSegment::build(scene, start, end, pack, timing, false)?;
        Ok(Clip {
            fps: timing.fps,
            segments: vec![seg],
        })
    }

    pub fn from_sequence(
        scene: &Scene,
        steps: &[SequenceStep],
        fps: u32,
        pack: &StylePack,
    ) -> Result<Clip, String> {
        scene.validate()?;
        if steps.is_empty() {
            return Err("Animation sequence must contain at least one step".into());
        }
        let fps = fps.clamp(12, 120);
        let mut segments = Vec::with_capacity(steps.len());
        for step in steps {
            let timing = Timing::from_pack(pack).with_options(ClipOptions {
                duration_ms: Some(step.duration_ms.max(16)),
                hold_ms: Some(0),
                fps: Some(fps),
                easing: step.easing,
            });
            segments.push(ClipSegment::build(
                scene,
                step.from,
                step.to,
                pack,
                timing,
                true,
            )?);
        }
        Ok(Clip { segments, fps })
    }

    pub fn fps(&self) -> u32 {
        self.fps
    }

    pub fn duration_ms(&self) -> u64 {
        ((self.frames() as f64 / self.fps.max(1) as f64) * 1000.0).round() as u64
    }

    pub fn frames(&self) -> u32 {
        self.segments.iter().map(|s| s.timing.total_frames()).sum()
    }

    /// First and last frame index of every segment: the keyframes an exporter checks so a
    /// shader, glow or blur that exists only at a later keyframe still picks the GPU path.
    pub fn key_indices(&self) -> Vec<u32> {
        let mut out = Vec::with_capacity(self.segments.len() * 2);
        let mut start = 0u32;
        for seg in &self.segments {
            let n = seg.timing.total_frames();
            out.push(start);
            out.push(start + n.saturating_sub(1));
            start += n;
        }
        out
    }

    #[cfg(test)]
    pub fn progress(&self, index: u32) -> f64 {
        let mut rem = index;
        for seg in &self.segments {
            let n = seg.timing.total_frames();
            if rem < n {
                return seg.timing.progress(rem);
            }
            rem -= n;
        }
        1.0
    }

    pub fn sample(&self, index: u32) -> Result<Scene, String> {
        let total = self.frames();
        if index >= total {
            return Err(format!(
                "Frame index {index} out of range (clip has {total} frames)"
            ));
        }
        let mut rem = index;
        for seg in &self.segments {
            let n = seg.timing.total_frames();
            if rem < n {
                return Ok(seg.sample_local(rem));
            }
            rem -= n;
        }
        Err("Frame index out of range".into())
    }
}

/// `to_state` marking the S0 → S1 transition made by [`sweep_reflection`].
pub const SWEEP_STATE: &str = "reflection-sweep";
/// Default duration of one reflection sweep loop.
pub const SWEEP_MS: u32 = 2400;

/// One-click reflection loop for a shaded layer. Its frame is keyframe S0; a duplicate frame is
/// keyframe S1 where the layer's shader `phase` is one full loop further, linked by an S0 → S1
/// transition. Exporting the S0 → S1 transition plays a seamless glossy sweep. Running it again
/// updates the existing S1 instead of duplicating. Returns the S1 frame.
pub fn sweep_reflection(scene: &mut Scene, layer: Id) -> Result<Id, String> {
    use crate::components::{MotionTransition, MotionTrigger};
    let node = scene.nodes.get(layer).ok_or("Layer not found")?;
    if !node.shaded() {
        return Err("Add a shader to this layer before sweeping its reflection".into());
    }
    let (s0, frame_layer) = match node.parent {
        Some(p) => (p, false),
        None if node.is_frame() => (layer, true),
        None => return Err("Put the layer inside a frame to sweep its reflection".into()),
    };
    let label = node.label().to_owned();
    let start = node.shader_params.clone();
    let finish = node.finish;
    let existing = scene.nodes[s0]
        .motion
        .iter()
        .find(|m| m.to_state == SWEEP_STATE)
        .and_then(|m| m.target_frame_uid.as_deref())
        .and_then(|u| scene.find_by_uid(u))
        .filter(|&f| f != s0 && scene.nodes[f].is_frame());
    let s1 = match existing {
        Some(f) => f,
        None => {
            let f = *scene
                .duplicate(&[s0])
                .first()
                .ok_or("Could not duplicate the frame for S1")?;
            let title = scene.nodes[s0].label().to_owned();
            scene.nodes[f].frame_title = Some(format!("{title} · S1"));
            f
        }
    };
    let target = if frame_layer {
        s1
    } else {
        scene
            .order
            .iter()
            .copied()
            .find(|&i| scene.nodes[i].parent == Some(s1) && scene.nodes[i].label() == label)
            .ok_or_else(|| format!("S1 has no layer named '{label}'"))?
    };
    let mut end = start.clone();
    end.phase = (start.phase + 1.0).clamp(-1000.0, 1000.0);
    {
        let t = &mut scene.nodes[target];
        t.finish = finish;
        t.shader_params = end;
        t.sync_shader_to_fills();
    }
    let s1_uid = scene.nodes[s1].ensure_uid().to_owned();
    let s0n = &mut scene.nodes[s0];
    let duration_ms = s0n
        .motion
        .iter()
        .find(|m| m.to_state == SWEEP_STATE)
        .map_or(SWEEP_MS, |m| m.duration_ms.max(16));
    s0n.motion.retain(|m| m.to_state != SWEEP_STATE);
    s0n.motion.push(MotionTransition {
        id: crate::scene::new_node_uid(),
        trigger: MotionTrigger::State,
        from_state: "S0".into(),
        to_state: SWEEP_STATE.into(),
        target_frame_uid: Some(s1_uid),
        spring_token: "linear".into(),
        duration_ms,
        delay_ms: 0,
        stagger_ms: 0,
        visible: true,
        set_vars: Default::default(),
        toggle_var: None,
        when: None,
        set_instance_state: None,
    });
    Ok(s1)
}

/// A layer of an animated frame, at any depth.
struct ClipLayer {
    id: Id,
    /// What it is matched by in the other frame.
    key: String,
    /// What it is called in messages, such as `Card / Dot`.
    path: String,
}

/// Every layer inside `frame`, each parent before what it holds. Positions are on the page, so a
/// layer in a nested frame needs a track of its own; it doesn't move along with its parent.
fn collect_layers(scene: &Scene, frame: Id, side: &str) -> Result<Vec<ClipLayer>, String> {
    let mut kids: HashMap<Id, Vec<Id>> = HashMap::new();
    for &id in &scene.order {
        if let Some(p) = scene.nodes[id].parent {
            kids.entry(p).or_default().push(id);
        }
    }
    let flabel = scene.nodes[frame].label();
    let mut out: Vec<ClipLayer> = Vec::new();
    let mut open = vec![(frame, String::new(), String::new())];
    while let Some((parent, key, path)) = open.pop() {
        let mut seen: HashMap<&str, usize> = HashMap::new();
        for &id in kids.get(&parent).into_iter().flatten() {
            let label = scene.nodes[id].label();
            let n = seen.entry(label).or_default();
            *n += 1;
            if parent == frame {
                if label.trim().is_empty() {
                    return Err(format!("Unnamed layer in {side} frame '{flabel}'"));
                }
                if *n > 1 {
                    return Err(format!(
                        "Duplicate layer name '{label}' in {side} frame '{flabel}'"
                    ));
                }
            }
            // Repeated names are common inside a card, so the ones there are matched in order.
            let key = format!("{key}\u{1f}{label}\u{1e}{n}");
            let path = if path.is_empty() { label.to_owned() } else { format!("{path} / {label}") };
            open.push((id, key.clone(), path.clone()));
            out.push(ClipLayer { id, key, path });
        }
    }
    Ok(out)
}

fn check_style_compat(label: &str, a: &Node, b: &Node) -> Result<(), String> {
    if a.text != b.text {
        return Err("Use matching text and type roles in both frames".into());
    }
    match (&a.gradient, &b.gradient) {
        (None, None) => {}
        (Some(ga), Some(gb)) if ga.radial == gb.radial && ga.stops.len() == gb.stops.len() => {}
        _ => return Err("Use matching gradients in both frames".into()),
    }
    if a.material != b.material {
        return Err("Match custom materials before animating".into());
    }
    if a.finish != b.finish {
        return Err(format!(
            "Layer '{label}' has incompatible finishes ({} vs {})",
            a.finish.name(),
            b.finish.name()
        ));
    }
    if a.shimmer != b.shimmer {
        return Err(format!(
            "Layer '{label}' has incompatible shimmer settings ({} vs {})",
            a.shimmer, b.shimmer
        ));
    }
    if a.blend != b.blend {
        return Err(format!(
            "Layer '{label}' has incompatible blend modes ('{}' vs '{}')",
            a.blend, b.blend
        ));
    }
    Ok(())
}

fn check_path_compat(
    label: &str,
    a_svg: &str,
    b_svg: &str,
) -> Result<(Vec<PathEl>, Vec<PathEl>), String> {
    let a =
        BezPath::from_svg(a_svg).map_err(|e| format!("Invalid start path on '{label}': {e}"))?;
    let b = BezPath::from_svg(b_svg).map_err(|e| format!("Invalid end path on '{label}': {e}"))?;
    let (ae, be) = (a.elements(), b.elements());
    if ae.len() != be.len() {
        return Err(format!(
            "Layer '{label}' has incompatible path topology ({} commands vs {} commands)",
            ae.len(),
            be.len()
        ));
    }
    for (i, (&ea, &eb)) in ae.iter().zip(be.iter()).enumerate() {
        if path_el_kind(ea) != path_el_kind(eb) {
            return Err(format!(
                "Layer '{label}' has incompatible path command at element {i} ({} vs {})",
                path_el_kind(ea),
                path_el_kind(eb)
            ));
        }
    }
    Ok((ae.to_vec(), be.to_vec()))
}

fn path_el_kind(el: PathEl) -> &'static str {
    match el {
        PathEl::MoveTo(_) => "MoveTo",
        PathEl::LineTo(_) => "LineTo",
        PathEl::QuadTo(_, _) => "QuadTo",
        PathEl::CurveTo(_, _, _) => "CurveTo",
        PathEl::ClosePath => "ClosePath",
    }
}

fn interpolate_path(a: &[PathEl], b: &[PathEl], t: f64) -> BezPath {
    BezPath::from_vec(
        a.iter()
            .zip(b.iter())
            .map(|(&ea, &eb)| match (ea, eb) {
                (PathEl::MoveTo(p0), PathEl::MoveTo(p1)) => PathEl::MoveTo(lerp_pt(p0, p1, t)),
                (PathEl::LineTo(p0), PathEl::LineTo(p1)) => PathEl::LineTo(lerp_pt(p0, p1, t)),
                (PathEl::QuadTo(c0, p0), PathEl::QuadTo(c1, p1)) => {
                    PathEl::QuadTo(lerp_pt(c0, c1, t), lerp_pt(p0, p1, t))
                }
                (PathEl::CurveTo(a0, b0, p0), PathEl::CurveTo(a1, b1, p1)) => {
                    PathEl::CurveTo(lerp_pt(a0, a1, t), lerp_pt(b0, b1, t), lerp_pt(p0, p1, t))
                }
                _ => PathEl::ClosePath,
            })
            .collect(),
    )
}

fn resolve_fill_rgba(label: &str, fill: &str, palette: &Palette) -> Result<(u8, u8, u8, u8), String> {
    let raw = palette.get(fill).unwrap_or(fill).trim();
    if raw.eq_ignore_ascii_case("transparent") || raw.eq_ignore_ascii_case("none") {
        return Ok((0, 0, 0, 0));
    }
    if let Some([r, g, b]) = parse_hex(raw) {
        return Ok((r, g, b, 255));
    }
    let bytes = raw.as_bytes();
    if bytes.len() == 9 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        let p = |i: usize| u8::from_str_radix(&raw[i..i + 2], 16).ok();
        if let (Some(r), Some(g), Some(b), Some(a)) = (p(1), p(3), p(5), p(7)) {
            return Ok((r, g, b, a));
        }
    }
    Err(format!(
        "Layer '{label}' has unsupported fill '{fill}' (expected palette token, #RRGGBB, #RRGGBBAA, or 'transparent')"
    ))
}

fn damped_spring(t: f64, omega: f64, zeta: f64) -> f64 {
    if t <= 0.0 {
        return 0.0;
    }
    let y = if zeta < 1.0 - DAMPING_EPS {
        let wd = omega * (1.0 - zeta * zeta).sqrt();
        (-zeta * omega * t).exp() * ((wd * t).cos() + (zeta * omega / wd) * (wd * t).sin())
    } else if (zeta - 1.0).abs() <= DAMPING_EPS {
        (-omega * t).exp() * (1.0 + omega * t)
    } else {
        let s = (zeta * zeta - 1.0).sqrt();
        let (r1, r2) = (-omega * (zeta - s), -omega * (zeta + s));
        (r1 * (r2 * t).exp() - r2 * (r1 * t).exp()) / (r1 - r2)
    };
    1.0 - y
}

fn from_oklab(lab: [f64; 3]) -> [u8; 3] {
    let [ll, a, b] = lab;
    let l = (ll + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (ll - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (ll - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ]
    .map(|c| {
        (linear_to_srgb(c.clamp(0.0, 1.0)) * 255.0)
            .round()
            .clamp(0.0, 255.0) as u8
    })
}

fn lerp(a: f64, b: f64, t: f64) -> f64 {
    a + (b - a) * t
}
fn lerp_pt(a: Point, b: Point, t: f64) -> Point {
    Point::new(lerp(a.x, b.x, t), lerp(a.y, b.y, t))
}
fn finite_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::finish::Finish;
    use crate::pack::{editorial_warm, int};

    fn frame(scene: &mut Scene, title: &str, x: f64, y: f64) -> Id {
        let mut f = Node::new("Frame", x, y);
        f.frame_title = Some(title.into());
        scene.add(f)
    }

    fn child(scene: &mut Scene, parent: Id, name: &str, kind: &str, x: f64, y: f64) -> Id {
        let mut n = Node::new(kind, x, y);
        n.name = name.into();
        n.parent = Some(parent);
        scene.add(n)
    }

    #[test]
    fn endpoints_and_first_frame_coordinates() {
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "Start", 40.0, 20.0),
            frame(&mut scene, "End", 520.0, 140.0),
        );
        scene.add(Node::new("Circle", 900.0, 900.0));
        let (c1, h1) = (
            child(&mut scene, f1, "Mark", "Rect", 80.0, 60.0),
            child(&mut scene, f1, "Dot", "Rect", 50.0, 50.0),
        );
        scene.nodes[c1].fill = "accent".into();
        scene.nodes[c1].d = "M0 0L100 0L100 100L0 100Z".into();
        scene.nodes[h1].fill = "ink".into();
        let (c2, h2) = (
            child(&mut scene, f2, "Mark", "Rect", 640.0, 220.0),
            child(&mut scene, f2, "Dot", "Rect", 530.0, 170.0),
        );
        scene.nodes[c2].fill = "danger".into();
        scene.nodes[c2].scale = 1.5;
        scene.nodes[c2].d = "M10 10L110 0L90 120L0 90Z".into();
        scene.nodes[h2].fill = "#336699".into();

        let mut pack = editorial_warm();
        pack.motion.curve = Curve::CubicOut;
        pack.motion.enter_frames = int(10);
        let clip = Clip::new(&scene, f1, f2, &pack).unwrap();
        assert_eq!(clip.frames(), 25);
        assert_eq!(
            (clip.progress(0), clip.progress(9), clip.progress(24)),
            (0.0, 1.0, 1.0)
        );

        let s0 = clip.sample(0).unwrap();
        s0.validate().unwrap();
        assert_eq!(s0.order, vec![f1, c1, h1]);
        assert_eq!(s0.export_bounds(), scene.nodes[f1].bounds());
        assert_eq!(
            (s0.nodes[c1].fill.as_str(), s0.nodes[h1].fill.as_str()),
            ("accent", "ink")
        );
        assert_eq!(s0.nodes[c1].d, "M0 0L100 0L100 100L0 100Z");

        let smid = clip.sample(4).unwrap();
        smid.validate().unwrap();
        assert!(
            parse_hex(&smid.nodes[c1].fill).is_some() && parse_hex(&smid.nodes[h1].fill).is_some()
        );
        assert!(smid.nodes[c1].x > 80.0 && smid.nodes[c1].x < 160.0);

        for idx in [9, 24] {
            let send = clip.sample(idx).unwrap();
            send.validate().unwrap();
            assert_eq!(send.order, vec![f1, c1, h1]);
            assert_eq!(send.export_bounds(), scene.nodes[f1].bounds());
            assert_eq!(
                (send.nodes[c1].fill.as_str(), send.nodes[h1].fill.as_str()),
                ("danger", "#336699")
            );
            assert_eq!(send.nodes[c1].d, "M10 10L110 0L90 120L0 90Z");
            assert!(
                (send.nodes[c1].x - 160.0).abs() < 1e-9 && (send.nodes[c1].y - 100.0).abs() < 1e-9
            );
            assert!((send.nodes[c1].scale - 1.5).abs() < 1e-9);
        }
        assert!(clip.sample(25).is_err());
    }

    #[test]
    fn layers_inside_a_moving_frame_end_where_they_were_drawn() {
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "Start", 0.0, 0.0),
            frame(&mut scene, "End", 500.0, 0.0),
        );
        // A card with two dots of the same name, and a badge two frames deep.
        let mut card = |f: Id, dx: f64, dy: f64| {
            let c = child(&mut scene, f, "Card", "Frame", 20.0 + dx, 20.0 + dy);
            scene.nodes[c].frame_title = Some("Card".into());
            let d1 = child(&mut scene, c, "Dot", "Rect", 30.0 + dx, 30.0 + dy);
            let d2 = child(&mut scene, c, "Dot", "Rect", 60.0 + dx, 30.0 + dy);
            let row = child(&mut scene, c, "Row", "Frame", 30.0 + dx, 60.0 + dy);
            scene.nodes[row].frame_title = Some("Row".into());
            let badge = child(&mut scene, row, "Badge", "Rect", 35.0 + dx, 65.0 + dy);
            [c, d1, d2, row, badge]
        };
        let from = card(f1, 0.0, 0.0);
        let to = card(f2, 600.0, 40.0);
        scene.nodes[to[4]].fill = "danger".into();
        scene.nodes[to[1]].opacity = 0.5;
        let mut pack = editorial_warm();
        pack.motion.enter_frames = int(11);
        let clip = Clip::new_with_options(
            &scene,
            f1,
            f2,
            &pack,
            ClipOptions {
                duration_ms: Some(1000),
                fps: Some(11),
                easing: ClipEasing::Linear,
                ..Default::default()
            },
        )
        .unwrap();
        let (mid, last) = (clip.sample(5).unwrap(), clip.sample(clip.frames() - 1).unwrap());
        let p = clip.progress(5);
        assert!(p > 0.2 && p < 0.8, "{p}");
        for (a, b) in from.iter().zip(to.iter()) {
            let (s, e, l, m) = (&scene.nodes[*a], &scene.nodes[*b], &last.nodes[*a], &mid.nodes[*a]);
            assert_eq!((l.x, l.y), (e.x - 500.0, e.y), "{} ends in place", s.label());
            assert_eq!((l.fill.as_str(), l.opacity), (e.fill.as_str(), e.opacity), "{}", s.label());
            assert!((m.x - (s.x + 100.0 * p)).abs() < 1e-9, "{} is on its way", s.label());
            assert!((m.y - (s.y + 40.0 * p)).abs() < 1e-9, "{} is on its way", s.label());
        }
        // A nested layer the end frame doesn't have is named, as one straight in the frame is.
        scene.nodes[to[4]].name = "Seal".into();
        let err = Clip::new(&scene, f1, f2, &pack).unwrap_err();
        assert!(err.contains("Card / Row / Badge") && err.contains("Card / Row / Seal"), "{err}");
    }

    #[test]
    fn what_a_component_holds_moves_with_it() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "Start", 0.0, 0.0),
            frame(&mut scene, "End", 500.0, 0.0),
        );
        let badge = child(&mut scene, f1, "Badge", "Frame", 20.0, 20.0);
        scene.nodes[badge].frame_title = Some("Badge".into());
        child(&mut scene, badge, "Dot", "Rect", 30.0, 30.0);
        let row = child(&mut scene, badge, "Row", "Frame", 40.0, 60.0);
        scene.nodes[row].frame_title = Some("Row".into());
        child(&mut scene, row, "Mark", "Rect", 45.0, 65.0);
        let (cid, from) = crate::components::create_from_frame(&mut scene, badge, None, &pack).unwrap();
        let to = crate::components::insert_instance(
            &mut scene, &cid, 640.0, 90.0, Some(f2), Default::default(), &pack,
        )
        .unwrap();
        let clip = Clip::new(&scene, f1, f2, &pack).unwrap();
        let last = clip.sample(clip.frames() - 1).unwrap();
        let (a, b) = (scene.scope(&[from]), scene.scope(&[to]));
        assert_eq!((a.len(), b.len()), (4, 4));
        for &i in &a {
            let e = b
                .iter()
                .map(|&j| &scene.nodes[j])
                .find(|e| e.part_id == scene.nodes[i].part_id)
                .unwrap();
            let l = &last.nodes[i];
            assert_eq!((l.x, l.y), (e.x - 500.0, e.y), "{} ends in place", l.label());
        }
    }

    #[test]
    fn constraints_reject_mismatches() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "A", 0.0, 0.0),
            frame(&mut scene, "B", 500.0, 0.0),
        );
        let (a, b) = (
            child(&mut scene, f1, "Shape", "Rect", 10.0, 10.0),
            child(&mut scene, f2, "Shape", "Rect", 510.0, 10.0),
        );
        assert!(Clip::new(&scene, f1, f1, &pack).is_err());
        assert!(Clip::new(&scene, a, f2, &pack).is_err());

        for (s, needle) in [
            (
                {
                    let mut s = scene.clone();
                    s.nodes[f2].scale = 1.25;
                    s
                },
                "frame sizes",
            ),
            (
                {
                    let mut s = scene.clone();
                    s.nodes[b].d = Node::new("Circle", 0.0, 0.0).d;
                    s
                },
                "path",
            ),
            (
                {
                    let mut s = scene.clone();
                    s.nodes[b].finish = Finish::Alloy;
                    s
                },
                "finishes",
            ),
            (
                {
                    let mut s = scene.clone();
                    s.nodes[b].shimmer = true;
                    s
                },
                "shimmer",
            ),
            (
                {
                    let mut s = scene.clone();
                    s.nodes[b].blend = "multiply".into();
                    s
                },
                "blend",
            ),
            (
                {
                    let mut s = scene.clone();
                    s.nodes[a].fill = "unknown-token".into();
                    s
                },
                "fill",
            ),
        ] {
            let err = Clip::new(&s, f1, f2, &pack).unwrap_err();
            assert!(err.contains(needle), "expected '{needle}' in '{err}'");
        }
    }

    #[test]
    fn ordering_matches_by_unique_label_and_preserves_start_order() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "F1", 0.0, 0.0),
            frame(&mut scene, "F2", 500.0, 0.0),
        );
        let (a1, b1) = (
            child(&mut scene, f1, "Alpha", "Rect", 10.0, 10.0),
            child(&mut scene, f1, "Beta", "Rect", 20.0, 20.0),
        );
        child(&mut scene, f2, "Beta", "Rect", 600.0, 80.0);
        child(&mut scene, f2, "Alpha", "Rect", 530.0, 40.0);

        let clip = Clip::new(&scene, f1, f2, &pack).unwrap();
        let end = clip.sample(clip.frames() - 1).unwrap();
        assert_eq!(end.order, vec![f1, a1, b1]);
        assert!((end.nodes[a1].x - 30.0).abs() < 1e-9 && (end.nodes[b1].x - 100.0).abs() < 1e-9);
    }

    #[test]
    fn partial_naming_and_duplicate_labels_rejected() {
        let pack = editorial_warm();
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "F1", 0.0, 0.0),
            frame(&mut scene, "F2", 500.0, 0.0),
        );
        child(&mut scene, f1, "OnlyStart", "Rect", 10.0, 10.0);
        child(&mut scene, f2, "OnlyEnd", "Rect", 510.0, 10.0);
        let err = Clip::new(&scene, f1, f2, &pack).unwrap_err();
        assert!(err.contains("OnlyStart") && err.contains("OnlyEnd"));

        let mut dup = Scene::default();
        let (d1, d2) = (
            frame(&mut dup, "D1", 0.0, 0.0),
            frame(&mut dup, "D2", 500.0, 0.0),
        );
        child(&mut dup, d1, "Same", "Rect", 10.0, 10.0);
        child(&mut dup, d1, "Same", "Rect", 20.0, 20.0);
        child(&mut dup, d2, "Same", "Rect", 510.0, 10.0);
        assert!(
            Clip::new(&dup, d1, d2, &pack)
                .unwrap_err()
                .contains("Duplicate")
        );
    }

    #[test]
    fn motion_curves_and_clamped_values() {
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "S", 0.0, 0.0),
            frame(&mut scene, "E", 500.0, 0.0),
        );
        child(&mut scene, f1, "Box", "Rect", 0.0, 0.0);
        child(&mut scene, f2, "Box", "Rect", 600.0, 0.0);

        let mut under = editorial_warm();
        under.motion.curve = Curve::Spring;
        under.motion.enter_frames = int(30);
        under.motion.spring_stiffness = int(400);
        under.motion.spring_damping = int(10);
        assert!((1..29).any(|i| Clip::new(&scene, f1, f2, &under).unwrap().progress(i) > 1.0));

        let mut crit = under.clone();
        crit.motion.spring_stiffness = int(100);
        crit.motion.spring_damping = int(20);
        let c_crit = Clip::new(&scene, f1, f2, &crit).unwrap();
        let mut over = crit.clone();
        over.motion.spring_damping = int(40);
        let c_over = Clip::new(&scene, f1, f2, &over).unwrap();
        for i in 1..29 {
            assert!(c_crit.progress(i) >= c_crit.progress(i - 1) && c_crit.progress(i) <= 1.0);
            assert!(c_over.progress(i) >= c_over.progress(i - 1) && c_over.progress(i) <= 1.0);
            assert!(c_over.progress(i) < c_crit.progress(i));
        }

        let mut step = editorial_warm();
        step.motion.curve = Curve::CrispStep;
        step.motion.enter_frames = int(12);
        assert!((Clip::new(&scene, f1, f2, &step).unwrap().progress(1) - 1.0 / 6.0).abs() < 1e-9);

        let mut clamped = editorial_warm();
        clamped.motion.curve = Curve::Spring;
        clamped.motion.enter_frames = int(0);
        clamped.motion.spring_stiffness = int(-50);
        clamped.motion.spring_damping = int(0);
        let c_clamped = Clip::new(&scene, f1, f2, &clamped).unwrap();
        assert_eq!(c_clamped.frames(), 2 + HOLD_FRAMES);
        c_clamped.sample(1).unwrap().validate().unwrap();
    }

    #[test]
    fn shader_params_and_light_deg_interpolate_smoothly() {
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "S0", 0.0, 0.0),
            frame(&mut scene, "S1", 500.0, 0.0),
        );
        scene.nodes[f1].set_finish(Finish::GrainGradient);
        scene.nodes[f1].shader_params.grain = 0.1;
        scene.nodes[f1].light_deg = Some(0.0);
        scene.nodes[f2].set_finish(Finish::GrainGradient);
        scene.nodes[f2].shader_params.grain = 0.7;
        scene.nodes[f2].light_deg = Some(180.0);

        let c1 = child(&mut scene, f1, "Mark", "Circle", 40.0, 40.0);
        let c2 = child(&mut scene, f2, "Mark", "Circle", 540.0, 40.0);
        for id in [c1, c2] {
            scene.nodes[id].set_finish(Finish::ChromaticGlass);
            scene.nodes[id].fills = scene.nodes[id].effective_fills();
        }
        scene.nodes[c1].light_deg = Some(0.0);
        scene.nodes[c1].shader_params = ShaderParams {
            scale: 1.0,
            contrast: 1.0,
            intensity: 0.4,
            angle_deg: 0.0,
            grain: 0.2,
            speed: 0.5,
            tint: Some("#A8F06B".into()),
            mask: ShaderMask::Full,
            mask_threshold: 0.3,
            mask_softness: 0.1,
            blend: ShaderBlend::Multiply,
            phase: 0.0,
        };
        scene.nodes[c1].sync_shader_to_fills();

        scene.nodes[c2].light_deg = Some(360.0);
        scene.nodes[c2].shader_params = ShaderParams {
            scale: 2.0,
            contrast: 1.8,
            intensity: 1.0,
            angle_deg: 360.0,
            grain: 0.8,
            speed: 1.5,
            tint: Some("#837AFF".into()),
            mask: ShaderMask::Full,
            mask_threshold: 0.7,
            mask_softness: 0.3,
            blend: ShaderBlend::Multiply,
            phase: 1.0,
        };
        scene.nodes[c2].sync_shader_to_fills();

        let pack = editorial_warm();
        let clip = Clip::new_with_options(
            &scene,
            f1,
            f2,
            &pack,
            ClipOptions {
                duration_ms: Some(1000),
                hold_ms: Some(0),
                fps: Some(30),
                easing: ClipEasing::Linear,
            },
        )
        .unwrap();
        assert_eq!(clip.frames(), 30);

        let s0 = clip.sample(0).unwrap();
        let smid = clip.sample(14).unwrap();
        let send = clip.sample(29).unwrap();

        // Start & end preserve exact endpoints
        assert_eq!(s0.nodes[c1].light_deg, Some(0.0));
        assert_eq!(send.nodes[c1].light_deg, Some(360.0));
        assert!((s0.nodes[c1].shader_params.angle_deg - 0.0).abs() < 1e-4);
        assert!((send.nodes[c1].shader_params.angle_deg - 360.0).abs() < 1e-4);
        assert_eq!(s0.nodes[c1].shader_params.tint.as_deref(), Some("#A8F06B"));
        assert_eq!(send.nodes[c1].shader_params.tint.as_deref(), Some("#837AFF"));

        // Midpoint smoothly interpolates lightDeg, angleDeg, intensity, contrast, scale, tint, and parent frame!
        let mid_light = smid.nodes[c1].light_deg.unwrap();
        assert!(mid_light > 150.0 && mid_light < 200.0, "mid_light={mid_light}");
        let mid_sp = &smid.nodes[c1].shader_params;
        assert!(mid_sp.angle_deg > 150.0 && mid_sp.angle_deg < 200.0);
        assert!(mid_sp.intensity > 0.65 && mid_sp.intensity < 0.75);
        assert!(mid_sp.contrast > 1.35 && mid_sp.contrast < 1.45);
        assert!(mid_sp.scale > 1.45 && mid_sp.scale < 1.55);
        assert!(mid_sp.grain > 0.45 && mid_sp.grain < 0.55);
        assert!(mid_sp.phase > 0.45 && mid_sp.phase < 0.55, "phase={}", mid_sp.phase);
        assert!((send.nodes[c1].shader_params.phase - 1.0).abs() < 1e-6);
        assert!(mid_sp.tint.as_deref() != Some("#A8F06B") && mid_sp.tint.as_deref() != Some("#837AFF"));

        // Stacked fills stayed in sync with interpolated shader_params!
        let has_synced_fill = smid.nodes[c1].fills.iter().any(|fl| {
            matches!(
                &fl.kind,
                crate::scene::FillKind::Shader { params, .. }
                if (params.angle_deg - mid_sp.angle_deg).abs() < 1e-4
            )
        });
        assert!(has_synced_fill, "stacked fills must mirror interpolated shader_params");

        // Parent frame shader_params & light_deg also interpolate
        assert!(smid.nodes[f1].shader_params.grain > 0.35 && smid.nodes[f1].shader_params.grain < 0.45);
        let f_light = smid.nodes[f1].light_deg.unwrap();
        assert!(f_light > 75.0 && f_light < 105.0, "frame mid light={f_light}");
    }

    #[test]
    fn gradient_and_shadow_interpolate_across_sequence() {
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "G0", 0.0, 0.0),
            frame(&mut scene, "G1", 500.0, 0.0),
        );
        let (c1, c2) = (
            child(&mut scene, f1, "Orb", "Circle", 40.0, 40.0),
            child(&mut scene, f2, "Orb", "Circle", 540.0, 40.0),
        );
        scene.nodes[c1].gradient = Some(Ramp {
            radial: false,
            degrees: 0.0,
            stops: vec![
                Stop { offset: 0.0, color: "#101218".into() },
                Stop { offset: 1.0, color: "#A8F06B".into() },
            ],
        });
        scene.nodes[c2].gradient = Some(Ramp {
            radial: false,
            degrees: 180.0,
            stops: vec![
                Stop { offset: 0.2, color: "#20242E".into() },
                Stop { offset: 0.9, color: "#837AFF".into() },
            ],
        });
        scene.nodes[c1].shadow = Some(ShadowSpec {
            x: 0.0,
            y: 4.0,
            blur: 8.0,
            spread: 0.0,
            color: "#A8F06B".into(),
            opacity: 0.2,
        });
        scene.nodes[c2].shadow = Some(ShadowSpec {
            x: 0.0,
            y: 12.0,
            blur: 24.0,
            spread: 2.0,
            color: "#837AFF".into(),
            opacity: 0.8,
        });

        let pack = editorial_warm();
        let clip = Clip::from_sequence(
            &scene,
            &[
                SequenceStep { from: f1, to: f2, duration_ms: 500, easing: ClipEasing::Linear },
                SequenceStep { from: f2, to: f1, duration_ms: 500, easing: ClipEasing::Linear },
            ],
            30,
            &pack,
        )
        .unwrap();
        assert_eq!(clip.frames(), 30);

        let mid = clip.sample(7).unwrap();
        let g = mid.nodes[c1].gradient.as_ref().unwrap();
        assert!(g.degrees > 70.0 && g.degrees < 110.0, "mid grad deg={}", g.degrees);
        assert!(g.stops[0].offset > 0.05 && g.stops[0].offset < 0.15);
        let sh = mid.nodes[c1].shadow.as_ref().unwrap();
        assert!(sh.blur > 14.0 && sh.blur < 18.0, "mid shadow blur={}", sh.blur);
        assert!(sh.opacity > 0.4 && sh.opacity < 0.6, "mid shadow opacity={}", sh.opacity);

        let end = clip.sample(29).unwrap();
        assert!((end.nodes[c2].gradient.as_ref().unwrap().degrees - 0.0).abs() < 1e-4);
    }
    #[test]
    fn sweep_reflection_keys_phase_loop_and_reuses_s1() {
        let mut scene = Scene::default();
        let s0 = frame(&mut scene, "Icon", 0.0, 0.0);
        let mark = child(&mut scene, s0, "Gloss", "Square", 40.0, 40.0);
        assert!(sweep_reflection(&mut scene, mark).is_err(), "flat layers have no reflection");
        scene.nodes[mark].set_finish(Finish::ChromaticGlass);
        scene.nodes[mark].shader_params.angle_deg = 30.0;
        scene.nodes[mark].shader_params.intensity = 0.8;
        scene.nodes[mark].shader_params.tint = Some("accent".into());
        scene.nodes[mark].fills = scene.nodes[mark].effective_fills();

        let s1 = sweep_reflection(&mut scene, mark).unwrap();
        scene.validate().unwrap();
        assert_ne!(s1, s0);
        assert!(scene.nodes[s1].label().ends_with("S1"));
        let gloss1 = scene
            .order
            .iter()
            .copied()
            .find(|&i| scene.nodes[i].parent == Some(s1) && scene.nodes[i].label() == "Gloss")
            .unwrap();
        assert!((scene.nodes[gloss1].shader_params.phase - 1.0).abs() < 1e-6);
        assert!((scene.nodes[gloss1].shader_params.angle_deg - 30.0).abs() < 1e-6);
        let sweeps: Vec<_> = scene.nodes[s0]
            .motion
            .iter()
            .filter(|m| m.to_state == SWEEP_STATE)
            .collect();
        assert_eq!(sweeps.len(), 1);
        assert_eq!(sweeps[0].duration_ms, SWEEP_MS);
        assert_eq!(sweeps[0].target_frame_uid.as_deref(), scene.nodes[s1].uid.as_deref());

        // Re-running updates S1 in place (no extra frame, still one transition).
        let frames_before = scene.nodes.values().filter(|n| n.is_frame()).count();
        scene.nodes[mark].shader_params.phase = 0.25;
        scene.nodes[mark].sync_shader_to_fills();
        assert_eq!(sweep_reflection(&mut scene, mark).unwrap(), s1);
        assert_eq!(scene.nodes.values().filter(|n| n.is_frame()).count(), frames_before);
        assert_eq!(scene.nodes[s0].motion.iter().filter(|m| m.to_state == SWEEP_STATE).count(), 1);
        assert!((scene.nodes[gloss1].shader_params.phase - 1.25).abs() < 1e-6);

        // The keyed pair plays: phase sweeps linearly, other uniforms hold, fills stay in sync.
        let pack = editorial_warm();
        let clip = Clip::new_with_options(
            &scene,
            s0,
            s1,
            &pack,
            ClipOptions {
                duration_ms: None,
                hold_ms: Some(0),
                fps: Some(30),
                easing: ClipEasing::Linear,
            },
        )
        .unwrap();
        assert_eq!(clip.frames(), 72, "2.4 s sweep at 30 fps");
        let mid = clip.sample(36).unwrap();
        let sp = &mid.nodes[mark].shader_params;
        assert!(sp.phase > 0.7 && sp.phase < 0.8, "phase={}", sp.phase);
        assert!((sp.angle_deg - 30.0).abs() < 1e-4);
        assert!((sp.intensity - 0.8).abs() < 1e-4);
        assert_eq!(sp.tint.as_deref(), Some("accent"));
        assert!(mid.nodes[mark].fills.iter().any(|f| matches!(
            &f.kind,
            crate::scene::FillKind::Shader { params, .. } if (params.phase - sp.phase).abs() < 1e-6
        )));
        // Phase drives the shader clock deterministically.
        let q0 = crate::finish::params(&clip.sample(0).unwrap().nodes[mark], &pack);
        let qm = crate::finish::params(&mid.nodes[mark], &pack);
        assert!((q0[1] - crate::finish::phase_clock(0.25)).abs() < 1e-5);
        assert!(qm[1] > q0[1]);
    }

    #[test]
    fn mesh_points_and_colors_interpolate_between_keyframes() {
        use crate::mesh::MeshGradient;
        let mut scene = Scene::default();
        let (f1, f2) = (
            frame(&mut scene, "Start", 0.0, 0.0),
            frame(&mut scene, "End", 600.0, 0.0),
        );
        let (a, b) = (
            child(&mut scene, f1, "Blob", "Square", 40.0, 40.0),
            child(&mut scene, f2, "Blob", "Square", 640.0, 40.0),
        );
        let start = MeshGradient::grid(2, 2, &["#000000", "#000000", "#000000", "#000000"]).unwrap();
        let mut end = MeshGradient::grid(2, 2, &["#ffffff", "#ffffff", "#ffffff", "#ffffff"]).unwrap();
        end.points[0].x = 0.4;
        end.points[0].y = 0.2;
        scene.nodes[a].fills = scene.nodes[a].effective_fills();
        scene.nodes[a].set_mesh(Some(start.clone()));
        scene.nodes[b].fills = scene.nodes[b].effective_fills();
        scene.nodes[b].set_mesh(Some(end.clone()));
        // Frame-level mesh with different dims switches at the halfway mark.
        scene.nodes[f1].mesh = Some(MeshGradient::preset("liquid_glass").unwrap());
        scene.nodes[f2].mesh = Some(MeshGradient::preset("synthwave_horizon").unwrap());

        let pack = editorial_warm();
        let clip = Clip::new_with_options(
            &scene,
            f1,
            f2,
            &pack,
            ClipOptions {
                duration_ms: Some(1000),
                hold_ms: Some(0),
                fps: Some(30),
                easing: ClipEasing::Linear,
            },
        )
        .unwrap();
        let first = clip.sample(0).unwrap();
        assert_eq!(first.nodes[a].mesh.as_ref(), Some(&start));
        let last = clip.sample(29).unwrap();
        assert_eq!(last.nodes[a].mesh.as_ref(), Some(&end));
        let mid = clip.sample(14).unwrap();
        let m = mid.nodes[a].mesh.as_ref().unwrap();
        assert!(m.points[0].x > 0.15 && m.points[0].x < 0.25, "x={}", m.points[0].x);
        assert!(m.points[0].y > 0.05 && m.points[0].y < 0.15);
        let c = crate::mesh::resolve_rgba(&m.points[3].color, &pack.palette);
        assert!(c[0] > 60 && c[0] < 200, "{c:?}");
        // Fill stack mirrors the interpolated mesh so renderers see it.
        assert!(mid.nodes[a].fills.iter().any(|f| matches!(
            &f.kind,
            crate::scene::FillKind::Mesh { mesh } if mesh == m
        )));
        assert_eq!(clip.sample(10).unwrap().nodes[f1].mesh.as_ref().unwrap().cols, 3);
        assert_eq!(clip.sample(20).unwrap().nodes[f1].mesh.as_ref().unwrap().cols, 2);
        mid.validate().unwrap();
    }
}
