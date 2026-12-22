//! The approved Atomic mark is native vector artwork, editable in Atomic itself.
use crate::{
    identity::observation_palette,
    output,
    pack::{Document, StylePack, atomic_write},
    scene::{Node, Scene},
    system_tokens, view,
};
use kurbo::{RoundedRect, Shape};
use std::path::Path;

pub const DISPLAY: &str = include_str!("../assets/brand/Atomic.svg");
pub const COMPACT: &str = include_str!("../assets/brand/Atomic-compact.svg");
pub const ORANGE: &str = "#ff5934";
pub const NAVY: &str = "#13182a";
pub const PAPER: &str = "#f7f5ef";
const FRAME_NAMES: [&str; 4] = ["Atomic", "Compact", "Reverse", "App icon"];

pub fn style() -> Result<StylePack, String> {
    let mut p = observation_palette();
    p.id = "atomic".into();
    p.name = "Atomic".into();
    let a = &mut p.palette;
    a.bg = "#efede7".into();
    a.surface = PAPER.into();
    a.ink = NAVY.into();
    a.accent = ORANGE.into();
    a.muted = "#4d5262".into();
    a.border = "#bebdc2".into();
    a.on_accent = NAVY.into();
    a.danger = "#982f30".into();
    p.scene3d.world_bg = PAPER.into();
    let mut night = system_tokens::duplicate(&p, "Night")?;
    let b = &mut night.palette;
    b.bg = "#0c0f1b".into();
    b.surface = NAVY.into();
    b.ink = PAPER.into();
    b.muted = "#b7b9c7".into();
    b.border = "#41465d".into();
    b.danger = "#ffa489".into();
    night.scene3d.world_bg = NAVY.into();
    if let Some(problem) = night.validate().first() {
        return Err(problem.clone());
    }
    let p = system_tokens::switch(&night, "Base")?;
    if let Some(problem) = p.validate().first() {
        return Err(problem.clone());
    }
    Ok(p)
}

fn path(name: &str, d: String, fill: &str) -> Node {
    let mut n = Node::new("Path", 0., 0.);
    n.name = name.into();
    n.d = d;
    n.fill = fill.into();
    n
}

/// One node for each wave and one for each ring, so the palette, nucleus and curves can
/// be edited independently without a 45-item layer panel.
fn curves(detailed: bool) -> Result<Vec<Node>, String> {
    let mut imported = Scene::default();
    imported.import(if detailed { DISPLAY } else { COMPACT })?;
    let ids = &imported.order;
    if ids.len() != if detailed { 45 } else { 3 } {
        return Err("Atomic master has a different path count".into());
    }
    let mut out = vec![];
    for (index, name) in ["Upper wave", "Lower wave"].into_iter().enumerate() {
        out.push(path(name, imported.nodes[ids[index]].d.clone(), "ink"));
    }
    if detailed {
        for (name, range) in [("Inner orbit", 2..20), ("Outer orbit", 20..44)] {
            let d = range
                .map(|i| imported.nodes[ids[i]].d.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            out.push(path(name, d, "ink"));
        }
    }
    out.push(path(
        "Nucleus",
        imported.nodes[*ids.last().unwrap()].d.clone(),
        "accent",
    ));
    Ok(out)
}
fn add_asset(s: &mut Scene, index: usize, x: f64, y: f64, mac: bool) -> Result<(), String> {
    let mut frame = Node::new("Frame", x, y);
    frame.frame_title = Some(FRAME_NAMES[index].into());
    frame.d = "M0 0H512V512H0Z".into();
    if index == 2 {
        frame.fill = "ink".into()
    }
    let id = s.add(frame);
    let mut layers = curves(index == 0)?;
    if index >= 2 {
        for n in &mut layers {
            n.fill = "accent".into();
        }
    }
    if index == 3 {
        let inset = if mac { 50. } else { 13. };
        let side = 512. - 2. * inset;
        let d = RoundedRect::new(inset, inset, 512. - inset, 512. - inset, side * 0.225)
            .to_path(0.005)
            .to_svg();
        let mut tile = path("Navy tile", d, "ink");
        tile.parent = Some(id);
        tile.x = x;
        tile.y = y;
        s.add(tile);
        for n in &mut layers {
            n.scale = side / 512. * 0.90;
            n.x = 256. * (1. - n.scale);
            n.y = n.x;
        }
    }
    // Keep the master flat on disk in existing projects. Newly generated marks
    // teach the same group navigation as imported SVG artwork.
    let group = |label: &str| crate::scene::Group {
        name: label.to_owned(),
        id: uuid::Uuid::new_v4().simple().to_string(),
    };
    let symbol = group("Symbol");
    let waves = group("Waves");
    let orbits = group("Orbits");
    for mut n in layers {
        if index == 0 {
            n.groups.push(symbol.clone());
        }
        if n.name.ends_with("wave") {
            n.groups.push(waves.clone());
        } else if n.name.ends_with("orbit") {
            n.groups.push(orbits.clone());
        }
        n.parent = Some(id);
        n.x += x;
        n.y += y;
        s.add(n);
    }
    Ok(())
}
pub fn board() -> Result<Scene, String> {
    let mut s = Scene::default();
    for i in 0..4 {
        add_asset(
            &mut s,
            i,
            (i % 2) as f64 * 562.,
            (i / 2) as f64 * 584.,
            false,
        )?;
    }
    s.validate()?;
    Ok(s)
}
pub fn project(root: &Path) -> Result<(), String> {
    if root.exists() {
        return Err("Choose a new folder for the Atomic identity".into());
    }
    let p = style()?;
    let scene = board()?;
    let mut s = view::State::new(Document::new(&root.join("style.json"), p.clone()), false);
    view::editor::open(&mut s, root.join("atomic.json"))?;
    view::editor::set_study(&mut s, scene.clone())?;
    for (i, name) in FRAME_NAMES.iter().enumerate().rev() {
        let id = scene
            .order
            .iter()
            .copied()
            .find(|&id| scene.nodes[id].label() == *name)
            .unwrap();
        let art = scene.subset(&[id]);
        let file = format!("{name}.png");
        let clear = i != 2;
        output::file(&art, &p, &root.join(&file), "png", 2., clear)?;
        output::file(
            &art,
            &p,
            &root.join(format!("{name}.svg")),
            "svg",
            1.,
            clear,
        )?;
        view::editor::record_brand(&mut s, name, Path::new(&file).to_owned(), clear)?;
        if i < 2 {
            output::file(&art, &p, &root.join(format!("{name}.tsx")), "tsx", 1., true)?;
            output::file(&art, &p, &root.join(format!("{name}.pdf")), "pdf", 1., true)?;
        }
    }
    atomic_write(&root.join("tokens.json"), &system_tokens::export(&p)?)
        .map_err(|e| e.to_string())?;
    Ok(())
}
/// Multi-layer chromatic vector mark matching the approved `★ Atomic · Winner` identity
/// for in-app header chrome (24 × 24 logical px, crisp at any DPI).
pub fn header_brand_shape() -> rune::Shape {
    struct BrandAreas {
        waves: rune::Area,
        orbits: rune::Area,
        nucleus: rune::Area,
    }
    thread_local! {
        static WINNER: BrandAreas = {
            let mut svg = Scene::default();
            svg.import(DISPLAY).expect("checked Atomic display master");
            let scale = kurbo::Affine::scale(24.0 / 512.0);
            let ids = &svg.order;
            let collect = |range: std::ops::Range<usize>| -> rune::Area {
                let d = range
                    .filter_map(|i| ids.get(i))
                    .map(|id| (scale * svg.nodes[*id].path()).to_svg())
                    .collect::<Vec<_>>()
                    .join(" ");
                rune::Area::new(&rune::Path::from_svg(&d), rune::FillRule::NonZero)
            };
            let n = ids.len();
            let waves = collect(0..2.min(n));
            let orbits = collect(2.min(n)..n.saturating_sub(1));
            let nucleus = collect(n.saturating_sub(1)..n);
            BrandAreas { waves, orbits, nucleus }
        };
    }
    WINNER.with(|b| {
        let wave_grad = rune::ShapeGradient::linear(
            [2.0, 3.0],
            [22.0, 21.0],
            &[
                (0.00, rune::Color::srgb_u8(0x6e, 0xf5, 0xcb)),
                (0.36, rune::Color::srgb_u8(0x8d, 0x92, 0xff)),
                (0.70, rune::Color::srgb_u8(0xf4, 0x72, 0xd0)),
                (1.00, rune::Color::srgb_u8(0xff, 0xc8, 0x57)),
            ],
        );
        let orbit_grad = rune::ShapeGradient::linear(
            [5.0, 5.0],
            [19.0, 19.0],
            &[
                (0.0, rune::Color::srgb_u8(0x7e, 0xf7, 0xd4)),
                (0.55, rune::Color::srgb_u8(0xa5, 0xb0, 0xff)),
                (1.0, rune::Color::srgb_u8(0xf6, 0x96, 0xdd)),
            ],
        );
        let core_grad = rune::ShapeGradient::radial(
            [11.4, 11.2],
            4.2,
            &[
                (0.00, rune::Color::srgb_u8(0xff, 0xf6, 0xb8)),
                (0.52, rune::Color::srgb_u8(0xff, 0xd1, 0x47)),
                (1.00, rune::Color::srgb_u8(0xff, 0x8a, 0x35)),
            ],
        );
        rune::Shape::new()
            .fill_area_gradient(&b.waves, wave_grad)
            .fill_area_gradient(&b.orbits, orbit_grad)
            .fill_area_gradient(&b.nucleus, core_grad)
    })
}

#[cfg(test)]
#[path = "../tools/icons.rs"]
mod icons;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mark_and_style_are_portable() {
        let p = style().unwrap();
        assert!(p.validate().is_empty());
        assert_eq!(p.palette.ink, NAVY);
        assert_eq!(p.palette.accent, ORANGE);
        let all = board().unwrap();
        for (i, name) in FRAME_NAMES.iter().enumerate() {
            let id = all
                .order
                .iter()
                .copied()
                .find(|id| all.nodes[*id].label() == *name)
                .unwrap();
            let s = all.subset(&[id]);
            let b = s.export_bounds();
            assert_eq!((b.width(), b.height()), (512., 512.));
            assert_eq!(s.order.len(), [6, 4, 4, 5][i]);
            let mut round = Scene::default();
            round.import(&s.svg(&p.palette)).unwrap();
            assert_eq!(round.order.len(), s.order.len());
        }
    }
    #[test]
    #[ignore = "regenerate icon masters from the two approved wave paths"]
    fn render_icon_masters() {
        let root = Path::new("out/icon-build");
        std::fs::create_dir_all(root).unwrap();
        let pack = style().unwrap();
        for mac in [false, true] {
            let mut s = Scene::default();
            add_asset(&mut s, 3, 0., 0., mac).unwrap();
            for px in [16, 20, 24, 32, 40, 48, 64, 96, 128, 256, 512, 1024] {
                let fname = format!("{}-{px}.png", if mac { "mac" } else { "win" });
                output::file(&s, &pack, &root.join(fname), "png", px as f64 / 512., true).unwrap()
            }
        }
        icons::package(root).unwrap();
    }
}
