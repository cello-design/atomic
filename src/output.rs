use crate::{
    pack::{StylePack, atomic_write, num, parse_hex, parse_hex_rgba},
    scene::{Node, Scene},
};
use image::{DynamicImage, ImageFormat, RgbaImage};
use kurbo::{Affine, Rect};
use std::{
    io::{Cursor, Write},
    path::Path,
    process::{Command, Stdio},
};
use vello_cpu::{
    Pixmap, RenderContext, Resources,
    peniko::{Color, ImageAlphaType, Mix},
};
fn painted(n: &Node, p: &crate::pack::Palette) -> bool {
    let visible = |c: &str| !crate::scene::is_no_fill(c) && parse_hex_rgba(p.get(c).unwrap_or(c)).unwrap_or([0,0,0,255])[3] != 0;
    if !n.fills.is_empty() {
        return n.fills.iter().any(|f| f.visible && f.opacity > 0.001 && match &f.kind {
            crate::scene::FillKind::Solid { color } => visible(color),
            _ => true,
        });
    }
    n.active_image_fill().is_some() || n.gradient.is_some() || n.mesh.is_some() || visible(&n.fill)
}

fn stroke_width(n: &Node, p: &crate::pack::Palette) -> f64 {
    let mut width = 0.0_f64;
    n.visit_visible_strokes(|color,w,_,_| {
        if !crate::scene::is_no_fill(color) && parse_hex_rgba(p.get(color).unwrap_or(color)).unwrap_or([0,0,0,255])[3] > 0 {
            width = width.max(w);
        }
    });
    width
}

/// None means no ink. Zero means a filled silhouette, positive widths trace the trimmed path.
pub(crate) fn shadow_ink(n: &Node, p: &StylePack, silhouette: bool) -> Option<f64> {
    palette_ink(n, &p.palette, silhouette)
}
fn palette_ink(n: &Node, p: &crate::pack::Palette, silhouette: bool) -> Option<f64> {
    if silhouette || painted(n,p) { return Some(0.); }
    let width = stroke_width(n,p);
    (width > 0.).then_some(width)
}

/// Bounded vector fallback shared by the CPU and GPU. Keep the exterior half of
/// the blur below half opacity, and never round an invisible pass up to one.
pub(crate) fn shadow_passes(sh: &crate::scene::ShadowSpec, opacity: f64, width: f64,
                            mut draw: impl FnMut(f64,u8)) {
    let mut pass = |w: f64, weight: f64| {
        let alpha = (opacity * weight * 255.).round() as u8;
        if alpha > 0 { draw(w, alpha); }
    };
    let base = width + 2. * sh.spread.max(0.);
    if sh.blur <= 0.25 {
        if width == 0. { pass(0.,1.); }
        if base > 0. { pass(base,1.); }
        return;
    }
    for (radius, weight) in [(2.2,0.02),(1.65,0.045),(1.2,0.075),(0.8,0.1),(0.45,0.12),(0.18,0.14)] {
        pass(base + sh.blur * radius, weight);
    }
    if width == 0. { pass(0.,0.72); }
}

/// Unpainted frames are containers. Never use the layout rectangle as shadow ink.
pub(crate) fn frame_shadow(s: &Scene, id: crate::scene::Id, p: &StylePack) -> Option<kurbo::BezPath> {
    frame_ink(s, &s.order, id, &p.palette)
}
fn frame_ink(s: &Scene, order: &[crate::scene::Id], id: crate::scene::Id, p: &crate::pack::Palette) -> Option<kurbo::BezPath> {
    let frame = &s.nodes[id];
    if !frame.is_frame() || painted(frame,p) || stroke_width(frame,p) > 0.
        || (frame.shadow.is_none() && !frame.effects.iter().any(|e| e.visible && matches!(e.kind,crate::scene::EffectKind::DropShadow(_)))) {
        return None;
    }
    let mut path = kurbo::BezPath::new();
    for &key in order {
        let child = &s.nodes[key];
        if child.hidden || child.opacity <= 0. || child.is_mask { continue; }
        let mut up = child.parent;
        for _ in 0..128 {
            let Some(parent) = up else { break };
            if parent == id {
                if painted(child,p) {
                    path.extend(child.path());
                } else if let Some(width) = palette_ink(child,p,false) {
                    let ink = kurbo::stroke(child.trimmed_path().elements().iter().copied(),
                        &kurbo::Stroke::new(width), &kurbo::StrokeOpts::default(), 0.25);
                    path.extend(ink);
                }
                break;
            }
            let Some(node) = s.nodes.get(parent) else { break };
            if node.hidden || node.opacity <= 0. { break; }
            up = node.parent;
        }
    }
    Some(path)
}

/// Emit shadow geometry before the artwork. Only include descendants in the export.
pub(crate) fn vector_shadows(
    s: &Scene, order: &[crate::scene::Id], id: crate::scene::Id, p: &crate::pack::Palette,
    mut emit: impl FnMut(&kurbo::BezPath, f64, [u8; 4]),
) {
    let n = &s.nodes[id];
    if n.opacity <= 0. || (n.effects.is_empty() && n.shadow.is_none()) { return; }
    let silhouette = frame_ink(s, order, id, p);
    let Some(width) = palette_ink(n, p, silhouette.is_some()) else { return; };
    let path = silhouette.unwrap_or_else(|| if width > 0. { n.trimmed_path() } else { n.path() });
    if path.is_empty() { return; }
    let mut draw = |sh: &crate::scene::ShadowSpec, mult: f64| {
        let [r,g,b,a] = parse_hex_rgba(p.get(&sh.color).unwrap_or(&sh.color)).unwrap_or([0,0,0,255]);
        let op = sh.opacity.clamp(0.,1.) * mult.clamp(0.,1.) * n.opacity.clamp(0.,1.) * f64::from(a) / 255.;
        if op <= 0.002 { return; }
        let moved = Affine::translate((sh.x, sh.y)) * &path;
        shadow_passes(sh, op, width, |w, alpha| emit(&moved, w, [r,g,b,alpha]));
    };
    if n.effects.is_empty() {
        if let Some(sh) = &n.shadow { draw(sh, 1.); }
    } else {
        for effect in &n.effects {
            if effect.visible && let crate::scene::EffectKind::DropShadow(sh) = &effect.kind {
                draw(sh, effect.opacity);
            }
        }
    }
}

pub(crate) fn rgba(color: &str, p: &StylePack, fallback: [u8; 4]) -> [u8; 4] {
    let raw = p.palette.get(color).unwrap_or(color);
    parse_hex_rgba(raw).unwrap_or(fallback)
}
pub(crate) fn rgb(n: &Node, p: &StylePack) -> [u8; 3] {
    let [r, g, b, _] = rgba(&n.fill, p, [0, 0, 0, 255]);
    [r, g, b]
}
pub(crate) fn mix(n: &Node) -> Mix {
    match n.blend.as_str() {
        "screen" => Mix::Screen,
        "lighten" => Mix::Lighten,
        "multiply" => Mix::Multiply,
        "overlay" => Mix::Overlay,
        "soft-light" => Mix::SoftLight,
        _ => Mix::Normal,
    }
}
pub(crate) fn size(s: &Scene, scale: f64) -> Result<(u32, u32, Affine), String> {
    if !scale.is_finite() || scale <= 0. {
        return Err("Scale must be a positive number".into());
    }
    let b = s.export_bounds();
    let w = (b.width() * scale).ceil().max(1.) as u32;
    let h = (b.height() * scale).ceil().max(1.) as u32;
    if w > 8192 || h > 8192 || w * h > 24_000_000 {
        return Err("Choose a smaller export scale".into());
    }
    Ok((
        w,
        h,
        Affine::scale(scale) * Affine::translate((-b.x0, -b.y0)),
    ))
}
/// Maps a fill's straight-alpha mesh raster (cached per thread) onto `bounds` (document space).
pub(crate) fn mesh_image(
    mesh: &crate::mesh::MeshGradient,
    p: &StylePack,
    bounds: Rect,
    scale: f64,
) -> (vello_cpu::peniko::ImageData, Affine) {
    let (iw, ih) = crate::mesh::MeshGradient::raster_size(bounds.width(), bounds.height(), scale);
    let img = mesh.render_cached(&p.palette, iw, ih);
    let mat = Affine::translate((bounds.x0, bounds.y0))
        * Affine::scale_non_uniform(
            bounds.width().max(1e-6) / iw as f64,
            bounds.height().max(1e-6) / ih as f64,
        );
    (img, mat)
}
pub(crate) fn shader_mix(b: crate::scene::ShaderBlend) -> Mix {
    match b {
        crate::scene::ShaderBlend::Normal => Mix::Normal,
        crate::scene::ShaderBlend::Multiply => Mix::Multiply,
        crate::scene::ShaderBlend::Screen => Mix::Screen,
        crate::scene::ShaderBlend::Overlay => Mix::Overlay,
        crate::scene::ShaderBlend::SoftLight => Mix::SoftLight,
    }
}
pub(crate) fn raster(
    s: &Scene,
    p: &StylePack,
    scale: f64,
    clear: bool,
    progress: f64,
    opaque: bool,
) -> Result<RgbaImage, String> {
    let (w, h, t) = size(s, scale)?;
    let mut ctx = RenderContext::new(w as u16, h as u16);
    if opaque {
        let [r, g, b] = p.palette.rgb("bg");
        ctx.set_paint(Color::from_rgb8(r, g, b));
        ctx.fill_rect(&Rect::new(0., 0., w as f64, h as f64));
    }
    let masks = s.active_masks_map();
    let ancestors = s.ancestor_index();
    for &i in &s.order {
        let n = &s.nodes[i];
        if n.hidden || (clear && n.is_frame() && n.parent.is_none()) {
            continue;
        }
        let alpha = (n.opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        if alpha == 0 {
            continue;
        }
        if ancestors.ancestor_hidden(i) {
            continue;
        }
        let mut clip_paths = Vec::new();
        if let Some(&mask_id) = masks.get(&i)
            && let Some(mnode) = s.nodes.get(mask_id)
        {
            clip_paths.push(mnode.path());
        }
        clip_paths.extend(ancestors.clips(i).map(|pid| s.nodes[pid].path()));
        for cp in clip_paths.iter().rev() {
            ctx.set_transform(t);
            ctx.push_clip_layer(cp);
        }
        let [r, g, b, fill_a] = rgba(&n.fill, p, [0, 0, 0, 255]);
        let fill_alpha_factor = f64::from(fill_a) / 255.0;
        let fill_alpha = (n.opacity.clamp(0.0, 1.0) * fill_alpha_factor * 255.0).round() as u8;
        let c = n.bounds().center().to_vec2();
        let xform = if n.is_frame() {
            t
        } else {
            t * Affine::translate(c) * Affine::scale(progress) * Affine::translate(-c)
        };
        let node_path = n.path();
        let stroke_path = n.trimmed_path();
        let has_trim = n.trim_start > 1e-4 || n.trim_end < 1.0 - 1e-4;
        let node_opacity = n.opacity.clamp(0.0, 1.0);
        let layer_blur_radius: f64 = n
            .effects
            .iter()
            .filter(|e| e.visible && e.opacity > 0.001)
            .filter_map(|e| match e.kind {
                crate::scene::EffectKind::Blur { radius } => Some(radius * e.opacity),
                _ => None,
            })
            .fold(0.0_f64, f64::max);
        let silhouette = frame_shadow(s,i,p);
        let draw_drop = |ctx: &mut RenderContext, sh: &crate::scene::ShadowSpec, mult: f64| {
            let Some(width) = shadow_ink(n,p,silhouette.is_some()) else { return; };
            let node_path = if width > 0. { &stroke_path } else { silhouette.as_ref().unwrap_or(&node_path) };
            if node_path.is_empty() { return; }
            let [sr, sg, sb, salpha] = rgba(&sh.color, p, [0, 0, 0, 255]);
            let base_op = sh.opacity.clamp(0.0, 1.0)
                * mult.clamp(0.0, 1.0)
                * node_opacity
                * (f64::from(salpha) / 255.0);
            if base_op <= 0.002 {
                return;
            }
            ctx.set_blend_mode(Mix::Normal.into());
            ctx.set_paint_transform(Affine::IDENTITY);
            ctx.set_transform(xform * Affine::translate((sh.x, sh.y)));
            shadow_passes(sh,base_op,width,|w,a| {
                ctx.set_paint(Color::from_rgba8(sr,sg,sb,a));
                if w > 0. {
                    ctx.set_stroke(kurbo::Stroke::new(w).with_caps(kurbo::Cap::Round).with_join(kurbo::Join::Round));
                    ctx.stroke_path(node_path);
                } else {
                    ctx.fill_path(node_path);
                }
            });
        };
        if !n.effects.is_empty() {
            for ef in n.effects.iter().filter(|e| e.visible && e.opacity > 0.001) {
                if let crate::scene::EffectKind::DropShadow(sh) = &ef.kind {
                    draw_drop(&mut ctx, sh, ef.opacity);
                }
            }
        } else if let Some(sh) = &n.shadow {
            draw_drop(&mut ctx, sh, 1.0);
        }
        let draw_image_sub =
            |ctx: &mut RenderContext, rel: &str, sub_alpha: f32, bounds: kurbo::Rect| {
                if let Some(root) = &s.root
                    && let Ok(rgba) = crate::image_asset::load_rgba_cached(root, rel)
                {
                    let (iw, ih) = rgba.dimensions();
                    let data = vello_cpu::peniko::ImageData {
                        data: vello_cpu::peniko::Blob::from(rgba.as_raw().clone()),
                        format: vello_cpu::peniko::ImageFormat::Rgba8,
                        alpha_type: vello_cpu::peniko::ImageAlphaType::Alpha,
                        width: iw,
                        height: ih,
                    };
                    let source = vello_cpu::ImageSource::from_peniko_image_data(&data);
                    let brush = vello_cpu::Image {
                        image: source,
                        sampler: vello_cpu::peniko::ImageSampler {
                            x_extend: vello_cpu::peniko::Extend::Pad,
                            y_extend: vello_cpu::peniko::Extend::Pad,
                            quality: vello_cpu::peniko::ImageQuality::Medium,
                            alpha: sub_alpha.clamp(0.0, 1.0),
                        },
                    };
                    let cover = crate::image_asset::cover_transform(iw as f64, ih as f64, bounds);
                    ctx.set_blend_mode(mix(n).into());
                    ctx.set_transform(xform);
                    ctx.set_paint(brush);
                    ctx.set_paint_transform(cover);
                    ctx.fill_path(&node_path);
                    ctx.set_paint_transform(Affine::IDENTITY);
                }
            };
        let draw_mesh = |ctx: &mut RenderContext,
                         mesh: &crate::mesh::MeshGradient,
                         sub_alpha: f32,
                         blend: crate::scene::ShaderBlend,
                         bounds: kurbo::Rect| {
            let (data, mat) = mesh_image(mesh, p, bounds, scale);
            let brush = vello_cpu::Image {
                image: vello_cpu::ImageSource::from_peniko_image_data(&data),
                sampler: vello_cpu::peniko::ImageSampler {
                    x_extend: vello_cpu::peniko::Extend::Pad,
                    y_extend: vello_cpu::peniko::Extend::Pad,
                    quality: vello_cpu::peniko::ImageQuality::Medium,
                    alpha: sub_alpha.clamp(0.0, 1.0),
                },
            };
            let layer_mix = if blend == crate::scene::ShaderBlend::Normal {
                mix(n)
            } else {
                shader_mix(blend)
            };
            ctx.set_blend_mode(layer_mix.into());
            ctx.set_transform(xform);
            ctx.set_paint(brush);
            ctx.set_paint_transform(mat);
            ctx.fill_path(&node_path);
            ctx.set_paint_transform(Affine::IDENTITY);
            ctx.set_blend_mode(mix(n).into());
        };
        let bounds = n.bounds();
        if !n.fills.is_empty() {
            ctx.set_blend_mode(mix(n).into());
            ctx.set_transform(xform);
            for fl in n.fills.iter().filter(|l| l.visible && l.opacity > 0.001) {
                let sub_alpha = (fl.opacity.clamp(0.0, 1.0) * node_opacity) as f32;
                match &fl.kind {
                    crate::scene::FillKind::Solid { color: fc } if !crate::scene::is_no_fill(fc) => {
                        let [fr, fg, fb, falpha] = rgba(fc, p, [r, g, b, fill_a]);
                        let fa = (sub_alpha * (f32::from(falpha) / 255.0) * 255.0).round() as u8;
                        if fa > 0 {
                            ctx.set_paint(Color::from_rgba8(fr, fg, fb, fa));
                            ctx.set_paint_transform(Affine::IDENTITY);
                            ctx.fill_path(&node_path);
                        }
                    }
                    crate::scene::FillKind::Gradient { ramp } => {
                        ctx.set_paint(ramp.raster_paint_alpha(&p.palette, bounds, sub_alpha));
                        ctx.set_paint_transform(Affine::IDENTITY);
                        ctx.fill_path(&node_path);
                    }
                    crate::scene::FillKind::Image { asset } => {
                        draw_image_sub(&mut ctx, asset, sub_alpha, bounds);
                    }
                    crate::scene::FillKind::Mesh { mesh } => {
                        draw_mesh(&mut ctx, mesh, sub_alpha, fl.blend, bounds);
                        ctx.set_transform(xform);
                    }
                    _ => {}
                }
            }
        } else if let Some((rel, img_op)) = n.active_image_fill() {
            ctx.set_blend_mode(mix(n).into());
            ctx.set_transform(xform);
            if n.is_frame() && !crate::scene::is_no_fill(&n.fill) && fill_alpha > 0 {
                ctx.set_paint(Color::from_rgba8(r, g, b, fill_alpha));
                ctx.set_paint_transform(Affine::IDENTITY);
                ctx.fill_path(&node_path);
            }
            if let Some(grad) = &n.gradient {
                ctx.set_paint(grad.raster_paint_alpha(&p.palette, bounds, node_opacity as f32));
                ctx.set_paint_transform(Affine::IDENTITY);
                ctx.fill_path(&node_path);
            }
            draw_image_sub(&mut ctx, rel, (img_op * node_opacity) as f32, bounds);
        } else if let Some(mesh) = &n.mesh {
            draw_mesh(&mut ctx, mesh, node_opacity as f32, crate::scene::ShaderBlend::Normal, bounds);
        } else if let Some(grad) = &n.gradient {
            ctx.set_blend_mode(mix(n).into());
            ctx.set_transform(xform);
            ctx.set_paint(grad.raster_paint_alpha(&p.palette, bounds, node_opacity as f32));
            ctx.set_paint_transform(Affine::IDENTITY);
            ctx.fill_path(&node_path);
        } else if !crate::scene::is_no_fill(&n.fill) {
            ctx.set_blend_mode(mix(n).into());
            ctx.set_paint_transform(Affine::IDENTITY);
            if layer_blur_radius > 0.5 {
                let bc = n.bounds().center();
                let bw = n.bounds().width().max(1.0);
                let bh = n.bounds().height().max(1.0);
                for &(expand, weight) in &[(1.8, 0.08), (1.2, 0.14), (0.65, 0.22), (0.2, 0.30)] {
                    let sx = (bw + layer_blur_radius * expand * 2.0) / bw;
                    let sy = (bh + layer_blur_radius * expand * 2.0) / bh;
                    let ha = (node_opacity * fill_alpha_factor * weight * 255.0).round() as u8;
                    if ha > 0 {
                        ctx.set_transform(
                            xform
                                * Affine::translate((bc.x, bc.y))
                                * Affine::scale_non_uniform(sx, sy)
                                * Affine::translate((-bc.x, -bc.y)),
                        );
                        ctx.set_paint(Color::from_rgba8(r, g, b, ha));
                        ctx.fill_path(&node_path);
                    }
                }
            } else if fill_alpha > 0 {
                ctx.set_transform(xform);
                ctx.set_paint(Color::from_rgba8(r, g, b, fill_alpha));
                ctx.fill_path(&node_path);
            }
        }
        ctx.set_blend_mode(mix(n).into());
        ctx.set_transform(xform);
        ctx.set_paint_transform(Affine::IDENTITY);
        n.visit_visible_strokes(|st_color, st_width, st_opacity, _align| {
            let [sr, sg, sb, salpha] = rgba(st_color, p, [255, 255, 255, 255]);
            let base_op =
                st_opacity.clamp(0.0, 1.0) * node_opacity * (f64::from(salpha) / 255.0);
            if base_op <= 0.001 {
                return;
            }
            let make_stroke = |w: f64| {
                let st = kurbo::Stroke::new(w);
                if has_trim {
                    st.with_caps(kurbo::Cap::Round).with_join(kurbo::Join::Round)
                } else {
                    st
                }
            };
            if layer_blur_radius > 0.5 {
                // Multi-pass soft Gaussian glow halo for blurred strokes/vectors.
                let passes = [
                    (2.2, 0.08),
                    (1.55, 0.14),
                    (1.0, 0.22),
                    (0.55, 0.32),
                    (0.15, 0.45),
                ];
                for (spread, weight) in passes {
                    let ga = (base_op * weight * 255.0).round().clamp(0.0, 255.0) as u8;
                    if ga > 0 {
                        ctx.set_paint(Color::from_rgba8(sr, sg, sb, ga));
                        ctx.set_stroke(make_stroke(st_width + layer_blur_radius * spread));
                        ctx.stroke_path(&stroke_path);
                    }
                }
            } else {
                let sa = (base_op * 255.0).round() as u8;
                ctx.set_paint(Color::from_rgba8(sr, sg, sb, sa));
                ctx.set_stroke(make_stroke(st_width));
                ctx.stroke_path(&stroke_path);
            }
        });
        for _ in 0..clip_paths.len() {
            ctx.pop_layer();
        }
    }
    let mut pix = Pixmap::new(w as u16, h as u16);
    ctx.flush();
    ctx.render(&mut pix, &mut Resources::new());
    RgbaImage::from_raw(w, h, pix.take_rgba8(ImageAlphaType::Alpha)).ok_or("Invalid raster".into())
}
pub(crate) fn encode(im: RgbaImage, fmt: ImageFormat) -> Result<Vec<u8>, String> {
    if fmt == ImageFormat::Png {
        use image::ImageEncoder;
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};
        let mut buf = Vec::with_capacity((im.width() as usize * im.height() as usize) / 4);
        let enc = PngEncoder::new_with_quality(&mut buf, CompressionType::Fast, FilterType::Adaptive);
        enc.write_image(im.as_raw(), im.width(), im.height(), image::ExtendedColorType::Rgba8)
            .map_err(|e| e.to_string())?;
        return Ok(buf);
    }
    let mut dst = Cursor::new(Vec::new());
    let mut d = DynamicImage::ImageRgba8(im);
    if fmt == ImageFormat::Jpeg {
        d = DynamicImage::ImageRgb8(d.into_rgb8());
    }
    d.write_to(&mut dst, fmt).map_err(|e| e.to_string())?;
    Ok(dst.into_inner())
}
#[cfg(test)]
pub(crate) fn png_bytes(s: &Scene, p: &StylePack, scale: f64, clear: bool) -> Result<Vec<u8>, String> {
    let (bytes, _) = png_bytes_with_fallback(s, p, scale, clear, false)?;
    Ok(bytes)
}

/// Returns true when any visible node benefits from hardware GPU rendering:
/// custom WGSL shaders, shader fill or effect layers (animated `shaderParams` included),
/// blurred drop-shadows / outer glows, or layer blur effects. Mesh gradients rasterize
/// identically on CPU and GPU, so they never force the GPU path on their own.
pub(crate) fn needs_gpu(s: &Scene) -> bool {
    s.nodes.values().any(|n| {
        !n.hidden
            && (n.shaded()
                || n.shadow.as_ref().is_some_and(|sh| sh.blur > 0.25 && sh.opacity > 0.002)
                || n.fills.iter().any(|fl| {
                    fl.visible
                        && fl.opacity > 0.001
                        && matches!(fl.kind, crate::scene::FillKind::Shader { .. })
                })
                || n.effects.iter().any(|ef| {
                    ef.visible
                        && ef.opacity > 0.001
                        && match &ef.kind {
                            crate::scene::EffectKind::DropShadow(sh)
                            | crate::scene::EffectKind::InnerShadow(sh) => {
                                sh.blur > 0.25 && sh.opacity > 0.002
                            }
                            crate::scene::EffectKind::Blur { radius } => *radius > 0.5,
                            crate::scene::EffectKind::Shader { .. } => true,
                        }
                }))
    })
}

fn prepare_token_text<'a>(s: &'a Scene, p: &StylePack) -> std::borrow::Cow<'a, Scene> {
    if s.nodes
        .values()
        .any(|n| n.text.as_ref().is_some_and(|t| t.content.contains("{token.")))
    {
        let mut cloned = s.clone();
        crate::lettering::refresh_token_bound_text(&mut cloned, p);
        std::borrow::Cow::Owned(cloned)
    } else {
        std::borrow::Cow::Borrowed(s)
    }
}

fn is_unexpectedly_blank(s: &Scene, img: &RgbaImage, clear: bool) -> bool {
    let has_visible = s.order.iter().any(|&id| {
        s.nodes.get(id).is_some_and(|n| {
            !n.hidden && !(clear && n.is_frame() && n.parent.is_none())
        })
    });
    has_visible && img.as_raw().chunks_exact(4).all(|px| px[3] == 0)
}

/// Returns true when headless callers opt into releasing the cached GPU renderer
/// immediately after every GPU render (`ATOMIC_RELEASE_GPU_AFTER_RENDER=1`).
pub(crate) fn should_release_gpu_after_render() -> bool {
    std::env::var("ATOMIC_RELEASE_GPU_AFTER_RENDER")
        .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "TRUE" | "yes" | "YES"))
}

pub(crate) fn with_studio_render<T>(
    f: impl FnMut(&mut crate::gpu::Studio) -> Result<T, String>,
) -> Result<T, String> {
    let res = crate::gpu::with_studio(f);
    if should_release_gpu_after_render() {
        crate::gpu::release_cached_studio();
    }
    res
}

pub(crate) fn png_bytes_with_fallback(
    s: &Scene,
    p: &StylePack,
    scale: f64,
    clear: bool,
    allow_flat_fallback: bool,
) -> Result<(Vec<u8>, Option<&'static str>), String> {
    let s_cow = prepare_token_text(s, p);
    let s = s_cow.as_ref();
    s.validate()?;
    let shaded = s.nodes.values().any(|n| !n.hidden && n.shaded());
    if needs_gpu(s) {
        match with_studio_render(|g| g.render(s, p, scale, clear, 1., false, 0.)) {
            Ok(image) if !is_unexpectedly_blank(s, &image, clear) => {
                Ok((encode(image, ImageFormat::Png)?, None))
            }
            Ok(_) if allow_flat_fallback || !shaded => {
                let image = raster(s, p, scale, clear, 1., false)?;
                Ok((encode(image, ImageFormat::Png)?, shaded.then_some("flat_fill")))
            }
            Ok(_) => Err("GPU render returned an empty image".into()),
            Err(_err) if allow_flat_fallback || !shaded => {
                let image = raster(s, p, scale, clear, 1., false)?;
                Ok((encode(image, ImageFormat::Png)?, shaded.then_some("flat_fill")))
            }
            Err(err) => Err(err),
        }
    } else {
        let image = raster(s, p, scale, clear, 1., false)?;
        Ok((encode(image, ImageFormat::Png)?, None))
    }
}
pub fn file(
    s: &Scene,
    p: &StylePack,
    path: &Path,
    ext: &str,
    scale: f64,
    clear: bool,
) -> Result<(), String> {
    let s_cow = prepare_token_text(s, p);
    let s = s_cow.as_ref();
    s.validate()?;
    let bounds = s.export_bounds();
    let mut filtered;
    let s = if clear && matches!(ext, "svg" | "html" | "pdf" | "tsx") {
        filtered = s.clone();
        filtered.nodes.retain(|_, n| n.name != "Frame" || n.parent.is_some());
        filtered.order.retain(|i| filtered.nodes.contains_key(*i));
        filtered.detach_orphans();
        if filtered.order.is_empty() {
            return Err("Select visible artwork".into());
        }
        &filtered
    } else {
        s
    };
    let use_gpu = needs_gpu(s);
    let shaded = s.nodes.values().any(|n| !n.hidden && n.shaded());
    let bytes=match ext{
 "svg"=>s.svg_in(&p.palette,bounds).into_bytes(),
 "html"=>format!("<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Atomic artwork</title><style>body{{margin:0}}svg{{display:block;width:100%;height:auto}}</style><body>{}</body></html>",s.svg_in(&p.palette,bounds)).into_bytes(),
 "json"=>crate::system_tokens::export(p)?,
 "tsx"=>component(s,p,bounds).into_bytes(),
 "pdf"=>crate::pdf::render(s,p,bounds),
 "mp4"|"mov"|"gif"|"webm"=>return movie(s,p,path,ext,scale,clear,None),
 "png"|"jpg"|"webp"=>encode(if use_gpu{match with_studio_render(|g| g.render(s,p,scale,clear,1.,ext=="jpg",0.)) { Ok(im) if !is_unexpectedly_blank(s,&im,clear) => im, Ok(_) if !shaded => raster(s,p,scale,clear,1.,ext=="jpg")?, Err(_) if !shaded => raster(s,p,scale,clear,1.,ext=="jpg")?, Ok(_) => return Err("GPU render returned an empty image".into()), Err(e) => return Err(e) }}else{raster(s,p,scale,clear,1.,ext=="jpg")?},match ext{"png"=>ImageFormat::Png,"webp"=>ImageFormat::WebP,_=>ImageFormat::Jpeg})?,
 "txt"=>ascii_art(&render_rgba(s,p,scale,clear,false)?,72,AsciiStyle::Classic,false).into_bytes(),
 "ansi"=>ascii_art(&render_rgba(s,p,scale,clear,false)?,72,AsciiStyle::Classic,true).into_bytes(),
 "ascii_svg"=>ascii_svg(&render_rgba(s,p,scale,clear,false)?,72,AsciiStyle::Classic,(!clear).then_some(p.palette.bg.as_str())).into_bytes(),
 _=>return Err("Unsupported format".into())};
    atomic_write(path, &bytes).map_err(|e| e.to_string())
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AsciiStyle {
    #[default]
    Classic,
    Dense,
    Blocks,
    Braille,
}

impl AsciiStyle {
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "dense" | "detailed" | "high" => Self::Dense,
            "blocks" | "block" | "shade" => Self::Blocks,
            "braille" | "dots" => Self::Braille,
            _ => Self::Classic,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Dense => "dense",
            Self::Blocks => "blocks",
            Self::Braille => "braille",
        }
    }
}

pub fn render_rgba(
    s: &Scene,
    p: &StylePack,
    scale: f64,
    clear: bool,
    opaque: bool,
) -> Result<RgbaImage, String> {
    let s_cow = prepare_token_text(s, p);
    let s = s_cow.as_ref();
    let shaded = s.nodes.values().any(|n| !n.hidden && n.shaded());
    if needs_gpu(s) {
        match with_studio_render(|g| g.render(s, p, scale, clear, 1.0, opaque, 0.0)) {
            Ok(img) => Ok(img),
            Err(_) if !shaded => raster(s, p, scale, clear, 1.0, opaque),
            Err(e) => Err(e),
        }
    } else {
        raster(s, p, scale, clear, 1.0, opaque)
    }
}

fn sample_box_rgba(img: &RgbaImage, x0: u32, y0: u32, x1: u32, y1: u32) -> [f64; 4] {
    let (w, h) = img.dimensions();
    let x0 = x0.min(w.saturating_sub(1));
    let y0 = y0.min(h.saturating_sub(1));
    let x1 = x1.max(x0 + 1).min(w);
    let y1 = y1.max(y0 + 1).min(h);
    let (mut r, mut g, mut b, mut a, mut n) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for y in y0..y1 {
        for x in x0..x1 {
            let px = img.get_pixel(x, y).0;
            r += f64::from(px[0]);
            g += f64::from(px[1]);
            b += f64::from(px[2]);
            a += f64::from(px[3]);
            n += 1.0;
        }
    }
    if n <= 0.0 {
        [0.0; 4]
    } else {
        [r / n, g / n, b / n, a / n]
    }
}

fn ascii_ramp_char(style: AsciiStyle, lum: f64) -> char {
    let ramp: &[char] = match style {
        AsciiStyle::Classic => &[' ', '.', ':', '-', '=', '+', '*', 'x', '#', '%', '@'],
        AsciiStyle::Dense => &[
            ' ', '.', '\'', '`', '^', '"', ',', ':', ';', 'I', 'l', '!', 'i', '>', '<', '~', '+',
            '_', '-', '?', ']', '[', '}', '{', '1', ')', '(', '|', '\\', '/', 't', 'f', 'j', 'r',
            'x', 'n', 'u', 'v', 'c', 'z', 'X', 'Y', 'U', 'J', 'C', 'L', 'Q', '0', 'O', 'Z', 'm',
            'w', 'q', 'p', 'd', 'b', 'k', 'h', 'a', 'o', '*', '#', 'M', 'W', '&', '8', '%', 'B',
            '@', '$',
        ],
        AsciiStyle::Blocks => &[' ', '░', '▒', '▓', '█'],
        AsciiStyle::Braille => &[' ', '⠁', '⠃', '⠇', '⠏', '⠟', '⠿', '⡿', '⣿'],
    };
    let idx = (lum.clamp(0.0, 1.0) * (ramp.len() - 1) as f64).round() as usize;
    ramp[idx.min(ramp.len() - 1)]
}

fn braille_cell(img: &RgbaImage, x0: f64, y0: f64, cw: f64, ch: f64) -> (char, [u8; 3]) {
    // Standard Unicode Braille 2x4 sub-pixel bit layout:
    // col 0: bits 0,1,2,6  |  col 1: bits 3,4,5,7
    const BITS: [[u32; 4]; 2] = [[0x01, 0x02, 0x04, 0x40], [0x08, 0x10, 0x20, 0x80]];
    let mut mask: u32 = 0;
    let (mut sr, mut sg, mut sb, mut hits) = (0.0, 0.0, 0.0, 0.0);
    let sw = cw * 0.5;
    let sh = ch * 0.25;
    for cx in 0..2 {
        for cy in 0..4 {
            let sx0 = (x0 + cx as f64 * sw).floor() as u32;
            let sy0 = (y0 + cy as f64 * sh).floor() as u32;
            let sx1 = (x0 + (cx + 1) as f64 * sw).ceil() as u32;
            let sy1 = (y0 + (cy + 1) as f64 * sh).ceil() as u32;
            let [r, g, b, a] = sample_box_rgba(img, sx0, sy0, sx1, sy1);
            let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
            if a >= 24.0 && lum * (a / 255.0) >= 0.14 {
                mask |= BITS[cx][cy];
                sr += r;
                sg += g;
                sb += b;
                hits += 1.0;
            }
        }
    }
    let ch_out = if mask == 0 {
        ' '
    } else {
        char::from_u32(0x2800 + mask).unwrap_or(' ')
    };
    let rgb = if hits > 0.0 {
        [
            (sr / hits).round().clamp(0.0, 255.0) as u8,
            (sg / hits).round().clamp(0.0, 255.0) as u8,
            (sb / hits).round().clamp(0.0, 255.0) as u8,
        ]
    } else {
        [0, 0, 0]
    };
    (ch_out, rgb)
}

/// Converts a rendered RGBA image into crisp plain-text or 24-bit Truecolor ANSI ASCII art.
pub fn ascii_art(img: &RgbaImage, cols: u32, style: AsciiStyle, ansi: bool) -> String {
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return String::new();
    }
    let cols = cols.clamp(16, 240);
    let cell_w = f64::from(w) / f64::from(cols);
    // Terminal monospace glyphs are ~2x taller than wide; compensate so aspect ratio stays true.
    let cell_h = cell_w * 2.0;
    let rows = ((f64::from(h) / cell_h).round() as u32).max(1);
    let mut out = String::with_capacity((cols as usize + if ansi { 24 } else { 1 }) * rows as usize);
    for row in 0..rows {
        let y0 = f64::from(row) * cell_h;
        let mut last_rgb: Option<[u8; 3]> = None;
        for col in 0..cols {
            let x0 = f64::from(col) * cell_w;
            let (ch, rgb) = if style == AsciiStyle::Braille {
                braille_cell(img, x0, y0, cell_w, cell_h)
            } else {
                let [r, g, b, a] = sample_box_rgba(
                    img,
                    x0.floor() as u32,
                    y0.floor() as u32,
                    (x0 + cell_w).ceil() as u32,
                    (y0 + cell_h).ceil() as u32,
                );
                if a < 20.0 {
                    (' ', [0, 0, 0])
                } else {
                    let lum = ((0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0) * (a / 255.0);
                    (
                        ascii_ramp_char(style, lum),
                        [
                            r.round().clamp(0.0, 255.0) as u8,
                            g.round().clamp(0.0, 255.0) as u8,
                            b.round().clamp(0.0, 255.0) as u8,
                        ],
                    )
                }
            };
            if ansi {
                if ch == ' ' {
                    if last_rgb.take().is_some() {
                        out.push_str("\x1b[0m");
                    }
                    out.push(' ');
                } else {
                    if last_rgb != Some(rgb) {
                        use std::fmt::Write as _;
                        let _ = write!(out, "\x1b[38;2;{};{};{}m", rgb[0], rgb[1], rgb[2]);
                        last_rgb = Some(rgb);
                    }
                    out.push(ch);
                }
            } else {
                out.push(ch);
            }
        }
        if ansi && last_rgb.is_some() {
            out.push_str("\x1b[0m");
        }
        out.push('\n');
    }
    out
}

/// Converts a rendered RGBA image into an editable vector `<svg>` of colored monospace ASCII runs.
pub fn ascii_svg(
    img: &RgbaImage,
    cols: u32,
    style: AsciiStyle,
    bg_hex: Option<&str>,
) -> String {
    use std::fmt::Write as _;
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        return "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 1 1\"/>".into();
    }
    let cols = cols.clamp(16, 240);
    let cell_w = f64::from(w) / f64::from(cols);
    let cell_h = cell_w * 1.65;
    let rows = ((f64::from(h) / cell_h).round() as u32).max(1);
    let font_px = 12.0;
    let char_adv = 7.2;
    let line_h = 12.0;
    let svg_w = (f64::from(cols) * char_adv + 24.0).round() as u32;
    let svg_h = (f64::from(rows) * line_h + 24.0).round() as u32;
    let mut out = String::with_capacity((cols as usize) * (rows as usize) * 8);
    let _ = writeln!(
        out,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {svg_w} {svg_h}\" width=\"{svg_w}\" height=\"{svg_h}\">"
    );
    if let Some(bg) = bg_hex {
        let bg = safe_color(bg);
        let _ = writeln!(out, "  <rect width=\"100%\" height=\"100%\" fill=\"{bg}\"/>");
    }
    let _ = writeln!(
        out,
        "  <g font-family=\"ui-monospace, 'JetBrains Mono', 'SF Mono', Menlo, Consolas, monospace\" font-size=\"{font_px}\" xml:space=\"preserve\">"
    );
    let escape_xml = |ch: char, dst: &mut String| match ch {
        '&' => dst.push_str("&amp;"),
        '<' => dst.push_str("&lt;"),
        '>' => dst.push_str("&gt;"),
        '"' => dst.push_str("&quot;"),
        _ => dst.push(ch),
    };
    for row in 0..rows {
        let y0 = f64::from(row) * cell_h;
        let baseline = 12.0 + (f64::from(row) + 0.82) * line_h;
        let mut line = String::new();
        let mut cur_color: Option<[u8; 3]> = None;
        let mut run = String::new();
        let flush_run = |line: &mut String, color: Option<[u8; 3]>, run: &mut String| {
            if run.is_empty() {
                return;
            }
            if let Some([r, g, b]) = color {
                let _ = write!(line, "<tspan fill=\"#{r:02x}{g:02x}{b:02x}\">{run}</tspan>");
            } else {
                line.push_str(run);
            }
            run.clear();
        };
        for col in 0..cols {
            let x0 = f64::from(col) * cell_w;
            let (ch, rgb) = if style == AsciiStyle::Braille {
                braille_cell(img, x0, y0, cell_w, cell_h)
            } else {
                let [r, g, b, a] = sample_box_rgba(
                    img,
                    x0.floor() as u32,
                    y0.floor() as u32,
                    (x0 + cell_w).ceil() as u32,
                    (y0 + cell_h).ceil() as u32,
                );
                if a < 20.0 {
                    (' ', [0, 0, 0])
                } else {
                    let lum = ((0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0) * (a / 255.0);
                    // Quantize color gently to 4-bit steps to keep SVG compact while preserving rich gradients
                    let q = |v: f64| ((v / 8.0).round() as u32 * 8).min(255) as u8;
                    (ascii_ramp_char(style, lum), [q(r), q(g), q(b)])
                }
            };
            let next_col = if ch == ' ' { None } else { Some(rgb) };
            if next_col != cur_color {
                flush_run(&mut line, cur_color, &mut run);
                cur_color = next_col;
            }
            escape_xml(ch, &mut run);
        }
        flush_run(&mut line, cur_color, &mut run);
        if !line.trim().is_empty() {
            let _ = writeln!(out, "    <text x=\"12\" y=\"{baseline:.1}\">{line}</text>");
        }
    }
    out.push_str("  </g>\n</svg>\n");
    out
}
pub(crate) fn kit_role(token: &str) -> &'static str {
    match token {
        "bg" => "surface-canvas",
        "surface" => "surface-raised",
        "ink" => "text-primary",
        "muted" => "text-muted",
        "accent" => "action-primary",
        "danger" => "status-danger",
        "border" => "border-default",
        "on_accent" => "text-on-action",
        _ => "",
    }
}
/// `raw` if it is a real colour, otherwise black. style.json can hold any text, and these colours
/// are written straight into SVG and TSX files.
fn safe_color(raw: &str) -> &str {
    let t = raw.trim();
    if crate::pack::parse_hex_rgba(t).is_some() { t } else { "#000000" }
}
pub(crate) fn component(s: &Scene, p: &StylePack, b: Rect) -> String {
    let mut out = format!(
        r#"import type {{ SVGProps }} from "react";
import "./tokens.css";

export type AtomicMarkProps = SVGProps<SVGSVGElement> & {{ useKitColors?: boolean }};

export default function AtomicMark({{useKitColors = {}, ...props}}: AtomicMarkProps) {{
  return <svg xmlns="http://www.w3.org/2000/svg" viewBox="{} {} {} {}" role="img" aria-label="Atomic artwork" {{...props}}>
"#,
        p.id != "atomic",
        b.x0,
        b.y0,
        b.width(),
        b.height()
    );
    let kit_color = |token: &str| {
        let hex = safe_color(p.palette.get(token).unwrap_or(token));
        let role = kit_role(token);
        if role.is_empty() {
            format!(
                "\"{}\"",
                crate::pack::to_hex(parse_hex(hex).unwrap_or_default())
            )
        } else {
            format!("{{useKitColors ? \"var(--kit-{role}, {hex})\" : \"{hex}\"}}")
        }
    };
    let has_mesh = s.nodes.values().any(|n| n.active_mesh().is_some());
    if has_mesh || s.nodes.values().any(|n| n.gradient.is_some()) {
        // useId keeps definitions separate even when several instances share a page.
        out = out
            .replacen(
                "import type { SVGProps }",
                "import { useId, type SVGProps }",
                1,
            )
            .replacen(
                "  return <svg",
                "  const paintId = useId();\n  return <svg",
                1,
            );
        out.push_str("    <defs>\n");
        for (i, &id) in s.order.iter().enumerate() {
            let n = &s.nodes[id];
            if let Some(g) = &n.gradient {
                let svg = g.svg(&p.palette, n.bounds(), "gradient");
                let attrs = svg
                    .split_once('>')
                    .unwrap()
                    .0
                    .replace("id=\"gradient\"", &format!("id={{`${{paintId}}-{i}`}}"))
                    .replace("color-interpolation", "colorInterpolation");
                out += &format!("      {attrs}>\n");
                for stop in &g.stops {
                    out += &format!(
                        "        <stop offset={{{}}} stopColor={} />\n",
                        stop.offset,
                        kit_color(&stop.color)
                    );
                }
                out += if g.radial {
                    "      </radialGradient>\n"
                } else {
                    "      </linearGradient>\n"
                };
            }
            if n.active_mesh().is_some() {
                out += &format!(
                    "      <clipPath id={{`${{paintId}}-mesh-{i}`}}><path d=\"{}\" /></clipPath>\n",
                    n.path().to_svg()
                );
            }
        }
        out += "    </defs>\n";
    }
    for (i, &id) in s.order.iter().enumerate() {
        let n = &s.nodes[id];
        let mesh = n.active_mesh();
        let fill = if n.gradient.is_some() {
            format!("{{`url(#${{paintId}}-{i})`}}")
        } else if mesh.is_some() && crate::scene::is_no_fill(&n.fill) {
            "\"none\"".into()
        } else {
            kit_color(&n.fill)
        };
        out += &format!(
            "    <path d=\"{}\" fill={} style={{{{ mixBlendMode: \"{}\" }}}} />\n",
            n.path().to_svg(),
            fill,
            n.blend
        );
        if let Some(mesh) = mesh {
            let b = n.bounds();
            let (iw, ih) = crate::mesh::MeshGradient::raster_size(b.width(), b.height(), 2.0);
            if let Ok(uri) = mesh.to_png_data_uri(&p.palette, iw, ih) {
                out += &format!(
                    "    <image href=\"{uri}\" x={{{}}} y={{{}}} width={{{}}} height={{{}}} preserveAspectRatio=\"none\" clipPath={{`url(#${{paintId}}-mesh-{i})`}} opacity={{{}}} style={{{{ mixBlendMode: \"{}\" }}}} />\n",
                    b.x0,
                    b.y0,
                    b.width(),
                    b.height(),
                    n.opacity.clamp(0.0, 1.0) * n.active_mesh_opacity(),
                    n.blend
                );
            }
        }
    }
    out + "  </svg>;\n}\n"
}
pub fn frame_count(s: &Scene, p: &StylePack) -> u32 {
    if s.nodes.values().any(|n| n.shaded() && n.shimmer) {
        90
    } else {
        num(&p.motion.enter_frames).clamp(2., 120.) as u32 + 15
    }
}
pub fn transition(
    clip: &crate::animation::Clip,
    p: &StylePack,
    path: &Path,
    ext: &str,
    scale: f64,
    clear: bool,
) -> Result<(), String> {
    if !matches!(ext, "mp4" | "mov" | "gif" | "webm") {
        return Err("Choose MOV, MP4, GIF or WebM for a transition".into());
    }
    movie(&clip.sample(0)?, p, path, ext, scale, clear, Some(clip))
}
/// The command that installs FFmpeg on this system. Atomic only ever shows it.
pub fn ffmpeg_install() -> &'static str {
    if cfg!(windows) {
        "winget install Gyan.FFmpeg"
    } else if cfg!(target_os = "macos") {
        "brew install ffmpeg"
    } else {
        linux_ffmpeg_install(|p| Path::new(p).exists())
    }
}
fn linux_ffmpeg_install(exists: impl Fn(&str) -> bool) -> &'static str {
    [
        ("/usr/bin/apt", "sudo apt install ffmpeg"),
        ("/usr/bin/dnf", "sudo dnf install ffmpeg-free"),
        ("/usr/bin/pacman", "sudo pacman -S ffmpeg"),
        ("/usr/bin/zypper", "sudo zypper install ffmpeg"),
    ]
    .into_iter()
    .find(|(tool, _)| exists(tool))
    .map_or("sudo apt install ffmpeg", |(_, command)| command)
}
#[cfg(test)]
#[test]
fn ffmpeg_command_matches_the_linux_distribution() {
    assert_eq!(linux_ffmpeg_install(|p| p == "/usr/bin/dnf"), "sudo dnf install ffmpeg-free");
    assert_eq!(linux_ffmpeg_install(|p| p == "/usr/bin/pacman"), "sudo pacman -S ffmpeg");
    assert_eq!(linux_ffmpeg_install(|_| false), "sudo apt install ffmpeg");
}
fn ffmpeg() -> &'static str {
    find_ffmpeg(cfg!(target_os = "macos"), |p| Path::new(p).exists())
}
/// Mac apps opened from Finder don't get Homebrew's folders in their path: the first is Apple
/// Silicon's, the second Intel's.
fn find_ffmpeg(mac: bool, exists: impl Fn(&str) -> bool) -> &'static str {
    ["/opt/homebrew/bin/ffmpeg", "/usr/local/bin/ffmpeg"]
        .into_iter()
        .find(|p| mac && exists(p))
        .unwrap_or("ffmpeg")
}
#[cfg(test)]
#[test]
fn ffmpeg_is_found_in_both_homebrew_folders() {
    let only = |path: &'static str| move |p: &str| p == path;
    assert_eq!(find_ffmpeg(true, only("/usr/local/bin/ffmpeg")), "/usr/local/bin/ffmpeg");
    assert_eq!(find_ffmpeg(true, |_| true), "/opt/homebrew/bin/ffmpeg");
    assert_eq!(find_ffmpeg(true, |_| false), "ffmpeg");
    assert_eq!(find_ffmpeg(false, |_| true), "ffmpeg");
}
fn ffmpeg_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd
}
fn ffmpeg_error(e: std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        format!(
            "Video export needs FFmpeg, which Atomic can't find on this computer. To install it, run: {}. Then restart Atomic.",
            ffmpeg_install()
        )
    } else {
        format!("Video export needs FFmpeg, and it could not start: {e}")
    }
}
/// Whether a movie export would fail for want of FFmpeg. Starts a process, so keep it off the UI thread.
pub fn ffmpeg_missing() -> bool {
    ffmpeg_command(ffmpeg())
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
}
fn movie(
    s: &Scene,
    p: &StylePack,
    path: &Path,
    ext: &str,
    scale: f64,
    clear: bool,
    clip: Option<&crate::animation::Clip>,
) -> Result<(), String> {
    let (w, h, _) = size(s, scale)?;
    let temp = path.with_file_name(format!(".atomic-{}.{ext}", uuid::Uuid::new_v4()));
    let fps = clip.map_or(30, |c| c.fps());
    let fps_str = fps.to_string();
    let mut cmd = ffmpeg_command(ffmpeg());
    cmd.args([
        "-v",
        "error",
        "-nostdin",
        "-n",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &format!("{w}x{h}"),
        "-r",
        &fps_str,
        "-i",
        "pipe:0",
        "-an",
    ]);
    match ext {
        "mov" => cmd.args([
            "-c:v",
            "prores_ks",
            "-profile:v",
            "4",
            "-pix_fmt",
            "yuva444p10le",
        ]),
        "webm" => cmd.args([
            "-c:v",
            "libvpx-vp9",
            "-pix_fmt",
            "yuva420p",
            "-auto-alt-ref",
            "0",
        ]),
        "gif" => cmd.args([
            "-filter_complex",
            "split[a][b];[a]palettegen[p];[b][p]paletteuse",
            "-loop",
            "0",
        ]),
        _ => cmd.args([
            "-vf",
            "pad=ceil(iw/2)*2:ceil(ih/2)*2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-movflags",
            "+faststart",
        ]),
    };
    // Check every keyframe, not only frame 0, so shader motion or a glow that appears later in a
    // transition never silently drops to the flat CPU path.
    let keyframes: Vec<Scene> = clip
        .map(|c| c.key_indices().into_iter().filter_map(|i| c.sample(i).ok()).collect())
        .unwrap_or_default();
    let shaded = std::iter::once(s)
        .chain(keyframes.iter())
        .any(|k| k.nodes.values().any(|n| !n.hidden && n.shaded()));
    let gpu_wanted = std::iter::once(s).chain(keyframes.iter()).any(needs_gpu);
    let mut studio = if gpu_wanted {
        match crate::gpu::Studio::new() {
            Ok(g) => Some(g),
            Err(_) if !shaded => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let mut child = cmd
        .arg(&temp)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(ffmpeg_error)?;
    let mut input = child.stdin.take().unwrap();

    let looped = s.nodes.values().any(|n| n.shaded() && n.shimmer);
    let frames = clip.map_or_else(|| frame_count(s, p), |c| c.frames());
    let result = (|| {
        for index in 0..frames {
            let sample = clip.map(|c| c.sample(index)).transpose()?;
            let s = sample.as_ref().unwrap_or(s);
            let k = if looped || clip.is_some() {
                1.
            } else {
                crate::animation::entrance(p, index).max(0.001)
            };
            let frame = if let Some(gpu) = &mut studio {
                gpu.render(s, p, scale, clear, k, ext == "mp4", index as f32 / fps as f32)?
            } else {
                raster(s, p, scale, clear, k, ext == "mp4")?
            };
            input.write_all(frame.as_raw()).map_err(|e| e.to_string())?;
        }
        Ok::<(), String>(())
    })();
    drop(input);
    let success = child.wait().map_err(|e| e.to_string())?.success();
    if !success || result.is_err() {
        let _ = std::fs::remove_file(temp);
        result?;
        return Err("Animation encoding failed".into());
    }
    std::fs::rename(temp, path).map_err(|e| e.to_string())
}
pub fn gpu_png(s: &Scene, p: &StylePack, scale: f64, clear: bool) -> Result<Vec<u8>, String> {
    encode(
        with_studio_render(|g| g.render(s, p, scale, clear, 1., false, 0.))?,
        ImageFormat::Png,
    )
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_missing_ffmpeg_says_how_to_get_it() {
        let gone = ffmpeg_command("atomic-no-such-ffmpeg").spawn().unwrap_err();
        let msg = ffmpeg_error(gone);
        assert!(msg.contains("needs FFmpeg") && msg.contains(ffmpeg_install()), "{msg}");
        let other = ffmpeg_error(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert!(!other.contains(ffmpeg_install()), "{other}");
    }
    /// A color that is exactly 0 at a middle stop must not come out as 255 on a row next to it.
    #[test]
    fn a_channel_that_reaches_zero_never_wraps_across_a_gradient() {
        use crate::ramp::{Ramp, Stop};
        let mut wrong = Vec::new();
        for step in 0..60u32 {
            let middle = 0.2 + f64::from(step) * 0.0101;
            let colors = [[255, 34, 0], [0, 200, 0], [17, 51, 255]];
            let mut scene = Scene::default();
            let mut n = Node::new("Sky", 0., 0.);
            n.d = "M0 0H8V1100H0Z".into();
            n.gradient = Some(Ramp {
                radial: false,
                degrees: 180.,
                stops: [0., middle, 1.]
                    .into_iter()
                    .zip(colors)
                    .map(|(offset, [r, g, b])| Stop {
                        color: format!("#{r:02x}{g:02x}{b:02x}"),
                        offset,
                    })
                    .collect(),
            });
            scene.add(n);
            let img = raster(&scene, &crate::pack::editorial_warm(), 1., true, 1., false).unwrap();
            let column: Vec<_> =
                img.enumerate_pixels().filter(|(x, _, p)| *x == img.width() / 2 && p[3] == 255).collect();
            assert!(column.len() > 1000);
            // Red only falls and blue only rises, so no row may step back the other way.
            for pair in column.windows(2) {
                let (above, below) = (pair[0].2, pair[1].2);
                if below[0] > above[0].saturating_add(1) || above[2] > below[2].saturating_add(1) {
                    wrong.push(format!("middle {middle:.4}, row {}: {:?} then {:?}", pair[1].1, above.0, below.0));
                }
            }
        }
        assert!(wrong.is_empty(), "{} rows: {:#?}", wrong.len(), &wrong[..wrong.len().min(6)]);
    }
    fn gradient_scene(radial: bool) -> Scene {
        use crate::ramp::{Ramp, Stop};
        let mut scene = Scene::default();
        let mut n = Node::new("Spectrum", 72., 45.);
        n.gradient = Some(Ramp {
            radial,
            degrees: 90.,
            stops: vec![
                Stop {
                    color: "ink".into(),
                    offset: 0.,
                },
                Stop {
                    color: "accent".into(),
                    offset: 1.,
                },
            ],
        });
        n.fill = "ink".into();
        scene.add(n);
        scene
    }
    fn gradient_pixels(image: &RgbaImage, s: &Scene, p: &StylePack, tolerance: u8) {
        let ramp = s.nodes[s.order[0]].gradient.as_ref().unwrap();
        for x in [15, 30, 60, 76, 98, 115] {
            let t = if ramp.radial {
                ((x as f64 + 0.5 - 60.).hypot(0.5) / 60.).min(1.)
            } else {
                (x as f64 + 0.5) / 120.
            };
            let expected = ramp.sample(&p.palette, t);
            let actual = image.get_pixel(x, 60).0;
            assert_eq!(actual[3], 255);
            for c in 0..3 {
                assert!(
                    actual[c].abs_diff(expected[c]) <= tolerance,
                    "x {x} radial {} expected {expected:?} actual {actual:?}",
                    ramp.radial
                )
            }
        }
    }
    fn mesh_scene(opacity: f64, via_fills: bool) -> (Scene, StylePack) {
        let mut p = crate::pack::editorial_warm();
        p.palette.bg = "#000000".into();
        let mut scene = Scene::default();
        let mut n = Node::new("Square", 0., 0.);
        n.d = "M0 0H100V100H0Z".into();
        n.fill = "none".into();
        n.opacity = opacity;
        let mesh = crate::mesh::MeshGradient::grid(
            2,
            2,
            &["#ff0000", "#00ff00", "#0000ff", "#ffffff80"],
        )
        .unwrap();
        if via_fills {
            n.fills = vec![crate::scene::FillLayer {
                kind: crate::scene::FillKind::Mesh { mesh },
                opacity: 1.0,
                blend: crate::scene::ShaderBlend::Normal,
                visible: true,
            }];
            n.sync_legacy_from_fills();
        } else {
            n.mesh = Some(mesh);
        }
        scene.add(n);
        (scene, p)
    }
    #[test]
    fn cpu_raster_paints_mesh_corners_with_alpha_and_opacity() {
        for via_fills in [false, true] {
            let (s, p) = mesh_scene(1.0, via_fills);
            assert!(!needs_gpu(&s), "mesh fills render identically on CPU");
            let im = raster(&s, &p, 1., false, 1., false).unwrap();
            let near = |px: [u8; 4], want: [u8; 4], tol: i32| {
                px.iter().zip(want).all(|(a, b)| (i32::from(*a) - i32::from(b)).abs() <= tol)
            };
            assert!(near(im.get_pixel(1, 1).0, [255, 0, 0, 255], 12), "{:?}", im.get_pixel(1, 1));
            assert!(near(im.get_pixel(98, 1).0, [0, 255, 0, 255], 12), "{:?}", im.get_pixel(98, 1));
            assert!(near(im.get_pixel(1, 98).0, [0, 0, 255, 255], 12), "{:?}", im.get_pixel(1, 98));
            let br = im.get_pixel(98, 98).0;
            assert!((i32::from(br[3]) - 128).abs() <= 12, "bottom-right keeps #RRGGBBAA alpha: {br:?}");
            let mid = im.get_pixel(50, 50).0;
            assert!(mid[3] > 150 && mid[3] < 255, "{mid:?}");
            // Outside the path stays clear.
            let (s2, p2) = mesh_scene(0.5, via_fills);
            let half = raster(&s2, &p2, 1., false, 1., false).unwrap();
            let tl = half.get_pixel(1, 1).0;
            assert!((i32::from(tl[3]) - 128).abs() <= 6, "node opacity halves alpha: {tl:?}");
            assert!(tl[0] > 240, "{tl:?}");
        }
        // Mesh rasters are sized to bounds × scale.
        let (s, p) = mesh_scene(1.0, false);
        let big = raster(&s, &p, 2., false, 1., false).unwrap();
        assert_eq!(big.dimensions(), (200, 200));
        assert!(big.get_pixel(2, 2).0[0] > 240);
    }
    #[test]
    fn svg_tsx_and_pdf_exports_carry_meshes_clipped_to_the_outline() {
        for via_fills in [false, true] {
            let (mut s, p) = mesh_scene(0.5, via_fills);
            let id = s.order[0];
            s.nodes[id].name = "Triangle".into();
            s.nodes[id].d = "M50 0L100 100L0 100Z".into();
            s.nodes[id].stroke = Some(crate::scene::StrokeSpec {
                color: "#112233".into(),
                width: 2.0,
            });

            let svg = s.svg(&p.palette);
            roxmltree::Document::parse(&svg).expect("mesh SVG parses");
            for expected in [
                r#"<clipPath id="atomic-mesh-clip-0"><path d="M"#,
                r#"<image href="data:image/png;base64,iVBORw0KGgo"#,
                r#"preserveAspectRatio="none" clip-path="url(#atomic-mesh-clip-0)""#,
                r#"<g data-name="Triangle" opacity="0.500">"#,
                r##"<path fill="none" stroke="#112233" stroke-width="2""##,
            ] {
                assert!(svg.contains(expected), "missing {expected} in SVG");
            }

            let tsx = component(&s, &p, s.export_bounds());
            for expected in [
                "import { useId, type SVGProps }",
                "const paintId = useId();",
                "<clipPath id={`${paintId}-mesh-0`}><path d=\"M",
                "<image href=\"data:image/png;base64,iVBORw0KGgo",
                "clipPath={`url(#${paintId}-mesh-0)`} opacity={0.5}",
            ] {
                assert!(tsx.contains(expected), "missing {expected} in TSX");
            }

            let out = std::env::temp_dir().join(format!(
                "atomic-mesh-export-{}-{via_fills}.pdf",
                std::process::id()
            ));
            file(&s, &p, &out, "pdf", 1.0, false).unwrap();
            let bytes = std::fs::read(&out).unwrap();
            let _ = std::fs::remove_file(&out);
            let pdf = String::from_utf8(bytes).unwrap();
            assert!(pdf.starts_with("%PDF-1.4") && pdf.trim_end().ends_with("%%EOF"));
            for expected in [
                "/Subtype /Image",
                "/ColorSpace /DeviceGray",
                "/SMask ",
                "/XObject << /Im0 ",
                "/GA0 << /Type /ExtGState /ca 0.5000",
                "W n\n100.000000 0 0 -100.000000 0.000000 100.000000 cm\n/Im0 Do\nQ",
            ] {
                assert!(pdf.contains(expected), "missing {expected} in PDF");
            }
        }
    }
    #[test]
    fn video_gpu_check_covers_every_keyframe_and_shader_fills() {
        use crate::animation::{Clip, ClipEasing, ClipOptions};
        let p = crate::pack::editorial_warm();
        let mut scene = Scene::default();
        let mut f1 = Node::new("Frame", 0., 0.);
        f1.frame_title = Some("S0".into());
        let f1 = scene.add(f1);
        let mut f2 = Node::new("Frame", 600., 0.);
        f2.frame_title = Some("S1".into());
        let f2 = scene.add(f2);
        for (f, blur) in [(f1, 0.0), (f2, 24.0)] {
            let mut n = Node::new("Square", 40., 40.);
            n.name = "Glow".into();
            n.parent = Some(f);
            n.shadow = Some(crate::scene::ShadowSpec {
                x: 0.,
                y: 0.,
                blur,
                spread: 0.,
                color: "accent".into(),
                opacity: 0.8,
            });
            scene.add(n);
        }
        let clip = Clip::new_with_options(
            &scene,
            f1,
            f2,
            &p,
            ClipOptions { duration_ms: Some(500), hold_ms: Some(0), fps: Some(30), easing: ClipEasing::Linear },
        )
        .unwrap();
        assert_eq!(clip.key_indices(), vec![0, 14]);
        assert!(!needs_gpu(&clip.sample(0).unwrap()), "start keyframe alone looks CPU-only");
        assert!(
            clip.key_indices().into_iter().any(|i| needs_gpu(&clip.sample(i).unwrap())),
            "the end keyframe's glow must route the whole export to the GPU"
        );
        let mut shader_fill = Scene::default();
        let mut n = Node::new("Square", 0., 0.);
        n.fills = vec![crate::scene::FillLayer {
            kind: crate::scene::FillKind::Shader {
                finish: crate::finish::Finish::ChromaticGlass,
                params: crate::scene::ShaderParams { phase: 0.5, ..Default::default() },
            },
            opacity: 1.0,
            blend: crate::scene::ShaderBlend::Normal,
            visible: true,
        }];
        shader_fill.add(n);
        assert!(needs_gpu(&shader_fill));
    }
    #[test]
    fn gradient_exports_bind_project_colors_at_document_offsets() {
        let p = crate::pack::editorial_warm();
        for radial in [false, true] {
            let s = gradient_scene(radial);
            let image = raster(&s, &p, 1., false, 1., false).unwrap();
            gradient_pixels(&image, &s, &p, 4);
            let tsx = component(&s, &p, s.export_bounds());
            for expected in [
                "useId()",
                "colorInterpolation=",
                "stopColor=",
                "var(--kit-text-primary",
                "var(--kit-action-primary",
                "url(#${paintId}-0)",
            ] {
                assert!(tsx.contains(expected), "missing {expected} in {tsx}");
            }
        }
    }
    #[test]
    #[ignore = "requires a hardware GPU"]
    fn gpu_gradient_and_custom_material_match_artwork() {
        let p = crate::pack::editorial_warm();
        let mut studio = crate::gpu::Studio::new().unwrap();
        for radial in [false, true] {
            let s = gradient_scene(radial);
            let image = studio.render(&s, &p, 1., false, 1., false, 0.).unwrap();
            gradient_pixels(&image, &s, &p, 4);
        }
        let mut s = Scene::default();
        let mut n = Node::new("Material", 0., 0.);
        n.material=Some(crate::material::Material::new("fn material(uv:vec2<f32>, normal:vec3<f32>, color:vec3<f32>, time:f32) -> vec3<f32> {return vec3<f32>(1.,0.,0.);}").unwrap());
        // Grain is on by default and tints the flat color this checks.
        n.shader_params.grain = 0.;
        s.add(n);
        let im = studio.render(&s, &p, 1., false, 1., false, 0.).unwrap();
        assert_eq!(im.get_pixel(60, 60).0, [255, 0, 0, 255]);
    }
    #[test]
    fn outputs() {
        let mut s = Scene::default();
        s.add(Node::new("Frame", 0., 0.));
        s.add(Node::new("Circle", 25., 24.));
        let p = crate::pack::editorial_warm();
        let dir = std::env::temp_dir().join(format!("atomic-output-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for ext in ["svg", "png", "jpg", "webp", "pdf", "html", "tsx"] {
            let path = dir.join(format!("mark.{ext}"));
            file(&s, &p, &path, ext, 1., true).unwrap();
            if ["png", "webp", "jpg"].contains(&ext) {
                let im = image::open(&path).unwrap().into_rgba8();
                assert_eq!(im.dimensions(), (440, 440));
                if ext != "jpg" {
                    assert_eq!(im.get_pixel(0, 0)[3], 0);
                    assert_eq!(im.get_pixel(86, 88)[3], 255);
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    #[ignore = "requires a hardware GPU and FFmpeg"]
    fn integration() {
        let mut s = Scene::default();
        s.add(Node::new("Frame", 0., 0.));
        s.add(Node::new("Circle", 25., 24.));
        let p = crate::pack::editorial_warm();
        std::fs::create_dir_all("out").unwrap();
        let bytes = gpu_png(&s, &p, 2., false).unwrap();
        std::fs::write("out/gpu.png", bytes).unwrap();
        for ext in [
            "png", "jpg", "webp", "pdf", "html", "tsx", "gif", "mp4", "webm", "mov",
        ] {
            file(
                &s,
                &p,
                Path::new(&format!("out/mark-test.{ext}")),
                ext,
                1.,
                true,
            )
            .unwrap();
        }
    }

    #[test]
    fn ascii_art_classic_ansi_braille_and_svg() {
        let mut img = RgbaImage::from_pixel(64, 64, image::Rgba([0, 0, 0, 0]));
        for y in 12..52 {
            for x in 12..52 {
                let t = ((x - 12) as f32 / 40.0).clamp(0.0, 1.0);
                img.put_pixel(
                    x,
                    y,
                    image::Rgba([
                        (60.0 + 190.0 * t) as u8,
                        (220.0 - 120.0 * t) as u8,
                        200,
                        255,
                    ]),
                );
            }
        }
        let classic = ascii_art(&img, 32, AsciiStyle::Classic, false);
        assert!(classic.lines().count() >= 12);
        assert!(classic.chars().any(|c| matches!(c, '@' | '%' | '#' | 'x' | '*')));

        let ansi = ascii_art(&img, 32, AsciiStyle::Blocks, true);
        assert!(ansi.contains("\x1b[38;2;"));
        assert!(ansi.contains("\x1b[0m"));

        let braille = ascii_art(&img, 32, AsciiStyle::Braille, false);
        assert!(braille.chars().any(|c| ('\u{2801}'..='\u{28FF}').contains(&c)));

        let svg = ascii_svg(&img, 32, AsciiStyle::Classic, Some("#101218"));
        assert!(svg.starts_with("<svg "));
        assert!(svg.contains("<tspan fill=\"#"));
        assert!(svg.contains("</svg>"));
    }

    #[test]
    fn alpha_hex_solid_fill_and_stroke_render_translucent() {
        let p = crate::pack::editorial_warm();
        let mut s = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.fill = "#000000".into();
        frame.d = "M0 0H100V100H0Z".into();
        s.add(frame);

        // Translucent white solid fill (#FFFFFF1F -> alpha 31/255 ≈ 12%) over black.
        let mut chip = Node::new("Glass Chip", 10.0, 10.0);
        chip.fill = "#FFFFFF1F".into();
        chip.stroke = Some(crate::scene::StrokeSpec {
            color: "#FFFFFF59".into(),
            width: 4.0,
        });
        chip.d = "M0 0H80V80H0Z".into();
        s.add(chip);

        let img = raster(&s, &p, 1.0, false, 1.0, true).unwrap();
        let center = img.get_pixel(50, 50).0;
        assert!(
            center[0] >= 25 && center[0] <= 40 && center[1] == center[0] && center[2] == center[0],
            "expected translucent white (#FFFFFF1F) over black ~31, got {center:?}"
        );
        let edge = img.get_pixel(10, 50).0;
        assert!(
            edge[0] >= 75 && edge[0] <= 120,
            "expected translucent white stroke (#FFFFFF59) over black ~89, got {edge:?}"
        );
    }

    #[test]
    fn vectors_export_visible_shadows_only() {
        let p = crate::pack::editorial_warm();
        let mut s = Scene::default();
        let mut n = Node::new("Rectangle", 0., 0.);
        n.d = "M0 0H80V60H0Z".into();
        n.fill = "#FFFFFF".into();
        n.shadow = Some(crate::scene::ShadowSpec {x:-3.,y:7.,blur:6.,spread:0.,color:"#1374AB80".into(),opacity:0.5});
        let id = s.add(n);
        let b = Rect::new(-20.,-20.,110.,110.);
        let svg = s.svg_in(&p.palette,b);
        assert!(svg.contains("#1374ab") && svg.contains("stroke-linejoin") && svg.contains("M-3,7"), "{svg}");
        let pdf = String::from_utf8(crate::pdf::render(&s,&p,b)).unwrap();
        assert!(pdf.contains("0.074510 0.454902 0.670588") && pdf.contains("/GA0 gs"));
        s.nodes[id].hidden = true;
        assert!(!s.svg_in(&p.palette,b).contains("#1374ab"));
        assert!(!String::from_utf8(crate::pdf::render(&s,&p,b)).unwrap().contains("/GA0 gs"));
    }

    #[test]
    fn hollow_and_rotated_shadows_skip_rect_blur() {
        let p = crate::pack::editorial_warm();
        let mut n = Node::new("Rectangle", 0., 0.);
        n.d = "M0 0H80V60H0Z".into();
        assert!(crate::gpu::can_blur_rect(&n,0.,false));
        n.rotation_deg = 30.;
        assert!(!crate::gpu::can_blur_rect(&n,0.,false));
        n.rotation_deg = 0.;
        n.fill = "#FFFFFF00".into();
        assert_eq!(shadow_ink(&n,&p,false),None);
        n.stroke = Some(crate::scene::StrokeSpec {color:"ink".into(),width:4.});
        let width = shadow_ink(&n,&p,false).unwrap();
        assert!(!crate::gpu::can_blur_rect(&n,width,false));
        for blur in [0., 8.] {
            let sh = crate::scene::ShadowSpec {x:0.,y:0.,blur,spread:1.,color:"ink".into(),opacity:0.5};
            let mut widths = Vec::new();
            shadow_passes(&sh,0.5,width,|w,_| widths.push(w));
            assert!(!widths.is_empty() && widths.iter().all(|w| *w >= 6.));
            shadow_passes(&sh,0.,width,|_,_|panic!("invisible shadow emitted ink"));
        }
    }

    #[test]
    fn stroke_frame_shadow_has_a_hollow_center() {
        use kurbo::Shape as _;
        let p = crate::pack::editorial_warm();
        let mut scene = Scene::default();
        let mut frame = Node::new("Frame",0.,0.);
        frame.fill = "none".into();
        frame.d = "M0 0H100V100H0Z".into();
        frame.shadow = Some(crate::scene::ShadowSpec {x:2.,y:2.,blur:0.,spread:0.,color:"ink".into(),opacity:1.});
        let id = scene.add(frame);
        let mut ring = Node::new("Rectangle",10.,10.);
        ring.d = "M0 0H80V80H0Z".into();
        ring.fill = "none".into();
        ring.parent = Some(id);
        ring.stroke = Some(crate::scene::StrokeSpec {color:"ink".into(),width:4.});
        scene.add(ring);
        let path = frame_shadow(&scene,id,&p).unwrap();
        assert!(path.contains((10.,50.).into()));
        assert!(!path.contains((50.,50.).into()));
    }

    #[test]
    fn empty_frame_shadow_uses_visible_art_only() {
        let mut s = Scene::default();
        let p = crate::pack::editorial_warm();
        let mut frame = Node::new("Frame",0.,0.);
        frame.d = "M0 0H500V500H0Z".into();
        frame.fill = "none".into();
        frame.shadow = Some(crate::scene::ShadowSpec { x:1.,y:2.,blur:8.,spread:0.,color:"#000000".into(),opacity:0.5 });
        let id = s.add(frame);
        let mut art = Node::new("Triangle",10.,12.);
        art.fill = "ink".into();
        art.d = "M0 0H40L20 30Z".into();
        art.parent = Some(id);
        let k = s.add(art);
        assert_eq!(frame_shadow(&s,id,&p).unwrap(),s.nodes[k].path());
        s.nodes[k].hidden=true;
        assert!(frame_shadow(&s,id,&p).unwrap().is_empty());
        s.nodes[id].fill="surface".into();
        assert!(frame_shadow(&s,id,&p).is_none());
    }

    #[test]
    fn scale_2_large_shadowed_clipped_frame_never_exports_blank() {
        let p = crate::pack::editorial_warm();
        let mut s = Scene::default();
        let mut root = Node::new("Frame", 0.0, 0.0);
        root.fill = "bg".into();
        root.d = "M0 0H1440V810H0Z".into();
        let rid = s.add(root);

        let mut app = Node::new("Frame", 48.0, 40.0);
        app.parent = Some(rid);
        app.fill = "surface".into();
        app.d = "M0 0H1344V730H0Z".into();
        app.corner_radius = Some(16.0);
        app.clip_content = true;
        app.shadow = Some(crate::scene::ShadowSpec {
            x: 0.0,
            y: 16.0,
            blur: 36.0,
            spread: 0.0,
            color: "#000000".into(),
            opacity: 0.28,
        });
        let aid = s.add(app);

        let mut card = Node::new("Rectangle", 96.0, 96.0);
        card.parent = Some(aid);
        card.fill = "accent".into();
        card.d = "M0 0H420V180H0Z".into();
        s.add(card);

        let (bytes, _) = png_bytes_with_fallback(&s, &p, 2.0, false, true).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap().to_rgba8();
        assert_eq!(decoded.dimensions(), (2880, 1620));
        assert!(
            !is_unexpectedly_blank(&s, &decoded, false),
            "2x export of large clipped shadowed frame must never be blank"
        );
        // Center of accent card at (96+210, 96+90) * 2 = (612, 372) must be opaque.
        assert_eq!(decoded.get_pixel(612, 372).0[3], 255);
    }
}

#[cfg(test)]
pub(crate) fn tokens(p: &StylePack) -> Result<Vec<u8>, String> {
    use serde_json::{Value, json};
    let mut root = json!({});
    for (name, role) in [
        ("bg", "surface-canvas"),
        ("surface", "surface-raised"),
        ("ink", "text-primary"),
        ("muted", "text-muted"),
        ("accent", "action-primary"),
        ("on_accent", "text-on-action"),
        ("danger", "status-danger"),
        ("border", "border-default"),
    ] {
        let value = p.palette.get(name).unwrap();
        let rgb = parse_hex(value).ok_or("Invalid color token")?;
        root["primitive"][name] = json!({"$type":"color","$value":{"colorSpace":"srgb","components":rgb.map(|v|v as f64/255.),"alpha":1,"hex":value}});
        root["semantic"][role] = json!({"$type":"color","$value":format!("{{primitive.{name}}}")});
        root["component"]["mark"][name] =
            json!({"$type":"color","$value":format!("{{semantic.{role}}}")});
    }
    for (name, value) in [
        ("stiffness", &p.motion.spring_stiffness),
        ("damping", &p.motion.spring_damping),
    ] {
        root["motion"][name] = json!({"$type":"number","$value":value});
    }
    root["shader"]["tint"] = json!({"$type":"color","$value":"{semantic.action-primary}"});
    root["lighting"]["world"] = json!({"$type":"color","$value":"{semantic.surface-canvas}"});
    let data: Value = root;
    serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())
}

#[cfg(test)]
#[test]
fn style_colors_cannot_add_code_to_svg_or_tsx() {
    let mut p = crate::pack::editorial_warm();
    let evil = "#fff\"/><script>alert(1)</script>\"}{alert(1)}";
    p.palette.bg = evil.into();
    p.palette.accent = evil.into();
    let mut s = Scene::default();
    let mut n = crate::scene::Node::new("Square", 0., 0.);
    n.fill = "accent".into();
    s.add(n);
    let tsx = component(&s, &p, Rect::new(0., 0., 10., 10.));
    assert!(!tsx.contains("alert"), "{tsx}");
    let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([9, 9, 9, 255]));
    let svg = ascii_svg(&img, 16, AsciiStyle::Classic, Some(evil));
    assert!(!svg.contains("script"), "{svg}");

    // Real colours stay as written.
    p.palette.accent = "#1374AB80".into();
    assert!(component(&s, &p, Rect::new(0., 0., 10., 10.)).contains("#1374AB80"));
    assert!(ascii_svg(&img, 16, AsciiStyle::Classic, Some("#112233")).contains("fill=\"#112233\""));
}
