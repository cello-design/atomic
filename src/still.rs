//! Still pictures of shader layers for code export. Code can't run Atomic's finishes, so each one
//! leaves as a PNG of the layer's own surface. Children, text and layout stay code.
use crate::{
    output,
    pack::StylePack,
    scene::{Id, Node, Scene},
};
use image::{ImageFormat, RgbaImage, imageops};
use kurbo::{Rect, Shape};
use std::collections::{HashMap, HashSet};

const SCALE: f64 = 2.0;
/// Vello's edge smoothing can leave a trace this faint one pixel outside a shape.
const FAINT: u8 = 2;
/// All pictures of one export stay in memory until they are written.
const MAX_PICTURES: usize = 200;
const MAX_TOTAL_BYTES: usize = 256 * 1024 * 1024;

/// A layer's picture, and how far it reaches past the layer's box in px: top, right, bottom, left.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Still {
    pub path: String,
    pub outset: [f64; 4],
}

#[derive(Default)]
pub(crate) struct Stills {
    pub by_layer: HashMap<Id, Still>,
    /// Bundle-relative path and PNG bytes.
    pub files: Vec<(String, Vec<u8>)>,
    /// Layer name and its file, in drawing order.
    pub listed: Vec<(String, String)>,
    pub warnings: Vec<String>,
}

/// True when the canvas paints a finish or custom WGSL on this layer. An image fill wins over both.
pub(crate) fn paints_shader(n: &Node) -> bool {
    n.shaded() && n.active_image_fill().is_none()
}

/// Draws on the GPU at time 0. It starts with a fresh renderer, because a used one can round a
/// colour the other way, and the same design has to give the same file.
pub(crate) fn gpu() -> impl FnMut(&Scene, &StylePack) -> Result<RgbaImage, String> {
    let mut fresh = false;
    move |s, p| {
        if !std::mem::replace(&mut fresh, true) {
            crate::gpu::release_cached_studio();
        }
        output::with_studio_render(|g| g.render(s, p, SCALE, true, 1., false, 0.))
    }
}

/// Pictures for the shader layers among `layers`. `taken` holds file names that are in use.
pub(crate) fn render(
    scene: &Scene,
    pack: &StylePack,
    layers: &[Id],
    taken: &[String],
    mut draw: impl FnMut(&Scene, &StylePack) -> Result<RgbaImage, String>,
) -> Stills {
    let mut out = Stills::default();
    let masks = scene.active_masks_map();
    // SwiftUI looks pictures up by name alone, so the name has to be free in every folder.
    let stem = |path: &str| {
        let file = path.rsplit('/').next().unwrap_or(path);
        file.rsplit_once('.').map_or(file, |(s, _)| s).to_ascii_lowercase()
    };
    let mut names: HashSet<String> = taken.iter().map(|p| stem(p)).collect();
    let mut failed_in_a_row = 0;
    let mut total = 0;
    let mut last_error = String::new();
    for &id in layers {
        let n = &scene.nodes[id];
        if !paints_shader(n) || n.opacity <= 0.0 {
            continue;
        }
        let label = n.label().split_whitespace().collect::<Vec<_>>().join(" ");
        let mask = masks.get(&id).and_then(|m| scene.nodes.get(*m));
        let (alone, margin) = isolate(scene, n, mask);
        let picture = if output::size(&alone, SCALE).is_err() {
            Err("it is too large for a picture at 2x".to_owned())
        } else if out.files.len() >= MAX_PICTURES || total >= MAX_TOTAL_BYTES {
            Err("this export already has as many finish pictures as it can hold".to_owned())
        } else if failed_in_a_row >= 2 {
            // Without a GPU every layer fails the same way, slowly.
            Err(last_error.clone())
        } else {
            let res = picture(&alone, pack, n, margin, &mut draw);
            match &res {
                Ok(_) => failed_in_a_row = 0,
                Err(e) => {
                    failed_in_a_row += 1;
                    last_error.clone_from(e);
                }
            }
            res
        };
        match picture {
            Ok(None) => {}
            Ok(Some(_)) if n.text.is_some() => out.warnings.push(format!(
                "'{label}' is text with a finish. It stays live text in its fill colour, without the finish."
            )),
            Ok(Some((png, outset))) => {
                let path = match out.files.iter().find(|(_, bytes)| *bytes == png) {
                    Some((path, _)) => path.clone(),
                    None => {
                        let base = slug(&label);
                        let mut name = format!("{base}-still");
                        let mut i = 2;
                        while !names.insert(name.clone()) {
                            name = format!("{base}-still-{i}");
                            i += 1;
                        }
                        let path = format!("stills/{name}.png");
                        total += png.len();
                        out.files.push((path.clone(), png));
                        path
                    }
                };
                if n.is_frame() && output::mix(n) != vello_cpu::peniko::Mix::Normal {
                    out.warnings.push(format!("'{label}' loses its '{}' blend mode in code.", n.blend));
                }
                out.listed.push((label, path.clone()));
                out.by_layer.insert(id, Still { path, outset });
            }
            Err(e) => out.warnings.push(format!(
                "'{label}' exports in its flat fill colour, without its finish: {}.",
                e.trim_end_matches('.')
            )),
        }
    }
    out
}

fn slug(label: &str) -> String {
    let mut out = String::new();
    for c in label.chars().take(48) {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() { "layer".into() } else { out.into() }
}

/// Room around the layer for shadows, glows and strokes. Generous, since the picture is trimmed.
fn margin(n: &Node) -> f64 {
    use crate::scene::EffectKind;
    let shadow = |s: &crate::scene::ShadowSpec| s.x.abs().max(s.y.abs()) + s.spread.max(0.0) + s.blur * 2.5;
    let (mut drop, mut blur, mut stroke) = (0.0_f64, 0.0_f64, 0.0_f64);
    if n.effects.is_empty() {
        drop = n.shadow.as_ref().map_or(0.0, shadow);
    }
    for e in n.effects.iter().filter(|e| e.visible) {
        match &e.kind {
            EffectKind::DropShadow(s) => drop = drop.max(shadow(s)),
            EffectKind::Blur { radius } => blur = blur.max(*radius),
            _ => {}
        }
    }
    // A sharp corner reaches up to four half-widths out.
    n.visit_visible_strokes(|_, w, _, _| stroke = stroke.max(w));
    if stroke > 0.0 {
        stroke = (stroke + blur * 2.2) * 2.0;
    }
    drop.max(stroke).ceil() + 2.0
}

/// A scene with this layer alone, inside a frame that sets the crop.
fn isolate(scene: &Scene, n: &Node, mask: Option<&Node>) -> (Scene, f64) {
    let margin = margin(n);
    let holder = |d: String, parent| {
        let mut f = Node::new("Frame", 0.0, 0.0);
        f.d = d;
        f.fill = "none".into();
        f.parent = parent;
        f
    };
    let b = n.bounds();
    let far = |a: f64, len: f64| a - margin + (pixels(len) + 2.0 * margin * SCALE) / SCALE;
    let crop = Rect::new(b.x0 - margin, b.y0 - margin, far(b.x0, b.width()), far(b.y0, b.height()));
    let mut alone = Scene { root: scene.root.clone(), ..Scene::default() };
    let mut parent = alone.add(holder(crop.to_path(0.01).to_svg(), None));
    if let Some(m) = mask {
        let mut clip = holder(m.path().to_svg(), Some(parent));
        clip.clip_content = true;
        parent = alone.add(clip);
    }
    // Only what the renderer draws. The blend mode needs a backdrop, so the code carries it.
    let mut own = n.clone();
    own.parent = Some(parent);
    own.blend = "normal".into();
    own.groups.clear();
    own.motion.clear();
    own.flow = None;
    own.instance = None;
    own.detached_from = None;
    own.part_id = None;
    own.slot_id = None;
    own.proto_bind = None;
    own.is_mask = false;
    alone.add(own);
    (alone, margin)
}

/// Whole pixels that cover `len` px. Curves can overshoot their size by a hair.
fn pixels(len: f64) -> f64 {
    (len * SCALE - 0.02).ceil().max(1.0)
}

type Picture = Option<(Vec<u8>, [f64; 4])>;

/// `None` when the layer looks the same without its shader.
fn picture(
    alone: &Scene,
    pack: &StylePack,
    n: &Node,
    margin: f64,
    draw: &mut impl FnMut(&Scene, &StylePack) -> Result<RgbaImage, String>,
) -> Result<Picture, String> {
    let lit = draw(alone, pack)?;
    let mut bare = alone.clone();
    let own = *bare.order.last().ok_or("the layer is missing")?;
    bare.nodes[own].material = None;
    bare.nodes[own].finish = Default::default();
    if looks_plain(&lit, &draw(&bare, pack)?) {
        return Ok(None);
    }
    let b = n.bounds();
    let (w, h) = lit.dimensions();
    let near = (margin * SCALE) as u32;
    let (bx, by) = (near + pixels(b.width()) as u32, near + pixels(b.height()) as u32);
    if near >= w || near >= h || bx > w || by > h {
        return Err("the GPU returned a picture of the wrong size".into());
    }
    let (mut x0, mut y0, mut x1, mut y1) = (near, near, bx, by);
    let mut empty = true;
    for (x, y, px) in lit.enumerate_pixels() {
        if px[3] > FAINT {
            empty = false;
            (x0, y0) = (x0.min(x), y0.min(y));
            (x1, y1) = (x1.max(x + 1), y1.max(y + 1));
        }
    }
    if empty {
        return Err("the GPU returned an empty picture".into());
    }
    // Reach out by whole px. Browsers snap frame pictures to them.
    let step = SCALE as u32;
    x0 = near - (near - x0).next_multiple_of(step).min(near);
    y0 = near - (near - y0).next_multiple_of(step).min(near);
    x1 = (bx + (x1 - bx).next_multiple_of(step)).min(w);
    y1 = (by + (y1 - by).next_multiple_of(step)).min(h);
    let cut = imageops::crop_imm(&lit, x0, y0, x1 - x0, y1 - y0).to_image();
    let tidy = |v: f64| (v * 1000.0).round().max(0.0) / 1000.0;
    let before = |v: u32| tidy(f64::from(near - v) / SCALE);
    let after = |v: u32, len: f64| tidy(f64::from(v - near) / SCALE - len);
    let outset = [before(y0), after(x1, b.width()), after(y1, b.height()), before(x0)];
    Ok(Some((output::encode(cut, ImageFormat::Png)?, outset)))
}

/// A finish turned all the way down, grain included, still shifts the colour evenly by about 2%
/// and dithers it by one step. Anything past that is a look worth keeping.
fn looks_plain(lit: &RgbaImage, bare: &RgbaImage) -> bool {
    if lit.dimensions() != bare.dimensions() {
        return false;
    }
    let mut low = [i32::MAX; 3];
    let mut high = [i32::MIN; 3];
    for (a, b) in lit.pixels().zip(bare.pixels()) {
        if a[3].abs_diff(b[3]) > FAINT {
            return false;
        }
        // Soft edges carry too little colour to judge.
        if a[3] < 32 {
            continue;
        }
        for c in 0..3 {
            let d = i32::from(a[c]) - i32::from(b[c]);
            low[c] = low[c].min(d);
            high[c] = high[c].max(d);
        }
    }
    (0..3).all(|c| low[c] > high[c] || (high[c] - low[c] <= 4 && low[c].abs().max(high[c].abs()) <= 7))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{finish::Finish, pack, scene::ShadowSpec};
    use image::Rgba;

    fn shape(name: &str, d: &str, finish: Finish) -> Node {
        let mut n = Node::new(name, 10.0, 20.0);
        n.d = d.into();
        n.finish = finish;
        n
    }

    /// Stands in for the GPU: fills the crop's inner box, striped when the layer has a shader.
    fn fake(spill: u32) -> impl FnMut(&Scene, &StylePack) -> Result<RgbaImage, String> {
        move |s, _| {
            let (w, h, _) = output::size(s, SCALE)?;
            let own = &s.nodes[*s.order.last().unwrap()];
            let m = (margin(own) * SCALE) as u32 - spill;
            Ok(RgbaImage::from_fn(w, h, |x, y| {
                if x < m || y < m || x >= w - m || y >= h - m {
                    Rgba([0; 4])
                } else if own.shaded() && x % 2 == 0 {
                    Rgba([200, 10, 10, 255])
                } else {
                    Rgba([10, 10, 10, 255])
                }
            }))
        }
    }

    #[test]
    fn names_are_safe_unique_and_shared_by_equal_pictures() {
        let mut s = Scene::default();
        let a = s.add(shape("../Glow: Ünit\n1", "M0 0H40V30H0Z", Finish::Alloy));
        let b = s.add(shape("../Glow: Ünit\n1", "M0 0H60V30H0Z", Finish::Alloy));
        let c = s.add(shape("Twin", "M0 0H60V30H0Z", Finish::Alloy));
        let d = s.add(shape("日本", "M0 0H70V30H0Z", Finish::Alloy));
        let taken = ["images/GLOW-NIT-1-STILL.webp".to_owned(), "images/x.png".to_owned()];
        let out = render(&s, &pack::studio_slate(), &[a, b, c, d], &taken, fake(0));
        let files: Vec<_> = out.files.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(files, ["stills/glow-nit-1-still-2.png", "stills/glow-nit-1-still-3.png", "stills/layer-still.png"]);
        assert_eq!(out.by_layer[&b], out.by_layer[&c]);
        assert_eq!(out.listed[0].0, "../Glow: Ünit 1");
        assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn a_picture_keeps_what_spills_and_covers_fractions() {
        let mut s = Scene::default();
        let mut n = shape("Glow", "M0 0H40.3V30H0Z", Finish::Alloy);
        n.shadow = Some(ShadowSpec { x: 0.0, y: 0.0, blur: 10.0, spread: 0.0, color: "accent".into(), opacity: 1.0 });
        let id = s.add(n);
        let out = render(&s, &pack::studio_slate(), &[id], &[], fake(6));
        assert_eq!(out.by_layer[&id].outset, [3.0, 3.2, 3.0, 3.0]);
        let img = image::load_from_memory(&out.files[0].1).unwrap();
        assert_eq!((img.width(), img.height()), (93, 72));
    }

    #[test]
    fn plain_looks_images_and_hidden_ink_make_no_picture() {
        let p = pack::studio_slate();
        let mut s = Scene::default();
        let quiet = s.add(shape("Quiet", "M0 0H40V30H0Z", Finish::Alloy));
        let mut art = shape("Art", "M0 0H40V30H0Z", Finish::Alloy);
        art.image = Some("images/a.png".into());
        let art = s.add(art);
        let mut gone = shape("Gone", "M0 0H40V30H0Z", Finish::Alloy);
        gone.opacity = 0.0;
        let gone = s.add(gone);
        let flat = s.add(shape("Flat", "M0 0H40V30H0Z", Finish::Flat));
        // The shader only shifts the colour evenly and dithers it.
        let out = render(&s, &p, &[quiet, art, gone, flat], &[], |s, _| {
            let (w, h, _) = output::size(s, SCALE)?;
            let on = u8::from(s.nodes[*s.order.last().unwrap()].shaded());
            Ok(RgbaImage::from_fn(w, h, |x, _| Rgba([100 + on * (4 + (x % 2) as u8), 90, 80, 255])))
        });
        assert!(out.files.is_empty() && out.warnings.is_empty() && out.by_layer.is_empty(), "{:?}", out.warnings);
    }

    #[test]
    fn failures_and_shader_text_warn_by_name() {
        let p = pack::studio_slate();
        let mut s = Scene::default();
        let ids: Vec<Id> = (0..5).map(|i| s.add(shape(&format!("Card {i}"), "M0 0H40V30H0Z", Finish::Alloy))).collect();
        let mut calls = 0;
        let out = render(&s, &p, &ids, &[], |_, _| { calls += 1; Err("No GPU available".into()) });
        assert_eq!((calls, out.warnings.len()), (2, 5));
        assert!(out.warnings[4].contains("'Card 4'") && out.warnings[4].contains("No GPU available"), "{:?}", out.warnings);
        assert!(out.by_layer.is_empty());

        let mut s = Scene::default();
        let big = s.add(shape("Wall", "M0 0H9000V9000H0Z", Finish::Alloy));
        let mut t = shape("Title", "M0 0H40V30H0Z", Finish::Alloy);
        t.text = Some(crate::lettering::Text { content: "Hi".into(), role: "body".into(), family: None, overrides: None });
        let t = s.add(t);
        let out = render(&s, &p, &[big, t], &[], fake(0));
        assert!(out.files.is_empty());
        assert!(out.warnings[0].contains("'Wall'") && out.warnings[0].contains("too large"), "{:?}", out.warnings);
        assert!(out.warnings[1].contains("'Title' is text"), "{:?}", out.warnings);
    }

    /// Needs a hardware GPU; skipped without one.
    #[test]
    fn gpu_pictures_hold_shape_opacity_mask_and_repeat_exactly() {
        let p = pack::studio_slate();
        let mut s = Scene::default();
        let mut round = shape("Round", "M0 0H80V60H0Z", Finish::ChromaticGlass);
        round.set_corner_radius(20.0);
        round.opacity = 0.5;
        round.blend = "multiply".into();
        let mut whole = round.clone();
        whole.opacity = 1.0;
        let (round, whole) = (s.add(round), s.add(whole));
        let mut off = shape("Off", "M0 0H80V60H0Z", Finish::GrainGradient);
        off.shader_params.intensity = 0.0;
        off.shader_params.grain = 0.0;
        let off = s.add(off);
        let mut cut = shape("Mask", "M0 0H40V60H0Z", Finish::Flat);
        cut.is_mask = true;
        s.add(cut);
        let masked = s.add(shape("Masked", "M0 0H80V60H0Z", Finish::ChromaticGlass));
        let first = render(&s, &p, &[round, off, masked, whole], &[], gpu());
        if first.warnings.iter().any(|w| w.contains("GPU")) {
            eprintln!("skipped: {:?}", first.warnings);
            return;
        }
        assert!(first.warnings.is_empty(), "{:?}", first.warnings);
        assert_eq!(first.files, render(&s, &p, &[round, off, masked, whole], &[], gpu()).files);
        assert!(!first.by_layer.contains_key(&off), "a finish turned all the way down looks plain");
        let img = |i: usize| image::load_from_memory(&first.files[i].1).unwrap().into_rgba8();
        assert_eq!(img(0).dimensions(), (160, 120));
        assert_eq!(img(0).get_pixel(0, 0)[3], 0);
        // Half opacity halves the alpha and leaves the colour alone.
        let (half, full) = (*img(0).get_pixel(80, 60), *img(2).get_pixel(80, 60));
        assert!(half[3].abs_diff(128) <= 1 && full[3] == 255);
        assert!((0..3).all(|c| half[c].abs_diff(full[c]) <= 3), "{half:?} {full:?}");
        assert_eq!((img(1).get_pixel(40, 60)[3], img(1).get_pixel(120, 60)[3]), (255, 0));
    }
}
