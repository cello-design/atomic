pub(super) mod controls;
mod horizon;
mod live_motion;
mod inspector;
pub(in crate::view) mod layout;
mod pen;
pub(in crate::view) mod scheduler;
mod tools;
pub(super) mod type_tool;
use crate::headless::Picker as _;
use super::*;
use crate::scene::{Id, Node, Scene};
pub(crate) use controls::{capture, release};
pub(in crate::view) use horizon::{audition_finish, toggle_light, toggle_rehearsal};
pub(in crate::view) use inspector::{ImageTake, ProtoSlide, poll_image_take, stop_prototype};
use rune::{BlendMode, Drag, Phase, TextEdit};
use std::{fs, time::Duration};
const BLUE: u32 = 0x63b6ff;
/// Undo keeps at most this many steps and about this much memory in each tab.
const UNDO_STEPS: usize = 100;
const UNDO_BYTES: usize = 256 * 1024 * 1024;
pub(super) enum Change {
    Canvas(Scene, Vec<Id>),
    Tokens(Box<StylePack>),
    /// Artwork and design tokens restored together (accepting a branch with token changes).
    Merge(Scene, Vec<Id>, Box<StylePack>),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct ExportGate {
    pub(super) movie: bool,
    pub(super) via_pc: bool,
}
#[allow(dead_code)]
#[derive(Clone, Debug, PartialEq)]
pub(super) enum PreviewEdit {
    Fill(String),
    StrokeColor(String),
    GradientStop(usize, String),
    Shader(crate::finish::Finish),
    Blend(String),
    Opacity(f64),
    Radius(f64),
    StrokeWidth(f64),
    Shadow(u8), // 0 = off, 1 = soft, 2 = crisp
    FlowMode(Option<crate::arrangement::Flow>),
    Padding(f64),
    Gap(f64),
    ShaderScale(f32),
    ShaderContrast(f32),
    ShaderIntensity(f32),
    ShaderAngle(f32),
    ShaderGrain(f32),
    ShaderSpeed(f32),
    ShaderTint(Option<String>),
    ShaderMask(crate::scene::ShaderMask),
    ShaderMaskThreshold(f32),
    ShaderMaskSoftness(f32),
    ShaderBlend(crate::scene::ShaderBlend),
    ShaderReset,
}

impl PreviewEdit {
    pub(super) fn badge_label(&self) -> String {
        match self {
            Self::Fill(tok) => format!("Preview · Fill {tok}"),
            Self::StrokeColor(tok) => format!("Preview · Stroke {tok}"),
            Self::GradientStop(_, tok) => format!("Preview · Stop {tok}"),
            Self::Shader(f) => format!("Preview · {}", f.name()),
            Self::Blend(m) => format!("Preview · Blend {m}"),
            Self::Opacity(v) => format!("Preview · {:.0}%", v * 100.0),
            Self::Radius(r) => format!("Preview · R{r:.0}"),
            Self::StrokeWidth(w) => if *w <= 0.0 {
                "Preview · No stroke".into()
            } else {
                format!("Preview · Stroke {w:.0}px")
            },
            Self::Shadow(0) => "Preview · No shadow".into(),
            Self::Shadow(1) => "Preview · Soft shadow".into(),
            Self::Shadow(_) => "Preview · Crisp shadow".into(),
            Self::FlowMode(None) => "Preview · Free layout".into(),
            Self::FlowMode(Some(f)) => format!(
                "Preview · {} layout",
                if f.axis == crate::arrangement::Axis::Horizontal { "Row" } else { "Column" }
            ),
            Self::Padding(p) => format!("Preview · Padding {p:.0}px"),
            Self::Gap(g) => format!("Preview · Gap {g:.0}px"),
            Self::ShaderScale(v) => format!("Preview · Scale {v:.2}×"),
            Self::ShaderContrast(v) => format!("Preview · Contrast {v:.2}"),
            Self::ShaderIntensity(v) => format!("Preview · Mix {:.0}%", v * 100.0),
            Self::ShaderAngle(v) => format!("Preview · Angle {v:.0}°"),
            Self::ShaderGrain(v) => format!("Preview · Grain {:.0}%", v * 100.0),
            Self::ShaderSpeed(v) => format!("Preview · Speed {v:.1}×"),
            Self::ShaderTint(None) => "Preview · Auto tint".into(),
            Self::ShaderTint(Some(t)) => format!("Preview · Tint {t}"),
            Self::ShaderMask(m) => format!("Preview · Mask {}", m.label()),
            Self::ShaderMaskThreshold(v) => format!("Preview · Cutoff {:.0}%", v * 100.0),
            Self::ShaderMaskSoftness(v) => format!("Preview · Feather {:.0}%", v * 100.0),
            Self::ShaderBlend(b) => format!("Preview · Blend {}", b.label()),
            Self::ShaderReset => "Preview · Reset shader".into(),
        }
    }
}

/// Compositor-thread GPU camera (`Live` bindings) + exponential-decay kinetic wheel smoothing
/// + octave LOD tessellation bucket so scrolling and zooming stay fluid at 120+ Hz without
/// rebuilding artwork, re-tessellating Bézier paths, or reallocating `ElementShader` GPU textures.
pub(super) struct Camera {
    pub(super) pan: rune::Live<[f32; 2]>,
    pub(super) scale: rune::Live<f32>,
    pub(super) grid_offset: rune::Live<[f32; 2]>,
    pub(super) lod_z: f32,
    pub(super) gliding: bool,
    pub(super) target_pan: [f32; 2],
    pub(super) target_log_z: f32,
    pub(super) zoom_locked: bool,
    pub(super) zoom_anchor: [f32; 2],
    pub(super) anchor_world: [f32; 2],
    pub(super) frozen_zoom_pct: i32,
    pub(super) last_t: f64,
    pub(super) settle_lod_at: f64,
    pub(super) lod_pending: bool,
}

impl Default for Camera {
    fn default() -> Self {
        Self {
            pan: rune::Live::new([0.0, 0.0]),
            scale: rune::Live::new(1.0),
            grid_offset: rune::Live::new([0.0, 0.0]),
            lod_z: 0.0,
            gliding: false,
            target_pan: [0.0, 0.0],
            target_log_z: 0.0,
            zoom_locked: false,
            zoom_anchor: [0.0, 0.0],
            anchor_world: [0.0, 0.0],
            frozen_zoom_pct: 100,
            last_t: 0.0,
            settle_lod_at: 0.0,
            lod_pending: false,
        }
    }
}

/// Cached 32×32 anti-aliased RGBA dot tile for O(1) single-quad GPU dot-grid rendering.
pub(super) fn dot_grid_tile() -> rune::Pixels {
    static TILE: std::sync::OnceLock<rune::Pixels> = std::sync::OnceLock::new();
    TILE.get_or_init(|| {
        const DIM: u32 = 32;
        let mut rgba = vec![0u8; (DIM * DIM * 4) as usize];
        let cx = 2.0_f32;
        let cy = 2.0_f32;
        let rad = 1.45_f32;
        for py in 0..DIM {
            let dy = (py as f32 + 0.5) - cy;
            for px in 0..DIM {
                let dx = (px as f32 + 0.5) - cx;
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = (rad + 0.65 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    let i = ((py * DIM + px) * 4) as usize;
                    rgba[i] = 0x41;
                    rgba[i + 1] = 0x43;
                    rgba[i + 2] = 0x47;
                    rgba[i + 3] = (cov * 255.0).round() as u8;
                }
            }
        }
        rune::Pixels::from_rgba(DIM, DIM, rgba)
    })
    .clone()
}

#[derive(Default)]
pub struct Editor {
    /// Only the opt-in offscreen recorder sets this. Desktop polling is unchanged.
    pub(crate) live_recording: bool,
    pub(super) page:navigation::Page,
    nav: controls::Nav,
    pub(super) previous_copy: Option<PathBuf>,
    pub(super) preview: Option<(PathBuf, project::Revision)>,
    pub(super) baseline: project::Baseline,
    pub(super) tab: workspace::Tab,
    pub(super) versions: Vec<PathBuf>,
    pub(super) outputs: Vec<crate::receipt::Receipt>,
    pub(super) export_record: Option<crate::receipt::Receipt>,
    pub(super) export_warning: Option<String>,
    pub(super) pending: Option<super::agent::Pending>,
    pub(super) selected_only: bool,
    pub(super) viewport: [f32; 2],
    pub(super) scope: Vec<Id>,
    pub(super) extra: Vec<Id>,
    pub(in crate::view) key_object: Option<Id>,
    pub(super) mono: bool,
    pub(super) clear: bool,
    pub(super) double: bool,
    pub(super) job: Option<std::sync::mpsc::Receiver<workspace::ExportResult>>,
    pub(super) points: bool,
    pub(super) anchor: Option<usize>,
    pub(super) sel_anchor: Option<usize>,
    handle: u8,
    pub(super) eyedropper: bool,
    pub(super) eyedropper_hex: Option<String>,
    pub(super) session: Option<crate::session::Session>,
    pub(super) peers: Vec<(String, f64, f64)>,
    /// Active ephemeral per-actor cursors from headless MCP agents on the current project + page.
    /// Independent of Local Session (`session`); kept out of project content, undo, exports, and Vault.
    pub(super) external_cursors: Vec<crate::agent_presence::AgentPresenceRecord>,
    pub(super) live_motion: live_motion::LiveMotion,
    pub(super) external_cursors_stamp: (u64, u128),
    pub(super) publish: bool,
    pub(super) defer_history_publish: bool,
    pub(super) next_tick: f64,
    pub(super) held: Vec<Id>,
    pub(crate) scene: Scene,
    pub(crate) sel: Option<Id>,
    pub(super) undo: Vec<Change>,
    pub(super) redo: Vec<Change>,
    /// Estimated size of each `undo` entry, filled in by `remember`.
    undo_bytes: Vec<usize>,
    pub(super) pan: [f32; 2],
    pub(super) z: f32,
    pub(super) cam: Camera,
    pub styles: bool,
    pub(super) drag: Option<Scene>,
    pub(super) start: [f32; 2],
    pub(super) changed: bool,
    pub(super) specimens: bool,
    pub(super) category: usize,
    pub(super) library: Option<usize>,
    pub(crate) sequence: Option<sequence::Preview>,
    pub(super) hex: TextEdit,
    pub(super) mode_name: TextEdit,
    pub(super) auto_apply: bool,
    pub(super) try_copy: bool,
    pub(super) prompt_at: [f64; 2],
    pub(super) prompt: TextEdit,
    pub(super) ask: bool,
    pub(super) cursor: [f64; 2],
    pub(super) agent: Option<[f64; 2]>,
    pub file: PathBuf,
    pub(super) peer: Option<super::peer::Peer>,
    pub(crate) slate_context: Option<crate::slate::SlateContext>,
    pub(super) next_disk_check: f64,
    pub(super) last_disk_stamp: Option<(u64, u128, u64, u128)>,
    /// On-demand `Shift+L` X-Ray lint overlay (quiet by default).
    pub(in crate::view) xray_lint: bool,
    /// Cached background idle audit report (`skip_drafts: true`).
    pub(super) audit_report: Option<crate::lint::Report>,
    pub(super) audit_ver: u64,
    pub(super) audit_pending_ver: u64,
    pub(super) audit_due_at: f64,
    pub(super) next_audit_poll: f64,
    pub(super) audit_index: usize,
    pub(super) audit_muted: bool,
    /// Search query for the global `⌘/` keyboard shortcuts keymap overlay.
    pub(super) keymap_query: TextEdit,
    /// Inline Slate export preflight gate when direct Slate handoff has blocking errors.
    pub(super) export_gate: Option<ExportGate>,
    /// Cached agent branches under `.atomic-branches/` (Wave 10A, zero per-frame disk I/O).
    pub(super) branches: Vec<crate::branches::BranchSummary>,
    pub(super) branch_revision: Option<[u8; 32]>,
    pub(super) branch_preview: Option<crate::branches::BranchFile>,
    pub(super) branch_conflicts: Vec<crate::branches::TasteConflict>,
    pub(super) show_resolved_branches: bool,
    /// Design-canvas branch compare: `BRANCH_VIEW`, `MAIN_VIEW` or `SPLIT_VIEW`.
    pub(super) branch_compare_mode: u8,
    /// Split divider position as a fraction of the viewport width (Main left, Branch right).
    pub(super) branch_split_ratio: f32,
    pub(super) branch_split_origin: Option<f32>,
    /// Main's tokens with the previewed branch's token changes applied (`None` = unchanged).
    pub(super) branch_style: Option<StylePack>,
    /// Stat stamp of `.atomic-branches/` so agent-proposed branches show up live.
    pub(super) branch_menu: bool,
    pub(super) branch_query: rune::TextEdit,
    pub(super) branches_stamp: (u64, u128),
    /// Cached native `JourneyGraph` flow state & async downscaled capture thumbnails (Wave 10A).
    pub(super) flow_cache: Option<crate::journey::JourneyGraph>,
    /// `flow.json` as last read or written here, so a save can tell what others changed since.
    pub(super) flow_base: Option<crate::journey::JourneyGraph>,
    /// Closing was already held back once for a flow edit that isn't saved yet.
    pub(super) flow_held_close: bool,
    pub(super) flow_rev: u64,
    pub(super) flow_selected: Option<String>,
    pub(super) flow_dark: bool,
    pub(super) flow_thumbs: HashMap<String, rune::Pixels>,
    /// Collapsed page group names in the left `Pages` rail (default all expanded).
    pub(super) collapsed_page_groups: std::collections::HashSet<String>,
    pub(super) flow_thumb_job: Option<std::sync::mpsc::Receiver<(String, Option<rune::Pixels>)>>,
    pub(super) flow_thumb_inflight: Option<String>,
    pub(super) flow_thumb_failed: Option<String>,
    /// Active Slate render driver (`Passthrough`, `Baku`, or `Raea`, Wave 10C).
    pub(super) slate_driver: crate::slate::Driver,
    /// Inline customizable Sourcing & Curation Modal for Local Visual Inspiration Library.
    pub(super) sourcing_prefs: crate::inspiration::SourcingPrefs,
    pub(super) curate_open: bool,
    pub(super) curate_customize: bool,
    pub(super) curate_source: u8,
    pub(super) curate_input: TextEdit,
    pub(super) curate_tag_filter: Option<String>,
    pub(super) curate_results: Vec<crate::inspiration::SourceCandidate>,
    pub(super) curate_job: Option<std::sync::mpsc::Receiver<Result<(Vec<crate::references::Reference>, String), String>>>,
    pub(super) curate_search_job: Option<std::sync::mpsc::Receiver<Result<Vec<crate::inspiration::SourceCandidate>, String>>>,
    /// Inline Custom WGSL Shader Studio state (cached presets = zero per-frame disk I/O).
    pub(super) wgsl_open: bool,
    pub(super) wgsl_code: TextEdit,
    pub(super) wgsl_name: TextEdit,
    pub(super) wgsl_error: Option<String>,
    pub(super) wgsl_presets: Vec<(String, PathBuf)>,
    /// Live non-destructive Inspector hover preview (zero undo pollution, zero idle overhead).
    pub(super) hover_preview: Option<PreviewEdit>,
    /// Moodboard whiteboard (`board.json`): camera, tools, selection, loaded lazily on the tab.
    pub(super) board: board::Canvas,
    /// Unreviewed agent edit markers for the active page's `LAYERS` rail.
    pub(super) edited_layers: HashMap<String, &'static str>,
    pub(super) edited_frames: HashMap<String, usize>,
    pub(super) edited_actor: Option<String>,
}
impl Editor {
    pub(super) fn clear_edit_markers(&mut self) {
        self.edited_layers.clear();
        self.edited_frames.clear();
        self.edited_actor = None;
    }

    pub(super) fn enter_prototype_mode(&mut self) {
        self.page.prototype_mode = true;
        self.nav.inspector = false;
    }
    pub(super) fn set_hover_preview(&mut self, over: bool, edit: PreviewEdit) {
        if over {
            self.hover_preview = Some(edit);
        } else if self.hover_preview.as_ref() == Some(&edit) {
            self.hover_preview = None;
        }
    }

    pub(super) fn hover_preview_scene(&self) -> Option<Scene> {
        let preview = self.hover_preview.as_ref()?;
        let ids = self.selection();
        if ids.is_empty() {
            return None;
        }
        let mut next = self.scene.clone();
        let mut needs_reflow = false;
        for &id in &ids {
            if self.is_locked(id) {
                continue;
            }
            let Some(n) = next.nodes.get_mut(id) else {
                continue;
            };
            match preview {
                PreviewEdit::Fill(tok) => {
                    // Composable Surface Stack: preview targeted Fill sublayer without destroying others.
                    n.fill = tok.clone();
                    if !n.fills.is_empty() {
                        let target = self
                            .page
                            .active_fill_idx
                            .filter(|&i| i < n.fills.len())
                            .or_else(|| {
                                n.fills
                                    .iter()
                                    .rposition(|l| matches!(l.kind, crate::scene::FillKind::Solid { .. }))
                            });
                        if let Some(idx) = target
                            && let crate::scene::FillKind::Solid { color } = &mut n.fills[idx].kind
                        {
                            *color = tok.clone();
                        }
                    }
                }
                PreviewEdit::StrokeColor(tok) => {
                    if let Some(st) = n.stroke.as_mut() {
                        st.color = tok.clone();
                    }
                    if let Some(sl) = n.strokes.last_mut() {
                        sl.color = tok.clone();
                    }
                }
                PreviewEdit::GradientStop(idx, tok) => {
                    if let Some(g) = n.gradient.as_mut()
                        && let Some(st) = g.stops.get_mut(*idx)
                    {
                        st.color = tok.clone();
                    }
                    if !n.fills.is_empty() {
                        let target = self
                            .page
                            .active_fill_idx
                            .filter(|&i| {
                                i < n.fills.len()
                                    && matches!(n.fills[i].kind, crate::scene::FillKind::Gradient { .. })
                            })
                            .or_else(|| {
                                n.fills
                                    .iter()
                                    .rposition(|l| matches!(l.kind, crate::scene::FillKind::Gradient { .. }))
                            });
                        if let Some(fi) = target
                            && let crate::scene::FillKind::Gradient { ramp } = &mut n.fills[fi].kind
                            && let Some(st) = ramp.stops.get_mut(*idx)
                        {
                            st.color = tok.clone();
                        }
                    }
                }
                PreviewEdit::Shader(f) => {
                    n.set_finish(*f);
                    n.sync_shader_to_fills();
                }
                PreviewEdit::Blend(mode) => {
                    n.blend = mode.clone();
                }
                PreviewEdit::Opacity(v) => {
                    n.opacity = *v;
                }
                PreviewEdit::Radius(r) => {
                    n.set_corner_radius(*r);
                }
                PreviewEdit::StrokeWidth(w) => {
                    if !n.strokes.is_empty() {
                        if *w <= 0.0 {
                            n.strokes.clear();
                        } else if let Some(sl) = n.strokes.last_mut() {
                            sl.width = *w;
                        }
                        n.sync_legacy_from_strokes();
                    } else {
                        n.stroke = if *w <= 0.0 {
                            None
                        } else {
                            Some(crate::scene::StrokeSpec {
                                color: n
                                    .stroke
                                    .as_ref()
                                    .map(|st| st.color.clone())
                                    .unwrap_or_else(|| "border".into()),
                                width: *w,
                            })
                        };
                    }
                }
                PreviewEdit::Shadow(kind) => {
                    let spec = match kind {
                        0 => None,
                        1 => Some(crate::scene::ShadowSpec {
                            x: 0.0,
                            y: 8.0,
                            blur: 24.0,
                            spread: 0.0,
                            color: "#000000".into(),
                            opacity: 0.35,
                        }),
                        _ => {
                            let glow_col = if crate::scene::is_no_fill(&n.fill) {
                                "accent".to_owned()
                            } else {
                                n.fill.clone()
                            };
                            Some(crate::scene::ShadowSpec {
                                x: 0.0,
                                y: 0.0,
                                blur: 28.0,
                                spread: 0.0,
                                color: glow_col,
                                opacity: 0.65,
                            })
                        }
                    };
                    if !n.effects.is_empty() {
                        if let Some(sh) = spec {
                            n.effects.push(crate::scene::EffectLayer {
                                kind: crate::scene::EffectKind::DropShadow(sh),
                                opacity: 1.0,
                                visible: true,
                            });
                        } else {
                            n.effects.clear();
                        }
                        n.sync_legacy_from_effects();
                    } else {
                        n.shadow = spec;
                    }
                }
                PreviewEdit::FlowMode(flow) => {
                    n.flow = *flow;
                    needs_reflow = true;
                }
                PreviewEdit::Padding(pad) => {
                    if let Some(flow) = n.flow.as_mut() {
                        flow.padding = *pad;
                        flow.padding_sides = None;
                        needs_reflow = true;
                    }
                }
                PreviewEdit::Gap(gap) => {
                    if let Some(flow) = n.flow.as_mut() {
                        flow.gap = *gap;
                        needs_reflow = true;
                    }
                }
                PreviewEdit::ShaderScale(v) => n.shader_params.scale = *v,
                PreviewEdit::ShaderContrast(v) => n.shader_params.contrast = *v,
                PreviewEdit::ShaderIntensity(v) => n.shader_params.intensity = *v,
                PreviewEdit::ShaderAngle(v) => n.shader_params.angle_deg = *v,
                PreviewEdit::ShaderGrain(v) => n.shader_params.grain = *v,
                PreviewEdit::ShaderSpeed(v) => n.shader_params.speed = *v,
                PreviewEdit::ShaderTint(t) => n.shader_params.tint = t.clone(),
                PreviewEdit::ShaderMask(m) => n.shader_params.mask = *m,
                PreviewEdit::ShaderMaskThreshold(v) => n.shader_params.mask_threshold = *v,
                PreviewEdit::ShaderMaskSoftness(v) => n.shader_params.mask_softness = *v,
                PreviewEdit::ShaderBlend(b) => n.shader_params.blend = *b,
                PreviewEdit::ShaderReset => {
                    n.shader_params = crate::scene::ShaderParams::default();
                }
            }
        }
        if needs_reflow {
            for &id in &ids {
                let _ = crate::arrangement::reflow(&mut next, id);
            }
        }
        Some(next)
    }

    pub(super) fn help_open(&self) -> bool {
        self.nav.help
    }
    pub(super) fn set_help(&mut self, open: bool) {
        self.nav.help = open;
        self.nav.hover = None;
        if !open {
            self.keymap_query = TextEdit::default();
        }
    }
    pub(super) fn lint_options(&self, pack: &StylePack, skip_drafts: bool) -> crate::lint::LintOptions {
        crate::lint::slate_lint_options(pack, self.slate_context.as_ref(), skip_drafts)
    }
    pub(super) fn scene_audit_ver(&self, pack: &StylePack) -> u64 {
        workspace::hash_with(|h| {
            use std::hash::Hash;
            workspace::hash_scene(&self.scene, h);
            workspace::hash_pack(pack, h);
            self.slate_context
                .as_ref()
                .map(|c| c.safe_margin_px.to_bits())
                .hash(h);
        })
    }
    pub(super) fn refresh_audit_now(&mut self, pack: &StylePack) {
        let ver = self.scene_audit_ver(pack);
        let opts = self.lint_options(pack, true);
        let report = crate::lint::check_with_options(&self.scene, pack, &opts);
        let len = report.findings.len();
        if len == 0 {
            self.audit_index = 0;
        } else if self.audit_index >= len {
            self.audit_index = 0;
        }
        self.audit_report = Some(report);
        self.audit_ver = ver;
        self.audit_pending_ver = ver;
        self.audit_due_at = 0.0;
    }
    pub(super) fn preview_controls(&mut self, name: &str) {
        self.nav.help = name == "shortcuts";
        self.nav.inspector = name == "inspect";
        self.nav.sections = inspector::show_section(name);
        if name == "xray" {
            self.xray_lint = true;
        }
        if name == "hover" {
            self.nav.hover = self.current().or_else(|| {
                self.scene
                    .order
                    .last()
                    .copied()
                    .map(controls::Target::Layer)
            });
        }
        if matches!(name, "light" | "wheel" | "clearance") {
            horizon::preview_scene(self, name);
        }
    }
    pub(super) fn reset_navigation(&mut self) {
        self.nav.clear();
        self.points = false;
        self.anchor = None;
        self.sel_anchor = None;
        self.eyedropper = false;
        self.eyedropper_hex = None;
    }

    /// Collapse container frames and groups in the left Layers tree by default so top-level
    /// artboards remain scannable, while keeping the ancestor chain of any selected layer open.
    pub(super) fn collapse_nested_layers_default(&mut self) {
        let mut has_child: std::collections::HashSet<Id> = std::collections::HashSet::new();
        let mut groups: std::collections::HashSet<String> = std::collections::HashSet::new();
        for &id in &self.scene.order {
            let n = &self.scene.nodes[id];
            if let Some(p) = n.parent {
                has_child.insert(p);
            }
            for g in &n.groups {
                groups.insert(g.id.clone());
            }
        }
        for &id in &self.scene.order {
            if has_child.contains(&id) {
                self.nav.collapsed.insert(controls::Target::Layer(id));
            }
        }
        for g in groups {
            self.nav.collapsed.insert(controls::Target::Group(g));
        }
        for id in self.selection() {
            if let Some(n) = self.scene.nodes.get(id) {
                for g in &n.groups {
                    self.nav.collapsed.remove(&controls::Target::Group(g.id.clone()));
                }
            }
            let mut cur = self.scene.nodes.get(id).and_then(|n| n.parent);
            while let Some(p) = cur {
                self.nav.collapsed.remove(&controls::Target::Layer(p));
                cur = self.scene.nodes.get(p).and_then(|n| n.parent);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn is_layer_collapsed(&self, id: Id) -> bool {
        self.nav.collapsed.contains(&controls::Target::Layer(id))
    }

    #[cfg(test)]
    pub(super) fn select_layer_for_test(&mut self, id: Id) {
        self.select_target(Some(controls::Target::Layer(id)), false);
    }

    pub(super) fn boolean_selection(
        &mut self,
        op: crate::vector::BooleanOp,
    ) -> Result<String, String> {
        let ids: Vec<Id> = self
            .selection()
            .into_iter()
            .filter(|id| self.scene.nodes.get(*id).is_some_and(|n| !n.is_frame()))
            .collect();
        if ids.len() < 2 {
            return Err("Select at least two shapes for a boolean operation".into());
        }
        if ids.iter().any(|&id| self.is_locked(id)) {
            return Err("A selected layer is busy".into());
        }
        // Respect bottom-to-top paint order in scene.order so Subtract cuts top shapes from base.
        let ordered: Vec<Id> = self
            .scene
            .order
            .iter()
            .copied()
            .filter(|id| ids.contains(id))
            .collect();
        let paths: Vec<kurbo::BezPath> = ordered
            .iter()
            .map(|&id| self.scene.nodes[id].path())
            .collect();
        let (x, y, d) = crate::vector::boolean_many(&paths, op)?;
        let base_id = ordered[0];
        let mut next = self.scene.clone();
        let mut merged = next.nodes[base_id].clone();
        merged.uid = Some(crate::scene::new_node_uid());
        merged.name = format!("{} shape", op.label());
        merged.d = d;
        merged.x = x;
        merged.y = y;
        merged.scale = 1.0;
        merged.corner_radius = None;
        merged.text = None;
        merged.rotation_deg = 0.0;
        let insert_at = next
            .order
            .iter()
            .position(|&id| id == base_id)
            .unwrap_or(next.order.len());
        let new_id = next.nodes.insert(merged);
        next.order.insert(insert_at, new_id);
        for &old_id in &ordered {
            next.order.retain(|&id| id != old_id);
            next.nodes.remove(old_id);
        }
        self.commit_scene(next)?;
        self.select_ids(vec![new_id]);
        Ok(format!("Applied {} to {} layers", op.label(), ordered.len()))
    }

    pub(super) fn outline_selection(
        &mut self,
        pack: &crate::pack::StylePack,
    ) -> Result<String, String> {
        let id = self.sel.ok_or("Select a stroked shape or text layer")?;
        if self.is_locked(id) {
            return Err("Selected layer is busy".into());
        }
        let node = self.scene.nodes.get(id).ok_or("Selected layer missing")?;
        let (x, y, d, kind_label, fill_color) = if node.text.is_some() {
            let (x, y, d) = crate::vector::outline_text(node, pack)?;
            (x, y, d, "text", node.fill.clone())
        } else if let Some(st) = &node.stroke {
            let (x, y, d) = crate::vector::outline_stroke(node)?;
            (x, y, d, "stroke", st.color.clone())
        } else {
            return Err("Select a text layer or a shape with a stroke to outline".into());
        };
        let mut next = self.scene.clone();
        let target = &mut next.nodes[id];
        target.x = x;
        target.y = y;
        target.scale = 1.0;
        target.d = d;
        target.fill = fill_color;
        target.text = None;
        target.stroke = None;
        target.strokes.clear();
        target.corner_radius = None;
        if target.name.is_empty() || target.name == "Text" {
            target.name = "Outlined Path".into();
        }
        self.commit_scene(next)?;
        self.points = true;
        self.sel_anchor = None;
        Ok(format!("Outlined {kind_label} into editable vector path"))
    }

    pub(super) fn toggle_mask_selection(&mut self) -> Result<String, String> {
        let ids: Vec<Id> = self
            .selection()
            .into_iter()
            .filter(|id| self.scene.nodes.get(*id).is_some_and(|n| !n.is_frame()))
            .collect();
        if ids.is_empty() {
            return Err("Select a non-frame vector layer to use as a mask".into());
        }
        if ids.iter().any(|&id| self.is_locked(id)) {
            return Err("Selected layer is busy".into());
        }
        let next_mask = !self.scene.nodes[ids[0]].is_mask;
        let mut next = self.scene.clone();
        for &id in &ids {
            if let Some(n) = next.nodes.get_mut(id) {
                n.is_mask = next_mask;
            }
        }
        self.commit_scene(next)?;
        Ok(if next_mask {
            "Layer set as clipping mask · Siblings above clip to its shape".into()
        } else {
            "Removed clipping mask".into()
        })
    }

    pub(super) fn toggle_smooth_selected_anchor(&mut self) -> Result<String, String> {
        let Some(id) = self.sel else {
            return Err("Select an anchor point first".into());
        };
        let Some(idx) = self.sel_anchor else {
            return Err("Click an anchor point to toggle smooth / corner".into());
        };
        if self.is_locked(id) {
            return Err("Selected layer is busy".into());
        }
        let mut next = self.scene.clone();
        let n = &mut next.nodes[id];
        let mut path = kurbo::BezPath::from_svg(&n.d).map_err(|_| "Invalid path")?;
        if !crate::vector::toggle_smooth_anchor(&mut path, idx) {
            return Err("Could not toggle anchor smoothness".into());
        }
        n.d = path.to_svg();
        n.corner_radius = None;
        self.commit_scene(next)?;
        Ok("Toggled smooth / corner anchor".into())
    }

    pub(super) fn delete_selected_anchor(&mut self) -> Result<String, String> {
        let Some(id) = self.sel else {
            return Err("Select a path first".into());
        };
        let Some(idx) = self.sel_anchor else {
            return Err("Select an anchor point first".into());
        };
        if self.is_locked(id) {
            return Err("Selected layer is busy".into());
        }
        let mut next = self.scene.clone();
        let n = &mut next.nodes[id];
        let mut path = kurbo::BezPath::from_svg(&n.d).map_err(|_| "Invalid path")?;
        if !crate::vector::delete_anchor(&mut path, idx) {
            return Err("Path needs at least 3 vertices".into());
        }
        n.d = path.to_svg();
        n.corner_radius = None;
        self.commit_scene(next)?;
        self.sel_anchor = None;
        Ok("Deleted anchor point".into())
    }

    pub(super) fn sample_canvas_color(
        &self,
        pack: &crate::pack::StylePack,
        wx: f64,
        wy: f64,
    ) -> String {
        let pt = kurbo::Point::new(wx, wy);
        let root = self.scene.root.as_deref().or_else(|| self.file.parent());
        for &id in self.scene.order.iter().rev() {
            let n = &self.scene.nodes[id];
            if n.hidden || n.is_section() || n.opacity <= 0.01 {
                continue;
            }
            if !kurbo::Shape::contains(&n.path(), pt) {
                continue;
            }
            if let (Some((rel, _)), Some(rdir)) = (n.active_image_fill(), root)
                && let Ok(rgba) = crate::image_asset::load_rgba_cached(rdir, rel)
            {
                let bb = n.bounds();
                let u = ((wx - bb.x0) / bb.width().max(1.0)).clamp(0.0, 0.9999);
                let v = ((wy - bb.y0) / bb.height().max(1.0)).clamp(0.0, 0.9999);
                let px = (u * rgba.width() as f64) as u32;
                let py = (v * rgba.height() as f64) as u32;
                let p = rgba.get_pixel(px.min(rgba.width().saturating_sub(1)), py.min(rgba.height().saturating_sub(1)));
                return format!("#{:02x}{:02x}{:02x}", p[0], p[1], p[2]);
            }
            if let Some(g) = &n.gradient
                && !g.stops.is_empty()
            {
                let bb = n.bounds();
                let t = ((wx - bb.x0) / bb.width().max(1.0)).clamp(0.0, 1.0);
                let stop = g
                    .stops
                    .iter()
                    .min_by(|a, b| (a.offset - t).abs().total_cmp(&(b.offset - t).abs()))
                    .unwrap_or(&g.stops[0]);
                let resolved = pack.palette.get(&stop.color).unwrap_or(&stop.color);
                if let Some([r, g, b]) = crate::pack::parse_hex(resolved) {
                    return format!("#{r:02x}{g:02x}{b:02x}");
                }
            }
            let resolved = pack.palette.get(&n.fill).unwrap_or(&n.fill);
            if let Some([r, g, b]) = crate::pack::parse_hex(resolved) {
                return format!("#{r:02x}{g:02x}{b:02x}");
            }
        }
        "#0f1216".into()
    }
    pub(super) fn selection(&self) -> Vec<Id> {
        let mut ids: Vec<_> = self.sel.into_iter().collect();
        for &id in &self.extra {
            if !ids.contains(&id) && self.scene.nodes.contains_key(id) {
                ids.push(id)
            }
        }
        ids
    }
    pub(in crate::view) fn active_key_object(&self) -> Option<Id> {
        let key = self.key_object?;
        let ids = self.selection();
        (ids.len() >= 2 && ids.contains(&key) && self.scene.nodes.contains_key(key)).then_some(key)
    }
    pub(in crate::view) fn sanitize_key_object(&mut self) {
        self.key_object = self.active_key_object();
    }
    pub(in crate::view) fn toggle_key_object(&mut self, id: Id) {
        let ids = self.selection();
        if ids.len() < 2 || !ids.contains(&id) || !self.scene.nodes.contains_key(id) {
            self.key_object = None;
        } else if self.key_object == Some(id) {
            self.key_object = None;
        } else {
            self.key_object = Some(id);
        }
    }
    pub(crate) fn export_scene(&self) -> Result<Scene, String> {
        let chosen = if self.selected_only {
            let chosen = self.selection();
            if chosen.is_empty() {
                return Err("Select the artwork to export".into());
            }
            chosen
        } else {
            vec![]
        };
        self.output_for(&chosen, self.mono)
    }
    pub(super) fn output_for(&self, chosen: &[Id], mono: bool) -> Result<Scene, String> {
        if chosen.iter().any(|id| !self.scene.nodes.contains_key(*id)) {
            return Err("A selected layer is missing".into());
        }
        let mut scene = if chosen.is_empty() {
            self.scene.clone()
        } else {
            self.scene.subset(chosen)
        };
        if mono {
            for n in scene.nodes.values_mut() {
                n.set_finish(crate::finish::Finish::Flat);
                n.shimmer = false;
                n.blend = "normal".into();
                n.fill = if n.is_frame() { "#101014" } else { "#f5f5f4" }.into();
            }
        }
        if scene.order.is_empty() {
            return Err("Choose artwork to export".into());
        }
        scene.validate()?;
        Ok(scene)
    }
    #[cfg(test)]
    pub(super) fn prompt(&mut self) {
        self.ask = !self.ask;
        if self.ask && self.pending.is_none() {
            self.scope = self.selection();
            self.prompt_at = self.cursor;
            self.auto_apply = false;
        }
    }
    pub(super) fn display_zoom_pct(&self) -> i32 {
        if self.cam.gliding {
            self.cam.frozen_zoom_pct
        } else {
            (self.z * 100.0).round() as i32
        }
    }
    pub(super) fn effective_render_z(&self) -> f32 {
        let z = self.z.clamp(0.04, 20.0);
        if (self.cam.gliding || self.cam.lod_pending) && self.cam.lod_z > 0.0 {
            let ratio = z / self.cam.lod_z;
            if (CAMERA_MIN_RATIO..=1.85).contains(&ratio) {
                return self.cam.lod_z;
            }
        }
        z
    }
    pub(super) fn sync_camera_live_for(&self, render_z: f32) {
        let rz = render_z.max(0.001);
        let ratio = (self.z / rz).clamp(0.05, 20.0);
        self.cam.pan.set(self.pan);
        self.cam.scale.set(ratio);
        let step = (24.0 * rz).clamp(14.0, 60.0);
        self.cam
            .grid_offset
            .set([self.pan[0].rem_euclid(step), self.pan[1].rem_euclid(step)]);
    }
    pub(super) fn sync_camera_live(&mut self) -> bool {
        let z = self.z.clamp(0.04, 20.0);
        let mut lod_stepped = false;
        if self.cam.lod_z <= 0.0 || !self.cam.lod_z.is_finite() {
            self.cam.lod_z = z;
        } else if (self.cam.gliding || self.cam.lod_pending)
            && !(CAMERA_MIN_RATIO..=1.85).contains(&(z / self.cam.lod_z))
        {
            self.cam.lod_z = z;
            lod_stepped = true;
        }
        let rz = self.effective_render_z();
        self.sync_camera_live_for(rz);
        lod_stepped
    }
    pub(super) fn cancel_camera_glide(&mut self) {
        self.cam.gliding = false;
        self.cam.zoom_locked = false;
        self.cam.last_t = 0.0;
    }
    pub(super) fn can_live_only_camera(&self) -> bool {
        self.sel.is_none()
            && self.extra.is_empty()
            && self.nav.hover.is_none()
            && !self.page.prototype_mode
            && self.slate_context.is_none()
            && !self.ask
            && !self.eyedropper
            && self.nav.marquee.is_none()
            && self.peers.is_empty()
            && self.external_cursors.is_empty()
            && self.scene.order.len() <= 256
    }
    fn zoom(&mut self, f: f32, x: f32, y: f32) {
        let z = (self.z * f).clamp(0.04, 20.);
        self.pan = [
            x - (x - self.pan[0]) * z / self.z,
            y - (y - self.pan[1]) * z / self.z,
        ];
        self.z = z;
    }
    /// Handles scroll/wheel pan and cursor-anchored zoom with:
    /// - 1:1 direct pass-through for precision trackpads (`precise && !notch`) and Reduce Motion,
    /// - frame-rate-independent exponential-decay kinetic glide (`TAU = 48ms`) for discrete notched wheels,
    /// - compositor-thread `Live` GPU transforms + `tx.live_only()` whenever no screen-space selection chrome needs rebuilding.
    pub(super) fn on_canvas_wheel(&mut self, v: rune::WheelEvent, reduce_motion: bool, tx: &mut Tx) {
        self.apply_wheel_input(v.dx, v.dy, v.x, v.y, v.mods, v.precise, v.notch, reduce_motion, tx);
    }
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_wheel_input(
        &mut self,
        dx: f32,
        dy: f32,
        x: f32,
        y: f32,
        mods: rune::Mods,
        precise: bool,
        notch: bool,
        reduce_motion: bool,
        tx: &mut Tx,
    ) {
        let is_zoom = mods.cmd || mods.alt;
        let smooth = (!precise || notch) && !reduce_motion;
        let had_hover = self.nav.hover.take().is_some();
        if !self.cam.gliding && !self.cam.lod_pending
            || self.cam.lod_z <= 0.0
            || !self.cam.lod_z.is_finite()
        {
            self.cam.lod_z = self.z.clamp(0.04, 20.0);
        }
        let lod_stepped = if !smooth {
            self.cancel_camera_glide();
            if is_zoom {
                self.zoom((dy * 0.0024).exp(), x, y);
                self.cam.lod_pending = true;
                self.cam.settle_lod_at = 0.0;
                tx.wake_after(Duration::from_millis(140));
            } else if mods.shift {
                let horiz = if dx.abs() > 0.01 { dx } else { dy };
                self.pan[0] += horiz;
            } else {
                self.pan[0] += dx;
                self.pan[1] += dy;
            }
            self.sync_camera_live()
        } else {
            if !self.cam.gliding {
                self.cam.gliding = true;
                self.cam.target_pan = self.pan;
                self.cam.target_log_z = self.z.clamp(0.04, 20.0).ln();
                self.cam.frozen_zoom_pct = (self.z * 100.0).round() as i32;
                self.cam.last_t = 0.0;
                self.cam.zoom_locked = false;
            }
            if is_zoom {
                let next_log_z = (self.cam.target_log_z + dy * 0.0024)
                    .clamp(0.04_f32.ln(), 20.0_f32.ln());
                let cur_z = self.z.clamp(0.04, 20.0);
                let aw = [(x - self.pan[0]) / cur_z, (y - self.pan[1]) / cur_z];
                let tz = next_log_z.exp();
                self.cam.target_log_z = next_log_z;
                self.cam.zoom_anchor = [x, y];
                self.cam.anchor_world = aw;
                self.cam.target_pan = [x - aw[0] * tz, y - aw[1] * tz];
                self.cam.zoom_locked = true;
                self.cam.lod_pending = true;
                self.cam.settle_lod_at = 0.0;
            } else if mods.shift {
                let horiz = if dx.abs() > 0.01 { dx } else { dy };
                self.cam.target_pan[0] += horiz;
                self.cam.zoom_locked = false;
            } else {
                self.cam.target_pan[0] += dx;
                self.cam.target_pan[1] += dy;
                self.cam.zoom_locked = false;
            }
            // Apply an immediate 120 Hz micro-step on frame 0 so input feels instantaneous.
            let k0 = 1.0 - (-(1.0_f32 / 120.0) / 0.048_f32).exp();
            if self.cam.zoom_locked {
                let cur_lz = self.z.clamp(0.04, 20.0).ln();
                let next_lz = cur_lz + (self.cam.target_log_z - cur_lz) * k0;
                self.z = next_lz.exp();
                self.pan = [
                    self.cam.zoom_anchor[0] - self.cam.anchor_world[0] * self.z,
                    self.cam.zoom_anchor[1] - self.cam.anchor_world[1] * self.z,
                ];
            } else {
                self.pan[0] += (self.cam.target_pan[0] - self.pan[0]) * k0;
                self.pan[1] += (self.cam.target_pan[1] - self.pan[1]) * k0;
            }
            let stepped = self.sync_camera_live();
            tx.wake_after(Duration::from_millis(8));
            stepped
        };
        if !had_hover && !lod_stepped && self.can_live_only_camera() {
            tx.live_only();
        } else {
            tx.instant();
        }
    }
    pub(super) fn tick_camera(&mut self, t: f64, tx: &mut Tx, reduce_motion: bool) -> bool {
        if self.cam.gliding {
            let dt = if self.cam.last_t > 0.0 && t > self.cam.last_t {
                (t - self.cam.last_t).clamp(0.001, 0.05) as f32
            } else {
                1.0 / 120.0
            };
            self.cam.last_t = t;
            let k = if reduce_motion {
                1.0
            } else {
                1.0 - (-dt / 0.048_f32).exp()
            };
            if self.cam.zoom_locked {
                let cur_lz = self.z.clamp(0.04, 20.0).ln();
                let next_lz = cur_lz + (self.cam.target_log_z - cur_lz) * k;
                self.z = next_lz.exp();
                self.pan = [
                    self.cam.zoom_anchor[0] - self.cam.anchor_world[0] * self.z,
                    self.cam.zoom_anchor[1] - self.cam.anchor_world[1] * self.z,
                ];
            } else {
                self.pan[0] += (self.cam.target_pan[0] - self.pan[0]) * k;
                self.pan[1] += (self.cam.target_pan[1] - self.pan[1]) * k;
            }
            let pan_err = (self.cam.target_pan[0] - self.pan[0])
                .abs()
                .max((self.cam.target_pan[1] - self.pan[1]).abs());
            let z_err = (self.cam.target_log_z - self.z.clamp(0.04, 20.0).ln()).abs();
            let settled = pan_err < 0.25 && (!self.cam.zoom_locked || z_err < 0.0015);
            if settled {
                self.pan = self.cam.target_pan;
                if self.cam.zoom_locked {
                    self.z = self.cam.target_log_z.exp();
                }
                let zoom_pct_changed =
                    (self.z * 100.0).round() as i32 != self.cam.frozen_zoom_pct;
                self.cam.gliding = false;
                self.cam.zoom_locked = false;
                self.cam.last_t = 0.0;
                if self.cam.lod_pending {
                    self.cam.settle_lod_at = t + 0.06;
                    tx.wake_after(Duration::from_millis(65));
                }
                let lod_stepped = self.sync_camera_live();
                if lod_stepped || zoom_pct_changed || !self.can_live_only_camera() {
                    tx.instant();
                    return true;
                }
                return false;
            }
            tx.wake_after(Duration::from_millis(8));
            let lod_stepped = self.sync_camera_live();
            if lod_stepped || !self.can_live_only_camera() {
                tx.instant();
                return true;
            }
            return false;
        }
        if self.cam.lod_pending {
            if self.cam.settle_lod_at <= 0.0 {
                self.cam.settle_lod_at = t + 0.14;
                tx.wake_after(Duration::from_millis(145));
                return false;
            }
            if t >= self.cam.settle_lod_at {
                self.cam.lod_pending = false;
                self.cam.settle_lod_at = 0.0;
                let z = self.z.clamp(0.04, 20.0);
                let needs_rebake = self.cam.lod_z <= 0.0
                    || (z / self.cam.lod_z - 1.0).abs() > 0.015;
                self.cam.lod_z = z;
                self.sync_camera_live_for(z);
                if needs_rebake {
                    tx.instant();
                    return true;
                }
                return false;
            }
            let rem_ms = ((self.cam.settle_lod_at - t) * 1000.0).clamp(16.0, 150.0) as u64;
            tx.wake_after(Duration::from_millis(rem_ms));
        }
        false
    }
    pub(super) fn reset(&mut self) {
        self.cancel_camera_glide();
        self.cam.lod_pending = false;
        self.cam.settle_lod_at = 0.0;
        let r = self
            .scene
            .order
            .iter()
            .map(|&id| self.scene.nodes[id].bounds())
            .reduce(|a, b| a.union(b))
            .unwrap_or(kurbo::Rect::new(0., 0., 440., 440.));
        let [w, h] = self.viewport;
        let (w, h) = if w > 0. && h > 0. {
            (w, h)
        } else {
            (872., 726.)
        };
        self.z = ((w - 104.) / r.width().max(1.) as f32)
            .min((h - 138.) / r.height().max(1.) as f32)
            .clamp(0.001, 2.);
        self.pan = [
            w / 2. - r.center().x as f32 * self.z,
            (h - 38.) / 2. - r.center().y as f32 * self.z,
        ];
        self.cam.lod_z = self.z;
        self.sync_camera_live_for(self.z);
    }
    fn point(&self, x: f32, y: f32) -> [f64; 2] {
        [
            ((x - self.pan[0]) / self.z) as f64,
            ((y - self.pan[1]) / self.z) as f64,
        ]
    }
    pub(super) fn screen(&self, wx: f64, wy: f64) -> [f32; 2] {
        [
            wx as f32 * self.z + self.pan[0],
            wy as f32 * self.z + self.pan[1],
        ]
    }
    #[cfg(test)]
    fn toggle_item(&mut self, id: Id) {
        self.select_target(Some(controls::Target::Layer(id)), true);
    }
    pub(super) fn remember(&mut self, edit: Change) {
        self.undo_bytes.truncate(self.undo.len());
        self.undo.push(edit);
        self.undo_bytes.extend(self.undo[self.undo_bytes.len()..].iter().map(change_bytes));
        self.trim_undo(UNDO_BYTES);
        self.redo.clear();
    }
    /// Drops the oldest steps over either limit. The newest step always stays.
    fn trim_undo(&mut self, limit: usize) {
        let mut total: usize = self.undo_bytes.iter().sum();
        let mut drop = 0;
        while drop + 1 < self.undo.len() && (total > limit || self.undo.len() - drop > UNDO_STEPS) {
            total -= self.undo_bytes[drop];
            drop += 1;
        }
        self.undo.drain(..drop);
        self.undo_bytes.drain(..drop);
    }
    pub(super) fn record(&mut self, old: Scene) {
        let ids = self
            .selection()
            .into_iter()
            .filter(|id| old.nodes.contains_key(*id))
            .collect();
        self.remember(Change::Canvas(old, ids));
        self.publish = true;
        self.changed = true
    }
    fn edit(&mut self, f: impl Fn(&mut Node)) {
        let ids = self.selection();
        if ids.is_empty() || ids.iter().any(|&id| self.is_locked(id)) {
            return;
        }
        let mut next = self.scene.clone();
        for &id in &ids {
            f(&mut next.nodes[id])
        }
        if !next.components.is_empty() {
            crate::components::capture_part_overrides(&mut next, &ids, &crate::pack::editorial_warm());
        }
        let _ = self.commit_scene(next);
    }
    pub(super) fn is_remotely_locked(&self, id: Id) -> bool {
        self.peer.as_ref().is_some_and(|p| p.locked(id))
            || self
                .session
                .as_ref()
                .is_some_and(|live| live.locked_by_others().iter().any(|(k, _)| *k == id))
    }
    pub(super) fn is_locked(&self, id: Id) -> bool {
        self.scene.nodes.get(id).is_some_and(|n| n.locked) || self.is_remotely_locked(id)
    }
    #[cfg(test)]
    pub(super) fn duplicate(&mut self) {
        let _ = self.duplicate_checked();
    }
    pub(in crate::view) fn duplicate_checked(&mut self) -> Result<String, String> {
        let ids = self.selection();
        if ids.is_empty() {
            return Err("Select a frame or layer to duplicate".into());
        }
        if self.scene.scope(&ids).iter().any(|&id| self.is_locked(id)) {
            return Err("A selected layer is busy".into());
        }
        let mut next = self.scene.clone();
        let copies = next.duplicate(&ids);
        if !self.commit_scene(next)? {
            return Err("Nothing to duplicate".into());
        }
        self.reset_navigation();
        self.sel = copies.first().copied();
        self.extra = copies.iter().skip(1).copied().collect();
        Ok(format!(
            "Duplicated {} layer{}",
            copies.len(),
            plural(copies.len())
        ))
    }
    #[cfg(test)]
    pub(super) fn frame_selected(&mut self) {
        let _ = self.frame_selected_checked();
    }
    pub(in crate::view) fn frame_selected_checked(&mut self) -> Result<String, String> {
        self.wrap_in_frame(None)?;
        Ok("Wrapped selection in a frame".into())
    }
    fn wrap_in_frame(&mut self, flow: Option<crate::arrangement::Flow>) -> Result<(), String> {
        let ids = self.selection();
        if ids.is_empty() || ids.iter().any(|&id| self.is_locked(id)) {
            return Err("Select unlocked layers to frame".into());
        }
        let Some(b) = ids
            .iter()
            .map(|&id| self.scene.nodes[id].bounds())
            .reduce(|a, b| a.union(b))
        else {
            return Err("Select unlocked layers to frame".into());
        };
        let b = b.inflate(24., 24.);
        let mut frame = Node::new("Frame", b.x0, b.y0);
        frame.d = format!("M0 0 H{} V{} H0 Z", b.width(), b.height());
        frame.frame_title = Some(format!(
            "Frame {}",
            self.scene.nodes.values().filter(|n| n.is_frame()).count() + 1
        ));
        frame.flow = flow;
        let mut next = self.scene.clone();
        let key = next.add(frame);
        // A partial selection leaves its old group when moved to another frame.
        // Complete subgroups keep their identity.
        let kept: std::collections::HashSet<_> = ids
            .iter()
            .flat_map(|id| &self.scene.nodes[*id].groups)
            .filter(|g| {
                self.scene
                    .group_members(&g.id)
                    .iter()
                    .all(|member| ids.contains(member))
            })
            .map(|g| g.id.clone())
            .collect();
        for id in ids {
            next.nodes[id].groups.retain(|g| kept.contains(&g.id));
            next.nodes[id].parent = Some(key)
        }
        self.commit_scene(next)?;
        self.reset_navigation();
        self.sel = Some(key);
        self.extra.clear();
        Ok(())
    }
    pub(super) fn delete(&mut self) {
        let _ = self.delete_checked();
    }
    pub(in crate::view) fn delete_checked(&mut self) -> Result<String, String> {
        let ids = self.selection();
        if ids.is_empty() {
            return Err("Select a frame or layer to delete".into());
        }
        let scoped = self.scene.scope(&ids);
        if scoped.iter().any(|&id| self.is_locked(id)) {
            return Err("A selected layer is busy".into());
        }
        let summary = if ids.len() == 1 {
            format!("Deleted {} · Undo to revert", self.scene.nodes[ids[0]].label())
        } else {
            format!("Deleted {} layers · Undo to revert", ids.len())
        };
        let mut next = self.scene.clone();
        for id in scoped {
            next.nodes.remove(id);
        }
        next.order.retain(|id| next.nodes.contains_key(*id));
        if !self.commit_scene(next)? {
            return Err("Nothing deleted".into());
        }
        self.reset_navigation();
        self.sel = None;
        self.extra.clear();
        self.scope.clear();
        Ok(summary)
    }
    fn compute_snap(
        &self,
        moving_bounds: kurbo::Rect,
        moving: &std::collections::HashSet<Id>,
    ) -> (f64, f64, Vec<controls::SnapGuide>) {
        let tol = (5.0 / self.z.max(0.05) as f64).clamp(1.0, 24.0);
        let mut best_dx: Option<(f64, f64, f64, f64)> = None; // (abs_err, dx, coord, span_min..max)
        let mut best_dy: Option<(f64, f64, f64, f64)> = None;
        let mx = [moving_bounds.x0, moving_bounds.center().x, moving_bounds.x1];
        let my = [moving_bounds.y0, moving_bounds.center().y, moving_bounds.y1];
        let mut best_x_span = (moving_bounds.y0, moving_bounds.y1);
        let mut best_y_span = (moving_bounds.x0, moving_bounds.x1);
        for &id in &self.scene.order {
            if moving.contains(&id) {
                continue;
            }
            let r = self.scene.nodes[id].bounds();
            let tx = [r.x0, r.center().x, r.x1];
            let ty = [r.y0, r.center().y, r.y1];
            for &m in &mx {
                for &t in &tx {
                    let diff = t - m;
                    let err = diff.abs();
                    if err <= tol && best_dx.is_none_or(|b| err < b.0) {
                        best_dx = Some((err, diff, t, 0.0));
                        best_x_span = (moving_bounds.y0.min(r.y0), moving_bounds.y1.max(r.y1));
                    }
                }
            }
            for &m in &my {
                for &t in &ty {
                    let diff = t - m;
                    let err = diff.abs();
                    if err <= tol && best_dy.is_none_or(|b| err < b.0) {
                        best_dy = Some((err, diff, t, 0.0));
                        best_y_span = (moving_bounds.x0.min(r.x0), moving_bounds.x1.max(r.x1));
                    }
                }
            }
        }
        let mut guides = Vec::new();
        let dx = if let Some((_, dx, coord, _)) = best_dx {
            guides.push(controls::SnapGuide {
                vertical: true,
                coord,
                from: best_x_span.0 - 12.0,
                to: best_x_span.1 + 12.0,
            });
            dx
        } else {
            0.0
        };
        let dy = if let Some((_, dy, coord, _)) = best_dy {
            guides.push(controls::SnapGuide {
                vertical: false,
                coord,
                from: best_y_span.0 - 12.0,
                to: best_y_span.1 + 12.0,
            });
            dy
        } else {
            0.0
        };
        (dx, dy, guides)
    }

    fn radius_handle_drag(&mut self, id: Id, d: &Drag) {
        match d.phase {
            Phase::Down => {
                if self.editable(&[id]).is_err() {
                    return;
                }
                let Some(n) = self.scene.nodes.get(id) else {
                    return;
                };
                if !n.supports_corner_radius() {
                    return;
                }
                let local = n.local_bounds();
                let max_radius = (local.width().min(local.height()) * 0.5).max(0.0);
                let orig_radius = n.corner_radius.unwrap_or(0.0);
                self.nav.radius_drag = Some(controls::RadiusDrag {
                    id,
                    orig_scene: self.scene.clone(),
                    orig_radius,
                    current: orig_radius,
                    max_radius,
                });
            }
            Phase::Move | Phase::Up => {
                let Some(rd) = self.nav.radius_drag.as_ref() else {
                    return;
                };
                if rd.id != id {
                    return;
                }
                if d.cancelled() {
                    if let Some(rd) = self.nav.radius_drag.take() {
                        self.scene = rd.orig_scene;
                    }
                    return;
                }
                let node_scale = rd
                    .orig_scene
                    .nodes
                    .get(id)
                    .map(|n| n.scale.abs().max(0.01))
                    .unwrap_or(1.0);
                let delta = ((d.dx + d.dy) * 0.5 / self.z) as f64 / node_scale;
                let next_r = (rd.orig_radius + delta).clamp(0.0, rd.max_radius).round();
                // Patch only the single dragged node in-place (zero Scene::clone() per move!).
                if let (Some(orig_node), Some(cur_node)) =
                    (rd.orig_scene.nodes.get(id), self.scene.nodes.get_mut(id))
                {
                    *cur_node = orig_node.clone();
                    cur_node.set_corner_radius(next_r);
                }
                if let Some(rd_mut) = self.nav.radius_drag.as_mut() {
                    rd_mut.current = next_r;
                }
                if d.phase == Phase::Up {
                    let finished = self.nav.radius_drag.take().unwrap();
                    if (finished.current - finished.orig_radius).abs() > 0.01 {
                        let cand = std::mem::replace(&mut self.scene, finished.orig_scene);
                        if let Err(err) = self.commit_scene(cand) {
                            self.nav.error = Some(err);
                        }
                    }
                }
            }
        }
    }

    fn resize_handle_drag(&mut self, handle: controls::Handle, d: &Drag, pack: &crate::pack::StylePack) {
        use controls::Handle::*;
        match d.phase {
            Phase::Down => {
                let ids = self.selection();
                if self.editable(&ids).is_err() {
                    return;
                }
                let Some(orig_bounds) = controls::bounds(&self.scene, &ids) else {
                    return;
                };
                self.nav.resize = Some(controls::ResizeDrag {
                    ids,
                    orig_scene: self.scene.clone(),
                    orig_bounds,
                    current: orig_bounds,
                });
                self.nav.guides.clear();
            }
            Phase::Move | Phase::Up => {
                let Some(rd) = self.nav.resize.as_ref() else {
                    return;
                };
                if d.cancelled() {
                    self.scene = rd.orig_scene.clone();
                    self.nav.resize = None;
                    self.nav.guides.clear();
                    return;
                }
                let dx = (d.dx / self.z) as f64;
                let dy = (d.dy / self.z) as f64;
                if dx == 0. && dy == 0. {
                    self.scene = rd.orig_scene.clone();
                    if d.phase == Phase::Up {
                        self.nav.resize = None;
                        self.nav.guides.clear();
                    } else if let Some(resize) = self.nav.resize.as_mut() {
                        resize.current = resize.orig_bounds;
                    }
                    return;
                }
                let b = rd.orig_bounds;
                let scale_contents = self.nav.tool == controls::Tool::Scale;
                // Single text side handles set the paragraph measure. All other
                // handles scale proportionally unless Shift was held on press.
                let reflow = !scale_contents && matches!(handle, W | E)
                    && rd.ids.len() == 1 && rd.orig_scene.nodes[rd.ids[0]].text.is_some();
                let target = handle.target(b, dx, dy, d.press_mods().alt, reflow || d.press_mods().shift);
                let preview_res = if reflow {
                    let id = &rd.ids[0];
                    let mut scene = rd.orig_scene.clone();
                    let node = &mut scene.nodes[*id];
                    let text = node.text.as_mut().expect("selected text");
                    let mut opts = text.overrides_or_default();
                    opts.box_mode = crate::lettering::TextBoxMode::AutoHeight;
                    opts.max_width = Some((target.width()/node.scale.max(0.001)).clamp(8.,100000.) as f32);
                    text.set_overrides(opts);
                    match text.outline(pack) {
                        Ok(path) => {
                            node.d = path;
                            node.x += target.x0 - b.x0;
                            Ok(scene)
                        }
                        Err(err) => Err(err),
                    }
                } else {
                    Editor::resized_from(
                    &rd.orig_scene,
                    &rd.ids,
                    rd.orig_bounds,
                    target,
                    scale_contents,
                    )
                };
                if let Ok(mut preview) = preview_res
                    && self.prepare_geometry(&mut preview).is_ok()
                {
                    self.scene = preview;
                    if let Some(rd_mut) = self.nav.resize.as_mut() {
                        rd_mut.current = target;
                    }
                }
                if d.phase == Phase::Up {
                    let finished = self.nav.resize.take();
                    self.nav.guides.clear();
                    if (d.dx != 0. || d.dy != 0.)
                        && let Some(rd_done) = finished
                    {
                        let candidate = std::mem::replace(&mut self.scene, rd_done.orig_scene);
                        if let Err(err) = self.commit_scene(candidate) {
                            self.nav.error = Some(err);
                        }
                    }
                }
            }
        }
    }

    fn begin_frame_drag(&mut self, id: Id) {
        self.select_target(Some(controls::Target::Layer(id)), false);
        let targets = self.scene.scope(&[id]);
        if targets.iter().any(|k| self.is_locked(*k)) {
            self.nav.error = Some("A selected layer is busy".into());
            return;
        }
        let orig = self.scene.clone();
        self.nav.dup_base = None;
        self.nav.key_click_candidate = None;
        self.nav.guides.clear();
        if let Some(live) = &mut self.session {
            for lid in targets {
                if !live.acquire(lid) {
                    for prev in self.held.drain(..) {
                        live.release(prev);
                    }
                    self.scene = orig;
                    return;
                }
                self.held.push(lid);
            }
        }
        self.start = self.pan;
        self.drag = Some(orig);
        self.agent = None;
    }

    fn drag(&mut self, d: &mut Drag) {
        let [x, y] = self.point(d.x, d.y);
        self.cursor = [x, y];
        if self.nav.help || self.placement_drag(d) {
            return;
        }
        match d.phase {
            Phase::Down => {
                self.anchor = None;
                self.handle = 0;
                self.nav.guides.clear();
                self.nav.dup_base = None;
                self.nav.key_click_candidate = None;
                if self.points
                    && let Some(id) = self.sel
                {
                    let path = self.scene.nodes[id].path();
                    self.anchor = anchors(&path)
                        .find(|(_, p)| p.distance((x, y).into()) < 8. / self.z as f64)
                        .map(|a| a.0);
                    if let Some(aidx) = self.anchor {
                        self.sel_anchor = Some(aidx);
                        if d.clicks >= 2 && !self.is_locked(id) {
                            let _ = self.toggle_smooth_selected_anchor();
                            self.anchor = None;
                            return;
                        }
                    }
                    if self.anchor.is_none()
                        && let Some((i, control)) =
                            pen::handle_at(&path, (x, y).into(), 7. / self.z as f64)
                    {
                        self.anchor = Some(i);
                        self.handle = control;
                    }
                    // Clicking directly on a path edge in point-edit mode inserts a new Bezier vertex.
                    if self.anchor.is_none() && !self.is_locked(id) {
                        let n = &self.scene.nodes[id];
                        let local_pt = kurbo::Point::new(
                            (x - n.x) / n.scale.max(1e-4),
                            (y - n.y) / n.scale.max(1e-4),
                        );
                        if let Ok(mut local_path) = kurbo::BezPath::from_svg(&n.d)
                            && let Some(new_idx) = crate::vector::insert_point_on_path(
                                &mut local_path,
                                local_pt,
                                6.5 / (self.z as f64 * n.scale.max(1e-4)),
                            )
                        {
                            let mut next = self.scene.clone();
                            next.nodes[id].d = local_path.to_svg();
                            next.nodes[id].corner_radius = None;
                            if self.commit_scene(next).is_ok() {
                                self.sel_anchor = Some(new_idx);
                                self.anchor = Some(new_idx);
                            }
                        }
                    }
                }
                if self.anchor.is_none()
                    && d.clicks == 1
                    && !self.points
                    && matches!(
                        self.nav.tool,
                        controls::Tool::Move | controls::Tool::Direct | controls::Tool::Scale
                    )
                {
                    let hit_id = self.hit_at(x, y);
                    let hit_frame_bg = hit_id.filter(|&id| self.scene.nodes[id].is_frame());
                    let unselected_frame =
                        hit_frame_bg.is_some_and(|id| !self.selection().contains(&id));
                    let shift_marquee =
                        d.press_mods().shift && (hit_id.is_none() || hit_frame_bg.is_some());
                    if unselected_frame || shift_marquee {
                        let pt = kurbo::Point::new(x, y);
                        self.nav.marquee = Some((pt, pt, d.press_mods().shift));
                        self.nav.marquee_frame = hit_frame_bg;
                        return;
                    }
                }
                if self.anchor.is_none() && !self.pick(x, y, d.clicks, d.press_mods()) {
                    return;
                }
                // Dragging empty canvas in Move tool starts a marquee box-selection.
                if self.anchor.is_none() && self.sel.is_none() {
                    let pt = kurbo::Point::new(x, y);
                    self.nav.marquee = Some((pt, pt, d.press_mods().shift));
                    self.nav.marquee_frame = None;
                    return;
                }
                let targets = self.scene.scope(&self.selection());
                if targets.iter().any(|id| self.is_locked(*id)) {
                    self.nav.error = Some("A selected layer is busy".into());
                    return;
                }
                let orig = self.scene.clone();
                self.nav.dup_base = None;
                if self.anchor.is_none() && d.press_mods().alt && !self.selection().is_empty() {
                    // Alt-drag duplicates the selection in place before moving the copy.
                    let ids = self.selection();
                    let copies = self.scene.duplicate(&ids);
                    if !copies.is_empty() {
                        // Reset duplicate offset so the copy starts cleanly under the pointer,
                        // and snapshot exact base coordinates so snapping never accumulates drift.
                        let scoped = self.scene.scope(&copies);
                        let mut base = Vec::with_capacity(scoped.len());
                        for &cid in &scoped {
                            self.scene.nodes[cid].x -= 16.0;
                            self.scene.nodes[cid].y -= 16.0;
                            base.push((cid, self.scene.nodes[cid].x, self.scene.nodes[cid].y));
                        }
                        self.sel = copies.first().copied();
                        self.extra = copies.into_iter().skip(1).collect();
                        self.nav.dup_base = Some(base);
                    }
                }
                let lease_ids = self.scene.scope(&self.selection());
                if let Some(live) = &mut self.session {
                    for id in lease_ids {
                        if !live.acquire(id) {
                            for prev in self.held.drain(..) {
                                live.release(prev)
                            }
                            self.scene = orig;
                            self.nav.dup_base = None;
                            return;
                        }
                        self.held.push(id)
                    }
                }
                self.start = self.pan;
                self.drag = Some(orig);
                self.agent = None;
            }
            Phase::Move | Phase::Up => {
                if let Some((origin, _, extend)) = self.nav.marquee {
                    let cur = kurbo::Point::new(x, y);
                    self.nav.marquee = Some((origin, cur, extend));
                    if d.phase == Phase::Up {
                        self.nav.marquee = None;
                        let clicked_frame = self.nav.marquee_frame.take();
                        if !d.cancelled() && (d.dx.abs() > 3. || d.dy.abs() > 3.) {
                            let rect = kurbo::Rect::from_points(origin, cur);
                            let mut hits: Vec<Id> = self
                                .scene
                                .order
                                .iter()
                                .copied()
                                .filter(|&id| {
                                    let node = &self.scene.nodes[id];
                                    if node.hidden {
                                        return false;
                                    }
                                    let b = node.bounds();
                                    let intersects = b.x0 <= rect.x1
                                        && b.x1 >= rect.x0
                                        && b.y0 <= rect.y1
                                        && b.y1 >= rect.y0;
                                    // Avoid selecting a backdrop frame unless the whole frame is inside.
                                    if node.is_frame() {
                                        rect.x0 <= b.x0
                                            && rect.y0 <= b.y0
                                            && rect.x1 >= b.x1
                                            && rect.y1 >= b.y1
                                    } else {
                                        intersects
                                    }
                                })
                                .collect();
                            if extend {
                                let mut combined = self.selection();
                                for id in hits {
                                    if !combined.contains(&id) {
                                        combined.push(id);
                                    }
                                }
                                hits = combined;
                            }
                            self.select_ids(hits);
                        } else if !d.cancelled() {
                            if let Some(frame_id) = clicked_frame {
                                self.select_target(Some(controls::Target::Layer(frame_id)), extend);
                            } else if !extend {
                                self.select_target(None, false);
                            }
                        }
                    }
                    return;
                }
                if let Some(old) = &self.drag {
                    if let Some(id) = self.sel {
                        if let Some(i) = self.anchor {
                            let n = &mut self.scene.nodes[id];
                            let mut path = kurbo::BezPath::from_svg(&old.nodes[id].d).unwrap();
                            let delta = kurbo::Vec2::new(
                                (d.dx / self.z) as f64 / n.scale,
                                (d.dy / self.z) as f64 / n.scale,
                            );
                            if self.handle != 0 {
                                crate::vector::move_handle_with_symmetry(
                                    &mut path,
                                    i,
                                    self.handle,
                                    delta,
                                    d.press_mods().alt,
                                );
                            } else {
                                pen::move_point(&mut path, i, 0, delta);
                            }
                            n.d = path.to_svg();
                        } else {
                            let mut dx = (d.dx / self.z) as f64;
                            let mut dy = (d.dy / self.z) as f64;
                            if d.press_mods().shift {
                                if dx.abs() >= dy.abs() {
                                    dy = 0.0;
                                } else {
                                    dx = 0.0;
                                }
                            }
                            let moved: Vec<Id> = if let Some(base) = &self.nav.dup_base {
                                for &(key, bx, by) in base {
                                    if let Some(layer) = self.scene.nodes.get_mut(key) {
                                        layer.x = bx + dx;
                                        layer.y = by + dy;
                                    }
                                }
                                base.iter().map(|&(id, _, _)| id).collect()
                            } else {
                                let ids = old.scope(&self.selection());
                                for &key in &ids {
                                    let layer = &mut self.scene.nodes[key];
                                    layer.x = old.nodes[key].x + dx;
                                    layer.y = old.nodes[key].y + dy;
                                }
                                ids
                            };
                            let moving_set: std::collections::HashSet<Id> =
                                moved.iter().copied().collect();
                            if !d.press_mods().cmd
                                && let Some(mb) = controls::bounds(&self.scene, &self.selection())
                            {
                                let (sx, sy, guides) = self.compute_snap(mb, &moving_set);
                                if sx != 0.0 || sy != 0.0 {
                                    for &key in &moved {
                                        self.scene.nodes[key].x += sx;
                                        self.scene.nodes[key].y += sy;
                                    }
                                }
                                self.nav.guides = guides;
                            } else {
                                self.nav.guides.clear();
                            }
                            horizon::clamp_drag(self, &moved);
                        }
                    } else {
                        self.pan = [self.start[0] + d.dx, self.start[1] + d.dy];
                    }
                }
                if d.phase == Phase::Up {
                    self.nav.horizon.clearance_hit = None;
                    self.nav.guides.clear();
                    let was_dup = self.nav.dup_base.take().is_some();
                    let candidate_key = self.nav.key_click_candidate.take();
                    if let Some(old) = self.drag.take() {
                        if d.cancelled() {
                            self.scene = old;
                            self.pan = self.start
                        } else if let Some(hit_id) = candidate_key
                            && !was_dup
                            && d.dx.abs() <= 3.
                            && d.dy.abs() <= 3.
                        {
                            self.scene = old;
                            self.toggle_key_object(hit_id);
                        } else if self.sel.is_some() && (was_dup || d.dx != 0. || d.dy != 0.) {
                            let candidate = std::mem::replace(&mut self.scene, old);
                            if let Err(err) = self.commit_scene(candidate) {
                                self.nav.error = Some(err);
                            }
                        }
                    }
                }
            }
        }
    }
}
pub fn open(s: &mut State, path: PathBuf) -> Result<(), String> {
    let mut e = Editor {
        file: path.clone(),
        ..Default::default()
    };
    if let Some(root) = crate::pages::project_root_for(&path)
        .or_else(|| path.parent().map(std::path::Path::to_path_buf))
    {
        crate::lettering::register_project_fonts(&root);
    }
    e.baseline = project::Baseline::read(&path)?;
    if let Some(data) = &e.baseline.artwork {
        e.scene = serde_json::from_slice(data).map_err(|e| format!("Cannot read canvas: {e}"))?;
        e.scene.validate()?;
        e.baseline.cache_scene(&e.scene);
    } else {
        let initial_frame = e.scene.add(Node::new("Frame", 0., 0.));
        let mut n = Node::new("Square", 68., 79.);
        n.name = "Arch".into();
        n.parent = Some(initial_frame);
        n.d = "M0 264 L119 21 Q129 0 152 0 Q175 0 185 21 L304 264 H230 L152 95 L74 264 Z".into();
        n.fill = "ink".into();
        e.scene.add(n);
        let mut n = Node::new("Circle", 184., 232.);
        n.name = "Nucleus".into();
        n.parent = Some(initial_frame);
        n.scale = 0.60;
        e.sel = Some(e.scene.add(n));
        e.changed = true;
    }
    e.scene.root = crate::pages::project_root_for(&path).or_else(|| path.parent().map(std::path::Path::to_path_buf));
    e.reset();
    e.collapse_nested_layers_default();
    let pages = project::load_pages(&mut e);
    workspace::load(&mut e);
    navigation::Notebook::load(&mut e);
    comments::load(&mut e);
    s.editor = e;
    s.status.clear();
    super::agent::recover(s);
    if pages.is_err() {
        report(s, pages.map(|_| String::new()));
    }
    Ok(())
}
pub(super) fn report(s: &mut State, result: Result<String, String>) {
    match result {
        Ok(msg) => {
            s.tone = Tone::Good;
            s.status = msg
        }
        Err(msg) => {
            crate::recent::log_telemetry(s.shell.prefs.telemetry_enabled, "ui_error", "editor");
            s.tone = Tone::Bad;
            s.status = msg
        }
    }
}
/// Save, as someone presses it. When an agent or another window saved this page first, it shows their
/// version with the unsaved edits one undo away.
pub fn save(s: &mut State) {
    match project::take_newer(s) {
        Some(result) => report(s, result),
        None => save_or_stop(s),
    }
}
/// Saves what is on screen, or leaves it unsaved. For closing, restarting and sharing, which carry on
/// only when the edits are in the project.
pub(super) fn save_or_stop(s: &mut State) {
    if !s.editor.file.is_absolute() {
        let dialog = rfd::FileDialog::new().set_title("Choose a folder to save this project");
        crate::headless::ask(s, dialog, |d| d.select_folder(), |s, dir| {
            s.editor.file = dir.join("atomic.json");
            s.doc.path = dir.join("style.json");
            s.editor.scene.root = Some(dir);
            save_in_place(s);
        });
        return;
    }
    save_in_place(s);
}
fn save_in_place(s: &mut State) {
    let result = project::save(s);
    report(s, result);
    navigation::remember_project(s)
}
pub(super) fn choose(s:&mut State,new:bool) {
    let dialog = rfd::FileDialog::new().set_title(if new {"Choose an empty folder for the new project"} else {"Open an Atomic project folder"});
    crate::headless::ask(s, dialog, |d| d.select_folder(), move |s, dir| {
        if let Err(err)=navigation::open_path(s,dir.join("atomic.json"),new) {report(s,Err(err));}
    });
}
pub(crate) fn apply_wgsl(s: &mut State, path: &std::path::Path) -> Result<String, String> {
    let e = &mut s.editor;
    let ids = e.selection();
    if ids.is_empty()
        || ids
            .iter()
            .any(|&id| e.scene.nodes[id].is_frame() || e.is_locked(id))
    {
        return Err("Choose unlocked artwork or a group".into());
    }
    let material = crate::material::Material::open(path)?;
    if ids
        .iter()
        .all(|id| e.scene.nodes[*id].material.as_ref() == Some(&material))
    {
        return Ok("Already using this material".into());
    }
    e.edit(|node| {
        node.set_finish(crate::finish::Finish::Flat);
        node.material = Some(material.clone());
    });
    e.mono = false;
    Ok(format!(
        "Applied WGSL to {} layer{}",
        ids.len(),
        plural(ids.len())
    ))
}
pub(super) fn import_wgsl(s: &mut State) {
    let dialog = rfd::FileDialog::new()
        .add_filter("Atomic shader", &["wgsl"]);
    crate::headless::ask(s, dialog, |d| d.select_file(), move |s, path| {
        let result = apply_wgsl(s, &path);
        report(s, result)
    });
}
pub(super) fn refresh_wgsl_presets(s: &mut State) {
    if let Some(root) = s.editor.scene.root.as_deref() {
        s.editor.wgsl_presets = crate::material::list_presets(root);
    }
}
pub(super) fn apply_wgsl_inline(s: &mut State) {
    let source = s.editor.wgsl_code.text.clone();
    let mat = match crate::material::Material::new(&source) {
        Ok(m) => {
            s.editor.wgsl_error = None;
            m
        }
        Err(err) => {
            s.editor.wgsl_error = Some(err.clone());
            s.tone = Tone::Bad;
            s.status = format!("Shader error: {err}");
            return;
        }
    };
    let ids = s.editor.selection();
    if ids.is_empty() {
        s.tone = Tone::Bad;
        s.status = "Select a layer to apply the custom shader".into();
        return;
    }
    let old = s.editor.scene.clone();
    for id in &ids {
        if let Some(n) = s.editor.scene.nodes.get_mut(*id) {
            n.material = Some(mat.clone());
            n.finish = crate::finish::Finish::Flat;
            n.shader_off = None;
        }
    }
    s.editor.record(old);
    s.tone = Tone::Good;
    s.status = format!(
        "Applied custom WGSL shader ({}) to {} layer{}",
        &mat.digest()[..8],
        ids.len(),
        plural(ids.len())
    );
}
pub(super) fn save_wgsl_preset(s: &mut State) {
    let Some(root) = s.editor.scene.root.clone() else {
        s.tone = Tone::Bad;
        s.status = "Save the project first to store shader presets".into();
        return;
    };
    let name = s.editor.wgsl_name.text.clone();
    let source = s.editor.wgsl_code.text.clone();
    match crate::material::save_preset(&root, &name, &source) {
        Ok((slug, _)) => {
            s.editor.wgsl_error = None;
            s.editor.wgsl_presets = crate::material::list_presets(&root);
            s.tone = Tone::Good;
            s.status = format!("Saved shader preset shaders/{slug}.wgsl");
        }
        Err(err) => {
            s.editor.wgsl_error = Some(err.clone());
            s.tone = Tone::Bad;
            s.status = err;
        }
    }
}
pub(super) fn import(s: &mut State) {
    let dialog = rfd::FileDialog::new()
        .add_filter("SVG", &["svg"]);
    crate::headless::ask(s, dialog, |d| d.select_file(), move |s, p| {
        let old = s.editor.scene.clone();
        let result = crate::encoding::read_limited(&p, 8 * 1024 * 1024)
            .map_err(|e| e.to_string())
            .and_then(|raw| String::from_utf8(raw).map_err(|e| e.to_string()))
            .and_then(|src| s.editor.scene.import(&src))
            .map(|id| {
                s.editor.record(old);
                let target = s.editor.scene.nodes[id]
                    .groups
                    .first()
                    .map(|g| controls::Target::Group(g.id.clone()))
                    .unwrap_or(controls::Target::Layer(id));
                s.editor.select_target(Some(target), false);
                s.editor.reset();
                "Imported SVG".into()
            });
        report(s, result)
    });
}
pub fn export(s: &mut State) {
    workspace::switch(s, workspace::Tab::Exports)
}
pub(super) fn output_file(s: &mut State, ext: &'static str) {
    let e = &mut s.editor;
    if e.job.is_some() {
        return;
    }
    let clip = if matches!(ext, "mov" | "gif" | "mp4" | "webm") {
        e.sequence.as_ref().map(|seq| seq.clip.clone())
    } else {
        None
    };
    let scene = match sequence::still(e) {
        Ok(data) => data,
        Err(_) if ext == "json" => Scene::default(),
        Err(err) => {
            report(s, Err(err));
            return;
        }
    };
    let file_ext = if matches!(ext, "deck_html" | "journey_html") {
        "html"
    } else {
        ext
    };
    let name = if ext == "json" {
        "tokens"
    } else if ext == "deck_html" {
        "Deck"
    } else if ext == "journey_html" {
        "Journey"
    } else if e.selected_only
        && let Some(id) = e.sel
    {
        e.scene.nodes[id].label()
    } else {
        "Mark"
    };
    let name: String = name
        .chars()
        .filter(|c| c.is_alphanumeric() || " _-".contains(*c))
        .take(64)
        .collect();
    let dialog = rfd::FileDialog::new()
        .set_title("Export artwork")
        .set_directory(e.file.parent().unwrap())
        .set_file_name(format!("{name}.{file_ext}"))
        .add_filter(file_ext, &[file_ext]);
    let pack = s.doc.pack.clone();
    let clear = e.clear;
    let scale = if e.double { 2. } else { 1. };
    let root_dir = e.file.parent().map(PathBuf::from);
    crate::headless::ask(s, dialog, |d| d.select_output(), move |s, mut path| {
    if !path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case(file_ext))
    {
        path.set_extension(file_ext);
        if path.exists() {
            report(s, Err("Choose a new file name".into()));
            return;
        }
    }
    if path.components().any(|v| {
        [".atomic-session", ".atomic-generated", ".atomic-history"]
            .iter()
            .any(|f| v.as_os_str().eq_ignore_ascii_case(f))
    }) || (ext == "json"
        && path.file_name().is_some_and(|n| {
            ["style.json", "atomic.json", ".atomic-exports.json"]
                .iter()
                .any(|f| n.eq_ignore_ascii_case(f))
        }))
    {
        report(s, Err("Choose a file outside Atomic’s project data".into()));
        return;
    }
    workspace::start_export(s, ext, move || {
        if ext == "deck_html" {
            let receipt = crate::deck_export::write_deck_bundle(&scene, &pack, &path, true)?;
            let msg = format!(
                "Exported {} ({} pages + synced PDF)",
                path.display(),
                receipt.page_count
            );
            return Ok((path, msg));
        }
        if ext == "journey_html" {
            let root = root_dir.ok_or("Save this project first")?;
            let (written, bytes) = crate::journey::write_journey_html(&root, &scene, &pack, &path)?;
            let msg = format!("Exported {} ({bytes} B)", written.display());
            return Ok((written, msg));
        }
        if let Some(clip) = clip {
            crate::output::transition(&clip, &pack, &path, ext, scale, clear)?;
        } else {
            crate::output::file(&scene, &pack, &path, ext, scale, clear)?;
        }
        let msg = format!("Exported {}", path.display());
        Ok((path, msg))
    });
    });
}
/// Whether FFmpeg is there for a movie export: asked in the background each time the movie
/// choices open, keeping the last answer until the new one arrives.
#[derive(Default)]
pub(super) struct FfmpegCheck {
    pub(super) missing: bool,
    open: bool,
    job: Option<std::sync::mpsc::Receiver<bool>>,
}
#[cfg(test)]
impl FfmpegCheck {
    pub(super) fn known(missing: bool) -> Self {
        Self { missing, open: true, job: None }
    }
}
fn poll_ffmpeg(
    s: &mut State,
    t: f64,
    owner: scheduler::Owner,
    vis: scheduler::Visibility,
    sched: &mut scheduler::FrameScheduler,
) {
    use std::sync::mpsc::TryRecvError;
    let open = s.editor.tab == workspace::Tab::Exports
        && !s.shell.settings
        && !s.shell.home.open
        && movie_choices(&s.editor);
    let check = &mut s.editor.page.ffmpeg;
    if open && !check.open {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::output::ffmpeg_missing());
        });
        check.job = Some(rx);
    }
    check.open = open;
    match check.job.as_ref().map(|job| job.try_recv()) {
        Some(Ok(missing)) => {
            check.job = None;
            if check.missing != missing {
                check.missing = missing;
                sched.mark_dirty(
                    owner,
                    scheduler::Region::Chrome,
                    scheduler::WakeReason::BackgroundJob,
                    vis,
                );
            }
        }
        Some(Err(TryRecvError::Empty)) => {
            sched.schedule(
                scheduler::ScheduledTask {
                    owner,
                    region: scheduler::Region::Chrome,
                    reason: scheduler::WakeReason::BackgroundJob,
                    next_wake_at: t + 0.05,
                    deadline: None,
                },
                vis,
            );
        }
        Some(Err(TryRecvError::Disconnected)) => check.job = None,
        None => {}
    }
}
fn is_movie(ext: &str) -> bool {
    matches!(ext, "mov" | "mp4" | "gif" | "webm")
}
fn movie_choices(e: &Editor) -> bool {
    e.sequence.is_some() || is_movie(export_format(e).0)
}
fn movie_formats(chosen: &str) -> El {
    row().key("movie-formats").role("radiogroup").label("Movie format").focus_group().w_full().gap(4.)
        .children([("mp4","MP4"),("mov","MOV"),("gif","GIF"),("webm","WebM")].map(|(ext,name)| {
            let on=ext==chosen;
            el().key(format!("movie-{ext}")).role("radio").label(name).checked(on).focusable(true)
                .focus_ring(1.5,1.5,c(chrome::FOCUS_RING)).grow(1.).flex_basis(0.).h(34.).radius(8.).center()
                .fill(c(if on {chrome::ACCENT_FILL}else{RAISED})).hover(c(if on {chrome::ACCENT_HOVER}else{HOVER}))
                .child(label(name,12.5,if on {600.}else{550.},if on {chrome::ACCENT_INK}else{INK}).a11y_hidden())
                .on_press(move|s:&mut State|s.editor.page.format=ext.into())
        }))
}
/// What this movie's background will be. `framed` is false for loose layers, which have none.
fn movie_background(ext: &str, clear: bool, framed: bool) -> El {
    let see_through=clear||!framed;
    let note=|v:&str|label(v,12.,450.,DIM).wrap();
    match ext {
        "mp4"=>note("MP4 always has a solid background."),
        "gif" if see_through=>note("This GIF has a see-through background. Soft edges turn hard."),
        "gif"=>note("This GIF has a solid background."),
        _ if !framed=>note("There is no frame here, so the background is already see-through."),
        _=>{
            let mut track=row().w(40.).h(23.).px(3.).radius(12.).center_y()
                .fill(c(if clear {0x3875bd}else{0x39404a}));
            if clear {track=track.child(spacer());}
            row().key("see-through").role("switch").label("See-through background").checked(clear)
                .focusable(true).focus_ring(1.5,1.5,c(chrome::FOCUS_RING))
                .w_full().h(34.).gap(6.).center_y().radius(6.).hover(c(HOVER))
                .on_press(|s:&mut State|s.editor.clear=!s.editor.clear)
                .child(label("See-through background",12.5,550.,INK).grow(1.).min_w(0.).truncate().a11y_hidden())
                .child(track.child(el().size(17.,17.).radius(9.).fill(c(0xf4f6f9))))
        }
    }
}
fn ffmpeg_note() -> El {
    let line=|v:&str|label(v,12.,450.,DIM).wrap();
    col().key("ffmpeg-missing").role("status").label(format!("Video export needs FFmpeg. To install it, run {}",crate::output::ffmpeg_install()))
        .w_full().px(10.).py(10.).gap(7.).radius(8.).fill(c(RAISED)).border(1.,c(chrome::WARN).alpha(0.55))
        .child(label("Video export needs FFmpeg",12.5,620.,INK).wrap())
        .child(line("Atomic can’t find this free tool on your computer. To install it, run this in a terminal:"))
        .child(mono(crate::output::ffmpeg_install(),10.5,INK).wrap())
        .child(line("Then restart Atomic."))
}
pub(super) fn export_format(e:&Editor)->(&'static str,&'static str){
    navigation::FORMATS.into_iter().find(|v|v.0==e.page.format).unwrap_or(navigation::FORMATS[0])
}
pub(super) fn export_panel(e: &Editor) -> El {
    let (ext,name)=export_format(e);
    let eligible=ext=="json"||(!e.scene.order.is_empty()&&(!e.selected_only||e.sel.is_some()));
    let movie=is_movie(ext);
    let choices=movie_choices(e);
    let no_ffmpeg=movie&&e.page.ffmpeg.missing;
    let vector=matches!(ext,"svg"|"pdf"|"html"|"deck_html"|"journey_html"|"tsx");
    let mut panel = col().w(235.).px(16.).pt(23.).gap(11.).h_full().scroll(ScrollSpec::default()).fill(c(PANEL)).pb(26.)
        .child(heading("Format"))
        .children(choices.then(||movie_formats(ext)))
        .child(chrome::menu("format",if movie {"Other formats"}else{name},chrome::EXPORT,navigation::Menu::Formats));
    if movie {
        let framed=e.sequence.is_some()||e.clear||e.export_scene().is_ok_and(|v|v.nodes.values().any(|n|n.is_frame()&&n.parent.is_none()&&!n.hidden));
        panel=panel.child(movie_background(ext,e.clear,framed));
    }
    if ext!="json" {
        let scope=if e.sequence.is_some(){"End preview"}else if e.selected_only && e.extra.is_empty() && e.sel.is_some_and(|id|e.scene.nodes.get(id).is_some_and(Node::is_frame)){"Selected frame"}else if e.selected_only{"Selected layers"}else{"Whole canvas"};
        panel=panel.child(action("export-scope",scope,|s| {
            if s.editor.sequence.take().is_none() {s.editor.selected_only=!s.editor.selected_only;}
        }));
        if movie {panel=panel.child(label(if e.sequence.is_some(){"Transition · 30 fps"}else if e.scene.nodes.values().any(|n|n.shimmer){"Reflections · 30 fps"}else{"Entrance · 30 fps"},13.,480.,DIM));}
        let mut options=vec![];
        if !vector {options.push(if e.double {"2×"}else{"1×"});}
        if e.clear {options.push("No frame fill");}
        if e.mono {options.push("Mono");}
        let detail=if options.is_empty() {"Options".into()}else{options.join("  ·  ")};
        panel=panel.child(row().key("options").h(34.).gap(8.).center_y().px(7.).radius(6.).hover(c(HOVER))
            .focusable(true).role("button").label("Export options").on_press(|s:&mut State|s.editor.page.delivery_options=!s.editor.page.delivery_options)
            .child(label(detail,13.,500.,DIM).grow(1.).min_w(0.).truncate()).child(chrome::glyph(chrome::SLIDERS,DIM)));
        if e.page.delivery_options {
            panel=panel.child(action("export-mono", if e.mono {"Silhouette"}else{"Color & shaders"},|s|{s.editor.mono=!s.editor.mono;sequence::refresh(s)}));
            if !vector {panel=panel.child(action("scale",if e.double {"Raster · 2×"}else{"Raster · 1×"},|s|s.editor.double=!s.editor.double));}
            panel=panel.child(action("clear",if e.clear {"Frame fill · Off"}else{"Frame fill · On"},|s|s.editor.clear=!s.editor.clear));
        }
    }
    let name=if ext=="mov" {"MOV"}else{name};
    panel.children(no_ffmpeg.then(ffmpeg_note)).child(button("export-file",&if e.job.is_some(){"Exporting…".to_string()}else{format!("Export {name}")},Kind::Primary,
        e.job.is_none()&&eligible&&!no_ffmpeg,move|s|output_file(s,ext)))
}
fn command(s: &mut State) {
    let e = &mut s.editor;
    if e.scope != e.selection() || e.scope.iter().any(|&id| !e.scene.nodes.contains_key(id)) {
        report(
            s,
            Err("Selection changed. Reopen commands to confirm targets.".into()),
        );
        return;
    }
    if e.pending.is_some() {
        return;
    }
    let q = e.prompt.text.to_lowercase();
    let words = q.split_whitespace().collect::<Vec<_>>();
    let shape = ["Circle", "Frame", "Triangle", "Square", "Diamond"]
        .into_iter()
        .find(|kind| words.contains(&kind.to_lowercase().as_str()));
    let fill = ["ink", "accent", "muted", "danger", "surface", "bg"]
        .into_iter()
        .find(|k| words.contains(k));
    let blend = ["normal", "multiply", "screen", "lighten"]
        .into_iter()
        .find(|k| words.contains(k));
    use crate::finish::Finish;
    let finish = (1..=3).rev().find_map(|n| {
        words
            .windows(n)
            .find_map(|part| Finish::parse(&part.join(" ")))
    });
    let shimmer = if words.contains(&"animate") {
        Some(true)
    } else if words.contains(&"pause") {
        Some(false)
    } else {
        None
    };
    let copy = words.contains(&"copy") || words.contains(&"duplicate");
    let shape = if !e.scope.is_empty()
        && !words
            .iter()
            .any(|w| matches!(*w, "new" | "add" | "create" | "draw" | "start"))
    {
        None
    } else {
        shape
    };
    let fill = fill.or_else(|| words.iter().copied().find(|v| parse_hex(v).is_some()));
    if (shape.is_none() && e.scope.is_empty())
        || (!copy
            && shape.is_none()
            && fill.is_none()
            && blend.is_none()
            && finish.is_none()
            && shimmer.is_none())
    {
        report(
            s,
            Err("Try “add a circle”, “use prism”, “animate alloy” or “duplicate”".into()),
        );
        return;
    }
    let leases = e.scene.scope(&e.scope);
    if leases.iter().any(|&id| e.is_locked(id)) {
        report(s, Err("A selected layer is busy".into()));
        return;
    }
    let mut next = e.scene.clone();
    let mut new_ids = vec![];
    if let Some(kind) = shape {
        let mut n = Node::new(kind, e.prompt_at[0], e.prompt_at[1]);
        if let Some(r) = e
            .scope
            .iter()
            .map(|&id| e.scene.nodes[id].bounds())
            .reduce(|a, b| a.union(b))
        {
            n.x = r.center().x - n.bounds().width() / 2.;
            n.y = r.center().y - n.bounds().height() / 2.;
        }
        if !n.is_frame()
            && let Some(id) = e.sel
        {
            n.parent = if e.scene.nodes[id].is_frame() {
                Some(id)
            } else {
                e.scene.nodes[id].parent
            };
        }
        new_ids.push(next.add(n));
    } else if copy {
        let roots = next.duplicate(&e.scope);
        new_ids = next.scope(&roots);
    }
    let targets = if new_ids.is_empty() {
        e.scope.clone()
    } else {
        new_ids
    };
    for &id in &targets {
        let n = &mut next.nodes[id];
        if let Some(f) = finish {
            n.set_finish(f);
            if f.flat() {
                n.shimmer = false
            }
        }
        if let Some(active) = shimmer {
            n.shimmer = active && n.shaded()
        }
        if let Some(k) = fill {
            n.fill = k.into();
        }
        if let Some(k) = blend {
            n.blend = k.into();
        }
    }
    if let Err(err) = e.prepare_geometry(&mut next) {
        report(s, Err(err));
        return;
    }
    let affected: Vec<_> = next
        .order
        .iter()
        .copied()
        .filter(|&id| e.scene.nodes.get(id) != next.nodes.get(id))
        .collect();
    if affected.is_empty() {
        report(s, Err("Nothing changed".into()));
        return;
    }
    if affected
        .iter()
        .any(|id| !targets.contains(id) && !leases.contains(id))
    {
        report(
            s,
            Err("Auto layout would move other layers. Select the frame first.".into()),
        );
        return;
    }
    if let Err(err) = project::protect_change(s, "before-command", &next, &affected, &leases) {
        report(s, Err(err));
        return;
    }
    let e = &mut s.editor;
    let old = std::mem::replace(&mut e.scene, next);
    e.record(old);
    e.sel = targets.first().copied();
    e.extra = targets.iter().skip(1).copied().collect();
    e.agent = e.sel.map(|id| {
        let r = e.scene.nodes[id].bounds();
        [r.x1, r.y0]
    });
    if let Some(live) = e.session.as_mut() {
        if let Some([x, y]) = e.agent {
            live.agent_cursor(x, y);
        }
        e.publish = false;
    }
    navigation::Notebook::finish(e,"Applied on this device");
    e.prompt = TextEdit::default();
    e.ask = false;
    s.tone = Tone::Good;
    s.status = format!(
        "Local command · {} layer{} · Undo to revert",
        targets.len(),
        plural(targets.len())
    );
}
fn action(key: &str, title: &str, f: impl Fn(&mut State) + 'static) -> El {
    button(key, title, Kind::Plain, true, f).px(11.)
}
fn canvas_drops(n: &Node) -> impl Iterator<Item = (&crate::scene::ShadowSpec, f64)> {
    n.effects.iter().filter_map(|ef| match &ef.kind {
        crate::scene::EffectKind::DropShadow(sh) if ef.visible && ef.opacity > 0.001 => Some((sh, ef.opacity)),
        _ => None,
    }).chain(n.shadow.as_ref().filter(|_| n.effects.is_empty()).map(|sh| (sh, 1.)))
}

fn canvas_drop_metrics(sh: &crate::scene::ShadowSpec, opacity: f64, pack: &StylePack, z: f32) -> ([f32; 2], f32, f32) {
    let a = crate::output::rgba(&sh.color, pack, [0, 0, 0, 255])[3];
    let alpha = sh.opacity.clamp(0., 1.) * opacity.clamp(0., 1.) * f64::from(a) / 255.;
    ([sh.x as f32 * z, sh.y as f32 * z], sh.blur.max(0.) as f32 * z * 0.5, alpha as f32)
}

#[test]
fn canvas_drops_preserve_signed_offsets_alpha_and_visible_stack() {
    use crate::scene::{ShadowSpec, EffectKind, EffectLayer};
    let mut node = Node::new("Logo", 0., 0.);
    let sh = ShadowSpec { x: -4., y: -6., blur: 8., spread: 0., color: "#12345680".into(), opacity: 0.5 };
    node.shadow = Some(sh.clone());
    assert_eq!(canvas_drops(&node).count(), 1);
    for visible in [true, false, true] {
        node.effects.push(EffectLayer { kind: EffectKind::DropShadow(sh.clone()), visible, opacity: 0.5 });
    }
    assert_eq!(canvas_drops(&node).count(), 2);
    let (offset, sigma, alpha) = canvas_drop_metrics(&sh, 0.5, &crate::pack::editorial_warm(), 2.);
    assert_eq!(offset, [-8., -12.]);
    assert_eq!(sigma, 8.);
    assert!((alpha - 32./255.).abs() < 0.001);
}

/// Fits a prototype frame in its preview. Returns the scale and the centring offset.
fn proto_fit(fb: &kurbo::Rect, w: f32, h: f32) -> (f64, f64, f64) {
    let scale = (w as f64 / fb.width().max(1.0)).min(h as f64 / fb.height().max(1.0));
    (
        scale,
        (w as f64 - fb.width() * scale) * 0.5,
        (h as f64 - fb.height() * scale) * 0.5,
    )
}
fn proto_backdrop(scene: &Scene, fid: Id, pack: &StylePack) -> Color {
    let fill = &scene.nodes[fid].fill;
    hexc(pack.palette.get(fill).unwrap_or(fill))
}
/// Adds the visible layers of frame `fid` to `screen_el`.
fn proto_screen(mut screen_el: El, scene: &Scene, fid: Id, w: f32, h: f32, pack: &StylePack) -> El {
    let fb = scene.nodes[fid].bounds();
    let (scale, ox, oy) = proto_fit(&fb, w, h);
    let belongs_to_active = |nid: Id| -> bool {
        let mut cur_id = Some(nid);
        for _ in 0..16 {
            let Some(cid) = cur_id else { return false };
            if cid == fid {
                return true;
            }
            cur_id = scene.nodes.get(cid).and_then(|nd| nd.parent);
        }
        false
    };
    let is_ancestor_hidden = |nid: Id| -> bool {
        let mut cur_id = Some(nid);
        for _ in 0..16 {
            let Some(cid) = cur_id else { return false };
            let Some(nd) = scene.nodes.get(cid) else {
                return false;
            };
            if nd.hidden {
                return true;
            }
            cur_id = nd.parent;
        }
        false
    };
    for &nid in &scene.order {
        if !belongs_to_active(nid) || is_ancestor_hidden(nid) {
            continue;
        }
        let nd = &scene.nodes[nid];
        let op = nd.opacity.clamp(0.0, 1.0) as f32;
        if op <= 0.001 {
            continue;
        }
        let nb = nd.bounds();
        let lx = (ox + (nb.x0 - fb.x0) * scale) as f32;
        let ly = (oy + (nb.y0 - fb.y0) * scale) as f32;
        let lw = (nb.width() * scale).max(1.0) as f32;
        let lh = (nb.height() * scale).max(1.0) as f32;
        let area = nd.rune_area(scale);
        let mut shp = Shape::new();
        if let Some(g) = &nd.gradient {
            let lr = kurbo::Rect::new(0.0, 0.0, lw as f64, lh as f64);
            shp = shp.fill_area_gradient(&area, g.live_alpha(&pack.palette, lr, op));
        } else if !crate::scene::is_no_fill(&nd.fill) {
            let fc = hexc(pack.palette.get(&nd.fill).unwrap_or(&nd.fill)).alpha(op);
            shp = shp.fill_area(&area, fc);
        }
        if let Some(st) = &nd.stroke
            && st.width > 0.0
        {
            let sc = hexc(pack.palette.get(&st.color).unwrap_or(&st.color)).alpha(op);
            let sw = (st.width * scale).max(0.75) as f32;
            let path_local = nd.rune_path(scale);
            shp = shp.stroke_path(&path_local, sw, LineCap::Round, sc);
        }
        let blend = match nd.blend.as_str() {
            "multiply" => rune::BlendMode::Multiply,
            "screen" => rune::BlendMode::Screen,
            "lighten" => rune::BlendMode::Lighten,
            _ => rune::BlendMode::Normal,
        };
        screen_el = screen_el.child(crate::finish::paint(
            rune::canvas(shp)
                .absolute(lx, ly)
                .size(lw, lh)
                .blend_mode(blend),
            nd,
            pack,
        ));
    }
    screen_el
}

fn paint_canvas_at(
    s: &State,
    mut stage: El,
    scene: &Scene,
    origin: [f32; 2],
    render_z: f32,
    cull: Option<[f32; 4]>,
    titles: bool,
    pack: &StylePack,
) -> El {
    let e = &s.editor;
    let z = render_z;
    let [ox, oy] = origin;
    // O(N) precomputation of primary/master instance per component (eliminates O(N^2) scan).
    let mut master_of: HashMap<&str, Id> = HashMap::with_capacity(scene.components.len());
    for &oid in &scene.order {
        if let Some(inst) = scene.nodes.get(oid).and_then(|n| n.instance.as_ref()) {
            master_of.entry(inst.component_id.as_str()).or_insert(oid);
        }
    }
    let masks = scene.active_masks_map();
    let ancestors = scene.ancestor_index();
    if !e.mono {
        crate::finish::prepare(scene.order.iter().filter(|&&id| !ancestors.ancestor_hidden(id)).map(|&id| &scene.nodes[id]).filter(|n| {
            !n.hidden && cull.is_none_or(|[min_x, min_y, max_x, max_y]| {
                let b = n.bounds();
                ox + b.x0 as f32 * z <= max_x && oy + b.y0 as f32 * z <= max_y
                    && ox + b.x1 as f32 * z >= min_x && oy + b.y1 as f32 * z >= min_y
            })
        }));
    }
    let paint = |stage: El, ids: &[Id]| paint_layers(s, stage, scene, ids, [ox, oy], z, cull, titles, pack, &master_of, &masks, &ancestors);
    if !titles {
        return paint(stage, &scene.order);
    }
    // Layers paint in runs, in order. Moving one layer builds only its own run again.
    let pack_hash = workspace::hash_with(|h| workspace::hash_pack(pack, h));
    for (i, ids) in scene.order.chunks(LAYER_RUN).enumerate() {
        let version = workspace::hash_with(|h| {
            use std::hash::Hash;
            (pack_hash, z.to_bits(), e.mono, ox.to_bits(), oy.to_bits()).hash(h);
            cull.map(|b| b.map(f32::to_bits)).hash(h);
            (&scene.root, &e.file).hash(h);
            for &id in ids {
                let n = &scene.nodes[id];
                id.hash(h);
                workspace::hash_node(n, h);
                (e.sel == Some(id), ancestors.ancestor_hidden(id)).hash(h);
                for pid in ancestors.clips(id) {
                    workspace::hash_node(&scene.nodes[pid], h);
                }
                if let Some(mask) = masks.get(&id).and_then(|&mid| scene.nodes.get(mid)) {
                    workspace::hash_node(mask, h);
                }
                n.parent.and_then(|pid| e.scene.nodes.get(pid)).is_some_and(Node::is_section).hash(h);
                n.instance.as_ref().is_some_and(|inst| master_of.get(inst.component_id.as_str()) == Some(&id)).hash(h);
                // An empty frame's shadow follows the outline of everything inside it.
                if n.is_frame() && canvas_drops(n).next().is_some() {
                    workspace::hash_scene(scene, h);
                }
            }
        });
        stage = stage.child(rune::memo(format!("stage-layers-{}-{i}", s.tab_id), version, || paint(el().absolute(0., 0.), ids)));
    }
    stage
}

/// How many layers in a row share one cached piece of the canvas.
const LAYER_RUN: usize = 32;
#[cfg(test)]
thread_local! {
    static LAYERS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Paints `ids`, a run of `scene.order`, onto `stage`.
fn paint_layers(
    s: &State,
    mut stage: El,
    scene: &Scene,
    ids: &[Id],
    [ox, oy]: [f32; 2],
    z: f32,
    cull: Option<[f32; 4]>,
    titles: bool,
    pack: &StylePack,
    master_of: &HashMap<&str, Id>,
    masks: &HashMap<Id, Id>,
    ancestors: &crate::scene::AncestorIndex,
) -> El {
    #[cfg(test)]
    LAYERS_BUILT.with(|n| n.set(n.get() + ids.len()));
    let e = &s.editor;
    for &id in ids {
        let n = &scene.nodes[id];
        if n.hidden || ancestors.ancestor_hidden(id) {
            continue;
        }
        let alpha = n.opacity.clamp(0.0, 1.0) as f32;
        if alpha <= 0.001 {
            continue;
        }
        // Include the shadow's three-sigma support even when the caster is off screen.
        let pad = canvas_drops(n).map(|(sh, _)| {
            (sh.x.abs().max(sh.y.abs()) + 1.5 * sh.blur.max(0.) + sh.spread.max(0.)) as f32 * z
        }).fold(0.0_f32, f32::max);
        if let Some([min_x, min_y, max_x, max_y]) = cull {
            let b = n.bounds();
            let (x, y) = (ox + b.x0 as f32 * z, oy + b.y0 as f32 * z);
            if x > max_x + pad || y > max_y + pad || x + b.width() as f32 * z < min_x - pad || y + b.height() as f32 * z < min_y - pad {
                continue;
            }
        }
        let active_mask = masks.get(&id).and_then(|&mid| scene.nodes.get(mid));
        let has_img_fill = !e.mono && n.active_image_fill().is_some();
        let clipped_vec = if !has_img_fill && !n.is_section() {
            if let Some(mnode) = active_mask {
                match masked_area(&n.path(), &mnode.path(), z) {
                    MaskedArea::Empty => continue,
                    MaskedArea::Area(ib, area) => Some((ib, area)),
                    MaskedArea::Failed => None,
                }
            } else {
                None
            }
        } else {
            None
        };
        // Compute screen-space clip rect from ancestor `clip_content` frames (+ sibling mask for images).
        let mut clip_box: Option<(f32, f32, f32, f32, f32)> = None;
        let mut intersect_clip = |fb: kurbo::Rect, rad_px: f32| {
            let fx0 = ox + fb.x0 as f32 * z;
            let fy0 = oy + fb.y0 as f32 * z;
            let fx1 = ox + fb.x1 as f32 * z;
            let fy1 = oy + fb.y1 as f32 * z;
            clip_box = match clip_box {
                None => Some((fx0, fy0, fx1, fy1, rad_px)),
                Some((ax0, ay0, ax1, ay1, ar)) => Some((
                    ax0.max(fx0),
                    ay0.max(fy0),
                    ax1.min(fx1),
                    ay1.min(fy1),
                    ar.max(rad_px),
                )),
            };
        };
        if has_img_fill && let Some(mnode) = active_mask {
            let mrad = mnode.corner_radius.unwrap_or(0.0) as f32 * z;
            intersect_clip(mnode.bounds(), mrad);
        }
        for pid in ancestors.clips(id) {
            let pnode = &scene.nodes[pid];
            let prad = pnode.corner_radius.unwrap_or(0.0) as f32 * z;
            intersect_clip(pnode.bounds(), prad);
        }
        if let Some((cx0, cy0, cx1, cy1, _)) = clip_box
            && (cx1 <= cx0 + 0.01 || cy1 <= cy0 + 0.01)
        {
            continue;
        }
        let r = clipped_vec.as_ref().map(|(ib, _)| *ib).unwrap_or_else(|| n.bounds());
        let x = ox + r.x0 as f32 * z;
        let y = oy + r.y0 as f32 * z;
        let lw = r.width() as f32 * z;
        let lh = r.height() as f32 * z;
        if let Some([min_x, min_y, max_x, max_y]) = cull
            && (x > max_x + pad || y > max_y + pad || x + lw < min_x - pad || y + lh < min_y - pad)
        {
            continue;
        }
        let (lx, ly) = match clip_box {
            Some((cx0, cy0, _, _, _)) => (x - cx0, y - cy0),
            None => (x, y),
        };
        let blend = match if e.mono { "normal" } else { n.blend.as_str() } {
            "multiply" => BlendMode::Multiply,
            "screen" => BlendMode::Screen,
            "lighten" => BlendMode::Lighten,
            _ => BlendMode::Normal,
        };
        // Blur the actual ink, never a layout box. Reuse the node tessellation
        // and the CPU export silhouette for a transparent frame containing artwork.
        let clip = |child: El| match clip_box {
            Some((cx0, cy0, cx1, cy1, crad)) => el()
                .absolute(cx0, cy0)
                .size((cx1 - cx0).max(1.), (cy1 - cy0).max(1.))
                .clip_rounded(crad.max(0.01))
                .child(child),
            None => child,
        };
        if !e.mono && canvas_drops(n).next().is_some() {
            let silhouette = crate::output::frame_shadow(scene, id, pack);
            let mut outline = None;
            let mut fill = None;
            let mut stroke_width = 0.0_f32;
            let has_fill = if let Some(path) = silhouette {
                if !path.is_empty() {
                    let local = (kurbo::Affine::scale(z as f64) *
                        kurbo::Affine::translate((-r.x0, -r.y0))) * path;
                    let path = rune::Path::from_svg(&local.to_svg());
                    fill = Some(rune::Area::new(&path, rune::FillRule::NonZero));
                    outline = Some(path);
                }
                fill.is_some()
            } else {
                n.gradient.is_some() || n.mesh.is_some() || has_img_fill ||
                    if n.fills.is_empty() {
                        !crate::scene::is_no_fill(&n.fill) &&
                            crate::output::rgba(&n.fill, pack, [0, 0, 0, 255])[3] != 0
                    } else { n.fills.iter().any(|l| l.visible && l.opacity > 0.001) }
            };
            n.visit_visible_strokes(|_, width, _, _| stroke_width = stroke_width.max(width as f32 * z));
            for (sh, weight) in canvas_drops(n) {
                let ([dx,dy], sigma, opacity) = canvas_drop_metrics(sh, weight * n.opacity, pack, z);
                if opacity <= 0.002 || (!has_fill && stroke_width <= 0.) { continue; }
                let [red, green, blue, _] = crate::output::rgba(&sh.color, pack, [0, 0, 0, 255]);
                let ink = Color::srgb_u8(red, green, blue);
                let mut shape = Shape::new();
                if has_fill {
                    let area = if let Some((_, area)) = &clipped_vec {
                        area
                    } else {
                        fill.get_or_insert_with(|| n.rune_area(z as f64))
                    };
                    shape = shape.fill_area(area, ink);
                }
                let width = stroke_width + 2. * sh.spread.max(0.) as f32 * z;
                if width > 0. && clipped_vec.is_none() {
                    let path = outline.get_or_insert_with(|| n.rune_path(z as f64));
                    shape = shape.stroke_path(path, width, LineCap::Round, ink);
                }
                stage = stage.child(clip(rune::canvas(shape).absolute(lx + dx, ly + dy)
                    .size(lw.max(1.), lh.max(1.)).opacity(opacity).blur(sigma)));
            }
        }
        let mut layer = if has_img_fill
            && let Some(root) = scene.root.as_deref().or_else(|| e.file.parent())
        {
            let rad = (n.corner_radius.unwrap_or(0.0) as f32 * z).max(0.0);
            let fills = n.effective_fills();
            let vis_fills: Vec<&crate::scene::FillLayer> = fills
                .iter()
                .filter(|l| {
                    l.visible
                        && l.opacity > 0.001
                        && !matches!(l.kind, crate::scene::FillKind::Shader { .. })
                })
                .collect();
            let mut has_strokes = false;
            n.visit_visible_strokes(|_, _, _, _| has_strokes = true);
            let rotated = n.rotation_deg.abs() > 1e-4;
            if vis_fills.len() == 1
                && !has_strokes
                && let crate::scene::FillKind::Image { asset } = &vis_fills[0].kind
                && let Some(pixels) = crate::image_asset::load_pixels(root, asset)
            {
                let sub_alpha = (vis_fills[0].opacity.clamp(0.0, 1.0) as f32) * alpha;
                let mut img_box = el()
                    .absolute(lx, ly)
                    .size(lw.max(1.), lh.max(1.))
                    .radius(rad)
                    .pixels_fit(&pixels, rune::SurfaceFit::Fill)
                    .opacity(sub_alpha)
                    .blend_mode(blend);
                if rotated {
                    img_box = img_box.rotate(n.rotation_deg.to_radians() as f32);
                }
                img_box
            } else {
                let draw = n.rune_area(z as f64);
                let local = kurbo::Rect::new(0., 0., r.width() * z as f64, r.height() * z as f64);
                let mut container = el()
                    .absolute(lx, ly)
                    .size(lw.max(1.), lh.max(1.))
                    .blend_mode(blend);
                let mut pending = Shape::new();
                let mut pending_any = false;
                for fl in &vis_fills {
                    let sub_alpha = (fl.opacity.clamp(0.0, 1.0) as f32) * alpha;
                    match &fl.kind {
                        crate::scene::FillKind::Solid { color: fc } if !fc.is_empty() => {
                            let oc = hexc(pack.palette.get(fc).unwrap_or(fc)).alpha(sub_alpha);
                            pending = pending.fill_area(&draw, oc);
                            pending_any = true;
                        }
                        crate::scene::FillKind::Gradient { ramp } => {
                            pending = pending.fill_area_gradient(
                                &draw,
                                ramp.live_alpha(&pack.palette, local, sub_alpha),
                            );
                            pending_any = true;
                        }
                        crate::scene::FillKind::Image { asset } => {
                            if pending_any {
                                container = container.child(
                                    rune::canvas(std::mem::take(&mut pending))
                                        .absolute(0., 0.)
                                        .size(lw.max(1.), lh.max(1.)),
                                );
                                pending_any = false;
                            }
                            if let Some(pixels) = crate::image_asset::load_pixels(root, asset) {
                                let mut img_el = el()
                                    .absolute(0., 0.)
                                    .size(lw.max(1.), lh.max(1.))
                                    .radius(rad)
                                    .pixels_fit(&pixels, rune::SurfaceFit::Fill)
                                    .opacity(sub_alpha);
                                if rotated {
                                    img_el = img_el.rotate(n.rotation_deg.to_radians() as f32);
                                }
                                container = container.child(img_el);
                            }
                        }
                        _ => {}
                    }
                }
                if has_strokes {
                    let mut stroke_path: Option<rune::Path> = None;
                    let mut shape_slot = Some(pending);
                    n.visit_visible_strokes(|st_color, st_width, st_opacity, _align| {
                        let sp = stroke_path.get_or_insert_with(|| n.rune_path(z as f64));
                        let sc = hexc(pack.palette.get(st_color).unwrap_or(st_color))
                            .alpha((st_opacity as f32) * alpha);
                        let w_px = (st_width as f32 * z).max(0.75);
                        shape_slot = shape_slot
                            .take()
                            .map(|p| p.stroke_path(sp, w_px, LineCap::Round, sc));
                    });
                    pending = shape_slot.unwrap_or_default();
                    pending_any = true;
                }
                if pending_any {
                    container = container.child(
                        rune::canvas(pending)
                            .absolute(0., 0.)
                            .size(lw.max(1.), lh.max(1.)),
                    );
                }
                container
            }
        } else {
            let draw = clipped_vec
                .map(|(_, area)| area)
                .unwrap_or_else(|| n.rune_area(z as f64));
            let base_color = if e.mono {
                c(if n.is_frame() { 0x101014 } else { 0xf5f5f4 })
            } else {
                hexc(pack.palette.get(&n.fill).unwrap_or(&n.fill))
            };
            let color = if (alpha - 1.0).abs() > 1e-3 {
                base_color.alpha(alpha)
            } else {
                base_color
            };
            if n.is_section() {
                let is_variant_sec = n
                    .frame_title
                    .as_deref()
                    .is_some_and(|t| t.contains("Variants"));
                let sec_fill = if is_variant_sec {
                    c(0x7c5cc4).alpha(0.08)
                } else {
                    c(0x526b8c).alpha(0.10)
                };
                let sec_border = if is_variant_sec {
                    c(0x8c6be0).alpha(0.65)
                } else {
                    c(0x4b5d78).alpha(0.65)
                };
                let mut sec_el = el()
                    .absolute(lx, ly)
                    .size(lw.max(1.), lh.max(1.))
                    .radius((n.corner_radius.unwrap_or(18.0) as f32 * z).clamp(4., 28.))
                    .fill(sec_fill)
                    .border(1.5, sec_border);
                if is_variant_sec {
                    sec_el = sec_el.border_dash(6.0, 4.0);
                }
                sec_el
            } else {
            let mut painted = Shape::new();
            let mut mesh_px: Option<(rune::Pixels, f32)> = None;
            // Anything but an axis-aligned (rounded) rectangle clips the mesh to its exact outline.
            let mesh_masked = !n.supports_corner_radius() || n.rotation_deg.abs() > 1e-6;
            let mesh_pixels = |mesh: &crate::mesh::MeshGradient| {
                if mesh_masked {
                    live_masked_mesh_pixels(mesh, &pack.palette, n, r, lw, lh)
                } else {
                    live_mesh_pixels(mesh, &pack.palette, lw, lh)
                }
            };
            if e.mono {
                painted = painted.fill_area(&draw, color);
            } else if !n.fills.is_empty() {
                let local = kurbo::Rect::new(0., 0., r.width() * z as f64, r.height() * z as f64);
                for fl in n.fills.iter().filter(|l| l.visible && l.opacity > 0.001) {
                    let sub_alpha = (fl.opacity.clamp(0.0, 1.0) as f32) * alpha;
                    match &fl.kind {
                        crate::scene::FillKind::Solid { color: fc } if !fc.is_empty() => {
                            let oc = hexc(pack.palette.get(fc).unwrap_or(fc)).alpha(sub_alpha);
                            painted = painted.fill_area(&draw, oc);
                        }
                        crate::scene::FillKind::Gradient { ramp } => {
                            painted = painted.fill_area_gradient(
                                &draw,
                                ramp.live_alpha(&pack.palette, local, sub_alpha),
                            );
                        }
                        crate::scene::FillKind::Mesh { mesh } => {
                            mesh_px = Some((mesh_pixels(mesh), sub_alpha));
                        }
                        _ => {}
                    }
                }
            } else if let Some(mesh) = &n.mesh {
                mesh_px = Some((mesh_pixels(mesh), alpha));
            } else if let Some(g) = &n.gradient {
                let local = kurbo::Rect::new(0., 0., r.width() * z as f64, r.height() * z as f64);
                painted = painted.fill_area_gradient(
                    &draw,
                    g.live_alpha(&pack.palette, local, alpha),
                );
            } else if !crate::scene::is_no_fill(&n.fill) {
                painted = painted.fill_area(&draw, color);
            }
            // Mesh fills paint as a clipped pixel layer between the fills below and the strokes.
            let under = if mesh_px.is_some() {
                Some(std::mem::take(&mut painted))
            } else {
                None
            };
            if !e.mono {
                let mut stroke_path: Option<rune::Path> = None;
                let mut shape_slot = Some(painted);
                n.visit_visible_strokes(|st_color, st_width, st_opacity, _align| {
                    let sp = stroke_path.get_or_insert_with(|| n.rune_path(z as f64));
                    let sc = hexc(pack.palette.get(st_color).unwrap_or(st_color))
                        .alpha((st_opacity as f32) * alpha);
                    let w_px = (st_width as f32 * z).max(0.75);
                    shape_slot = shape_slot
                        .take()
                        .map(|p| p.stroke_path(sp, w_px, LineCap::Round, sc));
                });
                painted = shape_slot.unwrap_or_default();
            }
            if let (Some(under), Some((px, mesh_alpha))) = (under, mesh_px) {
                let b = n.bounds();
                let rad = if mesh_masked {
                    0.0
                } else if n.name == "Circle" || n.name == "Ellipse" {
                    (b.width().min(b.height()) as f32 * z) * 0.5
                } else {
                    (n.corner_radius.unwrap_or(0.0) as f32 * z).max(0.0)
                };
                el().absolute(lx, ly)
                    .size(lw.max(1.), lh.max(1.))
                    .blend_mode(blend)
                    .child(rune::canvas(under).absolute(0., 0.).size(lw.max(1.), lh.max(1.)))
                    .child(
                        el().absolute(0., 0.)
                            .size(lw.max(1.), lh.max(1.))
                            .radius(rad)
                            .pixels_fit(&px, rune::SurfaceFit::Fill)
                            .opacity(mesh_alpha),
                    )
                    .child(rune::canvas(painted).absolute(0., 0.).size(lw.max(1.), lh.max(1.)))
            } else {
                rune::canvas(painted)
                    .absolute(lx, ly)
                    .size(lw.max(1.), lh.max(1.))
                    .blend_mode(blend)
            }
            }
        };
        if !e.mono {
            for ef in n.effects.iter().filter(|ef| ef.visible && ef.opacity > 0.001) {
                if let crate::scene::EffectKind::Blur { radius } = &ef.kind {
                    layer = layer.blur((*radius * ef.opacity) as f32 * z);
                }
            }
        }
        let finished = if e.mono {
            layer
        } else {
            crate::finish::paint(layer, n, pack)
        };
        stage = stage.child(clip(finished));
        let show_frame_title = n.parent.is_none()
            || n.is_section()
            || n.parent
                .is_some_and(|pid| e.scene.nodes.get(pid).is_some_and(|p| p.is_section()));
        if n.is_frame() && titles && show_frame_title {
            if n.is_section() {
                let is_variant_sec = n
                    .frame_title
                    .as_deref()
                    .is_some_and(|t| t.contains("Variants"));
                let pill_bg = if e.sel == Some(id) {
                    if is_variant_sec { 0x5c3ea8 } else { 0x264873 }
                } else if is_variant_sec {
                    0x2b2242
                } else {
                    0x1c2533
                };
                let pill_border = if is_variant_sec { 0x8c6be0 } else { 0x4b5d78 };
                let pill_ink = if is_variant_sec { 0xdccbff } else { INK };
                stage = stage.child(
                    row()
                        .key(format!("title-{id:?}"))
                        .role("button")
                        .label(n.label())
                        .absolute(x, y - 30.)
                        .origin(0.0, 1.0)
                        .screen_box(true)
                        .h(24.)
                        .px(9.)
                        .gap(5.)
                        .center_y()
                        .radius(6.)
                        .fill(c(pill_bg))
                        .border(1., c(pill_border))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            s.editor.select_target(
                                Some(controls::Target::Layer(id)),
                                tx.mods().shift,
                            )
                        })
                        .on_hover_change(move |s: &mut State, over, tx| {
                            controls::list_hover(
                                &mut s.editor,
                                &controls::Target::Layer(id),
                                over,
                                tx,
                            )
                        })
                        .child(label(n.label(), 11.5, 620., pill_ink)),
                );
            } else {
            let is_comp = n.instance.is_some();
            let is_master = n
                .instance
                .as_ref()
                .is_some_and(|inst| master_of.get(inst.component_id.as_str()) == Some(&id));
            let title_ink = if n.winner {
                0xf5c451
            } else if is_comp {
                if e.sel == Some(id) { 0xc7afff } else { 0xb28cff }
            } else if n.explore {
                0xffb38a
            } else if e.sel == Some(id) {
                0x83b5ff
            } else {
                DIM
            };
            let title_txt = if n.winner {
                format!("★ {} · Winner", n.label())
            } else if is_master {
                format!("❖ {}", n.label())
            } else if is_comp {
                format!("◇ {}", n.label())
            } else if n.explore {
                format!("{} · Explore", n.label())
            } else {
                n.label().to_owned()
            };
            stage = stage.child(
                label(
                    title_txt,
                    12.,
                    if n.winner { 650. } else { 550. },
                    title_ink,
                )
                .absolute(x, y - 24.)
                .origin(0.0, 1.0)
                .screen_box(true)
                .truncate()
                .w(lw.max(20.))
                .h(22.)
                .role("button")
                .key(format!("title-{id:?}"))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.editor
                        .select_target(Some(controls::Target::Layer(id)), tx.mods().shift)
                })
                .on_double_press(move |s: &mut State, tx: &mut Tx| {
                    s.editor
                        .select_target(Some(controls::Target::Layer(id)), false);
                    Editor::rename_target(s, tx);
                })
                .on_hover_change(move |s: &mut State, over, tx| {
                    controls::list_hover(&mut s.editor, &controls::Target::Layer(id), over, tx)
                }),
            );
            }
        }
    }
    stage
}
/// Tells the image cache what these scenes show before any of it is painted.
fn use_canvas_images(s: &State, scenes: &[&Scene]) {
    crate::image_asset::use_on_canvas(scenes.iter().flat_map(|scene| {
        let root = scene.root.as_deref().or_else(|| s.editor.file.parent());
        scene.nodes.values().filter(|n| !n.hidden).flat_map(move |n| {
            let fills = n.fills.iter().filter(|l| l.visible).filter_map(|l| match &l.kind {
                crate::scene::FillKind::Image { asset } => Some(asset.as_str()),
                _ => None,
            });
            n.image.as_deref().into_iter().chain(fills).filter_map(move |rel| Some((root?, rel)))
        })
    }));
}

fn paint_canvas(s: &State, stage: El, scene: &Scene, offset: f32, titles: bool, pack: &StylePack) -> El {
    let e = &s.editor;
    let [vw, vh] = e.viewport;
    let cull = (vw > 0. && vh > 0.).then_some([-3., -3., vw + 3., vh + 27.]);
    paint_canvas_at(s, stage, scene, [e.pan[0] - offset, e.pan[1]], e.z, cull, titles, pack)
}
fn render_external_cursors(
    s: &State,
    mut stage: El,
    at: &impl Fn(f64, f64) -> [f32; 2],
    z: f32,
) -> El {
    let e = &s.editor;
    if e.external_cursors.is_empty() {
        return stage;
    }
    let [vw, vh] = e.viewport;
    if vw <= 0. || vh <= 0. {
        return stage;
    }
    let active_branch_view = e
        .branch_preview
        .as_ref()
        .filter(|_| {
            e.tab == workspace::Tab::Design
                && e.pending.is_none()
                && e.branch_compare_mode == workspace::BRANCH_VIEW
        })
        .map(|bf| bf.id.as_str());
    if e.branch_preview.is_some() && e.branch_compare_mode == workspace::SPLIT_VIEW {
        return stage;
    }
    let reduce = s.shell.prefs.reduce_motion || s.shell.os_reduce_motion.get();
    let clean = !e.changed && !s.dirty() && e.drag.is_none() && e.pending.is_none();
    if clean && !reduce && e.branch_preview.is_none() {
        stage = e.live_motion.paint(stage, at, e.viewport);
    }
    let mut remaining = 24usize;
    let pointer_path = rune::Path::from_svg("M1 1L16 8L10 10L7 16Z");
    for rec in e.external_cursors.iter().take(12) {
        if e.live_motion.stale_focus(&rec.actor_key) {
            continue;
        }
        if rec.mode == crate::agent_presence::PresenceMode::MainCommit
            && (!clean || !e.live_motion.applied(&rec.actor_key))
        {
            continue;
        }
        if let Some(bid) = rec.branch_id.as_deref()
            && e.branches
                .iter()
                .any(|b| b.id == bid && b.status != crate::branches::BranchStatus::Pending)
        {
            continue;
        }
        if let Some(viewing_branch) = active_branch_view {
            if rec.branch_id.as_deref() != Some(viewing_branch) {
                continue;
            }
        }
        let ink = rec.color_hex();
        let is_proposal = rec.mode == crate::agent_presence::PresenceMode::BranchProposal;
        let is_working = rec.mode == crate::agent_presence::PresenceMode::Working;

        let bounds = rec
            .targets
            .iter()
            .map(|t| t.bounds)
            .chain(rec.bounds.filter(|_| rec.targets.is_empty()));
        for (i, [x0, y0, x1, y1]) in bounds.enumerate() {
            if remaining == 0 {
                break;
            }
            let [l, t] = at(x0, y0);
            let bw = ((x1 - x0) as f32 * z).max(0.);
            let bh = ((y1 - y0) as f32 * z).max(0.);
            if l + bw > -4.
                && l < vw + 4.
                && t + bh > -4.
                && t < vh + 4.
                && bw < 100_000.
                && bh < 100_000.
            {
                remaining -= 1;
                let border_w = if is_proposal { 1.5 } else { 1.0 };
                let alpha = if is_proposal {
                    0.85
                } else if is_working {
                    0.55
                } else {
                    0.70
                };
                stage = stage.child(
                    el().key(format!("ext-cursor-box-{}-{i}", rec.actor_key))
                        .absolute(l - 3., t - 3.)
                        .size(bw.max(4.) + 6., bh.max(4.) + 6.)
                        .radius(4.)
                        .border(border_w, c(ink).alpha(alpha))
                        .a11y_hidden(),
                );
            }
        }

        let point = if reduce || !clean || e.branch_preview.is_some() {
            rec.anchor_world()
        } else {
            e.live_motion.point(rec)
        };
        let Some([wx, wy]) = point else {
            continue;
        };
        let [cx, cy] = at(wx, wy);
        // Off-screen focus is not a cursor on an unrelated object at the viewport edge.
        if cx < 0. || cx >= vw || cy < 0. || cy >= vh {
            continue;
        }
        stage = stage.child(
            rune::canvas(Shape::new().fill_path(&pointer_path, c(ink)).stroke_path(
                &pointer_path,
                1.0,
                LineCap::Round,
                c(0x14171c),
            ))
            .key(format!("ext-pointer-{}", rec.actor_key))
            .absolute(cx, cy)
            .size(18., 18.)
            .a11y_hidden(),
        );

        let pill_text = rec.pill_summary();
        let est_w = (pill_text.chars().count() as f32 * 6.8 + 22.).clamp(72., 240.);
        let px = if cx + 14. + est_w < vw - 6. {
            cx + 14.
        } else {
            (cx - est_w - 4.).max(6.)
        };
        let py = (cy + 12.).clamp(24., (vh - 28.).max(24.));
        let pill = if is_proposal {
            row()
                .key(format!("ext-cursor-{}", rec.actor_key))
                .label(pill_text.clone())
                .absolute(px, py)
                .h(22.)
                .px(8.)
                .center_y()
                .gap(5.)
                .radius(11.)
                .fill(c(0x181c20))
                .border(1.2, c(ink))
                .child(el().size(6., 6.).radius(3.).fill(c(ink)))
                .child(label(pill_text, 11., 580., ink))
        } else if is_working {
            row()
                .key(format!("ext-cursor-{}", rec.actor_key))
                .label(pill_text.clone())
                .absolute(px, py)
                .h(22.)
                .px(8.)
                .center_y()
                .gap(5.)
                .radius(11.)
                .fill(c(0x181c20))
                .border(1.0, c(ink).alpha(0.75))
                .child(el().size(6., 6.).radius(3.).fill(c(ink)))
                .child(label(pill_text, 11., 550., INK))
        } else {
            row()
                .key(format!("ext-cursor-{}", rec.actor_key))
                .label(pill_text.clone())
                .absolute(px, py)
                .h(22.)
                .px(8.)
                .center_y()
                .gap(5.)
                .radius(11.)
                .fill(c(ink))
                .border(1.0, c(0x14171c).alpha(0.35))
                .child(label(pill_text, 11., 600., 0x111317))
        };
        stage = stage.child(pill);
    }
    stage
}

const CAMERA_MIN_RATIO: f32 = 0.55;

// Quantize the viewport center in cached artwork coordinates. Rounding moves
// it at most half a cell. Allow that plus the widest viewport in this LOD,
// so a live zoom does not invalidate the memo for every fractional scale.
fn camera_cull(count: usize, [w, h]: [f32; 2], [x, y]: [f32; 2], ratio: f32) -> Option<[f32; 4]> {
    if count <= 256 || w <= 0. || h <= 0. {
        return None;
    }
    let axis = |size: f32, pan: f32, trailing: f32| {
        let half = size * 0.5;
        let cell = half.max(256.);
        let center = (((half - pan) / ratio) / cell).round() * cell;
        let radius = half / CAMERA_MIN_RATIO + 0.5 * cell;
        [center - radius - 3. / CAMERA_MIN_RATIO, center + radius + trailing / CAMERA_MIN_RATIO]
    };
    let [left, right] = axis(w, x, 3.);
    let [top, bottom] = axis(h, y, 30.);
    Some([left, top, right, bottom])
}

fn stage(s: &State, scene_hash: u64, pack_hash: u64) -> El {
    let e = &s.editor;
    let preview = if e.ask && e.pending.as_ref().is_some_and(|p| p.ready()&&!p.response_only()) {
        Some(super::agent::proposal(s))
    } else {
        None
    };
    let motion_preview = sequence::on_canvas(e);
    let type_preview = type_tool::preview(s);
    let hover_preview_scene = e.hover_preview_scene();
    let scene = preview
        .as_ref()
        .and_then(|result| result.as_ref().ok())
        .map(|(scene, _)| scene)
        .or(type_preview.as_ref())
        .or(motion_preview.as_ref())
        .or(hover_preview_scene.as_ref())
        .unwrap_or(&e.scene);
    // Visual branch compare: the artwork shows the branch (with its token changes), main, or both
    // split; selection overlays keep reading `scene` so main's ids stay valid.
    let compare = e
        .branch_preview
        .as_ref()
        .filter(|_| e.tab == workspace::Tab::Design && e.pending.is_none());
    let branch_pack = e.branch_style.as_ref().unwrap_or(s.pack());
    let (art_scene, art_pack) = match compare {
        Some(bf) if e.branch_compare_mode == workspace::BRANCH_VIEW => (&bf.scene, branch_pack),
        _ => (scene, s.pack()),
    };
    let hovering_selected_text = matches!(e.nav.tool, controls::Tool::Move | controls::Tool::Direct)
        && e.drag.is_none()
        && matches!(
            (e.nav.hover_target(), e.current()),
            (
                Some(controls::Target::Layer(hid)),
                Some(controls::Target::Layer(cid))
            ) if *hid == cid && scene.nodes.get(*hid).is_some_and(|n| n.text.is_some())
        );
    let stage_cursor = if e.nav.panning.is_some() {
        rune::Cursor::Grabbing
    } else if e.nav.hand() {
        rune::Cursor::Grab
    } else if e.nav.drawing() || e.nav.tool == controls::Tool::Pen {
        rune::Cursor::Crosshair
    } else if e.nav.tool == controls::Tool::Text || hovering_selected_text {
        rune::Cursor::Text
    } else if e.nav.alt_down && e.nav.hover.is_some() && e.drag.is_none() {
        rune::Cursor::Copy
    } else {
        rune::Cursor::Default
    };
    let mut stage = el()
        .key("stage")
        .grow(1.)
        .min_w(0.)
        .h_full()
        .fill(c(0x202225))
        .clip_rounded(0.1)
        .cursor(stage_cursor)
        .on_layout_tx(|s: &mut State, r, tx| {
            let e = &mut s.editor;
            let [w, h] = e.viewport;
            if [w,h] == [r[2],r[3]] {
                tx.live_only();
                return;
            }
            e.viewport = [r[2], r[3]];
            if w == 0. || h == 0. {
                e.reset();
            } else {
                e.pan[0] += (r[2] - w) * 0.5;
                e.pan[1] += (r[3] - h) * 0.5;
            }
        })
        .hit()
        .pointer_buttons([rune::PointerButton::Middle])
        .on_drag(|s: &mut State, d: &mut Drag, tx| {
            tx.instant();
            // Middle-mouse (wheel click) drags the canvas smoothly from any tool!
            if tx.button() == rune::PointerButton::Middle {
                s.editor.cancel_camera_glide();
                let had_hover = s.editor.nav.hover.take().is_some();
                match d.phase {
                    Phase::Down => s.editor.start = s.editor.pan,
                    Phase::Move | Phase::Up => {
                        s.editor.pan = [s.editor.start[0] + d.dx, s.editor.start[1] + d.dy];
                    }
                }
                s.editor.sync_camera_live();
                if !had_hover && s.editor.can_live_only_camera() {
                    tx.live_only();
                } else {
                    tx.instant();
                }
                return;
            }
            if d.phase == Phase::Down
                && (s.editor.page.inspector_popover != 0
                    || s.editor.page.palette_open
                    || s.editor.page.type_styles_open
                    || s.editor.page.type_details_tab.is_some())
            {
                s.editor.page.inspector_popover = 0;
                s.editor.page.palette_open = false;
                s.editor.page.type_styles_open = false;
                s.editor.page.type_details_tab = None;
            }
            if d.phase == Phase::Down && s.editor.branch_menu {
                s.editor.branch_menu = false;
                tx.blur();
            }
            // Comparing a branch is read-only: dragging the canvas pans instead of editing main.
            if s.editor.branch_preview.is_some() && s.editor.pending.is_none() {
                match d.phase {
                    Phase::Down => s.editor.start = s.editor.pan,
                    Phase::Move | Phase::Up => {
                        s.editor.pan = [s.editor.start[0] + d.dx, s.editor.start[1] + d.dy];
                    }
                }
                s.editor.sync_camera_live();
                return;
            }
            if s.editor.page.proto_playing.is_some() {
                if d.phase == Phase::Down {
                    let [wx, wy] = s.editor.point(d.x, d.y);
                    if let Some(hit_id) = s.editor.page.proto_scene.as_ref().and_then(|p| p.hit(wx, wy)) {
                        inspector::proto_tap(s, hit_id);
                        tx.instant();
                        tx.wake_after(Duration::ZERO);
                    }
                }
                return;
            }
            if d.phase == Phase::Down && s.editor.sequence.take().is_some() {
                s.status = "Back to the original frames".into();
                return;
            }
            if s.editor.eyedropper {
                if d.phase == Phase::Up && !d.cancelled() {
                    let [wx, wy] = s.editor.point(d.x, d.y);
                    let hex = s.editor.sample_canvas_color(s.pack(), wx, wy);
                    s.editor.eyedropper = false;
                    s.editor.eyedropper_hex = None;
                    if !s.editor.selection().is_empty() {
                        let applied = hex.clone();
                        s.editor.edit(move |node| {
                            node.fill = applied.clone();
                            if let Some(fl) = node.fills.iter_mut().rev().find(|l| {
                                matches!(l.kind, crate::scene::FillKind::Solid { .. })
                            }) && let crate::scene::FillKind::Solid { color } = &mut fl.kind
                            {
                                *color = applied.clone();
                            }
                        });
                        report(s, Ok(format!("Sampled {hex}")));
                    } else {
                        report(s, Ok(format!("Sampled {hex} (select a layer to apply)")));
                    }
                }
                return;
            }
            if type_tool::pointer(s, d, tx) || pen::pointer(s, d) {
                return;
            }
            if !s.editor.ask || !s.editor.pending.as_ref().is_some_and(|p| p.ready()) {
                s.editor.drag(d);
                if let Some(err) = s.editor.nav.error.take() {
                    report(s, Err(err));
                }
            }
        })
        .on_secondary_press_local(|s:&mut State,p,tx|{
            let e=&mut s.editor;
            if e.interacting() || e.branch_preview.is_some() { return; }
            let [x,y]=e.point(p.x,p.y);
            e.cursor=[x,y];
            e.context_pick(x,y,tx.mods().cmd);
            navigation::context(s,[p.window_x,p.window_y],tx);
        })
        .on_pointer_move_local(|s: &mut State, p, tx| {
            if s.editor.eyedropper {
                let [wx, wy] = s.editor.point(p.x, p.y);
                s.editor.cursor = [wx, wy];
                let hex = s.editor.sample_canvas_color(s.pack(), wx, wy);
                if s.editor.eyedropper_hex.as_deref() != Some(hex.as_str()) {
                    s.editor.eyedropper_hex = Some(hex);
                }
                tx.instant();
                return;
            }
            if s.editor.hover_canvas(p.x, p.y, tx.mods().cmd) {
                tx.instant();
            } else {
                tx.live_only();
            }
        })
        .on_hover_change(|s: &mut State, over, tx| {
            if !over && s.editor.nav.hover.take().is_some() {
                tx.instant();
            }
        })
        .on_wheel(|s: &mut State, v: rune::WheelEvent, tx| {
            let reduce = crate::view::chrome::reduced(s);
            s.editor.on_canvas_wheel(v, reduce, tx);
            true
        })
        .on_magnify(|s: &mut State, v: rune::MagnifyEvent, tx| {
            let e = &mut s.editor;
            e.cancel_camera_glide();
            let had_hover = e.nav.hover.take().is_some();
            if !e.cam.lod_pending || e.cam.lod_z <= 0.0 || !e.cam.lod_z.is_finite() {
                e.cam.lod_z = e.z.clamp(0.04, 20.0);
            }
            e.zoom(1. + v.delta, v.x, v.y);
            e.cam.lod_pending = true;
            e.cam.settle_lod_at = 0.0;
            let lod_stepped = e.sync_camera_live();
            tx.wake_after(Duration::from_millis(140));
            if !had_hover && !lod_stepped && e.can_live_only_camera() {
                tx.live_only();
            } else {
                tx.instant();
            }
            true
        });
    let [px, py] = e.pan;
    let at = |x: f64, y: f64| [px + x as f32 * e.z, py + y as f32 * e.z];
    let z = e.z;
    let render_z = e.effective_render_z();
    e.sync_camera_live_for(render_z);
    if !s.shell.prefs.hide_grid {
        let step = (24. * render_z).clamp(14., 60.);
        let [vw, vh] = e.viewport;
        let tile = dot_grid_tile();
        if vw > 0. && vh > 0. {
            // Single-quad GPU-tiled dot grid translated via Live offset (1 instance vs ~18k rects!).
            stage = stage.child(
                el().key(format!("stage-dot-grid-{}", s.tab_id))
                    .absolute(-step, -step)
                    .size(vw + step * 2., vh + step * 2.)
                    .pixels_wrap(&tile, [0., 0., step, step], rune::PixelsWrap::Repeat)
                    .live_offset(&e.cam.grid_offset)
                    .a11y_hidden(),
            );
        } else {
            stage = stage.child(
                el().key(format!("stage-dot-grid-{}", s.tab_id))
                    .absolute(0., 0.)
                    .w_full()
                    .h_full()
                    .pixels_wrap(
                        &tile,
                        [px.rem_euclid(step), py.rem_euclid(step), step, step],
                        rune::PixelsWrap::Repeat,
                    )
                    .a11y_hidden(),
            );
        }
    }
    let wipe=e.pending.as_ref().filter(|_|e.ask && preview.as_ref().is_some_and(Result::is_ok)).and_then(agent::Pending::wipe);
    if let Some(amount)=wipe && e.viewport[0]>1. {
        let [w,h]=e.viewport;
        let (left,range)=if let Some(r)=controls::bounds(&e.scene,&e.selection()){
            let lo=at(r.x0,r.y0)[0].clamp(0.,w);
            let hi=at(r.x1,r.y1)[0].clamp(0.,w);
            if hi-lo>12.{(lo,hi-lo)}else{(0.,w)}
        }else{(0.,w)};
        let x=(left+range*amount).clamp(2.,(w-2.).max(2.));
        let before=el().absolute(0.,0.).size(x,h).clip_rounded(0.01);
        let after=el().absolute(x,0.).size(w-x,h).clip_rounded(0.01);
        use_canvas_images(s,&[&e.scene,scene]);
        stage=stage.child(paint_canvas(s,before,&e.scene,0.,false,s.pack()))
            .child(paint_canvas(s,after,scene,x,false,s.pack()))
            .child(el().key("wipe").absolute(x-12.,0.).w(24.).h((h-72.).max(20.))
              .role("slider").label("Original and preview").hit()
              .on_drag(move|s:&mut State,d:&mut Drag,tx|{
                  let e=&mut s.editor;
                  if let Some(p)=e.pending.as_mut(){
                      p.set_wipe(d.phase==Phase::Down,d.dx/range.max(1.));
                  }
                  tx.instant();
              })
              .child(el().absolute(11.5,0.).w(1.).h_full().fill(c(0xffb393)))
              .child(el().absolute(-3.,h*0.36).size(30.,30.).radius(15.).fill(c(0x241e1b))
                  .center().border(1.,c(0xff985f)).child(label("‹  ›",14.,670.,INK))))
            .child(label("Original",12.,550.,INK).absolute(14.,12.).fill(c(BG)).px(8.).py(5.).radius(6.))
            .child(label("Preview",12.,550.,INK).absolute(w-78.,12.).fill(c(BG)).px(8.).py(5.).radius(6.));
    }else if let Some(bf)=compare.filter(|_|e.branch_compare_mode==workspace::SPLIT_VIEW && e.viewport[0]>1.){
        let [w,h]=e.viewport;
        let x=(w*e.branch_split_ratio).clamp(2.,(w-2.).max(2.));
        let left=el().key("branch-split-main").absolute(0.,0.).size(x,h).clip_rounded(0.01);
        let right=el().key("branch-split-branch").absolute(x,0.).size(w-x,h).clip_rounded(0.01);
        use_canvas_images(s,&[&e.scene,&bf.scene]);
        stage=stage.child(paint_canvas(s,left,&e.scene,0.,false,s.pack()))
            .child(paint_canvas(s,right,&bf.scene,x,false,branch_pack))
            .child(el().key("branch-split-divider").absolute(x-12.,0.).w(24.).h(h)
              .role("slider").label("Main and branch split").hit().cursor(rune::Cursor::Grab)
              .on_drag(move|s:&mut State,d:&mut Drag,tx|{
                  tx.instant();
                  let e=&mut s.editor;
                  match d.phase{
                      Phase::Down=>e.branch_split_origin=Some(e.branch_split_ratio),
                      Phase::Move=>if let Some(o)=e.branch_split_origin{
                          workspace::set_branch_split_ratio(e,o+d.dx/w.max(1.));
                      },
                      Phase::Up=>e.branch_split_origin=None,
                  }
              })
              .child(el().absolute(11.,0.).w(2.).h_full().fill(c(0x7cc4ff)))
              .child(el().absolute(-4.,h*0.42).size(32.,32.).radius(16.).fill(c(0x16202c))
                  .center().border(1.5,c(0x7cc4ff)).child(label("‹ ›",13.,680.,INK))))
            .child(label("Main",12.,600.,INK).key("branch-chip-main").absolute(14.,12.)
                .fill(c(0x1a1d22).alpha(0.92)).border(1.,c(EDGE)).px(9.).py(5.).radius(6.))
            .child(label("Branch",12.,600.,0x9fd0ff).key("branch-chip-branch").absolute((w-74.).max(x+8.),12.)
                .fill(c(0x16202c).alpha(0.92)).border(1.,c(0x3a6494)).px(9.).py(5.).radius(6.));
    }else{
        let selected_frame = e
            .sel
            .filter(|id| scene.nodes.get(*id).is_some_and(Node::is_frame));
        let [vw, vh] = e.viewport;
        // Zero-rebuild GPU Camera container: artwork lives at LOD scale `render_z` inside a
        // compositor-driven `live_offset` + `live_scale` transform, skipping CPU Bézier
        // re-tessellation and `ElementShader` texture reallocations across pan & zoom gestures.
        let ratio = (z / render_z.max(0.001)).max(0.05);
        let world_cull = camera_cull(art_scene.order.len(), [vw, vh], [px, py], ratio);
        let artwork_ver = workspace::hash_with(|h| {
            use std::hash::Hash;
            s.tab_id.hash(h);
            render_z.to_bits().hash(h);
            e.mono.hash(h);
            selected_frame.hash(h);
            if let Some(bounds) = world_cull {
                true.hash(h);
                for v in bounds {
                    v.to_bits().hash(h);
                }
            } else {
                false.hash(h);
            }
            if std::ptr::eq(art_scene, &e.scene) {
                scene_hash.hash(h);
            } else {
                workspace::hash_scene(art_scene, h);
            }
            if std::ptr::eq(art_pack, s.pack()) {
                pack_hash.hash(h);
            } else {
                workspace::hash_pack(art_pack, h);
            }
        });
        let artwork = rune::memo(format!("stage-artwork-{}", s.tab_id), artwork_ver, || {
            use_canvas_images(s, &[art_scene]);
            paint_canvas_at(s, el().absolute(0., 0.), art_scene, [0., 0.], render_z, world_cull, true, art_pack)
        });
        stage = stage.child(
            el().key(format!("stage-camera-pan-{}", s.tab_id))
                .absolute(0., 0.)
                .live_offset(&e.cam.pan)
                .child(
                    el().key(format!("stage-camera-zoom-{}", s.tab_id))
                        .absolute(0., 0.)
                        .origin(0.0, 0.0)
                        .live_scale(&e.cam.scale)
                        .child(artwork),
                ),
        );
    }
    if let Some(ctx) = &e.slate_context {
        let [bx, by] = at(0.0, 0.0);
        let bw = ctx.size[0] as f32 * z;
        let bh = ctx.size[1] as f32 * z;
        if ctx.opacity > 0.01
            && let Some(pixels) = &ctx.backdrop_pixels
        {
            stage = stage.child(
                el().key("slate-backdrop")
                    .absolute(bx, by)
                    .size(bw.max(1.), bh.max(1.))
                    .pixels_fit(pixels, rune::SurfaceFit::Fill)
                    .opacity(ctx.opacity),
            );
        }
        if ctx.safe_margin_px > 0.5 {
            let m = ctx.safe_margin_px as f32 * z;
            if bw > m * 2. + 4. && bh > m * 2. + 4. {
                stage = stage.child(
                    el().key("slate-safe-area")
                        .absolute(bx + m, by + m)
                        .size(bw - m * 2., bh - m * 2.)
                        .border(1., c(0x47d4a8).alpha(0.7)),
                );
            }
        }
    }
    stage = controls::hover_overlay(stage, e);
    // Prototype mode: O(N + E) connection noodles & ports using HashMap/HashSet lookups.
    if e.page.prototype_mode {
        let mut uid_to_id: HashMap<&str, Id> = HashMap::with_capacity(scene.order.len());
        for &nid in &scene.order {
            if let Some(uid) = scene.nodes[nid].uid.as_deref() {
                uid_to_id.insert(uid, nid);
            }
        }
        let mut seen_links: std::collections::HashSet<(Id, Id)> = std::collections::HashSet::new();
        let mut links: Vec<(Id, Id)> = Vec::new();
        for &nid in &scene.order {
            for tr in &scene.nodes[nid].motion {
                if tr.visible
                    && let Some(tuid) = tr.target_frame_uid.as_deref()
                    && let Some(&dst_id) = uid_to_id.get(tuid)
                    && seen_links.insert((nid, dst_id))
                {
                    links.push((nid, dst_id));
                }
            }
        }
        if let Some(flow) = &e.flow_cache {
            let flow_uid: HashMap<&str, &str> = flow
                .nodes
                .iter()
                .filter_map(|fn_n| Some((fn_n.id.as_str(), fn_n.frame_uid.as_deref()?)))
                .collect();
            for ed in &flow.edges {
                if let (Some(&fu), Some(&tu)) =
                    (flow_uid.get(ed.from.as_str()), flow_uid.get(ed.to.as_str()))
                    && let (Some(&a), Some(&b)) = (uid_to_id.get(fu), uid_to_id.get(tu))
                    && seen_links.insert((a, b))
                {
                    links.push((a, b));
                }
            }
        }
        if !links.is_empty() {
            let mut noodle_shape = Shape::new();
            let mut endpoints: Vec<([f32; 2], [f32; 2])> = Vec::with_capacity(links.len());
            for &(src_id, dst_id) in &links {
                let sb = scene.nodes[src_id].bounds();
                let db = scene.nodes[dst_id].bounds();
                let p1 = at(sb.x1, (sb.y0 + sb.y1) * 0.5);
                let p2 = at(db.x0, (db.y0 + db.y1) * 0.5);
                let mx = (p1[0] + p2[0]) * 0.5;
                let mut bp = kurbo::BezPath::new();
                bp.move_to((f64::from(p1[0]), f64::from(p1[1])));
                bp.curve_to(
                    (f64::from(mx), f64::from(p1[1])),
                    (f64::from(mx), f64::from(p2[1])),
                    (f64::from(p2[0]), f64::from(p2[1])),
                );
                let path = rune::Path::from_svg(&bp.to_svg());
                noodle_shape = noodle_shape.stroke_path(&path, 2.0, LineCap::Round, c(0x63b6ff));
                endpoints.push((p1, p2));
            }
            stage = stage.child(
                rune::canvas(noodle_shape)
                    .key("proto-noodles")
                    .absolute(0., 0.)
                    .size(e.viewport[0].max(1.), e.viewport[1].max(1.))
                    .a11y_hidden(),
            );
            for (ix, ([x1, y1], [x2, y2])) in endpoints.into_iter().enumerate() {
                stage = stage
                    .child(
                        el().key(format!("proto-port-s-{ix}"))
                            .absolute(x1 - 5., y1 - 5.)
                            .size(10., 10.)
                            .radius(5.)
                            .fill(c(0x63b6ff))
                            .border(2., c(INK)),
                    )
                    .child(
                        el().key(format!("proto-port-d-{ix}"))
                            .absolute(x2 - 5., y2 - 5.)
                            .size(10., 10.)
                            .radius(5.)
                            .fill(c(INK))
                            .border(2., c(0x63b6ff)),
                    );
            }
        }
    }
    if e.eyedropper {
        let [cx, cy] = at(e.cursor[0], e.cursor[1]);
        let hex = e.eyedropper_hex.as_deref().unwrap_or("#0f1216");
        let lx = (cx + 16.).clamp(12., (e.viewport[0] - 156.).max(12.));
        let ly = (cy - 36.).clamp(12., (e.viewport[1] - 42.).max(12.));
        stage = stage.child(
            row()
                .key("eyedropper-loupe")
                .absolute(lx, ly)
                .h(30.)
                .px(8.)
                .gap(7.)
                .center_y()
                .radius(15.)
                .fill(c(0x131820).alpha(0.95))
                .border(1.5, c(0x455366))
                .shadow(8., 20., Color::BLACK.alpha(0.45))
                .child(
                    el().size(16., 16.)
                        .radius(8.)
                        .fill(hexc(hex))
                        .border(1.5, c(0xffffff)),
                )
                .child(mono(hex.to_ascii_uppercase(), 11., INK)),
        );
    }
    let mut proto_pop = None;
    if let (Some(play_idx), Some(scene)) = (e.page.proto_playing, &e.page.proto_scene) {
        let frames = crate::prototype::ordered_frames(scene);
        if !frames.is_empty() {
            let cur = play_idx.min(frames.len() - 1);
            let total = frames.len();
            let active_fid = frames[cur];
            let cur_title = scene.nodes[active_fid].label().to_owned();
            let fb = scene.nodes[active_fid].bounds();
            let aspect = (fb.height() / fb.width().max(1.0)).clamp(0.45, 2.35) as f32;
            let max_screen_h = (e.viewport[1] - 180.).clamp(220., 490.);
            let screen_w = (max_screen_h / aspect).clamp(240., 336.);
            let screen_h = (screen_w * aspect).min(max_screen_h);
            let pop_w = (screen_w + 20.).max(300.);
            let drawer_h = if e.page.proto_vars_open && !e.page.proto_vars.is_empty() {
                22. + (e.page.proto_vars.len() as f32 * 29.).min(196.)
            } else {
                0.
            };
            let pop_h = screen_h + 116. + drawer_h;
            let default_x = (e.viewport[0] - pop_w - 18.).max(14.);
            let default_y = 18.0_f32;
            let [raw_x, raw_y] = e.page.proto_pos.unwrap_or([default_x, default_y]);
            let pop_x = raw_x.clamp(12., (e.viewport[0] - pop_w - 12.).max(12.));
            let pop_y = raw_y.clamp(12., (e.viewport[1] - pop_h - 12.).max(12.));

            // Render live active screen with full visibility, opacity, stroke, gradient & shader fidelity.
            let pack = s.pack();
            let (scale, ox, oy) = proto_fit(&fb, screen_w, screen_h);
            let mut screen_el = el()
                .key("proto-preview-screen")
                .size(screen_w, screen_h)
                .radius(10.)
                .clip_rounded(10.)
                .fill(proto_backdrop(scene, active_fid, pack))
                .border(1., c(0x324056));
            if let Some(slide) = e.page.proto_slide.as_ref().filter(|p| p.scene.nodes.contains_key(p.from)) {
                let page = |key: &str, scene: &Scene, fid: Id, x: f32| {
                    let sheet = el()
                        .key(key)
                        .absolute(x * screen_w, 0.)
                        .size(screen_w, screen_h)
                        .clip_rounded(0.)
                        .fill(proto_backdrop(scene, fid, pack));
                    proto_screen(sheet, scene, fid, screen_w, screen_h, pack)
                };
                let last = |x| page("proto-slide-last", &slide.scene, slide.from, x);
                let next = |x| page("proto-slide-next", scene, active_fid, x);
                screen_el = if slide.back {
                    screen_el.child(next(0.)).child(last(slide.k))
                } else {
                    screen_el.child(last(0.)).child(next(1. - slide.k))
                };
            } else {
                screen_el = proto_screen(screen_el, scene, active_fid, screen_w, screen_h, pack);
            }
            // Click-through overlay mapping pop-up local coords directly to frame world coords!
            let fb_x0 = fb.x0;
            let fb_y0 = fb.y0;
            screen_el = screen_el.child(
                el().key("proto-preview-hit")
                    .absolute(0., 0.)
                    .size(screen_w, screen_h)
                    .hit()
                    .cursor(rune::Cursor::Pointer)
                    .on_drag(move |s: &mut State, d: &mut Drag, tx| {
                        if d.phase != Phase::Down {
                            return;
                        }
                        tx.instant();
                        let wx = fb_x0 + (d.x as f64 - ox) / scale;
                        let wy = fb_y0 + (d.y as f64 - oy) / scale;
                        // Find topmost visible layer under (wx, wy) belonging to active_fid
                        let Some(scene) = &s.editor.page.proto_scene else { return };
                        let hit_id = scene
                            .order
                            .iter()
                            .rev()
                            .copied()
                            .find(|&nid| {
                                let nd = &scene.nodes[nid];
                                if nd.hidden || nd.opacity <= 0.001 {
                                    return false;
                                }
                                let mut cur_id = Some(nid);
                                let mut in_frame = false;
                                for _ in 0..16 {
                                    let Some(cid) = cur_id else { break };
                                    if cid == active_fid {
                                        in_frame = true;
                                        break;
                                    }
                                    cur_id = scene.nodes.get(cid).and_then(|x| x.parent);
                                }
                                in_frame && nd.bounds().contains((wx, wy))
                            });
                        let Some(hit_id) = hit_id else {
                            return;
                        };
                        inspector::proto_tap(s, hit_id);
                        tx.wake_after(Duration::ZERO);
                    }),
            );

            let var_count = e.page.proto_vars.len();
            let vars_open = e.page.proto_vars_open && var_count > 0;
            let mut vars_drawer = col().key("proto-vars-drawer").w_full().gap(3.);
            if vars_open {
                let hotspots = inspector::proto_hotspot_count(scene, active_fid);
                vars_drawer = vars_drawer.child(
                    row()
                        .w_full()
                        .center_y()
                        .child(label("Variables", 11., 640., DIM).grow(1.))
                        .child(mono(
                            format!("{hotspots} hotspot{} on this screen", plural(hotspots)),
                            10.,
                            if hotspots == 0 { 0xf5b942 } else { 0x9fd0ff },
                        )),
                );
                let mut rows = col().w_full().gap(3.).max_h(196.).scroll(ScrollSpec::default());
                for (ix, (k, v)) in e.page.proto_vars.iter().enumerate() {
                    let changed = e.page.proto_changed_vars.iter().any(|c| c == k);
                    let shown = crate::prototype::value_to_display(v);
                    let value = if let serde_json::Value::Bool(b) = v {
                        let key = k.clone();
                        row()
                            .key(format!("proto-var-toggle-{ix}"))
                            .h(20.)
                            .px(8.)
                            .center()
                            .radius(10.)
                            .fill(c(if *b { 0x1d4a36 } else { 0x2a2f38 }))
                            .border(1., c(if *b { 0x3ef2a8 } else { 0x4a5262 }).alpha(0.7))
                            .hover(c(if *b { 0x235a42 } else { 0x343a45 }))
                            .hit()
                            .cursor(rune::Cursor::Pointer)
                            .role("switch")
                            .label(format!("Toggle {k}"))
                            .focusable(true)
                            .on_press(move |s: &mut State| inspector::toggle_proto_var(s, &key))
                            .child(mono(shown, 10., if *b { 0xaef7d5 } else { 0xc4cad4 }))
                    } else {
                        row().child(mono(shown, 10., 0x9fd0ff).max_w(140.).truncate())
                    };
                    rows = rows.child(
                        row()
                            .key(format!("proto-var-row-{ix}"))
                            .w_full()
                            .h(26.)
                            .px(7.)
                            .gap(6.)
                            .center_y()
                            .radius(6.)
                            .fill(c(if changed { 0x2b3a18 } else { 0x151b26 }))
                            .border(1., c(if changed { 0xc8e65a } else { 0x243246 }).alpha(if changed { 0.8 } else { 1. }))
                            .children(changed.then(|| el().size(5., 5.).radius(3.).fill(c(0xc8e65a))))
                            .child(mono(k.as_str(), 10.5, if changed { 0xeaf7b0 } else { INK }).grow(1.).min_w(0.).truncate())
                            .child(value),
                    );
                }
                vars_drawer = vars_drawer.child(rows);
            }

            let mut pop = col()
                .key("proto-preview-popover")
                .absolute(pop_x, pop_y)
                .w(pop_w)
                .padding(10.)
                .gap(8.)
                .radius(14.)
                .fill(Color::srgb_u8(16, 21, 32).alpha(0.96))
                .border(1., c(0x3a6494))
                .shadow(14., 36., Color::BLACK.alpha(0.58))
                .hit()
                .child(
                    row()
                        .key("proto-preview-header")
                        .w_full()
                        .h(28.)
                        .gap(6.)
                        .center_y()
                        .cursor(rune::Cursor::Grab)
                        .on_drag(move |s: &mut State, d: &mut Drag, tx| {
                            tx.instant();
                            match d.phase {
                                Phase::Down => {
                                    s.editor.page.proto_drag_origin = Some([pop_x, pop_y]);
                                }
                                Phase::Move => {
                                    if let Some([ox0, oy0]) = s.editor.page.proto_drag_origin {
                                        s.editor.page.proto_pos = Some([ox0 + d.dx, oy0 + d.dy]);
                                    }
                                }
                                Phase::Up => {
                                    s.editor.page.proto_drag_origin = None;
                                }
                            }
                        })
                        .child(el().size(7., 7.).radius(4.).fill(c(0x3ef2a8)))
                        .child(
                            label(format!("{cur_title} · {}/{total}", cur + 1), 12., 620., INK)
                                .grow(1.)
                                .min_w(0.)
                                .truncate(),
                        )
                        .children((var_count > 0).then(|| {
                            button(
                                "proto-vars-toggle",
                                &format!("Vars ({var_count})"),
                                if vars_open { Kind::Primary } else { Kind::Plain },
                                true,
                                |s| s.editor.page.proto_vars_open = !s.editor.page.proto_vars_open,
                            )
                            .h(24.)
                            .px(7.)
                        }))
                        .child(
                            action("proto-play-prev", "◀", |_| {})
                                .on_press(|s: &mut State, tx: &mut Tx| {
                                    tx.instant();
                                    inspector::step_prototype(s, -1);
                                    tx.wake_after(Duration::ZERO);
                                })
                                .w(24.)
                                .h(24.)
                                .px(0.),
                        )
                        .child(
                            action("proto-play-next", "▶", |_| {})
                                .on_press(|s: &mut State, tx: &mut Tx| {
                                    tx.instant();
                                    inspector::step_prototype(s, 1);
                                    tx.wake_after(Duration::ZERO);
                                })
                                .w(24.)
                                .h(24.)
                                .px(0.),
                        )
                        .child(action("proto-pop-reset", "Reset", inspector::reset_prototype).h(24.).px(7.))
                        .child(
                            action("proto-play-stop", "✕", inspector::stop_prototype)
                                .w(24.)
                                .h(24.)
                                .px(0.),
                        ),
                )
                .child(screen_el);
            if let Some((ref msg, is_err)) = e.page.proto_notice {
                pop = pop.child(
                    row()
                        .w_full()
                        .px(8.)
                        .py(4.)
                        .radius(6.)
                        .fill(c(if is_err { 0x3b1d24 } else { 0x173529 }))
                        .border(1., c(if is_err { 0x8f3a4a } else { 0x2e7d5a }))
                        .child(
                            label(msg.as_str(), 10.5, 560., if is_err { 0xffb3bc } else { 0xaef7d5 })
                                .truncate(),
                        ),
                );
            }
            if vars_open {
                pop = pop.child(vars_drawer);
            }
            proto_pop = Some(pop);
        }
    }
    if let Some(id) = e.sel {
        let r = controls::bounds(scene, &e.selection()).unwrap_or_else(|| scene.nodes[id].bounds());
        let [x, y] = at(r.x0, r.y0);
        let w = r.width() as f32 * z;
        let h = r.height() as f32 * z;
        let live_manip = e.hover_preview.is_some()
            || e.nav.color_wheel
            || e.nav.radius_drag.is_some()
            || e.nav.horizon.light_handle;
        let sel_node = &scene.nodes[id];
        let is_comp_sel = sel_node.instance.is_some();
        let is_master_sel = sel_node.instance.as_ref().is_some_and(|inst| {
            scene.order.iter().find(|&&oid| {
                scene
                    .nodes
                    .get(oid)
                    .and_then(|on| on.instance.as_ref())
                    .is_some_and(|oi| oi.component_id == inst.component_id)
            }) == Some(&id)
        });
        let border_col = if live_manip {
            0xff5934
        } else if sel_node.winner {
            0xf5c451
        } else if is_master_sel {
            0x9b72ff
        } else if is_comp_sel {
            0xb594ff
        } else if sel_node.explore {
            0xff9f68
        } else {
            0x659fff
        };
        let outline = el()
            .absolute(x - 1., y - 1.)
            .size(w + 2., h + 2.)
            .border(if live_manip || is_comp_sel { 1.5 } else { 1. }, c(border_col));
        if e.points {
            for (idx, p) in anchors(&scene.nodes[id].path()).take(2048) {
                let [a, b] = at(p.x, p.y);
                let active = e.sel_anchor == Some(idx);
                let sz = if active { 10. } else { 8. };
                stage = stage.child(
                    el().absolute(a - sz * 0.5, b - sz * 0.5)
                        .size(sz, sz)
                        .radius(sz * 0.5)
                        .fill(c(if active { 0xff5934 } else { INK }))
                        .border(2., c(if active { 0xffffff } else { 0x4275fa })),
                );
            }
        } else {
            if live_manip {
                // Soft layered luminous glow indicator around the selected object during live preview.
                stage = stage
                    .child(
                        el().key("preview-glow-outer")
                            .absolute(x - 6., y - 6.)
                            .size(w + 12., h + 12.)
                            .radius(6.)
                            .border(4., c(0xff5934).alpha(0.22)),
                    )
                    .child(
                        el().key("preview-glow-mid")
                            .absolute(x - 3., y - 3.)
                            .size(w + 6., h + 6.)
                            .radius(3.)
                            .border(2., c(0xff7d5c).alpha(0.55)),
                    );
                if let Some(pv) = &e.hover_preview {
                    stage = stage.child(
                        el().key("preview-glow-badge")
                            .absolute(x.max(8.), (y - 26.).max(8.))
                            .h(20.)
                            .px(7.)
                            .radius(6.)
                            .fill(c(0x13182a).alpha(0.92))
                            .border(1., c(0xff5934).alpha(0.85))
                            .center_y()
                            .child(mono(pv.badge_label(), 10., 0xf7f5ef)),
                    );
                }
            }
            if e.nav.resize.is_none()
                && e.nav.radius_drag.is_none()
                && let Some(inst) = &sel_node.instance
                && let Some(def) = crate::components::find_component(scene, &inst.component_id)
                && let Some(enum_prop) = def
                    .props
                    .iter()
                    .find(|p| matches!(p.kind, crate::components::PropKind::Enum { .. }) && p.name == "state")
                    .or_else(|| {
                        def.props
                            .iter()
                            .find(|p| matches!(p.kind, crate::components::PropKind::Enum { .. }))
                    })
                && let crate::components::PropKind::Enum { options } = &enum_prop.kind
                && options.len() > 1
            {
                let prop_name = enum_prop.name.clone();
                let current_val = inst
                    .props
                    .get(&prop_name)
                    .and_then(|v| v.as_str())
                    .or_else(|| enum_prop.default.as_str())
                    .unwrap_or("")
                    .to_owned();
                let mut vbar = row()
                    .key("variant-canvas-pill")
                    .absolute(x, (y - 34.).max(8.))
                    .h(26.)
                    .px(6.)
                    .gap(4.)
                    .center_y()
                    .radius(6.)
                    .fill(c(0x1f192c))
                    .border(1., c(0x7c5cc4))
                    .child(chrome::glyph_sized(chrome::COMPONENTS, 0xc7afff, 12.));
                for (ix, opt) in options.iter().take(6).enumerate() {
                    let on = current_val == *opt;
                    let pn = prop_name.clone();
                    let ov = opt.clone();
                    vbar = vbar.child(compact_btn(
                        format!("cv-var-{ix}"),
                        opt,
                        if on { Kind::Selected } else { Kind::Plain },
                        true,
                        move |s| {
                            controls::set_component_prop_action(
                                s,
                                id,
                                pn.clone(),
                                crate::components::PropValue::Text(ov.clone()),
                            );
                        },
                    ));
                }
                stage = stage.child(vbar);
            }
            if e.nav.resize.is_none()
                && e.nav.radius_drag.is_none()
                && let Some(gs) = &sel_node.gen_stack
                && !gs.versions.is_empty()
            {
                let total = gs.versions.len();
                let cur = gs.active_index.min(total.saturating_sub(1));
                let can_back = total > 1 && cur > 0;
                let can_next = total > 1 && cur + 1 < total;
                let mut bar = row()
                    .key("gen-canvas-pill")
                    .absolute(x, y + h + 8.)
                    .h(26.)
                    .px(6.)
                    .gap(5.)
                    .center_y()
                    .radius(6.)
                    .fill(c(0x161b24))
                    .border(1., c(0x3b4d68))
                    .child(
                        compact_btn("gen-cv-back", "Prev", Kind::Plain, can_back, |s| {
                            s.editor.edit(|node| {
                                node.step_gen_version(-1);
                            });
                        })
                        .h(20.)
                        .px(5.),
                    )
                    .child(mono(
                        format!("{} · v{}/{}", gs.provider.label(), cur + 1, total),
                        11.,
                        INK,
                    ))
                    .child(
                        compact_btn("gen-cv-next", "Next", Kind::Plain, can_next, |s| {
                            s.editor.edit(|node| {
                                node.step_gen_version(1);
                            });
                        })
                        .h(20.)
                        .px(5.),
                    );
                if gs.kept {
                    bar = bar.child(mono("Kept", 10.5, 0x6ce5b1));
                }
                stage = stage.child(bar);
            }
            stage = stage.child(outline);
            // Quiet `# <Frame Name>` canvas badge above top-left corner of a single selected Frame
            // (draggable to move the frame directly, Figma-style).
            if !e.ask
                && !e.nav.help
                && e.extra.is_empty()
                && let Some(node) = scene.nodes.get(id)
                && node.is_frame()
            {
                let frame_label = format!("# {}", node.label());
                let pill_y = (y - 24.).max(4.);
                stage = stage.child(
                    row()
                        .key("frame-name-badge")
                        .absolute(x, pill_y)
                        .h(20.)
                        .px(7.)
                        .center_y()
                        .radius(5.)
                        .fill(c(0x162231).alpha(0.92))
                        .border(1., c(BLUE).alpha(0.55))
                        .hit()
                        .cursor(rune::Cursor::Grab)
                        .on_drag(move |s: &mut State, d: &mut Drag, tx| {
                            tx.instant();
                            if d.phase == Phase::Down {
                                s.editor.begin_frame_drag(id);
                            } else {
                                s.editor.drag(d);
                            }
                            if let Some(err) = s.editor.nav.error.take() {
                                report(s, Err(err));
                            }
                        })
                        .child(label(frame_label, 11., 580., 0xcbe3ff)),
                );
            }
            if !e.ask
                && !e.nav.help
                && matches!(
                    e.nav.tool,
                    controls::Tool::Move | controls::Tool::Direct | controls::Tool::Scale
                )
                && !e.nav.space
            {
                // Interactive on-canvas corner radius handle for single unlocked rectangular/frame selection.
                if e.extra.is_empty()
                    && w >= 48.
                    && h >= 48.
                    && let Some(node) = scene.nodes.get(id)
                    && node.supports_corner_radius()
                    && !e.is_locked(id)
                {
                    let cur_r = (node.corner_radius.unwrap_or(0.0) * node.scale.abs()) as f32;
                    let inset = (cur_r * z).clamp(13., (w.min(h) * 0.35).max(13.));
                    let rx = x + inset;
                    let ry = y + inset;
                    stage = stage.child(
                        el().key("radius-handle")
                            .role("slider")
                            .label("Corner radius")
                            .absolute(rx - 7., ry - 7.)
                            .size(14., 14.)
                            .hit()
                            .cursor(rune::Cursor::ResizeNwse)
                            .on_drag(move |s: &mut State, d: &mut Drag, tx| {
                                tx.instant();
                                s.editor.radius_handle_drag(id, d);
                                if let Some(err) = s.editor.nav.error.take() {
                                    report(s, Err(err));
                                }
                            })
                            .child(
                                el().absolute(3., 3.)
                                    .size(8., 8.)
                                    .radius(4.)
                                    .fill(c(0x162436))
                                    .border(1.5, c(BLUE)),
                            ),
                    );
                }
                use controls::Handle::*;
                let handles = [
                    (Nw, "resize-nw", x, y, true),
                    (N, "resize-n", x + w * 0.5, y, false),
                    (Ne, "resize-ne", x + w, y, true),
                    (E, "resize-e", x + w, y + h * 0.5, false),
                    (Se, "resize-se", x + w, y + h, true),
                    (S, "resize-s", x + w * 0.5, y + h, false),
                    (Sw, "resize-sw", x, y + h, true),
                    (W, "resize-w", x, y + h * 0.5, false),
                ];
                for (handle, key, hx, hy, corner) in handles {
                    if !corner && (w < 28. || h < 28.) {
                        continue;
                    }
                    let vis = if corner { 8. } else { 6. };
                    let hit = 14.;
                    let pad = (hit - vis) * 0.5;
                    stage = stage.child(
                        el().key(key)
                            .role("slider")
                            .label(key)
                            .absolute(hx - hit * 0.5, hy - hit * 0.5)
                            .size(hit, hit)
                            .hit()
                            .cursor(handle.cursor())
                            .on_drag(move |s: &mut State, d: &mut Drag, tx| {
                                tx.instant();
                                s.editor.resize_handle_drag(handle, d, &s.doc.pack);
                                if let Some(err) = s.editor.nav.error.take() {
                                    report(s, Err(err));
                                }
                            })
                            .child(
                                el().absolute(pad, pad)
                                    .size(vis, vis)
                                    .radius(if corner { 1.5 } else { 3. })
                                    .fill(c(INK))
                                    .border(1.25, c(0x4789f0)),
                            ),
                    );
                }
            }
            if let Some(rd) = &e.nav.radius_drag {
                stage = stage.child(
                    mono(format!("R {:.0}", rd.current), 12., INK)
                        .absolute(x, (y + h + 8.).min((e.viewport[1] - 32.).max(8.)))
                        .fill(c(0x175eac))
                        .px(7.)
                        .py(3.)
                        .radius(4.),
                );
            }
            if let Some(rd) = &e.nav.resize {
                let is_group = matches!(e.current(), Some(controls::Target::Group(_)));
                let has_frame = rd
                    .ids
                    .iter()
                    .any(|&rid| rd.orig_scene.nodes.get(rid).is_some_and(Node::is_frame));
                let hint = if e.nav.tool == controls::Tool::Scale || is_group {
                    Some("Scaling contents")
                } else if has_frame {
                    Some("Frame bounds · K to scale contents")
                } else {
                    None
                };
                let mut pill = row()
                    .key("resize-pill")
                    .absolute(x, (y + h + 8.).min((e.viewport[1] - 32.).max(8.)))
                    .gap(6.)
                    .center_y()
                    .child(
                        mono(
                            format!("{:.0} × {:.0}", rd.current.width(), rd.current.height()),
                            12.,
                            INK,
                        )
                        .fill(c(0x175eac))
                        .px(7.)
                        .py(3.)
                        .radius(4.),
                    );
                if let Some(hint_text) = hint {
                    pill = pill.child(
                        label(hint_text, 11., 500., 0xcbe3ff)
                            .fill(c(0x162231).alpha(0.92))
                            .border(1., c(BLUE).alpha(0.45))
                            .px(7.)
                            .py(3.)
                            .radius(4.),
                    );
                }
                stage = stage.child(pill);
            }
        }
    }
    if let Some((a, b, _)) = e.nav.marquee {
        let rect = kurbo::Rect::from_points(a, b);
        let [mx, my] = at(rect.x0, rect.y0);
        let mw = (rect.width() as f32 * z).max(1.);
        let mh = (rect.height() as f32 * z).max(1.);
        stage = stage.child(
            el().key("marquee-box")
                .absolute(mx, my)
                .size(mw, mh)
                .fill(c(BLUE).alpha(0.14))
                .border(1.25, c(BLUE))
                .border_dash(5.0, 4.0)
                .looping(rune::LoopSpec::dash_phase(1.1)),
        );
    }
    for guide in &e.nav.guides {
        if guide.vertical {
            let [gx, y0] = at(guide.coord, guide.from);
            let [_, y1] = at(guide.coord, guide.to);
            stage = stage.child(
                el().absolute(gx, y0.min(y1))
                    .size(1., (y1 - y0).abs().max(1.))
                    .fill(c(0xff6b4a)),
            );
        } else {
            let [x0, gy] = at(guide.from, guide.coord);
            let [x1, _] = at(guide.to, guide.coord);
            stage = stage.child(
                el().absolute(x0.min(x1), gy)
                    .size((x1 - x0).abs().max(1.), 1.)
                    .fill(c(0xff6b4a)),
            );
        }
    }
    // Alt-hover distance measurement guides between selection and hovered target (or parent frame).
    if e.nav.alt_down
        && !e.ask
        && !e.nav.help
        && e.drag.is_none()
        && e.nav.resize.is_none()
        && e.nav.radius_drag.is_none()
        && let Some(sel_id) = e.sel
        && let Some(sel_rect) = controls::bounds(scene, &e.selection())
    {
        let target_rect = e
            .nav
            .hover_target()
            .and_then(|t| match t {
                controls::Target::Layer(hid) if !e.selection().contains(hid) => {
                    scene.nodes.get(*hid).map(Node::bounds)
                }
                controls::Target::Group(g) => {
                    let members = scene.group_members(g);
                    if members.iter().any(|m| e.selection().contains(m)) {
                        None
                    } else {
                        controls::bounds(scene, &members)
                    }
                }
                _ => None,
            })
            .or_else(|| {
                scene
                    .nodes
                    .get(sel_id)
                    .and_then(|n| n.parent)
                    .and_then(|pid| scene.nodes.get(pid))
                    .map(Node::bounds)
            });
        if let Some(tr) = target_rect {
            for m in controls::measure_guides(sel_rect, tr) {
                let [mx0, my0] = at(m.x0, m.y0);
                let [mx1, my1] = at(m.x1, m.y1);
                let lx = mx0.min(mx1);
                let ly = my0.min(my1);
                let lw = (mx1 - mx0).abs().max(1.);
                let lh = (my1 - my0).abs().max(1.);
                stage = stage.child(
                    el().absolute(lx, ly)
                        .size(lw, lh)
                        .fill(c(0xff5a5f)),
                );
                let pill_x = lx + lw * 0.5 - 14.;
                let pill_y = ly + lh * 0.5 - 9.;
                stage = stage.child(
                    mono(format!("{:.0}", m.distance.round()), 10., INK)
                        .absolute(pill_x, pill_y)
                        .px(4.)
                        .py(1.5)
                        .radius(3.)
                        .fill(c(0xff5a5f)),
                );
            }
        }
    }
    if let Some(ctx) = &e.slate_context {
        let pct = (ctx.opacity * 100.).round() as u32;
        let tc = ctx
            .playhead_ms
            .map(|ms| format!(" {:.1}s", ms as f64 / 1000.0))
            .unwrap_or_default();
        let text = if pct == 0 {
            format!("Slate{tc} · Off")
        } else {
            format!("Slate{tc} · {pct}%")
        };
        stage = stage.child(
            button(
                "slate-backdrop-toggle",
                &text,
                if pct > 0 { Kind::Selected } else { Kind::Plain },
                true,
                |s| {
                    if let Some(ctx) = s.editor.slate_context.as_mut() {
                        ctx.opacity = if ctx.opacity < 0.05 {
                            0.35
                        } else if ctx.opacity < 0.55 {
                            0.75
                        } else if ctx.opacity < 0.90 {
                            1.0
                        } else {
                            0.0
                        };
                    }
                },
            )
            .absolute((e.viewport[0] - 182.).max(8.), 12.)
            .h(28.)
            .px(10.),
        );
    }
    if e.selection_name().is_none() {
        for id in &e.extra {
            if let Some(n) = e.scene.nodes.get(*id) {
                let r = n.bounds();
                let [x, y] = at(r.x0, r.y0);
                stage = stage.child(
                    el().absolute(x, y)
                        .size(r.width() as f32 * z, r.height() as f32 * z)
                        .border(1., c(0x659fff)),
                );
            }
        }
    }
    if let Some(key_id) = e.active_key_object()
        && let Some(n) = scene.nodes.get(key_id)
    {
        let r = n.bounds();
        let [kx, ky] = at(r.x0, r.y0);
        let kw = (r.width() as f32 * z).max(2.);
        let kh = (r.height() as f32 * z).max(2.);
        stage = stage
            .child(
                el().key("key-object-outline")
                    .absolute(kx - 2., ky - 2.)
                    .size(kw + 4., kh + 4.)
                    .border(2.5, c(0x38bdf8)),
            )
            .child(
                el().key("key-object-inner")
                    .absolute(kx + 1.5, ky + 1.5)
                    .size((kw - 3.).max(1.), (kh - 3.).max(1.))
                    .border(1., c(0xe0f2fe).alpha(0.75)),
            );
    }
    for (name, x, y) in &e.peers {
        let [x, y] = at(*x, *y);
        stage = stage.child(
            label(
                if name == "agent" {
                    "↖ Assistant"
                } else {
                    "↖ Collaborator"
                },
                12.,
                550.,
                INK,
            )
            .absolute(x, y)
            .px(7.)
            .py(4.)
            .fill(c(0x5648ce))
            .radius(5.),
        );
    }
    if std::ptr::eq(scene, &e.scene) && !e.page.prototype_mode && e.preview.is_none() {
        // The event sampler owns position and alpha. Rune's automatic reflow
        // would otherwise spring even a snap between unrelated frames.
        let overlay = el()
            .key("external-agent-overlay")
            .absolute(0., 0.)
            .size(e.viewport[0], e.viewport[1])
            .instant_changes()
            .motion(Spring::NONE)
            .transition(rune::Transition::none());
        stage = stage.child(render_external_cursors(s, overlay, &at, z));
    }
    if let Some([x, y]) = e.agent {
        let [x, y] = at(x, y);
        stage = stage.child(
            label("↖  Local assistant", 12., 600., BG)
                .absolute(x, y)
                .fill(c(0x9be5b1))
                .px(8.)
                .py(5.)
                .radius(6.),
        );
    }
    if let Some(result) = &preview && !e.pending.as_ref().is_some_and(|p|p.on_device()) {
        let (message, color) = match result {
            Ok(_) => ("Agent preview · Apply or cancel", INK),
            Err(err) => (err.as_str(), FAIL),
        };
        stage = stage.child(
            label(message, 13., 550., color)
                .absolute(12., 12.)
                .fill(c(BG))
                .px(10.)
                .py(6.)
                .radius(6.),
        );
    }
    stage=super::agent::badge(s,stage,preview.as_ref().and_then(|result|result.as_ref().err()).map(String::as_str));
    if e.ask && !e.pending.as_ref().is_some_and(|p|p.on_device()) {
        let [x, y] = if let Some(id) = e.sel {
            let r = e.scene.nodes[id].bounds();
            at(r.x0, r.y1)
        } else {
            at(e.prompt_at[0], e.prompt_at[1])
        };
        if e.sel.is_none() {
            stage = stage.child(
                el().absolute(x - 4., y - 4.)
                    .size(8., 8.)
                    .radius(4.)
                    .fill(c(0x77acff))
                    .border(1., c(INK)),
            )
        }
        stage = stage.child(
            col()
                .key("prompt")
                .absolute(
                    x.clamp(12., (e.viewport[0] - 345.).max(12.)),
                    (y + 16.).clamp(14., (e.viewport[1] - 278.).max(14.)),
                )
                .w(330.)
                .px(12.)
                .py(12.)
                .gap(8.)
                .fill(c(PANEL))
                .radius(12.)
                .border(1., c(EDGE))
                .child(
                    label(
                        if e.scope.is_empty() {
                            "New shape at cursor".into()
                        } else {
                            let count = e
                                .pending
                                .as_ref()
                                .map(|r| r.target_count())
                                .unwrap_or_else(|| e.scene.scope(&e.scope).len());
                            let names = e
                                .scope
                                .iter()
                                .filter_map(|id| e.scene.nodes.get(*id))
                                .map(|n| n.label())
                                .collect::<Vec<_>>()
                                .join(", ");
                            if count > 1 {
                                format!("{count} layers · {names}")
                            } else {
                                format!("Only · {names}")
                            }
                        },
                        12.,
                        550.,
                        DIM,
                    )
                    .truncate(),
                )
                .child(
                    row()
                        .gap(6.)
                        .child(
                            rune::text_input(&e.prompt, TextStyle::new(14., 450.))
                                .key("input")
                                .label("Local command or agent request")
                                .single_line()
                                .grow(1.)
                                .min_w(0.)
                                .h(36.)
                                .py(9.)
                                .px(8.)
                                .radius(6.)
                                .fill(c(RAISED))
                                .color(c(INK))
                                .placeholder("Add a circle or duplicate", c(DIM))
                                .on_edit(|s: &mut State| &mut s.editor.prompt)
                                .on_submit(|s: &mut State, _| command(s)),
                        )
                        .child(
                            button("do", "Run", Kind::Plain, e.pending.is_none(), command).px(10.),
                        ),
                )
                .child(if let Some(p) = &e.pending {
                    let err = preview.as_ref().and_then(|result| result.as_ref().err());
                    col()
                        .gap(6.)
                        .child(
                            label(
                                if let Some(err) = err {
                                    err.clone()
                                } else if p.auto_apply() {
                                    "Waiting · Apply on reply".into()
                                } else {
                                    p.title()
                                },
                                12.,
                                500.,
                                if err.is_some() { FAIL } else { INK },
                            )
                            .w(302.),
                        )
                        .child(
                            row()
                                .gap(6.)
                                .children(preview.as_ref().is_some_and(Result::is_ok).then(|| {
                                    button(
                                        "accept",
                                        "Apply",
                                        Kind::Primary,
                                        true,
                                        super::agent::apply,
                                    )
                                }))
                                .children(p.can_reselect(s).then(|| {
                                    button(
                                        "reselect",
                                        "Reselect targets",
                                        Kind::Plain,
                                        true,
                                        super::agent::reselect,
                                    )
                                }))
                                .child(action("cancel", "Cancel", super::agent::cancel)),
                        )
                } else if e.scope != e.selection() {
                    button(
                        "retarget",
                        "Use current selection",
                        Kind::Plain,
                        true,
                        |s| {
                            let e = &mut s.editor;
                            e.scope = e.selection();
                            e.prompt_at = e.cursor;
                            e.auto_apply = !e.scope.is_empty();
                            e.try_copy = false;
                        },
                    )
                } else if e.scope.is_empty() {
                    label("Run adds a shape at the marked position.", 12., 450., DIM)
                } else {
                    row()
                        .gap(6.)
                        .child(
                            button(
                                "auto",
                                if e.try_copy {
                                    "Try a copy"
                                } else if e.auto_apply {
                                    "Apply with Undo"
                                } else {
                                    "Preview first"
                                },
                                if e.auto_apply {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                |s| {
                                    let e = &mut s.editor;
                                    (e.auto_apply, e.try_copy) = match (e.auto_apply, e.try_copy) {
                                        (_, true) => (false, false),
                                        (true, _) => (true, true),
                                        _ => (true, false),
                                    };
                                },
                            )
                            .px(8.)
                            .grow(1.),
                        )
                        .child(
                            button(
                                "invite",
                                "Ask local agent",
                                Kind::Primary,
                                !e.prompt.text.trim().is_empty(),
                                super::agent::invite,
                            )
                            .px(10.),
                        )
                }),
        );
    }
    stage = pen::overlay(stage, e);
    stage = type_tool::overlay(stage, e);
    stage = horizon::overlay(stage, s);
    if e.xray_lint && !e.nav.help {
        let live_report;
        let report = match e.audit_report.as_ref() {
            Some(r) => r,
            None => {
                live_report = crate::lint::check_with_options(
                    &e.scene,
                    s.pack(),
                    &e.lint_options(s.pack(), true),
                );
                &live_report
            }
        };
        let mut badged_nodes = std::collections::HashSet::new();
        for f in &report.findings {
            let Some(id) = f.primary else {
                continue;
            };
            let Some(node) = e.scene.nodes.get(id) else {
                continue;
            };
            let r = node.bounds();
            let [x, y] = at(r.x0, r.y0);
            let rw = (r.width() as f32 * z).max(4.);
            let rh = (r.height() as f32 * z).max(4.);
            let is_err = f.severity == crate::lint::Severity::Error;
            let accent = if is_err { 0xff5a5f } else { 0xf5b942 };
            stage = stage.child(
                el().absolute(x - 2., y - 2.)
                    .size(rw + 4., rh + 4.)
                    .border(2., c(accent))
                    .fill(c(accent).alpha(0.09))
                    .radius(4.),
            );
            if badged_nodes.insert(id) {
                let bx = x.clamp(6., (e.viewport[0] - 120.).max(6.));
                let by = if y > 24. { y - 22. } else { y + rh + 4. };
                let badge_text = f.short_badge();
                let mut badge = mono(badge_text, 10., if is_err { INK } else { 0x1a1508 })
                    .absolute(bx, by)
                    .px(6.)
                    .py(2.)
                    .radius(4.)
                    .fill(c(accent));
                if is_err && !crate::view::chrome::reduced(s) {
                    badge = badge.looping(rune::LoopSpec::opacity(1.8, 0.0, 0.78, 1.0));
                }
                stage = stage.child(badge);
            }
        }
        // Subtle WIP & 3% break markers while X-Ray is on (O(F_draft) precomputed in Report).
        for &(id, kind) in &report.draft_frames {
            let Some(node) = e.scene.nodes.get(id) else {
                continue;
            };
            let r = node.bounds();
            let [x, y] = at(r.x0, r.y0);
            let rw = (r.width() as f32 * z).max(4.);
            let rh = (r.height() as f32 * z).max(4.);
            let tag = match kind {
                crate::lint::DraftKind::Explicit => "WIP",
                crate::lint::DraftKind::Inferred => "WIP (auto)",
            };
            let tag_w = tag.len() as f32 * 6.4 + 12.;
            let tag_x = (x + rw - tag_w).max(x + 6.);
            stage = stage
                .child(
                    el().absolute(x, y)
                        .size(rw, rh)
                        .border(1.5, c(0x8c96a5).alpha(0.65))
                        .border_dash(6.0, 4.0)
                        .radius(4.),
                )
                .child(
                    mono(tag, 10., 0xd6dce6)
                        .absolute(tag_x, (y - 22.).max(6.))
                        .px(5.)
                        .py(2.)
                        .radius(4.)
                        .fill(c(0x2a303a)),
                );
        }
        for &id in &e.scene.order {
            let node = &e.scene.nodes[id];
            if node.hidden {
                continue;
            }
            if node.declared_break.is_some()
                || node
                    .instance
                    .as_ref()
                    .is_some_and(|i| i.declared_break.is_some())
            {
                let r = node.bounds();
                let [x, y] = at(r.x0, r.y0);
                stage = stage.child(
                    mono("Deliberate", 10., 0xdfd1ff)
                        .absolute(x.max(6.), (y - 20.).max(6.))
                        .px(5.)
                        .py(2.)
                        .radius(4.)
                        .fill(c(0x3b2d5c)),
                );
            }
        }
        let summary = if report.findings.is_empty() {
            if report.skipped_draft_frames > 0 {
                format!(
                    "X-Ray Lint  ·  Clean ({} WIP skipped)  ·  ⇧L to hide",
                    report.skipped_draft_frames
                )
            } else {
                "X-Ray Lint  ·  Clean  ·  ⇧L to hide".into()
            }
        } else {
            format!(
                "X-Ray Lint  ·  {} err · {} warn  ·  ⇧L to hide",
                report.error_count, report.warning_count
            )
        };
        let top_y = 12.;
        let est_w = (summary.len() as f32 * 6.5 + 24.).min((e.viewport[0] - 24.).max(180.));
        let dot_col = if report.error_count > 0 {
            0xff5a5f
        } else if report.warning_count > 0 {
            0xf5b942
        } else {
            0x56d39a
        };
        stage = stage.child(
            row()
                .key("xray-lint-pill")
                .absolute(((e.viewport[0] - est_w) * 0.5).max(8.), top_y)
                .h(28.)
                .px(11.)
                .center()
                .gap(6.)
                .radius(14.)
                .fill(c(0x1f222a))
                .border(1., c(dot_col).alpha(0.75))
                .child(el().size(6., 6.).radius(3.).fill(c(dot_col)))
                .child(label(summary, 12., 560., INK)),
        );
    }
    if e.tab == workspace::Tab::Design {
        stage = branch_chrome(s, stage, e.xray_lint && e.audit_report.is_some());
    }
    // Last, so the selection box and canvas marks never cover it.
    stage = stage.children(proto_pop);
    stage
}
/// Design-canvas branch chrome: the pending-branch pill and, while comparing, the review bar.
fn branch_chrome(s: &State, mut stage: El, xray_shown: bool) -> El {
    let e = &s.editor;
    let pending = workspace::pending_branches(e).len();
    let comparing = e.branch_preview.as_ref();
    if e.pending.is_none() {
        let top = if xray_shown { 46. } else { 12. };
        let left = if s.shell.rail_hidden { 48. } else { 8. };
        let name = comparing.map_or("Main", |b| b.id.as_str());
        if e.branch_menu {
            let mut list = col().w_full().max_h((e.viewport[1] - top - 170.).clamp(52., 380.))
                .scroll(ScrollSpec::default()).gap(2.);
            let q = e.branch_query.text.trim().to_lowercase();
            let mut count = 0;
            for b in workspace::pending_branches(e) {
                let actor = b.provenance.as_ref().map_or("Agent", |p| p.actor.as_str());
                if !b.id.to_lowercase().contains(&q) && !actor.to_lowercase().contains(&q) { continue; }
                count += 1;
                let id = b.id.clone();
                let active = name == id;
                let minutes = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default().as_millis() as u64).saturating_sub(b.updated_at_ms) / 60000;
                let age = match minutes { 0 => "now".into(), 1..60 => format!("{minutes}m ago"),
                    60..1440 => format!("{}h ago",minutes/60), _ => format!("{}d ago",minutes/1440) };
                list = list.child(col().key(format!("pick-{id}")).w_full().h(46.).px(8.).pt(5.)
                    .radius(5.).fill(c(if active {0x274464} else {PANEL})).hover(c(HOVER))
                    .hit().cursor(rune::Cursor::Pointer).role("button").label(format!("Preview {id}")).focusable(true)
                    .child(label(id.as_str(),12.,600.,INK).truncate())
                    .child(label(format!("{actor}   {age}   {} layers", b.node_count),11.,450.,DIM).truncate())
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        tx.instant();
                        match workspace::open_branch_compare(s,&id) {
                            Ok(()) => { s.editor.branch_menu=false; tx.blur(); s.status=format!("Previewing {id} · Tab compares · Esc returns to Main"); }
                            Err(err) => { s.status=err; s.tone=Tone::Bad; }
                        }
                    }));
            }
            if count == 0 { list = list.child(label(if pending==0 {"No pending proposals"} else {"No matches"},12.,450.,DIM)); }
            stage = stage.child(chrome::arrive(s, col().key("branch-picker").absolute(left,top+36.).w(288.).padding(8.)
                .gap(6.).radius(10.).fill(c(PANEL)).border(1.,c(EDGE)).hit()
                .child(rune::text_input(&e.branch_query, TextStyle::new(12.,480.)).key("branch-search")
                    .label("Search branches").single_line().h(28.).px(6.).radius(4.).fill(c(RAISED))
                    .color(c(INK)).placeholder("Search by name or author",c(DIM))
                    .on_edit(|s: &mut State| &mut s.editor.branch_query))
                .child(row().key("branch-main").h(30.).px(8.).center_y().radius(4.).hover(c(HOVER))
                    .hit().cursor(rune::Cursor::Pointer).role("button").label("Return to Main").focusable(true)
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        tx.instant(); tx.blur(); s.editor.branch_menu=false;
                        workspace::close_branch_compare(&mut s.editor);
                        s.status="Editing Main".into();
                    }).child(label("Edit Main",12.,600.,INK)))
                .child(list), -4.));
        }
    }
    let Some(bf) = comparing.filter(|_| e.pending.is_none()) else {
        return stage;
    };
    let mode = e.branch_compare_mode;
    let segment = |key: &str, text: &str, m: u8| {
        let on = mode == m;
        row()
            .key(key.to_owned())
            .h(26.)
            .px(10.)
            .center()
            .radius(6.)
            .fill(c(if on { 0x2b4a6e } else { 0x161b22 }))
            .hover(c(if on { 0x2f5279 } else { HOVER }))
            .hit()
            .cursor(rune::Cursor::Pointer)
            .role("button")
            .label(format!("Show {text}"))
            .focusable(true)
            .on_press(move |s: &mut State| workspace::set_branch_compare_mode(&mut s.editor, m))
            .child(label(text, 12., if on { 600. } else { 520. }, if on { INK } else { DIM }))
    };
    let compact = e.viewport[0] < 860.;
    let mut bar = row()
        .key("branch-review-bar")
        .h(46.)
        .px(10.)
        .gap(8.)
        .center_y()
        .radius(12.)
        .fill(Color::srgb_u8(16, 21, 32).alpha(0.96))
        .border(1., c(0x3a6494))
        .shadow(14., 36., Color::BLACK.alpha(0.5))
        .hit()
        .child(chrome::glyph_sized(chrome::COMPARE,BLUE,18.))
        .children((!compact).then(||label(bf.id.as_str(), 12.5, 580., INK).max_w(144.).truncate()))
        .child(
            row()
                .gap(2.)
                .padding(2.)
                .radius(8.)
                .fill(c(0x0d1117))
                .child(segment("branch-mode-main", "Main", workspace::MAIN_VIEW))
                .child(segment("branch-mode-split", "Split", workspace::SPLIT_VIEW))
                .child(segment("branch-mode-branch", "Branch", workspace::BRANCH_VIEW)),
        );
    let mut est_w = 240. + if compact {0.} else {(bf.id.len() as f32 * 7.).min(144.)};
    if let Some(warn) = workspace::conflict_summary(&e.branch_conflicts) {
        let warn = if compact {format!("{} pinned", e.branch_conflicts.len())} else {warn};
        est_w += (warn.len() as f32 * 6.2).min(160.) + 26.;
        bar = bar.child(
            row()
                .key("branch-conflict-pill")
                .h(24.)
                .px(8.)
                .center_y()
                .radius(12.)
                .fill(c(0x3a2a12))
                .border(1., c(0xf5b942).alpha(0.7))
                .child(label(warn, 11.5, 580., 0xf5d38a).max_w(160.).truncate()),
        );
    }
    if bf.status == crate::branches::BranchStatus::Pending {
        let (keep, all, discard) = (bf.id.clone(), bf.id.clone(), bf.id.clone());
        bar = bar.child(
            button("branch-review-accept", "Accept", Kind::Primary, true, move |s| {
                workspace::accept_branch_in_ui(s, &keep, false)
            })
            .h(30.)
            .px(12.),
        );
        est_w += 80.;
        if !e.branch_conflicts.is_empty() {
            bar = bar.child(
                button("branch-review-accept-all", "Accept all", Kind::Plain, true, move |s| {
                    workspace::accept_branch_in_ui(s, &all, true)
                })
                .h(30.)
                .px(10.),
            );
            est_w += 92.;
        }
        bar = bar.child(
            button("branch-review-discard", "Discard", Kind::Plain, true, move |s| {
                workspace::dismiss_branch_in_ui(s, &discard)
            })
            .h(30.)
            .px(10.),
        );
        est_w += 80.;
    } else {
        let txt = if bf.status == crate::branches::BranchStatus::Accepted {
            "Accepted"
        } else {
            "Discarded"
        };
        bar = bar.child(mono(txt, 11.5, DIM));
        est_w += 70.;
    }
    bar = bar.child(
        button("branch-review-close", "Close", Kind::Plain, true, |s| {
            workspace::close_branch_compare(&mut s.editor)
        })
        .h(30.)
        .px(10.),
    );
    est_w += 70.;
    let [vw, vh] = e.viewport;
    stage.child(row().absolute(0.,(vh-64.).max(8.)).w(vw).center().child(chrome::arrive(s,bar.max_w((vw-12.).min(est_w+64.)),4.)))
}
pub fn view(s:&State,w:f32)->El{
    let e=&s.editor;
    // Hash scene & pack ONCE per frame instead of 5x across stage/rail/inspector/footer.
    let looks_hash = workspace::hash_with(|h| workspace::hash_looks(&e.scene, h));
    let scene_hash = workspace::hash_with(|h| {
        std::hash::Hash::hash(&looks_hash, h);
        workspace::hash_places(&e.scene, h);
    });
    let pack_hash = workspace::hash_with(|h| workspace::hash_pack(s.pack(), h));
    let mut body=row().w_full().grow(1.).min_h(0.);
    if !s.shell.rail_hidden && !s.shell.focus_mode {
        let build_rail = || {
            let mut rail = col()
                .w(208.)
                .h_full()
                .px(chrome::metrics::INSET)
                .pt(chrome::metrics::INSET)
                .pb(chrome::metrics::INSET)
                .gap(chrome::metrics::GAP)
                .fill(c(PANEL));
            let mut switcher = row()
                .h(32.)
                .px(3.)
                .gap(2.)
                .center_y()
                .radius(8.)
                .continuous_corners()
                .fill(c(RAISED));
            for (id, tip_label, svg, tab_ix) in [
                ("layers", "Layers", chrome::LAYERS, 0u8),
                ("components", "Components", chrome::COMPONENTS, 1u8),
                ("threads", "Threads", chrome::THREADS, 2u8),
            ] {
                let active = match tab_ix {
                    0 => !e.page.threads && !e.page.components_tab,
                    1 => e.page.components_tab && !e.page.threads,
                    _ => e.page.threads,
                };
                let mut tab_btn = el()
                    .key(id)
                    .role("tab")
                    .label(tip_label)
                    .focusable(true)
                    .size(28., 26.)
                    .center()
                    .radius(6.)
                    .continuous_corners()
                    .hover(c(HOVER))
                    .press_scale(0.94)
                    .on_press(move |s: &mut State| {
                        s.editor.page.threads = tab_ix == 2;
                        s.editor.page.components_tab = tab_ix == 1;
                    });
                if active {
                    tab_btn = tab_btn.child(
                        el().key("rail-tab-pill")
                            .matched("rail-tab-active")
                            .matched_in_place()
                            .matched_motion(motion::SNAP)
                            .absolute(0., 0.)
                            .size(28., 26.)
                            .radius(6.)
                            .continuous_corners()
                            .fill(c(0x2d3540)),
                    );
                }
                tab_btn = tab_btn.child(chrome::glyph(svg, if active { INK } else { 0x9aa4b2 }));
                switcher = switcher.child(chrome::tip(tab_btn, id, tip_label));
            }
            let collapse_tip = if cfg!(target_os = "macos") {
                "Hide sidebar  ·  ⌘\\"
            } else {
                "Hide sidebar  ·  Ctrl \\"
            };
            let nav = row()
                .center_y()
                .gap(4.)
                .child(switcher)
                .child(spacer())
                .child(
                    chrome::icon("hide-rail", collapse_tip, chrome::PANEL, false, |s, _| {
                        s.shell.rail_hidden = true
                    })
                    .size(28., 28.),
                );
            if e.branch_preview.is_none() {
                rail = rail.child(nav);
            } else {
                rail = rail.child(label("Branch review", 14., 580., INK).h(32.));
            }
            if e.pending.is_none() {
                let pending = workspace::pending_branches(e).len();
                let branch = e.branch_preview.as_ref();
                let title = branch.map_or("Main", |b| b.id.as_str());
                let state = match (branch,e.branch_compare_mode) {
                    (None,_) => "Editing",
                    (_,workspace::MAIN_VIEW) => "Main preview",
                    (_,workspace::SPLIT_VIEW) => "Split view",
                    _ => "Preview",
                };
                let mut selector = row().key("branch-pending-pill").w_full().h(44.).px(8.)
                    .gap(8.).center_y().radius(chrome::metrics::RADIUS)
                    .fill(c(if branch.is_some() {chrome::SELECTED_ROW} else {RAISED}))
                    .hover(c(HOVER)).hit().cursor(rune::Cursor::Pointer).role("button")
                    .label(format!("Switch branch, {state} {title}, {pending} pending"))
                    .focusable(true).focus_ring(1.5,1.5,c(chrome::FOCUS_RING))
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        tx.instant();
                        s.editor.branch_menu = !s.editor.branch_menu;
                        s.editor.branch_query = Default::default();
                        if s.editor.branch_menu { tx.focus("branch-search", false); } else { tx.blur(); }
                    })
                    .child(chrome::glyph_sized(chrome::BRANCH, if branch.is_some(){BLUE}else{DIM},18.))
                    .child(col().min_w(0.).grow(1.).gap(1.)
                        .child(label(state,11.,480.,DIM))
                        .child(label(title,13.,580.,INK).truncate()));
                if pending>0 { selector=selector.child(mono(pending.to_string(),12.,BLUE)); }
                rail=rail.child(chrome::tip(chrome::tactile(s,selector.child(chrome::glyph_sized(chrome::CHEVRON,DIM,14.))),
                    "branch-pending-pill","Switch branch"));
            }
            if let Some(bf) = &e.branch_preview {
                let shown = if e.branch_compare_mode == workspace::MAIN_VIEW { &e.scene } else { &bf.scene };
                let mut layers = col().key("review-layers").grow(1.).min_h(0.)
                    .gap(8.).scroll(ScrollSpec::default());
                for n in shown.order.iter().filter_map(|id| shown.nodes.get(*id))
                    .filter(|n| n.parent.is_none() && !n.hidden).take(100) {
                    layers = layers.child(label(n.label(), 12., 480., DIM).truncate());
                }
                return rail.child(layers);
            }
            if e.page.threads {
                rail = rail.child(navigation::thread_rail(s));
            } else if e.page.components_tab {
                let mut sub = row()
                    .center_y()
                    .h(22.)
                    .px(2.)
                    .child(heading("Components").grow(1.));
                if e.sel
                    .is_some_and(|id| e.scene.nodes.get(id).is_some_and(Node::is_frame))
                {
                    sub = sub.child(
                        chrome::icon(
                            "rail-create-comp",
                            "Create component  ·  ⌥⌘K",
                            chrome::PLUS,
                            false,
                            |s, _| controls::create_component_action(s),
                        )
                        .size(22., 22.),
                    );
                }
                let list = col().grow(1.).min_h(0.).scroll(ScrollSpec::default()).gap(6.);
                rail = rail.child(sub).child(controls::components_rail(s, list));
            } else {
                // Project Pages section (Logo Redesign, Brand Guide, Launch Deck, etc.) sharing one live style.json.
                let pg_count = e.page.pages.pages.len();
                let pages_title = if pg_count > 1 {
                    format!("Pages · {pg_count}")
                } else {
                    "Pages".into()
                };
                let mut pages_box = col().gap(3.).pb(4.).child(
                    row()
                        .center_y()
                        .h(22.)
                        .px(2.)
                        .gap(4.)
                        .child(
                            el().key("pages-toggle")
                                .role("button")
                                .label("Toggle pages")
                                .focusable(true)
                                .grow(1.)
                                .h(20.)
                                .center_y()
                                .on_press(|s: &mut State| {
                                    s.editor.page.pages_collapsed = !s.editor.page.pages_collapsed;
                                })
                                .child(heading(&pages_title)),
                        )
                        .child(
                            chrome::icon(
                                "rail-add-page",
                                "Add deliverable page (Deck, Guide, Motion, Canvas)",
                                chrome::PLUS,
                                false,
                                |s, tx| {
                                    s.editor.page.new_page_open = !s.editor.page.new_page_open;
                                    s.editor.page.pages_collapsed = false;
                                    if s.editor.page.new_page_open {
                                        tx.focus("new-page-name", false);
                                    }
                                },
                            )
                            .size(20., 20.),
                        ),
                );
                if !e.page.pages_collapsed && (pg_count > 1 || e.page.new_page_open) {
                    let render_page_row = |pg: &crate::pages::PageMeta| {
                        let is_act = pg.id == e.page.pages.active;
                        let activity = e.page.page_activity.get(&pg.id);
                        let pid = pg.id.clone();
                        let link_pid = pg.id.clone();
                        let mut prow = row()
                            .key(format!("page-row-{}", pg.id))
                            .role("button")
                            .label(&pg.name)
                            .focusable(true)
                            .h(24.)
                            .px(7.)
                            .gap(5.)
                            .center_y()
                            .radius(6.)
                            .fill(c(if is_act { 0x26374f } else { PANEL }))
                            .hover(c(HOVER))
                            .hover_motion(rune::Anim::INSTANT, rune::Anim::INSTANT)
                            .on_press(move |s: &mut State, tx: &mut Tx| {
                                if let Err(err) = project::switch_page(s, &pid) {
                                    report(s, Err(err));
                                }
                                tx.instant();
                            })
                            .on_secondary_press(move |s: &mut State, _, tx| {
                                let link = crate::recent::DeepLink { page: Some(&link_pid), ..Default::default() };
                                project::copy_deep_link(s, &link, tx);
                            });
                        prow = prow.child(
                            label(
                                &pg.name,
                                12.,
                                if is_act { 600. } else { 480. },
                                if is_act { INK } else { 0xa9b3c0 },
                            )
                            .grow(1.)
                            .min_w(0.)
                            .truncate(),
                        );
                        if let Some(act) = activity {
                            let prov = if act.provider.is_empty() {
                                "Agent"
                            } else {
                                act.provider.as_str()
                            };
                            let pill_text = if act.changed_count > 0 {
                                format!("✦ {}", act.changed_count)
                            } else {
                                "✦ edited".to_owned()
                            };
                            let tip_text = if act.summary.is_empty() {
                                format!("Edited by {prov} · Click page to inspect changed layers")
                            } else {
                                format!("Edited by {prov}: {}", act.summary)
                            };
                            let pill_key = format!("page-activity-pill-{}", pg.id);
                            let pill = el()
                                .key(&pill_key)
                                .px(5.)
                                .h(16.)
                                .center_y()
                                .radius(8.)
                                .fill(c(0x3e2d10))
                                .border(1., Color::srgb_u8(242, 185, 80).alpha(0.55))
                                .child(label(pill_text, 9.5, 650., 0xf7c96e));
                            prow = prow.child(chrome::tip(pill, &pill_key, &tip_text));
                        }
                        if let Some(badge) = pg.kind.badge() {
                            prow = prow.child(
                                el().px(4.)
                                    .h(16.)
                                    .center_y()
                                    .radius(4.)
                                    .fill(c(0x1f2836))
                                    .child(label(badge, 9.5, 600., 0x8db6d4)),
                            );
                        }
                        prow
                    };

                    let mut groups: Vec<&str> = Vec::new();
                    for canonical in ["Screens", "Brand & System", "Explorations"] {
                        if e.page
                            .pages
                            .pages
                            .iter()
                            .any(|pg| crate::pages::effective_page_group(pg) == canonical)
                        {
                            groups.push(canonical);
                        }
                    }
                    for pg in &e.page.pages.pages {
                        let g = crate::pages::effective_page_group(pg);
                        if !groups.contains(&g) {
                            groups.push(g);
                        }
                    }

                    if pg_count > 2 && groups.len() > 1 {
                        for grp in groups {
                            let is_collapsed = e.collapsed_page_groups.contains(grp);
                            let grp_count = e
                                .page
                                .pages
                                .pages
                                .iter()
                                .filter(|pg| crate::pages::effective_page_group(pg) == grp)
                                .count();
                            let grp_key = grp.to_owned();
                            let chevron = if is_collapsed { "▸" } else { "▾" };
                            let hdr = format!("{chevron} {} · {grp_count}", grp.to_ascii_uppercase());
                            pages_box = pages_box.child(
                                row()
                                    .key(format!("page-group-{grp}"))
                                    .role("button")
                                    .label(format!("Toggle page group {grp}"))
                                    .focusable(true)
                                    .h(18.)
                                    .px(4.)
                                    .center_y()
                                    .radius(4.)
                                    .hover(c(HOVER))
                                    .on_press(move |s: &mut State| {
                                        if !s.editor.collapsed_page_groups.remove(&grp_key) {
                                            s.editor.collapsed_page_groups.insert(grp_key.clone());
                                        }
                                    })
                                    .child(
                                        label(&hdr, 9.5, 600., DIM)
                                            .grow(1.)
                                            .min_w(0.)
                                            .truncate(),
                                    ),
                            );
                            if !is_collapsed {
                                for pg in e
                                    .page
                                    .pages
                                    .pages
                                    .iter()
                                    .filter(|pg| crate::pages::effective_page_group(pg) == grp)
                                {
                                    pages_box = pages_box.child(render_page_row(pg));
                                }
                            }
                        }
                    } else {
                        for pg in &e.page.pages.pages {
                            pages_box = pages_box.child(render_page_row(pg));
                        }
                    }
                    if e.page.new_page_open {
                        let mut kinds = row().gap(3.);
                        for k in crate::pages::PageKind::ALL {
                            let active_k = e.page.new_page_kind == k;
                            kinds = kinds.child(
                                el().key(format!("new-page-kind-{k:?}"))
                                    .role("button")
                                    .label(k.label())
                                    .focusable(true)
                                    .grow(1.)
                                    .h(20.)
                                    .center()
                                    .radius(4.)
                                    .fill(c(if active_k { 0x2c415f } else { RAISED }))
                                    .hover(c(HOVER))
                                    .on_press(move |s: &mut State| {
                                        s.editor.page.new_page_kind = k;
                                    })
                                    .child(label(
                                        k.label(),
                                        10.,
                                        if active_k { 600. } else { 480. },
                                        if active_k { INK } else { DIM },
                                    )),
                            );
                        }
                        pages_box = pages_box.child(
                            col()
                                .key("new-page-form")
                                .px(6.)
                                .py(6.)
                                .gap(5.)
                                .radius(7.)
                                .fill(c(0x171b21))
                                .border(1., c(EDGE))
                                .child(
                                    rune::text_input(&e.page.new_page_name, TextStyle::new(12., 480.))
                                        .key("new-page-name")
                                        .label("New page name")
                                        .single_line()
                                        .h(24.)
                                        .px(6.)
                                        .radius(5.)
                                        .fill(c(RAISED))
                                        .color(c(INK))
                                        .placeholder("e.g. Launch Deck", c(DIM))
                                        .on_edit(|s: &mut State| &mut s.editor.page.new_page_name)
                                        .on_submit(|s: &mut State, tx: &mut Tx| {
                                            let nm = s.editor.page.new_page_name.text.clone();
                                            let kd = s.editor.page.new_page_kind;
                                            match project::add_page(s, &nm, kd) {
                                                Ok(()) => {
                                                    s.editor.page.new_page_name = Default::default();
                                                    s.editor.page.new_page_open = false;
                                                    tx.blur();
                                                }
                                                Err(err) => report(s, Err(err)),
                                            }
                                        }),
                                )
                                .child(kinds)
                                .child(
                                    row()
                                        .gap(4.)
                                        .child(
                                            button("new-page-create", "Create page", Kind::Primary, true, |s| {
                                                let nm = s.editor.page.new_page_name.text.clone();
                                                let kd = s.editor.page.new_page_kind;
                                                match project::add_page(s, &nm, kd) {
                                                    Ok(()) => {
                                                        s.editor.page.new_page_name = Default::default();
                                                        s.editor.page.new_page_open = false;
                                                    }
                                                    Err(err) => report(s, Err(err)),
                                                }
                                            })
                                            .grow(1.)
                                            .h(24.),
                                        )
                                        .child(
                                            button("new-page-cancel", "Cancel", Kind::Plain, true, |s| {
                                                s.editor.page.new_page_open = false;
                                            })
                                            .h(24.),
                                        ),
                                ),
                        );
                    }
                }
                let mut sub = row()
                    .center_y()
                    .h(22.)
                    .px(2.)
                    .gap(4.)
                    .child(heading("Layers").grow(1.));
                if !e.edited_layers.is_empty() {
                    let clear_tip = match e.edited_actor.as_deref() {
                        Some(actor) if !actor.is_empty() => {
                            format!("Clear edit markers from {actor}")
                        }
                        _ => "Clear edit markers".into(),
                    };
                    let clear_btn = el()
                        .key("clear-edit-markers")
                        .role("button")
                        .label("Clear edit markers")
                        .focusable(true)
                        .h(18.)
                        .px(6.)
                        .center_y()
                        .radius(4.)
                        .fill(c(0x3e2d10))
                        .border(1., Color::srgb_u8(242, 185, 80).alpha(0.5))
                        .hover(c(0x523b16))
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            s.editor.clear_edit_markers();
                            s.status = "Cleared edit markers".into();
                            s.tone = Tone::Quiet;
                            tx.instant();
                        })
                        .child(label("✓ Clear", 9.5, 600., 0xf7c96e));
                    sub = sub.child(chrome::tip(clear_btn, "clear-edit-markers", &clear_tip));
                }
                let list = col().grow(1.).min_h(0.).scroll(ScrollSpec::default()).gap(2.);
                let layer_list = if e.edited_layers.is_empty() && e.edited_frames.is_empty() {
                    controls::layer_tree(s, list)
                } else {
                    layer_tree_with_markers(s, list)
                };
                rail = rail
                    .child(pages_box)
                    .child(el().h(1.).w_full().fill(c(EDGE)))
                    .child(sub)
                    .child(layer_list);
            }
            if !e.undo.is_empty() || !e.redo.is_empty() || e.peer.is_some() || e.session.is_some() {
                let mut bottom = row().center_y().gap(4.);
                if !e.undo.is_empty() {
                    bottom = bottom.child(
                        chrome::icon("undo", "Undo  ·  ⌘Z", chrome::UNDO, false, |s, tx| {
                            tx.instant();
                            s.history(false)
                        })
                        .size(26., 26.),
                    );
                }
                if !e.redo.is_empty() {
                    bottom = bottom.child(
                        chrome::icon("redo", "Redo  ·  ⇧⌘Z", chrome::REDO, false, |s, tx| {
                            tx.instant();
                            s.history(true)
                        })
                        .size(26., 26.),
                    );
                }
                if e.peer.is_some() || e.session.is_some() {
                    bottom = bottom.child(spacer()).child(
                        chrome::icon("connections", "Sharing", chrome::DEVICES, true, navigation::devices)
                            .size(26., 26.),
                    );
                }
                rail = rail.child(bottom);
            }
            rail
        };
        let rail = if e.page.threads || e.page.new_page_open {
            build_rail()
        } else {
            let rail_ver = workspace::hash_with(|h| {
                use std::hash::Hash;
                s.tab_id.hash(h);
                e.pending.is_some().hash(h);
                e.branch_preview.as_ref().map(|b| &b.id).hash(h);
                e.branch_revision.hash(h);
                e.branch_compare_mode.hash(h);
                workspace::pending_branches(e).len().hash(h);
                e.page.components_tab.hash(h);
                e.page.pages.hash(h);
                e.page.pages_collapsed.hash(h);
                e.collapsed_page_groups.len().hash(h);
                let mut pg_col_acc = 0u64;
                for g in &e.collapsed_page_groups {
                    pg_col_acc = pg_col_acc.wrapping_add(workspace::hash_with(|ih| g.hash(ih)));
                }
                pg_col_acc.hash(h);
                e.page.page_activity.len().hash(h);
                let mut act_acc = 0u64;
                for (k, v) in &e.page.page_activity {
                    act_acc = act_acc.wrapping_add(workspace::hash_with(|ih| {
                        k.hash(ih);
                        v.hash(ih);
                    }));
                }
                act_acc.hash(h);
                e.edited_layers.len().hash(h);
                let mut el_acc = 0u64;
                for (k, v) in &e.edited_layers {
                    el_acc = el_acc.wrapping_add(workspace::hash_with(|ih| {
                        k.hash(ih);
                        v.hash(ih);
                    }));
                }
                el_acc.hash(h);
                e.edited_frames.len().hash(h);
                let mut ef_acc = 0u64;
                for (k, v) in &e.edited_frames {
                    ef_acc = ef_acc.wrapping_add(workspace::hash_with(|ih| {
                        k.hash(ih);
                        v.hash(ih);
                    }));
                }
                ef_acc.hash(h);
                e.edited_actor.hash(h);
                e.page.new_page_open.hash(h);
                e.page.new_page_name.text.hash(h);
                e.page.new_page_kind.hash(h);
                s.shell.prefs.compact_layers.hash(h);
                e.sel.hash(h);
                e.extra.hash(h);
                e.active_key_object().hash(h);
                e.nav.group.hash(h);
                e.nav.hover.hash(h);
                e.nav.collapsed.len().hash(h);
                let mut collapsed_acc = 0u64;
                for item in &e.nav.collapsed {
                    collapsed_acc = collapsed_acc.wrapping_add(workspace::hash_with(|ih| {
                        item.hash(ih);
                    }));
                }
                collapsed_acc.hash(h);
                e.undo.is_empty().hash(h);
                e.redo.is_empty().hash(h);
                e.peer.is_some().hash(h);
                e.session.is_some().hash(h);
                // The Layers list shows no positions, so dragging leaves it alone.
                if e.page.components_tab { scene_hash } else { looks_hash }.hash(h);
                workspace::hash_palette(&s.pack().palette, h);
            });
            rune::memo(format!("editor-rail-{}", s.tab_id), rail_ver, build_rail)
        };
        body=body.child(rail);
    }
    let mut viewport=col().grow(1.).min_w(0.).h_full().child(stage(s, scene_hash, pack_hash).w_full());
    if s.shell.rail_hidden && !s.shell.focus_mode {
        viewport=viewport.child(chrome::icon("show-rail","Show sidebar",chrome::PANEL,false,|s,_|s.shell.rail_hidden=false).absolute(10.,10.));
    }
    if e.branch_preview.is_none() && !e.interacting()&&(!e.nav.help||s.shell.popup.is_some()){
        let tools_ver = workspace::hash_with(|h| {
            use std::hash::Hash;
            s.tab_id.hash(h);
            e.viewport[0].to_bits().hash(h);
            e.viewport[1].to_bits().hash(h);
            e.nav.space.hash(h);
            (e.nav.tool as u8).hash(h);
            e.page.bank.open.hash(h);
            e.pending.is_some().hash(h);
            e.ask.hash(h);
            e.page.comments.open.hash(h);
            e.page.comments.unread.hash(h);
            e.sel.hash(h);
            e.extra.hash(h);
            e.points.hash(h);
            e.sel_anchor.hash(h);
            e.eyedropper.hash(h);
            e.nav.help.hash(h);
            e.nav.placing.is_some().hash(h);
            e.nav.typing.is_some().hash(h);
            e.nav.horizon.active().hash(h);
            scene_hash.hash(h);
            s.shell.popup.is_some().hash(h);
            s.shell.popup.as_ref().is_some_and(navigation::Popup::search).hash(h);
        });
        viewport=viewport.child(rune::memo(
            format!("editor-tools-{}", s.tab_id),
            tools_ver,
            || el().absolute(0., 0.).w_full().h_full().child(tools::rail(s)),
        ));
    }
    body=body.child(viewport);
    if !s.shell.focus_mode {
        let sidebar = if let Some(branch) = &e.branch_preview {
            let mut info = col().key("review-summary").w(250.).h_full().padding(16.)
                .gap(12.).fill(c(PANEL)).scroll(ScrollSpec::default())
                .child(label(branch.id.clone(), 15., 600., INK).wrap());
            if let Some(author) = branch.provenance.as_ref() {
                info = info.child(label(author.actor.clone(), 13., 480., DIM).wrap());
            }
            info = info.child(label(format!("{} layers",branch.scene.order.len()),12.,480.,DIM));
            if !e.branch_conflicts.is_empty() {
                info = info.child(label("Accept keeps your pins. Accept all replaces them.", 13., 500., chrome::WARN).wrap());
                for conflict in e.branch_conflicts.iter().take(50) {
                    info = info.child(label(conflict.label.clone(), 13., 550., INK).truncate())
                        .child(label(conflict.pinned_props.join(", "), 12., 480., DIM).wrap());
                }
            }
            info.child(button("review-back", "Return to Main", Kind::Plain, true,
                |s| workspace::close_branch_compare(&mut s.editor)))
        } else if e.nav.editing_text() || e.page.type_styles_open || e.wgsl_open {
            inspector::sidebar(s)
        } else {
            let inspector_ver = workspace::hash_with(|h| {
                use std::hash::Hash;
                s.tab_id.hash(h);
                e.nav.inspector.hash(h);
                e.display_zoom_pct().hash(h);
                e.sel.hash(h);
                e.extra.hash(h);
                e.active_key_object().hash(h);
                e.nav.group.hash(h);
                e.nav.sections.hash(h);
                e.nav.lock_ratio.hash(h);
                e.nav.stop.hash(h);
                e.page.alignment_open.hash(h);
                e.page.palette_open.hash(h);
                e.page.type_styles_open.hash(h);
                e.page.type_styles_query.text.hash(h);
                e.page.type_details_tab.hash(h);
                e.page.surface_popover_tab.hash(h);
                e.page.inspector_popover.hash(h);
                e.page.active_fill_idx.hash(h);
                e.page.active_mesh_point.hash(h);
                e.page.selection_color_swap.hash(h);
                e.page.prototype_mode.hash(h);
                e.page.proto_playing.hash(h);
                e.page.proto_html_status.hash(h);
                e.page.proto_html_path.hash(h);
                e.page.proto_notice.hash(h);
                for (k, v) in &e.page.proto_vars {
                    k.hash(h);
                    v.to_string().hash(h);
                }
                e.nav.color_wheel.hash(h);
                e.nav.color_wheel_token.hash(h);
                e.nav.color_wheel_l.to_bits().hash(h);
                e.library.hash(h);
                e.wgsl_open.hash(h);
                e.wgsl_code.text.hash(h);
                e.wgsl_name.text.hash(h);
                e.wgsl_error.hash(h);
                e.wgsl_presets.len().hash(h);
                for (slug, _) in &e.wgsl_presets {
                    slug.hash(h);
                }
                e.hover_preview.as_ref().map(|pv| std::mem::discriminant(pv)).hash(h);
                if let Some(pv) = &e.hover_preview {
                    format!("{pv:?}").hash(h);
                }
                e.points.hash(h);
            e.sel_anchor.hash(h);
            e.eyedropper.hash(h);
                e.nav.horizon.light_handle.hash(h);
                scene_hash.hash(h);
                pack_hash.hash(h);
            });
            rune::memo(format!("editor-inspector-{}", s.tab_id), inspector_ver, || {
                inspector::sidebar(s)
            })
        };
        body = body.child(sidebar);
    }
    body = comments::view(s, body);
    if !s.shell.focus_mode
        && e.branch_preview.is_none()
        && let Some(pop) = inspector::floating_popover(s)
    {
        let [vw, vh] = e.viewport;
        let pop_w = 258.0_f32;
        let pop_x = (vw - pop_w - 10.0).max(8.0);
        let pop_max_h = (vh - 36.0).max(220.0);
        // Float cleanly beside the left edge of the 250px right sidebar (Figma popover pattern).
        body = body.child(
            chrome::arrive(s, el().key("inspector-floating-popover")
                .hit()
                .absolute(pop_x + if s.shell.rail_hidden { 0.0 } else { 208.0 }, 10.0)
                .w(pop_w)
                .max_h(pop_max_h)
                .radius(10.)
                .fill(c(0x161b23))
                .border(1., c(0x344054))
                .shadow(12., 28., c(0x000000).alpha(0.5))
                .scroll(ScrollSpec::default())
                .child(pop), -3.),
        );
    }
    let hovered = e
        .nav
        .hover_target()
        .filter(|_| !e.ask && !e.nav.help && e.nav.tool != controls::Tool::Hand && !e.nav.space);
    let foot_ver = workspace::hash_with(|h| {
        use std::hash::Hash;
        s.tab_id.hash(h);
        e.nav.hint.hash(h);
        e.nav.typing.is_some().hash(h);
        (e.nav.tool as u8).hash(h);
        e.nav.space.hash(h);
        e.ask.hash(h);
        e.nav.help.hash(h);
        (e.viewport[0].round() as i32).hash(h);
        hovered.hash(h);
        if hovered.is_some() {
            scene_hash.hash(h);
        }
        s.status.hash(h);
        (s.tone as u8).hash(h);
        e.xray_lint.hash(h);
        e.interacting().hash(h);
        e.audit_ver.hash(h);
        e.audit_index.hash(h);
        e.audit_muted.hash(h);
        if let Some(rep) = &e.audit_report {
            rep.error_count.hash(h);
            rep.warning_count.hash(h);
            rep.silenced_count.hash(h);
            rep.skipped_draft_frames.hash(h);
            rep.findings.len().hash(h);
            if let Some(f) = rep.findings.get(e.audit_index.min(rep.findings.len().saturating_sub(1))) {
                f.code.hash(h);
                (f.severity as u8).hash(h);
                f.primary.hash(h);
                f.message.hash(h);
                f.fixable.hash(h);
            }
        }
    });
    col().w_full().h_full().fill(c(BG)).child(body)
        .children((sequence::pair(e).is_some()&&!e.ask).then(||sequence::canvas_transport(s,w)))
        .child(rune::memo(format!("editor-foot-{}", s.tab_id), foot_ver, || controls::foot(s)))
}
pub fn styles() -> Editor {
    Editor {
        styles: true,
        z: 1.,
        ..Default::default()
    }
}
pub fn key(s: &mut State, e: &KeyEvent, tx: &mut Tx) -> bool {
    if s.shell.popup.is_some() || s.shell.settings || s.shell.home.open {return false;}
    controls::global(s, e, tx)
}
pub(super) fn toggle(s: &mut State) {
    if s.editor.peer.is_some() {
        s.status = "Disconnect first".into();
        return;
    }
    let e = &mut s.editor;
    if let Some(mut session) = e.session.take() {
        session.disable();
        e.peers.clear();
        s.status = "Left local session".into();
        return;
    }
    let mut session = crate::session::Session::new(e.file.parent().unwrap());
    if let Err(err) = session.enable() {
        report(s, Err(err));
        return;
    }
    e.peers = session.tick(e.cursor[0], e.cursor[1]);
    let latest = session.receive();
    if !e.peers.is_empty()
        && let Some(remote) = latest
    {
        if e.scene.project_id != remote.project_id {
            report(s, Err("Local session belongs to another project".into()));
            return;
        }
        if let Err(err) = project::before_sync(e, &s.doc.pack) {
            report(s, Err(err));
            return;
        }
        e.changed = true;
        e.extra.clear();
        e.undo.clear();
        e.redo.clear();
        let mut remote = remote;
        remote.root = e.file.parent().map(std::path::Path::to_path_buf);
        e.scene = remote;
        e.reset_navigation();
        e.sequence = None;
        e.sel = None;
        e.publish = false;
    } else {
        e.publish = true;
    }
    e.session = Some(session);
    s.status = "Local session · Open this project in another window to join".into()
}
pub fn poll(s:&mut State,t:f64,tx:&mut Tx)->bool {navigation::poll(s,t,tx)}

/// Polls the active tab under the centralized frame scheduler: visible canvas/workspace
/// animations run only when their region is visible; background jobs and external sync
/// always run and report their wake reason/owner back to the scheduler.
pub(super) fn poll_active(
    s: &mut State,
    t: f64,
    tx: &mut Tx,
    vis: scheduler::Visibility,
    sched: &mut scheduler::FrameScheduler,
) {
    let owner = scheduler::Owner::Tab(s.tab_id);
    let reduce = crate::view::chrome::reduced(s);

    if vis.is_visible(owner, scheduler::Region::Canvas) {
        if s.editor.tick_camera(t, tx, reduce) {
            sched.mark_dirty(
                owner,
                scheduler::Region::Canvas,
                scheduler::WakeReason::ActiveAnimation,
                vis,
            );
        }
        if s.editor.cam.gliding {
            sched.schedule(
                scheduler::ScheduledTask {
                    owner,
                    region: scheduler::Region::Canvas,
                    reason: scheduler::WakeReason::ActiveAnimation,
                    next_wake_at: t + 0.008,
                    deadline: None,
                },
                vis,
            );
        } else if s.editor.cam.lod_pending && s.editor.cam.settle_lod_at > 0.0 {
            sched.schedule(
                scheduler::ScheduledTask {
                    owner,
                    region: scheduler::Region::Canvas,
                    reason: scheduler::WakeReason::ActiveAnimation,
                    next_wake_at: s.editor.cam.settle_lod_at,
                    deadline: Some(scheduler::Deadline::Seconds(s.editor.cam.settle_lod_at)),
                },
                vis,
            );
        }
        if sequence::tick(s, tx) {
            sched.mark_dirty(
                owner,
                scheduler::Region::Canvas,
                scheduler::WakeReason::ActiveAnimation,
                vis,
            );
        }
        if inspector::tick_slide(s, t) {
            tx.instant();
            sched.mark_dirty(
                owner,
                scheduler::Region::Canvas,
                scheduler::WakeReason::ActiveAnimation,
                vis,
            );
        }
        if s.editor.page.proto_slide.is_some() {
            sched.schedule(
                scheduler::ScheduledTask {
                    owner,
                    region: scheduler::Region::Canvas,
                    reason: scheduler::WakeReason::ActiveAnimation,
                    next_wake_at: t,
                    deadline: None,
                },
                vis,
            );
        }
        if horizon::poll(s, t, tx) {
            sched.mark_dirty(
                owner,
                scheduler::Region::Canvas,
                scheduler::WakeReason::ActiveAnimation,
                vis,
            );
        }
    } else if s.editor.cam.gliding || s.editor.cam.lod_pending || s.editor.sequence.is_some() {
        sched.record_suppressed();
    }

    poll_background(s, t, tx, vis, sched, false);
    if vis.is_visible(owner, scheduler::Region::Moodboard) && board::tick(s) {
        sched.mark_dirty(
            owner,
            scheduler::Region::Moodboard,
            scheduler::WakeReason::BackgroundJob,
            vis,
        );
    }
    if vis.is_visible(owner, scheduler::Region::Audit) {
        poll_idle_audit(s, t, owner, vis, sched);
    }
    poll_ffmpeg(s, t, owner, vis, sched);
    poll_export_job(s, t, owner, vis, sched);
    poll_session_and_peer(s, t, tx, owner, vis, sched);
}

/// Polls a parked (offscreen) tab: never runs decorative motion, canvas animations, or
/// idle scene-audit hashing, while retaining active background jobs (exports, agent tasks,
/// sessions) and slower external-edit checks.
pub(super) fn poll_parked(
    s: &mut State,
    t: f64,
    tx: &mut Tx,
    vis: scheduler::Visibility,
    sched: &mut scheduler::FrameScheduler,
) {
    let owner = scheduler::Owner::Tab(s.tab_id);
    if s.editor.cam.gliding || s.editor.cam.lod_pending {
        sched.record_suppressed();
    }
    poll_background(s, t, tx, vis, sched, true);
    poll_export_job(s, t, owner, vis, sched);
    poll_session_and_peer(s, t, tx, owner, vis, sched);
}

/// A tab keeps its jobs when parked. Only the active tab starts new thumbnail work.
fn poll_background(
    s: &mut State,
    t: f64,
    tx: &mut Tx,
    vis: scheduler::Visibility,
    sched: &mut scheduler::FrameScheduler,
    parked: bool,
) {
    use scheduler::{Owner, Region, WakeReason};
    let owner = Owner::Tab(s.tab_id);
    // Poll each receiver, including when another one has already produced an update.
    let changed = super::agent::check(s, tx)
        | bank::poll(s, tx)
        | board::poll(s, tx)
        | board::poll_curate(s, tx);
    if changed {
        sched.mark_dirty(owner, Region::Chrome, WakeReason::BackgroundJob, vis);
    }
    if comments::poll(s, t, tx) {
        sched.mark_dirty(owner, Region::Chrome, WakeReason::ExternalPoll, vis);
    }
    if (vis.is_visible(owner, Region::Flows) || s.editor.flow_thumb_job.is_some())
        && flows::poll_thumbs(s, tx)
    {
        sched.mark_dirty(owner, if parked { Region::Chrome } else { Region::Flows }, WakeReason::BackgroundJob, vis);
    }
    if project::poll_external_sync(s, t, tx, parked, vis, sched) {
        sched.mark_dirty(owner, Region::Chrome, WakeReason::ExternalPoll, vis);
    }
}

fn poll_idle_audit(
    s: &mut State,
    t: f64,
    owner: scheduler::Owner,
    vis: scheduler::Visibility,
    sched: &mut scheduler::FrameScheduler,
) {
    // Quiet background idle audit: only runs for the visible active canvas, throttled to
    // 1.0s when settled (0.25s when pending, 0.12s when X-Ray is on).
    if t < s.editor.next_audit_poll {
        return;
    }
    let pending_audit = s.editor.audit_due_at > 0.0;
    s.editor.next_audit_poll = t + if s.editor.xray_lint {
        0.12
    } else if pending_audit {
        0.25
    } else {
        scheduler::IDLE_AUDIT_POLL_SECS
    };
    let cur_ver = s.editor.scene_audit_ver(s.pack());
    if cur_ver != s.editor.audit_ver {
        if s.editor.interacting() {
            s.editor.audit_pending_ver = cur_ver;
            s.editor.audit_due_at = t + 1.8;
            if s.editor.audit_report.is_some() && !s.editor.xray_lint {
                s.editor.audit_report = None;
                sched.mark_dirty(
                    owner,
                    scheduler::Region::Audit,
                    scheduler::WakeReason::ExternalPoll,
                    vis,
                );
            }
            sched.schedule(
                scheduler::ScheduledTask {
                    owner,
                    region: scheduler::Region::Audit,
                    reason: scheduler::WakeReason::ExternalPoll,
                    next_wake_at: t + 0.45,
                    deadline: Some(scheduler::Deadline::Seconds(s.editor.audit_due_at)),
                },
                vis,
            );
        } else if s.editor.xray_lint {
            let pack = s.pack().clone();
            s.editor.refresh_audit_now(&pack);
            sched.mark_dirty(
                owner,
                scheduler::Region::Audit,
                scheduler::WakeReason::ExternalPoll,
                vis,
            );
        } else if s.editor.audit_pending_ver != cur_ver || s.editor.audit_due_at == 0.0 {
            s.editor.audit_pending_ver = cur_ver;
            s.editor.audit_due_at = t + 1.8;
            s.editor.audit_muted = false;
            if s.editor.audit_report.is_some() {
                s.editor.audit_report = None;
                sched.mark_dirty(
                    owner,
                    scheduler::Region::Audit,
                    scheduler::WakeReason::ExternalPoll,
                    vis,
                );
            }
            sched.schedule(
                scheduler::ScheduledTask {
                    owner,
                    region: scheduler::Region::Audit,
                    reason: scheduler::WakeReason::ExternalPoll,
                    next_wake_at: t + 0.5,
                    deadline: Some(scheduler::Deadline::Seconds(s.editor.audit_due_at)),
                },
                vis,
            );
        } else if t >= s.editor.audit_due_at {
            let pack = s.pack().clone();
            s.editor.refresh_audit_now(&pack);
            sched.mark_dirty(
                owner,
                scheduler::Region::Audit,
                scheduler::WakeReason::ExternalPoll,
                vis,
            );
        } else {
            let rem = (s.editor.audit_due_at - t).clamp(0.15, 0.5);
            sched.schedule(
                scheduler::ScheduledTask {
                    owner,
                    region: scheduler::Region::Audit,
                    reason: scheduler::WakeReason::ExternalPoll,
                    next_wake_at: t + rem,
                    deadline: Some(scheduler::Deadline::Seconds(s.editor.audit_due_at)),
                },
                vis,
            );
        }
    }
}

fn poll_export_job(
    s: &mut State,
    t: f64,
    owner: scheduler::Owner,
    vis: scheduler::Visibility,
    sched: &mut scheduler::FrameScheduler,
) {
    if let Some(job) = &s.editor.job {
        use std::sync::mpsc::TryRecvError;
        match job.try_recv() {
            Ok(result) => {
                s.editor.job = None;
                let outcome = workspace::finish_export(s, result);
                report(s, outcome);
                sched.mark_dirty(
                    owner,
                    scheduler::Region::Chrome,
                    scheduler::WakeReason::BackgroundJob,
                    vis,
                );
            }
            Err(TryRecvError::Empty) => {
                sched.schedule(
                    scheduler::ScheduledTask {
                        owner,
                        region: scheduler::Region::Chrome,
                        reason: scheduler::WakeReason::BackgroundJob,
                        next_wake_at: t + 0.10,
                        deadline: None,
                    },
                    vis,
                );
            }
            Err(_) => {
                s.editor.job = None;
                s.editor.export_record = None;
                report(s, Err("Export interrupted".into()));
                sched.mark_dirty(
                    owner,
                    scheduler::Region::Chrome,
                    scheduler::WakeReason::BackgroundJob,
                    vis,
                );
            }
        }
    }
}

fn poll_session_and_peer(
    s: &mut State,
    t: f64,
    tx: &mut Tx,
    owner: scheduler::Owner,
    vis: scheduler::Visibility,
    sched: &mut scheduler::FrameScheduler,
) {
    if s.editor.peer.is_some() {
        if super::peer::poll(s, tx) {
            sched.mark_dirty(
                owner,
                scheduler::Region::Chrome,
                scheduler::WakeReason::ExternalPoll,
                vis,
            );
        }
        return;
    }
    let e = &mut s.editor;
    let Some(session) = &mut e.session else {
        return;
    };
    if std::mem::take(&mut e.defer_history_publish) && e.publish && e.held.is_empty() {
        sched.schedule(
            scheduler::ScheduledTask {
                owner,
                region: scheduler::Region::Chrome,
                reason: scheduler::WakeReason::ExternalPoll,
                next_wake_at: t + 0.016,
                deadline: None,
            },
            vis,
        );
        return;
    }
    if t < e.next_tick && !e.publish && e.held.is_empty() {
        sched.schedule(
            scheduler::ScheduledTask {
                owner,
                region: scheduler::Region::Chrome,
                reason: scheduler::WakeReason::ExternalPoll,
                next_wake_at: e.next_tick,
                deadline: None,
            },
            vis,
        );
        return;
    }
    e.next_tick = t + 0.09;
    sched.schedule(
        scheduler::ScheduledTask {
            owner,
            region: scheduler::Region::Chrome,
            reason: scheduler::WakeReason::ExternalPoll,
            next_wake_at: t + 0.10,
            deadline: None,
        },
        vis,
    );
    let peers = session.tick(e.cursor[0], e.cursor[1]);
    let mut changed = peers != e.peers;
    e.peers = peers;
    if e.drag.is_none() {
        if e.publish {
            if let Err(err) = session.publish(&e.scene) {
                // Keep this window's work instead of immediately replacing it with the
                // snapshot that just conflicted. Dropping the session releases its leases.
                e.session = None;
                e.held.clear();
                e.peers.clear();
                e.publish = false;
                let copy = project::checkpoint(s, "conflicting-copy");
                s.status = match copy {
                    Ok(()) => format!("{err} · Left local session. Copy kept in Versions."),
                    Err(reason) => format!("{err} · Local edits kept open. {reason}"),
                };
                s.tone = Tone::Bad;
                sched.mark_dirty(
                    owner,
                    scheduler::Region::Chrome,
                    scheduler::WakeReason::ExternalPoll,
                    vis,
                );
                return;
            }
            e.publish = false;
        }
        for id in e.held.drain(..) {
            session.release(id);
        }
        if let Some(remote) = session.receive() {
            if let Err(err) = project::before_sync(e, &s.doc.pack) {
                e.session = None;
                report(s, Err(err));
                sched.mark_dirty(
                    owner,
                    scheduler::Region::Chrome,
                    scheduler::WakeReason::ExternalPoll,
                    vis,
                );
                return;
            }
            let mut remote = remote;
            remote.root = e.file.parent().map(std::path::Path::to_path_buf);
            e.scene = remote;
            e.reset_navigation();
            e.extra.retain(|id| e.scene.nodes.contains_key(*id));
            e.sel = e.sel.filter(|id| e.scene.nodes.contains_key(*id));
            e.changed = true;
            e.undo.clear();
            e.redo.clear();
            sequence::refresh(s);
            changed = true;
        }
    }
    if changed {
        sched.mark_dirty(
            owner,
            scheduler::Region::Chrome,
            scheduler::WakeReason::ExternalPoll,
            vis,
        );
    }
}

/// Computes per-layer edit tags (`"new" | "styled" | "moved"`) and rolled-up ancestor frame counts
/// from a journal entry so the left `LAYERS` rail shows exactly what an agent touched.
pub(super) fn compute_sidebar_edit_markers(
    scene: &Scene,
    entry: &crate::journal::JournalEntry,
) -> (HashMap<String, &'static str>, HashMap<String, usize>) {
    let mut layers: HashMap<String, &'static str> = HashMap::new();
    for uid in &entry.diff.added {
        if !uid.is_empty() {
            layers.insert(uid.clone(), "new");
        }
    }
    for uid in &entry.diff.styled {
        if !uid.is_empty() {
            layers.entry(uid.clone()).or_insert("styled");
        }
    }
    for uid in &entry.diff.moved {
        if !uid.is_empty() {
            layers.entry(uid.clone()).or_insert("moved");
        }
    }
    for tc in &entry.diff.tokens {
        if !tc.uid.is_empty() {
            layers.entry(tc.uid.clone()).or_insert("styled");
        }
    }
    let mut frames: HashMap<String, usize> = HashMap::new();
    for uid in layers.keys() {
        let Some(mut cur_id) = scene.find_by_uid(uid) else {
            continue;
        };
        let mut visited = std::collections::HashSet::new();
        loop {
            if !visited.insert(cur_id) {
                break;
            }
            let Some(node) = scene.nodes.get(cur_id) else {
                break;
            };
            if node.is_frame()
                && let Some(ref fuid) = node.uid
                && !fuid.is_empty()
            {
                *frames.entry(fuid.clone()).or_insert(0) += 1;
            }
            let Some(parent_id) = node.parent else {
                break;
            };
            cur_id = parent_id;
        }
    }
    (layers, frames)
}

fn target_ids(target: &controls::Target, scene: &Scene) -> Vec<Id> {
    match target {
        controls::Target::Layer(id) if scene.nodes.contains_key(*id) => vec![*id],
        controls::Target::Group(id) => scene.group_members(id),
        _ => vec![],
    }
}

fn target_path(target: &controls::Target, scene: &Scene) -> Vec<controls::Target> {
    let Some(id) = target_ids(target, scene).first().copied() else {
        return vec![];
    };
    let Some(n) = scene.nodes.get(id) else {
        return vec![];
    };
    let mut frames = Vec::new();
    let mut cur = n.parent;
    let mut depth = 0usize;
    while let Some(frame) = cur {
        if depth > 16 {
            break;
        }
        frames.push(controls::Target::Layer(frame));
        depth += 1;
        cur = scene.nodes.get(frame).and_then(|node| node.parent);
    }
    frames.reverse();
    let mut path = Vec::with_capacity(frames.len() + n.groups.len() + 1);
    path.extend(frames);
    path.extend(n.groups.iter().map(|g| controls::Target::Group(g.id.clone())));
    path.push(controls::Target::Layer(id));
    if let Some(i) = path.iter().position(|t| t == target) {
        path.truncate(i + 1);
    }
    path
}

/// Renders the `LAYERS` tree with inline amber review markers on edited rows and rolled-up
/// `✦ {n}` counts on collapsed frames.
fn layer_tree_with_markers(s: &State, mut list: El) -> El {
    use controls::Target::{Group, Layer};
    let e = &s.editor;
    let mut children: HashMap<Option<controls::Target>, Vec<controls::Target>> = HashMap::new();
    let mut seen = std::collections::HashSet::new();
    let mut names = HashMap::new();
    for &id in e.scene.order.iter().rev() {
        let n = &e.scene.nodes[id];
        let mut parent = n.parent.map(Layer);
        for g in &n.groups {
            let item = Group(g.id.clone());
            if seen.insert(item.clone()) {
                names.insert(item.clone(), g.name.clone());
                children.entry(parent).or_default().push(item.clone());
            }
            parent = Some(item);
        }
        children.entry(parent).or_default().push(Layer(id));
    }
    let mut items = children
        .remove(&None)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|item| (item, 0usize))
        .collect::<Vec<_>>();
    let current = e.current();
    let hovered = e.nav.hover_target();
    let hover_path = hovered.map(|t| target_path(t, &e.scene)).unwrap_or_default();
    let selected = e
        .selection()
        .into_iter()
        .collect::<std::collections::HashSet<_>>();
    let mut master_of: HashMap<&str, Id> = HashMap::with_capacity(e.scene.components.len());
    for &oid in &e.scene.order {
        if let Some(inst) = e.scene.nodes.get(oid).and_then(|n| n.instance.as_ref()) {
            master_of.entry(inst.component_id.as_str()).or_insert(oid);
        }
    }
    while let Some((item, depth)) = items.pop() {
        let nested = children.remove(&Some(item.clone())).unwrap_or_default();
        let collapsed = e.nav.collapsed.contains(&item);
        let expandable = !nested.is_empty();
        if !collapsed {
            items.extend(nested.into_iter().rev().map(|child| (child, depth + 1)));
        }
        let (suffix, name, member, pigment) = match &item {
            Layer(id) => {
                let n = &e.scene.nodes[*id];
                (
                    format!("{id:?}"),
                    n.label().to_owned(),
                    selected.contains(id),
                    Some(hexc(s.pack().palette.get(&n.fill).unwrap_or(&n.fill))),
                )
            }
            Group(id) => (
                id.clone(),
                names.remove(&item).unwrap_or_default(),
                false,
                None,
            ),
        };
        let chosen = current.as_ref() == Some(&item) || (member && current.is_none());
        let over = hovered == Some(&item);
        let is_frame = matches!(item, Layer(id) if e.scene.nodes.get(id).is_some_and(Node::is_frame));
        let container = matches!(item, Group(_)) || is_frame;
        let key = if matches!(item, Group(_)) {
            format!("group-{suffix}")
        } else {
            format!("layer-{suffix}")
        };
        let edit_kind = match &item {
            Layer(id) => e.scene.nodes[*id]
                .uid
                .as_deref()
                .and_then(|u| e.edited_layers.get(u).copied()),
            Group(_) => None,
        };
        let collapsed_frame_count = match &item {
            Layer(id) if collapsed && is_frame => e.scene.nodes[*id]
                .uid
                .as_deref()
                .and_then(|u| e.edited_frames.get(u).copied())
                .filter(|&n| n > 0),
            _ => None,
        };
        let fill = if chosen {
            0x283c58
        } else if over {
            0x203345
        } else if member {
            0x1b2735
        } else {
            PANEL
        };
        let ink = if over || hover_path.contains(&item) {
            BLUE
        } else if chosen || container || member {
            INK
        } else {
            DIM
        };
        let target = item.clone();
        let pick = item.clone();
        let inside = item.clone();
        let context = item.clone();
        let mut line = row()
            .key(key)
            .ml(depth.min(5) as f32 * 8.)
            .h(if s.shell.prefs.compact_layers { 26. } else { 32. })
            .px(5.)
            .gap(5.)
            .center_y()
            .radius(5.)
            .fill(c(fill))
            .hover(c(if chosen { 0x314967 } else { 0x203345 }))
            .role("button")
            .label(&name)
            .on_hover_change(move |s: &mut State, over, tx| {
                controls::list_hover(&mut s.editor, &target, over, tx)
            })
            .on_press(move |s: &mut State, tx: &mut Tx| {
                tx.instant();
                s.editor.select_list_row(pick.clone(), tx.mods());
            })
            .on_secondary_press(move |s: &mut State, p, tx| {
                tx.instant();
                if s.editor.interacting() {
                    return;
                }
                let selected = s.editor.selection();
                if !target_ids(&context, &s.editor.scene)
                    .iter()
                    .all(|id| selected.contains(id))
                {
                    s.editor.select_target(Some(context.clone()), false);
                }
                navigation::context(s, [p.x, p.y], tx);
            })
            .on_double_press(move |s: &mut State, tx: &mut Tx| {
                tx.instant();
                s.editor.select_target(Some(inside.clone()), false);
                Editor::rename_target(s, tx);
            });
        if edit_kind.is_some() || collapsed_frame_count.is_some() {
            line = line.child(el().w(2.).h(14.).radius(1.).fill(c(0xf2b950)));
        }
        if expandable {
            let group = item.clone();
            line = line.child(
                el().key(format!("fold-{suffix}"))
                    .role("button")
                    .label(if collapsed { "Expand" } else { "Collapse" })
                    .focusable(true)
                    .center()
                    .radius(5.)
                    .hover(c(HOVER))
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        tx.instant();
                        let closed = &mut s.editor.nav.collapsed;
                        if !closed.remove(&group) {
                            closed.insert(group.clone());
                        }
                    })
                    .child(label(if collapsed { "›" } else { "⌄" }, 13., 500., INK))
                    .px(3.)
                    .w(17.)
                    .h(22.),
            );
        }
        let row_meta = match &item {
            Layer(id) => {
                let id = *id;
                let node = &e.scene.nodes[id];
                let is_inst = node.instance.is_some();
                let is_slot = node.slot_id.is_some();
                let is_dim_part = node.part_id.is_some() && !is_inst && !is_slot;
                Some((id, node.hidden, node.locked, is_inst, is_slot, is_dim_part))
            }
            Group(_) => None,
        };
        let label_ink = if row_meta.is_some_and(|(_, hidden, _, _, _, _)| hidden) {
            0x5d646d
        } else if row_meta.is_some_and(|(_, _, _, is_inst, _, _)| is_inst) {
            0xb28cff
        } else if row_meta.is_some_and(|(_, _, _, _, is_slot, _)| is_slot) {
            0xdac8ff
        } else if row_meta.is_some_and(|(_, _, _, _, _, is_dim_part)| is_dim_part) {
            0x848d99
        } else {
            ink
        };
        match &item {
            Layer(id) => {
                let node = &e.scene.nodes[*id];
                if let Some(inst) = &node.instance {
                    let is_master = master_of.get(inst.component_id.as_str()) == Some(id);
                    line = line.child(chrome::glyph_sized(
                        if is_master { chrome::COMPONENTS } else { chrome::DIAMOND },
                        0xb28cff,
                        13.,
                    ));
                } else if node.is_frame() {
                    if let Some(flow) = &node.flow {
                        let flow_svg = match flow.axis {
                            crate::arrangement::Axis::Horizontal => chrome::COLUMNS,
                            crate::arrangement::Axis::Vertical => chrome::ROWS,
                        };
                        line = line.child(chrome::glyph_sized(flow_svg, label_ink, 13.));
                    } else {
                        line = line.child(chrome::glyph_sized(chrome::FRAME, label_ink, 14.));
                    }
                } else if node.is_mask {
                    line = line.child(label("◐", 12.5, 650., 0x6ce3ad).w(14.));
                } else if node.text.is_some() {
                    line = line.child(chrome::glyph_sized(chrome::LETTER, label_ink, 13.));
                } else if node.image.is_some() {
                    line = line.child(chrome::glyph_sized(chrome::IMAGES, label_ink, 14.));
                } else {
                    let svg = match node.name.as_str() {
                        "Circle" => chrome::CIRCLE,
                        "Triangle" => chrome::TRIANGLE,
                        "Diamond" => chrome::DIAMOND,
                        "Path" => chrome::NIB,
                        _ => chrome::RECTANGLE,
                    };
                    line = line.child(chrome::glyph_sized(svg, label_ink, 13.));
                    if let Some(color) = pigment {
                        line = line.child(
                            el().size(7., 7.)
                                .border(1., c(0x525c68))
                                .radius(2.)
                                .fill(color),
                        );
                    }
                }
            }
            Group(_) => {
                line = line.child(
                    el().size(13., 13.)
                        .border(1., c(ink))
                        .radius(2.)
                        .px(3.)
                        .center_y()
                        .child(el().size(6., 6.).border(1., c(ink)).radius(1.)),
                );
            }
        }
        let mut row_el = line.child(
            label(name.clone(), 13., if container { 600. } else { 475. }, label_ink)
                .grow(1.)
                .min_w(0.)
                .truncate(),
        );
        if let Some(cnt) = collapsed_frame_count {
            row_el = row_el.child(
                label(format!("✦ {cnt}"), 9.5, 650., 0xf7c96e)
                    .px(4.)
                    .py(1.)
                    .radius(3.)
                    .fill(c(0x3e2d10))
                    .border(1., Color::srgb_u8(242, 185, 80).alpha(0.55)),
            );
        } else if let Some(kind) = edit_kind {
            let (pill_ink, pill_fill) = match kind {
                "new" => (0xffe3a8, 0x463210),
                "moved" => (0xf0c27b, 0x342614),
                _ => (0xf7c96e, 0x3b2a10),
            };
            row_el = row_el.child(
                label(kind, 9.5, 600., pill_ink)
                    .px(4.)
                    .py(1.)
                    .radius(3.)
                    .fill(c(pill_fill)),
            );
        }
        if row_meta.is_some_and(|(_, _, _, _, is_slot, _)| is_slot) {
            row_el = row_el.child(
                label("Slot", 10., 600., 0xd5c4ff)
                    .px(4.)
                    .py(1.)
                    .radius(3.)
                    .fill(c(0x30264a)),
            );
        }
        if let Some((id, _, _, _, _, _)) = row_meta {
            let n = &e.scene.nodes[id];
            if n.explore {
                row_el = row_el.child(
                    label("Explore", 9.5, 600., 0xffb38a)
                        .px(4.)
                        .py(1.)
                        .radius(3.)
                        .fill(c(0x3e261c)),
                );
            } else if n.is_frame()
                && let Some(kind) = crate::lint::frame_draft_kind_fast(n, expandable)
            {
                let txt = if kind == crate::lint::DraftKind::Explicit {
                    "WIP"
                } else {
                    "WIP·"
                };
                row_el = row_el.child(
                    label(txt, 9.5, 600., 0xb8c0cc)
                        .px(4.)
                        .py(1.)
                        .radius(3.)
                        .fill(c(0x2a2f38)),
                );
            } else if n.declared_break.is_some()
                || n.instance
                    .as_ref()
                    .is_some_and(|i| i.declared_break.is_some())
            {
                row_el = row_el.child(
                    label("Delib", 9.5, 600., 0xd5c4ff)
                        .px(4.)
                        .py(1.)
                        .radius(3.)
                        .fill(c(0x362952)),
                );
            }
        }
        if let Some((id, hidden, locked, _, _, _)) = row_meta {
            let mut lck = el()
                .key(format!("lock-{suffix}"))
                .role("button")
                .label(if locked { "Unlock layer" } else { "Lock layer" })
                .size(20., 20.)
                .center()
                .radius(4.)
                .hover(c(HOVER))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.instant();
                    let mut next = s.editor.scene.clone();
                    if let Some(n) = next.nodes.get_mut(id) {
                        n.locked = !n.locked;
                        let msg = if n.locked { "Locked layer" } else { "Unlocked layer" };
                        let old = std::mem::replace(&mut s.editor.scene, next);
                        s.editor.record(old);
                        report(s, Ok(msg.into()));
                    }
                })
                .child(chrome::glyph_sized(
                    if locked { chrome::LOCK } else { chrome::UNLOCK },
                    if locked { 0xff9f68 } else { DIM },
                    13.,
                ));
            if !locked {
                lck = lck.group_opacity(0.0, 1.0);
            }
            let mut vis = el()
                .key(format!("vis-{suffix}"))
                .role("button")
                .label(if hidden { "Show layer" } else { "Hide layer" })
                .size(20., 20.)
                .center()
                .radius(4.)
                .hover(c(HOVER))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.instant();
                    let mut next = s.editor.scene.clone();
                    if let Some(n) = next.nodes.get_mut(id) {
                        n.hidden = !n.hidden;
                        let label = if n.hidden { "Hidden" } else { "Visible" };
                        let res = s.editor.commit_scene(next).map(|_| format!("Layer {label}"));
                        report(s, res);
                    }
                })
                .child(chrome::glyph_sized(
                    chrome::EYE,
                    if hidden { 0x5d646d } else { DIM },
                    13.,
                ));
            if !hidden {
                vis = vis.group_opacity(0.0, 1.0);
            }
            row_el = row_el.hover_group().child(lck).child(vis);
        }
        list = list.child(row_el);
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    #[test]
    fn large_scene_zoom_reuses_artwork_bounds_without_clipping() {
        let viewport = [1200., 800.];
        assert!(camera_cull(256, viewport, [0., 0.], 1.).is_none());
        let initial = camera_cull(306, viewport, [0., 0.], 1.).unwrap();
        for step in 55..=185 {
            let ratio = step as f32 / 100.;
            let pan = [600. * (1. - ratio), 400. * (1. - ratio)];
            let bounds = camera_cull(306, viewport, pan, ratio).unwrap();
            assert_eq!(bounds.map(f32::to_bits), initial.map(f32::to_bits));
            for shift in -150..=150 {
                let x = shift as f32 * 37.;
                let y = shift as f32 * -71.;
                let [l, t, r, b] = camera_cull(306, viewport, [x, y], ratio).unwrap();
                assert!(l <= (-x - 2.) / ratio && t <= (-y - 2.) / ratio);
                assert!(r >= (1202. - x) / ratio && b >= (829. - y) / ratio);
            }
        }
    }

    #[test]
    fn sidebar_edit_markers_map_diff_roll_up_frames_and_clear() {
        let mut scene = Scene::default();
        let outer = scene.add(Node::new("Frame", 0., 0.));
        scene.nodes[outer].uid = Some("frame-outer".into());
        let inner = scene.add(Node::new("Frame", 20., 20.));
        scene.nodes[inner].uid = Some("frame-inner".into());
        scene.nodes[inner].parent = Some(outer);

        let added = scene.add(Node::new("Rectangle", 10., 10.));
        scene.nodes[added].uid = Some("layer-new".into());
        scene.nodes[added].parent = Some(inner);

        let styled = scene.add(Node::new("Rectangle", 60., 10.));
        scene.nodes[styled].uid = Some("layer-styled".into());
        scene.nodes[styled].parent = Some(inner);

        let moved = scene.add(Node::new("Rectangle", 10., 80.));
        scene.nodes[moved].uid = Some("layer-moved".into());
        scene.nodes[moved].parent = Some(outer);

        let token_only = scene.add(Node::new("Rectangle", 60., 80.));
        scene.nodes[token_only].uid = Some("layer-token".into());
        scene.nodes[token_only].parent = Some(outer);

        let entry = crate::journal::JournalEntry {
            actor: "claude".into(),
            page: "main".into(),
            diff: crate::journal::FrameDiff {
                added: vec!["layer-new".into()],
                styled: vec!["layer-styled".into()],
                moved: vec!["layer-moved".into()],
                tokens: vec![
                    crate::journal::TokenChange {
                        uid: "layer-new".into(),
                        prop: "fill".into(),
                        before: "ink".into(),
                        after: "accent".into(),
                        token: true,
                    },
                    crate::journal::TokenChange {
                        uid: "layer-token".into(),
                        prop: "fill".into(),
                        before: "ink".into(),
                        after: "accent".into(),
                        token: true,
                    },
                ],
                ..Default::default()
            },
            ..Default::default()
        };

        let (layers, frames) = compute_sidebar_edit_markers(&scene, &entry);
        assert_eq!(layers.get("layer-new"), Some(&"new"));
        assert_eq!(layers.get("layer-styled"), Some(&"styled"));
        assert_eq!(layers.get("layer-moved"), Some(&"moved"));
        assert_eq!(layers.get("layer-token"), Some(&"styled"));
        // `frame-inner` holds 2 edited children; `frame-outer` rolls up all 4 edited descendants.
        assert_eq!(frames.get("frame-inner"), Some(&2));
        assert_eq!(frames.get("frame-outer"), Some(&4));

        let mut ed = Editor::default();
        ed.edited_layers = layers;
        ed.edited_frames = frames;
        ed.edited_actor = Some("claude".into());
        ed.clear_edit_markers();
        assert!(ed.edited_layers.is_empty());
        assert!(ed.edited_frames.is_empty());
        assert!(ed.edited_actor.is_none());
    }
    fn click(rt: &mut Runtime<State>, key: &str) {
        match key {
            "Circle"=>click(rt,"shapes"),
            "in"=>click(rt,"zoom"),
            "look-1"=>click(rt,"presets"),
            _ if key.starts_with("tab-")=>click(rt,"spaces"),
            _=>{}
        }
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..3 {
            rt.frame(1. / 60.);
        }
    }
    #[test]
    fn external_agent_cursors_render_independent_of_local_session_and_filter_page() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-ext-cursors-rune-{}-{}",
            std::process::id(),
            crate::agent_presence::now_ms()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("atomic.json");
        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        open(&mut s, path.clone()).unwrap();
        // Local Session is intentionally OFF.
        assert!(s.editor.session.is_none());
        let pid = s.editor.scene.project_id.clone();
        let now = crate::agent_presence::now_ms();

        // Write 2 active cursors on main (one working focus, one branch proposal),
        // 1 on another page ("poster"), 1 expired, and 1 for another project.
        let main_commit = crate::agent_presence::AgentPresenceRecord {
            ephemeral: true,
            schema_version: crate::agent_presence::SCHEMA_VERSION,
            actor_key: "claude:run-main".into(),
            actor_id: "run-main".into(),
            display_name: "Claude · Main".into(),
            color_index: 0,
            project_id: pid.clone(),
            page_id: "main".into(),
            mode: crate::agent_presence::PresenceMode::Working,
            branch_id: None,
            action: crate::agent_presence::PresenceAction::Draw,
            targets: vec![],
            receipts: vec![],
            target_ids: vec!["n1".into()],
            target_label: Some("Hero".into()),
            bounds: Some([20.0, 20.0, 220.0, 120.0]),
            point: Some([220.0, 20.0]),
            added_count: 2,
            changed_count: 2,
            updated_at_ms: now,
            expires_at_ms: now + 20_000,
        };
        let branch_prop = crate::agent_presence::AgentPresenceRecord {
            actor_key: "codex:run-prop".into(),
            actor_id: "run-prop".into(),
            display_name: "Codex · Alt".into(),
            color_index: 1,
            mode: crate::agent_presence::PresenceMode::BranchProposal,
            branch_id: Some("alt-hero".into()),
            action: crate::agent_presence::PresenceAction::Fill,
            bounds: Some([260.0, 40.0, 420.0, 140.0]),
            point: Some([420.0, 40.0]),
            added_count: 0,
            changed_count: 1,
            ..main_commit.clone()
        };
        let other_page = crate::agent_presence::AgentPresenceRecord {
            actor_key: "gemini:run-poster".into(),
            actor_id: "run-poster".into(),
            display_name: "Gemini · Poster".into(),
            page_id: "poster".into(),
            ..main_commit.clone()
        };
        let expired = crate::agent_presence::AgentPresenceRecord {
            actor_key: "claude:expired".into(),
            actor_id: "expired".into(),
            display_name: "Expired".into(),
            expires_at_ms: now.saturating_sub(1_000),
            ..main_commit.clone()
        };
        let other_proj = crate::agent_presence::AgentPresenceRecord {
            actor_key: "claude:other-proj".into(),
            actor_id: "other-proj".into(),
            display_name: "OtherProj".into(),
            project_id: "different-project-id".into(),
            ..main_commit.clone()
        };
        for rec in [&main_commit, &branch_prop, &other_page, &expired, &other_proj] {
            crate::agent_presence::write_record(&dir, rec).unwrap();
        }

        // Refresh cursors with reduce_motion = true.
        s.shell.prefs.reduce_motion = true;
        project::refresh_external_cursors(&mut s.editor, true, 0., now);
        assert_eq!(s.editor.external_cursors.len(), 2);

        let mut rt = Runtime::new(
            s,
            super::super::view,
            (1100., 720.),
            Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        // Frame 1 populates editor.viewport via on_layout; frame 2 renders viewport-clamped overlays.
        rt.frame(1. / 60.);
        rt.frame(1. / 60.);
        let pos_before = rt
            .find("ext-cursor-claude:run-main")
            .expect("working cursor must render");
        assert!(rt.find("ext-cursor-codex:run-prop").is_some(), "branch proposal cursor must render");
        assert!(rt.find("ext-cursor-gemini:run-poster").is_none(), "other page cursor must be filtered");
        assert!(rt.find("ext-cursor-claude:expired").is_none(), "expired cursor must be filtered");
        assert!(rt.find("ext-cursor-claude:other-proj").is_none(), "other project cursor must be filtered");

        // Pan + zoom must keep MemoVerifyMode::STRICT passing and move the rendered cursor.
        rt.state.editor.pan = [40., 60.];
        rt.state.editor.z = 1.1;
        rt.invalidate();
        rt.frame(1. / 60.);
        let pos_after = rt
            .find("ext-cursor-claude:run-main")
            .expect("main commit cursor must stay rendered after pan/zoom");
        assert_ne!(pos_before, pos_after, "pan/zoom must transform cursor screen position");
        assert!(rt.find("ext-cursor-codex:run-prop").is_some());

        // Branch view filters strictly to the viewed branch's cursors.
        let other_branch = crate::agent_presence::AgentPresenceRecord {
            actor_key: "gemini:run-other-branch".into(),
            actor_id: "run-other-branch".into(),
            display_name: "Gemini · OtherBranch".into(),
            color_index: 2,
            mode: crate::agent_presence::PresenceMode::BranchProposal,
            branch_id: Some("other-branch".into()),
            action: crate::agent_presence::PresenceAction::Type,
            bounds: Some([440.0, 40.0, 620.0, 140.0]),
            point: Some([620.0, 40.0]),
            added_count: 1,
            changed_count: 1,
            ..main_commit.clone()
        };
        crate::agent_presence::write_record(&dir, &other_branch).unwrap();
        rt.state.editor.external_cursors_stamp = (0, 0);
        project::refresh_external_cursors(&mut rt.state.editor, true, 1., now);
        rt.state.editor.branch_preview = Some(crate::branches::BranchFile {
            schema_version: 1,
            id: "alt-hero".into(),
            status: crate::branches::BranchStatus::Pending,
            base_project_id: pid.clone(),
            provenance: None,
            scene: rt.state.editor.scene.clone(),
            style: rt.state.pack().clone(),
            taste_conflicts: Vec::new(),
            updated_at_ms: now,
        });
        rt.state.editor.branch_compare_mode = workspace::BRANCH_VIEW;
        rt.invalidate();
        rt.frame(1. / 60.);
        assert!(rt.find("ext-cursor-codex:run-prop").is_some(), "matching branch cursor must render in branch view");
        assert!(rt.find("ext-cursor-gemini:run-other-branch").is_none(), "unrelated branch cursor must be filtered in branch view");
        assert!(rt.find("ext-cursor-claude:run-main").is_none(), "main commit cursor must be filtered in branch view");
        rt.state.editor.branch_preview = None;

        // Unsaved local edits (changed == true) are preserved untouched when refreshing external cursors.
        rt.state.editor.changed = true;
        let local_nodes_before = rt.state.editor.scene.order.len();
        rt.state.editor.external_cursors_stamp = (0, 0);
        project::refresh_external_cursors(&mut rt.state.editor, true, 1., now);
        assert!(rt.state.editor.changed, "refreshing external cursors must preserve unsaved local edits");
        assert_eq!(rt.state.editor.scene.order.len(), local_nodes_before);

        // Switching active page to "poster" filters strictly to poster's cursor.
        rt.state.editor.page.pages.active = "poster".into();
        rt.state.editor.external_cursors_stamp = (0, 0);
        project::refresh_external_cursors(&mut rt.state.editor, true, 1., now);
        rt.invalidate();
        rt.frame(1. / 60.);
        assert!(rt.find("ext-cursor-gemini:run-poster").is_some(), "poster cursor must appear after page switch");
        assert!(rt.find("ext-cursor-claude:run-main").is_none(), "main cursor must disappear after page switch");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn switching_preserves_context() {
        let dir = std::env::temp_dir().join(format!("atomic-tabs-{}", std::process::id()));
        let path = dir.join("atomic.json");
        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        open(&mut s, path.clone()).unwrap();
        let mut rt = Runtime::new(
            s,
            super::super::view,
            (1100., 720.),
            Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.frame(0.);
        click(&mut rt, "Circle");
        click(&mut rt, "stage");
        let id = rt.state.editor.sel.unwrap();

        click(&mut rt, "in");
        click(&mut rt, "ask");
        rt.state.editor.prompt = TextEdit::new("move this circle");
        let z = rt.state.editor.z;
        let pan = rt.state.editor.pan;
        click(&mut rt, "tab-System");
        assert_eq!(rt.state.role, rt.state.editor.scene.nodes[id].fill);
        click(&mut rt, "look-1");
        for name in ["Mood", "Exports", "Versions", "Design"] {
            click(&mut rt, &format!("tab-{name}"));
            assert_eq!(format!("{:?}", rt.state.editor.tab), name);
        }
        let e = &rt.state.editor;
        assert_eq!((e.z, e.pan, e.sel), (z, pan, Some(id)));
        assert_eq!(e.prompt.text, "move this circle");
        assert!(e.ask);
        assert!(!path.exists());
        click(&mut rt, "save");
        click(&mut rt, "tab-Versions");
        click(&mut rt, "entry-0");
        assert!(rt.state.editor.preview.is_some());
        click(&mut rt, "restore");
        assert_eq!(rt.state.editor.tab, workspace::Tab::Design);
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn draw_drag_undo_save_reopen_and_export() {
        let dir = std::env::temp_dir().join(format!("atomic-window-{}", std::process::id()));
        let path = dir.join("atomic.json");
        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        open(&mut s, path.clone()).unwrap();
        let mut rt = Runtime::new(
            s,
            super::super::view,
            (1280., 820.),
            Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.frame(0.);
        click(&mut rt, "Circle");
        click(&mut rt, "stage");
        let id = rt.state.editor.sel.unwrap();
        let before = rt.state.editor.scene.nodes[id].x;
        let e = &rt.state.editor;
        let r = e.scene.nodes[id].bounds();
        let (cx, cy) = rt.find("stage").unwrap();
        let x = cx - e.viewport[0] / 2. + e.pan[0] + r.center().x as f32 * e.z;
        let y = cy - e.viewport[1] / 2. + e.pan[1] + r.center().y as f32 * e.z;
        rt.pointer_down(x, y);
        rt.pointer_move(x + 45., y + 36.);
        rt.pointer_up(x + 45., y + 36.);
        rt.frame(0.02);
        assert!(rt.state.editor.scene.nodes[id].x > before + 5.);
        click(&mut rt, "undo");
        assert_eq!(rt.state.editor.scene.nodes[id].x, before);
        click(&mut rt, "redo");
        click(&mut rt, "save");
        assert!(!rt.state.editor.changed);
        let svg = rt.state.editor.scene.svg(&rt.state.pack().palette);
        let doc = roxmltree::Document::parse(&svg).unwrap();
        assert_eq!(
            doc.descendants().filter(|n| n.has_tag_name("path")).count(),
            4
        );
        open(&mut rt.state, path).unwrap();
        assert_eq!(rt.state.editor.scene.svg(&rt.state.pack().palette), svg);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn moving_one_layer_rebuilds_only_the_layers_painted_with_it() {
        let dir = std::env::temp_dir().join(format!("atomic-runs-{}", uuid::Uuid::new_v4()));
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        open(&mut s, dir.join("atomic.json")).unwrap();
        let mut frame = Node::new("Frame", 0., 0.);
        frame.frame = true;
        frame.clip_content = true;
        let frame = s.editor.scene.add(frame);
        let ids: Vec<Id> = (0..200)
            .map(|i| {
                let mut n = Node::new("Square", (i % 20) as f64 * 10., (i / 20) as f64 * 10.);
                n.parent = Some(frame);
                s.editor.scene.add(n)
            })
            .collect();
        let mut rt = Runtime::new(s, super::super::view, (1200., 800.), Env { system_dark: true, scale: 1. });
        rt.frame(0.);
        rt.frame(1. / 60.);
        let built = |rt: &mut Runtime<State>, f: &dyn Fn(&mut Scene)| {
            LAYERS_BUILT.with(|n| n.set(0));
            rt.update(|s, _| f(&mut s.editor.scene));
            rt.frame(1. / 60.);
            LAYERS_BUILT.with(|n| n.get())
        };
        let one = ids[100];
        let moved = built(&mut rt, &|scene| scene.nodes[one].x += 5.);
        assert!((1..=LAYER_RUN).contains(&moved), "{moved} layers built");
        let lists = controls::LISTS_BUILT.with(|n| n.get());
        built(&mut rt, &|scene| scene.nodes[one].y += 5.);
        assert_eq!(controls::LISTS_BUILT.with(|n| n.get()), lists, "moving a layer rebuilt the Layers list");
        let rows = controls::ROWS_BUILT.with(|n| n.get());
        built(&mut rt, &|scene| scene.nodes[one].frame_title = Some("New name".into()));
        assert_eq!(controls::LISTS_BUILT.with(|n| n.get()), lists + 1);
        assert_eq!(controls::ROWS_BUILT.with(|n| n.get()), rows + 1);
        // What a layer takes from its frame still reaches every layer.
        assert!(built(&mut rt, &|scene| scene.nodes[frame].corner_radius = Some(12.)) >= 200);
        assert!(built(&mut rt, &|scene| scene.nodes[frame].hidden = true) >= 200);
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        built(&mut rt, &|scene| scene.nodes[frame].hidden = false);
        built(&mut rt, &|scene| scene.nodes[one].is_mask = true);
        built(&mut rt, &|scene| scene.nodes[one].x += 5.);
        assert!(rt.stale_memo_reuses().is_empty(), "{:?}", rt.stale_memo_reuses());
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn memoized_subtrees_invalidate_without_stale_visuals() {
        let dir = std::env::temp_dir().join(format!("atomic-memo-{}", uuid::Uuid::new_v4()));
        let path = dir.join("atomic.json");
        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        open(&mut s, path.clone()).unwrap();
        let mut rt = Runtime::new(
            s,
            super::super::view,
            (1200., 800.),
            Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        rt.frame(1. / 60.);

        // 1. hide_grid toggle removes and restores the dot-grid immediately.
        let grid_key = format!("stage-dot-grid-{}", rt.state.tab_id);
        assert!(rt.find(&grid_key).is_some());
        rt.update(|s, _| s.shell.prefs.hide_grid = true);
        rt.frame(1. / 60.);
        assert!(rt.find(&grid_key).is_none());
        rt.update(|s, _| s.shell.prefs.hide_grid = false);
        rt.frame(1. / 60.);
        assert!(rt.find(&grid_key).is_some());

        // 2. Pan and zoom update stage + dot-grid without stale memo hits.
        rt.update(|s, _| {
            s.editor.pan[0] += 13.;
            s.editor.pan[1] -= 7.;
        });
        rt.frame(1. / 60.);
        rt.update(|s, _| s.editor.z *= 1.5);
        rt.frame(1. / 60.);

        // 2b. Kinetic wheel pan, Shift+wheel sideways pan, cursor-anchored log-zoom, and LOD settle.
        rt.update(|s, tx| {
            s.editor.sel = None;
            s.editor.extra.clear();
            s.editor.nav.hover = None;
            let start_pan = s.editor.pan;
            s.editor.apply_wheel_input(
                0.0,
                -120.0,
                400.0,
                300.0,
                rune::Mods::default(),
                false,
                true,
                false,
                tx,
            );
            assert!(s.editor.cam.gliding, "notched wheel must start smooth kinetic glide");
            assert!(
                (s.editor.pan[1] - start_pan[1]).abs() > 5.0
                    && (s.editor.pan[1] - (start_pan[1] - 120.0)).abs() > 20.0,
                "frame-0 micro-step should move immediately without teleporting full notch"
            );
            // Shift+wheel sideways pan accumulates onto X smoothly.
            s.editor.apply_wheel_input(
                0.0,
                90.0,
                400.0,
                300.0,
                rune::Mods { shift: true, ..rune::Mods::default() },
                false,
                true,
                false,
                tx,
            );
            assert!((s.editor.cam.target_pan[0] - (start_pan[0] + 90.0)).abs() < 1e-3);
            // Step ticks until settled.
            let mut t = 1.0;
            for _ in 0..80 {
                t += 1.0 / 120.0;
                s.editor.tick_camera(t, tx, false);
                if !s.editor.cam.gliding {
                    break;
                }
            }
            assert!(!s.editor.cam.gliding, "kinetic pan glide must settle cleanly");
            assert!((s.editor.pan[0] - (start_pan[0] + 90.0)).abs() < 0.5);
            assert!((s.editor.pan[1] - (start_pan[1] - 120.0)).abs() < 0.5);

            // Cursor-anchored smooth log-zoom keeps world point locked and holds LOD bucket until rest.
            let lod_before = s.editor.effective_render_z();
            let anchor = [420.0_f32, 310.0_f32];
            let world_before = s.editor.point(anchor[0], anchor[1]);
            s.editor.apply_wheel_input(
                0.0,
                120.0,
                anchor[0],
                anchor[1],
                rune::Mods { cmd: true, ..rune::Mods::default() },
                false,
                true,
                false,
                tx,
            );
            assert_eq!(
                s.editor.effective_render_z(),
                lod_before,
                "active zoom within octave must keep LOD bucket constant (zero re-tessellation!)"
            );
            for _ in 0..80 {
                t += 1.0 / 120.0;
                s.editor.tick_camera(t, tx, false);
                let w_mid = s.editor.point(anchor[0], anchor[1]);
                assert!(
                    (w_mid[0] - world_before[0]).abs() < 0.5
                        && (w_mid[1] - world_before[1]).abs() < 0.5,
                    "cursor world anchor must stay locked during log-zoom glide"
                );
                if !s.editor.cam.gliding {
                    break;
                }
            }
            assert!(!s.editor.cam.gliding);
            // After settle window, LOD snaps crisp to final zoom.
            t += 0.25;
            s.editor.tick_camera(t, tx, false);
            assert!((s.editor.effective_render_z() - s.editor.z).abs() < 1e-4);

            // Precision trackpad (precise=true, notch=false) applies 1:1 with zero glide lag.
            let p_before = s.editor.pan;
            s.editor.apply_wheel_input(
                17.5,
                -23.25,
                400.0,
                300.0,
                rune::Mods::default(),
                true,
                false,
                false,
                tx,
            );
            assert!(!s.editor.cam.gliding, "precision trackpad must stay 1:1 with zero glide lag");
            assert!((s.editor.pan[0] - (p_before[0] + 17.5)).abs() < 1e-3);
            assert!((s.editor.pan[1] - (p_before[1] - 23.25)).abs() < 1e-3);
        });
        rt.frame(1. / 60.);

        // 3. Selection change (layer -> frame -> none) invalidates rail & stage artwork.
        let frame_id = rt
            .state
            .editor
            .scene
            .order
            .iter()
            .copied()
            .find(|&id| rt.state.editor.scene.nodes[id].is_frame())
            .unwrap();
        let shape_id = rt
            .state
            .editor
            .scene
            .order
            .iter()
            .copied()
            .find(|&id| !rt.state.editor.scene.nodes[id].is_frame())
            .unwrap();
        rt.update(|s, _| {
            s.editor.sel = Some(frame_id);
            s.editor.extra.clear();
        });
        rt.frame(1. / 60.);
        rt.update(|s, _| {
            s.editor.sel = Some(shape_id);
        });
        rt.frame(1. / 60.);
        rt.update(|s, _| {
            s.editor.sel = None;
        });
        rt.frame(1. / 60.);

        // 4. Scene edit (position + fill + name) invalidates rail & artwork.
        rt.update(|s, _| {
            let n = &mut s.editor.scene.nodes[shape_id];
            n.x += 24.;
            n.fill = "danger".into();
            n.name = "Updated Shape".into();
        });
        rt.frame(1. / 60.);

        // 5. Token edit (preset switch + palette mutation) invalidates all views.
        rt.update(|s, _| s.preset(1));
        rt.frame(1. / 60.);
        rt.update(|s, _| {
            s.doc.pack.palette.accent = "#ff5500".into();
        });
        rt.frame(1. / 60.);

        // 6. Inspector memo invalidates on Edit/Inspect, palette/alignment toggles, and bypasses during rename text_input.
        rt.update(|s, _| {
            s.editor.sel = Some(shape_id);
            s.editor.page.palette_open = true;
            s.editor.page.alignment_open = true;
        });
        rt.frame(1. / 60.);
        rt.update(|s, _| s.editor.nav.inspector = true);
        rt.frame(1. / 60.);
        rt.update(|s, _| s.editor.nav.inspector = false);
        rt.frame(1. / 60.);
        rt.update(|s, tx| Editor::rename_target(s, tx));
        rt.frame(1. / 60.);
        assert!(rt.find("edit-name").is_some());
        rt.update(|s, _| {
            s.editor.nav.clear();
            s.editor.pan[0] += 37.;
            s.editor.pan[1] -= 19.;
        });
        rt.frame(1. / 60.);

        // 7. Opening and closing Cmd+K palette hits Design memos cleanly.
        rt.update(|s, tx| navigation::show(s, navigation::Menu::All, tx));
        rt.frame(1. / 60.);
        rt.update(|s, _| s.shell.popup = None);
        rt.frame(1. / 60.);

        // 7. Workspace tab switches (including warm-switch back to Design) stay consistent.
        for tab in [
            workspace::Tab::System,
            workspace::Tab::Mood,
            workspace::Tab::Exports,
            workspace::Tab::Versions,
            workspace::Tab::Design,
        ] {
            rt.update(|s, _| workspace::switch(s, tab));
            rt.frame(1. / 60.);
        }

        // 8. Moodboard whiteboard with a pinned reference exercises the mood-page memo directly.
        rt.update(|s, _| {
            workspace::switch(s, workspace::Tab::Design);
            s.editor.scene.media_refs.push(crate::references::Reference {
                file: "missing-thumb.png".into(),
                title: "Ref".into(),
                ..Default::default()
            });
            workspace::switch(s, workspace::Tab::Mood);
        });
        rt.frame(1. / 60.);
        rt.frame(1. / 60.);
        assert!(rt.find("board-stage").is_some());
        assert!(rt.find("board-img-missing-thumb.png").is_some());
        rt.update(|s, _| {
            s.editor.scene.nodes[shape_id].fill = "ink".into();
        });
        rt.frame(1. / 60.);

        // 9. Switching project tab id isolates parked memos per tab.
        let other_dir = dir.join("second-project");
        rt.update(|s, _| {
            navigation::open_path(s, other_dir.join("atomic.json"), true).unwrap();
        });
        rt.frame(1. / 60.);
        assert!(rt.stale_memo_reuses().is_empty());
        let _ = fs::remove_dir_all(dir);
    }
}
thread_local! {
    /// The window's close button asks first, and closing the last window then asks to quit too.
    static CLOSE_ALLOWED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
pub fn close(s: &mut State, _: &mut Tx) -> rune::CloseResponse {
    let answer = navigation::close_all(s);
    CLOSE_ALLOWED.set(answer == rune::CloseResponse::Close);
    answer
}
/// Cmd+Q, Quit in the menu and Quit from the Dock end the whole app without closing a window.
pub fn quit(s: &mut State, _: &mut Tx) -> rune::QuitResponse {
    if CLOSE_ALLOWED.take() || navigation::close_all(s) == rune::CloseResponse::Close {
        rune::QuitResponse::Quit
    } else {
        rune::QuitResponse::Defer
    }
}
/// True while closing would cut off an export, a transfer or a drag.
fn busy(s: &mut State) -> bool {
    if crate::headless::dialog_open() {return true;}
    if s.editor.job.is_some() || s.editor.peer.as_ref().is_some_and(peer::Peer::busy) {
        s.tone=Tone::Bad;s.status = "Wait for the export or transfer to finish".into();
        return true;
    }
    s.editor.interacting()
}
/// Saves Moodboard and flow edits that waited for an agent. Both are asked, so one close holds for both.
fn pages_saved(s: &mut State) -> bool {
    let board = board::ready_to_close(s);
    flows::ready_to_close(s) && board
}
/// Saves this tab if it has unsaved work. False means it must stay open.
pub(super) fn save_before_restart(s: &mut State) -> bool {
    if busy(s) || !pages_saved(s) {return false;}
    if !unsaved(s) {return true;}
    save_or_stop(s);
    !s.dirty() && !s.editor.changed
}
pub(super) fn confirm_close(s: &mut State) -> rune::CloseResponse {
    use rfd::{MessageButtons, MessageDialog};
    use rune::CloseResponse::*;
    if busy(s) {return Defer;}
    if crate::headless::may_discard(s.tab_id) {return Close;}
    if !pages_saved(s) {return Defer;}
    let name=s.editor.file.parent().map(file_name).unwrap_or_default();
    if !unsaved(s) {
        return Close;
    }
    if crate::headless::blocked("close a document with unsaved changes. Save first or end the script without closing") {
        return Defer;
    }
    let question = MessageDialog::new()
        .set_title("Atomic")
        .set_description(format!("Save changes to {name}?"))
        .set_buttons(MessageButtons::YesNoCancel);
    if crate::headless::ANSWERS_LATER {
        // The answer comes later, and `finish_close` then repeats this close.
        crate::headless::ask_close(s, question, move |s, answer| answer_close(s, answer, &name) == Close);
        return Defer;
    }
    let answer = question.show();
    answer_close(s, answer, &name)
}
fn answer_close(s: &mut State, answer: rfd::MessageDialogResult, name: &str) -> rune::CloseResponse {
    use rfd::MessageDialogResult;
    use rune::CloseResponse::*;
    if crate::headless::take_dialog_failure() {
        if crate::headless::close_again(s.tab_id, std::time::Instant::now()) {
            return Close;
        }
        s.tone = Tone::Bad;
        s.status = format!("{name} has unsaved changes. Press Ctrl+S to save them, or close again now to lose them.");
        return Defer;
    }
    match answer {
        MessageDialogResult::Yes => {
            if s.editor.file.as_os_str().is_empty() {
                s.save()
            } else {
                save_or_stop(s)
            }
            if s.dirty() || s.editor.changed {
                Defer
            } else {
                Close
            }
        }
        MessageDialogResult::No => Close,
        _ => Defer,
    }
}
fn anchors(path: &kurbo::BezPath) -> impl Iterator<Item = (usize, kurbo::Point)> + '_ {
    use kurbo::PathEl::*;
    path.elements()
        .iter()
        .enumerate()
        .filter_map(|(i, el)| match *el {
            MoveTo(p) | LineTo(p) | QuadTo(_, p) | CurveTo(_, _, p) => Some((i, p)),
            ClosePath => None,
        })
}

#[cfg(test)]
mod scope_tests {
    use super::*;

    #[test]
    fn pristine_starter_only_skips_the_save_dialog_for_exact_initial_content() {
        let mut s = setup();
        s.saved = None;
        assert!(!untouched_starter(&s));
        starter(&mut s);
        assert!(untouched_starter(&s));
        assert!(matches!(confirm_close(&mut s), rune::CloseResponse::Close));
        s.editor.changed = true;
        assert!(!untouched_starter(&s));
        s.editor.changed = false;
        let original = s.doc.pack.clone();
        s.doc.pack.palette.accent = "#123456".into();
        assert!(!untouched_starter(&s));
        s.doc.pack = original;
        s.editor.scene.add(Node::new("User layer", 1., 1.));
        assert!(!untouched_starter(&s));
        s.saved = Some(s.doc.pack.clone());
        assert!(!untouched_starter(&s));
    }

    #[test]
    fn quitting_asks_like_closing_does_but_never_twice() {
        use rune::{CloseResponse, QuitResponse};
        let mut s = setup();
        starter(&mut s);
        s.saved = None;
        // An open drag holds a close and a quit the way an unsaved question answered with Cancel does.
        s.editor.drag = Some(s.editor.scene.clone());
        let mut tx = Tx::default();
        assert!(matches!(quit(&mut s, &mut tx), QuitResponse::Defer));
        assert!(matches!(close(&mut s, &mut tx), CloseResponse::Defer));
        assert!(matches!(quit(&mut s, &mut tx), QuitResponse::Defer), "a refused close allows nothing");
        s.editor.drag = None;
        assert!(matches!(close(&mut s, &mut tx), CloseResponse::Close));
        // Closing the last window then asks to quit. The person has answered already.
        s.editor.drag = Some(s.editor.scene.clone());
        assert!(matches!(quit(&mut s, &mut tx), QuitResponse::Quit));
        assert!(matches!(quit(&mut s, &mut tx), QuitResponse::Defer), "a later quit asks again");
        // Only a Mac can quit without closing the window first, so only there does the app ask.
        let mut app = crate::native_app(s).headless_runtime_with_on_ready((1280., 820.), rune::Env::new(true, 1.));
        let answer = app.request_quit(rune::QuitReason::User);
        assert_eq!(matches!(answer, QuitResponse::Defer), cfg!(target_os = "macos"));
    }

    #[test]
    fn undo_is_limited_by_size_and_by_count_but_keeps_the_last_step() {
        let mut s = setup();
        let e = &mut s.editor;
        for _ in 0..105 {
            e.record(e.scene.clone());
        }
        assert_eq!(e.undo.len(), 100);
        e.undo.clear();

        let mut big = Scene::default();
        let mut node = Node::new("Path", 0., 0.);
        node.d = "M0 0H1".repeat(6 * 1024 * 1024);
        big.add(node);
        let step = big.nodes.values().next().unwrap().d.len();
        for _ in 0..10 {
            e.record(big.clone());
        }
        let kept: usize = e.undo.iter().map(change_bytes).sum();
        assert!(kept <= UNDO_BYTES && kept + 2 * step > UNDO_BYTES, "kept {kept}");
        assert_eq!(e.undo_bytes.len(), e.undo.len());

        e.trim_undo(1);
        assert_eq!(e.undo.len(), 1, "a step over the limit on its own still stays");
        e.undo.clear();
        e.record(Scene::default());
        assert_eq!((e.undo.len(), e.undo_bytes.len()), (1, 1));
    }

    fn setup() -> State {
        let mut s = State::new(
            Document::new(
                &std::env::temp_dir().join("atomic-scope/style.json"),
                editorial_warm(),
            ),
            true,
        );
        let e = &mut s.editor;
        e.file = std::env::temp_dir().join("atomic-scope/atomic.json");
        e.scene.add(Node::new("Frame", 0., 0.));
        let a = e.scene.add(Node::new("Circle", 1., 1.));
        let b = e.scene.add(Node::new("Square", 2., 2.));
        e.sel = Some(a);
        e.toggle_item(b);
        e.prompt();
        e.prompt = TextEdit::new("use danger");
        s
    }
    #[test]
    fn only_explicit_targets_and_one_undo() {
        let mut s = setup();
        let ids = s.editor.scene.order.clone();
        command(&mut s);
        assert_eq!(s.editor.scene.nodes[ids[0]].fill, "surface");
        for id in &ids[1..] {
            assert_eq!(s.editor.scene.nodes[*id].fill, "danger");
        }
        s.history(false);
        for id in &ids[1..] {
            assert_eq!(s.editor.scene.nodes[*id].fill, "accent");
        }
    }
    #[test]
    fn stale_scope_cannot_edit() {
        let mut s = setup();
        s.editor.extra.clear();
        command(&mut s);
        assert!(s.editor.undo.is_empty());
        assert!(matches!(s.tone, Tone::Bad));
    }
}

pub(super) fn import_tokens(s: &mut State) {
    let dialog = rfd::FileDialog::new()
        .add_filter("Design tokens", &["json"]);
    crate::headless::ask(s, dialog, |d| d.select_file(), move |s, path| {
        let result = fs::read_to_string(path)
            .map_err(|err| err.to_string())
            .and_then(|src| crate::system_tokens::import(&src, &s.doc.pack));
        match result {
            Ok(pack) => {
                if !s.set(pack) {
                    return;
                }
                s.status = "Imported tokens · Undo to revert".into()
            }
            Err(err) => report(s, Err(err)),
        }
    });
}
fn starter_bytes(s: &State) -> Option<Vec<u8>> {
    serde_json::to_vec(&(&s.editor.scene, s.pack())).ok()
}

/// Rough memory held by one undo step: the layer table plus everything written in the file.
fn change_bytes(change: &Change) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            self.0 += data.len();
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    match change {
        Change::Canvas(scene, _) | Change::Merge(scene, _, _) => {
            count.0 = scene.nodes.len() * std::mem::size_of::<Node>();
            let _ = serde_json::to_writer(&mut count, scene);
        }
        Change::Tokens(_) => {}
    }
    if let Change::Tokens(pack) | Change::Merge(_, _, pack) = change {
        let _ = serde_json::to_writer(&mut count, pack);
    }
    count.0
}

pub(super) fn unsaved(s: &State) -> bool {
    (s.editor.changed || s.dirty()) && !untouched_starter(s)
}

fn untouched_starter(s: &State) -> bool {
    s.saved.is_none() && !s.editor.changed && s.starter_snapshot.as_ref()
        .is_some_and(|original| starter_bytes(s).as_ref() == Some(original))
}

pub fn starter(s: &mut State) {
    s.editor.scene = crate::brand::board().expect("verified Atomic mark");
    s.editor.sel = None;
    s.editor.reset();
    s.starter_snapshot = starter_bytes(s);
    s.editor.changed = false;
}

pub fn set_study(s: &mut State, scene: Scene) -> Result<(), String> {
    s.editor.scene = scene;
    s.editor.sel = s.editor.scene.order.get(1).copied();
    s.editor.reset();
    project::save(s).map(|_| ())
}

pub fn record_study(s: &mut State, name: &str, file: PathBuf) -> Result<(), String> {
    record_brand(s, name, file, true)
}
pub fn record_brand(s: &mut State, name: &str, file: PathBuf, clear: bool) -> Result<(), String> {
    focus(s, Some(name), false)?;
    s.editor.double = true;
    s.editor.clear = clear;
    let record = workspace::source(s, "png")?;
    workspace::record(s, record, file)
}
pub fn focus(s: &mut State, name: Option<&str>, mono: bool) -> Result<(), String> {
    let e = &mut s.editor;
    e.mono = mono;
    if let Some(name) = name {
        if let Some(uid_hit) = e.scene.find_by_uid(name) {
            e.select_target(Some(controls::Target::Layer(uid_hit)), false);
            e.selected_only = true;
            return Ok(());
        }
        let matching: Vec<_> = e
            .scene
            .order
            .iter()
            .copied()
            .filter(|&id| e.scene.nodes[id].label().eq_ignore_ascii_case(name))
            .collect();
        if matching.is_empty() {
            let group_ids = e
                .scene
                .nodes
                .values()
                .flat_map(|n| &n.groups)
                .filter(|g| g.name.eq_ignore_ascii_case(name))
                .map(|g| g.id.clone())
                .collect::<std::collections::HashSet<_>>();
            if group_ids.len() == 1 {
                e.select_target(
                    Some(controls::Target::Group(
                        group_ids.into_iter().next().unwrap(),
                    )),
                    false,
                );
                e.selected_only = true;
                return Ok(());
            }
            if !group_ids.is_empty() {
                return Err(format!("More than one group named {name}"));
            }
        }
        if matching.len() != 1 {
            return Err(format!(
                "Expected one layer named {name}, found {}",
                matching.len()
            ));
        }
        e.select_target(Some(controls::Target::Layer(matching[0])), false);
        e.selected_only = true;
    }
    Ok(())
}
pub fn pair(s: &mut State, end: &str, index: Option<u32>) -> Result<(), String> {
    let start = s.editor.sel.ok_or("Choose the start frame")?;
    focus(s, Some(end), s.editor.mono)?;
    let last = s.editor.sel.ok_or("Choose an end frame")?;
    sequence::begin(s, [start, last], index.unwrap_or(0))
}
pub fn export_cli(
    s: &State,
    path: &std::path::Path,
    scale: f64,
    clear: bool,
    shimmer: bool,
    flat: bool,
) -> Result<(), String> {
    if path.exists() {
        return Err("Choose a new output path".into());
    }
    if let Some(seq) = &s.editor.sequence {
        if flat || shimmer {
            return Err("Set the finish on the two frames before exporting a transition".into());
        }
        let ext = path
            .extension()
            .and_then(|v| v.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if matches!(ext.as_str(), "mp4" | "webm" | "gif" | "mov") {
            return crate::output::transition(&seq.clip, s.pack(), path, &ext, scale, clear);
        }
    }
    let mut scene = sequence::still(&s.editor)?;
    for n in scene.nodes.values_mut() {
        if flat {
            n.set_finish(crate::finish::Finish::Flat);
            n.shimmer = false
        } else if shimmer && n.shaded() {
            n.shimmer = true
        }
    }
    let ext = path
        .extension()
        .and_then(|v| v.to_str())
        .ok_or("Expected a file extension")?
        .to_ascii_lowercase();
    crate::output::file(&scene, s.pack(), path, &ext, scale, clear)
}

/// A layer clipped by its sibling mask, drawn at zoom `z`: nothing left, the clipped area in
/// local screen pixels with its document bounds, or a failed boolean (draw unclipped).
#[derive(Clone)]
enum MaskedArea {
    Empty,
    Area(kurbo::Rect, rune::Area),
    Failed,
}

/// Layers past which [`masked_area`] starts a new cache generation (two are kept).
const MASKED_AREA_CACHE: usize = 512;

/// Intersects `node` with `mask` and tessellates the result at zoom `z`, cached per thread by
/// both paths and the zoom, so pans and hovers over masked layers skip the vector boolean.
fn masked_area(node: &kurbo::BezPath, mask: &kurbo::BezPath, z: f32) -> MaskedArea {
    use std::cell::RefCell;
    use std::hash::{Hash, Hasher};
    thread_local! {
        static CACHE: RefCell<[HashMap<u64, MaskedArea>; 2]> = RefCell::new([HashMap::new(), HashMap::new()]);
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for path in [node, mask] {
        path.elements().len().hash(&mut h);
        for el in path.elements() {
            for pt in el_points(*el) {
                pt.x.to_bits().hash(&mut h);
                pt.y.to_bits().hash(&mut h);
            }
            std::mem::discriminant(el).hash(&mut h);
        }
    }
    z.to_bits().hash(&mut h);
    let key = h.finish();
    let hit = CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if let Some(v) = c[0].get(&key) {
            return Some(v.clone());
        }
        let v = c[1].remove(&key)?;
        c[0].insert(key, v.clone());
        Some(v)
    });
    if let Some(v) = hit {
        return v;
    }
    let v = match crate::vector::boolean_paths(node, mask, crate::vector::BooleanOp::Intersect) {
        Ok(inter) => {
            let ib = kurbo::Shape::bounding_box(&inter);
            if inter.elements().is_empty() || ib.width() < 0.01 || ib.height() < 0.01 {
                MaskedArea::Empty
            } else {
                let local_scaled =
                    (kurbo::Affine::scale(z as f64) * kurbo::Affine::translate((-ib.x0, -ib.y0))) * inter;
                MaskedArea::Area(
                    ib,
                    rune::Area::new(&rune::Path::from_svg(&local_scaled.to_svg()), rune::FillRule::NonZero),
                )
            }
        }
        Err(_) => MaskedArea::Failed,
    };
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c[0].len() >= MASKED_AREA_CACHE {
            let young = std::mem::take(&mut c[0]);
            c[1] = young;
        }
        c[0].insert(key, v.clone());
    });
    v
}

fn el_points(el: kurbo::PathEl) -> impl Iterator<Item = kurbo::Point> {
    let (pts, n): ([kurbo::Point; 3], usize) = match el {
        kurbo::PathEl::MoveTo(a) | kurbo::PathEl::LineTo(a) => ([a, a, a], 1),
        kurbo::PathEl::QuadTo(a, b) => ([a, b, b], 2),
        kurbo::PathEl::CurveTo(a, b, c) => ([a, b, c], 3),
        kurbo::PathEl::ClosePath => ([kurbo::Point::ZERO; 3], 0),
    };
    pts.into_iter().take(n)
}

/// Live-canvas mesh preview clipped to the node's exact outline (stars, ellipses, polygons,
/// pen paths, rotated shapes). `r` is the document rect the layer covers. Cached by mesh,
/// palette, shape and size, so pan, zoom and hover reuse the same pixels.
fn live_masked_mesh_pixels(
    mesh: &crate::mesh::MeshGradient,
    palette: &crate::pack::Palette,
    n: &crate::scene::Node,
    r: kurbo::Rect,
    w: f32,
    h: f32,
) -> rune::Pixels {
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher};
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<u64, rune::Pixels>>> = OnceLock::new();
    let k = (256.0 / w.max(h).max(1.0)).min(1.0);
    let (pw, ph) = (
        ((w * k).ceil() as u32).clamp(2, 256),
        ((h * k).ceil() as u32).clamp(2, 256),
    );
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (mesh.rows, mesh.cols, pw, ph).hash(&mut hasher);
    for pt in &mesh.points {
        pt.x.to_bits().hash(&mut hasher);
        pt.y.to_bits().hash(&mut hasher);
        palette.get(&pt.color).unwrap_or(&pt.color).hash(&mut hasher);
    }
    // The outline relative to `r` depends on the path data, transform and `r`'s offset and size.
    n.d.hash(&mut hasher);
    [n.rotation_deg, n.scale, r.x0 - n.x, r.y0 - n.y, r.width(), r.height()]
        .map(f64::to_bits)
        .hash(&mut hasher);
    let key = hasher.finish();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(px) = guard.get(&key)
    {
        return px.clone();
    }
    let mut path = n.path();
    path.apply_affine(kurbo::Affine::translate((-r.x0, -r.y0)));
    let local = kurbo::Rect::new(0., 0., r.width(), r.height());
    let img = mesh.render_masked_cached(palette, &path, local, pw, ph);
    let px = rune::Pixels::from_rgba(pw, ph, img.as_raw().clone());
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 64 {
            guard.clear();
        }
        guard.insert(key, px.clone());
    }
    px
}

/// Live-canvas mesh preview: rendered at up to 256 px on the long side (the field is smooth)
/// and cached by mesh, palette and size so redraws stay cheap.
fn live_mesh_pixels(
    mesh: &crate::mesh::MeshGradient,
    palette: &crate::pack::Palette,
    w: f32,
    h: f32,
) -> rune::Pixels {
    use std::collections::HashMap;
    use std::hash::{Hash, Hasher};
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<u64, rune::Pixels>>> = OnceLock::new();
    let k = (256.0 / w.max(h).max(1.0)).min(1.0);
    let (pw, ph) = (
        ((w * k).ceil() as u32).clamp(2, 256),
        ((h * k).ceil() as u32).clamp(2, 256),
    );
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    (mesh.rows, mesh.cols, pw, ph).hash(&mut hasher);
    for pt in &mesh.points {
        pt.x.to_bits().hash(&mut hasher);
        pt.y.to_bits().hash(&mut hasher);
        palette.get(&pt.color).unwrap_or(&pt.color).hash(&mut hasher);
    }
    let key = hasher.finish();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(px) = guard.get(&key)
    {
        return px.clone();
    }
    let img = mesh.render(palette, pw, ph);
    let px = rune::Pixels::from_rgba(pw, ph, img.into_raw());
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 64 {
            guard.clear();
        }
        guard.insert(key, px.clone());
    }
    px
}
