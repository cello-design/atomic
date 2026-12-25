use crate::headless::Picker as _;
use super::*;
use crate::scene::{Node, Scene};
use std::{
    collections::hash_map::DefaultHasher,
    hash::{Hash, Hasher},
    time::{SystemTime, UNIX_EPOCH},
};

pub(super) fn hash_with(f: impl FnOnce(&mut DefaultHasher)) -> u64 {
    let mut h = DefaultHasher::new();
    f(&mut h);
    h.finish()
}

fn hash_json_value(v: &serde_json::Value, h: &mut impl Hasher) {
    match v {
        serde_json::Value::Null => 0u8.hash(h),
        serde_json::Value::Bool(b) => {
            1u8.hash(h);
            b.hash(h);
        }
        serde_json::Value::Number(n) => {
            2u8.hash(h);
            num(n).to_bits().hash(h);
            n.is_f64().hash(h);
        }
        serde_json::Value::String(s) => {
            3u8.hash(h);
            s.hash(h);
        }
        serde_json::Value::Array(arr) => {
            4u8.hash(h);
            arr.len().hash(h);
            for item in arr {
                hash_json_value(item, h);
            }
        }
        serde_json::Value::Object(map) => {
            5u8.hash(h);
            hash_json_map(map, h);
        }
    }
}

fn hash_json_map(map: &serde_json::Map<String, serde_json::Value>, h: &mut impl Hasher) {
    map.len().hash(h);
    for (k, v) in map {
        k.hash(h);
        hash_json_value(v, h);
    }
}

fn hash_num(n: &serde_json::Number, h: &mut impl Hasher) {
    num(n).to_bits().hash(h);
    n.is_f64().hash(h);
}

fn hash_type_role(r: &TypeRole, h: &mut impl Hasher) {
    r.family.hash(h);
    hash_num(&r.weight, h);
    hash_num(&r.size_px, h);
    hash_num(&r.line_height, h);
    hash_num(&r.tracking, h);
    hash_json_map(&r.extra, h);
}

pub(super) fn hash_palette(p: &Palette, h: &mut impl Hasher) {
    p.bg.hash(h);
    p.surface.hash(h);
    p.ink.hash(h);
    p.muted.hash(h);
    p.accent.hash(h);
    p.on_accent.hash(h);
    p.border.hash(h);
    p.danger.hash(h);
    hash_json_map(&p.extra, h);
}

pub(super) fn hash_pack(p: &StylePack, h: &mut impl Hasher) {
    p.schema_version.hash(h);
    p.id.hash(h);
    p.name.hash(h);
    hash_palette(&p.palette, h);
    hash_type_role(&p.typography.display, h);
    hash_type_role(&p.typography.headline, h);
    hash_type_role(&p.typography.lower_third, h);
    hash_type_role(&p.typography.body, h);
    hash_type_role(&p.typography.caption, h);
    hash_type_role(&p.typography.mono, h);
    hash_json_map(&p.typography.extra, h);
    hash_num(&p.layout.radius_px, h);
    hash_num(&p.layout.stroke_px, h);
    hash_num(&p.layout.pad_px, h);
    hash_num(&p.layout.safe_margin_pct, h);
    hash_num(&p.layout.grain_opacity, h);
    hash_json_map(&p.layout.extra, h);
    hash_num(&p.motion.spring_stiffness, h);
    hash_num(&p.motion.spring_damping, h);
    hash_num(&p.motion.enter_frames, h);
    hash_num(&p.motion.exit_frames, h);
    p.motion.curve.as_str().hash(h);
    hash_json_map(&p.motion.extra, h);
    p.scene3d.look.as_str().hash(h);
    hash_num(&p.scene3d.key_temp_k, h);
    hash_num(&p.scene3d.key_fill_ratio, h);
    hash_num(&p.scene3d.roughness_base, h);
    hash_num(&p.scene3d.freestyle_stroke_px, h);
    p.scene3d.world_bg.hash(h);
    hash_json_map(&p.scene3d.extra, h);
    p.shader.is_some().hash(h);
    if let Some(sh) = &p.shader {
        sh.preset.as_str().hash(h);
        hash_num(&sh.intensity, h);
        hash_num(&sh.scale, h);
        sh.tint.hash(h);
        sh.animate.hash(h);
        hash_json_map(&sh.extra, h);
    }
    p.guardrails.is_some().hash(h);
    if let Some(g) = &p.guardrails {
        g.voice_policy.hash(h);
        g.ban_unrequested_gradients.hash(h);
        g.ban_filler_badges.hash(h);
        g.require_source_for_charts.hash(h);
        g.notes.hash(h);
        hash_json_map(&g.extra, h);
    }
    hash_json_map(&p.extra, h);
}

pub(super) fn hash_node(n: &Node, h: &mut impl Hasher) {
    hash_look(n, h);
    hash_place(n, h);
}
fn hash_place(n: &Node, h: &mut impl Hasher) {
    n.x.to_bits().hash(h);
    n.y.to_bits().hash(h);
    n.scale.to_bits().hash(h);
}
/// Everything about a layer but where it sits and its scale.
pub(super) fn hash_look(n: &Node, h: &mut impl Hasher) {
    n.uid.hash(h);
    n.name.hash(h);
    n.parent.hash(h);
    n.frame_title.hash(h);
    n.groups.len().hash(h);
    for g in &n.groups {
        g.id.hash(h);
        g.name.hash(h);
    }
    n.flow.is_some().hash(h);
    if let Some(f) = &n.flow {
        (f.axis as u8).hash(h);
        f.gap.to_bits().hash(h);
        f.padding.to_bits().hash(h);
        (f.align as u8).hash(h);
        (f.justify as u8).hash(h);
        f.wrap.hash(h);
        f.padding_sides.map(|s| s.map(f64::to_bits)).hash(h);
        f.hug.hash(h);
    }
    n.text.is_some().hash(h);
    if let Some(t) = &n.text {
        t.content.hash(h);
        t.role.hash(h);
        t.family.hash(h);
        if let Some(ov) = &t.overrides {
            1u8.hash(h);
            ov.detached.hash(h);
            ov.size_px.map(f32::to_bits).hash(h);
            ov.weight.map(f32::to_bits).hash(h);
            ov.optical_size.map(f32::to_bits).hash(h);
            ov.auto_optical.hash(h);
            ov.line_height.map(f32::to_bits).hash(h);
            ov.letter_spacing.map(f32::to_bits).hash(h);
            ov.paragraph_spacing.map(f32::to_bits).hash(h);
            ov.align.hash(h);
            ov.valign.hash(h);
            ov.decoration.hash(h);
            ov.case.hash(h);
            ov.vertical_trim.hash(h);
            ov.truncate.hash(h);
            ov.box_mode.hash(h);
            ov.max_width.map(f32::to_bits).hash(h);
        } else {
            0u8.hash(h);
        }
    }
    n.gradient.is_some().hash(h);
    if let Some(g) = &n.gradient {
        g.radial.hash(h);
        g.degrees.to_bits().hash(h);
        g.stops.len().hash(h);
        for stop in &g.stops {
            stop.offset.to_bits().hash(h);
            stop.color.hash(h);
        }
    }
    hash_mesh(n.mesh.as_ref(), h);
    n.material.as_ref().map(|m| m.digest()).hash(h);
    (n.finish as u8).hash(h);
    n.shader_params.scale.to_bits().hash(h);
    n.shader_params.contrast.to_bits().hash(h);
    n.shader_params.intensity.to_bits().hash(h);
    n.shader_params.angle_deg.to_bits().hash(h);
    n.shader_params.grain.to_bits().hash(h);
    n.shader_params.speed.to_bits().hash(h);
    n.shader_params.tint.hash(h);
    n.shader_params.mask.hash(h);
    n.shader_params.mask_threshold.to_bits().hash(h);
    n.shader_params.mask_softness.to_bits().hash(h);
    n.shader_params.blend.hash(h);
    n.shader_params.phase.to_bits().hash(h);
    n.shimmer.hash(h);
    n.shader_off.as_ref().map(|off| off.key()).hash(h);
    n.light_deg.map(f64::to_bits).hash(h);
    n.clearance_px.map(f64::to_bits).hash(h);
    n.corner_radius.map(f64::to_bits).hash(h);
    n.stroke.as_ref().map(|st| (&st.color, st.width.to_bits())).hash(h);
    n.opacity.to_bits().hash(h);
    n.shadow.as_ref().map(|sh| (sh.x.to_bits(), sh.y.to_bits(), sh.blur.to_bits(), &sh.color, sh.opacity.to_bits())).hash(h);
    n.rotation_deg.to_bits().hash(h);
    n.hidden.hash(h);
    n.locked.hash(h);
    n.clip_content.hash(h);
    n.is_mask.hash(h);
    n.image.hash(h);
    n.part_id.hash(h);
    n.slot_id.hash(h);
    n.scroll_position.hash(h);
    n.detached_from
        .as_ref()
        .map(|d| (&d.component_id, &d.component_name))
        .hash(h);
    n.motion.len().hash(h);
    for m in &n.motion {
        m.hash(h);
    }
    n.frame_class.hash(h);
    n.draft.hash(h);
    n.explore.hash(h);
    n.section.hash(h);
    n.winner.hash(h);
    if let Some(gs) = &n.gen_stack {
        1u8.hash(h);
        gs.provider.hash(h);
        gs.prompt.hash(h);
        gs.active_index.hash(h);
        gs.kept.hash(h);
        gs.versions.len().hash(h);
        let clamped = gs.active_index.min(gs.versions.len().saturating_sub(1));
        if let Some(v) = gs.versions.get(clamped) {
            v.file.hash(h);
            v.provider.hash(h);
            v.prompt.hash(h);
        }
    } else {
        0u8.hash(h);
    }
    n.fills.len().hash(h);
    for fl in &n.fills {
        fl.visible.hash(h);
        fl.opacity.to_bits().hash(h);
        fl.blend.hash(h);
        match &fl.kind {
            crate::scene::FillKind::Solid { color } => (0u8, color).hash(h),
            crate::scene::FillKind::Gradient { ramp } => {
                1u8.hash(h);
                ramp.radial.hash(h);
                ramp.degrees.to_bits().hash(h);
                ramp.stops.len().hash(h);
                for st in &ramp.stops {
                    st.offset.to_bits().hash(h);
                    st.color.hash(h);
                }
            }
            crate::scene::FillKind::Image { asset } => (2u8, asset).hash(h),
            crate::scene::FillKind::Shader { finish, params } => {
                (3u8, *finish as u8, params.mask, params.blend).hash(h);
                params.scale.to_bits().hash(h);
                params.contrast.to_bits().hash(h);
                params.intensity.to_bits().hash(h);
                params.angle_deg.to_bits().hash(h);
                params.grain.to_bits().hash(h);
                params.speed.to_bits().hash(h);
                params.tint.hash(h);
                params.mask_threshold.to_bits().hash(h);
                params.mask_softness.to_bits().hash(h);
                params.phase.to_bits().hash(h);
            }
            crate::scene::FillKind::Mesh { mesh } => {
                4u8.hash(h);
                hash_mesh(Some(mesh), h);
            }
        }
    }
    n.strokes.len().hash(h);
    for sl in &n.strokes {
        sl.visible.hash(h);
        sl.color.hash(h);
        sl.width.to_bits().hash(h);
        sl.align.hash(h);
        sl.opacity.to_bits().hash(h);
        if let Some(dash) = &sl.dash {
            1u8.hash(h);
            for d in dash {
                d.to_bits().hash(h);
            }
        } else {
            0u8.hash(h);
        }
    }
    n.effects.len().hash(h);
    for ef in &n.effects {
        ef.visible.hash(h);
        ef.opacity.to_bits().hash(h);
        match &ef.kind {
            crate::scene::EffectKind::DropShadow(sh) => {
                (0u8, sh.x.to_bits(), sh.y.to_bits(), sh.blur.to_bits(), &sh.color, sh.opacity.to_bits()).hash(h);
            }
            crate::scene::EffectKind::InnerShadow(sh) => {
                (1u8, sh.x.to_bits(), sh.y.to_bits(), sh.blur.to_bits(), &sh.color, sh.opacity.to_bits()).hash(h);
            }
            crate::scene::EffectKind::Blur { radius } => (2u8, radius.to_bits()).hash(h),
            crate::scene::EffectKind::Shader { finish, params } => {
                (3u8, *finish as u8, params.mask, params.blend).hash(h);
                params.scale.to_bits().hash(h);
                params.contrast.to_bits().hash(h);
                params.intensity.to_bits().hash(h);
                params.angle_deg.to_bits().hash(h);
                params.grain.to_bits().hash(h);
                params.speed.to_bits().hash(h);
                params.tint.hash(h);
                params.mask_threshold.to_bits().hash(h);
                params.mask_softness.to_bits().hash(h);
            }
        }
    }
    n.declared_break.hash(h);
    if let Some(inst) = &n.instance {
        inst.component_id.hash(h);
        inst.synced_rev.hash(h);
        inst.props.len().hash(h);
        for (k, v) in &inst.props {
            k.hash(h);
            match v {
                crate::components::PropValue::Bool(b) => (0u8, b).hash(h),
                crate::components::PropValue::Text(s) => (1u8, s).hash(h),
            }
        }
        inst.overrides.len().hash(h);
        for (k, patch) in &inst.overrides {
            k.hash(h);
            patch.fill.hash(h);
            patch.text_content.hash(h);
            patch.text_role.hash(h);
            patch.finish.map(|f| f as u8).hash(h);
            patch.hidden.hash(h);
            patch.opacity.map(f64::to_bits).hash(h);
            patch.corner_radius.map(|o| o.map(f64::to_bits)).hash(h);
            patch.blend.hash(h);
            patch.light_deg.map(|o| o.map(f64::to_bits)).hash(h);
            patch.shimmer.hash(h);
            patch.shader_off.as_ref().map(|o| o.as_ref().map(|off| off.key())).hash(h);
            patch.clip_content.hash(h);
            patch.width.map(f64::to_bits).hash(h);
            patch.height.map(f64::to_bits).hash(h);
            patch.clearance_px.map(|o| o.map(f64::to_bits)).hash(h);
            if let Some(st) = &patch.stroke {
                1u8.hash(h);
                if let Some(sp) = st {
                    (&sp.color, sp.width.to_bits()).hash(h);
                }
            } else {
                0u8.hash(h);
            }
            if let Some(sh) = &patch.shadow {
                1u8.hash(h);
                if let Some(sp) = sh {
                    (sp.x.to_bits(), sp.y.to_bits(), sp.blur.to_bits(), &sp.color, sp.opacity.to_bits()).hash(h);
                }
            } else {
                0u8.hash(h);
            }
        }
        inst.declared_break.hash(h);
    } else {
        0u8.hash(h);
    }
    n.vessel_id.hash(h);
    n.dataset_id.hash(h);
    if let Some(prov) = &n.provenance {
        1u8.hash(h);
        prov.created_by.hash(h);
        prov.last_edited_by.hash(h);
        prov.ticket.hash(h);
        prov.branch.hash(h);
    } else {
        0u8.hash(h);
    }
    n.taste_pins.node.hash(h);
    n.taste_pins.props.len().hash(h);
    for p in &n.taste_pins.props {
        p.hash(h);
    }
    n.fill.hash(h);
    n.blend.hash(h);
    n.d.hash(h);
}

pub(super) fn hash_scene(scene: &Scene, h: &mut impl Hasher) {
    hash_looks(scene, h);
    hash_places(scene, h);
}
pub(super) fn hash_places(scene: &Scene, h: &mut impl Hasher) {
    for n in scene.order.iter().filter_map(|&id| scene.nodes.get(id)) {
        hash_place(n, h);
    }
}
/// The scene without where its layers sit, for views that stay the same while layers move.
pub(super) fn hash_looks(scene: &Scene, h: &mut impl Hasher) {
    scene.project_id.hash(h);
    scene.root.hash(h);
    scene.media_refs.len().hash(h);
    for r in &scene.media_refs {
        r.file.hash(h);
        r.title.hash(h);
        r.credit.hash(h);
        r.source.hash(h);
        r.note.hash(h);
        r.creator.hash(h);
        r.media_kind.hash(h);
        r.fetched_at.hash(h);
        r.tags.hash(h);
        r.project_ref.hash(h);
        r.use_basis.hash(h);
        r.license.hash(h);
        r.adapter.hash(h);
    }
    scene.components.len().hash(h);
    for c in &scene.components {
        c.id.hash(h);
        c.name.hash(h);
        c.rev.hash(h);
        c.frame_class.hash(h);
        c.disqualifier.hash(h);
        if let Some(link) = &c.code_link {
            link.package.hash(h);
            link.file.hash(h);
            link.export_name.hash(h);
        } else {
            0u8.hash(h);
        }
        c.slots.len().hash(h);
        for sl in &c.slots {
            sl.id.hash(h);
            sl.part_id.hash(h);
            sl.label.hash(h);
        }
        c.props.len().hash(h);
        for pr in &c.props {
            pr.name.hash(h);
            match &pr.kind {
                crate::components::PropKind::Text => 0u8.hash(h),
                crate::components::PropKind::Color => 1u8.hash(h),
                crate::components::PropKind::Bool => 2u8.hash(h),
                crate::components::PropKind::Enum { options } => {
                    3u8.hash(h);
                    options.hash(h);
                }
                crate::components::PropKind::Finish => 4u8.hash(h),
            }
            match &pr.default {
                crate::components::PropValue::Bool(b) => (0u8, b).hash(h),
                crate::components::PropValue::Text(s) => (1u8, s).hash(h),
            }
        }
        c.variants.len().hash(h);
        c.transitions.len().hash(h);
        for tr in &c.transitions {
            tr.hash(h);
        }
    }
    scene.libraries.len().hash(h);
    for lib in &scene.libraries {
        lib.hash(h);
    }
    if let Some(m) = &scene.deck_manifest {
        1u8.hash(h);
        m.premise.hash(h);
        m.frame_map.hash(h);
        m.brand_break_3pct.hash(h);
        m.disqualifier.hash(h);
        m.data_bindings.hash(h);
    } else {
        0u8.hash(h);
    }
    scene.datasets.len().hash(h);
    for ds in &scene.datasets {
        ds.id.hash(h);
        ds.title.hash(h);
        ds.unit.hash(h);
        ds.period.hash(h);
        ds.aggregation_id.hash(h);
        (ds.chart_kind as u8).hash(h);
        ds.baseline.to_bits().hash(h);
        ds.non_zero_line_ok.hash(h);
        ds.grid_alpha.to_bits().hash(h);
        ds.visual_effect_ratio.map(f64::to_bits).hash(h);
        ds.series.len().hash(h);
        for s in &ds.series {
            s.name.hash(h);
            s.points.len().hash(h);
            for pt in &s.points {
                pt.label.hash(h);
                pt.value.to_bits().hash(h);
                pt.period.hash(h);
                pt.unit.hash(h);
            }
        }
    }
    scene.nodes.len().hash(h);
    scene.order.len().hash(h);
    for &id in &scene.order {
        id.hash(h);
        if let Some(n) = scene.nodes.get(id) {
            hash_look(n, h);
        }
    }
}
#[derive(Default, PartialEq, Copy, Clone, Debug)]
pub(super) enum Tab {
    #[default]
    Design,
    System,
    Mood,
    Flows,
    Exports,
    Versions,
}
#[cfg(test)]
use project::{checkpoint, key};
#[derive(Default)]
pub(super) struct Metadata {
    versions: Vec<PathBuf>,
    prefs: crate::inspiration::SourcingPrefs,
    outputs: Vec<crate::receipt::Receipt>,
    warning: Option<String>,
}

impl Metadata {
    pub(super) fn read(file: &std::path::Path) -> Self {
        let (outputs, warning) = match crate::receipt::load(file) {
            Ok(outputs) => (outputs, None),
            Err(err) => (vec![], Some(err)),
        };
        Self {
            versions: crate::history::list(file),
            prefs: file.parent().map(crate::inspiration::load_sourcing_prefs).unwrap_or_default(),
            outputs,
            warning,
        }
    }

    pub(super) fn newest(&self) -> Option<&PathBuf> {
        self.versions.first()
    }

    pub(super) fn apply(self, e: &mut editor::Editor) {
        e.preview = None;
        e.branch_revision = None;
        e.branch_preview = None;
        e.branch_conflicts.clear();
        e.versions = self.versions;
        e.branch_style = None;
        e.branch_split_ratio = 0.5;
        e.sourcing_prefs = self.prefs;
        // Open Curate on a source this project shows.
        let adapters = crate::inspiration::ALL_ADAPTERS;
        if !adapters.get(e.curate_source as usize).is_some_and(|(id, _)| e.sourcing_prefs.is_enabled(id)) {
            e.curate_source = adapters.iter().position(|(id, _)| e.sourcing_prefs.is_enabled(id)).unwrap_or(0) as u8;
        }
        e.curate_results.clear();
        e.flow_cache = None;
        e.flow_thumbs.clear();
        e.export_warning = self.warning;
        e.outputs = self.outputs;
    }

    /// Adds what was read for a page already on screen. A version saved meanwhile stays.
    pub(super) fn fill(self, e: &mut editor::Editor) {
        let newer = std::mem::take(&mut e.versions);
        e.versions = newer.into_iter().filter(|v| !self.versions.contains(v)).collect();
        e.versions.extend(self.versions);
        e.sourcing_prefs = self.prefs;
        e.export_warning = self.warning;
        e.outputs = self.outputs;
    }
}

pub(super) fn load(e: &mut editor::Editor) {
    Metadata::read(&e.file).apply(e);
    reload_branches(e);
}
use crate::receipt::Receipt;
pub(super) type ExportResult = Result<(PathBuf, String), String>;

/// Bind a job to the source at submission. The canvas can change while the GPU runs.
pub(super) fn source(s: &mut State, format: &str) -> Result<Receipt, String> {
    let tokens = format == "json";
    let e = &s.editor;
    let selected = if let Some(ref seq) = e.sequence
        && !tokens
    {
        seq.ids().to_vec()
    } else if e.selected_only && !tokens {
        e.selection()
    } else {
        vec![]
    };
    let label = if tokens {
        "Design tokens".into()
    } else if let Some(seq) = &e.sequence {
        if format.to_ascii_lowercase().ends_with("mov") || matches!(format, "webm" | "mp4" | "gif")
        {
            seq.title().to_string()
        } else {
            format!("{} · frame {}", seq.title(), seq.index + 1)
        }
    } else {
        match selected.as_slice() {
            [] => "Canvas".into(),
            [id] => e
                .scene
                .nodes
                .get(*id)
                .ok_or("Layer is missing")?
                .label()
                .chars()
                .take(96)
                .collect(),
            ids => format!("{} layers", ids.len()),
        }
    };
    let same = e
        .versions
        .first()
        .and_then(|path| project::read_revision(path).ok())
        .is_some_and(|rev| {
            &rev.style == s.pack()
                && serde_json::to_vec(&rev.scene).ok() == serde_json::to_vec(&e.scene).ok()
        });
    if !same {
        project::checkpoint(s, "export")?;
    }
    let e = &s.editor;
    let revision = e
        .versions
        .first()
        .and_then(|f| f.file_name())
        .and_then(|n| n.to_str())
        .ok_or("Missing export version")?;
    Ok(Receipt {
        path: PathBuf::new(),
        revision: Some(revision.to_owned()),
        selected,
        scale: if e.double && !tokens { 2. } else { 1. },
        clear: e.clear && !tokens,
        mono: e.mono && !tokens,
        label,
        format: format.into(),
    })
}
pub(super) fn record(s: &mut State, mut entry: Receipt, path: PathBuf) -> Result<(), String> {
    entry.path = path;
    let e = &mut s.editor;
    match crate::receipt::record(&e.file, entry) {
        Ok(entries) => {
            e.outputs = entries;
            e.export_warning = None;
            Ok(())
        }
        Err(err) => {
            e.export_warning = Some(err.clone());
            Err(format!("File exported. Could not save history · {err}"))
        }
    }
}
pub(super) fn start_export(
    s: &mut State,
    format: &str,
    job: impl FnOnce() -> ExportResult + Send + 'static,
) {
    if s.editor.job.is_some() {
        return;
    }
    let receipt = match source(s, format) {
        Ok(v) => v,
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
            return;
        }
    };
    let (tx, rx) = std::sync::mpsc::channel();
    s.editor.job = Some(rx);
    s.editor.export_record = Some(receipt);
    let label = match format {
        "deck_html" => "Paged Deck".to_owned(),
        "journey_html" => "Journey HTML".to_owned(),
        _ => format.to_uppercase(),
    };
    s.status = format!("Exporting {label}…");
    s.tone = Tone::Good;
    std::thread::spawn(move || {
        let _ = tx.send(job());
    });
}
pub(super) fn finish_export(s: &mut State, result: ExportResult) -> Result<String, String> {
    let receipt = s
        .editor
        .export_record
        .take()
        .ok_or("Missing export details")?;
    let (path, msg) = result?;
    record(s, receipt, path)?;
    Ok(msg)
}
fn restore(s: &mut State, path: &std::path::Path) -> Result<(), String> {
    project::restore(s, path, false)
}
pub(super) fn artwork(scene: &Scene, p: &StylePack, w: f32, h: f32) -> El {
    artwork_in(scene, p, w, h, scene.export_bounds())
}
pub(super) fn artwork_in(scene: &Scene, p: &StylePack, w: f32, h: f32, b: kurbo::Rect) -> El {
    paint_layers(scene,&scene.order, p, w,h,b)
}

pub(super) fn paint_layers(scene:&Scene, ids:&[crate::scene::Id],p:&StylePack,w:f32,h:f32,b:kurbo::Rect)->El {
    use kurbo::Affine;
    let z = ((w - 32.) as f64 / b.width().max(1.)).min((h - 32.) as f64 / b.height().max(1.));
    let t = Affine::translate((w as f64 / 2., h as f64 / 2.))
        * Affine::scale(z)
        * Affine::translate(-b.center().to_vec2());
    let mut panel = el().size(w, h).fill(c(RAISED)).radius(8.).clip_rounded(8.);
    for &id in ids {
        let n = &scene.nodes[id];
        let r = t.transform_rect_bbox(n.bounds());
        let path = n.rune_area(z);
        let blend = match n.blend.as_str() {
            "multiply" => rune::BlendMode::Multiply,
            "screen" => rune::BlendMode::Screen,
            "lighten" => rune::BlendMode::Lighten,
            _ => rune::BlendMode::Normal,
        };
        panel = panel.child(crate::finish::paint(
            rune::canvas(if let Some(g) = &n.gradient {
                Shape::new().fill_area_gradient(&path, g.live(&p.palette, r))
            } else {
                Shape::new().fill_area(&path, hexc(p.palette.get(&n.fill).unwrap_or(&n.fill)))
            })
            .absolute(r.x0 as f32, r.y0 as f32)
            .size(r.width() as f32, r.height() as f32)
            .blend_mode(blend),
            n,
            p,
        ));
    }
    panel
}
pub(super) fn shortcut(k: &str) -> Option<Tab> {
    let idx = k.parse::<usize>().ok()?.checked_sub(1)?;
    navigation::SPACES.get(idx).map(|&(tab, _, _)| tab)
}
pub(super) fn switch(s: &mut State, tab: Tab) {
    let slate = navigation::has_slate(s);
    if s.status.starts_with("Drag shapes")
        || s.status.starts_with("Ctrl+")
        || s.status.starts_with("Command+")
    {
        s.status = match tab {
            Tab::Design => "Drag shapes to move · Drag empty space to pan · Scroll to zoom",
            Tab::Mood => "Ctrl / ⌘ 3   ·   Select a swatch to edit its token",
            Tab::System => "Ctrl / ⌘ 2   ·   Changes apply to every layer using the token",
            Tab::Flows => "Ctrl / ⌘ 6   ·   Inspect user flows and Design vs Built captures",
            Tab::Exports if slate => "Ctrl / ⌘ 4   ·   Choose a format or prepare a Slate request",
            Tab::Exports => "Ctrl / ⌘ 4   ·   Choose a format",
            Tab::Versions => "Ctrl / ⌘ 5   ·   Preview saved versions or review agent branches",
        }
        .replace(
            "Ctrl / ⌘ ",
            if cfg!(target_os = "macos") {
                "Command+"
            } else {
                "Ctrl+"
            },
        );
    }
    if tab != Tab::Design {
        project::refresh::list_history_now(s);
    }
    let e = &mut s.editor;
    let from_design = e.tab == Tab::Design;
    if from_design && tab != Tab::Design {
        e.reset_navigation();
    }
    e.tab = tab;
    if tab == Tab::Flows {
        flows::reload(e);
    } else if tab == Tab::Mood {
        if e.flow_cache.is_none() {
            flows::reload(e);
        }
        if !e.specimens {
            board::open(e);
        }
    } else if tab == Tab::Versions {
        reload_branches(e);
    }
    if tab != Tab::Exports {
        e.sequence = None;
    }
    e.styles = tab == Tab::System;
    if e.styles
        && from_design
        && let Some(id) = e.sel
        && let Some(role) = REQUIRED_PALETTE
            .into_iter()
            .find(|k| *k == e.scene.nodes[id].fill)
    {
        if s.role != role {
            e.hex = rune::TextEdit::default();
        }
        s.role = role;
    }
}
fn apply_hex(s: &mut State) {
    let raw = s.editor.hex.text.trim().trim_start_matches('#');
    let Some(rgb) = parse_hex(&format!("#{raw}")) else {
        s.status = "Use six hex digits, for example #F05936".into();
        s.tone = Tone::Bad;
        return;
    };
    let mut p = s.doc.pack.clone();
    *p.palette.get_mut(s.role).unwrap() = to_hex(rgb);
    if !s.set(p) {
        return;
    }
    s.editor.hex = rune::TextEdit::default();
    s.status = format!("Updated {} · Undo to revert", s.role);
    s.tone = Tone::Good
}
pub(super) fn apply_mode(s: &mut State, r: Result<StylePack, String>) {
    match r {
        Ok(p) => {
            let name = crate::system_tokens::active(&p);
            if !s.set(p) {
                return;
            }
            s.editor.hex = rune::TextEdit::default();
            s.editor.mode_name = rune::TextEdit::default();
            s.status = format!("Active mode · {name}");
            s.tone = Tone::Good
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad
        }
    }
}
fn add_mode(s: &mut State) {
    let r = crate::system_tokens::duplicate(s.pack(), s.editor.mode_name.text.trim());
    apply_mode(s, r)
}
pub(super) fn next_mode(s: &mut State) {
    let modes = crate::system_tokens::modes(s.pack());
    let active = crate::system_tokens::active(s.pack());
    let i = modes.iter().position(|m| m == &active).unwrap_or(0);
    let r = crate::system_tokens::switch(s.pack(), &modes[(i + 1) % modes.len()]);
    apply_mode(s, r)
}
fn manage_modes(s: &State) -> El {
    use crate::system_tokens as token;
    let active = token::active(s.pack());
    let mut panel = col().gap(8.).child(heading("Token modes"));
    for (i, name) in token::modes(s.pack()).into_iter().enumerate() {
        let n = name.clone();
        panel = panel.child(
            row()
                .gap(6.)
                .child(
                    button(
                        format!("mode-{i}"),
                        &name,
                        if name == active {
                            Kind::Selected
                        } else {
                            Kind::Plain
                        },
                        true,
                        move |s| {
                            let p = token::switch(s.pack(), &n);
                            apply_mode(s, p)
                        },
                    )
                    .grow(1.),
                )
                .children((i > 0).then(|| {
                    button(
                        format!("delete-mode-{i}"),
                        "Remove",
                        Kind::Plain,
                        true,
                        move |s| {
                            let p = token::remove(s.pack(), &name);
                            apply_mode(s, p)
                        },
                    )
                })),
        );
    }
    panel
        .child(heading("Duplicate current mode").pt(10.))
        .child(
            row()
                .gap(7.)
                .child(
                    rune::text_input(&s.editor.mode_name, TextStyle::new(14., 450.))
                        .key("new-mode")
                        .label("New mode name")
                        .single_line()
                        .min_w(0.)
                        .grow(1.)
                        .h(36.)
                        .py(9.)
                        .fill(c(RAISED))
                        .px(10.)
                        .color(c(INK))
                        .placeholder("New mode name", c(DIM))
                        .on_edit(|s: &mut State| &mut s.editor.mode_name)
                        .on_submit(|s: &mut State, _| add_mode(s)),
                )
                .child(button(
                    "duplicate-mode",
                    "Create",
                    Kind::Primary,
                    !s.editor.mode_name.text.trim().is_empty(),
                    add_mode,
                )),
        )
}
// ---------------------------------------------------------------------------------------------
// Design System Variables: collections rail, colour groups and multi-mode tables
// ---------------------------------------------------------------------------------------------

const ROLE_GROUPS: [(&str, &[&str]); 3] = [
    ("Surface & BG", &["bg", "surface", "border"]),
    ("Ink & Text", &["ink", "muted"]),
    ("Action & Status", &["accent", "on_accent", "danger"]),
];

fn role_alias(role: &str) -> &'static str {
    match role {
        "bg" => "surface-canvas",
        "surface" => "surface-raised",
        "ink" => "text-primary",
        "muted" => "text-muted",
        "accent" => "action-primary",
        "on_accent" => "text-on-action",
        "danger" => "status-danger",
        "border" => "border-default",
        _ => "",
    }
}

/// Custom colour tokens in `palette.extra`: `(name, raw value)` for string values only.
fn custom_colors(p: &StylePack) -> Vec<(String, String)> {
    p.palette
        .extra
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
        .collect()
}

/// Slash-prefix groups among custom colour tokens (`brand/primary` → `brand`).
fn custom_groups(p: &StylePack) -> Vec<String> {
    let mut out: Vec<String> = custom_colors(p)
        .into_iter()
        .filter_map(|(k, _)| k.split_once('/').map(|(g, _)| g.to_owned()))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn collection_counts(p: &StylePack) -> [usize; 7] {
    [
        REQUIRED_PALETTE.len() + custom_colors(p).len(),
        REQUIRED_TYPE_ROLES.len() + p.typography.extra.len(),
        5 + p.layout.extra.len(),
        crate::system_tokens::modes(p).len(),
        p.shader.as_ref().map_or(0, |sh| 4 + sh.extra.len()),
        5 + p.motion.extra.len(),
        6 + p.scene3d.extra.len(),
    ]
}

fn rail_pill(key: String, title: &str, count: Option<usize>, selected: bool, action: impl Fn(&mut State) + 'static) -> El {
    let mut r = row()
        .key(key)
        .role("radio")
        .label(title)
        .checked(selected)
        .focusable(true)
        .h(30.)
        .px(10.)
        .gap(8.)
        .center_y()
        .radius(7.)
        .child(label(title, 12.5, if selected { 600. } else { 500. }, if selected { INK } else { DIM }).grow(1.).min_w(0.).truncate())
        .children(count.map(|n| mono(n.to_string(), 11., FAINT)))
        .on_press(action);
    r = if selected { r.fill(c(0x29394a)) } else { r.hover(c(HOVER)) };
    r
}

fn collections_rail(s: &State) -> El {
    const NAMES: [&str; 7] = ["Color", "Type", "Spacing & Radius", "Modes", "Shaders", "Motion", "3D / Primitives"];
    let counts = collection_counts(s.pack());
    let mut out = col().key("collections").gap(2.).child(heading("Collections").mb(4.));
    for (i, name) in NAMES.into_iter().enumerate() {
        out = out.child(rail_pill(format!("collection-{i}"), name, Some(counts[i]), s.editor.category == i, move |s| {
            s.editor.category = i
        }));
    }
    if s.editor.category == 0 {
        let current = s.editor.page.color_group.clone();
        let mut groups: Vec<String> = vec![String::new()];
        groups.extend(ROLE_GROUPS.iter().map(|(g, _)| (*g).to_owned()));
        groups.extend(custom_groups(s.pack()));
        out = out.child(heading("Groups").mt(10.).mb(4.));
        for (i, g) in groups.into_iter().enumerate() {
            let title = if g.is_empty() { "All".to_owned() } else { g.clone() };
            let selected = g == current;
            out = out.child(rail_pill(format!("color-group-{i}"), &title, None, selected, move |s| {
                s.editor.page.color_group = g.clone();
            }));
        }
    }
    out
}

fn swatch_pill(hex: &str, badge_text: Option<&str>) -> El {
    let rgb = parse_hex(hex);
    row()
        .gap(6.)
        .center_y()
        .h(26.)
        .px(6.)
        .radius(6.)
        .fill(c(RAISED))
        .min_w(0.)
        .child(el().size(14., 14.).radius(4.).fill(rgb.map_or(c(BG), |_| hexc(hex))).border(1., c(0x636c76)))
        .child(mono(rgb.map_or_else(|| hex.to_owned(), to_hex), 11.5, INK).min_w(0.).truncate())
        .children(badge_text.map(|b| label(b, 10.5, 550., FAINT).min_w(0.).truncate()))
}

/// Multi-mode colour Variables table: Name | one column per mode, grouped rows.
fn color_variables_table(s: &State, p: &StylePack, w: f32) -> El {
    use crate::system_tokens as token;
    let active = token::active(p);
    let modes = token::modes(p);
    let palettes: Vec<(String, Option<Palette>)> = modes
        .iter()
        .map(|m| {
            let pal = if *m == active { Some(p.palette.clone()) } else { token::switch(p, m).ok().map(|q| q.palette) };
            (m.clone(), pal)
        })
        .collect();
    let name_w = 190.;
    let col_w = ((w - name_w - 16.) / palettes.len().max(1) as f32).max(120.);
    let filter = s.editor.page.color_group.clone();

    let mut header = row().key("vars-header").h(32.).center_y().px(8.).child(label("Name", 12., 600., FAINT).w(name_w));
    for (i, (m, _)) in palettes.iter().enumerate() {
        let is_active = *m == active;
        let n = m.clone();
        let mut cell = row()
            .key(format!("vars-mode-{i}"))
            .role("button")
            .label(format!("Switch to {m} mode"))
            .focusable(true)
            .w(col_w)
            .h(28.)
            .px(8.)
            .gap(6.)
            .center_y()
            .radius(6.)
            .child(label(m.clone(), 12., if is_active { 650. } else { 550. }, if is_active { INK } else { DIM }).truncate())
            .children(is_active.then(|| label("active", 10.5, 550., PASS)))
            .on_press(move |s: &mut State| {
                let r = token::switch(s.pack(), &n);
                apply_mode(s, r)
            });
        cell = if is_active { cell.fill(c(0x29394a)) } else { cell.hover(c(HOVER)) };
        header = header.child(cell);
    }

    let mut groups: Vec<(String, Vec<(String, Option<&'static str>)>)> = ROLE_GROUPS
        .iter()
        .map(|(g, roles)| {
            let rows = roles
                .iter()
                .filter_map(|r| REQUIRED_PALETTE.iter().find(|k| *k == r).map(|k| ((*k).to_owned(), Some(*k))))
                .collect();
            ((*g).to_owned(), rows)
        })
        .collect();
    let mut custom: std::collections::BTreeMap<String, Vec<(String, Option<&'static str>)>> = Default::default();
    for (k, _) in custom_colors(p) {
        let g = k.split_once('/').map_or("Custom".to_owned(), |(g, _)| g.to_owned());
        custom.entry(g).or_default().push((k, None));
    }
    groups.extend(custom);

    let mut table = col().key("color-variables").w(w).radius(10.).border(1., c(EDGE)).fill(c(PANEL)).py(4.).child(header);
    for (g, rows) in groups {
        let shown = filter.is_empty() || filter == g;
        if !shown || rows.is_empty() {
            continue;
        }
        table = table.child(label(g.to_lowercase(), 11., 600., FAINT).px(12.).pt(8.).pb(2.));
        for (name, role) in rows {
            let selected = role == Some(s.role);
            let alias = role.map(role_alias).unwrap_or("");
            let mut r = row()
                .key(format!("var-{name}"))
                .h(36.)
                .px(8.)
                .center_y()
                .radius(6.)
                .child(
                    row()
                        .w(name_w)
                        .gap(6.)
                        .center_y()
                        .child(label(name.clone(), 12.5, 550., INK).min_w(0.).truncate())
                        .children((!alias.is_empty()).then(|| label(alias, 10.5, 500., FAINT).min_w(0.).truncate())),
                );
            for (_, pal) in &palettes {
                let raw = pal.as_ref().and_then(|pal| match role {
                    Some(k) => pal.get(k).map(str::to_owned),
                    None => pal.extra.get(&name).and_then(|v| v.as_str()).map(str::to_owned),
                });
                let cell = match raw {
                    Some(v) => match pal.as_ref().and_then(|pal| pal.get(&v)) {
                        // Custom token aliased to a role: show the resolved swatch + role badge.
                        Some(hex) => swatch_pill(hex, Some(&v)),
                        None => swatch_pill(&v, None),
                    },
                    None => label("—", 12., 500., FAINT),
                };
                r = r.child(row().w(col_w).px(4.).child(cell));
            }
            if let Some(k) = role {
                r = r
                    .role("radio")
                    .label(format!("{k} variable"))
                    .checked(selected)
                    .focusable(true)
                    .on_press(move |s: &mut State| {
                        if s.role != k {
                            s.editor.hex = rune::TextEdit::default();
                        }
                        s.role = k
                    });
                r = if selected { r.fill(c(0x29394a)) } else { r.hover(c(HOVER)) };
            }
            table = table.child(r);
        }
    }
    table
}

/// Typography Variables table: sample | Family | Weight | Size | Line % | Tracking.
fn type_variables_table(p: &StylePack, w: f32) -> El {
    let cols = ["Family", "Weight", "Size", "Line %", "Tracking"];
    let sample_w = (w * 0.34).max(180.);
    let col_w = ((w - sample_w - 16.) / cols.len() as f32).max(64.);
    let mut header = row().key("type-vars-header").h(30.).center_y().px(8.).child(label("Role", 12., 600., FAINT).w(sample_w));
    for h in cols {
        header = header.child(label(h, 12., 600., FAINT).w(col_w).truncate());
    }
    let mut table = col().key("type-variables").w(w).radius(10.).border(1., c(EDGE)).fill(c(PANEL)).py(4.).child(header);
    for name in REQUIRED_TYPE_ROLES {
        let Some(r) = p.typography.role(name) else { continue };
        let size = num(&r.size_px);
        let lh = num(&r.line_height);
        let line_pct = if lh <= 4. { lh * 100. } else { lh };
        let ts = pack_font(r, 16. / size.max(1.) as f32, name == "mono");
        let title = {
            let mut t = name.replace('_', " ");
            if let Some(f) = t.get_mut(0..1) {
                f.make_ascii_uppercase();
            }
            t
        };
        table = table.child(
            row()
                .key(format!("type-var-{name}"))
                .h(38.)
                .px(8.)
                .center_y()
                .child(
                    row()
                        .w(sample_w)
                        .gap(8.)
                        .center_y()
                        .child(text("Ag".to_owned()).font(ts).color(c(INK)))
                        .child(label(format!("{title} · {}/{}", size, line_pct.round()), 12.5, 500., DIM).min_w(0.).truncate()),
                )
                .child(label(r.family.clone(), 12., 500., INK).w(col_w).truncate())
                .child(mono(num(&r.weight).to_string(), 11.5, INK).w(col_w))
                .child(mono(format!("{size}px"), 11.5, INK).w(col_w))
                .child(mono(format!("{}%", line_pct.round()), 11.5, INK).w(col_w))
                .child(mono(format!("{}", num(&r.tracking)), 11.5, INK).w(col_w)),
        );
    }
    table
}

/// Pulls styles, components and references from every linked library.
pub(super) fn pull_libraries(s: &mut State) {
    if s.editor.scene.libraries.is_empty() {
        s.status = "No linked libraries yet. Link one in Design system.".into();
        s.tone = Tone::Quiet;
        return;
    }
    let Some(proj_root) = s.editor.file.parent().map(PathBuf::from) else {
        return;
    };
    let mut next_scene = s.editor.scene.clone();
    let mut next_pack = s.doc.pack.clone();
    match crate::branches::sync_linked_libraries(&proj_root, &mut next_scene, &mut next_pack) {
        Ok(rep) => {
            if rep.styles_updated > 0 {
                let _ = s.set(next_pack);
            }
            let _ = s.editor.commit_scene(next_scene);
            s.status = format!(
                "Pulled {} librar{} · {} styles, {} components, {} refs updated",
                rep.libraries_checked,
                if rep.libraries_checked == 1 { "y" } else { "ies" },
                rep.styles_updated,
                rep.components_updated,
                rep.refs_added
            );
            s.tone = Tone::Good;
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

fn linked_libraries_card(s: &State) -> El {
    let libs = &s.editor.scene.libraries;
    let mut card = col()
        .key("linked-libraries-card")
        .px(10.)
        .py(9.)
        .gap(6.)
        .radius(8.)
        .fill(c(0x161c26))
        .border(1., c(EDGE))
        .child(
            row()
                .center_y()
                .gap(5.)
                .child(label("Linked Libraries", 12., 600., INK).grow(1.))
                .child(mono(format!("{}", libs.len()), 11., DIM)),
        );
    for (ix, lib) in libs.iter().enumerate() {
        let idx = ix;
        card = card.child(
            row()
                .key(format!("lib-row-{ix}"))
                .h(24.)
                .px(6.)
                .gap(5.)
                .center_y()
                .radius(5.)
                .fill(c(RAISED))
                .child(label(&lib.name, 11.5, 520., INK).grow(1.).min_w(0.).truncate())
                .child(
                    button(
                        format!("lib-rm-{ix}"),
                        "−",
                        Kind::Plain,
                        true,
                        move |s| {
                            let mut next = s.editor.scene.clone();
                            if idx < next.libraries.len() {
                                let nm = next.libraries.remove(idx).name;
                                match s.editor.commit_scene(next) {
                                    Ok(_) => {
                                        s.status = format!("Unlinked library '{nm}'");
                                        s.tone = Tone::Quiet;
                                    }
                                    Err(err) => {
                                        s.status = err;
                                        s.tone = Tone::Bad;
                                    }
                                }
                            }
                        },
                    )
                    .w(20.)
                    .h(20.)
                    .px(0.),
                ),
        );
    }
    let mut actions = row().gap(5.).child(
        button("lib-add-folder", "+ Link library", Kind::Plain, true, |s| {
            let Some(proj_root) = s.editor.file.parent().map(PathBuf::from) else {
                s.status = "Save this project before linking a library".into();
                s.tone = Tone::Bad;
                return;
            };
            let dialog = rfd::FileDialog::new()
                .set_title("Choose an Atomic library project folder");
    crate::headless::ask(s, dialog, |d| d.select_folder(), move |s, dir| {
            let name = dir
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| "Library".into());
            let mut next_scene = s.editor.scene.clone();
            next_scene.libraries.push(crate::scene::LinkedLibrary {
                id: crate::scene::new_node_uid(),
                name: name.clone(),
                path: dir.to_string_lossy().to_string(),
                sync_style: true,
                sync_components: true,
                sync_moodboard: true,
                last_synced_ms: 0,
            });
            let mut next_pack = s.doc.pack.clone();
            match crate::branches::sync_linked_libraries(&proj_root, &mut next_scene, &mut next_pack) {
                Ok(rep) => {
                    let _ = s.set(next_pack);
                    let _ = s.editor.commit_scene(next_scene);
                    s.status = format!(
                        "Linked '{name}' · {} styles, {} components, {} refs pulled",
                        rep.styles_updated, rep.components_updated, rep.refs_added
                    );
                    s.tone = Tone::Good;
                }
                Err(err) => {
                    s.status = err;
                    s.tone = Tone::Bad;
                }
            }
            });
        })
        .grow(1.)
        .h(26.)
        .px(6.),
    );
    if !libs.is_empty() {
        actions = actions.child(
            button("lib-pull-all", "Pull updates", Kind::Primary, true, pull_libraries)
            .h(26.)
            .px(8.),
        );
    }
    card.child(actions)
}

fn systems(s: &State, width: f32) -> El {
    let p = s.pack();
    let cat = s.editor.category;
    let rail = row()
        .center_y()
        .gap(8.)
        .child(label("Variables", 15., 620., INK).grow(1.))
        .child(chrome::icon(
            "presets",
            "Apply a preset",
            chrome::MORE,
            false,
            |s, tx| navigation::show(s, navigation::Menu::Appearance, tx),
        ));
    let content = match cat {
        1 => type_section(p),
        2 => layout_section(p),
        3 => manage_modes(s),
        4 => shader_section(p),
        5 => motion_section(p),
        6 => scene_section(p),
        _ => col()
            .gap(11.)
            .child(
                row()
                    .center_y()
                    .gap(8.)
                    .child(label(s.role, 13., 560., INK).w(82.).truncate())
                    .child(
                        rune::text_input(
                            &s.editor.hex,
                            TextStyle::new(14., 480.).family(Family::SystemMono),
                        )
                        .key("edit-hex")
                        .label("Hex color")
                        .single_line()
                        .grow(1.)
                        .min_w(0.)
                        .h(35.)
                        .py(8.)
                        .px(8.)
                        .radius(5.)
                        .fill(c(RAISED))
                        .color(c(INK))
                        .placeholder(
                            p.palette.get(s.role).unwrap_or("#FFFFFF").to_string(),
                            c(DIM),
                        )
                        .on_edit(|s: &mut State| &mut s.editor.hex)
                        .on_submit(|s: &mut State, _| apply_hex(s)),
                    )
                    .children((!s.editor.hex.text.trim().is_empty()).then(||button(
                        "apply-hex","Apply", Kind::Primary,true, apply_hex,
                    ).px(10.))),
            ),
    };
    let rail_width=if matches!(cat,0|3){304.}else{(width*0.36).clamp(310.,398.)};
    let left = col()
        .key("token-editor")
        .w(rail_width)
        .h_full()
        .min_h(0.)
        .pt(14.)
        .gap(12.)
        .fill(c(PANEL))
        .child(rail.px(16.))
        .child(
            col()
                .key(format!("category-{cat}"))
                .grow(1.)
                .min_h(0.)
                .scroll(ScrollSpec::default())
                .px(16.)
                .pb(30.)
                .gap(14.)
                .child(collections_rail(s))
                .child(content)
                .child(linked_libraries_card(s)),
        );
    let group = s.editor.page.color_group.clone();
    let preview_ver = hash_with(|h| {
        s.tab_id.hash(h);
        width.to_bits().hash(h);
        cat.hash(h);
        group.hash(h);
        s.role.hash(h);
        s.editor.undo.is_empty().hash(h);
        s.editor.redo.is_empty().hash(h);
        s.editor.page.contrast.hash(h);
        if cat == 5 {
            s.flip.hash(h);
            s.snappy.hash(h);
        }
        hash_scene(&s.editor.scene, h);
        hash_pack(p, h);
    });
    let preview = rune::memo(format!("system-preview-{}", s.tab_id), preview_ver, || {
        let w = (width - rail_width - 48.).clamp(290., 1050.);
        let h = (w * 0.47).clamp(245., 405.);
        let count = s
            .editor
            .scene
            .nodes
            .values()
            .filter(|n| n.gradient.as_ref().map_or(n.fill==s.role, |g|g.stops.iter().any(|stop|stop.color==s.role)))
            .count();
        let checks = p.contrast();
        let fails = checks.iter().filter(|c| !c.passes()).count();
        let title=if cat==0{
            format!("{}   ·   {count} {}",s.role, if count==1{"layer"}else{"layers"})
        }else{p.name.clone()};
        let mut preview=col().key("system-preview").grow(1.).min_w(0.).h_full()
            .scroll(ScrollSpec::default()).px(24.).pt(18.).gap(14.).pb(28.)
            .child(row().center_y().gap(8.)
                .child(label(title,18.,600.,INK).min_w(0.).grow(1.).truncate())
                .children((!s.editor.undo.is_empty()).then(||chrome::icon("style-undo","Undo",chrome::UNDO,false,|s,tx|{tx.instant();s.history(false)})))
                .children((!s.editor.redo.is_empty()).then(||chrome::icon("style-redo","Redo",chrome::REDO,false,|s,tx|{tx.instant();s.history(true)})))
                .child(button("contrast",&format!("AA   {}/{}",checks.len()-fails,checks.len()),Kind::Plain,true,
                     |s|s.editor.page.contrast=!s.editor.page.contrast).px(10.).border(1.,c(if fails==0{EDGE}else{FAIL})))
                .child(button("active-mode",&format!("Mode   {}",crate::system_tokens::active(p)),Kind::Plain,true,|s|s.editor.category=3).px(11.)))
            .children((s.editor.page.contrast||fails>0).then(||row().gap(7.).children(checks.iter().filter(|check|s.editor.page.contrast||!check.passes()).map(badge))))
            .children(match cat{
                0=>Some(color_variables_table(s,p,w)),
                1=>Some(type_variables_table(p,w)),
                _=>None,
            })
            .child(artwork(&s.editor.scene,p,w,h));
        if matches!(cat,4|5|6) {
            let f=Frame{k:w/1920.};
            preview=preview.child(match cat{
                4=>shaded(title_card(p,f,w,w*0.467),p),
                5=>motion_board(s,Frame{k:w/960.},w,w*0.32),
                _=>shaded(mood_board(p,f,w,w*0.467),p),
            });
        }else{
            preview=preview.child(lower_third(p,Frame{k:w/960.},w,w*0.29));
        }
        col().grow(1.).min_w(0.).h_full().child(preview)
    });
    row().h_full().w_full().child(left).child(preview)
}
pub(super) fn prepare(s: &mut State, movie: bool) {
    s.editor.export_gate = None;
    let e = &s.editor;
    let driver = e.slate_driver;
    let result = sequence::still(e).and_then(|scene| {
        if movie && let Some(p) = &e.sequence {
            return crate::slate::Job::between(
                e.file.parent().unwrap(),
                p.clip.clone(),
                s.pack(),
                if e.double { 2. } else { 1. },
                e.clear,
            )
            .map(|j| j.with_driver(driver));
        }
        crate::slate::Job::new(
            e.file.parent().unwrap(),
            scene,
            s.pack(),
            if e.double { 2. } else { 1. },
            e.clear,
            movie,
        )
        .map(|j| j.with_driver(driver))
    });
    match result {
        Ok(job) => start_export(
            s,
            if movie { "Slate MOV" } else { "Slate PNG" },
            move || job.run(),
        ),
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

fn export_preflight_report(s: &State) -> crate::lint::Report {
    let e = &s.editor;
    let mut opts = e.lint_options(s.pack(), false);
    if e.selected_only {
        // Defer aspect check to selected scope bounds so a multi-frame board doesn't falsely
        // block exporting one properly proportioned frame.
        let aspect = opts.aspect.take();
        let mut rep = crate::lint::check_with_options(&e.scene, s.pack(), &opts);
        let scoped_vec = e.scene.scope(&e.selection());
        let scoped: std::collections::HashSet<_> = scoped_vec.iter().copied().collect();
        rep.findings.retain(|f| f.primary.is_none_or(|id| scoped.contains(&id)));
        if let Some(aspect_str) = aspect.as_deref() {
            let target_ratio = match aspect_str.trim() {
                "16:9" => Some(16.0 / 9.0),
                "9:16" => Some(9.0 / 16.0),
                "4:5" => Some(4.0 / 5.0),
                "1:1" => Some(1.0),
                _ => None,
            };
            if let Some(expected) = target_ratio {
                let b = scoped_vec
                    .iter()
                    .filter_map(|&id| e.scene.nodes.get(id).map(crate::scene::Node::bounds))
                    .reduce(|a, b| a.union(b))
                    .unwrap_or(kurbo::Rect::ZERO);
                if b.width() > 0.5 && b.height() > 0.5 {
                    let actual = b.width() / b.height();
                    if ((actual - expected) / expected).abs() > 0.02 {
                        rep.findings.push(crate::lint::Finding {
                            code: "aspect_mismatch",
                            severity: crate::lint::Severity::Error,
                            node_ids: vec![],
                            labels: vec![],
                            message: format!(
                                "Selection aspect {:.3} ({:.0} × {:.0}) does not match {}",
                                actual,
                                b.width(),
                                b.height(),
                                aspect_str.trim()
                            ),
                            metrics: None,
                            fixable: false,
                            primary: None,
                            secondary: None,
                        });
                    }
                }
            }
        }
        rep.error_count = rep
            .findings
            .iter()
            .filter(|f| f.severity == crate::lint::Severity::Error)
            .count();
        rep.warning_count = rep.findings.len() - rep.error_count;
        rep.ok = rep.error_count == 0;
        rep
    } else {
        crate::lint::check_with_options(&e.scene, s.pack(), &opts)
    }
}

fn run_slate_export_unchecked(s: &mut State, movie: bool, via_pc: bool) {
    s.editor.export_gate = None;
    if via_pc {
        if movie {
            peer::request_movie(s);
        } else {
            peer::request_slate(s);
        }
    } else {
        prepare(s, movie);
    }
}

pub(super) fn request_slate_guarded(s: &mut State, movie: bool, via_pc: bool) {
    let rep = export_preflight_report(s);
    if rep.error_count == 0 {
        run_slate_export_unchecked(s, movie, via_pc);
    } else {
        s.editor.export_gate = Some(editor::ExportGate { movie, via_pc });
        s.tone = Tone::Bad;
        s.status = format!(
            "Slate preflight blocked · {} error{} — fix, mark 3% break, or Ship anyway",
            rep.error_count,
            plural(rep.error_count)
        );
    }
}

fn preflight_strip(s: &State, report: &crate::lint::Report) -> El {
    let e = &s.editor;
    if report.error_count == 0 {
        // Keep clean preflight quiet (no 30px bordered box when 0 errors & 0 warnings).
        if report.warning_count == 0 && report.silenced_count == 0 {
            return row()
                .key("preflight-clean")
                .center_y()
                .gap(6.)
                .child(el().size(6., 6.).radius(3.).fill(c(0x56d39a)))
                .child(label("Preflight clean", 11.5, 500., DIM));
        }
        let mut text = if report.warning_count == 0 {
            "Preflight clean".to_string()
        } else {
            format!(
                "{} warning{}{}",
                report.warning_count,
                plural(report.warning_count),
                if navigation::has_slate(s) { " · ready for Slate" } else { "" }
            )
        };
        if report.silenced_count > 0 {
            text.push_str(&format!("  ·  {} intentional 3%", report.silenced_count));
        }
        let dot = if report.warning_count == 0 { 0x56d39a } else { 0xf5b942 };
        let mut strip = row()
            .key("preflight-clean")
            .h(30.)
            .px(10.)
            .gap(8.)
            .center_y()
            .radius(7.)
            .fill(c(0x1f242c))
            .border(1., c(dot).alpha(0.35))
            .child(el().size(7., 7.).radius(3.5).fill(c(dot)))
            .child(label(text, 12., 540., INK).grow(1.).min_w(0.).truncate());
        if report.warning_count > 0 {
            strip = strip.child(
                button("preflight-xray", "Open X-Ray", Kind::Plain, true, |s| {
                    s.editor.xray_lint = true;
                    let pack = s.pack().clone();
                    s.editor.refresh_audit_now(&pack);
                    switch(s, Tab::Design);
                })
                .h(22.)
                .px(8.),
            );
        }
        return strip;
    }

    let gate = e.export_gate;
    let blocking: Vec<_> = report
        .findings
        .iter()
        .filter(|f| f.severity == crate::lint::Severity::Error)
        .take(4)
        .cloned()
        .collect();
    let header_title = if gate.is_some() {
        format!(
            "Slate handoff paused · {} blocking issue{}",
            report.error_count,
            plural(report.error_count)
        )
    } else {
        format!(
            "Preflight · {} blocking issue{} for Slate",
            report.error_count,
            plural(report.error_count)
        )
    };
    let first_target = blocking.first().and_then(|f| f.primary);
    let mut header = row()
        .center_y()
        .gap(8.)
        .child(el().size(7., 7.).radius(3.5).fill(c(0xff5a5f)))
        .child(label(header_title, 12.5, 600., 0xffc7c9).grow(1.).min_w(0.).truncate())
        .child(
            button("preflight-open-xray", "Open X-Ray", Kind::Plain, true, move |s| {
                s.editor.xray_lint = true;
                let pack = s.pack().clone();
                s.editor.refresh_audit_now(&pack);
                if let Some(id) = first_target
                    && s.editor.scene.nodes.contains_key(id)
                {
                    s.editor.select_ids(vec![id]);
                    s.editor.zoom_selected();
                }
                switch(s, Tab::Design);
            })
            .h(24.)
            .px(8.),
        );
    if let Some(g) = gate {
        header = header.child(
            button(
                "preflight-ship-anyway",
                "Ship anyway",
                Kind::Plain,
                e.job.is_none(),
                move |s| run_slate_export_unchecked(s, g.movie, g.via_pc),
            )
            .h(24.)
            .px(9.),
        );
    }
    let mut card = col()
        .key("preflight-gate-card")
        .px(11.)
        .py(9.)
        .gap(6.)
        .radius(8.)
        .fill(c(0x2a1f24))
        .border(1., c(0xff5a5f).alpha(if gate.is_some() { 0.85 } else { 0.45 }))
        .child(header);
    for (idx, f) in blocking.into_iter().enumerate() {
        let mut line = row()
            .key(format!("preflight-item-{idx}"))
            .center_y()
            .gap(6.)
            .child(
                mono(f.short_badge(), 10.5, INK)
                    .px(5.)
                    .py(2.)
                    .radius(4.)
                    .fill(c(0x52252b)),
            )
            .child(label(f.message.clone(), 12., 480., INK).grow(1.).min_w(0.).truncate());
        if f.fixable {
            let f_fix = f.clone();
            line = line.child(
                button(
                    format!("preflight-fix-{idx}"),
                    "Fix",
                    Kind::Selected,
                    true,
                    move |s| editor::controls::fix_finding_action(s, f_fix.clone()),
                )
                .h(22.)
                .px(8.),
            );
        }
        if let Some(tid) = f.primary {
            line = line.child(
                button(
                    format!("preflight-3pct-{idx}"),
                    "Deliberate",
                    Kind::Plain,
                    true,
                    move |s| editor::controls::mark_declared_break_action(s, tid),
                )
                .h(22.)
                .px(7.),
            );
        }
        card = card.child(line);
    }
    card
}
fn delivery(s: &State, width: f32) -> El {
    let slate = navigation::has_slate(s);
    let e = &s.editor;
    let (ext,_)=editor::export_format(e);
    let vector=matches!(ext,"svg"|"html"|"deck_html"|"journey_html"|"pdf"|"tsx");
    let special=(e.sequence.is_some() || e.mono).then(||sequence::still(e).unwrap_or_default());
    let scene=special.as_ref().unwrap_or(&e.scene);
    let partial=(special.is_none() && e.selected_only).then(||scene.scope(&e.selection()));
    let ids=partial.as_deref().unwrap_or(&scene.order);
    let frame=ids.iter().copied().find(|id|scene.nodes[*id].is_frame() && scene.nodes[*id].parent.is_none())
        .filter(|parent|scene.scope(&[*parent]).len() == ids.len());
    let bounds=frame.map(|id|scene.nodes[id].bounds()).or_else(||ids.iter().map(|id|scene.nodes[*id].bounds()).reduce(|a,b|a.union(b))).unwrap_or(kurbo::Rect::new(0.,0.,512.,512.));
    let no_frames=e.clear.then(||ids.iter().copied().filter(|i|!scene.nodes[*i].is_frame()).collect::<Vec<_>>());
    let ids=no_frames.as_deref().unwrap_or(ids);
    let w=(width-235.-52.).clamp(300.,1100.);
    let paint=if !e.mono && ids.iter().all(|i|!scene.nodes[*i].is_frame()) {
        let dark=ids.iter().any(|id| {
            let n=&scene.nodes[*id];
            parse_hex(s.pack().palette.get(&n.fill).unwrap_or(&n.fill)).is_some_and(|rgb|rel_luminance(rgb)<0.10)
        });
        if dark {0xe7e8ed}else{RAISED}
    }else{RAISED};
    let shaded=ids.iter().any(|i|scene.nodes[*i].shaded());
    let mut right = col().grow(1.).min_w(0.).h_full().min_h(0.).child(
        col()
            .px(26.)
            .pt(20.)
            .gap(12.)
            .child(
                row()
                    .center_y()
                    .child(
                        label(
                            if let Some(seq) = &e.sequence {
                                seq.title()
                            } else if e.selected_only {
                                "Selected layers"
                            } else {
                                "Current artwork"
                            },
                            18.,
                            600.,
                            INK,
                        )
                        .grow(1.)
                        .min_w(0.)
                        .truncate(),
                    )
                    .gap(8.)
                    .children(
                        e.peer
                            .as_ref()
                            .filter(|p| p.is_client() && e.sequence.is_none())
                            .map(|_| {
                                button(
                                    "pc-png",
                                    "PC PNG",
                                    Kind::Plain,
                                    e.job.is_none() && !ids.is_empty(),
                                    peer::request,
                                )
                            }),
                    )
                    .children(
                        (cfg!(windows) && slate && !e.peer.as_ref().is_some_and(|p| p.is_client())).then(
                            || {
                                button(
                                    "slate-driver",
                                    &format!("Driver: {}", e.slate_driver.label()),
                                    Kind::Plain,
                                    e.job.is_none(),
                                    |s| {
                                        s.editor.slate_driver = s.editor.slate_driver.next();
                                        s.status = format!(
                                            "Slate driver: {}",
                                            s.editor.slate_driver.label()
                                        );
                                        s.tone = Tone::Quiet;
                                    },
                                )
                                .px(9.)
                            },
                        ),
                    )
                    .children(slate.then(|| button(
                        "slate-png",
                        if e.peer.as_ref().is_some_and(|p| p.is_client()) {
                            "Slate via PC"
                        } else {
                            "Slate PNG"
                        },
                        Kind::Plain,
                        e.job.is_none()
                            && !ids.is_empty()
                            && (e.sequence.is_none()
                                || !e.peer.as_ref().is_some_and(|p| p.is_client())),
                        |s| {
                            let via_pc = s.editor.peer.as_ref().is_some_and(|p| p.is_client());
                            request_slate_guarded(s, false, via_pc);
                        },
                    )))
                    .children(slate.then(|| button(
                        "slate-mov",
                        if e.peer.as_ref().is_some_and(|p| p.is_client()) {
                            "PC Slate MOV"
                        } else {
                            "Slate MOV"
                        },
                        Kind::Plain,
                        e.job.is_none() && !ids.is_empty(),
                        |s| {
                            let via_pc = s.editor.peer.as_ref().is_some_and(|p| p.is_client());
                            request_slate_guarded(s, true, via_pc);
                        },
                    ))),
            )
            .child(preflight_strip(s, &export_preflight_report(s)))
            .children((sequence::pair(e).is_some() || e.sequence.is_some()).then(||sequence::button_or_transport(s,w)))
            .child(paint_layers(scene,ids,s.pack(),w,(w*0.32).min(280.),bounds).fill(c(paint)))
            .children((vector && shaded).then(||label("This format keeps vector fills. Choose PNG or MOV to include shaders.",12.,450.,DIM))),
    );
    right = right.child(list(s, false, width));
    row()
        .w_full()
        .h_full()
        .child(editor::export_panel(e))
        .child(right)
}

/// Design-canvas branch compare views (`Editor::branch_compare_mode`).
pub(super) const BRANCH_VIEW: u8 = 0;
pub(super) const MAIN_VIEW: u8 = 1;
pub(super) const SPLIT_VIEW: u8 = 2;

/// Folder holding `.atomic-branches/`: the project root, also for files under `pages/`.
pub(super) fn branch_root(e: &editor::Editor) -> Option<PathBuf> {
    crate::pages::project_root_for(&e.file).or_else(|| e.file.parent().map(PathBuf::from))
}

pub(super) fn branches_stamp(root: &std::path::Path) -> (u64, u128) {
    crate::recent::file_mtime_key(&root.join(".atomic-branches"))
}

/// Re-reads the branch summaries and remembers the folder stamp.
pub(super) fn reload_branches(e: &mut editor::Editor) {
    let Some(root) = branch_root(e) else {
        e.branches.clear();
        return;
    };
    e.branches_stamp = branches_stamp(&root);
    e.branches = crate::branches::list_branches(&root);
}

pub(super) fn pending_branches(e: &editor::Editor) -> Vec<&crate::branches::BranchSummary> {
    e.branches
        .iter()
        .filter(|b| b.status == crate::branches::BranchStatus::Pending)
        .collect()
}

/// Loads `branch_id` into compare: conflicts against main, merged tokens, Branch view.
pub(super) fn open_branch_compare(s: &mut State, branch_id: &str) -> Result<(), String> {
    let root = branch_root(&s.editor).ok_or("Save this project first")?;
    let (bf, revision) = crate::branches::read_review(&root, branch_id)?;
    s.editor.branch_revision = Some(revision);
    let e = &mut s.editor;
    e.preview = None;
    e.branch_conflicts = crate::branches::detect_taste_conflicts(&e.scene, &bf.scene);
    e.branch_style = crate::branches::merge_branch_style(&s.doc.pack, &bf.style);
    e.branch_preview = Some(bf);
    e.branch_compare_mode = BRANCH_VIEW;
    e.branch_split_ratio = 0.5;
    e.branch_split_origin = None;
    Ok(())
}

/// Opens the newest pending branch, or the next pending one after the branch in compare.
pub(super) fn open_next_pending_branch(s: &mut State) {
    let pending: Vec<String> = pending_branches(&s.editor)
        .into_iter()
        .map(|b| b.id.clone())
        .collect();
    let Some(first) = pending.first() else {
        return;
    };
    let current = s.editor.branch_preview.as_ref().map(|b| b.id.as_str());
    let next = current
        .and_then(|cur| pending.iter().position(|id| id == cur))
        .map_or(first, |i| &pending[(i + 1) % pending.len()])
        .clone();
    if s.editor.tab != Tab::Design {
        switch(s, Tab::Design);
    }
    match open_branch_compare(s, &next) {
        Ok(()) => {
            s.status = format!("Comparing branch '{next}' · Tab flips Main and Branch · Esc closes");
            s.tone = Tone::Quiet;
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

/// Keeps the branch in compare current when an agent rewrites or resolves it on disk.
pub(super) fn refresh_branch_compare(s: &mut State) {
    let Some(bf) = &s.editor.branch_preview else {
        return;
    };
    let fresh = s.editor.branches.iter().find(|b| b.id == bf.id);
    if fresh.is_some_and(|b| b.updated_at_ms == bf.updated_at_ms && b.status == bf.status) {
        return;
    }
    if fresh.is_none() {
        close_branch_compare(&mut s.editor);
        return;
    }
    let (id, mode, ratio) = (bf.id.clone(), s.editor.branch_compare_mode, s.editor.branch_split_ratio);
    if open_branch_compare(s, &id).is_ok() {
        s.editor.branch_compare_mode = mode;
        s.editor.branch_split_ratio = ratio;
    }
}

pub(super) fn close_branch_compare(e: &mut editor::Editor) {
    e.branch_revision = None;
    e.branch_preview = None;
    e.branch_menu = false;
    e.branch_conflicts.clear();
    e.branch_style = None;
    e.branch_split_origin = None;
}

pub(super) fn set_branch_compare_mode(e: &mut editor::Editor, mode: u8) {
    e.branch_compare_mode = mode.min(SPLIT_VIEW);
    if e.branch_split_ratio <= 0. {
        e.branch_split_ratio = 0.5;
    }
}

/// A/B blink: Branch and Split go to Main, Main goes back to Branch.
pub(super) fn toggle_branch_blink(e: &mut editor::Editor) {
    let next = if e.branch_compare_mode == MAIN_VIEW { BRANCH_VIEW } else { MAIN_VIEW };
    set_branch_compare_mode(e, next);
}

pub(super) fn set_branch_split_ratio(e: &mut editor::Editor, ratio: f32) {
    e.branch_split_ratio = if ratio.is_finite() { ratio.clamp(0.05, 0.95) } else { 0.5 };
}

/// Short warning for the review bar, e.g. `1 pinned conflict: Brand Mark (fill)`.
pub(super) fn conflict_summary(conflicts: &[crate::branches::TasteConflict]) -> Option<String> {
    let first = conflicts.first()?;
    let more = if conflicts.len() > 1 {
        format!(" +{} more", conflicts.len() - 1)
    } else {
        String::new()
    };
    Some(format!(
        "{} pinned conflict{}: {} ({}){more}",
        conflicts.len(),
        plural(conflicts.len()),
        first.label,
        first.pinned_props.join(", ")
    ))
}

fn reviewed_proposal<'a>(s: &'a State, id: &str) -> Option<(&'a crate::branches::BranchFile, [u8; 32])> {
    let branch = s.editor.branch_preview.as_ref()?;
    if branch.id != id || branch.status != crate::branches::BranchStatus::Pending {
        return None;
    }
    Some((branch, s.editor.branch_revision?))
}

/// Merges the branch into main as one undo step: artwork by uid (human taste pins kept unless
/// `accept_pinned_overrides`), plus the branch's design-token changes when it has any.
pub(super) fn accept_branch_in_ui(s: &mut State, branch_id: &str, accept_pinned_overrides: bool) {
    let Some(root) = branch_root(&s.editor) else {
        s.status = "Save this project first".into();
        s.tone = Tone::Bad;
        return;
    };
    let Some((bf, revision)) = reviewed_proposal(s, branch_id) else { return };
    match crate::branches::merge_branch_into_main(&s.editor.scene, &bf.scene, accept_pinned_overrides) {
        Ok((merged, added, updated)) => {
            let next_style = crate::branches::merge_branch_style(&s.doc.pack, &bf.style);
            if let Err(err) = project::checkpoint(s, "before-branch-accept")
                .and_then(|_| crate::branches::resolve_review(&root, branch_id, revision, crate::branches::BranchStatus::Accepted))
            {
                s.status = err;
                s.tone = Tone::Bad;
                return;
            }
            let tokens = next_style.is_some();
            let old = std::mem::replace(&mut s.editor.scene, merged);
            if let Some(pack) = next_style {
                let old_pack = std::mem::replace(&mut s.doc.pack, pack);
                let ids = s
                    .editor
                    .selection()
                    .into_iter()
                    .filter(|id| old.nodes.contains_key(*id))
                    .collect();
                s.editor.remember(editor::Change::Merge(old, ids, Box::new(old_pack)));
                s.editor.publish = true;
                s.editor.changed = true;
            } else {
                s.editor.record(old);
            }
            reload_branches(&mut s.editor);
            close_branch_compare(&mut s.editor);
            switch(s, Tab::Design);
            s.status = format!(
                "Accepted branch '{branch_id}' (+{added} new, {updated} updated{} · Save or Undo)",
                if tokens { ", tokens" } else { "" }
            );
            s.tone = Tone::Good;
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

pub(super) fn dismiss_branch_in_ui(s: &mut State, branch_id: &str) {
    let Some(root) = branch_root(&s.editor) else {
        return;
    };
    let Some((_, revision)) = reviewed_proposal(s, branch_id) else { return };
    match crate::branches::resolve_review(&root, branch_id, revision, crate::branches::BranchStatus::Dismissed) {
        Ok(()) => {
            reload_branches(&mut s.editor);
            close_branch_compare(&mut s.editor);
            s.status = format!("Discarded branch '{branch_id}'");
            s.tone = Tone::Quiet;
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

fn list(s: &State, history: bool, width: f32) -> El {
    let items: Vec<PathBuf> = if history {
        s.editor.versions.clone()
    } else {
        s.editor.outputs.iter().map(|r| r.path.clone()).collect()
    };
    let mut rows = col()
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .px(24.)
        .pt(24.)
        .gap(12.)
        .child(label(
            if history {
                "Project versions"
            } else {
                "Exported files"
            },
            22.,
            600.,
            INK,
        ));
    if history {
        if !s.editor.branches.is_empty() {
            let pending: Vec<(usize, &crate::branches::BranchSummary)> = s
                .editor
                .branches
                .iter()
                .enumerate()
                .filter(|(_, b)| b.status == crate::branches::BranchStatus::Pending)
                .collect();
            let resolved: Vec<(usize, &crate::branches::BranchSummary)> = s
                .editor
                .branches
                .iter()
                .enumerate()
                .filter(|(_, b)| b.status != crate::branches::BranchStatus::Pending)
                .collect();
            let mut br_head = row().center_y().gap(8.).child(heading("Agent branches"));
            if !resolved.is_empty() {
                let res_label = format!(
                    "{} Resolved ({})",
                    if s.editor.show_resolved_branches { "−" } else { "+" },
                    resolved.len()
                );
                br_head = br_head.child(
                    button(
                        "toggle-resolved-branches",
                        &res_label,
                        Kind::Plain,
                        true,
                        |s| s.editor.show_resolved_branches = !s.editor.show_resolved_branches,
                    )
                    .h(22.)
                    .px(7.),
                );
            }
            rows = rows.child(br_head);
            let visible_iter = pending.into_iter().chain(
                s.editor
                    .show_resolved_branches
                    .then_some(resolved)
                    .into_iter()
                    .flatten(),
            );
            for (bi, br) in visible_iter {
                let bid = br.id.clone();
                let is_sel = s
                    .editor
                    .branch_preview
                    .as_ref()
                    .is_some_and(|p| p.id == br.id);
                let status_str = match br.status {
                    crate::branches::BranchStatus::Pending => "Pending",
                    crate::branches::BranchStatus::Accepted => "Accepted",
                    crate::branches::BranchStatus::Dismissed => "Dismissed",
                };
                let actor = br
                    .provenance
                    .as_ref()
                    .map(|p| p.actor.as_str())
                    .unwrap_or("agent");
                let detail = if br.conflict_count > 0 {
                    format!(
                        "{status_str} · {actor} · {} layers · {} pin conflicts",
                        br.node_count, br.conflict_count
                    )
                } else {
                    format!("{status_str}   {actor}   {} layers", br.node_count)
                };
                rows = rows.child(
                    row()
                        .key(format!("branch-entry-{bi}"))
                        .h(48.)
                        .px(12.)
                        .radius(8.)
                        .fill(c(if is_sel { 0x25364a } else { PANEL }))
                        .border(
                            1.,
                            c(if br.status == crate::branches::BranchStatus::Pending {
                                0x5ea2ff
                            } else {
                                EDGE
                            })
                            .alpha(0.45),
                        )
                        .hover(c(HOVER))
                        .center_y()
                        .gap(12.)
                        .role("button")
                        .label(format!("Preview branch {}", br.id))
                        .focusable(true)
                        .on_press(move |s: &mut State| {
                            if let Err(err) = open_branch_compare(s, &bid) {
                                s.status = err;
                                s.tone = Tone::Bad;
                            }
                        })
                        .child(chrome::glyph_sized(chrome::BRANCH,if is_sel {INK} else {DIM},16.))
                        .child(label(&br.id, 13.5, 580., INK).max_w(220.).truncate())
                        .child(mono(detail, 11.5, DIM).grow(1.).min_w(0.).truncate()),
                );
            }
        }
        if let Some(file) = s.editor.previous_copy.clone() {
            rows = rows.child(button(
                "previous-copy",
                "Show previous local copy",
                Kind::Plain,
                true,
                move |s| {
                    if let Err(err) = crate::headless::reveal_path(&file) {
                        s.status = err.to_string();
                        s.tone = Tone::Bad;
                    }
                },
            ));
        }
    }
    if !history && let Some(err) = &s.editor.export_warning {
        rows = rows.child(label(err, 13., 500., FAIL).wrap())
    }
    if items.is_empty() {
        rows = rows.child(label(
            if history {
                "Save your first version to start history."
            } else {
                "No exports yet."
            },
            14.,
            450.,
            DIM,
        ))
    }
    for (i, p) in items.iter().enumerate() {
        let file = p.clone();
        let title = if history {
            let kind = crate::history::kind(&file).unwrap_or("saved");
            format!(
                "Version {}   ·   {}",
                items.len() - i,
                kind.replace('-', " ")
            )
        } else {
            file_name(p)
        };
        let detail = if history {
            let ts = p
                .file_name()
                .and_then(|v| v.to_str())
                .and_then(|v| v.split('-').next())
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or_default();
            let elapsed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs()
                .saturating_sub(ts / 1_000_000);
            if elapsed < 60 {
                "Just now".into()
            } else if elapsed < 3600 {
                format!("{} min ago", elapsed / 60)
            } else {
                format!("{} h ago", elapsed / 3600)
            }
        } else {
            let r = &s.editor.outputs[i];
            format!(
                "{}  ·  {}×{}{}",
                r.label,
                r.scale,
                if r.clear { "  ·  Alpha" } else { "" },
                if r.mono { "  ·  Mono" } else { "" }
            )
        };
        let path = (!history)
            .then(|| s.editor.outputs[i].revision.as_ref())
            .flatten()
            .and_then(|v| s.editor.versions.iter().find(|p| p.file_name() == Some(v.as_ref())).cloned());
        let selected=if history{s.editor.preview.as_ref().is_some_and(|(f,_)|f==p)}else{
            s.editor.page.receipt.as_ref()==Some(&(file.clone(),s.editor.outputs[i].revision.clone()))
        };
        let revision=if history{None}else{s.editor.outputs[i].revision.clone()};
        let disclosure=file.clone();
        let mut line=row().key(format!("entry-{i}")).h(50.).px(12.).radius(8.)
            .fill(c(if selected{0x25364a}else{PANEL})).hover(c(HOVER)).center_y().gap(12.)
            .role("button").label(format!("{} {title}",if history{"Preview"}else{"Export options for"})).focusable(true)
            .on_press(move|s:&mut State|{
                if history {
                    if let Err(err)=project::preview(s,disclosure.clone()){s.status=err;s.tone=Tone::Bad;}
                }else{
                    s.editor.page.receipt=(!selected).then(||(disclosure.clone(),revision.clone()));
                }
            }).child(label(title,14.,550.,INK).max_w((width*0.24).min(340.)).truncate())
              .child(mono(detail,12.,DIM).grow(1.).min_w(0.).truncate());
        if !history && selected {
            if let Some(path)=path{
                line=line.child(chrome::icon(format!("source-{i}"),"Preview source version",chrome::HISTORY,false,move|s,_|{
                    if let Err(err)=project::preview(s,path.clone()){s.status=err;s.tone=Tone::Bad;}
                }));
            }
            line=line.child(chrome::icon(format!("show-file-{i}"),"Show file",chrome::FOLDER,false,move|s,_|{
                if let Err(err)=crate::headless::reveal_path(&file){s.status=err.to_string();s.tone=Tone::Bad;}
            }));
        }else{line=line.child(chrome::glyph(if history{chrome::HISTORY}else{chrome::MORE},DIM));}
        rows=rows.child(line);
    }
    if history {
        let w = (width * 0.42).min(620.);
        let mut panel = col()
            .w(w + 40.)
            .px(20.)
            .pt(26.)
            .pb(24.)
            .gap(12.)
            .h_full()
            .scroll(ScrollSpec::default())
            .child(heading("Current artwork"))
            .child(artwork(
                &s.editor.scene,
                s.pack(),
                w,
                if s.editor.preview.is_some() || s.editor.branch_preview.is_some() {
                    175.
                } else {
                    300.
                },
            ))
            .child(label(
                format!("{} layers · {}", s.editor.scene.order.len(), s.pack().name),
                14.,
                500.,
                INK,
            ));
        if let Some(bf) = &s.editor.branch_preview {
            let conflicts = &s.editor.branch_conflicts;
            panel = panel
                .child(heading(&format!("Branch · {}", bf.id)))
                .child(artwork(&bf.scene, &bf.style, w, 175.))
                .child(label(
                    format!(
                        "{} layers · {} human-pin conflict{}",
                        bf.scene.order.len(),
                        conflicts.len(),
                        plural(conflicts.len())
                    ),
                    13.,
                    500.,
                    if conflicts.is_empty() { INK } else { 0xf5b942 },
                ));
            if bf.status == crate::branches::BranchStatus::Pending {
                let bid_keep = bf.id.clone();
                let bid_all = bf.id.clone();
                let bid_dis = bf.id.clone();
                let mut actions = row().gap(8.).child(button(
                    "branch-accept-keep",
                    "Accept (keep pins)",
                    Kind::Primary,
                    true,
                    move |s| accept_branch_in_ui(s, &bid_keep, false),
                ));
                if !conflicts.is_empty() {
                    actions = actions.child(button(
                        "branch-accept-all",
                        "Accept all",
                        Kind::Plain,
                        true,
                        move |s| accept_branch_in_ui(s, &bid_all, true),
                    ));
                }
                actions = actions.child(button(
                    "branch-dismiss",
                    "Dismiss",
                    Kind::Plain,
                    true,
                    move |s| dismiss_branch_in_ui(s, &bid_dis),
                ));
                actions = actions.child(button(
                    "branch-compare-canvas",
                    "Compare on canvas",
                    Kind::Plain,
                    true,
                    |s| switch(s, Tab::Design),
                ));
                panel = panel.child(actions);
            } else {
                let resolved_txt = match bf.status {
                    crate::branches::BranchStatus::Accepted => "Already accepted into main",
                    _ => "Dismissed (read-only preview)",
                };
                panel = panel.child(mono(resolved_txt, 12., DIM));
            }
        } else if let Some((path, revision)) = &s.editor.preview {
            let scene = &revision.scene;
            let pack = &revision.style;
            let scope_path = path.clone();
            let path = path.clone();
            let version = items
                .iter()
                .position(|v| *v == path)
                .map(|i| items.len() - i)
                .unwrap_or_default();
            panel = panel
                .child(heading(&format!("Version {version}")))
                .child(artwork(scene, pack, w, 175.))
                .child(label(
                    format!("{} layers · {}", scene.order.len(), pack.name),
                    14.,
                    500.,
                    INK,
                ))
                .children((!revision.applied.is_empty()).then(|| {
                    button(
                        "undo-targeted",
                        "Revert only this edit",
                        Kind::Primary,
                        true,
                        move |s| {
                            if let Err(err) = project::restore(s, &scope_path, true) {
                                s.tone = Tone::Bad;
                                s.status = err
                            }
                        },
                    )
                }))
                .child(button(
                    "restore",
                    "Restore entire project",
                    if revision.applied.is_empty() {
                        Kind::Primary
                    } else {
                        Kind::Plain
                    },
                    true,
                    move |s| {
                        if let Err(e) = restore(s, &path) {
                            s.tone = Tone::Bad;
                            s.status = e
                        }
                    },
                ))
                .child(label(
                    "Atomic saves your current work before restoring.",
                    13.,
                    450.,
                    DIM,
                ));
        }
        return row().w_full().h_full().child(rows).child(panel);
    }
    rows
}
pub(super) fn view(s: &State, cx: &mut Cx<State>) -> El {
    s.shell.os_reduce_motion.set(cx.system_reduced_motion());
    cx.help_look(chrome::tip_look(s.shell.prefs.hide_hints));
    let (w,h)=cx.window_size();
    let insets = cx.chrome_insets();
    let leading = cx.titlebar_inset().max(insets.leading);
    let mut shell=col().key("workspace").w_full().h_full().fill(c(BG));
    if insets.top > 0. && s.shell.settings {
        shell = shell.pt(insets.top);
    }
    let root=if s.shell.settings {
        shell.child(chrome::arrive(s,navigation::settings(s,w,leading,insets.trailing),4.))
    }else if s.shell.home.open {
        shell.child(chrome::arrive(s,home::view(s,w,h,leading,insets.trailing,insets.top),4.))
    }else{
        let content=match s.editor.tab {
            Tab::Design=>editor::view(s,w),
            Tab::System=>systems(s,w),
            Tab::Flows=>{
                let e=&s.editor;
                let flows_ver = hash_with(|h| {
                    s.tab_id.hash(h);
                    w.to_bits().hash(h);
                    e.flow_rev.hash(h);
                    e.flow_selected.hash(h);
                    e.flow_dark.hash(h);
                    e.job.is_some().hash(h);
                    hash_scene(&e.scene, h);
                    hash_pack(s.pack(), h);
                });
                rune::memo(format!("flows-page-{}", s.tab_id), flows_ver, || {
                    flows::view(s, w)
                })
            }
            Tab::Mood=>{
                let e=&s.editor;
                let typing_curate = e.curate_open;
                let typing_board = e.board.editing.is_some();
                if !typing_curate && !typing_board {
                    let mood_ver = hash_with(|h| {
                        s.tab_id.hash(h);
                        w.to_bits().hash(h);
                        e.specimens.hash(h);
                        e.undo.is_empty().hash(h);
                        e.curate_open.hash(h);
                        e.curate_customize.hash(h);
                        e.curate_source.hash(h);
                        e.sourcing_prefs.enabled_adapters.hash(h);
                        e.curate_results.len().hash(h);
                        for cand in &e.curate_results {
                            cand.id.hash(h);
                        }
                        e.curate_tag_filter.hash(h);
                        e.curate_job.is_some().hash(h);
                        e.curate_search_job.is_some().hash(h);
                        e.page.previews.rev().hash(h);
                        e.flow_rev.hash(h);
                        e.flow_cache.is_some().hash(h);
                        e.board.rev.hash(h);
                        e.board.doc.is_some().hash(h);
                        s.role.hash(h);
                        if e.specimens {
                            s.flip.hash(h);
                            s.snappy.hash(h);
                        } else {
                            e.sel.hash(h);
                            hash_scene(&e.scene, h);
                        }
                        hash_pack(s.pack(), h);
                    });
                    rune::memo(format!("mood-page-{}", s.tab_id), mood_ver, || {
                        col().grow(1.).min_h(0.).w_full().child(board::view(s, w))
                    })
                } else {
                    board::view(s, w)
                }
            }
            Tab::Versions=>{
                let e=&s.editor;
                let now_secs = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs();
                let versions_ver = hash_with(|h| {
                    s.tab_id.hash(h);
                    w.to_bits().hash(h);
                    e.versions.len().hash(h);
                    for p in &e.versions {
                        p.hash(h);
                        let ts = p
                            .file_name()
                            .and_then(|v| v.to_str())
                            .and_then(|v| v.split('-').next())
                            .and_then(|n| n.parse::<u64>().ok())
                            .unwrap_or_default();
                        let elapsed = now_secs.saturating_sub(ts / 1_000_000);
                        let bucket = if elapsed < 60 {
                            (0u8, 0u64)
                        } else if elapsed < 3600 {
                            (1u8, elapsed / 60)
                        } else {
                            (2u8, elapsed / 3600)
                        };
                        bucket.hash(h);
                    }
                    e.previous_copy.hash(h);
                    e.show_resolved_branches.hash(h);
                    e.branch_menu.hash(h);
                    e.branch_query.text.hash(h);
                    e.branch_compare_mode.hash(h);
                    e.branches.len().hash(h);
                    for br in &e.branches {
                        br.id.hash(h);
                        (br.status as u8).hash(h);
                        br.provenance.as_ref().map(|p| p.actor.as_str()).hash(h);
                        br.node_count.hash(h);
                        br.conflict_count.hash(h);
                        br.updated_at_ms.hash(h);
                    }
                    e.branch_conflicts.len().hash(h);
                    e.branch_preview.is_some().hash(h);
                    if let Some(bf) = &e.branch_preview {
                        bf.id.hash(h);
                        (bf.status as u8).hash(h);
                        hash_scene(&bf.scene, h);
                        hash_pack(&bf.style, h);
                    }
                    e.preview.is_some().hash(h);
                    if let Some((path, rev)) = &e.preview {
                        path.hash(h);
                        hash_scene(&rev.scene, h);
                        hash_pack(&rev.style, h);
                        rev.applied.is_empty().hash(h);
                    }
                    hash_scene(&e.scene, h);
                    hash_pack(s.pack(), h);
                });
                rune::memo(format!("versions-page-{}", s.tab_id), versions_ver, || {
                    list(s, true, w)
                })
            }
            Tab::Exports=>{
                let e=&s.editor;
                if e.sequence.is_none() {
                    let exports_ver = hash_with(|h| {
                        s.tab_id.hash(h);
                        w.to_bits().hash(h);
                        e.page.format.hash(h);
                        e.slate_driver.hash(h);
                        navigation::has_slate(s).hash(h);
                        e.page.delivery_options.hash(h);
                        e.page.ffmpeg.missing.hash(h);
                        e.page.receipt.hash(h);
                        e.selected_only.hash(h);
                        e.mono.hash(h);
                        e.clear.hash(h);
                        e.double.hash(h);
                        e.sel.hash(h);
                        e.extra.hash(h);
                        e.job.is_some().hash(h);
                        e.peer.as_ref().map(|p| p.is_client()).hash(h);
                        e.file.hash(h);
                        e.export_warning.hash(h);
                        e.export_gate.hash(h);
                        e.slate_context
                            .as_ref()
                            .map(|c| c.safe_margin_px.to_bits())
                            .hash(h);
                        e.versions.hash(h);
                        e.outputs.len().hash(h);
                        for r in &e.outputs {
                            r.path.hash(h);
                            r.revision.hash(h);
                            r.label.hash(h);
                            r.scale.to_bits().hash(h);
                            r.clear.hash(h);
                            r.mono.hash(h);
                        }
                        hash_scene(&e.scene, h);
                        hash_pack(s.pack(), h);
                    });
                    rune::memo(format!("exports-page-{}", s.tab_id), exports_ver, || {
                        delivery(s, w)
                    })
                } else {
                    delivery(s, w)
                }
            }
        };
        let page=col().key(format!("project-{}-{:?}",s.tab_id,s.editor.tab)).grow(1.).min_h(0.).w_full().child(content);
        let mut root=shell.child(navigation::header(s,w,leading,insets.trailing,insets.top)).child(chrome::arrive(s,page,4.));
        if s.editor.tab!=Tab::Design && (matches!(s.tone,Tone::Bad|Tone::Good)||s.editor.job.is_some()||s.editor.peer.is_some()){
            root=root.child(label(&s.status,12.,480.,if matches!(s.tone,Tone::Bad){FAIL}else{DIM}).px(16.).h(28.).truncate());
        }
        root
    };
    navigation::overlay(s,bank::drop_target(s,root),w,h)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Id;
    use std::fs;
    #[test]
    fn submitted_source_survives_intervening_edits() {
        let dir = std::env::temp_dir().join(format!("atomic-source-{}", key()));
        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        s.editor.selected_only = true;
        s.editor.double = true;
        s.editor.clear = true;
        let id = s.editor.sel.unwrap();
        let x = s.editor.scene.nodes[id].x;
        let path = dir.join("plate.png");
        start_export(&mut s, "png", move || Ok((path, "Done".into())));
        s.editor.scene.nodes[id].x += 20.;
        s.editor.sel = None;
        let result = s.editor.job.take().unwrap().recv().unwrap();
        finish_export(&mut s, result).unwrap();
        load(&mut s.editor);
        let receipt = &s.editor.outputs[0];
        assert_eq!(receipt.selected, vec![id]);
        assert!(receipt.clear && receipt.scale == 2.);
        let path = dir
            .join(".atomic-history")
            .join(receipt.revision.as_deref().unwrap());
        project::preview(&mut s, path.clone()).unwrap();
        assert_eq!(s.editor.tab, Tab::Versions);
        assert_eq!(s.editor.preview.as_ref().unwrap().1.scene.nodes[id].x, x);
        assert_eq!(s.editor.scene.nodes[id].x, x + 20.);
        restore(&mut s, &path).unwrap();
        assert_eq!(s.editor.scene.nodes[id].x, x);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn references_track_saved_versions() {
        let dir = std::env::temp_dir().join(format!("atomic-references-{}", key()));
        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        editor::save(&mut s);
        let page = dir.join(".atomic-generated/design-system.html");
        let first = fs::read(&page).unwrap();
        s.preset(1);
        editor::save(&mut s);
        assert_ne!(first, fs::read(&page).unwrap());
        let path = s.editor.versions[1].clone();
        restore(&mut s, &path).unwrap();
        editor::save(&mut s);
        assert_eq!(first, fs::read(&page).unwrap());
        if let Ok(out) = std::env::var("ATOMIC_REFERENCE_PROOF") {
            fs::create_dir_all(&out).unwrap();
            for name in ["design-system.html", "stylescape.svg"] {
                fs::copy(page.with_file_name(name), PathBuf::from(&out).join(name)).unwrap();
            }
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn projects_from_0_1_1_with_tabor_fields_open_and_save_without_losing_data() {
        let dir = std::env::temp_dir().join(format!("atomic-legacy-{}", key()));
        let file = dir.join("atomic.json");
        let fresh = || State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        let mut s = fresh();
        editor::open(&mut s, file.clone()).unwrap();
        editor::save(&mut s);
        let image = dir.join("capture.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([240, 120, 40, 255])).save(&image).unwrap();
        let mut photo = crate::references::pin(&dir, &image).unwrap();
        photo.title = "Phone capture".into();
        photo.note = "Keep me".into();
        photo.adapter = "tabor-feeder".into();
        let bytes = fs::read(&image).unwrap();
        crate::inspiration::save_to_taste_bank(&dir, &photo, &bytes).unwrap();

        // Put the fields and files 0.1.1 wrote back in place.
        let mut old: serde_json::Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        let mut entry = serde_json::to_value(&photo).unwrap();
        entry["taborInboxId"] = "cap-123".into();
        old["media_refs"] = serde_json::json!([entry]);
        fs::write(&file, serde_json::to_vec_pretty(&old).unwrap()).unwrap();
        let bank = dir.join(".atomic-taste-bank");
        let sidecar = bank.join("references").join(format!("{}.source-map.json", photo.file.split('.').next().unwrap()));
        let mut map: serde_json::Value = serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
        map["taborInboxId"] = "cap-123".into();
        fs::write(&sidecar, map.to_string()).unwrap();
        fs::write(
            bank.join("sourcing-prefs.json"),
            r#"{"schemaVersion":1,"enabledAdapters":["tabor-feeder","wikimedia"],"boardPresets":["Mine"],"defaultUseBasis":"own-footage"}"#,
        )
        .unwrap();
        let leftovers = ["tabor-study.json", "tabor-design-system.json", "tabor-design-system.receipt.json"]
            .map(|name| dir.join(".atomic-generated").join(name));
        for f in &leftovers {
            fs::write(f, "old").unwrap();
        }

        let mut s = fresh();
        editor::open(&mut s, file.clone()).unwrap();
        assert_eq!(s.editor.scene.media_refs, vec![photo.clone()]);
        assert!(!s.editor.changed, "an old field alone is not an edit");
        assert_eq!(s.editor.sourcing_prefs.enabled_adapters, vec!["wikimedia"]);
        assert_eq!(s.editor.sourcing_prefs.board_presets, vec!["Mine"]);
        assert_eq!(s.editor.sourcing_prefs.default_use_basis, "own-footage");
        assert_eq!(crate::inspiration::ALL_ADAPTERS[s.editor.curate_source as usize].0, "wikimedia");
        let hits = crate::inspiration::search_taste_bank(&dir, "phone capture", 8);
        assert_eq!(hits.len(), 1);

        s.preset(1);
        editor::save(&mut s);
        let saved = fs::read_to_string(&file).unwrap();
        assert!(!saved.contains("taborInboxId"));
        let again: Scene = serde_json::from_str(&saved).unwrap();
        assert_eq!(again.media_refs, vec![photo]);
        for f in &leftovers {
            assert_eq!(fs::read_to_string(f).unwrap(), "old", "Atomic must leave {} alone", f.display());
        }
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn durable_rollback() {
        let dir = std::env::temp_dir().join(format!("atomic-version-{}", key()));
        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        checkpoint(&mut s, "before-agent").unwrap();
        let before = s.editor.versions[0].clone();
        s.editor.scene = Scene::default();
        s.doc.pack = studio_slate();
        restore(&mut s, &before).unwrap();
        assert_eq!(s.editor.scene.order.len(), 3);
        assert_eq!(s.doc.pack, editorial_warm());
        load(&mut s.editor);
        assert_eq!(s.editor.versions.len(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn scene_and_pack_hashes_invalidate_on_edits() {
        let mut scene = Scene::default();
        let id = scene.add(Node::new("Circle", 10., 20.));
        let base_scene = hash_with(|h| hash_scene(&scene, h));

        scene.nodes[id].x = 11.;
        let moved = hash_with(|h| hash_scene(&scene, h));
        assert_ne!(base_scene, moved);

        scene.nodes[id].fill = "danger".into();
        let recolored = hash_with(|h| hash_scene(&scene, h));
        assert_ne!(moved, recolored);

        scene.nodes[id].set_finish(crate::finish::Finish::Prism);
        let finished = hash_with(|h| hash_scene(&scene, h));
        assert_ne!(recolored, finished);

        let mut pack = editorial_warm();
        let base_pack = hash_with(|h| hash_pack(&pack, h));
        pack.palette.accent = "#123456".into();
        let recolored_pack = hash_with(|h| hash_pack(&pack, h));
        assert_ne!(base_pack, recolored_pack);

        pack.layout.radius_px = float(12.0);
        let radius_pack = hash_with(|h| hash_pack(&pack, h));
        assert_ne!(recolored_pack, radius_pack);
    }

    #[test]
    fn slate_export_gate_blocks_until_fixed_and_strict_memos_pass() {
        let dir = std::env::temp_dir().join(format!("atomic-gate-{}", key()));
        fs::create_dir_all(&dir).unwrap();
        let pack = editorial_warm();
        let mut s = State::new(Document::new(&dir.join("style.json"), pack.clone()), false);
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        s.editor.scene = Scene::default();
        s.editor.sel = None;
        s.editor.extra.clear();
        let mut frame = Node::new("Frame", 0., 0.);
        frame.frame_title = Some("Lower Third".into());
        frame.fill = "bg".into();
        let fid = s.editor.scene.add(frame);
        let t = crate::lettering::Text {
            content: "Broken Contrast".into(),
            role: "headline".into(),
            family: None,
                overrides: None,
        };
        let mut txt = Node::new("Title", 24., 24.);
        txt.parent = Some(fid);
        txt.fill = "bg".into();
        txt.d = t.outline(&pack).unwrap();
        txt.text = Some(t);
        s.editor.scene.add(txt);

        // Direct Slate export blocks when preflight finds a contrast error.
        request_slate_guarded(&mut s, false, false);
        assert!(s.editor.export_gate.is_some());
        assert!(s.editor.job.is_none());

        // Exercise STRICT memo verification across Exports gate and Design X-Ray mode.
        let mut rt = rune::Runtime::new(
            s,
            super::view,
            (1280., 760.),
            rune::Env {
                system_dark: true,
                scale: 1.,
            },
        );
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.update(|s, _| s.editor.tab = Tab::Exports);
        rt.frame(0.);
        assert!(rt.find("preflight-gate-card").is_some());
        assert!(rt.find("preflight-ship-anyway").is_some());

        // Slate buttons need Slate on this computer. Normal exports are always there.
        assert!(rt.find("slate-png").is_none() && rt.find("slate-mov").is_none());
        rt.update(|s, _| s.shell.setup.slate = true);
        rt.frame(0.);
        assert!(rt.find("slate-png").is_some() && rt.find("slate-mov").is_some());

        rt.update(|s, _| {
            s.editor.tab = Tab::Design;
            s.editor.xray_lint = true;
            let p = s.pack().clone();
            s.editor.refresh_audit_now(&p);
        });
        rt.frame(1. / 60.);
        assert!(rt.find("xray-lint-pill").is_some());
        assert!(rt.find("audit-foot-pill").is_some());

        // Apply 1-click fixes until clean -> preflight becomes clean and memo stays strictly valid.
        for _ in 0..4 {
            let Some(finding) = export_preflight_report(&rt.state)
                .findings
                .into_iter()
                .find(|f| f.fixable)
            else {
                break;
            };
            rt.update(|s, _| {
                editor::controls::fix_finding_action(s, finding.clone());
            });
        }
        rt.update(|s, _| s.editor.tab = Tab::Exports);
        rt.frame(2. / 60.);
        assert_eq!(export_preflight_report(&rt.state).error_count, 0);
        assert!(rt.find("preflight-clean").is_some());

        let _ = fs::remove_dir_all(dir);
    }
    fn poll_branches(s: &mut State) -> bool {
        project::refresh::request(s);
        if !s.refresh.in_flight() { return false; }
        s.refresh.take_ready()(s)
    }

    fn branch_fixture(tag: &str) -> (State, PathBuf, Id, Id) {
        let dir = std::env::temp_dir().join(format!("atomic-branch-{tag}-{}", key()));
        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        let pinned = s.editor.scene.order[1];
        let other = s.editor.scene.order[2];
        let mark = &mut s.editor.scene.nodes[pinned];
        mark.uid = Some("brand-mark".into());
        mark.name = "Brand Mark".into();
        mark.frame_title = None;
        mark.fill = "accent".into();
        mark.taste_pins.pin_prop("fill");
        s.editor.scene.nodes[other].uid = Some("body-copy".into());
        (s, dir, pinned, other)
    }

    fn propose_branch(s: &State, dir: &std::path::Path, pinned: Id, other: Id) -> f64 {
        let mut scene = s.editor.scene.clone();
        scene.nodes[pinned].fill = "#ff00ff".into();
        let moved = scene.nodes[other].x + 64.;
        scene.nodes[other].x = moved;
        let mut style = s.pack().clone();
        style.palette.accent = "#2a6fdb".into();
        let bf = crate::branches::BranchFile {
            schema_version: 1,
            id: "agent-pass".into(),
            status: crate::branches::BranchStatus::Pending,
            base_project_id: String::new(),
            provenance: None,
            scene,
            style,
            taste_conflicts: Vec::new(),
            updated_at_ms: crate::branches::now_ms(),
        };
        crate::branches::save_branch(dir, &bf).unwrap();
        moved
    }

    #[test]
    fn settings_thumb_moves_then_settles_and_respects_reduced_motion() {
        let (mut s, dir, _, _) = branch_fixture("toggle-motion");
        s.shell.persist = false;
        s.shell.settings = true;
        s.shell.prefs.reduce_motion = false;
        s.shell.prefs.hide_grid = true;
        let mut rt = rune::Runtime::new(s, super::view, (1100., 720.), rune::Env {system_dark:true,scale:1.});
        rt.frame(0.);
        for _ in 0..30 { rt.frame(1./60.); }
        let x = |rt: &rune::Runtime<State>| rt.find("grid-thumb").unwrap().0;
        let start = x(&rt);
        let (cx,cy) = rt.find("grid").unwrap();
        rt.pointer_down(cx,cy); rt.pointer_up(cx,cy);
        for _ in 0..3 { rt.frame(1./60.); }
        let middle = x(&rt);
        for _ in 0..18 { rt.frame(1./60.); }
        let end = x(&rt);
        assert!(start < middle && middle < end, "{start}, {middle}, {end}");
        rt.set_system_reduced_motion(true);
        rt.invalidate(); rt.frame(1./60.);
        rt.pointer_down(cx,cy); rt.pointer_up(cx,cy);
        rt.frame(1./60.);
        assert!((x(&rt)-start).abs()<0.6);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn branch_picker_and_review_replace_edit_tools_at_minimum_width() {
        let (mut s,dir,pinned,other)=branch_fixture("picker");
        propose_branch(&s,&dir,pinned,other);
        reload_branches(&mut s.editor);
        let mut rt=rune::Runtime::new(s,super::view,(1100.,720.),rune::Env{system_dark:true,scale:1.});
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        let press = |rt: &mut rune::Runtime<State>, key:&str| {
            let (x,y)=rt.find(key).unwrap_or_else(||panic!("missing {key}"));
            rt.pointer_down(x,y);rt.pointer_up(x,y);
            for _ in 0..3 {rt.frame(1./60.);}
        };
        assert!(rt.find("tool-rail").is_some());
        press(&mut rt,"branch-pending-pill");
        assert!(rt.find("branch-search").is_some());
        press(&mut rt,"pick-agent-pass");
        assert!(rt.find("branch-review-bar").is_some());
        assert!(rt.find("review-summary").is_some());
        assert!(rt.find("review-layers").is_some());
        assert!(rt.find("layers").is_none());
        assert!(rt.find("tool-rail").is_none());
        press(&mut rt,"branch-mode-split");
        assert_eq!(rt.state.editor.branch_compare_mode,SPLIT_VIEW);
        press(&mut rt,"branch-review-close");
        assert!(rt.find("tool-rail").is_some());
        assert!(rt.state.editor.branch_preview.is_none());
        let _=fs::remove_dir_all(dir);
    }

    #[test]
    fn branch_compare_opens_toggles_and_splits() {
        let (mut s, dir, pinned, other) = branch_fixture("compare");
        assert!(pending_branches(&s.editor).is_empty());
        propose_branch(&s, &dir, pinned, other);
        assert!(poll_branches(&mut s), "new branch folder is picked up by the live poll");
        assert!(!poll_branches(&mut s), "unchanged folder is not re-read");
        assert_eq!(pending_branches(&s.editor).len(), 1);

        open_next_pending_branch(&mut s);
        let bf = s.editor.branch_preview.as_ref().expect("branch in compare");
        assert_eq!(bf.id, "agent-pass");
        assert_eq!(s.editor.tab, Tab::Design);
        assert_eq!(s.editor.branch_compare_mode, BRANCH_VIEW);
        assert_eq!(s.editor.branch_split_ratio, 0.5);
        assert_eq!(
            s.editor.branch_style.as_ref().map(|p| p.palette.accent.as_str()),
            Some("#2a6fdb"),
            "branch view renders with the branch's token changes"
        );
        assert_eq!(s.editor.branch_conflicts.len(), 1);
        let warn = conflict_summary(&s.editor.branch_conflicts).unwrap();
        assert_eq!(warn, "1 pinned conflict: Brand Mark (fill)");

        toggle_branch_blink(&mut s.editor);
        assert_eq!(s.editor.branch_compare_mode, MAIN_VIEW);
        toggle_branch_blink(&mut s.editor);
        assert_eq!(s.editor.branch_compare_mode, BRANCH_VIEW);
        set_branch_compare_mode(&mut s.editor, SPLIT_VIEW);
        assert_eq!(s.editor.branch_compare_mode, SPLIT_VIEW);
        set_branch_split_ratio(&mut s.editor, 0.72);
        assert_eq!(s.editor.branch_split_ratio, 0.72);
        set_branch_split_ratio(&mut s.editor, 3.);
        assert_eq!(s.editor.branch_split_ratio, 0.95);
        set_branch_split_ratio(&mut s.editor, f32::NAN);
        assert_eq!(s.editor.branch_split_ratio, 0.5);
        toggle_branch_blink(&mut s.editor);
        assert_eq!(s.editor.branch_compare_mode, MAIN_VIEW, "blink from split shows main");

        close_branch_compare(&mut s.editor);
        assert!(s.editor.branch_preview.is_none() && s.editor.branch_style.is_none());
        assert!(s.editor.branch_conflicts.is_empty());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn branch_accept_merges_tokens_in_one_undo_step_keeping_pins() {
        let (mut s, dir, pinned, other) = branch_fixture("accept");
        let moved = propose_branch(&s, &dir, pinned, other);
        poll_branches(&mut s);
        open_next_pending_branch(&mut s);
        let before_scene = s.editor.scene.clone();
        let before_accent = s.pack().palette.accent.clone();
        let undo_depth = s.editor.undo.len();

        accept_branch_in_ui(&mut s, "agent-pass", false);
        assert_eq!(s.editor.undo.len(), undo_depth + 1, "one undo step");
        assert_eq!(s.editor.scene.nodes[pinned].fill, "accent", "taste pin kept");
        assert_eq!(s.editor.scene.nodes[other].x, moved);
        assert_eq!(s.pack().palette.accent, "#2a6fdb", "branch tokens applied");
        assert!(s.editor.branch_preview.is_none());
        assert!(pending_branches(&s.editor).is_empty());
        assert_eq!(
            crate::branches::load_branch(&dir, "agent-pass").unwrap().status,
            crate::branches::BranchStatus::Accepted
        );

        let mut local = crate::session::Session::new(&dir);
        local.enable().unwrap();
        let mut peer = crate::session::Session::with_client_id(&dir, "peer-history");
        peer.enable().unwrap();
        assert!(peer.acquire(other));
        s.editor.session = Some(local);
        s.history(false);
        assert_eq!(s.editor.undo.len(), undo_depth + 1);
        assert_eq!(s.editor.scene.nodes[other].x, moved);
        assert_eq!(s.pack().palette.accent, "#2a6fdb");
        peer.release(other);
        s.editor.session = None;
        drop(peer);
        s.history(false);
        assert_eq!(s.editor.scene.nodes[other].x, before_scene.nodes[other].x);
        assert_eq!(s.pack().palette.accent, before_accent, "undo restores tokens too");
        s.history(true);
        assert_eq!(s.pack().palette.accent, "#2a6fdb");
        assert_eq!(s.editor.scene.nodes[other].x, moved);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn branch_actions_cannot_resolve_unseen_edits_even_with_same_timestamp() {
        let (mut s, dir, pinned, other) = branch_fixture("stale");
        propose_branch(&s, &dir, pinned, other);
        reload_branches(&mut s.editor);
        open_next_pending_branch(&mut s);
        let mut newer = crate::branches::load_branch(&dir, "agent-pass").unwrap();
        newer.scene.nodes[other].x += 17.;
        crate::branches::save_branch(&dir, &newer).unwrap();
        let original = s.editor.scene.nodes[other].x;
        let depth = s.editor.undo.len();
        accept_branch_in_ui(&mut s, "agent-pass", true);
        assert_eq!(s.editor.scene.nodes[other].x, original);
        assert_eq!(s.editor.undo.len(), depth);
        assert!(s.status.contains("Proposal changed"), "{}", s.status);
        dismiss_branch_in_ui(&mut s, "agent-pass");
        assert_eq!(crate::branches::load_branch(&dir, "agent-pass").unwrap().status,
                   crate::branches::BranchStatus::Pending);
        open_branch_compare(&mut s, "agent-pass").unwrap();
        dismiss_branch_in_ui(&mut s, "agent-pass");
        assert!(s.editor.branch_preview.is_none());
        assert_eq!(crate::branches::load_branch(&dir, "agent-pass").unwrap().status,
                   crate::branches::BranchStatus::Dismissed);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn branch_accept_all_overrides_pins() {
        let (mut s, dir, pinned, other) = branch_fixture("accept-all");
        propose_branch(&s, &dir, pinned, other);
        poll_branches(&mut s);
        open_next_pending_branch(&mut s);
        accept_branch_in_ui(&mut s, "agent-pass", true);
        assert_eq!(s.editor.scene.nodes[pinned].fill, "#ff00ff");
        let _ = fs::remove_dir_all(dir);
    }
}

fn hash_mesh<H: std::hash::Hasher>(mesh: Option<&crate::mesh::MeshGradient>, h: &mut H) {
    use std::hash::Hash;
    let Some(m) = mesh else {
        0u8.hash(h);
        return;
    };
    (1u8, m.rows, m.cols).hash(h);
    for pt in &m.points {
        pt.x.to_bits().hash(h);
        pt.y.to_bits().hash(h);
        pt.color.hash(h);
    }
}
