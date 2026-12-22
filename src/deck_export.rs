//! Canonical Paged Reactive HTML Instrument + Synced Disposable PDF Exporter (paged deck export).
//!
//! Emits a self-contained, offline, keyboard-paged (non-scrolling) HTML instrument bound directly
//! to `StylePack` modes (`style.json`) and `Scene.datasets` View Models, alongside an optional
//! strictly synced PDF snapshot (`crate::pdf::render`) sharing the exact same source digest.

use crate::components::FrameClass;
use crate::pack::{REQUIRED_PALETTE, StylePack, atomic_write, contrast_ratio, parse_hex};
use crate::pdf;
use crate::scene::{Id, Scene};
use crate::system_tokens::{active as active_mode, modes as pack_modes, switch as switch_mode};
use crate::vessels::Dataset;
use serde::Serialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DeckExportReceipt {
    pub schema_version: u32,
    pub source_digest: String,
    pub html_path: String,
    pub html_bytes: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_bytes: Option<usize>,
    pub page_count: usize,
    pub mode_count: usize,
    pub dataset_count: usize,
    pub has_pre_flight: bool,
}

/// Ordered top-level frames with their precomputed bounds for paged deck export.
pub(crate) fn deck_frames_with_bounds(scene: &Scene) -> Vec<(Id, kurbo::Rect)> {
    let mut frames: Vec<(Id, kurbo::Rect)> = scene
        .order
        .iter()
        .copied()
        .filter_map(|id| {
            let n = scene.nodes.get(id)?;
            if n.is_frame() && n.parent.is_none() && !n.hidden {
                Some((id, n.bounds()))
            } else {
                None
            }
        })
        .collect();
    // Sort by row band (200px tolerance) then left-to-right so horizontal slide strips page cleanly.
    frames.sort_by(|a, b| {
        let row_a = (a.1.y0 / 200.0).round() as i64;
        let row_b = (b.1.y0 / 200.0).round() as i64;
        row_a
            .cmp(&row_b)
            .then_with(|| a.1.x0.total_cmp(&b.1.x0))
    });
    frames
}

use crate::encoding::{escape_html, escape_script_json};

pub(crate) fn source_digest(scene: &Scene, pack: &StylePack) -> String {
    let mut hasher = Sha256::new();
    let _ = serde_json::to_writer(&mut hasher, scene);
    hasher.update(b"\n---pack---\n");
    let _ = serde_json::to_writer(&mut hasher, pack);
    let out = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in out {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ModeModel {
    name: String,
    palette: HashMap<String, String>,
    contrasts: Vec<ContrastEntry>,
    frame_svgs: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ContrastEntry {
    pair: String,
    fg: String,
    bg: String,
    ratio: f64,
    pass_aa: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PageMeta {
    index: usize,
    title: String,
    frame_class: String,
    vessel_id: Option<String>,
    declared_break: Option<String>,
    dataset_id: Option<String>,
    width: f64,
    height: f64,
}

fn palette_map(pack: &StylePack) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for k in REQUIRED_PALETTE {
        if let Some(hex) = pack.palette.get(k) {
            let fallback = match k {
                "bg" => "#0b0d12",
                "surface" => "#151923",
                "ink" => "#f4f6fb",
                "muted" => "#9aa3b2",
                "accent" => "#6366f1",
                "on_accent" => "#ffffff",
                "border" => "#262c3a",
                "danger" => "#ef4444",
                _ => "#000000",
            };
            map.insert(k.to_owned(), safe_css_hex(hex, fallback));
        }
    }
    map
}

fn contrast_table(pack: &StylePack) -> Vec<ContrastEntry> {
    let pairs = [
        ("ink / bg", &pack.palette.ink, &pack.palette.bg),
        ("muted / bg", &pack.palette.muted, &pack.palette.bg),
        ("ink / surface", &pack.palette.ink, &pack.palette.surface),
        ("muted / surface", &pack.palette.muted, &pack.palette.surface),
        (
            "on_accent / accent",
            &pack.palette.on_accent,
            &pack.palette.accent,
        ),
    ];
    pairs
        .into_iter()
        .map(|(pair, fg, bg)| {
            let ratio = contrast_ratio(
                parse_hex(fg).unwrap_or([0, 0, 0]),
                parse_hex(bg).unwrap_or([0, 0, 0]),
            );
            ContrastEntry {
                pair: pair.into(),
                fg: fg.clone(),
                bg: bg.clone(),
                ratio: (ratio * 100.0).round() / 100.0,
                pass_aa: ratio >= 4.5,
            }
        })
        .collect()
}

struct RenderedDeck {
    html: String,
    source_digest: String,
    page_count: usize,
    mode_count: usize,
}

/// Renders a complete, self-contained, keyboard-paged reactive HTML deck/brand-guide instrument
/// and returns its precomputed metadata so callers never recompute digests or frame lists twice.
fn render_paged_html_with_meta(scene: &Scene, pack: &StylePack) -> RenderedDeck {
    let frames = deck_frames_with_bounds(scene);
    let digest = source_digest(scene, pack);
    let current_mode = active_mode(pack);
    let mode_names = {
        let mut m = pack_modes(pack);
        if m.is_empty() {
            m.push(current_mode.clone());
        }
        m
    };

    let mut pages = Vec::new();
    let mut page_scopes: Vec<(Vec<Id>, kurbo::Rect)> = Vec::new();
    if frames.is_empty() {
        let b = scene.export_bounds();
        pages.push(PageMeta {
            index: 1,
            title: if pack.name.is_empty() {
                "Atomic Canvas".into()
            } else {
                pack.name.clone()
            },
            frame_class: "reading".into(),
            vessel_id: None,
            declared_break: None,
            dataset_id: None,
            width: b.width().max(1.0),
            height: b.height().max(1.0),
        });
        page_scopes.push((scene.order.clone(), b));
    } else {
        for (i, &(fid, b)) in frames.iter().enumerate() {
            let n = &scene.nodes[fid];
            let scope = scene.scope(&[fid]);
            let fc = match n.frame_class.unwrap_or(FrameClass::Reading) {
                FrameClass::Message => "message",
                FrameClass::Reading => "reading",
            };
            pages.push(PageMeta {
                index: i + 1,
                title: n.label().to_owned(),
                frame_class: fc.into(),
                vessel_id: n.vessel_id.clone(),
                declared_break: n.declared_break.clone(),
                dataset_id: n.dataset_id.clone(),
                width: b.width().max(1.0),
                height: b.height().max(1.0),
            });
            page_scopes.push((scope, b));
        }
    }

    let mut mode_models = Vec::with_capacity(mode_names.len());
    for mname in &mode_names {
        let mut switched = switch_mode(pack, mname).unwrap_or_else(|_| pack.clone());
        switched.palette.bg = safe_css_hex(&switched.palette.bg, "#0b0d12");
        switched.palette.surface = safe_css_hex(&switched.palette.surface, "#151923");
        switched.palette.ink = safe_css_hex(&switched.palette.ink, "#f4f6fb");
        switched.palette.muted = safe_css_hex(&switched.palette.muted, "#9aa3b2");
        switched.palette.accent = safe_css_hex(&switched.palette.accent, "#6366f1");
        switched.palette.on_accent = safe_css_hex(&switched.palette.on_accent, "#ffffff");
        switched.palette.border = safe_css_hex(&switched.palette.border, "#262c3a");
        switched.palette.danger = safe_css_hex(&switched.palette.danger, "#ef4444");
        let svgs: Vec<String> = page_scopes
            .iter()
            .map(|(scope, b)| scene.svg_in_order(scope, &switched.palette, *b))
            .collect();
        mode_models.push(ModeModel {
            name: mname.clone(),
            palette: palette_map(&switched),
            contrasts: contrast_table(&switched),
            frame_svgs: svgs,
        });
    }

    let datasets_by_id: HashMap<&str, &Dataset> = scene
        .datasets
        .iter()
        .map(|d| (d.id.as_str(), d))
        .collect();

    let model_json = escape_script_json(
        &serde_json::to_string(&json!({
            "schemaVersion": 1,
            "sourceDigest": digest,
            "packName": pack.name,
            "activeMode": current_mode,
            "deckManifest": scene.deck_manifest,
            "pages": pages,
            "modes": mode_models,
            "datasets": datasets_by_id,
        }))
        .unwrap_or_else(|_| "{}".into()),
    );

    let doc_title = if pack.name.is_empty() {
        "Atomic Deck".to_owned()
    } else {
        format!("{} · Atomic Deck", pack.name)
    };
    let active_idx = mode_models
        .iter()
        .position(|m| m.name == current_mode)
        .unwrap_or(0);
    let initial_svg = mode_models
        .get(active_idx)
        .or_else(|| mode_models.first())
        .and_then(|m| m.frame_svgs.first())
        .map(String::as_str)
        .unwrap_or("");

    let mut html = String::with_capacity(initial_svg.len() + model_json.len() + 8192);
    let _ = write!(
        html,
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title}</title>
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
}}
* {{ box-sizing: border-box; }}
html, body {{
  margin: 0; padding: 0; height: 100%; width: 100%; overflow: hidden;
  background: var(--bg); color: var(--ink);
  font-family: -apple-system, BlinkMacSystemFont, "Inter", "DM Sans", sans-serif;
}}
.shell {{
  display: grid; grid-template-rows: 1fr auto; height: 100vh; width: 100vw;
}}
.stage-wrap {{
  position: relative; display: flex; align-items: center; justify-content: center;
  padding: 20px 24px 12px; min-height: 0; min-width: 0;
}}
.stage {{
  width: 100%; height: 100%; display: flex; align-items: center; justify-content: center;
}}
.stage svg {{
  max-width: 100%; max-height: 100%; width: auto; height: auto;
  border-radius: 6px; box-shadow: 0 10px 32px rgba(0,0,0,0.22);
}}
.hud {{
  display: flex; align-items: center; justify-content: space-between; gap: 12px;
  padding: 10px 18px; border-top: 1px solid var(--border); background: var(--surface);
  font-size: 13px; color: var(--muted);
}}
.hud-group {{ display: flex; align-items: center; gap: 8px; flex-wrap: wrap; }}
button {{
  appearance: none; border: 1px solid var(--border); background: var(--bg); color: var(--ink);
  border-radius: 6px; padding: 5px 10px; font-size: 12px; cursor: pointer; font-weight: 600;
}}
button:hover {{ border-color: var(--accent); }}
button[aria-pressed="true"] {{ background: var(--accent); color: var(--on-accent); border-color: var(--accent); }}
.pill {{
  display: inline-flex; align-items: center; gap: 6px; padding: 3px 8px;
  border-radius: 999px; border: 1px solid var(--border); font-size: 11px;
  font-family: ui-monospace, "IBM Plex Mono", monospace; color: var(--ink);
}}
.drawer {{
  position: fixed; right: 16px; top: 16px; bottom: 64px; width: min(420px, 92vw);
  background: var(--surface); border: 1px solid var(--border); border-radius: 10px;
  padding: 16px; overflow-y: auto; display: none; z-index: 20;
  box-shadow: 0 18px 48px rgba(0,0,0,0.36); font-size: 12px;
}}
.drawer.open {{ display: block; }}
.drawer h3 {{ margin: 14px 0 6px; font-size: 11px; text-transform: uppercase; letter-spacing: 0.08em; color: var(--muted); }}
.drawer h3:first-child {{ margin-top: 0; }}
table {{ width: 100%; border-collapse: collapse; font-family: ui-monospace, monospace; font-size: 11px; }}
th, td {{ text-align: left; padding: 5px 6px; border-bottom: 1px solid var(--border); }}
.swatch {{ display: inline-block; width: 10px; height: 10px; border-radius: 2px; border: 1px solid var(--border); vertical-align: middle; margin-right: 4px; }}
.pass {{ color: #2da44e; font-weight: 700; }}
.fail {{ color: var(--danger); font-weight: 700; }}
.print-pages {{ display: none; }}
@media (prefers-reduced-motion: reduce) {{
  *, *::before, *::after {{ transition: none !important; animation: none !important; }}
}}
@media print {{
  @page {{ size: landscape; margin: 0; }}
  html, body {{ overflow: visible; height: auto; }}
  .shell, .drawer {{ display: none !important; }}
  .print-pages {{ display: block; }}
  .print-page {{ page-break-after: always; width: 100vw; height: 100vh; display: flex; align-items: center; justify-content: center; }}
  .print-page svg {{ width: 100%; height: 100%; }}
}}
</style>
</head>
<body>
<div class="shell" role="region" aria-label="Atomic Paged Instrument">
  <main class="stage-wrap">
    <div id="stage" class="stage">{initial_svg}</div>
  </main>
  <footer class="hud" role="navigation" aria-label="Deck Navigation">
    <div class="hud-group">
      <button id="prev" type="button" title="Previous (ArrowLeft)">&larr; Prev</button>
      <span id="counter" class="pill">1 / {page_total}</span>
      <button id="next" type="button" title="Next (ArrowRight)">Next &rarr;</button>
      <span id="pageTitle" style="color:var(--ink);font-weight:600"></span>
      <span id="pageRole" class="pill"></span>
    </div>
    <div class="hud-group">
      <button id="modeBtn" type="button" title="Switch StylePack mode (T)">Mode</button>
      <button id="inspectBtn" type="button" aria-pressed="false" title="Inspect tokens & data (I)">Inspector</button>
      <button id="printBtn" type="button" title="Print / Save PDF (P)">Print</button>
    </div>
  </footer>
</div>
<aside id="drawer" class="drawer" role="complementary" aria-label="Live Token and Data Inspector"></aside>
<section id="printPages" class="print-pages"></section>
<script id="atomic-model" type="application/json">{model_json}</script>
<script>
(() => {{
  const M = JSON.parse(document.getElementById('atomic-model').textContent);
  let page = 0;
  let modeIdx = Math.max(0, M.modes.findIndex(m => m.name === M.activeMode));
  let lastModeIdx = -1;
  let inspectorOpen = false;
  const stage = document.getElementById('stage');
  const counter = document.getElementById('counter');
  const pageTitle = document.getElementById('pageTitle');
  const pageRole = document.getElementById('pageRole');
  const modeBtn = document.getElementById('modeBtn');
  const inspectBtn = document.getElementById('inspectBtn');
  const drawer = document.getElementById('drawer');
  const printPages = document.getElementById('printPages');

  function esc(v) {{
    return String(v ?? '').replace(/[&<>"']/g, c => ({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}}[c]));
  }}

  function safeColor(v) {{
    const s = String(v ?? '').trim();
    return /^#[0-9a-fA-F]{{3,8}}$/.test(s) ? s : 'transparent';
  }}

  function applyTheme(m) {{
    const r = document.documentElement.style;
    for (const [k, v] of Object.entries(m.palette)) {{
      r.setProperty('--' + k.replace('_', '-'), safeColor(v));
    }}
    modeBtn.textContent = 'Mode: ' + m.name;
    modeBtn.disabled = M.modes.length < 2;
    printPages.innerHTML = m.frameSvgs.map(s => '<div class="print-page">' + s + '</div>').join('');
  }}

  function renderInspector(m, p) {{
    let html = '';
    if (M.deckManifest) {{
      html += '<h3>5-Line Pre-Flight Contract</h3><table>';
      html += '<tr><th>Premise</th><td>' + esc(M.deckManifest.premise) + '</td></tr>';
      html += '<tr><th>3% Break</th><td>' + esc(M.deckManifest.brandBreak3pct) + '</td></tr>';
      html += '<tr><th>Disqualifier</th><td>' + esc(M.deckManifest.disqualifier) + '</td></tr>';
      html += '</table>';
    }}
    html += '<h3>Live WCAG Contrast (' + esc(m.name) + ')</h3><table><tr><th>Pair</th><th>Ratio</th><th>AA</th></tr>';
    for (const c of m.contrasts) {{
      html += '<tr><td><span class="swatch" style="background:' + safeColor(c.fg) + '"></span><span class="swatch" style="background:' + safeColor(c.bg) + '"></span>' + esc(c.pair) + '</td><td>' + Number(c.ratio).toFixed(2) + ':1</td><td class="' + (c.passAa ? 'pass' : 'fail') + '">' + (c.passAa ? 'PASS' : 'FAIL') + '</td></tr>';
    }}
    html += '</table>';
    if (p.datasetId && M.datasets[p.datasetId]) {{
      const ds = M.datasets[p.datasetId];
      html += '<h3>Bound View Model: ' + esc(ds.title) + '</h3>';
      html += '<p style="margin:0 0 8px;color:var(--muted)">Unit: ' + esc(ds.unit) + ' · Period: ' + esc(ds.period) + ' · Agg: ' + esc(ds.aggregationId) + ' · Baseline: ' + esc(ds.baseline) + '</p>';
      html += '<table><tr><th>Series</th><th>Point</th><th>Value</th></tr>';
      for (const s of ds.series) {{
        for (const pt of s.points) {{
          html += '<tr><td>' + esc(s.name) + '</td><td>' + esc(pt.label) + '</td><td>' + esc(pt.value) + ' ' + esc(ds.unit) + '</td></tr>';
        }}
      }}
      html += '</table>';
    }}
    html += '<h3>Source Sync Digest</h3><p style="font-family:monospace;word-break:break-all;color:var(--muted)">' + esc(M.sourceDigest) + '</p>';
    drawer.innerHTML = html;
  }}

  function render() {{
    const m = M.modes[modeIdx] || M.modes[0];
    const p = M.pages[page] || M.pages[0];
    if (modeIdx !== lastModeIdx) {{
      applyTheme(m);
      lastModeIdx = modeIdx;
    }}
    stage.innerHTML = m.frameSvgs[page] || '';
    counter.textContent = (page + 1) + ' / ' + M.pages.length;
    pageTitle.textContent = p.title;
    pageRole.textContent = p.frameClass + (p.vesselId ? ' · ' + p.vesselId : '');
    if (inspectorOpen) renderInspector(m, p);
  }}

  function go(next) {{
    page = Math.max(0, Math.min(M.pages.length - 1, next));
    render();
  }}

  document.getElementById('prev').onclick = () => go(page - 1);
  document.getElementById('next').onclick = () => go(page + 1);
  modeBtn.onclick = () => {{ if (M.modes.length > 1) {{ modeIdx = (modeIdx + 1) % M.modes.length; render(); }} }};
  inspectBtn.onclick = () => {{
    inspectorOpen = !inspectorOpen;
    drawer.classList.toggle('open', inspectorOpen);
    inspectBtn.setAttribute('aria-pressed', String(inspectorOpen));
    render();
  }};
  document.getElementById('printBtn').onclick = () => window.print();
  window.addEventListener('keydown', (e) => {{
    if (e.key === 'ArrowRight' || e.key === 'PageDown' || e.key === ' ') {{ e.preventDefault(); go(page + 1); }}
    else if (e.key === 'ArrowLeft' || e.key === 'PageUp') {{ e.preventDefault(); go(page - 1); }}
    else if (e.key === 'Home') {{ e.preventDefault(); go(0); }}
    else if (e.key === 'End') {{ e.preventDefault(); go(M.pages.length - 1); }}
    else if (e.key === 't' || e.key === 'T') {{ modeBtn.click(); }}
    else if (e.key === 'i' || e.key === 'I') {{ inspectBtn.click(); }}
    else if (e.key === 'p' || e.key === 'P') {{ window.print(); }}
    else if (e.key >= '1' && e.key <= '9') {{
      const idx = Number(e.key) - 1;
      if (idx < M.pages.length) go(idx);
    }}
  }});
  render();
}})();
</script>
</body>
</html>
"##,
        title = escape_html(&doc_title),
        bg = safe_css_hex(&pack.palette.bg, "#0b0d12"),
        surface = safe_css_hex(&pack.palette.surface, "#13161f"),
        ink = safe_css_hex(&pack.palette.ink, "#f4f5f7"),
        muted = safe_css_hex(&pack.palette.muted, "#9ca3af"),
        accent = safe_css_hex(&pack.palette.accent, "#6366f1"),
        on_accent = safe_css_hex(&pack.palette.on_accent, "#ffffff"),
        border = safe_css_hex(&pack.palette.border, "#2b3245"),
        danger = safe_css_hex(&pack.palette.danger, "#dc2626"),
        initial_svg = initial_svg,
        page_total = pages.len(),
        model_json = model_json,
    );
    RenderedDeck {
        html,
        source_digest: digest,
        page_count: pages.len().max(1),
        mode_count: mode_models.len().max(1),
    }
}

/// Writes the canonical paged reactive HTML instrument and optional strictly-synced disposable PDF
/// snapshot + sync receipt sharing the exact same `source_digest`.
pub(crate) fn write_deck_bundle(
    scene: &Scene,
    pack: &StylePack,
    html_out: &Path,
    synced_pdf: bool,
) -> Result<DeckExportReceipt, String> {
    if let Some(parent) = html_out.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Could not create export directory: {e}"))?;
    }
    let rendered = render_paged_html_with_meta(scene, pack);
    atomic_write(html_out, rendered.html.as_bytes())
        .map_err(|e| format!("Write deck HTML failed: {e}"))?;

    let (pdf_path, pdf_bytes) = if synced_pdf {
        let p: PathBuf = html_out.with_extension("pdf");
        let b = scene.export_bounds();
        let bytes = pdf::render(scene, pack, b);
        atomic_write(&p, &bytes).map_err(|e| format!("Write synced PDF failed: {e}"))?;
        (Some(p.display().to_string()), Some(bytes.len()))
    } else {
        (None, None)
    };

    let receipt = DeckExportReceipt {
        schema_version: 1,
        source_digest: rendered.source_digest,
        html_path: html_out.display().to_string(),
        html_bytes: rendered.html.len(),
        pdf_path,
        pdf_bytes,
        page_count: rendered.page_count,
        mode_count: rendered.mode_count,
        dataset_count: scene.datasets.len(),
        has_pre_flight: scene.deck_manifest.is_some(),
    };
    let receipt_path = html_out.with_extension("receipt.json");
    let raw = serde_json::to_string_pretty(&receipt).map_err(|e| e.to_string())?;
    atomic_write(&receipt_path, raw.as_bytes())
        .map_err(|e| format!("Write deck receipt failed: {e}"))?;
    Ok(receipt)
}

/// Strictly validates a CSS hex color (`#RGB`, `#RRGGBB`, or `#RRGGBBAA`) before
/// interpolating it into `<style>:root` so untrusted `style.json` palette tokens
/// cannot break out of CSS declarations or inject `url(...)` rules.
fn safe_css_hex(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deck_export_blocks_css_injection_in_palette_tokens() {
        let mut pack = crate::pack::editorial_warm();
        pack.palette.bg = "#000; } body { background: url(https://evil.test/ping) }".into();
        pack.palette.accent = "#f00</style><script>alert(1)</script>".into();
        let rendered = render_paged_html_with_meta(&Scene::default(), &pack);
        assert!(!rendered.html.contains("evil.test"));
        assert!(!rendered.html.contains("<script>alert(1)</script>"));
        assert!(rendered.html.contains("--bg: #0b0d12;"));
        assert!(rendered.html.contains("--accent: #6366f1;"));
    }
}
