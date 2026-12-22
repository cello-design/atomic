//! Atomic native materials. Rune and offscreen compute share the layer coordinates and recipes.
use crate::pack::{StylePack, num};
use serde::{Deserialize, Serialize};
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
#[repr(u8)]
pub enum Finish {
    #[default]
    Flat,
    Alloy,
    Prism,
    Flare,
    Limb,
    Bands,
    Ember,
    MeshGradient,
    StaticMeshGradient,
    StaticRadialGradient,
    GrainGradient,
    Warp,
    Swirl,
    ColorPanels,
    Waves,
    GodRays,
    PulsingBorder,
    NeuroNoise,
    PerlinNoise,
    SimplexNoise,
    Voronoi,
    DotOrbit,
    DotGrid,
    Metaballs,
    Spiral,
    Dithering,
    SmokeRing,
    PaperTexture,
    Water,
    FlutedGlass,
    ImageDithering,
    HalftoneDots,
    HalftoneCmyk,
    LensDistortion,
    LiquidMetal,
    Heatmap,
    GemSmoke,
    Hood,
    BayerDither,
    Risograph,
    Stipple,
    Scanlines,
    AsciiMatrix,
    Topographic,
    ChromaticGlass,
    Letterpress,
    OffsetRosette,
    SilkBrocade,
    SoapFilm,
    KnitWeave,
    LinenSlub,
    CeladonCrackle,
    KintsugiSeam,
    RadialTurned,
    ZincSpangle,
    FresnelGrooves,
    DiffractionGrating,
    ScuffPatina,
    Verdigris,
}
impl Finish {
    pub const STUDIO: &'static [Self] = &[
        Self::Flat,
        Self::Alloy,
        Self::Prism,
        Self::BayerDither,
        Self::HalftoneDots,
        Self::Risograph,
    ];
    pub const COLLECTION_NAMES: [&'static str; 6] = [
        "Studio",
        "Print & Dither",
        "Optics & Glass",
        "Gradients",
        "Patterns",
        "Tactile Studies",
    ];
    pub const COLLECTIONS: [&'static [Self]; 6] = [
        &[
            Self::Alloy,
            Self::Prism,
            Self::Flare,
            Self::Limb,
            Self::Bands,
            Self::Ember,
            Self::Hood,
        ],
        &[
            Self::BayerDither,
            Self::Risograph,
            Self::Stipple,
            Self::HalftoneDots,
            Self::HalftoneCmyk,
            Self::Dithering,
            Self::ImageDithering,
            Self::Scanlines,
            Self::AsciiMatrix,
        ],
        &[
            Self::ChromaticGlass,
            Self::FlutedGlass,
            Self::LiquidMetal,
            Self::Water,
            Self::LensDistortion,
            Self::PaperTexture,
            Self::Heatmap,
            Self::GemSmoke,
        ],
        &[
            Self::MeshGradient,
            Self::StaticMeshGradient,
            Self::StaticRadialGradient,
            Self::GrainGradient,
            Self::Warp,
            Self::Swirl,
            Self::ColorPanels,
            Self::Waves,
            Self::GodRays,
            Self::PulsingBorder,
        ],
        &[
            Self::Topographic,
            Self::NeuroNoise,
            Self::PerlinNoise,
            Self::SimplexNoise,
            Self::Voronoi,
            Self::DotOrbit,
            Self::DotGrid,
            Self::Metaballs,
            Self::Spiral,
            Self::SmokeRing,
        ],
        &[
            Self::Letterpress,
            Self::OffsetRosette,
            Self::SilkBrocade,
            Self::SoapFilm,
            Self::KnitWeave,
            Self::LinenSlub,
            Self::CeladonCrackle,
            Self::KintsugiSeam,
            Self::RadialTurned,
            Self::ZincSpangle,
            Self::FresnelGrooves,
            Self::DiffractionGrating,
            Self::ScuffPatina,
            Self::Verdigris,
        ],
    ];
    pub fn flat(&self) -> bool {
        *self == Self::Flat
    }
    /// Whether this shader changes over time. These recipes never read the clock.
    pub fn moves(self) -> bool {
        !matches!(
            self,
            Self::Flat
                | Self::StaticMeshGradient
                | Self::StaticRadialGradient
                | Self::KnitWeave
                | Self::LinenSlub
                | Self::ScuffPatina
                | Self::Verdigris
        )
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Flat => "Flat",
            Self::Alloy => "Alloy",
            Self::Prism => "Prism",
            Self::Flare => "Flare",
            Self::Limb => "Limb",
            Self::Bands => "Bands",
            Self::Ember => "Ember",
            Self::MeshGradient => "Mesh gradient",
            Self::StaticMeshGradient => "Static mesh gradient",
            Self::StaticRadialGradient => "Static radial gradient",
            Self::GrainGradient => "Grain gradient",
            Self::Warp => "Warp",
            Self::Swirl => "Swirl",
            Self::ColorPanels => "Color panels",
            Self::Waves => "Waves",
            Self::GodRays => "God rays",
            Self::PulsingBorder => "Pulsing border",
            Self::NeuroNoise => "Neuro noise",
            Self::PerlinNoise => "Perlin noise",
            Self::SimplexNoise => "Simplex noise",
            Self::Voronoi => "Voronoi",
            Self::DotOrbit => "Dot orbit",
            Self::DotGrid => "Dot grid",
            Self::Metaballs => "Metaballs",
            Self::Spiral => "Spiral",
            Self::Dithering => "Dithering",
            Self::SmokeRing => "Smoke ring",
            Self::PaperTexture => "Paper texture",
            Self::Water => "Water",
            Self::FlutedGlass => "Fluted glass",
            Self::ImageDithering => "Image dithering",
            Self::HalftoneDots => "Halftone dots",
            Self::HalftoneCmyk => "Halftone CMYK",
            Self::LensDistortion => "Lens distortion",
            Self::LiquidMetal => "Liquid metal",
            Self::Heatmap => "Heatmap",
            Self::GemSmoke => "Gem smoke",
            Self::Hood => "Hood",
            Self::BayerDither => "Bayer 8x8",
            Self::Risograph => "Risograph",
            Self::Stipple => "Stipple",
            Self::Scanlines => "CRT scanlines",
            Self::AsciiMatrix => "ASCII matrix",
            Self::Topographic => "Topographic",
            Self::ChromaticGlass => "Chromatic glass",
            Self::Letterpress => "Letterpress",
            Self::OffsetRosette => "Offset rosette",
            Self::SilkBrocade => "Silk brocade",
            Self::SoapFilm => "Soap film",
            Self::KnitWeave => "Knit weave",
            Self::LinenSlub => "Linen slub",
            Self::CeladonCrackle => "Celadon crackle",
            Self::KintsugiSeam => "Kintsugi seam",
            Self::RadialTurned => "Radial turned",
            Self::ZincSpangle => "Zinc spangle",
            Self::FresnelGrooves => "Fresnel grooves",
            Self::DiffractionGrating => "Diffraction grating",
            Self::ScuffPatina => "Scuff patina",
            Self::Verdigris => "Verdigris",
        }
    }
    pub fn family(self) -> usize {
        match self as usize {
            0..=6 => 0,
            7..=16 => 1,
            17..=26 => 2,
            27..=36 => 3,
            37 => 4,
            38..=44 => 5,
            _ => 6,
        }
    }
    // The original studio shaders share one small program. The larger collections
    // each get an entry point calling only the requested recipe.
    pub fn slot(self) -> usize {
        if self.family() == 0 { 0 } else { self as usize }
    }
    pub fn index(self) -> f32 {
        let idx = self as u8;
        match idx {
            0..=6 => idx as f32,
            7..=36 => ((idx - 7) % 10) as f32,
            37 => 0.0,
            38..=44 => (idx - 38) as f32,
            _ => (idx - 45) as f32,
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        let q = s.trim();
        let norm = q.to_ascii_lowercase().replace(['_', ' '], "-");
        match norm.as_str() {
            "grain" | "film-grain" | "grain-gradient" => return Some(Self::GrainGradient),
            "noise" | "perlin" | "perlin-noise" => return Some(Self::PerlinNoise),
            "simplex" | "simplex-noise" => return Some(Self::SimplexNoise),
            "paper" | "paper-texture" => return Some(Self::PaperTexture),
            "radial" | "radial-gradient" | "static-radial-gradient" => return Some(Self::StaticRadialGradient),
            "mesh" | "mesh-gradient" => return Some(Self::MeshGradient),
            "static-mesh" | "static-mesh-gradient" => return Some(Self::StaticMeshGradient),
            "bayer" | "bayer-dither" | "bayer-8x8" | "dither" => return Some(Self::BayerDither),
            "riso" | "risograph" => return Some(Self::Risograph),
            "stipple" | "blue-noise" => return Some(Self::Stipple),
            "crt" | "scanlines" | "crt-scanlines" => return Some(Self::Scanlines),
            "ascii" | "ascii-matrix" => return Some(Self::AsciiMatrix),
            "topo" | "topographic" | "contour" => return Some(Self::Topographic),
            "chromatic" | "chromatic-glass" => return Some(Self::ChromaticGlass),
            "halftone" => return Some(Self::HalftoneDots),
            "cmyk" | "cmyk-halftone" => return Some(Self::HalftoneCmyk),
            "letterpress" | "ink-squeeze" => return Some(Self::Letterpress),
            "rosette" | "offset-rosette" => return Some(Self::OffsetRosette),
            "brocade" | "silk-brocade" => return Some(Self::SilkBrocade),
            "soap" | "soap-film" | "thinfilm" => return Some(Self::SoapFilm),
            "knit" | "knit-weave" | "stockinette" => return Some(Self::KnitWeave),
            "linen" | "linen-slub" | "slub" => return Some(Self::LinenSlub),
            "celadon" | "celadon-crackle" | "crackle" => return Some(Self::CeladonCrackle),
            "kintsugi" | "kintsugi-seam" => return Some(Self::KintsugiSeam),
            "radial-turned" | "turned-metal" | "brushed-aluminum" => return Some(Self::RadialTurned),
            "zinc" | "zinc-spangle" | "galvanized" => return Some(Self::ZincSpangle),
            "fresnel" | "fresnel-grooves" => return Some(Self::FresnelGrooves),
            "diffraction" | "diffraction-grating" => return Some(Self::DiffractionGrating),
            "scuff" | "scuff-patina" | "scratches" => return Some(Self::ScuffPatina),
            "verdigris" | "copper-patina" => return Some(Self::Verdigris),
            _ => {}
        }
        Self::STUDIO
            .iter()
            .chain(Self::COLLECTIONS.iter().flat_map(|v| v.iter()))
            .copied()
            .find(|n| {
                n.name().eq_ignore_ascii_case(q)
                    || n.name().replace(' ', "-").eq_ignore_ascii_case(q)
            })
    }
}
use crate::scene::{FillKind, FillLayer, Node, ShaderParams};
use kurbo::{Affine, Shape};
use rune::{ElementShader, Pixels, ShaderDataTexture, ShaderSpec, ShaderUniforms};
use std::{cell::RefCell, collections::VecDeque, sync::Arc};

/// Everything a layer's shader needs to come back exactly as it was.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShaderOff {
    #[serde(default, skip_serializing_if = "Finish::flat")]
    finish: Finish,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    material: Option<crate::material::Material>,
    #[serde(default)]
    params: ShaderParams,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    shimmer: bool,
    /// Shader sublayers of the fill stack, with their places in it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    layers: Vec<(usize, FillLayer)>,
}

/// The most shader sublayers a switched-off shader may bring back.
const MAX_OFF_LAYERS: usize = 64;

impl<'de> Deserialize<'de> for ShaderOff {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Raw {
            #[serde(default)]
            finish: Finish,
            #[serde(default)]
            material: Option<crate::material::Material>,
            #[serde(default)]
            params: ShaderParams,
            #[serde(default)]
            shimmer: bool,
            #[serde(default)]
            layers: Vec<(usize, FillLayer)>,
        }
        let Raw { finish, material, params, shimmer, layers } = Raw::deserialize(d)?;
        let refuse = |why| Err(serde::de::Error::custom(why));
        if layers.len() > MAX_OFF_LAYERS {
            return refuse("A switched-off shader has too many layers");
        }
        if !layers.iter().all(|(_, l)| matches!(l.kind, FillKind::Shader { .. })) {
            return refuse("A switched-off shader can only hold shader layers");
        }
        if !params.finite() || !layers.iter().all(|(_, l)| l.finite()) {
            return refuse("Shader parameters must be finite");
        }
        if material.is_some() && !finish.flat() {
            return refuse("A custom shader cannot be combined with a built-in one");
        }
        Ok(Self { finish, material, params, shimmer, layers })
    }
}

impl ShaderOff {
    /// Its content as text, for the view's change hashes.
    pub(crate) fn key(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
}

/// Below half a percent the Motion slider reads 0%, and the shader stands still.
const STILL: f32 = 0.005;

impl Node {
    /// The shader the switch turns on when the layer never had one.
    pub(crate) const FIRST_SHADER: Finish = Finish::ChromaticGlass;

    /// Shows the plain fill and remembers the shader. Does nothing without one.
    pub(crate) fn turn_shader_off(&mut self) {
        let stacked = self.fills.iter().filter(|l| matches!(l.kind, FillKind::Shader { .. })).count();
        // More than the reader takes back would save a project that won't open.
        if !self.shaded() || stacked > MAX_OFF_LAYERS {
            return;
        }
        let mut layers = Vec::new();
        let mut at = 0;
        self.fills.retain(|l| {
            let shader = matches!(l.kind, FillKind::Shader { .. });
            if shader {
                layers.push((at, l.clone()));
            }
            at += 1;
            !shader
        });
        self.shader_off = Some(Box::new(ShaderOff {
            finish: std::mem::take(&mut self.finish),
            material: self.material.take(),
            params: self.shader_params.clone(),
            shimmer: std::mem::take(&mut self.shimmer),
            layers,
        }));
    }

    /// Brings back the shader that was switched off or hidden. Returns false when there is none.
    pub(crate) fn restore_shader(&mut self) -> bool {
        if self.shaded() {
            return true;
        }
        if let Some(off) = self.shader_off.take() {
            let ShaderOff { finish, material, params, shimmer, layers } = *off;
            if !layers.is_empty() && self.fills.is_empty() {
                // The stack held only the shader. Keep a plain fill picked since then under it.
                self.fills = self.effective_fills();
            }
            let stacked = !layers.is_empty();
            for (at, layer) in layers {
                self.fills.insert(at.min(self.fills.len()), layer);
            }
            self.shimmer = shimmer;
            self.finish = finish;
            self.material = material;
            self.shader_params = params;
            if !stacked && self.material.is_none() {
                self.sync_shader_to_fills();
            }
            return self.shaded();
        }
        // The eye beside a shader fill hides it without switching it off.
        if let Some(layer) = self
            .fills
            .iter_mut()
            .rev()
            .find(|l| matches!(l.kind, FillKind::Shader { finish, .. } if !finish.flat()))
        {
            layer.visible = true;
            if layer.opacity <= 0.001 {
                layer.opacity = 1.0;
            }
            self.sync_legacy_from_fills();
        }
        self.shaded()
    }

    pub(crate) fn turn_shader_on(&mut self) {
        if !self.restore_shader() {
            self.set_finish(Self::FIRST_SHADER);
            self.sync_shader_to_fills();
        }
    }

    pub(crate) fn shader_moves(&self) -> bool {
        self.material.as_ref().map_or(self.finish.moves(), |m| m.moves())
    }

    /// How fast the shader plays, where 1 is its normal speed and 0 stands still.
    pub(crate) fn shader_motion(&self) -> f32 {
        let speed = finite_clamp(self.shader_params.speed, 0., 3., 0.);
        if self.shimmer && self.shader_moves() && speed >= STILL {
            speed
        } else {
            0.
        }
    }

    /// Standing still keeps the last speed, so "Animate shader" can go back to it.
    pub(crate) fn set_shader_motion(&mut self, speed: f32) {
        self.shimmer = speed >= STILL;
        if self.shimmer {
            self.shader_params.speed = speed.min(3.);
        }
        self.sync_shader_to_fills();
    }

    pub(crate) fn play_shader(&mut self, play: bool) {
        let speed = self.shader_params.speed;
        self.set_shader_motion(match play {
            true if speed >= STILL => speed,
            true => 1.,
            false => 0.,
        });
    }
}

pub const WGSL: &str = include_str!("material.wgsl");
pub(crate) const RUNE: &str = r#"
fn atomic_stop(index:u32)->vec3<f32>{
    return rune_tex2_load(vec2<i32>(i32(min(15u,index)),0)).rgb;
}
fn atomic_field(uv:vec2<f32>)->vec3<f32>{
    return rune_tex0_srgb(clamp(uv,vec2<f32>(0.),vec2<f32>(1.))).rgb;
}
fn atomic_noise(uv:vec2<f32>)->f32{return rune_tex1_srgb(fract(uv)).r;}
@fragment
fn fs_main(in:RuneShaderIn)->@location(0) vec4<f32>{
    let src=rune_sample_srgb(in.uv);
    if(src.a<=0.0){return vec4<f32>(0.);}
    let nm=atomic_field(in.uv);
    let finish=atomic_shade(in.uv,nm,src.rgb,rune_param(0u),rune_param(1u)+u_rune.time*rune_param(2u),
            rune_param(3u), vec4<f32>(rune_param(4u),rune_param(5u),rune_param(6u),rune_param(7u)),
            vec4<f32>(rune_param(8u),rune_param(9u),rune_param(10u),rune_param(11u)),
            vec2<f32>(rune_param(12u),rune_param(13u)), rune_param(14u),
            rune_param(15u), rune_param(16u), rune_param(17u),
            vec4<f32>(rune_param(18u),rune_param(19u),rune_param(20u),rune_param(21u)));
    return rune_from_srgb(vec4<f32>(finish,src.a));
}
"#;
const COMMON: &str = r#"
// The source for optical filters is the selected vector illuminated by the two surface tokens.
fn atomic_sample(uv:vec2<f32>)->vec3<f32>{
    let field=atomic_field(clamp(uv,vec2<f32>(0.),vec2<f32>(1.)));
    let grad=clamp(0.18+0.56*field.z+0.24*(field.x-field.y)+0.17*(uv.x-uv.y),0.,1.);
    return mix(atomic_stop(1u),atomic_stop(2u),grad);
}
fn atomic_luma(c:vec3<f32>)->f32{
    return dot(c,vec3<f32>(0.2126,0.7152,0.0722));
}
fn atomic_blend(base:vec3<f32>,top:vec3<f32>,mode:f32)->vec3<f32>{
    if(mode<0.5){return top;}
    if(mode<1.5){return base*top;}
    if(mode<2.5){return vec3<f32>(1.)-(vec3<f32>(1.)-base)*(vec3<f32>(1.)-top);}
    if(mode<3.5){
        let lo=2.0*base*top;
        let hi=vec3<f32>(1.)-2.0*(vec3<f32>(1.)-base)*(vec3<f32>(1.)-top);
        return select(hi,lo,base<vec3<f32>(0.5));
    }
    return (vec3<f32>(1.)-2.0*top)*base*base+2.0*top*base;
}
fn atomic_mask(base:vec3<f32>,field:vec3<f32>,mode:f32,thresh:f32,soft:f32)->f32{
    if(mode<0.5){return 1.0;}
    let s=max(0.02,soft);
    let lum=atomic_luma(base);
    if(mode<1.5){return smoothstep(thresh+s,thresh-s,lum);}
    if(mode<2.5){return smoothstep(thresh-s,thresh+s,lum);}
    if(mode<3.5){return 1.0-smoothstep(s*0.5,s*1.8,abs(lum-thresh));}
    return smoothstep(thresh-s,thresh+s,1.0-field.z);
}
fn atomic_shade(at:vec2<f32>,field:vec3<f32>,pigment:vec3<f32>,mode:f32,clock:f32,strength:f32,
    layout0:vec4<f32>,layout1:vec4<f32>,layout2:vec2<f32>,light_rad:f32,
    s_contrast:f32,s_grain:f32,s_tint_mix:f32,stack:vec4<f32>)->vec3<f32>{
    let uv=atomic_coordinates(at,layout0.xy,layout0.z,layout0.w,layout1.xy,layout1.zw,layout2.x,layout2.y);
    let phase=clock*2.617993878;
    let raw_lit=RECIPE;
    let contrast_lit=clamp((raw_lit-vec3<f32>(0.5))*max(0.25,s_contrast)+vec3<f32>(0.5),vec3<f32>(0.),vec3<f32>(1.));
    let lit=mix(contrast_lit,mix(contrast_lit,atomic_stop(8u),0.55),clamp(s_tint_mix,0.,1.)*TINT_GLOBAL);
    let mask=atomic_mask(pigment,field,stack.x,stack.y,stack.z);
    let blended=atomic_blend(pigment,lit,stack.w);
    // Keep the same palette and noise bindings across all shader families.
    let extra_grain=(atomic_noise(at*layout0.xy/28.)-0.5)*clamp(s_grain,0.,1.)*0.34;
    let dither=(atomic_noise(at*layout0.xy/64.)-0.5)/255.+extra_grain*mask;
    let base=select(pigment,mix(pigment,atomic_stop(4u),0.02),stack.x<0.5 && stack.w<0.5);
    return clamp(mix(base,blended,strength*mask)+vec3<f32>(dither),vec3<f32>(0.),vec3<f32>(1.));
}
"#;
pub const SLOTS: usize = Finish::Verdigris as usize + 1;

pub fn source(kind: Finish, host: &str) -> String {
    use Finish::*;
    let library = match kind.family() {
        0 => WGSL,
        1 => include_str!("gradient.wgsl"),
        2 => include_str!("pattern.wgsl"),
        3 => include_str!("optics.wgsl"),
        4 => include_str!("hood.wgsl"),
        5 => include_str!("print_shaders.wgsl"),
        6 => include_str!("studies_shaders.wgsl"),
        _ => unreachable!(),
    };
    let call = match kind {
        Flat | Alloy | Prism | Flare | Limb | Bands | Ember => {
            "atomic_material((uv.object_uv - vec2<f32>(0.5)) / max(0.25, layout0.z) + vec2<f32>(0.5), field, pigment, mode, clock, light_rad + layout0.w)"
        }
        MeshGradient => "ag_mesh(uv, field, ag_palette(pigment), phase)",
        StaticMeshGradient => "ag_static_mesh(uv, field, ag_palette(pigment))",
        StaticRadialGradient => "ag_static_radial(uv, field, ag_palette(pigment))",
        GrainGradient => "ag_grain(uv, field, ag_palette(pigment), phase)",
        Warp => "ag_warp(uv, field, ag_palette(pigment), phase)",
        Swirl => "ag_swirl(uv, field, ag_palette(pigment), phase)",
        ColorPanels => "ag_panels(uv, field, ag_palette(pigment), phase)",
        Waves => "ag_waves(uv, field, ag_palette(pigment), phase)",
        GodRays => "ag_god_rays(uv, field, ag_palette(pigment), phase)",
        PulsingBorder => "ag_pulsing_border(uv, field, ag_palette(pigment), phase)",
        NeuroNoise => "ap_neuro_noise(uv, field, ap_palette(pigment), phase)",
        PerlinNoise => "ap_perlin_noise(uv, field, ap_palette(pigment), phase)",
        SimplexNoise => "ap_simplex_noise(uv, field, ap_palette(pigment), phase)",
        Voronoi => "ap_voronoi(uv, field, ap_palette(pigment), phase)",
        DotOrbit => "ap_dot_orbit(uv, field, ap_palette(pigment), phase)",
        DotGrid => "ap_dot_grid(uv, field, ap_palette(pigment), phase)",
        Metaballs => "ap_metaballs(uv, field, ap_palette(pigment), phase)",
        Spiral => "ap_spiral(uv, field, ap_palette(pigment), phase)",
        Dithering => "ap_dithering(uv, field, ap_palette(pigment), phase)",
        SmokeRing => "ap_smoke_ring(uv, field, ap_palette(pigment), phase)",
        PaperTexture => "ao_paper_texture(uv, field, ao_palette(pigment), phase)",
        Water => "ao_water(uv, field, ao_palette(pigment), phase)",
        FlutedGlass => "ao_fluted_glass(uv, field, ao_palette(pigment), phase)",
        ImageDithering => "ao_image_dithering(uv, field, ao_palette(pigment), phase)",
        HalftoneDots => "ao_halftone_dots(uv, field, ao_palette(pigment), phase)",
        HalftoneCmyk => "ao_halftone_cmyk(uv, field, ao_palette(pigment), phase)",
        LensDistortion => "ao_lens_distortion(uv, field, ao_palette(pigment), phase)",
        LiquidMetal => "ao_liquid_metal(uv, field, ao_palette(pigment), phase)",
        Heatmap => "ao_heatmap(uv, field, ao_palette(pigment), phase)",
        GemSmoke => "ao_gem_smoke(uv, field, ao_palette(pigment), phase)",
        Hood => "mh_field(uv.object_uv,phase)",
        BayerDither => "ps_bayer_dither(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        Risograph => "ps_risograph(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        Stipple => "ps_stipple(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        Scanlines => "ps_scanlines(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        AsciiMatrix => "ps_ascii_matrix(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        Topographic => "ps_topographic(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        ChromaticGlass => "ps_chromatic_glass(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        Letterpress => "st_letterpress(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        OffsetRosette => "st_offset_rosette(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        SilkBrocade => "st_silk_brocade(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        SoapFilm => "st_soap_film(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        KnitWeave => "st_knit_weave(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        LinenSlub => "st_linen_slub(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        CeladonCrackle => "st_celadon_crackle(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        KintsugiSeam => "st_kintsugi_seam(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        RadialTurned => "st_radial_turned(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        ZincSpangle => "st_zinc_spangle(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        FresnelGrooves => "st_fresnel_grooves(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        DiffractionGrating => "st_diffraction_grating(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        ScuffPatina => "st_scuff_patina(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
        Verdigris => "st_verdigris(uv, field, pigment, light_rad, phase, s_grain, s_tint_mix)",
    };
    let tint_global = if kind.family() == 5 || kind.family() == 6 { "0.0" } else { "1.0" };
    // The catalog dispatch previously clamped each result before applying intensity.
    if (1..=3).contains(&kind.family()) {
        compose_with_tint(
            library,
            &format!("clamp({call},vec3<f32>(0.),vec3<f32>(1.))"),
            tint_global,
            host,
        )
    } else {
        compose_with_tint(library, call, tint_global, host)
    }
}

pub(crate) fn compose(library: &str, call: &str, host: &str) -> String {
    compose_with_tint(library, call, "1.0", host)
}

fn compose_with_tint(library: &str, call: &str, tint_global: &str, host: &str) -> String {
    format!(
        "{}\n{library}\n{}\n{host}",
        include_str!("coordinates.wgsl"),
        COMMON
            .replace("RECIPE", call)
            .replace("TINT_GLOBAL", tint_global)
    )
}

pub fn spec_for(kind: Finish) -> ShaderSpec {
    use std::sync::OnceLock;
    static SPECS: [OnceLock<ShaderSpec>; SLOTS] = [const { OnceLock::new() }; SLOTS];
    SPECS[kind.slot()]
        .get_or_init(|| ShaderSpec::new(source(kind, RUNE)))
        .clone()
}
pub fn spec() -> ShaderSpec {
    spec_for(Finish::Limb)
}

fn finite_clamp(v: f32, lo: f32, hi: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

fn finite_clamp_f64(v: f64, lo: f64, hi: f64, fallback: f64) -> f64 {
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

/// 22 scalar controls fit in Rune's 64-float block with room for custom passes.
pub fn params(n: &Node, p: &StylePack) -> [f32; 22] {
    let b = n.bounds();
    let cfg = p.shader.as_ref();
    let sp = &n.shader_params;
    let pack_scale = cfg.map_or(1., |c| finite_clamp_f64(num(&c.scale), 0.25, 4., 1.) as f32);
    let scale = finite_clamp(pack_scale * finite_clamp(sp.scale, 0.25, 4., 1.), 0.25, 4., 1.);
    let base_strength = if n.finish.family() == 0 && n.material.is_none() {
        1.
    } else {
        cfg.map_or(1., |c| finite_clamp_f64(num(&c.intensity), 0., 1., 1.) as f32)
    };
    let strength = finite_clamp(
        base_strength * finite_clamp(sp.intensity, 0., 1., 1.),
        0.,
        1.,
        1.,
    );
    let control = |key: &str, fallback: f64, min: f64, max: f64| {
        let raw = cfg
            .and_then(|c| c.extra.get(key)?.as_f64())
            .unwrap_or(fallback);
        finite_clamp_f64(raw, min, max, fallback) as f32
    };
    let raw_light = n.light_deg.unwrap_or(0.);
    let light_deg = if raw_light.is_finite() {
        raw_light.rem_euclid(360.) as f32
    } else {
        0.
    };
    let light_rad = light_deg.to_radians();
    let extra_rot = if (1..=3).contains(&n.finish.family()) {
        light_rad
    } else {
        0.
    };
    let user_rot = finite_clamp(sp.angle_deg, -3600., 3600., 0.).to_radians();
    let speed = if n.shimmer {
        0.8 * finite_clamp(sp.speed, 0., 3., 0.)
    } else {
        0.
    };
    let bw = finite_clamp_f64(b.width(), 0., 1_000_000., 0.) as f32;
    let bh = finite_clamp_f64(b.height(), 0., 1_000_000., 0.) as f32;
    [
        n.finish.index(),
        phase_clock(sp.phase),
        speed,
        strength,
        bw,
        bh,
        scale,
        control("rotation", 0., -360., 360.).to_radians() + extra_rot + user_rot,
        control("originX", 0.5, 0., 1.),
        control("originY", 0.5, 0., 1.),
        control("offsetX", 0., -4., 4.),
        control("offsetY", 0., -4., 4.),
        control("fit", 1., 0., 2.),
        control("imageAspect", 1., 0.001, 100.),
        light_rad,
        finite_clamp(sp.contrast, 0.25, 2.5, 1.),
        finite_clamp(sp.grain, 0., 1., 0.),
        if sp.tint.is_some() { 1.0 } else { 0.0 },
        sp.mask.index(),
        finite_clamp(sp.mask_threshold, 0.05, 0.95, 0.5),
        finite_clamp(sp.mask_softness, 0.02, 0.5, 0.15),
        sp.blend.index(),
    ]
}
/// Shader clock offset for `ShaderParams::phase`: shaders compute `phase = clock * 5π/6`,
/// so one loop (`phase = 1.0`) advances the clock by 2.4 = a full 2π reflection cycle.
pub fn phase_clock(phase: f32) -> f32 {
    if phase.is_finite() {
        phase.clamp(-1000.0, 1000.0) * 2.4
    } else {
        0.0
    }
}
pub fn palette_for(n: &Node, p: &StylePack) -> [u8; 64] {
    let mut table = palette(p);
    if let Some(tint_ref) = n.shader_params.tint.as_deref() {
        let rgb = crate::pack::parse_hex(tint_ref)
            .or_else(|| p.palette.get(tint_ref).and_then(crate::pack::parse_hex));
        if let Some(rgb) = rgb {
            table[32..35].copy_from_slice(&rgb);
        }
    }
    table
}
pub fn palette(p: &StylePack) -> [u8; 64] {
    let mut table = [255; 64];
    for (i, role) in [
        "bg",
        "surface",
        "ink",
        "muted",
        "accent",
        "on_accent",
        "border",
        "danger",
    ]
    .iter()
    .enumerate()
    {
        let rgb = p.palette.rgb(role);
        table[4 * i..4 * i + 3].copy_from_slice(&rgb);
        table[32 + 4 * i..35 + 4 * i]
            .copy_from_slice(&rgb.map(|v| ((u16::from(v) + 255) / 2) as u8));
    }
    if let Some(tint) = p
        .shader
        .as_ref()
        .and_then(|cfg| crate::pack::parse_hex(&cfg.tint))
    {
        table[32..35].copy_from_slice(&tint);
    }
    table
}
pub fn noise() -> &'static [u8] {
    use std::sync::OnceLock;
    static DATA: OnceLock<Vec<u8>> = OnceLock::new();
    DATA.get_or_init(|| {
        let mut seq = 0x62ac3d7bu32;
        (0..4096)
            .flat_map(|_| {
                seq ^= seq << 13;
                seq ^= seq >> 17;
                seq ^= seq << 5;
                let q = (seq >> 24) as u8;
                [q, q, q, 255]
            })
            .collect()
    })
}
thread_local! {
    static NOISE:Pixels=Pixels::from_rgba(64,64,noise().to_vec());
    static LUT:RefCell<VecDeque<([u8;64],ShaderDataTexture)>>=const{RefCell::new(VecDeque::new())};
}
pub(crate) fn palette_rgba16f(data: [u8; 64]) -> Vec<u8> {
    data.into_iter()
        .flat_map(|v| half::f16::from_f32(v as f32 / 255.).to_le_bytes())
        .collect()
}
fn lookup_for(n: &Node, p: &StylePack) -> ShaderDataTexture {
    let data = palette_for(n, p);
    LUT.with(|cache| {
        let mut c = cache.borrow_mut();
        if let Some((_, tex)) = c.iter().find(|(k, _)| *k == data) {
            return tex.clone();
        }
        let tex =
            ShaderDataTexture::from_rgba16f(16, 1, palette_rgba16f(data)).expect("16 RGBA stops");
        c.push_front((data, tex.clone()));
        c.truncate(16);
        tex
    })
}
#[cfg(test)]
fn lookup(p: &StylePack) -> ShaderDataTexture {
    let data = palette(p);
    LUT.with(|cache| {
        let mut c = cache.borrow_mut();
        if let Some((_, tex)) = c.iter().find(|(k, _)| *k == data) {
            return tex.clone();
        }
        let tex =
            ShaderDataTexture::from_rgba16f(16, 1, palette_rgba16f(data)).expect("16 RGBA stops");
        c.push_front((data, tex.clone()));
        c.truncate(16);
        tex
    })
}
const SIDE: usize = 256;
const PAD: usize = 32;
const DIM: usize = SIDE + 2 * PAD;
#[derive(Clone)]
pub struct Relief {
    pub bytes: Arc<[u8]>,
    pixels: Pixels,
}
/// Relief maps kept for shapes used lately, 256 KB each, so 128 MB at most.
const MAPS_KEPT: usize = 512;
#[derive(Default)]
struct Maps {
    kept: std::collections::HashMap<u64, (Relief, u64)>,
    clock: u64,
}
impl Maps {
    fn get(&mut self, key: u64) -> Option<Relief> {
        self.clock += 1;
        let (map, used) = self.kept.get_mut(&key)?;
        *used = self.clock;
        Some(map.clone())
    }
    fn insert(&mut self, key: u64, bytes: Vec<u8>) -> Relief {
        let bytes: Arc<[u8]> = bytes.into();
        let map = Relief {
            pixels: Pixels::from_shared(SIDE as u32, SIDE as u32, bytes.clone()),
            bytes,
        };
        if self.kept.len() >= MAPS_KEPT
            && let Some(oldest) = self.kept.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| *k)
        {
            self.kept.remove(&oldest);
        }
        self.clock += 1;
        self.kept.insert(key, (map.clone(), self.clock));
        map
    }
}
thread_local! {static MAPS:RefCell<Maps>=RefCell::default();}
fn relief_key(d: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    d.hash(&mut hasher);
    hasher.finish()
}
pub fn relief(n: &Node) -> Relief {
    let key = relief_key(&n.d);
    if let Some(hit) = MAPS.with(|maps| maps.borrow_mut().get(key)) {
        return hit;
    }
    let bytes = bake(&n.d);
    MAPS.with(|maps| maps.borrow_mut().insert(key, bytes))
}
/// Bakes the relief maps `nodes` still need on several threads. A page of shaded shapes would
/// otherwise bake them one after another while the window waits.
pub fn prepare<'a>(nodes: impl Iterator<Item = &'a Node>) {
    let mut seen = std::collections::HashSet::new();
    let missing: Vec<(u64, &str)> = MAPS.with(|maps| {
        let mut maps = maps.borrow_mut();
        nodes
            .filter(|n| n.shaded())
            .map(|n| (relief_key(&n.d), n.d.as_str()))
            .filter(|(key, _)| seen.insert(*key) && maps.get(*key).is_none())
            .take(MAPS_KEPT)
            .collect()
    });
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8).min(missing.len());
    if threads < 2 {
        return;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let baked: Vec<(u64, Vec<u8>)> = std::thread::scope(|scope| {
        let work = || {
            let mut out = Vec::new();
            while let Some(&(key, d)) = missing.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
                out.push((key, bake(d)));
            }
            out
        };
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(work)).collect();
        // A shape that fails here is baked again, alone, when it is painted.
        workers.into_iter().filter_map(|w| w.join().ok()).flatten().collect()
    });
    MAPS.with(|maps| {
        let mut maps = maps.borrow_mut();
        for (key, bytes) in baked {
            maps.insert(key, bytes);
        }
    });
}
pub fn paint(el: rune::El, n: &Node, p: &StylePack) -> rune::El {
    if !n.shaded() {
        return el;
    }
    let field = relief(n);
    let uniforms = params(n, p)
        .into_iter()
        .fold(ShaderUniforms::new(), |u, v| u.f32(v));
    let shader = ElementShader::new(
        n.material
            .as_ref()
            .map_or_else(|| spec_for(n.finish), |m| m.spec()),
    )
    .texture(&field.pixels)
    .texture(&NOISE.with(Clone::clone))
    .texture_rgba16f(&lookup_for(n, p))
    .uniforms(uniforms)
    .clock(n.shimmer);
    el.shader(shader)
}
// Three separable box filters approximate a Gaussian with constant work per pixel.
// Padding lets the gradient follow the actual silhouette even when the curve touches a side.
fn blur(data: &mut [f32], tmp: &mut [f32], radius: usize) {
    let norm = 1.0 / (2 * radius + 1) as f32;
    for _ in 0..3 {
        for y in 0..DIM {
            let j = y * DIM;
            let mut sum = data[j..j + radius].iter().sum::<f32>();
            for x in 0..DIM {
                if x + radius < DIM {
                    sum += data[j + x + radius]
                }
                if x > radius {
                    sum -= data[j + x - radius - 1]
                }
                tmp[j + x] = sum * norm;
            }
        }
        // Down the columns a row at a time, so memory is read in order.
        let mut sums = [0.0_f32; DIM];
        for row in tmp.chunks_exact(DIM).take(radius) {
            for (sum, v) in sums.iter_mut().zip(row) {
                *sum += v;
            }
        }
        for (y, out) in data.chunks_exact_mut(DIM).enumerate() {
            if y + radius < DIM {
                for (sum, v) in sums.iter_mut().zip(&tmp[(y + radius) * DIM..]) {
                    *sum += v;
                }
            }
            if y > radius {
                for (sum, v) in sums.iter_mut().zip(&tmp[(y - radius - 1) * DIM..]) {
                    *sum -= v;
                }
            }
            for (o, sum) in out.iter_mut().zip(&sums) {
                *o = sum * norm;
            }
        }
    }
}
fn bake(d: &str) -> Vec<u8> {
    use vello_cpu::{
        Pixmap, RenderContext, Resources,
        peniko::{Color, ImageAlphaType},
    };
    let mut ctx = RenderContext::new(DIM as u16, DIM as u16);
    let curve = kurbo::BezPath::from_svg(d).unwrap_or_default();
    let b = curve.bounding_box();
    let sx = SIDE as f64 / b.width().max(0.00001);
    let sy = SIDE as f64 / b.height().max(0.00001);
    ctx.set_paint(Color::WHITE);
    ctx.set_transform(
        Affine::translate((PAD as f64, PAD as f64))
            * Affine::scale_non_uniform(sx, sy)
            * Affine::translate((-b.x0, -b.y0)),
    );
    ctx.fill_path(&curve);
    ctx.flush();
    let mut pix = Pixmap::new(DIM as u16, DIM as u16);
    ctx.render(&mut pix, &mut Resources::new());
    let mut height = pix
        .take_rgba8(ImageAlphaType::Alpha)
        .chunks_exact(4)
        .map(|px| px[3] as f32 / 255.)
        .collect::<Vec<_>>();
    let mut temp = vec![0.; height.len()];
    let mut grad = vec![[0.; 3]; SIDE * SIDE];
    for (r, w) in [(3, 0.18), (11, 0.34), (25, 0.48)] {
        blur(&mut height, &mut temp, r);
        for y in 0..SIDE {
            let j = (y + PAD) * DIM + PAD;
            for x in 0..SIDE {
                let idx = j + x;
                let g = &mut grad[y * SIDE + x];
                let factor = (r as f32 + 0.5) * w * 1.5;
                g[0] += (height[idx - 1] - height[idx + 1]) * factor;
                g[1] += (height[idx - DIM] - height[idx + DIM]) * factor;
                g[2] += height[idx] * w;
            }
        }
    }
    let encode = |x: f32| (x.clamp(0., 1.) * 255.).round() as u8;
    grad.into_iter()
        .flat_map(|[x, y, z]| {
            [
                encode(0.5 + 0.5 * x),
                encode(0.5 + 0.5 * y),
                encode(z * 2. - 1.),
                255,
            ]
        })
        .collect()
}

#[cfg(test)]
mod palette_checks {
    use super::*;

    fn shape(i: usize) -> Node {
        let mut n = Node::new("Shape", 0., 0.);
        n.d = format!("M0 0H{}V40L{} 60Z", 50 + i, 10 + i % 30);
        n.set_finish(Finish::GrainGradient);
        n
    }
    fn bytes_ptr(n: &Node) -> *const u8 {
        relief(n).bytes.as_ptr()
    }

    /// A page with more shaded shapes than the old limit of 128 bakes each one once.
    #[test]
    fn a_page_of_shaded_shapes_keeps_its_relief_maps() {
        let page: Vec<Node> = (0..200).map(shape).collect();
        prepare(page.iter());
        let first: Vec<_> = page.iter().map(bytes_ptr).collect();
        prepare(page.iter());
        assert_eq!(first, page.iter().map(bytes_ptr).collect::<Vec<_>>());
        for n in page.iter().step_by(50) {
            assert_eq!(relief(n).bytes[..], bake(&n.d)[..]);
        }
    }

    #[test]
    fn relief_maps_stay_bounded_and_drop_the_oldest() {
        MAPS.with(|maps| {
            let mut maps = maps.borrow_mut();
            for key in 0..MAPS_KEPT as u64 {
                maps.insert(key, vec![0; SIDE * SIDE * 4]);
            }
            assert!(maps.get(0).is_some());
            maps.insert(u64::MAX, vec![0; SIDE * SIDE * 4]);
            assert_eq!(maps.kept.len(), MAPS_KEPT);
            assert!(maps.get(0).is_some() && maps.get(1).is_none());
        });
    }

    /// The faster blur gives the same bits as going down one column at a time.
    #[test]
    fn blur_matches_the_column_by_column_result() {
        let mut seq = 7u32;
        let start: Vec<f32> = (0..DIM * DIM)
            .map(|_| {
                seq = seq.wrapping_mul(1664525).wrapping_add(1013904223);
                (seq >> 24) as f32 / 255.
            })
            .collect();
        for radius in [3, 11, 25] {
            let (mut fast, mut tmp) = (start.clone(), vec![0.; DIM * DIM]);
            blur(&mut fast, &mut tmp, radius);
            let (norm, mut slow, mut mid) = (1.0 / (2 * radius + 1) as f32, start.clone(), vec![0.; DIM * DIM]);
            let pass = |from: &[f32], to: &mut [f32], step: usize, line: usize| {
                for i in 0..DIM {
                    let at = |k: usize| i * line + k * step;
                    let mut sum = (0..radius).map(|k| from[at(k)]).sum::<f32>();
                    for k in 0..DIM {
                        if k + radius < DIM {
                            sum += from[at(k + radius)];
                        }
                        if k > radius {
                            sum -= from[at(k - radius - 1)];
                        }
                        to[at(k)] = sum * norm;
                    }
                }
            };
            for _ in 0..3 {
                pass(&slow, &mut mid, 1, DIM);
                pass(&mid, &mut slow, DIM, 1);
            }
            assert!(fast.iter().zip(&slow).all(|(a, b)| a.to_bits() == b.to_bits()), "radius {radius}");
        }
    }
    #[test]
    fn live_texture_uses_the_export_texels_and_tracks_mode_changes() {
        let day = crate::brand::style().unwrap();
        let night = crate::system_tokens::switch(&day, "Night").unwrap();
        let lut = lookup(&day);
        assert_eq!((lut.width(), lut.height(), lut.bytes().len()), (16, 1, 128));
        assert_eq!(lut.bytes(), palette_rgba16f(palette(&day)));
        assert_eq!(lut, lookup(&day));
        assert_ne!(lut.content_hash(), lookup(&night).content_hash());
        for (bytes, source) in lut.bytes().chunks_exact(2).zip(palette(&day)) {
            let n = half::f16::from_le_bytes([bytes[0], bytes[1]]).to_f32();
            assert_eq!((n * 255.).round() as u8, source);
        }
    }

    #[test]
    fn print_and_retro_shaders_all_validate_in_naga() {
        use naga::front::wgsl;
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let new_shaders = [
            Finish::BayerDither,
            Finish::Risograph,
            Finish::Stipple,
            Finish::Scanlines,
            Finish::AsciiMatrix,
            Finish::Topographic,
            Finish::ChromaticGlass,
        ];
        for kind in new_shaders {
            let compute_src = source(kind, crate::gpu::COMPUTE);
            let module = wgsl::parse_str(&compute_src)
                .unwrap_or_else(|e| panic!("{} compute WGSL parse failed: {}", kind.name(), e.emit_to_string(&compute_src)));
            let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
            validator
                .validate(&module)
                .unwrap_or_else(|e| panic!("{} compute WGSL validate failed: {e:?}", kind.name()));

            let rune_src = format!("{}\n{}", rune::ELEMENT_SHADER_PRELUDE_WGSL, source(kind, RUNE));
            let rmod = wgsl::parse_str(&rune_src)
                .unwrap_or_else(|e| panic!("{} rune WGSL parse failed: {}", kind.name(), e.emit_to_string(&rune_src)));
            let mut rval = Validator::new(ValidationFlags::all(), Capabilities::empty());
            rval.validate(&rmod)
                .unwrap_or_else(|e| panic!("{} rune WGSL validate failed: {e:?}", kind.name()));
        }
    }

    #[test]
    fn tier1_curated_studies_validate_on_rune_and_compute_with_zero_idle_frames_when_static() {
        use naga::front::wgsl;
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        let pack = crate::brand::style().unwrap();
        let studies = Finish::COLLECTIONS[5];
        assert_eq!(studies.len(), 14);
        for &kind in studies {
            assert_eq!(kind.family(), 6);
            assert_eq!(Finish::parse(kind.name()), Some(kind));
            // Static procedural fills keep shimmer=false -> speed == 0.0 (0 idle frames).
            let mut node = Node::new("Rectangle", 0.0, 0.0);
            node.set_finish(kind);
            assert!(!node.shimmer);
            let p = params(&node, &pack);
            assert_eq!(
                p[2], 0.0,
                "static Tier 1 study {} must keep speed == 0.0 (0 idle frames)",
                kind.name()
            );

            let compute_src = source(kind, crate::gpu::COMPUTE);
            let cmod = wgsl::parse_str(&compute_src).unwrap_or_else(|e| {
                panic!("{} compute WGSL parse failed: {}", kind.name(), e.emit_to_string(&compute_src))
            });
            Validator::new(ValidationFlags::all(), Capabilities::empty())
                .validate(&cmod)
                .unwrap_or_else(|e| panic!("{} compute WGSL validate failed: {e:?}", kind.name()));

            let rune_src = format!("{}\n{}", rune::ELEMENT_SHADER_PRELUDE_WGSL, source(kind, RUNE));
            let rmod = wgsl::parse_str(&rune_src).unwrap_or_else(|e| {
                panic!("{} rune WGSL parse failed: {}", kind.name(), e.emit_to_string(&rune_src))
            });
            Validator::new(ValidationFlags::all(), Capabilities::empty())
                .validate(&rmod)
                .unwrap_or_else(|e| panic!("{} rune WGSL validate failed: {e:?}", kind.name()));
        }
    }

    #[test]
    fn finish_params_never_emit_nan_or_infinity() {
        let mut n = crate::scene::Node::new("Rectangle", 0.0, 0.0);
        n.shimmer = true;
        n.light_deg = Some(f64::NAN);
        n.shader_params.scale = f32::NAN;
        n.shader_params.intensity = f32::INFINITY;
        n.shader_params.angle_deg = f32::NEG_INFINITY;
        n.shader_params.speed = f32::NAN;
        n.shader_params.contrast = f32::NAN;
        n.shader_params.grain = f32::INFINITY;
        n.shader_params.mask_threshold = f32::NAN;
        n.shader_params.mask_softness = f32::NEG_INFINITY;
        n.shader_params.phase = f32::NAN;
        let vals = params(&n, &crate::pack::editorial_warm());
        assert!(
            vals.iter().all(|v| v.is_finite()),
            "non-finite uniform: {vals:?}"
        );
    }

    const STILL_WGSL: &str = "fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> { return color * uv.x; }";
    const MOVING_WGSL: &str = "fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> { return color * (0.5 + 0.5 * sin(time)); }";

    /// Every setting away from its default, so a lost one shows.
    fn tuned() -> Node {
        let mut n = Node::new("Rectangle", 4., 8.);
        n.set_finish(Finish::Prism);
        n.shimmer = true;
        n.light_deg = Some(40.);
        n.shader_params = ShaderParams {
            scale: 1.7,
            contrast: 1.3,
            intensity: 0.6,
            angle_deg: 25.,
            grain: 0.1,
            speed: 2.2,
            tint: Some("danger".into()),
            mask: crate::scene::ShaderMask::Edges,
            mask_threshold: 0.4,
            mask_softness: 0.3,
            blend: crate::scene::ShaderBlend::Screen,
            phase: 0.25,
        };
        n
    }

    #[test]
    fn switching_a_shader_off_and_on_keeps_every_setting() {
        let plain = tuned();
        let mut stacked = tuned();
        stacked.fills = stacked.effective_fills();
        let shader = stacked.fills.pop().unwrap();
        stacked.fills.insert(0, shader); // under the solid, not on top
        let mut wgsl = tuned();
        wgsl.set_finish(Finish::Flat);
        wgsl.shimmer = true;
        wgsl.material = Some(crate::material::Material::new(MOVING_WGSL).unwrap());
        for before in [plain, stacked, wgsl] {
            let mut n = before.clone();
            n.turn_shader_off();
            assert!(!n.shaded() && !n.shimmer && n.material.is_none());
            assert_eq!(n.fill, before.fill);
            assert!(!n.effective_fills().iter().any(|l| matches!(l.kind, FillKind::Shader { .. })));
            n.turn_shader_off(); // a second time must not forget it
            let saved = serde_json::to_string(&n).unwrap();
            let mut reopened: Node = serde_json::from_str(&saved).unwrap();
            assert_eq!(reopened, n);
            for back in [&mut n, &mut reopened] {
                back.turn_shader_on();
                assert_eq!(*back, before);
            }
        }
    }

    #[test]
    fn keeping_pins_keeps_the_fill_stack() {
        use crate::branches::{auto_pin_human_edits, merge_branch_into_main};
        let mut on = tuned();
        on.fills = on.effective_fills();
        let mut off = on.clone();
        off.turn_shader_off();
        for (start, end) in [(on.clone(), off.clone()), (off, on)] {
            let mut main = crate::scene::Scene::default();
            let id = main.add(start);
            let branch = main.clone();
            let before = main.clone();
            main.nodes[id] = end;
            auto_pin_human_edits(&before, &mut main);
            let (kept, _, _) = merge_branch_into_main(&main, &branch, false).unwrap();
            assert_eq!(kept.nodes[id].fills, main.nodes[id].fills);
        }
    }

    #[test]
    fn a_shader_removed_from_an_instance_stays_removed() {
        use crate::components::NodePatch;
        for stacked in [false, true] {
            let mut template = tuned();
            if stacked {
                template.fills = template.effective_fills();
            }
            template.turn_shader_off();
            let mut edited = template.clone();
            edited.turn_shader_on();
            edited.set_finish(Finish::Flat);
            let mut synced = template.clone();
            let patch = NodePatch::diff(&template, &edited);
            patch.apply(&mut synced, &crate::pack::editorial_warm()).unwrap();
            synced.sync_legacy_from_fills();
            assert!(!synced.shaded(), "the removed shader came back");
        }
    }

    #[test]
    fn a_switched_off_shader_is_checked_when_read() {
        let mut n = tuned();
        n.fills = n.effective_fills();
        let mut live = crate::scene::Scene::default();
        let id = live.add(n.clone());
        assert!(live.validate().is_ok());
        if let FillKind::Shader { params, .. } = &mut live.nodes[id].fills.last_mut().unwrap().kind {
            params.scale = f32::INFINITY;
        }
        assert!(live.validate().is_err());

        n.turn_shader_off();
        let good = serde_json::to_value(n.shader_off.as_ref().unwrap()).unwrap();
        let read = |v: &serde_json::Value| serde_json::from_str::<ShaderOff>(&v.to_string());
        assert_eq!(&read(&good).unwrap(), n.shader_off.as_deref().unwrap());
        let mut huge = good.clone();
        huge["layers"][0][1]["params"]["scale"] = serde_json::json!(1e300);
        assert!(read(&huge).is_err());
        let mut long = good.clone();
        long["layers"] = vec![good["layers"][0].clone(); MAX_OFF_LAYERS + 1].into();
        assert!(read(&long).is_err());
        let mut other = good.clone();
        other["layers"][0][1] = serde_json::json!({"kind": "solid", "color": "ink"});
        assert!(read(&other).is_err());
    }

    #[test]
    fn a_stack_too_long_to_read_back_is_left_alone() {
        let mut n = tuned();
        n.fills = n.effective_fills();
        let layer = n.fills.iter().find(|l| matches!(l.kind, FillKind::Shader { .. })).unwrap().clone();
        n.fills.extend(vec![layer; MAX_OFF_LAYERS]);
        let before = n.clone();
        n.turn_shader_off();
        assert_eq!(n, before);
    }

    #[test]
    fn a_fill_picked_while_the_shader_is_off_stays() {
        let mut n = tuned();
        n.turn_shader_off();
        n.fill = "ink".into();
        n.fills = n.effective_fills();
        n.turn_shader_on();
        assert_eq!((n.finish, n.fill.as_str()), (Finish::Prism, "ink"));
        assert_eq!(n.fills.len(), 2, "the shader sits over the new fill");
        n.sync_legacy_from_fills();
        assert_eq!(n.finish, Finish::Prism);
    }

    #[test]
    fn switch_uses_a_first_shader_a_hidden_one_or_the_newest_choice() {
        let mut n = Node::new("Rectangle", 0., 0.);
        n.turn_shader_on();
        assert_eq!(n.finish, Node::FIRST_SHADER);
        assert!(n.shader_moves() && n.shader_motion() == 0.);

        let mut hidden = tuned();
        hidden.fills = hidden.effective_fills();
        hidden.fills.last_mut().unwrap().visible = false;
        hidden.sync_legacy_from_fills();
        assert!(!hidden.shaded());
        hidden.turn_shader_on();
        assert_eq!(hidden.finish, Finish::Prism);
        assert_eq!(hidden.shader_params, tuned().shader_params);

        let mut n = tuned();
        n.turn_shader_off();
        n.set_finish(Finish::Alloy);
        assert!(n.shader_off.is_none());
    }

    #[test]
    fn files_without_a_switched_off_shader_are_written_as_before() {
        for n in [Node::new("Rectangle", 0., 0.), tuned()] {
            let json = serde_json::to_string(&n).unwrap();
            assert!(!json.contains("shaderOff"));
            assert_eq!(serde_json::to_string(&serde_json::from_str::<Node>(&json).unwrap()).unwrap(), json);
        }
        // What an older version reads: the same layer with a plain fill.
        let mut n = tuned();
        n.turn_shader_off();
        let mut old = serde_json::to_value(&n).unwrap();
        old.as_object_mut().unwrap().remove("shaderOff").expect("saved under one new name");
        let old: Node = serde_json::from_value(old).unwrap();
        assert!(!old.shaded());
        assert_eq!(old.fill, n.fill);
    }

    #[test]
    fn motion_and_speed_are_one_value() {
        let mut n = tuned();
        assert_eq!(n.shader_motion(), 2.2, "above normal speed is shown as it is");
        n.set_shader_motion(0.6);
        assert_eq!((n.shimmer, n.shader_params.speed), (true, 0.6));
        n.set_shader_motion(0.);
        assert_eq!((n.shimmer, n.shader_motion()), (false, 0.));
        assert_eq!(params(&n, &crate::pack::editorial_warm())[2], 0.);
        n.play_shader(true);
        assert_eq!(n.shader_motion(), 0.6);
        n.shader_params.speed = 0.;
        n.play_shader(true);
        assert_eq!(n.shader_motion(), 1.);
        n.set_finish(Finish::Verdigris);
        assert_eq!(n.shader_motion(), 0.);
        for (source, moves) in [(STILL_WGSL, false), (MOVING_WGSL, true)] {
            n.material = Some(crate::material::Material::new(source).unwrap());
            assert_eq!(n.shader_moves(), moves);
        }
    }

    #[test]
    fn an_instance_layer_remembers_its_shader() {
        use crate::components::NodePatch;
        let pack = crate::pack::editorial_warm();
        let mut template = tuned();
        template.fills = template.effective_fills();
        let mut off = template.clone();
        off.turn_shader_off();
        let patch = NodePatch::diff(&template, &off);
        let patch: NodePatch = serde_json::from_str(&serde_json::to_string(&patch).unwrap()).unwrap();
        let mut n = template.clone();
        patch.apply(&mut n, &pack).unwrap();
        assert_eq!(n, off);
        n.turn_shader_on();
        assert!(NodePatch::diff(&template, &n).is_empty());

        // A template saved with its shader off, switched on in one instance.
        let patch = NodePatch::diff(&off, &template);
        let patch: NodePatch = serde_json::from_str(&serde_json::to_string(&patch).unwrap()).unwrap();
        let mut n = off.clone();
        patch.apply(&mut n, &pack).unwrap();
        assert_eq!(n.finish, Finish::Prism);
        assert!(n.shader_off.is_none());
    }
}
