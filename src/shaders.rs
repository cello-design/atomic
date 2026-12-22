//! Live WGSL fragment shaders for the Rune Style Canvas (`flatbed-style`).
//!
//! Each preset runs directly on the GPU via Anomaly Rune's [`ElementShader`] pipeline over the
//! isolated specimen subtree (`rune_sample_srgb` -> effect -> `rune_from_srgb`), keeping resting
//! windows at 0 idle frames unless `shader.animate` is explicitly enabled.

use crate::pack::{ShaderPreset, StylePack, num, parse_hex};
use rune::{ElementShader, ShaderSpec, ShaderUniforms};

// Uniform slot contract shared by all 5 WGSL presets:
//   0: intensity (0.0 ..= 1.0)
//   1: scale     (0.25 ..= 4.0)
//   2..5: tint sRGB (r, g, b) + animate (0.0 | 1.0)
//   6..8: palette.bg sRGB
//   9..11: palette.ink sRGB
//  12..14: palette.accent sRGB

const FILM_HALATION_WGSL: &str = r#"
fn fb_hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(123.34, 456.21));
    let r = q + dot(q, q + 45.32);
    return fract(r.x * r.y);
}

fn fb_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let src = rune_sample_srgb(in.uv);
    if (src.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let intensity = clamp(rune_param(0u), 0.0, 1.0);
    let scale = max(0.25, rune_param(1u));
    let tint = vec3<f32>(rune_param(2u), rune_param(3u), rune_param(4u));
    let anim = rune_param(5u);

    let px_size = max(u_rune.pixel_size, vec2<f32>(1.0));
    let radius = vec2<f32>(5.5 * scale) / px_size;

    // 8-tap highlight bloom ring for optical film halation
    var bloom = vec3<f32>(0.0);
    let offs = array<vec2<f32>, 8>(
        vec2<f32>(1.0, 0.0), vec2<f32>(-1.0, 0.0),
        vec2<f32>(0.0, 1.0), vec2<f32>(0.0, -1.0),
        vec2<f32>(0.707, 0.707), vec2<f32>(-0.707, 0.707),
        vec2<f32>(0.707, -0.707), vec2<f32>(-0.707, -0.707),
    );
    for (var i: u32 = 0u; i < 8u; i = i + 1u) {
        let s = rune_sample_srgb(in.uv + offs[i] * radius).rgb;
        let hi = max(0.0, fb_luma(s) - 0.42);
        bloom = bloom + s * hi;
    }
    bloom = (bloom / 8.0) * mix(vec3<f32>(1.0, 0.42, 0.18), tint, 0.55);

    // Tactile 35mm grain (static by default; 12 fps film gate when animate is on)
    let tick = select(0.0, floor(u_rune.time * 12.0) * 19.7, anim > 0.5);
    let cell = floor((in.uv * px_size) / max(1.0, scale * 1.15));
    let grain = (fb_hash(cell + vec2<f32>(tick, tick * 0.7)) - 0.5) * 0.11 * intensity;

    // Gentle optical corner vignette
    let d = in.uv - vec2<f32>(0.5);
    let vig = 1.0 - dot(d, d) * (0.48 * intensity);

    var out_rgb = src.rgb * vig + bloom * (1.25 * intensity) + vec3<f32>(grain);
    out_rgb = clamp(out_rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    return rune_from_srgb(vec4<f32>(out_rgb, src.a));
}
"#;

const RISOGRAPH_WGSL: &str = r#"
fn fb_hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(217.13, 389.47));
    let r = q + dot(q, q + 33.17);
    return fract(r.x * r.y);
}

fn fb_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let src = rune_sample_srgb(in.uv);
    if (src.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let intensity = clamp(rune_param(0u), 0.0, 1.0);
    let scale = max(0.25, rune_param(1u));
    let tint = vec3<f32>(rune_param(2u), rune_param(3u), rune_param(4u));
    let anim = rune_param(5u);

    let px_size = max(u_rune.pixel_size, vec2<f32>(1.0));
    let px = in.uv * px_size;

    // Slight second-plate misregistration (prints a warm/spot offset edge)
    let jitter = select(0.0, sin(u_rune.time * 5.0) * 0.35, anim > 0.5);
    let shift = vec2<f32>((1.8 + jitter) * intensity, -1.2 * intensity) / px_size;
    let plate2 = rune_sample_srgb(in.uv + shift).rgb;
    let misreg = max(vec3<f32>(0.0), plate2 - src.rgb);

    // 45-degree rotated halftone screen
    let pitch = max(2.5, 4.5 * scale);
    let c45 = 0.70710678;
    let rot = vec2<f32>(px.x * c45 - px.y * c45, px.x * c45 + px.y * c45);
    let cell_uv = fract(rot / pitch) - vec2<f32>(0.5);
    let dot_dist = length(cell_uv) * 1.4142135;

    let lum = fb_luma(src.rgb);
    let screen_mask = smoothstep(dot_dist - 0.14, dot_dist + 0.14, lum);
    let halftone_rgb = mix(src.rgb * 0.76, min(vec3<f32>(1.0), src.rgb * 1.12), screen_mask);

    // Paper tooth grain
    let tooth = (fb_hash(floor(px / max(1.0, scale))) - 0.5) * 0.09;
    let riso = halftone_rgb + misreg * tint * 0.85 + vec3<f32>(tooth);
    let out_rgb = clamp(mix(src.rgb, riso, intensity), vec3<f32>(0.0), vec3<f32>(1.0));
    return rune_from_srgb(vec4<f32>(out_rgb, src.a));
}
"#;

const CRT_SCAN_WGSL: &str = r#"
@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let src = rune_sample_srgb(in.uv);
    if (src.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let intensity = clamp(rune_param(0u), 0.0, 1.0);
    let scale = max(0.25, rune_param(1u));
    let tint = vec3<f32>(rune_param(2u), rune_param(3u), rune_param(4u));
    let anim = rune_param(5u);

    let px_size = max(u_rune.pixel_size, vec2<f32>(1.0));
    let px = in.uv * px_size;

    // Subtle horizontal RGB subpixel convergence offset
    let chroma = (1.35 * intensity * scale) / px_size.x;
    let r = rune_sample_srgb(in.uv + vec2<f32>(chroma, 0.0)).r;
    let g = src.g;
    let b = rune_sample_srgb(in.uv - vec2<f32>(chroma, 0.0)).b;
    let conv = vec3<f32>(r, g, b);

    // Broadcast PVM horizontal scanlines + subtle vertical aperture grille
    let roll = select(0.0, u_rune.time * 18.0, anim > 0.5);
    let scan = 0.5 + 0.5 * sin((px.y + roll) * 3.14159265 / max(1.0, scale * 1.35));
    let grille = 0.5 + 0.5 * sin(px.x * 3.14159265 / max(1.0, scale * 1.1));
    let line_mul = 1.0 - intensity * (0.24 * (1.0 - scan) + 0.07 * (1.0 - grille));

    // Soft glass edge falloff + subtle phosphor highlight tint
    let d = (in.uv - vec2<f32>(0.5)) * 2.0;
    let glass = 1.0 - dot(d, d) * (0.14 * intensity);
    let phosphor = conv * (1.0 + 0.08 * intensity * tint);

    let out_rgb = clamp(phosphor * line_mul * glass, vec3<f32>(0.0), vec3<f32>(1.0));
    return rune_from_srgb(vec4<f32>(out_rgb, src.a));
}
"#;

const INK_WASH_WGSL: &str = r#"
fn fb_hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(173.7, 291.3));
    let r = q + dot(q, q + 27.19);
    return fract(r.x * r.y);
}

fn fb_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let src = rune_sample_srgb(in.uv);
    if (src.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let intensity = clamp(rune_param(0u), 0.0, 1.0);
    let scale = max(0.25, rune_param(1u));
    let tint = vec3<f32>(rune_param(2u), rune_param(3u), rune_param(4u));
    let anim = rune_param(5u);

    let px_size = max(u_rune.pixel_size, vec2<f32>(1.0));
    let step_uv = vec2<f32>(1.25 * scale) / px_size;

    // 4-neighbor Sobel luminance edge accent
    let l_l = fb_luma(rune_sample_srgb(in.uv - vec2<f32>(step_uv.x, 0.0)).rgb);
    let l_r = fb_luma(rune_sample_srgb(in.uv + vec2<f32>(step_uv.x, 0.0)).rgb);
    let l_u = fb_luma(rune_sample_srgb(in.uv - vec2<f32>(0.0, step_uv.y)).rgb);
    let l_d = fb_luma(rune_sample_srgb(in.uv + vec2<f32>(0.0, step_uv.y)).rgb);
    let grad = length(vec2<f32>(l_r - l_l, l_d - l_u));
    let edge = smoothstep(0.08, 0.38, grad);

    // Subtle paper fiber wash (boils at 6 fps like hand-drawn cel if animate is on)
    let tick = select(0.0, floor(u_rune.time * 6.0) * 11.3, anim > 0.5);
    let px = in.uv * px_size;
    let f1 = fb_hash(floor(px / max(1.0, scale * 2.0)) + vec2<f32>(tick, 0.0));
    let f2 = fb_hash(floor(px / max(1.0, scale * 5.0)) + vec2<f32>(0.0, tick));
    let fiber = ((f1 * 0.6 + f2 * 0.4) - 0.5) * 0.10;

    // Gently posterize midtones + accent edges with ink tint
    let levels = 10.0;
    let washed = floor(src.rgb * levels + 0.5) / levels + vec3<f32>(fiber);
    let inked = mix(washed, mix(src.rgb * 0.35, tint, 0.42), edge * 0.72);
    let out_rgb = clamp(mix(src.rgb, inked, intensity), vec3<f32>(0.0), vec3<f32>(1.0));
    return rune_from_srgb(vec4<f32>(out_rgb, src.a));
}
"#;

const DITHER_BAYER_WGSL: &str = r#"
fn fb_bayer4(p: vec2<u32>) -> f32 {
    let idx = (p.y & 3u) * 4u + (p.x & 3u);
    let m = array<f32, 16>(
         0.0,  8.0,  2.0, 10.0,
        12.0,  4.0, 14.0,  6.0,
         3.0, 11.0,  1.0,  9.0,
        15.0,  7.0, 13.0,  5.0,
    );
    return (m[idx] + 0.5) / 16.0;
}

fn fb_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let src = rune_sample_srgb(in.uv);
    if (src.a <= 0.0) {
        return vec4<f32>(0.0);
    }
    let intensity = clamp(rune_param(0u), 0.0, 1.0);
    let scale = max(0.25, rune_param(1u));
    let anim = rune_param(5u);

    let bg = vec3<f32>(rune_param(6u), rune_param(7u), rune_param(8u));
    let ink = vec3<f32>(rune_param(9u), rune_param(10u), rune_param(11u));
    let accent = vec3<f32>(rune_param(12u), rune_param(13u), rune_param(14u));

    let px_size = max(u_rune.pixel_size, vec2<f32>(1.0));
    let step_px = max(1.0, round(scale * 1.75));
    let cell_f = floor((in.uv * px_size) / step_px);
    let snap_uv = ((cell_f + vec2<f32>(0.5)) * step_px) / px_size;
    let s = rune_sample_srgb(snap_uv).rgb;

    let phase = select(0u, u32(floor(u_rune.time * 8.0)) & 3u, anim > 0.5);
    let thresh = fb_bayer4(vec2<u32>(u32(max(0.0, cell_f.x)) + phase, u32(max(0.0, cell_f.y))));

    // Measure saturation to preserve accent pops while dithering tones across bg -> ink
    let mx = max(s.r, max(s.g, s.b));
    let mn = min(s.r, min(s.g, s.b));
    let sat = select(0.0, (mx - mn) / max(0.001, mx), mx > 0.05);
    let lum = fb_luma(s);

    let mid = mix(bg, ink, 0.5);
    var quant = bg;
    if (sat > 0.28) {
        quant = select(bg, accent, lum + 0.15 > thresh);
    } else if (lum < 0.5) {
        quant = select(bg, mid, (lum * 2.0) > thresh);
    } else {
        quant = select(mid, ink, ((lum - 0.5) * 2.0) > thresh);
    }

    let out_rgb = clamp(mix(src.rgb, quant, intensity), vec3<f32>(0.0), vec3<f32>(1.0));
    return rune_from_srgb(vec4<f32>(out_rgb, src.a));
}
"#;

const HOME_BACKDROP_WGSL: &str = r#"
fn hb_hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(127.1, 311.7));
    let r = q + dot(q, q + 34.53);
    return fract(r.x * r.y);
}

fn hb_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = hb_hash(i);
    let b = hb_hash(i + vec2<f32>(1.0, 0.0));
    let c = hb_hash(i + vec2<f32>(0.0, 1.0));
    let d = hb_hash(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn hb_fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var sum = 0.0;
    var amp = 0.52;
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        sum = sum + amp * hb_noise(p);
        p = vec2<f32>(p.x * 1.62 - p.y * 1.18, p.x * 1.18 + p.y * 1.62) + vec2<f32>(13.7, 7.3);
        amp = amp * 0.5;
    }
    return sum;
}

// Crisp 5x6 monospace bitmap glyphs packed into 30 bits: " .:-=+*x#@"
fn hb_glyph(level: u32, col: u32, row: u32) -> f32 {
    if (col >= 5u || row >= 6u) {
        return 0.0;
    }
    var bits: u32 = 0u;
    switch (min(level, 9u)) {
        case 1u: { bits = 0x00400000u; } // .
        case 2u: { bits = 0x00400080u; } // :
        case 3u: { bits = 0x00003800u; } // -
        case 4u: { bits = 0x000701c0u; } // =
        case 5u: { bits = 0x00023880u; } // +
        case 6u: { bits = 0x000abaa0u; } // *
        case 7u: { bits = 0x22a22a20u; } // x
        case 8u: { bits = 0x00afabeau; } // #
        case 9u: { bits = 0x1c1af62eu; } // @
        default: { bits = 0u; }
    }
    let shift = row * 5u + col;
    return f32((bits >> shift) & 1u);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let accent = vec3<f32>(rune_param(0u), rune_param(1u), rune_param(2u));
    let anim = rune_param(3u);
    let tex = clamp(rune_param(4u), 0.0, 1.0);
    let t = select(0.0, u_rune.time * 0.22, anim > 0.5);

    let px_size = max(u_rune.pixel_size, vec2<f32>(1.0));
    let aspect = px_size.x / max(1.0, px_size.y);
    let p = vec2<f32>((in.uv.x - 0.5) * aspect, in.uv.y - 0.5);

    // Calm center framing so resumed artwork and UI cards stay effortless to read
    let stage_d = length(vec2<f32>((in.uv.x - 0.5) * 1.55, (in.uv.y - 0.48) * 1.42));
    let wing_mask = smoothstep(0.28, 0.88, stage_d);
    let atmosphere = 0.14 + 0.86 * wing_mask;

    // Solarpunk x Synthwave domain-warped aurora ribbons
    let warp_a = hb_fbm(p * 1.55 + vec2<f32>(t * 0.45, -t * 0.28));
    let warp_b = hb_fbm(p * 2.15 + vec2<f32>(-t * 0.32 + warp_a * 1.15, t * 0.38));
    let ribbon1 = exp(-pow((p.y + 0.12 * sin(p.x * 2.3 + t * 1.15) + (warp_a - 0.5) * 0.55) * 3.8, 2.0));
    let ribbon2 = exp(-pow((p.y - 0.18 + 0.14 * cos(p.x * 1.85 - t * 0.85) + (warp_b - 0.5) * 0.48) * 4.4, 2.0));
    let solar_bloom = exp(-dot(p - vec2<f32>(-0.52 * aspect * 0.5, -0.30), p - vec2<f32>(-0.52 * aspect * 0.5, -0.30)) * 2.2);
    let top_canopy = exp(-dot(p - vec2<f32>(-0.34 * aspect * 0.5, -0.48), p - vec2<f32>(-0.34 * aspect * 0.5, -0.48)) * 3.0)
        + exp(-dot(p - vec2<f32>(0.38 * aspect * 0.5, -0.46), p - vec2<f32>(0.38 * aspect * 0.5, -0.46)) * 3.2) * 0.72;
    let synth_bloom = exp(-dot(p - vec2<f32>(0.52 * aspect * 0.5, 0.22), p - vec2<f32>(0.52 * aspect * 0.5, 0.22)) * 2.2);

    let bg_top = vec3<f32>(0.043, 0.055, 0.090);
    let bg_bot = vec3<f32>(0.062, 0.052, 0.098);
    var col = mix(bg_top, bg_bot, in.uv.y);

    let emerald = vec3<f32>(0.22, 0.94, 0.66);
    let solar_gold = vec3<f32>(1.00, 0.76, 0.30);
    let synth_blue = vec3<f32>(0.26, 0.62, 1.00);
    let synth_mag = vec3<f32>(0.88, 0.34, 0.86);

    let warm_solar = mix(emerald, solar_gold, clamp(0.35 + 0.55 * warp_b, 0.0, 1.0));
    let cool_synth = mix(synth_blue, synth_mag, clamp(0.22 + 0.50 * warp_a, 0.0, 1.0));
    let aurora_hue = mix(mix(cool_synth, warm_solar, smoothstep(-0.45, 0.55, p.x + 0.25 * p.y)), accent, 0.16);

    let energy = clamp(ribbon1 * 0.68 + ribbon2 * 0.56 + solar_bloom * 0.52 + top_canopy * 0.55 + synth_bloom * 0.48, 0.0, 1.45);
    col = col + aurora_hue * (energy * 0.29 * atmosphere * tex);

    // Subtle synthwave perspective horizon grid along lower wings
    let hy = in.uv.y - 0.56;
    if (hy > 0.0) {
        let depth = 0.22 / (hy + 0.045);
        let gx = abs(fract((in.uv.x - 0.5) * depth * 3.2 + 0.5) - 0.5);
        let gy = abs(fract(depth * 0.85 - t * 0.65) - 0.5);
        let line_x = 1.0 - smoothstep(0.012, 0.036, gx);
        let line_y = 1.0 - smoothstep(0.015, 0.042, gy);
        let grid_fade = smoothstep(0.0, 0.22, hy) * (1.0 - smoothstep(0.34, 0.46, hy));
        let grid = max(line_x, line_y) * grid_fade * wing_mask * 0.10 * tex;
        col = col + mix(synth_mag, emerald, 0.45) * grid;
    }

    // Crisp contrasting monospace ASCII field driven by the shader luminance wave
    let cell_px = vec2<f32>(11.0, 15.0);
    let px = in.uv * px_size;
    let cell = floor(px / cell_px);
    let local = fract(px / cell_px);

    // Sample aurora energy at cell center so each ASCII glyph is crisp and coherent
    let cell_uv = ((cell + vec2<f32>(0.5)) * cell_px) / px_size;
    let cp = vec2<f32>((cell_uv.x - 0.5) * aspect, cell_uv.y - 0.5);
    let cw = hb_fbm(cp * 1.7 + vec2<f32>(t * 0.42, -t * 0.26));
    let cr1 = exp(-pow((cp.y + 0.12 * sin(cp.x * 2.3 + t * 1.15) + (cw - 0.5) * 0.55) * 3.6, 2.0));
    let cr2 = exp(-pow((cp.y - 0.18 + 0.14 * cos(cp.x * 1.85 - t * 0.85) + (cw - 0.5) * 0.45) * 4.2, 2.0));
    let pulse = 0.5 + 0.5 * sin(dot(cell, vec2<f32>(0.21, 0.13)) - t * 2.4 + cw * 3.2);
    let c_stage = smoothstep(0.30, 0.86, length(vec2<f32>((cell_uv.x - 0.5) * 1.55, (cell_uv.y - 0.48) * 1.42)));
    let field = clamp((cr1 * 0.72 + cr2 * 0.58 + cw * 0.34 + pulse * 0.18) * (0.12 + 0.88 * c_stage), 0.0, 1.0);

    // Map local cell coords into crisp 5x6 bitmap with clean 1px margins
    let gx_f = (local.x - 0.16) / 0.68 * 5.0;
    let gy_f = (local.y - 0.14) / 0.72 * 6.0;
    var glyph_mask = 0.0;
    if (gx_f >= 0.0 && gx_f < 5.0 && gy_f >= 0.0 && gy_f < 6.0) {
        let level = u32(clamp(floor(field * 9.8), 0.0, 9.0));
        glyph_mask = hb_glyph(level, u32(gx_f), u32(gy_f));
    }

    let glyph_tint = mix(aurora_hue, vec3<f32>(0.93, 0.98, 0.95), 0.34);
    let glyph_alpha = glyph_mask * (0.06 + 0.34 * field) * (0.18 + 0.82 * c_stage) * tex;
    col = mix(col, glyph_tint, clamp(glyph_alpha, 0.0, 0.52));

    // Whisper-fine film grain to eliminate 8-bit dark gradient banding
    let dither = (hb_hash(floor(px) + vec2<f32>(floor(t * 24.0), 0.0)) - 0.5) * 0.016 * tex;
    col = clamp(col + vec3<f32>(dither), vec3<f32>(0.0), vec3<f32>(1.0));
    return rune_from_srgb(vec4<f32>(col, 1.0));
}
"#;

pub fn home_backdrop_spec() -> ShaderSpec {
    use std::sync::OnceLock;
    static HOME: OnceLock<ShaderSpec> = OnceLock::new();
    HOME.get_or_init(|| ShaderSpec::new(HOME_BACKDROP_WGSL)).clone()
}

/// Builds the live synthwave × solarpunk + contrasting ASCII backdrop shader for the Home screen.
/// `texture_intensity` in `0.0..=1.0` fades aurora, grid, glyphs, and grain into the calm base
/// independently of `animate` while preserving the native look at `1.0`.
pub fn home_backdrop_shader(
    accent_hex: &str,
    animate: bool,
    texture_intensity: f32,
) -> ElementShader {
    let accent = srgb3(accent_hex);
    let intensity = if texture_intensity.is_finite() {
        texture_intensity.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let uniforms = ShaderUniforms::new()
        .f32(accent[0])
        .f32(accent[1])
        .f32(accent[2])
        .f32(if animate { 1.0 } else { 0.0 })
        .f32(intensity);
    ElementShader::new(home_backdrop_spec())
        .uniforms(uniforms)
        .clock(animate)
}

const TOPBAR_SHADER_WGSL: &str = r#"
fn tb_hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(127.1, 311.7));
    let r = q + dot(q, q + 34.53);
    return fract(r.x * r.y);
}

fn tb_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    return mix(
        mix(tb_hash(i), tb_hash(i + vec2<f32>(1.0, 0.0)), u.x),
        mix(tb_hash(i + vec2<f32>(0.0, 1.0)), tb_hash(i + vec2<f32>(1.0, 1.0)), u.x),
        u.y,
    );
}

fn tb_fbm(p_in: vec2<f32>) -> f32 {
    var p = p_in;
    var sum = 0.0;
    var amp = 0.55;
    for (var i: u32 = 0u; i < 3u; i = i + 1u) {
        sum = sum + amp * tb_noise(p);
        p = vec2<f32>(p.x * 1.68 - p.y * 1.12, p.x * 1.12 + p.y * 1.68) + vec2<f32>(9.3, 4.7);
        amp = amp * 0.5;
    }
    return sum;
}

fn tb_glyph(level: u32, col: u32, row: u32) -> f32 {
    if (col >= 5u || row >= 6u) {
        return 0.0;
    }
    var bits: u32 = 0u;
    switch (min(level, 8u)) {
        case 1u: { bits = 0x00400000u; } // .
        case 2u: { bits = 0x00400080u; } // :
        case 3u: { bits = 0x00003800u; } // -
        case 4u: { bits = 0x000701c0u; } // =
        case 5u: { bits = 0x00023880u; } // +
        case 6u: { bits = 0x000abaa0u; } // *
        case 7u: { bits = 0x22a22a20u; } // x
        case 8u: { bits = 0x00afabeau; } // #
        default: { bits = 0u; }
    }
    return f32((bits >> (row * 5u + col)) & 1u);
}

@fragment
fn fs_main(in: RuneShaderIn) -> @location(0) vec4<f32> {
    let accent = vec3<f32>(rune_param(0u), rune_param(1u), rune_param(2u));
    let anim = rune_param(3u);
    let t = select(0.0, u_rune.time * 0.20, anim > 0.5);

    let px_size = max(u_rune.pixel_size, vec2<f32>(1.0));
    let px = in.uv * px_size;

    // Horizontal coordinates in logical bar-height units so the aurora never squashes
    let p = vec2<f32>(px.x / max(44.0, px_size.y) * 0.28, in.uv.y - 0.5);
    let w1 = tb_fbm(p * vec2<f32>(1.35, 2.2) + vec2<f32>(t * 0.36, -t * 0.14));
    let w2 = tb_fbm(p * vec2<f32>(1.95, 2.6) + vec2<f32>(-t * 0.26 + w1 * 0.85, t * 0.18));

    let base = vec3<f32>(0.052, 0.064, 0.095);
    let emerald = vec3<f32>(0.22, 0.94, 0.66);
    let solar_gold = vec3<f32>(1.00, 0.76, 0.30);
    let synth_blue = vec3<f32>(0.26, 0.62, 1.00);
    let synth_mag = vec3<f32>(0.88, 0.34, 0.86);

    // Cool synthwave blue/violet canopy behind the left brand/traffic lights, flowing into solarpunk emerald/gold right
    let left_glow = exp(-pow(in.uv.x * 2.8, 2.0)) * (0.68 + 0.32 * (1.0 - in.uv.y));
    let right_glow = exp(-pow((1.0 - in.uv.x) * 3.1, 2.0)) * (0.52 + 0.48 * (1.0 - in.uv.y));
    let band = exp(-pow((in.uv.y - 0.38 + 0.22 * sin(p.x * 2.1 + t * 0.95) + (w1 - 0.5) * 0.45) * 2.6, 2.0));

    let warm = mix(emerald, solar_gold, clamp(0.30 + 0.52 * w2, 0.0, 1.0));
    let cool = mix(synth_blue, synth_mag, clamp(0.22 + 0.48 * w1, 0.0, 1.0));
    let hue = mix(mix(cool, warm, smoothstep(0.10, 0.90, in.uv.x)), accent, 0.15);

    let energy = clamp(left_glow * 0.65 + right_glow * 0.55 + band * 0.46 + w2 * 0.22, 0.0, 1.3);
    var col = base + hue * (energy * 0.24);

    // Subtle crisp monospace ASCII shimmer along the topbar
    let cell_px = vec2<f32>(10.0, 14.0);
    let cell = floor(px / cell_px);
    let local = fract(px / cell_px);
    let c_uv = ((cell + vec2<f32>(0.5)) * cell_px) / px_size;
    let cp = vec2<f32>((c_uv.x * px_size.x) / max(44.0, px_size.y) * 0.28, c_uv.y - 0.5);
    let cw = tb_fbm(cp * vec2<f32>(1.5, 2.4) + vec2<f32>(t * 0.34, -t * 0.12));
    let pulse = 0.5 + 0.5 * sin(dot(cell, vec2<f32>(0.24, 0.19)) - t * 2.1 + cw * 2.8);
    let edge_boost = 0.45 + 0.55 * max(exp(-pow(c_uv.x * 2.8, 2.0)), exp(-pow((1.0 - c_uv.x) * 3.0, 2.0)));
    let field = clamp((cw * 0.65 + pulse * 0.35) * edge_boost, 0.0, 1.0);

    let gx_f = (local.x - 0.16) / 0.68 * 5.0;
    let gy_f = (local.y - 0.14) / 0.72 * 6.0;
    var gmask = 0.0;
    if (gx_f >= 0.0 && gx_f < 5.0 && gy_f >= 0.0 && gy_f < 6.0) {
        let level = u32(clamp(floor(field * 8.4), 0.0, 8.0));
        gmask = tb_glyph(level, u32(gx_f), u32(gy_f));
    }
    let glyph_tint = mix(hue, vec3<f32>(0.94, 0.98, 0.96), 0.32);
    col = mix(col, glyph_tint, clamp(gmask * (0.07 + 0.24 * field), 0.0, 0.34));

    // Whisper-thin prismatic hairline along bottom edge separating header from canvas
    let bottom_rim = smoothstep(px_size.y - 1.5, px_size.y - 0.2, px.y);
    col = mix(col, mix(vec3<f32>(0.16, 0.20, 0.27), hue, 0.28), bottom_rim * 0.75);

    return rune_from_srgb(vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0));
}
"#;

pub fn topbar_spec() -> ShaderSpec {
    use std::sync::OnceLock;
    static TOPBAR: OnceLock<ShaderSpec> = OnceLock::new();
    TOPBAR.get_or_init(|| ShaderSpec::new(TOPBAR_SHADER_WGSL)).clone()
}

/// Builds the live synthwave × solarpunk + contrasting ASCII shader for the canvas topbar.
pub fn topbar_shader(accent_hex: &str, animate: bool) -> ElementShader {
    let accent = srgb3(accent_hex);
    let uniforms = ShaderUniforms::new()
        .f32(accent[0])
        .f32(accent[1])
        .f32(accent[2])
        .f32(if animate { 1.0 } else { 0.0 });
    ElementShader::new(topbar_spec())
        .uniforms(uniforms)
        .clock(animate)
}

pub fn spec_for(preset: ShaderPreset) -> Option<ShaderSpec> {
    use std::sync::OnceLock;
    static FILM: OnceLock<ShaderSpec> = OnceLock::new();
    static RISO: OnceLock<ShaderSpec> = OnceLock::new();
    static CRT: OnceLock<ShaderSpec> = OnceLock::new();
    static INK: OnceLock<ShaderSpec> = OnceLock::new();
    static DITHER: OnceLock<ShaderSpec> = OnceLock::new();
    let spec = match preset {
        ShaderPreset::None => return None,
        ShaderPreset::FilmHalation => FILM.get_or_init(|| ShaderSpec::new(FILM_HALATION_WGSL)),
        ShaderPreset::Risograph => RISO.get_or_init(|| ShaderSpec::new(RISOGRAPH_WGSL)),
        ShaderPreset::CrtScan => CRT.get_or_init(|| ShaderSpec::new(CRT_SCAN_WGSL)),
        ShaderPreset::InkWash => INK.get_or_init(|| ShaderSpec::new(INK_WASH_WGSL)),
        ShaderPreset::DitherBayer => DITHER.get_or_init(|| ShaderSpec::new(DITHER_BAYER_WGSL)),
    };
    Some(spec.clone())
}

/// All custom WGSL shader specs to prewarm at startup on a background thread.
pub fn all_specs() -> Vec<ShaderSpec> {
    let mut specs: Vec<ShaderSpec> = ShaderPreset::ALL.into_iter().filter_map(spec_for).collect();
    specs.push(home_backdrop_spec());
    specs.push(topbar_spec());
    specs
}

fn srgb3(hex: &str) -> [f32; 3] {
    let [r, g, b] = parse_hex(hex).unwrap_or([255, 206, 88]);
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0]
}

/// Builds a Rune [`ElementShader`] for the pack's active shader preset, or `None` for clean bypass.
pub fn element_shader(p: &StylePack) -> Option<ElementShader> {
    let cfg = p.shader_effective();
    let spec = spec_for(cfg.preset)?;
    let tint = srgb3(p.palette.get(&cfg.tint).unwrap_or(&cfg.tint));
    let bg = srgb3(&p.palette.bg);
    let ink = srgb3(&p.palette.ink);
    let accent = srgb3(&p.palette.accent);
    let uniforms = ShaderUniforms::new()
        .f32(num(&cfg.intensity).clamp(0.0, 1.0) as f32)
        .f32(num(&cfg.scale).clamp(0.25, 4.0) as f32)
        .vec4([tint[0], tint[1], tint[2], if cfg.animate { 1.0 } else { 0.0 }])
        .f32(bg[0])
        .f32(bg[1])
        .f32(bg[2])
        .f32(ink[0])
        .f32(ink[1])
        .f32(ink[2])
        .f32(accent[0])
        .f32(accent[1])
        .f32(accent[2]);
    Some(ElementShader::new(spec).uniforms(uniforms).clock(cfg.animate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{Nudge, editorial_warm};

    #[test]
    fn prewarms_all_five_active_wgsl_presets() {
        assert_eq!(all_specs().len(), 7);
        assert!(spec_for(ShaderPreset::None).is_none());
        let clean = editorial_warm();
        assert!(element_shader(&clean).is_none());
        for preset in ShaderPreset::ALL.into_iter().filter(|&p| p != ShaderPreset::None) {
            let styled = clean.nudged(Nudge::SetShader(preset));
            assert!(element_shader(&styled).is_some(), "missing shader for {preset:?}");
        }
    }

    #[test]
    fn home_backdrop_wgsl_validates_in_naga() {
        use naga::front::wgsl;
        use naga::valid::{Capabilities, ValidationFlags, Validator};
        for (name, body) in [
            ("home backdrop", HOME_BACKDROP_WGSL),
            ("topbar", TOPBAR_SHADER_WGSL),
        ] {
            let full = format!("{}\n{body}", rune::ELEMENT_SHADER_PRELUDE_WGSL);
            let module = wgsl::parse_str(&full).unwrap_or_else(|e| {
                panic!("{name} WGSL parse failed:\n{}", e.emit_to_string(&full))
            });
            Validator::new(ValidationFlags::all(), Capabilities::empty())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{name} WGSL validate failed: {e:?}"));
        }
    }
}
