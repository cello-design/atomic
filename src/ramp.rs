//! Token-bound linear and radial gradient ramps.
//!
//! One [`Ramp`] definition drives all three hosts—Rune live layers ([`Ramp::live`]),
//! Vello/Peniko export ([`Ramp::paint`]), and SVG `<defs>` ([`Ramp::svg`])—with shared
//! geometry and shared linear-sRGB interpolation.

use crate::pack::{Palette, REQUIRED_PALETTE, linear_to_srgb, parse_hex, srgb_to_linear, to_hex};
use kurbo::{Point, Rect};
use rune::{Color as RuneColor, ShapeGradient as RuneGradient};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use vello::peniko::{
    Color as PenikoColor, ColorStop, Extend, Gradient as PenikoGradient, InterpolationAlphaSpace,
    color::ColorSpaceTag,
};

pub(crate) const MIN_STOPS: usize = 2;
pub(crate) const MAX_STOPS: usize = 6;
pub(crate) const MAX_ID_LEN: usize = 64;
const MIN_SPAN: f64 = 1e-3;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Stop {
    #[serde(alias = "at", alias = "position")]
    pub offset: f64,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Ramp {
    #[serde(default)]
    pub radial: bool,
    #[serde(default, alias = "angle", alias = "angleDeg")]
    pub degrees: f64,
    pub stops: Vec<Stop>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Geometry {
    Linear { start: Point, end: Point },
    Radial { center: Point, radius: f64 },
}

/// Returns whether `id` is a safe ASCII SVG/XML gradient identifier (`[A-Za-z_][A-Za-z0-9_-]{0,63}`).
pub(crate) fn valid_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_ID_LEN {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|&b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn parse_hex_rgba(h: &str) -> Option<[u8; 4]> {
    let t = h.trim();
    if t.eq_ignore_ascii_case("transparent") || t.eq_ignore_ascii_case("none") {
        return Some([0, 0, 0, 0]);
    }
    if let Some([r, g, b]) = parse_hex(t) {
        return Some([r, g, b, 255]);
    }
    let bytes = t.as_bytes();
    if bytes.len() == 9 && bytes[0] == b'#' && bytes[1..].iter().all(u8::is_ascii_hexdigit) {
        let p = |i: usize| u8::from_str_radix(&t[i..i + 2], 16).ok();
        return Some([p(1)?, p(3)?, p(5)?, p(7)?]);
    }
    None
}

fn is_valid_color(color: &str) -> bool {
    let t = color.trim();
    REQUIRED_PALETTE.contains(&t)
        || parse_hex_rgba(t).is_some()
        || valid_id(t)
}

pub(crate) fn resolve_rgba(color: &str, palette: &Palette) -> [u8; 4] {
    let raw = palette.get(color).unwrap_or(color);
    parse_hex_rgba(raw).unwrap_or([0, 0, 0, 255])
}

fn clean_rect(b: Rect) -> Rect {
    if b.is_finite() {
        b.abs()
    } else {
        Rect::new(0.0, 0.0, 1.0, 1.0)
    }
}

fn fmt_num(v: f64) -> String {
    let v = if v.is_finite() { v } else { 0.0 };
    let v = if v.abs() < 1e-9 { 0.0 } else { v };
    let formatted = format!("{v:.4}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" {
        "0".into()
    } else {
        trimmed.into()
    }
}

impl Ramp {
    /// Validates stop count (`2..=6`), finite angle, monotonic offsets in `0.0..=1.0`,
    /// and colors that are either semantic palette tokens or `#rrggbb` sRGB hex.
    pub(crate) fn validate(&self) -> Result<(), String> {
        if !(MIN_STOPS..=MAX_STOPS).contains(&self.stops.len()) {
            return Err(format!(
                "Ramp requires {MIN_STOPS}..={MAX_STOPS} stops (got {})",
                self.stops.len()
            ));
        }
        if !self.degrees.is_finite() {
            return Err("Ramp angle must be finite".into());
        }
        let mut prev = 0.0_f64;
        for (i, stop) in self.stops.iter().enumerate() {
            if !stop.offset.is_finite() || !(0.0..=1.0).contains(&stop.offset) {
                return Err(format!(
                    "Ramp stop {i} offset must be finite in [0.0, 1.0] (got {})",
                    stop.offset
                ));
            }
            if i > 0 && stop.offset < prev {
                return Err(format!(
                    "Ramp stop {i} offset ({}) precedes previous stop ({prev})",
                    stop.offset
                ));
            }
            if !is_valid_color(&stop.color) {
                return Err(format!(
                    "Ramp stop {i} color must be a palette token, #RRGGBB, #RRGGBBAA, or 'transparent' (got '{}')",
                    stop.color
                ));
            }
            prev = stop.offset;
        }
        Ok(())
    }

    fn resolved_stops(&self, palette: &Palette) -> Vec<(f64, [u8; 4])> {
        let mut out: Vec<(f64, [u8; 4])> = self
            .stops
            .iter()
            .take(MAX_STOPS)
            .map(|s| {
                let offset = if s.offset.is_finite() {
                    s.offset.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                (offset, resolve_rgba(&s.color, palette))
            })
            .collect();
        out.sort_by(|a, b| a.0.total_cmp(&b.0));
        match out.len() {
            0 => vec![(0.0, [0, 0, 0, 255]), (1.0, [0, 0, 0, 255])],
            1 => {
                let c = out[0].1;
                vec![(0.0, c), (1.0, c)]
            }
            _ => out,
        }
    }

    /// Computes shared gradient geometry in the coordinate space of `b`:
    /// - Linear: CSS bearing (`0°` bottom-to-top, `90°` left-to-right, `180°` top-to-bottom)
    ///   spanning the bounding box of `b`.
    /// - Radial: centered circle reaching the farthest side (`0.5 * max(width, height)`).
    fn geometry(&self, b: Rect) -> Geometry {
        let b = clean_rect(b);
        let bw = b.width();
        let bh = b.height();
        let cx = (b.x0 + b.x1) * 0.5;
        let cy = (b.y0 + b.y1) * 0.5;
        if self.radial {
            let radius = (bw.max(bh) * 0.5).max(MIN_SPAN);
            Geometry::Radial {
                center: Point::new(cx, cy),
                radius,
            }
        } else {
            let deg = if self.degrees.is_finite() {
                self.degrees
            } else {
                0.0
            };
            // Cardinal directions are exact, including at the edges of large frames.
            let (sin, cos) = match deg.rem_euclid(360.) {
                0.0 => (0., 1.),
                90.0 => (1., 0.),
                180.0 => (0., -1.),
                270.0 => (-1., 0.),
                angle => angle.to_radians().sin_cos(),
            };
            let (dx, dy) = (sin, -cos);
            let half = ((dx.abs() * bw + dy.abs() * bh) * 0.5).max(MIN_SPAN);
            Geometry::Linear {
                start: Point::new(cx - dx * half, cy - dy * half),
                end: Point::new(cx + dx * half, cy + dy * half),
            }
        }
    }

    /// The colour this ramp paints at canvas point `p` when it fills `b`, or `None` when a stop is
    /// see-through, so what's behind it shows.
    pub(crate) fn rgb_at(&self, b: Rect, p: Point, palette: &Palette) -> Option<[u8; 3]> {
        if self.resolved_stops(palette).iter().any(|(_, c)| c[3] < 230) {
            return None;
        }
        let t = match self.geometry(b) {
            Geometry::Linear { start, end } => {
                let axis = end - start;
                (p - start).dot(axis) / axis.hypot2().max(1e-9)
            }
            Geometry::Radial { center, radius } => p.distance(center) / radius,
        };
        let lin = self.sample_linear(palette, t);
        Some(lin.map(|c| (linear_to_srgb(c) * 255.0).round().clamp(0.0, 255.0) as u8))
    }

    /// Evaluates the ramp at `t` in `0.0..=1.0` using linear-sRGB interpolation,
    /// returning `[r, g, b]` in linear light (`0.0..=1.0`).
    pub(crate) fn sample_linear(&self, palette: &Palette, t: f64) -> [f64; 3] {
        let stops = self.resolved_stops(palette);
        let to_lin = |rgba: [u8; 4]| [rgba[0], rgba[1], rgba[2]].map(|c| srgb_to_linear(f64::from(c) / 255.0));
        let t = if t.is_finite() {
            t.clamp(0.0, 1.0)
        } else {
            0.0
        };
        if t <= stops[0].0 {
            return to_lin(stops[0].1);
        }
        let last = stops[stops.len() - 1];
        if t >= last.0 {
            return to_lin(last.1);
        }
        for w in stops.windows(2) {
            let (t0, c0) = w[0];
            let (t1, c1) = w[1];
            if t <= t1 {
                let u = if t1 <= t0 + 1e-9 {
                    1.0
                } else {
                    ((t - t0) / (t1 - t0)).clamp(0.0, 1.0)
                };
                let l0 = to_lin(c0);
                let l1 = to_lin(c1);
                return [
                    l0[0] + (l1[0] - l0[0]) * u,
                    l0[1] + (l1[1] - l0[1]) * u,
                    l0[2] + (l1[2] - l0[2]) * u,
                ];
            }
        }
        to_lin(last.1)
    }

    /// Evaluates the ramp at `t` in `0.0..=1.0` using linear-sRGB interpolation,
    /// encoded back to 8-bit sRGB `[r, g, b]`.
    #[cfg(test)]
    pub(crate) fn sample(&self, palette: &Palette, t: f64) -> [u8; 3] {
        self.sample_linear(palette, t).map(|c| {
            (linear_to_srgb(c.clamp(0.0, 1.0)) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8
        })
    }

    /// Builds a [`rune::ShapeGradient`] in local layer bounds (`0..b.width()`, `0..b.height()`).
    pub(crate) fn live(&self, palette: &Palette, b: Rect) -> RuneGradient {
        self.live_alpha(palette, b, 1.0)
    }

    pub(crate) fn live_alpha(&self, palette: &Palette, b: Rect, alpha: f32) -> RuneGradient {
        let a = alpha.clamp(0.0, 1.0);
        let stops: Vec<(f32, RuneColor)> = self
            .resolved_stops(palette)
            .into_iter()
            .map(|(offset, [r, g, b, sa])| {
                (
                    offset as f32,
                    RuneColor::srgb_u8(r, g, b).alpha((f32::from(sa) / 255.0) * a),
                )
            })
            .collect();
        let c = clean_rect(b);
        let local = Rect::new(0.0, 0.0, c.width(), c.height());
        match self.geometry(local) {
            Geometry::Linear { start, end } => RuneGradient::linear(
                [start.x as f32, start.y as f32],
                [end.x as f32, end.y as f32],
                stops.as_slice(),
            ),
            Geometry::Radial { center, radius } => RuneGradient::radial(
                [center.x as f32, center.y as f32],
                radius as f32,
                stops.as_slice(),
            ),
        }
    }

    /// Builds a [`vello::peniko::Gradient`] in the passed document bounds `b`,
    /// interpolating in linear sRGB to match Rune and SVG.
    pub(crate) fn paint(&self, palette: &Palette, b: Rect) -> PenikoGradient {
        let stops: Vec<ColorStop> = self
            .resolved_stops(palette)
            .into_iter()
            .map(|(offset, [r, g, b, sa])| {
                ColorStop::from((offset as f32, PenikoColor::from_rgba8(r, g, b, sa)))
            })
            .collect();
        let grad = match self.geometry(b) {
            Geometry::Linear { start, end } => {
                PenikoGradient::new_linear((start.x, start.y), (end.x, end.y))
            }
            Geometry::Radial { center, radius } => {
                PenikoGradient::new_radial((center.x, center.y), radius as f32)
            }
        };
        grad.with_extend(Extend::Pad)
            .with_interpolation_cs(ColorSpaceTag::LinearSrgb)
            .with_interpolation_alpha_space(InterpolationAlphaSpace::Premultiplied)
            .with_stops(stops.as_slice())
    }

    /// Vello CPU normally approximates in sRGB at 0.01 perceptual tolerance.
    /// Refine the generated stops before encoding to keep high-contrast ramps
    /// close to Rune's per-fragment linear interpolation.
    pub(crate) fn raster_paint(&self, palette: &Palette, b: Rect) -> PenikoGradient {
        self.raster_paint_alpha(palette, b, 1.0)
    }

    pub(crate) fn raster_paint_alpha(
        &self,
        palette: &Palette,
        b: Rect,
        alpha: f32,
    ) -> PenikoGradient {
        use vello::peniko::color::{Srgb, gradient};
        let a_mult = alpha.clamp(0.0, 1.0);
        let mut paint = self.paint(palette, b);
        if (a_mult - 1.0).abs() > 1e-4 {
            let scaled: Vec<ColorStop> = paint
                .stops
                .iter()
                .map(|s| ColorStop {
                    offset: s.offset,
                    color: s.color.multiply_alpha(a_mult),
                })
                .collect();
            paint = paint.with_stops(scaled.as_slice());
        }
        let mut refined = Vec::new();
        refined.push(paint.stops[0]);
        for pair in paint.stops.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a.offset < b.offset {
                for (u, color) in gradient::<Srgb>(
                    a.color,
                    b.color,
                    paint.interpolation_cs,
                    paint.hue_direction,
                    0.0004,
                ) {
                    if u > 0. && u < 1. {
                        refined.push(ColorStop::from((
                            a.offset + (b.offset - a.offset) * u,
                            color.un_premultiply(),
                        )));
                    }
                }
            }
            refined.push(b);
        }
        // Vello fills a table of colors from these, and a stretch that begins between two table
        // steps is extended back to the earlier one. Next to a channel that is 0 that goes below
        // 0, which wraps to 255 as a line across the ramp. So every stop goes on a table step,
        // and the ones in between take the color that belongs there.
        let steps = match refined.len() {
            0..=2 => 256.0,
            3 => 512.0,
            _ => 1024.0,
        };
        let on_step = |offset: f32| (offset * steps).round() / steps;
        let ends = paint.stops.clone();
        let mut settled: Vec<ColorStop> = Vec::with_capacity(refined.len());
        let mut end = 0;
        for stop in refined {
            if end < ends.len() && stop == ends[end] {
                settled.push(ColorStop::from((on_step(stop.offset), stop.color)));
                end += 1;
                continue;
            }
            let (a, b) = (ends[end - 1], ends[end]);
            let offset = on_step(stop.offset);
            if settled.last().is_some_and(|last| offset <= last.offset) || offset >= on_step(b.offset) {
                continue;
            }
            let color = a
                .color
                .interpolate(b.color, paint.interpolation_cs, paint.hue_direction)
                .eval((offset - a.offset) / (b.offset - a.offset));
            settled.push(ColorStop::from((offset, color.to_alpha_color::<Srgb>())));
        }
        paint
            .with_stops(settled.as_slice())
            .with_interpolation_cs(ColorSpaceTag::Srgb)
    }

    /// Emits an SVG `<linearGradient>` or `<radialGradient>` element for `<defs>`
    /// in `userSpaceOnUse` coordinates with linear-sRGB interpolation and solid `#rrggbb` stops.
    ///
    /// Panics if `id` fails [`valid_id`].
    pub(crate) fn svg(&self, palette: &Palette, b: Rect, id: &str) -> String {
        assert!(
            valid_id(id),
            "Invalid SVG gradient id '{id}': must match [A-Za-z_][A-Za-z0-9_-]{{0,63}}"
        );
        let stops = self.resolved_stops(palette);
        let mut out = String::with_capacity(192);
        match self.geometry(b) {
            Geometry::Linear { start, end } => {
                write!(
                    out,
                    r#"<linearGradient id="{id}" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" x1="{}" y1="{}" x2="{}" y2="{}">"#,
                    fmt_num(start.x),
                    fmt_num(start.y),
                    fmt_num(end.x),
                    fmt_num(end.y),
                )
                .unwrap();
                for (offset, [r, g, b, sa]) in stops {
                    if sa < 255 {
                        write!(
                            out,
                            r#"<stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#,
                            fmt_num(offset),
                            to_hex([r, g, b]),
                            fmt_num(f64::from(sa) / 255.0),
                        )
                        .unwrap();
                    } else {
                        write!(
                            out,
                            r#"<stop offset="{}" stop-color="{}"/>"#,
                            fmt_num(offset),
                            to_hex([r, g, b]),
                        )
                        .unwrap();
                    }
                }
                out.push_str("</linearGradient>");
            }
            Geometry::Radial { center, radius } => {
                write!(
                    out,
                    r#"<radialGradient id="{id}" gradientUnits="userSpaceOnUse" color-interpolation="linearRGB" cx="{}" cy="{}" r="{}">"#,
                    fmt_num(center.x),
                    fmt_num(center.y),
                    fmt_num(radius),
                )
                .unwrap();
                for (offset, [r, g, b, sa]) in stops {
                    if sa < 255 {
                        write!(
                            out,
                            r#"<stop offset="{}" stop-color="{}" stop-opacity="{}"/>"#,
                            fmt_num(offset),
                            to_hex([r, g, b]),
                            fmt_num(f64::from(sa) / 255.0),
                        )
                        .unwrap();
                    } else {
                        write!(
                            out,
                            r#"<stop offset="{}" stop-color="{}"/>"#,
                            fmt_num(offset),
                            to_hex([r, g, b]),
                        )
                        .unwrap();
                    }
                }
                out.push_str("</radialGradient>");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::editorial_warm;
    use vello::peniko::GradientKind as PenikoKind;

    fn stop(offset: f64, color: &str) -> Stop {
        Stop {
            offset,
            color: color.into(),
        }
    }

    fn approx(a: f64, b: f64, eps: f64) {
        assert!(
            (a - b).abs() <= eps,
            "expected {a} ≈ {b} (diff {}, eps {eps})",
            (a - b).abs()
        );
    }

    #[test]
    fn limits_and_tokens_validation() {
        let two = Ramp {
            radial: false,
            degrees: 90.0,
            stops: vec![stop(0.0, "accent"), stop(1.0, "#12ab34")],
        };
        assert!(two.validate().is_ok());

        let six = Ramp {
            radial: true,
            degrees: -45.0,
            stops: vec![
                stop(0.0, "bg"),
                stop(0.15, "surface"),
                stop(0.4, "ink"),
                stop(0.4, "muted"),
                stop(0.85, "border"),
                stop(1.0, "#AABBCC"),
            ],
        };
        assert!(six.validate().is_ok());

        // Serde round-trip
        let json = serde_json::to_string(&six).unwrap();
        let back: Ramp = serde_json::from_str(&json).unwrap();
        assert_eq!(back, six);

        // Too few / too many stops
        let zero = Ramp {
            radial: false,
            degrees: 0.0,
            stops: vec![],
        };
        assert!(zero.validate().is_err());

        let one = Ramp {
            radial: false,
            degrees: 0.0,
            stops: vec![stop(0.5, "accent")],
        };
        assert!(one.validate().is_err());

        let seven = Ramp {
            radial: false,
            degrees: 0.0,
            stops: (0..7).map(|i| stop(i as f64 / 6.0, "accent")).collect(),
        };
        assert!(seven.validate().is_err());

        // Non-finite angle
        for bad_deg in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            let r = Ramp {
                radial: false,
                degrees: bad_deg,
                stops: vec![stop(0.0, "bg"), stop(1.0, "ink")],
            };
            assert!(r.validate().is_err());
        }

        // Offset bounds and monotonicity
        for bad_stops in [
            vec![stop(-0.01, "bg"), stop(1.0, "ink")],
            vec![stop(0.0, "bg"), stop(1.01, "ink")],
            vec![stop(f64::NAN, "bg"), stop(1.0, "ink")],
            vec![stop(0.6, "bg"), stop(0.4, "ink")],
        ] {
            let r = Ramp {
                radial: false,
                degrees: 0.0,
                stops: bad_stops,
            };
            assert!(r.validate().is_err());
        }

        // Token and hex color validation
        for valid_token in REQUIRED_PALETTE {
            let r = Ramp {
                radial: false,
                degrees: 0.0,
                stops: vec![stop(0.0, valid_token), stop(1.0, "#000000")],
            };
            assert!(r.validate().is_ok(), "token {valid_token} should be valid");
        }
        for valid_alpha in ["#11223344", "transparent"] {
            let r = Ramp {
                radial: true,
                degrees: 0.0,
                stops: vec![stop(0.0, "#A8F06B99"), stop(1.0, valid_alpha)],
            };
            assert!(r.validate().is_ok(), "alpha color {valid_alpha} should be valid");
        }
        for valid_custom in ["surface_2", "beat_gold", "cobalt"] {
            let r = Ramp {
                radial: false,
                degrees: 90.0,
                stops: vec![stop(0.0, valid_custom), stop(1.0, "bg")],
            };
            assert!(r.validate().is_ok(), "custom token {valid_custom} should be valid");
        }
        for bad_color in ["", "not a color", "#fff", "112233", "#12345", "#zzzzzz"] {
            let r = Ramp {
                radial: false,
                degrees: 0.0,
                stops: vec![stop(0.0, bad_color), stop(1.0, "ink")],
            };
            assert!(r.validate().is_err(), "color {bad_color:?} should fail");
        }
    }

    #[test]
    fn linear_geometry_shared_across_hosts() {
        let palette = editorial_warm().palette;
        let bounds = Rect::new(40.0, 20.0, 240.0, 120.0); // 200 × 100, center (140, 70)

        let cases = [
            (0.0, (140.0, 120.0), (140.0, 20.0)),
            (90.0, (40.0, 70.0), (240.0, 70.0)),
            (180.0, (140.0, 20.0), (140.0, 120.0)),
            (270.0, (240.0, 70.0), (40.0, 70.0)),
            (-90.0, (240.0, 70.0), (40.0, 70.0)),
        ];

        for (deg, (sx, sy), (ex, ey)) in cases {
            let ramp = Ramp {
                radial: false,
                degrees: deg,
                stops: vec![stop(0.0, "accent"), stop(1.0, "ink")],
            };
            let paint = ramp.paint(&palette, bounds);
            match paint.kind {
                PenikoKind::Linear(pos) => {
                    approx(pos.start.x, sx, 1e-6);
                    approx(pos.start.y, sy, 1e-6);
                    approx(pos.end.x, ex, 1e-6);
                    approx(pos.end.y, ey, 1e-6);
                }
                other => panic!("expected linear paint, got {other:?}"),
            }

            let svg = ramp.svg(&palette, bounds, "lin-grad");
            let doc = roxmltree::Document::parse(&svg).unwrap();
            let root = doc.root_element();
            assert_eq!(root.tag_name().name(), "linearGradient");
            assert_eq!(root.attribute("gradientUnits"), Some("userSpaceOnUse"));
            assert_eq!(root.attribute("color-interpolation"), Some("linearRGB"));
            approx(root.attribute("x1").unwrap().parse().unwrap(), sx, 1e-3);
            approx(root.attribute("y1").unwrap().parse().unwrap(), sy, 1e-3);
            approx(root.attribute("x2").unwrap().parse().unwrap(), ex, 1e-3);
            approx(root.attribute("y2").unwrap().parse().unwrap(), ey, 1e-3);

            // Live gradient uses local layer bounds (origin shifted by -bounds.x0, -bounds.y0)
            let live = ramp.live(&palette, bounds);
            let expected_stops = [
                (0.0_f32, {
                    let [r, g, b] = palette.rgb("accent");
                    RuneColor::srgb_u8(r, g, b)
                }),
                (1.0_f32, {
                    let [r, g, b] = palette.rgb("ink");
                    RuneColor::srgb_u8(r, g, b)
                }),
            ];
            let expected_live = RuneGradient::linear(
                [(sx - bounds.x0) as f32, (sy - bounds.y0) as f32],
                [(ex - bounds.x0) as f32, (ey - bounds.y0) as f32],
                expected_stops,
            );
            assert_eq!(live, expected_live);
        }

        // Diagonal 45°: bottom-left projects to t=0, top-right projects to t=1
        let diag = Ramp {
            radial: false,
            degrees: 45.0,
            stops: vec![stop(0.0, "#000000"), stop(1.0, "#ffffff")],
        };
        let Geometry::Linear { start, end } = diag.geometry(bounds) else {
            panic!("expected linear geometry");
        };
        let axis = end - start;
        let len_sq = axis.hypot2();
        let proj = |p: Point| (p - start).dot(axis) / len_sq;
        approx(proj(Point::new(bounds.x0, bounds.y1)), 0.0, 1e-9);
        approx(proj(Point::new(bounds.x1, bounds.y0)), 1.0, 1e-9);

        // Degenerate zero-size rect stays finite and non-zero span
        let zero = Rect::new(10.0, 10.0, 10.0, 10.0);
        let Geometry::Linear { start: zs, end: ze } = diag.geometry(zero) else {
            panic!("expected linear geometry");
        };
        assert!(zs.x.is_finite() && zs.y.is_finite() && ze.x.is_finite() && ze.y.is_finite());
        assert!((ze - zs).hypot() >= MIN_SPAN);
    }

    #[test]
    fn radial_geometry_shared_across_hosts() {
        let palette = editorial_warm().palette;
        let bounds = Rect::new(30.0, 50.0, 230.0, 150.0); // 200 × 100, center (130, 100), r = 100
        let ramp = Ramp {
            radial: true,
            degrees: 33.0,
            stops: vec![stop(0.0, "surface"), stop(0.5, "accent"), stop(1.0, "bg")],
        };

        let paint = ramp.paint(&palette, bounds);
        match paint.kind {
            PenikoKind::Radial(pos) => {
                approx(pos.start_center.x, 130.0, 1e-6);
                approx(pos.start_center.y, 100.0, 1e-6);
                approx(f64::from(pos.start_radius), 0.0, 1e-6);
                approx(pos.end_center.x, 130.0, 1e-6);
                approx(pos.end_center.y, 100.0, 1e-6);
                approx(f64::from(pos.end_radius), 100.0, 1e-6);
            }
            other => panic!("expected radial paint, got {other:?}"),
        }

        let svg = ramp.svg(&palette, bounds, "rad_01");
        let doc = roxmltree::Document::parse(&svg).unwrap();
        let root = doc.root_element();
        assert_eq!(root.tag_name().name(), "radialGradient");
        assert_eq!(root.attribute("id"), Some("rad_01"));
        assert_eq!(root.attribute("gradientUnits"), Some("userSpaceOnUse"));
        assert_eq!(root.attribute("color-interpolation"), Some("linearRGB"));
        approx(root.attribute("cx").unwrap().parse().unwrap(), 130.0, 1e-3);
        approx(root.attribute("cy").unwrap().parse().unwrap(), 100.0, 1e-3);
        approx(root.attribute("r").unwrap().parse().unwrap(), 100.0, 1e-3);

        let live = ramp.live(&palette, bounds);
        let expected_stops: Vec<(f32, RuneColor)> =
            [(0.0, "surface"), (0.5, "accent"), (1.0, "bg")]
                .into_iter()
                .map(|(t, tok)| {
                    let [r, g, b] = palette.rgb(tok);
                    (t, RuneColor::srgb_u8(r, g, b))
                })
                .collect();
        let expected_live = RuneGradient::radial([100.0, 50.0], 100.0_f32, expected_stops);
        assert_eq!(live, expected_live);
    }

    #[test]
    fn interpolation_matches_across_hosts() {
        let palette = editorial_warm().palette;
        let bounds = Rect::new(0.0, 0.0, 100.0, 100.0);

        // Black to white midpoint in linear sRGB is 0.5 linear light => sRGB 188 (#bcbcbc)
        let bw = Ramp {
            radial: false,
            degrees: 90.0,
            stops: vec![stop(0.0, "#000000"), stop(1.0, "#ffffff")],
        };
        assert_eq!(bw.sample(&palette, 0.0), [0, 0, 0]);
        assert_eq!(bw.sample(&palette, 0.5), [188, 188, 188]);
        assert_eq!(bw.sample(&palette, 1.0), [255, 255, 255]);

        // Multi-stop with uneven spacing and a hard stop at 0.5
        let multi = Ramp {
            radial: false,
            degrees: 90.0,
            stops: vec![
                stop(0.0, "bg"),
                stop(0.25, "accent"),
                stop(0.5, "#ff0000"),
                stop(0.5, "#0000ff"),
                stop(1.0, "ink"),
            ],
        };
        assert!(multi.validate().is_ok());

        let live = multi.live(&palette, bounds);
        for step in 0..=20 {
            let t = step as f64 / 20.0;
            let expected = multi.sample_linear(&palette, t);
            let actual = live.sample(t as f32);
            approx(f64::from(actual.r), expected[0], 1e-4);
            approx(f64::from(actual.g), expected[1], 1e-4);
            approx(f64::from(actual.b), expected[2], 1e-4);
            approx(f64::from(actual.a), 1.0, 1e-6);
        }

        let paint = multi.paint(&palette, bounds);
        assert_eq!(paint.extend, Extend::Pad);
        assert_eq!(paint.interpolation_cs, ColorSpaceTag::LinearSrgb);
        assert_eq!(
            paint.interpolation_alpha_space,
            InterpolationAlphaSpace::Premultiplied
        );
        assert_eq!(paint.stops.len(), 5);
        for (i, (off, col)) in [
            (0.0_f32, palette.rgb("bg")),
            (0.25, palette.rgb("accent")),
            (0.5, [255, 0, 0]),
            (0.5, [0, 0, 255]),
            (1.0, palette.rgb("ink")),
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                paint.stops[i],
                ColorStop::from((off, PenikoColor::from_rgb8(col[0], col[1], col[2])))
            );
        }

        let svg = multi.svg(&palette, bounds, "multi-stop");
        let doc = roxmltree::Document::parse(&svg).unwrap();
        let stops: Vec<_> = doc
            .root_element()
            .children()
            .filter(|n| n.is_element() && n.tag_name().name() == "stop")
            .collect();
        assert_eq!(stops.len(), 5);
        let expected_svg = [
            ("0", to_hex(palette.rgb("bg"))),
            ("0.25", to_hex(palette.rgb("accent"))),
            ("0.5", "#ff0000".into()),
            ("0.5", "#0000ff".into()),
            ("1", to_hex(palette.rgb("ink"))),
        ];
        for (node, (off, hex)) in stops.iter().zip(expected_svg.iter()) {
            assert_eq!(node.attribute("offset"), Some(*off));
            assert_eq!(node.attribute("stop-color"), Some(hex.as_str()));
        }
    }

    #[test]
    fn svg_id_validation() {
        assert!(valid_id("g0"));
        assert!(valid_id("_ramp-1_a"));
        assert!(valid_id(&"a".repeat(MAX_ID_LEN)));

        assert!(!valid_id(""));
        assert!(!valid_id("0grad"));
        assert!(!valid_id("-grad"));
        assert!(!valid_id("bad\"id"));
        assert!(!valid_id("bad<id"));
        assert!(!valid_id("bad id"));
        assert!(!valid_id(&"a".repeat(MAX_ID_LEN + 1)));
    }

    #[test]
    #[should_panic(expected = "Invalid SVG gradient id")]
    fn svg_rejects_unsafe_id() {
        let palette = editorial_warm().palette;
        let ramp = Ramp {
            radial: false,
            degrees: 0.0,
            stops: vec![stop(0.0, "bg"), stop(1.0, "ink")],
        };
        let _ = ramp.svg(
            &palette,
            Rect::new(0.0, 0.0, 10.0, 10.0),
            "bad\" id=\"inject",
        );
    }
}
