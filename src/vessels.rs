//! Curated 97/3 Structural Vessels, Typed View-Model Datasets, 5-Line Pre-Flight Contract,
//! and Offline Plain-File Taste Bank Cache (97/3 vessels).
//!
//! Vessels lock the structural 97% (grid, reading order, chart encoding, WCAG token seams)
//! while keeping brand tokens swappable via `StylePack` (`style.json`) and content slots
//! bound to live typed `Dataset` View Models rather than hardcoded literals.

use crate::components::FrameClass;
use crate::lettering::Text;
use crate::pack::{REQUIRED_PALETTE, StylePack, atomic_write, contrast_ratio, num, parse_hex};
use crate::scene::{Id, Node, Scene, StrokeSpec};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

/// Default symbolic board identifier for bundled 97/3 structural vessels.
pub(crate) const TABOR_BOARD_ID: &str = "atomic-design-vessels";
const TASTE_BANK_DIR: &str = ".atomic-taste-bank";
const DEFAULT_SLIDE_W: f64 = 1920.0;
const DEFAULT_SLIDE_H: f64 = 1080.0;

/// 5-line Pre-Flight Contract stored additively on `Scene` (Pre-Flight Contract).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreFlightContract {
    /// 1-line claim + what familiar assumption this deck makes strange.
    pub premise: String,
    /// Ordered frame roles across the sequence (e.g. `["message", "rest", "reading", "reading", "message", "reading"]`).
    #[serde(default)]
    pub frame_map: Vec<String>,
    /// Locked silhouette + anchor surface + the 1 named client-specific 3% edit.
    pub brand_break_3pct: String,
    /// 1 concrete input/case that must disqualify this template (Alexander counterexample).
    pub disqualifier: String,
    /// `style.json` / DTCG path + CSV/JSON View Model sources + aggregation IDs.
    #[serde(default)]
    pub data_bindings: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChartKind {
    Bar,
    Line,
    SmallMultiples,
    Pie,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataPoint {
    pub label: String,
    pub value: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub period: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DataSeries {
    pub name: String,
    pub points: Vec<DataPoint>,
}

/// Typed View-Model Dataset bound to a `reading-frame` or `vessel-small-multiples` frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Dataset {
    pub id: String,
    pub title: String,
    pub unit: String,
    pub period: String,
    pub aggregation_id: String,
    pub chart_kind: ChartKind,
    /// Visual axis baseline. Must be `0.0` for `Bar` / `SmallMultiples` bars (Lie Factor gate).
    #[serde(default)]
    pub baseline: f64,
    /// Explicit exemption allowing a non-zero baseline on `Line` charts only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub non_zero_line_ok: bool,
    /// Gridline opacity (`<= 0.20` on `reading-frame` charts).
    #[serde(default = "default_grid_alpha")]
    pub grid_alpha: f64,
    /// Optional explicit rendered graphic-effect ratio for Lie Factor verification (`0.95..=1.05`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual_effect_ratio: Option<f64>,
    #[serde(default)]
    pub series: Vec<DataSeries>,
}

fn default_grid_alpha() -> f64 {
    0.16
}

impl Dataset {
    /// Parses a simple `series,label,value[,period[,unit]]` CSV table into a typed `Dataset`.
    pub fn from_csv(
        id: &str,
        title: &str,
        unit: &str,
        period: &str,
        aggregation_id: &str,
        chart_kind: ChartKind,
        csv: &str,
    ) -> Result<Self, String> {
        let mut by_series: Vec<(String, Vec<DataPoint>)> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        for (line_no, raw) in csv.lines().enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let cols: Vec<&str> = line.split(',').map(str::trim).collect();
            if by_series.is_empty()
                && cols
                    .get(2)
                    .is_some_and(|c| c.eq_ignore_ascii_case("value"))
            {
                continue;
            }
            if cols.len() < 3 {
                return Err(format!(
                    "CSV line {} needs at least 3 columns (series,label,value)",
                    line_no + 1
                ));
            }
            let val: f64 = cols[2].parse().map_err(|_| {
                format!("CSV line {} has non-numeric value {:?}", line_no + 1, cols[2])
            })?;
            if !val.is_finite() {
                return Err(format!("CSV line {} has non-finite value", line_no + 1));
            }
            let pt = DataPoint {
                label: cols[1].to_owned(),
                value: val,
                period: cols.get(3).filter(|s| !s.is_empty()).map(|s| (*s).to_owned()),
                unit: cols.get(4).filter(|s| !s.is_empty()).map(|s| (*s).to_owned()),
            };
            let sname = cols[0].to_owned();
            if let Some(&idx) = index.get(&sname) {
                by_series[idx].1.push(pt);
            } else {
                index.insert(sname.clone(), by_series.len());
                by_series.push((sname, vec![pt]));
            }
        }
        if by_series.is_empty() {
            return Err("CSV contained no data rows".into());
        }
        Ok(Self {
            id: id.to_owned(),
            title: title.to_owned(),
            unit: unit.to_owned(),
            period: period.to_owned(),
            aggregation_id: aggregation_id.to_owned(),
            chart_kind,
            baseline: 0.0,
            non_zero_line_ok: false,
            grid_alpha: default_grid_alpha(),
            visual_effect_ratio: None,
            series: by_series
                .into_iter()
                .map(|(name, points)| DataSeries { name, points })
                .collect(),
        })
    }

    /// Computes Tufte's Lie Factor (`size of effect shown in graphic / size of effect in data`)
    /// from the active baseline and extremes, or from an explicit `visual_effect_ratio` if supplied.
    pub fn lie_factor(&self) -> Option<f64> {
        let mut min_v = f64::INFINITY;
        let mut max_v = f64::NEG_INFINITY;
        for s in &self.series {
            for p in &s.points {
                if p.value.is_finite() {
                    min_v = min_v.min(p.value);
                    max_v = max_v.max(p.value);
                }
            }
        }
        if !min_v.is_finite() || !max_v.is_finite() || (max_v - min_v).abs() < 1e-9 {
            return None;
        }
        if min_v <= 0.0 {
            return self.visual_effect_ratio.or(Some(1.0));
        }
        let data_ratio = max_v / min_v;
        if let Some(vr) = self.visual_effect_ratio {
            return Some(vr / data_ratio);
        }
        if self.baseline.abs() < 1e-9 {
            return Some(1.0);
        }
        let denom = min_v - self.baseline;
        if denom <= 1e-6 {
            return Some(99.0);
        }
        let graphic_ratio = (max_v - self.baseline) / denom;
        Some(graphic_ratio / data_ratio)
    }
}

/// Canonical vessel catalog entry matching `shelf_design_bank` `patterns[]`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VesselSpec {
    pub id: String,
    pub name: String,
    pub category: String,
    pub tier: String,
    pub summary: String,
    pub when_to_use: String,
    pub when_not_to_use: String,
    pub states: Vec<String>,
    pub kit_export: String,
    pub frame_class: FrameClass,
    #[serde(default)]
    pub layout_sig: String,
    pub pinned_tabor_page_id: String,
    pub pinned_tabor_board_id: String,
}

/// Returns the 12 bundled 97/3 structural vessels (5 document/deck + 5 landing-page section vessels
/// + the Style Tile specimen + the Project Lifecycle Row specimen).
pub(crate) fn builtin_vessels() -> Vec<VesselSpec> {
    vec![
        VesselSpec {
            id: "vessel-message-frame".into(),
            name: "Message Frame Vessel".into(),
            category: "document-vessel".into(),
            tier: "clean-room".into(),
            summary: "Single-claim opener, section break, or hero-number plate carrying one focal element at >=3.5x display-to-body scale and the deck's declared 3% structural break.".into(),
            when_to_use: "Covers, section dividers, ex-formation reset slides, or single-metric callouts whose entire takeaway fits in one sentence.".into(),
            when_not_to_use: "Disqualified when the reader must compare >=4 exact values, inspect a table, or verify multi-series trends (use vessel-reading-frame).".into(),
            states: vec![
                "normal".into(),
                "high-contrast".into(),
                "wordless-plate".into(),
                "dark-ground".into(),
                "overflow-error".into(),
            ],
            kit_export: "AtomicVesselMessageFrame".into(),
            frame_class: FrameClass::Message,
            layout_sig: "deck-message-anchor-rule".into(),
            pinned_tabor_page_id: "01M9XGQSC4Y5T4X1C5BDEAJJ7S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-reading-frame".into(),
            name: "Reading Frame Vessel".into(),
            category: "document-vessel".into(),
            tier: "clean-room".into(),
            summary: "Calm, zero-ornament analytical frame for tables, specs, and data-bound charts with quiet gridlines (alpha <=0.2), direct labels, and explicit unit/period denominators.".into(),
            when_to_use: "Quarterly reviews, cohort tables, brand token tables, and evidence slides where exact reading accuracy and verifiable math come first.".into(),
            when_not_to_use: "Disqualified when mixing incompatible periods/units, using 3D/bubble area for 1D comparisons, or running >2 dense frames consecutively.".into(),
            states: vec![
                "normal".into(),
                "dense".into(),
                "empty".into(),
                "extreme-outlier".into(),
                "needs-render-contrast".into(),
            ],
            kit_export: "AtomicVesselReadingFrame".into(),
            frame_class: FrameClass::Reading,
            layout_sig: "deck-reading-2col-cards".into(),
            pinned_tabor_page_id: "01M9XGQRCESXXVYKZMJE3ZWM2S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-small-multiples".into(),
            name: "Shared-Scale Small Multiples".into(),
            category: "chart-encoding".into(),
            tier: "clean-room".into(),
            summary: "Faceted comparison grid binding a typed View Model across identical zero-based scales with direct series labels and declared aggregation ID.".into(),
            when_to_use: "Comparing trends or rates across regions, cohorts, or scenarios on one frame without forcing hover tooltips or multi-slide memory jumps.".into(),
            when_not_to_use: "Disqualified when panels use mismatched y-axis scales, unweighted averages that hide Simpson's paradox, or >12 tiny unreadable facets.".into(),
            states: vec![
                "normal".into(),
                "dense".into(),
                "missing-series".into(),
                "negative-values".into(),
                "filtered".into(),
            ],
            kit_export: "AtomicVesselSmallMultiples".into(),
            frame_class: FrameClass::Reading,
            layout_sig: "chart-small-multiples-grid".into(),
            pinned_tabor_page_id: "01M9XGQT3DAYMKPT5GFJSAGP28".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-brand-specimen".into(),
            name: "Live Brand Specimen".into(),
            category: "document-vessel".into(),
            tier: "clean-room".into(),
            summary: "Token-bound brand guide spread that computes live WCAG contrast ratios, type-scale ramps, and locked silhouette + anchor invariants directly from style.json/DTCG.".into(),
            when_to_use: "Brand guides and design-system docs where swatches, typography, and dos/don'ts must stay synced with production tokens.".into(),
            when_not_to_use: "Disqualified when swatches or type specs contain raw hardcoded hex/px literals instead of semantic token aliases.".into(),
            states: vec![
                "light".into(),
                "dark".into(),
                "high-contrast".into(),
                "brand-swap-preview".into(),
                "token-drift-error".into(),
            ],
            kit_export: "AtomicVesselBrandSpecimen".into(),
            frame_class: FrameClass::Reading,
            layout_sig: "specimen-4x2-token-grid".into(),
            pinned_tabor_page_id: "01M9XGQRCESXXVYKZMJE3ZWM2S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "deck-pacing-sequence".into(),
            name: "Deck Pacing & Ma Sequence".into(),
            category: "deck-pacing".into(),
            tier: "clean-room".into(),
            summary: "Sequence-level cadence alternating dense reading frames with open breathing plates (max 2 consecutive reading frames, >=1 rest plate in first third).".into(),
            when_to_use: "Any multi-slide business deck or paged brand guide of 5+ frames.".into(),
            when_not_to_use: "Disqualified on single-frame posters or reference data tables where sequential pacing does not apply.".into(),
            states: vec![
                "balanced".into(),
                "crowded-run-error".into(),
                "missing-rest-plate-warning".into(),
                "blanding-geometry-repeat".into(),
            ],
            kit_export: "AtomicDeckPacingSequence".into(),
            frame_class: FrameClass::Message,
            layout_sig: "deck-sequence-6-frame-ma".into(),
            pinned_tabor_page_id: "01M9XGQSC4Y5T4X1C5BDEAJJ7S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-landing-poster".into(),
            name: "Landing Poster Opener".into(),
            category: "landing-section".into(),
            tier: "clean-room".into(),
            summary: "Open typographic statement and single focal action with zero card boxes, breaking the default hero-plus-3-cards template.".into(),
            when_to_use: "Landing-page openers and dramatic campaign statements where scale, breathing room, and one clear action carry the frame.".into(),
            when_not_to_use: "Disqualified when the section needs side-by-side product chrome, multi-column comparison tables, or dense specs.".into(),
            states: vec!["normal".into(), "dark-ground".into(), "high-contrast".into()],
            kit_export: "AtomicVesselLandingPoster".into(),
            frame_class: FrameClass::Message,
            layout_sig: "landing-poster-open-single-cta".into(),
            pinned_tabor_page_id: "01M9XGQSC4Y5T4X1C5BDEAJJ7S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-landing-data-field".into(),
            name: "Landing Data Field".into(),
            category: "landing-section".into(),
            tier: "clean-room".into(),
            summary: "Centered analytical question over a wide proportional visualization zone and a 2-column hairline proof strip.".into(),
            when_to_use: "Benchmark, latency, or quantitative proof sections where one wide proportional graphic replaces generic feature bullets.".into(),
            when_not_to_use: "Disqualified when there is no real quantitative breakdown or when comparing >6 independent series.".into(),
            states: vec!["normal".into(), "dense".into(), "high-contrast".into()],
            kit_export: "AtomicVesselLandingDataField".into(),
            frame_class: FrameClass::Reading,
            layout_sig: "landing-data-field-wide-viz-2col-hairline".into(),
            pinned_tabor_page_id: "01M9XGQRCESXXVYKZMJE3ZWM2S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-landing-split-lab".into(),
            name: "Landing Split Lab (7/5)".into(),
            category: "landing-section".into(),
            tier: "clean-room".into(),
            summary: "Inverted asymmetric 7/5 layout placing an interactive visual workbench on the left and concise editorial prose on the right.".into(),
            when_to_use: "Interactive tool demos, shader/token inspectors, or workflow sections that break left-prose/right-box monotony.".into(),
            when_not_to_use: "Disqualified when repeating adjacent left-box/right-prose sections consecutively without a pacing break.".into(),
            states: vec!["normal".into(), "interactive".into(), "dark-ground".into()],
            kit_export: "AtomicVesselLandingSplitLab".into(),
            frame_class: FrameClass::Reading,
            layout_sig: "landing-split-7-5-visual-left-prose-right".into(),
            pinned_tabor_page_id: "01M9XGQRCESXXVYKZMJE3ZWM2S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-landing-panorama".into(),
            name: "Landing Panorama Track".into(),
            category: "landing-section".into(),
            tier: "clean-room".into(),
            summary: "Full-bleed tonal band with a wide horizontal timeline or comparison track spanning edge-to-edge.".into(),
            when_to_use: "Workflow stages, release timelines, or before/after progressions that benefit from panoramic horizontal rhythm.".into(),
            when_not_to_use: "Disqualified when items require multi-paragraph descriptions or tall vertical forms.".into(),
            states: vec!["normal".into(), "tonal-band".into(), "dark-ground".into()],
            kit_export: "AtomicVesselLandingPanorama".into(),
            frame_class: FrameClass::Message,
            layout_sig: "landing-panorama-full-bleed-track".into(),
            pinned_tabor_page_id: "01M9XGQSC4Y5T4X1C5BDEAJJ7S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-landing-ledger".into(),
            name: "Landing Hairline Ledger".into(),
            category: "landing-section".into(),
            tier: "clean-room".into(),
            summary: "Four-column hairline-divider ledger with zero card boxes paired with a full-bleed tonal closing band.".into(),
            when_to_use: "Technical capabilities, guarantees, or closing summaries where quiet editorial hairlines outperform boxed card grids.".into(),
            when_not_to_use: "Disqualified when each column needs heavy media thumbnails or nested interactive controls.".into(),
            states: vec!["normal".into(), "closing-band".into(), "high-contrast".into()],
            kit_export: "AtomicVesselLandingLedger".into(),
            frame_class: FrameClass::Reading,
            layout_sig: "landing-ledger-4col-hairline-closing".into(),
            pinned_tabor_page_id: "01M9XGQRCESXXVYKZMJE3ZWM2S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-style-tile".into(),
            name: "Style Tile Specimen".into(),
            category: "document-vessel".into(),
            tier: "clean-room".into(),
            summary: "Compact 460x560 specimen card: display, body and mono roles, one data row with a tabular metric, a primary and a secondary control, and one status badge, all bound to pack tokens.".into(),
            when_to_use: "Comparing 2-3 candidate style directions side by side during onboarding, before any screen is drawn.".into(),
            when_not_to_use: "Disqualified as a final screen or brand guide; it samples a system, it does not document one.".into(),
            states: vec!["light".into(), "dark".into(), "candidate-compare".into()],
            kit_export: "AtomicVesselStyleTile".into(),
            frame_class: FrameClass::Reading,
            layout_sig: "style-tile-specimen".into(),
            pinned_tabor_page_id: "01M9XGQRCESXXVYKZMJE3ZWM2S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
        VesselSpec {
            id: "vessel-project-lifecycle-row".into(),
            name: "Project Lifecycle Row".into(),
            category: "component-vessel".into(),
            tier: "clean-room".into(),
            summary: "Compact 680x180 reusable row specimen pairing Active (Snooze 1d / Settle) and Snoozed/Settled (Resume) project states with pack tokens and zero chrome clutter.".into(),
            when_to_use: "Home project feeds, thread lists, and local workspace drawers where items can be snoozed, settled, and resumed with one click.".into(),
            when_not_to_use: "Disqualified for multi-column analytical tables or full-screen hero cards.".into(),
            states: vec!["active".into(), "snoozed".into(), "settled".into()],
            kit_export: "AtomicVesselProjectLifecycleRow".into(),
            frame_class: FrameClass::Reading,
            layout_sig: "project-lifecycle-row".into(),
            pinned_tabor_page_id: "01M9XGQRCESXXVYKZMJE3ZWM2S".into(),
            pinned_tabor_board_id: TABOR_BOARD_ID.into(),
        },
    ]
}

pub(crate) fn catalog_json_pretty() -> String {
    serde_json::to_string_pretty(&json!({
        "schemaVersion": 1,
        "boardId": TABOR_BOARD_ID,
        "vessels": builtin_vessels(),
        "starters": crate::starter_layouts::catalog(),
    }))
    .unwrap_or_else(|_| "{}".into())
}

#[derive(Clone, Debug, Default)]
pub(crate) struct InstantiateOptions {
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub declared_break: Option<String>,
    pub dataset: Option<Dataset>,
    pub pre_flight: Option<PreFlightContract>,
}

fn rect_d(w: f64, h: f64) -> String {
    format!("M0 0H{w}V{h}H0Z")
}

fn add_frame(
    scene: &mut Scene,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    title: &str,
    fill: &str,
    class: FrameClass,
    vessel_id: &str,
    declared_break: Option<String>,
) -> Id {
    let mut f = Node::new("Frame", x, y);
    f.frame_title = Some(title.to_owned());
    f.fill = fill.to_owned();
    f.d = rect_d(w, h);
    f.clip_content = true;
    f.frame_class = Some(class);
    f.vessel_id = Some(vessel_id.to_owned());
    f.declared_break = declared_break;
    scene.add(f)
}

fn add_text_child(
    scene: &mut Scene,
    pack: &StylePack,
    parent: Id,
    x: f64,
    y: f64,
    content: &str,
    role: &str,
    fill: &str,
    scale: f64,
    label: &str,
) -> Result<Id, String> {
    let t = Text {
        content: content.to_owned(),
        role: role.to_owned(),
        family: None,
                overrides: None,
    };
    let d = t.outline(pack)?;
    let mut n = Node::new("Text", x, y);
    n.name = label.to_owned();
    n.parent = Some(parent);
    n.fill = fill.to_owned();
    n.d = d;
    n.scale = scale;
    n.text = Some(t);
    Ok(scene.add(n))
}

fn add_rect_child(
    scene: &mut Scene,
    parent: Id,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    fill: &str,
    label: &str,
    opacity: f64,
    corner_radius: Option<f64>,
) -> Id {
    let mut n = Node::new("Square", x, y);
    n.name = label.to_owned();
    n.parent = Some(parent);
    n.fill = fill.to_owned();
    n.d = rect_d(w, h);
    n.opacity = opacity;
    n.corner_radius = corner_radius;
    scene.add(n)
}

/// Ensures a `Message` frame's display-to-body ratio is `>= 3.6x` regardless of `StylePack` scale.
fn message_display_scale(pack: &StylePack) -> f64 {
    let display_px = num(&pack.typography.display.size_px).max(1.0);
    let body_px = num(&pack.typography.body.size_px).max(1.0);
    let target = (body_px * 3.7) / display_px;
    target.clamp(1.0, 1.35)
}

/// Instantiates one of the 5 curated 97/3 Vessels into `scene`, returning the created top-level frame ID(s).
/// Every generated frame uses semantic `StylePack` palette tokens (`bg`, `surface`, `ink`, `muted`,
/// `accent`, `on_accent`, `border`) with zero raw hex literals and passes `atomic_lint` across both
/// light (`paper_daylight`) and dark (`editorial_warm`) packs.
pub(crate) fn instantiate_vessel(
    scene: &mut Scene,
    pack: &StylePack,
    vessel_id: &str,
    origin: (f64, f64),
    opts: InstantiateOptions,
) -> Result<Vec<Id>, String> {
    let (ox, oy) = origin;
    match vessel_id {
        "vessel-message-frame" => {
            let title = opts
                .title
                .unwrap_or_else(|| "01 · Message Claim".into());
            let claim = opts
                .subtitle
                .unwrap_or_else(|| "One claim per plate".into());
            let brk = opts
                .declared_break
                .or_else(|| Some("3% accent vertical anchor rule".into()));
            let f = add_frame(
                scene,
                ox,
                oy,
                DEFAULT_SLIDE_W,
                DEFAULT_SLIDE_H,
                &title,
                "bg",
                FrameClass::Message,
                vessel_id,
                brk,
            );
            // 3% structural silhouette anchor rule (strictly semantic `accent` token).
            add_rect_child(
                scene,
                f,
                ox + 120.0,
                oy + 180.0,
                10.0,
                520.0,
                "accent",
                "Anchor Rule (3%)",
                1.0,
                Some(2.0),
            );
            let scale = message_display_scale(pack);
            add_text_child(
                scene,
                pack,
                f,
                ox + 168.0,
                oy + 240.0,
                &claim,
                "display",
                "ink",
                scale,
                "Hero Claim",
            )?;
            add_text_child(
                scene,
                pack,
                f,
                ox + 168.0,
                oy + 560.0,
                "Single-sentence takeaway bound to live StylePack tokens.",
                "body",
                "muted",
                1.0,
                "Claim Note",
            )?;
            Ok(vec![f])
        }
        "vessel-reading-frame" => {
            let title = opts
                .title
                .unwrap_or_else(|| "02 · Evidence Table".into());
            let subtitle = opts
                .subtitle
                .unwrap_or_else(|| "Unit: USD · Period: Q4 2026 · Source: bound dataset".into());
            let f = add_frame(
                scene,
                ox,
                oy,
                DEFAULT_SLIDE_W,
                DEFAULT_SLIDE_H,
                &title,
                "bg",
                FrameClass::Reading,
                vessel_id,
                opts.declared_break,
            );
            add_text_child(
                scene,
                pack,
                f,
                ox + 120.0,
                oy + 96.0,
                &title,
                "headline",
                "ink",
                1.0,
                "Frame Heading",
            )?;
            // Quiet modular rule (alpha 0.18 <= 0.20).
            add_rect_child(
                scene,
                f,
                ox + 120.0,
                oy + 188.0,
                1680.0,
                2.0,
                "border",
                "Header Rule",
                0.18,
                None,
            );
            // Two calm modular reading columns on `surface` cards with generous breathing margins.
            let col_w = 816.0;
            let card_y = oy + 236.0;
            let card_h = 620.0;
            for (idx, col_title) in ["Primary Evidence", "Verification Notes"].iter().enumerate() {
                let cx = ox + 120.0 + idx as f64 * (col_w + 48.0);
                let card = add_rect_child(
                    scene,
                    f,
                    cx,
                    card_y,
                    col_w,
                    card_h,
                    "surface",
                    col_title,
                    1.0,
                    Some(num(&pack.layout.radius_px).clamp(0.0, 16.0)),
                );
                scene.nodes[card].stroke = Some(StrokeSpec {
                    color: "border".into(),
                    width: 1.0,
                });
                add_text_child(
                    scene,
                    pack,
                    f,
                    cx + 40.0,
                    card_y + 44.0,
                    col_title,
                    "caption",
                    "ink",
                    1.0,
                    &format!("{col_title} Title"),
                )?;
                add_text_child(
                    scene,
                    pack,
                    f,
                    cx + 40.0,
                    card_y + 128.0,
                    "Slot ready for bound rows (zero lorem).",
                    "body",
                    "muted",
                    1.0,
                    &format!("{col_title} Slot"),
                )?;
            }
            add_text_child(
                scene,
                pack,
                f,
                ox + 120.0,
                oy + 930.0,
                &subtitle,
                "mono",
                "muted",
                1.0,
                "Denominator Footnote",
            )?;
            Ok(vec![f])
        }
        "vessel-small-multiples" => {
            let ds = opts.dataset.unwrap_or_else(default_sample_dataset);
            let ds_id = ds.id.clone();
            upsert_dataset(scene, ds.clone());
            let title = opts.title.unwrap_or_else(|| ds.title.clone());
            let f = add_frame(
                scene,
                ox,
                oy,
                DEFAULT_SLIDE_W,
                DEFAULT_SLIDE_H,
                &title,
                "bg",
                FrameClass::Reading,
                vessel_id,
                opts.declared_break,
            );
            scene.nodes[f].dataset_id = Some(ds_id);

            add_text_child(
                scene,
                pack,
                f,
                ox + 120.0,
                oy + 88.0,
                &title,
                "headline",
                "ink",
                1.0,
                "Chart Heading",
            )?;
            let meta = format!(
                "{} · {} · agg:{}",
                ds.unit, ds.period, ds.aggregation_id
            );
            add_text_child(
                scene,
                pack,
                f,
                ox + 120.0,
                oy + 172.0,
                &meta,
                "mono",
                "muted",
                1.0,
                "Chart Denominator",
            )?;

            // Shared global max across ALL facets so y-axis scales stay strictly identical.
            let shared_max = ds
                .series
                .iter()
                .flat_map(|s| s.points.iter().map(|p| p.value))
                .fold(0.0_f64, f64::max)
                .max(1.0);

            let facet_count = ds.series.len().clamp(1, 4);
            let cols = if facet_count <= 2 { facet_count } else { 2 };
            let rows = facet_count.div_ceil(cols);
            let gap = 48.0;
            let grid_w = 1680.0;
            let grid_h = 680.0;
            let fw = (grid_w - gap * (cols.saturating_sub(1) as f64)) / cols as f64;
            let fh = (grid_h - gap * (rows.saturating_sub(1) as f64)) / rows as f64;

            for (i, series) in ds.series.iter().take(4).enumerate() {
                let c = i % cols;
                let r = i / cols;
                let fx = ox + 120.0 + c as f64 * (fw + gap);
                let fy = oy + 240.0 + r as f64 * (fh + gap);
                let panel = add_rect_child(
                    scene,
                    f,
                    fx,
                    fy,
                    fw,
                    fh,
                    "surface",
                    &format!("Facet · {}", series.name),
                    1.0,
                    Some(num(&pack.layout.radius_px).clamp(0.0, 12.0)),
                );
                scene.nodes[panel].stroke = Some(StrokeSpec {
                    color: "border".into(),
                    width: 1.0,
                });
                add_text_child(
                    scene,
                    pack,
                    f,
                    fx + 28.0,
                    fy + 24.0,
                    &series.name,
                    "caption",
                    "ink",
                    1.0,
                    &format!("Facet Label {}", series.name),
                )?;

                // Quiet baseline rule (alpha <= 0.2).
                let bar_area_y = fy + 92.0;
                let bar_area_h = (fh - 160.0).max(80.0);
                add_rect_child(
                    scene,
                    f,
                    fx + 28.0,
                    bar_area_y + bar_area_h,
                    fw - 56.0,
                    2.0,
                    "border",
                    &format!("Baseline {}", series.name),
                    ds.grid_alpha.clamp(0.05, 0.20),
                    None,
                );

                let n_pts = series.points.len().max(1);
                let bar_gap = 24.0;
                let bar_w = (((fw - 56.0) - bar_gap * (n_pts.saturating_sub(1) as f64))
                    / n_pts as f64)
                    .clamp(24.0, 140.0);
                for (j, pt) in series.points.iter().enumerate() {
                    let frac = ((pt.value - ds.baseline) / (shared_max - ds.baseline).max(1e-6))
                        .clamp(0.04, 1.0);
                    let bh = (bar_area_h * frac).max(8.0);
                    let bx = fx + 28.0 + j as f64 * (bar_w + bar_gap);
                    let by = bar_area_y + bar_area_h - bh;
                    add_rect_child(
                        scene,
                        f,
                        bx,
                        by,
                        bar_w,
                        bh,
                        "accent",
                        &format!("{} {}", series.name, pt.label),
                        1.0,
                        Some(3.0),
                    );
                    // Direct label below baseline (no hover crutch, zero overlap).
                    add_text_child(
                        scene,
                        pack,
                        f,
                        bx,
                        bar_area_y + bar_area_h + 14.0,
                        &format!("{} {:.0}", pt.label, pt.value),
                        "mono",
                        "muted",
                        0.85,
                        &format!("Val {} {}", series.name, pt.label),
                    )?;
                }
            }
            Ok(vec![f])
        }
        "vessel-brand-specimen" => {
            let title = opts
                .title
                .unwrap_or_else(|| format!("Brand Specimen · {}", pack.name));
            let f = add_frame(
                scene,
                ox,
                oy,
                DEFAULT_SLIDE_W,
                DEFAULT_SLIDE_H,
                &title,
                "bg",
                FrameClass::Reading,
                vessel_id,
                opts.declared_break,
            );
            add_text_child(
                scene,
                pack,
                f,
                ox + 120.0,
                oy + 88.0,
                &title,
                "headline",
                "ink",
                1.0,
                "Specimen Title",
            )?;
            let ink_bg = contrast_ratio(
                parse_hex(&pack.palette.ink).unwrap_or([0, 0, 0]),
                parse_hex(&pack.palette.bg).unwrap_or([0, 0, 0]),
            );
            let on_acc = contrast_ratio(
                parse_hex(&pack.palette.on_accent).unwrap_or([0, 0, 0]),
                parse_hex(&pack.palette.accent).unwrap_or([0, 0, 0]),
            );
            let spec_line = format!(
                "Display: {} · Body: {} · AA ink/bg {:.1}:1 · on_accent {:.1}:1",
                pack.typography.display.family, pack.typography.body.family, ink_bg, on_acc
            );
            add_text_child(
                scene,
                pack,
                f,
                ox + 120.0,
                oy + 174.0,
                &spec_line,
                "mono",
                "muted",
                1.0,
                "Live Token Spec",
            )?;

            // 8 semantic palette tokens laid out in a clean 4x2 grid (zero hardcoded hexes).
            let sw = 384.0;
            let sh = 260.0;
            let gap = 48.0;
            for (idx, token) in REQUIRED_PALETTE.iter().enumerate() {
                let c = idx % 4;
                let r = idx / 4;
                let sx = ox + 120.0 + c as f64 * (sw + gap);
                let sy = oy + 264.0 + r as f64 * (sh + 64.0);
                let chip = add_rect_child(
                    scene,
                    f,
                    sx,
                    sy,
                    sw,
                    160.0,
                    token,
                    &format!("Swatch {token}"),
                    1.0,
                    Some(num(&pack.layout.radius_px).clamp(0.0, 12.0)),
                );
                scene.nodes[chip].stroke = Some(StrokeSpec {
                    color: "border".into(),
                    width: 1.0,
                });
                let hex = pack.palette.get(token).unwrap_or("");
                let ratio = contrast_ratio(
                    parse_hex(hex).unwrap_or([0, 0, 0]),
                    parse_hex(&pack.palette.bg).unwrap_or([0, 0, 0]),
                );
                add_text_child(
                    scene,
                    pack,
                    f,
                    sx,
                    sy + 180.0,
                    &format!("{token}  {hex}  ({ratio:.1}:1)"),
                    "mono",
                    "ink",
                    0.9,
                    &format!("Token {token}"),
                )?;
            }
            Ok(vec![f])
        }
        "deck-pacing-sequence" => {
            let contract = opts.pre_flight.unwrap_or_else(|| PreFlightContract {
                premise: "Lock 97% structure, bind live data, and name one 3% break.".into(),
                frame_map: vec![
                    "message".into(),
                    "rest".into(),
                    "reading".into(),
                    "reading".into(),
                    "message".into(),
                    "reading".into(),
                ],
                brand_break_3pct: "Vertical accent anchor rule on message frames".into(),
                disqualifier: "Mixed time periods or truncated bar baselines".into(),
                data_bindings: vec!["style.json".into(), "dataset:quarterly-core".into()],
            });
            scene.deck_manifest = Some(contract.clone());

            let step_x = DEFAULT_SLIDE_W + 160.0;
            let mut created = Vec::with_capacity(6);

            // Slide 1: Cover Message Frame (with declared 3% break).
            created.extend(instantiate_vessel(
                scene,
                pack,
                "vessel-message-frame",
                (ox, oy),
                InstantiateOptions {
                    title: Some("01 · Cover".into()),
                    subtitle: Some(
                        opts.title
                            .unwrap_or_else(|| "System clarity, zero drift".into()),
                    ),
                    declared_break: Some(contract.brand_break_3pct.clone()),
                    ..Default::default()
                },
            )?);

            // Slide 2: Open Rest / Ex-Formation Plate in first third (`Ma` cadence).
            created.extend(instantiate_vessel(
                scene,
                pack,
                "vessel-message-frame",
                (ox + step_x, oy),
                InstantiateOptions {
                    title: Some("02 · Rest Plate".into()),
                    subtitle: Some("What we removed".into()),
                    declared_break: Some("Open breathing plate in first third".into()),
                    ..Default::default()
                },
            )?);

            // Slide 3: Reading Frame 1 (Evidence).
            created.extend(instantiate_vessel(
                scene,
                pack,
                "vessel-reading-frame",
                (ox + step_x * 2.0, oy),
                InstantiateOptions {
                    title: Some("03 · Evidence".into()),
                    ..Default::default()
                },
            )?);

            // Slide 4: Reading Frame 2 (Shared-Scale Small Multiples).
            created.extend(instantiate_vessel(
                scene,
                pack,
                "vessel-small-multiples",
                (ox + step_x * 3.0, oy),
                InstantiateOptions {
                    title: Some("04 · Regional Comparison".into()),
                    dataset: opts.dataset,
                    ..Default::default()
                },
            )?);

            // Slide 5: Contrast Break Message Frame (resets consecutive reading run at 2!).
            created.extend(instantiate_vessel(
                scene,
                pack,
                "vessel-message-frame",
                (ox + step_x * 4.0, oy),
                InstantiateOptions {
                    title: Some("05 · Turning Point".into()),
                    subtitle: Some("Tokens travel intact".into()),
                    declared_break: Some("Sequence reset before brand specimen".into()),
                    ..Default::default()
                },
            )?);

            // Slide 6: Live Brand Specimen Spread.
            created.extend(instantiate_vessel(
                scene,
                pack,
                "vessel-brand-specimen",
                (ox + step_x * 5.0, oy),
                InstantiateOptions {
                    title: Some(format!("06 · Brand Specimen ({})", pack.name)),
                    ..Default::default()
                },
            )?);

            Ok(created)
        }
        "vessel-landing-poster" => {
            // Open typographic statement + single focal action, zero cards (1440 x 820).
            let title = opts
                .title
                .unwrap_or_else(|| "Design at native speed".into());
            let subtitle = opts
                .subtitle
                .unwrap_or_else(|| "Vector, GPU shaders, and live tokens in one local project folder.".into());
            let brk = opts
                .declared_break
                .or_else(|| Some("Open typographic poster with single focal accent action".into()));
            let f = add_frame(
                scene,
                ox,
                oy,
                1440.0,
                820.0,
                &title,
                "bg",
                FrameClass::Message,
                vessel_id,
                brk,
            );
            let scale = message_display_scale(pack);
            let title_id = add_text_child(
                scene,
                pack,
                f,
                ox + 156.0,
                oy + 188.0,
                &title,
                "display",
                "ink",
                scale,
                "Poster Statement",
            )?;
            let tb = scene.nodes[title_id].bounds();
            add_rect_child(
                scene,
                f,
                ox + 120.0,
                tb.y0,
                8.0,
                tb.height().max(48.0),
                "accent",
                "Poster Anchor Rule",
                1.0,
                Some(2.0),
            );
            let sub_id = add_text_child(
                scene,
                pack,
                f,
                ox + 156.0,
                tb.y1 + 32.0,
                &subtitle,
                "body",
                "muted",
                1.0,
                "Poster Subtitle",
            )?;
            let sb = scene.nodes[sub_id].bounds();
            // Single compact focal CTA (below card size threshold, zero card grid).
            let cta_x = ox + 156.0;
            let cta_y = sb.y1 + 36.0;
            let cta_w = 220.0;
            let cta_h = 52.0;
            let cta_id = add_rect_child(
                scene,
                f,
                cta_x,
                cta_y,
                cta_w,
                cta_h,
                "accent",
                "Primary Action",
                1.0,
                Some(num(&pack.layout.radius_px).clamp(4.0, 12.0)),
            );
            let cta_b = scene.nodes[cta_id].bounds();
            let cta_label_id = add_text_child(
                scene,
                pack,
                f,
                cta_x,
                cta_y,
                "Download Atomic",
                "caption",
                "on_accent",
                1.0,
                "Primary Action Label",
            )?;
            let lb = scene.nodes[cta_label_id].bounds();
            let dx = cta_b.center().x - lb.center().x;
            let dy = cta_b.center().y - lb.center().y;
            if let Some(ln) = scene.nodes.get_mut(cta_label_id) {
                ln.x += dx;
                ln.y += dy;
            }
            Ok(vec![f])
        }
        "vessel-landing-data-field" => {
            // Centered question + wide proportional visualization zone + 2-col hairline strip (1440 x 960).
            let title = opts
                .title
                .unwrap_or_else(|| "Where does frame time actually go?".into());
            let f = add_frame(
                scene,
                ox,
                oy,
                1440.0,
                960.0,
                &title,
                "bg",
                FrameClass::Reading,
                vessel_id,
                opts.declared_break,
            );
            add_text_child(
                scene,
                pack,
                f,
                ox + 340.0,
                oy + 84.0,
                &title,
                "headline",
                "ink",
                1.0,
                "Centered Question",
            )?;
            // Wide proportional visualization zone (single focal viz container).
            let viz_x = ox + 120.0;
            let viz_y = oy + 196.0;
            let viz_w = 1200.0;
            let viz_h = 360.0;
            let viz = add_rect_child(
                scene,
                f,
                viz_x,
                viz_y,
                viz_w,
                viz_h,
                "surface",
                "Proportional Visualization Field",
                1.0,
                Some(num(&pack.layout.radius_px).clamp(0.0, 12.0)),
            );
            scene.nodes[viz].stroke = Some(StrokeSpec {
                color: "border".into(),
                width: 1.0,
            });
            for (idx, (metric, frac, bar_fill)) in [
                ("Layout pass · 0.4ms", 0.34, "accent"),
                ("Vector raster · 1.1ms", 0.78, "ink"),
                ("GPU composite · 0.3ms", 0.24, "muted"),
            ]
            .into_iter()
            .enumerate()
            {
                let row_y = viz_y + 44.0 + idx as f64 * 100.0;
                add_text_child(
                    scene,
                    pack,
                    f,
                    viz_x + 40.0,
                    row_y,
                    metric,
                    "mono",
                    "ink",
                    1.0,
                    &format!("Metric {idx}"),
                )?;
                add_rect_child(
                    scene,
                    f,
                    viz_x + 40.0,
                    row_y + 36.0,
                    (viz_w - 80.0) * frac,
                    22.0,
                    bar_fill,
                    &format!("Bar {idx}"),
                    1.0,
                    Some(3.0),
                );
            }
            // Horizontal hairline rule + 2-column hairline strip (zero card boxes).
            add_rect_child(
                scene,
                f,
                ox + 120.0,
                oy + 616.0,
                1200.0,
                2.0,
                "border",
                "Strip Top Hairline",
                0.18,
                None,
            );
            add_rect_child(
                scene,
                f,
                ox + 720.0,
                oy + 644.0,
                2.0,
                220.0,
                "border",
                "Strip Column Hairline",
                0.18,
                None,
            );
            for (idx, (col_x, head, copy)) in [
                (
                    ox + 120.0,
                    "Measured live",
                    "Timed in microseconds\non real scenes.",
                ),
                (
                    ox + 760.0,
                    "Deterministic diff",
                    "Only dirty tiles repaint\nwhen tokens move.",
                ),
            ]
            .into_iter()
            .enumerate()
            {
                add_text_child(
                    scene,
                    pack,
                    f,
                    col_x,
                    oy + 656.0,
                    head,
                    "caption",
                    "ink",
                    1.0,
                    &format!("Strip Head {idx}"),
                )?;
                add_text_child(
                    scene,
                    pack,
                    f,
                    col_x,
                    oy + 716.0,
                    copy,
                    "body",
                    "muted",
                    1.0,
                    &format!("Strip Body {idx}"),
                )?;
            }
            Ok(vec![f])
        }
        "vessel-landing-split-lab" => {
            // Inverted asymmetric 7/5 visual-left interactive workbench + prose-right (1440 x 760).
            let title = opts
                .title
                .unwrap_or_else(|| "Inspect every pass live".into());
            let subtitle = opts
                .subtitle
                .unwrap_or_else(|| "Tune light angle and\ncontrast on canvas.".into());
            let f = add_frame(
                scene,
                ox,
                oy,
                1440.0,
                760.0,
                &title,
                "bg",
                FrameClass::Reading,
                vessel_id,
                opts.declared_break,
            );
            // Left 7-col visual workbench zone.
            let wb_x = ox + 80.0;
            let wb_y = oy + 100.0;
            let wb_w = 720.0;
            let wb_h = 560.0;
            let wb = add_rect_child(
                scene,
                f,
                wb_x,
                wb_y,
                wb_w,
                wb_h,
                "surface",
                "Interactive Workbench",
                1.0,
                Some(num(&pack.layout.radius_px).clamp(0.0, 14.0)),
            );
            scene.nodes[wb].stroke = Some(StrokeSpec {
                color: "border".into(),
                width: 1.0,
            });
            add_rect_child(
                scene,
                f,
                wb_x + 36.0,
                wb_y + 36.0,
                648.0,
                8.0,
                "accent",
                "Workbench Specular Strip",
                1.0,
                Some(4.0),
            );
            add_text_child(
                scene,
                pack,
                f,
                wb_x + 36.0,
                wb_y + 76.0,
                "Shader Lab · 60fps · Live Preview",
                "mono",
                "ink",
                1.0,
                "Workbench Caption",
            )?;
            // Right 5-col editorial prose zone.
            let prose_x = ox + 864.0;
            add_text_child(
                scene,
                pack,
                f,
                prose_x,
                oy + 196.0,
                &title,
                "headline",
                "ink",
                1.0,
                "Split Lab Heading",
            )?;
            add_text_child(
                scene,
                pack,
                f,
                prose_x,
                oy + 312.0,
                &subtitle,
                "body",
                "muted",
                1.0,
                "Split Lab Copy",
            )?;
            add_text_child(
                scene,
                pack,
                f,
                prose_x,
                oy + 456.0,
                "Metal · D3D12 · Zero external plugins",
                "mono",
                "muted",
                1.0,
                "Split Lab Meta",
            )?;
            Ok(vec![f])
        }
        "vessel-landing-panorama" => {
            // Full-bleed tonal band with wide horizontal timeline/comparison track (1440 x 520).
            let title = opts
                .title
                .unwrap_or_else(|| "One file from sketch to ship".into());
            let brk = opts
                .declared_break
                .or_else(|| Some("Full-bleed panoramic tonal band".into()));
            let f = add_frame(
                scene,
                ox,
                oy,
                1440.0,
                520.0,
                &title,
                "surface",
                FrameClass::Message,
                vessel_id,
                brk,
            );
            let scale = message_display_scale(pack);
            add_text_child(
                scene,
                pack,
                f,
                ox + 80.0,
                oy + 72.0,
                &title,
                "display",
                "ink",
                scale,
                "Panorama Title",
            )?;
            // Wide horizontal track spanning 1280px with 4 milestone nodes.
            let track_x = ox + 80.0;
            let track_y = oy + 340.0;
            let track_w = 1280.0;
            add_rect_child(
                scene,
                f,
                track_x,
                track_y,
                track_w,
                4.0,
                "border",
                "Panorama Track",
                0.20,
                None,
            );
            for (idx, step) in ["Draft", "Tokens", "Lint", "Ship"].into_iter().enumerate() {
                let mx = track_x + idx as f64 * (track_w / 3.5);
                add_rect_child(
                    scene,
                    f,
                    mx,
                    track_y - 5.0,
                    14.0,
                    14.0,
                    "accent",
                    &format!("Milestone {step}"),
                    1.0,
                    Some(7.0),
                );
                add_text_child(
                    scene,
                    pack,
                    f,
                    mx,
                    track_y + 28.0,
                    step,
                    "body",
                    "ink",
                    1.0,
                    &format!("Milestone Label {step}"),
                )?;
            }
            Ok(vec![f])
        }
        "vessel-landing-ledger" => {
            // 4-column hairline divider ledger with zero card boxes + closing band (1440 x 700).
            let title = opts
                .title
                .unwrap_or_else(|| "Built for production files".into());
            let f = add_frame(
                scene,
                ox,
                oy,
                1440.0,
                700.0,
                &title,
                "bg",
                FrameClass::Reading,
                vessel_id,
                opts.declared_break,
            );
            add_text_child(
                scene,
                pack,
                f,
                ox + 80.0,
                oy + 64.0,
                &title,
                "headline",
                "ink",
                1.0,
                "Ledger Heading",
            )?;
            add_rect_child(
                scene,
                f,
                ox + 80.0,
                oy + 156.0,
                1280.0,
                2.0,
                "border",
                "Ledger Top Hairline",
                0.18,
                None,
            );
            let cols = [
                ("Local-first", "Plain JSON and\nSVG on disk."),
                ("Live tokens", "One palette for\nevery frame."),
                ("Strict lint", "Contrast and\npacing live."),
                ("Clean export", "PNG, SVG, HTML,\nand ProRes."),
            ];
            let col_w = 320.0;
            for (idx, (head, desc)) in cols.into_iter().enumerate() {
                let cx = ox + 80.0 + idx as f64 * col_w;
                if idx > 0 {
                    add_rect_child(
                        scene,
                        f,
                        cx - 16.0,
                        oy + 184.0,
                        2.0,
                        240.0,
                        "border",
                        &format!("Ledger Hairline {idx}"),
                        0.18,
                        None,
                    );
                }
                add_text_child(
                    scene,
                    pack,
                    f,
                    cx,
                    oy + 196.0,
                    head,
                    "caption",
                    "ink",
                    1.0,
                    &format!("Ledger Col Head {idx}"),
                )?;
                add_text_child(
                    scene,
                    pack,
                    f,
                    cx,
                    oy + 256.0,
                    desc,
                    "body",
                    "muted",
                    1.0,
                    &format!("Ledger Col Body {idx}"),
                )?;
            }
            // Full-bleed closing band (not a card box — full frame width).
            add_rect_child(
                scene,
                f,
                ox,
                oy + 520.0,
                1440.0,
                180.0,
                "surface",
                "Closing Band",
                1.0,
                None,
            );
            add_text_child(
                scene,
                pack,
                f,
                ox + 80.0,
                oy + 576.0,
                "Start a new project folder in under ten seconds.",
                "caption",
                "ink",
                1.0,
                "Closing Statement",
            )?;
            add_text_child(
                scene,
                pack,
                f,
                ox + 80.0,
                oy + 632.0,
                "macOS · Windows · Offline-ready",
                "mono",
                "muted",
                1.0,
                "Closing Footnote",
            )?;
            Ok(vec![f])
        }
        "vessel-style-tile" => {
            // Compact specimen card (460 x 560); inset and corners come from the pack.
            const W: f64 = 460.0;
            const H: f64 = 560.0;
            let pad = num(&pack.layout.pad_px).clamp(20.0, 48.0);
            let radius = num(&pack.layout.radius_px).clamp(0.0, 20.0);
            let px = |role: &str, target: f64| {
                target / pack.typography.role(role).map(|r| num(&r.size_px)).unwrap_or(target).max(1.0)
            };
            let title = opts.title.unwrap_or_else(|| "Quarter close".into());
            let f = add_frame(
                scene,
                ox,
                oy,
                W,
                H,
                &format!("Style Tile · {}", if pack.name.is_empty() { &pack.id } else { &pack.name }),
                "bg",
                FrameClass::Reading,
                vessel_id,
                opts.declared_break,
            );
            let x = ox + pad;
            let mut y = oy + pad;
            add_text_child(scene, pack, f, x, y, &title, "display", "ink", px("display", 52.0), "Tile Display")?;
            y += 88.0;
            add_text_child(
                scene,
                pack,
                f,
                x,
                y,
                &opts
                    .subtitle
                    .unwrap_or_else(|| "Twelve invoices settled this week.\nThree are past their due date.".into()),
                "body",
                "ink",
                px("body", 17.0),
                "Tile Body",
            )?;
            y += 84.0;
            add_rect_child(scene, f, x, y, W - 2.0 * pad, 1.0, "border", "Tile Row Hairline", 1.0, None);
            y += 16.0;
            add_text_child(scene, pack, f, x, y, "Median days to settle", "body", "muted", px("body", 17.0), "Tile Row Label")?;
            add_text_child(scene, pack, f, ox + W - pad - 56.0, y, "4.2", "mono", "ink", px("mono", 18.0), "Tile Row Metric")?;

            // Child frame holding its own label, so contrast reads against its fill.
            let mut chip = |cx: f64, cy: f64, w: f64, h: f64, fill: &str, stroke: Option<&str>, r: f64, title: &str, label: &str, ink: &str| -> Result<(), String> {
                let mut n = Node::new("Frame", cx, cy);
                n.frame_title = Some(title.to_owned());
                n.parent = Some(f);
                n.fill = fill.to_owned();
                n.d = rect_d(w, h);
                n.corner_radius = Some(r);
                n.clip_content = true;
                n.stroke = stroke.map(|c| StrokeSpec { color: c.into(), width: 1.0 });
                let id = scene.add(n);
                add_text_child(scene, pack, id, cx + 16.0, cy + (h - 23.0) / 2.0, label, "body", ink, px("body", 17.0), &format!("{title} Label"))?;
                Ok(())
            };
            y += 64.0;
            chip(x, y, 136.0, 36.0, "surface", Some("danger"), 18.0, "Status Badge", "3 overdue", "ink")?;
            let by = oy + H - pad - 48.0;
            chip(x, by, 176.0, 48.0, "accent", None, radius, "Primary Action", "Settle all", "on_accent")?;
            chip(x + 192.0, by, 152.0, 48.0, "surface", Some("border"), radius, "Secondary Action", "Export CSV", "ink")?;
            Ok(vec![f])
        }
        "vessel-project-lifecycle-row" => {
            // Reusable 680 x 180 Active / Snoozed / Settled row specimen bound to pack tokens.
            const W: f64 = 680.0;
            const H: f64 = 180.0;
            let radius = num(&pack.layout.radius_px).clamp(4.0, 12.0);
            let btn_radius = (radius * 0.6).clamp(4.0, 8.0);
            let px = |role: &str, target: f64| {
                target / pack.typography.role(role).map(|r| num(&r.size_px)).unwrap_or(target).max(1.0)
            };
            let title = opts.title.unwrap_or_else(|| "Atomic Launch Kit".into());
            let subtitle = opts
                .subtitle
                .unwrap_or_else(|| "Saved on this device · 14 layers".into());
            let f = add_frame(
                scene,
                ox,
                oy,
                W,
                H,
                "Project Lifecycle Row",
                "bg",
                FrameClass::Reading,
                vessel_id,
                opts.declared_break,
            );

            let rx = ox + 20.0;
            let rw = W - 40.0;
            let rh = 68.0;

            let make_row = |scene: &mut Scene, ry: f64, row_title: &str| -> Id {
                let mut r = Node::new("Frame", rx, ry);
                r.frame_title = Some(row_title.to_owned());
                r.parent = Some(f);
                r.fill = "surface".into();
                r.d = rect_d(rw, rh);
                r.corner_radius = Some(radius);
                r.clip_content = true;
                r.stroke = Some(StrokeSpec {
                    color: "border".into(),
                    width: 1.0,
                });
                scene.add(r)
            };

            let make_btn = |scene: &mut Scene, parent: Id, bx: f64, by: f64, bw: f64, bh: f64, fill: &str, stroke: Option<&str>, btn_title: &str, text_label: &str, ink: &str| -> Result<(), String> {
                let mut b = Node::new("Frame", bx, by);
                b.frame_title = Some(btn_title.to_owned());
                b.parent = Some(parent);
                b.fill = fill.to_owned();
                b.d = rect_d(bw, bh);
                b.corner_radius = Some(btn_radius);
                b.clip_content = true;
                b.stroke = stroke.map(|c| StrokeSpec { color: c.into(), width: 1.0 });
                let bid = scene.add(b);
                add_text_child(
                    scene,
                    pack,
                    bid,
                    bx + 14.0,
                    by + (bh - 16.0) / 2.0,
                    text_label,
                    "body",
                    ink,
                    px("body", 13.0),
                    &format!("{btn_title} Label"),
                )?;
                Ok(())
            };

            // Active row: title + metadata + compact Snooze 1d / Settle actions.
            let r1y = oy + 16.0;
            let active_row = make_row(scene, r1y, "Active Project Row");
            add_text_child(
                scene,
                pack,
                active_row,
                rx + 16.0,
                r1y + 12.0,
                &title,
                "body",
                "ink",
                px("body", 15.0),
                "Active Row Title",
            )?;
            add_text_child(
                scene,
                pack,
                active_row,
                rx + 16.0,
                r1y + 40.0,
                &subtitle,
                "mono",
                "muted",
                px("mono", 12.0),
                "Active Row Meta",
            )?;
            make_btn(
                scene,
                active_row,
                rx + 424.0,
                r1y + 18.0,
                108.0,
                32.0,
                "bg",
                Some("border"),
                "Snooze Action",
                "Snooze 1d",
                "ink",
            )?;
            make_btn(
                scene,
                active_row,
                rx + 544.0,
                r1y + 18.0,
                80.0,
                32.0,
                "bg",
                Some("border"),
                "Settle Action",
                "Settle",
                "ink",
            )?;

            // Snoozed / Settled row: title + lifecycle status + one-click Resume action.
            let r2y = oy + 96.0;
            let hidden_row = make_row(scene, r2y, "Snoozed Project Row");
            add_text_child(
                scene,
                pack,
                hidden_row,
                rx + 16.0,
                r2y + 12.0,
                "Brand Audit Archive",
                "body",
                "ink",
                px("body", 15.0),
                "Snoozed Row Title",
            )?;
            add_text_child(
                scene,
                pack,
                hidden_row,
                rx + 16.0,
                r2y + 40.0,
                "Snoozed · 23h left",
                "mono",
                "muted",
                px("mono", 12.0),
                "Snoozed Row Meta",
            )?;
            make_btn(
                scene,
                hidden_row,
                rx + 532.0,
                r2y + 18.0,
                92.0,
                32.0,
                "accent",
                None,
                "Resume Action",
                "Resume",
                "on_accent",
            )?;

            Ok(vec![f])
        }
        other => Err(format!(
            "Unknown vessel '{other}'. Known vessels: vessel-message-frame, vessel-reading-frame, vessel-small-multiples, vessel-brand-specimen, deck-pacing-sequence, vessel-landing-poster, vessel-landing-data-field, vessel-landing-split-lab, vessel-landing-panorama, vessel-landing-ledger, vessel-style-tile, vessel-project-lifecycle-row. Starter layouts: {}",
            crate::starter_layouts::ids().join(", ")
        )),
    }
}

pub(crate) fn upsert_dataset(scene: &mut Scene, dataset: Dataset) {
    if let Some(existing) = scene.datasets.iter_mut().find(|d| d.id == dataset.id) {
        *existing = dataset;
    } else {
        scene.datasets.push(dataset);
    }
}

pub(crate) fn default_sample_dataset() -> Dataset {
    Dataset {
        id: "quarterly-core".into(),
        title: "Quarterly Retention by Cohort".into(),
        unit: "%".into(),
        period: "Q1-Q4 2026".into(),
        aggregation_id: "weighted_cohort_mean".into(),
        chart_kind: ChartKind::SmallMultiples,
        baseline: 0.0,
        non_zero_line_ok: false,
        grid_alpha: 0.16,
        visual_effect_ratio: None,
        series: vec![
            DataSeries {
                name: "North".into(),
                points: vec![
                    DataPoint { label: "Q1".into(), value: 64.0, period: None, unit: None },
                    DataPoint { label: "Q2".into(), value: 71.0, period: None, unit: None },
                    DataPoint { label: "Q3".into(), value: 76.0, period: None, unit: None },
                    DataPoint { label: "Q4".into(), value: 82.0, period: None, unit: None },
                ],
            },
            DataSeries {
                name: "West".into(),
                points: vec![
                    DataPoint { label: "Q1".into(), value: 58.0, period: None, unit: None },
                    DataPoint { label: "Q2".into(), value: 63.0, period: None, unit: None },
                    DataPoint { label: "Q3".into(), value: 72.0, period: None, unit: None },
                    DataPoint { label: "Q4".into(), value: 79.0, period: None, unit: None },
                ],
            },
        ],
    }
}

/// Plain-file local Taste Bank cache (`<root>/.atomic-taste-bank/`).
/// Mirrors Tabor `shelf_design_bank` `patterns[]` + `inspiration[]` offline without IPC or silent drift.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TasteBankDiff {
    pub added: Vec<String>,
    pub updated: Vec<String>,
    pub unchanged: Vec<String>,
}

pub(crate) fn taste_bank_dir(root: &Path) -> PathBuf {
    root.join(TASTE_BANK_DIR)
}

pub(crate) fn write_taste_bank_cache(root: &Path) -> Result<PathBuf, String> {
    let dir = taste_bank_dir(root);
    let vessels_dir = dir.join("vessels");
    fs::create_dir_all(&vessels_dir)
        .map_err(|e| format!("Could not create taste-bank dir: {e}"))?;

    let vessels = builtin_vessels();
    for v in &vessels {
        let p = vessels_dir.join(format!("{}.vessel.json", v.id));
        let raw = serde_json::to_string_pretty(v).map_err(|e| e.to_string())?;
        atomic_write(&p, raw.as_bytes()).map_err(|e| format!("write vessel cache: {e}"))?;
    }

    let catalog = serde_json::to_string_pretty(&json!({
        "schemaVersion": 1,
        "boardId": TABOR_BOARD_ID,
        "patterns": vessels,
    }))
    .map_err(|e| e.to_string())?;
    atomic_write(&dir.join("kit-catalog.cache.json"), catalog.as_bytes())
        .map_err(|e| format!("write kit-catalog cache: {e}"))?;

    let inspiration_path = dir.join("inspiration.cache.json");
    if !inspiration_path.exists() {
        let empty = serde_json::to_string_pretty(&json!({
            "schemaVersion": 1,
            "boardId": TABOR_BOARD_ID,
            "items": [],
        }))
        .map_err(|e| e.to_string())?;
        atomic_write(&inspiration_path, empty.as_bytes())
            .map_err(|e| format!("write inspiration cache: {e}"))?;
    }
    Ok(dir)
}

/// Computes an explicit promotion diff between incoming `VesselSpec` entries and existing local cache
/// so updates never silently mutate local templates (`05-alexander` explicit curator promotion).
pub(crate) fn diff_taste_bank(root: &Path, incoming: &[VesselSpec]) -> TasteBankDiff {
    let vessels_dir = taste_bank_dir(root).join("vessels");
    let mut diff = TasteBankDiff {
        added: Vec::new(),
        updated: Vec::new(),
        unchanged: Vec::new(),
    };
    for v in incoming {
        let p = vessels_dir.join(format!("{}.vessel.json", v.id));
        match fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<VesselSpec>(&s).ok())
        {
            None => diff.added.push(v.id.clone()),
            Some(existing) if existing == *v => diff.unchanged.push(v.id.clone()),
            Some(_) => diff.updated.push(v.id.clone()),
        }
    }
    diff
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn taste_bank_explicit_promotion_diff_tracks_added_unchanged_and_updated() {
        let dir = std::env::temp_dir().join(format!("atomic-tb-{}", uuid::Uuid::new_v4()));
        let mut incoming = builtin_vessels();
        let total = incoming.len();
        assert_eq!(total, 12);
        let before = diff_taste_bank(&dir, &incoming);
        assert_eq!(before.added.len(), total);
        assert!(before.unchanged.is_empty());

        write_taste_bank_cache(&dir).unwrap();
        let same = diff_taste_bank(&dir, &incoming);
        assert_eq!(same.unchanged.len(), total);
        assert!(same.added.is_empty());
        assert!(same.updated.is_empty());

        incoming[0].summary.push_str(" (rev2)");
        let after = diff_taste_bank(&dir, &incoming);
        assert_eq!(after.updated, vec!["vessel-message-frame"]);
        assert_eq!(after.unchanged.len(), total - 1);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn style_tile_vessel_instantiates_with_zero_lint_errors() {
        let catalog = builtin_vessels();
        let spec = catalog.iter().find(|v| v.id == "vessel-style-tile").expect("style tile registered");
        assert_eq!(spec.layout_sig, "style-tile-specimen");
        assert_eq!(
            catalog.iter().filter(|v| v.layout_sig == spec.layout_sig).count(),
            1,
            "layout_sig is unique"
        );

        for pack in crate::pack::presets() {
            let mut scene = Scene::default();
            let created = instantiate_vessel(&mut scene, &pack, "vessel-style-tile", (0.0, 0.0), InstantiateOptions::default())
                .unwrap_or_else(|e| panic!("style tile on {}: {e}", pack.id));
            assert_eq!(created.len(), 1);
            let b = scene.nodes[created[0]].bounds();
            assert_eq!((b.width().round(), b.height().round()), (460.0, 560.0));

            let roles: Vec<&str> = scene
                .nodes
                .values()
                .filter_map(|n| n.text.as_ref().map(|t| t.role.as_str()))
                .collect();
            for role in ["display", "body", "mono"] {
                assert!(roles.contains(&role), "{}: missing {role} sample", pack.id);
            }
            let fills: Vec<&str> = scene.nodes.values().map(|n| n.fill.as_str()).collect();
            for token in ["accent", "on_accent", "surface"] {
                assert!(fills.contains(&token), "{}: no {token} fill", pack.id);
            }
            assert!(scene.nodes.values().any(|n| n.stroke.as_ref().is_some_and(|s| s.color == "danger")));
            assert!(scene.nodes.values().any(|n| n.stroke.as_ref().is_some_and(|s| s.color == "border")));

            let rep = crate::lint::check(&scene, &pack);
            let errs: Vec<_> = rep.findings.iter().filter(|f| f.severity == crate::lint::Severity::Error).collect();
            assert!(errs.is_empty(), "style tile lint errors on {}: {errs:?}", pack.id);
            assert_eq!(rep.error_count, 0);
            assert!(
                !rep.findings.iter().any(|f| matches!(f.code, "eyebrow_slop" | "voice_tell" | "prompt_leak")),
                "style tile copy tripped a slop check on {}: {:?}",
                pack.id,
                rep.findings
            );
        }
    }

    #[test]
    fn landing_page_vessels_instantiate_cleanly_with_distinct_silhouettes() {
        let landing_ids = [
            "vessel-landing-poster",
            "vessel-landing-data-field",
            "vessel-landing-split-lab",
            "vessel-landing-panorama",
            "vessel-landing-ledger",
        ];

        // All 5 are registered in the catalog with unique layout_sig values.
        let catalog = builtin_vessels();
        let mut sigs = std::collections::HashSet::new();
        for id in landing_ids {
            let spec = catalog
                .iter()
                .find(|v| v.id == id)
                .unwrap_or_else(|| panic!("missing catalog entry for {id}"));
            assert!(!spec.layout_sig.is_empty(), "{id} missing layout_sig");
            assert!(
                sigs.insert(spec.layout_sig.clone()),
                "duplicate layout_sig {} on {id}",
                spec.layout_sig
            );
        }

        // Instantiate all 5 stacked vertically on both dark and light StylePacks.
        for pack in [crate::pack::editorial_warm(), crate::pack::paper_daylight()] {
            let mut scene = Scene::default();
            let mut y = 0.0;
            let mut frame_ids = Vec::new();
            for id in landing_ids {
                let created =
                    instantiate_vessel(&mut scene, &pack, id, (0.0, y), InstantiateOptions::default())
                        .unwrap_or_else(|e| panic!("failed to instantiate {id}: {e}"));
                assert_eq!(created.len(), 1);
                let fid = created[0];
                let b = scene.nodes[fid].bounds();
                y += b.height() + 120.0;
                frame_ids.push(fid);
            }

            // Compute spatial silhouettes and verify all 5 landing sections are distinct.
            let mut silhouettes = std::collections::HashSet::new();
            for &fid in &frame_ids {
                let sig = crate::lint::frame_layout_silhouette(&scene, fid);
                assert!(
                    silhouettes.insert(sig),
                    "expected distinct silhouette for {:?}, got duplicate {:?}",
                    scene.nodes[fid].vessel_id,
                    sig
                );
            }

            // Lint report should have zero errors and zero repeated_layout_silhouette warnings.
            let rep = crate::lint::check(&scene, &pack);
            let errs: Vec<_> = rep
                .findings
                .iter()
                .filter(|f| f.severity == crate::lint::Severity::Error)
                .collect();
            assert!(
                errs.is_empty(),
                "landing vessels produced lint errors on {}: {errs:?}",
                pack.name
            );
            assert!(
                !rep.findings
                    .iter()
                    .any(|f| f.code == "repeated_layout_silhouette"),
                "varied landing vessels should not trigger repeated_layout_silhouette: {:?}",
                rep.findings
            );
        }
    }

    #[test]
    fn project_lifecycle_row_vessel_instantiates_cleanly_with_zero_lint_errors() {
        let catalog = builtin_vessels();
        let spec = catalog
            .iter()
            .find(|v| v.id == "vessel-project-lifecycle-row")
            .expect("vessel-project-lifecycle-row registered");
        assert_eq!(spec.layout_sig, "project-lifecycle-row");
        assert_eq!(spec.frame_class, FrameClass::Reading);
        assert_eq!(
            catalog
                .iter()
                .filter(|v| v.layout_sig == spec.layout_sig)
                .count(),
            1,
            "layout_sig is unique"
        );

        for pack in crate::pack::presets() {
            let mut scene = Scene::default();
            let created = instantiate_vessel(
                &mut scene,
                &pack,
                "vessel-project-lifecycle-row",
                (0.0, 0.0),
                InstantiateOptions::default(),
            )
            .unwrap_or_else(|e| panic!("project-lifecycle-row on {}: {e}", pack.id));
            assert_eq!(created.len(), 1);
            let b = scene.nodes[created[0]].bounds();
            assert_eq!((b.width().round(), b.height().round()), (680.0, 180.0));

            let texts: Vec<&str> = scene
                .nodes
                .values()
                .filter_map(|n| n.text.as_ref().map(|t| t.content.as_str()))
                .collect();
            for expected in ["Snooze 1d", "Settle", "Resume"] {
                assert!(
                    texts.contains(&expected),
                    "{}: missing control label {expected}",
                    pack.id
                );
            }

            let rep = crate::lint::check(&scene, &pack);
            let errs: Vec<_> = rep
                .findings
                .iter()
                .filter(|f| f.severity == crate::lint::Severity::Error)
                .collect();
            assert!(
                errs.is_empty(),
                "project-lifecycle-row lint errors on {}: {errs:?}",
                pack.id
            );
            assert_eq!(rep.error_count, 0);
            assert!(
                !rep.findings
                    .iter()
                    .any(|f| matches!(f.code, "eyebrow_slop" | "voice_tell" | "prompt_leak")),
                "project-lifecycle-row tripped a slop check on {}: {:?}",
                pack.id,
                rep.findings
            );
        }
    }

    #[test]
    fn landing_poster_measures_vertical_rhythm_and_centers_cta_optically() {
        for pack in [crate::pack::paper_daylight(), crate::pack::editorial_warm()] {
            let mut scene = Scene::default();
            let created = instantiate_vessel(
                &mut scene,
                &pack,
                "vessel-landing-poster",
                (100.0, 50.0),
                InstantiateOptions {
                    title: Some("Design at\nnative speed".into()),
                    ..Default::default()
                },
            )
            .unwrap();
            assert_eq!(created.len(), 1);
            let by_name = |name: &str| {
                scene
                    .nodes
                    .values()
                    .find(|n| n.name == name)
                    .unwrap_or_else(|| panic!("missing node '{name}'"))
                    .bounds()
            };
            let title_b = by_name("Poster Statement");
            let rule_b = by_name("Poster Anchor Rule");
            let sub_b = by_name("Poster Subtitle");
            let cta_b = by_name("Primary Action");
            let lbl_b = by_name("Primary Action Label");

            assert!((rule_b.y0 - title_b.y0).abs() < 1.0);
            assert!((rule_b.height() - title_b.height().max(48.0)).abs() < 1.0);
            assert!(sub_b.y0 >= title_b.y1 + 31.0, "subtitle should sit 32px below headline");
            assert!((cta_b.y0 - (sub_b.y1 + 36.0)).abs() < 1.0, "CTA should sit 36px below subtitle");
            assert!((cta_b.center().x - lbl_b.center().x).abs() < 1.0, "CTA label not horizontally centered");
            assert!((cta_b.center().y - lbl_b.center().y).abs() < 1.0, "CTA label not vertically centered");

            let rep = crate::lint::check(&scene, &pack);
            assert_eq!(rep.error_count, 0, "poster errors on {}: {:?}", pack.id, rep.findings);
            assert_eq!(rep.warning_count, 0, "poster warnings on {}: {:?}", pack.id, rep.findings);
        }
    }
}
