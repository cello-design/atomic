// Atomic native vector fill recipes.
// Host provides:
//   struct AtomicUv { object_uv, responsive_uv, pattern_uv, image_uv: vec2<f32> }
//   fn atomic_stop(index: u32) -> vec3<f32>
//     (0 bg, 1 surface, 2 ink, 3 muted, 4 accent, 5 on-accent, 6 border, 7 danger)

const ag_tau: f32 = 6.28318530718;

struct ag_Palette {
    deep: vec3<f32>,
    mid: vec3<f32>,
    accent: vec3<f32>,
    hot: vec3<f32>,
    bright: vec3<f32>,
    rim: vec3<f32>,
};

fn ag_luma(c: vec3<f32>) -> f32 {
    return dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
}

fn ag_mix_lin(a: vec3<f32>, b: vec3<f32>, t: f32) -> vec3<f32> {
    let k = clamp(t, 0.0, 1.0);
    let m = mix(a * a, b * b, k);
    return sqrt(max(m, vec3<f32>(0.0)));
}

fn ag_saturate_col(c: vec3<f32>, amount: f32) -> vec3<f32> {
    let l = vec3<f32>(ag_luma(c));
    return clamp(mix(l, c, amount), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn ag_palette(pigment: vec3<f32>) -> ag_Palette {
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

    let bg_l = ag_luma(s_bg);
    let ink_l = ag_luma(s_ink);
    let dark_pick = select(s_ink, s_bg, bg_l < ink_l);
    let light_pick = select(s_bg, s_ink, bg_l < ink_l);

    // Anchor a deep shadow tone that preserves hue without washing out on light themes.
    let dark_l = ag_luma(dark_pick);
    let dark_scale = select(1.0, 0.16 / max(dark_l, 0.001), dark_l > 0.18);
    let deep = clamp(dark_pick * dark_scale * 0.85 + s_accent * 0.05, vec3<f32>(0.015), vec3<f32>(0.24));

    // Anchor a crisp bright highlight tone.
    let on_l = ag_luma(s_on);
    let hi_base = select(light_pick, s_on, on_l > ag_luma(light_pick));
    let bright = clamp(mix(hi_base, vec3<f32>(0.99, 0.995, 1.0), 0.55), vec3<f32>(0.78), vec3<f32>(1.0));

    // Blend saturated pigments into the hero accent while keeping white logos vivid.
    let accent_mix = clamp(pig_chroma * 0.85, 0.0, 0.62);
    let accent = ag_saturate_col(ag_mix_lin(s_accent, pig, accent_mix), 1.18);

    // Secondary energetic stop: danger or a hue-shifted complement if too close to accent.
    let sep = length(s_danger - accent);
    let alt_hot = vec3<f32>(accent.b * 0.9 + 0.12, accent.r * 0.72 + 0.18, accent.g * 0.95 + 0.1);
    let hot = ag_saturate_col(mix(alt_hot, s_danger, smoothstep(0.12, 0.42, sep)), 1.15);

    // Atmospheric midtone bridging surface, muted, and border.
    let mid_raw = ag_mix_lin(ag_mix_lin(s_surf, s_muted, 0.45), s_border, 0.25);
    let mid = ag_mix_lin(mid_raw, ag_mix_lin(deep, accent, 0.52), 0.35);

    // Crisp rim tint for bevel highlights.
    let rim = ag_mix_lin(accent, bright, 0.62);

    return ag_Palette(deep, mid, accent, hot, bright, rim);
}

fn ag_rot(p: vec2<f32>, ang: f32) -> vec2<f32> {
    let ca = cos(ang);
    let sa = sin(ang);
    return vec2<f32>(p.x * ca - p.y * sa, p.x * sa + p.y * ca);
}

fn ag_hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q = q + vec2<f32>(dot(q, q + vec2<f32>(45.32)));
    return fract(q.x * q.y);
}

fn ag_vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let a = ag_hash21(i);
    let b = ag_hash21(i + vec2<f32>(1.0, 0.0));
    let c = ag_hash21(i + vec2<f32>(0.0, 1.0));
    let d = ag_hash21(i + vec2<f32>(1.0, 1.0));
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

fn ag_fbm(p: vec2<f32>) -> f32 {
    var val = 0.0;
    var amp = 0.5;
    var q = p;
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        val = val + amp * ag_vnoise(q);
        q = vec2<f32>(q.x * 1.6 - q.y * 1.2, q.x * 1.2 + q.y * 1.6) + vec2<f32>(13.7, 27.3);
        amp = amp * 0.5;
    }
    return val;
}

fn ag_surface_normal(nm: vec3<f32>, p: vec2<f32>, bevel_gain: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    return normalize(vec3<f32>(slope * bevel_gain + p * 0.28, 1.0));
}

fn ag_spec(n: vec3<f32>, ldir: vec3<f32>, power: f32) -> f32 {
    let h = normalize(ldir + vec3<f32>(0.0, 0.0, 1.0));
    return pow(max(dot(n, h), 0.0001), power);
}

fn ag_studio_finish(
    base: vec3<f32>,
    n: vec3<f32>,
    nmz: f32,
    pal: ag_Palette,
    key_dir: vec3<f32>,
    spec_gain: f32,
    rim_gain: f32,
) -> vec3<f32> {
    let ndl = clamp(dot(n, normalize(key_dir)), -1.0, 1.0);
    let shade = 0.84 + 0.28 * ndl + 0.08 * nmz;
    let spec = ag_spec(n, normalize(key_dir), 22.0) * spec_gain;
    let rim = pow(clamp(1.0 - nmz, 0.0001, 1.0), 1.8) * rim_gain;
    var col = base * shade;
    col = ag_mix_lin(col, pal.rim, clamp(rim * 0.65, 0.0, 0.85));
    col = col + pal.bright * spec;
    return clamp(col, vec3<f32>(0.0), vec3<f32>(1.0));
}

// 0: Mesh Gradient — flowing silk multi-anchor metaball field
fn ag_mesh(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p0 = uv.pattern_uv - vec2<f32>(0.5);
    // Gentle liquid silk curl + bevel parallax so tiny logos catch rich color folds.
    let curl = vec2<f32>(
        sin(p0.y * 4.2 + phase) * 0.11 + cos(p0.x * 3.1 - phase) * 0.06,
        cos(p0.x * 4.4 - phase) * 0.11 + sin(p0.y * 3.3 + phase) * 0.06,
    );
    let p = p0 + curl + slope * 0.14;

    let a0 = vec2<f32>(-0.42 + 0.18 * cos(phase), -0.34 + 0.16 * sin(phase));
    let a1 = vec2<f32>(0.36 + 0.16 * sin(phase + 1.1), -0.26 + 0.18 * cos(phase));
    let a2 = vec2<f32>(-0.24 + 0.19 * sin(2.0 * phase), 0.34 + 0.14 * cos(phase + 2.0));
    let a3 = vec2<f32>(0.40 + 0.15 * cos(phase + 2.4), 0.32 + 0.17 * sin(2.0 * phase));
    let a4 = vec2<f32>(0.06 * cos(phase - 0.8), 0.05 * sin(phase + 0.6));

    let w0 = exp(-dot(p - a0, p - a0) * 3.6);
    let w1 = exp(-dot(p - a1, p - a1) * 3.4);
    let w2 = exp(-dot(p - a2, p - a2) * 3.5);
    let w3 = exp(-dot(p - a3, p - a3) * 3.8);
    let w4 = exp(-dot(p - a4, p - a4) * 5.2);

    let wsum = max(w0 + w1 + w2 + w3 + w4, 0.0001);
    let lin = (
        pal.deep * pal.deep * (w0 * 1.15) +
        pal.accent * pal.accent * (w1 * 1.1) +
        pal.hot * pal.hot * (w2 * 1.05) +
        pal.mid * pal.mid * (w3 * 0.95) +
        pal.bright * pal.bright * (w4 * 0.95)
    ) / wsum;
    var col = sqrt(max(lin, vec3<f32>(0.0)));

    // Luminous silk ridge along the flow crest.
    let rib_t = p.y * 2.2 - sin(p.x * 3.6 + phase) * 0.55;
    let ribbon = exp(-(rib_t * rib_t) * 6.0);
    col = ag_mix_lin(col, pal.bright, ribbon * 0.32);

    let n = ag_surface_normal(nm, p0, 1.9);
    return ag_studio_finish(col, n, nm.z, pal, vec3<f32>(-0.55, -0.65, 0.82), 0.34, 0.38);
}

// 1: Static Mesh Gradient — locked editorial studio composition
fn ag_static_mesh(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p0 = uv.pattern_uv - vec2<f32>(0.5);
    let p = p0 + vec2<f32>(sin(p0.y * 3.4) * 0.07, cos(p0.x * 3.2) * 0.07) + slope * 0.11;

    let d0 = dot(p - vec2<f32>(-0.46, 0.42), p - vec2<f32>(-0.46, 0.42));
    let d1 = dot(p - vec2<f32>(0.42, 0.34), p - vec2<f32>(0.42, 0.34));
    let d2 = dot(p - vec2<f32>(-0.34, -0.32), p - vec2<f32>(-0.34, -0.32));
    let d3 = dot(p - vec2<f32>(0.34, -0.36), p - vec2<f32>(0.34, -0.36));
    let d4 = dot(p - vec2<f32>(-0.04, -0.06), p - vec2<f32>(-0.04, -0.06));

    let w0 = exp(-d0 * 4.2);
    let w1 = exp(-d1 * 3.8);
    let w2 = exp(-d2 * 4.0);
    let w3 = exp(-d3 * 4.5);
    let w4 = exp(-d4 * 5.6);
    let wsum = max(w0 + w1 + w2 + w3 + w4, 0.0001);

    let lin = (
        pal.deep * pal.deep * (w0 * 1.35) +
        pal.mid * pal.mid * (w1 * 0.9) +
        pal.accent * pal.accent * (w2 * 1.15) +
        pal.hot * pal.hot * (w3 * 1.15) +
        pal.bright * pal.bright * (w4 * 0.85)
    ) / wsum;
    var col = sqrt(max(lin, vec3<f32>(0.0)));

    // Crisp editorial diagonal sheen band.
    let diag = p.x * 0.72 + p.y * 0.69 + 0.08;
    let band = exp(-(diag * diag) * 14.0);
    col = ag_mix_lin(col, pal.bright, band * 0.24);

    let n = ag_surface_normal(nm, p0, 2.1);
    return ag_studio_finish(col, n, nm.z, pal, vec3<f32>(-0.6, -0.58, 0.84), 0.38, 0.42);
}

// 2: Static Radial Gradient — dimensional studio orb & atmospheric halo
fn ag_static_radial(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p = uv.pattern_uv - vec2<f32>(0.5);
    let focus = p - vec2<f32>(-0.14, -0.16) + slope * 0.09;
    let rad = length(focus);
    let r_center = length(p);

    // Multi-stop optical radial ramp with crisp core and deep outer vignette.
    var col = pal.bright;
    col = ag_mix_lin(col, pal.hot, smoothstep(0.04, 0.26, rad));
    col = ag_mix_lin(col, pal.accent, smoothstep(0.20, 0.52, rad));
    col = ag_mix_lin(col, pal.mid, smoothstep(0.44, 0.76, rad));
    col = ag_mix_lin(col, pal.deep, smoothstep(0.62, 1.05, r_center + rad * 0.28));

    // Subtle concentric corona ring + logo relief core lift.
    let dr = rad - 0.36;
    let corona = exp(-(dr * dr) * 48.0);
    let core_glow = exp(-rad * rad * 18.0);
    col = ag_mix_lin(col, pal.bright, clamp(core_glow * 0.55 + corona * 0.22, 0.0, 0.85));

    // Tiny logos get a sculpted inner-to-edge radial drop via nm.z.
    col = ag_mix_lin(pal.deep, col, 0.38 + 0.62 * smoothstep(0.0, 0.85, nm.z));

    let n = ag_surface_normal(nm, p, 2.0);
    return ag_studio_finish(col, n, nm.z, pal, vec3<f32>(-0.48, -0.68, 0.86), 0.42, 0.36);
}

// 3: Grain Gradient — tactile risograph & film-dithered chiaroscuro
fn ag_grain(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette, phase: f32) -> vec3<f32> {
    let p = uv.pattern_uv - vec2<f32>(0.5);
    let sway = vec2<f32>(0.08 * cos(phase), 0.07 * sin(phase));
    let q = p + sway;

    // Fine film grain + coarser paper stipple (stable, no harsh strobe).
    let g_fine = ag_hash21(floor(uv.pattern_uv * 240.0) + vec2<f32>(0.37, 0.71)) - 0.5;
    let g_med = ag_vnoise(uv.pattern_uv * 48.0 + vec2<f32>(3.1, 7.4)) - 0.5;
    let dither = g_fine * 0.24 + g_med * 0.18;

    // Sweeping S-curve tonal field displaced by the grain itself.
    let curve = q.x * 0.82 - q.y * 0.68 + 0.22 * sin(q.y * 4.5 + cos(phase) * 0.6);
    let t = clamp(curve * 0.95 + 0.52 + dither, 0.0, 1.0);

    var col = ag_mix_lin(pal.deep, pal.accent, smoothstep(0.05, 0.44, t));
    col = ag_mix_lin(col, pal.hot, smoothstep(0.38, 0.74, t));
    col = ag_mix_lin(col, pal.bright, smoothstep(0.68, 0.97, t));

    // Tactile ink tooth micro-contrast.
    let tooth = (g_fine * 0.14 + g_med * 0.08) * (0.65 + 0.35 * (1.0 - abs(t * 2.0 - 1.0)));
    col = clamp(col + vec3<f32>(tooth), vec3<f32>(0.0), vec3<f32>(1.0));

    let n = ag_surface_normal(nm, p, 1.7);
    return ag_studio_finish(col, n, nm.z, pal, vec3<f32>(-0.62, -0.52, 0.8), 0.26, 0.44);
}

// 4: Warp — liquid chrome domain-warped folds with analytic crest lighting
fn ag_warp_field(p: vec2<f32>, phase: f32) -> vec2<f32> {
    let orb = vec2<f32>(cos(phase), sin(phase)) * 0.45;
    let q = vec2<f32>(
        ag_fbm(p * 2.3 + orb + vec2<f32>(1.7, 9.2)),
        ag_fbm(p * 2.3 - orb + vec2<f32>(8.3, 2.8)),
    );
    let r = vec2<f32>(
        ag_fbm(p * 2.6 + q * 1.9 + vec2<f32>(cos(phase + 1.5), sin(phase + 1.5)) * 0.35),
        ag_fbm(p * 2.6 + q * 1.9 + vec2<f32>(sin(phase - 0.7), cos(phase - 0.7)) * 0.35),
    );
    let h = ag_fbm(p * 2.1 + r * 2.15);
    return vec2<f32>(h, length(q - vec2<f32>(0.5)));
}

fn ag_warp(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p = uv.pattern_uv - vec2<f32>(0.5) + slope * 0.08;

    let eps = 0.012;
    let w_c = ag_warp_field(p, phase);
    let w_x = ag_warp_field(p + vec2<f32>(eps, 0.0), phase);
    let w_y = ag_warp_field(p + vec2<f32>(0.0, eps), phase);

    let grad = vec2<f32>(w_x.x - w_c.x, w_y.x - w_c.x) / eps;
    let fold_n = normalize(vec3<f32>(-grad * 0.42 + slope * 1.65, 1.0));

    let h = clamp(w_c.x * 1.25 - 0.12, 0.0, 1.0);
    let ridge = clamp(w_c.y * 1.65, 0.0, 1.0);

    var col = ag_mix_lin(pal.deep, pal.mid, smoothstep(0.08, 0.38, h));
    col = ag_mix_lin(col, pal.accent, smoothstep(0.30, 0.66, h));
    col = ag_mix_lin(col, pal.hot, smoothstep(0.56, 0.86, h * 0.72 + ridge * 0.42));

    // Crisp glossy caustic highlights riding the liquid folds.
    let spec1 = ag_spec(fold_n, normalize(vec3<f32>(-0.6, -0.7, 0.75)), 28.0);
    let spec2 = ag_spec(fold_n, normalize(vec3<f32>(0.65, 0.45, 0.7)), 14.0);
    col = ag_mix_lin(col, pal.bright, clamp(spec1 * 0.85, 0.0, 0.92));
    col = col + pal.rim * spec2 * 0.28;

    return ag_studio_finish(col, fold_n, nm.z, pal, vec3<f32>(-0.55, -0.65, 0.8), 0.22, 0.46);
}

// 5: Swirl — kinetic vortex ribbons & luminous chromatic eye
fn ag_swirl(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p = uv.pattern_uv - vec2<f32>(0.5) + slope * 0.06;
    let rad = length(p);
    let ang = atan2(p.y, p.x + 0.000001);

    // Stronger twist near the center, seamless rotation by phase.
    let twist = 3.8 / (rad + 0.24) - rad * 2.4;
    let spiral_a = ang * 3.0 + twist - phase;
    let spiral_b = ang * 6.0 + twist * 1.6 + phase;

    let arm = 0.5 + 0.5 * sin(spiral_a);
    let fil_base = 0.5 + 0.5 * cos(spiral_b);
    let filament = fil_base * fil_base * fil_base;
    let sharp_arm = smoothstep(0.18, 0.84, arm);

    var col = ag_mix_lin(pal.deep, pal.accent, sharp_arm);
    col = ag_mix_lin(col, pal.hot, smoothstep(0.55, 0.95, arm) * (0.45 + 0.55 * filament));
    col = ag_mix_lin(col, pal.mid, smoothstep(0.35, 0.88, rad) * (1.0 - sharp_arm) * 0.65);

    // Specular filament highlight along the leading edge of each spiral ribbon.
    let crest = pow(clamp(0.5 + 0.5 * sin(spiral_a + 0.85), 0.0001, 1.0), 6.0);
    let eye = exp(-rad * rad * 22.0);
    col = ag_mix_lin(col, pal.bright, clamp(crest * 0.48 + eye * 0.78, 0.0, 0.92));

    let tang = normalize(vec3<f32>(-p.y * 1.4 + slope.x * 1.8, p.x * 1.4 + slope.y * 1.8, 1.0));
    return ag_studio_finish(col, tang, nm.z, pal, vec3<f32>(-0.5, -0.65, 0.85), 0.36, 0.42);
}

// 6: Color Panels — tilted architectural backlit glass louvers
fn ag_panels(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p0 = uv.pattern_uv - vec2<f32>(0.5);
    // Optical refraction from logo bevel bends the glass louver lines.
    let pr = ag_rot(p0 + slope * 0.065, -0.34);

    let count = 6.0;
    let x_scaled = pr.x * count + 3.0;
    let cell_idx = floor(x_scaled);
    let local_x = fract(x_scaled);

    // Each panel gets a bold, distinct color block plus a slow sweeping sheen.
    let band_phase = cell_idx * 0.95 + sin(phase) * 0.35;
    let pick = 0.5 + 0.5 * sin(band_phase);
    let alt = 0.5 + 0.5 * cos(cell_idx * 1.65 - 0.5);

    var panel_col = ag_mix_lin(pal.deep, pal.accent, smoothstep(0.12, 0.72, pick));
    panel_col = ag_mix_lin(panel_col, pal.hot, smoothstep(0.58, 0.95, pick) * (0.4 + 0.6 * alt));
    panel_col = ag_mix_lin(panel_col, pal.mid, (1.0 - smoothstep(0.05, 0.55, pick)) * alt * 0.55);

    // Vertical light falloff across each backlit glass slat.
    let v_lit = smoothstep(0.0, 1.0, clamp(0.58 - pr.y * 0.95, 0.0, 1.0));
    panel_col = ag_mix_lin(pal.deep, panel_col, 0.32 + 0.68 * v_lit);

    // Crisp glass bevel: bright leading edge, dark recessed groove at the seam.
    let lx = (local_x - 0.08) / 0.065;
    let lead_edge = exp(-(lx * lx));
    let groove = 1.0 - smoothstep(0.86, 0.99, local_x);
    let seam_dark = smoothstep(0.0, 0.045, local_x);
    let sw = pr.x * 1.6 - sin(phase) * 0.65;
    let sweep = exp(-(sw * sw) * 5.0);

    var col = panel_col * (0.35 + 0.65 * groove * seam_dark);
    col = ag_mix_lin(col, pal.bright, clamp(lead_edge * 0.68 + sweep * 0.24, 0.0, 0.88));

    let n = ag_surface_normal(nm, p0, 2.2);
    return ag_studio_finish(col, n, nm.z, pal, vec3<f32>(-0.68, -0.45, 0.82), 0.35, 0.38);
}

// 7: Waves — layered topographic interference ribbons
fn ag_waves(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p = uv.pattern_uv - vec2<f32>(0.5) + slope * 0.05;

    // Deep atmospheric backdrop before layering wave strata.
    var col = ag_mix_lin(pal.deep, pal.mid, smoothstep(0.0, 1.0, clamp(0.52 - p.y * 0.9, 0.0, 1.0)));

    for (var i: u32 = 0u; i < 5u; i = i + 1u) {
        let fi = f32(i);
        let base_y = -0.34 + fi * 0.18;
        let dir = select(-1.0, 1.0, (i % 2u) == 0u);
        let wave_h =
            sin(p.x * (5.2 + fi * 1.15) + dir * phase + fi * 1.3) * 0.095 +
            cos(p.x * (9.5 - fi * 0.8) - dir * 2.0 * phase + fi * 2.1) * 0.032;
        let dist = p.y - (base_y + wave_h);

        // Soft drop shadow cast just above each wave crest onto the layer behind.
        let shadow = exp(-max(dist, 0.0) * 14.0) * smoothstep(-0.02, 0.06, dist);
        col = col * (1.0 - shadow * 0.42);

        // Choose vivid stratum color alternating accent / hot / mid / deep.
        let t_layer = fi / 4.0;
        var layer_col = ag_mix_lin(pal.accent, pal.hot, t_layer);
        if (i == 0u) {
            layer_col = ag_mix_lin(pal.mid, pal.accent, 0.65);
        } else if (i == 4u) {
            layer_col = ag_mix_lin(pal.deep, pal.accent, 0.55);
        }
        let body_grad = smoothstep(-0.28, 0.02, dist);
        let shaded_layer = ag_mix_lin(pal.deep, layer_col, 0.25 + 0.75 * body_grad);

        // Crisp luminous foam/specular crest right along dist == 0.
        let mask = smoothstep(-0.012, 0.012, dist);
        let cd = dist / 0.018;
        let crest = exp(-(cd * cd));
        col = mix(col, shaded_layer, mask);
        col = ag_mix_lin(col, pal.bright, crest * (0.48 + 0.1 * fi));
    }

    let n = ag_surface_normal(nm, p, 1.9);
    return ag_studio_finish(col, n, nm.z, pal, vec3<f32>(-0.45, -0.75, 0.82), 0.34, 0.36);
}

// 8: God Rays — volumetric celestial light shafts
fn ag_god_rays(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette, phase: f32) -> vec3<f32> {
    let slope = nm.xy * 2.0 - vec2<f32>(1.0);
    let p = uv.pattern_uv - vec2<f32>(0.5);

    // Elevated light source gently swaying along a seamless arc.
    let src = vec2<f32>(-0.18 + 0.14 * cos(phase), -0.58 + 0.05 * sin(phase));
    let rel = p - src + slope * 0.06;
    let dist = length(rel);
    let ang = atan2(rel.y, rel.x + 0.000001);

    // Multi-harmonic volumetric beams with crisp dark shadow corridors.
    let b1 = 0.5 + 0.5 * sin(ang * 9.0 + sin(phase) * 0.65);
    let b2 = 0.5 + 0.5 * cos(ang * 15.0 - cos(phase) * 0.9 + 1.2);
    let b3 = 0.5 + 0.5 * sin(ang * 23.0 + sin(2.0 * phase) * 0.4);
    let shafts = pow(clamp(b1 * 0.55 + b2 * 0.32 + b3 * 0.13, 0.0001, 1.0), 2.4);

    let atten = exp(-dist * 1.15);
    let sun_core = exp(-dist * dist * 8.5);
    let beam = clamp(shafts * atten * 1.55, 0.0, 1.0);

    // Atmospheric backdrop -> prismatic accent/hot shafts -> blinding bright core.
    var col = ag_mix_lin(pal.deep, pal.mid, atten * 0.55);
    col = ag_mix_lin(col, pal.accent, smoothstep(0.08, 0.58, beam));
    col = ag_mix_lin(col, pal.hot, smoothstep(0.38, 0.86, beam) * 0.72);
    col = ag_mix_lin(col, pal.bright, clamp(pow(max(beam, 0.0001), 2.2) * 0.85 + sun_core * 0.92, 0.0, 0.96));

    // Directional sunbeam catch on logo bevels.
    let ray_dir = normalize(vec3<f32>(-rel.x, -rel.y, 0.65));
    let n = ag_surface_normal(nm, p, 2.2);
    return ag_studio_finish(col, n, nm.z, pal, ray_dir, 0.45, 0.52);
}

// 9: Pulsing Border — kinetic perimeter energy & concentric harmonic ripples
fn ag_pulsing_border(uv: AtomicUv, nm: vec3<f32>, pal: ag_Palette, phase: f32) -> vec3<f32> {
    let p = uv.object_uv - vec2<f32>(0.5);
    let box_edge = min(
        min(uv.object_uv.x, 1.0 - uv.object_uv.x),
        min(uv.object_uv.y, 1.0 - uv.object_uv.y),
    );
    // Combine true vector silhouette relief (nm.z) with box perimeter distance.
    let edge_d = clamp(min(nm.z, box_edge * 2.4), 0.0, 1.0);
    let ang = atan2(p.y, p.x + 0.000001);

    // Sculpted dark studio interior with subtle center glow.
    let center_glow = exp(-dot(p, p) * 5.0);
    var col = ag_mix_lin(pal.deep, pal.mid, center_glow * 0.52);

    // Traveling angular plasma energy orbiting seamlessly around the perimeter.
    let orbit_a = 0.5 + 0.5 * sin(ang * 2.0 - phase);
    let orbit_b = 0.5 + 0.5 * cos(ang * 3.0 + phase);
    let edge_col = ag_mix_lin(pal.accent, pal.hot, smoothstep(0.2, 0.85, orbit_a));

    // Breathing thickness + crisp primary rim filament.
    let pulse = 0.5 + 0.5 * sin(phase);
    let rim_width = 0.14 + 0.05 * pulse;
    let outer_glow = exp(-pow(max(edge_d / rim_width, 0.0001), 1.65));
    let ed = edge_d / 0.048;
    let hot_filament = exp(-(ed * ed)) * (0.72 + 0.28 * orbit_b);

    // Seamless inward-pulsing concentric harmonic echo rings.
    let wave_pos = fract(edge_d * 3.0 - phase / ag_tau);
    let wp = (wave_pos - 0.18) / 0.085;
    let ring = exp(-(wp * wp)) * (1.0 - smoothstep(0.05, 0.88, edge_d));

    col = ag_mix_lin(col, edge_col, clamp(outer_glow * 0.92 + ring * 0.52, 0.0, 0.98));
    col = ag_mix_lin(col, pal.bright, clamp(hot_filament * 0.92 + ring * orbit_a * 0.35, 0.0, 0.96));

    let n = ag_surface_normal(nm, p, 2.1);
    return ag_studio_finish(col, n, nm.z, pal, vec3<f32>(-0.5, -0.6, 0.82), 0.38, 0.32);
}
