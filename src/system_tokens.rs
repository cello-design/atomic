//! Bounded DTCG token interchange and editable design modes for `StylePack`.
//!
//! Active mode fields stay resolved at the top level of `StylePack` so existing consumers
//! (`output`, `view`, RAEA/Baku exports) keep working unchanged. Inactive mode snapshots live
//! under `StylePack.extra["atomicModes"]` without ever nesting `extra` or `atomicModes`.

use crate::pack::{
    Curve, Layout, Look, Motion, Palette, Scene3d, ShaderConfig, ShaderPreset, StylePack, TypeRole,
    Typography, float, int, parse_hex, to_hex,
};
use serde_json::{Map, Number, Value, json};
use std::collections::HashSet;

pub const BASE_MODE: &str = "Base";
const MODES_EXTRA_KEY: &str = "atomicModes";
const EXT_NAMESPACE: &str = "design.cello.atomic";
const MAX_MODES: usize = 32;
const MAX_MODE_NAME_LEN: usize = 64;
const MAX_ALIAS_DEPTH: usize = 64;
const MAX_IMPORT_BYTES: usize = 2 * 1024 * 1024;

const PALETTE_ROLES: [(&str, &str); 8] = [
    ("bg", "surface-canvas"),
    ("surface", "surface-raised"),
    ("ink", "text-primary"),
    ("muted", "text-muted"),
    ("accent", "action-primary"),
    ("on_accent", "text-on-action"),
    ("danger", "status-danger"),
    ("border", "border-default"),
];

const TYPE_ROLES: [&str; 6] = [
    "display",
    "headline",
    "lower_third",
    "body",
    "caption",
    "mono",
];

// ---------------------------------------------------------------------------------------------
// Mode snapshots and storage in `StylePack.extra["atomicModes"]`
// ---------------------------------------------------------------------------------------------

struct ModeSnapshot {
    palette: Palette,
    typography: Typography,
    layout: Layout,
    motion: Motion,
    scene3d: Scene3d,
    shader: Option<ShaderConfig>,
}

impl ModeSnapshot {
    fn from_pack(p: &StylePack) -> Self {
        Self {
            palette: p.palette.clone(),
            typography: p.typography.clone(),
            layout: p.layout.clone(),
            motion: p.motion.clone(),
            scene3d: p.scene3d.clone(),
            shader: p.shader.clone(),
        }
    }

    fn apply_to(&self, p: &mut StylePack) {
        p.palette = self.palette.clone();
        p.typography = self.typography.clone();
        p.layout = self.layout.clone();
        p.motion = self.motion.clone();
        p.scene3d = self.scene3d.clone();
        p.shader = self.shader.clone();
    }

    fn to_value(&self) -> Result<Value, String> {
        let mut map = Map::new();
        map.insert(
            "palette".into(),
            serde_json::to_value(&self.palette).map_err(|e| e.to_string())?,
        );
        map.insert(
            "typography".into(),
            serde_json::to_value(&self.typography).map_err(|e| e.to_string())?,
        );
        map.insert(
            "layout".into(),
            serde_json::to_value(&self.layout).map_err(|e| e.to_string())?,
        );
        map.insert(
            "motion".into(),
            serde_json::to_value(&self.motion).map_err(|e| e.to_string())?,
        );
        map.insert(
            "scene3d".into(),
            serde_json::to_value(&self.scene3d).map_err(|e| e.to_string())?,
        );
        match &self.shader {
            Some(sh) => {
                map.insert(
                    "shader".into(),
                    serde_json::to_value(sh).map_err(|e| e.to_string())?,
                );
            }
            None => {
                map.insert("shader".into(), Value::Null);
            }
        }
        Ok(Value::Object(map))
    }

    fn from_value(v: &Value) -> Result<Self, String> {
        let obj = v
            .as_object()
            .ok_or_else(|| "Mode snapshot must be an object".to_owned())?;
        let palette: Palette = serde_json::from_value(
            obj.get("palette")
                .cloned()
                .ok_or_else(|| "Mode snapshot missing palette".to_owned())?,
        )
        .map_err(|e| format!("Invalid mode palette: {e}"))?;
        let typography: Typography = serde_json::from_value(
            obj.get("typography")
                .cloned()
                .ok_or_else(|| "Mode snapshot missing typography".to_owned())?,
        )
        .map_err(|e| format!("Invalid mode typography: {e}"))?;
        let layout: Layout = serde_json::from_value(
            obj.get("layout")
                .cloned()
                .ok_or_else(|| "Mode snapshot missing layout".to_owned())?,
        )
        .map_err(|e| format!("Invalid mode layout: {e}"))?;
        let motion: Motion = serde_json::from_value(
            obj.get("motion")
                .cloned()
                .ok_or_else(|| "Mode snapshot missing motion".to_owned())?,
        )
        .map_err(|e| format!("Invalid mode motion: {e}"))?;
        let scene3d: Scene3d = serde_json::from_value(
            obj.get("scene3d")
                .cloned()
                .ok_or_else(|| "Mode snapshot missing scene3d".to_owned())?,
        )
        .map_err(|e| format!("Invalid mode scene3d: {e}"))?;
        let shader = match obj.get("shader") {
            None | Some(Value::Null) => None,
            Some(sh) => Some(
                serde_json::from_value(sh.clone())
                    .map_err(|e| format!("Invalid mode shader: {e}"))?,
            ),
        };
        Ok(Self {
            palette,
            typography,
            layout,
            motion,
            scene3d,
            shader,
        })
    }
}

struct ModeStore {
    active: String,
    order: Vec<String>,
    inactive: Map<String, Value>,
    extra: Map<String, Value>,
}

impl ModeStore {
    fn read(p: &StylePack) -> Self {
        let Some(obj) = p.extra.get(MODES_EXTRA_KEY).and_then(Value::as_object) else {
            return Self {
                active: BASE_MODE.to_owned(),
                order: vec![BASE_MODE.to_owned()],
                inactive: Map::new(),
                extra: Map::new(),
            };
        };

        let active = obj
            .get("active")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(BASE_MODE)
            .to_owned();

        let mut inactive = obj
            .get("modes")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        // Active mode data lives on StylePack itself, never duplicated in inactive modes.
        inactive.remove(&active);

        let mut order = Vec::new();
        let mut seen = HashSet::new();

        if let Some(arr) = obj.get("order").and_then(Value::as_array) {
            for item in arr {
                if let Some(name) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) {
                    if name == BASE_MODE || name == active || inactive.contains_key(name) {
                        push_unique(&mut order, &mut seen, name.to_owned());
                    }
                }
            }
        }
        if !seen.contains(BASE_MODE) {
            order.insert(0, BASE_MODE.to_owned());
            seen.insert(BASE_MODE.to_owned());
        }
        for key in inactive.keys() {
            push_unique(&mut order, &mut seen, key.clone());
        }
        push_unique(&mut order, &mut seen, active.clone());

        let mut extra = Map::new();
        for (k, v) in obj {
            if k != "active" && k != "order" && k != "modes" {
                extra.insert(k.clone(), v.clone());
            }
        }

        Self {
            active,
            order,
            inactive,
            extra,
        }
    }

    fn write(mut self, p: &mut StylePack) {
        self.inactive.remove(&self.active);
        if self.active == BASE_MODE && self.inactive.is_empty() && self.extra.is_empty() {
            p.extra.remove(MODES_EXTRA_KEY);
            return;
        }
        let mut obj = Map::new();
        obj.insert("active".into(), Value::String(self.active));
        obj.insert(
            "order".into(),
            Value::Array(self.order.into_iter().map(Value::String).collect()),
        );
        obj.insert("modes".into(), Value::Object(self.inactive));
        for (k, v) in self.extra {
            obj.insert(k, v);
        }
        p.extra.insert(MODES_EXTRA_KEY.into(), Value::Object(obj));
    }
}

fn push_unique(order: &mut Vec<String>, seen: &mut HashSet<String>, name: String) {
    if seen.insert(name.clone()) {
        order.push(name);
    }
}

fn validate_mode_name(raw: &str) -> Result<&str, String> {
    let name = raw.trim();
    if name.is_empty() {
        return Err("Mode name cannot be empty".into());
    }
    if name.len() > MAX_MODE_NAME_LEN {
        return Err(format!("Mode name exceeds {MAX_MODE_NAME_LEN} characters"));
    }
    if name.chars().any(|c| c.is_control()) {
        return Err("Mode name cannot contain control characters".into());
    }
    Ok(name)
}

// ---------------------------------------------------------------------------------------------
// Public design mode API
// ---------------------------------------------------------------------------------------------

pub fn modes(p: &StylePack) -> Vec<String> {
    ModeStore::read(p).order
}

pub fn active(p: &StylePack) -> String {
    ModeStore::read(p).active
}

pub fn duplicate(p: &StylePack, name: &str) -> Result<StylePack, String> {
    let name = validate_mode_name(name)?;
    let mut store = ModeStore::read(p);
    if store.order.iter().any(|m| m == name) {
        return Err(format!("Mode '{name}' already exists"));
    }
    if store.order.len() >= MAX_MODES {
        return Err(format!("Cannot exceed {MAX_MODES} modes"));
    }

    let current = ModeSnapshot::from_pack(p).to_value()?;
    let prev_active = store.active.clone();
    store.inactive.insert(prev_active, current);
    store.inactive.remove(name);
    store.active = name.to_owned();
    store.order.push(name.to_owned());

    let mut out = p.clone();
    store.write(&mut out);
    Ok(out)
}

pub fn switch(p: &StylePack, name: &str) -> Result<StylePack, String> {
    let name = validate_mode_name(name)?;
    let mut store = ModeStore::read(p);
    if store.active == name {
        let mut out = p.clone();
        store.write(&mut out);
        return Ok(out);
    }

    let target_val = store
        .inactive
        .get(name)
        .ok_or_else(|| format!("Unknown mode '{name}'"))?;
    let target_snap = ModeSnapshot::from_value(target_val)?;
    let current_snap = ModeSnapshot::from_pack(p).to_value()?;

    let prev_active = store.active.clone();
    store.inactive.insert(prev_active, current_snap);
    store.inactive.remove(name);
    store.active = name.to_owned();
    if !store.order.iter().any(|m| m == name) {
        store.order.push(name.to_owned());
    }

    let mut out = p.clone();
    target_snap.apply_to(&mut out);
    store.write(&mut out);
    Ok(out)
}

pub fn remove(p: &StylePack, name: &str) -> Result<StylePack, String> {
    let name = validate_mode_name(name)?;
    if name == BASE_MODE {
        return Err("Cannot remove the Base mode".into());
    }
    let mut store = ModeStore::read(p);
    if !store.order.iter().any(|m| m == name) {
        return Err(format!("Unknown mode '{name}'"));
    }

    let mut out = p.clone();
    if store.active == name {
        let base_val = store
            .inactive
            .get(BASE_MODE)
            .ok_or_else(|| "Base mode data is missing".to_owned())?;
        let base_snap = ModeSnapshot::from_value(base_val)?;
        base_snap.apply_to(&mut out);
        store.inactive.remove(BASE_MODE);
        store.active = BASE_MODE.to_owned();
    } else {
        store.inactive.remove(name);
    }
    store.order.retain(|m| m != name);
    store.write(&mut out);
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// DTCG Export
// ---------------------------------------------------------------------------------------------

fn dtcg_color(hex: &str) -> Result<Value, String> {
    let rgb = parse_hex(hex).ok_or_else(|| format!("Invalid #RRGGBB color '{hex}'"))?;
    let normalized = to_hex(rgb);
    Ok(json!({
        "$type": "color",
        "$value": {
            "colorSpace": "srgb",
            "components": rgb.map(|v| v as f64 / 255.0),
            "alpha": 1,
            "hex": normalized
        }
    }))
}

fn dtcg_alias(token_type: &str, path: &str) -> Value {
    json!({
        "$type": token_type,
        "$value": format!("{{{path}}}")
    })
}

fn dtcg_dimension(value: &Number, unit: &str) -> Value {
    json!({
        "$type": "dimension",
        "$value": {
            "value": value,
            "unit": unit
        }
    })
}

fn dtcg_number(value: &Number) -> Value {
    json!({
        "$type": "number",
        "$value": value
    })
}

fn dtcg_string(value: &str) -> Value {
    json!({
        "$type": "string",
        "$value": value
    })
}

fn export_snapshot_tree(snap: &ModeSnapshot) -> Result<Map<String, Value>, String> {
    let mut primitive = Map::new();
    let mut semantic = Map::new();
    let mut mark = Map::new();

    for (name, kit_role) in PALETTE_ROLES {
        let hex = snap.palette.get(name).ok_or("Missing palette role")?;
        primitive.insert(name.into(), dtcg_color(hex)?);
        semantic.insert(
            kit_role.into(),
            dtcg_alias("color", &format!("primitive.{name}")),
        );
        mark.insert(
            name.into(),
            dtcg_alias("color", &format!("semantic.{kit_role}")),
        );
    }

    let mut component = Map::new();
    component.insert("mark".into(), Value::Object(mark));

    let mut typography = Map::new();
    for role_name in TYPE_ROLES {
        let r = snap
            .typography
            .role(role_name)
            .ok_or("Missing typography role")?;
        typography.insert(
            role_name.into(),
            json!({
                "$type": "typography",
                "$value": {
                    "fontFamily": r.family,
                    "fontWeight": r.weight,
                    "fontSize": { "value": r.size_px, "unit": "px" },
                    "lineHeight": r.line_height,
                    "letterSpacing": { "value": r.tracking, "unit": "em" }
                }
            }),
        );
    }

    let mut layout = Map::new();
    layout.insert(
        "radius".into(),
        dtcg_dimension(&snap.layout.radius_px, "px"),
    );
    layout.insert(
        "stroke".into(),
        dtcg_dimension(&snap.layout.stroke_px, "px"),
    );
    layout.insert("pad".into(), dtcg_dimension(&snap.layout.pad_px, "px"));
    layout.insert(
        "safe-margin-pct".into(),
        dtcg_number(&snap.layout.safe_margin_pct),
    );
    layout.insert(
        "grain-opacity".into(),
        dtcg_number(&snap.layout.grain_opacity),
    );

    let mut motion = Map::new();
    motion.insert(
        "stiffness".into(),
        dtcg_number(&snap.motion.spring_stiffness),
    );
    motion.insert("damping".into(), dtcg_number(&snap.motion.spring_damping));
    motion.insert(
        "enter-frames".into(),
        dtcg_number(&snap.motion.enter_frames),
    );
    motion.insert("exit-frames".into(), dtcg_number(&snap.motion.exit_frames));
    motion.insert("curve".into(), dtcg_string(snap.motion.curve.as_str()));

    let mut shader = Map::new();
    match &snap.shader {
        None => {
            shader.insert("preset".into(), dtcg_string(ShaderPreset::None.as_str()));
            shader.insert(
                "tint".into(),
                dtcg_alias("color", "semantic.action-primary"),
            );
        }
        Some(sh) => {
            shader.insert("preset".into(), dtcg_string(sh.preset.as_str()));
            shader.insert("intensity".into(), dtcg_number(&sh.intensity));
            shader.insert("scale".into(), dtcg_number(&sh.scale));
            let tint = if sh.tint.eq_ignore_ascii_case(&snap.palette.accent) {
                dtcg_alias("color", "semantic.action-primary")
            } else {
                dtcg_color(&sh.tint)?
            };
            shader.insert("tint".into(), tint);
            shader.insert(
                "animate".into(),
                json!({ "$type": "boolean", "$value": sh.animate }),
            );
        }
    }

    let mut lighting = Map::new();
    let world = if snap.scene3d.world_bg.eq_ignore_ascii_case(&snap.palette.bg) {
        dtcg_alias("color", "semantic.surface-canvas")
    } else {
        dtcg_color(&snap.scene3d.world_bg)?
    };
    lighting.insert("world".into(), world);
    lighting.insert("key-temp-k".into(), dtcg_number(&snap.scene3d.key_temp_k));
    lighting.insert(
        "key-fill-ratio".into(),
        dtcg_number(&snap.scene3d.key_fill_ratio),
    );

    let mut scene3d = Map::new();
    scene3d.insert("look".into(), dtcg_string(snap.scene3d.look.as_str()));
    scene3d.insert(
        "roughness-base".into(),
        dtcg_number(&snap.scene3d.roughness_base),
    );
    scene3d.insert(
        "freestyle-stroke".into(),
        dtcg_dimension(&snap.scene3d.freestyle_stroke_px, "px"),
    );
    scene3d.insert("world".into(), dtcg_alias("color", "lighting.world"));

    let mut root = Map::new();
    root.insert("primitive".into(), Value::Object(primitive));
    root.insert("semantic".into(), Value::Object(semantic));
    root.insert("component".into(), Value::Object(component));
    root.insert("typography".into(), Value::Object(typography));
    root.insert("layout".into(), Value::Object(layout));
    root.insert("motion".into(), Value::Object(motion));
    root.insert("shader".into(), Value::Object(shader));
    root.insert("lighting".into(), Value::Object(lighting));
    root.insert("scene3d".into(), Value::Object(scene3d));
    Ok(root)
}

pub fn export(p: &StylePack) -> Result<Vec<u8>, String> {
    let active_snap = ModeSnapshot::from_pack(p);
    let mut root = export_snapshot_tree(&active_snap)?;

    let store = ModeStore::read(p);
    if !store.inactive.is_empty() || store.active != BASE_MODE {
        let mut modes_dtcg = Map::new();
        for (name, val) in &store.inactive {
            let valid_name = validate_mode_name(name)?;
            let snap = ModeSnapshot::from_value(val)?;
            let tree = export_snapshot_tree(&snap)?;
            modes_dtcg.insert(valid_name.to_owned(), Value::Object(tree));
        }
        let mut ext = Map::new();
        ext.insert(
            EXT_NAMESPACE.into(),
            json!({
                "activeMode": store.active,
                "modeOrder": store.order,
                "modes": Value::Object(modes_dtcg)
            }),
        );
        root.insert("$extensions".into(), Value::Object(ext));
    }

    serde_json::to_vec_pretty(&Value::Object(root)).map_err(|e| e.to_string())
}

// ---------------------------------------------------------------------------------------------
// DTCG Import (transactional)
// ---------------------------------------------------------------------------------------------

fn resolve<'a>(root: &'a Value, mut node: &'a Value) -> Result<&'a Value, String> {
    let mut seen = HashSet::new();
    loop {
        let val = node.get("$value").unwrap_or(node);
        let Some(s) = val.as_str() else {
            return Ok(val);
        };
        if !(s.starts_with('{') || s.ends_with('}')) {
            return Ok(val);
        }
        let Some(alias) = s.strip_prefix('{').and_then(|rest| rest.strip_suffix('}')) else {
            return Err(format!("Malformed alias reference '{s}'"));
        };
        if alias.is_empty()
            || alias.contains('{')
            || alias.contains('}')
            || alias.split('.').any(str::is_empty)
        {
            return Err(format!("Malformed alias reference '{s}'"));
        }
        if !seen.insert(alias) || seen.len() > MAX_ALIAS_DEPTH {
            return Err(format!(
                "Cyclic or overly deep alias reference at '{alias}'"
            ));
        }
        node = alias
            .split('.')
            .try_fold(root, |cur, key| cur.get(key))
            .ok_or_else(|| format!("Unknown token reference '{alias}'"))?;
    }
}

fn parse_color(v: &Value) -> Result<String, String> {
    if let Some(raw) = v.as_str() {
        return parse_hex(raw)
            .map(to_hex)
            .ok_or_else(|| format!("Expected opaque #RRGGBB color, got '{raw}'"));
    }
    let obj = v
        .as_object()
        .ok_or_else(|| "Expected an opaque sRGB color".to_owned())?;
    if obj.get("colorSpace").and_then(Value::as_str) != Some("srgb") {
        return Err("Only sRGB colors can be imported".into());
    }
    if let Some(alpha) = obj.get("alpha") {
        if alpha.as_f64() != Some(1.0) {
            return Err("Only opaque sRGB colors (alpha 1) are supported".into());
        }
    }
    let comps = obj
        .get("components")
        .and_then(Value::as_array)
        .filter(|a| a.len() == 3)
        .ok_or_else(|| "Expected three sRGB components".to_owned())?;
    let mut rgb = [0u8; 3];
    for (dst, item) in rgb.iter_mut().zip(comps) {
        let f = item
            .as_f64()
            .filter(|x| x.is_finite() && (0.0..=1.0).contains(x))
            .ok_or_else(|| "sRGB component outside [0.0, 1.0]".to_owned())?;
        *dst = (f * 255.0).round() as u8;
    }
    Ok(to_hex(rgb))
}

fn parse_number(v: &Value, lo: f64, hi: f64, field: &str) -> Result<Number, String> {
    let n = v
        .as_number()
        .ok_or_else(|| format!("{field} must be a number"))?;
    let f = n
        .as_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| format!("{field} must be finite"))?;
    if !(lo..=hi).contains(&f) {
        return Err(format!("{field} must be in [{lo}, {hi}] (got {f})"));
    }
    Ok(n.clone())
}

fn parse_dimension(
    root: &Value,
    v: &Value,
    unit: &str,
    lo: f64,
    hi: f64,
    field: &str,
) -> Result<Number, String> {
    if let Some(n) = v.as_number() {
        return parse_number(&Value::Number(n.clone()), lo, hi, field);
    }
    if let Some(obj) = v.as_object() {
        let u = obj
            .get("unit")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("{field} dimension missing unit"))?;
        if u != unit {
            return Err(format!("{field} expected unit '{unit}', got '{u}'"));
        }
        let raw_val = obj
            .get("value")
            .ok_or_else(|| format!("{field} dimension missing value"))?;
        let resolved = resolve(root, raw_val)?;
        return parse_number(resolved, lo, hi, field);
    }
    if let Some(s) = v.as_str() {
        let num_str = s
            .strip_suffix(unit)
            .ok_or_else(|| format!("{field} expected '{unit}' dimension, got '{s}'"))?
            .trim();
        let number = if !num_str.contains('.') && !num_str.contains('e') && !num_str.contains('E') {
            let i: i64 = num_str
                .parse()
                .map_err(|_| format!("{field} has invalid numeric value '{s}'"))?;
            int(i)
        } else {
            let f: f64 = num_str
                .parse()
                .map_err(|_| format!("{field} has invalid numeric value '{s}'"))?;
            if !f.is_finite() {
                return Err(format!("{field} must be finite"));
            }
            float(f)
        };
        return parse_number(&Value::Number(number), lo, hi, field);
    }
    Err(format!("{field} must be a {unit} dimension or number"))
}

fn parse_string<'a>(v: &'a Value, field: &str) -> Result<&'a str, String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("{field} must be a non-empty string"))
}

fn parse_bool(v: &Value, field: &str) -> Result<bool, String> {
    v.as_bool()
        .ok_or_else(|| format!("{field} must be a boolean"))
}

fn parse_curve(s: &str) -> Result<Curve, String> {
    match s {
        "cubic-out" => Ok(Curve::CubicOut),
        "spring" => Ok(Curve::Spring),
        "crisp-step" => Ok(Curve::CrispStep),
        _ => Err(format!("Unsupported motion curve '{s}'")),
    }
}

fn parse_look(s: &str) -> Result<Look, String> {
    match s {
        "pbr" => Ok(Look::Pbr),
        "painted" => Ok(Look::Painted),
        "cartoon" => Ok(Look::Cartoon),
        "pixel" => Ok(Look::Pixel),
        "freestyle" => Ok(Look::Freestyle),
        _ => Err(format!("Unsupported scene3d look '{s}'")),
    }
}

fn parse_shader_preset(s: &str) -> Result<ShaderPreset, String> {
    match s {
        "none" => Ok(ShaderPreset::None),
        "film-halation" => Ok(ShaderPreset::FilmHalation),
        "risograph" => Ok(ShaderPreset::Risograph),
        "crt-scan" => Ok(ShaderPreset::CrtScan),
        "ink-wash" => Ok(ShaderPreset::InkWash),
        "dither-bayer" => Ok(ShaderPreset::DitherBayer),
        _ => Err(format!("Unsupported shader preset '{s}'")),
    }
}

fn type_role_mut<'a>(t: &'a mut Typography, role: &str) -> Option<&'a mut TypeRole> {
    Some(match role {
        "display" => &mut t.display,
        "headline" => &mut t.headline,
        "lower_third" => &mut t.lower_third,
        "body" => &mut t.body,
        "caption" => &mut t.caption,
        "mono" => &mut t.mono,
        _ => return None,
    })
}

fn lookup_first<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| obj.get(*k))
}

fn apply_dtcg_tree(root: &Value, out: &mut StylePack) -> Result<usize, String> {
    let top = root
        .as_object()
        .ok_or_else(|| "Token document must be a JSON object".to_owned())?;
    let mut count = 0usize;

    // 1. Palette (supports component.mark, semantic Kit/Atomic names, palette, primitive, top-level)
    for (role, kit) in PALETTE_ROLES {
        let token = root
            .get("component")
            .and_then(|c| c.get("mark"))
            .and_then(|m| m.get(role))
            .or_else(|| root.get("semantic").and_then(|s| s.get(kit)))
            .or_else(|| root.get("semantic").and_then(|s| s.get(role)))
            .or_else(|| root.get("palette").and_then(|p| p.get(role)))
            .or_else(|| root.get("primitive").and_then(|p| p.get(role)))
            .or_else(|| top.get(role));
        if let Some(node) = token {
            let hex = parse_color(resolve(root, node)?)?;
            *out.palette.get_mut(role).expect("valid palette role") = hex;
            count += 1;
        }
    }

    // 2. Typography
    if let Some(typo_val) = top.get("typography") {
        let typo = typo_val
            .as_object()
            .ok_or_else(|| "typography group must be an object".to_owned())?;
        for role_name in TYPE_ROLES {
            let Some(role_node) = typo.get(role_name) else {
                continue;
            };
            let resolved = resolve(root, role_node)?;
            let role_obj = resolved
                .as_object()
                .ok_or_else(|| format!("typography.{role_name} must be an object"))?;
            let dst = type_role_mut(&mut out.typography, role_name).expect("valid type role");
            let mut role_touched = false;

            if let Some(v) = lookup_first(role_obj, &["fontFamily", "family"]) {
                dst.family = parse_string(
                    resolve(root, v)?,
                    &format!("typography.{role_name}.fontFamily"),
                )?
                .to_owned();
                role_touched = true;
            }
            if let Some(v) = lookup_first(role_obj, &["fontWeight", "weight"]) {
                dst.weight = parse_number(
                    resolve(root, v)?,
                    100.0,
                    1000.0,
                    &format!("typography.{role_name}.fontWeight"),
                )?;
                role_touched = true;
            }
            if let Some(v) = lookup_first(role_obj, &["fontSize", "size_px", "size-px"]) {
                dst.size_px = parse_dimension(
                    root,
                    resolve(root, v)?,
                    "px",
                    8.0,
                    320.0,
                    &format!("typography.{role_name}.fontSize"),
                )?;
                role_touched = true;
            }
            if let Some(v) = lookup_first(role_obj, &["lineHeight", "line_height", "line-height"]) {
                dst.line_height = parse_number(
                    resolve(root, v)?,
                    0.5,
                    4.0,
                    &format!("typography.{role_name}.lineHeight"),
                )?;
                role_touched = true;
            }
            if let Some(v) = lookup_first(role_obj, &["letterSpacing", "tracking"]) {
                dst.tracking = parse_dimension(
                    root,
                    resolve(root, v)?,
                    "em",
                    -0.5,
                    2.0,
                    &format!("typography.{role_name}.letterSpacing"),
                )?;
                role_touched = true;
            }
            if !role_touched {
                return Err(format!(
                    "typography.{role_name} contains no recognized fields"
                ));
            }
            count += 1;
        }
    }

    // 3. Layout
    if let Some(layout_val) = top.get("layout") {
        let layout = layout_val
            .as_object()
            .ok_or_else(|| "layout group must be an object".to_owned())?;
        if let Some(v) = lookup_first(layout, &["radius", "radius_px", "radius-px"]) {
            out.layout.radius_px =
                parse_dimension(root, resolve(root, v)?, "px", 0.0, 64.0, "layout.radius")?;
            count += 1;
        }
        if let Some(v) = lookup_first(layout, &["stroke", "stroke_px", "stroke-px"]) {
            out.layout.stroke_px =
                parse_dimension(root, resolve(root, v)?, "px", 0.0, 12.0, "layout.stroke")?;
            count += 1;
        }
        if let Some(v) = lookup_first(layout, &["pad", "pad_px", "pad-px"]) {
            out.layout.pad_px =
                parse_dimension(root, resolve(root, v)?, "px", 0.0, 128.0, "layout.pad")?;
            count += 1;
        }
        if let Some(v) = lookup_first(layout, &["safe-margin-pct", "safe_margin_pct"]) {
            out.layout.safe_margin_pct =
                parse_number(resolve(root, v)?, 0.0, 30.0, "layout.safe-margin-pct")?;
            count += 1;
        }
        if let Some(v) = lookup_first(layout, &["grain-opacity", "grain_opacity"]) {
            out.layout.grain_opacity =
                parse_number(resolve(root, v)?, 0.0, 0.25, "layout.grain-opacity")?;
            count += 1;
        }
    }

    // 4. Motion
    if let Some(motion_val) = top.get("motion") {
        let motion = motion_val
            .as_object()
            .ok_or_else(|| "motion group must be an object".to_owned())?;
        if let Some(v) = lookup_first(
            motion,
            &["stiffness", "spring_stiffness", "spring-stiffness"],
        ) {
            out.motion.spring_stiffness =
                parse_number(resolve(root, v)?, 20.0, 1200.0, "motion.stiffness")?;
            count += 1;
        }
        if let Some(v) = lookup_first(motion, &["damping", "spring_damping", "spring-damping"]) {
            out.motion.spring_damping =
                parse_number(resolve(root, v)?, 1.0, 120.0, "motion.damping")?;
            count += 1;
        }
        if let Some(v) = lookup_first(motion, &["enter-frames", "enter_frames"]) {
            out.motion.enter_frames =
                parse_number(resolve(root, v)?, 1.0, 120.0, "motion.enter-frames")?;
            count += 1;
        }
        if let Some(v) = lookup_first(motion, &["exit-frames", "exit_frames"]) {
            out.motion.exit_frames =
                parse_number(resolve(root, v)?, 1.0, 120.0, "motion.exit-frames")?;
            count += 1;
        }
        if let Some(v) = motion.get("curve") {
            let s = parse_string(resolve(root, v)?, "motion.curve")?;
            out.motion.curve = parse_curve(s)?;
            count += 1;
        }
    }

    // 5. Lighting & Scene3d (Baku roles)
    let mut world_set = false;
    if let Some(light_val) = top.get("lighting") {
        let lighting = light_val
            .as_object()
            .ok_or_else(|| "lighting group must be an object".to_owned())?;
        if let Some(v) = lighting.get("world") {
            out.scene3d.world_bg = parse_color(resolve(root, v)?)?;
            world_set = true;
            count += 1;
        }
        if let Some(v) = lookup_first(lighting, &["key-temp-k", "key_temp_k"]) {
            out.scene3d.key_temp_k =
                parse_number(resolve(root, v)?, 1800.0, 12000.0, "lighting.key-temp-k")?;
            count += 1;
        }
        if let Some(v) = lookup_first(lighting, &["key-fill-ratio", "key_fill_ratio"]) {
            out.scene3d.key_fill_ratio =
                parse_number(resolve(root, v)?, 1.0, 16.0, "lighting.key-fill-ratio")?;
            count += 1;
        }
    }

    if let Some(scene_val) = top.get("scene3d") {
        let scene3d = scene_val
            .as_object()
            .ok_or_else(|| "scene3d group must be an object".to_owned())?;
        if let Some(v) = scene3d.get("look") {
            let s = parse_string(resolve(root, v)?, "scene3d.look")?;
            out.scene3d.look = parse_look(s)?;
            count += 1;
        }
        if let Some(v) = lookup_first(scene3d, &["key-temp-k", "key_temp_k"]) {
            out.scene3d.key_temp_k =
                parse_number(resolve(root, v)?, 1800.0, 12000.0, "scene3d.key-temp-k")?;
            count += 1;
        }
        if let Some(v) = lookup_first(scene3d, &["key-fill-ratio", "key_fill_ratio"]) {
            out.scene3d.key_fill_ratio =
                parse_number(resolve(root, v)?, 1.0, 16.0, "scene3d.key-fill-ratio")?;
            count += 1;
        }
        if let Some(v) = lookup_first(scene3d, &["roughness-base", "roughness_base"]) {
            out.scene3d.roughness_base =
                parse_number(resolve(root, v)?, 0.0, 1.0, "scene3d.roughness-base")?;
            count += 1;
        }
        if let Some(v) = lookup_first(
            scene3d,
            &[
                "freestyle-stroke",
                "freestyle_stroke_px",
                "freestyle-stroke-px",
            ],
        ) {
            out.scene3d.freestyle_stroke_px = parse_dimension(
                root,
                resolve(root, v)?,
                "px",
                0.0,
                8.0,
                "scene3d.freestyle-stroke",
            )?;
            count += 1;
        }
        if !world_set {
            if let Some(v) = lookup_first(scene3d, &["world", "world_bg", "world-bg"]) {
                out.scene3d.world_bg = parse_color(resolve(root, v)?)?;
                count += 1;
            }
        }
    }

    // 6. Shader
    if let Some(shader_val) = top.get("shader") {
        let shader_obj = shader_val
            .as_object()
            .ok_or_else(|| "shader group must be an object".to_owned())?;
        let preset = match shader_obj.get("preset") {
            Some(v) => Some(parse_shader_preset(parse_string(
                resolve(root, v)?,
                "shader.preset",
            )?)?),
            None => None,
        };
        let intensity = match shader_obj.get("intensity") {
            Some(v) => Some(parse_number(
                resolve(root, v)?,
                0.0,
                1.0,
                "shader.intensity",
            )?),
            None => None,
        };
        let scale = match shader_obj.get("scale") {
            Some(v) => Some(parse_number(resolve(root, v)?, 0.25, 4.0, "shader.scale")?),
            None => None,
        };
        let tint = match shader_obj.get("tint") {
            Some(v) => Some(parse_color(resolve(root, v)?)?),
            None => None,
        };
        let animate = match shader_obj.get("animate") {
            Some(v) => Some(parse_bool(resolve(root, v)?, "shader.animate")?),
            None => None,
        };

        let any_shader = preset.is_some()
            || intensity.is_some()
            || scale.is_some()
            || tint.is_some()
            || animate.is_some();
        if any_shader {
            count += 1;
            let explicit_detail = intensity.is_some() || scale.is_some() || animate.is_some();
            let custom_tint = tint
                .as_deref()
                .is_some_and(|t| !t.eq_ignore_ascii_case(&out.palette.accent));
            let is_clean_none =
                preset == Some(ShaderPreset::None) && !explicit_detail && !custom_tint;
            let is_default_tint_only =
                preset.is_none() && !explicit_detail && !custom_tint && out.shader.is_none();

            if is_clean_none {
                out.shader = None;
            } else if !is_default_tint_only {
                let mut sh = out.shader.clone().unwrap_or_else(|| ShaderConfig {
                    tint: out.palette.accent.clone(),
                    ..Default::default()
                });
                if let Some(p) = preset {
                    sh.preset = p;
                }
                if let Some(i) = intensity {
                    sh.intensity = i;
                }
                if let Some(s) = scale {
                    sh.scale = s;
                }
                if let Some(t) = tint {
                    sh.tint = t;
                }
                if let Some(a) = animate {
                    sh.animate = a;
                }
                out.shader = Some(sh);
            }
        }
    }

    Ok(count)
}

fn import_modes_extension(
    ext_val: &Value,
    base: &StylePack,
    out: &mut StylePack,
) -> Result<(), String> {
    let ext = ext_val
        .as_object()
        .ok_or_else(|| "Atomic mode extension must be an object".to_owned())?;

    let active_mode = match ext.get("activeMode") {
        None => BASE_MODE.to_owned(),
        Some(v) => {
            let s = v
                .as_str()
                .ok_or_else(|| "activeMode must be a string".to_owned())?;
            validate_mode_name(s)?.to_owned()
        }
    };

    let modes_obj = ext
        .get("modes")
        .and_then(Value::as_object)
        .ok_or_else(|| "Atomic mode extension missing 'modes' object".to_owned())?;

    if modes_obj.len() + 1 > MAX_MODES {
        return Err(format!("Imported modes exceed maximum of {MAX_MODES}"));
    }

    let mut clean_base = base.clone();
    clean_base.extra.remove(MODES_EXTRA_KEY);

    let mut inactive = Map::new();
    for (raw_name, mode_tree) in modes_obj {
        let mode_name = validate_mode_name(raw_name)?;
        if mode_tree
            .get("$extensions")
            .and_then(|e| e.get(EXT_NAMESPACE))
            .is_some()
        {
            return Err(format!(
                "Nested mode extension inside mode '{mode_name}' is not allowed"
            ));
        }
        let mut candidate = clean_base.clone();
        let applied = apply_dtcg_tree(mode_tree, &mut candidate)
            .map_err(|e| format!("Mode '{mode_name}': {e}"))?;
        if applied == 0 {
            return Err(format!("Mode '{mode_name}' has no matching tokens"));
        }
        if mode_name != active_mode {
            inactive.insert(
                mode_name.to_owned(),
                ModeSnapshot::from_pack(&candidate).to_value()?,
            );
        }
    }

    if active_mode != BASE_MODE && !inactive.contains_key(BASE_MODE) {
        return Err("Imported modes must include Base".into());
    }

    let mut order = Vec::new();
    let mut seen = HashSet::new();
    if let Some(arr_val) = ext.get("modeOrder") {
        let arr = arr_val
            .as_array()
            .ok_or_else(|| "modeOrder must be an array of mode names".to_owned())?;
        for item in arr {
            let s = item
                .as_str()
                .ok_or_else(|| "modeOrder entries must be strings".to_owned())?;
            let valid = validate_mode_name(s)?;
            if valid != active_mode && !inactive.contains_key(valid) {
                return Err(format!("modeOrder references unknown mode '{valid}'"));
            }
            if seen.insert(valid.to_owned()) {
                order.push(valid.to_owned());
            }
        }
    }
    if !seen.contains(BASE_MODE) {
        order.insert(0, BASE_MODE.to_owned());
        seen.insert(BASE_MODE.to_owned());
    }
    for key in inactive.keys() {
        if seen.insert(key.clone()) {
            order.push(key.clone());
        }
    }
    if seen.insert(active_mode.clone()) {
        order.push(active_mode.clone());
    }

    let store = ModeStore {
        active: active_mode,
        order,
        inactive,
        extra: Map::new(),
    };
    store.write(out);
    Ok(())
}

pub fn import(src: &str, base: &StylePack) -> Result<StylePack, String> {
    if src.len() > MAX_IMPORT_BYTES {
        return Err(format!(
            "Token document exceeds maximum size ({MAX_IMPORT_BYTES} bytes)"
        ));
    }
    let root: Value = serde_json::from_str(src).map_err(|e| format!("Invalid token JSON: {e}"))?;
    if !root.is_object() {
        return Err("Token document must be a JSON object".into());
    }

    let mut out = base.clone();
    let applied = apply_dtcg_tree(&root, &mut out)?;
    if applied == 0 {
        return Err("No matching design tokens found".into());
    }

    if let Some(ext) = root.get("$extensions").and_then(|e| e.get(EXT_NAMESPACE)) {
        import_modes_extension(ext, base, &mut out)?;
    }

    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{editorial_warm, paper_daylight, presets, studio_slate};

    #[test]
    fn preset_roundtrip_and_no_metadata_leak() {
        for preset in presets() {
            let mut src_pack = preset.clone();
            src_pack.id = "private-project-id".into();
            src_pack.name = "Secret Client Pack".into();
            src_pack
                .extra
                .insert("localUserPath".into(), json!("/Users/secret/project"));

            let bytes = export(&src_pack).unwrap();
            let text = std::str::from_utf8(&bytes).unwrap();
            assert!(!text.contains("private-project-id"));
            assert!(!text.contains("Secret Client Pack"));
            assert!(!text.contains("/Users/secret/project"));

            // Existing palette-only importer still accepts the exported DTCG shape.
            let legacy_pal = crate::tokens::import(text, &studio_slate().palette).unwrap();
            assert_eq!(legacy_pal, preset.palette);

            // Importing into a different base restores all design tokens while keeping base metadata/extras.
            let mut base = if preset.id == "studio-slate" {
                editorial_warm()
            } else {
                studio_slate()
            };
            base.extra.insert("keepMe".into(), json!(42));

            let imported = import(text, &base).unwrap();
            assert_eq!(imported.id, base.id);
            assert_eq!(imported.name, base.name);
            assert_eq!(imported.guardrails, base.guardrails);
            assert_eq!(imported.extra.get("keepMe"), Some(&json!(42)));
            assert_eq!(imported.palette, preset.palette);
            assert_eq!(imported.typography, preset.typography);
            assert_eq!(imported.layout, preset.layout);
            assert_eq!(imported.motion, preset.motion);
            assert_eq!(imported.scene3d, preset.scene3d);
            assert_eq!(imported.shader, preset.shader);
        }

        // Custom shader + custom world_bg also roundtrip losslessly.
        let mut custom = editorial_warm();
        custom.scene3d.world_bg = "#223344".into();
        custom.shader = Some(ShaderConfig {
            preset: ShaderPreset::FilmHalation,
            intensity: float(0.72),
            scale: float(1.75),
            tint: "#aa33cc".into(),
            animate: true,
            extra: Map::new(),
        });
        let bytes = export(&custom).unwrap();
        let imported = import(std::str::from_utf8(&bytes).unwrap(), &paper_daylight()).unwrap();
        assert_eq!(imported.scene3d.world_bg, "#223344");
        assert_eq!(imported.shader, custom.shader);
    }

    #[test]
    fn partial_palette_and_legacy_output_tokens_import() {
        let warm = editorial_warm();
        let slate = studio_slate();

        let legacy_bytes = crate::output::tokens(&warm).unwrap();
        let from_legacy = import(std::str::from_utf8(&legacy_bytes).unwrap(), &slate).unwrap();
        assert_eq!(from_legacy.palette, warm.palette);
        assert_eq!(
            from_legacy.motion.spring_stiffness,
            warm.motion.spring_stiffness
        );
        assert_eq!(
            from_legacy.motion.spring_damping,
            warm.motion.spring_damping
        );
        assert_eq!(from_legacy.scene3d.world_bg, warm.palette.bg);
        assert_eq!(from_legacy.typography, slate.typography);

        let partial = import(r##"{"accent":{"$value":"#123456"}}"##, &slate).unwrap();
        assert_eq!(partial.palette.accent, "#123456");
        assert_eq!(partial.palette.bg, slate.palette.bg);

        let kit_alias = import(
            r##"{
                "primitive": {"brand": {"$type": "color", "$value": "#654321"}},
                "semantic": {"action-primary": {"$type": "color", "$value": "{primitive.brand}"}}
            }"##,
            &slate,
        )
        .unwrap();
        assert_eq!(kit_alias.palette.accent, "#654321");
    }

    #[test]
    fn alias_rejection_and_range_validation() {
        let base = editorial_warm();

        // Direct cycle, 2-hop cycle, unknown ref, malformed alias.
        for bad in [
            r##"{"accent":{"$value":"{accent}"}}"##,
            r##"{"accent":{"$value":"{b}"},"b":{"$value":"{accent}"}}"##,
            r##"{"accent":{"$value":"{primitive.missing}"}}"##,
            r##"{"accent":{"$value":"{primitive..bg}"}}"##,
            r##"{"accent":{"$value":"{unclosed"}}"##,
        ] {
            assert!(import(bad, &base).is_err(), "expected error for {bad}");
        }

        // Out-of-range values and invalid enums rejected transactionally.
        for bad in [
            r##"{"accent":{"$value":"#ffffff"},"layout":{"grain-opacity":{"$value":0.5}}}"##,
            r##"{"layout":{"radius":{"$value":{"value":999,"unit":"px"}}}}"##,
            r##"{"layout":{"radius":{"$value":{"value":8,"unit":"rem"}}}}"##,
            r##"{"motion":{"curve":{"$value":"bounce"}}}"##,
            r##"{"scene3d":{"look":{"$value":"voxel"}}}"##,
            r##"{"lighting":{"key-temp-k":{"$value":500}}}"##,
            r##"{"shader":{"scale":{"$value":0.1}}}"##,
            r##"{"typography":{"display":{"$value":{"fontFamily":"DM Sans","fontSize":{"value":4,"unit":"px"}}}}}"##,
            r##"{"accent":{"$value":{"colorSpace":"srgb","components":[1,0,0],"alpha":0.5}}}"##,
            r##"{"accent":{"$value":{"colorSpace":"oklch","components":[0.5,0.1,0.2],"alpha":1}}}"##,
        ] {
            assert!(import(bad, &base).is_err(), "expected error for {bad}");
        }
    }

    #[test]
    fn edited_mode_switch_roundtrip_and_no_recursive_growth() {
        let mut pack = editorial_warm();
        pack.extra.insert("preserveUnknown".into(), json!("ok"));
        assert_eq!(active(&pack), "Base");
        assert_eq!(modes(&pack), vec!["Base"]);
        assert!(remove(&pack, "Base").is_err());

        // Duplicate into Dark and edit Dark.
        let mut pack = duplicate(&pack, "Dark").unwrap();
        assert_eq!(active(&pack), "Dark");
        assert_eq!(modes(&pack), vec!["Base", "Dark"]);
        assert!(duplicate(&pack, "Dark").is_err());

        pack.palette.accent = "#7fd1b9".into();
        pack.layout.radius_px = int(16);
        pack.shader = Some(ShaderConfig {
            preset: ShaderPreset::Risograph,
            intensity: float(0.6),
            scale: float(1.25),
            tint: "#7fd1b9".into(),
            animate: true,
            extra: Map::new(),
        });

        // Switch back to Base and edit Base.
        let mut pack = switch(&pack, "Base").unwrap();
        assert_eq!(active(&pack), "Base");
        assert_eq!(pack.palette.accent, editorial_warm().palette.accent);
        assert_eq!(pack.layout.radius_px, int(8));
        assert_eq!(pack.shader, None);
        pack.layout.pad_px = int(48);

        // Switch back and forth repeatedly and verify zero recursive growth.
        let mut pack = switch(&pack, "Dark").unwrap();
        let baseline_len = serde_json::to_string(&pack).unwrap().len();
        for i in 0..20 {
            let target = if i % 2 == 0 { "Base" } else { "Dark" };
            pack = switch(&pack, target).unwrap();
            let inactive = pack.extra[MODES_EXTRA_KEY]["modes"].as_object().unwrap();
            assert_eq!(inactive.len(), 1);
            let serialized_inactive = serde_json::to_string(inactive).unwrap();
            assert!(
                !serialized_inactive.contains(MODES_EXTRA_KEY),
                "inactive mode snapshot must never nest atomicModes"
            );
            assert_eq!(pack.extra.get("preserveUnknown"), Some(&json!("ok")));
        }
        let final_len = serde_json::to_string(&pack).unwrap().len();
        assert!(
            final_len <= baseline_len + 32,
            "unexpected growth across switches: {baseline_len} -> {final_len}"
        );
        assert_eq!(active(&pack), "Dark");
        assert_eq!(pack.palette.accent, "#7fd1b9");
        assert_eq!(pack.layout.radius_px, int(16));

        // Export and import roundtrips both active and inactive modes.
        let exported = export(&pack).unwrap();
        let restored = import(std::str::from_utf8(&exported).unwrap(), &paper_daylight()).unwrap();
        assert_eq!(active(&restored), "Dark");
        assert_eq!(modes(&restored), vec!["Base", "Dark"]);
        assert_eq!(restored.palette.accent, "#7fd1b9");
        assert_eq!(restored.shader, pack.shader);

        let restored_base = switch(&restored, "Base").unwrap();
        assert_eq!(active(&restored_base), "Base");
        assert_eq!(restored_base.layout.pad_px, int(48));
        assert_eq!(restored_base.shader, None);

        // Removing the active non-Base mode switches cleanly back to Base and cleans up atomicModes.
        let cleaned = remove(&restored, "Dark").unwrap();
        assert_eq!(active(&cleaned), "Base");
        assert_eq!(modes(&cleaned), vec!["Base"]);
        assert_eq!(cleaned.layout.pad_px, int(48));
        assert!(!cleaned.extra.contains_key(MODES_EXTRA_KEY));
    }

    #[test]
    fn malformed_inputs_rejected() {
        let base = editorial_warm();
        for bad in [
            "",
            "not json",
            "[]",
            "42",
            "{}",
            r##"{"unrelated":{"foo":1}}"##,
            r##"{"accent":{"$value":"#112233"},"$extensions":{"design.cello.atomic":"bad"}}"##,
            r##"{"accent":{"$value":"#112233"},"$extensions":{"design.cello.atomic":{"activeMode":"Dark","modes":{}}}}"##,
            r##"{"accent":{"$value":"#112233"},"$extensions":{"design.cello.atomic":{"activeMode":"Base","modes":{"Dark":{"accent":{"$value":"{cycle}"},"cycle":{"$value":"{accent}"}}}}}}"##,
        ] {
            assert!(import(bad, &base).is_err(), "expected error for {bad}");
        }
        assert!(switch(&base, "Nonexistent").is_err());
        assert!(remove(&base, "Nonexistent").is_err());
        assert!(duplicate(&base, "   ").is_err());
    }
}
