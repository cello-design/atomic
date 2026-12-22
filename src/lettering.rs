//! Vector lettering for Atomic canvas nodes.
//!
//! Shapes multi-line text using `parley` against a closed, per-thread `fontique` collection
//! containing only the bundled static fonts for `pack::FONT_PAIRINGS` (`system_fonts: false`),
//! extracts variable glyph outlines via `skrifa`, aligns the visual bounding box top-left to
//! `(0, 0)` in Y-down canvas coordinates, and serializes to an SVG `d` path string.

use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use kurbo::{Affine, BezPath, PathEl, Point, Shape, Vec2};
use parley::fontique::{Blob, Collection, CollectionOptions, FontInfoOverride, SourceCache};
use parley::{
    Alignment, AlignmentOptions, FontContext, FontFamily, FontFamilyName, FontVariation,
    FontVariations, FontWeight, Layout, LayoutContext, LineHeight, PositionedLayoutItem,
    StyleProperty,
};
use serde::{Deserialize, Serialize};
use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::{
    DrawSettings, Engine as HintingEngine, HintingInstance, HintingOptions, OutlinePen,
    SmoothMode, Target as HintingTarget,
};
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::pack::{REQUIRED_TYPE_ROLES, StylePack, num};

/// Maximum UTF-8 byte length accepted for `Text::content`.
pub(crate) const MAX_CONTENT_BYTES: usize = 1024;
/// Maximum `kurbo::PathEl` count collected across all outlined glyphs.
const MAX_PATH_ELEMENTS: usize = 131_072;
/// Maximum byte length of the serialized SVG `d` path string.
const MAX_SVG_BYTES: usize = 2 * 1024 * 1024;
/// Maximum font size in pixels accepted from a style pack role.
const MAX_FONT_SIZE_PX: f32 = 2048.0;

/// All ten `pack::FONT_PAIRINGS` families bundled statically (no system font discovery).
const BUNDLED_FONTS: &[(&str, &[u8])] = &[
    (
        "DM Sans",
        include_bytes!("../assets/fonts/dmsans/DMSans[opsz,wght].ttf"),
    ),
    (
        "Fraunces",
        include_bytes!("../assets/fonts/fraunces/Fraunces[SOFT,WONK,opsz,wght].ttf"),
    ),
    (
        "IBM Plex Mono",
        include_bytes!("../assets/fonts/ibmplexmono/IBMPlexMono-Regular.ttf"),
    ),
    (
        "IBM Plex Mono",
        include_bytes!("../assets/fonts/ibmplexmono/IBMPlexMono-Medium.ttf"),
    ),
    (
        "IBM Plex Mono",
        include_bytes!("../assets/fonts/ibmplexmono/IBMPlexMono-Bold.ttf"),
    ),
    (
        "Inter",
        include_bytes!("../assets/fonts/inter/Inter[opsz,wght].ttf"),
    ),
    (
        "JetBrains Mono",
        include_bytes!("../assets/fonts/jetbrainsmono/JetBrainsMono[wght].ttf"),
    ),
    (
        "Source Code Pro",
        include_bytes!("../assets/fonts/sourcecodepro/SourceCodePro[wght].ttf"),
    ),
    (
        "Source Sans 3",
        include_bytes!("../assets/fonts/sourcesans3/SourceSans3[wght].ttf"),
    ),
    (
        "Source Serif 4",
        include_bytes!("../assets/fonts/sourceserif4/SourceSerif4[opsz,wght].ttf"),
    ),
    (
        "Space Grotesk",
        include_bytes!("../assets/fonts/spacegrotesk/SpaceGrotesk[wght].ttf"),
    ),
    (
        "Space Mono",
        include_bytes!("../assets/fonts/spacemono/SpaceMono-Regular.ttf"),
    ),
    (
        "Space Mono",
        include_bytes!("../assets/fonts/spacemono/SpaceMono-Bold.ttf"),
    ),
];

/// Distinct bundled family names, for error messages and UI selectors.
pub(crate) const BUNDLED_FAMILIES: [&str; 10] = [
    "DM Sans",
    "Fraunces",
    "IBM Plex Mono",
    "Inter",
    "JetBrains Mono",
    "Source Code Pro",
    "Source Sans 3",
    "Source Serif 4",
    "Space Grotesk",
    "Space Mono",
];

/// Bundled families `pack` does not ban, comma-separated for messages.
pub(crate) fn allowed_bundled_families(pack: &StylePack) -> String {
    let banned = pack.banned_fonts();
    let allowed: Vec<&str> = BUNDLED_FAMILIES
        .into_iter()
        .filter(|f| !banned.contains(&f.to_lowercase()))
        .collect();
    if allowed.is_empty() { "none".into() } else { allowed.join(", ") }
}

pub(crate) fn rune_fonts() -> &'static [&'static [u8]] {
    static FONTS: std::sync::OnceLock<Vec<&'static [u8]>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| BUNDLED_FONTS.iter().map(|(_, bytes)| *bytes).collect())
}

struct ThreadContext {
    font_cx: FontContext,
    layout_cx: LayoutContext<()>,
    loaded_dirs: HashSet<PathBuf>,
    loaded_files: HashSet<PathBuf>,
}

impl ThreadContext {
    fn new() -> Self {
        let mut collection = Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        });
        for &(family, bytes) in BUNDLED_FONTS {
            collection.register_fonts(
                Blob::new(Arc::new(bytes)),
                Some(FontInfoOverride {
                    family_name: Some(family),
                    ..Default::default()
                }),
            );
        }
        Self {
            font_cx: FontContext {
                collection,
                source_cache: SourceCache::default(),
            },
            layout_cx: LayoutContext::new(),
            loaded_dirs: HashSet::new(),
            loaded_files: HashSet::new(),
        }
    }
}

/// Validates and registers raw TTF/OTF/TTC bytes into the current thread's lettering engine.
/// Returns the registered family name(s).
pub(crate) fn register_font_bytes(
    family_override: Option<&str>,
    bytes: Vec<u8>,
) -> Result<Vec<String>, String> {
    if bytes.is_empty() {
        return Err("Font file is empty".into());
    }
    FontRef::from_index(&bytes, 0)
        .map_err(|e| format!("Invalid TTF/OTF font data: {e}"))?;
    let override_name = family_override.map(str::trim).filter(|s| !s.is_empty());
    LETTERING_CX.with(|cell| {
        let mut cx = cell.borrow_mut();
        let regs = cx.font_cx.collection.register_fonts(
            Blob::new(Arc::new(bytes)),
            override_name.map(|name| FontInfoOverride {
                family_name: Some(name),
                ..Default::default()
            }),
        );
        if regs.is_empty() {
            return Err("Could not register any font faces from font file".into());
        }
        let mut names = Vec::new();
        for (fid, _) in regs {
            if let Some(name) = cx.font_cx.collection.family_name(fid)
                && !names.iter().any(|n| n == name)
            {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    })
}

const MAX_PROJECT_FONT_BYTES: u64 = 16 * 1024 * 1024;

/// Scans `<project>/fonts/*.{ttf,otf,ttc}` and registers any project-local custom fonts so
/// both MCP and desktop rendering resolve them identically.
pub(crate) fn register_project_fonts(root: &Path) {
    let fonts_dir = root.join("fonts");
    if crate::encoding::reject_symlink_chain(root, &fonts_dir).is_err() {
        return;
    }
    let Ok(dir_meta) = std::fs::symlink_metadata(&fonts_dir) else {
        return;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return;
    }
    let Ok(entries) = std::fs::read_dir(&fonts_dir) else {
        return;
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            std::fs::symlink_metadata(p)
                .is_ok_and(|m| !m.file_type().is_symlink() && m.is_file() && m.len() <= MAX_PROJECT_FONT_BYTES)
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|ext| {
                        ext.eq_ignore_ascii_case("ttf")
                            || ext.eq_ignore_ascii_case("otf")
                            || ext.eq_ignore_ascii_case("ttc")
                    })
        })
        .collect();
    files.sort();
    LETTERING_CX.with(|cell| {
        let mut cx = cell.borrow_mut();
        cx.loaded_dirs.insert(fonts_dir);
        for path in files {
            if !cx.loaded_files.insert(path.clone()) {
                continue;
            }
            if let Ok(bytes) = crate::encoding::read_file_bounded(&path, MAX_PROJECT_FONT_BYTES)
                && FontRef::from_index(&bytes, 0).is_ok()
            {
                let _ = cx
                    .font_cx
                    .collection
                    .register_fonts(Blob::new(Arc::new(bytes)), None);
            }
        }
    });
}

/// Returns true if `family` is a bundled font or a registered project-local font (`<project>/fonts/`).
pub(crate) fn has_font(family: &str) -> bool {
    let trimmed = family.trim();
    if trimmed.is_empty() {
        return false;
    }
    if BUNDLED_FAMILIES.contains(&trimmed) {
        return true;
    }
    LETTERING_CX.with(|cell| {
        let mut cx = cell.borrow_mut();
        cx.font_cx.collection.family_id(trimmed).is_some()
    })
}

thread_local! {
    static LETTERING_CX: RefCell<ThreadContext> = RefCell::new(ThreadContext::new());
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    #[serde(alias = "justified")]
    Justify,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TextVAlign {
    #[default]
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TextDecoration {
    #[default]
    None,
    Underline,
    Strike,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TextCase {
    #[default]
    None,
    Upper,
    Lower,
    Title,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum TextBoxMode {
    #[default]
    AutoWidth,
    AutoHeight,
    Fixed,
}

fn default_true() -> bool {
    true
}
fn is_true(v: &bool) -> bool {
    *v
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(crate) struct TextOverrides {
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub detached: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_px: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub optical_size: Option<f32>,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub auto_optical: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_height: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub letter_spacing: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paragraph_spacing: Option<f32>,
    #[serde(default)]
    pub align: TextAlign,
    #[serde(default)]
    pub valign: TextVAlign,
    #[serde(default)]
    pub decoration: TextDecoration,
    #[serde(default)]
    pub case: TextCase,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vertical_trim: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub truncate: bool,
    #[serde(default)]
    pub box_mode: TextBoxMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_width: Option<f32>,
}

impl Default for TextOverrides {
    fn default() -> Self {
        Self {
            detached: false,
            size_px: None,
            weight: None,
            optical_size: None,
            auto_optical: true,
            line_height: None,
            letter_spacing: None,
            paragraph_spacing: None,
            align: TextAlign::Left,
            valign: TextVAlign::Top,
            decoration: TextDecoration::None,
            case: TextCase::None,
            vertical_trim: false,
            truncate: false,
            box_mode: TextBoxMode::AutoWidth,
            max_width: None,
        }
    }
}

impl TextOverrides {
    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

pub(crate) fn transform_case(input: &str, case: TextCase) -> std::borrow::Cow<'_, str> {
    match case {
        TextCase::None => std::borrow::Cow::Borrowed(input),
        TextCase::Upper => std::borrow::Cow::Owned(input.to_uppercase()),
        TextCase::Lower => std::borrow::Cow::Owned(input.to_lowercase()),
        TextCase::Title => {
            let mut out = String::with_capacity(input.len());
            let mut cap_next = true;
            for ch in input.chars() {
                if ch.is_whitespace() || ch == '-' || ch == '/' {
                    cap_next = true;
                    out.push(ch);
                } else if cap_next {
                    for uc in ch.to_uppercase() {
                        out.push(uc);
                    }
                    cap_next = false;
                } else {
                    for lc in ch.to_lowercase() {
                        out.push(lc);
                    }
                }
            }
            std::borrow::Cow::Owned(out)
        }
    }
}

/// Canvas text specification backed by a `StylePack` typography role.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Text {
    pub content: String,
    pub role: String,
    /// A selection-only reference mix can override the face without rebinding the whole project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// Optional detached/custom typography overrides (Wave 11A).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub overrides: Option<TextOverrides>,
}

/// Replaces live `{token.<name>}` placeholders (e.g. `{token.accent}` -> `#FF4D2E`)
/// against `pack`, keeping brand-guide hex labels and token callouts live on `set_token`.
pub(crate) fn resolve_token_placeholders(content: &str, pack: &StylePack) -> String {
    if !content.contains("{token.") {
        return content.to_owned();
    }
    let mut out = String::with_capacity(content.len());
    let mut rest = content;
    while let Some(start) = rest.find("{token.") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 7..];
        let Some(end) = after.find('}') else {
            out.push_str(&rest[start..]);
            return out;
        };
        let key = after[..end].trim();
        let resolved: Option<String> = if let Some(hex) = pack.palette.get(key) {
            Some(hex.to_ascii_uppercase())
        } else if let Some(role) = key.strip_prefix("palette.").or_else(|| key.strip_prefix("color.")) {
            pack.palette.get(role).map(|h| h.to_ascii_uppercase())
        } else if let Some(sp) = key.strip_prefix("spacing.").or_else(|| key.strip_prefix("space.")) {
            pack.layout.extra.get(sp).and_then(|v| v.as_f64()).map(|n| format!("{n}px"))
        } else if let Some(lf) = key.strip_prefix("layout.") {
            match lf {
                "radius_px" | "radiusPx" => Some(format!("{}px", num(&pack.layout.radius_px))),
                "stroke_px" | "strokePx" => Some(format!("{}px", num(&pack.layout.stroke_px))),
                "pad_px" | "padPx" => Some(format!("{}px", num(&pack.layout.pad_px))),
                _ => pack.layout.extra.get(lf).map(|v| v.to_string()),
            }
        } else {
            None
        };
        if let Some(val) = resolved {
            out.push_str(&val);
        } else {
            out.push_str(&rest[start..start + 7 + end + 1]);
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Re-outlines any text node containing `{token.*}` placeholders against `pack`.
pub(crate) fn refresh_token_bound_text(scene: &mut crate::scene::Scene, pack: &StylePack) -> usize {
    let mut updated = 0usize;
    let ids: Vec<crate::scene::Id> = scene.order.clone();
    for id in ids {
        let Some(t) = scene.nodes.get(id).and_then(|n| n.text.clone()) else {
            continue;
        };
        if !t.content.contains("{token.") {
            continue;
        }
        if let Ok((d, tb)) = t.outline_with_box(pack)
            && let Some(n) = scene.nodes.get_mut(id)
        {
            n.d = d;
            n.text_box = Some(tb);
            updated += 1;
        }
    }
    updated
}

impl Text {
    pub(crate) fn is_bound(&self) -> bool {
        self.family.is_none()
            && self
                .overrides
                .as_ref()
                .is_none_or(|o| !o.detached && o.size_px.is_none() && o.weight.is_none() && o.line_height.is_none() && o.letter_spacing.is_none())
    }

    pub(crate) fn overrides_or_default(&self) -> TextOverrides {
        self.overrides.clone().unwrap_or_default()
    }

    pub(crate) fn set_overrides(&mut self, ov: TextOverrides) {
        if ov.is_default() {
            self.overrides = None;
        } else {
            self.overrides = Some(ov);
        }
    }

    /// Validates text content and typography role without shaping.
    pub(crate) fn validate(&self) -> Result<(), String> {
        if let Some(f) = self.family.as_deref()
            && !has_font(f)
        {
            return Err(format!(
                "Font '{}' is not bundled, installed, or in <project>/fonts/ (use register_font or copy the .ttf/.otf into fonts/)",
                f
            ));
        }
        if self.content.len() > MAX_CONTENT_BYTES {
            return Err(format!(
                "Text content exceeds {MAX_CONTENT_BYTES}-byte limit (got {} bytes)",
                self.content.len()
            ));
        }
        if self.content.trim().is_empty() {
            return Err("Text content must not be empty or whitespace-only".into());
        }
        if let Some(ch) = self
            .content
            .chars()
            .find(|&ch| ch.is_control() && ch != '\n' && ch != '\r')
        {
            return Err(format!(
                "Text content contains unsupported control character U+{:04X}",
                ch as u32
            ));
        }
        if !REQUIRED_TYPE_ROLES.contains(&self.role.as_str()) {
            return Err(format!(
                "Unknown typography role '{}' (expected one of: {})",
                self.role,
                REQUIRED_TYPE_ROLES.join(", ")
            ));
        }
        Ok(())
    }

    /// Shapes `self.content` using `pack.typography.role(&self.role)` plus any `TextOverrides`,
    /// returning an SVG `d` path.
    ///
    /// When `vertical_trim` is `false` (default), vertical coordinates stay in the font's line-box
    /// space (`0..layout.height()`), so baselines align across glyphs (`Starter` vs `$9/mo`) and
    /// button labels center optically. When `vertical_trim` is `true`, the ink bounding box top is
    /// shifted tightly to `y = 0`.
    pub(crate) fn outline(&self, pack: &StylePack) -> Result<String, String> {
        self.outline_with_box(pack).map(|(d, _)| d)
    }

    /// Shapes `self.content` and returns `(svg_d, [box_width, box_height])` for layout engines.
    pub(crate) fn outline_with_box(&self, pack: &StylePack) -> Result<(String, [f64; 2]), String> {
        self.validate()?;

        let type_role = pack.typography.role(&self.role).ok_or_else(|| {
            format!(
                "Unknown typography role '{}' (expected one of: {})",
                self.role,
                REQUIRED_TYPE_ROLES.join(", ")
            )
        })?;

        let ov = self.overrides_or_default();
        let family = self.family.as_deref().unwrap_or(&type_role.family).trim();
        if family.is_empty() {
            return Err(format!("typography.{} has an empty font family", self.role));
        }

        let size_px = ov.size_px.unwrap_or(num(&type_role.size_px) as f32);
        if !(size_px.is_finite() && size_px > 0.0 && size_px <= MAX_FONT_SIZE_PX) {
            return Err(format!(
                "typography.{}.size_px must be in (0, {MAX_FONT_SIZE_PX}] (got {size_px})",
                self.role
            ));
        }

        let weight = ov.weight.unwrap_or(num(&type_role.weight) as f32);
        if !(weight.is_finite() && (1.0..=1000.0).contains(&weight)) {
            return Err(format!(
                "typography.{}.weight must be in [1, 1000] (got {weight})",
                self.role
            ));
        }

        let line_height = ov.line_height.unwrap_or(num(&type_role.line_height) as f32);
        if !(line_height.is_finite() && line_height > 0.0) {
            return Err(format!(
                "typography.{}.line_height must be > 0 (got {line_height})",
                self.role
            ));
        }

        let tracking_em = ov.letter_spacing.unwrap_or(num(&type_role.tracking) as f32);
        if !tracking_em.is_finite() {
            return Err(format!(
                "typography.{}.tracking must be finite (got {tracking_em})",
                self.role
            ));
        }
        let letter_spacing_px = tracking_em * size_px;
        let resolved_content = resolve_token_placeholders(&self.content, pack);
        let cased_text = transform_case(&resolved_content, ov.case);
        let (shaped_text, geo_subs) = substitute_geometric_glyphs(&cased_text);
        // Bundled families tried, in order, for any character the primary family lacks.
        let stack: Vec<FontFamilyName<'_>> = std::iter::once(family)
            .chain(FALLBACK_FAMILIES.iter().copied().filter(|f| *f != family))
            .map(|f| FontFamilyName::Named(std::borrow::Cow::Borrowed(f)))
            .collect();
        let target_opsz = ov
            .optical_size
            .filter(|v| v.is_finite() && *v > 0.0)
            .or_else(|| ov.auto_optical.then_some(size_px));
        let opsz_var = target_opsz.map(|value| {
            [FontVariation {
                tag: parley::setting::Tag::new(b"opsz"),
                value,
            }]
        });
        let quantize_ui = size_px <= 28.0;

        LETTERING_CX.with(|cell| {
            let mut cx = cell.borrow_mut();
            if cx.font_cx.collection.family_id(family).is_none() {
                return Err(format!(
                    "Unsupported font family '{}' (not bundled or in <project>/fonts/; bundled families this project allows: {})",
                    family,
                    allowed_bundled_families(pack)
                ));
            }
            let ThreadContext { font_cx, layout_cx, .. } = &mut *cx;

            let mut builder = layout_cx.ranged_builder(font_cx, &shaped_text, 1.0, quantize_ui);
            builder.push_default(StyleProperty::FontFamily(FontFamily::from(stack.as_slice())));
            builder.push_default(StyleProperty::FontSize(size_px));
            builder.push_default(StyleProperty::FontWeight(FontWeight::new(weight)));
            if let Some(ref vars) = opsz_var {
                builder.push_default(StyleProperty::FontVariations(FontVariations::from(
                    vars.as_slice(),
                )));
            }
            builder.push_default(StyleProperty::LineHeight(LineHeight::FontSizeRelative(
                line_height,
            )));
            builder.push_default(StyleProperty::LetterSpacing(letter_spacing_px));

            let mut layout: Layout<()> = builder.build(&shaped_text);
            let max_advance = match ov.box_mode {
                TextBoxMode::AutoWidth => None,
                TextBoxMode::AutoHeight | TextBoxMode::Fixed => ov.max_width.filter(|w| *w >= 8.0),
            };
            layout.break_all_lines(max_advance);
            let parley_align = match ov.align {
                TextAlign::Left => Alignment::Start,
                TextAlign::Center => Alignment::Center,
                TextAlign::Right => Alignment::End,
                TextAlign::Justify => Alignment::Justify,
            };
            layout.align(parley_align, AlignmentOptions::default());

            let mut path = BezPath::new();
            let mut location: Vec<NormalizedCoord> = Vec::new();

            for line in layout.lines() {
                let metrics = line.metrics();
                let mut line_x0 = f64::INFINITY;
                let mut line_x1 = f64::NEG_INFINITY;
                for item in line.items() {
                    let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                        continue;
                    };
                    let run = glyph_run.run();
                    let font_data = run.font();
                    let font_ref = FontRef::from_index(font_data.data.data(), font_data.index)
                        .map_err(|e| format!("Failed to parse bundled font '{family}': {e}"))?;
                    let outlines = font_ref.outline_glyphs();

                    location.clear();
                    location.extend(
                        run.normalized_coords()
                            .iter()
                            .map(|c| NormalizedCoord::from_bits(c.to_bits())),
                    );
                    let run_size = Size::new(run.font_size());
                    let loc_ref = LocationRef::new(&location);
                    let hinter = (run.font_size() <= 28.0)
                        .then(|| {
                            HintingInstance::new(
                                &outlines,
                                run_size,
                                loc_ref,
                                HintingOptions {
                                    engine: HintingEngine::AutoFallback,
                                    target: HintingTarget::Smooth {
                                        mode: SmoothMode::Light,
                                        symmetric_rendering: true,
                                        preserve_linear_metrics: true,
                                    },
                                },
                            )
                            .ok()
                        })
                        .flatten();

                    for glyph in glyph_run.positioned_glyphs() {
                        if glyph.id == 0 {
                            let missing = shaped_text.get(run.text_range()).and_then(|slice| {
                                let charmap = font_ref.charmap();
                                slice
                                    .chars()
                                    .find(|&ch| !matches!(ch, '\n' | '\r') && charmap.map(ch).is_none())
                            });
                            return match missing {
                                Some(ch) => Err(format!(
                                    "Font '{family}' is missing glyph for '{ch}' (U+{:04X})",
                                    ch as u32
                                )),
                                None => Err(format!(
                                    "Font '{family}' is missing one or more glyphs for the requested text"
                                )),
                            };
                        }

                        let outline = outlines.get(GlyphId::new(glyph.id)).ok_or_else(|| {
                            format!(
                                "Font '{family}' has no vector outline for glyph id {}",
                                glyph.id
                            )
                        })?;

                        line_x0 = line_x0.min(f64::from(glyph.x));
                        line_x1 = line_x1.max(f64::from(glyph.x + glyph.advance));

                        let mut pen = GlyphPen {
                            path: &mut path,
                            origin_x: f64::from(glyph.x),
                            origin_y: f64::from(glyph.y),
                            overflowed: false,
                        };
                        let draw_settings = match &hinter {
                            Some(h) => DrawSettings::hinted(h, false),
                            None => DrawSettings::unhinted(run_size, loc_ref),
                        };
                        outline
                            .draw(draw_settings, &mut pen)
                            .map_err(|e| {
                                format!(
                                    "Failed to extract outline for glyph {} in '{family}': {e}",
                                    glyph.id
                                )
                            })?;
                        if pen.overflowed {
                            return Err(format!(
                                "Text outline exceeds maximum complexity ({MAX_PATH_ELEMENTS} path elements)"
                            ));
                        }
                    }
                    if !geo_subs.is_empty() {
                        let baseline = f64::from(glyph_run.baseline());
                        let mut cx = f64::from(glyph_run.offset());
                        for cluster in run.visual_clusters() {
                            let adv = f64::from(cluster.advance());
                            let start = cluster.text_range().start;
                            if let Some(&(_, ch)) = geo_subs.iter().find(|(b, _)| *b == start) {
                                draw_geometric_glyph(&mut path, ch, cx, adv, baseline, f64::from(size_px));
                                line_x0 = line_x0.min(cx);
                                line_x1 = line_x1.max(cx + adv);
                            }
                            cx += adv;
                        }
                    }
                }
                if line_x1 > line_x0 && ov.decoration != TextDecoration::None {
                    let thickness = (f64::from(size_px) * 0.065).clamp(1.0, 6.0);
                    let y = match ov.decoration {
                        TextDecoration::Underline => f64::from(metrics.baseline) + f64::from(size_px) * 0.14,
                        TextDecoration::Strike => f64::from(metrics.baseline) - f64::from(size_px) * 0.30,
                        TextDecoration::None => 0.0,
                    };
                    if path.elements().len() + 6 < MAX_PATH_ELEMENTS {
                        path.move_to(Point::new(line_x0, y));
                        path.line_to(Point::new(line_x1, y));
                        path.line_to(Point::new(line_x1, y + thickness));
                        path.line_to(Point::new(line_x0, y + thickness));
                        path.close_path();
                    }
                }
            }

            if path.elements().is_empty() {
                return Err("Text produced no visible glyph outlines".into());
            }

            let bbox = path.bounding_box();
            if !(bbox.x0.is_finite()
                && bbox.y0.is_finite()
                && bbox.x1.is_finite()
                && bbox.y1.is_finite())
            {
                return Err("Text outline produced non-finite coordinates".into());
            }

            let preserve_x_box = max_advance.is_some()
                && matches!(
                    ov.align,
                    TextAlign::Center | TextAlign::Right | TextAlign::Justify
                );
            let tx = if preserve_x_box { 0.0 } else { -bbox.x0 };
            let ty = if ov.vertical_trim { -bbox.y0 } else { 0.0 };
            path.apply_affine(Affine::translate(Vec2::new(tx, ty)));
            let box_w = if preserve_x_box {
                f64::from(max_advance.unwrap()).max(bbox.x1)
            } else {
                bbox.width()
            };
            let box_h = if ov.vertical_trim {
                bbox.height()
            } else {
                f64::from(layout.height()).max(bbox.y1)
            };
            let svg = bezpath_to_svg(&path, MAX_SVG_BYTES)?;
            Ok((svg, [box_w, box_h]))
        })
    }
}

/// Bundled families tried after the requested one when it lacks a character (UI symbols,
/// arrows, punctuation).
const FALLBACK_FAMILIES: [&str; 10] = [
    "Inter",
    "Source Sans 3",
    "JetBrains Mono",
    "IBM Plex Mono",
    "Source Code Pro",
    "DM Sans",
    "Space Grotesk",
    "Space Mono",
    "Source Serif 4",
    "Fraunces",
];

/// Small UI symbols drawn as geometry when no bundled font carries them.
const GEOMETRIC_GLYPHS: [char; 6] = ['\u{25BE}', '\u{25B8}', '\u{25B4}', '\u{25C2}', '\u{2713}', '\u{2715}'];

/// Placeholder shaped in place of a geometric glyph: EN SPACE, also 3 UTF-8 bytes, so byte
/// offsets stay aligned with the original text.
const GEOMETRIC_STANDIN: char = '\u{2002}';

fn bundled_font_covers(ch: char) -> bool {
    BUNDLED_FONTS.iter().any(|(_, bytes)| {
        FontRef::from_index(bytes, 0).is_ok_and(|f| f.charmap().map(ch).is_some())
    })
}

/// Swaps each geometric-fallback symbol no bundled font carries for [`GEOMETRIC_STANDIN`] and
/// records `(byte_offset, symbol)` so the outline pass can draw it.
fn substitute_geometric_glyphs(text: &str) -> (std::borrow::Cow<'_, str>, Vec<(usize, char)>) {
    let mut subs = Vec::new();
    for (i, ch) in text.char_indices() {
        if GEOMETRIC_GLYPHS.contains(&ch) && !bundled_font_covers(ch) {
            subs.push((i, ch));
        }
    }
    if subs.is_empty() {
        return (std::borrow::Cow::Borrowed(text), subs);
    }
    let replaced: String = text
        .char_indices()
        .map(|(i, ch)| if subs.iter().any(|(b, _)| *b == i) { GEOMETRIC_STANDIN } else { ch })
        .collect();
    (std::borrow::Cow::Owned(replaced), subs)
}

/// Draws a crisp vector stand-in for a small UI symbol in the cell `[x, x + advance]`, centred
/// on the x-height middle above `baseline` (Y-down coordinates).
fn draw_geometric_glyph(path: &mut BezPath, ch: char, x: f64, advance: f64, baseline: f64, size: f64) {
    let cx = x + advance / 2.0;
    let cy = baseline - size * 0.3;
    let h = size * 0.2;
    let poly = |path: &mut BezPath, pts: &[(f64, f64)]| {
        if path.elements().len() + pts.len() + 2 >= MAX_PATH_ELEMENTS {
            return;
        }
        path.move_to(Point::new(pts[0].0, pts[0].1));
        for p in &pts[1..] {
            path.line_to(Point::new(p.0, p.1));
        }
        path.close_path();
    };
    match ch {
        '\u{25BE}' => poly(path, &[(cx - h, cy - h * 0.55), (cx + h, cy - h * 0.55), (cx, cy + h * 0.75)]),
        '\u{25B4}' => poly(path, &[(cx - h, cy + h * 0.55), (cx, cy - h * 0.75), (cx + h, cy + h * 0.55)]),
        '\u{25B8}' => poly(path, &[(cx - h * 0.55, cy - h), (cx + h * 0.75, cy), (cx - h * 0.55, cy + h)]),
        '\u{25C2}' => poly(path, &[(cx + h * 0.55, cy - h), (cx + h * 0.55, cy + h), (cx - h * 0.75, cy)]),
        '\u{2713}' => {
            // Thick polyline a-b-c outlined as one polygon with a mitred elbow.
            let w = size * 0.045;
            let a = Vec2::new(cx - size * 0.3, cy);
            let b = Vec2::new(cx - size * 0.08, cy + size * 0.22);
            let c = Vec2::new(cx + size * 0.32, cy - size * 0.26);
            let n1 = (b - a).normalize().turn_90();
            let n2 = (c - b).normalize().turn_90();
            let m = (n1 + n2).normalize();
            let miter = m * (w / m.dot(n1).max(0.3));
            let pts = [a + n1 * w, b + miter, c + n2 * w, c - n2 * w, b - miter, a - n1 * w];
            poly(path, &pts.map(|p| (p.x, p.y)));
        }
        '\u{2715}' => {
            // A plus sign rotated 45 degrees, as a single 12-point outline.
            let l = size * 0.3;
            let w = size * 0.045;
            let plus = [
                (-w, -l), (w, -l), (w, -w), (l, -w), (l, w), (w, w),
                (w, l), (-w, l), (-w, w), (-l, w), (-l, -w), (-w, -w),
            ];
            let (sn, cs) = std::f64::consts::FRAC_PI_4.sin_cos();
            let pts = plus.map(|(px, py)| (cx + px * cs - py * sn, cy + px * sn + py * cs));
            poly(path, &pts);
        }
        _ => {}
    }
}

struct GlyphPen<'a> {
    path: &'a mut BezPath,
    origin_x: f64,
    origin_y: f64,
    overflowed: bool,
}

impl GlyphPen<'_> {
    #[inline]
    fn pt(&self, x: f32, y: f32) -> Point {
        // skrifa emits Y-up coordinates at font_size px; Parley positioned_glyphs are Y-down.
        Point::new(self.origin_x + f64::from(x), self.origin_y - f64::from(y))
    }

    #[inline]
    fn allow_push(&mut self) -> bool {
        if self.path.elements().len() >= MAX_PATH_ELEMENTS {
            self.overflowed = true;
            false
        } else {
            true
        }
    }
}

impl OutlinePen for GlyphPen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        if self.allow_push() {
            self.path.move_to(self.pt(x, y));
        }
    }

    fn line_to(&mut self, x: f32, y: f32) {
        if self.allow_push() {
            self.path.line_to(self.pt(x, y));
        }
    }

    fn quad_to(&mut self, cx0: f32, cy0: f32, x: f32, y: f32) {
        if self.allow_push() {
            self.path.quad_to(self.pt(cx0, cy0), self.pt(x, y));
        }
    }

    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        if self.allow_push() {
            self.path
                .curve_to(self.pt(cx0, cy0), self.pt(cx1, cy1), self.pt(x, y));
        }
    }

    fn close(&mut self) {
        if self.allow_push() {
            self.path.close_path();
        }
    }
}

fn push_coord(out: &mut String, v: f64) {
    let r = (v * 1000.0).round() / 1000.0;
    let r = if r == 0.0 { 0.0 } else { r };
    let start = out.len();
    let _ = write!(out, "{r:.3}");
    if out[start..].contains('.') {
        while out.ends_with('0') {
            out.pop();
        }
        if out.ends_with('.') {
            out.pop();
        }
    }
}

fn push_point(out: &mut String, p: Point) {
    push_coord(out, p.x);
    out.push(',');
    push_coord(out, p.y);
}

fn bezpath_to_svg(path: &BezPath, max_bytes: usize) -> Result<String, String> {
    let mut out = String::with_capacity((path.elements().len() * 16).min(max_bytes));
    for (i, el) in path.elements().iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        match *el {
            PathEl::MoveTo(p) => {
                out.push('M');
                push_point(&mut out, p);
            }
            PathEl::LineTo(p) => {
                out.push('L');
                push_point(&mut out, p);
            }
            PathEl::QuadTo(p1, p2) => {
                out.push('Q');
                push_point(&mut out, p1);
                out.push(' ');
                push_point(&mut out, p2);
            }
            PathEl::CurveTo(p1, p2, p3) => {
                out.push('C');
                push_point(&mut out, p1);
                out.push(' ');
                push_point(&mut out, p2);
                out.push(' ');
                push_point(&mut out, p3);
            }
            PathEl::ClosePath => out.push('Z'),
        }
        if out.len() > max_bytes {
            return Err(format!(
                "Text SVG path exceeds {max_bytes}-byte output limit"
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{FONT_PAIRINGS, editorial_warm, float, int};

    fn text(content: &str, role: &str) -> Text {
        Text {
            content: content.into(),
            role: role.into(),
            family: None,
                overrides: None,
        }
    }

    #[test]
    fn validate_checks_roles_bounds_and_controls() {
        for role in REQUIRED_TYPE_ROLES {
            assert!(text("Atomic", role).validate().is_ok(), "role {role}");
        }
        assert!(text("Line 1\nLine 2", "body").validate().is_ok());
        assert!(
            text(&"a".repeat(MAX_CONTENT_BYTES), "body")
                .validate()
                .is_ok()
        );

        assert!(text("", "body").validate().is_err());
        assert!(text("   \n\r  ", "body").validate().is_err());
        assert!(
            text(&"a".repeat(MAX_CONTENT_BYTES + 1), "body")
                .validate()
                .is_err()
        );
        assert!(text("bad\0nul", "body").validate().is_err());
        assert!(text("bad\tcontrol", "body").validate().is_err());
        assert!(text("Atomic", "subtitle").validate().is_err());
    }

    #[test]
    fn serde_round_trip() {
        let original = text("Hello\nWorld", "display");
        let json = serde_json::to_string(&original).expect("serialize");
        let parsed: Text = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(parsed, original);
    }

    #[test]
    fn all_roles_and_all_font_pairings_outline_aligned_at_origin() {
        for &(display, body, mono) in &FONT_PAIRINGS {
            let mut pack = editorial_warm();
            pack.typography.display.family = display.into();
            pack.typography.headline.family = display.into();
            pack.typography.lower_third.family = body.into();
            pack.typography.body.family = body.into();
            pack.typography.caption.family = body.into();
            pack.typography.mono.family = mono.into();

            for role in REQUIRED_TYPE_ROLES {
                let (d, [bw, bh]) = text("WAVE fi 0123", role)
                    .outline_with_box(&pack)
                    .unwrap_or_else(|e| {
                        panic!("failed for ({display}, {body}, {mono}) / {role}: {e}")
                    });
                let parsed = BezPath::from_svg(&d).expect("valid SVG path");
                assert!(!parsed.elements().is_empty());
                let bbox = parsed.bounding_box();
                assert!(
                    bbox.x0.abs() < 0.01 && bbox.y0 >= -0.01 && bbox.y1 <= bh + 1.0,
                    "line-box bounds expected in (0, 0..{bh}): {bbox:?}"
                );
                assert!(
                    bw > 0.0 && bh > 0.0 && bbox.width() > 0.0 && bbox.height() > 0.0,
                    "non-empty Y-down bbox expected: {bbox:?}"
                );

                // With vertical_trim: true, tight ink top-left aligns to (0, 0).
                let mut trimmed = text("WAVE fi 0123", role);
                let mut ov = TextOverrides::default();
                ov.vertical_trim = true;
                trimmed.set_overrides(ov);
                let td = trimmed.outline(&pack).unwrap();
                let tbb = BezPath::from_svg(&td).unwrap().bounding_box();
                assert!(
                    tbb.x0.abs() < 0.01 && tbb.y0.abs() < 0.01,
                    "vertical_trim top-left not aligned to (0,0): {tbb:?}"
                );
            }
        }
    }

    #[test]
    fn size_weight_tracking_and_multiline_affect_geometry() {
        let mut pack = editorial_warm();
        pack.typography.body.family = "Inter".into();
        pack.typography.body.size_px = int(32);
        pack.typography.body.weight = int(400);
        pack.typography.body.tracking = float(0.0);
        pack.typography.body.line_height = float(1.2);

        let base_d = text("Hello", "body").outline(&pack).expect("base");
        let base_bb = BezPath::from_svg(&base_d).unwrap().bounding_box();

        // Larger size increases both width and height.
        let mut big = pack.clone();
        big.typography.body.size_px = int(64);
        let big_bb = BezPath::from_svg(&text("Hello", "body").outline(&big).unwrap())
            .unwrap()
            .bounding_box();
        assert!(big_bb.width() > base_bb.width() * 1.8);
        assert!(big_bb.height() > base_bb.height() * 1.8);

        // Variable font weight changes the extracted glyph outlines.
        let mut heavy = pack.clone();
        heavy.typography.body.weight = int(800);
        let heavy_d = text("Hello", "body").outline(&heavy).unwrap();
        assert_ne!(heavy_d, base_d, "variable wght axis must change outlines");

        // Tracking (em -> px) widens the layout.
        let mut tracked = pack.clone();
        tracked.typography.body.tracking = float(0.2);
        let tracked_bb = BezPath::from_svg(&text("Hello", "body").outline(&tracked).unwrap())
            .unwrap()
            .bounding_box();
        assert!(
            tracked_bb.width() > base_bb.width() + 20.0,
            "tracking should widen text: {tracked_bb:?} vs {base_bb:?}"
        );

        // Multi-line text grows vertically and responds to line_height factor.
        let two_tight = BezPath::from_svg(&text("Line 1\nLine 2", "body").outline(&pack).unwrap())
            .unwrap()
            .bounding_box();
        assert!(two_tight.height() > base_bb.height() * 1.5);

        let mut loose = pack.clone();
        loose.typography.body.line_height = float(2.0);
        let two_loose = BezPath::from_svg(&text("Line 1\nLine 2", "body").outline(&loose).unwrap())
            .unwrap()
            .bounding_box();
        assert!(
            two_loose.height() > two_tight.height() + 15.0,
            "larger line_height must increase multi-line height: {two_loose:?} vs {two_tight:?}"
        );
    }

    #[test]
    fn rejects_unsupported_font_and_missing_glyphs() {
        let mut bad_font = editorial_warm();
        bad_font.typography.display.family = "Comic Sans MS".into();
        let err = text("Hello", "display").outline(&bad_font).unwrap_err();
        assert!(err.contains("Comic Sans MS"), "unexpected error: {err}");
        assert!(err.contains("DM Sans, Fraunces") && err.contains("Inter"), "nothing banned: {err}");

        // Only families the project allows are offered.
        bad_font.guardrails.get_or_insert_with(Default::default).anti_slop_banlist =
            Some(crate::pack::default_starter_anti_slop_banlist());
        let err = text("Hello", "display").outline(&bad_font).unwrap_err();
        assert!(
            err.contains("this project allows: Fraunces, IBM Plex Mono, JetBrains Mono, Source Code Pro, Source Sans 3, Source Serif 4, Space Mono)"),
            "unexpected error: {err}"
        );

        let pack = editorial_warm();
        let emoji_err = text("Hello 😀", "display").outline(&pack).unwrap_err();
        assert!(
            emoji_err.contains("missing glyph"),
            "unexpected error: {emoji_err}"
        );

        let cjk_err = text("漢字", "body").outline(&pack).unwrap_err();
        assert!(
            cjk_err.contains("missing glyph"),
            "unexpected error: {cjk_err}"
        );
    }

    #[test]
    fn ui_symbols_fall_back_to_bundled_fonts_or_geometry() {
        let mut pack = editorial_warm();
        pack.typography.body.family = "Inter".into();
        for content in [
            "Export \u{25BE}",
            "Next \u{25B8}",
            "\u{25C2} Back",
            "Up \u{25B4}",
            "Saved \u{2713}",
            "Close \u{2715}",
            "\u{2318}K \u{2325} \u{21E7} \u{21A9}",
            "A \u{2022} B \u{00B7} C \u{2190} \u{2192} \u{2191} \u{2193} \u{00D7} \u{2026} \u{2014} \u{2013}",
        ] {
            let d = text(content, "body")
                .outline(&pack)
                .unwrap_or_else(|e| panic!("'{content}' should outline in Inter: {e}"));
            assert!(!d.is_empty());
        }
        let with = text("Export \u{25BE}", "body").outline_with_box(&pack).unwrap();
        let without = text("Export", "body").outline_with_box(&pack).unwrap();
        assert!(with.1[0] > without.1[0], "the caret must add visible width");
        assert!(with.0.len() > without.0.len(), "the caret must add geometry");

        // The geometric stand-ins draw closed, finite shapes inside their cell.
        for ch in GEOMETRIC_GLYPHS {
            let mut p = BezPath::new();
            draw_geometric_glyph(&mut p, ch, 10.0, 8.0, 20.0, 16.0);
            let bb = p.bounding_box();
            assert!(!p.elements().is_empty() && bb.width() > 0.0 && bb.height() > 0.0, "{ch}");
            assert!(bb.x0 >= 8.0 && bb.x1 <= 20.0 && bb.y1 <= 20.0, "{ch} {bb:?}");
        }
        let (swapped, subs) = substitute_geometric_glyphs("Export \u{25BE}");
        if subs.is_empty() {
            assert_eq!(swapped, "Export \u{25BE}");
        } else {
            assert_eq!(subs, vec![(7, '\u{25BE}')]);
            assert_eq!(swapped.len(), "Export \u{25BE}".len());
        }
    }

    #[test]
    fn rejects_invalid_role_metrics() {
        let mut pack = editorial_warm();
        pack.typography.body.size_px = int(0);
        assert!(text("Hi", "body").outline(&pack).is_err());

        let mut pack = editorial_warm();
        pack.typography.body.weight = int(1200);
        assert!(text("Hi", "body").outline(&pack).is_err());

        let mut pack = editorial_warm();
        pack.typography.body.line_height = float(0.0);
        assert!(text("Hi", "body").outline(&pack).is_err());
    }

    #[test]
    fn repeated_calls_use_cache_and_are_deterministic() {
        let pack = editorial_warm();
        let a = text("Deterministic", "headline").outline(&pack).unwrap();
        let b = text("Deterministic", "headline").outline(&pack).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn text_overrides_bound_detached_case_and_decoration() {
        let pack = editorial_warm();
        let mut t = text("atomic studio", "body");
        assert!(t.is_bound());
        let base_svg = t.outline(&pack).unwrap();

        let mut ov = TextOverrides::default();
        ov.detached = true;
        ov.size_px = Some(32.0);
        ov.weight = Some(700.0);
        ov.case = TextCase::Upper;
        ov.decoration = TextDecoration::Underline;
        t.set_overrides(ov);
        assert!(!t.is_bound());
        let styled_svg = t.outline(&pack).unwrap();
        assert_ne!(base_svg, styled_svg);

        // Round-trip JSON preserves overrides cleanly.
        let json = serde_json::to_string(&t).unwrap();
        let decoded: Text = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded, t);
    }

    #[test]
    fn default_line_box_preserves_shared_baseline_and_optical_size() {
        let mut pack = editorial_warm();
        pack.typography.body.family = "Inter".into();
        pack.typography.body.size_px = int(18);
        pack.typography.body.weight = int(600);
        pack.typography.body.line_height = float(1.35);

        let (starter_d, [_, starter_h]) = text("Starter", "body").outline_with_box(&pack).unwrap();
        let (price_d, [_, price_h]) = text("$9/mo", "body").outline_with_box(&pack).unwrap();
        assert!(
            (starter_h - price_h).abs() < 0.05,
            "same font/size must share line-box height: {starter_h} vs {price_h}"
        );
        // Bottom of cap letter 'S' in Starter and '9'/'m'/'o' baseline sit at the same y,
        // whereas '$' extends slightly above Starter's cap-top rather than shifting the baseline down.
        let s_bb = BezPath::from_svg(&starter_d).unwrap().bounding_box();
        let p_bb = BezPath::from_svg(&price_d).unwrap().bounding_box();
        assert!(
            p_bb.y0 < s_bb.y0,
            "$ top stem should rise slightly above cap height instead of pinning to y=0: price={p_bb:?} starter={s_bb:?}"
        );

        // Optical size variation changes Inter display geometry vs opsz=14.
        let mut t14 = text("ORBIT", "display");
        t14.family = Some("Inter".into());
        let mut ov14 = TextOverrides::default();
        ov14.size_px = Some(96.0);
        ov14.optical_size = Some(14.0);
        t14.set_overrides(ov14);

        let mut t32 = text("ORBIT", "display");
        t32.family = Some("Inter".into());
        let mut ov32 = TextOverrides::default();
        ov32.size_px = Some(96.0);
        ov32.optical_size = Some(32.0);
        t32.set_overrides(ov32);

        assert_ne!(
            t14.outline(&pack).unwrap(),
            t32.outline(&pack).unwrap(),
            "opsz axis must modulate Inter outlines"
        );
    }
}
