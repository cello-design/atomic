//! Safe project-local raster image assets (`images/<sha>.png`) for Atomic image layers & fills.
use crate::pack::atomic_write;
use image::{ImageFormat, RgbaImage};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::Cursor,
    path::{Component, Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

const MAX_IMPORT_BYTES: usize = 32 * 1024 * 1024;
const MAX_DIMENSION: u32 = 4096;
const MAX_DECODED_PIXELS: u64 = 64_000_000;
const MAX_DECODED_ALLOC_BYTES: u64 = (MAX_DIMENSION as u64) * (MAX_DIMENSION as u64) * 4 + (4 * 1024 * 1024);
const MAX_RGBA_CACHE_ENTRIES: usize = 64;
const MAX_RGBA_CACHE_BYTES: usize = 256 * 1024 * 1024;

fn is_unc_or_device_path(path: &Path) -> bool {
    let raw = path.as_os_str().to_string_lossy();
    raw.starts_with("\\\\")
        || raw.starts_with("//")
        || raw.starts_with("\\\\?\\")
        || raw.starts_with("\\\\.\\")
}

fn image_decode_limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_DIMENSION);
    limits.max_image_height = Some(MAX_DIMENSION);
    limits.max_alloc = Some(MAX_DECODED_ALLOC_BYTES);
    limits
}

/// Validates compressed byte size, image header dimensions, pixel budget, and decoder allocation
/// limits BEFORE decoding any RGBA pixels so decompression bombs cannot OOM the process.
fn decode_rgba_bounded(raw: &[u8]) -> Result<RgbaImage, String> {
    if raw.is_empty() {
        return Err("Image data is empty".into());
    }
    if raw.len() > MAX_IMPORT_BYTES {
        return Err("Image exceeds 32 MiB limit".into());
    }
    let mut header_reader = image::ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|e| format!("Unsupported or corrupt image: {e}"))?;
    header_reader.limits(image_decode_limits());
    let (w, h) = header_reader
        .into_dimensions()
        .map_err(|e| format!("Invalid image dimensions: {e}"))?;
    let pixels = (w as u64).saturating_mul(h as u64);
    if w == 0 || h == 0 || w > MAX_DIMENSION || h > MAX_DIMENSION || pixels > MAX_DECODED_PIXELS {
        return Err(format!(
            "Image dimensions {w}×{h} out of range (1..={MAX_DIMENSION}, max {MAX_DECODED_PIXELS} px)"
        ));
    }

    let mut decode_reader = image::ImageReader::new(Cursor::new(raw))
        .with_guessed_format()
        .map_err(|e| format!("Unsupported or corrupt image: {e}"))?;
    decode_reader.limits(image_decode_limits());
    let decoded = decode_reader
        .decode()
        .map_err(|e| format!("Unsupported or corrupt image: {e}"))?;
    Ok(decoded.into_rgba8())
}

/// Decodes an image that is only shown, never imported. Built screenshots can be taller than an
/// imported picture may be, so this allows longer sides but keeps the pixel and memory limits.
pub(crate) fn decode_preview(raw: &[u8]) -> Result<image::DynamicImage, String> {
    const MAX_SIDE: u32 = 16_384;
    let reader = || {
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(MAX_SIDE);
        limits.max_image_height = Some(MAX_SIDE);
        limits.max_alloc = Some(MAX_DECODED_PIXELS * 4 + 4 * 1024 * 1024);
        image::ImageReader::new(Cursor::new(raw)).with_guessed_format().map(|mut r| {
            r.limits(limits);
            r
        })
    };
    let bad = |e: String| format!("Unsupported or corrupt image: {e}");
    let (w, h) = reader().map_err(|e| bad(e.to_string()))?.into_dimensions().map_err(|e| bad(e.to_string()))?;
    if u64::from(w) * u64::from(h) > MAX_DECODED_PIXELS {
        return Err(format!("Image is too large to show ({w}×{h})"));
    }
    reader().map_err(|e| bad(e.to_string()))?.decode().map_err(|e| bad(e.to_string()))
}

pub(crate) fn validate_relative_lexical(rel: &str) -> Result<&Path, String> {
    if rel.is_empty()
        || rel.len() > 240
        || rel.starts_with('/')
        || rel.starts_with('\\')
        || rel.contains(':')
        || rel.chars().any(char::is_control)
    {
        return Err("Image path must be a safe project-local relative path".into());
    }
    let rel_path = Path::new(rel);
    for comp in rel_path.components() {
        match comp {
            Component::Normal(_) => {}
            _ => return Err("Image path cannot escape project directory".into()),
        }
    }
    Ok(rel_path)
}

/// Validates a project-local relative image path (no `..`, drive letters, UNC, or symlinks).
pub fn safe_relative_path(project_dir: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel_path = validate_relative_lexical(rel)?;
    let full = project_dir.join(rel_path);
    let meta = fs::symlink_metadata(&full)
        .map_err(|_| format!("Missing project image asset: {rel}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("Project image asset must be a regular non-symlink file".into());
    }
    let canon_dir = fs::canonicalize(project_dir).map_err(|e| e.to_string())?;
    let canon_file = fs::canonicalize(&full).map_err(|e| e.to_string())?;
    if !canon_file.starts_with(&canon_dir) {
        return Err("Project image asset escaped project directory".into());
    }
    Ok(full)
}

/// Decodes raw image bytes into normalized PNG bytes in memory without touching disk.
/// Returns `(relative_path, width, height, png_bytes)` for transactional staging (e.g. MCP dryRun/strict).
pub fn stage_bytes(raw: &[u8]) -> Result<(String, u32, u32, Vec<u8>), String> {
    let rgba = decode_rgba_bounded(raw)?;
    let (w, h) = rgba.dimensions();
    let mut png_bytes = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(rgba)
        .write_to(&mut png_bytes, ImageFormat::Png)
        .map_err(|e| format!("Failed encoding PNG: {e}"))?;
    let bytes = png_bytes.into_inner();
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let digest = format!("{:x}", hasher.finalize());
    let rel = format!("images/{}.png", &digest[..16]);
    Ok((rel, w, h, bytes))
}

/// Decodes a local image file in memory without writing to the project folder yet.
pub fn stage_file(src: &Path) -> Result<(String, u32, u32, Vec<u8>), String> {
    if is_unc_or_device_path(src) {
        return Err("Refusing UNC or device image path".into());
    }
    let meta = fs::symlink_metadata(src).map_err(|e| format!("Cannot read image file: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("Selected path must be a regular non-symlink file".into());
    }
    if meta.len() > MAX_IMPORT_BYTES as u64 {
        return Err("Image exceeds 32 MiB limit".into());
    }
    let raw = fs::read(src).map_err(|e| format!("Cannot read image file: {e}"))?;
    stage_bytes(&raw)
}

/// Writes a previously staged PNG asset into `<project_dir>/<rel>`.
pub fn commit_staged(project_dir: &Path, rel: &str, bytes: &[u8]) -> Result<(), String> {
    let rel_path = validate_relative_lexical(rel)?;
    let dst = project_dir.join(rel_path);
    crate::pages::reject_links_inside(project_dir, &dst)?;
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Cannot create images folder: {e}"))?;
    }
    if !dst.is_file() {
        atomic_write(&dst, bytes).map_err(|e| format!("Cannot write image asset: {e}"))?;
    }
    Ok(())
}

/// Decodes raw PNG/JPEG/WebP/GIF bytes, normalizes to PNG inside `<project_dir>/images/<sha16>.png`,
/// and returns `(relative_path, width, height)`.
pub fn import_bytes(project_dir: &Path, raw: &[u8]) -> Result<(String, u32, u32), String> {
    let (rel, w, h, bytes) = stage_bytes(raw)?;
    commit_staged(project_dir, &rel, &bytes)?;
    Ok((rel, w, h))
}

/// Imports a local image file (PNG/JPEG/WebP/GIF) into `<project_dir>/images/`.
pub fn import_file(project_dir: &Path, src: &Path) -> Result<(String, u32, u32), String> {
    let (rel, w, h, bytes) = stage_file(src)?;
    commit_staged(project_dir, &rel, &bytes)?;
    Ok((rel, w, h))
}

/// Safely copies all project-local `node.image` and `gen_stack` assets referenced by `scene`
/// from `from_root` into `to_root`.
pub fn copy_all(from_root: &Path, to_root: &Path, scene: &crate::scene::Scene) -> Result<(), String> {
    let mut copied = HashSet::new();
    let mut all_rels: Vec<&str> = Vec::new();
    for n in scene.nodes.values() {
        if let Some(rel) = n.image.as_deref() {
            all_rels.push(rel);
        }
        if let Some(stack) = &n.gen_stack {
            for v in &stack.versions {
                all_rels.push(v.file.as_str());
            }
        }
    }
    for rel in all_rels {
        if !copied.insert(rel.to_owned()) {
            continue;
        }
        let src = safe_relative_path(from_root, rel)?;
        let dst = to_root.join(validate_relative_lexical(rel)?);
        crate::pages::reject_links_inside(to_root, &dst)?;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot create images folder: {e}"))?;
        }
        if !dst.is_file() {
            let bytes = fs::read(&src).map_err(|e| format!("Cannot copy image {rel}: {e}"))?;
            atomic_write(&dst, &bytes).map_err(|e| format!("Cannot write image {rel}: {e}"))?;
        }
    }
    Ok(())
}

/// Loads a validated project-local image asset as RGBA8 pixels for export.
pub fn load_rgba(project_dir: &Path, rel: &str) -> Result<RgbaImage, String> {
    let full = safe_relative_path(project_dir, rel)?;
    let meta = fs::symlink_metadata(&full).map_err(|e| format!("Cannot stat image {rel}: {e}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("Project image asset must be a regular non-symlink file".into());
    }
    if meta.len() > MAX_IMPORT_BYTES as u64 {
        return Err(format!("Image {rel} exceeds 32 MiB limit"));
    }
    let bytes = fs::read(&full).map_err(|e| format!("Cannot read image {rel}: {e}"))?;
    decode_rgba_bounded(&bytes).map_err(|e| format!("Invalid image {rel}: {e}"))
}

type FileStamp = (u128, u64);
type CacheKey = (PathBuf, String);

fn file_stamp(path: &Path) -> Option<FileStamp> {
    let meta = fs::metadata(path).ok()?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((mtime_nanos, meta.len()))
}

#[derive(Default)]
struct BoundedRgbaCache {
    entries: HashMap<CacheKey, (Option<FileStamp>, Arc<RgbaImage>, usize)>,
    order: VecDeque<CacheKey>,
    total_bytes: usize,
}

impl BoundedRgbaCache {
    fn get(&self, key: &CacheKey) -> Option<&(Option<FileStamp>, Arc<RgbaImage>, usize)> {
        self.entries.get(key)
    }

    fn insert(&mut self, key: CacheKey, stamp: Option<FileStamp>, img: Arc<RgbaImage>) {
        let entry_bytes = img.as_raw().len();
        if let Some((_, _, prev_bytes)) = self.entries.remove(&key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev_bytes);
            self.order.retain(|k| k != &key);
        }
        while !self.order.is_empty()
            && (self.entries.len() >= MAX_RGBA_CACHE_ENTRIES
                || self.total_bytes.saturating_add(entry_bytes) > MAX_RGBA_CACHE_BYTES)
        {
            if let Some(oldest) = self.order.pop_front()
                && let Some((_, _, evicted_bytes)) = self.entries.remove(&oldest)
            {
                self.total_bytes = self.total_bytes.saturating_sub(evicted_bytes);
            }
        }
        self.total_bytes = self.total_bytes.saturating_add(entry_bytes);
        self.order.push_back(key.clone());
        self.entries.insert(key, (stamp, img, entry_bytes));
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_bytes = 0;
    }
}

struct CanvasImage {
    stamp: Option<FileStamp>,
    px: rune::Pixels,
    bytes: usize,
    /// Decoded size of the file. Larger than `bytes` once this copy was reduced to fit.
    full_bytes: usize,
}

/// Canvas copies of project images, never more than `MAX_RGBA_CACHE_BYTES` in total.
///
/// Images on the page being drawn (`in_use`) are never evicted. When they don't all fit at full
/// size, the largest copies are halved in place until they do, so an edit never decodes again.
#[derive(Default)]
struct BoundedPixelsCache {
    entries: HashMap<CacheKey, CanvasImage>,
    order: VecDeque<CacheKey>,
    in_use: HashSet<CacheKey>,
    total_bytes: usize,
}

impl BoundedPixelsCache {
    /// The cached copy, unless the file changed or a reduced copy now has room at full size.
    fn get(&self, key: &CacheKey, stamp: Option<FileStamp>) -> Option<rune::Pixels> {
        let hit = self.entries.get(key).filter(|e| e.stamp == stamp)?;
        if hit.bytes < hit.full_bytes {
            let others: usize = self
                .entries
                .iter()
                .filter(|(k, _)| *k != key && self.in_use.contains(*k))
                .map(|(_, e)| e.bytes)
                .sum();
            if others.saturating_add(hit.full_bytes) <= MAX_RGBA_CACHE_BYTES {
                return None;
            }
        }
        Some(hit.px.clone())
    }

    fn remove(&mut self, key: &CacheKey) {
        if let Some(prev) = self.entries.remove(key) {
            self.total_bytes = self.total_bytes.saturating_sub(prev.bytes);
            self.order.retain(|k| k != key);
        }
    }

    fn insert(&mut self, key: CacheKey, stamp: Option<FileStamp>, px: rune::Pixels, bytes: usize) {
        self.remove(&key);
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        self.order.push_back(key.clone());
        self.entries.insert(key.clone(), CanvasImage { stamp, px, bytes, full_bytes: bytes });
        while self.entries.len() > MAX_RGBA_CACHE_ENTRIES || self.total_bytes > MAX_RGBA_CACHE_BYTES {
            let Some(oldest) =
                self.order.iter().find(|k| **k != key && !self.in_use.contains(*k)).cloned()
            else {
                break;
            };
            self.remove(&oldest);
        }
        while self.total_bytes > MAX_RGBA_CACHE_BYTES {
            let Some(largest) = self.entries.values_mut().max_by_key(|e| e.bytes) else { break };
            let Some((w, h, half)) = largest.px.with_rgba(halve) else { break };
            self.total_bytes = self.total_bytes - largest.bytes + half.len();
            largest.bytes = half.len();
            // Same handle, so views already holding this image let go of the large copy too.
            largest.px.set(w, h, half);
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total_bytes = 0;
    }
}

/// Averages 2 × 2 blocks of straight-alpha RGBA, weighted by alpha so clear pixels don't tint edges.
fn halve(w: u32, h: u32, src: &[u8]) -> (u32, u32, Vec<u8>) {
    let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
    let mut out = Vec::with_capacity(nw as usize * nh as usize * 4);
    for y in 0..nh {
        for x in 0..nw {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (sx, sy) = ((x * 2 + dx).min(w - 1), (y * 2 + dy).min(h - 1));
                let i = (sy as usize * w as usize + sx as usize) * 4;
                let a = u32::from(src[i + 3]);
                for c in 0..3 {
                    sum[c] += u32::from(src[i + c]) * a;
                }
                sum[3] += a;
            }
            let a = sum[3].max(1);
            out.extend([sum[0] / a, sum[1] / a, sum[2] / a, sum[3] / 4].map(|v| v as u8));
        }
    }
    (nw, nh, out)
}

fn rgba_cache() -> &'static Mutex<BoundedRgbaCache> {
    static RGBA_CACHE: OnceLock<Mutex<BoundedRgbaCache>> = OnceLock::new();
    RGBA_CACHE.get_or_init(|| Mutex::new(BoundedRgbaCache::default()))
}

fn pixels_cache() -> &'static Mutex<BoundedPixelsCache> {
    static CACHE: OnceLock<Mutex<BoundedPixelsCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(BoundedPixelsCache::default()))
}

/// Immediately drops all cached decoded RGBA and live-canvas pixel buffers to reclaim RAM.
#[allow(dead_code)]
pub fn clear_cache() {
    if let Ok(mut guard) = rgba_cache().lock() {
        guard.clear();
    }
    if let Ok(mut guard) = pixels_cache().lock() {
        guard.clear();
    }
}

/// Inserts staged PNG bytes into the in-memory RGBA cache without writing to disk,
/// enabling live image previews during transactional `dryRun: true` renders.
pub fn prime_cache(project_dir: &Path, rel: &str, png_bytes: &[u8]) {
    if validate_relative_lexical(rel).is_err() {
        return;
    }
    if let Ok(rgba) = decode_rgba_bounded(png_bytes) {
        let img = Arc::new(rgba);
        let stamp = file_stamp(&project_dir.join(rel));
        let key = (project_dir.to_path_buf(), rel.to_owned());
        if let Ok(mut guard) = rgba_cache().lock() {
            guard.insert(key.clone(), stamp, img);
        }
        if let Ok(mut guard) = pixels_cache().lock() {
            guard.remove(&key);
        }
    }
}

/// Cached RGBA8 loader eliminating repeated PNG decodes during multi-frame exports while
/// validating `(mtime_nanos, byte_len)` so overwritten image assets reload immediately.
pub fn load_rgba_cached(project_dir: &Path, rel: &str) -> Result<Arc<RgbaImage>, String> {
    let _ = validate_relative_lexical(rel)?;
    let key = (project_dir.to_path_buf(), rel.to_owned());
    let stamp = file_stamp(&project_dir.join(rel));
    let cache = rgba_cache();
    if let Ok(guard) = cache.lock()
        && let Some((cached_stamp, img, _)) = guard.get(&key)
        && *cached_stamp == stamp
    {
        return Ok(Arc::clone(img));
    }
    let img = Arc::new(load_rgba(project_dir, rel)?);
    let fresh_stamp = file_stamp(&project_dir.join(rel));
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, fresh_stamp, Arc::clone(&img));
    }
    Ok(img)
}

/// Names the images the canvas is about to draw, so loading one never evicts another.
pub fn use_on_canvas<'a>(images: impl Iterator<Item = (&'a Path, &'a str)>) {
    let in_use = images.map(|(root, rel)| (root.to_path_buf(), rel.to_owned())).collect();
    if let Ok(mut guard) = pixels_cache().lock() {
        guard.in_use = in_use;
    }
}

/// Cached `rune::Pixels` loader for live canvas rendering, validated against `(mtime_nanos, byte_len)`.
/// Large pages may get reduced copies. Exports use [`load_rgba_cached`], which never reduces.
pub fn load_pixels(project_dir: &Path, rel: &str) -> Option<rune::Pixels> {
    load_pixels_into(pixels_cache(), project_dir, rel)
}

fn load_pixels_into(
    cache: &Mutex<BoundedPixelsCache>,
    project_dir: &Path,
    rel: &str,
) -> Option<rune::Pixels> {
    validate_relative_lexical(rel).ok()?;
    let key = (project_dir.to_path_buf(), rel.to_owned());
    let stamp = file_stamp(&project_dir.join(rel));
    if let Ok(guard) = cache.lock()
        && let Some(px) = guard.get(&key, stamp)
    {
        return Some(px);
    }
    // Take a copy the export cache already holds, but don't fill that cache from the canvas.
    let ready = rgba_cache().lock().ok().and_then(|guard| {
        guard.get(&key).filter(|(s, ..)| *s == stamp).map(|(_, img, _)| Arc::clone(img))
    });
    let rgba = match ready {
        Some(img) => RgbaImage::clone(&img),
        None => load_rgba(project_dir, rel).ok()?,
    };
    let fresh_stamp = file_stamp(&project_dir.join(rel));
    let (w, h) = rgba.dimensions();
    let byte_len = rgba.as_raw().len();
    let px = rune::Pixels::from_rgba(w, h, rgba.into_raw());
    if let Ok(mut guard) = cache.lock() {
        guard.insert(key, fresh_stamp, px.clone(), byte_len);
    }
    Some(px)
}

/// Computes a cover-fit (aspect-preserving, centered) affine transform mapping image pixels `(0..iw, 0..ih)`
/// into target rect `dst`.
pub fn cover_transform(iw: f64, ih: f64, dst: kurbo::Rect) -> kurbo::Affine {
    let sx = dst.width() / iw.max(1.0);
    let sy = dst.height() / ih.max(1.0);
    let s = sx.max(sy);
    let drawn_w = iw * s;
    let drawn_h = ih * s;
    let ox = dst.x0 + (dst.width() - drawn_w) * 0.5;
    let oy = dst.y0 + (dst.height() - drawn_h) * 0.5;
    kurbo::Affine::translate((ox, oy)) * kurbo::Affine::scale(s)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::editorial_warm;
    use crate::scene::{Node, Scene};

    fn red_png_bytes(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_pixel(w, h, image::Rgba([220, 40, 50, 255]));
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn image_import_path_guard_live_pixels_and_vello_raster_export() {
        let dir = std::env::temp_dir().join(format!("atomic-img-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let raw = red_png_bytes(48, 32);
        let (rel, w, h) = import_bytes(&dir, &raw).unwrap();
        assert_eq!((w, h), (48, 32));
        assert!(rel.starts_with("images/") && rel.ends_with(".png"));

        // Safe-path checks block traversal & absolute paths.
        assert!(safe_relative_path(&dir, &rel).is_ok());
        assert!(safe_relative_path(&dir, "../outside.png").is_err());
        assert!(safe_relative_path(&dir, "/etc/passwd").is_err());
        assert!(load_pixels(&dir, &rel).is_some());

        // Export raster renders the real red image pixels inside the rounded shape!
        let mut scene = Scene::default();
        scene.root = Some(dir.clone());
        let mut node = Node::new("Rectangle", 0.0, 0.0);
        node.d = "M0 0H120V80H0Z".into();
        node.set_corner_radius(12.0);
        node.fill = "bg".into();
        node.image = Some(rel);
        scene.add(node);

        let png = crate::output::png_bytes(&scene, &editorial_warm(), 1.0, false).unwrap();
        let decoded = image::load_from_memory(&png).unwrap().into_rgba8();
        let center = decoded.get_pixel(60, 40).0;
        assert!(center[0] > 200 && center[1] < 65 && center[2] < 75 && center[3] == 255, "center={center:?}");

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn image_cache_invalidates_when_asset_overwritten_on_disk() {
        let dir = std::env::temp_dir().join(format!("atomic-img-inv-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("images")).unwrap();
        let rel = "images/hero.png";
        let full = dir.join(rel);

        let red = red_png_bytes(16, 16);
        fs::write(&full, &red).unwrap();
        let first = load_rgba_cached(&dir, rel).unwrap();
        assert_eq!(first.get_pixel(8, 8).0, [220, 40, 50, 255]);
        assert!(load_pixels(&dir, rel).is_some());

        // Overwrite with a green PNG of different dimensions (guarantees byte_len & mtime change).
        let green_img = RgbaImage::from_pixel(24, 24, image::Rgba([20, 210, 60, 255]));
        let mut green_buf = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(green_img)
            .write_to(&mut green_buf, ImageFormat::Png)
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        fs::write(&full, green_buf.into_inner()).unwrap();

        let second = load_rgba_cached(&dir, rel).unwrap();
        assert_eq!(second.dimensions(), (24, 24));
        assert_eq!(second.get_pixel(8, 8).0, [20, 210, 60, 255]);

        assert!(load_pixels(&dir, rel).is_some());
        let expected_stamp = file_stamp(&full);
        let cached_stamp = pixels_cache()
            .lock()
            .unwrap()
            .entries
            .get(&(dir.clone(), rel.to_owned()))
            .map(|e| e.stamp);
        assert_eq!(cached_stamp, Some(expected_stamp));

        clear_cache();
        assert!(rgba_cache().lock().unwrap().entries.is_empty());
        assert!(pixels_cache().lock().unwrap().entries.is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    /// Decoded bytes really held by the canvas copies, read back from the shared handles.
    fn held(images: &[rune::Pixels]) -> usize {
        images.iter().map(|px| px.size()).map(|(w, h)| w as usize * h as usize * 4).sum()
    }

    #[test]
    fn a_page_over_the_image_budget_stays_bounded_and_never_decodes_twice() {
        let dir = std::env::temp_dir().join(format!("atomic-img-budget-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(dir.join("images")).unwrap();
        // Six 48 MiB photos (288 MiB decoded) and 70 small ones: over both limits.
        let photo = red_png_bytes(4096, 3072);
        let small = red_png_bytes(8, 8);
        let mut rels = Vec::new();
        for i in 0..76 {
            let rel = format!("images/{i}.png");
            fs::write(dir.join(&rel), if i < 6 { &photo } else { &small }).unwrap();
            rels.push(rel);
        }
        assert!(6 * 4096 * 3072 * 4 > MAX_RGBA_CACHE_BYTES);
        let cache = Mutex::new(BoundedPixelsCache::default());
        let use_only = |rels: &[String]| {
            cache.lock().unwrap().in_use = rels.iter().map(|r| (dir.clone(), r.clone())).collect();
        };
        let rebuild = |rels: &[String]| -> Vec<rune::Pixels> {
            use_only(rels);
            rels.iter().map(|r| load_pixels_into(&cache, &dir, r).unwrap()).collect()
        };
        let first = rebuild(&rels);
        // The view still holds every handle here, so this is what is really in memory.
        assert!(held(&first) <= MAX_RGBA_CACHE_BYTES, "{} bytes held", held(&first));
        assert_eq!(cache.lock().unwrap().total_bytes, held(&first));
        for _ in 0..3 {
            let again = rebuild(&rels);
            assert!(
                first.iter().zip(&again).all(|(a, b)| a.signature() == b.signature()),
                "an edit must reuse every decoded image"
            );
        }
        let reduced: Vec<_> = first.iter().filter(|px| px.size() == (2048, 1536)).collect();
        assert_eq!(reduced.len(), 1, "only as many copies are reduced as needed");
        assert_eq!(reduced[0].with_rgba(|_, _, p| [p[0], p[1], p[2], p[3]]), Some([220, 40, 50, 255]));

        // With fewer photos on the page the reduced one comes back at full size.
        let gone = first.iter().take(6).position(|px| px.size() == (4096, 3072)).unwrap();
        let mut fewer = rels.clone();
        fewer.remove(gone);
        assert!(rebuild(&fewer)[..5].iter().all(|px| px.size() == (4096, 3072)));
        assert!(cache.lock().unwrap().total_bytes <= MAX_RGBA_CACHE_BYTES);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn image_decoder_rejects_oversized_png_header_and_unc_paths() {
        // Minimal PNG signature + IHDR claiming 65535x65535 (triggers header-only dimension check).
        let mut bomb = Vec::new();
        bomb.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&65535u32.to_be_bytes());
        ihdr.extend_from_slice(&65535u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        bomb.extend_from_slice(&13u32.to_be_bytes());
        bomb.extend_from_slice(&ihdr);
        bomb.extend_from_slice(&0u32.to_be_bytes());
        assert!(stage_bytes(&bomb).is_err());

        assert!(stage_file(Path::new(r"\\attacker\share\evil.png")).is_err());
        assert!(stage_file(Path::new("//attacker/share/evil.png")).is_err());
    }
}
