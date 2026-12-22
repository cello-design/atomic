//! Shared native controls. SVGs are the same 20-point originals as the tool rail.
use super::*;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{OnceLock, RwLock};

// Shared chrome metrics. The canvas and document typography are independent.
pub(super) mod metrics {
    pub const INSET: f32 = 12.;
    pub const GAP: f32 = 8.;
    pub const ROW: f32 = 32.;
    pub const DENSE: f32 = 24.;
    pub const RADIUS: f32 = 6.;
    pub const CAPTION: f32 = 12.;
    pub const BODY: f32 = 13.;
    pub const TITLE: f32 = 16.;
}

// Shared semantic chrome tokens (unifying selected-row, accent, focus, modal, and disclosure glyphs).
pub(super) const ACCENT_FILL: u32 = 0x2b5079;
pub(super) const ACCENT_HOVER: u32 = 0x375e91;
pub(super) const ACCENT_INK: u32 = 0xf2f7ff;
pub(super) const SELECTED_ROW: u32 = 0x25364a;
pub(super) const SELECTED_BORDER: u32 = 0x5ea2ff;
pub(super) const SELECTED_INK: u32 = 0xdceaff;
pub(super) const FOCUS_RING: u32 = 0x63b6ff;
pub(super) const KBD_BG: u32 = 0x253242;
pub(super) const KBD_INK: u32 = 0xc4ddff;
pub(super) const MODAL_BG: u32 = 0x181c22;
pub(super) const MODAL_EDGE: u32 = 0x3e4856;
pub(super) const WARN: u32 = 0xf2b950;
pub(super) const SWATCH_EDGE: u32 = 0x636c76;
pub(super) const GLYPH_OPEN: &str = "▾";
pub(super) const GLYPH_CLOSED: &str = "▸";

pub(super) fn reduced(s: &State) -> bool {
    s.shell.prefs.reduce_motion || s.shell.os_reduce_motion.get()
}

// Press is immediate. Convert k=700, c=30, mass=0.6 to Rune's period and bounce.
pub(super) fn tactile(s: &State, control: El) -> El {
    if reduced(s) { return control; }
    let omega = (700.0_f32 / 0.6).sqrt();
    let release = rune::Spring::new(std::f32::consts::TAU / omega, 1. - 30. / (1.2 * omega));
    control.press_scale(0.97).press_motion(rune::Anim::INSTANT, release)
}

/// Mount the incoming content immediately. Only its presence offset animates.
/// No outgoing snapshot, delayed hit targets, or per-tick view rebuilds.
pub(super) fn arrive(s:&State, content:El, dy:f32) -> El {
    if reduced(s) {
        return content;
    }
    use rune::{Anim, Curve, Easing, Transition};
    content.transition(Transition::asymmetric(Transition::offset(0.,dy),Transition::none()))
        .transition_motion(Curve::tween(0.115, Easing::EASE_OUT), Anim::INSTANT)
        .enter_in_instant()
}

pub(super) fn menu(key:&str, name:&str, svg:&'static str, menu:navigation::Menu) -> El {
    row().key(key).h(36.).px(10.).gap(8.).radius(metrics::RADIUS)
        .center_y().focusable(true).role("button").label(name)
        .fill(c(RAISED)).hover(c(HOVER))
        .on_press(move |s:&mut State, tx:&mut Tx|navigation::show(s,menu,tx))
        .child(glyph(svg,0xb4d6ff))
        .child(label(name,14.,580.,INK).min_w(0.).truncate())
        .child(spacer()).child(glyph(CHEVRON,DIM))
}

pub(super) const VOICE: &str = include_str!("../../assets/tools/voice.svg");
pub(super) const SEND: &str = include_str!("../../assets/tools/send.svg");
pub(super) const STOP: &str = include_str!("../../assets/tools/stop.svg");
pub(super) const COMMENTS: &str = include_str!("../../assets/tools/comments.svg");
pub(super) const BANK: &str = include_str!("../../assets/tools/bank.svg");
pub(super) const FLOWS: &str = include_str!("../../assets/tools/flows.svg");
pub(super) const AGENT: &str = include_str!("../../assets/tools/agent.svg");
pub(super) const OUTLINE: &str = include_str!("../../assets/tools/outline.svg");
pub(super) const COMPARE: &str = include_str!("../../assets/tools/compare.svg");
pub(super) const STICKY: &str = include_str!("../../assets/tools/sticky.svg");
pub(super) const BRANCH: &str = include_str!("../../assets/tools/branch.svg");
pub(super) const LOCK: &str = include_str!("../../assets/tools/lock.svg");
pub(super) const UNLOCK: &str = include_str!("../../assets/tools/unlock.svg");
pub(super) const UNDO: &str = include_str!("../../assets/tools/undo.svg");
pub(super) const REDO: &str = include_str!("../../assets/tools/redo.svg");
pub(super) const FIT: &str = include_str!("../../assets/tools/fit.svg");
pub(super) const EYE: &str = include_str!("../../assets/tools/eye.svg");
pub(super) const SEARCH: &str = include_str!("../../assets/tools/search.svg");
pub(super) const SLIDERS: &str = include_str!("../../assets/tools/sliders.svg");
pub(super) const PLUS: &str = include_str!("../../assets/tools/plus.svg");
pub(super) const CLOSE: &str = include_str!("../../assets/tools/close.svg");
pub(super) const CHEVRON: &str = include_str!("../../assets/tools/chevron.svg");
pub(super) const MORE: &str = include_str!("../../assets/tools/more.svg");
pub(super) const CANVAS: &str = include_str!("../../assets/tools/canvas.svg");
pub(super) const SWATCHES: &str = include_str!("../../assets/tools/swatches.svg");
pub(super) const IMAGES: &str = include_str!("../../assets/tools/images.svg");
pub(super) const EXPORT: &str = include_str!("../../assets/tools/export.svg");
pub(super) const UPDATE_UP: &str = include_str!("../../assets/tools/update-up.svg");
pub(super) const HISTORY: &str = include_str!("../../assets/tools/history.svg");
pub(super) const THREADS: &str = include_str!("../../assets/tools/threads.svg");
pub(super) const LAYERS: &str = include_str!("../../assets/tools/layers.svg");
pub(super) const COMPONENTS: &str = include_str!("../../assets/tools/components.svg");
pub(super) const FOLDER: &str = include_str!("../../assets/tools/folder.svg");
pub(super) const SAVE: &str = include_str!("../../assets/tools/save.svg");
pub(super) const COPY: &str = include_str!("../../assets/tools/copy.svg");
pub(super) const IMPORT: &str = include_str!("../../assets/tools/import.svg");
pub(super) const DEVICES: &str = include_str!("../../assets/tools/devices.svg");
pub(super) const PANEL: &str = include_str!("../../assets/tools/panel.svg");
pub(super) const FRAME: &str = include_str!("../../assets/tools/frame.svg");
pub(super) const CURSOR: &str = include_str!("../../assets/tools/cursor.svg");
pub(super) const DIRECT_CURSOR: &str = include_str!("../../assets/tools/direct-cursor.svg");
pub(super) const HAND: &str = include_str!("../../assets/tools/hand.svg");
pub(super) const RECTANGLE: &str = include_str!("../../assets/tools/rectangle.svg");
pub(super) const CIRCLE: &str = include_str!("../../assets/tools/circle.svg");
pub(super) const TRIANGLE: &str = include_str!("../../assets/tools/triangle.svg");
pub(super) const DIAMOND: &str = include_str!("../../assets/tools/diamond.svg");
pub(super) const NIB: &str = include_str!("../../assets/tools/nib.svg");
pub(super) const LETTER: &str = include_str!("../../assets/tools/letter.svg");
pub(super) const COLUMNS: &str = include_str!("../../assets/tools/columns.svg");
pub(super) const ROWS: &str = include_str!("../../assets/tools/rows.svg");
pub(super) const LEFT: &str = include_str!("../../assets/tools/left.svg");
pub(super) const MIDDLE: &str = include_str!("../../assets/tools/middle.svg");
pub(super) const RIGHT: &str = include_str!("../../assets/tools/right.svg");
pub(super) const JUSTIFY: &str = include_str!("../../assets/tools/justify.svg");
pub(super) const SCALE: &str = include_str!("../../assets/tools/scale.svg");
pub(super) const LINE: &str = include_str!("../../assets/tools/line.svg");
pub(super) const TOP: &str = include_str!("../../assets/tools/top.svg");
pub(super) const CENTER: &str = include_str!("../../assets/tools/center.svg");
pub(super) const BOTTOM: &str = include_str!("../../assets/tools/bottom.svg");

pub(super) fn glyph(svg: &'static str, ink: u32) -> El {
    glyph_sized(svg, ink, 20.)
}

pub(super) fn glyph_sized(svg: &'static str, ink: u32, sz: f32) -> El {
    thread_local! { static PATHS:RefCell<HashMap<(&'static str, u16),rune::Path>>=RefCell::new(HashMap::new()); }
    let sz_key = (sz.round() as u16).max(8);
    PATHS.with(|paths| {
        let mut paths = paths.borrow_mut();
        if paths.len() > 256 {
            paths.clear();
        }
        let path = paths.entry((svg, sz_key)).or_insert_with(|| {
            let d = svg
                .split(" d=\"")
                .skip(1)
                .filter_map(|part| part.split_once('"').map(|x| x.0))
                .collect::<Vec<_>>()
                .join(" ");
            if sz_key == 20 {
                rune::Path::from_svg(&d)
            } else if let Ok(bez) = kurbo::BezPath::from_svg(&d) {
                let s = f64::from(sz_key) / 20.0;
                let scaled = (kurbo::Affine::scale(s) * bez).to_svg();
                rune::Path::from_svg(&scaled)
            } else {
                rune::Path::from_svg(&d)
            }
        });
        let stroke = if sz <= 15. { 1.35 } else { 1.5 };
        rune::canvas(Shape::new().stroke_path(path, stroke, LineCap::Round, c(ink)))
            .size(sz, sz)
            .a11y_hidden()
    })
}

pub(super) fn tip(control: El, key: &str, hint: &str) -> El {
    let key = key.to_owned();
    let hint = hint.to_owned();
    let change = move |s: &mut State, visible: bool, tx: &mut Tx| {
        if visible {
            s.shell.tip = Some((key.clone(), hint.clone()));
        } else if s.shell.tip.as_ref().is_some_and(|v| v.0 == key) {
            s.shell.tip = None;
        }
        tx.instant()
    };
    control
        .on_hover_change(change.clone())
        .on_focus_change(change)
}

pub(super) fn icon(
    key: impl Into<String>,
    name: &str,
    svg: &'static str,
    active: bool,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let key = key.into();
    let control = el()
        .key(&key)
        .role("button")
        .label(name)
        .focusable(true)
        .size(metrics::ROW, metrics::ROW)
        .center()
        .radius(metrics::RADIUS)
        .continuous_corners()
        .fill(c(if active { ACCENT_FILL } else { super::PANEL }))
        .hover(c(if active { ACCENT_HOVER } else { HOVER }))
        .hover_brightness(1.07)
        .press_scale(0.98)
        .focus_ring(1.5, 1.5, c(FOCUS_RING))
        .on_press(f)
        .child(glyph(svg, if active { ACCENT_INK } else { INK }));
    tip(control, &key, name)
}

pub(super) fn tooltip(s: &State) -> Option<El> {
    let (key, hint) = s.shell.tip.as_ref()?;
    if s.shell.popup.is_some() || s.editor.drag.is_some() || s.shell.prefs.hide_hints {
        return None;
    }
    Some(
        el().anchored(key, rune::Side::Top, rune::Align::Center, 7.)
            .px(9.)
            .h(29.)
            .center()
            .radius(6.)
            .fill(c(BG))
            .border(1., c(EDGE))
            .shadow(3., 8., Color::BLACK.alpha(0.3))
            .child(label(hint, 12., 530., INK)),
    )
}

// ---------------------------------------------------------------------------------------------
// Plain-file user/agent-customizable workspace theme (`<app_data>/Atomic/theme.json`)
// ---------------------------------------------------------------------------------------------

pub const USER_THEME_MAX_BYTES: u64 = 64 * 1024;
pub const USER_THEME_PRESETS: [&str; 3] = ["slate", "paper", "midnight"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UserTheme {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bg: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub panel: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raised: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ink: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dim: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_hover: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent_ink: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius_px: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_shader_enabled: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ResolvedTheme {
    pub bg: u32,
    pub panel: u32,
    pub raised: u32,
    pub surface: u32,
    pub ink: u32,
    pub dim: u32,
    pub accent: u32,
    pub accent_hover: u32,
    pub accent_ink: u32,
    pub radius_px: f32,
    pub home_shader_enabled: bool,
}

impl Default for ResolvedTheme {
    fn default() -> Self {
        Self {
            bg: BG,
            panel: super::PANEL,
            raised: RAISED,
            surface: MODAL_BG,
            ink: INK,
            dim: DIM,
            accent: ACCENT_FILL,
            accent_hover: ACCENT_HOVER,
            accent_ink: ACCENT_INK,
            radius_px: 8.0,
            home_shader_enabled: true,
        }
    }
}

/// Strictly parses `#RRGGBB` (7 ASCII bytes) into a `0xRRGGBB` u32. Never panics.
pub fn parse_strict_hex(raw: &str) -> Option<u32> {
    let bytes = raw.as_bytes();
    if bytes.len() != 7 || bytes[0] != b'#' {
        return None;
    }
    if !bytes[1..].iter().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(&raw[1..], 16).ok()
}

fn sanitize_hex_opt(raw: &Option<String>) -> Option<String> {
    let val = raw.as_deref()?;
    let parsed = parse_strict_hex(val)?;
    Some(format!("#{parsed:06x}"))
}

fn sanitize_radius(raw: Option<f32>) -> Option<f32> {
    let r = raw?;
    if !r.is_finite() {
        return None;
    }
    Some(r.clamp(0.0, 24.0))
}

impl UserTheme {
    /// Returns one of the three neutral built-in public presets (`"slate"`, `"paper"`, `"midnight"`).
    pub fn preset(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "slate" => Some(Self {
                preset: Some("slate".into()),
                bg: Some("#0e1012".into()),
                panel: Some("#15181b".into()),
                raised: Some("#1e2226".into()),
                surface: Some("#181c22".into()),
                ink: Some("#eceef0".into()),
                dim: Some("#949ca4".into()),
                accent: Some("#2b5079".into()),
                accent_hover: Some("#375e91".into()),
                accent_ink: Some("#f2f7ff".into()),
                radius_px: Some(8.0),
                home_shader_enabled: Some(true),
            }),
            "paper" => Some(Self {
                preset: Some("paper".into()),
                bg: Some("#f4f5f7".into()),
                panel: Some("#ffffff".into()),
                raised: Some("#eaedf2".into()),
                surface: Some("#ffffff".into()),
                ink: Some("#161a20".into()),
                dim: Some("#5c6673".into()),
                accent: Some("#2563eb".into()),
                accent_hover: Some("#1d4ed8".into()),
                accent_ink: Some("#ffffff".into()),
                radius_px: Some(8.0),
                home_shader_enabled: Some(false),
            }),
            "midnight" => Some(Self {
                preset: Some("midnight".into()),
                bg: Some("#090b10".into()),
                panel: Some("#10141d".into()),
                raised: Some("#181e2c".into()),
                surface: Some("#121722".into()),
                ink: Some("#eef2f9".into()),
                dim: Some("#8c98ad".into()),
                accent: Some("#3b82f6".into()),
                accent_hover: Some("#60a5fa".into()),
                accent_ink: Some("#f8fafc".into()),
                radius_px: Some(8.0),
                home_shader_enabled: Some(true),
            }),
            _ => None,
        }
    }

    /// Drops malformed hex strings or non-finite radii without panicking.
    pub fn sanitized(&self) -> Self {
        let preset = self
            .preset
            .as_deref()
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| USER_THEME_PRESETS.contains(&p.as_str()));
        Self {
            preset,
            bg: sanitize_hex_opt(&self.bg),
            panel: sanitize_hex_opt(&self.panel),
            raised: sanitize_hex_opt(&self.raised),
            surface: sanitize_hex_opt(&self.surface),
            ink: sanitize_hex_opt(&self.ink),
            dim: sanitize_hex_opt(&self.dim),
            accent: sanitize_hex_opt(&self.accent),
            accent_hover: sanitize_hex_opt(&self.accent_hover),
            accent_ink: sanitize_hex_opt(&self.accent_ink),
            radius_px: sanitize_radius(self.radius_px),
            home_shader_enabled: self.home_shader_enabled,
        }
    }

    /// Resolves validated overrides on top of the neutral Slate fallback palette.
    pub fn resolve(&self) -> ResolvedTheme {
        let base = self
            .preset
            .as_deref()
            .and_then(Self::preset)
            .unwrap_or_else(|| Self::preset("slate").unwrap());
        let d = ResolvedTheme::default();
        let pick = |override_hex: &Option<String>, base_hex: &Option<String>, fallback: u32| {
            override_hex
                .as_deref()
                .and_then(parse_strict_hex)
                .or_else(|| base_hex.as_deref().and_then(parse_strict_hex))
                .unwrap_or(fallback)
        };
        ResolvedTheme {
            bg: pick(&self.bg, &base.bg, d.bg),
            panel: pick(&self.panel, &base.panel, d.panel),
            raised: pick(&self.raised, &base.raised, d.raised),
            surface: pick(&self.surface, &base.surface, d.surface),
            ink: pick(&self.ink, &base.ink, d.ink),
            dim: pick(&self.dim, &base.dim, d.dim),
            accent: pick(&self.accent, &base.accent, d.accent),
            accent_hover: pick(&self.accent_hover, &base.accent_hover, d.accent_hover),
            accent_ink: pick(&self.accent_ink, &base.accent_ink, d.accent_ink),
            radius_px: sanitize_radius(self.radius_px)
                .or(base.radius_px)
                .unwrap_or(d.radius_px),
            home_shader_enabled: self
                .home_shader_enabled
                .or(base.home_shader_enabled)
                .unwrap_or(d.home_shader_enabled),
        }
    }
}

static ACTIVE_USER_THEME: OnceLock<RwLock<UserTheme>> = OnceLock::new();

fn theme_cache() -> &'static RwLock<UserTheme> {
    ACTIVE_USER_THEME.get_or_init(|| RwLock::new(UserTheme::preset("slate").unwrap()))
}

pub fn active_user_theme() -> UserTheme {
    theme_cache()
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
}

pub fn resolved_user_theme() -> ResolvedTheme {
    active_user_theme().resolve()
}

fn set_cached_user_theme(theme: UserTheme) {
    let mut guard = theme_cache().write().unwrap_or_else(|p| p.into_inner());
    *guard = theme;
}

fn validate_theme_path(path: &Path) -> Result<(), String> {
    if path.as_os_str().is_empty() || path.as_os_str().as_encoded_bytes().contains(&0) {
        return Err("theme path is empty or contains NUL bytes".into());
    }
    if crate::encoding::is_unc_or_device_path(path) {
        return Err(format!(
            "refusing UNC or device path for theme.json: {}",
            path.display()
        ));
    }
    Ok(())
}

/// Resolves the target path for `theme.json`.
///
/// Honors `ATOMIC_THEME_PATH` when set. Under `cfg!(test)` when `ATOMIC_THEME_PATH` is unset,
/// returns `Ok(None)` so tests never read or modify the real user config directory.
fn resolve_user_theme_path() -> Result<Option<PathBuf>, String> {
    if let Some(raw) = std::env::var_os("ATOMIC_THEME_PATH")
        && !raw.is_empty()
    {
        let path = PathBuf::from(raw);
        validate_theme_path(&path)?;
        return Ok(Some(path));
    }
    if cfg!(test) {
        return Ok(None);
    }
    let dir = crate::recent::app_data_dir()?;
    let path = dir.join("theme.json");
    validate_theme_path(&path)?;
    Ok(Some(path))
}

pub fn load_user_theme_from(path: &Path) -> Result<UserTheme, String> {
    validate_theme_path(path)?;
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(UserTheme::preset("slate").unwrap());
        }
        Err(err) => return Err(format!("could not stat theme file: {err}")),
    };
    if meta.file_type().is_symlink() {
        return Err(format!(
            "refusing symlinked theme file: {}",
            path.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!("theme path is not a regular file: {}", path.display()));
    }
    if meta.len() > USER_THEME_MAX_BYTES {
        return Err(format!(
            "theme file exceeds {} byte limit",
            USER_THEME_MAX_BYTES
        ));
    }
    let bytes = std::fs::read(path).map_err(|e| format!("could not read theme file: {e}"))?;
    let parsed: UserTheme = serde_json::from_slice(&bytes)
        .map_err(|e| format!("invalid JSON in theme file: {e}"))?;
    Ok(parsed.sanitized())
}

pub fn save_user_theme_to(path: &Path, theme: &UserTheme) -> Result<(), String> {
    validate_theme_path(path)?;
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "refusing to overwrite symlinked theme file: {}",
                path.display()
            ));
        }
        if !meta.is_file() {
            return Err(format!("theme path is not a regular file: {}", path.display()));
        }
    }
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        if let Ok(pmeta) = std::fs::symlink_metadata(parent)
            && pmeta.file_type().is_symlink()
        {
            return Err(format!(
                "refusing to write theme inside symlinked directory: {}",
                parent.display()
            ));
        }
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create theme directory: {e}"))?;
    }
    let clean = theme.sanitized();
    let mut bytes = serde_json::to_vec_pretty(&clean)
        .map_err(|e| format!("could not serialize theme: {e}"))?;
    bytes.push(b'\n');
    if bytes.len() as u64 > USER_THEME_MAX_BYTES {
        return Err(format!(
            "serialized theme exceeds {} byte limit",
            USER_THEME_MAX_BYTES
        ));
    }
    crate::pack::atomic_write(path, &bytes)
        .map_err(|e| format!("could not write theme file: {e}"))
}

/// Loads `<app_data>/Atomic/theme.json` (or `ATOMIC_THEME_PATH`).
/// Falls back cleanly to the neutral Slate preset on any I/O, security, or parse error.
pub fn load_user_theme() -> UserTheme {
    let loaded = match resolve_user_theme_path() {
        Ok(Some(path)) => load_user_theme_from(&path)
            .unwrap_or_else(|_| UserTheme::preset("slate").unwrap()),
        Ok(None) | Err(_) => UserTheme::preset("slate").unwrap(),
    };
    set_cached_user_theme(loaded.clone());
    loaded
}

/// Validates and saves `theme` to `<app_data>/Atomic/theme.json` (or `ATOMIC_THEME_PATH`).
pub fn save_user_theme(theme: &UserTheme) -> Result<(), String> {
    let clean = theme.sanitized();
    if let Some(path) = resolve_user_theme_path()? {
        save_user_theme_to(&path, &clean)?;
    }
    set_cached_user_theme(clean);
    Ok(())
}

/// Resets the workspace theme back to the neutral Slate default.
pub fn reset_user_theme() -> Result<UserTheme, String> {
    let default_theme = UserTheme::preset("slate").unwrap();
    if let Some(path) = resolve_user_theme_path()? {
        if let Ok(meta) = std::fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "refusing to remove symlinked theme file: {}",
                    path.display()
                ));
            }
            std::fs::remove_file(&path)
                .map_err(|e| format!("could not remove theme file: {e}"))?;
        }
    }
    set_cached_user_theme(default_theme.clone());
    Ok(default_theme)
}

/// Applies one of the neutral built-in presets (`"slate"`, `"paper"`, `"midnight"`) and persists it.
pub fn apply_user_theme_preset(name: &str) -> Result<UserTheme, String> {
    let theme = UserTheme::preset(name).ok_or_else(|| {
        format!(
            "unknown theme preset '{name}' (expected one of: {})",
            USER_THEME_PRESETS.join(", ")
        )
    })?;
    save_user_theme(&theme)?;
    Ok(theme)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn unique_temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "atomic-chrome-theme-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn valid_theme_json_round_trips_cleanly() {
        let dir = unique_temp_dir("roundtrip");
        let path = dir.join("theme.json");
        let theme = UserTheme {
            preset: Some("midnight".into()),
            bg: Some("#0A0C12".into()),
            panel: Some("#111622".into()),
            raised: Some("#1a2233".into()),
            surface: Some("#141a28".into()),
            ink: Some("#f0f4fa".into()),
            dim: Some("#8f9cb3".into()),
            accent: Some("#3b82f6".into()),
            accent_hover: Some("#60a5fa".into()),
            accent_ink: Some("#ffffff".into()),
            radius_px: Some(10.0),
            home_shader_enabled: Some(false),
        };
        save_user_theme_to(&path, &theme).expect("save valid theme.json");
        let loaded = load_user_theme_from(&path).expect("load valid theme.json");
        assert_eq!(loaded.preset.as_deref(), Some("midnight"));
        assert_eq!(loaded.bg.as_deref(), Some("#0a0c12"));
        assert_eq!(loaded.accent.as_deref(), Some("#3b82f6"));
        assert_eq!(loaded.radius_px, Some(10.0));
        assert_eq!(loaded.home_shader_enabled, Some(false));
        let resolved = loaded.resolve();
        assert_eq!(resolved.bg, 0x0a0c12);
        assert_eq!(resolved.accent, 0x3b82f6);
        assert!(!resolved.home_shader_enabled);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn malformed_hex_and_invalid_radius_fall_back_safely() {
        let dir = unique_temp_dir("malformed");
        let path = dir.join("theme.json");
        let raw = r##"{
            "bg": "#zzzzzz",
            "panel": "rgb(1,2,3)",
            "raised": "#12345",
            "surface": "#1234567",
            "ink": "#aabbcc",
            "accent": "javascript:alert(1)",
            "radiusPx": 999.0
        }"##;
        std::fs::write(&path, raw).unwrap();
        let loaded = load_user_theme_from(&path).expect("malformed entries should not fail load");
        assert_eq!(loaded.bg, None);
        assert_eq!(loaded.panel, None);
        assert_eq!(loaded.raised, None);
        assert_eq!(loaded.surface, None);
        assert_eq!(loaded.ink.as_deref(), Some("#aabbcc"));
        assert_eq!(loaded.accent, None);
        assert_eq!(loaded.radius_px, Some(24.0));

        let resolved = loaded.resolve();
        assert_eq!(resolved.bg, BG);
        assert_eq!(resolved.ink, 0xaabbcc);
        assert_eq!(resolved.accent, ACCENT_FILL);

        // Non-finite radius drops cleanly.
        let nan_theme = UserTheme {
            radius_px: Some(f32::NAN),
            ..Default::default()
        };
        assert_eq!(nan_theme.sanitized().radius_px, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_unc_device_paths_and_oversized_files() {
        for bad in [
            r"\\server\share\theme.json",
            r"\\?\C:\Users\public\theme.json",
            r"\\.\pipe\atomic-theme",
            "//server/share/theme.json",
        ] {
            let p = Path::new(bad);
            assert!(
                load_user_theme_from(p).is_err(),
                "load must reject UNC/device path {bad}"
            );
            assert!(
                save_user_theme_to(p, &UserTheme::default()).is_err(),
                "save must reject UNC/device path {bad}"
            );
        }

        let dir = unique_temp_dir("oversized");
        let big = dir.join("theme.json");
        let oversized = vec![b' '; (USER_THEME_MAX_BYTES as usize) + 64];
        std::fs::write(&big, oversized).unwrap();
        assert!(
            load_user_theme_from(&big).is_err(),
            "load must reject >64 KiB theme.json"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_symlinked_theme_file() {
        let dir = unique_temp_dir("symlink");
        let real = dir.join("real-theme.json");
        let link = dir.join("theme.json");
        save_user_theme_to(&real, &UserTheme::preset("paper").unwrap()).unwrap();

        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&real, &link).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&real, &link).is_ok();

        if linked {
            assert!(
                load_user_theme_from(&link).is_err(),
                "load must reject symlinked theme.json"
            );
            assert!(
                save_user_theme_to(&link, &UserTheme::preset("slate").unwrap()).is_err(),
                "save must reject symlinked theme.json"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_application_supports_three_neutral_presets() {
        for preset in USER_THEME_PRESETS {
            let applied = apply_user_theme_preset(preset).expect("valid preset");
            assert_eq!(applied.preset.as_deref(), Some(preset));
            assert_eq!(active_user_theme().preset.as_deref(), Some(preset));
        }
        assert!(apply_user_theme_preset("unknown-preset").is_err());
        let reset = reset_user_theme().expect("reset theme");
        assert_eq!(reset.preset.as_deref(), Some("slate"));
    }
}
