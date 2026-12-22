//! 2D mesh gradients: a small grid of colored control points rendered as a smooth surface.
//!
//! A mesh has `2..=4` rows and `2..=4` columns of [`MeshPoint`]s in normalized `0..=1` space,
//! listed row by row (top row first, left to right). Point positions may be warped away from the
//! regular grid. Positions blend with Catmull-Rom (an unwarped grid maps to the identity), colors
//! blend with C¹ cubic Hermite in OKLab with flat edge tangents, so meshes stay band-free and soft.

use image::RgbaImage;
use std::sync::Arc;
use vello::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
use serde::{Deserialize, Serialize};

use crate::pack::{Palette, linear_to_srgb, oklab, parse_hex_rgba};

pub const MIN_DIM: u8 = 2;
pub const MAX_DIM: u8 = 4;
/// Longest side of a mesh raster; larger fills are upsampled bilinearly. A 2..=4 point cubic
/// field has no detail a 256 px raster misses, on the canvas or in an export.
pub const MAX_RASTER: u32 = 256;
pub const PRESETS: [&str; 3] = ["liquid_glass", "solarpunk_mist", "synthwave_horizon"];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MeshPoint {
    pub x: f64,
    pub y: f64,
    pub color: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MeshGradient {
    pub rows: u8,
    pub cols: u8,
    pub points: Vec<MeshPoint>,
}

/// Accepts either `{ rows, cols, points }` or `{ "preset": "liquid_glass" }`.
#[derive(Deserialize)]
struct RawMesh {
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    rows: Option<u8>,
    #[serde(default)]
    cols: Option<u8>,
    #[serde(default)]
    points: Option<Vec<MeshPoint>>,
}

impl<'de> Deserialize<'de> for MeshGradient {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let raw = RawMesh::deserialize(d)?;
        let mesh = if let Some(name) = raw.preset.as_deref() {
            MeshGradient::preset(name).ok_or_else(|| {
                serde::de::Error::custom(format!(
                    "unknown mesh preset '{name}' (use {})",
                    PRESETS.join(", ")
                ))
            })?
        } else {
            let (Some(rows), Some(cols), Some(points)) = (raw.rows, raw.cols, raw.points) else {
                return Err(serde::de::Error::custom(
                    "mesh needs rows, cols and points, or a preset",
                ));
            };
            MeshGradient::new(rows, cols, points).map_err(serde::de::Error::custom)?
        };
        Ok(mesh)
    }
}

fn valid_color_ref(c: &str) -> bool {
    let t = c.trim();
    if t.starts_with('#') {
        return parse_hex_rgba(t).is_some();
    }
    !t.is_empty()
        && t.len() <= 64
        && t
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
}

impl MeshGradient {
    /// Validates dimensions, point count, finite coordinates and color references.
    /// Coordinates are clamped into `0..=1`.
    pub fn new(rows: u8, cols: u8, mut points: Vec<MeshPoint>) -> Result<Self, String> {
        if !(MIN_DIM..=MAX_DIM).contains(&rows) || !(MIN_DIM..=MAX_DIM).contains(&cols) {
            return Err(format!(
                "mesh rows and cols must each be {MIN_DIM}..={MAX_DIM} (got {rows}x{cols})"
            ));
        }
        let want = rows as usize * cols as usize;
        if points.len() != want {
            return Err(format!(
                "mesh {rows}x{cols} needs {want} points (got {})",
                points.len()
            ));
        }
        for (i, pt) in points.iter_mut().enumerate() {
            if !pt.x.is_finite() || !pt.y.is_finite() {
                return Err(format!("mesh point {i} has a non-finite position"));
            }
            pt.x = pt.x.clamp(0.0, 1.0);
            pt.y = pt.y.clamp(0.0, 1.0);
            pt.color = pt.color.trim().to_owned();
            if !valid_color_ref(&pt.color) {
                return Err(format!(
                    "mesh point {i} color '{}' must be a palette token, #RRGGBB or #RRGGBBAA",
                    pt.color
                ));
            }
        }
        Ok(Self { rows, cols, points })
    }

    /// A regular grid with the given colors (row-major).
    pub fn grid(rows: u8, cols: u8, colors: &[&str]) -> Result<Self, String> {
        let mut points = Vec::with_capacity(colors.len());
        for (i, c) in colors.iter().enumerate() {
            let (r, col) = (i / cols.max(1) as usize, i % cols.max(1) as usize);
            points.push(MeshPoint {
                x: col as f64 / (cols.max(2) - 1) as f64,
                y: r as f64 / (rows.max(2) - 1) as f64,
                color: (*c).to_owned(),
            });
        }
        Self::new(rows, cols, points)
    }

    pub fn preset(name: &str) -> Option<Self> {
        let key = name.trim().to_ascii_lowercase().replace(['-', ' '], "_");
        let mut m = match key.as_str() {
            "liquid_glass" => Self::grid(
                3,
                3,
                &[
                    "#dff3ff", "#a9c8ff", "#f4e9ff", //
                    "#8fd3ff", "#ffffff", "#c6b6ff", //
                    "#5aa6f0", "#b9e6ff", "#8e7cf2",
                ],
            ),
            "solarpunk_mist" => Self::grid(
                3,
                3,
                &[
                    "#f6f1c9", "#d8efb4", "#bfe6d0", //
                    "#9fd59a", "#f2e7a8", "#7fc8b4", //
                    "#4f9f78", "#a6d98c", "#3f8a86",
                ],
            ),
            "synthwave_horizon" => Self::grid(
                3,
                2,
                &[
                    "#1a0b3d", "#2b0f5c", //
                    "#ff3d9a", "#ff8a3d", //
                    "#3a0f63", "#12062e",
                ],
            ),
            _ => return None,
        }
        .ok()?;
        // Gentle warps give the curated presets their liquid look.
        match key.as_str() {
            "liquid_glass" => {
                m.points[4].x = 0.42;
                m.points[4].y = 0.46;
            }
            "solarpunk_mist" => {
                m.points[4].x = 0.58;
                m.points[4].y = 0.4;
            }
            "synthwave_horizon" => {
                m.points[2].y = 0.56;
                m.points[3].y = 0.48;
            }
            _ => {}
        }
        Some(m)
    }

    fn at(&self, r: usize, c: usize) -> &MeshPoint {
        &self.points[r * self.cols as usize + c]
    }

    fn is_regular(&self) -> bool {
        let (rows, cols) = (self.rows as usize, self.cols as usize);
        (0..rows).all(|r| {
            (0..cols).all(|c| {
                let p = self.at(r, c);
                (p.x - c as f64 / (cols - 1) as f64).abs() < 1e-9
                    && (p.y - r as f64 / (rows - 1) as f64).abs() < 1e-9
            })
        })
    }

    /// Short human/agent summary, e.g. `3x3 mesh`.
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "rows": self.rows,
            "cols": self.cols,
            "points": self.points.len(),
            "colors": self.points.iter().map(|p| p.color.as_str()).collect::<Vec<_>>(),
        })
    }

    /// Pixel size for a mesh raster covering `w × h` document px at `scale`, capped to
    /// [`MAX_RASTER`] on the longest side so tiny or huge fills never over-allocate.
    pub fn raster_size(w: f64, h: f64, scale: f64) -> (u32, u32) {
        let s = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let (mut pw, mut ph) = (
            (w.abs() * s).ceil().max(2.0),
            (h.abs() * s).ceil().max(2.0),
        );
        if !pw.is_finite() || !ph.is_finite() {
            return (2, 2);
        }
        let longest = pw.max(ph);
        if longest > MAX_RASTER as f64 {
            let k = MAX_RASTER as f64 / longest;
            pw = (pw * k).round().max(2.0);
            ph = (ph * k).round().max(2.0);
        }
        (pw as u32, ph as u32)
    }

    /// Resolves each point to straight (non-premultiplied) OKLab + alpha.
    fn resolved(&self, palette: &Palette) -> Vec<[f64; 4]> {
        self.points
            .iter()
            .map(|p| {
                let rgba = resolve_rgba(&p.color, palette);
                let [l, a, b] = oklab([rgba[0], rgba[1], rgba[2]]);
                [l, a, b, f64::from(rgba[3]) / 255.0]
            })
            .collect()
    }

    /// Straight-alpha RGBA color at normalized fill coordinates `(x, y)` in `0..=1`.
    #[cfg(test)]
    pub fn sample(&self, palette: &Palette, x: f64, y: f64) -> [u8; 4] {
        let field = Field::new(self, palette);
        let (x, y) = (x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        let (u, v) = if self.is_regular() { (x, y) } else { field.invert(x, y, (x, y)) };
        to_rgba8(field.color(u, v), 0.0)
    }

    /// Renders the mesh into a `w × h` straight-alpha image (pixel centers sampled).
    pub fn render(&self, palette: &Palette, w: u32, h: u32) -> RgbaImage {
        let (w, h) = (w.max(1), h.max(1));
        let field = Field::new(self, palette);
        let (rows, cols) = (field.rows, field.cols);
        let mut buf = vec![0u8; w as usize * h as usize * 4];
        if self.is_regular() {
            // Separable: per-column weights once, per-row blend of the grid once, then a
            // `cols`-term dot product per pixel.
            let wu: Vec<[f64; 4]> = (0..w)
                .map(|px| hermite_weights((px as f64 + 0.5) / w as f64, cols))
                .collect();
            for py in 0..h {
                let wv = hermite_weights((py as f64 + 0.5) / h as f64, rows);
                let mut row = [[0.0f64; 4]; MAX_DIM as usize];
                for (c, out) in row.iter_mut().enumerate().take(cols) {
                    for (r, &k) in wv.iter().enumerate().take(rows) {
                        let lab = &field.lab[r * cols + c];
                        for ch in 0..4 {
                            out[ch] += k * lab[ch];
                        }
                    }
                }
                let line = &mut buf[(py * w) as usize * 4..((py + 1) * w) as usize * 4];
                for (px, (wx, dst)) in wu.iter().zip(line.chunks_exact_mut(4)).enumerate() {
                    let mut col = [0.0; 4];
                    for (c, &k) in wx.iter().enumerate().take(cols) {
                        for ch in 0..4 {
                            col[ch] += k * row[c][ch];
                        }
                    }
                    dst.copy_from_slice(&to_rgba8(col, dither(px as u32, py)));
                }
            }
        } else {
            // Newton starts from a linear prediction off the two pixels to the left (the row
            // above for a row's first pixel), so it usually lands within one step.
            let mut row_start: Option<(f64, f64)> = None;
            for py in 0..h {
                let y = (py as f64 + 0.5) / h as f64;
                let line = &mut buf[(py * w) as usize * 4..((py + 1) * w) as usize * 4];
                let (mut prev, mut prev2) = ((0.0, 0.0), (0.0, 0.0));
                for (px, dst) in line.chunks_exact_mut(4).enumerate() {
                    let x = (px as f64 + 0.5) / w as f64;
                    let guess = match px {
                        0 => row_start.unwrap_or((x, y)),
                        1 => prev,
                        _ => (
                            (2.0 * prev.0 - prev2.0).clamp(0.0, 1.0),
                            (2.0 * prev.1 - prev2.1).clamp(0.0, 1.0),
                        ),
                    };
                    let uv = field.invert(x, y, guess);
                    if px == 0 {
                        row_start = Some(uv);
                    }
                    (prev2, prev) = (prev, uv);
                    dst.copy_from_slice(&to_rgba8(field.color(uv.0, uv.1), dither(px as u32, py)));
                }
            }
        }
        RgbaImage::from_raw(w, h, buf).expect("buffer sized w*h*4")
    }

    /// [`Self::render`] through a small per-thread LRU keyed by geometry, resolved colors and
    /// size, so redraws of an unchanged mesh (pan, zoom, hover, still frames) reuse the pixels
    /// and the same image handle (the GPU keeps its upload).
    pub fn render_cached(&self, palette: &Palette, w: u32, h: u32) -> ImageData {
        let (w, h) = (w.max(1), h.max(1));
        let key = CacheKey::new(self, palette, w, h);
        if let Some(hit) = MESH_CACHE.with(|c| c.borrow_mut().get(&key)) {
            return hit;
        }
        let img = self.render(palette, w, h);
        let data = ImageData {
            data: Blob::from(img.into_raw()),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: w,
            height: h,
        };
        MESH_CACHE.with(|c| c.borrow_mut().put(key, data.clone()));
        data
    }

    /// The mesh over `bounds`, clipped to `path` (same coordinate space as `bounds`), as a
    /// `w × h` straight-alpha image: pixels outside the path are transparent. Cached per thread
    /// by mesh, resolved colors, path geometry, bounds and size, so redraws of an unchanged
    /// shape (pan, zoom, hover) reuse the same image.
    pub fn render_masked_cached(
        &self,
        palette: &Palette,
        path: &kurbo::BezPath,
        bounds: kurbo::Rect,
        w: u32,
        h: u32,
    ) -> Arc<RgbaImage> {
        use std::hash::{Hash, Hasher};
        let (w, h) = (w.clamp(1, u16::MAX as u32), h.clamp(1, u16::MAX as u32));
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for el in path.elements() {
            std::mem::discriminant(el).hash(&mut hasher);
            for pt in el_points(*el) {
                (pt.x.to_bits(), pt.y.to_bits()).hash(&mut hasher);
            }
        }
        [bounds.x0, bounds.y0, bounds.x1, bounds.y1].map(f64::to_bits).hash(&mut hasher);
        let key = (CacheKey::new(self, palette, w, h), hasher.finish());
        if let Some(hit) = MASKED_CACHE.with(|c| c.borrow_mut().get(&key)) {
            return hit;
        }
        let img = Arc::new(self.render_masked(palette, path, bounds, w, h));
        MASKED_CACHE.with(|c| c.borrow_mut().put(key, img.clone()));
        img
    }

    fn render_masked(
        &self,
        palette: &Palette,
        path: &kurbo::BezPath,
        bounds: kurbo::Rect,
        w: u32,
        h: u32,
    ) -> RgbaImage {
        use kurbo::Affine;
        use vello_cpu::{Pixmap, RenderContext, Resources, peniko::ImageAlphaType as Alpha};
        let data = self.render_cached(palette, w, h);
        let (bw, bh) = (bounds.width().max(1e-6), bounds.height().max(1e-6));
        let mut ctx = RenderContext::new(w as u16, h as u16);
        ctx.set_transform(
            Affine::scale_non_uniform(w as f64 / bw, h as f64 / bh)
                * Affine::translate((-bounds.x0, -bounds.y0)),
        );
        ctx.set_paint(vello_cpu::Image {
            image: vello_cpu::ImageSource::from_peniko_image_data(&data),
            sampler: vello_cpu::peniko::ImageSampler {
                x_extend: vello_cpu::peniko::Extend::Pad,
                y_extend: vello_cpu::peniko::Extend::Pad,
                quality: vello_cpu::peniko::ImageQuality::Medium,
                alpha: 1.0,
            },
        });
        ctx.set_paint_transform(
            Affine::translate((bounds.x0, bounds.y0))
                * Affine::scale_non_uniform(bw / w as f64, bh / h as f64),
        );
        ctx.fill_path(path);
        ctx.flush();
        let mut pix = Pixmap::new(w as u16, h as u16);
        ctx.render(&mut pix, &mut Resources::new());
        RgbaImage::from_raw(w, h, pix.take_rgba8(Alpha::Alpha)).expect("buffer sized w*h*4")
    }

    /// The mesh as a `w × h` PNG `data:` URI (for SVG, TSX and other text exports).
    pub fn to_png_data_uri(&self, palette: &Palette, w: u32, h: u32) -> Result<String, String> {
        use image::ImageEncoder;
        let (w, h) = (w.max(1), h.max(1));
        let data = self.render_cached(palette, w, h);
        let mut png = Vec::new();
        image::codecs::png::PngEncoder::new(&mut png)
            .write_image(data.data.data(), w, h, image::ExtendedColorType::Rgba8)
            .map_err(|e| format!("mesh PNG: {e}"))?;
        Ok(format!(
            "data:image/png;base64,{}",
            crate::encoding::base64_encode(&png)
        ))
    }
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

/// Masked mesh renders a thread keeps (32 × 256² RGBA = 8 MiB at most).
const MASKED_ENTRIES: usize = 32;

thread_local! {
    static MASKED_CACHE: std::cell::RefCell<MaskedCache> = const {
        std::cell::RefCell::new(MaskedCache { entries: std::collections::VecDeque::new() })
    };
}

/// Most recently used first; evicts from the back past [`MASKED_ENTRIES`].
struct MaskedCache {
    entries: std::collections::VecDeque<((CacheKey, u64), Arc<RgbaImage>)>,
}

impl MaskedCache {
    fn get(&mut self, key: &(CacheKey, u64)) -> Option<Arc<RgbaImage>> {
        let i = self.entries.iter().position(|(k, _)| k == key)?;
        let hit = self.entries.remove(i)?;
        let img = hit.1.clone();
        self.entries.push_front(hit);
        Some(img)
    }

    fn put(&mut self, key: (CacheKey, u64), img: Arc<RgbaImage>) {
        self.entries.push_front((key, img));
        self.entries.truncate(MASKED_ENTRIES);
    }
}

/// Entries and bytes a thread's mesh cache keeps (64 × 256² RGBA = 16 MiB).
const CACHE_ENTRIES: usize = 64;
const CACHE_BYTES: usize = 16 << 20;

thread_local! {
    static MESH_CACHE: std::cell::RefCell<MeshCache> = const {
        std::cell::RefCell::new(MeshCache { entries: std::collections::VecDeque::new(), bytes: 0 })
    };
}

/// Exact identity of a render: dimensions, point positions (bits) and resolved RGBA.
#[derive(Clone, PartialEq, Eq)]
struct CacheKey {
    dims: (u8, u8, u32, u32),
    points: [(u64, u64, [u8; 4]); (MAX_DIM as usize) * (MAX_DIM as usize)],
}

impl CacheKey {
    fn new(mesh: &MeshGradient, palette: &Palette, w: u32, h: u32) -> Self {
        let mut points = [(0, 0, [0; 4]); (MAX_DIM as usize) * (MAX_DIM as usize)];
        for (slot, p) in points.iter_mut().zip(&mesh.points) {
            *slot = (p.x.to_bits(), p.y.to_bits(), resolve_rgba(&p.color, palette));
        }
        Self { dims: (mesh.rows, mesh.cols, w, h), points }
    }
}

/// Most recently used first; evicts from the back past [`CACHE_ENTRIES`] or [`CACHE_BYTES`].
struct MeshCache {
    entries: std::collections::VecDeque<(CacheKey, ImageData)>,
    bytes: usize,
}

impl MeshCache {
    fn get(&mut self, key: &CacheKey) -> Option<ImageData> {
        let i = self.entries.iter().position(|(k, _)| k == key)?;
        let hit = self.entries.remove(i)?;
        let data = hit.1.clone();
        self.entries.push_front(hit);
        Some(data)
    }

    fn put(&mut self, key: CacheKey, data: ImageData) {
        self.bytes += data.data.len();
        self.entries.push_front((key, data));
        while self.entries.len() > CACHE_ENTRIES || (self.bytes > CACHE_BYTES && self.entries.len() > 1) {
            if let Some((_, old)) = self.entries.pop_back() {
                self.bytes -= old.data.len();
            }
        }
    }
}

/// A mesh resolved for evaluation: OKLab + alpha colors and positions, row-major.
struct Field {
    rows: usize,
    cols: usize,
    lab: Vec<[f64; 4]>,
    pos: Vec<(f64, f64)>,
}

impl Field {
    fn new(mesh: &MeshGradient, palette: &Palette) -> Self {
        Self {
            rows: mesh.rows as usize,
            cols: mesh.cols as usize,
            lab: mesh.resolved(palette),
            pos: mesh.points.iter().map(|p| (p.x, p.y)).collect(),
        }
    }

    /// Straight OKLab + alpha at parameter `(u, v)`: C¹ Hermite along rows, then columns.
    fn color(&self, u: f64, v: f64) -> [f64; 4] {
        let (wu, wv) = (hermite_weights(u, self.cols), hermite_weights(v, self.rows));
        let mut out = [0.0; 4];
        for (r, &kv) in wv.iter().enumerate().take(self.rows) {
            if kv == 0.0 {
                continue;
            }
            for (c, &ku) in wu.iter().enumerate().take(self.cols) {
                let k = kv * ku;
                let lab = &self.lab[r * self.cols + c];
                for ch in 0..4 {
                    out[ch] += k * lab[ch];
                }
            }
        }
        out
    }

    /// Position at `(u, v)` (Catmull-Rom with linear end extrapolation) and its Jacobian
    /// `[dx/du, dy/du, dx/dv, dy/dv]`.
    fn position(&self, u: f64, v: f64) -> ((f64, f64), [f64; 4]) {
        let (wu, du) = catmull_weights(u, self.cols);
        let (wv, dv) = catmull_weights(v, self.rows);
        let (mut x, mut y) = (0.0, 0.0);
        let mut j = [0.0; 4];
        for r in 0..self.rows {
            for c in 0..self.cols {
                let (px, py) = self.pos[r * self.cols + c];
                let (k, ku, kv) = (wv[r] * wu[c], wv[r] * du[c], dv[r] * wu[c]);
                x += k * px;
                y += k * py;
                j[0] += ku * px;
                j[1] += ku * py;
                j[2] += kv * px;
                j[3] += kv * py;
            }
        }
        ((x, y), j)
    }

    /// Finds `(u, v)` whose warped position lands on `(x, y)`: Newton with the exact Jacobian
    /// from `guess` (a neighbor's answer, so it usually converges in one or two steps).
    fn invert(&self, x: f64, y: f64, guess: (f64, f64)) -> (f64, f64) {
        let (mut u, mut v) = guess;
        for _ in 0..8 {
            let ((px, py), [j00, j10, j01, j11]) = self.position(u, v);
            let (ex, ey) = (px - x, py - y);
            if ex.abs() < 1e-6 && ey.abs() < 1e-6 {
                break;
            }
            let det = j00 * j11 - j01 * j10;
            if det.abs() < 1e-12 {
                break;
            }
            let (su, sv) = ((j11 * ex - j01 * ey) / det, (-j10 * ex + j00 * ey) / det);
            u = (u - su).clamp(0.0, 1.0);
            v = (v - sv).clamp(0.0, 1.0);
            // Quadratic convergence: after a step this small the residual is far below the
            // tolerance, so skip the confirming evaluation.
            if su.abs() < 1e-5 && sv.abs() < 1e-5 {
                break;
            }
        }
        (u, v)
    }
}

/// Palette token, `#RRGGBB` or `#RRGGBBAA`; unknown references fall back to neutral gray.
pub fn resolve_rgba(color: &str, palette: &Palette) -> [u8; 4] {
    let raw = palette.get(color).unwrap_or(color);
    parse_hex_rgba(raw).unwrap_or([128, 128, 128, 255])
}

/// Interval index and fraction for parameter `t` over `n` points.
fn span(t: f64, n: usize) -> (usize, f64) {
    let s = t.clamp(0.0, 1.0) * (n - 1) as f64;
    let i = (s.floor() as usize).min(n - 2);
    (i, s - i as f64)
}

/// Weights of the `n` control values for C¹ cubic Hermite at `t`, with Catmull-Rom tangents
/// inside and flat (zero) tangents at the edges.
fn hermite_weights(t: f64, n: usize) -> [f64; 4] {
    let (i, f) = span(t, n);
    let (f2, f3) = (f * f, f * f * f);
    let (h00, h10, h01, h11) = (2.0 * f3 - 3.0 * f2 + 1.0, f3 - 2.0 * f2 + f, -2.0 * f3 + 3.0 * f2, f3 - f2);
    let mut w = [0.0; 4];
    w[i] += h00;
    w[i + 1] += h01;
    if i > 0 && i + 1 < n {
        w[i + 1] += 0.5 * h10;
        w[i - 1] -= 0.5 * h10;
    }
    if i + 2 < n {
        w[i + 2] += 0.5 * h11;
        w[i] -= 0.5 * h11;
    }
    w
}

/// Weights of the `n` control points for Catmull-Rom at `t` (phantom end points extrapolated
/// linearly) and their derivatives with respect to `t`.
fn catmull_weights(t: f64, n: usize) -> ([f64; 4], [f64; 4]) {
    let (i, f) = span(t, n);
    let (f2, f3) = (f * f, f * f * f);
    let c = [
        0.5 * (-f + 2.0 * f2 - f3),
        0.5 * (2.0 - 5.0 * f2 + 3.0 * f3),
        0.5 * (f + 4.0 * f2 - 3.0 * f3),
        0.5 * (-f2 + f3),
    ];
    let span_len = (n - 1) as f64;
    let d = [
        0.5 * (-1.0 + 4.0 * f - 3.0 * f2) * span_len,
        0.5 * (-10.0 * f + 9.0 * f2) * span_len,
        0.5 * (1.0 + 8.0 * f - 9.0 * f2) * span_len,
        0.5 * (-2.0 * f + 3.0 * f2) * span_len,
    ];
    let (mut w, mut dw) = ([0.0; 4], [0.0; 4]);
    for k in 0..4 {
        let idx = i as isize - 1 + k as isize;
        let mut add = |j: usize, s: f64| {
            w[j] += s * c[k];
            dw[j] += s * d[k];
        };
        if idx < 0 {
            add(0, 2.0);
            add(1, -1.0);
        } else if idx >= n as isize {
            add(n - 1, 2.0);
            add(n - 2, -1.0);
        } else {
            add(idx as usize, 1.0);
        }
    }
    (w, dw)
}

/// Deterministic sub-LSB dither in `-0.5..0.5` that breaks up 8-bit banding.
fn dither(x: u32, y: u32) -> f64 {
    let mut h = x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841);
    h ^= h >> 13;
    h = h.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 16;
    (h & 0xffff) as f64 / 65535.0 - 0.5
}

fn to_rgba8(c: [f64; 4], dither: f64) -> [u8; 4] {
    let [ll, a, b, alpha] = c;
    let l = (ll + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (ll - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (ll - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    let lin = [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ];
    let q = |v: f64| (v * 255.0 + dither).round().clamp(0.0, 255.0) as u8;
    let [r, g, bl] = lin.map(|v| q(linear_to_srgb(v.clamp(0.0, 1.0))));
    [r, g, bl, q(alpha.clamp(0.0, 1.0))]
}

/// Interpolates two meshes of matching `rows × cols`: positions linearly, colors in OKLab + alpha.
/// Returns `None` when dimensions differ.
pub fn lerp(a: &MeshGradient, b: &MeshGradient, palette: &Palette, t: f64) -> Option<MeshGradient> {
    if a.rows != b.rows || a.cols != b.cols || a.points.len() != b.points.len() {
        return None;
    }
    let t = t.clamp(0.0, 1.0);
    let points = a
        .points
        .iter()
        .zip(&b.points)
        .map(|(pa, pb)| {
            let color = if pa.color == pb.color {
                pa.color.clone()
            } else {
                let ca = resolve_rgba(&pa.color, palette);
                let cb = resolve_rgba(&pb.color, palette);
                // Fading to transparent keeps the visible end's hue (no muddy black).
                let rgb_a = if ca[3] == 0 && cb[3] > 0 { cb } else { ca };
                let rgb_b = if cb[3] == 0 && ca[3] > 0 { ca } else { cb };
                let la = oklab([rgb_a[0], rgb_a[1], rgb_a[2]]);
                let lb = oklab([rgb_b[0], rgb_b[1], rgb_b[2]]);
                let mix = |i: usize| la[i] + (lb[i] - la[i]) * t;
                let alpha = f64::from(ca[3]) + (f64::from(cb[3]) - f64::from(ca[3])) * t;
                let [r, g, bl, al] = to_rgba8([mix(0), mix(1), mix(2), alpha / 255.0], 0.0);
                if al == 255 {
                    format!("#{r:02x}{g:02x}{bl:02x}")
                } else {
                    format!("#{r:02x}{g:02x}{bl:02x}{al:02x}")
                }
            };
            MeshPoint {
                x: (pa.x + (pb.x - pa.x) * t).clamp(0.0, 1.0),
                y: (pa.y + (pb.y - pa.y) * t).clamp(0.0, 1.0),
                color,
            }
        })
        .collect();
    Some(MeshGradient {
        rows: a.rows,
        cols: a.cols,
        points,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pal() -> Palette {
        crate::pack::editorial_warm().palette
    }

    fn corners() -> MeshGradient {
        MeshGradient::grid(2, 2, &["#ff0000", "#00ff00", "#0000ff", "#ffffff"]).unwrap()
    }

    #[test]
    fn validates_dimensions_points_and_colors() {
        assert!(MeshGradient::grid(1, 2, &["#000000", "#ffffff"]).is_err());
        assert!(MeshGradient::grid(5, 2, &["#000000"; 10]).is_err());
        assert!(MeshGradient::new(2, 2, vec![]).unwrap_err().contains("needs 4 points"));
        let bad = MeshGradient::new(
            2,
            2,
            (0..4)
                .map(|i| MeshPoint {
                    x: if i == 0 { f64::NAN } else { 0.0 },
                    y: 0.0,
                    color: "#000000".into(),
                })
                .collect(),
        );
        assert!(bad.unwrap_err().contains("non-finite"));
        assert!(MeshGradient::grid(2, 2, &["#zz0000", "#000000", "#000000", "#000000"]).is_err());
        assert!(MeshGradient::grid(2, 2, &["not a token!", "#000000", "#000000", "#000000"]).is_err());
        let clamped = MeshGradient::new(
            2,
            2,
            (0..4)
                .map(|_| MeshPoint {
                    x: 3.0,
                    y: -1.0,
                    color: "accent".into(),
                })
                .collect(),
        )
        .unwrap();
        assert!(clamped.points.iter().all(|p| p.x == 1.0 && p.y == 0.0));
        for r in 2..=4u8 {
            for c in 2..=4u8 {
                let n = r as usize * c as usize;
                assert!(MeshGradient::grid(r, c, &vec!["#123456"; n]).is_ok());
            }
        }
    }

    #[test]
    fn presets_are_valid_and_distinct() {
        let mut seen = Vec::new();
        for name in PRESETS {
            let m = MeshGradient::preset(name).expect(name);
            assert!(MeshGradient::new(m.rows, m.cols, m.points.clone()).is_ok());
            let img = m.render(&pal(), 24, 24);
            let center = img.get_pixel(12, 12).0;
            assert!(!seen.contains(&center), "{name} looks like another preset");
            seen.push(center);
        }
        assert!(MeshGradient::preset("Liquid-Glass").is_some());
        assert!(MeshGradient::preset("nope").is_none());
    }

    #[test]
    fn corners_hit_their_colors_and_center_blends_smoothly() {
        let m = corners();
        let p = pal();
        let near = |a: [u8; 4], b: [u8; 4], tol: i32| {
            a.iter().zip(b).all(|(x, y)| (i32::from(*x) - i32::from(y)).abs() <= tol)
        };
        assert!(near(m.sample(&p, 0.0, 0.0), [255, 0, 0, 255], 1));
        assert!(near(m.sample(&p, 1.0, 0.0), [0, 255, 0, 255], 1));
        assert!(near(m.sample(&p, 0.0, 1.0), [0, 0, 255, 255], 1));
        assert!(near(m.sample(&p, 1.0, 1.0), [255, 255, 255, 255], 1));
        let center = m.sample(&p, 0.5, 0.5);
        for c in &center[..3] {
            assert!((60..=230).contains(c), "center {center:?} should blend all four");
        }
        // Band-free: neighbouring pixels along a row never jump more than a few levels.
        let img = m.render(&p, 128, 128);
        for y in [0u32, 40, 64, 100, 127] {
            for x in 1..128 {
                let (a, b) = (img.get_pixel(x - 1, y).0, img.get_pixel(x, y).0);
                for ch in 0..3 {
                    assert!((i32::from(a[ch]) - i32::from(b[ch])).abs() <= 8, "jump at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn warped_points_move_the_color_field() {
        let p = pal();
        let flat = MeshGradient::grid(
            3,
            3,
            &["#000000", "#000000", "#000000", "#000000", "#ffffff", "#000000", "#000000", "#000000", "#000000"],
        )
        .unwrap();
        let mut warped = flat.clone();
        warped.points[4].x = 0.3;
        warped.points[4].y = 0.3;
        let lum = |c: [u8; 4]| c[0] as i32;
        assert!(lum(warped.sample(&p, 0.3, 0.3)) > lum(flat.sample(&p, 0.3, 0.3)) + 40);
        assert!(lum(warped.sample(&p, 0.3, 0.3)) >= 245);
    }

    #[test]
    fn resolves_tokens_and_rgba_hex() {
        let p = pal();
        let accent = parse_hex_rgba(p.get("accent").unwrap()).unwrap();
        let m = MeshGradient::grid(2, 2, &["accent", "accent", "#ff000080", "#ff000080"]).unwrap();
        let top = m.sample(&p, 0.0, 0.0);
        for ch in 0..3 {
            assert!((i32::from(top[ch]) - i32::from(accent[ch])).abs() <= 1);
        }
        let bottom = m.sample(&p, 0.0, 1.0);
        assert!((i32::from(bottom[3]) - 128).abs() <= 1, "alpha {bottom:?}");
        assert!(bottom[0] >= 250 && bottom[1] <= 2);
    }

    #[test]
    fn serde_round_trips_and_accepts_presets() {
        let m = corners();
        let json = serde_json::to_value(&m).unwrap();
        assert_eq!(json["rows"], 2);
        assert!(json.get("preset").is_none());
        let back: MeshGradient = serde_json::from_value(json).unwrap();
        assert_eq!(back, m);
        let preset: MeshGradient =
            serde_json::from_value(serde_json::json!({ "preset": "synthwave_horizon" })).unwrap();
        assert_eq!((preset.rows, preset.cols), (3, 2));
        assert!(serde_json::from_value::<MeshGradient>(serde_json::json!({ "preset": "x" })).is_err());
        assert!(
            serde_json::from_value::<MeshGradient>(serde_json::json!({ "rows": 2, "cols": 2, "points": [] }))
                .is_err()
        );
        // Existing nodes without a mesh still load and save without one.
        let node = crate::scene::Node::new("Square", 0.0, 0.0);
        let v = serde_json::to_value(&node).unwrap();
        assert!(v.get("mesh").is_none());
        let n2: crate::scene::Node = serde_json::from_value(v).unwrap();
        assert!(n2.mesh.is_none());
    }

    #[test]
    fn masked_render_clips_to_a_triangle_and_caches() {
        let p = pal();
        let m = corners();
        let tri = kurbo::BezPath::from_svg("M50 0L100 100L0 100Z").unwrap();
        let bounds = kurbo::Rect::new(0.0, 0.0, 100.0, 100.0);
        let img = m.render_masked_cached(&p, &tri, bounds, 64, 64);
        assert_eq!(img.dimensions(), (64, 64));
        let inside = img.get_pixel(32, 56).0;
        assert_eq!(inside[3], 255, "inside {inside:?}");
        assert!(inside[..3].iter().any(|&c| c > 40), "inside colored {inside:?}");
        assert_eq!(img.get_pixel(1, 1).0[3], 0);
        assert_eq!(img.get_pixel(62, 1).0[3], 0);
        let again = m.render_masked_cached(&p, &tri, bounds, 64, 64);
        assert!(Arc::ptr_eq(&img, &again));
        let diamond = kurbo::BezPath::from_svg("M50 0L100 50L50 100L0 50Z").unwrap();
        let other = m.render_masked_cached(&p, &diamond, bounds, 64, 64);
        assert!(!Arc::ptr_eq(&img, &other));
        assert_eq!(other.get_pixel(32, 32).0[3], 255);
        assert_eq!(other.get_pixel(1, 62).0[3], 0);
    }

    #[test]
    fn png_data_uri_decodes_to_the_mesh() {
        let uri = corners().to_png_data_uri(&pal(), 16, 8).unwrap();
        assert!(uri.starts_with("data:image/png;base64,iVBORw0KGgo"));
    }

    #[test]
    fn raster_size_tracks_bounds_and_caps() {
        assert_eq!(MeshGradient::raster_size(100.0, 50.0, 2.0), (200, 100));
        assert_eq!(MeshGradient::raster_size(0.2, 0.2, 1.0), (2, 2));
        let (w, h) = MeshGradient::raster_size(8000.0, 2000.0, 2.0);
        assert_eq!(w, MAX_RASTER);
        assert!(h <= MAX_RASTER / 4 + 1);
    }

    #[test]
    fn lerp_interpolates_positions_and_colors() {
        let p = pal();
        let a = MeshGradient::grid(2, 2, &["#000000", "#000000", "#000000", "#000000"]).unwrap();
        let mut b = MeshGradient::grid(2, 2, &["#ffffff", "#ffffff", "#ffffff", "#ffffff00"]).unwrap();
        b.points[0].x = 0.5;
        let mid = lerp(&a, &b, &p, 0.5).unwrap();
        assert!((mid.points[0].x - 0.25).abs() < 1e-9);
        let c = resolve_rgba(&mid.points[0].color, &p);
        assert!((90..=140).contains(&c[0]), "{c:?}");
        let c3 = resolve_rgba(&mid.points[3].color, &p);
        assert!((120..=135).contains(&c3[3]), "{c3:?}");
        let other = MeshGradient::preset("liquid_glass").unwrap();
        assert!(lerp(&a, &other, &p, 0.5).is_none());
    }
}
