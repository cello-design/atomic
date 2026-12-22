//! Editable vector studies for Atomic's own mark. These are ordinary scene nodes, not baked images.
use crate::{
    finish::Finish,
    output,
    pack::*,
    scene::{Node, Scene},
};
use kurbo::{Affine, BezPath, Shape};
use std::{fs, path::Path};
pub const NAMES: [&str; 3] = ["Vector", "Isotope", "Orbit"];
fn piece(scene: &mut Scene, name: &str, d: &str, fill: &str, finish: Finish) {
    let mut n = Node::new("Path", 0., 0.);
    n.name = name.into();
    n.d = d.into();
    n.fill = fill.into();
    n.finish = finish;
    scene.add(n);
}
fn mark(index: usize) -> Scene {
    let mut s = Scene::default();
    let mut frame = Node::new("Frame", 0., 0.);
    frame.d = "M0 0H512V512H0Z".into();
    frame.frame_title = Some(NAMES[index].into());
    let id = s.add(frame);
    if index == 0 {
        piece(
            &mut s,
            "Ascent",
            "M42 431 L221 92 C250 37 327 38 344 104 L391 270 L291 307 L258 187 L147 431 Z",
            "ink",
            Finish::Alloy,
        );
        piece(
            &mut s,
            "Velocity",
            "M186 431 L216 357 L472 263 L393 349 L417 431 H315 L301 381 Z",
            "accent",
            Finish::Flare,
        );
    } else {
        let (count, cy, source, radius, skin) = if index == 1 {
            (
                3,
                270.,
                "M213 205 C109 74 183 26 256 26 C329 26 403 74 299 205 L264 166 C292 120 286 91 256 91 C226 91 220 120 248 166 Z",
                45.,
                Finish::Prism,
            )
        } else {
            (
                2,
                256.,
                "M55 255 C55 93 241 -6 383 98 L439 74 C510 45 494 115 429 163 L343 225 Q321 151 249 156 Q196 159 166 219 L62 295 Q55 276 55 255 Z",
                58.,
                Finish::Alloy,
            )
        };
        let curve = BezPath::from_svg(source).unwrap();
        for i in 0..count {
            let theta = std::f64::consts::TAU * i as f64 / count as f64;
            let rotated = Affine::rotate_about(theta, (256., cy)) * curve.clone();
            piece(
                &mut s,
                &format!("{} {}", if count == 3 { "Loop" } else { "Shell" }, i + 1),
                &rotated.to_svg(),
                "ink",
                skin,
            );
        }
        let circle = kurbo::Circle::new((256., cy), radius)
            .to_path(0.01)
            .to_svg();
        piece(&mut s, "Nucleus", &circle, "accent", Finish::Flare);
    }
    for (k, n) in s.nodes.iter_mut() {
        if k != id {
            n.parent = Some(id)
        }
    }
    s
}
pub fn comparison() -> Scene {
    let mut all = Scene::default();
    for (i, ix) in [0, 2, 1].into_iter().enumerate() {
        let section = mark(ix);
        let mut frame = None;
        for &id in &section.order {
            let mut n = section.nodes[id].clone();
            n.x += i as f64 * 570.;
            n.parent = frame;
            if n.is_frame() {
                frame = Some(all.add(n))
            } else {
                if ix == 1 && n.name == "Nucleus" {
                    n.fill = "#f9bd38".into()
                }
                all.add(n);
            }
        }
    }
    all
}
pub fn study(root: &Path) -> Result<(), String> {
    if root.exists() {
        return Err("Choose a new directory for the identity studies".into());
    }
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    for (i, name) in NAMES.iter().enumerate() {
        let mut p = editorial_warm();
        p.name = format!("Atomic · {name}");
        p.id = format!("atomic-{}", name.to_lowercase());
        p.palette.surface = "#101014".into();
        p.palette.bg = "#08080b".into();
        p.palette.ink = "#f5f5f4".into();
        p.palette.accent = ["#ff5a24", "#f9bd38", "#ff501e"][i].into();
        let scene = mark(i);
        scene.validate()?;
        let path = root.join(name);
        let mut s =
            crate::view::State::new(Document::new(&path.join("style.json"), p.clone()), false);
        crate::view::editor::open(&mut s, path.join("atomic.json"))?;
        crate::view::editor::set_study(&mut s, scene.clone())?;
        output::file(
            &scene,
            &p,
            &path.join(format!("{name}-finish.png")),
            "png",
            2.,
            true,
        )?;
        let mut solid = scene.clone();
        for n in solid.nodes.values_mut() {
            if n.name != "Frame" {
                n.fill = "ink".into();
                n.finish = Finish::Flat;
            }
        }
        output::file(
            &solid,
            &p,
            &path.join(format!("{name}.svg")),
            "svg",
            1.,
            true,
        )?;
        for px in [16, 32, 128, 512] {
            output::file(
                &solid,
                &p,
                &path.join(format!("{name}-{px}.png")),
                "png",
                px as f64 / 512.,
                true,
            )?;
        }
        output::file(
            &scene,
            &p,
            &path.join(format!("{name}-color.svg")),
            "svg",
            1.,
            true,
        )?;
    }
    let mut p = editorial_warm();
    p.name = "Atomic".into();
    p.id = "atomic-mark".into();
    p.palette.surface = "#101014".into();
    p.palette.bg = "#08080b".into();
    p.palette.ink = "#f5f5f4".into();
    p.palette.accent = "#ff531e".into();
    let mut s = crate::view::State::new(Document::new(&root.join("style.json"), p), false);
    crate::view::editor::open(&mut s, root.join("atomic.json"))?;
    crate::view::editor::set_study(&mut s, comparison())?;
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shapes_are_independently_editable() {
        for i in 0..3 {
            let s = mark(i);
            s.validate().unwrap();
            let data = serde_json::to_vec(&s).unwrap();
            let reopened: Scene = serde_json::from_slice(&data).unwrap();
            for id in &s.order {
                assert_eq!(s.nodes[*id], reopened.nodes[*id]);
            }
            assert_eq!(s.nodes.len(), [3, 5, 4][i]);
            let mut round = Scene::default();
            round.import(&s.svg(&editorial_warm().palette)).unwrap();
            assert_eq!(round.order.len(), s.order.len());
        }
    }
}

pub const STUDIES: [&str; 4] = ["Transit", "Rise", "Drift", "Trap"];
pub fn observation_palette() -> StylePack {
    let mut p = editorial_warm();
    p.name = "Atomic".into();
    p.id = "atomic-observations".into();
    p.palette.surface = "#070809".into();
    p.palette.bg = "#0d0f12".into();
    p.palette.ink = "#eceae3".into();
    p.palette.muted = "#a3a9ae".into();
    p.palette.accent = "#ff5934".into();
    p.palette.on_accent = "#070809".into();
    p.palette.border = "#454a50".into();
    p.palette.danger = "#ff9b77".into();
    p.layout.radius_px = 2.into();
    p.layout.grain_opacity = 0.into();
    p.scene3d.world_bg = p.palette.surface.clone();
    p.typography.display.tracking = serde_json::Number::from_f64(-0.043).unwrap();
    p.typography.display.weight = 550.into();
    p
}
fn disc(center: (f64, f64), radius: f64) -> String {
    kurbo::Circle::new(center, radius).to_path(0.005).to_svg()
}
fn study_shape(index: usize) -> Scene {
    let mut scene = Scene::default();
    let mut frame = Node::new("Frame", 0., 0.);
    frame.d = "M0 0H512V512H0Z".into();
    frame.frame_title = Some(STUDIES[index].into());
    let parent = scene.add(frame);
    let rotate = |d: &str, angle: f64| {
        (Affine::rotate_about(angle.to_radians(), (256., 256.)) * BezPath::from_svg(d).unwrap())
            .to_svg()
    };
    match index {
        0 => {
            let limb = "M56 228 A202 202 0 0 1 456 228 H348 A96 96 0 0 0 164 228 Z";
            piece(
                &mut scene,
                "North",
                &rotate(limb, -32.),
                "ink",
                Finish::Limb,
            );
            piece(
                &mut scene,
                "South",
                &rotate(limb, 148.),
                "ink",
                Finish::Bands,
            );
            piece(
                &mut scene,
                "Transit point",
                &disc((256., 256.), 55.),
                "accent",
                Finish::Flat,
            );
        }
        1 => {
            piece(
                &mut scene,
                "Shadow",
                "M135.96 418.46 A202 202 0 0 1 418.46 135.96 L353.14 201.28 A117 117 0 0 0 188.55 365.87Z",
                "ink",
                Finish::Limb,
            );
            piece(
                &mut scene,
                "Plane",
                "M446.06 187.57 A202 202 0 0 1 187.57 446.06Z",
                "ink",
                Finish::Bands,
            );
            piece(
                &mut scene,
                "Point",
                "M195.56 255.29a47 47 0 1 0 94 0a47 47 0 1 0 -94 0Z",
                "accent",
                Finish::Flat,
            );
        }
        2 => {
            piece(
                &mut scene,
                "Signal",
                "M336 160a53 53 0 1 0 106 0a53 53 0 1 0 -106 0Z",
                "accent",
                Finish::Flat,
            );
            piece(
                &mut scene,
                "Corona",
                "M443.8788 272.945 A199 199 0 1 1 313.062 79.0012 L265.8861 184.1514 A102 102 0 1 0 332.9379 283.5597 Z",
                "ink",
                Finish::Limb,
            );
        }
        3 => {
            piece(
                &mut scene,
                "North",
                "M47 334 L180 91 Q192 69 216 69 H334 L196 309 Z",
                "ink",
                Finish::Limb,
            );
            piece(
                &mut scene,
                "South",
                "M178 445 L304 228 L444 207 L310 444 Z",
                "ink",
                Finish::Bands,
            );
            piece(
                &mut scene,
                "Signal",
                "M346 116a53 53 0 1 0 106 0a53 53 0 1 0 -106 0Z",
                "accent",
                Finish::Flat,
            );
        }
        _ => unreachable!(),
    }
    for (id, n) in scene.nodes.iter_mut() {
        if id != parent {
            n.parent = Some(parent)
        }
    }
    scene
}
pub fn observation_board() -> Scene {
    let mut scene = Scene::default();
    for i in 0..STUDIES.len() {
        let part = study_shape(i);
        let mut group = None;
        for &id in &part.order {
            let mut node = part.nodes[id].clone();
            node.x += (i % 2) as f64 * 565.;
            node.y += (i / 2) as f64 * 583.;
            node.parent = group;
            let frame = node.is_frame();
            let next = scene.add(node);
            if frame {
                group = Some(next)
            }
        }
    }
    scene
}
pub fn observations(root: &Path, refs: Option<&Path>) -> Result<(), String> {
    if root.exists() {
        return Err("Choose an empty destination for these studies".into());
    }
    let mut paper = crate::system_tokens::duplicate(&observation_palette(), "Print")?;
    paper.palette.surface = "#f4f2ec".into();
    paper.palette.bg = "#e4e2dc".into();
    paper.palette.ink = "#111214".into();
    paper.palette.muted = "#52565a".into();
    paper.palette.accent = "#c53417".into();
    paper.palette.on_accent = "#ffffff".into();
    paper.palette.border = "#a8a7a1".into();
    paper.palette.danger = "#a02715".into();
    paper.scene3d.world_bg = paper.palette.surface.clone();
    if let Some(problem) = paper.validate().first() {
        return Err(problem.clone());
    }
    let p = crate::system_tokens::switch(&paper, "Base")?;
    if let Some(error) = p.validate().first() {
        return Err(error.clone());
    }
    let mut scene = observation_board();
    if let Some(refs) = refs {
        #[derive(serde::Deserialize)]
        struct Credit {
            file: String,
            title: String,
            credit: String,
            source: String,
            note: String,
        }
        let manifest = fs::read(refs.join("credits.json")).map_err(|e| e.to_string())?;
        let photos: Vec<Credit> = serde_json::from_slice(&manifest).map_err(|e| e.to_string())?;
        for thumb in photos {
            if Path::new(&thumb.file).file_name() != Some(std::ffi::OsStr::new(&thumb.file))
                || thumb.file.contains(['/', ':', '\\'])
            {
                return Err("Use local reference images".into());
            }
            let mut meta = crate::references::pin(root, &refs.join(thumb.file))?;
            meta.title = thumb.title;
            meta.note = thumb.note;
            meta.source = thumb.source;
            meta.credit = thumb.credit;
            scene.media_refs.push(meta);
        }
    }
    scene.validate()?;
    fs::create_dir_all(root).map_err(|e| e.to_string())?;
    let mut s = crate::view::State::new(Document::new(&root.join("style.json"), p.clone()), false);
    crate::view::editor::open(&mut s, root.join("atomic.json"))?;
    crate::view::editor::set_study(&mut s, scene)?;
    for (i, name) in STUDIES.iter().enumerate() {
        let mut board = study_shape(i);
        output::file(
            &board,
            &p,
            &root.join(format!("{name}-finish.png")),
            "png",
            2.,
            true,
        )?;
        crate::view::editor::record_study(
            &mut s,
            name,
            Path::new(&format!("{name}-finish.png")).to_owned(),
        )?;
        output::file(
            &board,
            &p,
            &root.join(format!("{name}.svg")),
            "svg",
            1.,
            true,
        )?;
        for n in board.nodes.values_mut() {
            if !n.is_frame() {
                n.fill = "ink".into();
                n.finish = Finish::Flat;
            }
        }
        for sz in [16, 32, 512] {
            output::file(
                &board,
                &p,
                &root.join(format!("{name}-{sz}.png")),
                "png",
                sz as f64 / 512.,
                true,
            )?
        }
        output::file(
            &board,
            &p,
            &root.join(format!("{name}-solid.svg")),
            "svg",
            1.,
            true,
        )?;
    }
    Ok(())
}
