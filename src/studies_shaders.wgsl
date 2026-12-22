// Atomic Tier 1 Curated Tactile Study Fills (Family 6).
// Hand-adapted from gokayfem/glsl-studies (MIT License, Copyright (c) 2026 Gökay Aydoğan).
// See THIRD_PARTY_NOTICES.md. Every recipe is strictly fixed-cost (0 idle frames when static)
// and re-themes automatically with style.json palette tokens (`atomic_stop(0u..8u)` + `pigment`).

fn st_hash21(p: vec2<f32>) -> f32 {
    let q = fract(p * vec2<f32>(0.1031, 0.1030));
    let r = q + dot(q, q.yx + 33.33);
    return fract((r.x + r.y) * r.x);
}

fn st_hash22(p: vec2<f32>) -> vec2<f32> {
    let q = fract(vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973));
    let r = q + dot(q, q.yzx + 33.33);
    return fract((r.xx + r.yz) * r.zy);
}

fn st_noise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (3.0 - 2.0 * f);
    let a = st_hash21(i);
    let b = st_hash21(i + vec2<f32>(1.0, 0.0));
    let c = st_hash21(i + vec2<f32>(0.0, 1.0));
    let d = st_hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn st_fbm(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    v = v + a * st_noise(q); q = vec2<f32>(q.x * 1.6 - q.y * 1.2, q.x * 1.2 + q.y * 1.6) + vec2<f32>(11.3, 5.7); a = a * 0.5;
    v = v + a * st_noise(q); q = vec2<f32>(q.x * 1.6 - q.y * 1.2, q.x * 1.2 + q.y * 1.6) + vec2<f32>(23.1, 17.9); a = a * 0.5;
    v = v + a * st_noise(q); q = vec2<f32>(q.x * 1.6 - q.y * 1.2, q.x * 1.2 + q.y * 1.6) + vec2<f32>(37.7, 29.3); a = a * 0.5;
    v = v + a * st_noise(q);
    return v;
}

fn st_rot(p: vec2<f32>, a: f32) -> vec2<f32> {
    let c = cos(a);
    let s = sin(a);
    return vec2<f32>(p.x * c - p.y * s, p.x * s + p.y * c);
}

fn st_voronoi(p: vec2<f32>, jitter: f32) -> vec3<f32> {
    let n = floor(p);
    let f = fract(p);
    var md = 8.0;
    var md2 = 8.0;
    var id = 0.0;
    for (var j: i32 = -1; j <= 1; j = j + 1) {
        for (var i: i32 = -1; i <= 1; i = i + 1) {
            let g = vec2<f32>(f32(i), f32(j));
            let o = st_hash22(n + g);
            let r = g + vec2<f32>(0.5) + (o - vec2<f32>(0.5)) * jitter - f;
            let d = dot(r, r);
            if (d < md) {
                md2 = md;
                md = d;
                id = o.x;
            } else if (d < md2) {
                md2 = d;
            }
        }
    }
    let f1 = sqrt(md);
    let f2 = sqrt(md2);
    return vec3<f32>(f2 - f1, f1, id);
}

fn st_light_dir(light_rad: f32, phase: f32) -> vec3<f32> {
    let ang = light_rad + phase * 0.35;
    return normalize(vec3<f32>(cos(ang) * 0.72, sin(ang) * 0.72, 0.69));
}

fn st_accent(pigment: vec3<f32>, tint_mix: f32) -> vec3<f32> {
    return mix(atomic_stop(4u), atomic_stop(8u), clamp(tint_mix, 0.0, 1.0));
}

// 0 (print): Letterpress impression with ink squeeze & cotton fibre relief
fn st_letterpress(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 28.0;
    let fibre = st_fbm(p * vec2<f32>(1.4, 2.8)) * 0.6 + st_noise(p * 7.5) * 0.4;
    let depth = clamp(nm.z, 0.0, 1.0);
    let bevel = smoothstep(0.06, 0.24, depth) * (1.0 - smoothstep(0.24, 0.46, depth));
    let ldir = st_light_dir(light_rad, phase);
    let slope = normalize(vec3<f32>((nm.x - 0.5) * 2.4, (nm.y - 0.5) * 2.4, 0.75));
    let relief_lit = clamp(dot(slope, ldir) * 0.5 + 0.5, 0.0, 1.0);
    // Ink drains slightly from interior peaks into a crisp perimeter meniscus
    let squeeze = smoothstep(0.08, 0.22, depth) * (1.0 - smoothstep(0.22, 0.36, depth));
    let paper = mix(atomic_stop(1u), atomic_stop(0u), 0.25);
    let ink_col = mix(pigment, pigment * 0.72, squeeze * 0.65);
    let breakthrough = smoothstep(0.62 - grain * 0.22, 0.88, fibre) * 0.22;
    let base = mix(ink_col, paper, breakthrough);
    let accent_rim = st_accent(pigment, tint_mix);
    let lit = base * (0.86 + 0.24 * relief_lit) + accent_rim * bevel * 0.08;
    return clamp(lit + vec3<f32>((fibre - 0.5) * (0.08 + grain * 0.14)), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 1 (print): Offset halftone rosette — 4-angle rotated print screen interference
fn st_offset_rosette(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let freq = 48.0;
    let p = uv.pattern_uv * freq;
    let r1 = length(fract(st_rot(p, 0.2618)) - vec2<f32>(0.5));
    let r2 = length(fract(st_rot(p, 1.3090)) - vec2<f32>(0.5));
    let r3 = length(fract(st_rot(p, 0.7854)) - vec2<f32>(0.5));
    let ldir = st_light_dir(light_rad, phase);
    let shade = clamp(dot(normalize(vec3<f32>(nm.x - 0.5, nm.y - 0.5, 0.6)), ldir) * 0.5 + 0.5, 0.0, 1.0);
    let tooth = (st_noise(uv.pattern_uv * 160.0) - 0.5) * (0.06 + grain * 0.14);
    let d1 = 1.0 - smoothstep(0.16 + shade * 0.24 - 0.06, 0.16 + shade * 0.24 + 0.06, r1 + tooth);
    let d2 = 1.0 - smoothstep(0.14 + (1.0 - shade) * 0.22 - 0.06, 0.14 + (1.0 - shade) * 0.22 + 0.06, r2 + tooth);
    let d3 = 1.0 - smoothstep(0.12 + shade * 0.16 - 0.05, 0.12 + shade * 0.16 + 0.05, r3 + tooth);
    let paper = atomic_stop(1u);
    let acc = st_accent(pigment, tint_mix);
    let ink = atomic_stop(2u);
    let c1 = mix(paper, paper * mix(vec3<f32>(1.0), pigment, 0.88), d1);
    let c2 = mix(c1, c1 * mix(vec3<f32>(1.0), acc, 0.82), d2 * 0.75);
    return clamp(mix(c2, c2 * mix(vec3<f32>(1.0), ink, 0.55), d3 * 0.45), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 2 (materials): Silk brocade — woven damask warp/weft with anisotropic luster
fn st_silk_brocade(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 18.0;
    let warp = sin(p.x * 6.28318 * 4.0) * 0.5 + 0.5;
    let weft = sin(p.y * 6.28318 * 4.0) * 0.5 + 0.5;
    let motif_p = fract(p * 0.25) - vec2<f32>(0.5);
    let motif = smoothstep(0.36, 0.28, length(motif_p * vec2<f32>(1.0, 1.35)) + 0.08 * sin(atan2(motif_p.y, motif_p.x) * 6.0));
    let ang = light_rad + phase * 0.4;
    let aniso_w = pow(clamp(cos(ang - 0.2) * 0.5 + 0.5, 0.0, 1.0), 2.5);
    let aniso_f = pow(clamp(sin(ang + 0.2) * 0.5 + 0.5, 0.0, 1.0), 2.5);
    let sheen = mix(warp * aniso_w, weft * aniso_f, motif);
    let gold = mix(st_accent(pigment, tint_mix), vec3<f32>(0.96, 0.86, 0.62), 0.35);
    let base = mix(pigment * 0.78, gold, motif * 0.62);
    let micro = (st_noise(uv.pattern_uv * 120.0) - 0.5) * grain * 0.14;
    return clamp(base + vec3<f32>(sheen * 0.28 + micro), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 3 (materials): Soap film thin-film spectral iridescence
fn st_soap_film(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.object_uv * 3.4;
    let swirl = st_fbm(p + vec2<f32>(phase * 0.18, -phase * 0.12));
    let thickness = 2.4 + swirl * 4.2 + (nm.x - nm.y) * 1.8 + cos(light_rad) * 0.9;
    let irid = 0.5 + 0.5 * cos(vec3<f32>(0.0, 2.094, 4.188) + vec3<f32>(thickness * 3.14159));
    let fresnel = pow(clamp(1.0 - nm.z * 0.72, 0.0, 1.0), 1.8);
    let acc = st_accent(pigment, tint_mix);
    let film = mix(irid, mix(irid, acc, 0.42), 0.35 + tint_mix * 0.35);
    let spec = pow(clamp(dot(normalize(vec3<f32>(nm.x - 0.5, nm.y - 0.5, 0.7)), st_light_dir(light_rad, phase)), 0.0, 1.0), 10.0);
    let out_c = mix(pigment * 0.45, film, 0.48 + 0.42 * fresnel) + vec3<f32>(spec * 0.38);
    return clamp(out_c + vec3<f32>((st_noise(p * 24.0) - 0.5) * grain * 0.08), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 4 (textiles): Stockinette knit loops — interlocking V-stitch yarn shading
fn st_knit_weave(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let g = uv.pattern_uv * vec2<f32>(34.0, 28.0);
    let cell = floor(g);
    let f = fract(g);
    let side = abs(f.x - 0.5) * 2.0;
    let arch = fract(f.y + side * 0.55);
    let loop_h = sin(arch * 3.14159) * (1.0 - 0.35 * abs(side - 0.5));
    let twist = sin((f.x * 6.0 + f.y * 8.0) * 3.14159) * 0.08;
    let fuzz = (st_noise(uv.pattern_uv * 180.0 + cell * 0.7) - 0.5) * (0.10 + grain * 0.18);
    let ldir = st_light_dir(light_rad, phase);
    let lit = clamp(0.65 + 0.35 * ldir.z + 0.25 * (loop_h - 0.5), 0.2, 1.3);
    let yarn_a = pigment;
    let yarn_b = mix(pigment * 0.74, st_accent(pigment, tint_mix), 0.16 + tint_mix * 0.25);
    let base = mix(yarn_b, yarn_a, smoothstep(0.18, 0.78, loop_h + twist));
    return clamp(base * lit + vec3<f32>(fuzz), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 5 (textiles): Organic linen slub weave with cross-hatch yarn thickness variation
fn st_linen_slub(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 64.0;
    let gx = floor(p.x);
    let gy = floor(p.y);
    let slub_x = st_noise(vec2<f32>(gx * 0.35, p.y * 0.08));
    let slub_y = st_noise(vec2<f32>(p.x * 0.08, gy * 0.35));
    let tx = smoothstep(0.08, 0.48, abs(fract(p.x) - 0.5));
    let ty = smoothstep(0.08, 0.48, abs(fract(p.y) - 0.5));
    let over = ((i32(gx) + i32(gy)) & 1) == 0;
    let thread_h = select(1.0 - ty + slub_y * 0.25, 1.0 - tx + slub_x * 0.25, over);
    let warm = mix(pigment, atomic_stop(1u), 0.18);
    let cool = mix(pigment * 0.80, st_accent(pigment, tint_mix), 0.10 + tint_mix * 0.20);
    let base = mix(cool, warm, clamp(thread_h * 0.75, 0.0, 1.0));
    let tooth = (st_noise(p * 2.7) - 0.5) * (0.07 + grain * 0.16);
    return clamp(base + vec3<f32>(tooth), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 6 (ceramics): Crazed celadon crackle glaze — Voronoi kiln fissures + depth sheen
fn st_celadon_crackle(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 9.5;
    let warp = vec2<f32>(st_fbm(p * 0.55), st_fbm(p * 0.55 + vec2<f32>(7.1, 3.4))) * 0.42;
    let v1 = st_voronoi(p + warp, 0.88);
    let v2 = st_voronoi(p * 2.3 + warp * 1.4, 0.82);
    let crack1 = 1.0 - smoothstep(0.012, 0.052, v1.x);
    let crack2 = (1.0 - smoothstep(0.010, 0.042, v2.x)) * 0.45;
    let cracks = clamp(crack1 + crack2, 0.0, 1.0);
    let ldir = st_light_dir(light_rad, phase);
    let glaze_n = normalize(vec3<f32>((nm.x - 0.5) * 1.4, (nm.y - 0.5) * 1.4, 0.82));
    let spec = pow(clamp(dot(glaze_n, ldir), 0.0, 1.0), 14.0);
    let celadon = mix(pigment, pigment * (0.94 + 0.12 * v1.z), 0.7);
    let stain = mix(atomic_stop(2u), pigment * 0.42, 0.55);
    let out_c = mix(celadon, stain, cracks * 0.78) + vec3<f32>(spec * 0.34);
    return clamp(out_c + vec3<f32>((st_noise(p * 12.0) - 0.5) * grain * 0.06), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 7 (ceramics): Kintsugi gold/accent lacquer seam joining fractured ceramic shards
fn st_kintsugi_seam(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 5.2;
    let warp = vec2<f32>(st_fbm(p * 0.7), st_fbm(p * 0.7 + vec2<f32>(4.7, 9.2))) * 0.55;
    let v = st_voronoi(p + warp, 0.90);
    let seam = 1.0 - smoothstep(0.025, 0.095, v.x);
    let core = 1.0 - smoothstep(0.008, 0.038, v.x);
    let ldir = st_light_dir(light_rad, phase);
    let glint = 0.75 + 0.45 * pow(clamp(sin((uv.object_uv.x * ldir.x + uv.object_uv.y * ldir.y) * 9.0 + v.z * 6.28), 0.0, 1.0), 3.0);
    let ceramic = pigment * (0.90 + 0.14 * v.z);
    let lacquer = mix(vec3<f32>(0.92, 0.74, 0.34), st_accent(pigment, tint_mix), 0.42 + tint_mix * 0.45) * glint;
    let base = mix(ceramic, lacquer, seam);
    let highlight = mix(base, lacquer * 1.24, core * 0.65);
    return clamp(highlight + vec3<f32>((st_noise(p * 18.0) - 0.5) * grain * 0.08), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 8 (metals): Radial-turned brushed aluminum — lathe concentric grooves & conical sheen
fn st_radial_turned(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let c = uv.object_uv - vec2<f32>(0.5);
    let r = length(c);
    let theta = atan2(c.y, c.x);
    let grooves = st_noise(vec2<f32>(r * 190.0, 1.7)) * 0.65 + sin(r * 420.0) * 0.18 + 0.17;
    let ang = light_rad + phase * 0.5;
    let cone = pow(abs(cos(theta - ang)), 2.2);
    let cone2 = pow(abs(cos(theta - ang + 1.5708)), 6.0) * 0.35;
    let metal_hi = mix(vec3<f32>(0.95, 0.96, 0.98), st_accent(pigment, tint_mix), tint_mix * 0.45);
    let base = mix(pigment * 0.68, metal_hi, clamp(cone * 0.68 + cone2, 0.0, 1.0));
    let brushed = base * (0.86 + 0.24 * grooves);
    return clamp(brushed + vec3<f32>((st_noise(uv.pattern_uv * 140.0) - 0.5) * grain * 0.10), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 9 (metals): Galvanized zinc spangle — crystalline dendritic facets catching light
fn st_zinc_spangle(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 11.0;
    let v = st_voronoi(p, 0.92);
    let crystal_ang = v.z * 6.28318;
    let ldir = st_light_dir(light_rad, phase);
    let facet = clamp(cos(crystal_ang - atan2(ldir.y, ldir.x)) * 0.5 + 0.5, 0.0, 1.0);
    let sub_grain = st_noise(st_rot(uv.pattern_uv * 48.0, crystal_ang) * vec2<f32>(1.0, 4.0));
    let edge = 1.0 - smoothstep(0.015, 0.055, v.x);
    let zinc_lo = pigment * 0.66;
    let zinc_hi = mix(pigment * 1.24 + vec3<f32>(0.08), st_accent(pigment, tint_mix), tint_mix * 0.35);
    let out_c = mix(zinc_lo, zinc_hi, clamp(facet * 0.78 + sub_grain * 0.22, 0.0, 1.0)) * (1.0 - edge * 0.16);
    return clamp(out_c + vec3<f32>((sub_grain - 0.5) * grain * 0.10), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 10 (optics): Fresnel lens grooves — stepped concentric prismatic refractor rings
fn st_fresnel_grooves(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let c = uv.object_uv - vec2<f32>(0.5);
    let r = length(c);
    let rings = 18.0;
    let saw = fract(r * rings - phase * 0.15);
    let step_edge = smoothstep(0.0, 0.08, saw) * (1.0 - smoothstep(0.90, 1.0, saw));
    let prism_n = normalize(vec3<f32>(c.x * (saw - 0.5) * 4.0, c.y * (saw - 0.5) * 4.0, 0.75));
    let ldir = st_light_dir(light_rad, phase);
    let refr = clamp(dot(prism_n, ldir) * 0.5 + 0.5, 0.0, 1.0);
    let caustic = pow(clamp(1.0 - abs(saw - 0.78) * 5.0, 0.0, 1.0), 2.5);
    let acc = st_accent(pigment, tint_mix);
    let glass = mix(pigment * 0.72, mix(pigment * 1.18, acc, 0.30 + tint_mix * 0.35), refr * step_edge);
    return clamp(glass + vec3<f32>(caustic * 0.26), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 11 (optics): Ruled diffraction grating — micro-groove spectral dispersion
fn st_diffraction_grating(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = st_rot(uv.pattern_uv - vec2<f32>(0.5), light_rad * 0.5);
    let rulings = sin(p.x * 260.0) * 0.5 + 0.5;
    let disp = p.x * 4.2 + p.y * 1.4 + phase * 0.6 + (nm.x - 0.5) * 2.2;
    let spec_rgb = 0.5 + 0.5 * cos(vec3<f32>(0.0, 2.094, 4.188) + vec3<f32>(disp * 3.14159));
    let envelope = 0.35 + 0.65 * pow(clamp(cos(p.y * 3.14159 + light_rad) * 0.5 + 0.5, 0.0, 1.0), 1.5);
    let tinted = mix(spec_rgb, st_accent(pigment, tint_mix), tint_mix * 0.35);
    let out_c = mix(pigment * 0.52, tinted, envelope * (0.55 + 0.35 * rulings));
    return clamp(out_c + vec3<f32>((rulings - 0.5) * (0.06 + grain * 0.12)), vec3<f32>(0.0), vec3<f32>(1.0));
}

// 12 (wear): Directional scuff scratches & burnished edge wear
fn st_scuff_patina(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = st_rot(uv.pattern_uv, light_rad * 0.35 + 0.25);
    let s1 = st_noise(p * vec2<f32>(6.0, 95.0));
    let s2 = st_noise(st_rot(p, 0.14) * vec2<f32>(9.0, 140.0));
    let scratches = smoothstep(0.76 - grain * 0.15, 0.95, s1) * 0.65 + smoothstep(0.80 - grain * 0.14, 0.97, s2) * 0.55;
    let edge_wear = smoothstep(0.45, 0.08, nm.z) * st_fbm(uv.pattern_uv * 16.0);
    let undercoat = mix(atomic_stop(1u), st_accent(pigment, tint_mix), 0.25 + tint_mix * 0.40);
    let worn = mix(pigment, undercoat, clamp(scratches * 0.48 + edge_wear * 0.55, 0.0, 0.85));
    return clamp(worn, vec3<f32>(0.0), vec3<f32>(1.0));
}

// 13 (wear): Copper verdigris mineral runoff & oxidized patina
fn st_verdigris(uv: AtomicUv, nm: vec3<f32>, pigment: vec3<f32>, light_rad: f32, phase: f32, grain: f32, tint_mix: f32) -> vec3<f32> {
    let p = uv.pattern_uv;
    let drip = st_fbm(vec2<f32>(p.x * 11.0, p.y * 3.2 - 0.4));
    let crust = st_fbm(p * 18.0 + vec2<f32>(drip * 1.4, 2.3));
    let runoff = smoothstep(0.36, 0.72, drip * 0.68 + (1.0 - p.y) * 0.22 + (1.0 - nm.z) * 0.25);
    let patina_col = mix(vec3<f32>(0.24, 0.64, 0.58), st_accent(pigment, tint_mix), 0.22 + tint_mix * 0.55);
    let chalk = mix(patina_col, atomic_stop(1u), smoothstep(0.62, 0.88, crust) * 0.35);
    let base = mix(pigment * 0.86, chalk, runoff * 0.78);
    return clamp(base + vec3<f32>((crust - 0.5) * (0.08 + grain * 0.16)), vec3<f32>(0.0), vec3<f32>(1.0));
}
