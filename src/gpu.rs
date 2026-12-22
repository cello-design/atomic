//! Vello renders the mask at export resolution. A compute shader generates the layer's material
//! on the same device, so no flattened screen capture or CPU approximation enters the export.
use crate::{
    finish,
    output::{mix, size},
    pack::StylePack,
    scene::{Node, Scene},
};
use image::RgbaImage;
use kurbo::{Affine, Rect};
use vello::peniko::{Color, Fill, ImageBrush, ImageData, Mix};
use wgpu::{
    util::{BufferInitDescriptor, DeviceExt},
    *,
};

pub(crate) fn can_blur_rect(n: &Node, width: f64, silhouette: bool) -> bool {
    width == 0. && !silhouette && n.rotation_deg == 0. && n.supports_corner_radius()
}

pub(crate) const COMPUTE: &str = r#"
struct Env {
    rgb_mode:vec4<f32>,
    phase:vec4<f32>,
    layout0:vec4<f32>,
    layout1:vec4<f32>,
    layout2:vec4<f32>,
    stack:vec4<f32>,
    grad_meta:vec4<f32>,
    grad_stops:array<vec4<f32>, 4>,
}
@group(0) @binding(4) var palette:texture_2d<f32>;
@group(0) @binding(5) var noise_map:texture_2d<f32>;
fn atomic_stop(id:u32)->vec3<f32>{return textureLoad(palette,vec2<i32>(i32(min(15u,id)),0),0).rgb;}
fn atomic_field(uv:vec2<f32>)->vec3<f32>{return textureSampleLevel(normalmap,lin,uv,0.).rgb;}
fn atomic_noise(uv:vec2<f32>)->f32{return textureSampleLevel(noise_map,lin,fract(uv),0.).r;}
@group(0) @binding(0) var normalmap:texture_2d<f32>;
@group(0) @binding(1) var lin:sampler;
@group(0) @binding(2) var output:texture_storage_2d<rgba8unorm,write>;
@group(0) @binding(3) var<uniform> env:Env;
fn atomic_eval_base(uv:vec2<f32>)->vec3<f32>{
    if(env.grad_meta.x<0.5){return env.rgb_mode.rgb;}
    var t:f32=0.0;
    if(env.grad_meta.y>0.5){
        t=clamp(length((uv-vec2<f32>(0.5))*2.0),0.0,1.0);
    }else{
        let dir=vec2<f32>(sin(env.grad_meta.z),-cos(env.grad_meta.z));
        t=clamp(dot(uv-vec2<f32>(0.5),dir)+0.5,0.0,1.0);
    }
    let count=u32(clamp(env.grad_meta.w,2.0,4.0));
    var col=env.grad_stops[0].rgb;
    var prev_o=env.grad_stops[0].a;
    for(var i:u32=1u;i<count;i=i+1u){
        let next_o=env.grad_stops[i].a;
        let span=max(0.0001,next_o-prev_o);
        let f=clamp((t-prev_o)/span,0.0,1.0);
        col=mix(col,env.grad_stops[i].rgb,f);
        prev_o=next_o;
    }
    return col;
}
@compute @workgroup_size(8,8,1)
fn surface(@builtin(global_invocation_id) gid:vec3<u32>){
    let dims=textureDimensions(output);
    if(any(gid.xy>=dims)){return;}
    let uv=(vec2<f32>(gid.xy)+vec2<f32>(0.5))/vec2<f32>(dims);
    let field=textureSampleLevel(normalmap,lin,uv,0.).rgb;
    let base_rgb=atomic_eval_base(uv);
    let color=atomic_shade(uv,field,base_rgb,env.rgb_mode.a,env.phase.x,env.phase.y,env.layout0,env.layout1,env.layout2.xy,env.phase.z,env.phase.w,env.layout2.z,env.layout2.w,env.stack);
    textureStore(output,vec2<i32>(gid.xy),vec4<f32>(color,1.));
}
"#;
pub struct Studio {
    device: Device,
    queue: Queue,
    renderer: vello::Renderer,
    programs: [Option<ComputePipeline>; finish::SLOTS],
    custom: std::collections::VecDeque<(String, ComputePipeline)>,
    sampler: Sampler,
    noise_view: TextureView,
}

static SHARED_STUDIO: std::sync::OnceLock<std::sync::Mutex<Option<Studio>>> =
    std::sync::OnceLock::new();

/// Immediately drops the cached process-wide [`Studio`] so all `wgpu::Device`,
/// `vello::Renderer`, cached compute pipelines, and GPU textures/buffers are freed back
/// to the OS/GPU driver (for example when entering sleep/low-power mode or after idle).
#[allow(dead_code)]
pub fn release_cached_studio() {
    if let Some(mutex) = SHARED_STUDIO.get() {
        let mut guard = mutex
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *guard = None;
    }
}

/// Runs `f` against a process-wide cached [`Studio`], avoiding cold `wgpu::Device` +
/// `vello::Renderer` + WGSL pipeline creation on every render. If a cached studio fails
/// (for example after a GPU device-lost event), the slot is cleared and retried once with
/// a freshly initialized [`Studio`].
pub fn with_studio<T>(mut f: impl FnMut(&mut Studio) -> Result<T, String>) -> Result<T, String> {
    let mutex = SHARED_STUDIO.get_or_init(|| std::sync::Mutex::new(None));
    let mut guard = mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let was_cached = guard.is_some();
    if guard.is_none() {
        *guard = Some(Studio::new()?);
    }
    match f(guard.as_mut().expect("studio initialized")) {
        Ok(val) => Ok(val),
        Err(first_err) if was_cached => {
            *guard = None;
            let mut fresh = Studio::new().map_err(|_| first_err)?;
            let res = f(&mut fresh);
            if res.is_ok() {
                *guard = Some(fresh);
            }
            res
        }
        Err(err) => {
            *guard = None;
            Err(err)
        }
    }
}
impl Studio {
    pub fn new() -> Result<Self, String> {
        let mut ctx = vello::util::RenderContext::new();
        let i = pollster::block_on(ctx.device(None)).ok_or("No GPU available")?;
        let gpu = ctx.devices.swap_remove(i);
        let info = gpu.adapter().get_info();
        eprintln!("Atomic render using {} {:?}", info.name, info.backend);
        if info.device_type == DeviceType::Cpu {
            return Err("A hardware GPU is required".into());
        }
        let device = gpu.device;
        let queue = gpu.queue;
        let renderer = vello::Renderer::new(
            &device,
            vello::RendererOptions {
                antialiasing_support: vello::AaSupport::area_only(),
                ..Default::default()
            },
        )
        .map_err(|e| e.to_string())?;
        let sampler = device.create_sampler(&SamplerDescriptor {
            label: Some("Linear relief"),
            min_filter: FilterMode::Linear,
            mag_filter: FilterMode::Linear,
            ..Default::default()
        });
        let noise_tex = device.create_texture(&TextureDescriptor {
            label: Some("Atomic noise"),
            size: Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            noise_tex.as_image_copy(),
            finish::noise(),
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(256),
                rows_per_image: None,
            },
            noise_tex.size(),
        );
        let noise_view = noise_tex.create_view(&Default::default());
        Ok(Self {
            device,
            queue,
            renderer,
            programs: std::array::from_fn(|_| None),
            custom: Default::default(),
            sampler,
            noise_view,
        })
    }
    fn texture(&self, w: u32, h: u32, usage: TextureUsages) -> Texture {
        self.device.create_texture(&TextureDescriptor {
            label: Some("Atomic texture"),
            size: Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba8Unorm,
            usage,
            view_formats: &[],
        })
    }
    fn brush(
        &mut self,
        n: &Node,
        p: &StylePack,
        color: [u8; 3],
        scale: f64,
        time: f32,
    ) -> Result<(ImageData, Affine), String> {
        let limits = self.device.limits();
        let max_dim = limits.max_texture_dimension_2d;
        if max_dim < 256 {
            return Err(format!(
                "GPU max texture dimension ({max_dim}) is below minimum required (256)"
            ));
        }
        let max_brush_dim = max_dim.min(2048);
        let b = n.bounds();
        let raw_w = if scale.is_finite() { scale * b.width() } else { 8.0 };
        let raw_h = if scale.is_finite() { scale * b.height() } else { 8.0 };
        let w = if raw_w.is_finite() {
            raw_w.ceil().clamp(8.0, max_brush_dim as f64) as u32
        } else {
            8
        };
        let h = if raw_h.is_finite() {
            raw_h.ceil().clamp(8.0, max_brush_dim as f64) as u32
        } else {
            8
        };

        let validation_scope = self.device.push_error_scope(ErrorFilter::Validation);

        let compile = |device: &Device, src: &str| {
            let shader = device.create_shader_module(ShaderModuleDescriptor {
                label: Some("Atomic layer material"),
                source: ShaderSource::Wgsl(src.into()),
            });
            device.create_compute_pipeline(&ComputePipelineDescriptor {
                label: Some("Atomic layer material"),
                layout: None,
                module: &shader,
                entry_point: Some("surface"),
                compilation_options: Default::default(),
                cache: None,
            })
        };
        let program = if let Some(m) = &n.material {
            let entry = if let Some(i) = self.custom.iter().position(|(key, _)| key == m.digest()) {
                self.custom.remove(i).unwrap()
            } else {
                if self.custom.len() >= 16 {
                    self.custom.pop_back();
                }
                (m.digest().to_owned(), compile(&self.device, m.compute()))
            };
            self.custom.push_front(entry);
            &self.custom[0].1
        } else {
            self.programs[n.finish.slot()]
                .get_or_insert_with(|| compile(&self.device, &finish::source(n.finish, COMPUTE)));
            self.programs[n.finish.slot()].as_ref().unwrap()
        };
        let lut_bytes = finish::palette_rgba16f(finish::palette_for(n, p));
        let lut = self.device.create_texture(&TextureDescriptor {
            label: Some("Atomic palette 16 × 1"),
            size: Extent3d {
                width: 16,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: TextureDimension::D2,
            format: TextureFormat::Rgba16Float,
            usage: TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            lut.as_image_copy(),
            &lut_bytes,
            TexelCopyBufferLayout::default(),
            lut.size(),
        );
        let relief = finish::relief(n);
        let mask = self.texture(
            256,
            256,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        self.queue.write_texture(
            mask.as_image_copy(),
            &relief.bytes,
            TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(1024),
                rows_per_image: None,
            },
            mask.size(),
        );
        let result = self.texture(
            w,
            h,
            TextureUsages::COPY_SRC | TextureUsages::STORAGE_BINDING,
        );
        let [r, g, b0] = color.map(|v| v as f32 / 255.);
        let q = finish::params(n, p);
        let safe_time = if time.is_finite() { time } else { 0.0 };
        let mut grad_meta = [0.0f32; 4];
        let mut grad_stops = [[r, g, b0, 0.0f32]; 4];
        if let Some(ramp) = &n.gradient
            && ramp.stops.len() >= 2
        {
            let count = ramp.stops.len().min(4);
            let deg = if ramp.degrees.is_finite() {
                (ramp.degrees as f32).to_radians()
            } else {
                0.0
            };
            grad_meta = [
                1.0,
                if ramp.radial { 1.0 } else { 0.0 },
                deg,
                count as f32,
            ];
            for (i, st) in ramp.stops.iter().take(4).enumerate() {
                let srgb = crate::pack::parse_hex(
                    p.palette.get(&st.color).unwrap_or(&st.color),
                )
                .unwrap_or(color)
                .map(|v| v as f32 / 255.);
                let off = if st.offset.is_finite() {
                    (st.offset as f32).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                grad_stops[i] = [srgb[0], srgb[1], srgb[2], off];
            }
        }
        let values = [
            r,
            g,
            b0,
            q[0],
            q[1] + safe_time * q[2],
            q[3],
            q[14],
            q[15],
            q[4],
            q[5],
            q[6],
            q[7],
            q[8],
            q[9],
            q[10],
            q[11],
            q[12],
            q[13],
            q[16],
            q[17],
            q[18],
            q[19],
            q[20],
            q[21],
            grad_meta[0],
            grad_meta[1],
            grad_meta[2],
            grad_meta[3],
            grad_stops[0][0], grad_stops[0][1], grad_stops[0][2], grad_stops[0][3],
            grad_stops[1][0], grad_stops[1][1], grad_stops[1][2], grad_stops[1][3],
            grad_stops[2][0], grad_stops[2][1], grad_stops[2][2], grad_stops[2][3],
            grad_stops[3][0], grad_stops[3][1], grad_stops[3][2], grad_stops[3][3],
        ];
        let bytes: Vec<u8> = values
            .into_iter()
            .map(|v| if v.is_finite() { v } else { 0.0 })
            .flat_map(f32::to_le_bytes)
            .collect();
        let uniforms = self.device.create_buffer_init(&BufferInitDescriptor {
            label: Some("Finish uniforms"),
            contents: &bytes,
            usage: BufferUsages::UNIFORM,
        });
        let group = self.device.create_bind_group(&BindGroupDescriptor {
            label: None,
            layout: &program.get_bind_group_layout(0),
            entries: &[
                BindGroupEntry {
                    binding: 0,
                    resource: BindingResource::TextureView(&mask.create_view(&Default::default())),
                },
                BindGroupEntry {
                    binding: 1,
                    resource: BindingResource::Sampler(&self.sampler),
                },
                BindGroupEntry {
                    binding: 2,
                    resource: BindingResource::TextureView(
                        &result.create_view(&Default::default()),
                    ),
                },
                BindGroupEntry {
                    binding: 3,
                    resource: uniforms.as_entire_binding(),
                },
                BindGroupEntry {
                    binding: 4,
                    resource: BindingResource::TextureView(&lut.create_view(&Default::default())),
                },
                BindGroupEntry {
                    binding: 5,
                    resource: BindingResource::TextureView(&self.noise_view),
                },
            ],
        });
        let mut cmds = self.device.create_command_encoder(&Default::default());
        {
            let mut pass = cmds.begin_compute_pass(&ComputePassDescriptor::default());
            pass.set_pipeline(program);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }
        self.queue.submit([cmds.finish()]);
        if let Some(err) = pollster::block_on(validation_scope.pop()) {
            return Err(format!("GPU material validation failed: {err}"));
        }
        let mat = Affine::translate((b.x0, b.y0))
            * Affine::scale_non_uniform(b.width() / w as f64, b.height() / h as f64);
        Ok((self.renderer.register_texture(result), mat))
    }
    pub fn render(
        &mut self,
        s: &Scene,
        p: &StylePack,
        scale: f64,
        clear: bool,
        progress: f64,
        opaque: bool,
        time: f32,
    ) -> Result<RgbaImage, String> {
        s.validate()?;
        let (width, height, t) = size(s, scale)?;
        let limits = self.device.limits();
        let max_dim = limits.max_texture_dimension_2d;
        if width == 0 || height == 0 || width > max_dim || height > max_dim {
            return Err(format!(
                "Render dimensions {width}×{height} exceed GPU max texture dimension ({max_dim})"
            ));
        }
        let stride_u64 = (width as u64).saturating_mul(4).next_multiple_of(256);
        if stride_u64.saturating_mul(height as u64) > limits.max_buffer_size {
            return Err("Render readback buffer exceeds GPU max_buffer_size".into());
        }
        let mut scene = vello::Scene::new();
        let clip = Rect::new(0., 0., width as f64, height as f64);
        let mut registered = vec![];
        let masks = s.active_masks_map();
        let ancestors = s.ancestor_index();
        for &id in &s.order {
            let n = &s.nodes[id];
            if n.hidden || (clear && n.is_frame() && n.parent.is_none()) {
                continue;
            }
            let opacity = n.opacity.clamp(0.0, 1.0) as f32;
            if opacity <= 0.0 {
                continue;
            }
            let c = n.bounds().center().to_vec2();
            let transform = if n.is_frame() {
                t
            } else {
                t * Affine::translate(c) * Affine::scale(progress) * Affine::translate(-c)
            };
            // Push ancestor clip_content layers (nested frames supported) + sibling vector clipping mask.
            if ancestors.ancestor_hidden(id) {
                continue;
            }
            let mut clips = Vec::new();
            if let Some(&mask_id) = masks.get(&id)
                && let Some(mnode) = s.nodes.get(mask_id)
            {
                clips.push(mnode.path());
            }
            clips.extend(ancestors.clips(id).map(|pid| s.nodes[pid].path()));
            for cp in clips.iter().rev() {
                scene.push_clip_layer(Fill::NonZero, t, cp);
            }
            let [cr, cg, cb, ca] = crate::output::rgba(&n.fill, p, [0, 0, 0, 255]);
            let color = [cr, cg, cb];
            let fill_alpha_factor = f64::from(ca) / 255.0;
            let need_layer = mix(n) != Mix::Normal || (opacity - 1.0).abs() > 1e-4;
            if need_layer {
                scene.push_layer(Fill::NonZero, mix(n), opacity, Affine::IDENTITY, &clip);
            }
            let path = n.path();
            let stroke_path = n.trimmed_path();
            // GPU Drop Shadow & Outer Glow effects behind layer.
            let silhouette = crate::output::frame_shadow(s,id,p);
            let draw_drop = |scene: &mut vello::Scene, sh: &crate::scene::ShadowSpec, mult: f64| {
                let Some(width) = crate::output::shadow_ink(n,p,silhouette.is_some()) else { return; };
                let path = if width > 0. { &stroke_path } else { silhouette.as_ref().unwrap_or(&path) };
                if path.is_empty() { return; }
                let [sr, sg, sb, salpha] = crate::output::rgba(&sh.color, p, [0, 0, 0, 255]);
                let eff_op = (sh.opacity * mult * (f64::from(salpha) / 255.0)).clamp(0.0, 1.0);
                let sa = (eff_op * 255.0).round() as u8;
                if sa == 0 {
                    return;
                }
                let t_sh = transform * Affine::translate((sh.x, sh.y));
                let std_dev = (sh.blur * 0.5).max(0.0);
                let is_centered_glow = sh.x.abs() < 1.0 && sh.y.abs() < 1.0 && sh.blur >= 6.0;
                if std_dev > 0.25 {
                    let b_rect = n.bounds();
                    // Guard against Vello's per-tile GPU blur overflow on huge high-DPI frames
                    // (e.g. 1344x730 clipped frame with blur 24-44 at scale 2 -> 2880x1620):
                    // route oversized shadow rects through the bounded 6-shell Gaussian halo.
                    let huge_blurred_rect = (b_rect.width() * scale > 1400.0
                        || b_rect.height() * scale > 1000.0)
                        && (std_dev * scale > 14.0);
                    if can_blur_rect(n,width,silhouette.is_some()) && !huge_blurred_rect {
                        let rect = b_rect.inflate(sh.spread, sh.spread);
                        let radius = (n.corner_radius.unwrap_or(0.0) + sh.spread.max(0.0)).max(0.0);
                        // For centered outer glows (like neon/cobalt prompt halos), layer a wide
                        // atmospheric bloom behind the primary blur + crisp tight inner rim for
                        // smooth 3-tier Figma-grade diffusion on dark surfaces.
                        if is_centered_glow {
                            let wide_a = (eff_op * 0.26 * 255.0).round().clamp(1.0, 255.0) as u8;
                            let wide_dev = (std_dev * 1.55).min(64.0);
                            scene.draw_blurred_rounded_rect(
                                t_sh,
                                rect,
                                Color::from_rgba8(sr, sg, sb, wide_a),
                                radius,
                                wide_dev,
                            );
                        }
                        scene.draw_blurred_rounded_rect(
                            t_sh,
                            rect,
                            Color::from_rgba8(sr, sg, sb, sa),
                            radius,
                            std_dev,
                        );
                        if is_centered_glow {
                            let tight_a = (eff_op * 0.58 * 255.0).round().clamp(1.0, 255.0) as u8;
                            let tight_dev = (std_dev * 0.36).max(1.2);
                            scene.draw_blurred_rounded_rect(
                                t_sh,
                                rect,
                                Color::from_rgba8(sr, sg, sb, tight_a),
                                radius,
                                tight_dev,
                            );
                        }
                        return;
                    }
                }
                crate::output::shadow_passes(sh,eff_op,width,|w,a| {
                    let ink = Color::from_rgba8(sr,sg,sb,a);
                    if w > 0. {
                        scene.stroke(&kurbo::Stroke::new(w).with_caps(kurbo::Cap::Round)
                            .with_join(kurbo::Join::Round),t_sh,ink,None,path);
                    } else {
                        scene.fill(Fill::NonZero,t_sh,ink,None,path);
                    }
                });
            };
            if !n.effects.is_empty() {
                for ef in n.effects.iter().filter(|e| e.visible && e.opacity > 0.001) {
                    if let crate::scene::EffectKind::DropShadow(sh) = &ef.kind {
                        draw_drop(&mut scene, sh, ef.opacity);
                    }
                }
            } else if let Some(sh) = &n.shadow {
                draw_drop(&mut scene, sh, 1.0);
            }
            let layer_blur_radius: f64 = n
                .effects
                .iter()
                .filter(|e| e.visible && e.opacity > 0.001)
                .filter_map(|e| match &e.kind {
                    crate::scene::EffectKind::Blur { radius } if *radius > 0.5 => {
                        Some(*radius * e.opacity.clamp(0.0, 1.0))
                    }
                    _ => None,
                })
                .fold(0.0_f64, f64::max);
            let draw_image_fill =
                |scene: &mut vello::Scene, rel: &str, sub_alpha: f32, bounds: Rect| {
                    if let Some(root) = &s.root
                        && let Ok(rgba) = crate::image_asset::load_rgba_cached(root, rel)
                    {
                        let (iw, ih) = rgba.dimensions();
                        let img = ImageData {
                            data: vello::peniko::Blob::from(rgba.as_raw().clone()),
                            format: vello::peniko::ImageFormat::Rgba8,
                            alpha_type: vello::peniko::ImageAlphaType::Alpha,
                            width: iw,
                            height: ih,
                        };
                        let cover = crate::image_asset::cover_transform(iw as f64, ih as f64, bounds);
                        scene.fill(
                            Fill::NonZero,
                            transform,
                            &ImageBrush::new(img).with_alpha(sub_alpha.clamp(0.0, 1.0)),
                            Some(cover),
                            &path,
                        );
                    }
                };
            let draw_mesh_fill = |scene: &mut vello::Scene,
                                  mesh: &crate::mesh::MeshGradient,
                                  sub_alpha: f32,
                                  blend: crate::scene::ShaderBlend,
                                  bounds: Rect| {
                let (data, mat) = crate::output::mesh_image(mesh, p, bounds, scale);
                let brush = ImageBrush::new(data).with_alpha(sub_alpha.clamp(0.0, 1.0));
                let layered = blend != crate::scene::ShaderBlend::Normal;
                if layered {
                    scene.push_layer(
                        Fill::NonZero,
                        crate::output::shader_mix(blend),
                        1.0,
                        transform,
                        &path,
                    );
                }
                scene.fill(Fill::NonZero, transform, &brush, Some(mat), &path);
                if layered {
                    scene.pop_layer();
                }
            };
            if layer_blur_radius > 0.5 && !n.shaded() && n.active_image_fill().is_none() && n.supports_corner_radius() {
                // Native GPU Gaussian Layer Blur for rect/frame/rounded shapes.
                let std_dev = (layer_blur_radius * 0.5).max(0.5);
                let fill_op = if !n.fills.is_empty() {
                    n.fills
                        .iter()
                        .rev()
                        .find(|l| l.visible && l.opacity > 0.001)
                        .map(|l| l.opacity.clamp(0.0, 1.0))
                        .unwrap_or(0.0)
                } else if !crate::scene::is_no_fill(&n.fill) {
                    fill_alpha_factor
                } else {
                    0.0
                };
                let ba = (fill_op * 255.0).round() as u8;
                if ba > 0 {
                    scene.draw_blurred_rounded_rect(
                        transform,
                        n.bounds(),
                        Color::from_rgba8(color[0], color[1], color[2], ba),
                        n.corner_radius.unwrap_or(0.0),
                        std_dev,
                    );
                }
            } else if n.shaded() && n.active_image_fill().is_none() {
                // Composable Surface Stack: GPU shader computes Fill -> Gradient -> Masked/Blended Shader!
                let (image, mat) = match self.brush(n, p, color, scale, time) {
                    Ok(v) => v,
                    Err(err) => {
                        for handle in registered {
                            self.renderer.unregister_texture(handle);
                        }
                        return Err(err);
                    }
                };
                scene.fill(
                    Fill::NonZero,
                    transform,
                    &ImageBrush::new(image.clone()),
                    Some(mat),
                    &path,
                );
                registered.push(image);
            } else if !n.fills.is_empty() {
                let bounds = n.bounds();
                for fl in n.fills.iter().filter(|l| l.visible && l.opacity > 0.001) {
                    let sub_op = fl.opacity.clamp(0.0, 1.0);
                    match &fl.kind {
                        crate::scene::FillKind::Solid { color: fc } if !crate::scene::is_no_fill(fc) => {
                            let [fr, fg, fb, falpha] = crate::output::rgba(fc, p, [cr, cg, cb, ca]);
                            let eff_fa = (sub_op * (f64::from(falpha) / 255.0) * 255.0).round() as u8;
                            if eff_fa > 0 {
                                scene.fill(
                                    Fill::NonZero,
                                    transform,
                                    Color::from_rgba8(fr, fg, fb, eff_fa),
                                    None,
                                    &path,
                                );
                            }
                        }
                        crate::scene::FillKind::Gradient { ramp } => {
                            scene.fill(
                                Fill::NonZero,
                                transform,
                                &ramp.raster_paint_alpha(&p.palette, bounds, sub_op as f32),
                                None,
                                &path,
                            );
                        }
                        crate::scene::FillKind::Image { asset } => {
                            draw_image_fill(&mut scene, asset, sub_op as f32, bounds);
                        }
                        crate::scene::FillKind::Mesh { mesh } => {
                            draw_mesh_fill(&mut scene, mesh, sub_op as f32, fl.blend, bounds);
                        }
                        _ => {}
                    }
                }
            } else if let Some((rel, img_op)) = n.active_image_fill() {
                let bounds = n.bounds();
                if n.is_frame() && !crate::scene::is_no_fill(&n.fill) && ca > 0 {
                    scene.fill(
                        Fill::NonZero,
                        transform,
                        Color::from_rgba8(color[0], color[1], color[2], ca),
                        None,
                        &path,
                    );
                }
                if let Some(g) = &n.gradient {
                    scene.fill(
                        Fill::NonZero,
                        transform,
                        &g.raster_paint(&p.palette, bounds),
                        None,
                        &path,
                    );
                }
                draw_image_fill(&mut scene, rel, img_op as f32, bounds);
            } else if let Some(mesh) = &n.mesh {
                draw_mesh_fill(
                    &mut scene,
                    mesh,
                    1.0,
                    crate::scene::ShaderBlend::Normal,
                    n.bounds(),
                );
            } else if let Some(g) = &n.gradient {
                scene.fill(
                    Fill::NonZero,
                    transform,
                    &g.raster_paint(&p.palette, n.bounds()),
                    None,
                    &path,
                );
            } else if !crate::scene::is_no_fill(&n.fill) {
                if layer_blur_radius > 0.5 {
                    let bc = n.bounds().center();
                    let bw = n.bounds().width().max(1.0);
                    let bh = n.bounds().height().max(1.0);
                    for &(expand, weight) in &[(1.8, 0.08), (1.2, 0.14), (0.65, 0.22), (0.2, 0.30)] {
                        let sx = (bw + layer_blur_radius * expand * 2.0) / bw;
                        let sy = (bh + layer_blur_radius * expand * 2.0) / bh;
                        let ha = (weight * fill_alpha_factor * 255.0_f64).round() as u8;
                        if ha > 0 {
                            scene.fill(
                                Fill::NonZero,
                                transform
                                    * Affine::translate((bc.x, bc.y))
                                    * Affine::scale_non_uniform(sx, sy)
                                    * Affine::translate((-bc.x, -bc.y)),
                                Color::from_rgba8(color[0], color[1], color[2], ha),
                                None,
                                &path,
                            );
                        }
                    }
                } else if ca > 0 {
                    scene.fill(
                        Fill::NonZero,
                        transform,
                        Color::from_rgba8(color[0], color[1], color[2], ca),
                        None,
                        &path,
                    );
                }
            }
            if !n.effects.is_empty() {
                for ef in n.effects.iter().filter(|e| e.visible && e.opacity > 0.001) {
                    if let crate::scene::EffectKind::InnerShadow(sh) = &ef.kind {
                        let [sr, sg, sb, salpha] =
                            crate::output::rgba(&sh.color, p, [0, 0, 0, 255]);
                        let sa = ((sh.opacity * ef.opacity * (f64::from(salpha) / 255.0))
                            .clamp(0.0, 1.0)
                            * 255.0)
                            .round() as u8;
                        if sa > 0 && n.supports_corner_radius() {
                            let std_dev = (sh.blur * 0.5).max(0.5);
                            let b = n.bounds();
                            let offset_rect = Rect::new(
                                b.x0 + sh.x,
                                b.y0 + sh.y,
                                b.x1 + sh.x,
                                b.y1 + sh.y,
                            );
                            scene.draw_blurred_rounded_rect_in(
                                &path,
                                transform,
                                offset_rect,
                                Color::from_rgba8(sr, sg, sb, sa),
                                n.corner_radius.unwrap_or(0.0),
                                std_dev,
                                true,
                            );
                        }
                    }
                }
            }
            let has_trim = n.trim_start > 1e-4 || n.trim_end < 1.0 - 1e-4;
            n.visit_visible_strokes(|st_color, st_width, st_opacity, _align| {
                let [sr, sg, sb, salpha] = crate::output::rgba(st_color, p, [255, 255, 255, 255]);
                let eff_st_op = st_opacity * (f64::from(salpha) / 255.0);
                if eff_st_op <= 0.001 {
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
                    let passes = [
                        (2.2, 0.08),
                        (1.55, 0.14),
                        (1.0, 0.22),
                        (0.55, 0.32),
                        (0.15, 0.45),
                    ];
                    for (spread, weight) in passes {
                        let ga = (eff_st_op * weight * 255.0).round().clamp(0.0, 255.0) as u8;
                        if ga > 0 {
                            scene.stroke(
                                &make_stroke(st_width + layer_blur_radius * spread),
                                transform,
                                Color::from_rgba8(sr, sg, sb, ga),
                                None,
                                &stroke_path,
                            );
                        }
                    }
                } else {
                    let sa = (eff_st_op * 255.0).round() as u8;
                    scene.stroke(
                        &make_stroke(st_width),
                        transform,
                        Color::from_rgba8(sr, sg, sb, sa),
                        None,
                        &stroke_path,
                    );
                }
            });
            if need_layer {
                scene.pop_layer();
            }
            for _ in 0..clips.len() {
                scene.pop_layer();
            }
        }
        let [r, g, b] = p.palette.rgb("bg");
        let tex = self.texture(
            width,
            height,
            TextureUsages::STORAGE_BINDING | TextureUsages::COPY_SRC,
        );
        let device = &self.device;
        let queue = &self.queue;
        let rendered = self.renderer.render_to_texture(
            device,
            queue,
            &scene,
            &tex.create_view(&Default::default()),
            &vello::RenderParams {
                base_color: if opaque {
                    Color::from_rgb8(r, g, b)
                } else {
                    Color::TRANSPARENT
                },
                width,
                height,
                antialiasing_method: vello::AaConfig::Area,
            },
        );
        for handle in registered {
            self.renderer.unregister_texture(handle)
        }
        rendered.map_err(|e| e.to_string())?;
        let extent = tex.size();
        let stride = (width * 4).next_multiple_of(256);
        let buf = device.create_buffer(&BufferDescriptor {
            label: None,
            size: stride as u64 * height as u64,
            usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut enc = device.create_command_encoder(&Default::default());
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            TexelCopyBufferInfo {
                buffer: &buf,
                layout: TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
            },
            extent,
        );
        queue.submit([enc.finish()]);
        let (tx, rx) = std::sync::mpsc::channel();
        buf.slice(..).map_async(MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(PollType::Wait {
                submission_index: None,
                timeout: Some(std::time::Duration::from_secs(30)),
            })
            .map_err(|e| e.to_string())?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        let data = buf
            .slice(..)
            .get_mapped_range()
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for row in data.chunks_exact(stride as usize) {
            bytes.extend_from_slice(&row[..width as usize * 4]);
        }
        drop(data);
        buf.unmap();
        // Vello already writes straight alpha. Dividing again would wash out see-through colour.
        RgbaImage::from_raw(width, height, bytes).ok_or("Invalid GPU raster".into())
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn material_source_validates() {
        use crate::finish::Finish;
        let pre = rune::ELEMENT_SHADER_PRELUDE_WGSL;
        for &kind in Finish::COLLECTIONS
            .into_iter()
            .chain([Finish::STUDIO])
            .flatten()
        {
            for code in [
                crate::finish::source(kind, super::COMPUTE),
                format!(
                    "{pre}\n{}",
                    crate::finish::source(kind, crate::finish::RUNE)
                ),
            ] {
                let module = naga::front::wgsl::parse_str(&code)
                    .unwrap_or_else(|err| panic!("{kind:?}: {}", err.emit_to_string(&code)));
                naga::valid::Validator::new(
                    naga::valid::ValidationFlags::all(),
                    naga::valid::Capabilities::empty(),
                )
                .validate(&module)
                .unwrap_or_else(|err| panic!("{kind:?}: {}", err.emit_to_string(&code)));
            }
        }
    }

    #[test]
    #[ignore = "GPU study rendering"]
    fn hood_visual() {
        let path = std::env::var_os("ATOMIC_PLATE");
        let mut scene = crate::scene::Scene::default();
        let mut mark = crate::scene::Node::new("Mount Hood", 0., 0.);
        mark.d = "M0 0H1600V1000H0Z".into();
        mark.finish = crate::finish::Finish::Hood;
        mark.shimmer = true;
        scene.add(mark);
        let pack = crate::identity::observation_palette();
        let mut studio = super::Studio::new().unwrap();
        let art = studio
            .render(&scene, &pack, 1., false, 1., false, 0.)
            .unwrap();
        assert_eq!(art.dimensions(), (1600, 1000));
        if let Some(path) = path {
            art.save(&path).unwrap();
        }
    }

    #[test]
    #[ignore = "native GPU coverage for every catalog finish"]
    fn catalog_visuals() {
        use crate::finish::Finish;
        let pack = crate::brand::style().unwrap();
        let mut gpu = super::Studio::new().unwrap();
        let root = std::env::var_os("ATOMIC_PROOFS").map(std::path::PathBuf::from);
        if let Some(p) = &root {
            std::fs::create_dir_all(p).unwrap();
        }
        let mut seen = std::collections::HashSet::new();
        // The Studio shortcuts repeat catalog finishes. Only Flat is not in a collection.
        for (family, kinds) in Finish::COLLECTIONS
            .iter()
            .copied()
            .chain([&[Finish::Flat][..]])
            .enumerate()
        {
            let mut scene = crate::scene::Scene::default();
            for (i, &finish) in kinds.iter().enumerate() {
                assert_eq!(Finish::parse(finish.name()), Some(finish));
                let mut n =
                    crate::scene::Node::new("Tile", ((i % 5) * 208) as f64, ((i / 5) * 208) as f64);
                n.d = "M0 0H196V196H0Z".into();
                n.finish = finish;
                n.shimmer = !finish.flat();
                n.fill = "accent".into();
                scene.add(n);
            }
            let image = gpu
                .render(&scene, &pack, 1., false, 1., false, 0.72)
                .unwrap();
            assert_eq!(image.width(), ((kinds.len().min(5) - 1) * 208 + 196) as u32);
            for (i, f) in kinds.iter().enumerate() {
                let (x, y) = (((i % 5) * 208) as u32, ((i / 5) * 208) as u32);
                let data = image::imageops::crop_imm(&image, x + 4, y + 4, 188, 188).to_image();
                assert!(data.pixels().all(|p| p[3] > 250), "{f:?} has a hole");
                assert!(seen.insert(data.into_raw()), "duplicate finish {f:?}");
            }
            if let Some(p) = &root {
                image
                    .save(p.join(format!("finishes-{family}.png")))
                    .unwrap();
            }
        }
        assert_eq!(seen.len(), Finish::COLLECTIONS.iter().map(|c| c.len()).sum::<usize>() + 1);
    }

    #[test]
    #[ignore = "native GPU coverage for every catalog finish"]
    fn only_shaders_that_say_so_change_over_time() {
        use crate::finish::Finish;
        let mut gpu = super::Studio::new().unwrap();
        let pack = crate::pack::editorial_warm();
        let mut wrong = Vec::new();
        for &finish in Finish::COLLECTIONS.iter().copied().flatten() {
            let mut scene = crate::scene::Scene::default();
            let mut n = crate::scene::Node::new("Tile", 0., 0.);
            n.finish = finish;
            n.shimmer = true;
            scene.add(n);
            let mut at = |t| gpu.render(&scene, &pack, 1., false, 1., false, t).unwrap().into_raw();
            let first = at(0.);
            let moved = [0.37, 0.9, 1.7].into_iter().any(|t| at(t) != first);
            if moved != finish.moves() {
                wrong.push((finish, moved));
            }
        }
        assert!(wrong.is_empty(), "shader and whether it really moves: {wrong:?}");
    }
}
