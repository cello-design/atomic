// A quiet pair of diffraction fringes. Atomic supplies the fill token as color.
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    let p = uv - vec2<f32>(0.46, 0.52);
    let caustic = length(p * vec2<f32>(0.84, 1.1)) + 0.12 * p.y;
    let phase = caustic * 24.0 + 0.46 * sin(time);
    let light = 0.5 + 0.5 * cos(phase);
    let rim = smoothstep(0.91, 1.0, light) * smoothstep(0.05, 0.45, uv.x);
    let tone = color * (0.77 + 0.20 * light + 0.10 * normal.z);
    return mix(tone, vec3<f32>(1.0, 0.92, 0.81), 0.18 * rim);
}
