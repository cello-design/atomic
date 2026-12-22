// Atomic Print, Dither, Retro & Optical Signature Shaders (Family 5).
// All recipes run identically in live Rune fragment shading and offscreen GPU compute export.

fn ps_hash(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(127.1, 311.7));
    let r = q + dot(q, q.yx + 34.23);
    return fract(r.x * r.y);
}

fn ps_ign(p: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

fn ps_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn ps_bayer8(cell: vec2<f32>) -> f32 {
    let wx = floor(cell.x - floor(cell.x * 0.125) * 8.0);
    let wy = floor(cell.y - floor(cell.y * 0.125) * 8.0);
    let ix = u32(clamp(wx, 0.0, 7.0)) & 7u;
    let iy = u32(clamp(wy, 0.0, 7.0)) & 7u;
    let x0 = ix & 1u; let y0 = iy & 1u;
    let x1 = (ix >> 1u) & 1u; let y1 = (iy >> 1u) & 1u;
    let x2 = (ix >> 2u) & 1u; let y2 = (iy >> 2u) & 1u;
    let b0 = ((x0 ^ y0) << 1u) | y0;
    let b1 = ((x1 ^ y1) << 1u) | y1;
    let b2 = ((x2 ^ y2) << 1u) | y2;
    let idx = (b0 << 4u) | (b1 << 2u) | b2;
    return (f32(idx) + 0.5) / 64.0;
}

fn ps_vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = ps_hash(i);
    let b = ps_hash(i + vec2<f32>(1.0, 0.0));
    let c = ps_hash(i + vec2<f32>(0.0, 1.0));
    let d = ps_hash(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn ps_fbm(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    v = v + a * ps_vnoise(q); q = q * 2.03 + vec2<f32>(17.1, 31.7); a = a * 0.5;
    v = v + a * ps_vnoise(q); q = q * 2.01 + vec2<f32>(41.3, 11.9); a = a * 0.5;
    v = v + a * ps_vnoise(q);
    return v;
}

fn ps_shade_field(uv: AtomicUv, nm: vec3<f32>, light_rad: f32, phase: f32) -> f32 {
    let nx = (nm.x - 0.5) * 2.0;
    let ny = (nm.y - 0.5) * 2.0;
    let nz = max(0.25, nm.z);
    let n = normalize(vec3<f32>(nx, ny, nz));
    let ang = light_rad + phase * 0.35;
    let ldir = normalize(vec3<f32>(cos(ang) * 0.72, sin(ang) * 0.72, 0.69));
    let diff = clamp(dot(n, ldir) * 0.5 + 0.5, 0.0, 1.0);
    let sweep = clamp(0.5 + 0.35 * (uv.object_uv.x * cos(ang) + uv.object_uv.y * sin(ang) - 0.5), 0.0, 1.0);
    return clamp(diff * 0.65 + sweep * 0.35, 0.0, 1.0);
}

fn ps_secondary(pigment: vec3<f32>, tint_mix: f32) -> vec3<f32> {
    let custom = atomic_stop(8u);
    let auto_hi = select(atomic_stop(1u), atomic_stop(2u), ps_luma(pigment) > 0.52);
    return mix(auto_hi, custom, clamp(tint_mix, 0.0, 1.0));
}

// 0: Bayer 8x8 Ordered Dither — crisp print/pixel duotone with relief lighting
fn ps_bayer_dither(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let cell = floor(uv.pattern_uv * 92.0);
    let bayer = ps_bayer8(cell);
    let jitter = (ps_hash(cell + vec2<f32>(floor(phase * 4.0), 1.3)) - 0.5) * grain * 0.28;
    let tone = clamp(ps_shade_field(uv, nm, light_rad, phase) + jitter, 0.0, 1.0);
    let on = step(bayer, tone);
    let ink_col = pigment;
    let paper_col = ps_secondary(pigment, tint_mix);
    return mix(ink_col, paper_col, on);
}

// 1: Risograph Duotone — 2-ink soy overprint with physical misregistration & tooth grain
fn ps_risograph(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 56.0;
    let c45 = 0.70710678;
    let rot1 = vec2<f32>(p.x * c45 - p.y * c45, p.x * c45 + p.y * c45);
    let rot2 = vec2<f32>(p.x * 0.9659 - p.y * 0.2588, p.x * 0.2588 + p.y * 0.9659) + vec2<f32>(0.28, -0.19);
    let d1 = length(fract(rot1) - vec2<f32>(0.5)) * 1.4142;
    let d2 = length(fract(rot2) - vec2<f32>(0.5)) * 1.4142;

    let shade = ps_shade_field(uv, nm, light_rad, phase);
    let tooth = (ps_hash(floor(uv.pattern_uv * 220.0)) - 0.5) * (0.14 + 0.30 * grain);
    let ink1 = smoothstep(d1 - 0.14, d1 + 0.14, clamp(1.0 - shade + tooth, 0.0, 1.0));
    let ink2 = smoothstep(d2 - 0.16, d2 + 0.16, clamp(shade * 0.85 + 0.12 + tooth, 0.0, 1.0));

    let paper = atomic_stop(1u);
    let plate_a = pigment;
    let plate_b = mix(atomic_stop(4u), atomic_stop(8u), clamp(tint_mix, 0.0, 1.0));
    // Multiply-style soy overprint on warm paper stock
    let after_a = mix(paper, paper * mix(vec3<f32>(1.0), plate_a, 0.92), ink1);
    let after_b = mix(after_a, after_a * mix(vec3<f32>(1.0), plate_b, 0.88), ink2 * 0.78);
    return clamp(after_b + vec3<f32>(tooth * 0.22), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 2: Stipple — organic blue-noise pointillist dot cloud driven by Horizon light
fn ps_stipple(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let g = uv.pattern_uv * 88.0;
    let cell = floor(g);
    let local = fract(g) - vec2<f32>(0.5);
    let jx = (ps_hash(cell + vec2<f32>(11.3, 4.7)) - 0.5) * (0.45 + 0.35 * grain);
    let jy = (ps_hash(cell + vec2<f32>(29.1, 17.9)) - 0.5) * (0.45 + 0.35 * grain);
    let dist = length(local - vec2<f32>(jx, jy));
    let shade = ps_shade_field(uv, nm, light_rad, phase);
    let prob = ps_ign(cell);
    let radius = clamp((1.0 - shade) * 0.52 + 0.08 * (1.0 - prob), 0.0, 0.56);
    let dot_mask = 1.0 - smoothstep(radius - 0.08, radius + 0.08, dist);
    let bg_col = ps_secondary(pigment, tint_mix);
    return mix(bg_col, pigment, dot_mask);
}

// 3: CRT Scanlines — phosphor aperture grille, horizontal scanlines & subtle RGB fringe
fn ps_scanlines(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv;
    let shade = ps_shade_field(uv, nm, light_rad, phase);
    let hi = ps_secondary(pigment, tint_mix);
    let base = mix(pigment * 0.65, mix(pigment, hi, 0.45), shade);

    let scan = 0.5 + 0.5 * sin((p.y * 190.0 + phase * 6.0) * 3.14159265);
    let sub = fract(p.x * 110.0);
    let r_mask = smoothstep(0.0, 0.15, sub) * (1.0 - smoothstep(0.32, 0.45, sub));
    let g_mask = smoothstep(0.30, 0.45, sub) * (1.0 - smoothstep(0.65, 0.78, sub));
    let b_mask = smoothstep(0.64, 0.78, sub) * (1.0 - smoothstep(0.92, 1.0, sub));
    let grille = mix(vec3<f32>(1.0), vec3<f32>(0.72 + 0.55 * r_mask, 0.72 + 0.55 * g_mask, 0.72 + 0.55 * b_mask), 0.45 + 0.35 * grain);

    let d = (uv.object_uv - vec2<f32>(0.5)) * 2.0;
    let vig = 1.0 - dot(d, d) * 0.18;
    let line_mul = 0.74 + 0.26 * scan;
    let snow = (ps_hash(floor(p * 260.0) + vec2<f32>(floor(phase * 12.0), 0.0)) - 0.5) * 0.12 * grain;
    return clamp(base * grille * line_mul * vig + vec3<f32>(snow), vec3<f32>(0.0), vec3<f32>(1.0));
}

// Crisp 5x6 monospace bitmap glyphs packed into 30 bits: " .:-=+*x#@"
fn ps_ascii_glyph(level: u32, col: u32, row: u32) -> f32 {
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
    return f32((bits >> (row * 5u + col)) & 1u);
}

// 4: ASCII Matrix — crisp real 5x6 bitmap monospace glyphs driven by luminance, pigment & light sweep
fn ps_ascii_matrix(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let grid = uv.pattern_uv * vec2<f32>(42.0, 28.0);
    let cell = floor(grid);
    let f = fract(grid);

    let pig_lum = dot(pigment, vec3<f32>(0.2126, 0.7152, 0.0722));
    let relief_lum = ps_shade_field(uv, nm, light_rad, phase);
    let wave = 0.08 * sin(dot(cell, vec2<f32>(0.32, 0.21)) - phase * 3.0);
    let jitter = (ps_hash(cell + vec2<f32>(floor(phase * 6.0), 0.0)) - 0.5) * 0.22 * grain;
    let shade = clamp(mix(relief_lum, pig_lum * 0.55 + relief_lum * 0.55, 0.55) + wave + jitter, 0.0, 1.0);

    let gx_f = (f.x - 0.14) / 0.72 * 5.0;
    let gy_f = (f.y - 0.12) / 0.76 * 6.0;
    var glyph = 0.0;
    if (gx_f >= 0.0 && gx_f < 5.0 && gy_f >= 0.0 && gy_f < 6.0) {
        let level = u32(clamp(floor(shade * 9.8), 0.0, 9.0));
        glyph = ps_ascii_glyph(level, u32(gx_f), u32(gy_f));
    }

    let bg_col = atomic_stop(0u) * 0.35 + pigment * 0.14;
    let vivid_pigment = clamp(pigment * 1.18 + vec3<f32>(0.08), vec3<f32>(0.0), vec3<f32>(1.0));
    let fg_col = mix(mix(vivid_pigment, atomic_stop(4u), 0.28), ps_secondary(pigment, tint_mix), clamp(tint_mix, 0.0, 1.0));
    let glow = glyph * (0.62 + 0.38 * shade);
    return clamp(mix(bg_col, fg_col, glow), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 5: Topographic — elevation isolines warped by smooth terrain + crisp accent ridge
fn ps_topographic(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 3.4 + vec2<f32>(cos(phase * 0.5) * 0.22, sin(phase * 0.5) * 0.22);
    let elev = ps_fbm(p) * 0.72 + ps_shade_field(uv, nm, light_rad, phase) * 0.28;
    let rings = elev * 14.0;
    let frac_r = abs(fract(rings) - 0.5) * 2.0;
    let minor = 1.0 - smoothstep(0.06, 0.15, 1.0 - frac_r);
    let major_r = abs(fract(rings * 0.25) - 0.5) * 2.0;
    let major = 1.0 - smoothstep(0.03, 0.09, 1.0 - major_r);

    let accent = mix(atomic_stop(4u), atomic_stop(8u), clamp(tint_mix, 0.0, 1.0));
    let line_col = ps_secondary(pigment, tint_mix);
    let tooth = (ps_hash(floor(uv.pattern_uv * 240.0)) - 0.5) * 0.08 * grain;
    var col = mix(pigment, line_col, minor * 0.55);
    col = mix(col, accent, major * 0.92);
    return clamp(col + vec3<f32>(tooth), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 6: Chromatic Glass — frosted prismatic RGB dispersion & Fresnel bevel rim
fn ps_chromatic_glass(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let ang = light_rad + phase * 0.4;
    let disp_dir = vec2<f32>(cos(ang), sin(ang));
    let frost = (vec2<f32>(ps_hash(floor(uv.pattern_uv * 180.0)), ps_hash(floor(uv.pattern_uv * 180.0) + vec2<f32>(7.1, 3.3))) - vec2<f32>(0.5)) * (0.012 + 0.024 * grain);
    let slope = (nm.xy - vec2<f32>(0.5)) * 0.14;
    let base_uv = uv.image_uv + slope + frost;

    let spread = 0.018 + 0.022 * (1.0 - nm.z);
    let r = atomic_sample(base_uv + disp_dir * spread).r;
    let g = atomic_sample(base_uv).g;
    let b = atomic_sample(base_uv - disp_dir * spread).b;
    let refracted = vec3<f32>(r, g, b);

    let fresnel = pow(clamp(1.0 - nm.z, 0.0, 1.0), 2.2);
    let spec = pow(clamp(ps_shade_field(uv, nm, light_rad, phase), 0.0, 1.0), 5.0);
    let prism = vec3<f32>(
        0.5 + 0.5 * sin(uv.object_uv.x * 6.0 + ang),
        0.5 + 0.5 * sin(uv.object_uv.x * 6.0 + ang + 2.094),
        0.5 + 0.5 * sin(uv.object_uv.x * 6.0 + ang + 4.188),
    );
    let tint = mix(pigment, atomic_stop(8u), clamp(tint_mix, 0.0, 1.0));
    var col = mix(refracted, tint, 0.28);
    col = col + prism * fresnel * 0.42 + vec3<f32>(1.0, 0.99, 0.96) * spec * 0.62;
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}
