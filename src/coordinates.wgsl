// Layer coordinates stay in document space. Raster scale and canvas zoom only change sampling.
struct AtomicUv {
    object_uv: vec2<f32>,
    responsive_uv: vec2<f32>,
    pattern_uv: vec2<f32>,
    image_uv: vec2<f32>,
}

fn atomic_coordinates(uv: vec2<f32>, world: vec2<f32>, size: f32, angle: f32, pivot: vec2<f32>,
                      shift: vec2<f32>, fit: f32, image_aspect: f32) -> AtomicUv {
    let canvas = max(world, vec2<f32>(0.001));
    let delta = (uv - pivot - shift) * canvas;
    let c = cos(angle);
    let s = sin(angle);
    let oriented = vec2<f32>(c*delta.x+s*delta.y, c*delta.y-s*delta.x) / max(size,0.001);
    let local = pivot + oriented / canvas;
    let responsive = pivot + oriented / min(canvas.x,canvas.y);
    let pattern = pivot + oriented / 320.;
    let src_size = vec2<f32>(max(image_aspect,0.001),1.);
    let ratio = canvas / src_size;
    let scale = select(min(ratio.x,ratio.y),max(ratio.x,ratio.y),fit>0.5);
    let image = select(pivot + oriented/(src_size*scale),local,fit>1.5);
    return AtomicUv(local,responsive,pattern,image);
}
