//! `style.json` v1: the Style Pack data model, `extends` resolution, WCAG contrast,
//! curated presets, token nudges, and the RAEA / Baku projections.
//!
//! This is a port of `flatbed/tools/style.py`, the reference implementation. Exports are
//! byte-for-byte what `style.py export-raea|export-baku` prints for a complete v1 pack (key order,
//! 2-space indent, `ensure_ascii` escapes, 5-decimal linear RGBA). Numbers keep their JSON kind
//! (`96` stays `96`, `8.0` stays `8.0`), as Python's `json` does.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Component, Path, PathBuf};

pub const SCHEMA_VERSION: u64 = 1;
pub const REQUIRED_PALETTE: [&str; 8] =
    ["bg", "surface", "ink", "muted", "accent", "on_accent", "border", "danger"];
pub const REQUIRED_TYPE_ROLES: [&str; 6] = ["display", "headline", "lower_third", "body", "caption", "mono"];
/// The four pairs `style.py validate` checks, with their minimum ratio.
pub const CONTRAST_PAIRS: [(&str, &str, f64); 4] =
    [("ink", "bg", 4.5), ("ink", "surface", 4.5), ("on_accent", "accent", 4.5), ("muted", "bg", 3.0)];

// ---------------------------------------------------------------------------------------------
// Numbers that keep their JSON kind
// ---------------------------------------------------------------------------------------------

/// A JSON integer.
pub fn int(v: i64) -> Number {
    Number::from(v)
}

/// A JSON float (always written with a decimal point, as Python writes floats).
pub fn float(v: f64) -> Number {
    Number::from_f64(if v.is_finite() { v } else { 0.0 }).expect("finite")
}

pub fn num(n: &Number) -> f64 {
    n.as_f64().unwrap_or(0.0)
}

/// Same kind as `like`: integers stay integers after a nudge.
fn same_kind(like: &Number, v: f64) -> Number {
    if like.is_f64() { float(v) } else { int(v.round() as i64) }
}

/// Rounds to `places` decimals the way Python's `round` does (correctly rounded on the exact
/// binary value), so nudged floats print as `0.05`, not `0.05000000000000001`.
pub fn round_to(v: f64, places: usize) -> f64 {
    format!("{v:.places$}").parse().unwrap_or(v)
}

// ---------------------------------------------------------------------------------------------
// Data model
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StylePack {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u64,
    #[serde(default)]
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub palette: Palette,
    pub typography: Typography,
    pub layout: Layout,
    pub motion: Motion,
    pub scene3d: Scene3d,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shader: Option<ShaderConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guardrails: Option<Guardrails>,
    /// Anti-mode-collapse onboarding (reference seeds, polarity axes, banned defaults).
    /// Absent on every existing pack, and never part of the RAEA / Baku exports.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub onboarding: Option<StyleOnboarding>,
    /// Keys this version doesn't know, kept so a save never drops them.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Palette {
    pub bg: String,
    pub surface: String,
    pub ink: String,
    pub muted: String,
    pub accent: String,
    pub on_accent: String,
    pub border: String,
    pub danger: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TypeRole {
    pub family: String,
    pub weight: Number,
    pub size_px: Number,
    pub line_height: Number,
    pub tracking: Number,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Typography {
    pub display: TypeRole,
    pub headline: TypeRole,
    pub lower_third: TypeRole,
    pub body: TypeRole,
    pub caption: TypeRole,
    pub mono: TypeRole,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub radius_px: Number,
    pub stroke_px: Number,
    pub pad_px: Number,
    pub safe_margin_pct: Number,
    pub grain_opacity: Number,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Curve {
    #[serde(rename = "cubic-out")]
    CubicOut,
    #[serde(rename = "spring")]
    Spring,
    #[serde(rename = "crisp-step")]
    CrispStep,
}

impl Curve {
    pub const ALL: [Curve; 3] = [Curve::CubicOut, Curve::Spring, Curve::CrispStep];
    pub fn as_str(self) -> &'static str {
        match self {
            Curve::CubicOut => "cubic-out",
            Curve::Spring => "spring",
            Curve::CrispStep => "crisp-step",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Motion {
    pub spring_stiffness: Number,
    pub spring_damping: Number,
    pub enter_frames: Number,
    pub exit_frames: Number,
    pub curve: Curve,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Look {
    Pbr,
    Painted,
    Cartoon,
    Pixel,
    Freestyle,
}

impl Look {
    pub const ALL: [Look; 5] = [Look::Pbr, Look::Painted, Look::Cartoon, Look::Pixel, Look::Freestyle];
    pub fn as_str(self) -> &'static str {
        match self {
            Look::Pbr => "pbr",
            Look::Painted => "painted",
            Look::Cartoon => "cartoon",
            Look::Pixel => "pixel",
            Look::Freestyle => "freestyle",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Look::Pbr => "PBR",
            Look::Painted => "Painted",
            Look::Cartoon => "Cartoon",
            Look::Pixel => "Pixel",
            Look::Freestyle => "Freestyle",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Scene3d {
    pub look: Look,
    pub key_temp_k: Number,
    pub key_fill_ratio: Number,
    pub roughness_base: Number,
    pub freestyle_stroke_px: Number,
    pub world_bg: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderPreset {
    #[default]
    None,
    FilmHalation,
    Risograph,
    CrtScan,
    InkWash,
    DitherBayer,
}

impl ShaderPreset {
    pub const ALL: [ShaderPreset; 6] = [
        ShaderPreset::None,
        ShaderPreset::FilmHalation,
        ShaderPreset::Risograph,
        ShaderPreset::CrtScan,
        ShaderPreset::InkWash,
        ShaderPreset::DitherBayer,
    ];
    pub fn as_str(self) -> &'static str {
        match self {
            ShaderPreset::None => "none",
            ShaderPreset::FilmHalation => "film-halation",
            ShaderPreset::Risograph => "risograph",
            ShaderPreset::CrtScan => "crt-scan",
            ShaderPreset::InkWash => "ink-wash",
            ShaderPreset::DitherBayer => "dither-bayer",
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            ShaderPreset::None => "None",
            ShaderPreset::FilmHalation => "Halation",
            ShaderPreset::Risograph => "Riso",
            ShaderPreset::CrtScan => "CRT",
            ShaderPreset::InkWash => "Ink",
            ShaderPreset::DitherBayer => "Dither",
        }
    }
}

fn default_shader_intensity() -> Number {
    float(0.55)
}
fn default_shader_scale() -> Number {
    float(1.0)
}
fn default_shader_tint() -> String {
    "#ffce58".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ShaderConfig {
    #[serde(default)]
    pub preset: ShaderPreset,
    #[serde(default = "default_shader_intensity")]
    pub intensity: Number,
    #[serde(default = "default_shader_scale")]
    pub scale: Number,
    #[serde(default = "default_shader_tint")]
    pub tint: String,
    #[serde(default)]
    pub animate: bool,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Default for ShaderConfig {
    fn default() -> Self {
        Self {
            preset: ShaderPreset::None,
            intensity: default_shader_intensity(),
            scale: default_shader_scale(),
            tint: default_shader_tint(),
            animate: false,
            extra: Map::new(),
        }
    }
}

/// Passed through to both exports as written (`pack.get("guardrails") or {}` in style.py), so
/// every field is optional and a missing one stays missing.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Guardrails {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub voice_policy: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ban_unrequested_gradients: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ban_filler_badges: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_source_for_charts: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<Vec<String>>,
    /// De-Claude / anti-slop banlist that `lint::check` enforces on visible text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anti_slop_banlist: Option<AntiSlopBanlist>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Banlist slot on `guardrails`: phrases, UI patterns and fonts that read as generated.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AntiSlopBanlist {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phrases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty", alias = "uiPatterns")]
    pub ui_patterns: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "sourceTicket")]
    pub source_ticket: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl AntiSlopBanlist {
    /// Built-in `"de-claude"` anti-slop banlist preset of overused default fonts, phrases,
    /// and generated UI patterns.
    #[allow(dead_code)]
    pub fn de_claude_preset() -> Self {
        Self {
            fonts: [
                "Inter",
                "Roboto",
                "Arial",
                "Space Grotesk",
                "Instrument Serif",
                "Instrument Sans",
                "DM Sans",
                "Geist",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            phrases: [
                "you're absolutely right",
                "that's not nothing",
                "load-bearing",
                "doing heavy work",
                "doing a lot of work",
                "worth sitting with",
                "here's the kicker",
                "here's the thing",
                "two things can be true at once",
                "i should be upfront",
                "let me be honest",
                "let me be clear",
                "quietly becoming",
                "that tracks",
                "gently push back",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            ui_patterns: [
                "purple-indigo-gradient",
                "cards-in-cards",
                "backdrop-blur-grid",
                "pill-badge-over-h1",
                "emoji-icon-grid",
                "fake-counters",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
            source_ticket: Some("de-claude-v1".into()),
            extra: Map::new(),
        }
    }
}

/// Customizable starter anti-pattern banlist stamped into fresh projects' `style.json`.
///
/// Atomic does NOT lock users into default fonts or colors — this starter banlist only flags
/// overused AI default fonts and generic marketing clichés, and can be freely edited or removed
/// in `style.json` (or skipped on creation with `useDefaultBanlist: false`).
pub fn default_starter_anti_slop_banlist() -> AntiSlopBanlist {
    let mut extra = Map::new();
    extra.insert(
        "note".into(),
        Value::String(
            "Customizable starter anti-pattern banlist: Atomic does not lock you into default fonts or colors. Edit or remove any entry in style.json to match your brand."
                .into(),
        ),
    );
    AntiSlopBanlist {
        fonts: [
            "Inter",
            "DM Sans",
            "Instrument Serif",
            "Instrument Sans",
            "Geist",
            "Roboto",
            "Arial",
            "Space Grotesk",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        phrases: [
            "seamlessly",
            "elevate your",
            "reimagine",
            "game-changing",
            "cutting-edge",
            "unleash",
            "supercharge",
            "revolutionary",
            "crafted with precision",
            "designed for the future",
            "built for the modern",
            "unlock your",
            "next-generation",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        ui_patterns: [
            "purple-indigo-gradient",
            "cards-in-cards",
            "backdrop-blur-grid",
            "pill-badge-over-h1",
            "emoji-icon-grid",
            "fake-counters",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect(),
        source_ticket: Some("default-anti-patterns-v1".into()),
        extra,
    }
}

/// Style onboarding: where a style starts from and what it refuses, so candidate systems
/// diverge instead of collapsing onto the same defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StyleOnboarding {
    #[serde(default, skip_serializing_if = "Vec::is_empty", alias = "referenceSeeds")]
    pub reference_seeds: Vec<ReferenceSeed>,
    #[serde(default, alias = "polarityAxes")]
    pub polarity_axes: PolarityAxes,
    #[serde(default, alias = "bannedDefaults")]
    pub banned_defaults: BannedDefaults,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One non-web (or web) reference the style is seeded from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ReferenceSeed {
    pub label: String,
    #[serde(default)]
    pub source: String,
    /// `print`, `hardware`, `editorial` or `web`.
    #[serde(default)]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
}

/// The five polarity axes, each a position in `-1.0..=1.0` between its two poles; a missing axis
/// stays missing (undecided), so a pack that sets two axes saves two axes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PolarityAxes {
    /// sparse (-1) .. dense (+1)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub density: Option<f64>,
    /// soft / paper (-1) .. hard / machined (+1)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub material: Option<f64>,
    /// cool (-1) .. warm (+1)
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "chromaTemp")]
    pub chroma_temp: Option<f64>,
    /// sharp (-1) .. round (+1)
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "geometryRadius")]
    pub geometry_radius: Option<f64>,
    /// neutral / grotesk (-1) .. voiced / expressive (+1)
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "typeVoice")]
    pub type_voice: Option<f64>,
}

impl PolarityAxes {
    /// The axes in fixed order, each clamped to `-1.0..=1.0` (a non-finite value reads as unset).
    pub fn clamped(&self) -> [Option<f64>; 5] {
        [self.density, self.material, self.chroma_temp, self.geometry_radius, self.type_voice]
            .map(|v| v.filter(|x| x.is_finite()).map(|x| x.clamp(-1.0, 1.0)))
    }
}

/// Defaults a style refuses outright: fonts, copy and patterns it must not fall back to.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BannedDefaults {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fonts: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub phrases: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub patterns: Vec<String>,
    /// Largest share of a frame the accent may cover, in percent.
    #[serde(default, skip_serializing_if = "Option::is_none", alias = "maxAccentPct")]
    pub max_accent_pct: Option<f64>,
}

impl StylePack {
    /// Every banned font family (onboarding defaults + guardrail banlist), trimmed, lowercased.
    pub fn banned_fonts(&self) -> Vec<String> {
        let a = self.onboarding.iter().flat_map(|o| o.banned_defaults.fonts.iter());
        let b = self
            .guardrails
            .iter()
            .flat_map(|g| g.anti_slop_banlist.iter())
            .flat_map(|l| l.fonts.iter());
        lowered_unique(a.chain(b))
    }

    /// Every banned phrase (onboarding defaults + guardrail banlist), trimmed, lowercased.
    pub fn banned_phrases(&self) -> Vec<String> {
        let a = self.onboarding.iter().flat_map(|o| o.banned_defaults.phrases.iter());
        let b = self
            .guardrails
            .iter()
            .flat_map(|g| g.anti_slop_banlist.iter())
            .flat_map(|l| l.phrases.iter());
        lowered_unique(a.chain(b))
    }

    /// Every banned visual pattern (onboarding defaults + guardrail banlist), trimmed, lowercased.
    pub fn banned_patterns(&self) -> Vec<String> {
        let a = self.onboarding.iter().flat_map(|o| o.banned_defaults.patterns.iter());
        let b = self
            .guardrails
            .iter()
            .flat_map(|g| g.anti_slop_banlist.iter())
            .flat_map(|l| l.ui_patterns.iter());
        lowered_unique(a.chain(b))
    }
}

fn lowered_unique<'a>(items: impl Iterator<Item = &'a String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for s in items {
        let s = s.trim().to_lowercase();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

impl Palette {
    pub fn get(&self, role: &str) -> Option<&str> {
        match role {
            "bg" => Some(&self.bg),
            "surface" => Some(&self.surface),
            "ink" => Some(&self.ink),
            "muted" => Some(&self.muted),
            "accent" => Some(&self.accent),
            "on_accent" => Some(&self.on_accent),
            "border" => Some(&self.border),
            "danger" => Some(&self.danger),
            other => self.extra.get(other).and_then(Value::as_str),
        }
    }
    pub fn get_mut(&mut self, role: &str) -> Option<&mut String> {
        Some(match role {
            "bg" => &mut self.bg,
            "surface" => &mut self.surface,
            "ink" => &mut self.ink,
            "muted" => &mut self.muted,
            "accent" => &mut self.accent,
            "on_accent" => &mut self.on_accent,
            "border" => &mut self.border,
            "danger" => &mut self.danger,
            _ => return None,
        })
    }
    /// A required role's colour, or `#000000` if it isn't valid hex.
    pub fn rgb(&self, role: &str) -> [u8; 3] {
        self.get(role).and_then(parse_hex).unwrap_or([0, 0, 0])
    }
}

impl Layout {
    /// Resolve a named spacing/layout token from core layout fields or custom `extra` spacing tokens.
    pub fn spacing(&self, name: &str) -> Option<f64> {
        let key = name
            .trim()
            .strip_prefix("layout.")
            .or_else(|| name.trim().strip_prefix("spacing."))
            .or_else(|| name.trim().strip_prefix("space."))
            .unwrap_or(name.trim());
        match key {
            "pad_px" | "padPx" => self.pad_px.as_f64(),
            "radius_px" | "radiusPx" => self.radius_px.as_f64(),
            "stroke_px" | "strokePx" => self.stroke_px.as_f64(),
            other => self
                .extra
                .get(other)
                .or_else(|| self.extra.get(name.trim()))
                .and_then(Value::as_f64),
        }
    }
}

impl Typography {
    pub fn role(&self, role: &str) -> Option<&TypeRole> {
        Some(match role {
            "display" => &self.display,
            "headline" => &self.headline,
            "lower_third" => &self.lower_third,
            "body" => &self.body,
            "caption" => &self.caption,
            "mono" => &self.mono,
            _ => return None,
        })
    }
    pub fn role_mut(&mut self, role: &str) -> Option<&mut TypeRole> {
        Some(match role {
            "display" => &mut self.display,
            "headline" => &mut self.headline,
            "lower_third" => &mut self.lower_third,
            "body" => &mut self.body,
            "caption" => &mut self.caption,
            "mono" => &mut self.mono,
            _ => return None,
        })
    }
    pub fn roles_mut(&mut self) -> [&mut TypeRole; 6] {
        [
            &mut self.display,
            &mut self.headline,
            &mut self.lower_third,
            &mut self.body,
            &mut self.caption,
            &mut self.mono,
        ]
    }
}

// ---------------------------------------------------------------------------------------------
// Colour math: sRGB, linear light, WCAG relative luminance, OKLab (for nudges)
// ---------------------------------------------------------------------------------------------

/// `#RRGGBB` (style.py's `HEX_RE`: exactly six hex digits).
pub fn parse_hex(h: &str) -> Option<[u8; 3]> {
    let b = h.as_bytes();
    if b.len() != 7 || b[0] != b'#' || !b[1..].iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let p = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([p(1)?, p(3)?, p(5)?])
}

/// `#RRGGBB`, `#RRGGBBAA`, `transparent`, or `none`.
pub fn parse_hex_rgba(h: &str) -> Option<[u8; 4]> {
    let t = h.trim();
    if t.eq_ignore_ascii_case("transparent") || t.eq_ignore_ascii_case("none") {
        return Some([0, 0, 0, 0]);
    }
    if let Some([r, g, b]) = parse_hex(t) {
        return Some([r, g, b, 255]);
    }
    let b = t.as_bytes();
    if b.len() == 9 && b[0] == b'#' && b[1..].iter().all(u8::is_ascii_hexdigit) {
        let p = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
        return Some([p(1)?, p(3)?, p(5)?, p(7)?]);
    }
    None
}

pub fn to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

pub fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

pub fn linear_to_srgb(c: f64) -> f64 {
    if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// `style.py hex_to_linear_rgba`: linear-light RGB rounded to 5 decimals, alpha 1.0.
pub fn hex_to_linear_rgba(h: &str) -> [f64; 4] {
    let rgb = parse_hex(h).unwrap_or([0, 0, 0]);
    let l = |c: u8| round_to(srgb_to_linear(f64::from(c) / 255.0), 5);
    [l(rgb[0]), l(rgb[1]), l(rgb[2]), 1.0]
}

pub fn rel_luminance(rgb: [u8; 3]) -> f64 {
    let l = |c: u8| srgb_to_linear(f64::from(c) / 255.0);
    0.2126 * l(rgb[0]) + 0.7152 * l(rgb[1]) + 0.0722 * l(rgb[2])
}

/// WCAG 2.x contrast ratio, 1.0 to 21.0.
pub fn contrast_ratio(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (la, lb) = (rel_luminance(a), rel_luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ContrastCheck {
    pub fg: &'static str,
    pub bg: &'static str,
    pub ratio: f64,
    pub min: f64,
}

impl ContrastCheck {
    pub fn passes(&self) -> bool {
        self.ratio >= self.min
    }
}

/// OKLab `[L, a, b]` of an sRGB colour (Björn Ottosson's matrices).
pub fn oklab(rgb: [u8; 3]) -> [f64; 3] {
    to_oklab(rgb)
}

fn to_oklab(rgb: [u8; 3]) -> [f64; 3] {
    let [r, g, b] = rgb.map(|c| srgb_to_linear(f64::from(c) / 255.0));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    [
        0.210_454_255_3 * l + 0.793_617_785 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766 * s,
    ]
}

fn from_oklab(lab: [f64; 3]) -> [u8; 3] {
    let [ll, a, b] = lab;
    let l = (ll + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (ll - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (ll - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    let rgb = [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ];
    rgb.map(|c| (linear_to_srgb(c.clamp(0.0, 1.0)) * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn oklab_distance(a: [u8; 3], b: [u8; 3]) -> f64 {
    let (a, b) = (to_oklab(a), to_oklab(b));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// Approximate sRGB of a black-body light at `kelvin` (Tanner Helland's fit), for the 3D mood
/// swatch's key light.
pub fn kelvin_rgb(kelvin: f64) -> [u8; 3] {
    let t = kelvin.clamp(1000.0, 40000.0) / 100.0;
    let r = if t <= 66.0 { 255.0 } else { 329.698_727_446 * (t - 60.0).powf(-0.133_204_759_2) };
    let g = if t <= 66.0 {
        99.470_802_586_1 * t.ln() - 161.119_568_166_1
    } else {
        288.122_169_528_3 * (t - 60.0).powf(-0.075_514_849_2)
    };
    let b = if t >= 66.0 {
        255.0
    } else if t <= 19.0 {
        0.0
    } else {
        138.517_731_223_1 * (t - 10.0).ln() - 305.044_792_730_7
    };
    [r, g, b].map(|c: f64| c.round().clamp(0.0, 255.0) as u8)
}

// ---------------------------------------------------------------------------------------------
// Validation (style.py `validate`) and resolution (`load_resolved` / `deep_merge`)
// ---------------------------------------------------------------------------------------------

impl StylePack {
    /// The four WCAG pairs, worst first is not implied: same order as style.py.
    pub fn contrast(&self) -> Vec<ContrastCheck> {
        CONTRAST_PAIRS
            .iter()
            .map(|&(fg, bg, min)| ContrastCheck {
                fg,
                bg,
                ratio: contrast_ratio(self.palette.rgb(fg), self.palette.rgb(bg)),
                min,
            })
            .collect()
    }

    /// style.py's `validate`, message for message. Empty means the pack is valid.
    pub fn validate(&self) -> Vec<String> {
        let mut errors = Vec::new();
        if self.schema_version != SCHEMA_VERSION {
            errors.push(format!("Unsupported schemaVersion: {}", self.schema_version));
        }
        if self.id.trim().is_empty() {
            errors.push("Missing style pack id.".into());
        }
        for role in REQUIRED_PALETTE {
            let v = self.palette.get(role).unwrap_or_default();
            if parse_hex(v).is_none() {
                errors.push(format!("palette.{role} must be #RRGGBB hex (got '{v}')"));
            }
        }
        if errors.is_empty() {
            for c in self.contrast() {
                if !c.passes() {
                    let p = &self.palette;
                    errors.push(format!(
                        "Contrast {} ({}) on {} ({}) is {:.2}:1 (< {:?}:1)",
                        c.fg,
                        p.get(c.fg).unwrap_or_default(),
                        c.bg,
                        p.get(c.bg).unwrap_or_default(),
                        c.ratio,
                        c.min
                    ));
                }
            }
        }
        for role in REQUIRED_TYPE_ROLES {
            let r = self.typography.role(role).expect("required role");
            if r.family.is_empty() {
                errors.push(format!("typography.{role} must define family and numeric size_px"));
            }
        }
        let grain = num(&self.layout.grain_opacity);
        if !(0.0..=0.25).contains(&grain) {
            errors.push(format!("layout.grain_opacity must be in [0.0, 0.25] (got {grain})"));
        }
        if parse_hex(&self.scene3d.world_bg).is_none() {
            errors.push(format!("scene3d.world_bg must be #RRGGBB hex (got '{}')", self.scene3d.world_bg));
        }
        if let Some(sh) = &self.shader {
            let intensity = num(&sh.intensity);
            if !(0.0..=1.0).contains(&intensity) {
                errors.push(format!("shader.intensity must be in [0.0, 1.0] (got {intensity})"));
            }
            let scale = num(&sh.scale);
            if !(0.25..=4.0).contains(&scale) {
                errors.push(format!("shader.scale must be in [0.25, 4.0] (got {scale})"));
            }
            if parse_hex(&sh.tint).is_none() {
                errors.push(format!("shader.tint must be #RRGGBB hex (got '{}')", sh.tint));
            }
        }
        errors
    }

    pub fn shader_effective(&self) -> ShaderConfig {
        self.shader
            .clone()
            .unwrap_or_else(|| ShaderConfig { tint: self.palette.accent.clone(), ..Default::default() })
    }

    fn active_shader(&self) -> Option<&ShaderConfig> {
        self.shader.as_ref().filter(|s| s.preset != ShaderPreset::None)
    }
}

/// style.py `deep_merge`: `over` wins key by key, objects merge recursively, `extends` is dropped.
/// Existing keys keep their position; new keys append (Python dict order).
pub fn deep_merge(base: &Map<String, Value>, over: &Map<String, Value>) -> Map<String, Value> {
    let mut out = base.clone();
    for (k, v) in over {
        if k == "extends" {
            continue;
        }
        let merged = match (v, out.get(k)) {
            (Value::Object(o), Some(Value::Object(b))) => Value::Object(deep_merge(b, o)),
            _ => v.clone(),
        };
        out.insert(k.clone(), merged);
    }
    out
}

/// The keys of `full` that differ from `base` (objects compared recursively): what a child pack
/// that `extends` `base` has to write to come out as `full`.
pub fn deep_diff(base: &Map<String, Value>, full: &Map<String, Value>) -> Map<String, Value> {
    let mut out = Map::new();
    for (k, v) in full {
        match (v, base.get(k)) {
            (_, Some(b)) if b == v => {}
            (Value::Object(o), Some(Value::Object(b))) => {
                let d = deep_diff(b, o);
                if !d.is_empty() {
                    out.insert(k.clone(), Value::Object(d));
                }
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    out
}

/// Absolute and lexically normalized (`a/b/../c` is `a/c`), without `canonicalize`'s Windows
/// `\\?\` verbatim prefix, under which a relative `extends` would no longer join.
pub fn normalize(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[derive(Debug)]
pub enum PackError {
    Io(PathBuf, std::io::Error),
    Json(PathBuf, String),
    Cycle(PathBuf),
    Schema(String),
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackError::Io(p, e) => write!(f, "{}: {e}", p.display()),
            PackError::Json(p, e) => write!(f, "{}: {e}", p.display()),
            PackError::Cycle(p) => write!(f, "Cyclic style.json extends detected at {}", p.display()),
            PackError::Schema(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for PackError {}

const MAX_STYLE_BYTES: u64 = 4 * 1024 * 1024;

fn read_object(path: &Path) -> Result<Map<String, Value>, PackError> {
    use std::io::Read as _;
    if crate::encoding::is_unc_or_device_path(path) {
        return Err(PackError::Schema(format!(
            "Refusing UNC or device path for style.json: {}",
            path.display()
        )));
    }
    let meta = fs::symlink_metadata(path).map_err(|e| PackError::Io(path.to_path_buf(), e))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(PackError::Schema(format!(
            "style.json must be a regular non-symlink file: {}",
            path.display()
        )));
    }
    if meta.len() > MAX_STYLE_BYTES {
        return Err(PackError::Schema(format!(
            "style.json exceeds {} byte limit: {}",
            MAX_STYLE_BYTES,
            path.display()
        )));
    }
    let file = fs::File::open(path).map_err(|e| PackError::Io(path.to_path_buf(), e))?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_STYLE_BYTES as usize));
    file.take(MAX_STYLE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| PackError::Io(path.to_path_buf(), e))?;
    if buf.len() as u64 > MAX_STYLE_BYTES {
        return Err(PackError::Schema(format!(
            "style.json exceeds {} byte limit: {}",
            MAX_STYLE_BYTES,
            path.display()
        )));
    }
    let text = String::from_utf8(buf)
        .map_err(|e| PackError::Json(path.to_path_buf(), format!("invalid UTF-8: {e}")))?;
    match serde_json::from_str(&text)
        .map_err(|e| PackError::Json(path.to_path_buf(), e.to_string()))?
    {
        Value::Object(m) => Ok(m),
        _ => Err(PackError::Json(
            path.to_path_buf(),
            "top level must be an object".into(),
        )),
    }
}

fn validate_extends_path(base_dir: &Path, extends: &str) -> Result<PathBuf, PackError> {
    if extends.is_empty()
        || extends.len() > 240
        || extends.starts_with('/')
        || extends.starts_with('\\')
        || extends.contains(':')
        || extends.chars().any(char::is_control)
    {
        return Err(PackError::Schema("invalid style.json extends path".into()));
    }
    let rel = Path::new(extends);
    if rel.is_absolute() || crate::encoding::is_unc_or_device_path(rel) {
        return Err(PackError::Schema(
            "style.json extends must be a safe relative path".into(),
        ));
    }
    let mut parent_hops = 0usize;
    let mut seen_normal = false;
    let mut normal_count = 0usize;
    for comp in rel.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if seen_normal || parent_hops >= 1 {
                    return Err(PackError::Schema(
                        "style.json extends cannot traverse outside immediate workspace".into(),
                    ));
                }
                parent_hops += 1;
            }
            Component::Normal(_) => {
                seen_normal = true;
                normal_count += 1;
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(PackError::Schema(
                    "style.json extends cannot use absolute or prefix paths".into(),
                ));
            }
        }
    }
    if normal_count == 0 || (parent_hops > 0 && normal_count < 2) {
        return Err(PackError::Schema(
            "style.json extends must target a file inside this project or a sibling folder".into(),
        ));
    }
    let target = base_dir.join(rel);
    let workspace_root = if parent_hops > 0 {
        let Some(p) = base_dir.parent().filter(|p| p.parent().is_some()) else {
            return Err(PackError::Schema(
                "style.json extends cannot traverse above filesystem root".into(),
            ));
        };
        p
    } else {
        base_dir
    };
    crate::encoding::reject_symlink_chain(workspace_root, &target)
        .map_err(PackError::Schema)?;
    let meta = fs::symlink_metadata(&target).map_err(|e| PackError::Io(target.clone(), e))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(PackError::Schema(
            "style.json extends target must be a regular non-symlink file".into(),
        ));
    }
    let canon_root = fs::canonicalize(workspace_root)
        .map_err(|e| PackError::Io(workspace_root.to_path_buf(), e))?;
    let canon_target = fs::canonicalize(&target).map_err(|e| PackError::Io(target.clone(), e))?;
    if !canon_target.starts_with(&canon_root) {
        return Err(PackError::Schema(
            "style.json extends target escapes allowed workspace".into(),
        ));
    }
    Ok(target)
}

/// style.py `load_resolved`: follows `extends` (relative to each file) and deep-merges.
pub fn load_resolved(path: &Path) -> Result<Map<String, Value>, PackError> {
    resolve_inner(path, &mut BTreeSet::new())
}

fn resolve_inner(path: &Path, seen: &mut BTreeSet<PathBuf>) -> Result<Map<String, Value>, PackError> {
    if crate::encoding::is_unc_or_device_path(path) {
        return Err(PackError::Schema(format!(
            "Refusing UNC or device path for style.json: {}",
            path.display()
        )));
    }
    let rp = normalize(path);
    if !seen.insert(rp.clone()) {
        return Err(PackError::Cycle(rp));
    }
    let raw = read_object(&rp)?;
    match raw.get("extends").and_then(Value::as_str).filter(|s| !s.is_empty()) {
        Some(parent) => {
            let base_dir = rp.parent().unwrap_or(Path::new("."));
            let parent_path = validate_extends_path(base_dir, parent)?;
            let parent = resolve_inner(&parent_path, seen)?;
            Ok(deep_merge(&parent, &raw))
        }
        None => Ok(raw),
    }
}

impl StylePack {
    pub fn from_value(map: Map<String, Value>) -> Result<StylePack, PackError> {
        serde_json::from_value(Value::Object(map)).map_err(|e| PackError::Schema(e.to_string()))
    }

    pub fn to_map(&self) -> Map<String, Value> {
        match serde_json::to_value(self).expect("pack serializes") {
            Value::Object(m) => m,
            _ => unreachable!(),
        }
    }

    /// Additive optional hints for Slate's Baku 3D key light & RAEA safe-area guides.
    /// Leaves existing `style.json` v1 keys untouched when omitted.
    pub fn set_slate_hints(
        &mut self,
        light_deg: Option<f64>,
        safe_margin_px: Option<f64>,
        aspect: Option<&str>,
    ) {
        if let Some(deg) = light_deg
            && deg.is_finite()
        {
            self.extra.insert(
                "lighting".into(),
                serde_json::json!({ "azimuthDeg": round_to(deg.rem_euclid(360.0), 2) }),
            );
        }
        if safe_margin_px.is_some() || aspect.is_some() {
            let mut obj = Map::new();
            if let Some(m) = safe_margin_px
                && m.is_finite()
                && (0.0..=512.0).contains(&m)
            {
                obj.insert("marginPx".into(), Value::Number(float(round_to(m, 2))));
            }
            if let Some(a) = aspect
                && !a.trim().is_empty()
            {
                obj.insert("aspect".into(), Value::String(a.trim().to_string()));
            }
            if !obj.is_empty() {
                self.extra.insert("safeArea".into(), Value::Object(obj));
            }
        }
    }

    /// Load and resolve a pack file (no validation: a failing pack still opens to be fixed).
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn load(path: &Path) -> Result<StylePack, PackError> {
        StylePack::from_value(load_resolved(path)?)
    }
}

// ---------------------------------------------------------------------------------------------
// JSON text exactly as Python's json.dumps(indent=2) writes it
// ---------------------------------------------------------------------------------------------

/// `json.dumps(value, indent=2)`: serde_json's pretty printer matches Python's layout; Python's
/// default `ensure_ascii=True` then writes every non-ASCII character as `\uXXXX` (UTF-16 units).
pub fn python_json<T: Serialize>(value: &T) -> String {
    let pretty = serde_json::to_string_pretty(value).expect("serializes");
    let mut out = String::with_capacity(pretty.len());
    for ch in pretty.chars() {
        if ch.is_ascii() {
            out.push(ch);
        } else {
            let mut units = [0u16; 2];
            for u in ch.encode_utf16(&mut units) {
                out.push_str(&format!("\\u{u:04x}"));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Engine projections
// ---------------------------------------------------------------------------------------------

#[derive(Serialize)]
struct RaeaProps<'a> {
    #[serde(rename = "styleId")]
    style_id: &'a str,
    palette: &'a Palette,
    typography: &'a Typography,
    layout: &'a Layout,
    motion: &'a Motion,
    look: Look,
    #[serde(skip_serializing_if = "Option::is_none")]
    shader: Option<&'a ShaderConfig>,
    guardrails: Guardrails,
}

#[derive(Serialize)]
struct BakuPalette {
    bg: [f64; 4],
    surface: [f64; 4],
    ink: [f64; 4],
    muted: [f64; 4],
    accent: [f64; 4],
    on_accent: [f64; 4],
    border: [f64; 4],
    danger: [f64; 4],
}

#[derive(Serialize)]
struct BakuLighting<'a> {
    key_temp_k: &'a Number,
    key_fill_ratio: &'a Number,
}

#[derive(Serialize)]
struct BakuMaterials<'a> {
    roughness_base: &'a Number,
    freestyle_stroke_px: &'a Number,
}

#[derive(Serialize)]
struct BakuPack<'a> {
    #[serde(rename = "styleId")]
    style_id: &'a str,
    look: Look,
    world_linear_rgba: [f64; 4],
    palette_linear_rgba: BakuPalette,
    lighting: BakuLighting<'a>,
    materials: BakuMaterials<'a>,
    motion: &'a Motion,
    #[serde(skip_serializing_if = "Option::is_none")]
    shader: Option<&'a ShaderConfig>,
    guardrails: Guardrails,
}

impl StylePack {
    /// `style.py export-raea` output (without print's trailing newline): RAEA `--props` JSON.
    pub fn export_raea_props(&self) -> String {
        python_json(&RaeaProps {
            style_id: &self.id,
            palette: &self.palette,
            typography: &self.typography,
            layout: &self.layout,
            motion: &self.motion,
            look: self.scene3d.look,
            shader: self.active_shader(),
            guardrails: self.guardrails.clone().unwrap_or_default(),
        })
    }

    /// `style.py export-baku` output (without print's trailing newline): Baku linear-RGBA pack.
    pub fn export_baku_pack(&self) -> String {
        let p = &self.palette;
        let s = &self.scene3d;
        python_json(&BakuPack {
            style_id: &self.id,
            look: s.look,
            world_linear_rgba: hex_to_linear_rgba(&s.world_bg),
            palette_linear_rgba: BakuPalette {
                bg: hex_to_linear_rgba(&p.bg),
                surface: hex_to_linear_rgba(&p.surface),
                ink: hex_to_linear_rgba(&p.ink),
                muted: hex_to_linear_rgba(&p.muted),
                accent: hex_to_linear_rgba(&p.accent),
                on_accent: hex_to_linear_rgba(&p.on_accent),
                border: hex_to_linear_rgba(&p.border),
                danger: hex_to_linear_rgba(&p.danger),
            },
            lighting: BakuLighting { key_temp_k: &s.key_temp_k, key_fill_ratio: &s.key_fill_ratio },
            materials: BakuMaterials {
                roughness_base: &s.roughness_base,
                freestyle_stroke_px: &s.freestyle_stroke_px,
            },
            motion: &self.motion,
            shader: self.active_shader(),
            guardrails: self.guardrails.clone().unwrap_or_default(),
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Document: a pack bound to its file, with its parent when it `extends` one
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct Document {
    pub path: PathBuf,
    /// The file's own `extends`, written back on save.
    pub extends: Option<String>,
    /// The resolved parent, so a save writes only what differs from it.
    parent: Option<Map<String, Value>>,
    pub pack: StylePack,
}

impl Document {
    pub fn open(path: &Path) -> Result<Document, PackError> {
        if crate::encoding::is_unc_or_device_path(path) {
            return Err(PackError::Schema(format!(
                "Refusing UNC or device path for style.json: {}",
                path.display()
            )));
        }
        let path = normalize(path);
        let raw = read_object(&path)?;
        let extends = raw
            .get("extends")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let parent = match &extends {
            Some(e) => {
                let base_dir = path.parent().unwrap_or(Path::new("."));
                let parent_path = validate_extends_path(base_dir, e)?;
                Some(load_resolved(&parent_path)?)
            }
            None => None,
        };
        let pack = StylePack::from_value(load_resolved(&path)?)?;
        Ok(Document { path, extends, parent, pack })
    }

    /// A new, unsaved document holding `pack`.
    pub fn new(path: &Path, pack: StylePack) -> Document {
        Document { path: normalize(path), extends: None, parent: None, pack }
    }

    /// What `save` writes: the whole pack, or for a child pack `schemaVersion`, `extends` and the
    /// keys that differ from its parent.
    pub fn file_map(&self) -> Map<String, Value> {
        let full = self.pack.to_map();
        let (Some(extends), Some(parent)) = (&self.extends, &self.parent) else {
            return full;
        };
        let mut out = Map::new();
        out.insert("schemaVersion".into(), Value::from(self.pack.schema_version));
        out.insert("extends".into(), Value::from(extends.clone()));
        for (k, v) in deep_diff(parent, &full) {
            if k != "schemaVersion" {
                out.insert(k, v);
            }
        }
        out
    }

    /// The file text, as `style.py init` writes it: `json.dumps(pack, indent=2) + "\n"`.
    pub fn file_text(&self) -> String {
        python_json(&self.file_map()) + "\n"
    }

    /// Writes `style.json` atomically: a sibling temp file, flushed, then renamed over the target
    /// (on Windows `rename` replaces the existing file), so a crash never leaves half a pack.
    pub fn save(&self) -> std::io::Result<()> {
        atomic_write(&self.path, self.file_text().as_bytes())
    }

    /// Writes `<stem>.raea.json` and `<stem>.baku.json` beside the pack (same bytes `style.py`
    /// prints, with its trailing newline) and returns their paths.
    pub fn export_both(&self) -> std::io::Result<(PathBuf, PathBuf)> {
        let stem = self.path.file_stem().and_then(|s| s.to_str()).unwrap_or("style").to_owned();
        let dir = self.path.parent().unwrap_or(Path::new("."));
        let raea = dir.join(format!("{stem}.raea.json"));
        let baku = dir.join(format!("{stem}.baku.json"));
        atomic_write(&raea, (self.pack.export_raea_props() + "\n").as_bytes())?;
        atomic_write(&baku, (self.pack.export_baku_pack() + "\n").as_bytes())?;
        Ok((raea, baku))
    }
}

static ATOMIC_WRITE_NONCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn atomic_write_impl(path: &Path, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("style.json");
    let nonce = ATOMIC_WRITE_NONCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.{}.{nonce}.tmp", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(bytes)?;
        if sync {
            f.sync_all()?;
        } else {
            f.flush()?;
        }
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    let mut last_err = None;
    for attempt in 0..8u32 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && attempt < 7 => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(1 << attempt.min(4)));
            }
            Err(e) => {
                last_err = Some(e);
                break;
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(last_err.unwrap_or_else(|| {
        std::io::Error::new(std::io::ErrorKind::PermissionDenied, "atomic rename failed")
    }))
}

pub fn atomic_write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    atomic_write_impl(path, bytes, true)
}

/// Same intra-process nonce and Windows NTFS rename retry as [`atomic_write`], using `flush()`
/// instead of `sync_all()` for non-critical writes (thumbnails, presence, history checkpoints).
pub(crate) fn atomic_write_fast(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    atomic_write_impl(path, bytes, false)
}

/// Cross-filesystem save lock guard (cross-filesystem).
/// Uses OS file locks (`try_lock`) with brief backoff on contention, and falls back cleanly to an
/// atomic `create_new(true)` exclusive lockfile on filesystems that do not support OS range locks
/// (such as WSL 9P `\\wsl.localhost\...` or network mounts), cleaning up on drop.
pub struct SaveLock {
    _file: Option<fs::File>,
    excl_path: Option<PathBuf>,
}

impl Drop for SaveLock {
    fn drop(&mut self) {
        if let Some(path) = self.excl_path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

fn is_unsupported_lock_error(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        std::io::ErrorKind::Unsupported | std::io::ErrorKind::InvalidInput
    ) || matches!(err.raw_os_error(), Some(1 | 50 | 59 | 95 | 120 | 38))
}

impl SaveLock {
    pub fn acquire(history_dir: &Path, busy_msg: &str) -> Result<Self, String> {
        Self::acquire_with_attempts(history_dir, busy_msg, 20)
    }

    /// A UI refresh can try again at its next scheduled poll. Never sleep here.
    pub(crate) fn try_once(history_dir: &Path) -> Result<Self, String> {
        Self::acquire_with_attempts(history_dir, "Project busy", 1)
    }

    fn acquire_with_attempts(history_dir: &Path, busy_msg: &str, attempts: usize) -> Result<Self, String> {
        fs::create_dir_all(history_dir).map_err(|e| e.to_string())?;
        let lock_path = history_dir.join("save.lock");
        let file = fs::File::options()
            .create(true)
            .write(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| e.to_string())?;

        for attempt in 0..attempts {
            match file.try_lock() {
                Ok(()) => {
                    return Ok(Self {
                        _file: Some(file),
                        excl_path: None,
                    });
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    if attempt + 1 == attempts {
                        return Err(busy_msg.to_owned());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(std::fs::TryLockError::Error(err)) if is_unsupported_lock_error(&err) => {
                    drop(file);
                    let _ = fs::remove_file(&lock_path);
                    return Self::acquire_excl(history_dir, busy_msg, attempts);
                }
                Err(std::fs::TryLockError::Error(err)) => {
                    return Err(format!("Could not lock {}: {err}", lock_path.display()));
                }
            }
        }
        Err(busy_msg.to_owned())
    }

    fn acquire_excl(history_dir: &Path, busy_msg: &str, attempts: usize) -> Result<Self, String> {
        let excl = history_dir.join("save.lock.excl");
        for attempt in 0..attempts {
            match fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&excl)
            {
                Ok(mut f) => {
                    let _ = writeln!(f, "{}", std::process::id());
                    return Ok(Self {
                        _file: Some(f),
                        excl_path: Some(excl),
                    });
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                    // Reap stale exclusive locks older than 30 seconds (e.g., after a hard kill).
                    if let Ok(meta) = fs::metadata(&excl)
                        && let Ok(modified) = meta.modified()
                        && let Ok(age) = modified.elapsed()
                        && age.as_secs() >= 30
                    {
                        let _ = fs::remove_file(&excl);
                        continue;
                    }
                    if attempt + 1 == attempts {
                        return Err(busy_msg.to_owned());
                    }
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(err) => {
                    return Err(format!("Could not create {}: {err}", excl.display()));
                }
            }
        }
        Err(busy_msg.to_owned())
    }
}

// ---------------------------------------------------------------------------------------------
// Curated presets
// ---------------------------------------------------------------------------------------------

fn role(family: &str, weight: i64, size: i64, lh: f64, tracking: f64) -> TypeRole {
    TypeRole {
        family: family.into(),
        weight: int(weight),
        size_px: int(size),
        line_height: float(lh),
        tracking: float(tracking),
        extra: Map::new(),
    }
}

fn palette(c: [&str; 8]) -> Palette {
    Palette {
        bg: c[0].into(),
        surface: c[1].into(),
        ink: c[2].into(),
        muted: c[3].into(),
        accent: c[4].into(),
        on_accent: c[5].into(),
        border: c[6].into(),
        danger: c[7].into(),
        extra: Map::new(),
    }
}

fn typography(display: &str, text: &str, mono: &str) -> Typography {
    Typography {
        display: role(display, 700, 96, 1.05, -0.02),
        headline: role(display, 700, 56, 1.12, -0.01),
        lower_third: role(text, 600, 34, 1.2, 0.0),
        body: role(text, 400, 28, 1.35, 0.0),
        caption: role(text, 600, 32, 1.2, 0.0),
        mono: role(mono, 500, 24, 1.3, 0.0),
        extra: Map::new(),
    }
}

fn default_guardrails() -> Guardrails {
    Guardrails {
        voice_policy: Some("1.5.1".into()),
        ban_unrequested_gradients: Some(true),
        ban_filler_badges: Some(true),
        require_source_for_charts: Some(true),
        notes: Some(Vec::new()),
        anti_slop_banlist: None,
        extra: Map::new(),
    }
}

/// `style.py DEFAULT_PACK`, field for field.
pub fn editorial_warm() -> StylePack {
    StylePack {
        schema_version: SCHEMA_VERSION,
        id: "editorial-warm".into(),
        name: "Editorial Warm".into(),
        palette: palette(["#11171c", "#1c242b", "#fff5df", "#b8c0c8", "#ffce58", "#16191d", "#33414c", "#f06449"]),
        typography: typography("Source Sans 3", "Source Sans 3", "IBM Plex Mono"),
        layout: Layout {
            radius_px: int(8),
            stroke_px: int(2),
            pad_px: int(32),
            safe_margin_pct: float(8.0),
            grain_opacity: float(0.04),
            extra: Map::new(),
        },
        motion: Motion {
            spring_stiffness: int(260),
            spring_damping: int(24),
            enter_frames: int(16),
            exit_frames: int(10),
            curve: Curve::CubicOut,
            extra: Map::new(),
        },
        scene3d: Scene3d {
            look: Look::Pbr,
            key_temp_k: int(4800),
            key_fill_ratio: float(3.5),
            roughness_base: float(0.45),
            freestyle_stroke_px: float(1.5),
            world_bg: "#11171c".into(),
            extra: Map::new(),
        },
        shader: None,
        guardrails: Some(default_guardrails()),
        onboarding: None,
        extra: Map::new(),
    }
}

/// A light, printed-matter pack: warm paper, near-black ink, rust accent, serif display.
pub fn paper_daylight() -> StylePack {
    let mut p = editorial_warm();
    p.id = "paper-daylight".into();
    p.name = "Paper Daylight".into();
    p.palette = palette(["#f5f0e6", "#fffaf1", "#1f1b16", "#6b6358", "#b4441f", "#fffaf1", "#d8cdbb", "#b42318"]);
    p.typography = typography("Fraunces", "Source Sans 3", "JetBrains Mono");
    p.layout.radius_px = int(2);
    p.layout.stroke_px = int(1);
    p.layout.grain_opacity = float(0.08);
    p.motion.spring_stiffness = int(180);
    p.motion.spring_damping = int(26);
    p.motion.enter_frames = int(20);
    p.scene3d = Scene3d {
        look: Look::Painted,
        key_temp_k: int(5600),
        key_fill_ratio: float(2.0),
        roughness_base: float(0.7),
        freestyle_stroke_px: float(1.0),
        world_bg: "#f5f0e6".into(),
        extra: Map::new(),
    };
    p
}

/// A cool, technical dark pack: slate surfaces, sky accent, grotesk type, crisp motion.
pub fn studio_slate() -> StylePack {
    let mut p = editorial_warm();
    p.id = "studio-slate".into();
    p.name = "Studio Dusk".into();
    p.palette = palette(["#0f1318", "#182027", "#e9eef3", "#8e9aa7", "#62c6ff", "#07141d", "#2b3540", "#ff6b6b"]);
    p.typography = typography("JetBrains Mono", "Source Sans 3", "Space Mono");
    p.layout.radius_px = int(12);
    p.layout.grain_opacity = float(0.0);
    p.motion.spring_stiffness = int(420);
    p.motion.spring_damping = int(30);
    p.motion.enter_frames = int(12);
    p.motion.exit_frames = int(8);
    p.motion.curve = Curve::Spring;
    p.scene3d = Scene3d {
        look: Look::Freestyle,
        key_temp_k: int(6500),
        key_fill_ratio: float(4.0),
        roughness_base: float(0.3),
        freestyle_stroke_px: float(2.0),
        world_bg: "#0f1318".into(),
        extra: Map::new(),
    };
    p
}

pub fn presets() -> [StylePack; 3] {
    [editorial_warm(), paper_daylight(), studio_slate()]
}

impl StylePack {
    /// Takes `preset`'s tokens (palette, type, layout, motion, 3D) and keeps this pack's identity
    /// (`id`, `name`), guardrails and unknown keys.
    pub fn with_preset_tokens(&self, preset: &StylePack) -> StylePack {
        StylePack {
            palette: Palette { extra: self.palette.extra.clone(), ..preset.palette.clone() },
            typography: preset.typography.clone(),
            layout: preset.layout.clone(),
            motion: preset.motion.clone(),
            scene3d: preset.scene3d.clone(),
            ..self.clone()
        }
    }

    /// Which preset's tokens this pack carries unchanged, if any.
    pub fn matching_preset(&self) -> Option<usize> {
        presets().iter().position(|p| self.with_preset_tokens(p) == *self)
    }
}

// ---------------------------------------------------------------------------------------------
// Non-destructive nudges: each returns a new pack and touches only the token it names
// ---------------------------------------------------------------------------------------------

/// Curated swatches per role, cycled by `Nudge::Swatch`.
pub fn swatch_ring(role: &str) -> &'static [&'static str] {
    match role {
        "bg" => &["#11171c", "#0f1318", "#161412", "#1b1a2e", "#f5f0e6", "#fbfbf8", "#eef2f5"],
        "surface" => &["#1c242b", "#182027", "#221f1b", "#262541", "#fffaf1", "#ffffff", "#e3e9ee"],
        "ink" => &["#fff5df", "#e9eef3", "#f4efe6", "#ffffff", "#1f1b16", "#111418", "#0f1720"],
        "muted" => &["#b8c0c8", "#8e9aa7", "#a59d92", "#c7c3e0", "#6b6358", "#5b6672", "#4a5560"],
        "on_accent" => &["#16191d", "#07141d", "#1f1b16", "#000000", "#ffffff", "#fffaf1"],
        "danger" => &["#f06449", "#ff6b6b", "#b42318", "#e5484d", "#ff8a65"],
        "border" => &["#33414c", "#2b3540", "#3a332c", "#3d3b63", "#d8cdbb", "#d5dde4", "#c9c2b6"],
        _ => &["#ffce58", "#b4441f", "#62c6ff", "#7fd1b9", "#f06449", "#c3a6ff", "#e8e05c", "#ff8fb1"],
    }
}

/// Font pairings `Nudge::FontPairing` cycles: (display + headline, text roles, mono).
pub const FONT_PAIRINGS: [(&str, &str, &str); 5] = [
    ("Source Sans 3", "Source Sans 3", "IBM Plex Mono"),
    ("Fraunces", "Source Sans 3", "JetBrains Mono"),
    ("JetBrains Mono", "Source Sans 3", "Space Mono"),
    ("Source Serif 4", "Source Sans 3", "Source Code Pro"),
    ("Fraunces", "IBM Plex Mono", "JetBrains Mono"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Nudge {
    /// Next (+1) or previous (-1) curated swatch for a palette role.
    Swatch(&'static str, i32),
    /// OKLab lightness step for a palette role (+ lighter).
    Lightness(&'static str, f64),
    /// OKLab warmth step for a palette role (+ warmer: toward yellow-red).
    Warmth(&'static str, f64),
    FontPairing(i32),
    /// Scale every type size by `1.06^steps`.
    TypeScale(i32),
    Radius(i64),
    Stroke(i64),
    Pad(i64),
    Grain(f64),
    Stiffness(i64),
    Damping(i64),
    EnterFrames(i64),
    SetCurve(Curve),
    SetLook(Look),
    FreestyleStroke(f64),
    KeyTemp(i64),
    KeyFill(f64),
    Roughness(f64),
    /// `scene3d.world_bg` follows `palette.bg`.
    WorldFromBg,
    SetShader(ShaderPreset),
    ShaderIntensity(f64),
    ShaderScale(f64),
    ShaderAnimateToggle,
    ShaderTintFromAccent,
}

fn step_number(n: &Number, delta: f64, lo: f64, hi: f64, places: usize) -> Number {
    same_kind(n, round_to((num(n) + delta).clamp(lo, hi), places))
}

impl StylePack {
    pub fn nudged(&self, nudge: Nudge) -> StylePack {
        let mut p = self.clone();
        match nudge {
            Nudge::Swatch(r, dir) => {
                if let Some(slot) = p.palette.get_mut(r) {
                    let ring = swatch_ring(r);
                    let cur = parse_hex(slot).unwrap_or([0, 0, 0]);
                    let at = ring.iter().position(|h| h.eq_ignore_ascii_case(slot));
                    let next = match at {
                        Some(i) => (i as i32 + dir).rem_euclid(ring.len() as i32) as usize,
                        None => {
                            // Off the ring: land on the nearest swatch first.
                            let dist = |h: &&str| oklab_distance(parse_hex(h).unwrap_or([0, 0, 0]), cur);
                            (0..ring.len()).min_by(|&a, &b| dist(&ring[a]).total_cmp(&dist(&ring[b]))).unwrap_or(0)
                        }
                    };
                    *slot = ring[next].to_owned();
                }
            }
            Nudge::Lightness(r, d) | Nudge::Warmth(r, d) => {
                if let Some(slot) = p.palette.get_mut(r) {
                    let mut lab = to_oklab(parse_hex(slot).unwrap_or([0, 0, 0]));
                    if matches!(nudge, Nudge::Lightness(..)) {
                        lab[0] = (lab[0] + d).clamp(0.0, 1.0);
                    } else {
                        lab[1] += d * 0.35;
                        lab[2] += d;
                    }
                    *slot = to_hex(from_oklab(lab));
                }
            }
            Nudge::FontPairing(dir) => {
                let t = &p.typography;
                let at = FONT_PAIRINGS
                    .iter()
                    .position(|(d, b, m)| t.display.family == *d && t.body.family == *b && t.mono.family == *m);
                let n = FONT_PAIRINGS.len() as i32;
                let next = match at {
                    Some(i) => (i as i32 + dir).rem_euclid(n),
                    None => {
                        if dir >= 0 {
                            0
                        } else {
                            n - 1
                        }
                    }
                } as usize;
                let (display, text, mono) = FONT_PAIRINGS[next];
                let t = &mut p.typography;
                t.display.family = display.into();
                t.headline.family = display.into();
                t.lower_third.family = text.into();
                t.body.family = text.into();
                t.caption.family = text.into();
                t.mono.family = mono.into();
            }
            Nudge::TypeScale(steps) => {
                let f = 1.06f64.powi(steps);
                for r in p.typography.roles_mut() {
                    let v = (num(&r.size_px) * f).clamp(8.0, 320.0);
                    r.size_px = same_kind(&r.size_px, if r.size_px.is_f64() { round_to(v, 1) } else { v });
                }
            }
            Nudge::Radius(d) => p.layout.radius_px = step_number(&p.layout.radius_px, d as f64, 0.0, 64.0, 1),
            Nudge::Stroke(d) => p.layout.stroke_px = step_number(&p.layout.stroke_px, d as f64, 0.0, 12.0, 1),
            Nudge::Pad(d) => p.layout.pad_px = step_number(&p.layout.pad_px, d as f64, 0.0, 128.0, 1),
            Nudge::Grain(d) => p.layout.grain_opacity = step_number(&p.layout.grain_opacity, d, 0.0, 0.25, 3),
            Nudge::Stiffness(d) => {
                p.motion.spring_stiffness = step_number(&p.motion.spring_stiffness, d as f64, 20.0, 1200.0, 1)
            }
            Nudge::Damping(d) => {
                p.motion.spring_damping = step_number(&p.motion.spring_damping, d as f64, 1.0, 120.0, 1)
            }
            Nudge::EnterFrames(d) => {
                p.motion.enter_frames = step_number(&p.motion.enter_frames, d as f64, 1.0, 120.0, 0)
            }
            Nudge::SetCurve(c) => p.motion.curve = c,
            Nudge::SetLook(l) => p.scene3d.look = l,
            Nudge::FreestyleStroke(d) => {
                p.scene3d.freestyle_stroke_px = step_number(&p.scene3d.freestyle_stroke_px, d, 0.0, 8.0, 2)
            }
            Nudge::KeyTemp(d) => {
                p.scene3d.key_temp_k = step_number(&p.scene3d.key_temp_k, d as f64, 1800.0, 12000.0, 0)
            }
            Nudge::KeyFill(d) => p.scene3d.key_fill_ratio = step_number(&p.scene3d.key_fill_ratio, d, 1.0, 16.0, 2),
            Nudge::Roughness(d) => {
                p.scene3d.roughness_base = step_number(&p.scene3d.roughness_base, d, 0.0, 1.0, 2)
            }
            Nudge::WorldFromBg => p.scene3d.world_bg = p.palette.bg.clone(),
            Nudge::SetShader(preset) => {
                if preset == ShaderPreset::None && p.shader.is_none() {
                    // Already clean bypass.
                } else {
                    let mut sh = p.shader_effective();
                    sh.preset = preset;
                    p.shader = Some(sh);
                }
            }
            Nudge::ShaderIntensity(d) => {
                let mut sh = p.shader_effective();
                sh.intensity = step_number(&sh.intensity, d, 0.0, 1.0, 2);
                p.shader = Some(sh);
            }
            Nudge::ShaderScale(d) => {
                let mut sh = p.shader_effective();
                sh.scale = step_number(&sh.scale, d, 0.25, 4.0, 2);
                p.shader = Some(sh);
            }
            Nudge::ShaderAnimateToggle => {
                let mut sh = p.shader_effective();
                sh.animate = !sh.animate;
                p.shader = Some(sh);
            }
            Nudge::ShaderTintFromAccent => {
                let mut sh = p.shader_effective();
                sh.tint = p.palette.accent.clone();
                p.shader = Some(sh);
            }
        }
        p
    }

    /// The motion tokens as a damped harmonic oscillator (mass 1): (ω rad/s, ζ).
    pub fn spring_omega_zeta(&self) -> (f64, f64) {
        let k = num(&self.motion.spring_stiffness).max(1.0);
        let c = num(&self.motion.spring_damping).max(0.01);
        let w = k.sqrt();
        (w, c / (2.0 * w))
    }
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn fixtures() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures")
    }

    fn golden(name: &str) -> String {
        fs::read_to_string(fixtures().join("golden").join(name)).unwrap().replace("\r\n", "\n")
    }

    #[test]
    fn default_pack_is_style_py_default_and_valid() {
        let mut file = StylePack::load(&fixtures().join("series/style.json")).unwrap();
        let mut d = editorial_warm();
        d.id = "human-readable".into();
        d.name = "Human Readable".into();
        // Atomic's bundled preset intentionally replaces the legacy DM Sans default with Source Sans 3.
        assert_eq!(d.typography.display.family, "Source Sans 3");
        assert_eq!(d.typography.body.family, "Source Sans 3");
        file.typography = d.typography.clone();
        assert_eq!(file, d, "editorial_warm() matches style.py DEFAULT_PACK structure & tokens");
        assert!(d.validate().is_empty(), "{:?}", d.validate());
    }

    #[test]
    fn presets_pass_wcag_aa() {
        for p in presets() {
            assert!(p.validate().is_empty(), "{}: {:?}", p.id, p.validate());
            assert_eq!(p.matching_preset().map(|i| presets()[i].id.clone()), Some(p.id.clone()));
        }
    }

    #[test]
    fn extends_resolves_by_deep_merge() {
        let p = StylePack::load(&fixtures().join("packet/style.json")).unwrap();
        assert_eq!(p.id, "human-readable-ep07");
        assert_eq!(p.palette.accent, "#7fd1b9", "child overrides one swatch");
        assert_eq!(p.palette.bg, "#11171c", "and inherits the rest");
        assert_eq!(p.motion.curve, Curve::Spring);
        assert_eq!(p.motion.spring_damping, int(18));
        assert_eq!(p.motion.spring_stiffness, int(260), "sibling key survives the merge");
        assert_eq!(p.scene3d.look, Look::Freestyle);
        assert_eq!(p.scene3d.freestyle_stroke_px, float(2.25));
        assert_eq!(p.scene3d.key_temp_k, int(4800));
        let g = p.guardrails.as_ref().unwrap();
        assert_eq!(g.notes.as_deref().unwrap(), ["No stock B-roll — séance footage only"]);
        assert_eq!(g.voice_policy.as_deref(), Some("1.5.1"));
        assert!(!p.extra.contains_key("extends"), "extends is dropped from the resolved pack");
    }

    #[test]
    fn extends_cycle_is_an_error() {
        let dir = std::env::temp_dir().join(format!("flatbed-style-cycle-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.json"), r#"{"schemaVersion":1,"extends":"b.json"}"#).unwrap();
        fs::write(dir.join("b.json"), r#"{"schemaVersion":1,"extends":"a.json"}"#).unwrap();
        let err = load_resolved(&dir.join("a.json")).unwrap_err();
        assert!(matches!(err, PackError::Cycle(_)), "{err}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn wcag_contrast_math() {
        let ratio = contrast_ratio([0, 0, 0], [255, 255, 255]);
        assert!((ratio - 21.0).abs() < 1e-9);
        assert!((contrast_ratio([0x77, 0x77, 0x77], [0xff, 0xff, 0xff]) - 4.478).abs() < 0.001);
        let d = editorial_warm();
        let c = d.contrast();
        // style.py check prints ink/bg=16.66:1, on_accent/accent=11.94:1.
        assert_eq!(format!("{:.2}", c[0].ratio), "16.66");
        assert_eq!(format!("{:.2}", c[2].ratio), "11.94");
        assert!(c.iter().all(ContrastCheck::passes));
    }

    #[test]
    fn wcag_failures_match_style_py_messages() {
        let p = StylePack::load(&fixtures().join("fail_contrast.json")).unwrap();
        assert_eq!(
            p.validate(),
            [
                "Contrast ink (#3a4148) on bg (#11171c) is 1.74:1 (< 4.5:1)",
                "Contrast ink (#3a4148) on surface (#1c242b) is 1.52:1 (< 4.5:1)",
                "Contrast muted (#1f272d) on bg (#11171c) is 1.19:1 (< 3.0:1)",
            ]
        );
        let c = p.contrast();
        assert!(!c[0].passes() && !c[1].passes() && c[2].passes() && !c[3].passes());
    }

    #[test]
    fn raea_and_baku_exports_match_style_py_byte_for_byte() {
        for name in ["series", "packet"] {
            let p = StylePack::load(&fixtures().join(name).join("style.json")).unwrap();
            assert_eq!(p.export_raea_props() + "\n", golden(&format!("{name}.raea.json")), "{name} RAEA");
            assert_eq!(p.export_baku_pack() + "\n", golden(&format!("{name}.baku.json")), "{name} Baku");
        }
    }

    #[test]
    fn packs_without_onboarding_or_banlist_serialize_byte_for_byte() {
        for name in ["series", "packet"] {
            let path = fixtures().join(name).join("style.json");
            let p = StylePack::load(&path).unwrap();
            assert!(p.onboarding.is_none(), "{name} has no onboarding");
            assert!(p.guardrails.as_ref().is_none_or(|g| g.anti_slop_banlist.is_none()));
            let json = serde_json::to_string(&p).unwrap();
            assert!(!json.contains("onboarding") && !json.contains("anti_slop_banlist"), "{json}");
            let back: StylePack = serde_json::from_str(&json).unwrap();
            assert_eq!(serde_json::to_string(&back).unwrap(), json, "{name} re-serializes identically");
            assert_eq!(p.export_raea_props() + "\n", golden(&format!("{name}.raea.json")), "{name} RAEA");
            assert_eq!(p.export_baku_pack() + "\n", golden(&format!("{name}.baku.json")), "{name} Baku");
        }
        let d = editorial_warm();
        let before = serde_json::to_string(&d).unwrap();
        let mut with_empty: Value = serde_json::to_value(&d).unwrap();
        // An explicitly absent slot stays absent on the way back out.
        with_empty.as_object_mut().unwrap().remove("onboarding");
        let back: StylePack = serde_json::from_value(with_empty).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), before);
    }

    #[test]
    fn onboarding_and_anti_slop_banlist_round_trip() {
        let src = serde_json::json!({
            "reference_seeds": [
                {"label": "Braun T3 dial", "source": "hardware catalog 1958", "kind": "hardware", "notes": "one orange"},
                {"label": "Swiss rail timetable", "source": "SBB print", "kind": "print"}
            ],
            "polarity_axes": {"density": 0.6, "material": -0.4, "chroma_temp": 0.2, "geometry_radius": -1.0, "type_voice": 0.8},
            "banned_defaults": {"fonts": ["Inter"], "phrases": ["seamless"], "patterns": ["hero+3-cards"], "max_accent_pct": 3.0},
            "future_key": true
        });
        let o: StyleOnboarding = serde_json::from_value(src.clone()).unwrap();
        assert_eq!(o.reference_seeds.len(), 2);
        assert_eq!(o.reference_seeds[1].notes, None);
        assert_eq!(o.polarity_axes.geometry_radius, Some(-1.0));
        assert_eq!(o.banned_defaults.max_accent_pct, Some(3.0));
        assert_eq!(serde_json::to_value(&o).unwrap(), src, "unknown keys survive");

        let camel: StyleOnboarding = serde_json::from_value(serde_json::json!({
            "polarityAxes": {"chromaTemp": 4.0, "typeVoice": -0.5},
            "bannedDefaults": {"maxAccentPct": 5.0}
        }))
        .unwrap();
        assert_eq!(camel.polarity_axes.clamped(), [None, None, Some(1.0), None, Some(-0.5)]);
        assert_eq!(camel.banned_defaults.max_accent_pct, Some(5.0));

        let banlist = serde_json::json!({
            "phrases": ["delve into", "elevate your"],
            "ui_patterns": ["gradient blob hero"],
            "fonts": ["Inter", "Geist"],
            "source_ticket": "de-claude-v1"
        });
        let b: AntiSlopBanlist = serde_json::from_value(banlist.clone()).unwrap();
        assert_eq!(serde_json::to_value(&b).unwrap(), banlist);

        let mut p = editorial_warm();
        p.onboarding = Some(o.clone());
        p.guardrails.as_mut().unwrap().anti_slop_banlist = Some(b.clone());
        let json = serde_json::to_string(&p).unwrap();
        let back: StylePack = serde_json::from_str(&json).unwrap();
        assert_eq!(back, p);
        assert!(back.extra.is_empty(), "onboarding parses into its typed slot, not extra");
        assert_eq!(back.banned_fonts(), ["inter", "geist"]);
        assert_eq!(back.banned_phrases(), ["seamless", "delve into", "elevate your"]);
    }

    #[test]
    fn exports_are_deterministic() {
        let p = studio_slate();
        assert_eq!(p.export_raea_props(), p.clone().export_raea_props());
        assert_eq!(p.export_baku_pack(), p.export_baku_pack());
    }

    #[test]
    fn linear_rgba_rounds_like_python() {
        assert_eq!(hex_to_linear_rgba("#11171c"), [0.00561, 0.00857, 0.01161, 1.0]);
        assert_eq!(hex_to_linear_rgba("#ffffff"), [1.0, 1.0, 1.0, 1.0]);
        assert_eq!(hex_to_linear_rgba("#000000"), [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn save_round_trips_and_child_saves_only_its_overrides() {
        let dir = std::env::temp_dir().join(format!("flatbed-style-save-{}", std::process::id()));
        let series = dir.join("series/style.json");
        let packet = dir.join("packet/style.json");
        fs::create_dir_all(packet.parent().unwrap()).unwrap();
        fs::create_dir_all(series.parent().unwrap()).unwrap();
        fs::copy(fixtures().join("series/style.json"), &series).unwrap();
        fs::copy(fixtures().join("packet/style.json"), &packet).unwrap();

        // A complete pack saves exactly as style.py init writes it.
        let doc = Document::open(&series).unwrap();
        let original = fs::read_to_string(&series).unwrap().replace("\r\n", "\n");
        assert_eq!(doc.file_text(), original);
        doc.save().unwrap();
        assert_eq!(StylePack::load(&series).unwrap(), doc.pack);

        // A child pack keeps `extends` and writes only what differs from its parent.
        let mut child = Document::open(&packet).unwrap();
        child.pack = child.pack.nudged(Nudge::SetLook(Look::Pixel));
        child.save().unwrap();
        let written: Map<String, Value> = serde_json::from_str(&fs::read_to_string(&packet).unwrap()).unwrap();
        assert_eq!(written["extends"], "../series/style.json");
        assert_eq!(written["scene3d"]["look"], "pixel");
        assert_eq!(written["scene3d"]["freestyle_stroke_px"], 2.25);
        assert!(written["scene3d"].get("key_temp_k").is_none(), "inherited keys stay inherited");
        assert!(written.get("typography").is_none());
        assert_eq!(StylePack::load(&packet).unwrap(), child.pack, "re-resolves to the edited pack");
        assert!(
            fs::read_dir(packet.parent().unwrap())
                .unwrap()
                .all(|e| { !e.unwrap().file_name().to_string_lossy().ends_with(".tmp") })
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn nudges_touch_only_their_token() {
        let base = editorial_warm();
        let n = base.nudged(Nudge::Swatch("accent", 1));
        assert_eq!(n.palette.accent, "#b4441f");
        assert_eq!(Palette { accent: base.palette.accent.clone(), ..n.palette.clone() }, base.palette);
        assert_eq!(base.nudged(Nudge::Swatch("accent", -1)).palette.accent, "#ff8fb1", "wraps");

        let lighter = base.nudged(Nudge::Lightness("bg", 0.05));
        assert!(rel_luminance(lighter.palette.rgb("bg")) > rel_luminance(base.palette.rgb("bg")));
        let warmer = base.nudged(Nudge::Warmth("surface", 0.02));
        let (w, b) = (warmer.palette.rgb("surface"), base.palette.rgb("surface"));
        assert!(w[0] >= b[0] && w[2] < b[2], "warmer is redder and less blue: {w:?} vs {b:?}");

        let f = base.nudged(Nudge::FontPairing(1));
        assert_eq!(
            (f.typography.display.family.as_str(), f.typography.body.family.as_str()),
            ("Fraunces", "Source Sans 3")
        );
        assert_eq!(f.typography.display.size_px, base.typography.display.size_px);

        let g = base.nudged(Nudge::Grain(0.01));
        assert_eq!(g.layout.grain_opacity, float(0.05), "no float dust");
        assert_eq!(base.nudged(Nudge::Grain(1.0)).layout.grain_opacity, float(0.25), "clamped to schema");
        assert_eq!(base.nudged(Nudge::Radius(4)).layout.radius_px, int(12), "ints stay ints");

        let s = base.nudged(Nudge::Stiffness(20)).nudged(Nudge::Damping(-2));
        assert_eq!((s.motion.spring_stiffness.clone(), s.motion.spring_damping.clone()), (int(280), int(22)));
        assert_eq!(base.nudged(Nudge::SetLook(Look::Cartoon)).scene3d.look, Look::Cartoon);
        assert_eq!(base.nudged(Nudge::FreestyleStroke(0.25)).scene3d.freestyle_stroke_px, float(1.75));
        assert_eq!(base.nudged(Nudge::SetCurve(Curve::Spring)).motion.curve, Curve::Spring);

        let scaled = base.nudged(Nudge::TypeScale(1));
        assert_eq!(scaled.typography.display.size_px, int(102));
        assert!(scaled.validate().is_empty());
    }

    #[test]
    fn preset_switch_keeps_identity() {
        let mut mine = editorial_warm();
        mine.id = "ghosted".into();
        mine.name = "Ghosted".into();
        let swapped = mine.with_preset_tokens(&paper_daylight());
        assert_eq!((swapped.id.as_str(), swapped.name.as_str()), ("ghosted", "Ghosted"));
        assert_eq!(swapped.palette, paper_daylight().palette);
        assert_eq!(swapped.matching_preset(), Some(1));
    }

    #[test]
    fn python_json_escapes_non_ascii() {
        assert_eq!(python_json(&"séance — 😀"), r#""s\u00e9ance \u2014 \ud83d\ude00""#);
    }

    #[test]
    fn de_claude_preset_populates_anti_slop_fields_and_integrates_with_style_pack() {
        let preset = AntiSlopBanlist::de_claude_preset();
        assert_eq!(
            preset.fonts,
            [
                "Inter",
                "Roboto",
                "Arial",
                "Space Grotesk",
                "Instrument Serif",
                "Instrument Sans",
                "DM Sans",
                "Geist",
            ]
        );
        assert_eq!(
            preset.phrases,
            [
                "you're absolutely right",
                "that's not nothing",
                "load-bearing",
                "doing heavy work",
                "doing a lot of work",
                "worth sitting with",
                "here's the kicker",
                "here's the thing",
                "two things can be true at once",
                "i should be upfront",
                "let me be honest",
                "let me be clear",
                "quietly becoming",
                "that tracks",
                "gently push back",
            ]
        );
        assert_eq!(
            preset.ui_patterns,
            [
                "purple-indigo-gradient",
                "cards-in-cards",
                "backdrop-blur-grid",
                "pill-badge-over-h1",
                "emoji-icon-grid",
                "fake-counters",
            ]
        );
        assert_eq!(preset.source_ticket.as_deref(), Some("de-claude-v1"));
        assert!(preset.extra.is_empty());

        let mut p = editorial_warm();
        p.guardrails.as_mut().unwrap().anti_slop_banlist = Some(preset.clone());
        assert_eq!(
            p.banned_fonts(),
            [
                "inter",
                "roboto",
                "arial",
                "space grotesk",
                "instrument serif",
                "instrument sans",
                "dm sans",
                "geist",
            ]
        );
        let phrases = p.banned_phrases();
        assert_eq!(phrases.len(), 15);
        assert!(phrases.contains(&"you're absolutely right".to_owned()));
        assert!(phrases.contains(&"load-bearing".to_owned()));
        assert!(phrases.contains(&"gently push back".to_owned()));
    }

    #[test]
    fn atomic_write_concurrent_threads_do_not_collide() {
        let dir = std::env::temp_dir().join(format!("atomic-write-conc-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("shared.json");

        std::thread::scope(|scope| {
            for tid in 0..8usize {
                let p = target.clone();
                scope.spawn(move || {
                    for iter in 0..12usize {
                        let payload = format!(r#"{{"tid":{tid},"iter":{iter}}}"#);
                        atomic_write(&p, payload.as_bytes()).unwrap();
                    }
                });
            }
        });

        let final_text = fs::read_to_string(&target).unwrap();
        let parsed: serde_json::Value = serde_json::from_str(&final_text).unwrap();
        assert!(parsed.get("tid").is_some() && parsed.get("iter").is_some());

        // No leftover .tmp files in the directory.
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");

        let _ = fs::remove_dir_all(&dir);
    }
}
