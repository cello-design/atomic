//! Local generated artifacts refreshed on Save:
//! - `root/.atomic-generated/design-system.html`: offline design-system page with live token
//!   swatches, accessible component specimens, inline SVG artwork, typography, motion, and WCAG checks.
//! - `root/.atomic-generated/stylescape.svg`: standalone vector visual reference board for Slate.
//! - `root/.atomic-generated/tabor-study.json`: local Tabor research study draft (Gemini).

use crate::{
    pack::{
        ContrastCheck, Curve, Palette, REQUIRED_PALETTE, ShaderPreset, StylePack, TypeRole,
        atomic_write, contrast_ratio, kelvin_rgb, num, oklab, parse_hex, rel_luminance, to_hex,
    },
    scene::Scene,
};
use kurbo::Rect;
use serde::Serialize;
use std::fmt::Write as _;
use std::path::Path;

const GENERATED_DIR: &str = ".atomic-generated";
const HTML_FILE: &str = "design-system.html";
const STYLESCAPE_FILE: &str = "stylescape.svg";
const STUDY_FILE: &str = "tabor-study.json";

const PALETTE_META: [(&str, &str, &str); 8] = [
    ("bg", "surface-canvas", "Page canvas"),
    ("surface", "surface-raised", "Raised card surface"),
    ("ink", "text-primary", "Primary copy"),
    ("muted", "text-muted", "Secondary metadata"),
    ("accent", "action-primary", "Primary action fill"),
    ("on_accent", "text-on-action", "Text on accent"),
    ("border", "border-default", "Rule and outline"),
    ("danger", "status-danger", "Error and destructive"),
];

const TYPE_META: [(&str, &str); 6] = [
    ("display", "Display"),
    ("headline", "Headline"),
    ("lower_third", "Lower third"),
    ("body", "Body"),
    ("caption", "Caption"),
    ("mono", "Mono"),
];

const STYLESHEET: &str = r##"
*, *::before, *::after { box-sizing: border-box; }
html { color-scheme: light dark; }
body {
  margin: 0;
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-body);
  font-size: 16px;
  line-height: 1.5;
  -webkit-font-smoothing: antialiased;
}
.skip-link {
  position: absolute;
  left: -9999px;
  top: 0;
  padding: 10px 16px;
  background: var(--accent);
  color: var(--on-accent);
  font-weight: 600;
  text-decoration: none;
  border-radius: var(--radius);
  z-index: 100;
}
.skip-link:focus { left: 16px; top: 16px; }
:focus-visible {
  outline: 3px solid var(--accent);
  outline-offset: 2px;
}
.page {
  max-width: 1120px;
  margin: 0 auto;
  padding: clamp(18px, 3vw, var(--pad));
}
.site-header {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: flex-start;
  gap: 16px;
  padding-bottom: 20px;
  border-bottom: var(--stroke) solid var(--border);
}
.site-header h1 {
  margin: 0 0 6px;
  font-family: var(--font-display);
  font-size: clamp(1.75rem, 3.6vw, 2.75rem);
  line-height: 1.1;
  letter-spacing: -0.02em;
}
.lead {
  margin: 0;
  max-width: 66ch;
  color: var(--muted);
}
.meta-row {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  align-items: center;
}
.chip {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  padding: 4px 10px;
  border-radius: 999px;
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--ink);
  font-family: var(--font-mono);
  font-size: 12px;
}
.chip-pass {
  border-color: var(--accent);
  background: var(--accent);
  color: var(--on-accent);
  font-weight: 600;
}
.chip-fail {
  border-color: var(--danger);
  background: var(--danger);
  color: var(--on-danger);
  font-weight: 600;
}
.section-nav {
  display: flex;
  flex-wrap: wrap;
  gap: 8px;
  margin: 18px 0 28px;
}
.section-nav a {
  padding: 6px 12px;
  border-radius: var(--radius);
  border: 1px solid var(--border);
  background: var(--surface);
  color: var(--ink);
  text-decoration: none;
  font-size: 14px;
  font-weight: 500;
}
.section-nav a:hover { border-color: var(--accent); }
section {
  margin: 0 0 36px;
  padding-top: 8px;
}
section h2 {
  margin: 0 0 6px;
  font-family: var(--font-display);
  font-size: clamp(1.3rem, 2.2vw, 1.75rem);
  line-height: 1.2;
}
.section-note {
  margin: 0 0 18px;
  max-width: 72ch;
  color: var(--muted);
}
.card {
  background: var(--surface);
  border: var(--stroke) solid var(--border);
  border-radius: var(--radius);
  padding: clamp(16px, 2.2vw, 24px);
}
.artwork-grid {
  display: grid;
  grid-template-columns: minmax(240px, 1.2fr) minmax(240px, 1fr);
  gap: 20px;
  align-items: start;
}
@media (max-width: 760px) {
  .artwork-grid, .specimen-grid, .motion-grid { grid-template-columns: 1fr; }
}
.artwork-figure {
  margin: 0;
}
.artwork-stage {
  background: var(--bg);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 16px;
  display: grid;
  place-items: center;
  min-height: 260px;
}
.artwork-stage svg {
  display: block;
  width: 100%;
  max-width: 440px;
  max-height: 360px;
  height: auto;
}
.artwork-figure figcaption {
  margin-top: 10px;
  color: var(--muted);
  font-size: 14px;
}
.local-links {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  margin-top: 12px;
}
.local-links a {
  color: var(--ink);
  font-family: var(--font-mono);
  font-size: 13px;
  text-decoration: underline;
  text-underline-offset: 3px;
}
.swatch-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(220px, 1fr));
  gap: 14px;
}
.swatch-card {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  overflow: hidden;
}
.swatch-tile {
  height: 76px;
  padding: 12px;
  display: flex;
  align-items: flex-end;
  justify-content: space-between;
  font-family: var(--font-mono);
  font-size: 13px;
  font-weight: 600;
  border-bottom: 1px solid var(--border);
}
.swatch-meta {
  padding: 12px;
  font-size: 13px;
}
.swatch-meta strong {
  display: block;
  font-size: 14px;
  margin-bottom: 2px;
}
.mono { font-family: var(--font-mono); }
.muted { color: var(--muted); }
.kv-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(170px, 1fr));
  gap: 10px;
  margin-top: 16px;
}
.kv {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 10px 12px;
}
.kv-label {
  display: block;
  font-size: 12px;
  color: var(--muted);
}
.kv-value {
  display: flex;
  align-items: center;
  gap: 8px;
  margin-top: 4px;
  font-family: var(--font-mono);
  font-size: 14px;
  font-weight: 600;
}
.dot {
  width: 14px;
  height: 14px;
  border-radius: 999px;
  border: 1px solid var(--border);
  flex: none;
}
.type-list {
  display: grid;
  gap: 12px;
}
.type-row {
  background: var(--surface);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 16px 18px;
}
.type-head {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  gap: 8px;
  margin-bottom: 8px;
  font-family: var(--font-mono);
  font-size: 12px;
  color: var(--muted);
}
.type-sample {
  margin: 0;
  overflow-wrap: anywhere;
}
.specimen-grid {
  display: grid;
  grid-template-columns: 1fr 1fr;
  gap: 18px;
}
.btn-row {
  display: flex;
  flex-wrap: wrap;
  gap: 10px;
  margin-bottom: 14px;
}
.btn {
  appearance: none;
  border-radius: var(--radius);
  border: var(--stroke) solid transparent;
  padding: 9px 16px;
  font-family: var(--font-body);
  font-size: 14px;
  font-weight: 600;
  cursor: pointer;
  transition: transform var(--enter-ms) var(--ease), opacity var(--enter-ms) var(--ease);
}
.btn:active:not(:disabled) { transform: scale(0.98); }
.btn:disabled { opacity: 0.45; cursor: not-allowed; }
.btn-primary {
  background: var(--accent);
  color: var(--on-accent);
  border-color: var(--accent);
}
.btn-secondary {
  background: var(--bg);
  color: var(--ink);
  border-color: var(--border);
}
.btn-danger {
  background: var(--danger);
  color: var(--on-danger);
  border-color: var(--danger);
}
.btn-toggle[aria-pressed="true"] {
  background: var(--accent);
  color: var(--on-accent);
  border-color: var(--accent);
}
.field {
  margin-bottom: 14px;
}
.field label {
  display: block;
  font-size: 14px;
  font-weight: 600;
  margin-bottom: 4px;
}
.field input[type="text"],
.field select {
  width: 100%;
  padding: 9px 12px;
  border-radius: var(--radius);
  border: var(--stroke) solid var(--border);
  background: var(--bg);
  color: var(--ink);
  font-family: var(--font-body);
  font-size: 14px;
}
.field input[aria-invalid="true"] {
  border-color: var(--danger);
}
.field-help {
  margin: 4px 0 0;
  font-size: 13px;
  color: var(--muted);
}
.field-error {
  margin: 4px 0 0;
  font-size: 13px;
  color: var(--danger);
  font-weight: 600;
}
.check-row {
  display: flex;
  align-items: center;
  gap: 8px;
  font-size: 14px;
}
.check-row input[type="checkbox"] {
  width: 18px;
  height: 18px;
  accent-color: var(--accent);
}
.callout {
  padding: 12px 14px;
  border-radius: var(--radius);
  border: 1px solid var(--border);
  border-left: 4px solid var(--accent);
  background: var(--bg);
  margin-top: 12px;
  font-size: 14px;
}
.callout-danger {
  border-left-color: var(--danger);
}
.live-region {
  margin-top: 12px;
  padding: 8px 12px;
  border-radius: var(--radius);
  border: 1px dashed var(--border);
  font-family: var(--font-mono);
  font-size: 13px;
  color: var(--muted);
}
details.disclosure {
  margin-top: 14px;
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 10px 14px;
  background: var(--bg);
}
details.disclosure summary {
  cursor: pointer;
  font-weight: 600;
}
.motion-grid {
  display: grid;
  grid-template-columns: 1.2fr 1fr;
  gap: 18px;
  align-items: center;
}
.motion-stage {
  background: var(--bg);
  border: 1px solid var(--border);
  border-radius: var(--radius);
  padding: 16px;
}
.motion-track {
  position: relative;
  height: 44px;
  border-radius: var(--radius);
  border: 1px solid var(--border);
  background: var(--surface);
  overflow: hidden;
  margin-top: 12px;
}
.motion-puck {
  position: absolute;
  top: 6px;
  left: 6px;
  width: 30px;
  height: 30px;
  border-radius: var(--radius);
  background: var(--accent);
  transform: translateX(0);
}
.motion-puck.is-active {
  animation: atomic-enter var(--enter-ms) var(--ease) forwards;
}
@keyframes atomic-enter {
  0% { transform: translateX(0); opacity: 0.35; }
  100% { transform: translateX(calc(min(280px, 60vw))); opacity: 1; }
}
.table-wrap {
  overflow-x: auto;
}
table {
  width: 100%;
  border-collapse: collapse;
  font-size: 14px;
}
th, td {
  text-align: left;
  padding: 10px 12px;
  border-bottom: 1px solid var(--border);
}
th {
  color: var(--muted);
  font-size: 12px;
  text-transform: uppercase;
  letter-spacing: 0.04em;
}
.pair-pill {
  display: inline-block;
  padding: 4px 10px;
  border-radius: var(--radius);
  border: 1px solid var(--border);
  font-weight: 600;
  font-size: 13px;
}
.status-pass {
  display: inline-block;
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--accent);
  color: var(--on-accent);
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 700;
}
.status-fail {
  display: inline-block;
  padding: 2px 8px;
  border-radius: 999px;
  background: var(--danger);
  color: var(--on-danger);
  font-family: var(--font-mono);
  font-size: 12px;
  font-weight: 700;
}
.validation-list {
  margin: 14px 0 0;
  padding-left: 20px;
  color: var(--danger);
}
@media (prefers-reduced-motion: reduce) {
  .btn, .motion-puck { transition: none !important; animation: none !important; }
  .motion-puck.is-active { transform: translateX(120px); opacity: 1; }
}
"##;

const SCRIPT: &str = r##"
(function () {
  var live = document.getElementById("specimen-live");
  function announce(msg) {
    if (live) { live.textContent = msg; }
  }
  var buttons = document.querySelectorAll("[data-specimen-action]");
  for (var i = 0; i < buttons.length; i++) {
    buttons[i].addEventListener("click", function (ev) {
      var btn = ev.currentTarget;
      var action = btn.getAttribute("data-specimen-action");
      if (action === "toggle") {
        var next = btn.getAttribute("aria-pressed") !== "true";
        btn.setAttribute("aria-pressed", next ? "true" : "false");
        announce(next ? "Grid overlay enabled." : "Grid overlay disabled.");
      } else if (action) {
        announce("Triggered specimen action: " + action + ".");
      }
    });
  }
  var replay = document.getElementById("motion-replay");
  var puck = document.getElementById("motion-puck");
  if (replay && puck) {
    replay.addEventListener("click", function () {
      puck.classList.remove("is-active");
      void puck.offsetWidth;
      puck.classList.add("is-active");
      announce("Replayed motion entrance.");
    });
  }
})();
"##;

struct SceneSummary {
    layer_count: usize,
    palette_bound: usize,
    literal_hex: usize,
    blend_modes: Vec<String>,
    width: f64,
    height: f64,
}

#[derive(Serialize)]
struct TaborStudy {
    #[serde(rename = "type")]
    kind: &'static str,
    provider: &'static str,
    title: String,
    answer: String,
    body: TaborBody,
}

#[derive(Serialize)]
struct TaborBody {
    findings: Vec<TaborFinding>,
    unknowns: String,
    sources: Vec<serde_json::Value>,
    figures: Vec<TaborFigure>,
}

#[derive(Serialize)]
struct TaborFinding {
    claim: String,
    evidence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<usize>,
}

#[derive(Serialize)]
struct TaborFigure {
    image: String,
    caption: String,
}

/// Regenerates local design-system HTML, standalone Slate `stylescape.svg`, and Tabor study draft
/// JSON inside `root/.atomic-generated/` using atomic file replacement.
pub fn refresh(root: &Path, scene: &Scene, pack: &StylePack) -> Result<(), String> {
    scene.validate()?;

    let out_dir = root.join(GENERATED_DIR);
    let summary = summarize_scene(scene, &pack.palette);
    let checks = pack.contrast();
    let validation = pack.validate();
    let artwork_svg = scene.svg(&pack.palette);

    let html = render_html(scene, pack, &summary, &checks, &validation, &artwork_svg);
    let stylescape = render_stylescape(pack, &summary, &checks, &artwork_svg);
    let study_bytes = render_study_json(pack, &summary, &checks, &validation)?;

    atomic_write(&out_dir.join(HTML_FILE), html.as_bytes()).map_err(|e| e.to_string())?;
    atomic_write(&out_dir.join(STYLESCAPE_FILE), stylescape.as_bytes())
        .map_err(|e| e.to_string())?;
    atomic_write(&out_dir.join(STUDY_FILE), &study_bytes).map_err(|e| e.to_string())?;
    Ok(())
}

fn summarize_scene(scene: &Scene, palette: &Palette) -> SceneSummary {
    let mut palette_bound = 0usize;
    let mut blend_modes: Vec<String> = Vec::new();
    let bounds = scene
        .order
        .iter()
        .filter_map(|&id| scene.nodes.get(id))
        .map(|n| {
            if palette.get(&n.fill).is_some() {
                palette_bound += 1;
            }
            if !blend_modes.contains(&n.blend) {
                blend_modes.push(n.blend.clone());
            }
            n.bounds()
        })
        .filter(|r| r.is_finite())
        .reduce(|a, b| a.union(b))
        .unwrap_or(Rect::new(0.0, 0.0, 512.0, 512.0));

    let layer_count = scene.order.len();
    if blend_modes.is_empty() {
        blend_modes.push("normal".into());
    }
    SceneSummary {
        layer_count,
        palette_bound,
        literal_hex: layer_count.saturating_sub(palette_bound),
        blend_modes,
        width: bounds.width().max(1.0),
        height: bounds.height().max(1.0),
    }
}

fn pack_label(pack: &StylePack) -> &str {
    let name = pack.name.trim();
    if !name.is_empty() {
        return name;
    }
    let id = pack.id.trim();
    if !id.is_empty() {
        return id;
    }
    "Untitled pack"
}

fn safe_hex(raw: &str) -> String {
    parse_hex(raw)
        .map(to_hex)
        .unwrap_or_else(|| "#000000".to_owned())
}

fn role_hex(palette: &Palette, role: &str) -> String {
    palette
        .get(role)
        .and_then(parse_hex)
        .map(to_hex)
        .unwrap_or_else(|| "#000000".to_owned())
}

fn readable_on(rgb: [u8; 3]) -> &'static str {
    let dark = [0x11, 0x11, 0x11];
    let light = [0xff, 0xff, 0xff];
    if contrast_ratio(dark, rgb) >= contrast_ratio(light, rgb) {
        "#111111"
    } else {
        "#ffffff"
    }
}

fn finite_clamped(n: &serde_json::Number, fallback: f64, lo: f64, hi: f64) -> f64 {
    let v = num(n);
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            '\t' | '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn css_font_family(family: &str, fallback: &str) -> String {
    let cleaned: String = family
        .chars()
        .filter(|c| {
            !c.is_control()
                && !matches!(
                    c,
                    '"' | '\'' | '\\' | '<' | '>' | ';' | '{' | '}' | '(' | ')' | '/'
                )
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        format!("'{trimmed}', {fallback}")
    }
}

fn svg_font_family(family: &str, fallback: &str) -> String {
    let cleaned: String = family
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '\'' | '<' | '>' | '&' | ';' | '{' | '}'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        fallback.to_owned()
    } else {
        format!("{}, {fallback}", escape_html(trimmed))
    }
}

fn sanitize_prose_token(raw: &str) -> String {
    raw.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    if max_chars <= 3 {
        return s.chars().take(max_chars).collect();
    }
    let mut out: String = s.chars().take(max_chars - 3).collect();
    while out.ends_with(' ') {
        out.pop();
    }
    out.push_str("...");
    out
}

fn curve_sample(pack: &StylePack, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    match pack.motion.curve {
        Curve::CubicOut => 1.0 - (1.0 - t).powi(3),
        Curve::CrispStep => (t * 6.0).ceil().min(6.0) / 6.0,
        Curve::Spring => {
            let (omega, zeta) = pack.spring_omega_zeta();
            let enter = finite_clamped(&pack.motion.enter_frames, 16.0, 1.0, 120.0);
            let dur = (enter / 30.0).max(0.18);
            let tau = t * dur;
            let y = if zeta < 1.0 - 1e-6 {
                let wd = omega * (1.0 - zeta * zeta).sqrt();
                1.0 - (-zeta * omega * tau).exp()
                    * ((wd * tau).cos() + (zeta * omega / wd) * (wd * tau).sin())
            } else if (zeta - 1.0).abs() <= 1e-6 {
                1.0 - (-omega * tau).exp() * (1.0 + omega * tau)
            } else {
                let s = (zeta * zeta - 1.0).sqrt();
                let r1 = -omega * (zeta - s);
                let r2 = -omega * (zeta + s);
                1.0 - (r2 * (r1 * tau).exp() - r1 * (r2 * tau).exp()) / (r2 - r1)
            };
            if y.is_finite() {
                y.clamp(-0.15, 1.35)
            } else {
                t
            }
        }
    }
}

fn css_easing(curve: Curve) -> &'static str {
    match curve {
        Curve::CubicOut => "cubic-bezier(0.22, 1, 0.36, 1)",
        Curve::Spring => "cubic-bezier(0.34, 1.45, 0.64, 1)",
        Curve::CrispStep => "steps(6, end)",
    }
}

fn curve_polyline_points(
    pack: &StylePack,
    x0: f64,
    y0: f64,
    w: f64,
    h: f64,
    steps: usize,
) -> String {
    let mut pts = String::new();
    let count = steps.max(2);
    for i in 0..=count {
        let t = i as f64 / count as f64;
        let y_val = curve_sample(pack, t);
        let px = x0 + t * w;
        // Map y in [0.0, 1.25] vertically so spring overshoot stays inside the chart area.
        let norm_y = (y_val / 1.25).clamp(-0.1, 1.0);
        let py = y0 + h - norm_y * h;
        if !pts.is_empty() {
            pts.push(' ');
        }
        let _ = write!(pts, "{px:.1},{py:.1}");
    }
    pts
}

fn embed_svg_in_box(svg: &str, x: f64, y: f64, w: f64, h: f64) -> String {
    let attrs = format!(
        r#"<svg x="{x:.1}" y="{y:.1}" width="{w:.1}" height="{h:.1}" preserveAspectRatio="xMidYMid meet" "#
    );
    svg.replacen("<svg ", &attrs, 1)
}

fn active_shader_label(pack: &StylePack) -> String {
    match pack
        .shader
        .as_ref()
        .filter(|s| s.preset != ShaderPreset::None)
    {
        Some(sh) => format!(
            "{} (intensity {:.2}, scale {:.2})",
            sh.preset.as_str(),
            finite_clamped(&sh.intensity, 0.55, 0.0, 1.0),
            finite_clamped(&sh.scale, 1.0, 0.25, 4.0)
        ),
        None => "none".to_owned(),
    }
}

fn render_html(
    scene: &Scene,
    pack: &StylePack,
    summary: &SceneSummary,
    checks: &[ContrastCheck],
    validation: &[String],
    artwork_svg: &str,
) -> String {
    let label = pack_label(pack);
    let label_esc = escape_html(label);
    let id_esc = escape_html(if pack.id.trim().is_empty() {
        "untitled"
    } else {
        pack.id.trim()
    });

    let bg = role_hex(&pack.palette, "bg");
    let surface = role_hex(&pack.palette, "surface");
    let ink = role_hex(&pack.palette, "ink");
    let muted = role_hex(&pack.palette, "muted");
    let accent = role_hex(&pack.palette, "accent");
    let on_accent = role_hex(&pack.palette, "on_accent");
    let border = role_hex(&pack.palette, "border");
    let danger = role_hex(&pack.palette, "danger");
    let on_danger = readable_on(pack.palette.rgb("danger"));

    let radius_px = finite_clamped(&pack.layout.radius_px, 8.0, 0.0, 64.0);
    let stroke_px = finite_clamped(&pack.layout.stroke_px, 2.0, 0.0, 12.0);
    let pad_px = finite_clamped(&pack.layout.pad_px, 32.0, 8.0, 128.0);
    let safe_margin_pct = finite_clamped(&pack.layout.safe_margin_pct, 8.0, 0.0, 30.0);
    let grain_opacity = finite_clamped(&pack.layout.grain_opacity, 0.04, 0.0, 0.25);

    let enter_frames = finite_clamped(&pack.motion.enter_frames, 16.0, 1.0, 120.0);
    let exit_frames = finite_clamped(&pack.motion.exit_frames, 10.0, 1.0, 120.0);
    let enter_ms = (enter_frames * 1000.0 / 30.0).round() as u32;
    let exit_ms = (exit_frames * 1000.0 / 30.0).round() as u32;
    let stiffness = finite_clamped(&pack.motion.spring_stiffness, 260.0, 20.0, 1200.0);
    let damping = finite_clamped(&pack.motion.spring_damping, 24.0, 1.0, 120.0);
    let (omega, zeta) = pack.spring_omega_zeta();
    let damping_regime = if zeta < 0.98 {
        "underdamped"
    } else if zeta <= 1.02 {
        "critically damped"
    } else {
        "overdamped"
    };

    let font_display = css_font_family(&pack.typography.display.family, "system-ui, sans-serif");
    let font_body = css_font_family(&pack.typography.body.family, "system-ui, sans-serif");
    let font_mono = css_font_family(&pack.typography.mono.family, "ui-monospace, monospace");

    let pass_count = checks.iter().filter(|c| c.passes()).count();
    let all_pass = pass_count == checks.len();
    let wcag_badge_class = if all_pass {
        "chip chip-pass"
    } else {
        "chip chip-fail"
    };
    let wcag_badge_text = if all_pass {
        format!("WCAG AA {pass_count}/{} pass", checks.len())
    } else {
        format!(
            "WCAG AA {pass_count}/{} ({} fail)",
            checks.len(),
            checks.len() - pass_count
        )
    };

    let key_temp_k = finite_clamped(&pack.scene3d.key_temp_k, 4800.0, 1800.0, 12000.0);
    let key_light_hex = to_hex(kelvin_rgb(key_temp_k));
    let world_bg_hex = safe_hex(&pack.scene3d.world_bg);
    let shader_summary = escape_html(&active_shader_label(pack));

    let mut out = String::with_capacity(18_000);
    let _ = write!(
        out,
        r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{label_esc} design system</title>
<style>
:root {{
  --bg: {bg};
  --surface: {surface};
  --ink: {ink};
  --muted: {muted};
  --accent: {accent};
  --on-accent: {on_accent};
  --border: {border};
  --danger: {danger};
  --on-danger: {on_danger};
  --radius: {radius_px:.1}px;
  --stroke: {stroke_px:.1}px;
  --pad: {pad_px:.1}px;
  --font-display: {font_display};
  --font-body: {font_body};
  --font-mono: {font_mono};
  --enter-ms: {enter_ms}ms;
  --exit-ms: {exit_ms}ms;
  --ease: {ease};
}}
"#,
        ease = css_easing(pack.motion.curve)
    );
    out.push_str(STYLESHEET);
    out.push_str("</style>\n</head>\n<body>\n");
    out.push_str(r##"<a class="skip-link" href="#main">Skip to content</a>"##);
    let _ = write!(
        out,
        r##"
<div class="page">
  <header class="site-header">
    <div>
      <h1>{label_esc}</h1>
      <p class="lead">Local design system snapshot saved from Atomic for pack {label_esc} ({id_esc}). Every swatch, specimen, curve, and contrast ratio reflects the current style pack with no external network requests.</p>
    </div>
    <div class="meta-row" aria-label="Pack status">
      <span class="{wcag_badge_class}">{wcag_badge_text}</span>
      <span class="chip">schema v{schema}</span>
      <span class="chip">look: {look}</span>
      <span class="chip">curve: {curve}</span>
    </div>
  </header>

  <nav class="section-nav" aria-label="Sections">
    <a href="#artwork">Artwork</a>
    <a href="#tokens">Tokens</a>
    <a href="#typography">Typography</a>
    <a href="#components">Components</a>
    <a href="#motion">Motion</a>
    <a href="#wcag">Contrast checks</a>
  </nav>

  <main id="main">
"##,
        schema = pack.schema_version,
        look = escape_html(pack.scene3d.look.title()),
        curve = escape_html(pack.motion.curve.as_str()),
    );

    // 1. Current SVG artwork section
    let blend_list = escape_html(&summary.blend_modes.join(", "));
    let _ = write!(
        out,
        r#"    <section id="artwork" aria-labelledby="heading-artwork">
      <h2 id="heading-artwork">Current SVG artwork</h2>
      <p class="section-note">The artwork uses the current palette. The table lists the fill and blend mode of each layer.</p>
      <div class="artwork-grid">
        <figure class="artwork-figure card">
          <div class="artwork-stage">{artwork_svg}</div>
          <figcaption>{layers} vector layer(s), viewport {w:.0} by {h:.0} units, blend modes: {blend_list}.</figcaption>
          <div class="local-links">
            <a href="./{stylescape_file}">Open stylescape.svg</a>
            <a href="./{study_file}">Open tabor-study.json</a>
          </div>
        </figure>
        <div class="card">
          <div class="table-wrap">
            <table>
              <thead>
                <tr>
                  <th scope="col">Layer</th>
                  <th scope="col">Fill</th>
                  <th scope="col">Blend</th>
                </tr>
              </thead>
              <tbody>
"#,
        layers = summary.layer_count,
        w = summary.width,
        h = summary.height,
        stylescape_file = STYLESCAPE_FILE,
        study_file = STUDY_FILE,
    );
    if scene.order.is_empty() {
        out.push_str(
            r#"                <tr><td colspan="3" class="muted">No vector layers in the current scene.</td></tr>
"#,
        );
    } else {
        for &id in &scene.order {
            if let Some(n) = scene.nodes.get(id) {
                let resolved_hex = pack
                    .palette
                    .get(&n.fill)
                    .map(safe_hex)
                    .unwrap_or_else(|| safe_hex(&n.fill));
                let _ = write!(
                    out,
                    r#"                <tr>
                  <td>{name}</td>
                  <td><span class="kv-value"><span class="dot" style="background:{resolved_hex}"></span>{fill}</span></td>
                  <td class="mono">{blend}</td>
                </tr>
"#,
                    name = escape_html(if n.name.is_empty() { "Layer" } else { &n.name }),
                    fill = escape_html(&n.fill),
                    blend = escape_html(&n.blend),
                );
            }
        }
    }
    out.push_str("              </tbody>\n            </table>\n          </div>\n        </div>\n      </div>\n    </section>\n");

    // 2. Real token swatches section
    out.push_str(
        r#"    <section id="tokens" aria-labelledby="heading-tokens">
      <h2 id="heading-tokens">Color and layout tokens</h2>
      <p class="section-note">Each palette token maps to its Kit semantic role and displays its hex value, relative luminance, and OKLab lightness.</p>
      <div class="swatch-grid">
"#,
    );
    for (role, kit_role, desc) in PALETTE_META {
        let hex = role_hex(&pack.palette, role);
        let raw_display = escape_html(&hex);
        let rgb = pack.palette.rgb(role);
        let text_col = readable_on(rgb);
        let lum = rel_luminance(rgb);
        let lab = oklab(rgb);
        let _ = write!(
            out,
            r#"        <article class="swatch-card">
          <div class="swatch-tile" style="background:{hex};color:{text_col}">
            <span>{role}</span>
            <span>{raw_display}</span>
          </div>
          <div class="swatch-meta">
            <strong>--kit-{kit_role}</strong>
            <div class="muted">{desc}</div>
            <div class="mono muted">L* {lab_l:.2} | Y {lum:.3}</div>
          </div>
        </article>
"#,
            lab_l = lab[0],
        );
    }
    out.push_str(
        "      </div>\n      <div class=\"kv-grid\" aria-label=\"Layout and scene tokens\">\n",
    );
    let _ = write!(
        out,
        r#"        <div class="kv"><span class="kv-label">Corner radius</span><span class="kv-value">{radius_px:.1} px</span></div>
        <div class="kv"><span class="kv-label">Stroke width</span><span class="kv-value">{stroke_px:.1} px</span></div>
        <div class="kv"><span class="kv-label">Container padding</span><span class="kv-value">{pad_px:.1} px</span></div>
        <div class="kv"><span class="kv-label">Safe margin</span><span class="kv-value">{safe_margin_pct:.1}%</span></div>
        <div class="kv"><span class="kv-label">Grain opacity</span><span class="kv-value">{grain_opacity:.3}</span></div>
        <div class="kv"><span class="kv-label">3D key light</span><span class="kv-value"><span class="dot" style="background:{key_light_hex}"></span>{key_temp_k:.0} K</span></div>
        <div class="kv"><span class="kv-label">3D world background</span><span class="kv-value"><span class="dot" style="background:{world_bg_hex}"></span>{world_bg_hex}</span></div>
        <div class="kv"><span class="kv-label">Shader preset</span><span class="kv-value">{shader_summary}</span></div>
"#
    );
    out.push_str("      </div>\n    </section>\n");

    // 3. Typography scale section
    out.push_str(
        r#"    <section id="typography" aria-labelledby="heading-typography">
      <h2 id="heading-typography">Typography scale</h2>
      <p class="section-note">Each role previews its configured family, weight, line height, and tracking. Display sizes clamp on narrow viewports so mobile checks remain legible.</p>
      <div class="type-list">
"#,
    );
    let mono_specimen = format!(
        "radius={}px | stroke={}px | curve={}",
        radius_px.round() as i64,
        stroke_px.round() as i64,
        pack.motion.curve.as_str()
    );
    for (role_key, role_title) in TYPE_META {
        if let Some(tr) = pack.typography.role(role_key) {
            let sample = match role_key {
                "display" => label,
                "headline" => "Measured color and type rules",
                "lower_third" => "Scene layer and token reference",
                "body" => {
                    "Readable body copy tests line height, tracking, and surface contrast across real controls."
                }
                "caption" => "Figure 1. Local preview exported on save.",
                _ => &mono_specimen,
            };
            write_type_row(&mut out, role_key, role_title, tr, sample);
        }
    }
    out.push_str("      </div>\n    </section>\n");

    // 4. Live accessible component specimens
    out.push_str(
        r#"    <section id="components" aria-labelledby="heading-components">
      <h2 id="heading-components">Live accessible component specimens</h2>
      <p class="section-note">Interactive native controls styled directly from the pack tokens. Focus rings, labels, error text, and live regions remain active for keyboard and screen reader testing.</p>
      <div class="specimen-grid">
        <div class="card">
          <div class="btn-row" role="group" aria-label="Button specimens">
            <button type="button" class="btn btn-primary" data-specimen-action="save">Save version</button>
            <button type="button" class="btn btn-secondary" data-specimen-action="export">Export SVG</button>
            <button type="button" class="btn btn-danger" data-specimen-action="discard">Discard draft</button>
            <button type="button" class="btn btn-secondary btn-toggle" aria-pressed="false" data-specimen-action="toggle">Grid overlay</button>
            <button type="button" class="btn btn-secondary" disabled>Locked</button>
          </div>
          <div class="callout" role="status">Saved locally to .atomic-generated with atomic file replacement.</div>
          <div class="callout callout-danger" role="alert">Contrast failure blocks publishing until text and surface pairs pass AA.</div>
          <div id="specimen-live" class="live-region" aria-live="polite">Activate any specimen button to verify focus and live status output.</div>
          <details class="disclosure">
            <summary>Guardrails and notes</summary>
            <ul>
"#,
    );
    if let Some(g) = &pack.guardrails {
        if let Some(vp) = &g.voice_policy {
            let _ = writeln!(
                out,
                "              <li>Voice policy: {}</li>",
                escape_html(vp)
            );
        }
        if let Some(v) = g.ban_unrequested_gradients {
            let _ = writeln!(out, "              <li>Ban unrequested gradients: {v}</li>");
        }
        if let Some(v) = g.ban_filler_badges {
            let _ = writeln!(out, "              <li>Ban filler badges: {v}</li>");
        }
        if let Some(v) = g.require_source_for_charts {
            let _ = writeln!(out, "              <li>Require source for charts: {v}</li>");
        }
        if let Some(notes) = &g.notes {
            for note in notes {
                let _ = writeln!(out, "              <li>{}</li>", escape_html(note));
            }
        }
    } else {
        out.push_str("              <li>No custom guardrails set on this pack.</li>\n");
    }
    out.push_str(
        r#"            </ul>
          </details>
        </div>
        <form class="card" aria-label="Accessible form specimen" onsubmit="return false;">
          <div class="field">
            <label for="spec-title">Project title</label>
            <input id="spec-title" type="text" value="" placeholder="First mark" aria-describedby="spec-title-help">
            <p id="spec-title-help" class="field-help">Used as the heading on the local preview page.</p>
          </div>
          <div class="field">
            <label for="spec-role">Export target</label>
            <select id="spec-role">
              <option value="svg">SVG vector</option>
              <option value="stylescape">Slate stylescape</option>
              <option value="study">Tabor study JSON</option>
            </select>
          </div>
          <div class="field">
            <label for="spec-hex">Accent hex</label>
            <input id="spec-hex" type="text" value="invalid" aria-invalid="true" aria-describedby="spec-hex-err">
            <p id="spec-hex-err" class="field-error">Enter a six-digit hex value such as #ffce58.</p>
          </div>
          <div class="check-row">
            <input id="spec-aa" type="checkbox" checked>
            <label for="spec-aa">Enforce WCAG AA contrast before export</label>
          </div>
        </form>
      </div>
    </section>
"#,
    );

    // 5. Motion profile section
    let curve_pts = curve_polyline_points(pack, 28.0, 20.0, 324.0, 128.0, 48);
    let _ = write!(
        out,
        r#"    <section id="motion" aria-labelledby="heading-motion">
      <h2 id="heading-motion">Motion profile</h2>
      <p class="section-note">Entrance and exit durations convert from 30 fps frame counts. Animations pause automatically when reduced motion is enabled in the browser or operating system.</p>
      <div class="motion-grid">
        <div class="card">
          <svg viewBox="0 0 380 176" width="100%" role="img" aria-label="Motion curve graph for {curve}">
            <rect x="28" y="20" width="324" height="128" rx="4" fill="{bg}" stroke="{border}" stroke-width="1"/>
            <line x1="28" y1="45.6" x2="352" y2="45.6" stroke="{border}" stroke-dasharray="4 4"/>
            <polyline fill="none" stroke="{accent}" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" points="{curve_pts}"/>
            <text x="28" y="164" fill="{muted}" font-size="11" font-family="ui-monospace, monospace">t=0</text>
            <text x="320" y="164" fill="{muted}" font-size="11" font-family="ui-monospace, monospace">t=1</text>
            <text x="356" y="49" fill="{muted}" font-size="10" font-family="ui-monospace, monospace">1.0</text>
          </svg>
        </div>
        <div class="motion-stage">
          <div class="kv-grid">
            <div class="kv"><span class="kv-label">Curve</span><span class="kv-value">{curve}</span></div>
            <div class="kv"><span class="kv-label">Enter / Exit</span><span class="kv-value">{enter_ms} ms / {exit_ms} ms</span></div>
            <div class="kv"><span class="kv-label">Stiffness / Damping</span><span class="kv-value">{stiffness:.0} / {damping:.0}</span></div>
            <div class="kv"><span class="kv-label">Oscillator</span><span class="kv-value">w {omega:.2}, z {zeta:.2} ({damping_regime})</span></div>
          </div>
          <div class="motion-track" aria-hidden="true">
            <div id="motion-puck" class="motion-puck"></div>
          </div>
          <div style="margin-top:12px">
            <button id="motion-replay" type="button" class="btn btn-primary">Replay entrance</button>
          </div>
        </div>
      </div>
    </section>
"#,
        curve = escape_html(pack.motion.curve.as_str()),
    );

    // 6. WCAG contrast checks section
    out.push_str(
        r#"    <section id="wcag" aria-labelledby="heading-wcag">
      <h2 id="heading-wcag">Contrast checks</h2>
      <p class="section-note">Contrast ratios use WCAG 2 relative luminance across the four required Style Pack pairs.</p>
      <div class="card table-wrap">
        <table>
          <thead>
            <tr>
              <th scope="col">Pair</th>
              <th scope="col">Preview</th>
              <th scope="col">Colors</th>
              <th scope="col">Measured</th>
              <th scope="col">Minimum</th>
              <th scope="col">Status</th>
            </tr>
          </thead>
          <tbody>
"#,
    );
    for c in checks {
        let fg_hex = role_hex(&pack.palette, c.fg);
        let bg_hex = role_hex(&pack.palette, c.bg);
        let status_cls = if c.passes() {
            "status-pass"
        } else {
            "status-fail"
        };
        let status_txt = if c.passes() { "PASS" } else { "FAIL" };
        let _ = write!(
            out,
            r#"            <tr>
              <td class="mono">{pair_fg} on {pair_bg}</td>
              <td><span class="pair-pill" style="color:{fg_hex};background:{bg_hex}">Aa Sample</span></td>
              <td class="mono">{fg_hex} / {bg_hex}</td>
              <td class="mono">{ratio:.2}:1</td>
              <td class="mono">{min:.1}:1</td>
              <td><span class="{status_cls}">{status_txt}</span></td>
            </tr>
"#,
            pair_fg = c.fg,
            pair_bg = c.bg,
            ratio = c.ratio,
            min = c.min,
        );
    }
    out.push_str("          </tbody>\n        </table>\n");
    if !validation.is_empty() {
        out.push_str("        <ul class=\"validation-list\" aria-label=\"Validation findings\">\n");
        for err in validation {
            let _ = writeln!(
                out,
                "          <li>{}</li>",
                escape_html(err.split(" (got ").next().unwrap_or(err))
            );
        }
        out.push_str("        </ul>\n");
    }
    out.push_str("      </div>\n    </section>\n  </main>\n</div>\n<script>\n");
    out.push_str(SCRIPT);
    out.push_str("</script>\n</body>\n</html>\n");
    out
}

fn write_type_row(out: &mut String, role_key: &str, role_title: &str, tr: &TypeRole, sample: &str) {
    let fallback = if role_key == "mono" {
        "ui-monospace, monospace"
    } else {
        "system-ui, sans-serif"
    };
    let css_family = css_font_family(&tr.family, fallback);
    let weight = finite_clamped(&tr.weight, 400.0, 100.0, 900.0).round() as u32;
    let size_px = finite_clamped(&tr.size_px, 16.0, 10.0, 320.0);
    let preview_min = (size_px * 0.45).clamp(13.0, 34.0);
    let preview_max = size_px.min(64.0);
    let line_height = finite_clamped(&tr.line_height, 1.3, 0.9, 2.4);
    let tracking = finite_clamped(&tr.tracking, 0.0, -0.1, 0.3);
    let _ = write!(
        out,
        r#"        <div class="type-row">
          <div class="type-head">
            <span>{role_title} ({role_key})</span>
            <span>{fam_esc} | {weight} | {size_px:.0}px / {line_height:.2} | tracking {tracking:.2}em</span>
          </div>
          <p class="type-sample" style="font-family:{css_family};font-weight:{weight};font-size:clamp({preview_min:.1}px, 3vw, {preview_max:.1}px);line-height:{line_height:.2};letter-spacing:{tracking:.3}em">{sample_esc}</p>
        </div>
"#,
        fam_esc = escape_html(&tr.family),
        sample_esc = escape_html(sample),
    );
}

fn render_stylescape(
    pack: &StylePack,
    summary: &SceneSummary,
    checks: &[ContrastCheck],
    artwork_svg: &str,
) -> String {
    let label = escape_html(&truncate_chars(pack_label(pack), 42));
    let id_esc = escape_html(&truncate_chars(
        if pack.id.trim().is_empty() {
            "untitled"
        } else {
            pack.id.trim()
        },
        32,
    ));

    let bg = role_hex(&pack.palette, "bg");
    let surface = role_hex(&pack.palette, "surface");
    let ink = role_hex(&pack.palette, "ink");
    let muted = role_hex(&pack.palette, "muted");
    let accent = role_hex(&pack.palette, "accent");
    let on_accent = role_hex(&pack.palette, "on_accent");
    let border = role_hex(&pack.palette, "border");
    let danger = role_hex(&pack.palette, "danger");
    let on_danger = readable_on(pack.palette.rgb("danger"));

    let radius = finite_clamped(&pack.layout.radius_px, 8.0, 0.0, 24.0);
    let stroke = finite_clamped(&pack.layout.stroke_px, 2.0, 1.0, 6.0);
    let pad = finite_clamped(&pack.layout.pad_px, 32.0, 8.0, 128.0);
    let grain = finite_clamped(&pack.layout.grain_opacity, 0.04, 0.0, 0.25);

    let font_display = svg_font_family(&pack.typography.display.family, "sans-serif");
    let font_body = svg_font_family(&pack.typography.body.family, "sans-serif");
    let font_mono = svg_font_family(&pack.typography.mono.family, "monospace");

    let pass_count = checks.iter().filter(|c| c.passes()).count();
    let all_pass = pass_count == checks.len();
    let badge_fill = if all_pass { &accent } else { &danger };
    let badge_text = if all_pass {
        on_accent.as_str()
    } else {
        on_danger
    };

    let key_temp = finite_clamped(&pack.scene3d.key_temp_k, 4800.0, 1800.0, 12000.0);
    let key_hex = to_hex(kelvin_rgb(key_temp));
    let world_hex = safe_hex(&pack.scene3d.world_bg);
    let roughness = finite_clamped(&pack.scene3d.roughness_base, 0.45, 0.0, 1.0);
    let key_fill = finite_clamped(&pack.scene3d.key_fill_ratio, 3.5, 1.0, 16.0);

    let enter_frames = finite_clamped(&pack.motion.enter_frames, 16.0, 1.0, 120.0);
    let exit_frames = finite_clamped(&pack.motion.exit_frames, 10.0, 1.0, 120.0);
    let stiffness = finite_clamped(&pack.motion.spring_stiffness, 260.0, 20.0, 1200.0);
    let damping = finite_clamped(&pack.motion.spring_damping, 24.0, 1.0, 120.0);
    let (omega, zeta) = pack.spring_omega_zeta();

    let embedded_art = embed_svg_in_box(artwork_svg, 72.0, 164.0, 568.0, 428.0);
    let curve_pts = curve_polyline_points(pack, 636.0, 704.0, 408.0, 96.0, 40);

    let mut out = String::with_capacity(10_000);
    let _ = write!(
        out,
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1600 900" width="1600" height="900" role="img" aria-labelledby="stylescape-title">
  <title id="stylescape-title">{label} Slate stylescape</title>
  <rect x="0" y="0" width="1600" height="900" fill="{bg}"/>
  <rect x="16" y="16" width="1568" height="868" rx="{radius:.1}" fill="none" stroke="{border}" stroke-width="1"/>
  <rect x="48" y="42" width="10" height="44" rx="3" fill="{accent}"/>
  <text x="72" y="68" fill="{ink}" font-family="{font_display}" font-size="30" font-weight="700">{label}</text>
  <text x="72" y="90" fill="{muted}" font-family="{font_mono}" font-size="13">{id_esc} | schema v{schema} | look {look} | curve {curve}</text>
  <rect x="1376" y="46" width="176" height="36" rx="18" fill="{badge_fill}"/>
  <text x="1464" y="69" text-anchor="middle" fill="{badge_text}" font-family="{font_mono}" font-size="13" font-weight="700">WCAG AA {pass_count}/{total}</text>

  <rect x="48" y="114" width="616" height="504" rx="{radius:.1}" fill="{surface}" stroke="{border}" stroke-width="{stroke:.1}"/>
  <text x="72" y="144" fill="{muted}" font-family="{font_mono}" font-size="12" font-weight="600">ARTWORK | {layers} LAYERS | {w:.0}x{h:.0}</text>
  <rect x="68" y="158" width="576" height="440" rx="{inner_r:.1}" fill="{bg}" stroke="{border}" stroke-width="1"/>
  {embedded_art}

  <rect x="688" y="114" width="864" height="252" rx="{radius:.1}" fill="{surface}" stroke="{border}" stroke-width="{stroke:.1}"/>
  <text x="712" y="144" fill="{muted}" font-family="{font_mono}" font-size="12" font-weight="600">PALETTE TOKENS</text>
"##,
        schema = pack.schema_version,
        look = escape_html(pack.scene3d.look.title()),
        curve = escape_html(pack.motion.curve.as_str()),
        total = checks.len(),
        layers = summary.layer_count,
        w = summary.width,
        h = summary.height,
        inner_r = (radius * 0.75).max(2.0),
    );

    // 8 swatches in 4x2 grid inside palette card
    for (idx, role) in REQUIRED_PALETTE.iter().enumerate() {
        let col = idx % 4;
        let row = idx / 4;
        let sx = 712.0 + col as f64 * 206.0;
        let sy = 160.0 + row as f64 * 96.0;
        let hex = role_hex(&pack.palette, role);
        let fg = readable_on(pack.palette.rgb(role));
        let _ = write!(
            out,
            r##"  <rect x="{sx:.1}" y="{sy:.1}" width="194" height="82" rx="{r:.1}" fill="{hex}" stroke="{border}" stroke-width="1"/>
  <text x="{tx:.1}" y="{ty1:.1}" fill="{fg}" font-family="{font_mono}" font-size="13" font-weight="700">{role}</text>
  <text x="{tx:.1}" y="{ty2:.1}" fill="{fg}" font-family="{font_mono}" font-size="12">{hex}</text>
"##,
            r = (radius * 0.6).clamp(2.0, 12.0),
            tx = sx + 12.0,
            ty1 = sy + 30.0,
            ty2 = sy + 64.0,
        );
    }

    // Typography & UI specimen card
    let display_fam = escape_html(&truncate_chars(&pack.typography.display.family, 24));
    let body_fam = escape_html(&truncate_chars(&pack.typography.body.family, 24));
    let mono_fam = escape_html(&truncate_chars(&pack.typography.mono.family, 24));
    let disp_sz = finite_clamped(&pack.typography.display.size_px, 96.0, 12.0, 320.0);
    let body_sz = finite_clamped(&pack.typography.body.size_px, 28.0, 10.0, 120.0);
    let mono_sz = finite_clamped(&pack.typography.mono.size_px, 24.0, 10.0, 120.0);
    let _ = write!(
        out,
        r##"  <rect x="688" y="388" width="864" height="230" rx="{radius:.1}" fill="{surface}" stroke="{border}" stroke-width="{stroke:.1}"/>
  <text x="712" y="418" fill="{muted}" font-family="{font_mono}" font-size="12" font-weight="600">TYPOGRAPHY AND COMPONENT SPECIMENS</text>
  <text x="712" y="468" fill="{ink}" font-family="{font_display}" font-size="40" font-weight="700">{label}</text>
  <text x="712" y="500" fill="{muted}" font-family="{font_body}" font-size="16">Display {display_fam} ({disp_sz:.0}px) | Body {body_fam} ({body_sz:.0}px) | Mono {mono_fam} ({mono_sz:.0}px)</text>
  <rect x="712" y="532" width="164" height="44" rx="{radius:.1}" fill="{accent}"/>
  <text x="794" y="559" text-anchor="middle" fill="{on_accent}" font-family="{font_body}" font-size="14" font-weight="700">Save version</text>
  <rect x="892" y="532" width="152" height="44" rx="{radius:.1}" fill="{bg}" stroke="{border}" stroke-width="{stroke:.1}"/>
  <text x="968" y="559" text-anchor="middle" fill="{ink}" font-family="{font_body}" font-size="14" font-weight="600">Export SVG</text>
  <rect x="1060" y="532" width="144" height="44" rx="{radius:.1}" fill="{danger}"/>
  <text x="1132" y="559" text-anchor="middle" fill="{on_danger}" font-family="{font_body}" font-size="14" font-weight="700">Discard</text>
  <rect x="1220" y="532" width="308" height="44" rx="{radius:.1}" fill="{bg}" stroke="{border}" stroke-width="1"/>
  <text x="1236" y="559" fill="{muted}" font-family="{font_mono}" font-size="13">token.radius = {radius:.0}px</text>
"##
    );

    // Bottom left: WCAG contrast checks
    let _ = write!(
        out,
        r##"  <rect x="48" y="642" width="536" height="214" rx="{radius:.1}" fill="{surface}" stroke="{border}" stroke-width="{stroke:.1}"/>
  <text x="72" y="672" fill="{muted}" font-family="{font_mono}" font-size="12" font-weight="600">WCAG CONTRAST CHECKS</text>
"##
    );
    for (idx, c) in checks.iter().enumerate() {
        let y = 692.0 + idx as f64 * 38.0;
        let fg_hex = role_hex(&pack.palette, c.fg);
        let bg_hex = role_hex(&pack.palette, c.bg);
        let p_fill = if c.passes() { &accent } else { &danger };
        let p_txt = if c.passes() {
            on_accent.as_str()
        } else {
            on_danger
        };
        let st = if c.passes() { "PASS" } else { "FAIL" };
        let _ = write!(
            out,
            r##"  <rect x="72" y="{y:.1}" width="92" height="28" rx="4" fill="{bg_hex}" stroke="{border}" stroke-width="1"/>
  <text x="118" y="{ty:.1}" text-anchor="middle" fill="{fg_hex}" font-family="{font_body}" font-size="13" font-weight="700">Aa</text>
  <text x="180" y="{ty:.1}" fill="{ink}" font-family="{font_mono}" font-size="13">{pair_fg} / {pair_bg}</text>
  <text x="366" y="{ty:.1}" fill="{muted}" font-family="{font_mono}" font-size="13">{ratio:.2}:1 (&gt;={min:.1})</text>
  <rect x="498" y="{y:.1}" width="64" height="26" rx="13" fill="{p_fill}"/>
  <text x="530" y="{ty:.1}" text-anchor="middle" fill="{p_txt}" font-family="{font_mono}" font-size="11" font-weight="700">{st}</text>
"##,
            ty = y + 18.0,
            pair_fg = c.fg,
            pair_bg = c.bg,
            ratio = c.ratio,
            min = c.min,
        );
    }

    // Bottom center: Motion curve card
    let _ = write!(
        out,
        r##"  <rect x="608" y="642" width="464" height="214" rx="{radius:.1}" fill="{surface}" stroke="{border}" stroke-width="{stroke:.1}"/>
  <text x="632" y="672" fill="{muted}" font-family="{font_mono}" font-size="12" font-weight="600">MOTION | {curve}</text>
  <rect x="632" y="692" width="416" height="114" rx="4" fill="{bg}" stroke="{border}" stroke-width="1"/>
  <line x1="632" y1="723.2" x2="1048" y2="723.2" stroke="{border}" stroke-dasharray="4 4"/>
  <polyline fill="none" stroke="{accent}" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" points="{curve_pts}"/>
  <text x="632" y="834" fill="{muted}" font-family="{font_mono}" font-size="12">enter {enter_frames:.0}f / exit {exit_frames:.0}f | k {stiffness:.0} c {damping:.0} | w {omega:.1} z {zeta:.2}</text>
"##,
        curve = escape_html(pack.motion.curve.as_str()),
    );

    // Bottom right: 3D, layout, shader mood card
    let shader_short = escape_html(&truncate_chars(&active_shader_label(pack), 34));
    let _ = write!(
        out,
        r##"  <rect x="1096" y="642" width="456" height="214" rx="{radius:.1}" fill="{surface}" stroke="{border}" stroke-width="{stroke:.1}"/>
  <text x="1120" y="672" fill="{muted}" font-family="{font_mono}" font-size="12" font-weight="600">3D MOOD AND LAYOUT</text>
  <circle cx="1136" cy="708" r="12" fill="{key_hex}" stroke="{border}" stroke-width="1"/>
  <text x="1158" y="713" fill="{ink}" font-family="{font_mono}" font-size="13">Key light {key_temp:.0} K | fill {key_fill:.1}:1</text>
  <circle cx="1136" cy="746" r="12" fill="{world_hex}" stroke="{border}" stroke-width="1"/>
  <text x="1158" y="751" fill="{ink}" font-family="{font_mono}" font-size="13">Look {look} | rough {roughness:.2} | {world_hex}</text>
  <text x="1120" y="792" fill="{muted}" font-family="{font_mono}" font-size="13">Pad {pad:.0}px | radius {radius:.0}px | grain {grain:.3}</text>
  <text x="1120" y="826" fill="{muted}" font-family="{font_mono}" font-size="13">Shader: {shader_short}</text>
</svg>
"##,
        look = escape_html(pack.scene3d.look.title()),
    );

    out
}

fn render_study_json(
    pack: &StylePack,
    summary: &SceneSummary,
    checks: &[ContrastCheck],
    validation: &[String],
) -> Result<Vec<u8>, String> {
    let label = sanitize_prose_token(pack_label(pack));
    let fail_count = checks.iter().filter(|c| !c.passes()).count();
    let total_checks = checks.len();
    let worst = checks.iter().min_by(|a, b| a.ratio.total_cmp(&b.ratio));

    let title_raw = if fail_count == 0 {
        format!(
            "{label} passes all {total_checks} WCAG contrast checks with {} vector layers",
            summary.layer_count
        )
    } else {
        format!(
            "{label} fails {fail_count} of {total_checks} WCAG contrast checks with {} vector layers",
            summary.layer_count
        )
    };
    let title = truncate_chars(&title_raw, 120);

    let answer_raw = match (fail_count, worst) {
        (0, Some(w)) => format!(
            "{label} passes all {total_checks} Style Pack WCAG contrast checks, with the lowest measured pair at {:.2}:1 for {} on {}. The saved canvas contains {} vector layers, 8 color tokens, 6 type roles, and a {} motion curve. Browser font matching remains unverified until inspected with locally installed fonts.",
            w.ratio,
            w.fg,
            w.bg,
            summary.layer_count,
            pack.motion.curve.as_str()
        ),
        (_, Some(w)) => format!(
            "{label} fails {fail_count} of {total_checks} Style Pack WCAG contrast checks, with the lowest measured pair at {:.2}:1 for {} on {} against a {:.1}:1 floor. Adjust the failing palette colors before sharing this pack, while keeping the {} vector layers and {} motion tokens intact. Browser font matching remains unverified until inspected locally.",
            w.ratio,
            w.fg,
            w.bg,
            w.min,
            summary.layer_count,
            pack.motion.curve.as_str()
        ),
        _ => format!(
            "{label} generated local design system files for {} vector layers and 8 color tokens.",
            summary.layer_count
        ),
    };
    let answer = truncate_chars(&answer_raw, 400);

    let pair_details: Vec<String> = checks
        .iter()
        .map(|c| {
            format!(
                "{} ({}) on {} ({}) is {:.2}:1 (floor {:.1}:1)",
                c.fg,
                role_hex(&pack.palette, c.fg),
                c.bg,
                role_hex(&pack.palette, c.bg),
                c.ratio,
                c.min
            )
        })
        .collect();

    let wcag_claim = if fail_count == 0 {
        format!("All {total_checks} required palette pairs meet WCAG AA contrast floors.")
    } else {
        format!(
            "{fail_count} of {total_checks} required palette pairs fall below WCAG AA contrast floors."
        )
    };
    let validation_note = if validation.is_empty() {
        "Pack schema validation returned 0 errors.".to_owned()
    } else {
        format!(
            "Pack schema validation reported {} issue(s).",
            validation.len()
        )
    };
    let wcag_evidence = format!(
        "Measured sRGB relative luminance ratios across the {total_checks} Style Pack pairs: {}. {validation_note}",
        pair_details.join(", ")
    );

    let (art_claim, art_evidence) = if summary.layer_count == 0 {
        (
            "The saved scene contains 0 vector layers, so the local preview falls back to a blank 512 by 512 frame.".to_owned(),
            "Figure 1 renders the empty 512 by 512 fallback viewport alongside all 8 palette swatches so token checks stay legible before artwork is added.".to_owned(),
        )
    } else {
        (
            format!(
                "The saved artwork exports {} vector layer(s) to the local stylescape and design system page.",
                summary.layer_count
            ),
            format!(
                "Figure 1 renders the current Scene::svg output at {:.0} by {:.0} units beside all 8 palette swatches. Out of {} layer(s), {} bind directly to palette roles and {} use literal hex fills. Blend modes present: {}.",
                summary.width,
                summary.height,
                summary.layer_count,
                summary.palette_bound,
                summary.literal_hex,
                summary.blend_modes.join(", ")
            ),
        )
    };

    let type_sizes: Vec<f64> = TYPE_META
        .iter()
        .filter_map(|(k, _)| pack.typography.role(k))
        .map(|r| finite_clamped(&r.size_px, 16.0, 8.0, 320.0))
        .collect();
    let min_px = type_sizes
        .iter()
        .copied()
        .fold(f64::INFINITY, f64::min)
        .min(320.0);
    let max_px = type_sizes.iter().copied().fold(0.0, f64::max);

    let enter_frames = finite_clamped(&pack.motion.enter_frames, 16.0, 1.0, 120.0);
    let exit_frames = finite_clamped(&pack.motion.exit_frames, 10.0, 1.0, 120.0);
    let enter_ms = (enter_frames * 1000.0 / 30.0).round() as u32;
    let exit_ms = (exit_frames * 1000.0 / 30.0).round() as u32;
    let (omega, zeta) = pack.spring_omega_zeta();

    let tokens_claim =
        "Typography, motion, and 3D lighting tokens resolve cleanly for local preview.".to_owned();
    let tokens_evidence = format!(
        "The pack defines 6 type roles spanning {:.0} px to {:.0} px using {} for display, {} for body, and {} for mono. Layout sets {:.0} px radius, {:.0} px stroke, {:.0} px padding, and {:.2} grain opacity. Motion uses the {} curve over {:.0} enter frames ({enter_ms} ms at 30 fps) and {:.0} exit frames ({exit_ms} ms), with spring stiffness {:.0}, damping {:.0} (omega {omega:.2} rad/s, zeta {zeta:.2}). The 3D preset is {} at {:.0} K key light and {:.2} roughness, with shader preset {}.",
        min_px,
        max_px,
        sanitize_prose_token(&pack.typography.display.family),
        sanitize_prose_token(&pack.typography.body.family),
        sanitize_prose_token(&pack.typography.mono.family),
        finite_clamped(&pack.layout.radius_px, 8.0, 0.0, 64.0),
        finite_clamped(&pack.layout.stroke_px, 2.0, 0.0, 12.0),
        finite_clamped(&pack.layout.pad_px, 32.0, 0.0, 128.0),
        finite_clamped(&pack.layout.grain_opacity, 0.04, 0.0, 0.25),
        pack.motion.curve.as_str(),
        enter_frames,
        exit_frames,
        finite_clamped(&pack.motion.spring_stiffness, 260.0, 20.0, 1200.0),
        finite_clamped(&pack.motion.spring_damping, 24.0, 1.0, 120.0),
        pack.scene3d.look.title(),
        finite_clamped(&pack.scene3d.key_temp_k, 4800.0, 1800.0, 12000.0),
        finite_clamped(&pack.scene3d.roughness_base, 0.45, 0.0, 1.0),
        active_shader_label(pack),
    );

    let study = TaborStudy {
        kind: "research",
        provider: "gemini",
        title,
        answer,
        body: TaborBody {
            findings: vec![
                TaborFinding {
                    claim: wcag_claim,
                    evidence: wcag_evidence,
                    source: None,
                },
                TaborFinding {
                    claim: art_claim,
                    evidence: art_evidence,
                    source: None,
                },
                TaborFinding {
                    claim: tokens_claim,
                    evidence: tokens_evidence,
                    source: None,
                },
            ],
            unknowns: "Local HTML rendering uses system fallback fonts when the named families are not installed, because the generated page makes no network requests. Open the generated page at 200 percent zoom and with reduced motion enabled to confirm layout stability. Replace the local stylescape.svg path with an uploaded HTTPS image before publishing to Tabor.".to_owned(),
            sources: Vec::new(),
            figures: vec![TaborFigure {
                image: STYLESCAPE_FILE.to_owned(),
                caption: format!(
                    "Figure 1. Standalone SVG stylescape for {label} displaying the current vector artwork, 8 palette swatches, 6 type roles, motion curve plot, and {total_checks} WCAG contrast checks."
                ),
            }],
        },
    };

    let mut bytes = serde_json::to_vec_pretty(&study).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{Guardrails, Nudge, ShaderConfig, editorial_warm, presets};
    use crate::scene::Node;
    use std::fs;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_root(tag: &str) -> PathBuf {
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("atomic-article-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_scene() -> Scene {
        let mut s = Scene::default();
        s.add(Node::new("Frame", 0.0, 0.0));
        s.add(Node::new("Circle", 48.0, 56.0));
        let mut tri = Node::new("Triangle", 200.0, 140.0);
        tri.fill = "ink".into();
        tri.blend = "multiply".into();
        s.add(tri);
        s
    }

    #[test]
    fn refresh_writes_all_local_artifacts_atomically() {
        let root = temp_root("writes-all");
        let scene = sample_scene();
        let pack = editorial_warm();

        refresh(&root, &scene, &pack).unwrap();

        let entries: Vec<String> = fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(entries, vec![GENERATED_DIR]);

        let out_dir = root.join(GENERATED_DIR);
        let mut gen_files: Vec<String> = fs::read_dir(&out_dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        gen_files.sort();
        assert_eq!(gen_files, vec![HTML_FILE, STYLESCAPE_FILE, STUDY_FILE]);

        // Verify HTML content
        let html = fs::read_to_string(out_dir.join(HTML_FILE)).unwrap();
        assert!(html.starts_with("<!doctype html>"));
        for role in REQUIRED_PALETTE {
            let hex = pack.palette.get(role).unwrap();
            assert!(html.contains(hex), "missing swatch {role} ({hex})");
        }
        assert!(html.contains("Source Sans 3"));
        assert!(html.contains("IBM Plex Mono"));
        assert!(html.contains("role=\"status\""));
        assert!(html.contains("role=\"alert\""));
        assert!(html.contains("aria-invalid=\"true\""));
        assert!(html.contains("prefers-reduced-motion"));
        assert!(html.contains("<svg xmlns=\"http://www.w3.org/2000/svg\""));
        assert!(html.contains("16.66:1"));
        assert!(html.contains("PASS"));

        // Verify standalone stylescape.svg parses as valid XML
        let svg = fs::read_to_string(out_dir.join(STYLESCAPE_FILE)).unwrap();
        let doc = roxmltree::Document::parse(&svg).unwrap();
        assert_eq!(doc.root_element().tag_name().name(), "svg");
        assert!(svg.contains("WCAG AA 4/4"));
        assert!(svg.contains("#ffce58"));

        // Verify Tabor study JSON matches study.json schema
        let study: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out_dir.join(STUDY_FILE)).unwrap()).unwrap();
        assert_eq!(study["type"], "research");
        assert_eq!(study["provider"], "gemini");
        let title = study["title"].as_str().unwrap();
        let answer = study["answer"].as_str().unwrap();
        assert!(title.chars().count() <= 120, "title too long: {title}");
        assert!(answer.chars().count() <= 400, "answer too long: {answer}");
        let findings = study["body"]["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 3);
        assert!(
            findings
                .iter()
                .any(|f| f["evidence"].as_str().unwrap().contains("Figure 1")),
            "expected a finding to cite Figure 1"
        );
        assert!(study["body"]["sources"].as_array().unwrap().is_empty());
        assert_eq!(study["body"]["figures"][0]["image"], STYLESCAPE_FILE);
        assert!(
            study["body"]["figures"][0]["caption"]
                .as_str()
                .unwrap()
                .starts_with("Figure 1.")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn escapes_untrusted_content_in_html_svg_and_json() {
        let root = temp_root("escape");
        let mut scene = Scene::default();
        let mut node = Node::new("Circle", 10.0, 20.0);
        node.name = r#"Evil" <script>alert(1)</script> & '"#.into();
        scene.add(node);

        let mut pack = editorial_warm();
        pack.name = r#"Pack </style><script>alert("xss")</script> & "quotes""#.into();
        pack.id = r#"id"><img src=x onerror=alert(1)>"#.into();
        pack.palette.bg = "red; background:url(javascript:alert(1))".into();
        pack.typography.display.family = r#"Evil"; }</style><script>alert(2)</script>"#.into();
        pack.guardrails = Some(Guardrails {
            voice_policy: Some("<b>1.5.1</b>".into()),
            notes: Some(vec!["<img src=x onerror=alert(3)>".into()]),
            ..Default::default()
        });

        refresh(&root, &scene, &pack).unwrap();
        let out_dir = root.join(GENERATED_DIR);

        let html = fs::read_to_string(out_dir.join(HTML_FILE)).unwrap();
        assert!(!html.contains("<script>alert("), "raw script tag leaked");
        assert!(!html.contains("<img src=x"), "raw img tag leaked");
        assert!(!html.contains("url(javascript:"), "CSS injection leaked");
        assert!(!html.contains("Evil\"; }"), "font-family breakout leaked");
        assert!(
            html.contains("&lt;script&gt;alert("),
            "expected escaped text"
        );
        assert!(
            html.contains("--bg: #000000;"),
            "invalid hex must fall back"
        );

        let svg = fs::read_to_string(out_dir.join(STYLESCAPE_FILE)).unwrap();
        let doc = roxmltree::Document::parse(&svg).expect("stylescape.svg must stay valid XML");
        assert_eq!(doc.root_element().tag_name().name(), "svg");
        assert!(!svg.contains("<script>alert("));

        let study: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out_dir.join(STUDY_FILE)).unwrap()).unwrap();
        assert!(study["title"].as_str().unwrap().chars().count() <= 120);
        assert!(study["answer"].as_str().unwrap().chars().count() <= 400);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn reports_wcag_failures_and_empty_scene() {
        let root = temp_root("wcag-fail");
        let scene = Scene::default();
        let mut pack = editorial_warm();
        pack.palette.ink = "#3a4148".into();
        pack.palette.muted = "#1f272d".into();

        refresh(&root, &scene, &pack).unwrap();
        let out_dir = root.join(GENERATED_DIR);

        let html = fs::read_to_string(out_dir.join(HTML_FILE)).unwrap();
        assert!(html.contains("FAIL"));
        assert!(html.contains("1.52:1"));
        assert!(html.contains("1.19:1"));
        assert!(html.contains("No vector layers in the current scene."));

        let svg = fs::read_to_string(out_dir.join(STYLESCAPE_FILE)).unwrap();
        roxmltree::Document::parse(&svg).unwrap();
        assert!(svg.contains("WCAG AA 1/4"));

        let study: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(out_dir.join(STUDY_FILE)).unwrap()).unwrap();
        assert!(study["title"].as_str().unwrap().contains("fails 3 of 4"));
        assert!(study["answer"].as_str().unwrap().contains("1.19:1"));
        assert!(
            study["body"]["findings"][0]["evidence"]
                .as_str()
                .unwrap()
                .contains("1.52:1")
        );
        assert!(
            study["body"]["findings"][1]["claim"]
                .as_str()
                .unwrap()
                .contains("0 vector layers")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejects_invalid_scene_without_writing_files() {
        let root = temp_root("invalid-scene");
        let mut scene = Scene::default();
        let id = scene.add(Node::new("Circle", 0.0, 0.0));
        scene.order.push(id); // duplicate id makes scene.validate() fail

        let err = refresh(&root, &scene, &editorial_warm()).unwrap_err();
        assert!(!err.is_empty());
        assert!(!root.join(GENERATED_DIR).exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn presets_and_shaders_all_refresh_cleanly() {
        let scene = sample_scene();
        for mut pack in presets() {
            pack.shader = Some(ShaderConfig {
                preset: ShaderPreset::Risograph,
                ..Default::default()
            });
            pack = pack.nudged(Nudge::SetCurve(Curve::Spring));
            let root = temp_root(&pack.id);
            refresh(&root, &scene, &pack).unwrap();
            let svg = fs::read_to_string(root.join(GENERATED_DIR).join(STYLESCAPE_FILE)).unwrap();
            roxmltree::Document::parse(&svg).unwrap();
            let study: serde_json::Value = serde_json::from_str(
                &fs::read_to_string(root.join(GENERATED_DIR).join(STUDY_FILE)).unwrap(),
            )
            .unwrap();
            assert_eq!(study["provider"], "gemini");
            assert!(
                study["body"]["findings"][2]["evidence"]
                    .as_str()
                    .unwrap()
                    .contains("risograph")
            );
            let _ = fs::remove_dir_all(&root);
        }
    }
}
