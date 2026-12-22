//! Clean-room isometric technical-drawing projection kernel & `style.json` token mapper.
//!
//! Maps Atomic's active `StylePack` palette (`surface`/`bg`, `ink`, `accent`) onto
//! `--iso-surface`, `--iso-ink`, and `--iso-accent` with automatic dark-mode face-role
//! adjustment so top faces always read lightest. Supports both declarative JSON specs
//! (slabs, cylinders, open enclosures, rising parts, extrusions, face details, rings,
//! connectors, and leader labels) and external SVGs using `--iso-*` CSS custom properties
//! or `color-mix(...)` expressions.

use crate::pack::{StylePack, contrast_ratio, parse_hex, to_hex};
use crate::scene::{Id, Node, Scene, StrokeSpec};
use kurbo::BezPath;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::f64::consts::PI;

const COS30: f64 = 0.866_025_403_784_438_6;
const SIN30: f64 = 0.5;

/// Resolved role colors derived from `style.json` (plus optional overrides).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsoPalette {
    pub surface: String,
    pub ink: String,
    pub accent: String,
    pub dark: bool,
    pub top: String,
    pub left: String,
    pub right: String,
    pub edge: String,
    pub etch: String,
    pub accent_top: String,
    pub accent_left: String,
    pub accent_right: String,
    pub accent_edge: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsoPaletteOverrides {
    pub surface: Option<String>,
    pub ink: Option<String>,
    pub accent: Option<String>,
    pub dark: Option<bool>,
}

fn srgb_luma([r, g, b]: [u8; 3]) -> f64 {
    (0.2126 * r as f64 + 0.7152 * g as f64 + 0.0722 * b as f64) / 255.0
}

fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    let lerp = |u: u8, v: u8| -> u8 { ((u as f64) * (1.0 - t) + (v as f64) * t).round().clamp(0.0, 255.0) as u8 };
    [lerp(a[0], b[0]), lerp(a[1], b[1]), lerp(a[2], b[2])]
}

fn resolve_hex_or_token(raw: &str, pack: &StylePack, fallback: [u8; 3]) -> [u8; 3] {
    let resolved = pack.palette.get(raw.trim()).unwrap_or(raw.trim());
    parse_hex(resolved).unwrap_or(fallback)
}

impl IsoPalette {
    /// Auto-maps Atomic's `StylePack` palette onto `--iso-surface`, `--iso-ink`, and `--iso-accent`,
    /// automatically keeping top faces lightest on dark surfaces.
    pub fn from_pack(pack: &StylePack, overrides: Option<&IsoPaletteOverrides>) -> Self {
        let ov = overrides.cloned().unwrap_or_default();
        let surf_raw = ov
            .surface
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(if !pack.palette.surface.is_empty() {
                pack.palette.surface.as_str()
            } else {
                pack.palette.bg.as_str()
            });
        let ink_raw = ov
            .ink
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(pack.palette.ink.as_str());
        let acc_raw = ov
            .accent
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(if !pack.palette.accent.is_empty() {
                pack.palette.accent.as_str()
            } else {
                ink_raw
            });

        let surf_rgb = resolve_hex_or_token(surf_raw, pack, [244, 244, 241]);
        let ink_rgb = resolve_hex_or_token(ink_raw, pack, [24, 24, 27]);
        let acc_rgb = resolve_hex_or_token(acc_raw, pack, ink_rgb);

        let dark = ov.dark.unwrap_or_else(|| srgb_luma(surf_rgb) < 0.42);

        let (top_rgb, left_rgb, right_rgb, edge_rgb, etch_rgb, atop, aleft, aright) = if dark {
            // Dark surface: keep top lightest so solids read lit from above, never from below.
            let t = mix_rgb(surf_rgb, [255, 255, 255], 0.08);
            let l = mix_rgb(surf_rgb, [255, 255, 255], 0.03);
            let r = mix_rgb(surf_rgb, [0, 0, 0], 0.24);
            let e = mix_rgb(surf_rgb, ink_rgb, 0.40);
            let et = mix_rgb(surf_rgb, ink_rgb, 0.22);
            (
                t,
                l,
                r,
                e,
                et,
                mix_rgb(t, acc_rgb, 0.22),
                mix_rgb(l, acc_rgb, 0.14),
                mix_rgb(r, acc_rgb, 0.08),
            )
        } else {
            // Light surface: standard subtle role steps (0%, 3%, 7% ink; 8%, 16%, 26% accent).
            (
                surf_rgb,
                mix_rgb(surf_rgb, ink_rgb, 0.03),
                mix_rgb(surf_rgb, ink_rgb, 0.07),
                mix_rgb(surf_rgb, ink_rgb, 0.32),
                mix_rgb(surf_rgb, ink_rgb, 0.16),
                mix_rgb(surf_rgb, acc_rgb, 0.08),
                mix_rgb(surf_rgb, acc_rgb, 0.16),
                mix_rgb(surf_rgb, acc_rgb, 0.26),
            )
        };

        Self {
            surface: to_hex(surf_rgb),
            ink: to_hex(ink_rgb),
            accent: to_hex(acc_rgb),
            dark,
            top: to_hex(top_rgb),
            left: to_hex(left_rgb),
            right: to_hex(right_rgb),
            edge: to_hex(edge_rgb),
            etch: to_hex(etch_rgb),
            accent_top: to_hex(atop),
            accent_left: to_hex(aleft),
            accent_right: to_hex(aright),
            accent_edge: to_hex(acc_rgb),
        }
    }

    pub fn token_map_json(&self) -> Value {
        json!({
            "--iso-surface": self.surface,
            "--iso-ink": self.ink,
            "--iso-accent": self.accent,
            "dark": self.dark,
            "roles": {
                "top": self.top,
                "left": self.left,
                "right": self.right,
                "edge": self.edge,
                "etch": self.etch,
                "accentTop": self.accent_top,
                "accentLeft": self.accent_left,
                "accentRight": self.accent_right,
                "accentEdge": self.accent_edge,
            }
        })
    }

    fn role_hex(&self, role: &str) -> &str {
        match role.trim().to_ascii_lowercase().as_str() {
            "top" => &self.top,
            "left" => &self.left,
            "right" => &self.right,
            "edge" => &self.edge,
            "etch" => &self.etch,
            "accent" | "accent-edge" | "accent_edge" => &self.accent_edge,
            "accent-top" | "accent_top" => &self.accent_top,
            "accent-left" | "accent_left" => &self.accent_left,
            "accent-right" | "accent_right" => &self.accent_right,
            "ink" => &self.ink,
            "surface" => &self.surface,
            _ => &self.etch,
        }
    }
}

/// Resolves `--iso-*` CSS custom properties and `color-mix(in ..., A pct%, B)` inside an external
/// isometric SVG so Atomic's SVG importer renders exact token-mapped hex colors.
pub fn resolve_isometric_svg(svg: &str, pal: &IsoPalette) -> String {
    let mut out = svg.to_owned();
    let vars: [(&str, &str); 13] = [
        ("var(--iso-accent-right)", &pal.accent_right),
        ("var(--iso-accent-left)", &pal.accent_left),
        ("var(--iso-accent-top)", &pal.accent_top),
        ("var(--iso-accent-edge)", &pal.accent_edge),
        ("var(--iso-surface)", &pal.surface),
        ("var(--iso-ink)", &pal.ink),
        ("var(--iso-accent)", &pal.accent),
        ("var(--iso-top)", &pal.top),
        ("var(--iso-left)", &pal.left),
        ("var(--iso-right)", &pal.right),
        ("var(--iso-edge)", &pal.edge),
        ("var(--iso-etch)", &pal.etch),
        ("currentColor", &pal.ink),
    ];
    for (pat, val) in vars {
        if out.contains(pat) {
            out = out.replace(pat, val);
        }
    }
    // Also resolve `var(--iso-foo, fallback)` forms.
    for (name, val) in [
        ("--iso-accent-right", pal.accent_right.as_str()),
        ("--iso-accent-left", pal.accent_left.as_str()),
        ("--iso-accent-top", pal.accent_top.as_str()),
        ("--iso-accent-edge", pal.accent_edge.as_str()),
        ("--iso-surface", pal.surface.as_str()),
        ("--iso-ink", pal.ink.as_str()),
        ("--iso-accent", pal.accent.as_str()),
        ("--iso-top", pal.top.as_str()),
        ("--iso-left", pal.left.as_str()),
        ("--iso-right", pal.right.as_str()),
        ("--iso-edge", pal.edge.as_str()),
        ("--iso-etch", pal.etch.as_str()),
    ] {
        let needle = format!("var({name},");
        while let Some(start) = out.find(&needle) {
            if let Some(rel_end) = out[start..].find(')') {
                out.replace_range(start..=start + rel_end, val);
            } else {
                break;
            }
        }
    }
    // Resolve `color-mix(in <space>, <colorA> <pct>%, <colorB>)` expressions.
    while let Some(start) = out.find("color-mix(") {
        let rest = &out[start..];
        let Some(end) = rest.find(')') else { break };
        let inner = &rest["color-mix(".len()..end];
        let replacement = eval_color_mix(inner).unwrap_or_else(|| pal.surface.clone());
        out.replace_range(start..=start + end, &replacement);
    }
    // Inline simple class-based role rules (`class="top"` / `class="iso-left"` etc.) when no fill/stroke attr exists.
    out = inline_iso_class_styles(&out, pal);
    out
}

fn parse_css_color(tok: &str) -> Option<[u8; 3]> {
    let t = tok.trim();
    if let Some(rgb) = parse_hex(t) {
        return Some(rgb);
    }
    if t.len() == 4 && t.starts_with('#') {
        let b = t.as_bytes();
        let hex = |c: u8| -> Option<u8> {
            let v = u8::from_str_radix(std::str::from_utf8(&[c]).ok()?, 16).ok()?;
            Some(v * 17)
        };
        return Some([hex(b[1])?, hex(b[2])?, hex(b[3])?]);
    }
    match t.to_ascii_lowercase().as_str() {
        "black" => Some([0, 0, 0]),
        "white" => Some([255, 255, 255]),
        "gray" | "grey" => Some([128, 128, 128]),
        _ => None,
    }
}

fn eval_color_mix(inner: &str) -> Option<String> {
    let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
    if parts.len() != 3 {
        return None;
    }
    let parse_stop = |s: &str| -> Option<([u8; 3], Option<f64>)> {
        let mut toks = s.split_whitespace();
        let first = toks.next()?;
        let second = toks.next();
        if let Some(rgb) = parse_css_color(first) {
            let pct = second
                .and_then(|p| p.strip_suffix('%'))
                .and_then(|p| p.parse::<f64>().ok())
                .map(|v| (v / 100.0).clamp(0.0, 1.0));
            return Some((rgb, pct));
        }
        let pct = first
            .strip_suffix('%')
            .and_then(|p| p.parse::<f64>().ok())
            .map(|v| (v / 100.0).clamp(0.0, 1.0));
        let rgb = second.and_then(parse_css_color)?;
        Some((rgb, pct))
    };
    let (rgb_a, pct_a) = parse_stop(parts[1])?;
    let (rgb_b, pct_b) = parse_stop(parts[2])?;
    let weight_b = match (pct_a, pct_b) {
        (Some(a), Some(b)) if a + b > 1e-6 => b / (a + b),
        (Some(a), None) => 1.0 - a,
        (None, Some(b)) => b,
        _ => 0.5,
    };
    Some(to_hex(mix_rgb(rgb_a, rgb_b, weight_b)))
}

fn inline_iso_class_styles(svg: &str, pal: &IsoPalette) -> String {
    let mut out = svg.to_owned();
    let class_pairs = [
        ("class=\"iso-top\"", format!("fill=\"{}\" stroke=\"{}\"", pal.top, pal.edge)),
        ("class=\"iso-left\"", format!("fill=\"{}\" stroke=\"{}\"", pal.left, pal.edge)),
        ("class=\"iso-right\"", format!("fill=\"{}\" stroke=\"{}\"", pal.right, pal.edge)),
        ("class=\"iso-edge\"", format!("fill=\"none\" stroke=\"{}\"", pal.edge)),
        ("class=\"iso-etch\"", format!("fill=\"none\" stroke=\"{}\"", pal.etch)),
        ("class=\"iso-accent-top\"", format!("fill=\"{}\" stroke=\"{}\"", pal.accent_top, pal.accent_edge)),
        ("class=\"iso-accent-left\"", format!("fill=\"{}\" stroke=\"{}\"", pal.accent_left, pal.accent_edge)),
        ("class=\"iso-accent-right\"", format!("fill=\"{}\" stroke=\"{}\"", pal.accent_right, pal.accent_edge)),
        ("class=\"iso-accent\"", format!("fill=\"{}\" stroke=\"{}\"", pal.accent_edge, pal.accent_edge)),
    ];
    for (pat, rep) in class_pairs {
        if out.contains(pat) {
            out = out.replace(pat, &rep);
        }
    }
    out
}

/// Declarative isometric technical drawing specification (JSON-serializable for MCP & CLI).
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsoSpec {
    #[serde(default = "default_width")]
    pub width: f64,
    #[serde(default = "default_pad")]
    pub pad: f64,
    #[serde(default = "default_stroke_width")]
    pub stroke_width: f64,
    #[serde(default)]
    pub frame_name: Option<String>,
    #[serde(default)]
    pub palette: Option<IsoPaletteOverrides>,
    #[serde(default)]
    pub connectors: Vec<IsoConnector>,
    #[serde(default)]
    pub parts: Vec<IsoPart>,
    #[serde(default)]
    pub details: Vec<IsoDetail>,
    #[serde(default)]
    pub labels: Vec<IsoLabel>,
}

fn default_width() -> f64 {
    720.0
}
fn default_pad() -> f64 {
    48.0
}
fn default_stroke_width() -> f64 {
    1.25
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum IsoPart {
    Slab {
        #[serde(default)]
        name: Option<String>,
        x: f64,
        y: f64,
        z: f64,
        w: f64,
        d: f64,
        h: f64,
        #[serde(default)]
        r: f64,
        #[serde(default)]
        accent: bool,
    },
    Cylinder {
        #[serde(default)]
        name: Option<String>,
        x: f64,
        y: f64,
        z: f64,
        radius: f64,
        h: f64,
        #[serde(default)]
        accent: bool,
    },
    OpenBox {
        #[serde(default)]
        name: Option<String>,
        x: f64,
        y: f64,
        z: f64,
        w: f64,
        d: f64,
        h: f64,
        #[serde(default = "default_wall")]
        wall: f64,
        #[serde(default = "default_wall")]
        floor: f64,
        #[serde(default)]
        accent: bool,
        #[serde(default)]
        contents: Vec<IsoPart>,
    },
    Rising {
        #[serde(default)]
        name: Option<String>,
        x: f64,
        y: f64,
        z: f64,
        w: f64,
        d: f64,
        h: f64,
        #[serde(default)]
        sink: f64,
        #[serde(default)]
        accent: bool,
    },
    Extrude {
        #[serde(default)]
        name: Option<String>,
        points: Vec<[f64; 2]>,
        z: f64,
        h: f64,
        #[serde(default)]
        accent: bool,
    },
}

fn default_wall() -> f64 {
    4.0
}

#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum IsoDetail {
    Face {
        #[serde(default)]
        name: Option<String>,
        corners: Vec<[f64; 3]>,
        #[serde(default = "default_etch")]
        role: String,
        #[serde(default)]
        stroke_role: Option<String>,
    },
    Quad {
        #[serde(default)]
        name: Option<String>,
        x: f64,
        y: f64,
        w: f64,
        d: f64,
        z: f64,
        #[serde(default = "default_etch")]
        role: String,
        #[serde(default)]
        stroke_role: Option<String>,
    },
    Seg {
        #[serde(default)]
        name: Option<String>,
        from: [f64; 3],
        to: [f64; 3],
        #[serde(default = "default_etch")]
        role: String,
    },
    Ring {
        #[serde(default)]
        name: Option<String>,
        #[serde(default = "default_top")]
        plane: String,
        center: [f64; 3],
        radius: f64,
        #[serde(default = "default_etch")]
        role: String,
        #[serde(default)]
        fill_role: Option<String>,
    },
}

fn default_etch() -> String {
    "etch".into()
}
fn default_top() -> String {
    "top".into()
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsoConnector {
    #[serde(default)]
    pub name: Option<String>,
    pub points: Vec<[f64; 3]>,
    #[serde(default = "default_etch")]
    pub role: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IsoLabel {
    pub anchor: [f64; 3],
    pub to: [f64; 3],
    pub title: String,
    #[serde(default)]
    pub value: Option<String>,
    #[serde(default)]
    pub accent: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct WorldBox {
    pub x0: f64,
    pub y0: f64,
    pub z0: f64,
    pub x1: f64,
    pub y1: f64,
    pub z1: f64,
}

impl WorldBox {
    fn from_origin_size(x: f64, y: f64, z: f64, w: f64, d: f64, h: f64) -> Self {
        Self {
            x0: x,
            y0: y,
            z0: z,
            x1: x + w.max(0.0),
            y1: y + d.max(0.0),
            z1: z + h.max(0.0),
        }
    }

    fn corners(self) -> [[f64; 3]; 8] {
        [
            [self.x0, self.y0, self.z0],
            [self.x1, self.y0, self.z0],
            [self.x0, self.y1, self.z0],
            [self.x1, self.y1, self.z0],
            [self.x0, self.y0, self.z1],
            [self.x1, self.y0, self.z1],
            [self.x0, self.y1, self.z1],
            [self.x1, self.y1, self.z1],
        ]
    }
}

/// Isometric projection calibrated by `fit()`.
#[derive(Clone, Copy, Debug)]
pub struct IsoProjection {
    pub scale: f64,
    pub origin: [f64; 2],
    pub width: f64,
    pub height: f64,
}

impl IsoProjection {
    /// Raw unit projection before scale & origin: +x lower-right, +y lower-left, +z straight up.
    #[inline]
    pub fn raw(x: f64, y: f64, z: f64) -> [f64; 2] {
        [(x - y) * COS30, (x + y) * SIN30 - z]
    }

    #[inline]
    pub fn iso(&self, x: f64, y: f64, z: f64) -> [f64; 2] {
        let [rx, ry] = Self::raw(x, y, z);
        [self.origin[0] + rx * self.scale, self.origin[1] + ry * self.scale]
    }

    /// Computes scale, origin, and exact viewBox size from all world points plus padding.
    pub fn fit_points(points: &[[f64; 3]], width: f64, pad: f64, extra_top: f64) -> Self {
        let width = width.clamp(120.0, 4096.0);
        let pad = pad.clamp(8.0, width * 0.25);
        if points.is_empty() {
            return Self {
                scale: 1.0,
                origin: [width * 0.5, width * 0.5],
                width,
                height: width,
            };
        }
        let mut min_x = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for &[x, y, z] in points {
            let [rx, ry] = Self::raw(x, y, z);
            min_x = min_x.min(rx);
            max_x = max_x.max(rx);
            min_y = min_y.min(ry);
            max_y = max_y.max(ry);
        }
        let span_x = (max_x - min_x).max(1.0);
        let span_y = (max_y - min_y).max(1.0);
        let scale = (width - pad * 2.0).max(32.0) / span_x;
        let height = (span_y * scale + pad * 2.0 + extra_top).ceil().max(120.0);
        let origin = [pad - min_x * scale, pad + extra_top - min_y * scale];
        Self {
            scale,
            origin,
            width: width.ceil(),
            height,
        }
    }
}

fn part_world_box(part: &IsoPart) -> WorldBox {
    match part {
        IsoPart::Slab { x, y, z, w, d, h, .. }
        | IsoPart::OpenBox { x, y, z, w, d, h, .. }
        | IsoPart::Rising { x, y, z, w, d, h, .. } => WorldBox::from_origin_size(*x, *y, *z, *w, *d, *h),
        IsoPart::Cylinder { x, y, z, radius, h, .. } => {
            let r = radius.abs();
            WorldBox {
                x0: *x - r,
                y0: *y - r,
                z0: *z,
                x1: *x + r,
                y1: *y + r,
                z1: *z + h.max(0.0),
            }
        }
        IsoPart::Extrude { points, z, h, .. } => {
            if points.is_empty() {
                return WorldBox::from_origin_size(0.0, 0.0, *z, 1.0, 1.0, *h);
            }
            let mut x0 = f64::INFINITY;
            let mut y0 = f64::INFINITY;
            let mut x1 = f64::NEG_INFINITY;
            let mut y1 = f64::NEG_INFINITY;
            for &[px, py] in points {
                x0 = x0.min(px);
                y0 = y0.min(py);
                x1 = x1.max(px);
                y1 = y1.max(py);
            }
            WorldBox {
                x0,
                y0,
                z0: *z,
                x1,
                y1,
                z1: *z + h.max(0.0),
            }
        }
    }
}

/// Topological back-to-front painter's order for isometric solids.
pub fn depth_sort_indices(boxes: &[WorldBox]) -> Vec<usize> {
    let n = boxes.len();
    if n <= 1 {
        return (0..n).collect();
    }
    const EPS: f64 = 1e-4;
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indeg: Vec<usize> = vec![0; n];
    for i in 0..n {
        for j in 0..n {
            if i == j {
                continue;
            }
            let a = boxes[i];
            let b = boxes[j];
            // Solid `a` must paint BEFORE `b` when `a` sits strictly behind `b` along x, y, or z
            // while overlapping in the other axes.
            let a_behind = a.x1 <= b.x0 + EPS || a.y1 <= b.y0 + EPS || a.z1 <= b.z0 + EPS;
            let b_behind = b.x1 <= a.x0 + EPS || b.y1 <= a.y0 + EPS || b.z1 <= a.z0 + EPS;
            if a_behind && !b_behind {
                adj[i].push(j);
                indeg[j] += 1;
            }
        }
    }
    let key = |i: usize| -> f64 {
        let b = boxes[i];
        (b.x0 + b.x1) + (b.y0 + b.y1) + (b.z0 + b.z1)
    };
    let mut ready: Vec<usize> = (0..n).filter(|&i| indeg[i] == 0).collect();
    let mut order = Vec::with_capacity(n);
    while !ready.is_empty() {
        ready.sort_by(|&a, &b| key(a).total_cmp(&key(b)).then_with(|| a.cmp(&b)));
        let u = ready.remove(0);
        order.push(u);
        for &v in &adj[u] {
            indeg[v] -= 1;
            if indeg[v] == 0 {
                ready.push(v);
            }
        }
    }
    if order.len() < n {
        let mut rest: Vec<usize> = (0..n).filter(|i| !order.contains(i)).collect();
        rest.sort_by(|&a, &b| key(a).total_cmp(&key(b)));
        order.extend(rest);
    }
    order
}

/// One projected 2D vector primitive ready for SVG serialization and Atomic `Scene` materialization.
#[derive(Clone, Debug)]
struct DrawnShape {
    name: String,
    path: BezPath,
    fill: String,
    stroke: Option<StrokeSpec>,
}

fn poly_path(pts: &[[f64; 2]], close: bool) -> BezPath {
    let mut bp = BezPath::new();
    if let Some(&[x0, y0]) = pts.first() {
        bp.move_to((x0, y0));
        for &[x, y] in &pts[1..] {
            bp.line_to((x, y));
        }
        if close {
            bp.close_path();
        }
    }
    bp
}

fn rounded_rect_world_points(x: f64, y: f64, w: f64, d: f64, r: f64) -> Vec<[f64; 2]> {
    let r = r.max(0.0).min(w.min(d) * 0.45);
    if r <= 1e-4 {
        return vec![[x, y], [x + w, y], [x + w, y + d], [x, y + d]];
    }
    const SEG: usize = 6;
    let corners = [
        (x + w - r, y + r, -PI * 0.5, 0.0),
        (x + w - r, y + d - r, 0.0, PI * 0.5),
        (x + r, y + d - r, PI * 0.5, PI),
        (x + r, y + r, PI, PI * 1.5),
    ];
    let mut pts = Vec::with_capacity(corners.len() * (SEG + 1));
    for (cx, cy, a0, a1) in corners {
        for s in 0..=SEG {
            let a = a0 + (a1 - a0) * (s as f64 / SEG as f64);
            pts.push([cx + r * a.cos(), cy + r * a.sin()]);
        }
    }
    pts
}

fn emit_slab(
    out: &mut Vec<DrawnShape>,
    proj: &IsoProjection,
    pal: &IsoPalette,
    sw: f64,
    label: &str,
    x: f64,
    y: f64,
    z: f64,
    w: f64,
    d: f64,
    h: f64,
    r: f64,
    accent: bool,
) {
    let (top_c, left_c, right_c, edge_c) = if accent {
        (&pal.accent_top, &pal.accent_left, &pal.accent_right, &pal.accent_edge)
    } else {
        (&pal.top, &pal.left, &pal.right, &pal.edge)
    };
    if r > 1e-4 {
        let r = r.min(w.min(d) * 0.45);
        const ARC_SEGS: usize = 8;
        let sample_arc = |cx: f64, cy: f64, a0: f64, a1: f64, out_pts: &mut Vec<[f64; 2]>| {
            for s in 0..=ARC_SEGS {
                let a = a0 + (a1 - a0) * (s as f64 / ARC_SEGS as f64);
                out_pts.push([cx + r * a.cos(), cy + r * a.sin()]);
            }
        };
        // Smooth left wall: left silhouette tangent (135°) -> +y wall -> front crease (45°).
        let mut left_curve = Vec::with_capacity((ARC_SEGS + 1) * 2);
        sample_arc(x + r, y + d - r, PI * 0.75, PI * 0.5, &mut left_curve);
        sample_arc(x + w - r, y + d - r, PI * 0.5, PI * 0.25, &mut left_curve);
        let mut left_wall = Vec::with_capacity(left_curve.len() * 2);
        for &[px, py] in &left_curve {
            left_wall.push(proj.iso(px, py, z));
        }
        for &[px, py] in left_curve.iter().rev() {
            left_wall.push(proj.iso(px, py, z + h));
        }
        out.push(DrawnShape {
            name: format!("{label} · Left"),
            path: poly_path(&left_wall, true),
            fill: left_c.clone(),
            stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
        });

        // Smooth right wall: front crease (45°) -> +x wall -> right silhouette tangent (-45°).
        let mut right_curve = Vec::with_capacity((ARC_SEGS + 1) * 2);
        sample_arc(x + w - r, y + d - r, PI * 0.25, 0.0, &mut right_curve);
        sample_arc(x + w - r, y + r, 0.0, -PI * 0.25, &mut right_curve);
        let mut right_wall = Vec::with_capacity(right_curve.len() * 2);
        for &[px, py] in &right_curve {
            right_wall.push(proj.iso(px, py, z));
        }
        for &[px, py] in right_curve.iter().rev() {
            right_wall.push(proj.iso(px, py, z + h));
        }
        out.push(DrawnShape {
            name: format!("{label} · Right"),
            path: poly_path(&right_wall, true),
            fill: right_c.clone(),
            stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
        });

        // Smooth rounded top face.
        let footprint = rounded_rect_world_points(x, y, w, d, r);
        let top_pts: Vec<[f64; 2]> = footprint
            .iter()
            .map(|&[px, py]| proj.iso(px, py, z + h))
            .collect();
        out.push(DrawnShape {
            name: format!("{label} · Top"),
            path: poly_path(&top_pts, true),
            fill: top_c.clone(),
            stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
        });
        return;
    }
    // Left face (+y): y = y + d, x from x..x+w
    let left_pts = [
        proj.iso(x, y + d, z),
        proj.iso(x + w, y + d, z),
        proj.iso(x + w, y + d, z + h),
        proj.iso(x, y + d, z + h),
    ];
    out.push(DrawnShape {
        name: format!("{label} · Left"),
        path: poly_path(&left_pts, true),
        fill: left_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
    // Right face (+x): x = x + w, y from y..y+d
    let right_pts = [
        proj.iso(x + w, y, z),
        proj.iso(x + w, y + d, z),
        proj.iso(x + w, y + d, z + h),
        proj.iso(x + w, y, z + h),
    ];
    out.push(DrawnShape {
        name: format!("{label} · Right"),
        path: poly_path(&right_pts, true),
        fill: right_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
    // Top face (+z)
    let top_pts = [
        proj.iso(x, y, z + h),
        proj.iso(x + w, y, z + h),
        proj.iso(x + w, y + d, z + h),
        proj.iso(x, y + d, z + h),
    ];
    out.push(DrawnShape {
        name: format!("{label} · Top"),
        path: poly_path(&top_pts, true),
        fill: top_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
}

fn emit_extrude(
    out: &mut Vec<DrawnShape>,
    proj: &IsoProjection,
    pal: &IsoPalette,
    sw: f64,
    label: &str,
    points: &[[f64; 2]],
    z: f64,
    h: f64,
    accent: bool,
) {
    if points.len() < 3 {
        return;
    }
    let (top_c, left_c, right_c, edge_c) = if accent {
        (&pal.accent_top, &pal.accent_left, &pal.accent_right, &pal.accent_edge)
    } else {
        (&pal.top, &pal.left, &pal.right, &pal.edge)
    };
    // Ensure consistent winding (CCW in world xy so outward normal points outside).
    let mut area2 = 0.0;
    for i in 0..points.len() {
        let a = points[i];
        let b = points[(i + 1) % points.len()];
        area2 += a[0] * b[1] - b[0] * a[1];
    }
    let ordered: Vec<[f64; 2]> = if area2 < 0.0 {
        points.iter().copied().rev().collect()
    } else {
        points.to_vec()
    };
    // Draw only viewer-facing side quads (outward normal nx + ny > 0).
    let mut side_quads: Vec<(f64, Vec<[f64; 2]>, &String)> = Vec::new();
    for i in 0..ordered.len() {
        let a = ordered[i];
        let b = ordered[(i + 1) % ordered.len()];
        let dx = b[0] - a[0];
        let dy = b[1] - a[1];
        // Outward normal for CCW polygon in +x/+y plane is (dy, -dx).
        let nx = dy;
        let ny = -dx;
        if nx + ny > 1e-6 {
            let role_col = if nx >= ny { right_c } else { left_c };
            let depth = (a[0] + b[0]) * 0.5 + (a[1] + b[1]) * 0.5;
            let quad = vec![
                proj.iso(a[0], a[1], z),
                proj.iso(b[0], b[1], z),
                proj.iso(b[0], b[1], z + h),
                proj.iso(a[0], a[1], z + h),
            ];
            side_quads.push((depth, quad, role_col));
        }
    }
    side_quads.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (idx, (_, quad, fill_col)) in side_quads.into_iter().enumerate() {
        out.push(DrawnShape {
            name: format!("{label} · Side {idx}"),
            path: poly_path(&quad, true),
            fill: fill_col.clone(),
            stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
        });
    }
    let top_pts: Vec<[f64; 2]> = ordered.iter().map(|&[px, py]| proj.iso(px, py, z + h)).collect();
    out.push(DrawnShape {
        name: format!("{label} · Top"),
        path: poly_path(&top_pts, true),
        fill: top_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
}

fn emit_cylinder(
    out: &mut Vec<DrawnShape>,
    proj: &IsoProjection,
    pal: &IsoPalette,
    sw: f64,
    label: &str,
    cx: f64,
    cy: f64,
    z: f64,
    radius: f64,
    h: f64,
    accent: bool,
) {
    let r = radius.abs().max(0.5);
    let (top_c, left_c, right_c, edge_c) = if accent {
        (&pal.accent_top, &pal.accent_left, &pal.accent_right, &pal.accent_edge)
    } else {
        (&pal.top, &pal.left, &pal.right, &pal.edge)
    };
    // Viewer looks from (+1, +1) -> front half of cylinder spans angles [-45°, +135°] in world xy.
    const HALF_SEGS: usize = 18;
    let a_start = -PI * 0.25;
    let a_mid = PI * 0.25;
    let a_end = PI * 0.75;
    // Right half (-45° .. +45°, faces +x)
    let mut right_poly = Vec::with_capacity(HALF_SEGS * 2 + 2);
    for i in 0..=HALF_SEGS {
        let a = a_start + (a_mid - a_start) * (i as f64 / HALF_SEGS as f64);
        right_poly.push(proj.iso(cx + r * a.cos(), cy + r * a.sin(), z));
    }
    for i in (0..=HALF_SEGS).rev() {
        let a = a_start + (a_mid - a_start) * (i as f64 / HALF_SEGS as f64);
        right_poly.push(proj.iso(cx + r * a.cos(), cy + r * a.sin(), z + h));
    }
    out.push(DrawnShape {
        name: format!("{label} · Wall Right"),
        path: poly_path(&right_poly, true),
        fill: right_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
    // Left half (+45° .. +135°, faces +y)
    let mut left_poly = Vec::with_capacity(HALF_SEGS * 2 + 2);
    for i in 0..=HALF_SEGS {
        let a = a_mid + (a_end - a_mid) * (i as f64 / HALF_SEGS as f64);
        left_poly.push(proj.iso(cx + r * a.cos(), cy + r * a.sin(), z));
    }
    for i in (0..=HALF_SEGS).rev() {
        let a = a_mid + (a_end - a_mid) * (i as f64 / HALF_SEGS as f64);
        left_poly.push(proj.iso(cx + r * a.cos(), cy + r * a.sin(), z + h));
    }
    out.push(DrawnShape {
        name: format!("{label} · Wall Left"),
        path: poly_path(&left_poly, true),
        fill: left_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
    // Full top ellipse
    const FULL_SEGS: usize = 36;
    let top_pts: Vec<[f64; 2]> = (0..FULL_SEGS)
        .map(|i| {
            let a = (i as f64 / FULL_SEGS as f64) * 2.0 * PI;
            proj.iso(cx + r * a.cos(), cy + r * a.sin(), z + h)
        })
        .collect();
    out.push(DrawnShape {
        name: format!("{label} · Top"),
        path: poly_path(&top_pts, true),
        fill: top_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
}

fn emit_open_box(
    out: &mut Vec<DrawnShape>,
    proj: &IsoProjection,
    pal: &IsoPalette,
    sw: f64,
    label: &str,
    x: f64,
    y: f64,
    z: f64,
    w: f64,
    d: f64,
    h: f64,
    wall: f64,
    floor: f64,
    accent: bool,
    contents: &[IsoPart],
) {
    let wall = wall.max(1.0).min(w.min(d) * 0.25);
    let floor = floor.max(1.0).min(h * 0.5);
    let (top_c, left_c, right_c, edge_c) = if accent {
        (&pal.accent_top, &pal.accent_left, &pal.accent_right, &pal.accent_edge)
    } else {
        (&pal.top, &pal.left, &pal.right, &pal.edge)
    };
    let ix0 = x + wall;
    let iy0 = y + wall;
    let ix1 = x + w - wall;
    let iy1 = y + d - wall;
    let iz0 = z + floor;
    let z1 = z + h;

    // 1. Back walls (far -x wall faces +x -> right_c; far -y wall faces +y -> left_c) + inner floor.
    let inner_floor = [
        proj.iso(ix0, iy0, iz0),
        proj.iso(ix1, iy0, iz0),
        proj.iso(ix1, iy1, iz0),
        proj.iso(ix0, iy1, iz0),
    ];
    out.push(DrawnShape {
        name: format!("{label} · Floor"),
        path: poly_path(&inner_floor, true),
        fill: left_c.clone(),
        stroke: Some(StrokeSpec { color: pal.etch.clone(), width: sw }),
    });
    let back_x_wall = [
        proj.iso(ix0, iy0, iz0),
        proj.iso(ix0, iy1, iz0),
        proj.iso(ix0, iy1, z1),
        proj.iso(ix0, iy0, z1),
    ];
    out.push(DrawnShape {
        name: format!("{label} · Inner Right Wall"),
        path: poly_path(&back_x_wall, true),
        fill: right_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
    let back_y_wall = [
        proj.iso(ix0, iy0, iz0),
        proj.iso(ix1, iy0, iz0),
        proj.iso(ix1, iy0, z1),
        proj.iso(ix0, iy0, z1),
    ];
    out.push(DrawnShape {
        name: format!("{label} · Inner Left Wall"),
        path: poly_path(&back_y_wall, true),
        fill: left_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });

    // 2. Depth-sorted interior contents painted inside the cavity before front walls cover them.
    if !contents.is_empty() {
        let boxes: Vec<WorldBox> = contents.iter().map(part_world_box).collect();
        for idx in depth_sort_indices(&boxes) {
            emit_part(out, proj, pal, sw, &contents[idx], idx);
        }
    }

    // 3. Outer front-left (+y) & front-right (+x) enclosure faces.
    let outer_left = [
        proj.iso(x, y + d, z),
        proj.iso(x + w, y + d, z),
        proj.iso(x + w, y + d, z1),
        proj.iso(x, y + d, z1),
    ];
    out.push(DrawnShape {
        name: format!("{label} · Outer Left"),
        path: poly_path(&outer_left, true),
        fill: left_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });
    let outer_right = [
        proj.iso(x + w, y, z),
        proj.iso(x + w, y + d, z),
        proj.iso(x + w, y + d, z1),
        proj.iso(x + w, y, z1),
    ];
    out.push(DrawnShape {
        name: format!("{label} · Outer Right"),
        path: poly_path(&outer_right, true),
        fill: right_c.clone(),
        stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
    });

    // 4. Top rim frame (4 mitred rim strips around opening so contents remain cleanly visible).
    let rim_strips = [
        (
            "Rim Back-Y",
            [
                proj.iso(x, y, z1),
                proj.iso(x + w, y, z1),
                proj.iso(ix1, iy0, z1),
                proj.iso(ix0, iy0, z1),
            ],
        ),
        (
            "Rim Back-X",
            [
                proj.iso(x, y, z1),
                proj.iso(ix0, iy0, z1),
                proj.iso(ix0, iy1, z1),
                proj.iso(x, y + d, z1),
            ],
        ),
        (
            "Rim Front-Y",
            [
                proj.iso(ix0, iy1, z1),
                proj.iso(ix1, iy1, z1),
                proj.iso(x + w, y + d, z1),
                proj.iso(x, y + d, z1),
            ],
        ),
        (
            "Rim Front-X",
            [
                proj.iso(ix1, iy0, z1),
                proj.iso(x + w, y, z1),
                proj.iso(x + w, y + d, z1),
                proj.iso(ix1, iy1, z1),
            ],
        ),
    ];
    for (rname, rpts) in rim_strips {
        out.push(DrawnShape {
            name: format!("{label} · {rname}"),
            path: poly_path(&rpts, true),
            fill: top_c.clone(),
            stroke: Some(StrokeSpec { color: edge_c.clone(), width: sw }),
        });
    }
}

fn emit_part(
    out: &mut Vec<DrawnShape>,
    proj: &IsoProjection,
    pal: &IsoPalette,
    sw: f64,
    part: &IsoPart,
    index: usize,
) {
    match part {
        IsoPart::Slab { name, x, y, z, w, d, h, r, accent } => {
            let lbl = name.as_deref().unwrap_or("Slab");
            emit_slab(out, proj, pal, sw, &format!("{lbl} {}", index + 1), *x, *y, *z, *w, *d, *h, *r, *accent);
        }
        IsoPart::Cylinder { name, x, y, z, radius, h, accent } => {
            let lbl = name.as_deref().unwrap_or("Cylinder");
            emit_cylinder(out, proj, pal, sw, &format!("{lbl} {}", index + 1), *x, *y, *z, *radius, *h, *accent);
        }
        IsoPart::OpenBox { name, x, y, z, w, d, h, wall, floor, accent, contents } => {
            let lbl = name.as_deref().unwrap_or("Enclosure");
            emit_open_box(out, proj, pal, sw, lbl, *x, *y, *z, *w, *d, *h, *wall, *floor, *accent, contents);
        }
        IsoPart::Rising { name, x, y, z, w, d, h, sink, accent } => {
            let lbl = name.as_deref().unwrap_or("Module");
            let sunk = sink.clamp(0.0, 1.0);
            let visible_h = (*h) * (1.0 - sunk);
            if visible_h <= 0.25 {
                // Flush slot outline when fully sunk.
                let slot = [
                    proj.iso(*x, *y, *z),
                    proj.iso(*x + *w, *y, *z),
                    proj.iso(*x + *w, *y + *d, *z),
                    proj.iso(*x, *y + *d, *z),
                ];
                out.push(DrawnShape {
                    name: format!("{lbl} · Slot"),
                    path: poly_path(&slot, true),
                    fill: String::new(),
                    stroke: Some(StrokeSpec {
                        color: if *accent { pal.accent_edge.clone() } else { pal.etch.clone() },
                        width: sw,
                    }),
                });
            } else {
                emit_slab(out, proj, pal, sw, lbl, *x, *y, *z, *w, *d, visible_h, 0.0, *accent);
            }
        }
        IsoPart::Extrude { name, points, z, h, accent } => {
            let lbl = name.as_deref().unwrap_or("Extrusion");
            emit_extrude(out, proj, pal, sw, lbl, points, *z, *h, *accent);
        }
    }
}

fn emit_detail(
    out: &mut Vec<DrawnShape>,
    proj: &IsoProjection,
    pal: &IsoPalette,
    sw: f64,
    detail: &IsoDetail,
) {
    match detail {
        IsoDetail::Face { name, corners, role, stroke_role } => {
            if corners.len() < 3 {
                return;
            }
            let pts: Vec<[f64; 2]> = corners.iter().map(|&[x, y, z]| proj.iso(x, y, z)).collect();
            let fill = pal.role_hex(role).to_owned();
            let stroke_col = stroke_role
                .as_deref()
                .map(|r| pal.role_hex(r).to_owned())
                .unwrap_or_else(|| pal.etch.clone());
            out.push(DrawnShape {
                name: name.clone().unwrap_or_else(|| "Detail Face".into()),
                path: poly_path(&pts, true),
                fill,
                stroke: Some(StrokeSpec { color: stroke_col, width: sw }),
            });
        }
        IsoDetail::Quad { name, x, y, w, d, z, role, stroke_role } => {
            let pts = [
                proj.iso(*x, *y, *z),
                proj.iso(*x + *w, *y, *z),
                proj.iso(*x + *w, *y + *d, *z),
                proj.iso(*x, *y + *d, *z),
            ];
            let fill = pal.role_hex(role).to_owned();
            let stroke_col = stroke_role
                .as_deref()
                .map(|r| pal.role_hex(r).to_owned())
                .unwrap_or_else(|| pal.etch.clone());
            out.push(DrawnShape {
                name: name.clone().unwrap_or_else(|| "Detail Quad".into()),
                path: poly_path(&pts, true),
                fill,
                stroke: Some(StrokeSpec { color: stroke_col, width: sw }),
            });
        }
        IsoDetail::Seg { name, from, to, role } => {
            let pts = [
                proj.iso(from[0], from[1], from[2]),
                proj.iso(to[0], to[1], to[2]),
            ];
            out.push(DrawnShape {
                name: name.clone().unwrap_or_else(|| "Detail Line".into()),
                path: poly_path(&pts, false),
                fill: String::new(),
                stroke: Some(StrokeSpec {
                    color: pal.role_hex(role).to_owned(),
                    width: sw,
                }),
            });
        }
        IsoDetail::Ring { name, plane, center, radius, role, fill_role } => {
            const SEGS: usize = 28;
            let [cx, cy, cz] = *center;
            let r = radius.abs().max(0.5);
            let pts: Vec<[f64; 2]> = (0..SEGS)
                .map(|i| {
                    let a = (i as f64 / SEGS as f64) * 2.0 * PI;
                    let (ca, sa) = (r * a.cos(), r * a.sin());
                    match plane.trim().to_ascii_lowercase().as_str() {
                        "left" => proj.iso(cx + ca, cy, cz + sa),
                        "right" => proj.iso(cx, cy + ca, cz + sa),
                        _ => proj.iso(cx + ca, cy + sa, cz),
                    }
                })
                .collect();
            out.push(DrawnShape {
                name: name.clone().unwrap_or_else(|| "Detail Ring".into()),
                path: poly_path(&pts, true),
                fill: fill_role
                    .as_deref()
                    .map(|fr| pal.role_hex(fr).to_owned())
                    .unwrap_or_default(),
                stroke: Some(StrokeSpec {
                    color: pal.role_hex(role).to_owned(),
                    width: sw,
                }),
            });
        }
    }
}

fn collect_spec_points(spec: &IsoSpec) -> Vec<[f64; 3]> {
    let mut pts = Vec::new();
    for p in &spec.parts {
        pts.extend(part_world_box(p).corners());
    }
    for c in &spec.connectors {
        pts.extend(c.points.iter().copied());
    }
    for d in &spec.details {
        match d {
            IsoDetail::Face { corners, .. } => pts.extend(corners.iter().copied()),
            IsoDetail::Quad { x, y, w, d, z, .. } => {
                pts.push([*x, *y, *z]);
                pts.push([*x + *w, *y + *d, *z]);
            }
            IsoDetail::Seg { from, to, .. } => {
                pts.push(*from);
                pts.push(*to);
            }
            IsoDetail::Ring { center, radius, .. } => {
                let [cx, cy, cz] = *center;
                let r = radius.abs();
                pts.push([cx - r, cy - r, cz - r]);
                pts.push([cx + r, cy + r, cz + r]);
            }
        }
    }
    for l in &spec.labels {
        pts.push(l.anchor);
        pts.push(l.to);
    }
    pts
}

/// Output of materializing an isometric drawing into an Atomic `Scene`.
#[derive(Clone, Debug)]
pub struct MaterializedIso {
    pub frame_id: Id,
    pub node_ids: Vec<Id>,
    pub palette: IsoPalette,
    pub width: f64,
    pub height: f64,
    pub svg: String,
}

/// Generates a declarative isometric technical drawing directly as native Atomic nodes inside
/// `target_frame` (or a newly created Frame) and returns both the materialized node IDs and a
/// standalone token-mapped SVG string.
pub fn materialize_spec(
    scene: &mut Scene,
    pack: &StylePack,
    spec: &IsoSpec,
    target_frame: Option<Id>,
    offset: [f64; 2],
) -> Result<MaterializedIso, String> {
    let pal = IsoPalette::from_pack(pack, spec.palette.as_ref());
    let pts = collect_spec_points(spec);
    if pts.is_empty() {
        return Err("Isometric spec has no parts, details, connectors, or labels".into());
    }
    let extra_top = if spec.labels.is_empty() { 0.0 } else { 44.0 };
    let proj = IsoProjection::fit_points(&pts, spec.width, spec.pad, extra_top);
    let sw = spec.stroke_width.clamp(0.5, 6.0);

    let mut shapes: Vec<DrawnShape> = Vec::new();
    // 1. Connectors run underneath solids so solids cover their ends cleanly.
    for (idx, conn) in spec.connectors.iter().enumerate() {
        if conn.points.len() >= 2 {
            let spts: Vec<[f64; 2]> = conn
                .points
                .iter()
                .map(|&[x, y, z]| proj.iso(x, y, z))
                .collect();
            shapes.push(DrawnShape {
                name: conn.name.clone().unwrap_or_else(|| format!("Connector {}", idx + 1)),
                path: poly_path(&spts, false),
                fill: String::new(),
                stroke: Some(StrokeSpec {
                    color: pal.role_hex(&conn.role).to_owned(),
                    width: sw,
                }),
            });
        }
    }
    // 2. Depth-sorted solids.
    let boxes: Vec<WorldBox> = spec.parts.iter().map(part_world_box).collect();
    for idx in depth_sort_indices(&boxes) {
        emit_part(&mut shapes, &proj, &pal, sw, &spec.parts[idx], idx);
    }
    // 3. Face details.
    for det in &spec.details {
        emit_detail(&mut shapes, &proj, &pal, sw, det);
    }
    // 4. Leader lines + anchor rings for outside labels.
    for lbl in &spec.labels {
        let a = proj.iso(lbl.anchor[0], lbl.anchor[1], lbl.anchor[2]);
        let b = proj.iso(lbl.to[0], lbl.to[1], lbl.to[2]);
        let col = if lbl.accent { &pal.accent_edge } else { &pal.etch };
        shapes.push(DrawnShape {
            name: format!("Leader · {}", lbl.title),
            path: poly_path(&[a, b], false),
            fill: String::new(),
            stroke: Some(StrokeSpec { color: col.clone(), width: sw }),
        });
        // Small anchor ring (r = 3px screen)
        const RSEGS: usize = 16;
        let ring_pts: Vec<[f64; 2]> = (0..RSEGS)
            .map(|i| {
                let ang = (i as f64 / RSEGS as f64) * 2.0 * PI;
                [a[0] + 3.0 * ang.cos(), a[1] + 3.0 * ang.sin()]
            })
            .collect();
        shapes.push(DrawnShape {
            name: format!("Anchor · {}", lbl.title),
            path: poly_path(&ring_pts, true),
            fill: pal.surface.clone(),
            stroke: Some(StrokeSpec { color: col.clone(), width: sw }),
        });
    }

    // Build standalone CSS-token-mapped SVG representation as well.
    let svg = render_shapes_svg(&shapes, &spec.labels, &proj, &pal, sw);

    // Materialize into Atomic Scene (either into an existing frame or a freshly sized Frame).
    let (frame_id, base_x, base_y) = if let Some(fid) = target_frame {
        let fb = scene
            .nodes
            .get(fid)
            .ok_or("Target frame not found")?
            .bounds();
        (fid, fb.x0 + offset[0], fb.y0 + offset[1])
    } else {
        let mut frame = Node::new("Frame", offset[0], offset[1]);
        frame.frame_title = Some(
            spec.frame_name
                .clone()
                .unwrap_or_else(|| "Isometric Technical Drawing".into()),
        );
        frame.d = format!("M0 0H{}V{}H0Z", proj.width, proj.height);
        frame.fill = "surface".into();
        frame.clip_content = true;
        let fid = scene.add(frame);
        (fid, offset[0], offset[1])
    };

    let mut node_ids = Vec::with_capacity(shapes.len() + spec.labels.len() * 2);
    for sh in &shapes {
        let bb = kurbo::Shape::bounding_box(&sh.path);
        let local = kurbo::Affine::translate((-bb.x0, -bb.y0)) * sh.path.clone();
        let mut node = Node::new("Path", base_x + bb.x0, base_y + bb.y0);
        node.name = sh.name.clone();
        node.d = local.to_svg();
        node.fill = sh.fill.clone();
        node.stroke = sh.stroke.clone();
        node.parent = Some(frame_id);
        let id = scene.add(node);
        node_ids.push(id);
    }

    // Materialize crisp Atomic typography nodes for outside labels.
    let surface_rgb = parse_hex(&pal.surface).unwrap_or([24, 28, 34]);
    let accent_rgb = parse_hex(&pal.accent).unwrap_or([255, 206, 88]);
    let accent_text_ok = contrast_ratio(accent_rgb, surface_rgb) >= 4.5;
    for lbl in &spec.labels {
        let tip = proj.iso(lbl.to[0], lbl.to[1], lbl.to[2]);
        let mut text_str = lbl.title.clone();
        if let Some(val) = &lbl.value
            && !val.trim().is_empty()
        {
            text_str.push('\n');
            text_str.push_str(val.trim());
        }
        let text = crate::lettering::Text {
            content: text_str,
            role: "caption".into(),
            family: None,
            overrides: Some(crate::lettering::TextOverrides {
                size_px: Some(15.0),
                weight: Some(600.0),
                line_height: Some(1.3),
                ..Default::default()
            }),
        };
        if let Ok(d) = text.outline(pack) {
            let tbox = kurbo::BezPath::from_svg(&d)
                .map(|bp| kurbo::Shape::bounding_box(&bp))
                .unwrap_or(kurbo::Rect::new(0.0, 0.0, 120.0, 24.0));
            let lx = base_x + (tip[0] - 4.0).clamp(16.0, (proj.width - tbox.width() - 16.0).max(16.0));
            let ly = base_y + (tip[1] - tbox.height() - 8.0).clamp(12.0, (proj.height - tbox.height() - 12.0).max(12.0));
            let mut tn = Node::new("Text", lx, ly);
            tn.name = format!("Label · {}", lbl.title);
            tn.fill = if lbl.accent && accent_text_ok {
                "accent".into()
            } else {
                "ink".into()
            };
            tn.d = d;
            tn.text = Some(text);
            tn.parent = Some(frame_id);
            let id = scene.add(tn);
            node_ids.push(id);
        }
    }

    Ok(MaterializedIso {
        frame_id,
        node_ids,
        palette: pal,
        width: proj.width,
        height: proj.height,
        svg,
    })
}

fn render_shapes_svg(
    shapes: &[DrawnShape],
    labels: &[IsoLabel],
    proj: &IsoProjection,
    pal: &IsoPalette,
    sw: f64,
) -> String {
    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {} {}\" style=\"--iso-surface:{};--iso-ink:{};--iso-accent:{};\">\n",
        proj.width, proj.height, pal.surface, pal.ink, pal.accent
    );
    for sh in shapes {
        let fill = if sh.fill.is_empty() { "none" } else { sh.fill.as_str() };
        let stroke_attr = match &sh.stroke {
            Some(st) => format!(
                " stroke=\"{}\" stroke-width=\"{:.2}\" stroke-linejoin=\"round\" stroke-linecap=\"round\"",
                st.color, st.width
            ),
            None => String::new(),
        };
        svg.push_str(&format!(
            "  <path d=\"{}\" fill=\"{fill}\"{stroke_attr} />\n",
            sh.path.to_svg()
        ));
    }
    for lbl in labels {
        let tip = proj.iso(lbl.to[0], lbl.to[1], lbl.to[2]);
        let col = if lbl.accent { &pal.accent_edge } else { &pal.ink };
        let x = (tip[0] - 4.0).clamp(12.0, (proj.width - 140.0).max(12.0));
        let y = (tip[1] - 18.0).max(16.0);
        let esc_t = lbl.title.replace('&', "&amp;").replace('<', "&lt;");
        svg.push_str(&format!(
            "  <text x=\"{x:.1}\" y=\"{y:.1}\" fill=\"{col}\" font-family=\"Inter, system-ui, sans-serif\" font-size=\"12\" font-weight=\"600\">{esc_t}</text>\n"
        ));
        if let Some(val) = &lbl.value {
            let esc_v = val.replace('&', "&amp;").replace('<', "&lt;");
            svg.push_str(&format!(
                "  <text x=\"{x:.1}\" y=\"{:.1}\" fill=\"{}\" font-family=\"IBM Plex Mono, monospace\" font-size=\"11\">{esc_v}</text>\n",
                y + 14.0,
                pal.edge
            ));
        }
    }
    let _ = sw;
    svg.push_str("</svg>\n");
    svg
}

struct SvgTextElem {
    x: f64,
    y: f64,
    fill: Option<String>,
    size_px: f32,
    weight: f32,
    content: String,
}

fn read_xml_attr<'a>(attrs: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("{key}=\"");
    let pos = attrs.find(&needle)?;
    let rest = &attrs[pos + needle.len()..];
    let end = rest.find('"')?;
    Some(&rest[..end])
}

fn strip_inner_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .trim()
        .to_owned()
}

fn extract_svg_text_elements(svg: &str) -> (String, Vec<SvgTextElem>) {
    let mut stripped = String::with_capacity(svg.len());
    let mut elems = Vec::new();
    let mut rest = svg;
    while let Some(start) = rest.find("<text") {
        stripped.push_str(&rest[..start]);
        let after = &rest[start + 5..];
        let Some(gt) = after.find('>') else {
            stripped.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let attrs = &after[..gt];
        let body_and_rest = &after[gt + 1..];
        if attrs.ends_with('/') {
            rest = body_and_rest;
            continue;
        }
        let Some(close) = body_and_rest.find("</text>") else {
            stripped.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let inner = strip_inner_tags(&body_and_rest[..close]);
        if !inner.is_empty() {
            let x = read_xml_attr(attrs, "x")
                .and_then(|s| s.trim_end_matches("px").parse::<f64>().ok())
                .unwrap_or(0.0);
            let y = read_xml_attr(attrs, "y")
                .and_then(|s| s.trim_end_matches("px").parse::<f64>().ok())
                .unwrap_or(0.0);
            let size_px = read_xml_attr(attrs, "font-size")
                .and_then(|s| s.trim_end_matches("px").parse::<f32>().ok())
                .unwrap_or(13.0)
                .clamp(8.0, 96.0);
            let weight = read_xml_attr(attrs, "font-weight")
                .and_then(|s| match s.trim() {
                    "bold" => Some(700.0),
                    "normal" => Some(400.0),
                    other => other.parse::<f32>().ok(),
                })
                .unwrap_or(500.0);
            let fill = read_xml_attr(attrs, "fill")
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
                .map(str::to_owned);
            elems.push(SvgTextElem {
                x,
                y,
                fill,
                size_px,
                weight,
                content: inner,
            });
        }
        rest = &body_and_rest[close + 7..];
    }
    stripped.push_str(rest);
    (stripped, elems)
}

/// Imports an externally generated isometric SVG (e.g. from `isometric.js`), auto-mapping
/// `--iso-surface`, `--iso-ink`, `--iso-accent`, and `color-mix(...)` from `StylePack`.
pub fn materialize_svg(
    scene: &mut Scene,
    pack: &StylePack,
    raw_svg: &str,
    overrides: Option<&IsoPaletteOverrides>,
    target_frame: Option<Id>,
    frame_name: Option<&str>,
    offset: [f64; 2],
) -> Result<MaterializedIso, String> {
    let pal = IsoPalette::from_pack(pack, overrides);
    let resolved_svg = resolve_isometric_svg(raw_svg, &pal);
    let (vector_svg, text_elems) = extract_svg_text_elements(&resolved_svg);
    let (mut ids, _) = scene.import_figma_or_svg(&vector_svg, Some(&pack.palette), false)?;
    if ids.is_empty() {
        return Err("Isometric SVG produced no vector layers".into());
    }
    let mut union = ids
        .iter()
        .filter_map(|&id| scene.nodes.get(id).map(Node::bounds))
        .reduce(|a, b| a.union(b))
        .unwrap_or(kurbo::Rect::new(0.0, 0.0, 400.0, 300.0));
    for te in &text_elems {
        let est_w = (te.content.chars().count() as f64) * f64::from(te.size_px) * 0.62;
        let est_h = f64::from(te.size_px) * 1.2;
        union = union.union(kurbo::Rect::new(te.x, te.y - est_h, te.x + est_w, te.y));
    }
    let w = (union.width().max(1.0) + 48.0).ceil();
    let h = (union.height().max(1.0) + 48.0).ceil();

    let (frame_id, shift_x, shift_y) = if let Some(fid) = target_frame {
        let fb = scene
            .nodes
            .get(fid)
            .ok_or("Target frame not found")?
            .bounds();
        (fid, fb.x0 + offset[0] - union.x0 + 24.0, fb.y0 + offset[1] - union.y0 + 24.0)
    } else {
        let mut frame = Node::new("Frame", offset[0], offset[1]);
        frame.frame_title = Some(frame_name.unwrap_or("Isometric Technical Drawing").to_owned());
        frame.d = format!("M0 0H{w}V{h}H0Z");
        frame.fill = "surface".into();
        frame.clip_content = true;
        let fid = scene.add(frame);
        // Move the newly created frame behind the imported layers in paint order.
        if let Some(pos) = scene.order.iter().position(|&id| id == fid) {
            scene.order.remove(pos);
            let first_imported = scene
                .order
                .iter()
                .position(|id| ids.contains(id))
                .unwrap_or(scene.order.len());
            scene.order.insert(first_imported, fid);
        }
        (fid, offset[0] - union.x0 + 24.0, offset[1] - union.y0 + 24.0)
    };

    for &id in &ids {
        if let Some(n) = scene.nodes.get_mut(id) {
            n.x += shift_x;
            n.y += shift_y;
            n.parent = Some(frame_id);
        }
    }

    for te in text_elems {
        let text = crate::lettering::Text {
            content: te.content.clone(),
            role: "caption".into(),
            family: None,
            overrides: Some(crate::lettering::TextOverrides {
                size_px: Some(te.size_px),
                weight: Some(te.weight),
                line_height: Some(1.25),
                ..Default::default()
            }),
        };
        if let Ok(d) = text.outline(pack) {
            let mut tn = Node::new("Text", te.x + shift_x, te.y - f64::from(te.size_px) + shift_y);
            tn.name = format!("Label · {}", te.content.chars().take(40).collect::<String>());
            tn.fill = te.fill.unwrap_or_else(|| "ink".into());
            tn.d = d;
            tn.text = Some(text);
            tn.parent = Some(frame_id);
            ids.push(scene.add(tn));
        }
    }

    Ok(MaterializedIso {
        frame_id,
        node_ids: ids,
        palette: pal,
        width: w,
        height: h,
        svg: resolved_svg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_light_style_packs_map_iso_tokens_with_top_lightest() {
        let light = crate::pack::paper_daylight();
        let lp = IsoPalette::from_pack(&light, None);
        assert!(!lp.dark);
        assert_eq!(lp.surface, light.palette.surface);
        assert_eq!(lp.ink, light.palette.ink);
        assert_eq!(lp.accent, light.palette.accent);
        let l_top = srgb_luma(parse_hex(&lp.top).unwrap());
        let l_left = srgb_luma(parse_hex(&lp.left).unwrap());
        let l_right = srgb_luma(parse_hex(&lp.right).unwrap());
        assert!(l_top > l_left && l_left > l_right, "light mode must keep top > left > right");

        let dark = crate::pack::studio_slate();
        let dp = IsoPalette::from_pack(&dark, None);
        assert!(dp.dark);
        let d_top = srgb_luma(parse_hex(&dp.top).unwrap());
        let d_left = srgb_luma(parse_hex(&dp.left).unwrap());
        let d_right = srgb_luma(parse_hex(&dp.right).unwrap());
        assert!(
            d_top > d_left && d_left > d_right,
            "dark mode must invert face roles so top stays lightest ({d_top} > {d_left} > {d_right})"
        );
    }

    #[test]
    fn resolve_isometric_svg_maps_custom_properties_and_color_mix() {
        let pack = crate::pack::paper_daylight();
        let pal = IsoPalette::from_pack(&pack, None);
        let raw = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 100"><path d="M0 0H50V50H0Z" fill="color-mix(in srgb, var(--iso-surface), var(--iso-ink) 7%)" stroke="var(--iso-accent)"/></svg>"#;
        let out = resolve_isometric_svg(raw, &pal);
        assert!(!out.contains("var(--iso-"), "all --iso-* custom props must resolve: {out}");
        assert!(!out.contains("color-mix("), "color-mix must resolve to concrete hex: {out}");
        assert!(out.contains(&pal.right), "7% ink mix must match right role: {out}");
        assert!(out.contains(&pal.accent), "accent must map from style.json: {out}");
    }

    #[test]
    fn enclosure_cutaway_spec_materializes_sorts_and_renders_png() {
        let pack = crate::pack::studio_slate();
        let spec: IsoSpec = serde_json::from_value(json!({
            "width": 640,
            "pad": 44,
            "strokeWidth": 1.25,
            "frameName": "Server Enclosure Cutaway",
            "connectors": [
                { "name": "Power Bus", "points": [[120, 40, 0], [160, 40, 0], [160, 12, 0]], "role": "etch" }
            ],
            "parts": [
                {
                    "kind": "openBox",
                    "name": "Chassis",
                    "x": 0, "y": 0, "z": 0, "w": 120, "d": 80, "h": 42,
                    "wall": 4, "floor": 4,
                    "contents": [
                        { "kind": "rising", "name": "Drive 1", "x": 10, "y": 10, "z": 4, "w": 22, "d": 56, "h": 34, "sink": 0.0, "accent": true },
                        { "kind": "rising", "name": "Drive 2", "x": 38, "y": 10, "z": 4, "w": 22, "d": 56, "h": 34, "sink": 0.35, "accent": true },
                        { "kind": "rising", "name": "Drive 3", "x": 66, "y": 10, "z": 4, "w": 22, "d": 56, "h": 34, "sink": 1.0, "accent": false }
                    ]
                },
                { "kind": "cylinder", "name": "Backup DB", "x": 160, "y": 12, "z": 0, "radius": 18, "h": 30, "accent": false }
            ],
            "details": [
                { "kind": "ring", "name": "Fan Intake", "plane": "left", "center": [104, 80, 21], "radius": 10, "role": "etch" },
                { "kind": "seg", "name": "Vent 1", "from": [14, 80, 12], "to": [14, 80, 28], "role": "etch" },
                { "kind": "quad", "name": "Status LED", "x": 96, "y": 64, "w": 4, "d": 4, "z": 42, "role": "accent" }
            ],
            "labels": [
                { "anchor": [21, 38, 38], "to": [21, 38, 66], "title": "Active Drives", "value": "2 / 3", "accent": true },
                { "anchor": [160, 12, 30], "to": [160, 12, 62], "title": "Replica", "value": "Synced" }
            ]
        }))
        .unwrap();

        let mut scene = Scene::default();
        let mat = materialize_spec(&mut scene, &pack, &spec, None, [0.0, 0.0]).unwrap();
        assert!(mat.node_ids.len() >= 20);
        assert!(scene.nodes[mat.frame_id].is_frame());
        assert!(mat.svg.contains("--iso-surface:"));
        let png = crate::output::png_bytes(&scene, &pack, 1.0, false).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert!(img.width() >= 600 && img.height() >= 240);
        // Transparent overlay mode must also render cleanly with alpha < 255 in corners.
        let overlay = crate::output::png_bytes(&scene, &pack, 1.0, true).unwrap();
        let oimg = image::load_from_memory(&overlay).unwrap().to_rgba8();
        assert_eq!(oimg.get_pixel(0, 0).0[3], 0, "transparent overlay corner must be transparent");
    }
}
