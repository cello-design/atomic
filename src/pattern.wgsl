// Atomic native vector pattern fill recipes.
// Host provides:
//   struct AtomicUv { object_uv, responsive_uv, pattern_uv, image_uv: vec2<f32> }
//   fn atomic_stop(index: u32) -> vec3<f32>
//     (0 bg, 1 surface, 2 ink, 3 muted, 4 accent, 5 on-accent, 6 border, 7 danger)

const ap_tau: f32 = 6.28318530718;

struct ap_Palette {
    ink: vec3<f32>,
    paper: vec3<f32>,
    muted: vec3<f32>,
    border: vec3<f32>,
    accent: vec3<f32>,
    danger: vec3<f32>,
    wash: vec3<f32>,
};

fn ap_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn ap_mix_lin(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    let k = clamp(t, 0.0, 1.0);
    let m = mix(a * a, b * b, k);
    return sqrt(max(m, vec3<f32>(0.0)));
}

fn ap_saturate(c: vec3<f32>, amt: f32) -> vec3<f32> {
    let l = vec3<f32>(ap_luma(c));
    return clamp(mix(l, c, amt), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn ap_palette(pigment: vec3<f32>) -> ap_Palette {
    let s_bg = clamp(atomic_stop(0u), vec3<f32>(0.0), vec3<f32>(1.0));
    let s_surf = clamp(atomic_stop(1u), vec3<f32>(0.0), vec3<f32>(1.0));
    let s_ink = clamp(atomic_stop(2u), vec3<f32>(0.0), vec3<f32>(1.0));
    let s_muted = clamp(atomic_stop(3u), vec3<f32>(0.0), vec3<f32>(1.0));
    let s_accent = clamp(atomic_stop(4u), vec3<f32>(0.0), vec3<f32>(1.0));
    let s_on = clamp(atomic_stop(5u), vec3<f32>(0.0), vec3<f32>(1.0));
    let s_border = clamp(atomic_stop(6u), vec3<f32>(0.0), vec3<f32>(1.0));
    let s_danger = clamp(atomic_stop(7u), vec3<f32>(0.0), vec3<f32>(1.0));

    let pig = clamp(pigment, vec3<f32>(0.0), vec3<f32>(1.0));
    let pig_hi = max(pig.r, max(pig.g, pig.b));
    let pig_lo = min(pig.r, min(pig.g, pig.b));
    let pig_chroma = pig_hi - pig_lo;

    let bg_l = ap_luma(s_bg);
    let ink_l = ap_luma(s_ink);
    let dark_pick = select(s_ink, s_bg, bg_l < ink_l);
    let light_pick = select(s_bg, s_ink, bg_l < ink_l);

    // Rich lithographic ink anchor (keeps hue, guarantees deep contrast on light themes).
    let dark_l = ap_luma(dark_pick);
    let dark_scale = select(1.0, 0.14 / max(dark_l, 0.001), dark_l > 0.16);
    let ink = clamp(dark_pick * dark_scale * 0.88 + s_accent * 0.035, vec3<f32>(0.02), vec3<f32>(0.21));

    // Crisp archival paper / bright highlight stock.
    let on_l = ap_luma(s_on);
    let hi_pick = select(light_pick, s_on, on_l > ap_luma(light_pick));
    let paper = clamp(mix(hi_pick, vec3<f32>(0.97, 0.965, 0.955), 0.48), vec3<f32>(0.80), vec3<f32>(0.99));

    // Primary hero ink: vivid palette accent steered by saturated pigments, preserving white logos.
    let acc_mix = clamp(pig_chroma * 0.82, 0.0, 0.58);
    let accent = ap_saturate(ap_mix_lin(s_accent, pig, acc_mix), 1.12);

    // Secondary risograph spot color: danger stop or shifted complement if too close to accent.
    let sep = length(s_danger - accent);
    let alt_spot = vec3<f32>(accent.b * 0.86 + 0.14, accent.r * 0.72 + 0.16, accent.g * 0.90 + 0.10);
    let danger = ap_saturate(mix(alt_spot, s_danger, smoothstep(0.12, 0.40, sep)), 1.08);

    // Refined muted midtone bridging surface, muted, and border.
    let mid_raw = ap_mix_lin(ap_mix_lin(s_surf, s_muted, 0.52), s_border, 0.28);
    let muted = ap_saturate(ap_mix_lin(mid_raw, ap_mix_lin(ink, accent, 0.46), 0.26), 0.86);

    // Subtle structural hairline tone.
    let border = ap_mix_lin(s_border, muted, 0.42);

    // Airy print wash between paper and muted/accent.
    let wash = ap_mix_lin(paper, ap_mix_lin(muted, accent, 0.32), 0.24);

    return ap_Palette(ink, paper, muted, border, accent, danger, wash);
}

fn ap_rot(p: vec2<f32>, ang: f32) -> vec2<f32> {
    let ca = cos(ang);
    let sa = sin(ang);
    return vec2<f32>(p.x * ca - p.y * sa, p.x * sa + p.y * ca);
}

fn ap_hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(127.31, 311.73));
    q = q + vec2<f32>(dot(q, q + vec2<f32>(39.47)));
    return fract(q.x * q.y);
}

fn ap_hash22(p: vec2<f32>) -> vec2<f32> {
    var q = vec3<f32>(p.x, p.y, p.x) * vec3<f32>(0.1031, 0.1030, 0.0973);
    q = fract(q);
    q = q + vec3<f32>(dot(q, q.yzx + vec3<f32>(33.33)));
    return fract((q.xx + q.yz) * q.zy);
}

fn ap_grad2(cell: vec2<f32>) -> vec2<f32> {
    let ang = ap_hash21(cell) * ap_tau;
    return vec2<f32>(cos(ang), sin(ang));
}

// True 2D gradient Perlin noise, approximate range [-1, 1].
fn ap_perlin2(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);

    let g00 = ap_grad2(i);
    let g10 = ap_grad2(i + vec2<f32>(1.0, 0.0));
    let g01 = ap_grad2(i + vec2<f32>(0.0, 1.0));
    let g11 = ap_grad2(i + vec2<f32>(1.0, 1.0));

    let v00 = dot(g00, f);
    let v10 = dot(g10, f - vec2<f32>(1.0, 0.0));
    let v01 = dot(g01, f - vec2<f32>(0.0, 1.0));
    let v11 = dot(g11, f - vec2<f32>(1.0, 1.0));

    return mix(mix(v00, v10, u.x), mix(v01, v11, u.x), u.y) * 1.4142;
}

// True 2D Simplex noise on equilateral triangle lattice, approximate range [-1, 1].
fn ap_simplex2(p: vec2<f32>) -> f32 {
    let k1: f32 = 0.36602540378; // (sqrt(3) - 1) / 2
    let k2: f32 = 0.21132486540; // (3 - sqrt(3)) / 6

    let s = (p.x + p.y) * k1;
    let i = floor(p + vec2<f32>(s));
    let t = (i.x + i.y) * k2;
    let x0 = p - (i - vec2<f32>(t));

    let step_xy = select(vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0), x0.x > x0.y);
    let x1 = x0 - step_xy + vec2<f32>(k2);
    let x2 = x0 - vec2<f32>(1.0 - 2.0 * k2);

    let g0 = ap_grad2(i);
    let g1 = ap_grad2(i + step_xy);
    let g2 = ap_grad2(i + vec2<f32>(1.0, 1.0));

    let t0 = max(0.5 - dot(x0, x0), 0.0);
    let t1 = max(0.5 - dot(x1, x1), 0.0);
    let t2 = max(0.5 - dot(x2, x2), 0.0);

    let n0 = (t0 * t0) * (t0 * t0) * dot(g0, x0);
    let n1 = (t1 * t1) * (t1 * t1) * dot(g1, x1);
    let n2 = (t2 * t2) * (t2 * t2) * dot(g2, x2);

    return 70.0 * (n0 + n1 + n2);
}

fn ap_perlin_fbm3(p: vec2<f32>) -> f32 {
    var acc = 0.0;
    var amp = 0.54;
    var q = p;
    for (var i: u32 = 0u; i < 3u; i = i + 1u) {
        acc = acc + amp * ap_perlin2(q);
        q = vec2<f32>(q.x * 1.62 - q.y * 1.18, q.x * 1.18 + q.y * 1.62) + vec2<f32>(11.3, 19.7);
        amp = amp * 0.5;
    }
    return acc;
}

fn ap_simplex_fbm3(p: vec2<f32>) -> f32 {
    var acc = 0.0;
    var amp = 0.54;
    var q = p;
    for (var i: u32 = 0u; i < 3u; i = i + 1u) {
        acc = acc + amp * ap_simplex2(q);
        q = vec2<f32>(q.x * 1.58 - q.y * 1.24, q.x * 1.24 + q.y * 1.58) + vec2<f32>(7.1, 23.4);
        amp = amp * 0.5;
    }
    return acc;
}

// 4x4 ordered Bayer threshold in [0, 1).
fn ap_bayer4(cell: vec2<i32>) -> f32 {
    let x = u32(cell.x & 3);
    let y = u32(cell.y & 3);
    let bx0 = x & 1u;
    let bx1 = (x >> 1u) & 1u;
    let by0 = y & 1u;
    let by1 = (y >> 1u) & 1u;
    let v = ((bx0 ^ by0) << 3u) | (by0 << 2u) | ((bx1 ^ by1) << 1u) | by1;
    return (f32(v) + 0.5) / 16.0;
}

// Tactile lithographic embossing & bevel finish using host nm.xy (slope) and nm.z (relief).
fn ap_relief_finish(
    col: vec3<f32>,
    nm: vec3<f32>,
    pal: ap_Palette,
    bevel_amt: f32,
    rim_amt: f32,
) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let n = normalize(vec3<f32>(slope * 1.8, 1.0));
    let ldir = normalize(vec3<f32>(-0.52, -0.62, 0.84));
    let ndl = dot(n, ldir);
    let relief = clamp(nm.z, 0.0, 1.0);
    let edge = 1.0 - smoothstep(0.0, 0.42, relief);

    var out_c = col * (1.0 + (ndl - 0.65) * bevel_amt);
    let rim_tint = ap_mix_lin(pal.accent, pal.paper, 0.55);
    let hi = smoothstep(0.55, 0.96, ndl) * edge * rim_amt;
    let sh = smoothstep(0.0, 0.65, -ndl + 0.35) * edge * (rim_amt * 0.55);
    out_c = ap_mix_lin(out_c, rim_tint, clamp(hi, 0.0, 0.45));
    out_c = ap_mix_lin(out_c, pal.ink, clamp(sh, 0.0, 0.32));
    return clamp(out_c, vec3<f32>(0.0), vec3<f32>(1.0));
}

// 0: Neuro Noise — luminous synaptic ridge filaments over deep velvety darkroom gradation.
fn ap_neuro_noise(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p = (uv.pattern_uv - vec2<f32>(0.5)) * 5.2 + slope * 0.14;
    let rp = uv.responsive_uv - vec2<f32>(0.5);

    var q = p;
    var acc = vec2<f32>(0.0);
    var ridge_sum = 0.0;
    var energy = 0.0;
    var amp = 1.0;

    let orbit = vec2<f32>(cos(phase), sin(phase));
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let fi = f32(i);
        // Rotate each octave by an irrational angle to avoid axis-aligned banding.
        q = ap_rot(q, 1.18 + fi * 0.07);
        acc = ap_rot(acc, 1.18 + fi * 0.07);
        let shift = q * 1.15 + acc * 0.85 + orbit * (0.45 + 0.12 * fi);
        let s = sin(shift);
        let c = cos(shift);
        acc = acc * 0.62 + c * 0.55;
        let fold = abs(s.x * c.y + c.x * s.y * 0.55);
        ridge_sum = ridge_sum + amp * exp(-fold * 4.2);
        energy = energy + amp * (0.5 + 0.5 * s.x);
        q = q * 1.32 + vec2<f32>(1.7, -2.3);
        amp = amp * 0.64;
    }

    let web = clamp((ridge_sum - 0.52) * 0.82, 0.0, 1.0);
    let filament = smoothstep(0.32, 0.86, web);
    let hot_nodes = smoothstep(0.66, 0.98, web);
    let aura = clamp(energy * 0.34, 0.0, 1.0);

    // Subtle macro tonal depth across the shape.
    let vig = clamp(1.0 - dot(rp, rp) * 0.95, 0.0, 1.0);
    var col = ap_mix_lin(pal.ink, pal.muted, aura * 0.52 * (0.55 + 0.45 * vig));
    col = ap_mix_lin(col, pal.accent, clamp(web * 0.72 + filament * 0.38, 0.0, 1.0));
    col = ap_mix_lin(col, pal.danger, smoothstep(0.55, 0.92, aura) * filament * 0.36);
    col = ap_mix_lin(col, pal.paper, hot_nodes * 0.82);

    return ap_relief_finish(col, nm, pal, 0.24, 0.36);
}

// 1: Perlin Noise — engraved lithographic topographic contours with soft tonal plateaus.
fn ap_perlin_noise(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p = (uv.pattern_uv - vec2<f32>(0.5)) * 3.4 + slope * 0.08;
    let drift = vec2<f32>(cos(phase), sin(phase)) * 0.32;

    let warp_x = ap_perlin2(p * 0.75 + drift + vec2<f32>(4.1, 1.9));
    let warp_y = ap_perlin2(p * 0.75 - drift * 0.8 + vec2<f32>(-2.7, 6.3));
    let h_raw = ap_perlin_fbm3(p + vec2<f32>(warp_x, warp_y) * 0.48 + drift * 0.55);
    let h = clamp(h_raw * 0.62 + 0.52, 0.0, 1.0);

    // Subtle terraced tonal plateaus + crisp engraved isolines.
    let bands = h * 7.0;
    let terrace = (floor(bands) + smoothstep(0.25, 0.75, fract(bands))) / 7.0;
    let iso_d = abs(fract(bands) - 0.5) * 2.0;
    let contour = 1.0 - smoothstep(0.06, 0.16, 1.0 - iso_d);
    let major_iso = 1.0 - smoothstep(0.03, 0.11, abs(fract(h * 3.5) - 0.5) * 2.0);

    // Fine stone-litho paper grain.
    let grain = (ap_hash21(floor(uv.pattern_uv * 220.0)) - 0.5) * 0.055;

    var col = ap_mix_lin(pal.ink, pal.muted, smoothstep(0.08, 0.52, terrace));
    col = ap_mix_lin(col, pal.wash, smoothstep(0.45, 0.86, terrace));
    col = ap_mix_lin(col, pal.accent, smoothstep(0.58, 0.94, h) * 0.62);
    col = ap_mix_lin(col, pal.danger, smoothstep(0.76, 0.98, h) * 0.35);

    // Crisp dark ink isolines and delicate bright highlight ticks.
    col = ap_mix_lin(col, pal.ink, clamp(contour * 0.42 + major_iso * 0.48, 0.0, 0.78));
    col = ap_mix_lin(col, pal.paper, smoothstep(0.68, 0.95, h) * (1.0 - contour) * 0.25);
    col = clamp(col + vec3<f32>(grain), vec3<f32>(0.0), vec3<f32>(1.0));

    return ap_relief_finish(col, nm, pal, 0.20, 0.26);
}

// 2: Simplex Noise — sweeping two-plate risograph fluid currents with overprint depth.
fn ap_simplex_noise(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let p = ap_rot(uv.pattern_uv - vec2<f32>(0.5), 0.42) * vec2<f32>(2.4, 3.3);
    let orbit = vec2<f32>(cos(phase), sin(phase));

    // Flow field driven by isotropic simplex noise.
    let fx = ap_simplex2(p * 0.85 + orbit * 0.36 + vec2<f32>(2.3, -1.7));
    let fy = ap_simplex2(p * 0.85 + vec2<f32>(-orbit.y, orbit.x) * 0.36 + vec2<f32>(-5.2, 3.8));
    let flow = vec2<f32>(fx, fy) * 0.58;

    // Two slightly misregistered risograph ink plates for crisp graphic character.
    let plate_a = clamp(ap_simplex_fbm3(p + flow) * 0.58 + 0.50, 0.0, 1.0);
    let plate_b = clamp(
        ap_simplex_fbm3(p + flow * 0.82 + vec2<f32>(0.18, -0.14) + orbit * 0.16) * 0.58 + 0.50,
        0.0,
        1.0,
    );

    let ink_a = smoothstep(0.32, 0.74, plate_a);
    let ink_b = smoothstep(0.38, 0.78, plate_b);
    let overprint = ink_a * ink_b;
    let ribbon_edge = smoothstep(0.46, 0.52, plate_a) - smoothstep(0.52, 0.58, plate_a);

    // Subtle silk-screen stipple texture.
    let stipple = (ap_hash21(floor(uv.pattern_uv * 180.0) + vec2<f32>(1.0, 3.0)) - 0.5) * 0.045;

    var col = ap_mix_lin(pal.paper, pal.wash, 0.55);
    col = ap_mix_lin(col, pal.muted, smoothstep(0.18, 0.64, plate_a) * 0.45);
    col = ap_mix_lin(col, pal.accent, ink_a * 0.82);
    col = ap_mix_lin(col, pal.danger, ink_b * (1.0 - ink_a * 0.55) * 0.68);
    col = ap_mix_lin(col, pal.ink, overprint * 0.76);
    col = ap_mix_lin(col, pal.paper, clamp(ribbon_edge * 0.55, 0.0, 0.45));
    col = clamp(col + vec3<f32>(stipple), vec3<f32>(0.0), vec3<f32>(1.0));

    return ap_relief_finish(col, nm, pal, 0.18, 0.28);
}

// 3: Voronoi — architectural faceted ceramic craquelure with beveled mortar veins.
fn ap_voronoi(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let p = (uv.pattern_uv - vec2<f32>(0.5)) * 5.2;
    let base_cell = floor(p);
    let frac_p = fract(p);

    var d1 = 8.0;
    var d2 = 8.0;
    var best_vec = vec2<f32>(0.0);
    var best_id = vec2<f32>(0.0);

    for (var y: i32 = -1; y <= 1; y = y + 1) {
        for (var x: i32 = -1; x <= 1; x = x + 1) {
            let nbr = vec2<f32>(f32(x), f32(y));
            let cell_id = base_cell + nbr;
            let rnd = ap_hash22(cell_id);
            let ang = phase + rnd.x * ap_tau;
            let site = vec2<f32>(0.5) + (rnd - vec2<f32>(0.5)) * 0.52 + vec2<f32>(cos(ang), sin(ang)) * 0.18;
            let diff = nbr + site - frac_p;
            let dist = length(diff);
            if (dist < d1) {
                d2 = d1;
                d1 = dist;
                best_vec = diff;
                best_id = cell_id;
            } else if (dist < d2) {
                d2 = dist;
            }
        }
    }

    let edge_d = d2 - d1;
    let cell_rnd = ap_hash21(best_id + vec2<f32>(13.7, 5.1));
    let cell_rnd2 = ap_hash21(best_id + vec2<f32>(29.3, 41.9));

    // Choose cohesive lithographic tile shades per facet.
    var tile = ap_mix_lin(pal.muted, pal.wash, cell_rnd);
    if (cell_rnd > 0.72) {
        tile = ap_mix_lin(pal.accent, pal.wash, (cell_rnd - 0.72) * 1.4);
    } else if (cell_rnd < 0.22) {
        tile = ap_mix_lin(pal.ink, pal.muted, cell_rnd * 3.2);
    }
    if (cell_rnd2 > 0.84) {
        tile = ap_mix_lin(tile, pal.danger, 0.52);
    }

    // Faceted inner bevel lighting from vector to site.
    let facet_dir = normalize(vec3<f32>(best_vec * 2.2, 1.0));
    let facet_l = dot(facet_dir, normalize(vec3<f32>(-0.55, -0.5, 0.78)));
    let center_dome = 1.0 - smoothstep(0.0, 0.82, d1);
    tile = tile * (0.84 + 0.28 * facet_l) + pal.paper * (center_dome * 0.06);

    // Crisp double-bevel mortar seam: dark ink fissure + bright glazed lip.
    let seam = 1.0 - smoothstep(0.025, 0.075, edge_d);
    let glaze_lip = smoothstep(0.04, 0.09, edge_d) * (1.0 - smoothstep(0.09, 0.17, edge_d));

    var col = ap_mix_lin(tile, pal.paper, glaze_lip * 0.32);
    col = ap_mix_lin(col, pal.ink, seam * 0.90);

    return ap_relief_finish(col, nm, pal, 0.22, 0.30);
}

// 4: Dot Orbit — kinetic harmonic orbital tracks with pearls, rings, and satellites.
fn ap_dot_orbit(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let p = uv.pattern_uv - vec2<f32>(0.5);
    let r = length(p);
    let theta = atan2(p.y, p.x + 0.000001);

    // Soft nocturnal ink-to-muted radial canvas.
    let radial_glow = exp(-r * r * 6.5);
    var col = ap_mix_lin(pal.ink, pal.muted, 0.22 + 0.45 * radial_glow);

    // Central sun pearl.
    let core_d = r;
    let core_fill = 1.0 - smoothstep(0.036, 0.046, core_d);
    let core_halo = exp(-core_d * core_d * 140.0);
    col = ap_mix_lin(col, pal.accent, core_halo * 0.55);
    col = ap_mix_lin(col, pal.paper, core_fill * 0.95);

    // Concentric orbital rings with harmonic integer speeds for seamless TAU loops.
    let ring_step: f32 = 0.072;
    let ring_idx_f = floor((r - 0.045) / ring_step + 0.5);
    let ring_idx = clamp(ring_idx_f, 1.0, 9.0);
    let ring_r = 0.045 + ring_idx * ring_step;
    let dr = abs(r - ring_r);

    // Delicate engraved orbital hairline.
    let track = 1.0 - smoothstep(0.0022, 0.0055, dr);
    col = ap_mix_lin(col, pal.border, track * 0.34);

    // Compute orbiting dots along this ring (and neighboring ring bleed stays clean via ring_step).
    let n_dots = 6.0 + ring_idx * 4.0;
    let dir = select(1.0, -1.0, fract(ring_idx * 0.5) > 0.25);
    let speed = select(1.0, 2.0, fract(ring_idx * 0.3333) > 0.5);
    let rot_ang = theta - dir * speed * phase;
    let sector = ap_tau / n_dots;
    let a_shifted = rot_ang + ring_idx * 0.73;
    let slot = floor(a_shifted / sector + 0.5);
    let a_local = a_shifted - slot * sector;

    // Arc-length distance to nearest dot center on the ring.
    let arc_d = a_local * ring_r;
    let dot_dist = length(vec2<f32>(r - ring_r, arc_d));

    let slot_wrap = floor(fract((slot + 0.5) / n_dots) * n_dots);
    let id_hash = ap_hash21(vec2<f32>(ring_idx, slot_wrap * 1.37));
    let pulse = 0.78 + 0.22 * sin(phase + id_hash * ap_tau);
    let dot_rad = (0.011 + 0.011 * id_hash) * pulse;

    let dot_mask = 1.0 - smoothstep(dot_rad * 0.72, dot_rad * 1.05, dot_dist);
    let hollow = step(0.68, id_hash);
    let inner_hole = 1.0 - smoothstep(dot_rad * 0.34, dot_rad * 0.52, dot_dist);
    let glyph_mask = dot_mask * (1.0 - hollow * inner_hole * 0.88);

    var dot_col = ap_mix_lin(pal.paper, pal.accent, smoothstep(0.25, 0.75, id_hash));
    if (id_hash > 0.82) {
        dot_col = pal.danger;
    }

    // Soft orbital trail glow behind each pearl.
    let trail_a = fract(-dir * a_local / sector);
    let trail = exp(-dr * dr * 5200.0) * (1.0 - smoothstep(0.0, 0.55, trail_a)) * 0.26;
    col = ap_mix_lin(col, pal.accent, trail);
    col = ap_mix_lin(col, dot_col, glyph_mask * 0.96);

    return ap_relief_finish(col, nm, pal, 0.20, 0.34);
}

// 5: Dot Grid — editorial two-plate risograph halftone screen modulated by waves & relief.
fn ap_dot_grid(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let p = uv.pattern_uv - vec2<f32>(0.5);
    let relief = clamp(nm.z, 0.0, 1.0);

    // Primary 22-degree tilted lithographic screen.
    let g1 = ap_rot(p, 0.384) * 18.0;
    let c1 = floor(g1);
    let f1 = fract(g1) - vec2<f32>(0.5);

    // Secondary counter-tilted accent halftone plate (classic print rosette angle).
    let g2 = ap_rot(p + vec2<f32>(0.012, -0.009), -0.262) * 18.0;
    let c2 = floor(g2);
    let f2 = fract(g2) - vec2<f32>(0.5);

    // Seamless tonal field driving dot radii.
    let wave1 = 0.5 + 0.5 * sin(c1.x * 0.38 - c1.y * 0.26 + phase);
    let wave2 = 0.5 + 0.5 * cos(length(c1) * 0.42 - phase);
    let density1 = clamp(0.18 + 0.46 * wave1 + 0.22 * wave2 + 0.14 * relief, 0.08, 0.92);

    let wave_b = 0.5 + 0.5 * sin(c2.x * 0.32 + c2.y * 0.36 - phase);
    let density2 = clamp(0.14 + 0.52 * wave_b + 0.18 * (1.0 - relief), 0.06, 0.84);

    let rad1 = 0.08 + 0.36 * density1;
    let rad2 = 0.06 + 0.30 * density2;

    let d1 = length(f1);
    let d2 = length(f2);
    let dot1 = 1.0 - smoothstep(rad1 - 0.045, rad1 + 0.045, d1);
    let dot2 = 1.0 - smoothstep(rad2 - 0.045, rad2 + 0.045, d2);

    // Warm archival paper stock with subtle muted gradient.
    let stock_grad = clamp(0.5 + 0.5 * (p.x * 0.9 - p.y * 0.8), 0.0, 1.0);
    var col = ap_mix_lin(pal.paper, pal.wash, 0.35 + 0.45 * stock_grad);

    // Secondary accent screen first, then crisp ink screen with rich overprint darkening.
    let acc_tint = ap_mix_lin(pal.accent, pal.danger, smoothstep(0.45, 0.92, wave_b) * 0.42);
    col = ap_mix_lin(col, acc_tint, dot2 * 0.78);
    let ink_tint = ap_mix_lin(pal.muted, pal.ink, 0.55 + 0.45 * density1);
    col = ap_mix_lin(col, ink_tint, dot1 * 0.88);
    // Overprint deepens where both plates overlap.
    col = ap_mix_lin(col, pal.ink, dot1 * dot2 * 0.48);

    return ap_relief_finish(col, nm, pal, 0.16, 0.22);
}

// 6: Metaballs — glossy liquid-ink blobs with analytic field-gradient shading and contour echoes.
fn ap_metaballs(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let p = (uv.pattern_uv - vec2<f32>(0.5)) * 2.15;

    var field = 0.0;
    var grad = vec2<f32>(0.0);
    var color_w = 0.0;

    // 6 orbiting blobs with integer phase harmonics (100% seamless over TAU).
    for (var i: u32 = 0u; i < 6u; i = i + 1u) {
        let fi = f32(i);
        let a1 = phase + fi * 1.0471975;
        let a2 = phase * 2.0 + fi * 2.0943951;
        let cx = 0.42 * cos(a1) + 0.16 * sin(a2 + fi);
        let cy = 0.42 * sin(a1 + 0.5 * fi) + 0.15 * cos(a2);
        let rad = 0.24 + 0.055 * sin(phase + fi * 1.7);
        let d = p - vec2<f32>(cx, cy);
        let d2 = dot(d, d) + 0.018;
        let contrib = (rad * rad) / d2;
        field = field + contrib;
        grad = grad - (2.0 * contrib / d2) * d;
        color_w = color_w + contrib * fract(fi * 0.37 + 0.15);
    }

    let blend_id = clamp(color_w / max(field, 0.001), 0.0, 1.0);
    let inside = smoothstep(0.92, 1.08, field);
    let rim = smoothstep(0.84, 1.02, field) * (1.0 - smoothstep(1.06, 1.38, field));
    let echo1 = smoothstep(0.58, 0.63, field) * (1.0 - smoothstep(0.63, 0.69, field));
    let echo2 = smoothstep(0.38, 0.42, field) * (1.0 - smoothstep(0.42, 0.47, field));

    // Surface normal from analytic metaball field gradient.
    let g_len = length(grad);
    let g_dir = grad / max(g_len, 0.001);
    let dome_n = normalize(vec3<f32>(-g_dir * clamp(g_len * 0.24, 0.0, 1.4), 1.0));
    let ldir = normalize(vec3<f32>(-0.55, -0.62, 0.80));
    let diff = clamp(dot(dome_n, ldir), 0.0, 1.0);
    let spec = pow(max(dot(dome_n, normalize(ldir + vec3<f32>(0.0, 0.0, 1.0))), 0.0), 18.0);

    // Architectural muted ground with subtle topographic field echoes.
    var bg = ap_mix_lin(pal.wash, pal.muted, clamp(field * 0.42, 0.0, 0.72));
    bg = ap_mix_lin(bg, pal.border, echo1 * 0.48 + echo2 * 0.32);

    // Glossy liquid-ink interior.
    var blob = ap_mix_lin(pal.ink, pal.accent, smoothstep(0.95, 1.85, field) * 0.85);
    blob = ap_mix_lin(blob, pal.danger, smoothstep(0.32, 0.82, blend_id) * 0.48);
    blob = blob * (0.68 + 0.52 * diff);
    blob = ap_mix_lin(blob, pal.paper, clamp(spec * 0.88, 0.0, 0.85));

    var col = ap_mix_lin(bg, blob, inside);
    col = ap_mix_lin(col, pal.ink, rim * 0.68);

    return ap_relief_finish(col, nm, pal, 0.20, 0.32);
}

// 7: Spiral — engraved guilloché op-art spiral ribbons with radial depth and harmonic etch.
fn ap_spiral(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let p = uv.pattern_uv - vec2<f32>(0.5);
    let r = length(p);
    let theta = atan2(p.y, p.x + 0.000001);

    // 3-arm spiral with soft power radius so arms stay legible on tiny logos and wide cards.
    let twist = 3.0 * theta + 22.0 * pow(max(r, 0.0001), 0.76) - phase;
    let ribbon_wave = sin(twist);
    let counter_wave = cos(6.0 * theta - 14.0 * r + phase);

    // Soften high-frequency center singularity cleanly.
    let center_aa = smoothstep(0.015, 0.09, r);
    let ribbon = smoothstep(-0.22, 0.22, ribbon_wave * center_aa);
    let rw = ribbon_wave * 3.8;
    let crest = exp(-(rw * rw)) * center_aa;
    let etch = (0.5 + 0.5 * counter_wave) * center_aa;

    // Alternating lithographic tones: deep ink, warm paper, and vivid accent ribbon.
    let radial_t = smoothstep(0.06, 0.62, r);
    let dark_arm = ap_mix_lin(pal.ink, pal.muted, radial_t * 0.45 + etch * 0.22);
    let light_arm = ap_mix_lin(pal.paper, pal.wash, radial_t * 0.42);
    let accent_band = smoothstep(0.25, 0.85, sin(twist + 1.05) * center_aa);

    var col = ap_mix_lin(dark_arm, light_arm, ribbon);
    col = ap_mix_lin(col, pal.accent, accent_band * 0.72);
    col = ap_mix_lin(col, pal.danger, crest * (0.35 + 0.45 * etch) * 0.55);

    // Crisp central pearl eye so the origin looks intentional.
    let eye = 1.0 - smoothstep(0.022, 0.042, r);
    col = ap_mix_lin(col, pal.paper, eye * 0.90);

    return ap_relief_finish(col, nm, pal, 0.22, 0.30);
}

// 8: Dithering — crisp 4x4 Bayer-ordered graphic duotone print screen.
fn ap_dithering(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let relief = clamp(nm.z, 0.0, 1.0);

    // Quantize to a crisp virtual print pixel grid that reads cleanly at logo and card sizes.
    let grid_scale: f32 = 56.0;
    let cell_f = floor(uv.pattern_uv * grid_scale);
    let cell_i = vec2<i32>(i32(cell_f.x), i32(cell_f.y));
    let qp = (cell_f + vec2<f32>(0.5)) / grid_scale - vec2<f32>(0.5);

    // Sculptural seamless tonal field combining diagonal sweep, breathing wave, and relief.
    let diag = qp.x * 0.85 - qp.y * 0.75;
    let ripple = 0.22 * sin(diag * 7.5 + phase) + 0.16 * cos(length(qp) * 9.0 - phase);
    let dome = (1.0 - smoothstep(0.0, 0.72, length(qp))) * 0.22;
    let bevel_l = dot(slope, vec2<f32>(-0.6, -0.7)) * 0.16 + relief * 0.10;
    let tone = clamp(0.46 + diag * 0.78 + ripple + dome + bevel_l, 0.0, 1.0);

    // 4-stop Bayer-ordered quantization across ink -> muted -> accent -> paper.
    let bayer = ap_bayer4(cell_i);
    let scaled = tone * 3.0;
    let band = floor(scaled);
    let frac_t = fract(scaled);
    let step_up = select(0.0, 1.0, frac_t > bayer);
    let level = clamp(band + step_up, 0.0, 3.0);

    var col = pal.ink;
    if (level < 0.5) {
        col = pal.ink;
    } else if (level < 1.5) {
        col = pal.muted;
    } else if (level < 2.5) {
        let hot_gate = select(0.0, 1.0, (0.5 + 0.5 * sin(qp.y * 6.0 - phase)) > 0.72);
        col = ap_mix_lin(pal.accent, pal.danger, hot_gate * 0.45);
    } else {
        col = pal.paper;
    }

    // Keep the dither graphic crisp with only a whisper of rim definition.
    return ap_relief_finish(col, nm, pal, 0.10, 0.18);
}

// 9: Smoke Ring — turbulent backlit vapor vortex torus with curling tendrils.
fn ap_smoke_ring(uv: AtomicUv, nm: vec3<f32>, pal: ap_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p = (uv.pattern_uv - vec2<f32>(0.5)) + slope * 0.025;
    let r = length(p);
    let theta = atan2(p.y, p.x + 0.000001);

    // Seamless circular advection in simplex noise space.
    let orbit = vec2<f32>(cos(phase), sin(phase));
    let swirl_p = ap_rot(p, 0.35 * sin(phase)) * 4.4;
    let n1 = ap_simplex_fbm3(swirl_p + orbit * 0.75);
    let n2 = ap_simplex_fbm3(swirl_p * 1.45 - vec2<f32>(orbit.y, -orbit.x) * 0.65 + vec2<f32>(4.2, -3.1));

    // Breathing ring radius perturbed by curling smoke turbulence.
    let target_r = 0.275 + 0.022 * sin(phase) + 0.018 * cos(theta * 2.0 - phase);
    let warped_r = r + n1 * 0.068 + n2 * 0.028;
    let ring_d = abs(warped_r - target_r);

    // Layered vapor density: dense smoky core, backlit inner filament, and wispy outer tendrils.
    let core_w = 0.068 + 0.022 * (0.5 + 0.5 * n2);
    let smoke_core = exp(-pow(max(ring_d / max(core_w, 0.01), 0.0001), 1.75));
    let wisps = exp(-pow(max(ring_d / 0.16, 0.0001), 1.35)) * clamp(0.45 + 0.65 * n1 + 0.35 * n2, 0.0, 1.0);
    let bl = (warped_r - (target_r - 0.018)) / 0.024;
    let backlit = exp(-(bl * bl)) * (0.55 + 0.45 * sin(theta - phase));

    // Deep atmospheric darkroom void with soft central glow.
    var col = ap_mix_lin(pal.ink, pal.muted, exp(-r * r * 5.0) * 0.24);
    col = ap_mix_lin(col, pal.muted, clamp(wisps * 0.72, 0.0, 0.85));
    col = ap_mix_lin(col, pal.accent, clamp(smoke_core * 0.82 + wisps * 0.26, 0.0, 0.95));
    col = ap_mix_lin(col, pal.danger, clamp(smoke_core * smoothstep(0.1, 0.8, n2 + 0.5) * 0.42, 0.0, 0.55));
    col = ap_mix_lin(col, pal.paper, clamp(backlit * 0.86 + smoke_core * smoothstep(0.35, 0.9, n1 + 0.5) * 0.38, 0.0, 0.94));

    return ap_relief_finish(col, nm, pal, 0.22, 0.34);
}
