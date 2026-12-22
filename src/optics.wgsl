// Atomic native vector optical & material fill recipes.
// Host provides:
//   struct AtomicUv { object_uv, responsive_uv, pattern_uv, image_uv: vec2<f32> }
//   fn atomic_stop(index: u32) -> vec3<f32>
//     (0 bg, 1 surface, 2 ink, 3 muted, 4 accent, 5 on-accent, 6 border, 7 danger)
//   fn atomic_sample(uv: vec2<f32>) -> vec3<f32>
//     (arbitrary sRGB full color source, clamp coords, usable for kinds 0-6)

const ao_tau: f32 = 6.28318530718;

struct ao_Palette {
    ink: vec3<f32>,
    paper: vec3<f32>,
    muted: vec3<f32>,
    border: vec3<f32>,
    accent: vec3<f32>,
    danger: vec3<f32>,
    wash: vec3<f32>,
    pigment: vec3<f32>,
    pig_chroma: f32,
};

fn ao_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn ao_mix_lin(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    let k = clamp(t, 0.0, 1.0);
    let m = mix(a * a, b * b, k);
    return sqrt(max(m, vec3<f32>(0.0)));
}

fn ao_saturate(c: vec3<f32>, amt: f32) -> vec3<f32> {
    let l = vec3<f32>(ao_luma(c));
    return clamp(mix(l, c, amt), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn ao_sample(coords: vec2<f32>) -> vec3<f32> {
    let c = clamp(coords, vec2<f32>(0.0), vec2<f32>(1.0));
    return clamp(atomic_sample(c), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn ao_palette(pigment: vec3<f32>) -> ao_Palette {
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

    let bg_l = ao_luma(s_bg);
    let ink_l = ao_luma(s_ink);
    let dark_pick = select(s_ink, s_bg, bg_l < ink_l);
    let light_pick = select(s_bg, s_ink, bg_l < ink_l);

    let dark_l = ao_luma(dark_pick);
    let dark_scale = select(1.0, 0.14 / max(dark_l, 0.001), dark_l > 0.16);
    let ink = clamp(dark_pick * dark_scale * 0.88 + s_accent * 0.035, vec3<f32>(0.02), vec3<f32>(0.20));

    let on_l = ao_luma(s_on);
    let hi_pick = select(light_pick, s_on, on_l > ao_luma(light_pick));
    let paper = clamp(mix(hi_pick, vec3<f32>(0.968, 0.956, 0.936), 0.52), vec3<f32>(0.82), vec3<f32>(0.99));

    let acc_mix = clamp(pig_chroma * 0.80, 0.0, 0.56);
    let accent = ao_saturate(ao_mix_lin(s_accent, pig, acc_mix), 1.14);

    let sep = length(s_danger - accent);
    let alt_spot = vec3<f32>(accent.b * 0.86 + 0.14, accent.r * 0.72 + 0.16, accent.g * 0.90 + 0.10);
    let danger = ao_saturate(mix(alt_spot, s_danger, smoothstep(0.12, 0.40, sep)), 1.10);

    let mid_raw = ao_mix_lin(ao_mix_lin(s_surf, s_muted, 0.52), s_border, 0.28);
    let muted = ao_saturate(ao_mix_lin(mid_raw, ao_mix_lin(ink, accent, 0.46), 0.26), 0.88);
    let border = ao_mix_lin(s_border, muted, 0.42);
    let wash = ao_mix_lin(paper, ao_mix_lin(muted, accent, 0.30), 0.22);

    return ao_Palette(ink, paper, muted, border, accent, danger, wash, pig, pig_chroma);
}

fn ao_rot(p: vec2<f32>, ang: f32) -> vec2<f32> {
    let ca = cos(ang);
    let sa = sin(ang);
    return vec2<f32>(p.x * ca - p.y * sa, p.x * sa + p.y * ca);
}

fn ao_hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(127.31, 311.73));
    q = q + vec2<f32>(dot(q, q + vec2<f32>(39.47)));
    return fract(q.x * q.y);
}

fn ao_vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * (vec2<f32>(3.0) - 2.0 * f);
    let a = ao_hash21(i);
    let b = ao_hash21(i + vec2<f32>(1.0, 0.0));
    let c = ao_hash21(i + vec2<f32>(0.0, 1.0));
    let d = ao_hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn ao_fbm3(p: vec2<f32>) -> f32 {
    var sum = 0.0;
    var amp = 0.52;
    var q = p;
    sum = sum + amp * ao_vnoise(q);
    q = ao_rot(q * 2.03 + vec2<f32>(17.3, 9.1), 0.58);
    amp = amp * 0.50;
    sum = sum + amp * ao_vnoise(q);
    q = ao_rot(q * 2.04 + vec2<f32>(11.7, 23.4), 0.58);
    amp = amp * 0.50;
    sum = sum + amp * ao_vnoise(q);
    return sum / 0.91;
}

fn ao_fbm4(p: vec2<f32>) -> f32 {
    var sum = 0.0;
    var amp = 0.50;
    var q = p;
    sum = sum + amp * ao_vnoise(q);
    q = ao_rot(q * 2.02 + vec2<f32>(13.1, 7.7), 0.61);
    amp = amp * 0.50;
    sum = sum + amp * ao_vnoise(q);
    q = ao_rot(q * 2.03 + vec2<f32>(29.4, 5.3), 0.61);
    amp = amp * 0.50;
    sum = sum + amp * ao_vnoise(q);
    q = ao_rot(q * 2.01 + vec2<f32>(3.9, 19.8), 0.61);
    amp = amp * 0.50;
    sum = sum + amp * ao_vnoise(q);
    return sum / 0.9375;
}

fn ao_gauss(x: f32, center: f32, width: f32) -> f32 {
    let t = (x - center) / max(width, 0.0001);
    return exp(-(t * t));
}

fn ao_surface_normal(nm: vec3<f32>, slope: vec2<f32>, bevel_gain: f32) -> vec3<f32> {
    let bevel = (nm.xy * 2.0 - vec2<f32>(1.0)) * bevel_gain;
    return normalize(vec3<f32>(bevel + slope, 1.0));
}

fn ao_enamel_glaze(
    base_col: vec3<f32>,
    n: vec3<f32>,
    nm_z: f32,
    rim_tint: vec3<f32>,
    spec_gain: f32,
    rim_gain: f32,
) -> vec3<f32> {
    let key_dir = normalize(vec3<f32>(-0.46, -0.58, 0.67));
    let fill_dir = normalize(vec3<f32>(0.58, 0.42, 0.69));
    let view_dir = vec3<f32>(0.0, 0.0, 1.0);

    let h_key = normalize(key_dir + view_dir);
    let h_fill = normalize(fill_dir + view_dir);

    let diff = clamp(dot(n, key_dir) * 0.5 + 0.5, 0.0, 1.0);
    let spec_sharp = pow(max(dot(n, h_key), 0.0), 42.0);
    let spec_broad = pow(max(dot(n, h_key), 0.0), 9.0) * 0.24;
    let spec_cool = pow(max(dot(n, h_fill), 0.0), 18.0) * 0.32;

    let fresnel = pow(clamp(1.0 - max(n.z, 0.0), 0.0, 1.0), 2.4);
    let edge_rim = pow(clamp(1.0 - nm_z, 0.0, 1.0), 1.65);

    var col = base_col * (0.86 + 0.24 * diff);
    col = mix(col, rim_tint, clamp((fresnel * 0.48 + edge_rim * 0.34) * rim_gain, 0.0, 0.72));
    col = col + vec3<f32>(1.0, 0.99, 0.96) * (spec_sharp * 0.92 + spec_broad) * spec_gain;
    col = col + mix(rim_tint, vec3<f32>(0.88, 0.95, 1.0), 0.55) * spec_cool * spec_gain;
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

fn ao_bayer4(cell: vec2<f32>) -> f32 {
    let wx = floor(cell.x - floor(cell.x * 0.25) * 4.0);
    let wy = floor(cell.y - floor(cell.y * 0.25) * 4.0);
    let ix = u32(clamp(wx, 0.0, 3.0)) & 3u;
    let iy = u32(clamp(wy, 0.0, 3.0)) & 3u;
    let b0 = (((ix & 1u) ^ (iy & 1u)) << 1u) | (iy & 1u);
    let b1 = ((((ix >> 1u) & 1u) ^ ((iy >> 1u) & 1u)) << 1u) | ((iy >> 1u) & 1u);
    return (f32((b0 << 2u) | b1) + 0.5) / 16.0;
}

// -----------------------------------------------------------------------------
// 0: Paper Texture — archival cotton-rag fibers, deckle mottling & letterpress relief
// -----------------------------------------------------------------------------
fn ao_paper_texture(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let p = uv.pattern_uv;
    let pulp = ao_fbm3(p * 6.5 + vec2<f32>(2.1, 4.7));
    let fiber_h = ao_vnoise(vec2<f32>(p.x * 26.0, p.y * 140.0) + vec2<f32>(pulp * 1.4, 0.0));
    let fiber_v = ao_vnoise(vec2<f32>(p.x * 132.0, p.y * 28.0) + vec2<f32>(0.0, pulp * 1.4));
    let fiber_d = ao_vnoise(ao_rot(p, 0.68) * vec2<f32>(44.0, 128.0));
    let fine_tooth = ao_vnoise(p * 190.0);

    let grain = (fiber_h * 0.34 + fiber_v * 0.30 + fiber_d * 0.20 + fine_tooth * 0.16) - 0.5;
    let fleck_seed = ao_hash21(floor(p * 86.0));
    let fleck = smoothstep(0.968, 0.996, fleck_seed) * 0.16;

    // Slight fiber-driven ink absorption offset on the sampled source.
    let src_disp = vec2<f32>(fiber_h - 0.5, fiber_v - 0.5) * 0.0032;
    let src = ao_sample(uv.image_uv + src_disp);

    // Warm archival cotton stock modulated by subtle mottling.
    let stock = ao_mix_lin(pal.paper, vec3<f32>(0.935, 0.908, 0.865), 0.38 + 0.18 * (pulp - 0.5));
    let ink_on_paper = mix(src * stock, ao_mix_lin(src, stock, 0.18), 0.35);

    // Raking studio light gently orbits with phase to graze paper tooth and bevels.
    let light_ang = -2.25 + 0.18 * sin(phase);
    let light_dir = normalize(vec3<f32>(cos(light_ang) * 0.68, sin(light_ang) * 0.68, 0.72));
    let grain_slope = vec2<f32>(fiber_h - fiber_v, fiber_d - fine_tooth) * 0.55;
    let n = ao_surface_normal(nm, grain_slope, 1.35);
    let shade = clamp(dot(n, light_dir), 0.0, 1.0);

    // Letterpress deboss shadow on one bevel side and crisp cotton catchlight on the other.
    let emboss = (shade - 0.58) * 0.36;
    let edge_deckle = (1.0 - nm.z) * (0.045 + 0.055 * (pulp - 0.5));

    var col = ink_on_paper * (1.0 + grain * 0.20 + emboss);
    col = mix(col, pal.muted * 0.78, fleck);
    col = col - vec3<f32>(edge_deckle * 0.55, edge_deckle * 0.60, edge_deckle * 0.68);
    col = col + stock * max(emboss, 0.0) * 0.28;
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// -----------------------------------------------------------------------------
// 1: Water — seamless capillary ripples, chromatic refraction, caustics & Fresnel
// -----------------------------------------------------------------------------
fn ao_water(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let p = uv.pattern_uv * 11.5;

    // 4 directional capillary wave trains, all integer multiples of phase for seamless loop.
    let k1 = vec2<f32>(1.15, 0.72);
    let k2 = vec2<f32>(-0.88, 1.32);
    let k3 = vec2<f32>(1.85, -1.45);
    let k4 = vec2<f32>(-2.20, -0.95);

    let w1 = dot(p, k1) + phase;
    let w2 = dot(p, k2) - 2.0 * phase;
    let w3 = dot(p, k3) + 2.0 * phase;
    let w4 = dot(p, k4) - 3.0 * phase;

    let grad1 = k1 * cos(w1) * 0.34;
    let grad2 = k2 * cos(w2) * 0.28;
    let grad3 = k3 * cos(w3) * 0.16;
    let grad4 = k4 * cos(w4) * 0.11;

    let ripple_n = ao_fbm3(p * 0.45 + vec2<f32>(cos(phase) * 0.35, sin(phase) * 0.35));
    let slope = (grad1 + grad2 + grad3 + grad4) * (0.42 + 0.18 * ripple_n);

    // Caustic focus ridges where wave curvature converges.
    let curv = -(sin(w1) * 0.36 + sin(w2) * 0.32 + sin(w3) * 0.20 + sin(w4) * 0.12);
    let caustic = pow(clamp(curv * 0.65 + 0.42, 0.0, 1.0), 3.4);

    let n = ao_surface_normal(nm, slope * 0.68, 1.65);

    // Chromatic refractive displacement of the sampled image.
    let refr_uv = slope * 0.022 + (nm.xy * 2.0 - vec2<f32>(1.0)) * 0.016;
    let r_ch = ao_sample(uv.image_uv + refr_uv * 1.12).r;
    let g_ch = ao_sample(uv.image_uv + refr_uv).g;
    let b_ch = ao_sample(uv.image_uv + refr_uv * 0.88).b;
    let refr = vec3<f32>(r_ch, g_ch, b_ch);

    // Subtle aqua depth absorption + bright caustic filaments.
    let aqua = ao_mix_lin(vec3<f32>(0.08, 0.46, 0.64), pal.accent, 0.28);
    var col = mix(refr, refr * mix(vec3<f32>(0.84, 0.96, 1.0), aqua, 0.26), 0.55);
    col = col + mix(vec3<f32>(0.78, 0.97, 1.0), pal.paper, 0.45) * caustic * 0.42;

    // Fresnel sky reflection and crisp studio sun glint.
    let view_dir = vec3<f32>(0.0, 0.0, 1.0);
    let refl = reflect(-view_dir, n);
    let sky_t = clamp(refl.y * 0.5 + 0.55, 0.0, 1.0);
    let sky_col = ao_mix_lin(aqua * 0.65, vec3<f32>(0.88, 0.96, 1.0), sky_t);
    let fresnel = 0.08 + 0.72 * pow(clamp(1.0 - max(n.z, 0.0), 0.0, 1.0), 2.8);

    let sun_dir = normalize(vec3<f32>(-0.42 + 0.12 * cos(phase), -0.56 + 0.10 * sin(phase), 0.72));
    let h_sun = normalize(sun_dir + view_dir);
    let glint = pow(max(dot(n, h_sun), 0.0), 54.0);
    let wet_rim = pow(clamp(1.0 - nm.z, 0.0, 1.0), 1.8) * 0.32;

    col = mix(col, sky_col, clamp(fresnel * 0.58 + wet_rim * 0.35, 0.0, 0.75));
    col = col + vec3<f32>(1.0, 0.99, 0.97) * (glint * 0.95 + wet_rim * 0.28);
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// -----------------------------------------------------------------------------
// 2: Fluted Glass — cylindrical lenticular reeds, prismatic split & frosted sheen
// -----------------------------------------------------------------------------
fn ao_fluted_glass(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let reed_count = 18.0;
    let x_scaled = uv.pattern_uv.x * reed_count;
    let reed_id = floor(x_scaled);
    let fx = fract(x_scaled) * 2.0 - 1.0;

    // Exact cylindrical reed cross-section normal.
    let nx = fx;
    let nz = sqrt(max(1.0 - fx * fx, 0.04));
    let frost = (ao_vnoise(uv.pattern_uv * vec2<f32>(120.0, 48.0) + vec2<f32>(reed_id * 3.7, 0.0)) - 0.5) * 0.008;

    // Gentle seamless glass light shimmer.
    let shimmer = 0.06 * sin(phase + reed_id * 0.45);
    let disp_x = (nx * 0.046 + shimmer * 0.012) / max(nz, 0.28);
    let disp_y = (nm.y * 2.0 - 1.0) * 0.014 + frost;

    // Prismatic RGB dispersion across each curved flute.
    let uv_r = uv.image_uv + vec2<f32>(disp_x * 1.16, disp_y);
    let uv_g = uv.image_uv + vec2<f32>(disp_x, disp_y);
    let uv_b = uv.image_uv + vec2<f32>(disp_x * 0.84, disp_y);
    let glass_img = vec3<f32>(ao_sample(uv_r).r, ao_sample(uv_g).g, ao_sample(uv_b).b);

    // Cylindrical specular ridge and dark total-internal-reflection groove.
    let ridge_spec = ao_gauss(fx, -0.34 + 0.14 * sin(phase), 0.14);
    let sec_spec = ao_gauss(fx, 0.56, 0.11) * 0.45;
    let groove_dark = smoothstep(0.76, 0.99, abs(fx));

    // Combine cylindrical normal with vector bevel normal for crisp edge relief.
    let n = ao_surface_normal(nm, vec2<f32>(nx * 0.82, 0.0), 1.45);
    let key_dir = normalize(vec3<f32>(-0.48, -0.45, 0.75));
    let h_key = normalize(key_dir + vec3<f32>(0.0, 0.0, 1.0));
    let bevel_spec = pow(max(dot(n, h_key), 0.0), 34.0);

    let glass_tint = mix(vec3<f32>(0.93, 0.98, 0.97), pal.paper, 0.35);
    var col = glass_img * mix(vec3<f32>(1.0), glass_tint, 0.28);
    col = mix(col, ao_mix_lin(col, pal.paper, 0.28), 0.16);
    col = col * (1.0 - groove_dark * 0.46);
    col = col + vec3<f32>(0.96, 0.99, 1.0) * (ridge_spec * 0.48 + sec_spec * 0.30 + bevel_spec * 0.52);
    col = col + mix(pal.accent, vec3<f32>(0.85, 0.96, 1.0), 0.65) * pow(clamp(1.0 - nm.z, 0.0, 1.0), 1.8) * 0.22;
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// -----------------------------------------------------------------------------
// 3: Image Dithering — crisp 4x4 Bayer ordered dithering with editorial palette
// -----------------------------------------------------------------------------
fn ao_image_dithering(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let grid = 76.0;
    let cell = floor(uv.pattern_uv * grid);
    let cell_delta = (cell + vec2<f32>(0.5)) / grid - uv.pattern_uv;
    let src = ao_sample(uv.image_uv + cell_delta * 0.85);

    // Subtle seamless threshold wave across rows.
    let wave = 0.045 * sin(phase + cell.y * 0.22);
    let thresh = ao_bayer4(cell) - 0.5 + wave;

    // Quantize RGB cleanly into 4 crisp ordered-dither levels.
    let levels = 3.0;
    let dither_rgb = floor(clamp(src * levels + vec3<f32>(thresh + 0.5), vec3<f32>(0.0), vec3<f32>(levels))) / levels;

    // Editorial duotone/tritone Bayer path for neutral/white areas so white logos pop cleanly.
    let src_luma = ao_luma(src);
    let src_chroma = max(src.r, max(src.g, src.b)) - min(src.r, min(src.g, src.b));
    let tone_idx = floor(clamp(src_luma * 3.0 + thresh + 0.5, 0.0, 3.0));
    var pal_tone = pal.ink;
    if (tone_idx < 0.5) {
        pal_tone = pal.ink;
    } else if (tone_idx < 1.5) {
        pal_tone = pal.accent;
    } else if (tone_idx < 2.5) {
        pal_tone = ao_mix_lin(pal.accent, pal.paper, 0.52);
    } else {
        pal_tone = pal.paper;
    }

    // Blend editorial palette dither with quantized full-color dither based on source chroma.
    let color_weight = smoothstep(0.06, 0.34, src_chroma);
    var col = mix(pal_tone, dither_rgb, color_weight * 0.78);

    // Crisp relief bevel shading so tiny logos retain tactile silhouette.
    let n = ao_surface_normal(nm, vec2<f32>(0.0), 1.25);
    let light_d = clamp(dot(n, normalize(vec3<f32>(-0.45, -0.55, 0.70))), 0.0, 1.0);
    let rim = pow(clamp(1.0 - nm.z, 0.0, 1.0), 1.9);
    col = col * (0.86 + 0.24 * light_d) + pal.paper * rim * 0.14;
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// -----------------------------------------------------------------------------
// 4: Halftone Dots — rotated lithographic screen with crisp AA dots & print relief
// -----------------------------------------------------------------------------
fn ao_halftone_dots(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let ang = 0.52359878; // 30 degrees
    let freq = 34.0;
    let p_rot = ao_rot(uv.pattern_uv - vec2<f32>(0.5), ang) * freq;
    let cell = floor(p_rot);
    let f = fract(p_rot) - vec2<f32>(0.5);

    // Map cell center back to image space for crisp, un-smeared dot sampling.
    let center_rot = (cell + vec2<f32>(0.5)) / freq;
    let center_pat = ao_rot(center_rot, -ang) + vec2<f32>(0.5);
    let src = ao_sample(uv.image_uv + (center_pat - uv.pattern_uv) * 0.85);

    let luma = ao_luma(src);
    let breathe = 0.028 * sin(phase + (cell.x + cell.y) * 0.35);
    let radius = clamp(sqrt(max(1.0 - luma, 0.0)) * 0.54 + 0.06 + breathe, 0.04, 0.62);

    let dist = length(f);
    let dot_mask = 1.0 - smoothstep(radius - 0.048, radius + 0.048, dist);

    // Vivid print ink derived from source color anchored with palette ink/accent.
    let src_chroma = max(src.r, max(src.g, src.b)) - min(src.r, min(src.g, src.b));
    let rich_src = ao_saturate(src * 0.86, 1.25);
    let neutral_ink = ao_mix_lin(pal.ink, pal.accent, 0.34);
    let dot_ink = mix(neutral_ink, rich_src, smoothstep(0.05, 0.28, src_chroma));

    // Warm archival stock with subtle paper grain.
    let grain = (ao_vnoise(uv.pattern_uv * 110.0) - 0.5) * 0.045;
    let stock = pal.paper + vec3<f32>(grain);
    var col = ao_mix_lin(stock, dot_ink, dot_mask * 0.95);

    // Subtle letterpress relief on vector edges.
    let n = ao_surface_normal(nm, vec2<f32>(0.0), 1.30);
    let light_d = clamp(dot(n, normalize(vec3<f32>(-0.48, -0.52, 0.70))), 0.0, 1.0);
    col = col * (0.88 + 0.20 * light_d);
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// -----------------------------------------------------------------------------
// 5: Halftone CMYK — 4-plate rotated offset lithography with subtractive overprint
// -----------------------------------------------------------------------------
fn ao_cmyk_plate(pat_uv: vec2<f32>, img_uv: vec2<f32>, ang: f32, freq: f32, reg_off: vec2<f32>, ch: u32) -> f32 {
    let p_rot = ao_rot(pat_uv - vec2<f32>(0.5), ang) * freq;
    let cell = floor(p_rot);
    let f = fract(p_rot) - vec2<f32>(0.5);

    let center_pat = ao_rot((cell + vec2<f32>(0.5)) / freq, -ang) + vec2<f32>(0.5);
    let rgb = ao_sample(img_uv + (center_pat - pat_uv) * 0.75 + reg_off);

    let k_raw = 1.0 - max(rgb.r, max(rgb.g, rgb.b));
    let k = clamp((k_raw - 0.14) / 0.86, 0.0, 1.0);
    let denom = max(1.0 - k_raw, 0.001);
    let c_val = clamp((1.0 - rgb.r - k_raw) / denom, 0.0, 1.0);
    let m_val = clamp((1.0 - rgb.g - k_raw) / denom, 0.0, 1.0);
    let y_val = clamp((1.0 - rgb.b - k_raw) / denom, 0.0, 1.0);

    var cov = k;
    if (ch == 0u) {
        cov = c_val;
    } else if (ch == 1u) {
        cov = m_val;
    } else if (ch == 2u) {
        cov = y_val;
    }

    // Realistic slight dot gain + crisp smoothstep dot edge.
    let radius = clamp(sqrt(max(cov, 0.0)) * 0.56, 0.0, 0.62);
    return (1.0 - smoothstep(radius - 0.05, radius + 0.05, length(f))) * smoothstep(0.015, 0.06, cov);
}

fn ao_halftone_cmyk(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let freq = 32.0;
    let orb = vec2<f32>(cos(phase), sin(phase)) * 0.0028;

    // Classic offset screen angles: C 15 deg, M 75 deg, Y 0 deg, K 45 deg.
    let c_dot = ao_cmyk_plate(uv.pattern_uv, uv.image_uv, 0.26179939, freq, orb, 0u);
    let m_dot = ao_cmyk_plate(uv.pattern_uv, uv.image_uv, 1.30899694, freq, -orb * 0.85, 1u);
    let y_dot = ao_cmyk_plate(uv.pattern_uv, uv.image_uv, 0.0, freq, vec2<f32>(-orb.y, orb.x) * 0.70, 2u);
    let k_dot = ao_cmyk_plate(uv.pattern_uv, uv.image_uv, 0.78539816, freq, vec2<f32>(0.0), 3u);

    // Authentic process ink absorption over warm newsprint stock.
    let grain = (ao_vnoise(uv.pattern_uv * 105.0) - 0.5) * 0.04;
    let stock = mix(pal.paper, vec3<f32>(0.975, 0.960, 0.930), 0.55) + vec3<f32>(grain);

    let cyan_ink = vec3<f32>(0.05, 0.68, 0.92);
    let mag_ink = vec3<f32>(0.90, 0.12, 0.56);
    let yel_ink = vec3<f32>(0.98, 0.88, 0.08);
    let blk_ink = vec3<f32>(0.11, 0.10, 0.12);

    // Subtractive multiplicative overprinting.
    var col = stock;
    col = col * mix(vec3<f32>(1.0), cyan_ink, c_dot * 0.88);
    col = col * mix(vec3<f32>(1.0), mag_ink, m_dot * 0.88);
    col = col * mix(vec3<f32>(1.0), yel_ink, y_dot * 0.86);
    col = mix(col, blk_ink, k_dot * 0.92);

    // Subtle relief so vector edges remain sharp.
    let n = ao_surface_normal(nm, vec2<f32>(0.0), 1.15);
    let light_d = clamp(dot(n, normalize(vec3<f32>(-0.45, -0.55, 0.70))), 0.0, 1.0);
    col = col * (0.90 + 0.16 * light_d);
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// -----------------------------------------------------------------------------
// 6: Lens Distortion — spherical glass dome refraction, prismatic edges & glare
// -----------------------------------------------------------------------------
fn ao_lens_distortion(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let p = uv.responsive_uv - vec2<f32>(0.5);
    let r2 = dot(p, p);
    let r = sqrt(max(r2, 0.00001));

    // Gently breathing spherical cabochon lens power.
    let power = 0.62 + 0.10 * sin(phase);
    let dome_z = sqrt(max(1.0 - min(r2 * 2.2, 0.92), 0.08));
    let barrel = 1.0 - power * (0.48 - r2 * 1.35);

    // Combine lens radial magnification with vector bevel refraction.
    let bevel = (nm.xy * 2.0 - vec2<f32>(1.0)) * 0.032;
    let centered_img = uv.image_uv - vec2<f32>(0.5);
    let ca = (0.024 + 0.038 * r2);

    let uv_r = vec2<f32>(0.5) + centered_img * (barrel - ca) + bevel * 1.14;
    let uv_g = vec2<f32>(0.5) + centered_img * barrel + bevel;
    let uv_b = vec2<f32>(0.5) + centered_img * (barrel + ca) + bevel * 0.86;

    var col = vec3<f32>(ao_sample(uv_r).r, ao_sample(uv_g).g, ao_sample(uv_b).b);

    // Curved dome normal blended with vector bevel normal.
    let dome_slope = p * (1.35 / max(dome_z, 0.25));
    let n = ao_surface_normal(nm, dome_slope, 1.60);

    // Curved studio softbox reflection sweeping subtly with phase.
    let light_dir = normalize(vec3<f32>(-0.44 + 0.16 * cos(phase), -0.56 + 0.12 * sin(phase), 0.70));
    let h_key = normalize(light_dir + vec3<f32>(0.0, 0.0, 1.0));
    let spec_pin = pow(max(dot(n, h_key), 0.0), 48.0);
    let spec_arc = ao_gauss(dot(p, normalize(vec2<f32>(-0.62, -0.78))), 0.26, 0.085) * smoothstep(0.18, 0.48, r);

    // Optical glass rim vignette + prismatic Fresnel edge ring.
    let rim_band = smoothstep(0.32, 0.62, r);
    let edge_bevel = pow(clamp(1.0 - nm.z, 0.0, 1.0), 1.6);
    let prism_rim = vec3<f32>(0.55) + 0.45 * cos(ao_tau * (vec3<f32>(r * 1.4 + 0.15 * sin(phase)) + vec3<f32>(0.0, 0.33, 0.67)));

    col = col * (1.0 - rim_band * 0.18);
    col = mix(col, prism_rim, clamp(edge_bevel * 0.34 + rim_band * 0.14, 0.0, 0.46));
    col = col + vec3<f32>(0.98, 0.99, 1.0) * (spec_pin * 0.88 + spec_arc * 0.42);
    col = col + mix(pal.accent, vec3<f32>(0.85, 0.96, 1.0), 0.6) * edge_bevel * 0.20;
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// -----------------------------------------------------------------------------
// 7: Liquid Metal — dramatic liquid chrome, studio horizon & kiln-iridescent relief
// -----------------------------------------------------------------------------
fn ao_liquid_metal(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let p_resp = uv.responsive_uv - vec2<f32>(0.5);
    let p_pat = uv.pattern_uv - vec2<f32>(0.5);

    // Seamless undulating mercury-like liquid surface waves.
    let orb = vec2<f32>(cos(phase), sin(phase));
    let w_field = ao_fbm3(p_pat * 4.2 + orb * 0.42);
    let wave_x = sin(p_pat.x * 9.5 + p_pat.y * 4.2 + phase) * 0.22
        + cos(p_pat.y * 12.0 - p_pat.x * 5.0 - 2.0 * phase) * 0.14
        + (w_field - 0.5) * 0.58;
    let wave_y = cos(p_pat.y * 8.8 - p_pat.x * 6.2 + phase) * 0.22
        + sin(p_pat.x * 11.5 + p_pat.y * 6.5 + 2.0 * phase) * 0.14
        + (ao_fbm3(p_pat * 4.2 - orb * 0.42 + vec2<f32>(5.3, 2.7)) - 0.5) * 0.58;

    // Strong bevel response from nm so tiny white logos gleam like sculpted chrome.
    let dome_slope = p_resp * 0.88 + vec2<f32>(wave_x, wave_y) * 0.72;
    let n = ao_surface_normal(nm, dome_slope, 2.65);

    let view_dir = vec3<f32>(0.0, 0.0, 1.0);
    let refl = reflect(-view_dir, n);

    // Studio chrome reflection horizon coordinate with subtle liquid sway.
    let h = refl.y * 0.68 - refl.x * 0.24 + 0.06 * sin(phase) + 0.09 * sin(p_pat.x * 6.0 + phase);

    // High-contrast studio environment bands: obsidian horizon trough, silver sky, warm/cool bounce.
    let obsidian = vec3<f32>(0.035, 0.048, 0.088);
    let steel_cool = ao_mix_lin(vec3<f32>(0.36, 0.52, 0.78), pal.accent, 0.22);
    let steel_warm = ao_mix_lin(vec3<f32>(0.88, 0.76, 0.64), pal.danger, 0.18);
    let chrome_hi = vec3<f32>(0.99, 0.995, 1.0);

    let sky_band = ao_gauss(h, -0.34, 0.26);
    let ground_band = ao_gauss(h, 0.36, 0.22);
    let dark_trough = ao_gauss(h, 0.04, 0.095);
    let value = clamp(0.24 + 0.66 * sky_band + 0.58 * ground_band - 0.52 * dark_trough, 0.0, 1.0);

    var col = mix(obsidian, chrome_hi, value);
    col = col + steel_cool * 0.36 * ao_gauss(h, -0.11, 0.075);
    col = col + steel_warm * 0.24 * ao_gauss(h, 0.22, 0.085);

    // Razor-sharp studio softbox ribbons and beveled edge glints.
    let softbox_1 = ao_gauss(h, -0.22, 0.028);
    let softbox_2 = ao_gauss(h, 0.28, 0.015) * 0.78;
    let glint_axis = dot(n.xy, normalize(vec2<f32>(-0.66, -0.75)));
    let edge_glint = 0.92 * ao_gauss(glint_axis, 0.64, 0.095) + 0.46 * ao_gauss(glint_axis, -0.60, 0.11);

    col = mix(col, chrome_hi, clamp(softbox_1 * 0.85 + softbox_2 + edge_glint * 0.88, 0.0, 1.0));

    // Thin-film kiln-glaze iridescent rim on steep bevels and grazing angles.
    let fresnel = pow(clamp(1.0 - max(n.z, 0.0), 0.0, 1.0), 2.2);
    let rim = pow(clamp(1.0 - nm.z, 0.0, 1.0), 1.55);
    let film_phase = 0.58 + h * 0.75 + refl.x * 0.35 + 0.08 * sin(phase);
    let irid = vec3<f32>(0.54) + 0.46 * cos(ao_tau * (vec3<f32>(film_phase) + vec3<f32>(0.0, 0.33, 0.67)));
    col = mix(col, irid, clamp((fresnel * 0.26 + rim * 0.32), 0.0, 0.42));

    // Metallic tint when pigment is saturated; pure liquid silver-chrome on white logos.
    let metal_tint = mix(vec3<f32>(1.0), ao_saturate(pal.pigment, 1.18), clamp(pal.pig_chroma * 0.62, 0.0, 0.52));
    col = col * metal_tint + vec3<f32>(0.10, 0.16, 0.28) * rim * 0.30;
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// -----------------------------------------------------------------------------
// 8: Heatmap — thermal convection plumes, perceptual infrared ramp & kiln relief
// -----------------------------------------------------------------------------
fn ao_thermal_ramp(t_in: f32) -> vec3<f32> {
    let t = clamp(t_in, 0.0, 1.0);
    let c0 = vec3<f32>(0.04, 0.03, 0.15); // midnight indigo
    let c1 = vec3<f32>(0.30, 0.05, 0.52); // ultraviolet
    let c2 = vec3<f32>(0.82, 0.09, 0.34); // molten crimson
    let c3 = vec3<f32>(0.99, 0.40, 0.06); // fiery orange
    let c4 = vec3<f32>(1.00, 0.82, 0.16); // incandescent gold
    let c5 = vec3<f32>(1.00, 0.98, 0.90); // white-hot core

    var col = mix(c0, c1, smoothstep(0.00, 0.22, t));
    col = mix(col, c2, smoothstep(0.22, 0.46, t));
    col = mix(col, c3, smoothstep(0.46, 0.68, t));
    col = mix(col, c4, smoothstep(0.68, 0.86, t));
    col = mix(col, c5, smoothstep(0.86, 1.00, t));
    return col;
}

fn ao_heatmap(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let p_pat = uv.pattern_uv - vec2<f32>(0.5);
    let p_resp = uv.responsive_uv - vec2<f32>(0.5);
    let orb = vec2<f32>(cos(phase), sin(phase));

    // Two-stage domain-warped convection plumes, seamless in phase.
    let warp_a = ao_fbm3(p_pat * 3.1 + orb * 0.38 + vec2<f32>(1.4, 2.9));
    let warp_b = ao_fbm3(p_pat * 3.1 - orb * 0.38 + vec2<f32>(6.2, 0.8));
    let warped_p = p_pat * 3.4 + vec2<f32>(warp_a - 0.5, warp_b - 0.5) * 1.45;
    let plume = ao_fbm4(warped_p + vec2<f32>(orb.y * 0.25, -orb.x * 0.25));

    // Hot radiant core lobes orbiting smoothly.
    let lobe1 = exp(-dot(p_resp - orb * 0.14, p_resp - orb * 0.14) * 7.5);
    let lobe2 = exp(-dot(p_resp + orb * 0.16, p_resp + orb * 0.16) * 8.5);
    let core_heat = clamp(0.48 * lobe1 + 0.38 * lobe2, 0.0, 0.72);

    // Relief thickness (nm.z) concentrates heat in interior and cools edges into deep indigo.
    let relief_heat = mix(0.28, 1.0, smoothstep(0.0, 0.85, nm.z));
    let temp = clamp((plume * 0.78 + core_heat * 0.44) * relief_heat + 0.08 * nm.z, 0.0, 1.0);

    var col = ao_thermal_ramp(temp);

    // Subtle crisp isotherm contour bands for graphic scientific readability.
    let iso = abs(fract(temp * 9.0 + 0.5) - 0.5);
    let iso_line = 1.0 - smoothstep(0.025, 0.075, iso);
    col = mix(col, vec3<f32>(1.0, 0.96, 0.86), iso_line * 0.18 * smoothstep(0.25, 0.85, temp));

    // Gentle pigment harmony when pigment is saturated, keeping white logos vivid.
    col = mix(col, ao_mix_lin(col, pal.pigment, 0.30), clamp(pal.pig_chroma * 0.45, 0.0, 0.32));

    // Glossy kiln-enamel relief finish over the thermal surface.
    let slope = vec2<f32>(warp_a - 0.5, warp_b - 0.5) * 0.65;
    let n = ao_surface_normal(nm, slope, 2.05);
    let rim_tint = mix(vec3<f32>(0.52, 0.18, 0.96), vec3<f32>(1.0, 0.64, 0.22), temp);
    return ao_enamel_glaze(col, n, nm.z, rim_tint, 0.72, 0.62);
}

// -----------------------------------------------------------------------------
// 9: Gem Smoke — translucent kiln-fired glass enamel, swirling jewel smoke & clearcoat
// -----------------------------------------------------------------------------
fn ao_gem_smoke(uv: AtomicUv, nm: vec3<f32>, pal: ao_Palette, phase: f32) -> vec3<f32> {
    let p_pat = uv.pattern_uv - vec2<f32>(0.5);
    let p_resp = uv.responsive_uv - vec2<f32>(0.5);
    let r = length(p_resp);
    let orb = vec2<f32>(cos(phase), sin(phase));

    // Rotational glass-blowing swirl + two-layer smoky curl warp.
    let swirl_ang = (1.35 - min(r * 1.8, 1.1)) * 0.95 + 0.18 * sin(phase);
    let q0 = ao_rot(p_pat, swirl_ang) * 3.4;

    let w1 = ao_fbm3(q0 + orb * 0.34 + vec2<f32>(3.1, 1.7));
    let w2 = ao_fbm3(q0 - orb * 0.34 + vec2<f32>(8.4, 5.2));
    let q1 = q0 + vec2<f32>(w1 - 0.5, w2 - 0.5) * 1.85;
    let smoke_a = ao_fbm4(q1 + vec2<f32>(0.22 * orb.y, -0.22 * orb.x));
    let smoke_b = ao_fbm3(q1 * 1.65 - vec2<f32>(w2, w1) * 1.10);

    // Silky internal smoke ribbons and translucent jewel caustics.
    let ribbon = exp(-pow(abs(smoke_a - 0.52) * 5.8, 1.6));
    let wisp = smoothstep(0.28, 0.86, smoke_b);
    let caustic = pow(clamp(ribbon * 0.75 + wisp * 0.35, 0.0, 1.0), 2.2);

    // Rich kiln-glass jewel palette anchored to theme accent/danger with deep sapphire-emerald shadows.
    let deep_gem = ao_mix_lin(vec3<f32>(0.03, 0.07, 0.15), pal.ink, 0.38);
    let jewel_primary = ao_saturate(ao_mix_lin(vec3<f32>(0.06, 0.62, 0.68), pal.accent, 0.58), 1.24);
    let jewel_secondary = ao_saturate(ao_mix_lin(vec3<f32>(0.58, 0.16, 0.78), pal.danger, 0.50), 1.20);
    let opal_core = ao_mix_lin(vec3<f32>(0.86, 0.98, 0.96), pal.paper, 0.45);

    // Subsurface backlit translucency: thicker interior glows with deep jewel light.
    let sss = smoothstep(0.02, 0.92, nm.z);
    var col = ao_mix_lin(deep_gem, jewel_primary, clamp(wisp * 0.74 * (0.45 + 0.55 * sss), 0.0, 0.92));
    col = ao_mix_lin(col, jewel_secondary, clamp(ribbon * 0.76 + (1.0 - sss) * 0.24, 0.0, 0.88));
    col = ao_mix_lin(col, opal_core, clamp(caustic * 0.72 * (0.35 + 0.65 * sss), 0.0, 0.88));

    // Gentle pigment steering for colored fills while keeping white logos jewel-vivid.
    col = mix(col, ao_mix_lin(col, pal.pigment, 0.34), clamp(pal.pig_chroma * 0.48, 0.0, 0.34));

    // Vitreous kiln-enamel clearcoat + raku-iridescent bevel rim.
    let glass_slope = vec2<f32>(w1 - 0.5, w2 - 0.5) * 0.85 + p_resp * 0.45;
    let n = ao_surface_normal(nm, glass_slope, 2.35);
    let raku_phase = 0.42 + (smoke_a - smoke_b) * 0.65 + n.x * 0.35 + 0.08 * cos(phase);
    let raku_rim = vec3<f32>(0.56) + 0.44 * cos(ao_tau * (vec3<f32>(raku_phase) + vec3<f32>(0.0, 0.34, 0.68)));

    return ao_enamel_glaze(col, n, nm.z, raku_rim, 0.94, 0.86);
}
