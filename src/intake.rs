//! Native pure-Rust file analysis engine for local images (PNG/JPEG/WebP), `style.json`, and
//! DTCG token files. Purely read-only: no disk writes, shell commands, or network.

use crate::pack::{
    self, FONT_PAIRINGS, ShaderPreset, StylePack, contrast_ratio, kelvin_rgb, linear_to_srgb, num,
    oklab, parse_hex, rel_luminance, to_hex,
};
use crate::references;
use crate::system_tokens;
use image::{DynamicImage, ImageFormat};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::Path;

const MAX_THUMB_W: u32 = 520;
const MAX_THUMB_H: u32 = 340;
const MAX_JSON_BYTES: usize = 2 * 1024 * 1024;
const SAMPLE_COLS: u32 = 96;
const SAMPLE_ROWS: u32 = 64;
const AA_MIN_CONTRAST: f64 = 4.5;
const TARGET_INK_CONTRAST: f64 = 7.0;
const DEFAULT_ANGLE: f64 = 135.0;

#[derive(Clone, Debug)]
pub(crate) struct Study {
    pub title: String,
    pub digest: String,
    pub pixels: Option<(u32, u32, Vec<u8>)>,
    pub paper: String,
    pub ink: String,
    pub accent: String,
    pub glow: String,
    pub angle: f64,
    pub pair: usize,
    pub note: String,
    pub style: Option<StylePack>,
}

/// The same read-only path as a dropped photo. Decoding stays on the intake worker.
pub(crate) fn sample_bytes(index:usize)->Result<(&'static str,&'static [u8]),String> {
    let (name, bytes): (&str, &[u8]) = match index {
        0 => ("Mount Hood", include_bytes!("../assets/references/hood.webp")),
        1 => ("Solar limb", include_bytes!("../assets/references/limb.webp")),
        2 => ("Printed form", include_bytes!("../assets/references/paper.webp")),
        _ => return Err("Unknown study".into()),
    };
    Ok((name,bytes))
}
pub(crate) fn sample(index: usize) -> Result<Study, String> {
    let (name,bytes)=sample_bytes(index)?;
    Ok(analyze_image(references::decode(bytes)?, name.into(), format!("{:x}", Sha256::digest(bytes))))
}

pub(crate) fn analyze(path: &Path) -> Result<Study, String> {
    let data = references::bytes(path)?;
    let digest = format!("{:x}", Sha256::digest(&data));
    let title = clean_title(path);

    match image::guess_format(&data) {
        Ok(ImageFormat::Png | ImageFormat::Jpeg | ImageFormat::WebP) => {
            let img = references::decode(&data)?;
            Ok(analyze_image(img, title, digest))
        }
        _ if looks_like_json(path, &data) => analyze_json(path, &data, title, digest),
        _ => Err("Choose a PNG, JPEG, WebP, style.json, or DTCG token file".into()),
    }
}

fn clean_title(path: &Path) -> String {
    let raw = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    sanitize_label(raw, "Untitled study")
}

fn sanitize_label(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| !c.is_control() && *c != '/' && *c != '\\')
        .take(88)
        .collect();
    if cleaned.is_empty() {
        fallback.to_owned()
    } else {
        cleaned
    }
}

fn looks_like_json(path: &Path, data: &[u8]) -> bool {
    if path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("json"))
    {
        return true;
    }
    let slice = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    slice
        .iter()
        .find(|b| !b.is_ascii_whitespace())
        .is_some_and(|&b| b == b'{')
}

// ---------------------------------------------------------------------------------------------
// style.json & DTCG JSON intake
// ---------------------------------------------------------------------------------------------

fn analyze_json(
    path: &Path,
    data: &[u8],
    title_fallback: String,
    digest: String,
) -> Result<Study, String> {
    if data.len() > MAX_JSON_BYTES {
        return Err("Choose a JSON token or style file up to 2 MB".into());
    }
    let raw = data.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(data);
    let text = std::str::from_utf8(raw).map_err(|_| "Token file must be valid UTF-8".to_owned())?;
    let value: Value =
        serde_json::from_str(text).map_err(|_| "Could not parse JSON token file".to_owned())?;
    let Value::Object(obj) = value else {
        return Err("Token document must be a JSON object".into());
    };

    let (pack, source_kind) = match StylePack::from_value(obj.clone()) {
        Ok(p) => (p, "style pack"),
        Err(_) => {
            let has_extends = obj
                .get("extends")
                .and_then(Value::as_str)
                .is_some_and(|s| !s.trim().is_empty());
            if has_extends {
                let resolved = pack::load_resolved(path)
                    .and_then(StylePack::from_value)
                    .map_err(|_| "Could not resolve style.json base pack".to_owned())?;
                (resolved, "style pack")
            } else {
                let imported = system_tokens::import(text, &pack::editorial_warm())?;
                (imported, "DTCG tokens")
            }
        }
    };

    let paper_rgb = parse_hex(&pack.palette.bg).unwrap_or([0x11, 0x17, 0x1c]);
    let raw_ink = parse_hex(&pack.palette.ink).unwrap_or([0xff, 0xf5, 0xdf]);
    let (ink_rgb, adjusted_ink) = if contrast_ratio(raw_ink, paper_rgb) >= AA_MIN_CONTRAST {
        (raw_ink, false)
    } else {
        (derive_aa_ink(paper_rgb), true)
    };
    let accent_rgb = parse_hex(&pack.palette.accent).unwrap_or([0xff, 0xce, 0x58]);
    let glow_rgb = pack
        .shader
        .as_ref()
        .filter(|s| s.preset != ShaderPreset::None)
        .and_then(|s| parse_hex(&s.tint))
        .unwrap_or_else(|| kelvin_rgb(num(&pack.scene3d.key_temp_k)));

    let pair = match_font_pairing(&pack);
    let title = if !pack.name.trim().is_empty() {
        sanitize_label(&pack.name, &title_fallback)
    } else if source_kind == "style pack" && !pack.id.trim().is_empty() {
        sanitize_label(&pack.id, &title_fallback)
    } else {
        title_fallback
    };

    let (disp, _, _) = FONT_PAIRINGS[pair];
    let note = if adjusted_ink {
        format!("Imported {source_kind} · ink adjusted for AA contrast, {disp} pairing")
    } else {
        format!("Imported {source_kind} · {disp} pairing")
    };

    Ok(Study {
        title,
        digest,
        pixels: None,
        paper: to_hex(paper_rgb),
        ink: to_hex(ink_rgb),
        accent: to_hex(accent_rgb),
        glow: to_hex(glow_rgb),
        angle: DEFAULT_ANGLE,
        pair,
        note,
        style: Some(pack),
    })
}

fn match_font_pairing(pack: &StylePack) -> usize {
    let t = &pack.typography;
    if let Some(i) = FONT_PAIRINGS.iter().position(|(d, b, m)| {
        t.display.family.eq_ignore_ascii_case(d)
            && t.body.family.eq_ignore_ascii_case(b)
            && t.mono.family.eq_ignore_ascii_case(m)
    }) {
        return i;
    }
    if let Some(i) = FONT_PAIRINGS
        .iter()
        .position(|(d, _, _)| t.display.family.eq_ignore_ascii_case(d))
    {
        return i;
    }
    if let Some(i) = FONT_PAIRINGS
        .iter()
        .position(|(_, b, _)| t.body.family.eq_ignore_ascii_case(b))
    {
        return i;
    }
    let d = t.display.family.to_ascii_lowercase();
    if d.contains("serif") || d.contains("garamond") || d.contains("georgia") || d.contains("playfair") {
        if rel_luminance(pack.palette.rgb("bg")) > 0.35 { 1 } else { 3 }
    } else if d.contains("grotesk") || d.contains("mono") || d.contains("space") {
        2
    } else if d.contains("inter") || d.contains("helvetica") || d.contains("sf pro") {
        4
    } else {
        0
    }
}

// ---------------------------------------------------------------------------------------------
// Image thumbnailing (single decode, fast 4-tap unpremultiplied RGBA8)
// ---------------------------------------------------------------------------------------------

fn fit_bounds(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if w <= max_w && h <= max_h {
        return (w.max(1), h.max(1));
    }
    let scale = (f64::from(max_w) / f64::from(w)).min(f64::from(max_h) / f64::from(h));
    let tw = ((f64::from(w) * scale).round() as u32).clamp(1, max_w);
    let th = ((f64::from(h) * scale).round() as u32).clamp(1, max_h);
    (tw, th)
}

fn thumbnail_rgba8(img: DynamicImage) -> (u32, u32, Vec<u8>) {
    let (w, h) = (img.width(), img.height());
    let (tw, th) = fit_bounds(w, h, MAX_THUMB_W, MAX_THUMB_H);
    if tw == w && th == h {
        let rgba = img.into_rgba8();
        return (rgba.width(), rgba.height(), rgba.into_raw());
    }
    if let Some(rgb) = img.as_rgb8() {
        return downsample_rgb8_to_rgba8(rgb.as_raw(), w, h, tw, th);
    }
    if let Some(rgba) = img.as_rgba8() {
        return downsample_rgba8(rgba.as_raw(), w, h, tw, th);
    }
    let rgba = img.into_rgba8();
    downsample_rgba8(rgba.as_raw(), w, h, tw, th)
}

fn sample_axis_pairs(src_len: u32, dst_len: u32) -> Vec<(usize, usize)> {
    let s = u64::from(src_len);
    let d4 = u64::from(dst_len) * 4;
    let last = s.saturating_sub(1);
    (0..u64::from(dst_len))
        .map(|i| {
            let p0 = ((i * 4 + 1) * s / d4).min(last) as usize;
            let p1 = ((i * 4 + 3) * s / d4).min(last) as usize;
            (p0, p1)
        })
        .collect()
}

fn downsample_rgb8_to_rgba8(
    src: &[u8],
    sw: u32,
    sh: u32,
    tw: u32,
    th: u32,
) -> (u32, u32, Vec<u8>) {
    let xs = sample_axis_pairs(sw, tw);
    let ys = sample_axis_pairs(sh, th);
    let stride = sw as usize * 3;
    let mut out = vec![0u8; tw as usize * th as usize * 4];

    for (dy, &(y0, y1)) in ys.iter().enumerate() {
        let row0 = &src[y0 * stride..(y0 + 1) * stride];
        let row1 = &src[y1 * stride..(y1 + 1) * stride];
        let dst_row = &mut out[dy * tw as usize * 4..(dy + 1) * tw as usize * 4];
        for (dx, &(x0, x1)) in xs.iter().enumerate() {
            let (i0, i1) = (x0 * 3, x1 * 3);
            let o = dx * 4;
            dst_row[o] = ((u16::from(row0[i0])
                + u16::from(row0[i1])
                + u16::from(row1[i0])
                + u16::from(row1[i1])
                + 2)
                >> 2) as u8;
            dst_row[o + 1] = ((u16::from(row0[i0 + 1])
                + u16::from(row0[i1 + 1])
                + u16::from(row1[i0 + 1])
                + u16::from(row1[i1 + 1])
                + 2)
                >> 2) as u8;
            dst_row[o + 2] = ((u16::from(row0[i0 + 2])
                + u16::from(row0[i1 + 2])
                + u16::from(row1[i0 + 2])
                + u16::from(row1[i1 + 2])
                + 2)
                >> 2) as u8;
            dst_row[o + 3] = 255;
        }
    }
    (tw, th, out)
}

fn downsample_rgba8(src: &[u8], sw: u32, sh: u32, tw: u32, th: u32) -> (u32, u32, Vec<u8>) {
    let xs = sample_axis_pairs(sw, tw);
    let ys = sample_axis_pairs(sh, th);
    let stride = sw as usize * 4;
    let mut out = vec![0u8; tw as usize * th as usize * 4];

    for (dy, &(y0, y1)) in ys.iter().enumerate() {
        let row0 = &src[y0 * stride..(y0 + 1) * stride];
        let row1 = &src[y1 * stride..(y1 + 1) * stride];
        let dst_row = &mut out[dy * tw as usize * 4..(dy + 1) * tw as usize * 4];
        for (dx, &(x0, x1)) in xs.iter().enumerate() {
            let (i0, i1) = (x0 * 4, x1 * 4);
            let a00 = u32::from(row0[i0 + 3]);
            let a01 = u32::from(row0[i1 + 3]);
            let a10 = u32::from(row1[i0 + 3]);
            let a11 = u32::from(row1[i1 + 3]);
            let a_sum = a00 + a01 + a10 + a11;
            let o = dx * 4;
            if a_sum == 0 {
                continue;
            }
            let half = a_sum / 2;
            dst_row[o] = ((u32::from(row0[i0]) * a00
                + u32::from(row0[i1]) * a01
                + u32::from(row1[i0]) * a10
                + u32::from(row1[i1]) * a11
                + half)
                / a_sum) as u8;
            dst_row[o + 1] = ((u32::from(row0[i0 + 1]) * a00
                + u32::from(row0[i1 + 1]) * a01
                + u32::from(row1[i0 + 1]) * a10
                + u32::from(row1[i1 + 1]) * a11
                + half)
                / a_sum) as u8;
            dst_row[o + 2] = ((u32::from(row0[i0 + 2]) * a00
                + u32::from(row0[i1 + 2]) * a01
                + u32::from(row1[i0 + 2]) * a10
                + u32::from(row1[i1 + 2]) * a11
                + half)
                / a_sum) as u8;
            dst_row[o + 3] = ((a_sum + 2) >> 2) as u8;
        }
    }
    (tw, th, out)
}

// ---------------------------------------------------------------------------------------------
// Sparse perceptual sampling, palette extraction, light bearing, and font pairing
// ---------------------------------------------------------------------------------------------

struct Bin {
    count: u32,
    weight: f64,
    edge_weight: f64,
    sum_r: f64,
    sum_g: f64,
    sum_b: f64,
}

struct Cluster {
    key: u16,
    count: u32,
    rgb: [u8; 3],
    lab: [f64; 3],
    chroma: f64,
    share: f64,
    edge_share: f64,
}

fn bin_key(lab: [f64; 3]) -> u16 {
    let li = (lab[0].clamp(0.0, 0.9999) * 12.0) as u16;
    let ai = (((lab[1] + 0.35) / 0.70).clamp(0.0, 0.9999) * 13.0) as u16;
    let bi = (((lab[2] + 0.35) / 0.70).clamp(0.0, 0.9999) * 13.0) as u16;
    (li << 8) | (ai << 4) | bi
}

fn lab_dist(a: [f64; 3], b: [f64; 3]) -> f64 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

fn oklab_to_rgb(lab: [f64; 3]) -> [u8; 3] {
    let [ll, a, b] = lab;
    let l = (ll + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m = (ll - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s = (ll - 0.089_484_177_5 * a - 1.291_485_548 * b).powi(3);
    let rgb = [
        4.076_741_662_1 * l - 3.307_711_591_3 * m + 0.230_969_929_2 * s,
        -1.268_438_004_6 * l + 2.609_757_401_1 * m - 0.341_319_396_5 * s,
        -0.004_196_086_3 * l - 0.703_418_614_7 * m + 1.707_614_701 * s,
    ];
    rgb.map(|c| (linear_to_srgb(c.clamp(0.0, 1.0)) * 255.0).round().clamp(0.0, 255.0) as u8)
}

fn derive_aa_ink(paper: [u8; 3]) -> [u8; 3] {
    let plab = oklab(paper);
    let go_dark = rel_luminance(paper) > 0.1791;
    let target_l = if go_dark { 0.06 } else { 0.98 };
    let (a, b) = (plab[1] * 0.16, plab[2] * 0.16);

    let mut lo = 0.0_f64;
    let mut hi = 1.0_f64;
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        let l = plab[0] + (target_l - plab[0]) * mid;
        let cand = oklab_to_rgb([l, a, b]);
        if contrast_ratio(cand, paper) >= TARGET_INK_CONTRAST {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    let best = oklab_to_rgb([plab[0] + (target_l - plab[0]) * hi, a, b]);
    if contrast_ratio(best, paper) >= AA_MIN_CONTRAST {
        return best;
    }
    let black = [0, 0, 0];
    let white = [255, 255, 255];
    if contrast_ratio(black, paper) >= contrast_ratio(white, paper) {
        black
    } else {
        white
    }
}

fn analyze_image(img: DynamicImage, title: String, digest: String) -> Study {
    let (tw, th, rgba) = thumbnail_rgba8(img);
    let summary = analyze_rgba8(tw, th, &rgba);
    Study {
        title,
        digest,
        pixels: Some((tw, th, rgba)),
        paper: summary.paper,
        ink: summary.ink,
        accent: summary.accent,
        glow: summary.glow,
        angle: summary.angle,
        pair: summary.pair,
        note: summary.note,
        style: None,
    }
}

struct ImageSummary {
    paper: String,
    ink: String,
    accent: String,
    glow: String,
    angle: f64,
    pair: usize,
    note: String,
}

fn analyze_rgba8(tw: u32, th: u32, rgba: &[u8]) -> ImageSummary {
    let step_x = (tw / SAMPLE_COLS).max(1) as usize;
    let step_y = (th / SAMPLE_ROWS).max(1) as usize;
    let w_usize = tw as usize;
    let h_usize = th as usize;
    let inv_w = 1.0 / f64::from(tw.max(1));
    let inv_h = 1.0 / f64::from(th.max(1));

    let mut bins: BTreeMap<u16, Bin> = BTreeMap::new();
    let mut total_w = 0.0_f64;
    let mut edge_total = 0.0_f64;
    let mut sum_l = 0.0_f64;
    let mut sum_l2 = 0.0_f64;
    let mut sum_a = 0.0_f64;
    let mut sum_b = 0.0_f64;
    let mut sum_c = 0.0_f64;
    let mut sum_wx = 0.0_f64;
    let mut sum_wy = 0.0_f64;
    let mut sum_wlx = 0.0_f64;
    let mut sum_wly = 0.0_f64;

    let mut y = 0;
    while y < h_usize {
        let ny = (y as f64 + 0.5) * inv_h - 0.5;
        let on_y_edge = y < step_y || y + step_y >= h_usize;
        let row = y * w_usize * 4;
        let mut x = 0;
        while x < w_usize {
            let idx = row + x * 4;
            let a_u8 = rgba[idx + 3];
            if a_u8 >= 16 {
                let rgb = [rgba[idx], rgba[idx + 1], rgba[idx + 2]];
                let w = f64::from(a_u8) / 255.0;
                let lab = oklab(rgb);
                let chroma = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
                let nx = (x as f64 + 0.5) * inv_w - 0.5;
                let is_edge = on_y_edge || x < step_x || x + step_x >= w_usize;

                total_w += w;
                sum_l += w * lab[0];
                sum_l2 += w * lab[0] * lab[0];
                sum_a += w * lab[1];
                sum_b += w * lab[2];
                sum_c += w * chroma;
                sum_wx += w * nx;
                sum_wy += w * ny;
                sum_wlx += w * lab[0] * nx;
                sum_wly += w * lab[0] * ny;

                let ew = if is_edge { w } else { 0.0 };
                edge_total += ew;
                let key = bin_key(lab);
                bins.entry(key)
                    .and_modify(|b| {
                        b.count += 1;
                        b.weight += w;
                        b.edge_weight += ew;
                        b.sum_r += w * f64::from(rgb[0]);
                        b.sum_g += w * f64::from(rgb[1]);
                        b.sum_b += w * f64::from(rgb[2]);
                    })
                    .or_insert(Bin {
                        count: 1,
                        weight: w,
                        edge_weight: ew,
                        sum_r: w * f64::from(rgb[0]),
                        sum_g: w * f64::from(rgb[1]),
                        sum_b: w * f64::from(rgb[2]),
                    });
            }
            x += step_x;
        }
        y += step_y;
    }

    if total_w <= 0.0 || bins.is_empty() {
        let pair = 4;
        return ImageSummary {
            paper: "#f5f0e6".into(),
            ink: "#1f1b16".into(),
            accent: "#6b6358".into(),
            glow: "#ffffff".into(),
            angle: DEFAULT_ANGLE,
            pair,
            note: format!(
                "Transparent image · neutral fallback palette, {} pairing",
                FONT_PAIRINGS[pair].0
            ),
        };
    }

    let edge_norm = edge_total.max(1e-9);
    let clusters: Vec<Cluster> = bins
        .into_iter()
        .map(|(key, b)| {
            let rgb = [
                (b.sum_r / b.weight).round().clamp(0.0, 255.0) as u8,
                (b.sum_g / b.weight).round().clamp(0.0, 255.0) as u8,
                (b.sum_b / b.weight).round().clamp(0.0, 255.0) as u8,
            ];
            let lab = oklab(rgb);
            let chroma = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
            Cluster {
                key,
                count: b.count,
                rgb,
                lab,
                chroma,
                share: b.weight / total_w,
                edge_share: b.edge_weight / edge_norm,
            }
        })
        .collect();

    // 1. Paper: dominant ground color, favoring border presence and lower saturation.
    let paper_idx = clusters
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| {
            let score = |c: &Cluster| {
                c.share * (1.0 + 0.5 * c.edge_share) * (1.0 - 0.35 * (c.chroma / 0.4).min(1.0))
            };
            score(a)
                .total_cmp(&score(b))
                .then_with(|| a.share.total_cmp(&b.share))
                .then_with(|| b.key.cmp(&a.key))
        })
        .map(|(i, _)| i)
        .unwrap_or(0);
    let paper = &clusters[paper_idx];

    // 2. Ink: preserve a low-chroma AA-safe cluster when present; otherwise derive AA-safe ink.
    let preserved_ink = clusters
        .iter()
        .filter(|c| {
            c.share >= 0.015
                && c.chroma <= 0.14
                && contrast_ratio(c.rgb, paper.rgb) >= AA_MIN_CONTRAST
        })
        .max_by(|a, b| {
            let score = |c: &Cluster| {
                let ratio = contrast_ratio(c.rgb, paper.rgb).min(12.0) / 12.0;
                c.share.sqrt() * (1.0 - 0.55 * (c.chroma / 0.14).min(1.0)) * (1.0 + 0.15 * ratio)
            };
            score(a).total_cmp(&score(b)).then_with(|| b.key.cmp(&a.key))
        })
        .map(|c| c.rgb);
    let (ink_rgb, ink_derived) = match preserved_ink {
        Some(rgb) => (rgb, false),
        None => (derive_aa_ink(paper.rgb), true),
    };

    // 3. Accent: salient perceptual color distinct from paper, sensitive to sparse vivid accents.
    let min_count = if clusters.iter().map(|c| c.count).sum::<u32>() >= 64 {
        2
    } else {
        1
    };
    let accent_cluster = clusters
        .iter()
        .filter(|c| c.count >= min_count && lab_dist(c.lab, paper.lab) >= 0.08)
        .max_by(|a, b| {
            let score = |c: &Cluster| {
                let dist = lab_dist(c.lab, paper.lab);
                let l_bonus = if (0.25..=0.90).contains(&c.lab[0]) {
                    1.15
                } else {
                    0.9
                };
                (c.chroma + 0.02).powf(1.6)
                    * (dist / (dist + 0.12))
                    * c.share.powf(0.22)
                    * l_bonus
            };
            score(a).total_cmp(&score(b)).then_with(|| b.key.cmp(&a.key))
        });

    let is_solid = clusters.len() == 1
        || clusters
            .iter()
            .all(|c| lab_dist(c.lab, paper.lab) < 0.04);

    let (accent_rgb, sparse_accent) = match accent_cluster {
        Some(c) => (c.rgb, c.share < 0.08 && c.chroma >= 0.08),
        None => {
            let shift = if paper.lab[0] < 0.5 { 0.22 } else { -0.22 };
            let shifted = oklab_to_rgb([
                (paper.lab[0] + shift).clamp(0.15, 0.90),
                paper.lab[1],
                paper.lab[2],
            ]);
            (shifted, false)
        }
    };

    // 4. Glow: luminous highlight / key-light cluster (or lifted paper on solid images).
    let glow_rgb = if is_solid {
        oklab_to_rgb([
            (paper.lab[0] + 0.18).min(0.96),
            paper.lab[1] * 0.9,
            paper.lab[2] * 0.9,
        ])
    } else {
        clusters
            .iter()
            .max_by(|a, b| {
                let score = |c: &Cluster| {
                    let lift = if c.lab[0] > paper.lab[0] + 0.03 { 1.25 } else { 1.0 };
                    c.lab[0].powf(1.8) * (1.0 + 0.8 * c.chroma) * c.share.powf(0.20) * lift
                };
                score(a).total_cmp(&score(b)).then_with(|| b.key.cmp(&a.key))
            })
            .map(|c| c.rgb)
            .unwrap_or(paper.rgb)
    };

    // 5. Light direction CSS bearing (0 deg = top/North, 90 = right/East, 180 = bottom, 270 = left).
    let mean_l = sum_l / total_w;
    let mean_x = sum_wx / total_w;
    let mean_y = sum_wy / total_w;
    let gx = (sum_wlx / total_w) - mean_l * mean_x;
    let gy = (sum_wly / total_w) - mean_l * mean_y;
    let grad_mag = (gx * gx + gy * gy).sqrt();
    let (angle, directional) = if grad_mag >= 1e-4 {
        let deg = gx.atan2(-gy).to_degrees().rem_euclid(360.0);
        let rounded = ((deg * 10.0).round() / 10.0) % 360.0;
        (if rounded == 0.0 { 0.0 } else { rounded }, true)
    } else {
        (DEFAULT_ANGLE, false)
    };

    // 6. Font pairing from perceptual image attributes.
    let warmth = (sum_b + 0.35 * sum_a) / total_w;
    let mean_chroma = sum_c / total_w;
    let variance_l = (sum_l2 / total_w - mean_l * mean_l).max(0.0);
    let contrast_spread = variance_l.sqrt();

    let pair = suggest_font_pairing(mean_l, warmth, mean_chroma, contrast_spread);

    // 7. Compact human reason note (no paths).
    let tone = if mean_l < 0.45 {
        "dark"
    } else if mean_l > 0.60 {
        "light"
    } else {
        "mid-tone"
    };
    let temp = if warmth >= 0.015 {
        "warm"
    } else if warmth <= -0.012 {
        "cool"
    } else {
        "neutral"
    };
    let mut cues: Vec<&str> = Vec::with_capacity(3);
    if is_solid {
        cues.push("solid tone");
    } else if sparse_accent {
        cues.push("sparse accent");
    } else if contrast_spread >= 0.22 {
        cues.push("high contrast");
    }
    if ink_derived {
        cues.push("AA-derived ink");
    }
    if directional {
        cues.push(compass_label(angle));
    }
    let cue_text = if cues.is_empty() {
        String::new()
    } else {
        format!(" · {}", cues.join(", "))
    };
    let note = format!(
        "{} {tone} study{cue_text} · {} pairing",
        capitalize_first(temp),
        FONT_PAIRINGS[pair].0
    );

    ImageSummary {
        paper: to_hex(paper.rgb),
        ink: to_hex(ink_rgb),
        accent: to_hex(accent_rgb),
        glow: to_hex(glow_rgb),
        angle,
        pair,
        note,
    }
}

fn suggest_font_pairing(mean_l: f64, warmth: f64, mean_chroma: f64, contrast_spread: f64) -> usize {
    let idx = if mean_l >= 0.52 && warmth >= 0.015 {
        1 // Fraunces / Inter — warm printed-matter editorial
    } else if (mean_l < 0.48 && warmth < -0.005) || (contrast_spread >= 0.24 && warmth < 0.0) {
        2 // Space Grotesk / Space Mono — crisp cool/technical darkroom
    } else if mean_l < 0.48 {
        0 // DM Sans / IBM Plex Mono — editorial warm dark
    } else if mean_chroma < 0.045 && contrast_spread < 0.20 {
        3 // Source Serif 4 / Source Sans 3 — quiet muted documentary
    } else {
        4 // Inter / IBM Plex Mono — clean neutral daylight
    };
    idx.min(FONT_PAIRINGS.len() - 1)
}

fn compass_label(angle: f64) -> &'static str {
    let sector = ((angle + 22.5).rem_euclid(360.0) / 45.0) as usize;
    match sector {
        0 => "top light",
        1 => "top-right light",
        2 => "right light",
        3 => "bottom-right light",
        4 => "bottom light",
        5 => "bottom-left light",
        6 => "left light",
        _ => "top-left light",
    }
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) => c.to_ascii_uppercase().to_string() + chars.as_str(),
        None => String::new(),
    }
}

// ---------------------------------------------------------------------------------------------
// Tests & ignored microbench
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("atomic-intake-{}", uuid::Uuid::new_v4()));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn assert_study_invariants(study: &Study, temp_dir: &Path) {
        assert_eq!(study.digest.len(), 64);
        assert!(
            study
                .digest
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        );
        let paper = parse_hex(&study.paper).expect("valid paper hex");
        let ink = parse_hex(&study.ink).expect("valid ink hex");
        assert!(parse_hex(&study.accent).is_some(), "valid accent hex");
        assert!(parse_hex(&study.glow).is_some(), "valid glow hex");
        assert!(
            contrast_ratio(ink, paper) >= AA_MIN_CONTRAST,
            "ink {} on paper {} must pass WCAG AA (got {:.2})",
            study.ink,
            study.paper,
            contrast_ratio(ink, paper)
        );
        assert!(study.angle.is_finite() && (0.0..360.0).contains(&study.angle));
        assert!(study.pair < FONT_PAIRINGS.len());
        assert!(!study.note.is_empty());
        assert!(!study.note.contains(&temp_dir.to_string_lossy().to_string()));
    }

    #[test]
    fn solid_color_image_preserves_paper_and_derives_aa_ink() {
        let dir = TempDir::new();
        for (name, rgb) in [
            ("mid_gray.png", [128, 128, 128, 255]),
            ("deep_slate.png", [32, 64, 96, 255]),
        ] {
            let file = dir.path().join(name);
            image::RgbaImage::from_pixel(64, 48, image::Rgba(rgb))
                .save(&file)
                .unwrap();
            let study = analyze(&file).unwrap();
            assert_study_invariants(&study, dir.path());
            assert_eq!(study.paper, to_hex([rgb[0], rgb[1], rgb[2]]));
            assert!(study.style.is_none());
            let (tw, th, buf) = study.pixels.as_ref().unwrap();
            assert_eq!((*tw, *th, buf.len()), (64, 48, 64 * 48 * 4));
        }
    }

    #[test]
    fn two_tone_darkroom_preserves_sparse_accent_and_light_bearing() {
        let dir = TempDir::new();
        let file = dir.path().join("darkroom.png");
        let mut img = image::RgbaImage::from_pixel(400, 260, image::Rgba([13, 16, 20, 255]));
        // Small ~3% safelight patch in the upper-right quadrant.
        for y in 20..76 {
            for x in 300..360 {
                img.put_pixel(x, y, image::Rgba([232, 48, 48, 255]));
            }
        }
        img.save(&file).unwrap();

        let study = analyze(&file).unwrap();
        assert_study_invariants(&study, dir.path());
        assert_eq!(study.paper, "#0d1014");
        let accent = parse_hex(&study.accent).unwrap();
        assert!(accent[0] > 200 && accent[1] < 80, "expected red accent, got {}", study.accent);
        assert!(
            (10.0..=85.0).contains(&study.angle),
            "expected top-right CSS bearing, got {}",
            study.angle
        );
    }

    #[test]
    fn transparent_image_falls_back_cleanly() {
        let dir = TempDir::new();
        let file = dir.path().join("empty_alpha.png");
        image::RgbaImage::from_pixel(48, 48, image::Rgba([0, 0, 0, 0]))
            .save(&file)
            .unwrap();

        let study = analyze(&file).unwrap();
        assert_study_invariants(&study, dir.path());
        assert!(study.note.to_ascii_lowercase().contains("transparent"));
    }

    #[test]
    fn thumbnail_bounds_and_unpremultiplied_rgba8() {
        let mut img = image::RgbaImage::from_pixel(1040, 680, image::Rgba([255, 0, 0, 128]));
        img.put_pixel(0, 0, image::Rgba([255, 0, 0, 128]));
        let (tw, th, buf) = thumbnail_rgba8(DynamicImage::ImageRgba8(img));
        assert_eq!((tw, th), (520, 340));
        assert_eq!(buf.len(), 520 * 340 * 4);
        assert_eq!(&buf[0..4], &[255, 0, 0, 128]);
    }

    #[test]
    fn style_json_and_dtcg_json_extract_tokens_and_pairing() {
        let dir = TempDir::new();

        let style_file = dir.path().join("style.json");
        let daylight = pack::paper_daylight();
        fs::write(&style_file, pack::python_json(&daylight)).unwrap();
        let s1 = analyze(&style_file).unwrap();
        assert_study_invariants(&s1, dir.path());
        assert!(s1.pixels.is_none());
        assert_eq!(s1.paper, "#f5f0e6");
        assert_eq!(s1.accent, "#b4441f");
        assert_eq!(s1.pair, 1);
        assert_eq!(s1.style.as_ref().unwrap().palette, daylight.palette);

        let dtcg_file = dir.path().join("tokens.json");
        let slate = pack::studio_slate();
        let exported = system_tokens::export(&slate).unwrap();
        fs::write(&dtcg_file, exported).unwrap();
        let s2 = analyze(&dtcg_file).unwrap();
        assert_study_invariants(&s2, dir.path());
        assert!(s2.pixels.is_none());
        assert_eq!(s2.paper, "#0f1318");
        assert_eq!(s2.accent, "#62c6ff");
        assert_eq!(s2.pair, 2);
        assert_eq!(s2.style.as_ref().unwrap().palette, slate.palette);
    }

    #[test]
    fn untrusted_input_bounds_are_rejected() {
        let dir = TempDir::new();

        // Missing file.
        assert!(analyze(&dir.path().join("missing.png")).is_err());

        // Garbage bytes.
        let junk = dir.path().join("junk.bin");
        fs::write(&junk, b"not an image or json").unwrap();
        assert!(analyze(&junk).is_err());

        // Unsupported image format (GIF89a header).
        let gif = dir.path().join("anim.gif");
        fs::write(&gif, b"GIF89a\x01\x00\x01\x00\x00\x00\x00;").unwrap();
        assert!(analyze(&gif).is_err());

        // Oversized JSON (> 2 MiB).
        let big_json = dir.path().join("huge.json");
        let mut payload = String::with_capacity(MAX_JSON_BYTES + 64);
        payload.push_str("{\"pad\":\"");
        for _ in 0..MAX_JSON_BYTES {
            payload.push('a');
        }
        payload.push_str("\"}");
        fs::write(&big_json, payload).unwrap();
        assert!(analyze(&big_json).is_err());

        // Empty JSON object (no recognizable tokens).
        let empty_json = dir.path().join("empty.json");
        fs::write(&empty_json, "{}").unwrap();
        assert!(analyze(&empty_json).is_err());

        // Crafted PNG claiming > 40 MP dimensions (20000 x 20000).
        let bomb = dir.path().join("bomb.png");
        let mut png = Vec::new();
        png.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(b"IHDR");
        png.extend_from_slice(&20_000u32.to_be_bytes());
        png.extend_from_slice(&20_000u32.to_be_bytes());
        png.extend_from_slice(&[8, 2, 0, 0, 0]);
        png.extend_from_slice(&0u32.to_be_bytes());
        fs::write(&bomb, png).unwrap();
        assert!(analyze(&bomb).is_err());

        #[cfg(unix)]
        {
            let target = dir.path().join("real.png");
            image::RgbaImage::from_pixel(8, 8, image::Rgba([20, 30, 40, 255]))
                .save(&target)
                .unwrap();
            let link = dir.path().join("link.png");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(analyze(&link).is_err());
        }
    }

    #[test]
    #[ignore = "microbench: run with -- --ignored --nocapture"]
    fn bench_thumbnail_and_sample() {
        let (w, h) = (3840u32, 2160u32);
        let mut raw = vec![0u8; (w * h * 3) as usize];
        for y in 0..h as usize {
            for x in 0..w as usize {
                let i = (y * w as usize + x) * 3;
                raw[i] = ((x * 255) / w as usize) as u8;
                raw[i + 1] = ((y * 255) / h as usize) as u8;
                raw[i + 2] = 96;
            }
        }
        let rgb = image::RgbImage::from_raw(w, h, raw).unwrap();
        let iters = 20u32;

        let t0 = std::time::Instant::now();
        let mut last = (0u32, 0u32, Vec::new());
        for _ in 0..iters {
            last = downsample_rgb8_to_rgba8(rgb.as_raw(), w, h, MAX_THUMB_W, MAX_THUMB_H);
        }
        let thumb_ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);

        let t1 = std::time::Instant::now();
        for _ in 0..iters {
            let s = analyze_rgba8(last.0, last.1, &last.2);
            std::hint::black_box(s.paper);
        }
        let sample_ms = t1.elapsed().as_secs_f64() * 1000.0 / f64::from(iters);

        eprintln!(
            "intake 4K microbench ({iters} iters): thumbnail={thumb_ms:.2}ms, sample={sample_ms:.2}ms"
        );
        assert!(last.0 <= MAX_THUMB_W && last.1 <= MAX_THUMB_H);
    }
}
