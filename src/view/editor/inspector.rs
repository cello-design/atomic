use crate::headless::Picker as _;
use super::*;
fn open_agent_with_prompt(s: &mut State, tx: &mut Tx, seed: &str) {
    if !s.editor.ask {
        navigation::toggle_ask(s, tx);
    }
    s.editor.scope = s.editor.selection();
    s.editor.prompt = rune::TextEdit::new(seed);
    tx.focus("input", true);
    tx.instant();
}

/// Figma-style drag-to-scrub numeric value pill (`Cursor::ResizeEw`).
/// Dragging horizontally updates the canvas live at 120 Hz and commits as one Undo step on release.
/// Hold Shift while dragging for 5× finer precision.
#[allow(clippy::too_many_arguments)]
fn scrub_field(
    key: impl Into<String>,
    label_txt: &str,
    val_txt: String,
    start_val: f64,
    step_per_px: f64,
    min: f64,
    max: f64,
    apply: impl Fn(&mut Node, f64) + Copy + 'static,
) -> El {
    let k = key.into();
    row()
        .key(k)
        .role("slider")
        .label(label_txt)
        .focusable(true)
        .h(26.)
        .px(7.)
        .gap(4.)
        .center_y()
        .radius(5.)
        .fill(c(RAISED))
        .hover(c(HOVER))
        .border(1., c(EDGE))
        .cursor(rune::Cursor::ResizeEw)
        .hit()
        .on_drag(move |s: &mut State, d: &mut Drag, tx| {
            tx.instant();
            match d.phase {
                Phase::Down => {
                    let ids = s.editor.selection();
                    if s.editor.editable(&ids).is_err() {
                        return;
                    }
                    s.editor.page.scrub_drag = Some((s.editor.scene.clone(), start_val));
                }
                Phase::Move => {
                    let Some((_, base_val)) = s.editor.page.scrub_drag.as_ref() else {
                        return;
                    };
                    if d.cancelled() {
                        let orig = s.editor.page.scrub_drag.take().unwrap().0;
                        s.editor.scene = orig;
                        return;
                    }
                    let fine = if d.press_mods().shift { 0.2 } else { 1.0 };
                    let next_val = (*base_val + (d.dx as f64) * step_per_px * fine).clamp(min, max);
                    let sel = s.editor.selection();
                    for id in sel {
                        if let Some(base_node) = s.editor.page.scrub_drag.as_ref().and_then(|(o, _)| o.nodes.get(id))
                            && let Some(node) = s.editor.scene.nodes.get_mut(id)
                        {
                            *node = base_node.clone();
                            apply(node, next_val);
                        }
                    }
                }
                Phase::Up => {
                    let Some((orig, base_val)) = s.editor.page.scrub_drag.take() else {
                        return;
                    };
                    if d.cancelled() {
                        s.editor.scene = orig;
                        return;
                    }
                    let fine = if d.press_mods().shift { 0.2 } else { 1.0 };
                    let next_val = (base_val + (d.dx as f64) * step_per_px * fine).clamp(min, max);
                    let mut cand = orig.clone();
                    for id in s.editor.selection() {
                        if let Some(node) = cand.nodes.get_mut(id) {
                            apply(node, next_val);
                        }
                    }
                    s.editor.scene = orig;
                    if let Err(err) = s.editor.commit_scene(cand) {
                        report(s, Err(err));
                    }
                }
            }
        })
        .child(label(label_txt, 10.5, 520., DIM).grow(1.).min_w(0.).truncate())
        .child(mono(val_txt, 11., INK))
}

/// Compact inline scrubbable percentage pill (e.g. `100%` on Fill / Shader / Stroke / Effect rows).
fn scrub_pct_inline(
    key: impl Into<String>,
    aria: &str,
    start_01: f64,
    apply: impl Fn(&mut Node, f64) + Copy + 'static,
) -> El {
    let pct = (start_01.clamp(0.0, 1.0) * 100.0).round() as i32;
    row()
        .key(key.into())
        .role("slider")
        .label(aria)
        .h(20.)
        .px(5.)
        .center_y()
        .radius(4.)
        .fill(c(0x1b2029))
        .hover(c(HOVER))
        .cursor(rune::Cursor::ResizeEw)
        .hit()
        .on_drag(move |s: &mut State, d: &mut Drag, tx| {
            tx.instant();
            match d.phase {
                Phase::Down => {
                    let ids = s.editor.selection();
                    if s.editor.editable(&ids).is_err() {
                        return;
                    }
                    s.editor.page.scrub_drag = Some((s.editor.scene.clone(), start_01));
                }
                Phase::Move => {
                    let Some((_, base_val)) = s.editor.page.scrub_drag.as_ref() else {
                        return;
                    };
                    if d.cancelled() {
                        let orig = s.editor.page.scrub_drag.take().unwrap().0;
                        s.editor.scene = orig;
                        return;
                    }
                    let fine = if d.press_mods().shift { 0.25 } else { 1.0 };
                    let next_val = (*base_val + (d.dx as f64) * 0.006 * fine).clamp(0.0, 1.0);
                    let sel = s.editor.selection();
                    for id in sel {
                        if let Some(base_node) = s.editor.page.scrub_drag.as_ref().and_then(|(o, _)| o.nodes.get(id))
                            && let Some(node) = s.editor.scene.nodes.get_mut(id)
                        {
                            *node = base_node.clone();
                            apply(node, next_val);
                        }
                    }
                }
                Phase::Up => {
                    let Some((orig, base_val)) = s.editor.page.scrub_drag.take() else {
                        return;
                    };
                    if d.cancelled() {
                        s.editor.scene = orig;
                        return;
                    }
                    let fine = if d.press_mods().shift { 0.25 } else { 1.0 };
                    let next_val = (base_val + (d.dx as f64) * 0.006 * fine).clamp(0.0, 1.0);
                    let mut cand = orig.clone();
                    for id in s.editor.selection() {
                        if let Some(node) = cand.nodes.get_mut(id) {
                            apply(node, next_val);
                        }
                    }
                    s.editor.scene = orig;
                    if let Err(err) = s.editor.commit_scene(cand) {
                        report(s, Err(err));
                    }
                }
            }
        })
        .child(mono(format!("{pct}%"), 10.5, INK))
}

fn set_base_fill(node: &mut Node, color: String) {
    set_fill_at(node, None, color);
}

fn set_fill_at(node: &mut Node, target_idx: Option<usize>, color: String) {
    if !node.fills.is_empty() {
        let resolved = target_idx
            .filter(|&i| i < node.fills.len())
            .or_else(|| {
                node.fills
                    .iter()
                    .rposition(|f| matches!(f.kind, crate::scene::FillKind::Solid { .. }))
            });
        if let Some(idx) = resolved {
            match &mut node.fills[idx].kind {
                crate::scene::FillKind::Solid { color: fc } => *fc = color.clone(),
                crate::scene::FillKind::Gradient { ramp } => {
                    if let Some(st) = ramp.stops.first_mut() {
                        st.color = color.clone();
                    }
                }
                _ => {
                    node.fills[idx].kind = crate::scene::FillKind::Solid { color: color.clone() };
                }
            }
            node.sync_legacy_from_fills();
            return;
        }
    }
    node.fill = color;
}

fn eye_toggle(
    key: String,
    visible: bool,
    on_press: impl Fn(&mut State) + 'static,
) -> El {
    el().key(key)
        .role("button")
        .label(if visible { "Hide" } else { "Show" })
        .focusable(true)
        .size(20., 20.)
        .center()
        .radius(4.)
        .hover(c(HOVER))
        .on_press(on_press)
        .child(chrome::glyph_sized(
            chrome::EYE,
            if visible { DIM } else { 0x4e5560 },
            13.,
        ))
}

fn with_preview(el: El, e: &Editor, preview: PreviewEdit) -> El {
    let hovered = e.hover_preview.as_ref() == Some(&preview);
    let el = if hovered {
        el.border(1.5, c(0xff5934))
    } else {
        el
    };
    el.on_hover_change(move |s: &mut State, over, tx| {
        s.editor.set_hover_preview(over, preview.clone());
        tx.instant();
    })
}

/// Inner width of the Shader Studio popover.
const SHADER_W: f32 = 238.;

/// The shader's switch, its picture and its Motion slider, above the finer controls.
fn shader_summary(s: &State, n: &Node) -> El {
    let on = n.shaded();
    let mut shown = n.clone();
    let known = shown.restore_shader();
    let name = match &shown.material {
        Some(_) => "Custom WGSL",
        None if known => shown.finish.name(),
        None => "No shader yet",
    };
    let mut switch = row()
        .key("shader-switch")
        .role("switch")
        .label(format!("Shader · {}", if on { "On" } else { "Off" }))
        .focusable(true)
        .focus_ring(1.5, 1.5, c(chrome::FOCUS_RING))
        .w(36.)
        .h(20.)
        .px(3.)
        .radius(10.)
        .center_y()
        .fill(c(if on { 0x3875bd } else { 0x39404a }))
        .hover(c(if on { 0x4484d8 } else { 0x4b515a }))
        .on_press(move |s: &mut State| {
            s.editor.hover_preview = None;
            s.editor.edit(|n| if on { n.turn_shader_off() } else { n.turn_shader_on() })
        });
    if on {
        switch = switch.child(spacer());
    }
    switch = switch.child(el().size(14., 14.).radius(7.).fill(c(0xf4f6f9)));

    let pack = s.pack();
    let strip_h = 44.;
    shown.d = format!("M0 0H{SHADER_W}V{strip_h}H0Z");
    shown.text = None;
    shown.corner_radius = None;
    shown.set_corner_radius(6.);
    (shown.x, shown.y, shown.scale) = (0., 0., 1.);
    let paint = if crate::scene::is_no_fill(&n.fill) { "accent" } else { &n.fill };
    let strip = crate::finish::paint(
        rune::canvas(Shape::new().fill_area(
            &shown.rune_area(1.),
            hexc(pack.palette.get(paint).unwrap_or(paint)),
        ))
        .size(SHADER_W, strip_h),
        &shown,
        pack,
    )
    .key("shader-strip")
    .opacity(if on { 1. } else { 0.4 })
    .a11y_hidden();

    let moves = shown.shader_moves();
    let motion = shown.shader_motion();
    let live = on && moves;
    let pct = (motion * 100.).round();
    let ink = if live { INK } else { DIM };
    let thumb = 12.;
    let run = SHADER_W - thumb;
    let left = motion.min(1.) * run;
    let mut slider = el()
        .key("shader-motion")
        .role("slider")
        .label("Motion")
        .size(SHADER_W, 18.)
        .radius(5.)
        .range_value(f64::from(pct), 0., 100_f64.max(f64::from(pct)))
        .child(el().absolute(0., 7.).size(SHADER_W, 4.).radius(2.).fill(c(0x39404a)))
        .child(el().absolute(0., 7.).size(left + thumb * 0.5, 4.).radius(2.).fill(c(0x3875bd)))
        .child(
            el().absolute(left, 3.)
                .size(thumb, thumb)
                .radius(thumb * 0.5)
                .fill(c(if live { 0xf4f6f9 } else { 0x7a828d })),
        );
    slider = if live {
        slider
            .range_step(1.)
            .focusable(true)
            .focus_ring(1.5, 1.5, c(chrome::FOCUS_RING))
            .cursor(rune::Cursor::ResizeEw)
            .hit()
            .on_drag(move |s: &mut State, d: &mut Drag, tx| {
                tx.instant();
                motion_drag(s, d, thumb, run)
            })
            .on_step(move |s: &mut State, by, tx| {
                tx.instant();
                let next = (motion + by as f32 * 0.01).clamp(0., motion.max(1.));
                s.editor.edit(|n| n.set_shader_motion(next))
            })
    } else {
        slider.disabled(true).opacity(0.5)
    };
    let mut out = col()
        .gap(6.)
        .child(row().center_y().child(label("Shader", 13., 620., INK).grow(1.)).child(switch))
        .child(strip)
        .child(mono(name, 11., if on { INK } else { DIM }).truncate())
        .child(el().w_full().h(1.).fill(c(EDGE)))
        .child(
            row()
                .center_y()
                .child(label("Motion", 12., 560., ink).grow(1.))
                .child(mono(format!("{pct}%"), 11., ink)),
        )
        .child(slider);
    if known && !moves {
        out = out.child(label("This shader can’t move", 11., 500., DIM));
    }
    out.child(el().w_full().h(1.).fill(c(EDGE)))
}

/// Pressing the track jumps to that spot; grabbing the thumb moves it from where it is. The
/// canvas follows the drag, and letting go makes one undo step.
fn motion_drag(s: &mut State, d: &mut Drag, thumb: f32, run: f32) {
    if d.phase == Phase::Down {
        let Some(n) = s.editor.sel.and_then(|id| s.editor.scene.nodes.get(id)) else {
            return;
        };
        let from = n.shader_motion();
        if s.editor.editable(&s.editor.selection()).is_err() {
            return;
        }
        s.editor.page.scrub_drag = Some((s.editor.scene.clone(), f64::from(from)));
    }
    let Some((orig, from)) = s.editor.page.scrub_drag.as_ref() else {
        return;
    };
    let from = *from as f32;
    let left = from.min(1.) * run;
    let pressed = d.x - d.dx;
    let grabbed = (left - 2. ..=left + thumb + 2.).contains(&pressed);
    let next = if grabbed && d.dx == 0. {
        from
    } else {
        let to = if grabbed { left + d.dx } else { d.x - thumb * 0.5 };
        ((to / run).clamp(0., 1.) * 100.).round() / 100.
    };
    if d.phase == Phase::Up {
        s.editor.scene = s.editor.page.scrub_drag.take().unwrap().0;
        if !d.cancelled() && next != from {
            s.editor.edit(|n| n.set_shader_motion(next));
        }
        return;
    }
    let mut live = Vec::new();
    for id in s.editor.selection() {
        if let Some(mut n) = orig.nodes.get(id).cloned() {
            if next != from {
                n.set_shader_motion(next);
            }
            live.push((id, n));
        }
    }
    for (id, n) in live {
        s.editor.scene.nodes[id] = n;
    }
}

fn finishes(s: &State, n: &Node) -> El {
    let e = &s.editor;
    let mut side = col().gap(5.).child(shader_summary(s, n));
    use crate::finish::Finish;
    let chosen = n.material.is_none().then_some(n.finish);
    let item = move |finish: Finish| {
        with_preview(
            button(
                format!("finish-{}", finish.name()),
                finish.name(),
                if chosen == Some(finish) {
                    Kind::Selected
                } else {
                    Kind::Plain
                },
                true,
                move |s| {
                    s.editor.hover_preview = None;
                    s.editor.edit(|n| {
                        n.set_finish(finish);
                        if finish.flat() {
                            n.shimmer = false
                        }
                        n.sync_shader_to_fills();
                    })
                },
            )
            .grow(1.)
            .px(7.),
            e,
            PreviewEdit::Shader(finish),
        )
    };

    if let Some(index) = e.library {
        side = side.child(action("hide-library", "Back to quick shaders", |s| {
            s.editor.library = None
        }));
        for (row_id, pair) in Finish::COLLECTION_NAMES.chunks(2).enumerate() {
            let mut line = row().gap(5.);
            for (col_i, name) in pair.iter().enumerate() {
                let i = row_id * 2 + col_i;
                line = line.child(
                    button(
                        format!("finish-shelf-{i}"),
                        name,
                        if index == i {
                            Kind::Selected
                        } else {
                            Kind::Plain
                        },
                        true,
                        move |s| s.editor.library = Some(i),
                    )
                    .flex_basis(0.)
                    .grow(1.)
                    .px(6.),
                );
            }
            side = side.child(line);
        }
        let clamped = index.min(Finish::COLLECTIONS.len() - 1);
        for &finish in Finish::COLLECTIONS[clamped] {
            side = side.child(row().child(item(finish)));
        }
    } else {
        for pair in Finish::STUDIO.chunks(2) {
            side = side.child(
                row()
                    .gap(5.)
                    .children(pair.iter().copied().map(|f| item(f).flex_basis(0.))),
            );
        }
        let group = chosen.and_then(|f| Finish::COLLECTIONS.iter().position(|s| s.contains(&f)));
        side = side.child(
            button(
                "more-finishes",
                if group.is_some() {
                    n.finish.name()
                } else {
                    "More shaders"
                },
                if group.is_some() {
                    Kind::Selected
                } else {
                    Kind::Plain
                },
                true,
                move |s| s.editor.library = Some(group.unwrap_or(1)),
            )
            .px(8.),
        );
    }

    if let Some(m) = &n.material {
        side = side.child(mono(format!("Custom WGSL · {}", &m.digest()[..10]), 11., 0xff5934));
    }

    if n.shaded() {
        let sp = &n.shader_params;
        let cur_scale = sp.scale as f64;
        let cur_contrast = sp.contrast as f64;
        let cur_intensity = sp.intensity as f64;
        let cur_angle = sp.angle_deg as f64;
        let cur_grain = sp.grain as f64;
        let cur_speed = f64::from(n.shader_motion());
        let moves = n.shader_moves();

        side = side
            .child(
                row()
                    .gap(4.)
                    .center_y()
                    .child(label("DRAG VALUES", 10., 600., DIM).grow(1.))
                    .child(with_preview(
                        action("sp-reset", "Reset", |s| {
                            s.editor.hover_preview = None;
                            s.editor.edit(|node| {
                                node.shader_params = crate::scene::ShaderParams::default();
                                node.sync_shader_to_fills();
                            });
                        })
                        .h(20.)
                        .px(6.),
                        e,
                        PreviewEdit::ShaderReset,
                    )),
            )
            .child(
                row()
                    .gap(4.)
                    .child(
                        scrub_field(
                            "sp-scrub-scale",
                            "Scale",
                            format!("{cur_scale:.2}×"),
                            cur_scale,
                            0.015,
                            0.25,
                            4.0,
                            |node, v| {
                                node.shader_params.scale = v as f32;
                                node.sync_shader_to_fills();
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    )
                    .child(
                        scrub_field(
                            "sp-scrub-contrast",
                            "Contrast",
                            format!("{cur_contrast:.2}"),
                            cur_contrast,
                            0.012,
                            0.25,
                            2.5,
                            |node, v| {
                                node.shader_params.contrast = v as f32;
                                node.sync_shader_to_fills();
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    ),
            )
            .child(
                row()
                    .gap(4.)
                    .child(
                        scrub_field(
                            "sp-scrub-intensity",
                            "Opacity",
                            format!("{:.0}%", cur_intensity * 100.0),
                            cur_intensity,
                            0.006,
                            0.0,
                            1.0,
                            |node, v| {
                                node.shader_params.intensity = v as f32;
                                node.sync_shader_to_fills();
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    )
                    .child(
                        scrub_field(
                            "sp-scrub-angle",
                            "Angle",
                            format!("{cur_angle:.0}°"),
                            cur_angle,
                            1.2,
                            -180.0,
                            180.0,
                            |node, v| {
                                node.shader_params.angle_deg = v.round() as f32;
                                node.sync_shader_to_fills();
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    ),
            )
            .child(
                row()
                    .gap(4.)
                    .child(
                        scrub_field(
                            "sp-scrub-grain",
                            "Grain",
                            format!("{:.0}%", cur_grain * 100.0),
                            cur_grain,
                            0.006,
                            0.0,
                            1.0,
                            |node, v| {
                                node.shader_params.grain = v as f32;
                                node.sync_shader_to_fills();
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    )
                    .children(moves.then(|| {
                        scrub_field(
                            "sp-scrub-speed",
                            "Speed",
                            format!("{cur_speed:.1}×"),
                            cur_speed,
                            0.015,
                            0.0,
                            3.0,
                            |node, v| node.set_shader_motion(v as f32),
                        )
                        .grow(1.)
                        .flex_basis(0.)
                    })),
            );

        let cur_phase = sp.phase as f64;
        side = side
            .child(label("Reflection motion", 10., 500., DIM))
            .child(
                // Side by side these are wider than the panel, and push its right edge out.
                col()
                    .gap(4.)
                    .child(
                        scrub_field(
                            "sp-scrub-phase",
                            "Phase",
                            format!("{cur_phase:.2}"),
                            cur_phase,
                            0.005,
                            -4.0,
                            4.0,
                            |node, v| {
                                node.shader_params.phase = ((v * 100.0).round() / 100.0) as f32;
                                node.sync_shader_to_fills();
                            },
                        ),
                    )
                    .child(
                        compact_btn(
                            "sp-sweep-reflection",
                            "Sweep reflection (S0 → S1)",
                            Kind::Plain,
                            true,
                            |s| sweep_reflection_action(s),
                        ),
                    ),
            );

        let tint_opts = [
            ("Auto", None),
            ("Accent", Some("accent")),
            ("Ink", Some("ink")),
            ("Paper", Some("surface")),
            ("Danger", Some("danger")),
        ];
        let mut tint_col = col().gap(3.);
        for chunk in tint_opts.chunks(3) {
            let mut r = row().gap(3.);
            for &(lbl, val) in chunk {
                let active = sp.tint.as_deref() == val;
                let owned = val.map(str::to_owned);
                let pv = PreviewEdit::ShaderTint(owned.clone());
                r = r.child(with_preview(
                    compact_btn(
                        format!("sp-tint-{lbl}"),
                        lbl,
                        if active { Kind::Selected } else { Kind::Plain },
                        true,
                        move |s| {
                            let v = owned.clone();
                            s.editor.hover_preview = None;
                            s.editor.edit(|node| {
                                node.shader_params.tint = v.clone();
                                node.sync_shader_to_fills();
                            });
                        },
                    )
                    .flex_basis(0.)
                    .grow(1.),
                    e,
                    pv,
                ));
            }
            tint_col = tint_col.child(r);
        }
        side = side
            .child(label("Secondary tint", 10., 500., DIM))
            .child(tint_col);

        let mask_opts = [
            crate::scene::ShaderMask::Full,
            crate::scene::ShaderMask::Shadows,
            crate::scene::ShaderMask::Highlights,
            crate::scene::ShaderMask::Midtones,
            crate::scene::ShaderMask::Edges,
        ];
        let mut mask_col = col().gap(3.);
        for chunk in mask_opts.chunks(3) {
            let mut r = row().gap(3.);
            for &m in chunk {
                let active = sp.mask == m;
                r = r.child(with_preview(
                    compact_btn(
                        format!("sp-mask-{}", m.label()),
                        m.label(),
                        if active { Kind::Selected } else { Kind::Plain },
                        true,
                        move |s| {
                            s.editor.hover_preview = None;
                            s.editor.edit(|node| {
                                node.shader_params.mask = m;
                                node.sync_shader_to_fills();
                            });
                        },
                    )
                    .flex_basis(0.)
                    .grow(1.),
                    e,
                    PreviewEdit::ShaderMask(m),
                ));
            }
            mask_col = mask_col.child(r);
        }
        side = side
            .child(label("Mask on fill / gradient", 10., 500., DIM))
            .child(mask_col);
        if sp.mask != crate::scene::ShaderMask::Full {
            let cur_thresh = sp.mask_threshold as f64;
            let cur_soft = sp.mask_softness as f64;
            side = side.child(
                row()
                    .gap(4.)
                    .child(
                        scrub_field(
                            "sp-scrub-thresh",
                            "Cutoff",
                            format!("{:.0}%", cur_thresh * 100.0),
                            cur_thresh,
                            0.005,
                            0.05,
                            0.95,
                            |node, v| {
                                node.shader_params.mask_threshold = v as f32;
                                node.sync_shader_to_fills();
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    )
                    .child(
                        scrub_field(
                            "sp-scrub-soft",
                            "Feather",
                            format!("{:.0}%", cur_soft * 100.0),
                            cur_soft,
                            0.004,
                            0.02,
                            0.5,
                            |node, v| {
                                node.shader_params.mask_softness = v as f32;
                                node.sync_shader_to_fills();
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    ),
            );
        }

        let blend_opts = [
            crate::scene::ShaderBlend::Normal,
            crate::scene::ShaderBlend::Multiply,
            crate::scene::ShaderBlend::Screen,
            crate::scene::ShaderBlend::Overlay,
            crate::scene::ShaderBlend::SoftLight,
        ];
        let mut sblend_col = col().gap(3.);
        for chunk in blend_opts.chunks(3) {
            let mut r = row().gap(3.);
            for &b in chunk {
                let active = sp.blend == b;
                r = r.child(with_preview(
                    compact_btn(
                        format!("sp-blend-{}", b.label()),
                        b.label(),
                        if active { Kind::Selected } else { Kind::Plain },
                        true,
                        move |s| {
                            s.editor.hover_preview = None;
                            s.editor.edit(|node| {
                                node.shader_params.blend = b;
                                node.sync_shader_to_fills();
                            });
                        },
                    )
                    .flex_basis(0.)
                    .grow(1.),
                    e,
                    PreviewEdit::ShaderBlend(b),
                ));
            }
            sblend_col = sblend_col.child(r);
        }
        side = side
            .child(label("Shader blend", 10., 500., DIM))
            .child(sblend_col)
            .child(horizon::inspector_light(e, n));

        let active = n.shader_motion() > 0.;
        side = side.child(compact_btn(
            "shimmer",
            if active {
                "Pause shader motion"
            } else {
                "Animate shader"
            },
            if active { Kind::Selected } else { Kind::Plain },
            moves,
            move |s| s.editor.edit(|n| n.play_shader(!active)),
        ));
    }

    // Custom WGSL Shader Studio (live Naga-validated editor + project presets)
    let wgsl_open = e.wgsl_open;
    let init_src = n
        .material
        .as_ref()
        .map(|m| m.source().to_owned())
        .unwrap_or_else(|| crate::material::STARTER_TEMPLATES[0].1.to_owned());
    side = side.child(
        row()
            .gap(4.)
            .child(
                button(
                    "toggle-wgsl-studio",
                    if wgsl_open {
                        "Hide WGSL editor"
                    } else {
                        "Edit WGSL shader"
                    },
                    if wgsl_open { Kind::Selected } else { Kind::Plain },
                    true,
                    move |s| {
                        s.editor.wgsl_open = !wgsl_open;
                        if s.editor.wgsl_open {
                            if s.editor.wgsl_code.text.trim().is_empty() {
                                s.editor.wgsl_code = TextEdit::new(&init_src);
                            }
                            refresh_wgsl_presets(s);
                        }
                    },
                )
                .grow(1.)
                .flex_basis(0.)
                .px(6.),
            )
            .child(action("import-wgsl", "Import .wgsl", import_wgsl).px(6.)),
    );

    if wgsl_open {
        let mut tmpl_row = row().gap(3.);
        for (idx, (tname, tsrc)) in crate::material::STARTER_TEMPLATES.iter().enumerate() {
            let short = tname.split_whitespace().next().unwrap_or(tname);
            let src_str = (*tsrc).to_owned();
            let slug = tname.to_ascii_lowercase().replace(' ', "-");
            let tkey = format!("wgsl-tmpl-{idx}");
            tmpl_row = tmpl_row.child(
                action(&tkey, short, move |s| {
                    s.editor.wgsl_code = TextEdit::new(&src_str);
                    s.editor.wgsl_name = TextEdit::new(&slug);
                    s.editor.wgsl_error = None;
                })
                .grow(1.)
                .flex_basis(0.)
                .h(22.)
                .px(3.),
            );
        }
        side = side
            .child(label("Starter WGSL templates", 10., 500., DIM))
            .child(tmpl_row)
            .child(
                rune::text_input(&e.wgsl_code, TextStyle::new(11., 480.))
                    .key("wgsl-code-input")
                    .placeholder("fn material(uv, normal, color, time) -> vec3<f32>", c(DIM))
                    .color(c(INK))
                    .fill(c(RAISED))
                    .border(1., c(EDGE))
                    .radius(6.)
                    .px(6.)
                    .py(5.)
                    .on_edit(|s: &mut State| &mut s.editor.wgsl_code),
            )
            .child(
                row()
                    .gap(4.)
                    .child(
                        action("wgsl-apply", "Apply WGSL", apply_wgsl_inline)
                            .grow(1.)
                            .flex_basis(0.)
                            .h(24.),
                    )
                    .child(
                        rune::text_input(&e.wgsl_name, TextStyle::new(11., 480.))
                            .key("wgsl-preset-name")
                            .placeholder("preset-name", c(DIM))
                            .color(c(INK))
                            .fill(c(RAISED))
                            .border(1., c(EDGE))
                            .radius(6.)
                            .px(6.)
                            .h(24.)
                            .grow(1.)
                            .flex_basis(0.)
                            .on_edit(|s: &mut State| &mut s.editor.wgsl_name),
                    )
                    .child(action("wgsl-save", "Save", save_wgsl_preset).h(24.).px(7.)),
            );
        if let Some(err) = &e.wgsl_error {
            side = side.child(label(err, 10., 500., 0xff6b57));
        }
        if !e.wgsl_presets.is_empty() {
            side = side.child(label("Saved project shaders", 10., 500., DIM));
            for (slug, path) in e.wgsl_presets.iter().take(8) {
                let p = path.clone();
                let nm = slug.clone();
                let pkey = format!("wgsl-preset-{slug}");
                side = side.child(
                    action(&pkey, slug, move |s| {
                        if let Ok(src) = std::fs::read_to_string(&p) {
                            s.editor.wgsl_code = TextEdit::new(&src);
                            s.editor.wgsl_name = TextEdit::new(&nm);
                            s.editor.wgsl_error = None;
                        }
                        let res = apply_wgsl(s, &p);
                        report(s, res);
                    })
                    .h(22.)
                    .px(6.),
                );
            }
        }
    }

    side = side.child(
        el().key("shader-gen-agent")
            .role("button")
            .label("Ask agent for shader")
            .focusable(true)
            .h(26.)
            .px(8.)
            .gap(6.)
            .center()
            .radius(5.)
            .fill(c(RAISED))
            .hover(c(HOVER))
            .on_press(|s: &mut State, tx: &mut Tx| {
                open_agent_with_prompt(
                    s,
                    tx,
                    "Write a custom WGSL shader for the selected layer: ",
                );
            })
            .child(label("Generate shader with agent", 11.5, 540., INK).truncate()),
    )
    .child(
        action("shader-browse-studies", "Browse 1,001 GLSL Studies", |s| {
            s.editor.page.inspector_popover = 0;
            workspace::switch(s, workspace::Tab::Mood);
            s.editor.curate_open = true;
            s.editor.curate_source = 4; // GLSL Studies
        })
        .h(26.),
    );

    side
}

// Disclosure state belongs to the editor, independent of the document's undo history.
const LAYOUT: u16 = 2;
const FINISH: u16 = 4;
const ARRANGE: u16 = 8;
const BLEND: u16 = 16;
const GRADIENT: u16 = 32;
const GRP_EFFECTS: u16 = 64;
const GRP_MOTION: u16 = 128;
const GRP_SYSTEM: u16 = 256;
const GRP_CHECKS: u16 = 512;

fn appearance_compact(e: &Editor, n: &Node) -> El {
    let op = n.opacity.clamp(0.0, 1.0);
    let rad = n.corner_radius.unwrap_or(0.0);
    let rot = n.rotation_deg;
    let mut row1 = row().gap(4.).child(
        scrub_field(
            "app-scrub-opacity",
            "Opacity",
            format!("{:.0}%", op * 100.0),
            op,
            0.006,
            0.0,
            1.0,
            |node, v| node.opacity = v,
        )
        .grow(1.)
        .flex_basis(0.),
    );
    if n.supports_corner_radius() {
        row1 = row1.child(
            scrub_field(
                "app-scrub-radius",
                "Radius",
                format!("{:.0}", rad),
                rad,
                0.5,
                0.0,
                256.0,
                |node, v| node.set_corner_radius(v.round()),
            )
            .grow(1.)
            .flex_basis(0.),
        );
    } else {
        row1 = row1.child(
            scrub_field(
                "app-scrub-rot",
                "Angle",
                format!("{:.0}°", rot),
                rot,
                1.0,
                -360.0,
                360.0,
                |node, v| node.rotation_deg = v.round() % 360.0,
            )
            .grow(1.)
            .flex_basis(0.),
        );
    }
    let mut panel = col().gap(5.).child(row1);
    if n.supports_corner_radius() {
        let mut row2 = row().gap(4.).child(
            scrub_field(
                "app-scrub-rot",
                "Angle",
                format!("{:.0}°", rot),
                rot,
                1.0,
                -360.0,
                360.0,
                |node, v| node.rotation_deg = v.round() % 360.0,
            )
            .grow(1.)
            .flex_basis(0.),
        );
        if n.is_frame() {
            let clip = n.clip_content;
            row2 = row2.child(
                compact_btn(
                    "clip-content",
                    if clip { "Clip · On" } else { "Clip · Off" },
                    if clip { Kind::Selected } else { Kind::Plain },
                    true,
                    move |s| s.editor.edit(|node| node.clip_content = !clip),
                )
                .grow(1.)
                .flex_basis(0.),
            );
        } else {
            let masked = n.is_mask;
            row2 = row2.child(
                compact_btn(
                    "toggle-mask",
                    if masked { "◐ Mask · On" } else { "◐ Mask" },
                    if masked { Kind::Selected } else { Kind::Plain },
                    true,
                    move |s| {
                        let r = s.editor.toggle_mask_selection();
                        report(s, r);
                    },
                )
                .grow(1.)
                .flex_basis(0.),
            );
        }
        panel = panel.child(row2);
    } else if !n.is_frame() {
        let masked = n.is_mask;
        let mut vec_row = row().gap(4.).child(
            compact_btn(
                "toggle-mask",
                if masked { "◐ Mask · On" } else { "◐ Mask" },
                if masked { Kind::Selected } else { Kind::Plain },
                true,
                move |s| {
                    let r = s.editor.toggle_mask_selection();
                    report(s, r);
                },
            )
            .grow(1.)
            .flex_basis(0.),
        );
        if n.text.is_some() || !n.effective_strokes().is_empty() {
            vec_row = vec_row.child(
                compact_btn(
                    "outline-node",
                    if n.text.is_some() { "Outline Text" } else { "Outline Stroke" },
                    Kind::Plain,
                    true,
                    |s| {
                        let pack = s.pack().clone();
                        let r = s.editor.outline_selection(&pack);
                        report(s, r);
                    },
                )
                .grow(1.)
                .flex_basis(0.),
            );
        }
        panel = panel.child(vec_row);
    }
    if n.supports_corner_radius() && !n.is_frame() && (n.text.is_some() || !n.effective_strokes().is_empty()) {
        panel = panel.child(
            compact_btn(
                "outline-node",
                if n.text.is_some() { "Outline Text" } else { "Outline Stroke" },
                Kind::Plain,
                true,
                |s| {
                    let pack = s.pack().clone();
                    let r = s.editor.outline_selection(&pack);
                    report(s, r);
                },
            )
            .w_full(),
        );
    }
    if e.points {
        panel = panel.child(
            row()
                .key("bezier-tools")
                .gap(4.)
                .child(
                    compact_btn(
                        "bezier-smooth",
                        "Smooth / Corner (S)",
                        Kind::Plain,
                        e.sel_anchor.is_some(),
                        |s| {
                            let r = s.editor.toggle_smooth_selected_anchor();
                            report(s, r);
                        },
                    )
                    .grow(1.)
                    .flex_basis(0.),
                )
                .child(
                    compact_btn(
                        "bezier-del-pt",
                        "Del pt",
                        Kind::Plain,
                        e.sel_anchor.is_some(),
                        |s| {
                            let r = s.editor.delete_selected_anchor();
                            report(s, r);
                        },
                    )
                    .h(24.),
                ),
        );
    }
    let vec_sel_count = e
        .selection()
        .iter()
        .filter(|id| e.scene.nodes.get(**id).is_some_and(|nd| !nd.is_frame()))
        .count();
    if vec_sel_count >= 2 {
        panel = panel.child(
            row()
                .key("boolean-ops-bar")
                .gap(3.)
                .child(
                    compact_btn("bool-union", "Union", Kind::Plain, true, |s| {
                        let r = s.editor.boolean_selection(crate::vector::BooleanOp::Union);
                        report(s, r);
                    })
                    .grow(1.)
                    .flex_basis(0.),
                )
                .child(
                    compact_btn("bool-sub", "Sub", Kind::Plain, true, |s| {
                        let r = s.editor.boolean_selection(crate::vector::BooleanOp::Subtract);
                        report(s, r);
                    })
                    .grow(1.)
                    .flex_basis(0.),
                )
                .child(
                    compact_btn("bool-int", "Int", Kind::Plain, true, |s| {
                        let r = s.editor.boolean_selection(crate::vector::BooleanOp::Intersect);
                        report(s, r);
                    })
                    .grow(1.)
                    .flex_basis(0.),
                )
                .child(
                    compact_btn("bool-xor", "Xor", Kind::Plain, true, |s| {
                        let r = s.editor.boolean_selection(crate::vector::BooleanOp::Exclude);
                        report(s, r);
                    })
                    .grow(1.)
                    .flex_basis(0.),
                ),
        );
    }
    panel
}
fn section(
    e: &Editor,
    bit: u16,
    name: &'static str,
    summary: impl Into<String>,
    open: bool,
    build: impl FnOnce() -> El,
) -> El {
    let expanded = open ^ (e.nav.sections & bit != 0);
    let mut panel = col().gap(4.).child(el().w_full().h(1.).fill(c(EDGE)));
    panel = panel.child(
        row()
            .h(25.)
            .center_y()
            .gap(4.)
            .px(2.)
            .radius(4.)
            .hover(c(RAISED))
            .key(format!("section-{name}"))
            .focus_ring(1.5,1.5,c(chrome::FOCUS_RING))
            .role("button")
            .label(name)
            .focusable(true)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                tx.instant();
                s.editor.nav.sections ^= bit;
            })
            .child(label(name, 13., 620., INK))
            .child(label(summary, 12., 470., DIM).grow(1.).min_w(0.).truncate())
            .child(mono(if expanded { "−" } else { "+" }, 14., DIM)),
    );
    if expanded {
        panel = panel.child(build());
    }
    panel
}

/// 1-line collapsible secondary disclosure row (`▸` / `▾`), collapsed by default unless toggled
/// open or deep-linked via `show_section`.
fn disclosure(
    e: &Editor,
    bit: u16,
    key: &'static str,
    title: &'static str,
    summary: impl Into<String>,
    build: impl FnOnce() -> El,
) -> El {
    let expanded = (e.nav.sections & bit) != 0;
    let glyph_txt = if expanded { chrome::GLYPH_OPEN } else { chrome::GLYPH_CLOSED };
    let mut panel = col().gap(4.).child(el().w_full().h(1.).fill(c(EDGE)));
    panel = panel.child(
        row()
            .h(28.)
            .center_y()
            .gap(4.)
            .px(4.)
            .radius(5.)
            .fill(c(if expanded { chrome::SELECTED_ROW } else { PANEL }))
            .hover(c(RAISED))
            .key(key)
            .role("button")
            .label(title)
            .focusable(true)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                tx.instant();
                s.editor.nav.sections ^= bit;
            })
            .child(mono(glyph_txt, 11.5, if expanded { chrome::SELECTED_INK } else { DIM }))
            .child(label(title, 12., 600., if expanded { INK } else { 0xc3ccd6 }))
            .child(
                mono(summary, 11.5, DIM)
                    .grow(1.)
                    .min_w(0.)
                    .truncate(),
            ),
    );
    if expanded {
        panel = panel.child(build());
    }
    panel
}

fn rgb_to_hsl(rgb: [u8; 3]) -> (f32, f32, f32) {
    let r = rgb[0] as f32 / 255.0;
    let g = rgb[1] as f32 / 255.0;
    let b = rgb[2] as f32 / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-5 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let mut h = if (max - r).abs() < 1e-5 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    (h.rem_euclid(360.0), s.clamp(0.0, 1.0), l.clamp(0.0, 1.0))
}

fn hsl_to_rgb(h: f32, s: f32, l: f32) -> [u8; 3] {
    let h = h.rem_euclid(360.0) / 360.0;
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    if s < 1e-5 {
        let v = (l * 255.0).round().clamp(0.0, 255.0) as u8;
        return [v, v, v];
    }
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| -> f32 {
        if t < 0.0 { t += 1.0; }
        if t > 1.0 { t -= 1.0; }
        if t < 1.0 / 6.0 { return p + (q - p) * 6.0 * t; }
        if t < 0.5 { return q; }
        if t < 2.0 / 3.0 { return p + (q - p) * (2.0 / 3.0 - t) * 6.0; }
        p
    };
    let r = (hue2rgb(h + 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8;
    let g = (hue2rgb(h) * 255.0).round().clamp(0.0, 255.0) as u8;
    let b = (hue2rgb(h - 1.0 / 3.0) * 255.0).round().clamp(0.0, 255.0) as u8;
    [r, g, b]
}

fn rgb_u32(rgb: [u8; 3]) -> u32 {
    ((rgb[0] as u32) << 16) | ((rgb[1] as u32) << 8) | (rgb[2] as u32)
}

fn active_solid_or_fill_color<'a>(n: &'a Node, target_idx: Option<usize>) -> &'a str {
    if !n.fills.is_empty() {
        let resolved = target_idx
            .filter(|&i| i < n.fills.len())
            .or_else(|| {
                n.fills
                    .iter()
                    .rposition(|f| matches!(f.kind, crate::scene::FillKind::Solid { .. }))
            });
        if let Some(idx) = resolved {
            match &n.fills[idx].kind {
                crate::scene::FillKind::Solid { color } => return color.as_str(),
                crate::scene::FillKind::Gradient { ramp } => {
                    if let Some(st) = ramp.stops.first() {
                        return st.color.as_str();
                    }
                }
                _ => {}
            }
        }
    }
    n.fill.as_str()
}

fn apply_wheel_color(s: &mut State, hex: String, phase: Phase, cancelled: bool) {
    let target_idx = s.editor.page.active_fill_idx;
    let token_key = s
        .editor
        .sel
        .and_then(|id| s.editor.scene.nodes.get(id))
        .map(|n| active_solid_or_fill_color(n, target_idx).to_owned())
        .filter(|k| s.pack().palette.get(k).is_some());
    let edit_token = s.editor.nav.color_wheel_token && token_key.is_some();

    if edit_token {
        let Some(key) = token_key else { return };
        match phase {
            Phase::Down => {
                s.editor.nav.color_wheel_pack_drag = Some(s.doc.pack.clone());
                let mut next = s.doc.pack.clone();
                if let Some(slot) = next.palette.get_mut(&key) {
                    *slot = hex;
                    s.doc.pack = next;
                }
            }
            Phase::Move | Phase::Up => {
                if cancelled {
                    if let Some(orig) = s.editor.nav.color_wheel_pack_drag.take() {
                        s.doc.pack = orig;
                    }
                    return;
                }
                let mut next = s.doc.pack.clone();
                if let Some(slot) = next.palette.get_mut(&key) {
                    *slot = hex;
                }
                if phase == Phase::Up {
                    if let Some(orig) = s.editor.nav.color_wheel_pack_drag.take() {
                        s.doc.pack = orig;
                        s.set(next);
                    }
                } else {
                    s.doc.pack = next;
                }
            }
        }
        return;
    }

    match phase {
        Phase::Down => {
            let ids = s.editor.selection();
            if s.editor.editable(&ids).is_err() {
                return;
            }
            s.editor.nav.color_wheel_drag = Some(s.editor.scene.clone());
            for &id in &ids {
                if let Some(node) = s.editor.scene.nodes.get_mut(id) {
                    set_fill_at(node, target_idx, hex.clone());
                }
            }
        }
        Phase::Move | Phase::Up => {
            if cancelled {
                if let Some(orig) = s.editor.nav.color_wheel_drag.take() {
                    s.editor.scene = orig;
                }
                return;
            }
            let ids = s.editor.selection();
            for &id in &ids {
                if let Some(node) = s.editor.scene.nodes.get_mut(id) {
                    set_fill_at(node, target_idx, hex.clone());
                }
            }
            if phase == Phase::Up
                && let Some(orig) = s.editor.nav.color_wheel_drag.take()
            {
                let cand = std::mem::replace(&mut s.editor.scene, orig);
                if let Err(err) = s.editor.commit_scene(cand) {
                    report(s, Err(err));
                }
            }
        }
    }
}

fn wheel_disc_pixels(lightness: f32) -> rune::Pixels {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<(u16, rune::Pixels)>>> =
        std::sync::OnceLock::new();
    let key = (lightness.clamp(0.0, 1.0) * 1000.0).round() as u16;
    let lock = CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(guard) = lock.lock()
        && let Some((k, ref px)) = *guard
        && k == key
    {
        return px.clone();
    }
    const DIM: u32 = 156;
    let half = DIM as f32 * 0.5;
    let radius = 72.0_f32;
    let mut rgba = vec![0u8; (DIM * DIM * 4) as usize];
    for py in 0..DIM {
        let dy = (py as f32 + 0.5) - half;
        for px_i in 0..DIM {
            let dx = (px_i as f32 + 0.5) - half;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist > radius + 1.5 {
                continue;
            }
            let idx = ((py * DIM + px_i) * 4) as usize;
            if dist > radius - 0.5 {
                // Crisp 1.5px anti-aliased border ring.
                let edge_alpha = ((radius + 1.5 - dist).clamp(0.0, 1.0) * 180.0) as u8;
                rgba[idx] = 0x3b;
                rgba[idx + 1] = 0x42;
                rgba[idx + 2] = 0x4c;
                rgba[idx + 3] = edge_alpha;
                continue;
            }
            let sat = (dist / radius).clamp(0.0, 1.0);
            let hue = dy.atan2(dx).to_degrees().rem_euclid(360.0);
            let [r, g, b] = hsl_to_rgb(hue, sat, lightness);
            let alpha = ((radius - dist).clamp(0.0, 1.0) * 255.0) as u8;
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = alpha;
        }
    }
    let pixels = rune::Pixels::from_rgba(DIM, DIM, rgba);
    if let Ok(mut guard) = lock.lock() {
        *guard = Some((key, pixels.clone()));
    }
    pixels
}

fn lightness_bar_pixels(h_deg: f32, sat: f32) -> rune::Pixels {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Option<((u16, u16), rune::Pixels)>>> =
        std::sync::OnceLock::new();
    let key = (
        (h_deg.rem_euclid(360.0) * 10.0).round() as u16,
        (sat.clamp(0.0, 1.0) * 1000.0).round() as u16,
    );
    let lock = CACHE.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(guard) = lock.lock()
        && let Some((k, ref px)) = *guard
        && k == key
    {
        return px.clone();
    }
    const W: u32 = 156;
    const H: u32 = 12;
    let mut row_rgb = Vec::with_capacity(W as usize);
    for x in 0..W {
        let l = 0.08 + 0.86 * (x as f32 / (W - 1) as f32);
        row_rgb.push(hsl_to_rgb(h_deg, sat, l));
    }
    let mut rgba = vec![0u8; (W * H * 4) as usize];
    for y in 0..H {
        for x in 0..W {
            let [r, g, b] = row_rgb[x as usize];
            let idx = ((y * W + x) * 4) as usize;
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = 255;
        }
    }
    let pixels = rune::Pixels::from_rgba(W, H, rgba);
    if let Ok(mut guard) = lock.lock() {
        *guard = Some((key, pixels.clone()));
    }
    pixels
}

fn color_wheel_panel(s: &State, n: &Node) -> El {
    let active_tok = active_solid_or_fill_color(n, s.editor.page.active_fill_idx);
    let raw_hex = s.pack().palette.get(active_tok).unwrap_or(active_tok);
    let rgb = crate::pack::parse_hex(raw_hex).unwrap_or([255, 206, 88]);
    let (h_deg, sat, l_cur) = rgb_to_hsl(rgb);
    let active_l = if s.editor.nav.color_wheel_l > 0.01 {
        s.editor.nav.color_wheel_l
    } else {
        l_cur.clamp(0.12, 0.92)
    };
    let is_token = s.pack().palette.get(active_tok).is_some();

    // Smooth cached 156×156 GPU-uploaded polar HSL disc (zero per-frame SVG parsing!).
    let size = 156.0_f64;
    let cx = size * 0.5;
    let cy = size * 0.5;
    let radius = 72.0_f64;
    let disc_px = wheel_disc_pixels(active_l);
    let ang = (h_deg as f64).to_radians();
    let dist = (sat as f64).clamp(0.0, 1.0) * radius;
    let dot_x = (cx + dist * ang.cos()) as f32;
    let dot_y = (cy + dist * ang.sin()) as f32;

    let wheel_el = el()
        .key("color-wheel-disc")
        .role("slider")
        .label("Color wheel hue and saturation")
        .size(size as f32, size as f32)
        .hit()
        .cursor(rune::Cursor::Crosshair)
        .on_drag(move |s: &mut State, d: &mut Drag, tx| {
            tx.instant();
            let px = (d.x as f64) - cx;
            let py = (d.y as f64) - cy;
            let h = py.atan2(px).to_degrees().rem_euclid(360.0) as f32;
            let sat = ((px * px + py * py).sqrt() / radius).clamp(0.0, 1.0) as f32;
            let l = if s.editor.nav.color_wheel_l > 0.01 {
                s.editor.nav.color_wheel_l
            } else {
                l_cur.clamp(0.15, 0.85)
            };
            s.editor.nav.color_wheel_l = l;
            let hex = crate::pack::to_hex(hsl_to_rgb(h, sat, l));
            apply_wheel_color(s, hex, d.phase, d.cancelled());
        })
        .child(el().size(size as f32, size as f32).pixels_fit(&disc_px, rune::SurfaceFit::Fill))
        .child(
            el().absolute(dot_x - 6., dot_y - 6.)
                .size(12., 12.)
                .radius(6.)
                .fill(c(rgb_u32(rgb)))
                .border(2., c(0xffffff)),
        );

    let bar_w = 156.0_f64;
    let bar_h = 16.0_f64;
    let bar_px = lightness_bar_pixels(h_deg, sat);
    let thumb_x = ((((active_l - 0.08) / 0.86).clamp(0.0, 1.0) as f64) * bar_w)
        .clamp(6.0, bar_w - 6.0) as f32;

    let light_el = el()
        .key("color-wheel-lightness")
        .role("slider")
        .label("Color wheel lightness")
        .size(bar_w as f32, bar_h as f32)
        .hit()
        .cursor(rune::Cursor::ResizeEw)
        .on_drag(move |s: &mut State, d: &mut Drag, tx| {
            tx.instant();
            let frac = ((d.x as f64) / bar_w).clamp(0.0, 1.0) as f32;
            let l = 0.08 + 0.86 * frac;
            s.editor.nav.color_wheel_l = l;
            let hex = crate::pack::to_hex(hsl_to_rgb(h_deg, sat, l));
            apply_wheel_color(s, hex, d.phase, d.cancelled());
        })
        .child(
            el().absolute(0., 2.)
                .size(bar_w as f32, 12.)
                .radius(6.)
                .clip_rounded(6.)
                .pixels_fit(&bar_px, rune::SurfaceFit::Fill),
        )
        .child(
            el().absolute(thumb_x - 6., 2.)
                .size(12., 12.)
                .radius(6.)
                .fill(c(rgb_u32(rgb)))
                .border(2., c(0xffffff)),
        );

    let mut box_el = col()
        .key("color-wheel-box")
        .px(8.)
        .py(8.)
        .gap(7.)
        .radius(8.)
        .fill(c(RAISED))
        .border(1., c(EDGE))
        .child(row().w_full().center().child(wheel_el))
        .child(row().w_full().center().child(light_el))
        .child(
            row()
                .w_full()
                .center_y()
                .gap(6.)
                .child(el().size(14., 14.).radius(4.).fill(c(rgb_u32(rgb))).border(1., c(EDGE)))
                .child(mono(crate::pack::to_hex(rgb), 11.5, INK).grow(1.))
                .child(mono(
                    format!("H{:.0}° S{:.0}% L{:.0}%", h_deg, sat * 100.0, active_l * 100.0),
                    10.,
                    DIM,
                )),
        );

    if is_token {
        let on_tok = s.editor.nav.color_wheel_token;
        box_el = box_el.child(
            row()
                .w_full()
                .gap(4.)
                .child(
                    button(
                        "wheel-mode-layer",
                        "Layer hex",
                        if !on_tok { Kind::Selected } else { Kind::Plain },
                        true,
                        |s| s.editor.nav.color_wheel_token = false,
                    )
                    .grow(1.)
                    .flex_basis(0.)
                    .h(24.),
                )
                .child(
                    button(
                        "wheel-mode-token",
                        &format!("Token · {active_tok}"),
                        if on_tok { Kind::Selected } else { Kind::Plain },
                        true,
                        |s| s.editor.nav.color_wheel_token = true,
                    )
                    .grow(1.)
                    .flex_basis(0.)
                    .h(24.),
                )
                .child(
                    compact_btn(
                        "eyedropper-pick",
                        "Pick",
                        if s.editor.eyedropper { Kind::Selected } else { Kind::Plain },
                        true,
                        |s| {
                            s.editor.eyedropper = !s.editor.eyedropper;
                            if !s.editor.eyedropper {
                                s.editor.eyedropper_hex = None;
                            }
                        },
                    )
                    .h(24.),
                ),
        );
    }
    box_el
}

fn transform_arrange_bar() -> El {
    let transform_row = row()
        .gap(3.)
        .child(
            action("flip-h", "Flip H", |s| {
                let r = s.editor.reflect(true);
                report(s, r);
            })
            .px(3.)
            .grow(1.)
            .flex_basis(0.)
            .h(25.),
        )
        .child(
            action("flip-v", "Flip V", |s| {
                let r = s.editor.reflect(false);
                report(s, r);
            })
            .px(3.)
            .grow(1.)
            .flex_basis(0.)
            .h(25.),
        )
        .child(
            action("rot-ccw-90", "↺90°", |s| {
                let r = s.editor.rotate_selection(-90.0);
                report(s, r);
            })
            .px(3.)
            .grow(1.)
            .flex_basis(0.)
            .h(25.),
        )
        .child(
            action("rot-cw-90", "↻90°", |s| {
                let r = s.editor.rotate_selection(90.0);
                report(s, r);
            })
            .px(3.)
            .grow(1.)
            .flex_basis(0.)
            .h(25.),
        );
    let arrange_row = row()
        .gap(3.)
        .child(
            action("arr-front", "Front", |s| s.editor.arrange(true, true))
                .px(3.)
                .grow(1.)
                .flex_basis(0.)
                .h(24.),
        )
        .child(
            action("arr-fwd", "Fwd", |s| s.editor.arrange(true, false))
                .px(3.)
                .grow(1.)
                .flex_basis(0.)
                .h(24.),
        )
        .child(
            action("arr-back", "Back", |s| s.editor.arrange(false, false))
                .px(3.)
                .grow(1.)
                .flex_basis(0.)
                .h(24.),
        )
        .child(
            action("arr-bottom", "Bottom", |s| s.editor.arrange(false, true))
                .px(3.)
                .grow(1.)
                .flex_basis(0.)
                .h(24.),
        );
    col().gap(4.).child(transform_row).child(arrange_row)
}

fn taste_pin_panel(e: &Editor, id: Id) -> Option<El> {
    let n = e.scene.nodes.get(id)?;
    if n.taste_pins.is_empty() {
        return None;
    }
    let count = n.taste_pins.props.len();
    let summary = if n.taste_pins.node {
        "Pinned layer (human)".to_string()
    } else {
        let preview = n
            .taste_pins
            .props
            .iter()
            .take(3)
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        if count > 3 {
            format!("Pinned ({count}): {preview}…")
        } else {
            format!("Pinned ({count}): {preview}")
        }
    };
    Some(
        row()
            .center()
            .gap(6.)
            .px(8.)
            .py(5.)
            .radius(7.)
            .fill(c(0x1f252e))
            .border(1., c(0x354354))
            .child(
                el().grow(1.)
                    .flex_basis(0.)
                    .clip_x()
                    .child(label(&summary, 10.5, 500., 0xb8cde4)),
            )
            .child(
                action("unpin-taste", "Unpin", move |s| {
                    let mut next = s.editor.scene.clone();
                    if let Some(node) = next.nodes.get_mut(id) {
                        node.taste_pins.clear();
                    }
                    let res = s.editor.commit_scene(next).map(|_| "Unpinned layer".into());
                    report(s, res);
                })
                .px(7.)
                .h(20.),
            ),
    )
}

fn swatches_preview(
    s: &State,
    key_prefix: &'static str,
    token: &str,
    preview_fn: impl Fn(&'static str) -> PreviewEdit + Copy + 'static,
    change: impl Fn(&mut State, &'static str) + Copy + 'static,
) -> El {
    let mut line = row().gap(4.);
    for key in [
        "ink",
        "accent",
        "muted",
        "danger",
        "surface",
        "bg",
        "border",
        "on_accent",
    ] {
        let active = token == key;
        let pv = preview_fn(key);
        let hovered = s.editor.hover_preview.as_ref() == Some(&pv);
        let base_col = hexc(s.pack().palette.get(key).unwrap());
        let el_key = if key_prefix.is_empty() {
            key.to_owned()
        } else {
            format!("{key_prefix}{key}")
        };
        line = line.child(
            el().key(el_key)
                .role("button")
                .label(key)
                .focusable(true)
                .grow(1.)
                .flex_basis(0.)
                .min_w(0.)
                .h(23.)
                .radius(5.)
                .fill(base_col)
                .hover(base_col)
                .border(
                    if hovered || active { 2. } else { 1. },
                    c(if hovered {
                        0xff5934
                    } else if active {
                        0x83b4ff
                    } else {
                        0x41464f
                    }),
                )
                .on_hover_change(move |s: &mut State, over, tx| {
                    s.editor.nav.hint = over.then_some(key);
                    s.editor.set_hover_preview(over, pv.clone());
                    tx.instant();
                })
                .on_press(move |s: &mut State| {
                    s.editor.hover_preview = None;
                    change(s, key);
                }),
        )
    }
    line
}
fn blend(e: &Editor, n: &Node) -> El {
    let mut block = col().gap(4.);
    for pair in [["normal", "multiply"], ["screen", "lighten"]] {
        let mut line = row().gap(4.);
        for mode in pair {
            line = line.child(with_preview(
                button(
                    mode,
                    mode,
                    if n.blend == mode {
                        Kind::Selected
                    } else {
                        Kind::Plain
                    },
                    true,
                    move |s| {
                        s.editor.hover_preview = None;
                        s.editor.edit(|n| n.blend = mode.into());
                    },
                )
                .grow(1.)
                .flex_basis(0.)
                .h(28.)
                .px(5.),
                e,
                PreviewEdit::Blend(mode.into()),
            ))
        }
        block = block.child(line);
    }
    block
}

fn active_gradient_of<'a>(n: &'a Node, target_idx: Option<usize>) -> Option<&'a crate::ramp::Ramp> {
    if !n.fills.is_empty() {
        if let Some(idx) = target_idx
            && let Some(fl) = n.fills.get(idx)
            && let crate::scene::FillKind::Gradient { ramp } = &fl.kind
        {
            return Some(ramp);
        }
        return n.fills.iter().rev().find_map(|fl| match &fl.kind {
            crate::scene::FillKind::Gradient { ramp } if fl.visible => Some(ramp),
            _ => None,
        });
    }
    n.gradient.as_ref()
}

fn attach_gradient(s: &mut State, kind: Option<bool>) {
    use crate::ramp::{Ramp, Stop};
    let target_idx = s.editor.page.active_fill_idx;
    s.editor.edit(|n| {
        if let Some(radial) = kind {
            let base_col = active_solid_or_fill_color(n, target_idx);
            let c0 = if base_col.is_empty() { "accent" } else { base_col }.to_owned();
            let c1 = if c0 == "accent" { "ink" } else { "accent" }.to_owned();
            let mut g = active_gradient_of(n, target_idx).cloned().unwrap_or_else(|| Ramp {
                radial,
                degrees: 0.,
                stops: vec![
                    Stop { offset: 0., color: c0 },
                    Stop { offset: 1., color: c1 },
                ],
            });
            g.radial = radial;
            if !n.fills.is_empty() {
                let slot = target_idx
                    .filter(|&i| i < n.fills.len())
                    .or_else(|| {
                        n.fills
                            .iter()
                            .rposition(|f| matches!(f.kind, crate::scene::FillKind::Gradient { .. }))
                    })
                    .or_else(|| {
                        n.fills
                            .iter()
                            .rposition(|f| matches!(f.kind, crate::scene::FillKind::Solid { .. }))
                    });
                if let Some(idx) = slot {
                    n.fills[idx].kind = crate::scene::FillKind::Gradient { ramp: g };
                    n.fills[idx].visible = true;
                } else {
                    n.fills.push(crate::scene::FillLayer {
                        kind: crate::scene::FillKind::Gradient { ramp: g },
                        opacity: 1.0,
                        blend: crate::scene::ShaderBlend::Normal,
                        visible: true,
                    });
                }
                n.sync_legacy_from_fills();
            } else {
                // Composable Surface Stack: keep active Shader/WGSL intact when layering a Gradient!
                n.gradient = Some(g);
            }
        } else if !n.fills.is_empty() {
            let slot = target_idx
                .filter(|&i| {
                    i < n.fills.len()
                        && matches!(n.fills[i].kind, crate::scene::FillKind::Gradient { .. })
                })
                .or_else(|| {
                    n.fills
                        .iter()
                        .rposition(|f| matches!(f.kind, crate::scene::FillKind::Gradient { .. }))
                });
            if let Some(idx) = slot {
                let first_col = match &n.fills[idx].kind {
                    crate::scene::FillKind::Gradient { ramp } => ramp
                        .stops
                        .first()
                        .map(|st| st.color.clone())
                        .unwrap_or_else(|| "accent".into()),
                    _ => "accent".into(),
                };
                n.fills[idx].kind = crate::scene::FillKind::Solid { color: first_col };
                n.sync_legacy_from_fills();
            }
        } else {
            n.gradient = None;
        }
    });
    s.editor.nav.stop = 0;
    s.editor.mono = false;
}
fn edit_ramp(s: &mut State, op: impl Fn(&mut crate::ramp::Ramp)) {
    let target_idx = s.editor.page.active_fill_idx;
    let ids = s.editor.selection();
    if ids
        .iter()
        .any(|&i| active_gradient_of(&s.editor.scene.nodes[i], target_idx).is_none())
    {
        report(
            s,
            Err("Choose a gradient for all selected layers first".into()),
        );
        return;
    }
    s.editor.edit(|n| {
        if !n.fills.is_empty() {
            let slot = target_idx
                .filter(|&i| {
                    i < n.fills.len()
                        && matches!(n.fills[i].kind, crate::scene::FillKind::Gradient { .. })
                })
                .or_else(|| {
                    n.fills
                        .iter()
                        .rposition(|f| matches!(f.kind, crate::scene::FillKind::Gradient { .. }))
                });
            if let Some(idx) = slot
                && let crate::scene::FillKind::Gradient { ramp } = &mut n.fills[idx].kind
            {
                op(ramp);
                n.sync_legacy_from_fills();
            }
        } else if let Some(g) = &mut n.gradient {
            op(g);
            n.fill = g.stops[0].color.clone();
        }
    });
}
fn gradient(s: &State, n: &Node) -> El {
    let target_idx = s.editor.page.active_fill_idx;
    let cur_grad = active_gradient_of(n, target_idx);
    let mut line = row().gap(4.);
    for (name, kind) in [
        ("Solid", None),
        ("Linear", Some(false)),
        ("Radial", Some(true)),
    ] {
        let active = cur_grad.map(|g| g.radial) == kind;
        line = line.child(
            el().key(format!("paint-{name}"))
                .role("button")
                .label(name)
                .focusable(true)
                .center()
                .grow(1.)
                .h(29.)
                .radius(7.)
                .fill(c(if active { 0x2c415f } else { RAISED }))
                .hover(c(HOVER))
                .child(label(name, 13., 550., if active { 0xdceaff } else { INK }).a11y_hidden())
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.instant();
                    attach_gradient(s, kind);
                }),
        );
    }
    let mut p = col().gap(6.).child(line);
    let Some(g) = cur_grad.filter(|g| g.stops.len() >= 2) else { return p };
    let chosen = s.editor.nav.stop.min(g.stops.len() - 1);
    let mut line = row().gap(5.);
    for (i, stop) in g.stops.iter().enumerate() {
        let hex = s.pack().palette.get(&stop.color).unwrap_or(&stop.color);
        line = line.child(
            el().key(format!("stop-{i}"))
                .role("button")
                .label(format!("Stop {} • {}", i + 1, stop.color))
                .focusable(true)
                .grow(1.)
                .flex_basis(0.)
                .h(22.)
                .radius(5.)
                .fill(hexc(hex))
                .border(
                    if i == chosen { 2. } else { 1. },
                    c(if i == chosen { BLUE } else { EDGE }),
                )
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    tx.instant();
                    s.editor.nav.stop = i;
                }),
        );
    }
    let stop = &g.stops[chosen];
    p = p
        .child(line)
        .child(mono(
            format!("{}%   ·   {}", (stop.offset * 100.).round(), stop.color),
            12.,
            DIM,
        ))
        .child(swatches_preview(
            s,
            "",
            &stop.color,
            move |k| PreviewEdit::GradientStop(chosen, k.into()),
            move |s, token| {
                let chosen = s.editor.nav.stop;
                edit_ramp(s, |g| {
                    if let Some(st) = g.stops.get_mut(chosen) {
                        st.color = token.into()
                    }
                })
            },
        ));
    let same = s.editor.selection().iter().all(|&id| {
        active_gradient_of(&s.editor.scene.nodes[id], target_idx)
            .is_some_and(|other| other.stops.len() == g.stops.len())
    });
    if !same {
        return p.child(label("Select equal stop counts to edit", 12., 500., DIM));
    }
    let count = g.stops.len();
    let mut row1 = row().gap(4.);
    if !g.radial {
        row1 = row1.child(
            action("turn", &format!("{:.0}°", g.degrees), |s| {
                edit_ramp(s, |g| g.degrees = (g.degrees + 15.).rem_euclid(360.))
            })
            .px(8.)
            .h(28.),
        );
    }
    p = p.child(
        row1.child(
            action("flip-stops", "Reverse", |s| {
                edit_ramp(s, |g| {
                    g.stops.reverse();
                    for st in &mut g.stops {
                        st.offset = 1. - st.offset
                    }
                })
            })
            .h(28.)
            .px(6.)
            .grow(1.),
        )
        .child(button("add-stop", "+", Kind::Icon, count < 6, move |s| {
            let i = chosen.min(count - 2);
            edit_ramp(s, move |g| {
                if let Some(pair) = g.stops.get(i..i + 2) {
                    let pos = (pair[0].offset + pair[1].offset) / 2.;
                    g.stops.insert(
                        i + 1,
                        crate::ramp::Stop {
                            offset: pos,
                            color: "muted".into(),
                        },
                    )
                }
            });
            s.editor.nav.stop = i + 1;
        }))
        .child(button(
            "remove-stop",
            "−",
            Kind::Icon,
            chosen > 0 && chosen < count - 1,
            move |s| {
                edit_ramp(s, move |g| {
                    if chosen > 0 && chosen + 1 < g.stops.len() {
                        g.stops.remove(chosen);
                    }
                });
                s.editor.nav.stop = chosen.saturating_sub(1);
            },
        )),
    );
    if chosen > 0 && chosen < count - 1 {
        let mut line = row().gap(4.);
        for (key, title, step) in [("earlier", "− 5%", -0.05), ("later", "+ 5%", 0.05)] {
            line = line.child(
                action(key, title, move |s| {
                    edit_ramp(s, |g| {
                        if chosen + 1 < g.stops.len() {
                            let v = g.stops[chosen].offset + step;
                            if v > g.stops[chosen - 1].offset && v < g.stops[chosen + 1].offset {
                                g.stops[chosen].offset = v;
                            }
                        }
                    })
                })
                .grow(1.)
                .h(27.),
            )
        }
        p = p.child(line);
    }
    p
}

fn inspect(s: &State, n: &Node) -> El {
    let tab=s.tab_id;
    let e = &s.editor;
    let ids = e.selection();
    let r = controls::bounds(&e.scene, &ids).unwrap_or_else(|| n.bounds());
    let mut p = col()
        .gap(7.)
        .child(heading("Selection"))
        .child(
            label(
                e.selection_name().unwrap_or_else(|| {
                    if ids.len() > 1 {
                        format!("{} layers", ids.len())
                    } else {
                        n.label().into()
                    }
                }),
                18.,
                620.,
                INK,
            )
            .truncate(),
        )
        .child(mono(
            format!("{:.2} × {:.2}", r.width(), r.height()),
            13.,
            INK,
        ))
        .child(mono(format!("X {:.2}   Y {:.2}", r.x0, r.y0), 12., DIM))
        .child(heading("System").pt(6.))
        .child(label(
            crate::system_tokens::active(s.pack()),
            14.,
            520.,
            INK,
        ));
    let targets = e.scene.scope(&ids);
    let mut colors = std::collections::HashSet::new();
    for &id in &targets {
        let layer = &e.scene.nodes[id];
        let stops: Vec<_> = if let Some(g) = &layer.gradient {
            g.stops.iter().map(|st| st.color.as_str()).collect()
        } else {
            vec![layer.fill.as_str()]
        };
        for role in stops {
            if !colors.insert(role) || colors.len() > 10 {
                continue;
            }
            let hex = s.pack().palette.get(role).unwrap_or(role);
            let css = crate::output::kit_role(role);
            p = p.child(
                row()
                    .gap(6.)
                    .center_y()
                    .child(
                        el().size(17., 17.)
                            .radius(4.)
                            .fill(hexc(hex))
                            .border(1., c(EDGE)),
                    )
                    .child(mono(role, 12., INK).grow(1.).min_w(0.).truncate())
                    .child(mono(hex, 12., DIM)),
            );
            if !css.is_empty() {
                p = p.child(mono(format!("--kit-{css}"), 11., DIM));
            }
        }
        if let Some(t) = &layer.text
            && let Some(r) = s.pack().typography.role(&t.role)
        {
            p = p.child(label(
                format!("{} · {} · {} px", t.role, r.family, r.size_px),
                12.,
                550.,
                INK,
            ));
        }
    }
    p = p.child(heading("Handoff").pt(6.));
    for (key, title, tsx) in [
        ("copy-spec", "Copy selection spec", false),
        ("copy-tsx", "Copy Kit TSX", true),
    ] {
        p = p.child(
            label(title, 13., 550., INK)
                .key(key)
                .role("button")
                .label(title)
                .focusable(true)
                .py(9.)
                .px(8.)
                .radius(6.)
                .fill(c(RAISED))
                .hover(c(HOVER))
                .on_press(
                    move |s: &mut State, tx: &mut Tx| match selection_source(s, tsx) {
                        Ok(body) => tx.copy_formats_then(
                            rune::ClipboardOffer::new().text(body),
                            move |s: &mut State, result, _| {
                                if s.tab_id!=tab{return}
                                report(
                                    s,
                                    if result.is_ok() {
                                        Ok("Copied selection to clipboard".into())
                                    } else {
                                        Err("Clipboard unavailable".into())
                                    },
                                );
                            },
                        ),
                        Err(error) => report(s, Err(error)),
                    },
                ),
        );
    }
    if targets.iter().any(|id| e.scene.nodes[*id].shaded()) {
        p = p.child(label(
            "Kit exports the flat vector. Use PNG or ProRes for shaders.",
            12.,
            475.,
            DIM,
        ));
    }
    p.child(action("handoff", "Export selection", |s| {
        s.editor.selected_only = true;
        workspace::switch(s, workspace::Tab::Exports)
    }))
}
pub(super) fn selection_source(s: &State, tsx: bool) -> Result<String, String> {
    use serde_json::json;
    let ids = s.editor.selection();
    if ids.is_empty() {
        return Err("Choose artwork to inspect".into());
    }
    let scene = s.editor.scene.subset(&ids);
    scene.validate()?;
    let p = s.pack();
    let b = scene.export_bounds();
    if tsx {
        if ids.len() == 1
            && let Some(inst) = s.editor.scene.nodes[ids[0]].instance.as_ref()
            && let Some(def) = crate::components::find_component(&s.editor.scene, &inst.component_id)
        {
            return Ok(crate::components::export_tsx(def, p));
        }
        return Ok(crate::output::component(&scene, p, b));
    }
    let layers=scene.order.iter().map(|&id|{
        let n=&scene.nodes[id];let r=n.bounds();
        let fill=|token:&str|{
            let k=crate::output::kit_role(token);
            json!({"token":token,"value":p.palette.get(token).unwrap_or(token),"kit":(!k.is_empty()).then(||format!("--kit-{k}"))})
        };
        let mut j=json!({"name":n.label(),"bounds":[r.x0,r.y0,r.width(),r.height()],"fill":fill(&n.fill),"blend":n.blend,"finish":n.finish,"autoLayout":n.flow});
        if let Some(t)=&n.text{j["typography"]=json!({"role":t.role,"style":p.typography.role(&t.role)});}
        if let Some(g)=&n.gradient{
            j["gradient"]=json!({"radial":g.radial,"degrees":g.degrees,"stops":g.stops.iter().map(|a|json!({"offset":a.offset,"color":fill(&a.color)})).collect::<Vec<_>>()});
        }
        if let Some(m)=&n.material{j["materialSha256"]=m.digest().into();}
        j
    }).collect::<Vec<_>>();
    serde_json::to_string_pretty(&json!({"schemaVersion":1,"mode":crate::system_tokens::active(p),"size":[b.width(),b.height()],"layers":layers})).map_err(|err|err.to_string())
}
fn lint_status_panel(e: &Editor, id: Id) -> Option<El> {
    let n = e.scene.nodes.get(id)?;
    let has_break = n.declared_break.is_some()
        || n.instance
            .as_ref()
            .is_some_and(|i| i.declared_break.is_some());
    if !n.is_frame() && !has_break {
        return None;
    }
    let mut box_el = col().key("lint-status-panel").gap(5.);
    if n.is_frame() {
        let fc = crate::lint::effective_frame_class(&e.scene, id)
            .unwrap_or(crate::components::FrameClass::Reading);
        let draft_kind = crate::lint::frame_draft_kind(&e.scene, id);
        let draft_label = match draft_kind {
            Some(crate::lint::DraftKind::Explicit) => "WIP · On",
            Some(crate::lint::DraftKind::Inferred) => "WIP · Auto",
            None => "Ready",
        };
        box_el = box_el.child(
            row()
                .gap(4.)
                .child(
                    button(
                        "frame-class-reading",
                        "Reading",
                        if fc == crate::components::FrameClass::Reading {
                            Kind::Selected
                        } else {
                            Kind::Plain
                        },
                        true,
                        move |s| {
                            controls::set_frame_class_action(
                                s,
                                id,
                                crate::components::FrameClass::Reading,
                            )
                        },
                    )
                    .grow(1.)
                    .flex_basis(0.)
                    .h(25.),
                )
                .child(
                    button(
                        "frame-class-message",
                        "Message",
                        if fc == crate::components::FrameClass::Message {
                            Kind::Selected
                        } else {
                            Kind::Plain
                        },
                        true,
                        move |s| {
                            controls::set_frame_class_action(
                                s,
                                id,
                                crate::components::FrameClass::Message,
                            )
                        },
                    )
                    .grow(1.)
                    .flex_basis(0.)
                    .h(25.),
                )
                .child(
                    button(
                        "frame-draft-toggle",
                        draft_label,
                        if draft_kind.is_some() {
                            Kind::Selected
                        } else {
                            Kind::Plain
                        },
                        true,
                        move |s| controls::toggle_frame_draft_action(s, id),
                    )
                    .h(25.)
                    .px(7.),
                ),
        );
    }
    if has_break {
        box_el = box_el.child(
            row()
                .h(26.)
                .px(7.)
                .gap(6.)
                .center_y()
                .radius(6.)
                .fill(c(0x282138))
                .border(1., c(0x4a3d73))
                .child(
                    label("Deliberate exception", 11.5, 560., 0xdac8ff)
                        .grow(1.)
                        .min_w(0.)
                        .truncate(),
                )
                .child(
                    action("clear-3pct", "Clear", move |s| {
                        controls::clear_declared_break_action(s, id)
                    })
                    .h(20.)
                    .px(6.),
                ),
        );
    }
    Some(box_el)
}

fn component_panel(s: &State, id: Id) -> Option<El> {
    let e = &s.editor;
    let node = e.scene.nodes.get(id)?;
    let inst_id = crate::components::owning_instance(&e.scene, id);
    if let Some(root_id) = inst_id {
        let root_node = e.scene.nodes.get(root_id)?;
        let binding = root_node.instance.as_ref()?;
        let def = crate::components::find_component(&e.scene, &binding.component_id)?;
        let ov_count = binding.overrides.len();
        let mut box_el = col()
            .key("component-inspector")
            .px(8.)
            .py(8.)
            .gap(6.)
            .radius(8.)
            .fill(c(0x211d2d))
            .border(1., c(0x4a3d73))
            .child(
                row()
                    .center_y()
                    .gap(5.)
                    .child(label(format!("❖ {}", def.name), 13., 620., 0xd4c2ff).grow(1.).min_w(0.).truncate())
                    .child(mono(format!("rev {}", def.rev), 11., 0x9b8ec4)),
            );
        if let Some(link) = &def.code_link {
            box_el = box_el.child(mono(format!("{}#{}", link.file, link.export_name), 11., DIM).truncate());
        }
        // Render interactive prop controls on the instance root.
        for prop in &def.props {
            let current = binding
                .props
                .get(&prop.name)
                .unwrap_or(&prop.default);
            match &prop.kind {
                crate::components::PropKind::Enum { options } if !options.is_empty() => {
                    let mut opt_row = row().gap(4.);
                    for opt in options.iter().take(4) {
                        let active = current.as_str() == Some(opt.as_str());
                        let pname = prop.name.clone();
                        let val = crate::components::PropValue::Text(opt.clone());
                        opt_row = opt_row.child(
                            button(
                                format!("prop-{}-{opt}", prop.name),
                                opt,
                                if active { Kind::Selected } else { Kind::Plain },
                                true,
                                move |s| controls::set_component_prop_action(s, root_id, pname.clone(), val.clone()),
                            )
                            .grow(1.)
                            .flex_basis(0.)
                            .h(25.),
                        );
                    }
                    box_el = box_el
                        .child(label(&prop.name, 11., 520., DIM))
                        .child(opt_row);
                }
                crate::components::PropKind::Bool => {
                    let cur = current.as_bool().unwrap_or(false);
                    let pname = prop.name.clone();
                    box_el = box_el.child(
                        button(
                            format!("prop-bool-{}", prop.name),
                            &format!("{}  ·  {}", prop.name, if cur { "On" } else { "Off" }),
                            if cur { Kind::Selected } else { Kind::Plain },
                            true,
                            move |s| {
                                controls::set_component_prop_action(
                                    s,
                                    root_id,
                                    pname.clone(),
                                    crate::components::PropValue::Bool(!cur),
                                )
                            },
                        )
                        .h(26.),
                    );
                }
                _ => {}
            }
        }
        // Component States Studio (1-click Interactive States + Save sculpted overrides to active state).
        let has_states = def.props.iter().any(|p| p.name == "state");
        if !has_states {
            let cid_st = def.id.clone();
            box_el = box_el.child(
                chrome::tip(
                    compact_btn(
                        "comp-add-states",
                        "+ Interactive states",
                        Kind::Plain,
                        true,
                        move |s| {
                            let mut next = s.editor.scene.clone();
                            let res =
                                crate::components::ensure_interactive_states(&mut next, &cid_st)
                                    .and_then(|_| {
                                        s.editor.commit_scene(next)?;
                                        Ok("Added default | hover | pressed | focus | disabled states"
                                            .into())
                                    });
                            report(s, res);
                        },
                    ),
                    "comp-add-states-tip",
                    "Add default, hover, pressed, focus, and disabled states",
                ),
            );
        } else {
            let cid_sp = def.id.clone();
            if ov_count > 0 {
                let cur_state = binding
                    .props
                    .get("state")
                    .and_then(|v| v.as_str())
                    .unwrap_or("hover")
                    .to_owned();
                let save_lbl = format!("Save to '{cur_state}'");
                box_el = box_el.child(
                    compact_btn("comp-save-state", &save_lbl, Kind::Plain, true, move |s| {
                        let pack = s.pack().clone();
                        let mut next = s.editor.scene.clone();
                        let res = crate::components::save_overrides_as_state(
                            &mut next,
                            root_id,
                            &cur_state,
                            &pack,
                        )
                        .and_then(|cnt| {
                            s.editor.commit_scene(next)?;
                            Ok(format!("Saved {cnt} overrides into '{cur_state}' state"))
                        });
                        report(s, res);
                    }),
                );
            }
            box_el = box_el.child(
                compact_btn("comp-spread-canvas", "Spread variants on canvas", Kind::Plain, true, move |s| {
                    let pack = s.pack().clone();
                    let mut next = s.editor.scene.clone();
                    let res = crate::components::spread_variants_on_canvas(&mut next, &cid_sp, &pack)
                        .and_then(|sec_id| {
                            s.editor.commit_scene(next)?;
                            s.editor.focus_target(controls::Target::Layer(sec_id));
                            Ok("Spread component variants into a Canvas Section".into())
                        });
                    report(s, res);
                }),
            );
        }
        // Native 1-click actions (beating Paper's beta!).
        box_el = box_el.child(
            row()
                .gap(4.)
                .child(
                    button(
                        "comp-push",
                        &if ov_count > 0 { format!("Push ({ov_count})") } else { "Push".into() },
                        if ov_count > 0 { Kind::Selected } else { Kind::Plain },
                        ov_count > 0,
                        move |s| controls::push_overrides_action(s, root_id),
                    )
                    .grow(1.)
                    .h(26.),
                )
                .child(
                    button(
                        "comp-reset",
                        "Reset",
                        Kind::Plain,
                        ov_count > 0,
                        move |s| controls::reset_instance_action(s, root_id),
                    )
                    .grow(1.)
                    .h(26.),
                )
                .child(
                    action("comp-detach", "Detach", move |s| {
                        controls::detach_instance_action(s, root_id)
                    })
                    .grow(1.)
                    .h(26.),
                ),
        );
        // Slot controls when a child frame inside the instance is selected.
        if id != root_id && node.is_frame() && node.part_id.is_some() {
            let is_slot = node.slot_id.is_some();
            let mut slot_row = row().gap(4.).child(
                button(
                    "comp-toggle-slot",
                    if is_slot { "Slot · On" } else { "Make slot" },
                    if is_slot { Kind::Selected } else { Kind::Plain },
                    true,
                    move |s| controls::toggle_slot_action(s, id),
                )
                .grow(1.)
                .h(26.),
            );
            if is_slot {
                slot_row = slot_row.child(
                    action("comp-reset-slot", "Reset slot", move |s| {
                        controls::reset_slot_action(s, id)
                    })
                    .grow(1.)
                    .h(26.),
                );
            }
            box_el = box_el.child(slot_row);
        }
        return Some(box_el);
    }
    if let Some(crumb) = &node.detached_from {
        let cname = crumb.component_name.clone();
        return Some(
            col()
                .key("reattach-panel")
                .px(8.)
                .py(8.)
                .gap(5.)
                .radius(8.)
                .fill(c(0x231d30))
                .border(1., c(0x7c5cc4))
                .child(
                    row()
                        .center_y()
                        .gap(5.)
                        .child(chrome::glyph_sized(chrome::COMPONENTS, 0xd4c2ff, 12.))
                        .child(label(format!("Detached from {cname}"), 12., 600., 0xd4c2ff).grow(1.).min_w(0.).truncate()),
                )
                .child(
                    row()
                        .gap(4.)
                        .child(
                            compact_btn("reattach-state", "Save as state", Kind::Selected, true, move |s| {
                                let pack = s.pack().clone();
                                let mut next = s.editor.scene.clone();
                                let res = crate::components::reattach_detached_frame(
                                    &mut next,
                                    id,
                                    crate::components::ReattachMode::AddAsState("hover".into()),
                                    &pack,
                                )
                                .and_then(|msg| {
                                    s.editor.commit_scene(next)?;
                                    Ok(msg)
                                });
                                report(s, res);
                            })
                            .grow(1.)
                            .flex_basis(0.),
                        )
                        .child(
                            compact_btn("reattach-master", "Update master", Kind::Plain, true, move |s| {
                                let pack = s.pack().clone();
                                let mut next = s.editor.scene.clone();
                                let res = crate::components::reattach_detached_frame(
                                    &mut next,
                                    id,
                                    crate::components::ReattachMode::ReplaceMaster,
                                    &pack,
                                )
                                .and_then(|msg| {
                                    s.editor.commit_scene(next)?;
                                    Ok(msg)
                                });
                                report(s, res);
                            })
                            .grow(1.)
                            .flex_basis(0.),
                        ),
                )
                .child(
                    compact_btn("reattach-keep", "Keep detached", Kind::Plain, true, move |s| {
                        let pack = s.pack().clone();
                        let mut next = s.editor.scene.clone();
                        let res = crate::components::reattach_detached_frame(
                            &mut next,
                            id,
                            crate::components::ReattachMode::KeepDetached,
                            &pack,
                        )
                        .and_then(|msg| {
                            s.editor.commit_scene(next)?;
                            Ok(msg)
                        });
                        report(s, res);
                    }),
                ),
        );
    }
    None
}

fn modes(s: &State) -> El {
    let list = crate::system_tokens::modes(s.pack());
    let name = crate::system_tokens::active(s.pack());
    let more = list.len() > 1;
    let mut row1 = row()
        .center_y()
        .gap(4.)
        .child(label("Mode", 12., 520., DIM));
    if more {
        let ix = list.iter().position(|v| v == &name).unwrap_or(0);
        let name2 = list[(ix + 1) % list.len()].clone();
        row1 = row1.child(
            label(name, 13., 560., INK)
                .key("design-mode")
                .role("button")
                .label("Next project mode")
                .grow(1.)
                .min_w(0.)
                .truncate()
                .px(7.)
                .py(7.)
                .radius(5.)
                .fill(c(RAISED))
                .hover(c(HOVER))
                .on_press(move |s: &mut State| {
                    let mode = crate::system_tokens::switch(s.pack(), &name2);
                    workspace::apply_mode(s, mode)
                }),
        );
    } else {
        row1 = row1.child(label(name, 13., 550., INK).grow(1.).truncate());
    }
    row1.child(
        action("design-tokens", "Edit", |s| {
            workspace::switch(s, workspace::Tab::System)
        })
        .px(9.)
        .h(28.),
    )
}
fn unselected_page_and_styles(s: &State) -> El {
    let pack = s.pack();
    let e = &s.editor;
    let bg_hex = pack.palette.bg.trim_start_matches('#').to_ascii_uppercase();
    let pack_shader = pack
        .shader
        .as_ref()
        .map(|sh| sh.preset.as_str().to_owned())
        .unwrap_or_else(|| "None".into());
    let mode_summary = format!("{} styles", crate::pack::REQUIRED_TYPE_ROLES.len());
    col()
        .gap(8.)
        .child(heading("Page").pt(6.))
        .child(
            row()
                .key("page-bg-row")
                .role("button")
                .label("Edit page background")
                .focusable(true)
                .h(32.)
                .px(8.)
                .gap(8.)
                .center_y()
                .radius(6.)
                .fill(c(RAISED))
                .hover(c(HOVER))
                .border(1., c(EDGE))
                .on_press(|s: &mut State| {
                    s.editor.category = 0;
                    s.editor.page.color_group = "bg".into();
                    workspace::switch(s, workspace::Tab::System);
                })
                .child(
                    el().size(16., 16.)
                        .radius(4.)
                        .fill(hexc(&pack.palette.bg))
                        .border(1., c(0x616978)),
                )
                .child(mono(bg_hex, 12., INK).grow(1.).truncate())
                .child(mono("100%", 11., DIM)),
        )
        .child(
            action("start-text", "Add text  ·  T", |s| {
                s.editor.set_tool(controls::Tool::Text)
            })
            .h(28.),
        )
        .child(disclosure(
            e,
            GRP_SYSTEM,
            "disclosure-system",
            "System & tokens",
            mode_summary,
            move || {
                let mut inner = col()
                    .gap(6.)
                    .child(modes(s))
                    .child(
                        row()
                            .center_y()
                            .pt(4.)
                            .child(heading("Styles").grow(1.))
                            .child(
                                action("styles-open-sys", "+", |s| {
                                    s.editor.category = 1;
                                    workspace::switch(s, workspace::Tab::System);
                                })
                                .w(22.)
                                .h(22.)
                                .px(0.),
                            ),
                    )
                    .child(label("Text styles", 11., 560., DIM));

                for role in crate::pack::REQUIRED_TYPE_ROLES {
                    if let Some(tr) = pack.typography.role(role) {
                        let lh_pct = (crate::pack::num(&tr.line_height) * 100.0).round() as i32;
                        let mut title = role.replace('_', " ");
                        if let Some(first) = title.get_mut(0..1) {
                            first.make_ascii_uppercase();
                        }
                        inner = inner.child(
                            row()
                                .key(format!("canvas-style-type-{role}"))
                                .role("button")
                                .label(&title)
                                .focusable(true)
                                .h(26.)
                                .px(6.)
                                .gap(6.)
                                .center_y()
                                .radius(5.)
                                .hover(c(HOVER))
                                .on_press(|s: &mut State| {
                                    s.editor.category = 1;
                                    workspace::switch(s, workspace::Tab::System);
                                })
                                .child(mono("Ag", 11.5, DIM))
                                .child(label(title, 12.5, 550., INK).grow(1.).truncate())
                                .child(mono(format!("{}/{lh_pct}", tr.size_px), 11., DIM)),
                        );
                    }
                }

                inner = inner
                    .child(label("Shader & Effect styles", 11., 560., DIM).pt(4.))
                    .child(
                        row()
                            .key("canvas-style-shader-pack")
                            .role("button")
                            .label("Project shader")
                            .focusable(true)
                            .h(26.)
                            .px(6.)
                            .gap(6.)
                            .center_y()
                            .radius(5.)
                            .hover(c(HOVER))
                            .on_press(|s: &mut State| {
                                s.editor.category = 4;
                                workspace::switch(s, workspace::Tab::System);
                            })
                            .child(chrome::glyph_sized(chrome::DIAMOND, 0xff7d5c, 12.))
                            .child(
                                label(format!("Shader · {pack_shader}"), 12., 520., INK)
                                    .grow(1.)
                                    .truncate(),
                            ),
                    );
                for (idx, (name, _)) in e.wgsl_presets.iter().take(6).enumerate() {
                    inner = inner.child(
                        row()
                            .key(format!("canvas-style-wgsl-{idx}"))
                            .h(24.)
                            .px(6.)
                            .gap(6.)
                            .center_y()
                            .radius(5.)
                            .child(chrome::glyph_sized(chrome::DIAMOND, 0xb28cff, 11.))
                            .child(mono(name, 11.5, DIM).grow(1.).truncate()),
                    );
                }
                inner
            },
        ))
}

fn fill_sublayers_list(s: &State, n: &Node) -> El {
    use crate::scene::FillKind;
    let layers = n.effective_fills();
    let pack = s.pack();
    let mut list = col().gap(4.);
    let active_idx = s.editor.page.active_fill_idx;
    let non_shader_indices: Vec<usize> = layers
        .iter()
        .enumerate()
        .filter(|(_, l)| !matches!(l.kind, FillKind::Shader { .. }))
        .map(|(i, _)| i)
        .collect();
    // Figma visual order: TOP row = TOP-MOST painted layer (highest index first!).
    for &idx in non_shader_indices.iter().rev() {
        let fl = &layers[idx];
        let (swatch_col, title_txt) = match &fl.kind {
            FillKind::Solid { color } => (
                hexc(pack.palette.get(color).unwrap_or(color)),
                color.clone(),
            ),
            FillKind::Gradient { ramp } => {
                let first = ramp.stops.first().map(|st| st.color.as_str()).unwrap_or("accent");
                (
                    hexc(pack.palette.get(first).unwrap_or(first)),
                    if ramp.radial { "Radial gradient".into() } else { "Linear gradient".into() },
                )
            }
            FillKind::Image { asset } => (c(0x3a4a5e), format!("Image · {asset}")),
            FillKind::Mesh { mesh } => {
                let first = mesh.points.first().map(|p| p.color.as_str()).unwrap_or("accent");
                (
                    mesh_swatch_color(pack, first),
                    format!("Mesh {}×{}", mesh.cols, mesh.rows),
                )
            }
            FillKind::Shader { .. } => continue,
        };
        let visible = fl.visible;
        let start_op = fl.opacity.clamp(0.0, 1.0);
        let is_selected_row = active_idx == Some(idx) && s.editor.page.inspector_popover == 1;
        let pos_in_visible = non_shader_indices.iter().position(|&i| i == idx).unwrap_or(0);
        let can_move_up = pos_in_visible + 1 < non_shader_indices.len();
        let can_move_dn = pos_in_visible > 0;
        let up_neighbor = can_move_up.then(|| non_shader_indices[pos_in_visible + 1]);
        let dn_neighbor = can_move_dn.then(|| non_shader_indices[pos_in_visible - 1]);
        let mut r = row()
            .key(format!("fill-sub-{idx}"))
            .hover_group()
            .h(28.)
            .px(6.)
            .gap(4.)
            .center_y()
            .radius(5.)
            .fill(c(if is_selected_row { 0x223044 } else { RAISED }))
            .opacity(if visible { 1.0 } else { 0.45 })
            .child(
                el().key(format!("fill-sub-open-{idx}"))
                    .role("button")
                    .label("Edit fill")
                    .focusable(true)
                    .size(15., 15.)
                    .radius(3.)
                    .fill(swatch_col)
                    .border(1., c(0x616978))
                    .on_press(move |s: &mut State| {
                        let same = s.editor.page.inspector_popover == 1
                            && s.editor.page.active_fill_idx == Some(idx);
                        s.editor.page.inspector_popover = if same { 0 } else { 1 };
                        s.editor.page.palette_open = !same;
                        s.editor.page.active_fill_idx = if same { None } else { Some(idx) };
                    }),
            )
            .child(
                label(title_txt, 11.5, 520., INK)
                    .grow(1.)
                    .min_w(0.)
                    .truncate()
                    .on_press(move |s: &mut State| {
                        let same = s.editor.page.inspector_popover == 1
                            && s.editor.page.active_fill_idx == Some(idx);
                        s.editor.page.inspector_popover = if same { 0 } else { 1 };
                        s.editor.page.palette_open = !same;
                        s.editor.page.active_fill_idx = if same { None } else { Some(idx) };
                    }),
            )
            .child(scrub_pct_inline(
                format!("fill-op-{idx}"),
                "Fill opacity",
                start_op,
                move |node, v| {
                    if node.fills.is_empty() {
                        node.fills = node.effective_fills();
                    }
                    if let Some(l) = node.fills.get_mut(idx) {
                        l.opacity = v;
                        node.sync_legacy_from_fills();
                    }
                },
            ));
        if let Some(swap_with) = up_neighbor {
            r = r.child(
                action(&format!("fill-up-{idx}"), "↑", move |s| {
                    s.editor.edit(|node| {
                        if node.fills.is_empty() {
                            node.fills = node.effective_fills();
                        }
                        if idx < node.fills.len() && swap_with < node.fills.len() {
                            node.fills.swap(idx, swap_with);
                            node.sync_legacy_from_fills();
                        }
                    });
                    if s.editor.page.active_fill_idx == Some(idx) {
                        s.editor.page.active_fill_idx = Some(swap_with);
                    }
                })
                .w(16.)
                .h(20.)
                .px(0.)
                .group_opacity(0.0, 1.0),
            );
        }
        if let Some(swap_with) = dn_neighbor {
            r = r.child(
                action(&format!("fill-dn-{idx}"), "↓", move |s| {
                    s.editor.edit(|node| {
                        if node.fills.is_empty() {
                            node.fills = node.effective_fills();
                        }
                        if idx < node.fills.len() && swap_with < node.fills.len() {
                            node.fills.swap(idx, swap_with);
                            node.sync_legacy_from_fills();
                        }
                    });
                    if s.editor.page.active_fill_idx == Some(idx) {
                        s.editor.page.active_fill_idx = Some(swap_with);
                    }
                })
                .w(16.)
                .h(20.)
                .px(0.)
                .group_opacity(0.0, 1.0),
            );
        }
        r = r
            .child(eye_toggle(format!("fill-vis-{idx}"), visible, move |s| {
                s.editor.edit(|node| {
                    if node.fills.is_empty() {
                        node.fills = node.effective_fills();
                    }
                    if let Some(l) = node.fills.get_mut(idx) {
                        l.visible = !l.visible;
                        node.sync_legacy_from_fills();
                    }
                });
            }))
            .child(
                action(&format!("fill-del-{idx}"), "−", move |s| {
                    s.editor.edit(|node| {
                        if node.fills.is_empty() {
                            node.fills = node.effective_fills();
                        }
                        if idx < node.fills.len() {
                            node.fills.remove(idx);
                            if node.fills.is_empty() {
                                node.fill.clear();
                                node.gradient = None;
                                node.image = None;
                            } else {
                                node.sync_legacy_from_fills();
                            }
                        }
                    });
                    s.editor.page.active_fill_idx = None;
                })
                .w(18.)
                .h(20.)
                .px(0.),
            );
        list = list.child(r);
    }
    list
}

fn on_this_page_swatches(s: &State) -> Option<El> {
    let e = &s.editor;
    let pack = s.pack();
    let mut seen: std::collections::HashSet<&str> = std::collections::HashSet::new();
    let mut colors: Vec<&str> = Vec::new();
    for &id in &e.scene.order {
        let node = &e.scene.nodes[id];
        if !node.fill.is_empty() && seen.insert(node.fill.as_str()) {
            colors.push(node.fill.as_str());
        }
        if colors.len() >= 12 {
            break;
        }
    }
    if colors.is_empty() {
        return None;
    }
    let mut grid = col()
        .gap(4.)
        .child(label("On this page", 11., 560., DIM));
    for chunk in colors.chunks(6) {
        let mut line = row().gap(5.);
        for &col_ref in chunk {
            let hex = pack.palette.get(col_ref).unwrap_or(col_ref);
            let target = col_ref.to_owned();
            let preview_target = target.clone();
            line = line.child(with_preview(
                el().key(format!("page-sw-{col_ref}"))
                    .role("button")
                    .label(col_ref)
                    .focusable(true)
                    .size(22., 22.)
                    .radius(5.)
                    .fill(hexc(hex))
                    .border(1., c(0x616978))
                    .on_press(move |s: &mut State| {
                        let v = target.clone();
                        let t_idx = s.editor.page.active_fill_idx;
                        s.editor.hover_preview = None;
                        s.editor.edit(|node| {
                            set_fill_at(node, t_idx, v.clone());
                        });
                    }),
                e,
                PreviewEdit::Fill(preview_target),
            ));
        }
        grid = grid.child(line);
    }
    Some(grid)
}

fn stroke_stack_panel(s: &State, n: &Node) -> El {
    use crate::scene::{StrokeAlign, StrokeLayer};
    let pack = s.pack();
    let strokes = n.effective_strokes();
    let mut p = col().gap(5.).child(
        row()
            .center_y()
            .gap(4.)
            .child(label("Stroke", 12.5, 580., INK).grow(1.))
            .child(
                action("stroke-stack-add", "+", |s| {
                    s.editor.edit(|node| {
                        if node.strokes.is_empty() {
                            node.strokes = node.effective_strokes();
                        }
                        node.strokes.push(StrokeLayer {
                            color: "border".into(),
                            width: 1.0,
                            align: StrokeAlign::Outside,
                            opacity: if node.strokes.is_empty() { 1.0 } else { 0.35 },
                            visible: true,
                            dash: None,
                        });
                        node.sync_legacy_from_strokes();
                    });
                })
                .w(24.)
                .h(22.)
                .px(0.),
            ),
    );
    for (idx, st) in strokes.iter().enumerate() {
        let hex = pack.palette.get(&st.color).unwrap_or(&st.color);
        let visible = st.visible;
        p = p.child(
            row()
                .key(format!("stroke-sub-{idx}"))
                .h(28.)
                .px(6.)
                .gap(5.)
                .center_y()
                .radius(5.)
                .fill(c(RAISED))
                .opacity(if visible { 1.0 } else { 0.45 })
                .child(
                    el().size(14., 14.)
                        .radius(3.)
                        .fill(hexc(hex))
                        .border(1., c(0x616978)),
                )
                .child(mono(&st.color, 11., INK).grow(1.).min_w(0.).truncate())
                .child(scrub_pct_inline(
                    format!("stroke-op-{idx}"),
                    "Stroke opacity",
                    st.opacity.clamp(0.0, 1.0),
                    move |node, v| {
                        if node.strokes.is_empty() {
                            node.strokes = node.effective_strokes();
                        }
                        if let Some(l) = node.strokes.get_mut(idx) {
                            l.opacity = v;
                            node.sync_legacy_from_strokes();
                        }
                    },
                ))
                .child(eye_toggle(format!("stroke-vis-{idx}"), visible, move |s| {
                    s.editor.edit(|node| {
                        if node.strokes.is_empty() {
                            node.strokes = node.effective_strokes();
                        }
                        if let Some(l) = node.strokes.get_mut(idx) {
                            l.visible = !l.visible;
                            node.sync_legacy_from_strokes();
                        }
                    });
                }))
                .child(
                    action(&format!("stroke-del-{idx}"), "−", move |s| {
                        s.editor.edit(|node| {
                            if node.strokes.is_empty() {
                                node.strokes = node.effective_strokes();
                            }
                            if idx < node.strokes.len() {
                                node.strokes.remove(idx);
                                node.sync_legacy_from_strokes();
                            }
                        });
                    })
                    .w(18.)
                    .h(20.)
                    .px(0.),
                ),
        );
    }
    if let Some(last) = strokes.last() {
        let cur_align = last.align;
        let cur_w = last.width;
        let cur_col = last.color.clone();
        p = p
            .child(
                scrub_field(
                    "stroke-scrub-w",
                    "Width",
                    format!("{cur_w:.1}px"),
                    cur_w,
                    0.12,
                    0.5,
                    32.0,
                    |node, v| {
                        if node.strokes.is_empty() {
                            node.strokes = node.effective_strokes();
                        }
                        if let Some(st) = node.strokes.last_mut() {
                            st.width = (v * 2.0).round() / 2.0;
                            node.sync_legacy_from_strokes();
                        }
                    },
                ),
            )
            .child(
                row().gap(4.).children(
                    [
                        ("stroke-al-in", StrokeAlign::Inside),
                        ("stroke-al-ct", StrokeAlign::Center),
                        ("stroke-al-out", StrokeAlign::Outside),
                    ]
                    .into_iter()
                    .map(|(k, al)| {
                        compact_btn(
                            k,
                            al.label(),
                            if cur_align == al {
                                Kind::Selected
                            } else {
                                Kind::Plain
                            },
                            true,
                            move |s| {
                                s.editor.edit(|node| {
                                    if node.strokes.is_empty() {
                                        node.strokes = node.effective_strokes();
                                    }
                                    if let Some(st) = node.strokes.last_mut() {
                                        st.align = al;
                                        node.sync_legacy_from_strokes();
                                    }
                                });
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.)
                    }),
                ),
            )
            .child(swatches_preview(
                s,
                "stroke-",
                &cur_col,
                |k| PreviewEdit::StrokeColor(k.into()),
                |s, key| {
                    s.editor.edit(|node| {
                        if node.strokes.is_empty() {
                            node.strokes = node.effective_strokes();
                        }
                        if let Some(st) = node.strokes.last_mut() {
                            st.color = key.into();
                            node.sync_legacy_from_strokes();
                        }
                    });
                },
            ));
    }
    p
}

fn effects_stack_panel(e: &Editor, n: &Node) -> El {
    use crate::scene::{EffectKind, EffectLayer, ShadowSpec};
    let effects = n.effective_effects();
    let mut p = col().gap(5.).child(
        row()
            .center_y()
            .gap(4.)
            .child(label("Add effect", 11., 560., DIM).grow(1.))
            .child(with_preview(
                compact_btn("effect-add-soft", "+ Shadow", Kind::Plain, true, |s| {
                    s.editor.hover_preview = None;
                    s.editor.edit(|node| {
                        if node.effects.is_empty() {
                            node.effects = node.effective_effects();
                        }
                        node.effects.push(EffectLayer {
                            kind: EffectKind::DropShadow(ShadowSpec {
                                x: 0.0,
                                y: 8.0,
                                blur: 24.0,
                                spread: 0.0,
                                color: "#000000".into(),
                                opacity: 0.35,
                            }),
                            opacity: 1.0,
                            visible: true,
                        });
                        node.sync_legacy_from_effects();
                    });
                }),
                e,
                PreviewEdit::Shadow(1),
            ))
            .child(with_preview(
                compact_btn("effect-add-glow", "+ Glow", Kind::Plain, true, |s| {
                    s.editor.hover_preview = None;
                    s.editor.edit(|node| {
                        if node.effects.is_empty() {
                            node.effects = node.effective_effects();
                        }
                        let glow_col = if node.fill.is_empty() {
                            "accent".to_owned()
                        } else {
                            node.fill.clone()
                        };
                        node.effects.push(EffectLayer {
                            kind: EffectKind::DropShadow(ShadowSpec {
                                x: 0.0,
                                y: 0.0,
                                blur: 28.0,
                                spread: 0.0,
                                color: glow_col,
                                opacity: 0.65,
                            }),
                            opacity: 1.0,
                            visible: true,
                        });
                        node.sync_legacy_from_effects();
                    });
                }),
                e,
                PreviewEdit::Shadow(2),
            ))
            .child(compact_btn("effect-add-blur", "+ Blur", Kind::Plain, true, |s| {
                s.editor.hover_preview = None;
                s.editor.edit(|node| {
                    if node.effects.is_empty() {
                        node.effects = node.effective_effects();
                    }
                    node.effects.push(EffectLayer {
                        kind: EffectKind::Blur { radius: 12.0 },
                        opacity: 1.0,
                        visible: true,
                    });
                    node.sync_legacy_from_effects();
                });
            })),
    );
    for (idx, ef) in effects.iter().enumerate() {
        let visible = ef.visible;
        let start_op = match &ef.kind {
            EffectKind::DropShadow(sh) | EffectKind::InnerShadow(sh) => {
                (sh.opacity * ef.opacity).clamp(0.0, 1.0)
            }
            _ => ef.opacity.clamp(0.0, 1.0),
        };
        let title_txt = match &ef.kind {
            EffectKind::DropShadow(sh) if sh.x.abs() < 0.1 && sh.y.abs() < 0.1 => {
                format!("Glow · {}px", sh.blur.round())
            }
            EffectKind::DropShadow(sh) => format!("Shadow · {}px", sh.blur.round()),
            EffectKind::InnerShadow(sh) => format!("Inner · {}px", sh.blur.round()),
            EffectKind::Blur { radius } => format!("Blur · {}px", radius.round()),
            EffectKind::Shader { finish, .. } => format!("Shader · {}", finish.name()),
        };
        p = p.child(
            row()
                .key(format!("effect-sub-{idx}"))
                .h(26.)
                .px(6.)
                .gap(5.)
                .center_y()
                .radius(5.)
                .fill(c(RAISED))
                .opacity(if visible { 1.0 } else { 0.45 })
                .child(label(title_txt, 11.5, 520., INK).grow(1.).min_w(0.).truncate())
                .child(scrub_pct_inline(
                    format!("effect-op-{idx}"),
                    "Effect opacity",
                    start_op,
                    move |node, v| {
                        if node.effects.is_empty() {
                            node.effects = node.effective_effects();
                        }
                        if let Some(l) = node.effects.get_mut(idx) {
                            match &mut l.kind {
                                EffectKind::DropShadow(sh) | EffectKind::InnerShadow(sh) => {
                                    // Keep layer opacity at 1.0 so opacity is never squared (v * v).
                                    l.opacity = 1.0;
                                    sh.opacity = v;
                                }
                                _ => {
                                    l.opacity = v;
                                }
                            }
                            node.sync_legacy_from_effects();
                        }
                    },
                ))
                .child(eye_toggle(format!("effect-vis-{idx}"), visible, move |s| {
                    s.editor.edit(|node| {
                        if node.effects.is_empty() {
                            node.effects = node.effective_effects();
                        }
                        if let Some(l) = node.effects.get_mut(idx) {
                            l.visible = !l.visible;
                            node.sync_legacy_from_effects();
                        }
                    });
                }))
                .child(
                    action(&format!("effect-del-{idx}"), "−", move |s| {
                        s.editor.edit(|node| {
                            if node.effects.is_empty() {
                                node.effects = node.effective_effects();
                            }
                            if idx < node.effects.len() {
                                node.effects.remove(idx);
                                node.sync_legacy_from_effects();
                            }
                        });
                    })
                    .w(18.)
                    .h(20.)
                    .px(0.),
                ),
        );
    }
    p
}

fn selection_colors_panel(s: &State, selected: &[Id]) -> Option<El> {
    let e = &s.editor;
    let pack = s.pack();
    let scope = e.scene.scope(selected);
    if scope.len() <= 1 {
        return None;
    }
    let mut counts: std::collections::BTreeMap<&str, usize> = std::collections::BTreeMap::new();
    for &id in &scope {
        let node = &e.scene.nodes[id];
        if !node.fill.is_empty() {
            *counts.entry(node.fill.as_str()).or_default() += 1;
        }
        if let Some(st) = &node.stroke {
            *counts.entry(st.color.as_str()).or_default() += 1;
        }
    }
    if counts.is_empty() {
        return None;
    }
    let mut p = col()
        .gap(4.)
        .pt(4.)
        .child(heading("Selection colors"));
    let active_swap = e.page.selection_color_swap.as_deref();
    for (idx, (col_key, cnt)) in counts.into_iter().take(8).enumerate() {
        let hex = pack.palette.get(col_key).unwrap_or(col_key);
        let is_open = active_swap == Some(col_key);
        let toggle_key = col_key.to_owned();
        p = p.child(
            row()
                .key(format!("selcol-{idx}"))
                .role("button")
                .label(col_key)
                .focusable(true)
                .h(26.)
                .px(6.)
                .gap(6.)
                .center_y()
                .radius(5.)
                .fill(c(if is_open { 0x283c58 } else { RAISED }))
                .hover(c(HOVER))
                .on_press(move |s: &mut State| {
                    if s.editor.page.selection_color_swap.as_deref() == Some(toggle_key.as_str()) {
                        s.editor.page.selection_color_swap = None;
                    } else {
                        s.editor.page.selection_color_swap = Some(toggle_key.clone());
                    }
                })
                .child(
                    el().size(14., 14.)
                        .radius(3.)
                        .fill(hexc(hex))
                        .border(1., c(0x616978)),
                )
                .child(mono(col_key, 11.5, INK).grow(1.).min_w(0.).truncate())
                .child(mono(format!("{cnt}"), 10.5, DIM)),
        );
        if is_open {
            let from_col = col_key.to_owned();
            let mut swaps = row().gap(4.).px(4.);
            for role in ["bg", "surface", "ink", "muted", "accent", "border", "danger"] {
                let to_role = role.to_owned();
                let from_c = from_col.clone();
                let sw_hex = pack.palette.get(role).unwrap_or("#888888");
                swaps = swaps.child(
                    el().key(format!("selcol-swap-{idx}-{role}"))
                        .role("button")
                        .label(role)
                        .focusable(true)
                        .size(20., 20.)
                        .radius(4.)
                        .fill(hexc(sw_hex))
                        .border(1., c(0x616978))
                        .on_press(move |s: &mut State| {
                            let ids = s.editor.selection();
                            let scope = s.editor.scene.scope(&ids);
                            let mut next = s.editor.scene.clone();
                            let mut changed = 0usize;
                            for nid in scope {
                                if let Some(node) = next.nodes.get_mut(nid) {
                                    if node.fill == from_c {
                                        set_base_fill(node, to_role.clone());
                                        changed += 1;
                                    }
                                    if let Some(st) = &mut node.stroke
                                        && st.color == from_c
                                    {
                                        st.color = to_role.clone();
                                        for sl in &mut node.strokes {
                                            if sl.color == from_c {
                                                sl.color = to_role.clone();
                                            }
                                        }
                                        changed += 1;
                                    }
                                }
                            }
                            s.editor.page.selection_color_swap = None;
                            let res = s
                                .editor
                                .commit_scene(next)
                                .map(|_| format!("Replaced {changed} colors with {to_role}"));
                            report(s, res);
                        }),
                );
            }
            p = p.child(swaps);
        }
    }
    Some(p)
}

/// The person's image hook, running on its own thread. One per tab.
pub(in crate::view) struct ImageTake {
    rx: std::sync::mpsc::Receiver<Result<String, String>>,
    started: std::time::Instant,
    layer: Id,
    /// The layer's lasting ID: the page can change while the hook runs.
    uid: Option<String>,
    prompt: String,
    provider: crate::scene::GenProvider,
}

const IMAGE_TAKE_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

fn start_image_take(
    s: &mut State,
    id: Id,
    root: std::path::PathBuf,
    hook: &str,
    prompt: String,
    provider: crate::scene::GenProvider,
    dna: &str,
) {
    if s.image_take.is_some() {
        report(s, Err("An image is already being made. Wait for it to finish.".into()));
        return;
    }
    let out_png = std::env::temp_dir().join(format!("atomic-gen-{}.png", crate::scene::new_node_uid()));
    let mut proc = crate::encoding::quiet_command(if cfg!(windows) { "cmd" } else { "/bin/sh" });
    proc.args([if cfg!(windows) { "/C" } else { "-c" }, hook])
        .stdin(std::process::Stdio::null())
        .env("ATOMIC_GEN_PROMPT", &prompt)
        .env("ATOMIC_GEN_PROVIDER", provider.label())
        .env("ATOMIC_GEN_OUT_PNG", &out_png)
        .env("ATOMIC_GEN_DNA", dna);
    let (tx, rx) = std::sync::mpsc::channel();
    let spawned = std::thread::Builder::new().name("atomic-image-hook".into()).spawn(move || {
        let result = match proc.output() {
            Ok(out) if out.status.success() && out_png.is_file() => {
                crate::image_asset::import_file(&root, &out_png).map(|(rel, _, _)| rel)
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                Err(if err.is_empty() {
                    "Image generation hook failed".into()
                } else {
                    err.chars().take(180).collect()
                })
            }
            Err(err) => Err(format!("Image gen hook error: {err}")),
        };
        let _ = std::fs::remove_file(&out_png);
        let _ = tx.send(result);
    });
    if let Err(err) = spawned {
        report(s, Err(format!("Image gen hook error: {err}")));
        return;
    }
    let uid = s.editor.scene.nodes[id].uid.clone();
    s.image_take = Some(ImageTake { rx, started: std::time::Instant::now(), layer: id, uid, prompt, provider });
    report(s, Ok("Making an image. You can keep working.".into()));
}

/// Adds a finished image to its layer. Returns true when something changed on screen.
pub(in crate::view) fn poll_image_take(s: &mut State) -> bool {
    use std::sync::mpsc::TryRecvError;
    let Some(take) = &s.image_take else {
        return false;
    };
    let result = match take.rx.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) if take.started.elapsed() < IMAGE_TAKE_LIMIT => return false,
        Err(TryRecvError::Empty) => Err("The image hook took over 10 minutes, so Atomic stopped waiting for it.".into()),
        Err(TryRecvError::Disconnected) => Err("Image generation hook failed".into()),
    };
    let take = s.image_take.take().unwrap();
    let file = match result {
        Ok(file) => file,
        Err(err) => {
            report(s, Err(err));
            return true;
        }
    };
    let e = &mut s.editor;
    let target = e
        .scene
        .nodes
        .iter()
        .find(|(id, n)| n.uid == take.uid && (n.uid.is_some() || *id == take.layer))
        .map(|(id, _)| id);
    let Some(id) = target.filter(|&id| !e.is_locked(id)) else {
        report(s, Err(format!("The image is ready, but its layer isn't available. It is saved as {file}.")));
        return true;
    };
    let mut next = e.scene.clone();
    next.nodes[id].push_gen_version(crate::scene::GenVersion {
        id: crate::scene::new_node_uid(),
        file,
        provider: take.provider,
        prompt: take.prompt,
        model: None,
        created_at_ms: crate::encoding::now_ms(),
        note: None,
    });
    let done = e.commit_scene(next);
    report(s, done.map(|_| "Generated new image take · Back/Next to compare".into()));
    true
}

fn gen_stack_panel(s: &State, id: Id) -> Option<El> {
    use crate::scene::{GenProvider, GenVersion};
    let e = &s.editor;
    let n = e.scene.nodes.get(id)?;
    let stack = n.gen_stack.as_ref()?;
    let count = stack.versions.len();
    let idx = stack.active_index.min(count.saturating_sub(1));
    let can_back = count > 1 && idx > 0;
    let can_next = count > 1 && idx + 1 < count;
    let cur_provider = stack.provider;
    let kept = stack.kept;
    let active_ver = stack.versions.get(idx);
    let dna = n.gen_context_dna(s.pack());

    let prov_row = |pair: [GenProvider; 2]| {
        row().gap(4.).children(pair.into_iter().map(|prov| {
            compact_btn(
                format!("gen-prov-{}", prov.label()),
                prov.label(),
                if cur_provider == prov {
                    Kind::Selected
                } else {
                    Kind::Plain
                },
                true,
                move |s| {
                    s.editor.edit(|node| {
                        node.enable_gen_stack(prov, "");
                    });
                },
            )
            .grow(1.)
            .flex_basis(0.)
        }))
    };

    let mut card = col()
        .key("gen-stack-card")
        .px(8.)
        .py(8.)
        .gap(5.)
        .radius(8.)
        .fill(c(0x19202b))
        .border(1., c(0x3b4d68))
        .child(
            row()
                .center_y()
                .gap(5.)
                .child(label("Image Gen Stack", 12., 620., 0x8ec5ff).grow(1.))
                .child(mono(
                    if count == 0 {
                        "Empty".into()
                    } else if kept {
                        format!("v{}/{} · Kept", idx + 1, count)
                    } else {
                        format!("v{}/{}", idx + 1, count)
                    },
                    11.,
                    if kept { 0x6ce5b1 } else { INK },
                )),
        )
        .child(prov_row([GenProvider::OpenAi, GenProvider::Gemini]))
        .child(prov_row([GenProvider::Midjourney, GenProvider::Import]))
        .child(
            row()
                .gap(4.)
                .child(
                    compact_btn("gen-step-back", "Back", Kind::Plain, can_back, |s| {
                        s.editor.edit(|node| {
                            node.step_gen_version(-1);
                        });
                    })
                    .grow(1.)
                    .flex_basis(0.),
                )
                .child(
                    compact_btn("gen-step-next", "Next", Kind::Plain, can_next, |s| {
                        s.editor.edit(|node| {
                            node.step_gen_version(1);
                        });
                    })
                    .grow(1.)
                    .flex_basis(0.),
                )
                .child(
                    compact_btn(
                        "gen-keep",
                        if kept { "Kept" } else { "Keep" },
                        if kept { Kind::Selected } else { Kind::Plain },
                        count > 0,
                        |s| {
                            s.editor.edit(|node| {
                                if let Some(gs) = &mut node.gen_stack {
                                    gs.kept = !gs.kept;
                                }
                            });
                        },
                    )
                    .grow(1.)
                    .flex_basis(0.),
                ),
        );

    if let Some(v) = active_ver {
        let meta = if v.prompt.is_empty() {
            format!("{} take", v.provider.label())
        } else {
            format!("{} · {}", v.provider.label(), v.prompt)
        };
        card = card.child(label(meta, 11., 470., DIM).w_full().wrap());
    }
    card = card
        .child(label("Project palette synced", 10.5, 480., 0x7b899e))
        .child(
            row()
                .gap(4.)
                .child(
                    compact_btn("gen-import-take", "Import", Kind::Plain, true, move |s| {
                        let Some(root) = crate::pages::project_root_for(&s.editor.file) else {
                            report(s, Err("Save this project before importing image takes".into()));
                            return;
                        };
                        let dialog = rfd::FileDialog::new()
                            .set_title("Import image take into generation stack")
                            .add_filter("Images", &["png", "jpg", "jpeg", "webp"]);
    crate::headless::ask(s, dialog, |d| d.select_file(), move |s, src| {
                        match crate::image_asset::import_file(&root, &src) {
                            Ok((rel, _, _)) => {
                                let title = src
                                    .file_stem()
                                    .map(|x| x.to_string_lossy().to_string())
                                    .unwrap_or_else(|| "Imported take".into());
                                s.editor.edit(|node| {
                                    let prov = node
                                        .gen_stack
                                        .as_ref()
                                        .map(|g| g.provider)
                                        .unwrap_or(GenProvider::Import);
                                    node.push_gen_version(GenVersion {
                                        id: crate::scene::new_node_uid(),
                                        file: rel.clone(),
                                        provider: prov,
                                        prompt: title.clone(),
                                        model: None,
                                        created_at_ms: crate::encoding::now_ms(),
                                        note: None,
                                    });
                                });
                                report(s, Ok("Stacked new image take · Back/Next to compare".into()));
                            }
                            Err(err) => report(s, Err(err)),
                        }
                        });
                    })
                    .grow(1.)
                    .flex_basis(0.),
                )
                .child(
                    el().key("gen-ask-agent")
                        .role("button")
                        .label("Generate image take")
                        .focusable(true)
                        .grow(1.)
                        .flex_basis(0.)
                        .h(24.)
                        .px(5.)
                        .center()
                        .radius(5.)
                        .fill(c(0x233852))
                        .hover(c(0x2d4868))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            let hook = s
                                .shell
                                .prefs
                                .image_gen_hook
                                .clone()
                                .or_else(|| std::env::var("ATOMIC_IMAGE_GEN_HOOK").ok())
                                .filter(|h| !h.trim().is_empty());
                            if let Some(cmd_str) = hook
                                && let Some(root) = crate::pages::project_root_for(&s.editor.file)
                            {
                                let prompt_text = s
                                    .editor
                                    .scene
                                    .nodes
                                    .get(id)
                                    .and_then(|nd| nd.gen_stack.as_ref())
                                    .map(|gs| gs.prompt.clone())
                                    .filter(|p| !p.trim().is_empty())
                                    .unwrap_or_else(|| dna.clone());
                                start_image_take(s, id, root, &cmd_str, prompt_text, cur_provider, &dna);
                                return;
                            }
                            let seed = format!(
                                "Generate a {} image take ({dna}): ",
                                cur_provider.label()
                            );
                            open_agent_with_prompt(s, tx, &seed);
                        })
                        .child(label("Generate", 11.5, 560., 0x8ec5ff).truncate()),
                )
                .child(
                    compact_btn("gen-flatten", "Flatten", Kind::Plain, true, |s| {
                        s.editor.edit(|node| {
                            node.gen_stack = None;
                        });
                    })
                    .grow(1.)
                    .flex_basis(0.),
                ),
        );
    Some(card)
}

fn explore_frame_panel(e: &Editor, id: Id) -> Option<El> {
    let n = e.scene.nodes.get(id)?;
    if !n.is_frame() || !n.explore {
        return None;
    }
    Some(
        col()
            .gap(5.)
            .px(8.)
            .py(8.)
            .radius(7.)
            .fill(c(0x2d1e16))
            .border(1., c(0xff9f68))
            .child(label("Exploration · Lint paused", 11.5, 600., 0xffc49c))
            .child(
                row()
                    .gap(4.)
                    .child(
                        compact_btn("explore-promote-adopt", "Adopt tokens", Kind::Selected, true, move |s| {
                            let mut next = s.editor.scene.clone();
                            let mut next_pack = s.doc.pack.clone();
                            match crate::branches::promote_explore_frame(
                                &mut next,
                                &mut next_pack,
                                id,
                                crate::branches::ExplorePromoteMode::AdoptTokens,
                            ) {
                                Ok(adopted) => {
                                    let old_pack = std::mem::replace(&mut s.doc.pack, next_pack);
                                    s.editor.remember(editor::Change::Tokens(Box::new(old_pack)));
                                    let res = s.editor.commit_scene(next).map(|_| {
                                        format!(
                                            "Promoted frame · adopted {adopted} tokens into style.json"
                                        )
                                    });
                                    report(s, res);
                                }
                                Err(err) => report(s, Err(err)),
                            }
                        })
                        .grow(1.)
                        .flex_basis(0.),
                    )
                    .child(
                        compact_btn("explore-promote-snap", "Snap to style", Kind::Plain, true, move |s| {
                            let mut next = s.editor.scene.clone();
                            let mut pack = s.doc.pack.clone();
                            match crate::branches::promote_explore_frame(
                                &mut next,
                                &mut pack,
                                id,
                                crate::branches::ExplorePromoteMode::SnapToStyle,
                            ) {
                                Ok(snapped) => {
                                    let res = s.editor.commit_scene(next).map(|_| {
                                        format!(
                                            "Promoted frame · snapped {snapped} layers to style.json"
                                        )
                                    });
                                    report(s, res);
                                }
                                Err(err) => report(s, Err(err)),
                            }
                        })
                        .grow(1.)
                        .flex_basis(0.),
                    ),
            ),
    )
}

fn motion_stack_panel(s: &State, id: Id) -> El {
    use crate::components::{MotionTransition, MotionTrigger};
    let e = &s.editor;
    let n = &e.scene.nodes[id];
    let spring_ms = crate::components::spring_settle_ms(
        crate::pack::num(&s.pack().motion.spring_stiffness),
        crate::pack::num(&s.pack().motion.spring_damping),
    );
    let mut p = col().gap(5.).child(
        row()
            .center_y()
            .gap(4.)
            .child(heading("Motion").grow(1.))
            .child(compact_btn("motion-add-hover", "+ Hover", Kind::Plain, true, move |s| {
                let tr = MotionTransition {
                    id: crate::scene::new_node_uid(),
                    trigger: MotionTrigger::Hover,
                    from_state: "default".into(),
                    to_state: "hover".into(),
                    target_frame_uid: None,
                    spring_token: "snappy".into(),
                    duration_ms: spring_ms,
                    delay_ms: 0,
                    stagger_ms: 0,
                    visible: true,
                    set_vars: std::collections::BTreeMap::new(),
                    toggle_var: None,
                    when: None,
                    set_instance_state: None,
                };
                let mut next = s.editor.scene.clone();
                let mut cid = None;
                if let Some(node) = next.nodes.get_mut(id) {
                    node.motion.push(tr.clone());
                    cid = node.instance.as_ref().map(|i| i.component_id.clone());
                }
                if let Some(cid) = cid
                    && let Some(def) = crate::components::find_component_mut(&mut next, &cid)
                {
                    def.transitions.push(tr);
                }
                let res = s.editor.commit_scene(next).map(|_| "Added Hover spring motion".into());
                report(s, res);
            }))
            .child(compact_btn("motion-add-enter", "+ Enter", Kind::Plain, true, move |s| {
                let tr = MotionTransition {
                    id: crate::scene::new_node_uid(),
                    trigger: MotionTrigger::Enter,
                    from_state: "hidden".into(),
                    to_state: "default".into(),
                    target_frame_uid: None,
                    spring_token: "gentle".into(),
                    duration_ms: spring_ms,
                    delay_ms: 0,
                    stagger_ms: 40,
                    visible: true,
                    set_vars: std::collections::BTreeMap::new(),
                    toggle_var: None,
                    when: None,
                    set_instance_state: None,
                };
                let mut next = s.editor.scene.clone();
                let mut cid = None;
                if let Some(node) = next.nodes.get_mut(id) {
                    node.motion.push(tr.clone());
                    cid = node.instance.as_ref().map(|i| i.component_id.clone());
                }
                if let Some(cid) = cid
                    && let Some(def) = crate::components::find_component_mut(&mut next, &cid)
                {
                    def.transitions.push(tr);
                }
                let res = s.editor.commit_scene(next).map(|_| "Added Enter spring motion".into());
                report(s, res);
            })),
    );
    for (idx, tr) in n.motion.iter().enumerate() {
        let target_label = tr
            .target_frame_uid
            .as_deref()
            .and_then(|u| e.scene.find_by_uid(u))
            .map(|fid| format!("→ {}", e.scene.nodes[fid].label()))
            .unwrap_or_else(|| format!("→ {}", tr.to_state));
        let visible = tr.visible;
        p = p.child(
            row()
                .key(format!("motion-sub-{idx}"))
                .h(26.)
                .px(6.)
                .gap(5.)
                .center_y()
                .radius(5.)
                .fill(c(RAISED))
                .opacity(if visible { 1.0 } else { 0.45 })
                .child(mono(tr.trigger.label(), 10.5, 0x8ec5ff))
                .child(label(target_label, 11.5, 520., INK).grow(1.).min_w(0.).truncate())
                .child(mono(format!("{}ms", tr.duration_ms.max(spring_ms)), 10., DIM))
                .child(eye_toggle(format!("motion-vis-{idx}"), visible, move |s| {
                    s.editor.edit(|node| {
                        if let Some(m) = node.motion.get_mut(idx) {
                            m.visible = !m.visible;
                        }
                    });
                }))
                .child(
                    action(&format!("motion-del-{idx}"), "−", move |s| {
                        let mut next = s.editor.scene.clone();
                        let mut removed = None;
                        if let Some(node) = next.nodes.get_mut(id)
                            && idx < node.motion.len()
                        {
                            let removed_id = node.motion.remove(idx).id;
                            let cid = node.instance.as_ref().map(|i| i.component_id.clone());
                            removed = cid.map(|c| (c, removed_id));
                        }
                        if let Some((cid, removed_id)) = removed
                            && let Some(def) = crate::components::find_component_mut(&mut next, &cid)
                        {
                            def.transitions.retain(|t| t.id != removed_id);
                        }
                        let _ = s.editor.commit_scene(next);
                    })
                    .w(18.)
                    .h(20.)
                    .px(0.),
                ),
        );
    }
    if !n.motion.is_empty() {
        p = p.child(compact_btn("motion-export-slate", "Export Motion MOV", Kind::Plain, true, |s| {
            s.editor.selected_only = true;
            s.editor.page.format = "mov".into();
            workspace::switch(s, workspace::Tab::Exports);
        }));
    }
    p
}

/// One screen change in the playing prototype. Forward, the next screen slides in from the right
/// over the last one; back, the last one slides away to the right.
pub(in crate::view) struct ProtoSlide {
    /// The document as it looked on the screen being left.
    pub(super) scene: Scene,
    pub(super) from: Id,
    pub(super) back: bool,
    secs: f64,
    start: Option<f64>,
    /// Eased progress, 0 to 1.
    pub(super) k: f32,
}

/// Moves the slide to time `t`. Returns whether the picture changed.
pub(super) fn tick_slide(s: &mut State, t: f64) -> bool {
    let reduced = chrome::reduced(s);
    let Some(slide) = s.editor.page.proto_slide.as_mut() else {
        return false;
    };
    let start = *slide.start.get_or_insert(t);
    let part = (t - start) / slide.secs;
    if reduced || part >= 1. {
        s.editor.page.proto_slide = None;
    } else {
        let [x1, y1, x2, y2] = crate::prototype::SLIDE_CURVE;
        slide.k = rune::Easing::cubic(x1, y1, x2, y2).eval(part as f32);
    }
    true
}

/// Shows frame `to`, sliding from the screen `before` shows unless motion is reduced.
fn proto_go(s: &mut State, before: Option<Scene>, to: usize, back: bool, ms: u32) {
    let page = &mut s.editor.page;
    let Some(scene) = &page.proto_scene else { return };
    let frames = crate::prototype::ordered_frames(scene);
    let from = frames[page.proto_playing.unwrap_or(0).min(frames.len() - 1)];
    page.proto_playing = Some(to);
    if from == frames[to] {
        return;
    }
    if page.proto_trail.last() == Some(&frames[to]) {
        page.proto_trail.pop();
    } else if !back {
        page.proto_trail.push(from);
    }
    page.proto_slide = before.map(|scene| ProtoSlide {
        scene,
        from,
        back,
        secs: f64::from(ms) / 1000.,
        start: None,
        k: 0.,
    });
}

/// Follows the preview on the canvas, unless the design no longer has that screen.
fn proto_focus(s: &mut State, frame: Id) {
    if s.editor.scene.nodes.contains_key(frame) {
        s.editor.focus_target(controls::Target::Layer(frame));
    }
}

/// Starts a playing copy of the open design, in its starting state.
fn proto_begin(s: &mut State, at: usize) {
    let mut scene = s.editor.scene.clone();
    let vars = scene.proto_vars.clone();
    let _ = crate::prototype::apply_state_to_scene(&mut scene, s.pack(), &vars);
    let page = &mut s.editor.page;
    page.proto_scene = Some(scene);
    page.proto_vars = vars;
    page.proto_playing = Some(at);
    page.proto_slide = None;
    page.proto_trail.clear();
    page.proto_changed_vars.clear();
}

pub(in crate::view) fn stop_prototype(s: &mut State) {
    if s.editor.page.proto_playing.is_none() {
        return;
    }
    s.editor.page.proto_scene = None;
    s.editor.page.proto_vars.clear();
    s.editor.page.proto_playing = None;
    s.editor.page.proto_slide = None;
    s.editor.page.proto_trail.clear();
    s.editor.page.proto_pos = None;
    s.editor.page.proto_drag_origin = None;
    s.editor.page.proto_notice = None;
    s.editor.page.proto_changed_vars.clear();
    s.status = "Stopped prototype".into();
}

pub(super) fn start_prototype(s: &mut State) {
    let frames = crate::prototype::ordered_frames(&s.editor.scene);
    let Some(&first) = frames.first() else {
        report(s, Err("Add at least one frame to play prototype".into()));
        return;
    };
    let start_idx = s
        .editor
        .sel
        .and_then(|sel| crate::prototype::frame_index_for_node(&s.editor.scene, &frames, sel))
        .unwrap_or(0);
    let start_frame = frames[start_idx];
    proto_begin(s, start_idx);
    s.editor.page.proto_notice = None;
    // Anchor the pop-up preview right beside the right sidebar / cursor.
    let vw = s.editor.viewport[0].max(380.);
    let vh = s.editor.viewport[1].max(420.);
    let [_, cy] = s.editor.screen(s.editor.cursor[0], s.editor.cursor[1]);
    let pop_w = 316.;
    let px = (vw - pop_w - 18.).max(14.);
    let py = (cy - 48.).clamp(14., (vh - 460.).max(14.));
    s.editor.page.proto_pos = Some([px, py]);
    s.editor.focus_target(controls::Target::Layer(if start_idx == 0 { first } else { start_frame }));
    s.status = format!("Preview live · {}", s.editor.scene.nodes[start_frame].label());
}

pub(super) fn reset_prototype(s: &mut State) {
    if s.editor.page.proto_playing.is_none() {
        return;
    }
    // Taken from the design as it is now, so Reset also shows edits made while playing.
    let Some(&first) = crate::prototype::ordered_frames(&s.editor.scene).first() else {
        return stop_prototype(s);
    };
    proto_begin(s, 0);
    s.editor.page.proto_notice = Some(("State reset to Screen 1".into(), false));
    s.editor.focus_target(controls::Target::Layer(first));
    s.status = "Prototype state reset".into();
}

/// Keys whose value differs between two prototype variable states (added, removed or changed).
pub(super) fn changed_var_keys(
    before: &std::collections::BTreeMap<String, serde_json::Value>,
    after: &std::collections::BTreeMap<String, serde_json::Value>,
) -> Vec<String> {
    before
        .keys()
        .chain(after.keys().filter(|k| !before.contains_key(*k)))
        .filter(|k| before.get(*k) != after.get(*k))
        .cloned()
        .collect()
}

/// A tap on the playing prototype: runs the hotspot's actions, follows its link, and records
/// which variables it changed so the Vars drawer can highlight them.
pub(super) fn proto_tap(s: &mut State, hit_id: Id) {
    s.editor.page.proto_slide = None;
    let pack_snap = s.pack().clone();
    let reduced = chrome::reduced(s);
    let mut vars = s.editor.page.proto_vars.clone();
    let Some(scene) = s.editor.page.proto_scene.as_mut() else { return };
    let before = (!reduced).then(|| scene.clone());
    let ms = crate::prototype::link_ms(scene, hit_id);
    match crate::prototype::handle_tap(scene, &pack_snap, hit_id, &mut vars) {
        Ok((true, target_uid)) => {
            let target = target_uid
                .and_then(|uid| scene.find_by_uid(&uid))
                .map(|id| (id, scene.nodes[id].label().to_owned(), crate::prototype::ordered_frames(scene)));
            s.editor.page.proto_changed_vars = changed_var_keys(&s.editor.page.proto_vars, &vars);
            s.editor.page.proto_vars = vars;
            if let Some((dst_id, title, frames)) = target {
                if let Some(ix) = frames.iter().position(|&fid| fid == dst_id) {
                    let back = s.editor.page.proto_trail.last() == Some(&dst_id);
                    proto_go(s, before, ix, back, ms);
                }
                s.editor.page.proto_notice =
                    Some((format!("→ {title}"), false));
                proto_focus(s, dst_id);
            } else {
                s.editor.page.proto_notice = Some(("Updated prototype state".into(), false));
            }
        }
        Ok((false, _)) => {}
        Err(reason) => {
            s.editor.page.proto_notice = Some((reason.clone(), true));
            s.status = reason;
        }
    }
}

/// Flips a boolean prototype variable from the Vars drawer and re-applies `visibleWhen` /
/// `disabledWhen` bindings live.
pub(super) fn toggle_proto_var(s: &mut State, key: &str) {
    s.editor.page.proto_slide = None;
    let Some(serde_json::Value::Bool(cur)) = s.editor.page.proto_vars.get(key).cloned() else {
        return;
    };
    s.editor
        .page
        .proto_vars
        .insert(key.to_owned(), serde_json::Value::Bool(!cur));
    let vars = s.editor.page.proto_vars.clone();
    let pack_snap = s.pack().clone();
    let Some(scene) = s.editor.page.proto_scene.as_mut() else { return };
    if let Err(err) = crate::prototype::apply_state_to_scene(scene, &pack_snap, &vars) {
        s.editor.page.proto_notice = Some((err, true));
        return;
    }
    s.editor.page.proto_changed_vars = vec![key.to_owned()];
    s.editor.page.proto_notice = Some((format!("{key} = {}", !cur), false));
}

/// Interactive hotspots (tap transitions) visible on `frame` right now.
pub(super) fn proto_hotspot_count(scene: &Scene, frame: Id) -> usize {
    scene
        .order
        .iter()
        .filter(|&&nid| {
            let mut cur = Some(nid);
            let mut in_frame = false;
            for _ in 0..16 {
                let Some(cid) = cur else { break };
                let Some(nd) = scene.nodes.get(cid) else { break };
                if nd.hidden {
                    return false;
                }
                if cid == frame {
                    in_frame = true;
                    break;
                }
                cur = nd.parent;
            }
            in_frame
                && scene.nodes[nid]
                    .motion
                    .iter()
                    .any(crate::prototype::is_interactive_tap)
        })
        .count()
}

pub(super) fn step_prototype(s: &mut State, delta: isize) {
    s.editor.page.proto_slide = None;
    let Some(scene) = &s.editor.page.proto_scene else { return };
    let frames = crate::prototype::ordered_frames(scene);
    if frames.is_empty() {
        return;
    }
    let cur = s.editor.page.proto_playing.unwrap_or(0).min(frames.len() - 1);
    let next_i = if delta < 0 {
        cur.saturating_sub((-delta) as usize)
    } else {
        (cur + delta as usize) % frames.len()
    };
    let before = (!chrome::reduced(s)).then(|| scene.clone());
    proto_go(s, before, next_i, delta < 0, crate::prototype::SLIDE_MS);
    s.editor.page.proto_notice = None;
    proto_focus(s, frames[next_i]);
}

pub(super) fn export_prototype_html_action(s: &mut State) {
    s.editor.page.proto_html_status = 1; // Waiting
    let root = crate::pages::project_root_for(&s.editor.file)
        .unwrap_or_else(|| {
            s.editor
                .file
                .parent()
                .unwrap_or(std::path::Path::new("."))
                .to_path_buf()
        });
    let out = root.join(".atomic-generated").join("prototype.html");
    match crate::prototype::write_prototype_html(&s.editor.scene, s.pack(), &out) {
        Ok((p, _)) => {
            s.editor.page.proto_html_status = 2; // Success
            s.editor.page.proto_html_path = Some(p.clone());
            s.editor.page.proto_notice = Some(("Exported clickable prototype.html".into(), false));
            report(s, Ok(format!("Exported clickable prototype → {}", p.display())));
        }
        Err(err) => {
            s.editor.page.proto_html_status = 3; // Error
            s.editor.page.proto_notice = Some((err.clone(), true));
            report(s, Err(err));
        }
    }
}

pub(super) fn open_exported_prototype_html(s: &mut State, path: &std::path::Path) {
    let res = crate::preview_server::path_to_file_url(path).and_then(|url| {
        crate::preview_server::open_preview_url(&url, &s.shell.prefs.preview_browser)
    });
    if let Err(err) = res {
        s.editor.page.proto_notice = Some((err.clone(), true));
        report(s, Err(err));
    }
}

fn open_live_preview_action(s: &mut State) {
    let comp_id = s
        .editor
        .sel
        .and_then(|id| s.editor.scene.nodes.get(id))
        .and_then(|n| n.instance.as_ref())
        .map(|inst| inst.component_id.clone());
    match crate::preview_server::open_live_preview(
        &s.editor.file,
        comp_id.as_deref(),
        false,
        &s.shell.prefs.preview_browser,
    ) {
        Ok(url) => {
            s.editor.page.proto_notice = Some((format!("Live preview → {url}"), false));
            report(s, Ok(format!("Live preview → {url}")));
        }
        Err(err) => {
            s.editor.page.proto_notice = Some((err.clone(), true));
            report(s, Err(err));
        }
    }
}

fn prototype_panel(s: &State) -> El {
    use crate::components::{MotionTransition, MotionTrigger, ScrollPosition};
    let e = &s.editor;
    let spring_ms = crate::components::spring_settle_ms(
        crate::pack::num(&s.pack().motion.spring_stiffness),
        crate::pack::num(&s.pack().motion.spring_damping),
    );
    let mut p = col()
        .gap(8.)
        .child(
            col()
                .px(8.)
                .py(8.)
                .gap(6.)
                .radius(8.)
                .fill(c(0x18212e))
                .border(1., c(if e.page.proto_playing.is_some() { 0x32c882 } else { 0x365278 }))
                .child(
                    row()
                        .center_y()
                        .gap(6.)
                        .child(label("Prototype", 12.5, 620., INK))
                        .child(spacer())
                        .children(if e.page.proto_playing.is_some() {
                            vec![
                                row()
                                    .center_y()
                                    .gap(4.)
                                    .px(6.)
                                    .h(18.)
                                    .radius(9.)
                                    .fill(Color::srgb_u8(28, 84, 58).alpha(0.75))
                                    .child(el().size(6., 6.).radius(3.).fill(c(0x3ef2a8)))
                                    .child(label("Live", 10., 620., 0xaef7d5)),
                            ]
                        } else {
                            vec![]
                        }),
                )
                .child(
                    row()
                        .key("proto-play-btn")
                        .role("button")
                        .label(if e.page.proto_playing.is_some() {
                            "Stop prototype"
                        } else {
                            "Play prototype"
                        })
                        .focusable(true)
                        .h(30.)
                        .px(10.)
                        .gap(6.)
                        .center()
                        .radius(6.)
                        .fill(c(if e.page.proto_playing.is_some() {
                            0x1c4a35
                        } else {
                            0x2d68d8
                        }))
                        .border(
                            1.,
                            c(if e.page.proto_playing.is_some() {
                                0x3ef2a8
                            } else {
                                0x5c96ff
                            }),
                        )
                        .hover(c(if e.page.proto_playing.is_some() {
                            0x245e43
                        } else {
                            0x3878ee
                        }))
                        .on_press(|s: &mut State| {
                            if s.editor.page.proto_playing.is_some() {
                                stop_prototype(s);
                            } else {
                                start_prototype(s);
                            }
                        })
                        .child(label(
                            if e.page.proto_playing.is_some() {
                                "✓ Preview live · Stop"
                            } else {
                                "▶ Play prototype"
                            },
                            12.,
                            620.,
                            INK,
                        )),
                )
                .children(if e.page.proto_playing.is_some() {
                    let mut live = vec![compact_btn(
                        "proto-reset-btn",
                        "Reset prototype state",
                        Kind::Plain,
                        true,
                        reset_prototype,
                    )];
                    for (k, v) in &e.page.proto_vars {
                        live.push(mono(
                            format!("{k}: {}", crate::prototype::value_to_display(v)),
                            10.5,
                            0x8ec5ff,
                        ));
                    }
                    live
                } else {
                    vec![]
                })
                .child({
                    let st = e.page.proto_html_status;
                    let (btn_lbl, bg, bd) = match st {
                        1 => ("Exporting HTML…", 0x2a3346, 0x63b6ff),
                        2 => ("✓ Exported HTML", 0x1b4231, 0x3ef2a8),
                        3 => ("! Export failed · Retry", 0x45222a, 0xff7b88),
                        _ => ("Export Clickable HTML", RAISED, 0x323b47),
                    };
                    let mut r = row().gap(5.).child(
                        row()
                            .key("proto-export-html")
                            .role("button")
                            .label(btn_lbl)
                            .focusable(true)
                            .grow(1.)
                            .h(26.)
                            .px(8.)
                            .center()
                            .radius(5.)
                            .fill(c(bg))
                            .border(1., c(bd))
                            .hover(c(HOVER))
                            .on_press(export_prototype_html_action)
                            .child(label(btn_lbl, 11.5, 560., INK).truncate()),
                    );
                    if st == 2
                        && let Some(p) = e.page.proto_html_path.clone()
                    {
                        r = r.child(
                            el().key("proto-open-html")
                                .role("button")
                                .label("Open exported HTML")
                                .focusable(true)
                                .h(26.)
                                .px(8.)
                                .center()
                                .radius(5.)
                                .fill(c(0x1f3045))
                                .border(1., c(0x4a77a8))
                                .hover(c(0x28405c))
                                .on_press(move |s: &mut State| open_exported_prototype_html(s, &p))
                                .child(label("Open", 11., 600., 0xbbe0ff)),
                        );
                    }
                    r
                })
                .child(
                    el().key("proto-live-preview")
                        .role("button")
                        .label("Live Preview in Browser")
                        .focusable(true)
                        .h(26.)
                        .px(8.)
                        .center()
                        .radius(5.)
                        .fill(c(0x1f3045))
                        .border(1., c(0x4a77a8))
                        .hover(c(0x28405c))
                        .on_press(open_live_preview_action)
                        .child(label("Live Preview", 11.5, 580., 0xbbe0ff).truncate()),
                )
                .child(
                    el().key("proto-with-agent")
                        .role("button")
                        .label("Prototype with agent")
                        .focusable(true)
                        .h(26.)
                        .px(8.)
                        .center()
                        .radius(5.)
                        .fill(c(RAISED))
                        .hover(c(HOVER))
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            open_agent_with_prompt(
                                s,
                                tx,
                                "Wire component states and frame tap links for this flow: ",
                            );
                        })
                        .child(label("Prototype with agent", 11.5, 540., INK).truncate()),
                ),
        );

    let Some(id) = e.sel else {
        return p.child(label(
            "Select a frame or layer to connect tap transitions.",
            12.,
            460.,
            DIM,
        ).w_full().wrap());
    };
    let n = &e.scene.nodes[id];
    let cur_scroll = n.scroll_position;
    p = p
        .child(heading("Scroll behavior"))
        .child(
            row().gap(4.).children(
                [
                    ("proto-scr-s", "Scroll", ScrollPosition::Scroll),
                    ("proto-scr-f", "Fixed", ScrollPosition::Fixed),
                    ("proto-scr-k", "Sticky", ScrollPosition::Sticky),
                ]
                .into_iter()
                .map(|(k, lbl, sp)| {
                    compact_btn(
                        k,
                        lbl,
                        if cur_scroll == sp {
                            Kind::Selected
                        } else {
                            Kind::Plain
                        },
                        true,
                        move |s| {
                            s.editor.edit(|node| node.scroll_position = sp);
                        },
                    )
                    .grow(1.)
                    .flex_basis(0.)
                }),
            ),
        )
        .child(heading("Tap link"));

    let other_frames: Vec<(Id, String, Option<String>)> =
        crate::prototype::ordered_frames(&e.scene)
            .into_iter()
            .filter(|&fid| fid != id)
            .map(|fid| {
                let fn_n = &e.scene.nodes[fid];
                (fid, fn_n.label().to_owned(), fn_n.uid.clone())
            })
            .collect();
    if other_frames.is_empty() {
        p = p.child(label("Add another frame to connect screens.", 11.5, 460., DIM));
    } else {
        for (ix, (dst_id, dst_title, dst_uid_opt)) in other_frames.into_iter().take(6).enumerate() {
            let already_wired = dst_uid_opt.as_deref().is_some_and(|u| {
                n.motion.iter().any(|m| {
                    m.trigger == MotionTrigger::Tap && m.target_frame_uid.as_deref() == Some(u)
                })
            });
            let title_copy = dst_title.clone();
            let btn_lbl = if already_wired {
                format!("✓ {dst_title}")
            } else {
                format!("→ {dst_title}")
            };
            p = p.child(compact_btn(
                format!("proto-wire-{ix}"),
                &btn_lbl,
                if already_wired {
                    Kind::Selected
                } else {
                    Kind::Plain
                },
                true,
                move |s| {
                    let mut next = s.editor.scene.clone();
                    let dst_uid = next.nodes[dst_id].ensure_uid().to_owned();
                    let msg = if let Some(src) = next.nodes.get_mut(id) {
                        let before = src.motion.len();
                        src.motion.retain(|m| {
                            !(m.trigger == MotionTrigger::Tap
                                && m.target_frame_uid.as_deref() == Some(dst_uid.as_str()))
                        });
                        if src.motion.len() < before {
                            format!("Removed tap link → {title_copy}")
                        } else {
                            src.motion.push(MotionTransition {
                                id: crate::scene::new_node_uid(),
                                trigger: MotionTrigger::Tap,
                                from_state: "default".into(),
                                to_state: "navigate".into(),
                                target_frame_uid: Some(dst_uid),
                                spring_token: "snappy".into(),
                                duration_ms: spring_ms,
                                delay_ms: 0,
                                stagger_ms: 0,
                                visible: true,
                                set_vars: std::collections::BTreeMap::new(),
                                toggle_var: None,
                                when: None,
                                set_instance_state: None,
                            });
                            format!("Connected tap → {title_copy}")
                        }
                    } else {
                        return;
                    };
                    let res = s.editor.commit_scene(next).map(|_| msg);
                    report(s, res);
                },
            ));
        }
    }
    p.child(motion_stack_panel(s, id))
}

pub(super) fn sidebar(s: &State) -> El {
    let e = &s.editor;
    let mut side = col()
        .w(250.)
        .h_full()
        .px(12.)
        .pt(9.)
        .gap(7.)
        .pb(20.)
        .scroll(ScrollSpec::default())
        .fill(c(PANEL));
    let mut nav = row().center_y().gap(2.);
    for (id, name, mode_ix) in [
        ("design-edit", "Design", 0u8),
        ("design-prototype", "Proto", 1u8),
        ("design-inspect", "Inspect", 2u8),
    ] {
        let active = match mode_ix {
            0 => !e.nav.inspector && !e.page.prototype_mode,
            1 => e.page.prototype_mode && !e.nav.inspector,
            _ => e.nav.inspector,
        };
        nav = nav.child(compact_btn(
            id,
            name,
            if active { Kind::Selected } else { Kind::Plain },
            true,
            move |s| {
                s.editor.nav.inspector = mode_ix == 2;
                s.editor.page.prototype_mode = mode_ix == 1;
                if mode_ix != 1 {
                    stop_prototype(s);
                }
                s.editor.nav.field = None;
            },
        ));
    }
    side = side.child(
        nav.child(spacer()).child(
            row()
                .key("zoom")
                .role("button")
                .label("Zoom and fit")
                .focusable(true)
                .h(26.)
                .center_y()
                .px(4.)
                .gap(2.)
                .radius(5.)
                .hover(c(HOVER))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    navigation::show(s, navigation::Menu::Zoom, tx)
                })
                .child(mono(format!("{}%", e.display_zoom_pct()), 11., INK))
                .child(chrome::glyph_sized(chrome::CHEVRON, DIM, 12.)),
        ),
    );
    if e.nav.typing.is_some() {
        return side.child(type_tool::panel(s));
    }
    if e.page.prototype_mode && !e.nav.inspector {
        return side.child(prototype_panel(s));
    }
    let Some(id) = e.sel else {
        return side.child(unselected_page_and_styles(s));
    };
    let n = &e.scene.nodes[id];
    if e.nav.inspector {
        return side.child(inspect(s, n));
    }
    let selected = e.selection();
    let single = selected.len() == 1;
    let has_text = selected.iter().all(|&k| e.scene.nodes[k].text.is_some());
    let frame = n.is_frame() && single;
    side = side.child(controls::title(e));
    if single
        && let Some(cpanel) = component_panel(s, id)
    {
        side = side.child(cpanel);
    }
    if has_text {
        side = side.child(type_tool::panel(s));
    }
    side = side.child(layout::position(e)).child(section(
        e,
        ARRANGE,
        "Transform & Arrange",
        "· ⇧H ⇧V",
        false,
        transform_arrange_bar,
    ));
    if !n.is_frame() && single && n.clearance_px.is_some() {
        side = side.child(horizon::inspector_clearance(n));
    }
    if frame || selected.iter().all(|&i| !e.scene.nodes[i].is_frame()) {
        side = side.child(section(
            e,
            LAYOUT,
            "Auto layout",
            if n.flow.is_some() {
                "· On"
            } else {
                "· ⇧A"
            },
            n.flow.is_some(),
            || layout::flow_panel(e),
        ));
    }
    let fill_open = e.page.inspector_popover == 1
        || e.page.palette_open
        || (e.nav.sections & (GRADIENT | BLEND)) != 0;
    side = side
        .child(el().w_full().h(1.).fill(c(EDGE)))
        .child(label("Appearance", 11.5, 600., DIM))
        .child(appearance_compact(e, n))
        .child(el().w_full().h(1.).fill(c(EDGE)))
        .child(
            row()
                .gap(4.)
                .center_y()
                .h(26.)
                .child(
                    row()
                        .key("fill-menu")
                        .role("button")
                        .label("Fills")
                        .focusable(true)
                        .grow(1.)
                        .h(26.)
                        .px(4.)
                        .gap(6.)
                        .center_y()
                        .radius(6.)
                        .fill(c(if fill_open { 0x222c3c } else { PANEL }))
                        .hover(c(HOVER))
                        .on_press(|s: &mut State| {
                            let next = if s.editor.page.inspector_popover == 1 || s.editor.page.palette_open {
                                0
                            } else {
                                1
                            };
                            s.editor.page.inspector_popover = next;
                            s.editor.page.palette_open = next == 1;
                            if next == 0 {
                                s.editor.nav.sections &= !(GRADIENT | BLEND);
                            }
                        })
                        .child(label("Fills", 12.5, 600., INK).grow(1.))
                        .child(chrome::glyph_sized(chrome::SLIDERS, if fill_open { 0x8ec5ff } else { DIM }, 13.)),
                )
                .child(
                    action("fill-add-solid", "+", |s| {
                        s.editor.edit(|node| {
                            if node.fills.is_empty() {
                                node.fills = node.effective_fills();
                            }
                            let col = if node.fill == "accent" { "ink" } else { "accent" };
                            node.fills.push(crate::scene::FillLayer {
                                kind: crate::scene::FillKind::Solid { color: col.into() },
                                opacity: if node.fills.is_empty() { 1.0 } else { 0.5 },
                                blend: crate::scene::ShaderBlend::Normal,
                                visible: true,
                            });
                            node.sync_legacy_from_fills();
                        });
                        s.editor.page.active_fill_idx = s
                            .editor
                            .sel
                            .and_then(|id| s.editor.scene.nodes.get(id))
                            .and_then(|n| n.fills.len().checked_sub(1));
                        s.editor.page.inspector_popover = 1;
                        s.editor.page.palette_open = true;
                    })
                    .w(24.)
                    .h(24.)
                    .px(0.),
                ),
        )
        .child(fill_sublayers_list(s, n));
    let stroke_open = e.page.inspector_popover == 3;
    let eff_strokes = n.effective_strokes();
    let stroke_meta = if eff_strokes.is_empty() {
        "None".into()
    } else if eff_strokes.len() == 1 {
        let st = &eff_strokes[0];
        if st.visible {
            format!("{} · {}px", st.color, st.width)
        } else {
            "Hidden".into()
        }
    } else {
        format!("{} strokes", eff_strokes.len())
    };
    side = side
        .child(el().w_full().h(1.).fill(c(EDGE)))
        .child(
            row()
                .gap(4.)
                .center_y()
                .h(28.)
                .child(
                    row()
                        .key("section-Stroke")
                        .role("button")
                        .label("Stroke")
                        .focusable(true)
                        .grow(1.)
                        .min_w(0.)
                        .gap(6.)
                        .center_y()
                        .h(28.)
                        .px(4.)
                        .radius(6.)
                        .fill(c(if stroke_open { chrome::SELECTED_ROW } else { PANEL }))
                        .hover(c(HOVER))
                        .on_press(|s: &mut State| {
                            s.editor.page.inspector_popover = if s.editor.page.inspector_popover == 3 { 0 } else { 3 };
                            s.editor.page.palette_open = false;
                        })
                        .child(label("Stroke", 12.5, 600., INK))
                        .child(mono(stroke_meta, 11.5, DIM).min_w(0.).grow(1.).truncate())
                        .child(chrome::glyph_sized(
                            chrome::SLIDERS,
                            if stroke_open { chrome::SELECTED_INK } else { DIM },
                            13.,
                        )),
                )
                .child(
                    action("stroke-add-quick", "+", |s| {
                        s.editor.edit(|node| {
                            if node.strokes.is_empty() {
                                node.strokes = node.effective_strokes();
                            }
                            node.strokes.push(crate::scene::StrokeLayer {
                                color: "border".into(),
                                width: 1.0,
                                align: crate::scene::StrokeAlign::Outside,
                                opacity: if node.strokes.is_empty() { 1.0 } else { 0.35 },
                                visible: true,
                                dash: None,
                            });
                            node.sync_legacy_from_strokes();
                        });
                        s.editor.page.inspector_popover = 3;
                        s.editor.page.palette_open = false;
                    })
                    .w(24.)
                    .h(24.)
                    .px(0.),
                ),
        );
    // Secondary 20/80 disclosure groups (collapsed by default unless toggled or deep-linked).
    // Shader and Effects live under this single unified `disclosure-effects` row (no duplicate top-level rows).
    let eff_count = n.effective_effects().len();
    let gen_panel = single.then(|| gen_stack_panel(s, id)).flatten();
    let has_gradient_or_mesh = n.gradient.is_some()
        || n.effective_fills().iter().any(|f| {
            matches!(
                f.kind,
                crate::scene::FillKind::Gradient { .. } | crate::scene::FillKind::Mesh { .. }
            )
        });
    let eff_summary = {
        let mut parts: Vec<String> = Vec::new();
        if n.material.is_some() {
            parts.push("WGSL".into());
        } else if n.shaded() {
            parts.push(n.finish.name().into());
        }
        if eff_count > 0 {
            parts.push(format!("{eff_count} fx"));
        }
        if has_gradient_or_mesh {
            parts.push("Grad".into());
        }
        if gen_panel.is_some() {
            parts.push("Gen".into());
        }
        if parts.is_empty() {
            "None".into()
        } else {
            parts.join(" · ")
        }
    };
    let effects_expanded = (e.nav.sections & GRP_EFFECTS) != 0;
    let shader_open = e.page.inspector_popover == 2;
    let mut eff_header = row()
        .gap(3.)
        .center_y()
        .h(26.)
        .child(
            row()
                .h(26.)
                .center_y()
                .gap(5.)
                .px(4.)
                .radius(5.)
                .grow(1.)
                .min_w(0.)
                .fill(c(if effects_expanded { chrome::SELECTED_ROW } else { PANEL }))
                .hover(c(RAISED))
                .key("disclosure-effects")
                .role("button")
                .label("Effects & finish")
                .focusable(true)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    tx.instant();
                    s.editor.nav.sections ^= GRP_EFFECTS;
                })
                .child(mono(
                    if effects_expanded { chrome::GLYPH_OPEN } else { chrome::GLYPH_CLOSED },
                    11.5,
                    if effects_expanded { chrome::SELECTED_INK } else { DIM },
                ))
                .child(label("Effects & finish", 12., 600., if effects_expanded { INK } else { 0xc3ccd6 }))
                .child(mono(eff_summary, 11.5, DIM).grow(1.).min_w(0.).truncate()),
        );
    if !n.is_section() {
        eff_header = eff_header
            .child(
                el().key("section-Shader")
                    .role("button")
                    .label("Shader")
                    .focusable(true)
                    .size(24., 24.)
                    .center()
                    .radius(5.)
                    .fill(c(if shader_open { chrome::SELECTED_ROW } else { PANEL }))
                    .hover(c(HOVER))
                    .on_press(|s: &mut State| {
                        s.editor.page.inspector_popover =
                            if s.editor.page.inspector_popover == 2 { 0 } else { 2 };
                        s.editor.page.palette_open = false;
                    })
                    .child(chrome::glyph_sized(
                        chrome::DIAMOND,
                        if n.shaded() { 0xff7d5c } else { DIM },
                        13.,
                    )),
            )
            .child(if n.shaded() {
                action("shader-clear", "−", |s| {
                    s.editor.edit(|node| {
                        node.set_finish(crate::finish::Finish::Flat);
                        node.shimmer = false;
                        node.sync_shader_to_fills();
                    });
                })
                .w(24.)
                .h(24.)
                .px(0.)
            } else {
                action("shader-add", "+", |s| {
                    s.editor.page.inspector_popover = 2;
                    s.editor.page.palette_open = false;
                })
                .w(24.)
                .h(24.)
                .px(0.)
            });
    }
    eff_header = eff_header.child(
        action("effects-add-quick", "+", |s| {
            s.editor.edit(|node| {
                if node.effects.is_empty() {
                    node.effects = node.effective_effects();
                }
                node.effects.push(crate::scene::EffectLayer {
                    kind: crate::scene::EffectKind::DropShadow(
                        crate::scene::ShadowSpec {
                            x: 0.0,
                            y: 8.0,
                            blur: 24.0,
                            spread: 0.0,
                            color: "#000000".into(),
                            opacity: 0.35,
                        },
                    ),
                    opacity: 1.0,
                    visible: true,
                });
                node.sync_legacy_from_effects();
            });
            s.editor.page.inspector_popover = 4;
            s.editor.page.palette_open = false;
        })
        .w(24.)
        .h(24.)
        .px(0.),
    );
    let mut eff_block = col()
        .gap(5.)
        .child(el().w_full().h(1.).fill(c(EDGE)))
        .child(eff_header);
    if effects_expanded {
        let mut inner = col().gap(6.).child(
            row()
                .gap(4.)
                .child(
                    compact_btn("eff-open-gradient", "Gradient / Mesh", Kind::Plain, true, |s| {
                        s.editor.page.inspector_popover = 1;
                        s.editor.page.palette_open = true;
                        s.editor.page.surface_popover_tab = 1;
                    })
                    .grow(1.)
                    .flex_basis(0.),
                )
                .child(
                    compact_btn("eff-open-shader", "Shader Studio", Kind::Plain, true, |s| {
                        s.editor.page.inspector_popover = 2;
                        s.editor.page.palette_open = false;
                    })
                    .grow(1.)
                    .flex_basis(0.),
                ),
        );
        if let Some(gpanel) = gen_panel {
            inner = inner.child(gpanel);
        }
        eff_block = eff_block.child(inner);
    }
    side = side.child(eff_block);

    if single {
        let motion_summary = if n.motion.is_empty() {
            "None".into()
        } else if n.motion.len() == 1 {
            "1 transition".into()
        } else {
            format!("{} transitions", n.motion.len())
        };
        side = side.child(disclosure(
            e,
            GRP_MOTION,
            "disclosure-motion",
            "Motion & prototype",
            motion_summary,
            move || {
                col()
                    .gap(6.)
                    .child(motion_stack_panel(s, id))
                    .child(compact_btn(
                        "motion-open-proto",
                        "Open Prototype mode",
                        Kind::Plain,
                        true,
                        |s| {
                            s.editor.nav.inspector = false;
                            s.editor.page.prototype_mode = true;
                        },
                    ))
            },
        ));
    }

    let explore_panel = single.then(|| explore_frame_panel(e, id)).flatten();
    let taste_panel = single.then(|| taste_pin_panel(e, id)).flatten();
    let sc_panel = selection_colors_panel(s, &selected);
    if explore_panel.is_some() || taste_panel.is_some() || sc_panel.is_some() {
        let mut sys_parts: Vec<&str> = Vec::new();
        if explore_panel.is_some() {
            sys_parts.push("Explore");
        }
        if taste_panel.is_some() {
            sys_parts.push("Taste");
        }
        if sc_panel.is_some() {
            sys_parts.push("Colors");
        }
        side = side.child(disclosure(
            e,
            GRP_SYSTEM,
            "disclosure-system",
            "System & tokens",
            sys_parts.join(" · "),
            move || {
                let mut inner = col().gap(6.);
                if let Some(ep) = explore_panel {
                    inner = inner.child(ep);
                }
                if let Some(tp) = taste_panel {
                    inner = inner.child(tp);
                }
                if let Some(sc) = sc_panel {
                    inner = inner.child(sc);
                }
                inner
            },
        ));
    }

    if single
        && let Some(lpanel) = lint_status_panel(e, id)
    {
        let checks_summary = if n.is_frame() {
            match crate::lint::frame_draft_kind(&e.scene, id) {
                Some(crate::lint::DraftKind::Explicit) => "WIP · On",
                Some(crate::lint::DraftKind::Inferred) => "WIP · Auto",
                None => "Ready",
            }
        } else {
            "Break"
        };
        side = side.child(disclosure(
            e,
            GRP_CHECKS,
            "disclosure-checks",
            "Checks",
            checks_summary,
            move || lpanel,
        ));
    }
    if frame {
        let is_winner = n.winner;
        let frame_pop_open = e.page.inspector_popover == 5;
        side = side
            .child(el().w_full().h(1.).fill(c(EDGE)))
            .child(
                row()
                    .gap(4.)
                    .child(
                        compact_btn(
                            "frame-toggle-winner",
                            if is_winner { "★ Winner" } else { "★ Mark Winner" },
                            if is_winner { Kind::Selected } else { Kind::Plain },
                            true,
                            move |s| {
                                s.editor.edit(|node| node.winner = !is_winner);
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    )
                    .child(
                        compact_btn(
                            "frame-actions-menu",
                            "Frame ⋯",
                            if frame_pop_open { Kind::Selected } else { Kind::Plain },
                            true,
                            |s| {
                                s.editor.page.inspector_popover =
                                    if s.editor.page.inspector_popover == 5 { 0 } else { 5 };
                                s.editor.page.palette_open = false;
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    ),
            )
            .child(
                action("frame-export", "Export frame", move |s| {
                    s.editor
                        .select_target(Some(controls::Target::Layer(id)), false);
                    s.editor.selected_only = true;
                    export(s)
                })
                .h(28.),
            );
    }
    side
}

pub(super) fn floating_popover(s: &State) -> Option<El> {
    let e = &s.editor;
    if e.nav.inspector || e.page.prototype_mode || e.nav.typing.is_some() {
        return None;
    }
    let pop = if e.page.inspector_popover != 0 {
        e.page.inspector_popover
    } else if e.page.palette_open || (e.nav.sections & (GRADIENT | BLEND)) != 0 {
        1
    } else {
        0
    };
    if pop == 0 {
        return None;
    }
    let id = e.sel?;
    let n = e.scene.nodes.get(id)?;
    let selected = e.selection();
    let common = selected
        .iter()
        .all(|&k| e.scene.nodes[k].fill == n.fill && e.scene.nodes[k].gradient == n.gradient);
    let title = match pop {
        1 => "Fill & Surface",
        2 => "Shader Studio",
        3 => "Stroke",
        4 => "Effects",
        5 => "Frame Actions",
        _ => return None,
    };
    let mut panel = col().px(10.).py(10.).gap(8.).child(
        row()
            .center_y()
            .gap(6.)
            .child(label(title, 12.5, 620., INK).grow(1.))
            .child(
                action("popover-close", "×", |s| {
                    s.editor.page.inspector_popover = 0;
                    s.editor.page.palette_open = false;
                    s.editor.nav.sections &= !(GRADIENT | BLEND);
                })
                .w(22.)
                .h(22.)
                .px(0.),
            ),
    );
    match pop {
        1 => {
            let pop_tab = e.page.surface_popover_tab;
            let base_prefix = if n.gradient.is_some() { "base-" } else { "" };
            panel = panel.child(
                row()
                    .gap(4.)
                    .child(
                        compact_btn(
                            "surface-tab-lib",
                            "Libraries",
                            if pop_tab == 0 { Kind::Selected } else { Kind::Plain },
                            true,
                            |s| s.editor.page.surface_popover_tab = 0,
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    )
                    .child(
                        compact_btn(
                            "surface-tab-custom",
                            "Custom",
                            if pop_tab == 1 { Kind::Selected } else { Kind::Plain },
                            true,
                            |s| {
                                s.editor.page.surface_popover_tab = 1;
                                s.editor.nav.color_wheel = true;
                            },
                        )
                        .grow(1.)
                        .flex_basis(0.),
                    ),
            );
            if pop_tab == 0 {
                let target_idx = e.page.active_fill_idx;
                let active_color: &str = target_idx
                    .and_then(|i| n.fills.get(i))
                    .and_then(|fl| match &fl.kind {
                        crate::scene::FillKind::Solid { color } => Some(color.as_str()),
                        _ => None,
                    })
                    .unwrap_or(if common { &n.fill } else { "" });
                panel = panel.child(swatches_preview(
                    s,
                    base_prefix,
                    active_color,
                    |k| PreviewEdit::Fill(k.into()),
                    move |s, key| {
                        let t_idx = s.editor.page.active_fill_idx;
                        s.editor.edit(|n| {
                            set_fill_at(n, t_idx, key.into());
                        })
                    },
                ));
            } else {
                panel = panel.child(color_wheel_panel(s, n));
                if let Some(page_sw) = on_this_page_swatches(s) {
                    panel = panel.child(page_sw);
                }
            }
            if n.text.is_none() {
                let has_img = n.active_image_fill().is_some() || n.image.is_some();
                panel = panel.child(label("Image fill", 10.5, 520., DIM)).child(if has_img {
                    row()
                        .gap(4.)
                        .child(
                            compact_btn("img-replace", "Replace", Kind::Plain, true, |s| {
                                controls::apply_image_to_selection(s)
                            })
                            .grow(1.)
                            .flex_basis(0.),
                        )
                        .child(
                            compact_btn("img-clear", "Clear", Kind::Plain, true, |s| {
                                s.editor.edit(|node| {
                                    node.image = None;
                                    node.fills.retain(|l| !matches!(l.kind, crate::scene::FillKind::Image { .. }));
                                    node.sync_legacy_from_fills();
                                });
                            })
                            .grow(1.)
                            .flex_basis(0.),
                        )
                } else {
                    row().child(
                        compact_btn("img-place", "Place image", Kind::Plain, true, |s| {
                            controls::apply_image_to_selection(s)
                        })
                        .grow(1.),
                    )
                });
            }
            if n.text.is_none() {
                panel = panel.child(mesh_fill_panel(s, n));
            }
            panel = panel
                .child(gradient(s, n))
                .child(blend(e, n))
                .child(
                    row()
                        .gap(4.)
                        .child(
                            compact_btn("fill-add-grad", "+ Gradient layer", Kind::Plain, true, |s| {
                                s.editor.edit(|node| {
                                    if node.fills.is_empty() {
                                        node.fills = node.effective_fills();
                                    }
                                    let c0 = if node.fill.is_empty() { "accent" } else { &node.fill }.to_owned();
                                    let c1 = if c0 == "accent" { "ink" } else { "accent" }.to_owned();
                                    node.fills.push(crate::scene::FillLayer {
                                        kind: crate::scene::FillKind::Gradient {
                                            ramp: crate::ramp::Ramp {
                                                radial: false,
                                                degrees: 135.0,
                                                stops: vec![
                                                    crate::ramp::Stop { offset: 0.0, color: c0 },
                                                    crate::ramp::Stop { offset: 1.0, color: c1 },
                                                ],
                                            },
                                        },
                                        opacity: 0.85,
                                        blend: crate::scene::ShaderBlend::Normal,
                                        visible: true,
                                    });
                                    node.sync_legacy_from_fills();
                                });
                            })
                            .grow(1.)
                            .flex_basis(0.),
                        )
                        .child(
                            compact_btn("fill-open-shader", "+ Shader", Kind::Plain, true, |s| {
                                s.editor.page.inspector_popover = 2;
                                s.editor.page.palette_open = false;
                            })
                            .grow(1.)
                            .flex_basis(0.),
                        )
                        .child(
                            el().key("fill-gen-agent")
                                .role("button")
                                .label("Ask agent for fill")
                                .focusable(true)
                                .grow(1.)
                                .flex_basis(0.)
                                .h(24.)
                                .px(6.)
                                .center()
                                .radius(5.)
                                .fill(c(RAISED))
                                .hover(c(HOVER))
                                .on_press(|s: &mut State, tx: &mut Tx| {
                                    s.editor.page.inspector_popover = 0;
                                    s.editor.page.palette_open = false;
                                    open_agent_with_prompt(
                                        s,
                                        tx,
                                        "Craft a custom fill, gradient, or shader stack for the selected layer: ",
                                    );
                                })
                                .child(label("Ask Agent", 11., 540., INK).truncate()),
                        ),
                );
        }
        2 => {
            panel = panel.child(finishes(s, n));
        }
        3 => {
            panel = panel.child(stroke_stack_panel(s, n));
        }
        4 => {
            panel = panel.child(effects_stack_panel(e, n));
        }
        5 => {
            if n.instance.is_none() && n.detached_from.is_none() {
                panel = panel.child(compact_btn(
                    "make-component",
                    "Create component  ·  ⌥⌘K",
                    Kind::Plain,
                    true,
                    |s| {
                        s.editor.page.inspector_popover = 0;
                        controls::create_component_action(s);
                    },
                ));
            }
            if !n.explore {
                panel = panel.child(compact_btn(
                    "frame-start-explore",
                    "Duplicate for Wild Exploration",
                    Kind::Plain,
                    true,
                    move |s| {
                        s.editor.page.inspector_popover = 0;
                        let mut next = s.editor.scene.clone();
                        match crate::branches::duplicate_frame_for_explore(&mut next, id) {
                            Ok(new_root) => {
                                let res = s.editor.commit_scene(next).map(|_| {
                                    s.editor.select_ids(vec![new_root]);
                                    "Duplicated frame for exploration · brand lint paused".into()
                                });
                                report(s, res);
                            }
                            Err(err) => report(s, Err(err)),
                        }
                    },
                ));
            }
            if n.gen_stack.is_none() {
                panel = panel.child(compact_btn(
                    "gen-enable-frame",
                    "Enable Image Gen Stack",
                    Kind::Plain,
                    true,
                    |s| {
                        s.editor.page.inspector_popover = 0;
                        s.editor.edit(|node| {
                            node.enable_gen_stack(crate::scene::GenProvider::OpenAi, "");
                        });
                    },
                ));
            }
            if !n.is_section() {
                panel = panel.child(compact_btn(
                    "frame-wrap-section",
                    "Wrap in Canvas Section",
                    Kind::Plain,
                    true,
                    |s| {
                        s.editor.page.inspector_popover = 0;
                        let sel = s.editor.selection();
                        let mut next = s.editor.scene.clone();
                        let res = crate::components::wrap_frames_in_section(&mut next, &sel, "Section")
                            .and_then(|sec_id| {
                                s.editor.commit_scene(next)?;
                                s.editor.select_ids(vec![sec_id]);
                                Ok("Grouped frames into Canvas Section".into())
                            });
                        report(s, res);
                    },
                ));
            }
        }
        _ => {}
    }
    Some(panel)
}

pub(super) fn show_section(name: &str) -> u16 {
    match name {
        "gradient" => GRADIENT,
        "finish" | "shader" => FINISH | GRP_EFFECTS,
        "effects" => GRP_EFFECTS,
        "layout" => LAYOUT,
        "arrange" => ARRANGE,
        "blend" => BLEND,
        "motion" | "prototype" => GRP_MOTION,
        "system" | "tokens" | "modes" | "taste" | "explore" | "swatches" => GRP_SYSTEM,
        "checks" | "lint" => GRP_CHECKS,
        _ => 0,
    }
}

/// Pairs the selected shaded layer's frame (S0) with an S1 keyframe one reflection loop later,
/// committed as a single undo step.
fn sweep_reflection_action(s: &mut State) {
    let Some(id) = s.editor.sel else {
        return;
    };
    if s.editor.is_locked(id) {
        return;
    }
    let mut next = s.editor.scene.clone();
    let res = crate::animation::sweep_reflection(&mut next, id).and_then(|s1| {
        let title = next.nodes[s1].label().to_owned();
        s.editor.commit_scene(next)?;
        Ok(format!("Reflection sweep keyed · export the transition to {title}"))
    });
    report(s, res);
}

fn mesh_swatch_color(pack: &crate::pack::StylePack, color: &str) -> rune::Color {
    let [r, g, b, _] = crate::mesh::resolve_rgba(color, &pack.palette);
    rune::Color::srgb_u8(r, g, b)
}

fn mesh_preset_label(name: &str) -> &'static str {
    match name {
        "liquid_glass" => "Liquid glass",
        "solarpunk_mist" => "Solarpunk mist",
        _ => "Synthwave",
    }
}

/// Fill popover section: mesh gradient presets, per-point recoloring and an off switch.
fn mesh_fill_panel(s: &State, n: &Node) -> El {
    let pack = s.pack();
    let mesh = n.active_mesh();
    let mut out = col().gap(4.).child(
        row()
            .center_y()
            .gap(4.)
            .child(label("Mesh gradient", 10.5, 520., DIM).grow(1.))
            .child(if mesh.is_some() {
                compact_btn("mesh-off", "Off", Kind::Plain, true, |s| {
                    s.editor.page.active_mesh_point = None;
                    s.editor.edit(|node| node.set_mesh(None));
                })
                .px(8.)
            } else {
                el()
            }),
    );
    let mut chips = row().gap(3.);
    for name in crate::mesh::PRESETS {
        let active = mesh.is_some_and(|m| crate::mesh::MeshGradient::preset(name).as_ref() == Some(m));
        chips = chips.child(
            compact_btn(
                format!("mesh-preset-{name}"),
                mesh_preset_label(name),
                if active { Kind::Selected } else { Kind::Plain },
                true,
                move |s| {
                    s.editor.page.active_mesh_point = None;
                    s.editor
                        .edit(|node| node.set_mesh(crate::mesh::MeshGradient::preset(name)));
                },
            )
            .grow(1.)
            .flex_basis(0.),
        );
    }
    out = out.child(chips);
    let Some(mesh) = mesh else {
        return out;
    };
    let picked = s.editor.page.active_mesh_point.filter(|&i| i < mesh.points.len());
    let mut grid = col().gap(3.);
    for r in 0..mesh.rows as usize {
        let mut line = row().gap(3.);
        for c_i in 0..mesh.cols as usize {
            let i = r * mesh.cols as usize + c_i;
            let pt = &mesh.points[i];
            let selected = picked == Some(i);
            line = line.child(
                el().key(format!("mesh-pt-{i}"))
                    .role("button")
                    .label(format!("Mesh point {} · {}", i + 1, pt.color))
                    .focusable(true)
                    .size(22., 22.)
                    .radius(4.)
                    .fill(mesh_swatch_color(pack, &pt.color))
                    .border(if selected { 2. } else { 1. }, c(if selected { 0xdceaff } else { 0x616978 }))
                    .on_press(move |s: &mut State| {
                        s.editor.page.active_mesh_point =
                            if s.editor.page.active_mesh_point == Some(i) { None } else { Some(i) };
                    }),
            );
        }
        grid = grid.child(line);
    }
    out = out.child(grid);
    if let Some(i) = picked {
        let roles = ["bg", "surface", "ink", "muted", "accent", "on_accent", "border", "danger"];
        let mut tokens = row().gap(3.);
        for role in roles {
            let Some(hex) = pack.palette.get(role) else {
                continue;
            };
            let active = mesh.points[i].color == role;
            tokens = tokens.child(
                el().key(format!("mesh-pt-{i}-{role}"))
                    .role("button")
                    .label(format!("Set mesh point {} to {role}", i + 1))
                    .focusable(true)
                    .size(18., 18.)
                    .radius(9.)
                    .fill(hexc(hex))
                    .border(if active { 2. } else { 1. }, c(if active { 0xdceaff } else { 0x616978 }))
                    .on_press(move |s: &mut State| {
                        s.editor.edit(|node| {
                            if let Some(mut m) = node.active_mesh().cloned()
                                && let Some(pt) = m.points.get_mut(i)
                            {
                                pt.color = role.to_owned();
                                node.set_mesh(Some(m));
                            }
                        });
                    }),
            );
        }
        out = out
            .child(label(format!("Point {} color", i + 1), 10., 500., DIM))
            .child(tokens);
    }
    out
}

#[cfg(test)]
mod proto_inspector_tests {
    use super::*;
    use serde_json::{Value, json};

    fn played(s: &State) -> &Scene {
        s.editor.page.proto_scene.as_ref().unwrap()
    }
    fn playing() -> (State, Id, Id, Id) {
        let dir = std::env::temp_dir().join(format!("atomic-proto-vars-{}", project::key()));
        let mut s = State::new(
            Document::new(&dir.join("style.json"), crate::pack::editorial_warm()),
            false,
        );
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        let mut scene = Scene::default();
        let mut second = Node::new("Frame", 600., 0.);
        second.uid = Some("screen-two".into());
        second.frame_title = Some("Done".into());
        scene.add(second);
        let mut first = Node::new("Frame", 0., 0.);
        first.uid = Some("screen-one".into());
        first.frame_title = Some("Review".into());
        let fa = scene.add(first);
        let mut button = Node::new("Rect", 20., 20.);
        button.parent = Some(fa);
        button.motion.push(
            serde_json::from_value(json!({
                "id": "accept",
                "trigger": "tap",
                "toggleVar": "terms",
                "setVars": { "plan": "pro" }
            }))
            .unwrap(),
        );
        let bid = scene.add(button);
        let mut badge = Node::new("Rect", 200., 20.);
        badge.parent = Some(fa);
        badge.proto_bind = Some(crate::scene::ProtoBinding {
            visible_when: Some("terms".into()),
            ..Default::default()
        });
        let badge_id = scene.add(badge);
        scene.proto_vars.insert("terms".into(), Value::Bool(false));
        scene.proto_vars.insert("plan".into(), Value::String("free".into()));
        s.editor.scene = scene;
        s.editor.sel = None;
        s.editor.extra.clear();
        start_prototype(&mut s);
        (s, fa, bid, badge_id)
    }

    #[test]
    fn tap_records_changed_vars_and_hotspots() {
        let (mut s, fa, bid, badge) = playing();
        assert_eq!(s.editor.page.proto_playing, Some(0));
        assert!(played(&s).nodes[badge].hidden);
        assert_eq!(proto_hotspot_count(played(&s), fa), 1);
        proto_tap(&mut s, bid);
        assert_eq!(s.editor.page.proto_vars["terms"], Value::Bool(true));
        assert_eq!(s.editor.page.proto_changed_vars, vec!["plan".to_owned(), "terms".to_owned()]);
        assert!(!played(&s).nodes[badge].hidden, "visibleWhen re-evaluated");
    }

    #[test]
    fn bool_toggle_flips_live_state_and_reset_restores_defaults() {
        let (mut s, _fa, _bid, badge) = playing();
        toggle_proto_var(&mut s, "terms");
        assert_eq!(s.editor.page.proto_vars["terms"], Value::Bool(true));
        assert_eq!(s.editor.page.proto_changed_vars, vec!["terms".to_owned()]);
        assert!(!played(&s).nodes[badge].hidden);
        toggle_proto_var(&mut s, "plan");
        assert_eq!(s.editor.page.proto_vars["plan"], Value::String("free".into()), "non-bool is read-only");
        toggle_proto_var(&mut s, "terms");
        assert!(played(&s).nodes[badge].hidden);

        toggle_proto_var(&mut s, "terms");
        step_prototype(&mut s, 1);
        assert_eq!(s.editor.page.proto_playing, Some(1));
        reset_prototype(&mut s);
        assert_eq!(s.editor.page.proto_playing, Some(0));
        assert_eq!(s.editor.page.proto_vars["terms"], Value::Bool(false));
        assert_eq!(s.editor.page.proto_vars["plan"], Value::String("free".into()));
        assert!(s.editor.page.proto_changed_vars.is_empty());
        assert!(played(&s).nodes[badge].hidden);
    }

    /// Screen one links to two (400 ms), and two links back with no duration of its own.
    fn linked() -> (State, [Id; 2], [Id; 2]) {
        let (mut s, first, forward, _) = playing();
        stop_prototype(&mut s);
        let second = s.editor.scene.find_by_uid("screen-two").unwrap();
        let link = |to: &str, ms: u32| {
            serde_json::from_value(json!({
                "id": to, "trigger": "tap", "targetFrameUid": to, "durationMs": ms
            }))
            .unwrap()
        };
        s.editor.scene.nodes[forward].motion = vec![link("screen-two", 400)];
        let mut back = Node::new("Rect", 620., 20.);
        back.parent = Some(second);
        back.motion.push(link("screen-one", 0));
        let back = s.editor.scene.add(back);
        s.editor.sel = None;
        s.editor.changed = false;
        s.shell.os_reduce_motion.set(false);
        s.shell.prefs.reduce_motion = false;
        start_prototype(&mut s);
        (s, [first, second], [forward, back])
    }
    fn slide(s: &State) -> Option<(Id, bool, f32)> {
        s.editor.page.proto_slide.as_ref().map(|p| (p.from, p.back, p.k))
    }

    #[test]
    fn links_slide_forward_and_back_for_their_own_time() {
        let (mut s, [first, second], [forward, back]) = linked();
        assert!(!tick_slide(&mut s, 1.), "nothing to draw before a tap");
        proto_tap(&mut s, forward);
        assert_eq!(s.editor.page.proto_playing, Some(1));
        assert_eq!(slide(&s), Some((first, false, 0.)));
        assert!(tick_slide(&mut s, 10.) && tick_slide(&mut s, 10.2));
        let k = slide(&s).unwrap().2;
        assert!(k > 0.8 && k < 1., "eased out at half time: {k}");
        assert!(tick_slide(&mut s, 10.39) && slide(&s).is_some());
        assert!(tick_slide(&mut s, 10.4), "the resting picture still has to be drawn");
        assert!(slide(&s).is_none() && !tick_slide(&mut s, 10.5));

        proto_tap(&mut s, back);
        assert_eq!(slide(&s), Some((second, true, 0.)));
        tick_slide(&mut s, 20.);
        tick_slide(&mut s, 20.23);
        assert!(slide(&s).is_some(), "240 ms when the link has none");
        tick_slide(&mut s, 20.241);
        assert!(slide(&s).is_none());
        // Back at the start, the same link goes forward again.
        proto_tap(&mut s, forward);
        assert_eq!(slide(&s), Some((first, false, 0.)));
        step_prototype(&mut s, -1);
        assert_eq!(slide(&s), Some((second, true, 0.)));
        step_prototype(&mut s, -1);
        assert!(slide(&s).is_none(), "already on the first screen");
    }

    #[test]
    fn a_tap_during_a_slide_finishes_it_and_counts() {
        let (mut s, [_, second], [forward, back]) = linked();
        proto_tap(&mut s, forward);
        tick_slide(&mut s, 1.);
        tick_slide(&mut s, 1.05);
        proto_tap(&mut s, back);
        assert_eq!(s.editor.page.proto_playing, Some(0));
        assert_eq!(slide(&s), Some((second, true, 0.)));
        proto_tap(&mut s, forward);
        assert_eq!(s.editor.page.proto_playing, Some(1));
    }

    #[test]
    fn state_changes_and_reduced_motion_do_not_slide() {
        let (mut s, _, button, _) = playing();
        proto_tap(&mut s, button);
        assert!(slide(&s).is_none());
        let (mut s, _, [forward, _]) = linked();
        s.shell.prefs.reduce_motion = true;
        proto_tap(&mut s, forward);
        assert_eq!(s.editor.page.proto_playing, Some(1));
        assert!(slide(&s).is_none());
        step_prototype(&mut s, -1);
        assert!(slide(&s).is_none());
    }

    #[test]
    fn playing_slides_never_edits_the_document() {
        let (mut s, _, [forward, back]) = linked();
        let before = s.editor.scene.clone();
        for id in [forward, back, forward] {
            proto_tap(&mut s, id);
            tick_slide(&mut s, 1.);
        }
        stop_prototype(&mut s);
        assert!(slide(&s).is_none() && s.editor.page.proto_trail.is_empty());
        assert_eq!(serde_json::to_string(&s.editor.scene).unwrap(), serde_json::to_string(&before).unwrap());
        assert!(!s.editor.changed && s.editor.undo.is_empty());
    }

    #[test]
    fn edits_made_while_playing_are_kept() {
        let (mut s, [_, second], [forward, _]) = linked();
        s.editor.sel = Some(forward);
        let x = s.editor.scene.nodes[forward].x;
        s.editor.edit(|n| n.x += 50.);
        assert_eq!(played(&s).nodes[forward].x, x, "the preview runs on its own copy");
        reset_prototype(&mut s);
        assert_eq!(played(&s).nodes[forward].x, x + 50., "Reset shows the edit");
        // A screen deleted from the design meanwhile is still in the copy.
        s.editor.scene.nodes.remove(second);
        s.editor.scene.order.retain(|&id| id != second);
        proto_tap(&mut s, forward);
        step_prototype(&mut s, 1);
        step_prototype(&mut s, 1);
        stop_prototype(&mut s);
        assert_eq!(s.editor.scene.nodes[forward].x, x + 50.);
        assert!(!s.editor.scene.nodes.contains_key(second));
        s.history(false);
        assert_eq!(s.editor.scene.nodes[forward].x, x, "one undo step, back to the real design");
    }

    #[test]
    fn saving_while_playing_writes_the_design_not_the_play_state() {
        let (mut s, _, button, badge) = playing();
        std::fs::create_dir_all(s.editor.file.parent().unwrap()).unwrap();
        let hidden = s.editor.scene.nodes[badge].hidden;
        assert_ne!(played(&s).nodes[badge].hidden, hidden, "play hides it");
        proto_tap(&mut s, button);
        toggle_proto_var(&mut s, "terms");
        project::save(&mut s).unwrap();
        let saved: Scene = serde_json::from_slice(&std::fs::read(&s.editor.file).unwrap()).unwrap();
        assert_eq!(saved.nodes[badge].hidden, hidden);
        assert_eq!(saved.proto_vars["terms"], Value::Bool(false));
    }

    #[test]
    fn switching_page_while_playing_ends_play_and_keeps_both_pages() {
        let (mut s, ..) = playing();
        std::fs::create_dir_all(s.editor.file.parent().unwrap()).unwrap();
        project::save(&mut s).unwrap();
        project::add_page(&mut s, "Second", crate::pages::PageKind::default()).unwrap();
        assert!(s.editor.page.proto_playing.is_none() && s.editor.page.proto_scene.is_none());
        let file = s.editor.file.clone();
        let shown = serde_json::to_string(&s.editor.scene).unwrap();
        stop_prototype(&mut s);
        assert_eq!(serde_json::to_string(&s.editor.scene).unwrap(), shown);
        s.editor.changed = true;
        project::save(&mut s).unwrap();
        let saved: Scene = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert!(saved.find_by_uid("screen-one").is_none(), "page A is not written over page B");
    }

    #[test]
    fn an_outside_save_while_playing_survives_stop() {
        let (mut s, _, button, _) = playing();
        std::fs::create_dir_all(s.editor.file.parent().unwrap()).unwrap();
        project::save(&mut s).unwrap();
        s.saved = Some(s.doc.pack.clone());
        s.editor.changed = false;
        let mut theirs = s.editor.scene.clone();
        theirs.nodes[button].x = 77.;
        std::fs::write(&s.editor.file, serde_json::to_vec_pretty(&theirs).unwrap()).unwrap();
        assert!(project::sync_from_disk(&mut s));
        proto_tap(&mut s, button);
        stop_prototype(&mut s);
        assert_eq!(s.editor.scene.nodes[button].x, 77.);
    }

    #[test]
    fn preview_tap_slides_on_the_frame_clock_and_then_rests() {
        let (mut s, _, _) = linked();
        s.shell.home.open = false;
        let mut app = crate::native_app(s).into_saved_state_runtime((1480., 1000.), rune::Env::new(true, 1.));
        let rt = app.runtime_mut();
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
        let (cx, cy) = rt.find("proto-preview-hit").unwrap();
        // The 440 wide screen is shown 336 wide, and its button is centred on (80, 80).
        let off = (80. - 220.) * 336. / 440.;
        rt.pointer_down(cx + off, cy + off);
        rt.pointer_up(cx + off, cy + off);
        rt.frame(1. / 60.); // the drag handler runs with the next frame
        assert_eq!(rt.state.editor.page.proto_playing, Some(1), "the button takes a tap");
        let mut seen = Vec::new();
        for _ in 0..60 {
            rt.frame(1. / 60.);
            match slide(&rt.state) {
                Some((_, _, k)) => {
                    assert!(rt.find("proto-slide-last").is_some() && rt.find("proto-slide-next").is_some());
                    seen.push(k);
                }
                None => break,
            }
        }
        assert!((20..=27).contains(&seen.len()), "about 400 ms of frames: {}", seen.len());
        assert!(seen.windows(2).all(|w| w[0] <= w[1]));
        rt.frame(1. / 60.);
        assert!(rt.find("proto-slide-last").is_none());
        let drawn = rt.state.shell.scheduler.metrics().animation_frames;
        for _ in 0..20 {
            rt.frame(1. / 60.);
        }
        assert_eq!(rt.state.shell.scheduler.metrics().animation_frames, drawn, "no redraw at rest");
    }
}

#[cfg(test)]
mod shader_panel_tests {
    use super::*;
    use crate::finish::Finish;
    use rune::{Env, Runtime};

    fn open_panel(n: Node) -> (State, Id) {
        let dir = std::env::temp_dir().join(format!("atomic-shader-panel-{}", project::key()));
        let mut s = State::new(
            Document::new(&dir.join("style.json"), crate::pack::editorial_warm()),
            false,
        );
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        let mut scene = Scene::default();
        let id = scene.add(n);
        s.editor.scene = scene;
        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.page.inspector_popover = 2;
        s.shell.home.open = false;
        (s, id)
    }
    fn frames(rt: &mut Runtime<State>) {
        for _ in 0..4 {
            rt.frame(1. / 60.);
        }
    }
    fn prism(speed: f32) -> Node {
        let mut n = Node::new("Rectangle", 0., 0.);
        n.set_finish(Finish::Prism);
        n.shimmer = true;
        n.shader_params.speed = speed;
        n
    }

    #[test]
    fn switch_is_one_undo_step_each_way() {
        let (s, id) = open_panel(prism(0.6));
        let mut app = crate::native_app(s).into_saved_state_runtime((1480., 1000.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        frames(rt);
        let before = rt.state.editor.scene.nodes[id].clone();
        rt.click("shader-switch");
        frames(rt);
        assert!(!rt.state.editor.scene.nodes[id].shaded());
        assert_eq!(rt.state.editor.undo.len(), 1);
        rt.click("shader-switch");
        frames(rt);
        let back = &rt.state.editor.scene.nodes[id];
        assert_eq!((back.finish, &back.shader_params, back.shimmer), (before.finish, &before.shader_params, true));
        rt.state.history(false);
        assert!(!rt.state.editor.scene.nodes[id].shaded());
        frames(rt);
        rt.click("shader-switch");
        frames(rt);
        assert_eq!(rt.state.editor.scene.nodes[id].shader_params, before.shader_params, "after undo too");
    }

    #[test]
    fn every_row_keeps_the_same_right_edge() {
        // Long values and names are what would push a row past the panel.
        let mut long = prism(3.);
        long.shader_params.phase = -4.;
        for n in [long, prism(0.)] {
            let (s, _) = open_panel(n);
            let mut app = crate::native_app(s).into_saved_state_runtime((1480., 1000.), Env::new(true, 1.));
            let rt = app.runtime_mut();
            for _ in 0..2 {
                frames(rt);
                let edge = rt.find("shader-strip").unwrap().0 + SHADER_W * 0.5;
                let switch = rt.find("shader-switch").unwrap().0 + 18.;
                assert!((switch - edge).abs() < 0.5, "switch ends at {switch}, preview at {edge}");
                rt.click("shader-switch");
            }
        }
    }

    #[test]
    fn dragging_motion_previews_live_and_makes_one_undo_step() {
        let (s, id) = open_panel(prism(1.));
        let mut app = crate::native_app(s).into_saved_state_runtime((1480., 1000.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        frames(rt);
        let (mid, y) = rt.find("shader-motion").unwrap();
        let x = |k: f32| mid + (SHADER_W - 12.) * (k - 0.5);
        let motion = |rt: &Runtime<State>| rt.state.editor.scene.nodes[id].shader_motion();
        rt.pointer_down(x(1.), y);
        for k in [0.9, 0.75, 0.6] {
            rt.pointer_move(x(k), y);
            frames(rt);
            assert!((motion(rt) - k).abs() < 0.011, "{k}: {}", motion(rt));
            assert!(rt.state.editor.undo.is_empty());
        }
        rt.pointer_up(x(0.6), y);
        frames(rt);
        assert_eq!(rt.state.editor.undo.len(), 1);
        assert!((motion(rt) - 0.6).abs() < 0.011);
        rt.state.history(false);
        assert_eq!(motion(rt), 1.);
    }

    #[test]
    fn motion_and_switch_keys_never_move_the_layer() {
        let (s, id) = open_panel(prism(0.5));
        let mut app = crate::native_app(s).into_saved_state_runtime((1480., 1000.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        frames(rt);
        let place = |rt: &Runtime<State>| {
            let n = &rt.state.editor.scene.nodes[id];
            (n.x, n.y)
        };
        let before = place(rt);
        let tap = |rt: &mut Runtime<State>, key: rune::Key| {
            rt.key(rune::KeyEvent { key, mods: rune::Mods::NONE });
            frames(rt);
        };
        rt.focus_by_role("slider", "Motion");
        frames(rt);
        tap(rt, rune::Key::Right);
        assert!((rt.state.editor.scene.nodes[id].shader_motion() - 0.51).abs() < 0.001);
        assert_eq!(place(rt), before);
        rt.focus_by_role("switch", "Shader · On");
        frames(rt);
        tap(rt, rune::Key::Text(" ".into()));
        assert!(!rt.state.editor.scene.nodes[id].shaded(), "Space uses the switch");
        assert_eq!(place(rt), before);
    }

    #[test]
    fn a_fast_shader_keeps_its_speed_until_the_thumb_moves() {
        let (s, id) = open_panel(prism(1.8));
        let mut app = crate::native_app(s).into_saved_state_runtime((1480., 1000.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        frames(rt);
        let (mid, y) = rt.find("shader-motion").unwrap();
        let at = (mid + SHADER_W * 0.5 - 6., y);
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        frames(rt);
        assert_eq!(rt.state.editor.scene.nodes[id].shader_motion(), 1.8);
        assert!(rt.state.editor.undo.is_empty());
    }

    #[test]
    fn a_still_shader_has_no_motion_controls() {
        let mut n = prism(1.);
        n.set_finish(Finish::Verdigris);
        n.shimmer = true;
        let (s, id) = open_panel(n);
        let mut app = crate::native_app(s).into_saved_state_runtime((1480., 1000.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        frames(rt);
        let before = rt.state.editor.scene.nodes[id].clone();
        let at = rt.find("shader-motion").unwrap();
        rt.pointer_down(at.0, at.1);
        rt.pointer_up(at.0, at.1);
        frames(rt);
        assert_eq!(rt.state.editor.scene.nodes[id], before);
        assert!(rt.find("sp-scrub-speed").is_none());
    }
}

#[cfg(all(test, unix))]
mod image_take_tests {
    use super::*;

    #[test]
    fn the_image_hook_runs_in_the_background_and_lands_on_its_own_layer() {
        let root = std::env::temp_dir().join(format!("atomic-hook-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([9, 8, 7, 255])).save(root.join("made.png")).unwrap();
        let mut s = State::new(crate::pack::Document::new(&root.join("style.json"), crate::pack::editorial_warm()), false);
        let id = s.editor.scene.add(crate::scene::Node::new("Square", 0., 0.));
        let other = s.editor.scene.add(crate::scene::Node::new("Circle", 200., 0.));
        let provider = crate::scene::GenProvider::OpenAi;
        // The hook can't finish until the test lets it, so a call that waited for it would never return.
        let gate = root.join("go");
        let hook = format!(
            "while [ ! -e '{}' ]; do sleep 0.05; done; cp '{}' \"$ATOMIC_GEN_OUT_PNG\"",
            gate.display(),
            root.join("made.png").display()
        );
        start_image_take(&mut s, id, root.clone(), &hook, "A poster".into(), provider, "");
        assert!(!poll_image_take(&mut s));
        start_image_take(&mut s, other, root.clone(), &hook, "Second".into(), provider, "");
        assert!(s.status.contains("already being made"), "{}", s.status);

        // Selecting something else meanwhile doesn't move the picture to that layer.
        s.editor.sel = Some(other);
        std::fs::write(&gate, "").unwrap();
        let started = std::time::Instant::now();
        while !poll_image_take(&mut s) {
            assert!(started.elapsed().as_secs() < 30, "the hook never finished");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let stack = s.editor.scene.nodes[id].gen_stack.as_ref().expect(&s.status);
        assert_eq!(stack.versions.len(), 1);
        assert!(root.join(&stack.versions[0].file).is_file());
        assert!(s.editor.scene.nodes[other].gen_stack.is_none());
        let _ = std::fs::remove_dir_all(root);
    }
}
