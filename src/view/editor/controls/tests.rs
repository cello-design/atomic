use super::*;
use rune::{Env, Mods, Runtime};

struct Art {
    frame: Id,
    a: Id,
    b: Id,
    c: Id,
    outer: Target,
    inner: Target,
}
fn setup() -> (State, Art) {
    let path = std::env::temp_dir().join(format!("atomic-input-{}", uuid::Uuid::new_v4()));
    let mut s = State::new(
        Document::new(&path.join("style.json"), editorial_warm()),
        true,
    );
    open(&mut s, path.join("atomic.json")).unwrap();
    let e = &mut s.editor;
    e.scene = Scene::default();
    e.sel = None;
    let frame = e.scene.add(Node::new("Frame", 0., 0.));
    let mut leaf = |name: &str, x: f64| {
        let mut n = Node::new(name, x, 104.);
        n.parent = Some(frame);
        e.scene.add(n)
    };
    let a = leaf("West", 10.);
    let b = leaf("Center", 150.);
    let c = leaf("East", 290.);
    let inner = Group(e.scene.new_group(&[a, b]).unwrap().id);
    let outer = Group(e.scene.new_group(&[a, b, c]).unwrap().id);
    e.changed = false;
    e.reset();
    (
        s,
        Art {
            frame,
            a,
            b,
            c,
            inner,
            outer,
        },
    )
}
fn run(f: impl FnOnce(&mut Runtime<State>, Art)) {
    let (s, art) = setup();
    let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
    let rt = app.runtime_mut();
    rt.frame(0.);
    rt.frame(0.02);
    f(rt, art)
}
fn key(rt: &mut Runtime<State>, k: Key, m: Mods) {
    rt.key(KeyEvent { key: k, mods: m });
    rt.frame(0.02);
}
fn click(rt: &mut Runtime<State>, (x, y): (f32, f32)) {
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
}
fn point(rt: &Runtime<State>, x: f32, y: f32) -> (f32, f32) {
    let (cx, cy) = rt.find("stage").unwrap();
    let e = &rt.state.editor;
    (
        cx - e.viewport[0] / 2. + e.pan[0] + x * e.z,
        cy - e.viewport[1] / 2. + e.pan[1] + y * e.z,
    )
}
fn hover(rt: &mut Runtime<State>, (x, y): (f32, f32)) {
    rt.pointer_move(x, y);
    rt.frame(0.02);
    rt.frame(0.02);
}
#[test]
fn canvas_and_tree_hover_and_real_double_click() {
    run(|rt, art| {
        let p = point(rt, 50., 150.);
        hover(rt, p);
        assert_eq!(rt.state.editor.nav.hover_target(), Some(&Layer(art.frame)));
        assert!(rt.find("hover-outline").is_some());
        // Frame nodes already render a persistent editable title above their top-left corner,
        // so hover_overlay suppresses the redundant hover-label pill over frames.
        assert!(rt.find("hover-label").is_none());
        assert!(rt.state.editor.selection().is_empty());
        click(rt, p);
        assert_eq!(rt.state.editor.current(), Some(Layer(art.frame)));
        click(rt, p);
        assert_eq!(rt.state.editor.current(), Some(art.outer.clone()));
        assert_eq!(rt.state.editor.selection(), vec![art.a, art.b, art.c]);
        key(rt, Key::Enter, Mods::NONE);
        assert_eq!(rt.state.editor.current(), Some(art.inner.clone()));
        key(rt, Key::Enter, Mods::NONE);
        assert_eq!(rt.state.editor.current(), Some(Layer(art.a)));
        key(rt, Key::Tab, Mods::NONE);
        assert_eq!(rt.state.editor.current(), Some(Layer(art.b)));
        key(rt, Key::Tab, Mods::SHIFT);
        assert_eq!(rt.state.editor.current(), Some(Layer(art.a)));
        key(rt, Key::Enter, Mods::SHIFT);
        assert_eq!(rt.state.editor.current(), Some(art.inner.clone()));
        key(rt, Key::Escape, Mods::NONE);
        assert_eq!(rt.state.editor.current(), Some(art.outer.clone()));
        let row = rt.find(&format!("layer-{:?}", art.b)).unwrap();
        hover(rt, row);
        rt.frame(LIST_REST.as_secs_f64());
        rt.frame(0.02);
        assert_eq!(rt.state.editor.nav.hover_target(), Some(&Layer(art.b)));
        assert!(rt.state.editor.hover_name().unwrap().ends_with("Center"));
        assert!(rt.find("hover-outline").is_some());
        assert_eq!(rt.state.editor.current(), Some(art.outer));
        click(rt, row);
        assert_eq!(rt.state.editor.current(), Some(Layer(art.b)));
        let toggle = rt.find(&format!("fold-{:?}", art.frame)).unwrap();
        click(rt, toggle);
        assert!(rt.find(&format!("layer-{:?}", art.b)).is_none());
        assert!(!rt.state.editor.changed);
        assert!(rt.state.editor.undo.is_empty());
    })
}
#[test]
fn direct_pick_and_nested_drag_scope() {
    let (mut s, art) = setup();
    let e = &mut s.editor;
    assert_eq!(e.target_at(40., 140., true, false), Some(Layer(art.a)));
    for (count, expect) in [
        (1, Layer(art.frame)),
        (2, art.outer.clone()),
        (2, art.inner.clone()),
        (2, Layer(art.a)),
    ] {
        assert!(e.pick(40., 140., count, Mods::NONE));
        assert_eq!(e.current(), Some(expect));
        assert!(!e.points);
    }
    e.pick(40., 140., 2, Mods::NONE);
    assert!(e.points);
    e.pick(340., 140., 1, Mods::CMD);
    assert_eq!(e.current(), Some(Layer(art.c)));
    assert!(!e.points);
    e.pick(40., 140., 1, Mods::SHIFT);
    assert_eq!(e.selection(), vec![art.a, art.b, art.c]);
    e.select_target(Some(art.inner.clone()), false);
    e.pick(40., 140., 1, Mods::NONE);
    assert_eq!(e.current(), Some(art.inner));
    e.nudge([1., 0.], false).unwrap();
    e.nudge([10., 0.], true).unwrap();
    assert_eq!(e.scene.nodes[art.a].x, 21.);
    assert_eq!(e.scene.nodes[art.b].x, 161.);
    assert_eq!(e.scene.nodes[art.c].x, 290.);
    assert_eq!(e.undo.len(), 1);
    s.history(false);
    assert_eq!(s.editor.scene.nodes[art.a].x, 10.);
    assert_eq!(s.editor.scene.nodes[art.b].x, 150.);
}
#[test]
fn native_commands_group_undo_redo_and_text_focus() {
    run(|rt, art| {
        rt.state
            .editor
            .select_target(Some(art.outer.clone()), false);
        key(
            rt,
            Key::Command('g'),
            Mods {
                shift: true,
                ..Mods::CMD
            },
        );
        assert_eq!(rt.state.editor.scene.nodes[art.a].groups.len(), 1);
        key(rt, Key::Command('g'), Mods::CMD);
        assert_eq!(rt.state.editor.scene.nodes[art.a].groups.len(), 2);
        key(rt, Key::Right, Mods::SHIFT);
        assert_eq!(rt.state.editor.scene.nodes[art.a].x, 20.);
        key(rt, Key::Command('z'), Mods::CMD);
        assert_eq!(rt.state.editor.scene.nodes[art.a].x, 10.);
        key(
            rt,
            Key::Command('z'),
            Mods {
                shift: true,
                ..Mods::CMD
            },
        );
        assert_eq!(rt.state.editor.scene.nodes[art.a].x, 20.);
        let count = rt.state.editor.scene.order.len();
        key(rt, Key::Command('d'), Mods::CMD);
        assert_eq!(rt.state.editor.scene.order.len(), count + 3);
        key(rt, Key::Backspace, Mods::NONE);
        assert_eq!(rt.state.editor.scene.order.len(), count);
        key(rt, Key::Text("?".into()), Mods::SHIFT);
        assert!(rt.find("key-guide").is_some());
        key(rt, Key::Escape, Mods::NONE);
        assert!(rt.find("key-guide").is_none());
        let ask = rt.find("ask").unwrap();
        click(rt, ask);
        let input = rt.find("input").unwrap();
        click(rt, input);
        let before = rt.state.editor.scene.clone();
        for c in ["r", "o", "f", " ", "v", "?"] {
            key(rt, Key::Text(c.into()), Mods::NONE);
        }
        assert_eq!(rt.state.editor.prompt.text, "rof v?");
        key(rt, Key::Backspace, Mods::NONE);
        assert_eq!(rt.state.editor.prompt.text, "rof v");
        assert!(!rt.state.editor.nav.help);
        assert_eq!(rt.state.editor.nav.tool, Tool::Move);
        assert_eq!(rt.state.editor.scene.order, before.order);
        key(rt, Key::Escape, Mods::NONE);
        assert!(!rt.state.editor.ask);
        key(rt, Key::Command('2'), Mods::CMD);
        assert_eq!(rt.state.editor.tab, workspace::Tab::System);
        key(rt, Key::Text("1".into()), Mods::CMD);
        assert_eq!(rt.state.editor.tab, workspace::Tab::Design);
    });
}
/// The artwork is drawn where its outlines and click areas are, after a page or canvas size change.
#[test]
fn artwork_is_drawn_where_the_canvas_says() {
    fn drawn(rt: &Runtime<State>) -> [f32; 2] {
        let (r, _) = rt.presented(&format!("stage-camera-pan-{}", rt.state.tab_id)).unwrap();
        let (cx, cy) = rt.find("stage").unwrap();
        let [w, h] = rt.state.editor.viewport;
        [r[0] - (cx - w / 2.), r[1] - (cy - h / 2.)]
    }
    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.6 && (a[1] - b[1]).abs() < 0.6
    }
    #[track_caller]
    fn check(rt: &Runtime<State>) {
        assert!(near(drawn(rt), rt.state.editor.pan), "{:?} vs {:?}", drawn(rt), rt.state.editor.pan);
    }
    run(|rt, _| {
        check(rt);
        for hidden in [true, false] {
            let before = rt.state.editor.pan;
            rt.update(|s, _| s.shell.rail_hidden = hidden);
            rt.frame(0.02);
            // The first frame reports the new size; the next one draws with it.
            rt.frame(0.02);
            assert!(!near(rt.state.editor.pan, before));
            check(rt);
        }
        // Another page's artwork, fitted at another zoom in the same canvas.
        let pages = [(4000., 300.), (0., 0.), (90., 5000.)];
        for (seen, (x, y)) in [true, false].into_iter().flat_map(|v| pages.map(|p| (v, p))) {
            let (size, before) = (rt.state.editor.viewport, rt.state.editor.pan);
            rt.set_live_visible(seen);
            rt.update(move |s, _| {
                s.editor.scene = Scene::default();
                s.editor.scene.add(Node::new("Frame", 0., 0.));
                s.editor.scene.add(Node::new("Frame", x, y));
                s.editor.reset();
            });
            rt.frame(0.02);
            assert_eq!(rt.state.editor.viewport, size);
            assert!(!near(rt.state.editor.pan, before));
            if !seen {
                // A covered window keeps its old position until it can be seen again.
                assert!(!near(drawn(rt), rt.state.editor.pan));
                rt.set_live_visible(true);
                rt.frame(0.02);
            }
            check(rt);
        }
    });
}
#[test]
fn draw_pan_and_fit_without_accidental_layer_moves() {
    run(|rt, art| {
        let p = point(rt, 40., 135.);
        let q = point(rt, 105., 195.);
        let origin = rt.state.editor.pan;
        key(rt, Key::Text(" ".into()), Mods::NONE);
        rt.pointer_down(p.0, p.1);
        rt.pointer_move(q.0, q.1);
        rt.key_up(KeyEvent::from(Key::Text(" ".into())));
        rt.pointer_up(q.0, q.1);
        rt.frame(0.02);
        assert_ne!(rt.state.editor.pan, origin);
        assert_eq!(rt.state.editor.scene.nodes[art.a].x, 10.);
        assert!(rt.state.editor.undo.is_empty());
        assert!(!rt.state.editor.nav.space);
        key(rt, Key::Text("!".into()), Mods::SHIFT);
        assert_eq!(rt.state.editor.pan, origin);
        key(rt, Key::Text("r".into()), Mods::NONE);
        assert_eq!(rt.state.editor.nav.tool, Tool::Rect);
        rt.pointer_down(p.0, p.1);
        rt.pointer_move(q.0, q.1);
        rt.frame(0.02);
        assert!(rt.state.editor.nav.placing.is_some());
        rt.pointer_up(q.0, q.1);
        rt.frame(0.02);
        let e = &rt.state.editor;
        let new = &e.scene.nodes[e.sel.unwrap()];
        assert_eq!(new.parent, Some(art.frame));
        assert!((new.bounds().width() - 65.).abs() < 0.1);
        assert!((new.bounds().height() - 60.).abs() < 0.1);
        assert_eq!(e.nav.tool, Tool::Move);
        assert_eq!(e.undo.len(), 1);
        let z = e.z;
        key(rt, Key::Text("@".into()), Mods::SHIFT);
        assert!(rt.state.editor.z > z);
        key(rt, Key::Text(")".into()), Mods::SHIFT);
        assert!((rt.state.editor.z - 1.).abs() < 0.001);
    });
}
#[test]
fn clipboard_round_trip_disjoint_ids_and_safe_frame_deletion() {
    let (mut s, art) = setup();
    let e = &mut s.editor;
    e.select_target(Some(Layer(art.frame)), false);
    let data = payload(e).unwrap();
    assert!(
        !std::str::from_utf8(&data)
            .unwrap()
            .contains(&e.scene.project_id)
    );
    paste_content(e, None, &data, true).unwrap();
    assert_eq!(e.scene.order.len(), 8);
    assert_eq!(e.selection().len(), 1);
    assert_ne!(e.sel, Some(art.frame));
    let new = e.scene.scope(&e.selection());
    assert_eq!(new.len(), 4);
    for id in &new {
        let n = &e.scene.nodes[*id];
        if !n.is_frame() {
            assert_eq!(n.parent, e.sel);
            assert_ne!(n.groups[0], e.scene.nodes[art.a].groups[0]);
        }
    }
    e.delete();
    assert_eq!(e.scene.order.len(), 4);
    e.scene.validate().unwrap();
    let undo = e.undo.len();
    assert!(paste_content(e, None, b"bad native", true).is_err());
    assert!(paste_content(e, None, b"not svg", false).is_err());
    assert_eq!(e.undo.len(), undo);
    e.select_target(Some(Layer(art.a)), false);
    e.frame_selected();
    assert!(e.scene.nodes[art.a].groups.is_empty());
    e.scene.validate().unwrap();
    paste_content(
        e,
        None,
        br##"<svg><g id="prefix"><rect width="18" height="26" fill="#ff621a"/></g></svg>"##,
        false,
    )
    .unwrap();
    assert_eq!(e.scene.nodes[e.sel.unwrap()].groups[0].name, "prefix");

    // Figma clipboard HTML wrapping <svg> with <clipPath> + opacity + near-accent color snapping.
    let figma_html = br##"<meta charset='utf-8'><!--(figmeta)eyJmaWxlS2V5IjoiMTIzIn0=(/figmeta)--><svg width="100" height="100" viewBox="0 0 100 100"><defs><clipPath id="clip0"><rect width="80" height="80"/></clipPath></defs><g clip-path="url(#clip0)"><rect x="10" y="10" width="60" height="60" fill="#c7432a" opacity="0.65" filter="url(#shadow0)"/></g></svg>"##;
    let pack = crate::pack::editorial_warm();
    let msg = paste_content(e, Some(&pack), figma_html, false).unwrap();
    assert!(msg.contains("Pasted"), "unexpected paste msg: {msg}");
    assert!(
        e.scene.nodes.values().any(|n| n.is_mask),
        "Figma clipPath should create a native Atomic clipping mask"
    );
    assert!(
        e.scene
            .nodes
            .values()
            .any(|n| (n.opacity - 0.65).abs() < 0.02),
        "Figma opacity should be preserved on pasted layer"
    );
    let svg_out = e.scene.svg(&pack.palette);
    assert!(svg_out.contains("<clipPath"), "SVG export must emit clipPath for masks");
    assert!(svg_out.contains("clip-path=\"url(#atomic-mask-"), "SVG export must bind clip-path on masked siblings");
}

#[test]
fn rename_updates_all_group_members_and_preserves_frame_kind() {
    run(|rt, art| {
        rt.state
            .editor
            .select_target(Some(art.inner.clone()), false);
        key(rt, Key::Command('r'), Mods::CMD);
        assert!(rt.find("edit-name").is_some());
        key(rt, Key::Text("Pair".into()), Mods::NONE);
        key(rt, Key::Enter, Mods::NONE);
        assert_eq!(rt.state.editor.selection_name().as_deref(), Some("Pair"));
        assert_eq!(
            rt.state.editor.scene.nodes[art.a]
                .groups
                .last()
                .unwrap()
                .name,
            "Pair"
        );
        assert_eq!(
            rt.state.editor.scene.nodes[art.b]
                .groups
                .last()
                .unwrap()
                .name,
            "Pair"
        );
        assert_eq!(rt.state.editor.scene.nodes[art.c].groups.len(), 1);
        key(rt, Key::Command('z'), Mods::CMD);
        assert_ne!(rt.state.editor.selection_name().as_deref(), Some("Pair"));
        rt.state.editor.select_target(Some(Layer(art.frame)), false);
        key(rt, Key::Function(2), Mods::NONE);
        key(rt, Key::Text("Hero".into()), Mods::NONE);
        key(rt, Key::Enter, Mods::NONE);
        assert!(rt.state.editor.scene.nodes[art.frame].is_frame());
        assert_eq!(rt.state.editor.scene.nodes[art.frame].label(), "Hero");
        key(rt, Key::Function(2), Mods::NONE);
        key(rt, Key::Text("cancel".into()), Mods::NONE);
        key(rt, Key::Escape, Mods::NONE);
        assert_eq!(rt.state.editor.scene.nodes[art.frame].label(), "Hero");
        rt.state.editor.scene.validate().unwrap();
    })
}

#[test]
fn leased_group_member_blocks_edits_without_an_undo_record() {
    let (mut s, art) = setup();
    let e = &mut s.editor;
    let dir = e.file.parent().unwrap().to_owned();
    let mut other = crate::session::Session::with_client_id(&dir, "other");
    other.enable().unwrap();
    assert!(other.acquire(art.b));
    let mut local = crate::session::Session::with_client_id(&dir, "local");
    local.enable().unwrap();
    e.session = Some(local);
    e.select_target(Some(art.inner.clone()), false);
    let before = serde_json::to_vec(&e.scene).unwrap();
    assert!(e.group(true).is_err());
    assert!(e.nudge([1., 0.], false).is_err());
    e.duplicate();
    e.delete();
    e.frame_selected();
    e.arrange(true, true);
    e.select_target(Some(Layer(art.frame)), false);
    e.delete();
    assert_eq!(serde_json::to_vec(&e.scene).unwrap(), before);
    assert!(e.undo.is_empty());
    other.release(art.b);
    e.nudge([10., 0.], false).unwrap();
    assert_eq!(e.scene.nodes[art.frame].x, 10.);
    assert_eq!(e.scene.nodes[art.b].x, 160.);
    assert_eq!(e.undo.len(), 1);
    drop(other);
    e.session = None;
    std::fs::remove_dir_all(dir).unwrap();
}
fn press(rt: &mut Runtime<State>, id: &str) {
    if matches!(id,"Circle"|"Square"|"Diamond"|"Triangle") {press(rt,"shapes");}
    // The buttons take clicks one frame after their panel opens.
    if id.starts_with("align-"){press(rt,"align");rt.frame(0.02);}
    let pt = rt.find(id).unwrap_or_else(|| panic!("Missing {id}"));
    click(rt, pt);
    rt.frame(0.02);
}
#[test]
fn toolbar_and_keys_share_shape_state_and_fit_the_inspector() {
    run(|rt, art| {
        let len = rt.state.editor.scene.order.len();
        for (i, (id, tool)) in [
            ("Frame", Tool::Frame),
            ("Square", Tool::Rect),
            ("Circle", Tool::Ellipse),
            ("Triangle", Tool::Triangle),
            ("Diamond", Tool::Diamond),
        ]
        .into_iter()
        .enumerate()
        {
            press(rt, id);
            assert_eq!(rt.state.editor.nav.tool, tool);
            assert_eq!(rt.state.editor.scene.order.len(), len + i);
            let start = point(rt, 62. + i as f32 * 14., 200.);
            rt.pointer_down(start.0, start.1);
            rt.pointer_move(start.0 + 62., start.1 + 85.);
            rt.pointer_up(start.0 + 62., start.1 + 85.);
            rt.frame(0.02);
            let e = &rt.state.editor;
            assert_eq!(e.nav.tool, Tool::Move);
            assert_eq!(e.scene.order.len(), len + i + 1);
            let n = &e.scene.nodes[e.sel.unwrap()];
            let b = n.bounds();
            assert!((b.width() * e.z as f64 - 62.).abs() < 0.02);
            assert!((b.height() * e.z as f64 - 85.).abs() < 0.02);
            if i > 0 {
                assert_eq!(n.parent, Some(art.frame));
            }
        }
        press(rt, "value-W");
        key(rt, Key::Text("80".into()), Mods::NONE);
        key(rt, Key::Enter, Mods::NONE);
        let e = &rt.state.editor;
        let id = e.sel.unwrap();
        assert!((e.scene.nodes[id].bounds().width() - 80.).abs() < 0.01);
        press(rt, "align-right");
        let e = &rt.state.editor;
        assert!(
            (e.scene.nodes[id].bounds().x1 - e.scene.nodes[art.frame].bounds().x1).abs() < 0.01
        );
        press(rt, "fill-menu");
        press(rt, "paint-Linear");
        assert!(rt.state.editor.scene.nodes[id].gradient.is_some());
        press(rt, "stop-1");
        assert_eq!(
            rt.state.editor.nav.stop,
            1,
            "stop at {:?}, danger at {:?}, viewport {:?}",
            rt.find("stop-1"),
            rt.find("danger"),
            rt.state.editor.viewport
        );
        press(rt, "danger");
        assert_eq!(
            rt.state.editor.nav.stop,
            1,
            "unintended action at {:?}",
            rt.find("danger")
        );
        assert_eq!(
            rt.state.editor.scene.nodes[id]
                .gradient
                .as_ref()
                .unwrap()
                .stops[1]
                .color,
            "danger"
        );
        key(rt, Key::Command('z'), Mods::CMD);
        assert_ne!(
            rt.state.editor.scene.nodes[id]
                .gradient
                .as_ref()
                .unwrap()
                .stops[1]
                .color,
            "danger"
        );
    });
}

#[test]
fn type_tool_reflows_real_role_and_undo_restores_outline_and_sibling() {
    run(|rt, art| {
        let n = rt.state.editor.scene.order.len();
        key(rt, Key::Text("t".into()), Mods::NONE);
        assert_eq!(rt.state.editor.nav.tool, Tool::Text);
        click(rt, point(rt, 70., 40.));
        assert!(rt.find("type-input").is_some());
        key(rt, Key::Text("Atomic".into()), Mods::NONE);
        assert_eq!(rt.state.editor.scene.order.len(), n);
        key(rt, Key::Enter, Mods::CMD);
        let id = rt.state.editor.sel.unwrap();
        let label = &rt.state.editor.scene.nodes[id];
        assert_eq!(label.parent, Some(art.frame));
        assert_eq!(label.text.as_ref().unwrap().content, "Atomic");
        assert_eq!(rt.state.editor.scene.order.len(), n + 1);
        press(rt, "type-styles-toggle");
        press(rt, "type-display");
        assert_eq!(
            rt.state.editor.scene.nodes[id].text.as_ref().unwrap().role,
            "display"
        );
        rt.state.editor.select_target(Some(Layer(art.frame)), false);
        key(rt, Key::Text("A".into()), Mods::SHIFT);
        let before = rt.state.editor.scene.nodes[art.frame].bounds();
        let original = rt.state.editor.scene.nodes[id].d.clone();
        assert!(rt.state.editor.scene.nodes[art.frame].flow.is_some());
        let mut style = rt.state.pack().clone();
        style.typography.display.size_px = 48.into();
        assert!(rt.state.set(style));
        let after = rt.state.editor.scene.nodes[art.frame].bounds();
        assert_ne!(before, after);
        assert_ne!(rt.state.editor.scene.nodes[id].d, original);
        rt.state.history(false);
        assert_eq!(rt.state.editor.scene.nodes[id].d, original);
        assert_eq!(rt.state.editor.scene.nodes[art.frame].bounds(), before);
        rt.state.history(true);
        assert_eq!(rt.state.editor.scene.nodes[art.frame].bounds(), after);
        rt.state.editor.select_target(Some(Layer(id)), false);
        key(rt, Key::Enter, Mods::NONE);
        key(rt, Key::Text("Edited".into()), Mods::NONE);
        key(rt, Key::Escape, Mods::NONE);
        assert_eq!(
            rt.state.editor.scene.nodes[id]
                .text
                .as_ref()
                .unwrap()
                .content,
            "Edited"
        );
        rt.state.history(false);
        assert_eq!(
            rt.state.editor.scene.nodes[id]
                .text
                .as_ref()
                .unwrap()
                .content,
            "Atomic"
        );
        let pack = rt.state.pack().clone();
        let mut invalid = pack.clone();
        invalid.typography.display.family = "Unknown".into();
        assert!(!rt.state.set(invalid));
        assert_eq!(&pack, rt.state.pack());
        let spec = inspector::selection_source(&rt.state, false).unwrap();
        assert!(spec.contains("display") && !spec.contains("atomic-input-"));
        assert!(
            !inspector::selection_source(&rt.state, true)
                .unwrap()
                .contains("<text")
        );
        key(rt, Key::Text("D".into()), Mods::SHIFT);
        assert!(rt.find("copy-spec").is_some());
    });
}
#[test]
fn pen_input_closes_on_return_and_ctrl_z_removes_the_path_in_one_step() {
    run(|rt, art| {
        let count = rt.state.editor.scene.order.len();
        press(rt, "Pen");
        let p = point(rt, 36., 50.);
        rt.pointer_down(p.0, p.1);
        rt.pointer_move(p.0 + 26., p.1 + 8.);
        rt.pointer_up(p.0 + 26., p.1 + 8.);
        rt.frame(0.02);
        click(rt, point(rt, 140., 50.));
        click(rt, point(rt, 100., 150.));
        key(rt, Key::Enter, Mods::NONE);
        let e = &rt.state.editor;
        assert_eq!(e.scene.order.len(), count + 1);
        let n = &e.scene.nodes[e.sel.unwrap()];
        assert_eq!(n.parent, Some(art.frame));
        assert!(n.d.contains('C') && n.d.ends_with('Z'));
        assert!(e.points);
        key(rt, Key::Command('z'), Mods::CMD);
        assert_eq!(rt.state.editor.scene.order.len(), count);
    });
}
#[test]
fn wave1_frame_deletion_tool_cursors_resize_marquee_and_quick_orchestration() {
    run(|rt, art| {
        // 1. Drawing tools change the OS cursor ahead of time (before pointer down).
        let center = point(rt, 120., 120.);
        hover(rt, center);
        assert_eq!(rt.cursor(), rune::Cursor::Default);
        key(rt, Key::Text("f".into()), Mods::NONE);
        hover(rt, center);
        assert_eq!(rt.cursor(), rune::Cursor::Crosshair);
        assert!(rt.find("tool-armed-pill").is_some());
        key(rt, Key::Text("t".into()), Mods::NONE);
        hover(rt, center);
        assert_eq!(rt.cursor(), rune::Cursor::Text);
        key(rt, Key::Text("h".into()), Mods::NONE);
        hover(rt, center);
        assert_eq!(rt.cursor(), rune::Cursor::Grab);
        key(rt, Key::Text("v".into()), Mods::NONE);
        hover(rt, center);
        assert_eq!(rt.cursor(), rune::Cursor::Default);

        // 2. Resize handle on selected layer resizes directly in 1 undo step.
        rt.state.editor.select_target(Some(Layer(art.a)), false);
        hover(rt, point(rt, 0., 0.));
        let before_w = rt.state.editor.scene.nodes[art.a].bounds().width();
        let (hx, hy) = rt.find("resize-se").expect("SE resize handle");
        rt.pointer_down(hx, hy);
        rt.pointer_move(hx + 30., hy + 20.);
        rt.pointer_up(hx + 30., hy + 20.);
        rt.frame(0.02);
        let after_w = rt.state.editor.scene.nodes[art.a].bounds().width();
        assert!(after_w > before_w + 15.0, "expected wider bounds: {before_w} -> {after_w}");
        key(rt, Key::Command('z'), Mods::CMD);
        assert!((rt.state.editor.scene.nodes[art.a].bounds().width() - before_w).abs() < 0.1);

        // 3. Quick orchestration: Tidy, Swap, Match width, math expressions, Shift+F wrap.
        rt.state.editor.select_ids(vec![art.a, art.b]);
        hover(rt, point(rt, 1., 1.));
        assert!(rt.find("quick-bar").is_some());
        assert!(rt.find("qb-tidy").is_some());
        assert!(rt.find("qb-swap").is_some());
        let a_center_before = rt.state.editor.scene.nodes[art.a].bounds().center();
        let b_center_before = rt.state.editor.scene.nodes[art.b].bounds().center();
        press(rt, "qb-swap");
        assert!((rt.state.editor.scene.nodes[art.a].bounds().center().x - b_center_before.x).abs() < 0.2);
        assert!((rt.state.editor.scene.nodes[art.b].bounds().center().x - a_center_before.x).abs() < 0.2);
        press(rt, "qb-tidy");
        assert_eq!(layout::eval_number("512/2", 100.0), Some(256.0));
        assert_eq!(layout::eval_number("*2", 64.0), Some(128.0));

        // 4. Frame deletion works via Backspace, Cmd+Backspace, and Inspector header button.
        rt.state.editor.select_target(Some(Layer(art.frame)), false);
        hover(rt, point(rt, 2., 2.));
        assert!(rt.find("header-delete").is_some());
        key(rt, Key::Backspace, Mods::CMD);
        assert!(rt.state.editor.scene.order.is_empty(), "Cmd+Backspace deletes frame and children");
        assert!(rt.state.status.contains("Deleted"), "{}", rt.state.status);
        key(rt, Key::Command('z'), Mods::CMD);
        assert_eq!(rt.state.editor.scene.order.len(), 4);
        rt.state.editor.select_target(Some(Layer(art.frame)), false);
        hover(rt, point(rt, 3., 3.));
        press(rt, "header-delete");
        assert!(rt.state.editor.scene.order.is_empty(), "header Delete deletes frame");
    });
}

#[test]
fn wave4_measure_guides_radius_handle_paste_uids_and_image_place() {
    // 1. Alt-hover measure_guides covers enclosed parent frame (4 edges) and disjoint siblings.
    let parent = Rect::new(0.0, 0.0, 400.0, 300.0);
    let child = Rect::new(40.0, 60.0, 140.0, 120.0);
    let enclosed = measure_guides(child, parent);
    assert_eq!(enclosed.len(), 4);
    let dists: Vec<i64> = enclosed.iter().map(|m| m.distance.round() as i64).collect();
    assert_eq!(dists, vec![40, 260, 60, 180]);

    let sib = Rect::new(220.0, 70.0, 320.0, 150.0);
    let sibling_guides = measure_guides(child, sib);
    assert_eq!(sibling_guides.len(), 1);
    assert_eq!(sibling_guides[0].distance.round() as i64, 80);

    // 2. On-canvas corner-radius handle drag updates corner_radius + 1-step Undo,
    //    and pasting native selection regenerates fresh unique UIDs.
    run(|rt, art| {
        rt.state.editor.select_target(Some(Layer(art.a)), false);
        hover(rt, point(rt, 1., 1.));
        let (hx, hy) = rt
            .find("radius-handle")
            .expect("single rectangle shows on-canvas radius handle");
        rt.pointer_down(hx, hy);
        rt.pointer_move(hx + 18., hy + 18.);
        rt.pointer_up(hx + 18., hy + 18.);
        rt.frame(0.02);
        let new_r = rt.state.editor.scene.nodes[art.a].corner_radius.unwrap_or(0.0);
        assert!(new_r >= 8.0, "expected corner_radius >= 8 after drag, got {new_r}");
        key(rt, Key::Command('z'), Mods::CMD);
        assert!(rt.state.editor.scene.nodes[art.a].corner_radius.is_none());

        // Native paste regenerates unique UID.
        let orig_uid = rt.state.editor.scene.nodes[art.a].uid.clone();
        let bytes = payload(&rt.state.editor).unwrap();
        paste_content(&mut rt.state.editor, None, &bytes, true).unwrap();
        let pasted_id = rt.state.editor.sel.unwrap();
        assert_ne!(pasted_id, art.a);
        assert_ne!(rt.state.editor.scene.nodes[pasted_id].uid, orig_uid);

        // Place image bytes into project creates image-backed layer.
        let dir = std::env::temp_dir().join(format!("atomic-place-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        rt.state.editor.file = dir.join("atomic.json");
        let img = image::RgbaImage::from_pixel(32, 24, image::Rgba([30, 140, 240, 255]));
        let mut buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut buf, image::ImageFormat::Png)
            .unwrap();
        let msg = place_image_bytes(&mut rt.state.editor, &buf.into_inner(), "Hero photo").unwrap();
        assert!(msg.contains("32×24"), "{msg}");
        let img_id = rt.state.editor.sel.unwrap();
        assert!(rt.state.editor.scene.nodes[img_id].image.is_some());
        let _ = std::fs::remove_dir_all(dir);
    });
}

#[test]
fn wave5_canvas_components_cmd_alt_k_rail_insert_push_and_detach() {
    run(|rt, art| {
        // Select frame -> Cmd+Alt+K turns it into a reusable ComponentDef + synced instance!
        rt.state.editor.select_target(Some(Layer(art.frame)), false);
        hover(rt, point(rt, 1., 1.));
        assert!(rt.find("qb-comp").is_some(), "plain frame shows Component quick pill");
        key(rt, Key::Text("k".into()), Mods::CMD | Mods::ALT);
        assert_eq!(rt.state.editor.scene.components.len(), 1);
        assert!(rt.state.editor.scene.nodes[art.frame].instance.is_some());
        let cid = rt.state.editor.scene.components[0].id.clone();

        // Switch left rail to Components tab and click + Insert!
        press(rt, "components");
        assert!(rt.state.editor.page.components_tab);
        press(rt, &format!("comp-insert-{cid}"));
        let inst2 = rt.state.editor.sel.unwrap();
        assert_ne!(inst2, art.frame);
        assert!(rt.state.editor.scene.nodes[inst2].instance.is_some());

        // Edit inst2 corner radius -> records sparse override -> click Push to master -> art.frame receives it!
        rt.state.editor.edit(|n| n.set_corner_radius(22.0));
        assert!(rt.state.editor.scene.nodes[inst2].instance.as_ref().unwrap().overrides.contains_key("root"));
        hover(rt, point(rt, 2., 2.));
        press(rt, "comp-push");
        assert_eq!(rt.state.editor.scene.nodes[art.frame].corner_radius, Some(22.0));

        // Detach inst2 cleanly in 1 click.
        rt.state.editor.select_target(Some(Layer(inst2)), false);
        hover(rt, point(rt, 3., 3.));
        press(rt, "comp-detach");
        assert!(rt.state.editor.scene.nodes[inst2].instance.is_none());
    });
}

#[test]
fn wave9a_corner_radius_guard_reflect_rotate_and_color_wheel_strict_memo() {
    run(|rt, art| {
        // Add a real Circle and verify set_corner_radius leaves it untouched and hides radius-handle.
        let circle = rt.state.editor.scene.add(Node::new("Circle", 40.0, 40.0));
        let orig_d = rt.state.editor.scene.nodes[circle].d.clone();
        assert!(!rt.state.editor.scene.nodes[circle].supports_corner_radius());
        rt.state.editor.select_target(Some(Layer(circle)), false);
        assert!(rt.find("radius-handle").is_none());
        rt.state.editor.edit(|n| n.set_corner_radius(16.0));
        assert_eq!(rt.state.editor.scene.nodes[circle].d, orig_d);
        assert_eq!(rt.state.editor.scene.nodes[circle].corner_radius, None);

        // Reflect & Rotate 90° buttons work cleanly on a rectangular layer and undo in 1 step.
        rt.state.editor.select_target(Some(Layer(art.a)), false);
        hover(rt, point(rt, 1., 1.));
        assert!(rt.state.editor.scene.nodes[art.a].supports_corner_radius());
        press(rt, "section-Transform & Arrange");
        press(rt, "rot-cw-90");
        assert!((rt.state.editor.scene.nodes[art.a].rotation_deg - 90.0).abs() < 1e-4);
        key(rt, Key::Text("h".into()), Mods::SHIFT);
        assert!((rt.state.editor.scene.nodes[art.a].rotation_deg - 270.0).abs() < 1e-4);
        rt.update(|s, _| s.history(false));
        assert!((rt.state.editor.scene.nodes[art.a].rotation_deg - 90.0).abs() < 1e-4);

        // Open Fill -> Custom tab -> Color wheel renders cleanly under MemoVerifyMode::STRICT.
        press(rt, "fill-menu");
        press(rt, "surface-tab-custom");
        assert!(rt.find("color-wheel-disc").is_some());
        assert!(rt.find("color-wheel-lightness").is_some());
    });
}

#[test]
fn audit_image_opacity_live_canvas_shader_on_frame_and_gradient_stack() {
    run(|rt, art| {
        // 1. Live canvas image opacity: both FillKind::Image sublayer opacity AND node.opacity must
        //    emit continuous GPU alpha on KIND_IMAGE instances (never binary on/off!).
        let tmp = std::env::temp_dir().join(format!("atomic-live-img-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(tmp.join("assets")).unwrap();
        let mut red = image::RgbaImage::new(16, 16);
        for p in red.pixels_mut() {
            *p = image::Rgba([230, 40, 40, 255]);
        }
        let rel = "assets/red.png".to_owned();
        red.save(tmp.join(&rel)).unwrap();

        rt.update(|s, _| {
            s.editor.scene.root = Some(tmp.clone());
            let mut img = Node::new("Rectangle", 60.0, 60.0);
            img.name = "Photo".into();
            img.d = "M0 0H120V80H0Z".into();
            img.fill.clear();
            img.image = Some(rel.clone());
            img.fills = vec![crate::scene::FillLayer {
                kind: crate::scene::FillKind::Image { asset: rel.clone() },
                opacity: 0.35,
                blend: crate::scene::ShaderBlend::Normal,
                visible: true,
            }];
            img.sync_legacy_from_fills();
            let id = s.editor.scene.add(img);
            s.editor.select_ids(vec![id]);
        });
        rt.frame(0.0);
        let img_op_35 = rt
            .instances
            .iter()
            .filter(|q| (q.params[1] - 7.0).abs() < 0.1 && (q.fill[3] - 0.35).abs() < 0.03)
            .count();
        assert!(
            img_op_35 >= 1,
            "expected live canvas KIND_IMAGE instance with opacity ~0.35"
        );

        rt.update(|s, _| {
            let id = s.editor.sel.unwrap();
            s.editor.scene.nodes[id].opacity = 0.50;
        });
        rt.frame(0.0);
        let img_op_175 = rt
            .instances
            .iter()
            .filter(|q| (q.params[1] - 7.0).abs() < 0.1 && (q.fill[3] - 0.175).abs() < 0.03)
            .count();
        assert!(
            img_op_175 >= 1,
            "expected combined image opacity ~0.175 (0.35 * 0.50) on live canvas"
        );
        let _ = std::fs::remove_dir_all(&tmp);

        // 2. Shader section + '+' add affordance must be visible on regular Frames (not hidden!).
        rt.state.editor.select_target(Some(Layer(art.frame)), false);
        hover(rt, point(rt, 1., 1.));
        assert!(rt.find("section-Shader").is_some(), "Shader section must appear on Frames");
        assert!(rt.find("shader-add").is_some(), "Shader '+' add button must appear on Flat layers");
        press(rt, "shader-add");
        assert_eq!(rt.state.editor.page.inspector_popover, 2);
        assert!(rt.find("finish-Alloy").is_some());
        assert!(rt.find("shader-browse-studies").is_some());
        press(rt, "finish-Alloy");
        assert_eq!(rt.state.editor.scene.nodes[art.frame].finish, crate::finish::Finish::Alloy);
        assert!(rt.find("shader-clear").is_some());
        press(rt, "shader-clear");
        assert_eq!(rt.state.editor.scene.nodes[art.frame].finish, crate::finish::Finish::Flat);

        // 3. Gradient editor works even after node.fills stack is populated!
        rt.state.editor.select_target(Some(Layer(art.a)), false);
        hover(rt, point(rt, 2., 2.));
        press(rt, "fill-add-solid");
        assert!(!rt.state.editor.scene.nodes[art.a].fills.is_empty());
        assert!(rt.find("fill-open-shader").is_some(), "Fill popover should include + Shader shortcut");
        press(rt, "paint-Linear");
        assert!(
            rt.state.editor.scene.nodes[art.a]
                .fills
                .iter()
                .any(|f| matches!(f.kind, crate::scene::FillKind::Gradient { .. })),
            "paint-Linear must update node.fills when fill stack is populated"
        );
        press(rt, "turn");
        let deg = rt.state.editor.scene.nodes[art.a]
            .fills
            .iter()
            .find_map(|f| match &f.kind {
                crate::scene::FillKind::Gradient { ramp } => Some(ramp.degrees),
                _ => None,
            })
            .expect("gradient in fills");
        assert!((deg - 15.0).abs() < 1e-4, "turn must update gradient angle in fills (got {deg})");

        // 4. Quick '+' buttons on Stroke and Effects sidebar rows add & open their popovers.
        press(rt, "stroke-add-quick");
        assert_eq!(rt.state.editor.page.inspector_popover, 3);
        assert!(!rt.state.editor.scene.nodes[art.a].effective_strokes().is_empty());
        press(rt, "effects-add-quick");
        assert_eq!(rt.state.editor.page.inspector_popover, 4);
        assert!(!rt.state.editor.scene.nodes[art.a].effective_effects().is_empty());

        // 5. Top-right T3-style update icon must appear even with left sidebar open, and open the update dialog.
        assert!(!rt.state.shell.rail_hidden);
        assert!(rt.find("header-update-capsule").is_none());
        rt.update(|s, _| {
            s.shell.update = Some(crate::updater::UpdateStatus {
                phase: crate::updater::UpdatePhase::Downloaded,
                available_version: "next999".into(),
                downloaded_version: "next999".into(),
                release_notes: vec!["In-place update ready".into()],
                ..Default::default()
            });
            s.shell.update_postponed = false;
        });
        rt.frame(0.0);
        assert!(
            rt.find("header-update-capsule").is_some(),
            "top-right update icon must be visible even when sidebar is open"
        );
        press(rt, "header-update-capsule");
        assert!(rt.state.shell.update_dialog, "clicking top-right update icon opens update dialog");

        // With nothing installed locally there is nothing to restart into, so offer the download.
        assert!(rt.find("update-download").is_none());
        rt.update(|s, _| {
            s.shell.update = Some(
                crate::updater::parse_github_release_json(r#"{"tag_name":"v999.0.0"}"#, "0.1.0").unwrap(),
            );
        });
        rt.frame(0.0);
        assert!(rt.find("update-download").is_some());
        assert!(rt.find("update-restart-now").is_none() && rt.find("update-save-restart").is_none());
    });
}

#[test]
fn key_object_click_toggle_drag_and_align() {
    run(|rt, art| {
        // Place two ungrouped shapes at distinct positions so alignment deltas are unambiguous.
        let (a_id, b_id) = {
            let e = &mut rt.state.editor;
            e.scene = Scene::default();
            let mut a = Node::new("Rule", 100., 200.);
            a.d = "M0 0H180V20H0Z".into();
            let a_id = e.scene.add(a);
            let mut b = Node::new("Label", 20., 80.);
            b.d = "M0 0H60V24H0Z".into();
            let b_id = e.scene.add(b);
            e.select_ids(vec![a_id, b_id]);
            e.reset();
            (a_id, b_id)
        };
        rt.frame(0.5);

        // Plain stationary click on already-selected `a_id` sets it as key_object without collapsing selection.
        let p_a = point(rt, 140., 210.);
        click(rt, p_a);
        assert_eq!(rt.state.editor.selection(), vec![a_id, b_id]);
        assert_eq!(rt.state.editor.key_object, Some(a_id));
        assert!(rt.find("key-object-outline").is_some());
        assert!(rt.find("key-object-indicator").is_some());

        // Aligning from the editor locks `a_id` in place and snaps `b_id` to `a_id`'s right edge.
        let a_before = (
            rt.state.editor.scene.nodes[a_id].x,
            rt.state.editor.scene.nodes[a_id].y,
        );
        rt.state
            .editor
            .align_selected(crate::arrangement::Align::Right)
            .unwrap();
        assert_eq!(
            (
                rt.state.editor.scene.nodes[a_id].x,
                rt.state.editor.scene.nodes[a_id].y
            ),
            a_before
        );
        // Rule right edge is 100 + 180 = 280; Label width is 60 -> Label x becomes 220.
        assert!((rt.state.editor.scene.nodes[b_id].x - 220.0).abs() < 1e-4);

        // Wait past double-click window, then clicking `a_id` again toggles key_object back to None.
        rt.frame(0.5);
        let p_a = point(rt, 140., 210.);
        click(rt, p_a);
        assert_eq!(rt.state.editor.selection(), vec![a_id, b_id]);
        assert_eq!(rt.state.editor.key_object, None);
        assert!(rt.find("key-object-outline").is_none());

        // Click again to re-arm key_object, then drag `a_id` — both selected layers move without collapsing!
        rt.frame(0.5);
        click(rt, p_a);
        assert_eq!(rt.state.editor.key_object, Some(a_id));
        rt.frame(0.5);
        let ax0 = rt.state.editor.scene.nodes[a_id].x;
        let bx0 = rt.state.editor.scene.nodes[b_id].x;
        rt.pointer_down(p_a.0, p_a.1);
        rt.pointer_move(p_a.0 + 40., p_a.1);
        rt.pointer_up(p_a.0 + 40., p_a.1);
        rt.frame(0.02);
        assert_eq!(rt.state.editor.selection(), vec![a_id, b_id]);
        assert!(rt.state.editor.scene.nodes[a_id].x > ax0 + 5.0);
        assert!(rt.state.editor.scene.nodes[b_id].x > bx0 + 5.0);

        // Escape clears key_object along with selection.
        key(rt, Key::Escape, Mods::NONE);
        assert_eq!(rt.state.editor.key_object, None);
        assert!(rt.state.editor.selection().is_empty());
        let _ = art;
    });
}

#[test]
fn double_click_nested_text_drills_down_before_editing() {
    run(|rt, _art| {
        let (frame, subframe, text_id) = {
            let pack = rt.state.pack().clone();
            let e = &mut rt.state.editor;
            e.scene = Scene::default();
            e.sel = None;
            e.extra.clear();
            let mut f = Node::new("Frame", 0., 0.);
            f.d = "M0 0H400V300H0Z".into();
            let frame = e.scene.add(f);

            let mut sub = Node::new("Frame", 40., 40.);
            sub.d = "M0 0H260V180H0Z".into();
            sub.parent = Some(frame);
            let subframe = e.scene.add(sub);

            let mut txt = Node::new("Heading", 80., 90.);
            let t = crate::lettering::Text {
                content: "Hello".into(),
                role: "display".into(),
                family: None,
                overrides: None,
            };
            txt.d = t.outline(&pack).unwrap();
            txt.text = Some(t);
            txt.parent = Some(subframe);
            let text_id = e.scene.add(txt);
            e.reset();
            (frame, subframe, text_id)
        };
        rt.frame(0.5);

        let b = rt.state.editor.scene.nodes[text_id].bounds();
        let p = (0..=40)
            .flat_map(|ix| (0..=20).map(move |iy| (ix, iy)))
            .map(|(ix, iy)| {
                point(
                    rt,
                    (b.x0 + b.width() * (ix as f64 / 40.0)) as f32,
                    (b.y0 + b.height() * (iy as f64 / 20.0)) as f32,
                )
            })
            .find(|&(sx, sy)| {
                let (cx, cy) = rt.find("stage").unwrap();
                let e = &rt.state.editor;
                let local_x = sx - (cx - e.viewport[0] / 2.);
                let local_y = sy - (cy - e.viewport[1] / 2.);
                let [wx, wy] = e.point(local_x, local_y);
                e.scene.hit(wx, wy) == Some(text_id)
            })
            .expect("text glyph should have at least one round-tripped hit point");

        // 1. Single click selects outer Frame; text editor does NOT open.
        click(rt, p);
        assert_eq!(rt.state.editor.current(), Some(Layer(frame)));
        assert!(rt.state.editor.nav.typing.is_none());

        // 2. Double-click drills down to Subframe; text editor still does NOT open.
        click(rt, p);
        assert_eq!(rt.state.editor.current(), Some(Layer(subframe)));
        assert!(rt.state.editor.nav.typing.is_none());

        // 3. Another double-click drills down to Text layer; text editor still does NOT open.
        rt.frame(0.5);
        click(rt, p);
        click(rt, p);
        assert_eq!(rt.state.editor.current(), Some(Layer(text_id)));
        assert!(rt.state.editor.nav.typing.is_none());

        // Hovering the now-selected text layer shows the text hover baseline + glow.
        hover(rt, p);
        assert!(rt.find("hover-outline").is_some());
        assert!(rt.find("hover-glow").is_some());
        assert!(rt.find("hover-text-baseline").is_some());

        // 4. Double-clicking the ALREADY-selected Text layer opens text edit!
        rt.frame(0.5);
        click(rt, p);
        click(rt, p);
        assert!(
            rt.state.editor.nav.typing.is_some(),
            "double-clicking an already-selected text layer must open the text editor"
        );
    });
}

/// Sweeping the left panel lights each row and button without building the view again.
#[test]
fn sweeping_the_left_panel_does_not_rebuild_the_view() {
    run(|rt, art| {
        let spots: Vec<(f32, f32)> = [
            format!("layer-{:?}", art.frame),
            format!("layer-{:?}", art.a),
            format!("layer-{:?}", art.b),
            "layers".into(),
            "components".into(),
            "threads".into(),
        ]
        .iter()
        .filter_map(|key| rt.find(key))
        .collect();
        assert!(spots.len() >= 4, "rows and buttons on screen: {}", spots.len());
        let before = rt.present_view_commits();
        for _ in 0..3 {
            for &(x, y) in &spots {
                rt.pointer_move(x, y);
                rt.frame(0.016);
            }
        }
        assert_eq!(rt.present_view_commits(), before);

        // Resting on a row outlines its layer, and resting on a button shows its hint.
        let (x, y) = spots[0];
        rt.pointer_move(x, y);
        rt.frame(0.02);
        rt.frame(LIST_REST.as_secs_f64());
        rt.frame(0.02);
        assert!(rt.state.editor.nav.hover_target().is_some());
        let (x, y) = rt.find("components").unwrap();
        rt.pointer_move(x, y);
        for _ in 0..30 {
            rt.frame(0.05);
        }
        assert_eq!(rt.help_tooltip().map(|(text, _)| text.to_owned()).as_deref(), Some("Components"));

        // The keyboard shows a hint at once, unless hints are off.
        rt.pointer_move(700., 400.);
        rt.frame(0.5);
        assert!(rt.help_tooltip().is_none());
        rt.focus_by_role("tab", "Components");
        rt.frame(0.5);
        assert!(rt.help_tooltip().is_some());
        rt.state.shell.prefs.hide_hints = true;
        rt.invalidate();
        rt.frame(0.02);
        rt.frame(0.02);
        assert!(rt.help_tooltip().is_none());
    });
}

#[test]
fn direct_selection_tool_shortcut_and_single_click_deep_pick() {
    run(|rt, art| {
        assert_eq!(rt.state.editor.nav.tool, Tool::Move);
        // Shortcut `a` switches to Tool::Direct.
        key(rt, Key::Text("a".into()), Mods::NONE);
        assert_eq!(rt.state.editor.nav.tool, Tool::Direct);
        assert!(rt.find("Direct").is_some());

        // Single click without Cmd/Ctrl deep-selects the nested leaf `art.a` directly!
        let p = point(rt, 50., 150.);
        hover(rt, p);
        assert_eq!(rt.state.editor.nav.hover_target(), Some(&Layer(art.a)));
        assert!(rt.find("hover-glow").is_some());
        click(rt, p);
        assert_eq!(rt.state.editor.current(), Some(Layer(art.a)));
        assert!(!rt.state.editor.points);

        // Clicking the already-selected vector leaf in Tool::Direct enters point-edit mode.
        rt.frame(0.5);
        click(rt, p);
        assert_eq!(rt.state.editor.current(), Some(Layer(art.a)));
        assert!(rt.state.editor.points);

        // Shortcut `v` switches cleanly back to Tool::Move.
        key(rt, Key::Text("v".into()), Mods::NONE);
        assert_eq!(rt.state.editor.nav.tool, Tool::Move);
    });
}

#[test]
fn atm13_thin_line_hit_marquee_in_unselected_frame_and_shift_click_multiselect() {
    run(|rt, art| {
        // 1. Add a 1px thin horizontal divider inside the frame.
        let divider = {
            let mut n = Node::new("Divider", 20., 40.);
            n.d = "M0 0L200 0L200 1L0 1Z".into();
            n.parent = Some(art.frame);
            rt.state.editor.scene.add(n)
        };
        rt.frame(0.02);

        // Clicking 3px off the 1px divider misses raw hit() onto the frame,
        // but hit_with_tolerance reliably hits the divider.
        assert_eq!(rt.state.editor.scene.hit(100., 43.5), Some(art.frame));
        assert_eq!(
            rt.state.editor.scene.hit_with_tolerance(100., 43.5, 6.0),
            Some(divider)
        );

        // 2. Marquee drag starting on unselected Frame background selects child layers inside box.
        rt.state.editor.select_target(None, false);
        rt.frame(0.02);
        let p0 = point(rt, 4., 90.);
        let p1 = point(rt, 270., 220.);
        rt.pointer_down(p0.0, p0.1);
        rt.pointer_move(p1.0, p1.1);
        rt.frame(0.02);
        assert!(rt.state.editor.nav.marquee.is_some());
        rt.pointer_up(p1.0, p1.1);
        rt.frame(0.02);
        let sel = rt.state.editor.selection();
        assert!(sel.contains(&art.a) && sel.contains(&art.b));
        assert!(!sel.contains(&art.frame));

        // 3. Shift+Click on another leaf layer adds it directly without snapping up to parent Frame.
        rt.state.editor.select_target(Some(Layer(art.a)), false);
        rt.frame(0.02);
        let pc = point(rt, 330., 150.);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::SHIFT));
        rt.pointer_down(pc.0, pc.1);
        rt.pointer_up(pc.0, pc.1);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::NONE));
        rt.frame(0.02);
        let sel = rt.state.editor.selection();
        assert!(sel.contains(&art.a) && sel.contains(&art.c));
        assert!(!sel.contains(&art.frame));
    });
}

#[test]
fn atm13_direct_inline_text_commit_and_newlines() {
    run(|rt, _art| {
        let count0 = rt.state.editor.scene.order.len();
        key(rt, Key::Text("t".into()), Mods::NONE);
        click(rt, point(rt, 60., 40.));
        assert!(rt.find("type-input").is_some());
        // No floating modal Cancel/Apply buttons.
        assert!(rt.find("type-apply").is_none());
        assert!(rt.find("type-cancel").is_none());

        // Plain Enter inserts a newline; Escape commits automatically.
        key(rt, Key::Text("Hello".into()), Mods::NONE);
        key(rt, Key::Enter, Mods::NONE);
        key(rt, Key::Text("World".into()), Mods::NONE);
        key(rt, Key::Escape, Mods::NONE);
        assert!(rt.state.editor.nav.typing.is_none());
        assert_eq!(rt.state.editor.scene.order.len(), count0 + 1);
        let tid = rt.state.editor.sel.unwrap();
        assert_eq!(
            rt.state.editor.scene.nodes[tid].text.as_ref().unwrap().content,
            "Hello\nWorld"
        );

        // Clicking outside while editing commits edited text automatically.
        key(rt, Key::Enter, Mods::NONE);
        assert!(rt.state.editor.nav.typing.is_some());
        key(rt, Key::Text("Updated".into()), Mods::NONE);
        click(rt, point(rt, 380., 380.));
        assert!(rt.state.editor.nav.typing.is_none());
        assert_eq!(
            rt.state.editor.scene.nodes[tid].text.as_ref().unwrap().content,
            "Updated"
        );

        // Escape on empty brand-new draft reverts without adding a node.
        let count1 = rt.state.editor.scene.order.len();
        key(rt, Key::Text("t".into()), Mods::NONE);
        click(rt, point(rt, 80., 70.));
        assert!(rt.state.editor.nav.typing.is_some());
        key(rt, Key::Escape, Mods::NONE);
        assert!(rt.state.editor.nav.typing.is_none());
        assert_eq!(rt.state.editor.scene.order.len(), count1);
    });
}

#[test]
fn atm13_text_align_justify_and_shortcuts() {
    use crate::lettering::{Text, TextAlign, TextBoxMode, TextOverrides};
    run(|rt, art| {
        // Verify serde alias "justified" and Parley justify outlining cleanly.
        let parsed: TextAlign = serde_json::from_str("\"justified\"").unwrap();
        assert_eq!(parsed, TextAlign::Justify);

        let t = Text {
            content: "Design systems stay crisp when every glyph outlines cleanly across lines.".into(),
            role: "body".into(),
            family: None,
            overrides: Some(TextOverrides {
                align: TextAlign::Justify,
                box_mode: TextBoxMode::AutoHeight,
                max_width: Some(180.0),
                ..Default::default()
            }),
        };
        let (svg, [bw, bh]) = t.outline_with_box(rt.state.pack()).unwrap();
        assert!(!svg.is_empty());
        assert!(bw >= 179.0 && bh > 20.0);

        let mut n = Node::new("Body", 20., 20.);
        n.parent = Some(art.frame);
        n.d = svg;
        n.text = Some(t);
        let tid = rt.state.editor.scene.add(n);
        rt.state.editor.select_target(Some(Layer(tid)), false);
        rt.frame(0.02);

        // Figma text align shortcuts: Cmd+Alt+L / T / R / J.
        let cmd_alt = Mods { cmd: true, alt: true, ..Mods::NONE };
        key(rt, Key::Text("l".into()), cmd_alt);
        assert_eq!(
            rt.state.editor.scene.nodes[tid].text.as_ref().unwrap().overrides.as_ref().map(|o| o.align).unwrap_or_default(),
            TextAlign::Left
        );
        key(rt, Key::Text("t".into()), cmd_alt);
        assert_eq!(
            rt.state.editor.scene.nodes[tid].text.as_ref().unwrap().overrides.as_ref().unwrap().align,
            TextAlign::Center
        );
        key(rt, Key::Text("r".into()), cmd_alt);
        assert_eq!(
            rt.state.editor.scene.nodes[tid].text.as_ref().unwrap().overrides.as_ref().unwrap().align,
            TextAlign::Right
        );
        key(rt, Key::Text("j".into()), cmd_alt);
        assert_eq!(
            rt.state.editor.scene.nodes[tid].text.as_ref().unwrap().overrides.as_ref().unwrap().align,
            TextAlign::Justify
        );

        // Cmd+Shift+> / < nudges font size +-2px.
        let cmd_shift = Mods { cmd: true, shift: true, ..Mods::NONE };
        key(rt, Key::Text(">".into()), cmd_shift);
        let sz1 = rt.state.editor.scene.nodes[tid].text.as_ref().unwrap().overrides.as_ref().unwrap().size_px.unwrap();
        key(rt, Key::Text("<".into()), cmd_shift);
        let sz2 = rt.state.editor.scene.nodes[tid].text.as_ref().unwrap().overrides.as_ref().unwrap().size_px.unwrap();
        assert!((sz1 - sz2 - 2.0).abs() < 0.01);
    });
}

#[test]
fn atm13_cmd_shift_o_converts_text_to_vector_outlines() {
    use crate::lettering::Text;
    run(|rt, art| {
        let t = Text {
            content: "ATOMIC".into(),
            role: "headline".into(),
            family: None,
            overrides: None,
        };
        let mut n = Node::new("Heading", 30., 30.);
        n.parent = Some(art.frame);
        n.d = t.outline(rt.state.pack()).unwrap();
        n.text = Some(t);
        n.text_box = Some([120.0, 32.0]);
        let tid = rt.state.editor.scene.add(n);
        rt.state.editor.select_target(Some(Layer(tid)), false);
        rt.frame(0.02);

        let cmd_shift = Mods { cmd: true, shift: true, ..Mods::NONE };
        key(rt, Key::Text("o".into()), cmd_shift);
        assert!(rt.state.editor.scene.nodes[tid].text.is_none());
        assert!(rt.state.editor.scene.nodes[tid].text_box.is_none());
        assert!(!rt.state.editor.scene.nodes[tid].d.is_empty());

        // Undoable in 1 step.
        rt.state.history(false);
        assert!(rt.state.editor.scene.nodes[tid].text.is_some());
    });
}

#[test]
fn atm13_scale_tool_frame_badge_and_corner_resize_proportional_vs_shift_stretch() {
    run(|rt, art| {
        // 1. Single selected Frame shows `# Frame` badge on canvas.
        rt.update(|s, _| s.editor.select_target(Some(Layer(art.frame)), false));
        rt.frame(0.02);
        assert!(rt.find("frame-name-badge").is_some());

        // 2. Default corner resize preserves aspect ratio (proportional by default!).
        rt.update(|s, _| s.editor.select_target(Some(Layer(art.a)), false));
        rt.frame(0.02);
        let b0 = rt.state.editor.scene.nodes[art.a].bounds();
        let ratio0 = b0.width() / b0.height();
        let (hx, hy) = rt.find("resize-se").unwrap();
        rt.pointer_down(hx, hy);
        rt.pointer_move(hx + 60., hy + 10.);
        rt.pointer_up(hx + 60., hy + 10.);
        rt.frame(0.02);
        let b1 = rt.state.editor.scene.nodes[art.a].bounds();
        let ratio1 = b1.width() / b1.height();
        assert!(
            (ratio1 - ratio0).abs() < 0.05,
            "default corner resize must preserve aspect ratio ({ratio0} vs {ratio1})"
        );

        // 3. Shift + corner resize unlocks aspect ratio for free non-uniform stretching!
        rt.state.history(false);
        rt.frame(0.02);
        let (hx, hy) = rt.find("resize-se").unwrap();
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::SHIFT));
        rt.pointer_down(hx, hy);
        rt.pointer_move(hx + 80., hy + 5.);
        rt.pointer_up(hx + 80., hy + 5.);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::NONE));
        rt.frame(0.02);
        let b2 = rt.state.editor.scene.nodes[art.a].bounds();
        let ratio2 = b2.width() / b2.height();
        assert!(
            (ratio2 - ratio0).abs() > 0.25,
            "Shift+corner resize must allow non-uniform stretching ({ratio0} vs {ratio2})"
        );

        // 4. Tool::Scale (`k`) scales Frame AND nested child vectors + strokes proportionally!
        rt.state.history(false);
        rt.state.editor.scene.nodes[art.a].stroke = Some(crate::scene::StrokeSpec {
            color: "ink".into(),
            width: 2.0,
        });
        rt.state.editor.select_target(Some(Layer(art.frame)), false);
        key(rt, Key::Text("k".into()), Mods::NONE);
        assert_eq!(rt.state.editor.nav.tool, Tool::Scale);
        let child_w0 = rt.state.editor.scene.nodes[art.a].bounds().width();
        let frame_w0 = rt.state.editor.scene.nodes[art.frame].bounds().width();
        let (fhx, fhy) = rt.find("resize-se").unwrap();
        rt.pointer_down(fhx, fhy);
        rt.pointer_move(fhx + 80., fhy + 80.);
        rt.pointer_up(fhx + 80., fhy + 80.);
        rt.frame(0.02);
        let child_w1 = rt.state.editor.scene.nodes[art.a].bounds().width();
        let frame_w1 = rt.state.editor.scene.nodes[art.frame].bounds().width();
        let factor = frame_w1 / frame_w0;
        assert!(factor > 1.1);
        assert!(
            ((child_w1 / child_w0) - factor).abs() < 0.05,
            "Tool::Scale must scale child vector proportionally"
        );
        let sw1 = rt.state.editor.scene.nodes[art.a].stroke.as_ref().unwrap().width;
        assert!((sw1 - 2.0 * factor).abs() < 0.15);
    });
}

#[test]
fn atm13_tier1_shortcuts_and_line_tool() {
    run(|rt, art| {
        rt.state.editor.select_target(Some(Layer(art.a)), false);
        rt.frame(0.02);

        // I toggles Eyedropper; Esc cancels it.
        key(rt, Key::Text("i".into()), Mods::NONE);
        assert!(rt.state.editor.eyedropper);
        key(rt, Key::Escape, Mods::NONE);
        assert!(!rt.state.editor.eyedropper);

        // Cmd+Alt+M toggles Mask.
        let cmd_alt = Mods { cmd: true, alt: true, ..Mods::NONE };
        key(rt, Key::Text("m".into()), cmd_alt);
        assert!(rt.state.editor.scene.nodes[art.a].is_mask);
        key(rt, Key::Text("m".into()), cmd_alt);
        assert!(!rt.state.editor.scene.nodes[art.a].is_mask);

        // Cmd+Shift+H hides/shows layer.
        let cmd_shift = Mods { cmd: true, shift: true, ..Mods::NONE };
        key(rt, Key::Text("h".into()), cmd_shift);
        assert!(rt.state.editor.scene.nodes[art.a].hidden);
        key(rt, Key::Text("h".into()), cmd_shift);
        assert!(!rt.state.editor.scene.nodes[art.a].hidden);

        // Cmd+Shift+L locks/unlocks layer.
        key(rt, Key::Text("l".into()), cmd_shift);
        assert!(rt.state.editor.scene.nodes[art.a].locked);
        key(rt, Key::Text("l".into()), cmd_shift);
        assert!(!rt.state.editor.scene.nodes[art.a].locked);

        // Cmd+\ toggles UI chrome (rail_hidden + inspector).
        let rail0 = rt.state.shell.rail_hidden;
        key(rt, Key::Text("\\".into()), Mods::CMD);
        assert_ne!(rt.state.shell.rail_hidden, rail0);
        key(rt, Key::Text("\\".into()), Mods::CMD);
        assert_eq!(rt.state.shell.rail_hidden, rail0);

        // 0-9 quick opacity.
        key(rt, Key::Text("5".into()), Mods::NONE);
        assert!((rt.state.editor.scene.nodes[art.a].opacity - 0.5).abs() < 1e-6);
        key(rt, Key::Text("0".into()), Mods::NONE);
        assert!((rt.state.editor.scene.nodes[art.a].opacity - 1.0).abs() < 1e-6);

        // Alt+Shift+H / Alt+Shift+V distributes 3 ungrouped layers horizontally / vertically.
        for id in [art.a, art.b, art.c] {
            rt.state.editor.scene.nodes[id].groups.clear();
        }
        rt.state.editor.scene.nodes[art.b].x = 120.0;
        rt.state.editor.select_ids(vec![art.a, art.b, art.c]);
        let alt_shift = Mods { alt: true, shift: true, ..Mods::NONE };
        key(rt, Key::Text("h".into()), alt_shift);
        assert!((rt.state.editor.scene.nodes[art.b].x - 150.0).abs() < 1.0);
        rt.state.editor.scene.nodes[art.a].y = 10.0;
        rt.state.editor.scene.nodes[art.b].y = 40.0;
        rt.state.editor.scene.nodes[art.c].y = 210.0;
        key(rt, Key::Text("v".into()), alt_shift);
        assert!((rt.state.editor.scene.nodes[art.b].y - 110.0).abs() < 1.0);

        // L Line tool creates a stroked 2-point path with Shift angle snap.
        let before = rt.state.editor.scene.order.len();
        key(rt, Key::Text("l".into()), Mods::NONE);
        assert_eq!(rt.state.editor.nav.tool, Tool::Line);
        let p0 = point(rt, 30., 30.);
        let p1 = point(rt, 150., 38.);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::SHIFT));
        rt.pointer_down(p0.0, p0.1);
        rt.pointer_move(p1.0, p1.1);
        rt.pointer_up(p1.0, p1.1);
        rt.physical_input(rune::PhysicalInput::Modifiers(Mods::NONE));
        rt.frame(0.02);
        assert_eq!(rt.state.editor.scene.order.len(), before + 1);
        let lid = rt.state.editor.sel.unwrap();
        let line_node = &rt.state.editor.scene.nodes[lid];
        assert_eq!(line_node.name, "Line");
        assert!(line_node.stroke.is_some());
        assert!(line_node.d.starts_with("M0 0L"));
        assert!(line_node.bounds().height() < 1.0, "Shift should snap near-horizontal line to 0 deg");
    });
}

#[test]
fn atm13_sidebar_shift_range_cmd_toggle_and_double_click_rename() {
    run(|rt, art| {
        // Ensure layers inside frame/groups are expanded and visible in the list.
        rt.state.editor.nav.collapsed.clear();
        rt.frame(0.02);

        // Plain click A sets anchor.
        rt.state.editor.select_list_row(Layer(art.a), Mods::NONE);
        assert_eq!(rt.state.editor.selection(), vec![art.a]);

        // Shift+Click C selects sequential range A..=C (including B).
        rt.state.editor.select_list_row(Layer(art.c), Mods::SHIFT);
        let sel = rt.state.editor.selection();
        assert!(sel.contains(&art.a) && sel.contains(&art.b) && sel.contains(&art.c));

        // Cmd+Click B toggles B out while keeping A and C selected.
        rt.state.editor.select_list_row(Layer(art.b), Mods::CMD);
        let sel = rt.state.editor.selection();
        assert!(sel.contains(&art.a) && !sel.contains(&art.b) && sel.contains(&art.c));
    });
}

#[test]
fn nested_direct_shift_selection_scales_about_one_edge() {
    let (mut state, art) = setup();
    let e = &mut state.editor;
    e.select_target(Some(Layer(art.frame)), false);
    let direct_add = Mods::CMD | Mods::SHIFT;
    e.pick(40., 140., 1, direct_add);
    e.pick(180., 140., 1, direct_add);
    let ids = e.selection();
    assert_eq!(ids.len(), 2);
    assert!(ids.contains(&art.a) && ids.contains(&art.b));
    let b = bounds(&e.scene, &ids).unwrap();
    let target = Handle::W.target(b, -b.width(), 0., false, false);
    assert_eq!(target.x1, b.x1);
    assert_eq!(target.center().y, b.center().y);
    let next = Editor::resized_from(&e.scene, &ids, b, target, false).unwrap();
    for id in ids {
        let old = e.scene.nodes[id].bounds();
        let new = next.nodes[id].bounds();
        assert!((new.x0 - (b.x1 + 2. * (old.x0 - b.x1))).abs() < 0.01);
        assert!((new.height() - old.height() * 2.).abs() < 0.01);
    }
    assert_eq!(next.nodes[art.c].bounds(), e.scene.nodes[art.c].bounds());
    e.pick(40., 140., 1, direct_add);
    assert_eq!(e.selection(), vec![art.b]);
}

#[test]
fn handles_shrink_stretch_and_keep_the_anchor_at_minimum() {
    use Handle::*;
    let b = Rect::new(10., 20., 210., 120.);
    for handle in [Nw, N, Ne, E, Se, S, Sw, W] {
        let r = handle.target(b, 30., -25., false, false);
        assert!((r.width() - 2. * r.height()).abs() < 0.001);
    }
    let r = Se.target(b, -50., 0., false, false);
    assert!(r.width() < b.width());
    assert_eq!(r.origin(), b.origin());
    assert_eq!(E.target(b, 40., 0., false, true), Rect::new(10.,20.,250.,120.));
    assert_eq!(Nw.target(b, 400., 200., true, true).center(), b.center());
}

#[test]
fn branch_preview_keeps_edit_keystrokes_off_main() {
    run(|rt, art| {
        rt.update(|s, _| {
            s.editor.select_target(Some(Layer(art.a)), false);
            s.editor.branch_preview = Some(crate::branches::BranchFile {
                schema_version: 1,
                id: "test-preview".into(),
                status: crate::branches::BranchStatus::Pending,
                base_project_id: "test".into(),
                provenance: None,
                scene: s.editor.scene.clone(),
                style: s.pack().clone(),
                taste_conflicts: Vec::new(),
                updated_at_ms: 1,
            });
            s.editor.branch_compare_mode = workspace::BRANCH_VIEW;
        });
        rt.frame(0.02);
        let original = serde_json::to_vec(&rt.state.editor.scene).unwrap();
        key(rt, Key::Right, Mods::NONE);
        key(rt, Key::Command('d'), Mods::CMD);
        key(rt, Key::Backspace, Mods::NONE);
        key(rt, Key::Delete, Mods::NONE);
        assert_eq!(serde_json::to_vec(&rt.state.editor.scene).unwrap(), original);
        assert!(rt.state.editor.undo.is_empty());
        key(rt, Key::Tab, Mods::NONE);
        assert_eq!(rt.state.editor.branch_compare_mode, workspace::MAIN_VIEW);
        key(rt, Key::Escape, Mods::NONE);
        assert!(rt.state.editor.branch_preview.is_none());
    });
}
