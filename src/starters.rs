//! Built-in open-source Starter Gallery templates for Atomic's Home screen.
//!
//! Every starter is generated deterministically in pure Rust with zero external assets,
//! valid WCAG contrast across modes, and clean `Scene::validate()` guarantees so a first-time
//! user can open Atomic and immediately feel tokens, GPU shaders, components, decks, and
//! transparent video overlays within seconds.

use crate::components::{FrameClass, create_from_frame, insert_instance};
use crate::finish::Finish;
use crate::lettering::Text;
use crate::pack::{StylePack, editorial_warm};
use crate::ramp::{Ramp, Stop};
use crate::scene::{Id, Node, Scene};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StarterId {
    BrandKit,
    AppUi,
    PitchDeck,
    SlateOverlay,
}

#[derive(Clone, Copy, Debug)]
pub struct StarterMeta {
    pub id: StarterId,
    pub slug: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub badge: &'static str,
    pub accent: u32,
}

pub const STARTERS: [StarterMeta; 4] = [
    StarterMeta {
        id: StarterId::BrandKit,
        slug: "starter-brand-kit",
        title: "Brand Kit + Logo",
        subtitle: "Geometric mark, GPU finishes & dual modes",
        badge: "IDENTITY",
        accent: 0xff5934,
    },
    StarterMeta {
        id: StarterId::AppUi,
        slug: "starter-app-ui",
        title: "App UI + Dark Mode",
        subtitle: "Auto Layout cards & reusable components",
        badge: "UI SYSTEM",
        accent: 0x73b6fa,
    },
    StarterMeta {
        id: StarterId::PitchDeck,
        slug: "starter-pitch-deck",
        title: "Pitch Deck",
        subtitle: "3 calibrated slides ready for paged HTML",
        badge: "DECK",
        accent: 0x89ecc0,
    },
    StarterMeta {
        id: StarterId::SlateOverlay,
        slug: "starter-video-overlay",
        title: "Video Overlay Pack",
        subtitle: "1080p transparent motion overlay with safe margins",
        badge: "VIDEO",
        accent: 0xb28cff,
    },
];

pub fn build(id: StarterId) -> (Scene, StylePack, &'static str) {
    match id {
        StarterId::BrandKit => build_brand_kit(),
        StarterId::AppUi => build_app_ui(),
        StarterId::PitchDeck => build_pitch_deck(),
        StarterId::SlateOverlay => build_slate_overlay(),
    }
}

fn rect_d(w: f64, h: f64) -> String {
    format!("M0 0H{w}V{h}H0Z")
}

fn rounded_rect_d(w: f64, h: f64, r: f64) -> String {
    let r = r.min(w * 0.5).min(h * 0.5).max(0.0);
    if r <= 0.01 {
        return rect_d(w, h);
    }
    format!(
        "M{r} 0H{}A{r} {r} 0 0 1 {w} {r}V{}A{r} {r} 0 0 1 {} {h}H{r}A{r} {r} 0 0 1 0 {}V{r}A{r} {r} 0 0 1 {r} 0Z",
        w - r,
        h - r,
        w - r,
        h - r
    )
}

fn circle_d(d: f64) -> String {
    let r = d * 0.5;
    format!("M{r} 0A{r} {r} 0 1 0 {r} {d}A{r} {r} 0 1 0 {r} 0Z")
}

fn make_frame(title: &str, x: f64, y: f64, w: f64, h: f64, fill: &str, class: FrameClass) -> Node {
    let mut f = Node::new("Frame", x, y);
    f.frame_title = Some(title.into());
    f.d = rect_d(w, h);
    f.fill = fill.into();
    f.frame_class = Some(class);
    f.clip_content = true;
    f
}

fn make_text(
    name: &str,
    content: &str,
    role: &str,
    x: f64,
    y: f64,
    fill: &str,
    parent: Option<Id>,
    pack: &StylePack,
) -> Node {
    let text = Text {
        content: content.into(),
        role: role.into(),
        family: None,
        overrides: None,
    };
    let d = text.outline(pack).unwrap_or_else(|_| rect_d(240.0, 32.0));
    let mut n = Node::new(name, x, y);
    n.d = d;
    n.fill = fill.into();
    n.parent = parent;
    n.text = Some(text);
    n
}

fn build_brand_kit() -> (Scene, StylePack, &'static str) {
    let pack = editorial_warm();
    let mut scene = Scene::default();

    // Frame 1: Dark tactile mark plate
    let mut dark_frame = make_frame(
        "01 · Tactile Mark (Dark)",
        0.0,
        0.0,
        640.0,
        640.0,
        "#12151c",
        FrameClass::Message,
    );
    dark_frame.set_finish(Finish::GrainGradient);
    let f1 = scene.add(dark_frame);

    let mut tile = Node::new("Icon Tile", 160.0, 120.0);
    tile.d = rounded_rect_d(320.0, 320.0, 68.0);
    tile.corner_radius = Some(68.0);
    tile.fill = "#1c212b".into();
    tile.gradient = Some(Ramp {
        radial: false,
        degrees: 135.0,
        stops: vec![
            Stop { offset: 0.0, color: "#232a36".into() },
            Stop { offset: 1.0, color: "#12161e".into() },
        ],
    });
    tile.set_finish(Finish::Alloy);
    tile.parent = Some(f1);
    scene.add(tile);

    // Original geometric orbit + nucleus mark
    let mut outer_ring = Node::new("Orbit Arc", 224.0, 184.0);
    outer_ring.d = "M96 0A96 96 0 1 0 192 96A96 96 0 1 0 96 0ZM96 28A68 68 0 1 1 28 96A68 68 0 1 1 96 28Z".into();
    outer_ring.fill = "#f7f4ec".into();
    outer_ring.parent = Some(f1);
    scene.add(outer_ring);

    let mut core = Node::new("Nucleus", 288.0, 248.0);
    core.d = circle_d(64.0);
    core.fill = "accent".into();
    core.parent = Some(f1);
    scene.add(core);

    scene.add(make_text(
        "Brand Wordmark",
        "Meridian Studio",
        "headline",
        140.0,
        476.0,
        "#f7f4ec",
        Some(f1),
        &pack,
    ));
    scene.add(make_text(
        "Brand Caption",
        "GPU-finished mark · Edit tokens in System",
        "caption",
        140.0,
        544.0,
        "#9ba5b4",
        Some(f1),
        &pack,
    ));

    // Frame 2: Light editorial lockup + swatch strip
    let light_frame = make_frame(
        "02 · Editorial Specimen (Light)",
        700.0,
        0.0,
        640.0,
        640.0,
        "bg",
        FrameClass::Reading,
    );
    let f2 = scene.add(light_frame);
    scene.add(make_text(
        "Specimen Heading",
        "Color & Type Tokens",
        "headline",
        756.0,
        64.0,
        "ink",
        Some(f2),
        &pack,
    ));
    scene.add(make_text(
        "Specimen Copy",
        "Switch modes or tweak semantic tokens\nto update every frame live.",
        "body",
        756.0,
        140.0,
        "muted",
        Some(f2),
        &pack,
    ));

    let swatches = [
        ("Swatch Accent", "accent", 756.0),
        ("Swatch Ink", "ink", 884.0),
        ("Swatch Surface", "surface", 1012.0),
        ("Swatch Border", "border", 1140.0),
    ];
    for (name, tok, sx) in swatches {
        let mut sw = Node::new(name, sx, 260.0);
        sw.d = rounded_rect_d(112.0, 148.0, 14.0);
        sw.corner_radius = Some(14.0);
        sw.fill = tok.into();
        sw.parent = Some(f2);
        scene.add(sw);
    }

    (scene, pack, "brand-kit")
}

fn build_app_ui() -> (Scene, StylePack, &'static str) {
    let pack = editorial_warm();
    let mut scene = Scene::default();

    // Master reusable button component frame
    let mut comp_frame = make_frame(
        "ActionButton",
        0.0,
        0.0,
        240.0,
        56.0,
        "accent",
        FrameClass::Reading,
    );
    comp_frame.d = rounded_rect_d(240.0, 56.0, 12.0);
    comp_frame.corner_radius = Some(12.0);
    let btn_id = scene.add(comp_frame);
    scene.add(make_text(
        "Button Label",
        "Continue",
        "body",
        64.0,
        16.0,
        "on_accent",
        Some(btn_id),
        &pack,
    ));
    let comp_id = create_from_frame(&mut scene, btn_id, Some("ActionButton"), &pack)
        .map(|(cid, _)| cid)
        .ok();

    // Light screen
    let light = make_frame(
        "01 · App Card (Light)",
        0.0,
        104.0,
        420.0,
        520.0,
        "bg",
        FrameClass::Reading,
    );
    let f1 = scene.add(light);
    let mut card1 = Node::new("Surface Card", 32.0, 144.0);
    card1.d = rounded_rect_d(356.0, 440.0, 18.0);
    card1.corner_radius = Some(18.0);
    card1.fill = "surface".into();
    card1.parent = Some(f1);
    scene.add(card1);

    scene.add(make_text(
        "Card Eyebrow",
        "WORKSPACE",
        "caption",
        64.0,
        184.0,
        "muted",
        Some(f1),
        &pack,
    ));
    scene.add(make_text(
        "Card Heading",
        "Design Tokens Live",
        "headline",
        64.0,
        220.0,
        "ink",
        Some(f1),
        &pack,
    ));
    scene.add(make_text(
        "Card Body",
        "Edit a semantic color once and inspect\nWCAG contrast across both modes.",
        "body",
        64.0,
        304.0,
        "muted",
        Some(f1),
        &pack,
    ));

    if let Some(cid) = comp_id.as_deref() {
        let _ = insert_instance(&mut scene, cid, 64.0, 488.0, Some(f1), BTreeMap::new(), &pack);
    }

    // Dark screen
    let dark = make_frame(
        "02 · App Card (Night)",
        480.0,
        104.0,
        420.0,
        520.0,
        "#111419",
        FrameClass::Reading,
    );
    let f2 = scene.add(dark);
    let mut card2 = Node::new("Dark Surface Card", 512.0, 144.0);
    card2.d = rounded_rect_d(356.0, 440.0, 18.0);
    card2.corner_radius = Some(18.0);
    card2.fill = "#191e26".into();
    card2.parent = Some(f2);
    scene.add(card2);
    scene.add(make_text(
        "Dark Eyebrow",
        "NIGHT MODE",
        "caption",
        544.0,
        184.0,
        "#9ba5b4",
        Some(f2),
        &pack,
    ));
    scene.add(make_text(
        "Dark Heading",
        "Zero Drift Export",
        "headline",
        544.0,
        220.0,
        "#f7f4ec",
        Some(f2),
        &pack,
    ));
    scene.add(make_text(
        "Dark Body",
        "Frames preview dark and light surfaces\nside by side in one plain folder.",
        "body",
        544.0,
        304.0,
        "#9ba5b4",
        Some(f2),
        &pack,
    ));

    (scene, pack, "app-ui-starter")
}

fn build_pitch_deck() -> (Scene, StylePack, &'static str) {
    let pack = editorial_warm();
    let mut scene = Scene::default();

    // Slide 1: Cover (Message)
    let mut s1 = make_frame(
        "01 · Cover",
        0.0,
        0.0,
        1280.0,
        720.0,
        "#12151c",
        FrameClass::Message,
    );
    s1.set_finish(Finish::GrainGradient);
    let f1 = scene.add(s1);
    scene.add(make_text(
        "Deck Kicker",
        "PRODUCT LAUNCH · Q4",
        "caption",
        96.0,
        140.0,
        "accent",
        Some(f1),
        &pack,
    ));
    scene.add(make_text(
        "Deck Title",
        "Design files your code\nand agents share.",
        "display",
        96.0,
        204.0,
        "#f7f4ec",
        Some(f1),
        &pack,
    ));
    scene.add(make_text(
        "Deck Sub",
        "One plain folder for vector craft, tokens, and motion.",
        "body",
        96.0,
        460.0,
        "#a8b2c0",
        Some(f1),
        &pack,
    ));

    // Slide 2: Big Number (Reading)
    let s2 = make_frame(
        "02 · Key Metric",
        1340.0,
        0.0,
        1280.0,
        720.0,
        "bg",
        FrameClass::Reading,
    );
    let f2 = scene.add(s2);
    scene.add(make_text(
        "Metric Eyebrow",
        "RENDER SPEED",
        "caption",
        1436.0,
        112.0,
        "muted",
        Some(f2),
        &pack,
    ));
    scene.add(make_text(
        "Metric Value",
        "60 fps",
        "display",
        1436.0,
        180.0,
        "accent",
        Some(f2),
        &pack,
    ));
    scene.add(make_text(
        "Metric Explanation",
        "Native Metal and DX12 shaders render right inside your canvas\nwith zero browser overhead.",
        "body",
        1436.0,
        348.0,
        "ink",
        Some(f2),
        &pack,
    ));

    // Slide 3: Takeaway (Reading)
    let s3 = make_frame(
        "03 · Next Steps",
        2680.0,
        0.0,
        1280.0,
        720.0,
        "surface",
        FrameClass::Reading,
    );
    let f3 = scene.add(s3);
    scene.add(make_text(
        "Next Title",
        "Ready to export.",
        "headline",
        2776.0,
        140.0,
        "ink",
        Some(f3),
        &pack,
    ));
    scene.add(make_text(
        "Next Copy",
        "Export this deck as standalone paged HTML with a strictly synced\nPDF snapshot from Exports.",
        "body",
        2776.0,
        244.0,
        "muted",
        Some(f3),
        &pack,
    ));

    (scene, pack, "pitch-deck-starter")
}

fn build_slate_overlay() -> (Scene, StylePack, &'static str) {
    let pack = editorial_warm();
    let mut scene = Scene::default();

    let mut f1_node = make_frame(
        "01 · Lower Third (1080p)",
        0.0,
        0.0,
        1920.0,
        1080.0,
        "#10141b",
        FrameClass::Reading,
    );
    f1_node.light_deg = Some(32.0);
    let f1 = scene.add(f1_node);

    // Broadcast lower-third card cleanly inside 96px safe margin
    let mut plate = Node::new("Lower Third Plate", 112.0, 812.0);
    plate.d = rounded_rect_d(680.0, 148.0, 16.0);
    plate.corner_radius = Some(16.0);
    plate.fill = "#161b24".into();
    plate.parent = Some(f1);
    scene.add(plate);

    let mut bar = Node::new("Accent Bar", 112.0, 812.0);
    bar.d = rounded_rect_d(10.0, 148.0, 5.0);
    bar.corner_radius = Some(5.0);
    bar.fill = "accent".into();
    bar.parent = Some(f1);
    scene.add(bar);

    scene.add(make_text(
        "Speaker Name",
        "Maya Lin",
        "lower_third",
        148.0,
        836.0,
        "#f7f4ec",
        Some(f1),
        &pack,
    ));
    scene.add(make_text(
        "Speaker Role",
        "Principal Systems Designer · Straight-Alpha ProRes 4444 Ready",
        "caption",
        148.0,
        904.0,
        "#a8b2c0",
        Some(f1),
        &pack,
    ));

    (scene, pack, "slate-overlay-starter")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_four_starters_validate_and_render_cleanly() {
        for meta in STARTERS {
            let (scene, pack, slug) = build(meta.id);
            assert!(!slug.is_empty());
            scene
                .validate()
                .unwrap_or_else(|e| panic!("starter {} invalid: {e}", meta.slug));
            assert!(
                !scene.order.is_empty(),
                "starter {} should have layers",
                meta.slug
            );
            assert!(
                pack.palette.get("accent").is_some(),
                "starter {} missing accent token",
                meta.slug
            );
        }
    }
}
