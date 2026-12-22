//! Render hot-path timings on a 700-layer scene with clipping masks and a warped 3×3 mesh.
//! `perf_report` prints the numbers (`--ignored --nocapture`); the regression test checks ratios
//! only, so it stays stable under parallel test runs.

use std::time::Instant;

use crate::mesh::{MeshGradient, MeshPoint};
use crate::scene::{Id, Node, Scene};

/// 10 clipping frames × 70 layers: every 10th layer is a sibling mask (one hidden), one
/// layer per frame carries a warped 3×3 mesh fill, and one nested clipping frame per frame.
pub(crate) fn big_scene() -> Scene {
    let mut s = Scene::default();
    for f in 0..10 {
        let fx = f as f64 * 420.0;
        let mut frame = Node::new("Frame", fx, 0.);
        frame.d = "M0 0H400V300H0Z".into();
        frame.fill = "#ffffff".into();
        frame.clip_content = true;
        let fid = s.add(frame);
        let mut inner = Node::new("Frame", fx + 20.0, 20.0);
        inner.d = "M0 0H360V260H0Z".into();
        inner.fill = "none".into();
        inner.clip_content = true;
        inner.parent = Some(fid);
        let iid = s.add(inner);
        for i in 0..68 {
            let x = fx + (i % 10) as f64 * 38.0;
            let y = (i / 10) as f64 * 40.0;
            let mut n = Node::new("Shape", x, y);
            n.d = "M0 0H60V50H0Z".into();
            n.fill = "#336699".into();
            n.parent = Some(if i % 3 == 0 { iid } else { fid });
            if i % 10 == 0 {
                n.is_mask = true;
                n.hidden = i == 20;
            }
            if i == 5 {
                n.mesh = Some(warped_mesh());
                n.fill = "none".into();
            }
            if (40..55).contains(&i) {
                n.groups = vec![crate::scene::Group {
                    id: format!("g{f}"),
                    name: "Group".into(),
                }];
            }
            s.add(n);
        }
    }
    s
}

pub(crate) fn warped_mesh() -> MeshGradient {
    let colors = [
        "#ff0000", "#00ff00", "#0000ff", "#ffff00", "#ff00ff", "#00ffff", "#ffffff", "#000000",
        "#808080",
    ];
    let mut pts = Vec::new();
    for r in 0..3 {
        for c in 0..3 {
            let (mut x, mut y) = (c as f64 / 2.0, r as f64 / 2.0);
            if r == 1 && c == 1 {
                x += 0.12;
                y -= 0.08;
            }
            if r == 0 && c == 1 {
                x -= 0.1;
            }
            pts.push(MeshPoint {
                x,
                y,
                color: colors[r * 3 + c].into(),
            });
        }
    }
    MeshGradient::new(3, 3, pts).unwrap()
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.0
}

#[test]
#[ignore = "timing report: cargo test perf_report -- --ignored --nocapture"]
fn perf_report() {
    let p = crate::pack::editorial_warm();
    let mesh = warped_mesh();
    let s = big_scene();
    assert_eq!(s.order.len(), 700);
    // A 1024 × 768 doc px fill at scale 1, sized as export and GPU paths size it.
    let (w, h) = MeshGradient::raster_size(1024.0, 768.0, 1.0);
    let t = Instant::now();
    std::hint::black_box(mesh.render(&p.palette, w, h));
    eprintln!("mesh render cold {w}x{h}: {:.2} ms", ms(t));
    let t = Instant::now();
    for _ in 0..10 {
        std::hint::black_box(mesh.render(&p.palette, w, h));
    }
    eprintln!("mesh render 10x uncached: {:.2} ms", ms(t));
    let t = Instant::now();
    std::hint::black_box(mesh.render_cached(&p.palette, w, h));
    eprintln!("mesh render_cached cold: {:.2} ms", ms(t));
    let t = Instant::now();
    for _ in 0..10 {
        std::hint::black_box(mesh.render_cached(&p.palette, w, h));
    }
    eprintln!("mesh render_cached 10x warm: {:.4} ms", ms(t));
    let t = Instant::now();
    let found: Vec<Option<Id>> = s.order.iter().map(|&id| s.active_mask_for(id)).collect();
    eprintln!(
        "active_mask_for x700: {:.3} ms ({} masked)",
        ms(t),
        found.iter().flatten().count()
    );
    let t = Instant::now();
    let map = s.active_masks_map();
    eprintln!("active_masks_map: {:.3} ms ({} masked)", ms(t), map.len());
    let t = Instant::now();
    std::hint::black_box(s.ancestor_index());
    eprintln!("ancestor_index: {:.3} ms", ms(t));
    let t = Instant::now();
    let report = crate::lint::check(&s, &p);
    eprintln!(
        "lint::check 700 layers: {:.2} ms ({} findings)",
        ms(t),
        report.findings.len()
    );
    let t = Instant::now();
    let im = crate::output::raster(&s, &p, 1., false, 1., false).unwrap();
    eprintln!(
        "output::raster 700 layers {}x{} cold: {:.2} ms",
        im.width(),
        im.height(),
        ms(t)
    );
    let t = Instant::now();
    std::hint::black_box(crate::output::raster(&s, &p, 1., false, 1., false).unwrap());
    eprintln!("output::raster 700 layers warm: {:.2} ms", ms(t));
}

/// The naive per-node parent walk the renderers used before [`Scene::ancestor_index`].
fn walk(s: &Scene, id: Id) -> (bool, Vec<Id>) {
    let mut clips = Vec::new();
    let mut cur = s.nodes[id].parent;
    while let Some(pid) = cur {
        let pn = &s.nodes[pid];
        if pn.hidden {
            return (true, clips);
        }
        if pn.clip_content {
            clips.push(pid);
        }
        cur = pn.parent;
    }
    (false, clips)
}

#[test]
fn active_masks_map_and_ancestor_index_match_per_node_walks() {
    let mut s = big_scene();
    // A hidden clipping frame and a mask that later becomes the only one in its scope.
    let hidden_frame = s
        .order
        .iter()
        .copied()
        .find(|&id| s.nodes[id].is_frame() && s.nodes[id].parent.is_some())
        .unwrap();
    s.nodes[hidden_frame].hidden = true;
    let check = |s: &Scene| {
        let map = s.active_masks_map();
        let idx = s.ancestor_index();
        let mut masked = 0;
        for &id in &s.order {
            assert_eq!(
                map.get(&id).copied(),
                s.active_mask_for(id),
                "mask for {id:?}"
            );
            masked += usize::from(map.contains_key(&id));
            let (hidden, clips) = walk(s, id);
            assert_eq!(idx.ancestor_hidden(id), hidden, "hidden for {id:?}");
            if !hidden {
                assert_eq!(idx.clips(id).collect::<Vec<_>>(), clips, "clips for {id:?}");
            }
        }
        masked
    };
    let before = check(&s);
    assert!(before > 400, "{before}");
    // Hide every mask: nothing stays masked.
    for id in s.order.clone() {
        if s.nodes[id].is_mask {
            s.nodes[id].hidden = true;
        }
    }
    assert_eq!(check(&s), 0);
}

#[test]
fn render_cached_hits_and_invalidates() {
    let mut p = crate::pack::editorial_warm();
    let mut mesh = warped_mesh();
    mesh.points[4].color = "accent".into();
    let fresh = mesh.render(&p.palette, 64, 48);
    let a = mesh.render_cached(&p.palette, 64, 48);
    let b = mesh.render_cached(&p.palette, 64, 48);
    assert_eq!(a.data.data(), fresh.as_raw().as_slice());
    assert_eq!(a.data.id(), b.data.id(), "a hit returns the same image");
    assert_eq!((a.width, a.height), (64, 48));
    p.palette.accent = "#00ff88".into();
    let c = mesh.render_cached(&p.palette, 64, 48);
    assert_ne!(c.data.id(), a.data.id(), "a palette change re-renders");
    assert_eq!(
        c.data.data(),
        mesh.render(&p.palette, 64, 48).as_raw().as_slice()
    );
    mesh.points[4].x += 0.05;
    let d = mesh.render_cached(&p.palette, 64, 48);
    assert_ne!(d.data.id(), c.data.id(), "a moved point re-renders");
    assert_eq!(
        d.data.data(),
        mesh.render(&p.palette, 64, 48).as_raw().as_slice()
    );
    assert_ne!(
        mesh.render_cached(&p.palette, 32, 48).data.id(),
        d.data.id(),
        "size is part of the key"
    );
}

#[test]
fn hot_paths_keep_their_speedups() {
    // Ratios, not absolute times, so parallel test runs and slow machines don't flake.
    let p = crate::pack::editorial_warm();
    let s = big_scene();
    // Fastest of several runs each, so a busy machine skews neither side.
    let fastest = |f: &dyn Fn()| {
        (0..7)
            .map(|_| {
                let t = Instant::now();
                f();
                t.elapsed()
            })
            .min()
            .unwrap()
    };
    let per_node = fastest(&|| {
        for &id in &s.order {
            std::hint::black_box(s.active_mask_for(id));
        }
    });
    let one_pass = fastest(&|| {
        std::hint::black_box(s.active_masks_map());
    });
    assert!(
        per_node > one_pass * 3,
        "mask map {one_pass:?} vs per-node {per_node:?}"
    );

    let mut mesh = warped_mesh();
    mesh.points[0].y = 0.013; // a key no other test renders
    let (w, h) = MeshGradient::raster_size(1024.0, 768.0, 1.0);
    assert_eq!((w, h), (256, 192));
    let t = Instant::now();
    std::hint::black_box(mesh.render_cached(&p.palette, w, h));
    let cold = t.elapsed();
    let t = Instant::now();
    for _ in 0..10 {
        std::hint::black_box(mesh.render_cached(&p.palette, w, h));
    }
    let warm = t.elapsed() / 10;
    assert!(cold > warm * 100, "mesh cold {cold:?} vs warm {warm:?}");
}
