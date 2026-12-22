//! Vector PDF 1.4 export with linear-light gradient shadings.

use crate::{
    output::{mix, rgb},
    pack::{Palette, StylePack, linear_to_srgb, parse_hex, srgb_to_linear},
    ramp::{MAX_STOPS, Ramp},
    scene::Scene,
};
use kurbo::{PathEl, Point, Rect};
use std::fmt::Write as _;

const MIN_SPAN: f64 = 1e-3;
const STOP_EPS: f64 = 1e-5;
const SAMPLE_COUNT: usize = 257;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Geometry {
    Linear { start: Point, end: Point },
    Radial { center: Point, radius: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Cluster {
    offset: f64,
    left: [u8; 3],
    right: [u8; 3],
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Segment {
    t0: f64,
    t1: f64,
    c0: [u8; 3],
    c1: [u8; 3],
}

fn clean(v: f64) -> f64 {
    if !v.is_finite() || v.abs() < 1e-12 {
        0.0
    } else {
        v
    }
}

fn clean_rect(b: Rect) -> Rect {
    if b.is_finite() {
        b.abs()
    } else {
        Rect::new(0.0, 0.0, 1.0, 1.0)
    }
}

fn resolve_rgb(color: &str, palette: &Palette) -> [u8; 3] {
    let raw = palette.get(color).unwrap_or(color);
    parse_hex(raw).unwrap_or([0, 0, 0])
}

fn resolved_stops(ramp: &Ramp, palette: &Palette) -> Vec<(f64, [u8; 3])> {
    let mut out: Vec<(f64, [u8; 3])> = ramp
        .stops
        .iter()
        .take(MAX_STOPS)
        .map(|s| {
            let offset = if s.offset.is_finite() {
                s.offset.clamp(0.0, 1.0)
            } else {
                0.0
            };
            (offset, resolve_rgb(&s.color, palette))
        })
        .collect();
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    match out.len() {
        0 => vec![(0.0, [0, 0, 0]), (1.0, [0, 0, 0])],
        1 => {
            let c = out[0].1;
            vec![(0.0, c), (1.0, c)]
        }
        _ => out,
    }
}

/// Mirrors `Ramp::geometry` in `src/ramp.rs` (CSS bearing degrees for linear,
/// centered farthest-side circle for radial) in the coordinate space of `b`.
fn ramp_geometry(ramp: &Ramp, b: Rect) -> Geometry {
    let b = clean_rect(b);
    let bw = b.width();
    let bh = b.height();
    let cx = (b.x0 + b.x1) * 0.5;
    let cy = (b.y0 + b.y1) * 0.5;
    if ramp.radial {
        let radius = (bw.max(bh) * 0.5).max(MIN_SPAN);
        Geometry::Radial {
            center: Point::new(cx, cy),
            radius,
        }
    } else {
        let deg = if ramp.degrees.is_finite() {
            ramp.degrees
        } else {
            0.0
        };
        let (sin, cos) = match deg.rem_euclid(360.0) {
            0.0 => (0.0, 1.0),
            90.0 => (1.0, 0.0),
            180.0 => (0.0, -1.0),
            270.0 => (-1.0, 0.0),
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

/// Builds contiguous, strictly-increasing domain segments covering `[0, 1]`,
/// preserving pad ends and hard stops (duplicate offsets).
fn build_segments(ramp: &Ramp, palette: &Palette) -> Vec<Segment> {
    let stops = resolved_stops(ramp, palette);
    let mut clusters: Vec<Cluster> = Vec::with_capacity(stops.len());
    for (raw_t, color) in stops {
        let t = if raw_t <= STOP_EPS {
            0.0
        } else if raw_t >= 1.0 - STOP_EPS {
            1.0
        } else {
            raw_t
        };
        if let Some(last) = clusters.last_mut()
            && (t - last.offset).abs() <= STOP_EPS
        {
            last.right = color;
        } else {
            clusters.push(Cluster {
                offset: t,
                left: color,
                right: color,
            });
        }
    }

    if clusters.len() == 1 {
        let cl = clusters[0];
        if cl.offset == 0.0 {
            return vec![Segment {
                t0: 0.0,
                t1: 1.0,
                c0: cl.right,
                c1: cl.right,
            }];
        }
        if cl.offset == 1.0 {
            return vec![Segment {
                t0: 0.0,
                t1: 1.0,
                c0: cl.left,
                c1: cl.left,
            }];
        }
        return vec![
            Segment {
                t0: 0.0,
                t1: cl.offset,
                c0: cl.left,
                c1: cl.left,
            },
            Segment {
                t0: cl.offset,
                t1: 1.0,
                c0: cl.right,
                c1: cl.right,
            },
        ];
    }

    let mut segments = Vec::with_capacity(clusters.len() + 1);
    let first = clusters[0];
    if first.offset > 0.0 {
        segments.push(Segment {
            t0: 0.0,
            t1: first.offset,
            c0: first.left,
            c1: first.left,
        });
    }
    for w in clusters.windows(2) {
        segments.push(Segment {
            t0: w[0].offset,
            t1: w[1].offset,
            c0: w[0].right,
            c1: w[1].left,
        });
    }
    let last = clusters[clusters.len() - 1];
    if last.offset < 1.0 {
        segments.push(Segment {
            t0: last.offset,
            t1: 1.0,
            c0: last.right,
            c1: last.right,
        });
    }
    segments
}

fn segment_function_obj(seg: Segment) -> String {
    if seg.c0 == seg.c1 {
        let [r, g, b] = seg.c0.map(|v| f64::from(v) / 255.0);
        return format!(
            "<< /FunctionType 2 /Domain [0 1] /C0 [{r:.6} {g:.6} {b:.6}] /C1 [{r:.6} {g:.6} {b:.6}] /N 1 >>"
        );
    }

    let l0 = seg.c0.map(|c| srgb_to_linear(f64::from(c) / 255.0));
    let l1 = seg.c1.map(|c| srgb_to_linear(f64::from(c) / 255.0));
    let mut hex = String::with_capacity(SAMPLE_COUNT * 6 + 1);
    let denom = (SAMPLE_COUNT - 1) as f64;
    for i in 0..SAMPLE_COUNT {
        let u = i as f64 / denom;
        for ch in 0..3 {
            let lin = l0[ch] + (l1[ch] - l0[ch]) * u;
            let byte = (linear_to_srgb(lin.clamp(0.0, 1.0)) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            write!(hex, "{byte:02X}").unwrap();
        }
    }
    hex.push('>');

    format!(
        "<< /FunctionType 0 /Domain [0 1] /Range [0 1 0 1 0 1] /Size [{SAMPLE_COUNT}] /BitsPerSample 8 /Order 1 /Filter /ASCIIHexDecode /Length {} >>\nstream\n{hex}\nendstream",
        hex.len()
    )
}

fn append_path_ops(ops: &mut String, path: kurbo::BezPath) -> bool {
    let mut has_ops = false;
    let mut cur = Point::ORIGIN;
    let mut subpath_start = Point::ORIGIN;
    for el in path {
        has_ops = true;
        match el {
            PathEl::MoveTo(q) => {
                writeln!(ops, "{:.6} {:.6} m", clean(q.x), clean(q.y)).unwrap();
                cur = q;
                subpath_start = q;
            }
            PathEl::LineTo(q) => {
                writeln!(ops, "{:.6} {:.6} l", clean(q.x), clean(q.y)).unwrap();
                cur = q;
            }
            PathEl::ClosePath => {
                ops.push_str("h\n");
                cur = subpath_start;
            }
            PathEl::QuadTo(a, q) => {
                let c = cur.lerp(a, 2.0 / 3.0);
                let d = q.lerp(a, 2.0 / 3.0);
                writeln!(
                    ops,
                    "{:.6} {:.6} {:.6} {:.6} {:.6} {:.6} c",
                    clean(c.x),
                    clean(c.y),
                    clean(d.x),
                    clean(d.y),
                    clean(q.x),
                    clean(q.y)
                )
                .unwrap();
                cur = q;
            }
            PathEl::CurveTo(c, d, q) => {
                writeln!(
                    ops,
                    "{:.6} {:.6} {:.6} {:.6} {:.6} {:.6} c",
                    clean(c.x),
                    clean(c.y),
                    clean(d.x),
                    clean(d.y),
                    clean(q.x),
                    clean(q.y)
                )
                .unwrap();
                cur = q;
            }
        }
    }
    has_ops
}

struct PdfBuilder {
    /// 1-based PDF object bodies; slots `0..4` are reserved for Catalog, Pages, Page, Contents.
    objects: Vec<String>,
    shadings: Vec<(String, usize)>,
    images: Vec<(String, usize)>,
    alphas: Vec<(String, f64)>,
}

impl PdfBuilder {
    fn new() -> Self {
        Self {
            objects: vec![String::new(); 4],
            shadings: Vec::new(),
            images: Vec::new(),
            alphas: Vec::new(),
        }
    }

    fn add_obj(&mut self, body: String) -> usize {
        self.objects.push(body);
        self.objects.len()
    }

    fn add_ramp_shading(&mut self, ramp: &Ramp, palette: &Palette, bounds: Rect) -> String {
        let segments = build_segments(ramp, palette);
        let func_id = if segments.len() == 1 {
            self.add_obj(segment_function_obj(segments[0]))
        } else {
            let mut fn_refs = String::new();
            let mut bounds_str = String::new();
            let mut encode_str = String::new();
            for (i, seg) in segments.iter().enumerate() {
                let id = self.add_obj(segment_function_obj(*seg));
                if i > 0 {
                    fn_refs.push(' ');
                    encode_str.push(' ');
                    if i > 1 {
                        bounds_str.push(' ');
                    }
                    write!(bounds_str, "{:.6}", clean(seg.t0)).unwrap();
                }
                write!(fn_refs, "{id} 0 R").unwrap();
                encode_str.push_str("0 1");
            }
            self.add_obj(format!(
                "<< /FunctionType 3 /Domain [0 1] /Range [0 1 0 1 0 1] /Functions [{fn_refs}] /Bounds [{bounds_str}] /Encode [{encode_str}] >>"
            ))
        };

        let shading_body = match ramp_geometry(ramp, bounds) {
            Geometry::Linear { start, end } => format!(
                "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [{:.6} {:.6} {:.6} {:.6}] /Domain [0 1] /Extend [true true] /Function {func_id} 0 R >>",
                clean(start.x),
                clean(start.y),
                clean(end.x),
                clean(end.y),
            ),
            Geometry::Radial { center, radius } => format!(
                "<< /ShadingType 3 /ColorSpace /DeviceRGB /Coords [{:.6} {:.6} 0.000000 {:.6} {:.6} {:.6}] /Domain [0 1] /Extend [true true] /Function {func_id} 0 R >>",
                clean(center.x),
                clean(center.y),
                clean(center.x),
                clean(center.y),
                clean(radius),
            ),
        };
        let sh_obj = self.add_obj(shading_body);
        let name = format!("Sh{}", self.shadings.len());
        self.shadings.push((name.clone(), sh_obj));
        name
    }

    /// Adds a straight-alpha RGBA image as an RGB image XObject with an alpha soft mask and
    /// returns its resource name.
    fn add_rgba_image(&mut self, w: u32, h: u32, rgba: &[u8]) -> String {
        let hex_stream = |bytes: &mut dyn Iterator<Item = u8>| {
            let mut hex = String::with_capacity(rgba.len() / 2 + 1);
            for byte in bytes {
                write!(hex, "{byte:02X}").unwrap();
            }
            hex.push('>');
            hex
        };
        let alpha = hex_stream(&mut rgba.chunks_exact(4).map(|px| px[3]));
        let smask = self.add_obj(format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length {} >>\nstream\n{alpha}\nendstream",
            alpha.len()
        ));
        let rgb = hex_stream(&mut rgba.chunks_exact(4).flat_map(|px| [px[0], px[1], px[2]]));
        let id = self.add_obj(format!(
            "<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /SMask {smask} 0 R /Filter /ASCIIHexDecode /Length {} >>\nstream\n{rgb}\nendstream",
            rgb.len()
        ));
        let name = format!("Im{}", self.images.len());
        self.images.push((name.clone(), id));
        name
    }

    /// A graphics state name for constant fill/stroke opacity `alpha`.
    fn alpha_state(&mut self, alpha: f64) -> String {
        let name = format!("GA{}", self.alphas.len());
        self.alphas.push((name.clone(), alpha.clamp(0.0, 1.0)));
        name
    }

    fn finish(mut self, b: Rect, ops: String) -> Vec<u8> {
        let width = clean(b.width()).max(MIN_SPAN);
        let height = clean(b.height()).max(MIN_SPAN);

        let shading_res = if self.shadings.is_empty() {
            String::new()
        } else {
            let mut s = String::from(" /Shading <<");
            for (name, id) in &self.shadings {
                write!(s, " /{name} {id} 0 R").unwrap();
            }
            s.push_str(" >>");
            s
        };
        let mut image_res = String::new();
        if !self.images.is_empty() {
            image_res.push_str(" /XObject <<");
            for (name, id) in &self.images {
                write!(image_res, " /{name} {id} 0 R").unwrap();
            }
            image_res.push_str(" >>");
        }
        let mut alpha_res = String::new();
        for (name, a) in &self.alphas {
            write!(alpha_res, " /{name} << /Type /ExtGState /ca {a:.4} /CA {a:.4} >>").unwrap();
        }

        self.objects[0] = "<< /Type /Catalog /Pages 2 0 R >>".into();
        self.objects[1] = "<< /Type /Pages /Count 1 /Kids [3 0 R] >>".into();
        self.objects[2] = format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width:.6} {height:.6}] /Group << /Type /Group /S /Transparency /CS /DeviceRGB >> /Resources << /ExtGState << /Normal << /Type /ExtGState /BM /Normal >> /Multiply << /Type /ExtGState /BM /Multiply >> /Screen << /Type /ExtGState /BM /Screen >> /Lighten << /Type /ExtGState /BM /Lighten >>{alpha_res} >>{shading_res}{image_res} >> /Contents 4 0 R >>"
        );
        self.objects[3] = format!("<< /Length {} >>\nstream\n{}endstream", ops.len(), ops);

        let mut out = String::from("%PDF-1.4\n");
        let mut offsets = Vec::with_capacity(self.objects.len());
        for (i, body) in self.objects.iter().enumerate() {
            offsets.push(out.len());
            writeln!(out, "{} 0 obj\n{body}\nendobj", i + 1).unwrap();
        }
        let start = out.len();
        let size = self.objects.len() + 1;
        writeln!(out, "xref\n0 {size}\n0000000000 65535 f ").unwrap();
        for off in offsets {
            writeln!(out, "{off:010} 00000 n ").unwrap();
        }
        writeln!(
            out,
            "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF"
        )
        .unwrap();
        out.into_bytes()
    }
}

/// Renders a vector `Scene` into a standalone PDF 1.4 document cropped to `b`.
///
/// Preserves vector paths (including outlined text), blend modes, transparent
/// backgrounds, and linear/radial `Node.gradient` fills via PDF shadings
/// clipped to each node's path with linear-sRGB interpolation.
pub(crate) fn render(s: &Scene, p: &StylePack, b: Rect) -> Vec<u8> {
    let b = clean_rect(b);
    let mut ops = format!("1 0 0 -1 {:.6} {:.6} cm\n", clean(-b.x0), clean(b.y1));
    let mut pdf = PdfBuilder::new();
    let ancestors = s.ancestor_index();
    let masks = s.active_masks_map();

    for &id in &s.order {
        let Some(n) = s.nodes.get(id) else {
            continue;
        };
        if n.hidden || ancestors.ancestor_hidden(id) || n.opacity <= 0. { continue; }
        let mut clips = String::new();
        let mut valid = true;
        for clip in masks.get(&id).copied().into_iter().chain(ancestors.clips(id)) {
            if !append_path_ops(&mut clips, s.nodes[clip].path()) { valid = false; break; }
            clips.push_str("W n\n");
        }
        if !valid { continue; }
        if !clips.is_empty() { writeln!(ops, "q\n{clips}").unwrap(); }
        crate::output::vector_shadows(s, &s.order, id, &p.palette, |path, width, [r,g,bl,a]| {
            let mut geometry = String::new();
            if !append_path_ops(&mut geometry, path.clone()) { return; }
            let ga = pdf.alpha_state(f64::from(a)/255.);
            let [r,g,bl] = [r,g,bl].map(|v| f64::from(v)/255.);
            writeln!(ops, "q\n/Normal gs /{ga} gs").unwrap();
            if width > 0. {
                writeln!(ops, "{r:.6} {g:.6} {bl:.6} RG {:.6} w 1 J 1 j\n{geometry}S\nQ",clean(width)).unwrap();
            } else {
                writeln!(ops, "{r:.6} {g:.6} {bl:.6} rg\n{geometry}f\nQ").unwrap();
            }
        });
        let mut path_ops = String::new();
        if !append_path_ops(&mut path_ops, n.path()) {
            if !clips.is_empty() { ops.push_str("Q\n"); }
            continue;
        }

        if let Some(mesh) = n.active_mesh() {
            if !crate::scene::is_no_fill(&n.fill) {
                let [r, g, bl] = rgb(n, p).map(|v| f64::from(v) / 255.0);
                writeln!(ops, "/{:?} gs {r:.6} {g:.6} {bl:.6} rg", mix(n)).unwrap();
                ops.push_str(&path_ops);
                ops.push_str("f\n");
            }
            // The mesh image covers the node's bounds, clipped to its path. In the flipped page
            // space the image's top row lands at `bounds.y0`.
            let nb = clean_rect(n.bounds());
            let (iw, ih) = crate::mesh::MeshGradient::raster_size(nb.width(), nb.height(), 2.0);
            let data = mesh.render_cached(&p.palette, iw, ih);
            let im = pdf.add_rgba_image(iw, ih, data.data.data());
            writeln!(ops, "q\n/{:?} gs", mix(n)).unwrap();
            let alpha = n.opacity.clamp(0.0, 1.0) * n.active_mesh_opacity();
            if alpha < 1.0 - 1e-4 {
                let ga = pdf.alpha_state(alpha);
                writeln!(ops, "/{ga} gs").unwrap();
            }
            ops.push_str(&path_ops);
            writeln!(
                ops,
                "W n\n{:.6} 0 0 {:.6} {:.6} {:.6} cm\n/{im} Do\nQ",
                clean(nb.width()),
                clean(-nb.height()),
                clean(nb.x0),
                clean(nb.y1)
            )
            .unwrap();
        } else if let Some(ramp) = &n.gradient {
            let sh_name = pdf.add_ramp_shading(ramp, &p.palette, n.bounds());
            writeln!(ops, "q\n/{:?} gs", mix(n)).unwrap();
            ops.push_str(&path_ops);
            writeln!(ops, "W n\n/{sh_name} sh\nQ").unwrap();
        } else if !crate::scene::is_no_fill(&n.fill) {
            let [r,g,bl,a] = crate::output::rgba(&n.fill, p, [0,0,0,255]);
            let [r,g,bl] = [r,g,bl].map(|v| f64::from(v)/255.);
            let alpha = n.opacity * f64::from(a)/255.;
            if alpha < 1. {
                let ga = pdf.alpha_state(alpha);
                writeln!(ops, "q\n/{ga} gs").unwrap();
            }
            writeln!(ops, "/{:?} gs {r:.6} {g:.6} {bl:.6} rg", mix(n)).unwrap();
            ops.push_str(&path_ops);
            ops.push_str("f\n");
            if alpha < 1. { ops.push_str("Q\n"); }
        }
        n.visit_visible_strokes(|color, width, opacity, _| {
            if crate::scene::is_no_fill(color) { return; }
            let [r,g,bl,a] = crate::output::rgba(color,p,[0,0,0,255]);
            let [r,g,bl] = [r,g,bl].map(|v| f64::from(v)/255.);
            let ga = pdf.alpha_state(n.opacity * opacity * f64::from(a)/255.);
            let mut stroke = String::new();
            if !append_path_ops(&mut stroke, n.trimmed_path()) { return; }
            writeln!(ops, "q\n/{:?} gs /{ga} gs {r:.6} {g:.6} {bl:.6} RG {:.6} w 1 J 1 j\n{stroke}S\nQ", mix(n),clean(width)).unwrap();
        });
        if !clips.is_empty() { ops.push_str("Q\n"); }
    }

    pdf.finish(b, ops)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pack::editorial_warm, ramp::Stop, scene::Node};

    #[test]
    fn hollow_stroke_does_not_add_black_fill() {
        let p = editorial_warm();
        let mut s = Scene::default();
        let mut n = Node::new("Ring", 0., 0.);
        n.d = "M0 0H80V60H0Z".into();
        n.fill = "none".into();
        n.stroke = Some(crate::scene::StrokeSpec {color:"#1666ae".into(),width:5.});
        s.add(n);
        let pdf = assert_valid_xref(&render(&s,&p,Rect::new(0.,0.,100.,100.)));
        assert!(pdf.contains("RG 5.000000 w"));
        assert!(!pdf.contains(" rg\n"));
    }

    fn stop(offset: f64, color: &str) -> Stop {
        Stop {
            offset,
            color: color.into(),
        }
    }

    fn assert_valid_xref(bytes: &[u8]) -> String {
        let text = String::from_utf8(bytes.to_vec()).expect("PDF output should be valid UTF-8");
        assert!(text.starts_with("%PDF-1.4\n"));
        assert!(text.trim_end().ends_with("%%EOF"));

        let startxref = text
            .rsplit_once("startxref\n")
            .and_then(|(_, rest)| rest.lines().next())
            .and_then(|line| line.parse::<usize>().ok())
            .expect("valid startxref offset");
        assert!(text[startxref..].starts_with("xref\n"));

        let mut lines = text[startxref..].lines();
        assert_eq!(lines.next(), Some("xref"));
        let header: Vec<usize> = lines
            .next()
            .unwrap()
            .split_whitespace()
            .map(|n| n.parse().unwrap())
            .collect();
        assert_eq!(header[0], 0);
        let count = header[1];
        assert_eq!(lines.next(), Some("0000000000 65535 f "));
        for obj_id in 1..count {
            let entry = lines.next().expect("xref entry");
            let off: usize = entry[..10].parse().expect("byte offset");
            assert!(
                text[off..].starts_with(&format!("{obj_id} 0 obj\n")),
                "object {obj_id} not found at xref offset {off}"
            );
        }
        text
    }

    fn decode_ascii_hex_stream(pdf: &str) -> Vec<u8> {
        let after_filter = pdf
            .split_once("/Filter /ASCIIHexDecode")
            .expect("ASCIIHexDecode stream")
            .1;
        let stream_body = after_filter
            .split_once("stream\n")
            .expect("stream start")
            .1
            .split_once('>')
            .expect("ASCIIHex EOD")
            .0;
        let hex: Vec<u8> = stream_body
            .bytes()
            .filter(|b| !b.is_ascii_whitespace())
            .collect();
        assert_eq!(hex.len() % 2, 0);
        hex.chunks_exact(2)
            .map(|pair| {
                let s = std::str::from_utf8(pair).unwrap();
                u8::from_str_radix(s, 16).unwrap()
            })
            .collect()
    }

    #[test]
    fn solid_scene_preserves_crop_transparency_and_blends() {
        let mut s = Scene::default();
        let mut a = Node::new("Circle", 25.0, 24.0);
        a.blend = "multiply".into();
        s.add(a);
        let mut b = Node::new("Triangle", 80.0, 40.0);
        b.blend = "screen".into();
        s.add(b);
        let mut empty = Node::new("Box", 0.0, 0.0);
        empty.d.clear();
        empty.gradient = Some(Ramp {
            radial: false,
            degrees: 90.0,
            stops: vec![stop(0.0, "#000000"), stop(1.0, "#ffffff")],
        });
        s.add(empty);

        let pack = editorial_warm();
        let crop = Rect::new(10.0, 20.0, 450.0, 460.0);
        let bytes = render(&s, &pack, crop);
        let pdf = assert_valid_xref(&bytes);

        assert!(pdf.contains("/MediaBox [0 0 440.000000 440.000000]"));
        assert!(pdf.contains("1 0 0 -1 -10.000000 460.000000 cm\n"));
        assert!(pdf.contains("/Group << /Type /Group /S /Transparency /CS /DeviceRGB >>"));
        assert!(pdf.contains("/Multiply gs"));
        assert!(pdf.contains("/Screen gs"));
        // Empty-path gradient node must be skipped with no shading emitted.
        assert!(!pdf.contains("/Shading"));
        assert!(!pdf.contains("W n"));
    }

    #[test]
    fn linear_gradient_matches_css_degrees_and_linear_light_midpoint() {
        let mut s = Scene::default();
        let mut rect = Node::new("Box", 40.0, 20.0);
        rect.d = "M0 0H200V100H0Z".into(); // bounds: x=[40,240], y=[20,120], center=(140,70)
        rect.gradient = Some(Ramp {
            radial: false,
            degrees: 0.0, // bottom-to-top: (140,120) -> (140,20)
            stops: vec![stop(0.0, "#000000"), stop(1.0, "#ffffff")],
        });
        s.add(rect);

        let pack = editorial_warm();
        let bytes = render(&s, &pack, Rect::new(0.0, 0.0, 300.0, 200.0));
        let pdf = assert_valid_xref(&bytes);

        assert!(pdf.contains("/ShadingType 2"));
        assert!(pdf.contains("/Coords [140.000000 120.000000 140.000000 20.000000]"));
        assert!(pdf.contains("/Extend [true true]"));
        assert!(pdf.contains("W n\n/Sh0 sh\nQ"));

        let samples = decode_ascii_hex_stream(&pdf);
        assert_eq!(samples.len(), SAMPLE_COUNT * 3);
        assert_eq!(&samples[0..3], &[0, 0, 0]);
        // Midpoint in linear light is 0.5 => sRGB 188 (#bcbcbc), matching Ramp::sample.
        let mid = (SAMPLE_COUNT / 2) * 3;
        assert_eq!(&samples[mid..mid + 3], &[188, 188, 188]);
        assert_eq!(&samples[samples.len() - 3..], &[255, 255, 255]);
    }

    #[test]
    fn radial_gradient_shading_and_blend() {
        let mut s = Scene::default();
        let mut rect = Node::new("Box", 30.0, 50.0);
        rect.d = "M0 0H200V100H0Z".into(); // center=(130,100), r=100
        rect.blend = "lighten".into();
        rect.gradient = Some(Ramp {
            radial: true,
            degrees: 33.0,
            stops: vec![stop(0.0, "surface"), stop(1.0, "accent")],
        });
        s.add(rect);

        let pack = editorial_warm();
        let bytes = render(&s, &pack, Rect::new(0.0, 0.0, 300.0, 200.0));
        let pdf = assert_valid_xref(&bytes);

        assert!(pdf.contains("/ShadingType 3"));
        assert!(
            pdf.contains(
                "/Coords [130.000000 100.000000 0.000000 130.000000 100.000000 100.000000]"
            )
        );
        assert!(pdf.contains("/Extend [true true]"));
        assert!(pdf.contains("q\n/Lighten gs\n"));
        assert!(pdf.contains("W n\n/Sh0 sh\nQ"));
    }

    #[test]
    fn pad_ends_and_hard_stops_use_stitching_function() {
        let pack = editorial_warm();
        let mut s = Scene::default();
        let mut rect = Node::new("Box", 0.0, 0.0);
        rect.d = "M0 0H100V100H0Z".into();
        rect.gradient = Some(Ramp {
            radial: false,
            degrees: 90.0,
            stops: vec![
                stop(0.2, "#102030"),
                stop(0.5, "#ff0000"),
                stop(0.5, "#0000ff"),
                stop(0.8, "#abcdef"),
            ],
        });
        s.add(rect);

        let bytes = render(&s, &pack, Rect::new(0.0, 0.0, 100.0, 100.0));
        let pdf = assert_valid_xref(&bytes);

        assert!(pdf.contains("/FunctionType 3"));
        assert!(pdf.contains("/Bounds [0.200000 0.500000 0.800000]"));
        assert!(pdf.contains("/Encode [0 1 0 1 0 1 0 1]"));
        // Pad segments use constant Type 2 functions; interpolating segments use sampled Type 0.
        assert_eq!(pdf.matches("/FunctionType 2").count(), 2);
        assert_eq!(pdf.matches("/FunctionType 0").count(), 2);
    }

    #[test]
    fn pure_hard_stop_splits_at_offset() {
        let pack = editorial_warm();
        let ramp = Ramp {
            radial: false,
            degrees: 90.0,
            stops: vec![stop(0.5, "#ff0000"), stop(0.5, "#0000ff")],
        };
        let segs = build_segments(&ramp, &pack.palette);
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].t0, 0.0);
        assert_eq!(segs[0].t1, 0.5);
        assert_eq!(segs[0].c0, [255, 0, 0]);
        assert_eq!(segs[0].c1, [255, 0, 0]);
        assert_eq!(segs[1].t0, 0.5);
        assert_eq!(segs[1].t1, 1.0);
        assert_eq!(segs[1].c0, [0, 0, 255]);
        assert_eq!(segs[1].c1, [0, 0, 255]);
    }
}
