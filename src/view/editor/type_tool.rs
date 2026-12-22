//! Project typography lives in style.json. The saved outline lets every renderer draw the exact glyphs.
use super::*;
use crate::lettering::Text;
use controls::{Target, Tool};
use kurbo::Shape as _;
pub(super) struct Draft {
    pub(super) input: TextEdit,
    // Keep type edits in the draft so a single undo restores both text and style.
    style: Text,
    original: Option<(Id, Node)>,
    parent: Option<Id>,
    position: [f64; 2],
}

impl Draft {
    fn text(&self) -> Text {
        Text {
            content: self.input.text.replace("\r\n", "\n").replace('\r', "\n"),
            ..self.style.clone()
        }
    }
}

pub(super) fn capture(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    if s.editor.nav.typing.is_some() {
        if k.key == Key::Escape {
            commit_or_cancel(s, tx);
            return true;
        }
        if k.key == Key::Enter {
            if k.mods.cmd || k.mods.ctrl {
                commit_or_cancel(s, tx);
                return true;
            }
            if let Some(d) = s.editor.nav.typing.as_mut() {
                let len = d.input.text.len();
                let start = d.input.anchor.min(d.input.focus).min(len);
                let end = d.input.anchor.max(d.input.focus).min(len);
                d.input.text.replace_range(start..end, "\n");
                d.input.anchor = start + 1;
                d.input.focus = start + 1;
            }
            return true;
        }
    } else if k.key == Key::Enter
        && !k.mods.shift
        && !k.mods.cmd
        && !tx.text_focused()
        && !s.editor.ask
        && !s.editor.nav.help
        && s.editor.drag.is_none()
        && let Some(Target::Layer(id)) = s.editor.current()
        && s.editor.scene.nodes[id].text.is_some()
    {
        start(s, tx, Some(id), [0., 0.]);
        return true;
    }
    false
}
pub(super) fn start(s: &mut State, tx: &mut Tx, id: Option<Id>, at: [f64; 2]) {
    let e = &mut s.editor;
    if e.drag.is_some() {
        return;
    }
    let draft = if let Some(id) = id {
        let n = &e.scene.nodes[id];
        let Some(t) = &n.text else { return };
        if e.is_locked(id) {
            report(s, Err("This text is busy".into()));
            return;
        }
        let mut input = TextEdit::new(&t.content);
        input.anchor = 0;
        input.focus = input.text.len();
        Draft {
            style: Text { content: String::new(), ..t.clone() },
            input,
            original: Some((id, n.clone())),
            position: [n.x, n.y],
            parent: n.parent,
        }
    } else {
        let parent = e.scene.order.iter().rev().copied().find(|&id| {
            let n = &e.scene.nodes[id];
            n.is_frame() && n.path().contains((at[0], at[1]).into())
        });
        if parent.is_some_and(|p| e.is_locked(p)) {
            report(s, Err("This frame is busy".into()));
            return;
        }
        Draft {
            style: Text { role: "headline".into(), ..Text::default() },
            input: TextEdit::default(),
            original: None,
            parent,
            position: at,
        }
    };
    e.set_tool(Tool::Move);
    if let Some(id) = id {
        e.select_target(Some(Target::Layer(id)), false);
    }
    e.nav.typing = Some(draft);
    tx.focus("type-input", true);
}
pub(super) fn pointer(s: &mut State, d: &Drag, tx: &mut Tx) -> bool {
    let e = &s.editor;
    if e.nav.space || e.nav.help || e.ask {
        return false;
    }
    if e.nav.typing.is_some() {
        if d.phase == Phase::Down {
            commit_or_cancel(s, tx);
        }
        return true;
    }
    if d.phase != Phase::Down {
        return false;
    }
    let [x, y] = e.point(d.x, d.y);
    let tool = e.nav.tool == Tool::Text;
    if !tool && (d.clicks < 2 || !matches!(e.nav.tool, Tool::Move | Tool::Direct)) {
        return false;
    }
    let id = e
        .hit_at(x, y)
        .filter(|&id| e.scene.nodes[id].text.is_some());
    if tool {
        start(s, tx, id, [x, y]);
        return true;
    }
    if let Some(id) = id
        && e.current() == Some(Target::Layer(id))
    {
        start(s, tx, Some(id), [x, y]);
        return true;
    }
    false
}
fn build(s: &State) -> Result<(Scene, Id), String> {
    let e = &s.editor;
    let d = e.nav.typing.as_ref().ok_or("Choose the text tool")?;
    let text = d.text();
    let path = text.outline(s.pack())?;
    let mut scene = e.scene.clone();
    let id = if let Some((id, ref old)) = d.original {
        if scene.nodes.get(id) != Some(old) || e.is_locked(id) {
            return Err("This text changed. Reopen the layer before editing.".into());
        }
        id
    } else {
        if d.parent
            .is_some_and(|p| !scene.nodes.contains_key(p) || e.is_locked(p))
        {
            return Err("Choose an available frame".into());
        }
        let mut n = Node::new("Text", d.position[0], d.position[1]);
        n.fill = "ink".into();
        if let Some(parent) = d.parent {
            let bg = &scene.nodes[parent].fill;
            if bg == "ink" || bg == "accent" {
                n.fill = if bg == "accent" { "on_accent" } else { "bg" }.into();
            }
        }
        n.parent = d.parent;
        let mut name = "Text".to_string();
        let mut i = 2;
        while scene
            .nodes
            .values()
            .any(|n| n.parent == d.parent && n.label() == name)
        {
            name = format!("Text {i}");
            i += 1
        }
        n.name = name;
        scene.add(n)
    };
    let n = &mut scene.nodes[id];
    n.d = path;
    n.text = Some(text);
    Ok((scene, id))
}
fn commit_or_cancel(s: &mut State, tx: &mut Tx) {
    let Some(d) = s.editor.nav.typing.as_ref() else {
        return;
    };
    let edited = d.text();
    if edited.content.trim().is_empty() {
        s.editor.nav.typing = None;
        tx.blur();
        return;
    }
    if let Some((_, ref orig_node)) = d.original
        && let Some(ref orig_text) = orig_node.text
        && *orig_text == edited
    {
        s.editor.nav.typing = None;
        tx.blur();
        return;
    }
    submit(s, tx);
}
fn submit(s: &mut State, tx: &mut Tx) {
    let result = build(s).and_then(|(next, id)| {
        s.editor.commit_scene(next)?;
        s.editor.select_target(Some(Target::Layer(id)), false);
        s.editor.nav.typing = None;
        tx.blur();
        Ok("Text linked to the design system".into())
    });
    if result.is_err() {
        tx.focus("type-input", true);
    }
    report(s, result)
}
pub(super) fn preview(s: &State) -> Option<Scene> {
    if s.editor.nav.typing.as_ref()?.input.text.is_empty() {
        return None;
    }
    let (mut scene, _) = build(s).ok()?;
    s.editor.prepare_geometry(&mut scene).ok()?;
    Some(scene)
}
pub(super) fn overlay(stage: El, e: &Editor) -> El {
    let Some(d) = e.nav.typing.as_ref() else {
        return stage;
    };
    let [x, y] = d.position;
    let lines = d.input.text.split('\n').count().max(1) as f32;
    let (base_w, base_h) = if let Some((_, ref n)) = d.original {
        let b = n.bounds();
        ((b.width() as f32 * e.z).max(160.), (b.height() as f32 * e.z).max(32.))
    } else {
        (220., 36.)
    };
    let area_width = d.style.overrides.as_ref()
        .filter(|o| o.box_mode != crate::lettering::TextBoxMode::AutoWidth)
        .and_then(|o| o.max_width).map(|w| w * e.z + 12.);
    let box_w = area_width.unwrap_or(base_w).clamp(160., (e.viewport[0] - 24.).max(160.));
    let box_h = base_h.max(lines * 24. + 14.).min((e.viewport[1] - 24.).max(36.));
    let sx = (e.pan[0] + x as f32 * e.z - 6.).clamp(8., (e.viewport[0] - box_w - 8.).max(8.));
    let sy = (e.pan[1] + y as f32 * e.z - 4.).clamp(8., (e.viewport[1] - box_h - 8.).max(8.));
    stage.child(
        rune::text_input(&d.input, TextStyle::new(15., 475.))
            .key("type-input")
            .label("Layer text")
            .placeholder("Type here", c(DIM))
            .absolute(sx, sy)
            .w(box_w)
            .h(box_h)
            .px(6.)
            .py(4.)
            .fill(c(BG).alpha(0.28))
            .radius(4.)
            .color(c(INK))
            .border(1., c(BLUE).alpha(0.8))
            .on_edit_opt(|s: &mut State| s.editor.nav.typing.as_mut().map(|d| &mut d.input)),
    )
}
pub(super) fn set_align(s: &mut State, align: crate::lettering::TextAlign) -> Result<String, String> {
    mutate_text(s, |t, _| {
        let mut o = t.overrides_or_default();
        o.align = align;
        t.set_overrides(o);
    })?;
    let label = match align {
        crate::lettering::TextAlign::Left => "Align left",
        crate::lettering::TextAlign::Center => "Align center",
        crate::lettering::TextAlign::Right => "Align right",
        crate::lettering::TextAlign::Justify => "Justify text",
    };
    Ok(label.into())
}
pub(super) fn nudge_font_size(s: &mut State, delta_px: f32) -> Result<String, String> {
    mutate_text(s, |t, pack| {
        let mut o = t.overrides_or_default();
        let cur = o
            .size_px
            .unwrap_or_else(|| {
                pack.typography
                    .role(&t.role)
                    .and_then(|r| r.size_px.as_f64())
                    .unwrap_or(16.0) as f32
            });
        o.size_px = Some((cur + delta_px).clamp(6.0, 2048.0));
        o.detached = true;
        t.set_overrides(o);
    })?;
    Ok(if delta_px > 0.0 {
        format!("Font size +{delta_px:.0}px")
    } else {
        format!("Font size {delta_px:.0}px")
    })
}
fn change_role(s: &mut State, role: &'static str) -> Result<(), String> {
    mutate_text(s, |text, _| {
        text.role = role.into();
        text.family = None;
        if let Some(ov) = &mut text.overrides {
            ov.detached = false;
            ov.size_px = None;
            ov.weight = None;
            ov.line_height = None;
            ov.letter_spacing = None;
            if ov.is_default() {
                text.overrides = None;
            }
        }
    })
}

fn mutate_text(s: &mut State, op: impl Fn(&mut Text, &StylePack)) -> Result<(), String> {
    if let Some(d) = &mut s.editor.nav.typing {
        op(&mut d.style, &s.doc.pack);
        return Ok(());
    }
    let e = &mut s.editor;
    let ids = e.selection();
    e.editable(&ids)?;
    let pack = s.doc.pack.clone();
    let mut next = e.scene.clone();
    for id in ids {
        let n = &mut next.nodes[id];
        let text = n.text.as_mut().ok_or("Select text layers")?;
        op(text, &pack);
        n.d = text.outline(&pack)?;
    }
    e.commit_scene(next)?;
    Ok(())
}

fn role_display_name(role: &str) -> String {
    let mut chars = role.replace('_', " ").chars().collect::<Vec<_>>();
    if let Some(first) = chars.first_mut() {
        *first = first.to_ascii_uppercase();
    }
    chars.into_iter().collect()
}

fn save_custom_as_style(s: &mut State) {
    let Some(id) = s.editor.sel else { return };
    let Some(t) = s.editor.scene.nodes.get(id).and_then(|n| n.text.clone()) else {
        return;
    };
    let ov = t.overrides_or_default();
    let role_name = t.role.clone();
    let mut next_pack = s.doc.pack.clone();
    let Some(tr) = next_pack.typography.role_mut(&role_name) else {
        report(s, Err(format!("Unknown text style '{role_name}'")));
        return;
    };
    if let Some(fam) = &t.family {
        tr.family = fam.clone();
    }
    if let Some(sz) = ov.size_px
        && let Some(n) = serde_json::Number::from_f64(f64::from(sz).round())
    {
        tr.size_px = n;
    }
    if let Some(w) = ov.weight
        && let Some(n) = serde_json::Number::from_f64(f64::from(w).round())
    {
        tr.weight = n;
    }
    if let Some(lh) = ov.line_height
        && let Some(n) = serde_json::Number::from_f64((f64::from(lh) * 100.0).round() / 100.0)
    {
        tr.line_height = n;
    }
    if let Some(ls) = ov.letter_spacing
        && let Some(n) = serde_json::Number::from_f64((f64::from(ls) * 1000.0).round() / 1000.0)
    {
        tr.tracking = n;
    }
    let old_pack = std::mem::replace(&mut s.doc.pack, next_pack);
    s.editor.remember(editor::Change::Tokens(Box::new(old_pack)));
    // Rebind the current text layer cleanly to the updated style role.
    let _ = mutate_text(s, |text, _| {
        text.family = None;
        let mut clean = text.overrides_or_default();
        clean.detached = false;
        clean.size_px = None;
        clean.weight = None;
        clean.line_height = None;
        clean.letter_spacing = None;
        text.set_overrides(clean);
    });
    if let Ok(Some(rebound_scene)) = rebound(&s.editor, &s.doc.pack) {
        let _ = s.editor.commit_scene(rebound_scene);
    }
    report(
        s,
        Ok(format!(
            "Saved {} style to style.json",
            role_display_name(&role_name)
        )),
    );
}

pub(super) fn panel(s: &State) -> El {
    use crate::lettering::{
        BUNDLED_FAMILIES, TextAlign, TextBoxMode, TextCase, TextDecoration, TextVAlign,
    };
    let e = &s.editor;
    let pack = s.pack();
    let draft = e.nav.typing.as_ref();
    let sel_text = draft.map(|d| &d.style)
        .or_else(|| e.sel.and_then(|id| e.scene.nodes.get(id)?.text.as_ref()));
    let current = sel_text.map_or("body", |t| t.role.as_str());
    let bound = sel_text.is_none_or(Text::is_bound);
    let ov = sel_text.map(Text::overrides_or_default).unwrap_or_default();
    let role_spec = pack.typography.role(current);
    let fam = sel_text
        .and_then(|t| t.family.as_deref())
        .or_else(|| role_spec.map(|r| r.family.as_str()))
        .unwrap_or("DM Sans")
        .to_owned();
    let size_px = ov
        .size_px
        .unwrap_or_else(|| role_spec.map_or(16.0, |r| crate::pack::num(&r.size_px) as f32));
    let weight = ov
        .weight
        .unwrap_or_else(|| role_spec.map_or(400.0, |r| crate::pack::num(&r.weight) as f32));
    let line_height = ov
        .line_height
        .unwrap_or_else(|| role_spec.map_or(1.4, |r| crate::pack::num(&r.line_height) as f32));
    let letter_spacing = ov
        .letter_spacing
        .unwrap_or_else(|| role_spec.map_or(0.0, |r| crate::pack::num(&r.tracking) as f32));

    let styles_open = e.page.type_styles_open;
    let details_tab = e.page.type_details_tab;

    let mut p = col().gap(6.).child(
        row()
            .center_y()
            .gap(4.)
            .child(heading("Typography").grow(1.))
            .child(chrome::tip(
                el().key("type-styles-toggle")
                    .role("button")
                    .label("Text styles")
                    .focusable(true)
                    .size(26., 24.)
                    .center()
                    .radius(5.)
                    .fill(c(if styles_open { 0x2c415f } else { RAISED }))
                    .hover(c(HOVER))
                    .on_press(|s: &mut State| {
                        s.editor.page.type_styles_open = !s.editor.page.type_styles_open;
                        if s.editor.page.type_styles_open {
                            s.editor.page.type_details_tab = None;
                        }
                    })
                    .child(chrome::glyph_sized(
                        chrome::SWATCHES,
                        if styles_open { 0xdceaff } else { INK },
                        14.,
                    )),
                "type-styles-toggle",
                "Text styles",
            ))
            .child(chrome::tip(
                el().key("type-details-toggle")
                    .role("button")
                    .label("Type settings")
                    .focusable(true)
                    .size(26., 24.)
                    .center()
                    .radius(5.)
                    .fill(c(if details_tab.is_some() { 0x2c415f } else { RAISED }))
                    .hover(c(HOVER))
                    .on_press(|s: &mut State| {
                        s.editor.page.type_details_tab = if s.editor.page.type_details_tab.is_some()
                        {
                            None
                        } else {
                            Some(0)
                        };
                        if s.editor.page.type_details_tab.is_some() {
                            s.editor.page.type_styles_open = false;
                        }
                    })
                    .child(chrome::glyph_sized(
                        chrome::SLIDERS,
                        if details_tab.is_some() { 0xdceaff } else { INK },
                        14.,
                    )),
                "type-details-toggle",
                "Type settings",
            )),
    );

    if bound {
        let lh_pct = (line_height * 100.0).round() as i32;
        let pill_text = format!(
            "Ag {} · {:.0}/{}",
            role_display_name(current),
            size_px,
            lh_pct
        );
        p = p.child(
            row()
                .gap(4.)
                .center_y()
                .child(
                    row()
                        .key("type-bound-pill")
                        .role("button")
                        .label("Choose text style")
                        .focusable(true)
                        .grow(1.)
                        .min_w(0.)
                        .h(30.)
                        .px(8.)
                        .gap(6.)
                        .center_y()
                        .radius(6.)
                        .fill(c(RAISED))
                        .hover(c(HOVER))
                        .border(1., c(EDGE))
                        .on_press(|s: &mut State| {
                            s.editor.page.type_styles_open = !s.editor.page.type_styles_open;
                        })
                        .child(label(pill_text, 12.5, 560., INK).truncate()),
                )
                .child(
                    action("type-detach", "Unlink", move |s| {
                        if let Err(err) = mutate_text(s, |text, pack| {
                            let mut next_ov = text.overrides_or_default();
                            next_ov.detached = true;
                            if let Some(tr) = pack.typography.role(&text.role) {
                                next_ov.size_px.get_or_insert(crate::pack::num(&tr.size_px) as f32);
                                next_ov.weight.get_or_insert(crate::pack::num(&tr.weight) as f32);
                                next_ov
                                    .line_height
                                    .get_or_insert(crate::pack::num(&tr.line_height) as f32);
                                next_ov
                                    .letter_spacing
                                    .get_or_insert(crate::pack::num(&tr.tracking) as f32);
                            }
                            text.set_overrides(next_ov);
                        }) {
                            report(s, Err(err));
                        } else {
                            report(s, Ok("Detached text style · customize freely".into()));
                        }
                    })
                    .h(30.)
                    .px(7.),
                ),
        );
    } else {
        // Detached / Custom typography state (Figma-grade 2-col layout + Save as Style).
        let fam_cycle = fam.clone();
        p = p
            .child(
                row()
                    .gap(4.)
                    .center_y()
                    .child(
                        button(
                            "type-family-cycle",
                            &format!("T  {fam}"),
                            Kind::Plain,
                            true,
                            move |s| {
                                let idx = BUNDLED_FAMILIES
                                    .iter()
                                    .position(|f| *f == fam_cycle.as_str())
                                    .map(|i| (i + 1) % BUNDLED_FAMILIES.len())
                                    .unwrap_or(0);
                                let next_fam = BUNDLED_FAMILIES[idx].to_owned();
                                if let Err(err) = mutate_text(s, |text, _| {
                                    text.family = Some(next_fam.clone());
                                    let mut next_ov = text.overrides_or_default();
                                    next_ov.detached = true;
                                    text.set_overrides(next_ov);
                                }) {
                                    report(s, Err(err));
                                }
                            },
                        )
                        .grow(1.)
                        .h(28.)
                        .px(8.),
                    )
                    .child(
                        action("type-rebind", "Link", |s| {
                            if let Err(err) = mutate_text(s, |text, _| {
                                text.family = None;
                                let mut next_ov = text.overrides_or_default();
                                next_ov.detached = false;
                                next_ov.size_px = None;
                                next_ov.weight = None;
                                next_ov.line_height = None;
                                next_ov.letter_spacing = None;
                                text.set_overrides(next_ov);
                            }) {
                                report(s, Err(err));
                            } else {
                                report(s, Ok("Re-linked to project text style".into()));
                            }
                        })
                        .h(28.)
                        .px(7.),
                    ),
            )
            // Weight | Size 2-column row
            .child(
                row()
                    .gap(4.)
                    .center_y()
                    .child(
                        row()
                            .grow(1.)
                            .flex_basis(0.)
                            .h(26.)
                            .px(4.)
                            .gap(2.)
                            .center_y()
                            .radius(5.)
                            .fill(c(RAISED))
                            .child(
                                action("type-w-dec", "−", move |s| {
                                    let w = (weight - 100.0).clamp(100.0, 900.0);
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.detached = true;
                                        o.weight = Some(w);
                                        t.set_overrides(o);
                                    });
                                })
                                .w(20.)
                                .h(20.)
                                .px(0.),
                            )
                            .child(
                                mono(format!("{:.0}", weight), 11., INK)
                                    .grow(1.)
                                    .center(),
                            )
                            .child(
                                action("type-w-inc", "+", move |s| {
                                    let w = (weight + 100.0).clamp(100.0, 900.0);
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.detached = true;
                                        o.weight = Some(w);
                                        t.set_overrides(o);
                                    });
                                })
                                .w(20.)
                                .h(20.)
                                .px(0.),
                            ),
                    )
                    .child(
                        row()
                            .grow(1.)
                            .flex_basis(0.)
                            .h(26.)
                            .px(4.)
                            .gap(2.)
                            .center_y()
                            .radius(5.)
                            .fill(c(RAISED))
                            .child(
                                action("type-sz-dec", "−", move |s| {
                                    if let Err(err) = nudge_font_size(s, -2.) {
                                        report(s, Err(err));
                                    }
                                })
                                .w(20.)
                                .h(20.)
                                .px(0.),
                            )
                            .child(
                                mono(format!("{:.0}px", size_px), 11., INK)
                                    .grow(1.)
                                    .center(),
                            )
                            .child(
                                action("type-sz-inc", "+", move |s| {
                                    if let Err(err) = nudge_font_size(s, 2.) {
                                        report(s, Err(err));
                                    }
                                })
                                .w(20.)
                                .h(20.)
                                .px(0.),
                            ),
                    ),
            )
            // Line height % | Tracking % 2-column row
            .child(
                row()
                    .gap(4.)
                    .center_y()
                    .child(
                        row()
                            .grow(1.)
                            .flex_basis(0.)
                            .h(26.)
                            .px(4.)
                            .gap(2.)
                            .center_y()
                            .radius(5.)
                            .fill(c(RAISED))
                            .child(
                                action("type-lh-dec", "−", move |s| {
                                    let lh = (line_height - 0.05).clamp(0.85, 2.5);
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.detached = true;
                                        o.line_height = Some(lh);
                                        t.set_overrides(o);
                                    });
                                })
                                .w(20.)
                                .h(20.)
                                .px(0.),
                            )
                            .child(
                                mono(format!("{:.0}%", line_height * 100.0), 11., INK)
                                    .grow(1.)
                                    .center(),
                            )
                            .child(
                                action("type-lh-inc", "+", move |s| {
                                    let lh = (line_height + 0.05).clamp(0.85, 2.5);
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.detached = true;
                                        o.line_height = Some(lh);
                                        t.set_overrides(o);
                                    });
                                })
                                .w(20.)
                                .h(20.)
                                .px(0.),
                            ),
                    )
                    .child(
                        row()
                            .grow(1.)
                            .flex_basis(0.)
                            .h(26.)
                            .px(4.)
                            .gap(2.)
                            .center_y()
                            .radius(5.)
                            .fill(c(RAISED))
                            .child(
                                action("type-ls-dec", "−", move |s| {
                                    let ls = (letter_spacing - 0.01).clamp(-0.1, 0.4);
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.detached = true;
                                        o.letter_spacing = Some(ls);
                                        t.set_overrides(o);
                                    });
                                })
                                .w(20.)
                                .h(20.)
                                .px(0.),
                            )
                            .child(
                                mono(format!("{:.0}%", letter_spacing * 100.0), 11., INK)
                                    .grow(1.)
                                    .center(),
                            )
                            .child(
                                action("type-ls-inc", "+", move |s| {
                                    let ls = (letter_spacing + 0.01).clamp(-0.1, 0.4);
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.detached = true;
                                        o.letter_spacing = Some(ls);
                                        t.set_overrides(o);
                                    });
                                })
                                .w(20.)
                                .h(20.)
                                .px(0.),
                            ),
                    ),
            )
            // Box mode row (Auto W | Auto H | Fixed)
            .child(
                row()
                    .gap(4.)
                    .children(
                        [
                            ("type-box-aw", "Auto W", TextBoxMode::AutoWidth),
                            ("type-box-ah", "Auto H", TextBoxMode::AutoHeight),
                            ("type-box-fx", "Fixed", TextBoxMode::Fixed),
                        ]
                        .into_iter()
                        .map(|(k, lbl, mode)| {
                            compact_btn(
                                k,
                                lbl,
                                if ov.box_mode == mode {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                move |s| {
                                    let cur_w = s.editor.nav.typing.as_ref()
                                        .map_or(s.editor.sel, |d| d.original.as_ref().map(|(id, _)| *id))
                                        .and_then(|id| s.editor.scene.nodes.get(id))
                                        .map(|n| n.bounds().width() as f32)
                                        .unwrap_or(240.0)
                                        .max(60.0);
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.detached = true;
                                        o.box_mode = mode;
                                        if mode != TextBoxMode::AutoWidth && o.max_width.is_none() {
                                            o.max_width = Some(cur_w);
                                        }
                                        t.set_overrides(o);
                                    });
                                },
                            )
                            .grow(1.)
                            .flex_basis(0.)
                        }),
                    ),
            );
        if draft.is_none() {
            p = p.child(
                compact_btn(
                    "type-save-style",
                    &format!("Update {} style", role_display_name(current)),
                    Kind::Plain,
                    true,
                    save_custom_as_style,
                ),
            );
        }
    }

    // Horizontal & Vertical Alignment bar using crisp SVG glyphs + tooltips
    let align_bar = row()
        .gap(3.)
        .children(
            [
                ("type-al-l", "Align left  ·  ⌥⌘L", chrome::LEFT, TextAlign::Left),
                ("type-al-c", "Align center  ·  ⌥⌘T", chrome::MIDDLE, TextAlign::Center),
                ("type-al-r", "Align right  ·  ⌥⌘R", chrome::RIGHT, TextAlign::Right),
                ("type-al-j", "Justify  ·  ⌥⌘J", chrome::JUSTIFY, TextAlign::Justify),
            ]
            .into_iter()
            .map(|(k, tip_lbl, svg, al)| {
                let on = ov.align == al;
                chrome::tip(
                    el().key(k)
                        .role("button")
                        .label(tip_lbl)
                        .focusable(true)
                        .grow(1.)
                        .flex_basis(0.)
                        .h(24.)
                        .center()
                        .radius(5.)
                        .fill(c(if on { 0x2c415f } else { RAISED }))
                        .hover(c(HOVER))
                        .on_press(move |s: &mut State| {
                            let _ = mutate_text(s, |t, _| {
                                let mut o = t.overrides_or_default();
                                o.align = al;
                                t.set_overrides(o);
                            });
                        })
                        .child(chrome::glyph_sized(svg, if on { 0xdceaff } else { INK }, 13.)),
                    k,
                    tip_lbl,
                )
            }),
        )
        .children(
            [
                ("type-va-t", "Align top", chrome::TOP, TextVAlign::Top),
                ("type-va-m", "Align middle", chrome::CENTER, TextVAlign::Middle),
                ("type-va-b", "Align bottom", chrome::BOTTOM, TextVAlign::Bottom),
            ]
            .into_iter()
            .map(|(k, tip_lbl, svg, va)| {
                let on = ov.valign == va;
                chrome::tip(
                    el().key(k)
                        .role("button")
                        .label(tip_lbl)
                        .focusable(true)
                        .grow(1.)
                        .flex_basis(0.)
                        .h(24.)
                        .center()
                        .radius(5.)
                        .fill(c(if on { 0x2c415f } else { RAISED }))
                        .hover(c(HOVER))
                        .on_press(move |s: &mut State| {
                            let _ = mutate_text(s, |t, _| {
                                let mut o = t.overrides_or_default();
                                o.valign = va;
                                t.set_overrides(o);
                            });
                        })
                        .child(chrome::glyph_sized(svg, if on { 0xdceaff } else { INK }, 13.)),
                    k,
                    tip_lbl,
                )
            }),
        );
    p = p.child(align_bar);

    // Searchable Text Styles Popover card
    if styles_open && draft.is_some() {
        // Avoid opening a second text input while the canvas caret is active.
        for pair in REQUIRED_TYPE_ROLES.chunks(2) {
            let mut line = row().gap(4.);
            for &role in pair {
                line = line.child(
                    button(
                        format!("type-{role}"),
                        &role_display_name(role),
                        if role == current {
                            Kind::Selected
                        } else {
                            Kind::Plain
                        },
                        true,
                        move |s| {
                            if let Err(err) = change_role(s, role) {
                                report(s, Err(err))
                            }
                        },
                    )
                    .px(3.)
                    .grow(1.)
                    .flex_basis(0.)
                    .h(28.),
                );
            }
            p = p.child(line);
        }
    } else if styles_open {
        let q = e.page.type_styles_query.text.trim().to_ascii_lowercase();
        let mut picker = col()
            .gap(4.)
            .px(8.)
            .py(8.)
            .radius(8.)
            .fill(c(0x161b22))
            .border(1., c(EDGE))
            .child(
                row()
                    .center_y()
                    .gap(4.)
                    .child(label("Text styles", 12., 620., INK).grow(1.))
                    .child(
                        action("type-styles-sys", "System", |s| {
                            s.editor.category = 1;
                            workspace::switch(s, workspace::Tab::System);
                        })
                        .h(22.)
                        .px(6.),
                    )
                    .child(
                        action("type-styles-close", "×", |s| {
                            s.editor.page.type_styles_open = false;
                        })
                        .w(22.)
                        .h(22.)
                        .px(0.),
                    ),
            )
            .child(
                rune::text_input(&e.page.type_styles_query, TextStyle::new(12., 480.))
                    .key("type-styles-search")
                    .label("Search text styles")
                    .single_line()
                    .placeholder("Search styles…", c(DIM))
                    .w_full()
                    .h(26.)
                    .px(7.)
                    .py(4.)
                    .radius(5.)
                    .fill(c(RAISED))
                    .color(c(INK))
                    .on_edit(|s: &mut State| &mut s.editor.page.type_styles_query),
            );
        for role in REQUIRED_TYPE_ROLES {
            let pretty = role_display_name(role);
            if !q.is_empty() && !pretty.to_ascii_lowercase().contains(&q) && !role.contains(&q) {
                continue;
            }
            let meta = pack.typography.role(role).map_or_else(String::new, |r| {
                format!(
                    "{}/{}",
                    r.size_px,
                    (crate::pack::num(&r.line_height) * 100.0).round() as i32
                )
            });
            let active = role == current && bound;
            picker = picker.child(
                row()
                    .key(format!("type-{role}"))
                    .role("button")
                    .label(&pretty)
                    .focusable(true)
                    .h(28.)
                    .px(7.)
                    .gap(6.)
                    .center_y()
                    .radius(5.)
                    .fill(c(if active { 0x283c58 } else { PANEL }))
                    .hover(c(HOVER))
                    .on_press(move |s: &mut State| {
                        if let Err(err) = change_role(s, role) {
                            report(s, Err(err));
                        } else {
                            s.editor.page.type_styles_open = false;
                        }
                    })
                    .child(mono("Ag", 11.5, DIM))
                    .child(label(pretty, 12.5, 560., INK).grow(1.).truncate())
                    .child(mono(meta, 11., DIM)),
            );
        }
        p = p.child(picker);
    }

    // Type Details Popover card (Basics | Variable)
    if let Some(tab) = details_tab {
        let mut card = col()
            .gap(6.)
            .px(8.)
            .py(8.)
            .radius(8.)
            .fill(c(0x161b22))
            .border(1., c(EDGE))
            .child(
                row()
                    .gap(4.)
                    .center_y()
                    .child(
                        button(
                            "type-det-basics",
                            "Basics",
                            if tab == 0 { Kind::Selected } else { Kind::Plain },
                            true,
                            |s| s.editor.page.type_details_tab = Some(0),
                        )
                        .grow(1.)
                        .h(24.)
                        .px(6.),
                    )
                    .child(
                        button(
                            "type-det-variable",
                            "Variable",
                            if tab == 1 { Kind::Selected } else { Kind::Plain },
                            true,
                            |s| s.editor.page.type_details_tab = Some(1),
                        )
                        .grow(1.)
                        .h(24.)
                        .px(6.),
                    )
                    .child(
                        action("type-det-close", "×", |s| {
                            s.editor.page.type_details_tab = None;
                        })
                        .w(22.)
                        .h(24.)
                        .px(0.),
                    ),
            );
        if tab == 0 {
            card = card
                .child(label("Decoration", 11., 560., DIM))
                .child(
                    row().gap(4.).children(
                        [
                            ("type-dec-none", "—", TextDecoration::None),
                            ("type-dec-u", "U", TextDecoration::Underline),
                            ("type-dec-s", "S", TextDecoration::Strike),
                        ]
                        .into_iter()
                        .map(|(k, lbl, dec)| {
                            button(
                                k,
                                lbl,
                                if ov.decoration == dec {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                move |s| {
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.decoration = dec;
                                        t.set_overrides(o);
                                    });
                                },
                            )
                            .grow(1.)
                            .flex_basis(0.)
                            .h(24.)
                            .px(4.)
                        }),
                    ),
                )
                .child(label("Case", 11., 560., DIM))
                .child(
                    row().gap(4.).children(
                        [
                            ("type-case-none", "—", TextCase::None),
                            ("type-case-up", "AG", TextCase::Upper),
                            ("type-case-lo", "ag", TextCase::Lower),
                            ("type-case-ti", "Ag", TextCase::Title),
                        ]
                        .into_iter()
                        .map(|(k, lbl, tc)| {
                            button(
                                k,
                                lbl,
                                if ov.case == tc {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                move |s| {
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.case = tc;
                                        t.set_overrides(o);
                                    });
                                },
                            )
                            .grow(1.)
                            .flex_basis(0.)
                            .h(24.)
                            .px(3.)
                        }),
                    ),
                )
                .child(
                    row()
                        .gap(4.)
                        .child(
                            button(
                                "type-justify",
                                "Justify",
                                if ov.align == TextAlign::Justify {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                |s| {
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.align = if o.align == TextAlign::Justify {
                                            TextAlign::Left
                                        } else {
                                            TextAlign::Justify
                                        };
                                        t.set_overrides(o);
                                    });
                                },
                            )
                            .grow(1.)
                            .h(24.)
                            .px(4.),
                        )
                        .child(
                            button(
                                "type-vtrim",
                                "Cap trim",
                                if ov.vertical_trim {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                |s| {
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.vertical_trim = !o.vertical_trim;
                                        t.set_overrides(o);
                                    });
                                },
                            )
                            .grow(1.)
                            .h(24.)
                            .px(4.),
                        )
                        .child(
                            button(
                                "type-trunc",
                                "A…",
                                if ov.truncate {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                |s| {
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.truncate = !o.truncate;
                                        t.set_overrides(o);
                                    });
                                },
                            )
                            .w(36.)
                            .h(24.)
                            .px(4.),
                        ),
                );
        } else {
            // Variable font axes tab (Weight 100..900 + Optical size)
            let opsz = ov.optical_size.unwrap_or(size_px);
            card = card
                .child(
                    row()
                        .center_y()
                        .child(label("Weight", 11., 560., DIM).grow(1.))
                        .child(mono(format!("{:.0}", weight), 11., INK)),
                )
                .child(
                    row().gap(3.).children([300u32, 400, 500, 600, 700, 800].into_iter().map(
                        |w| {
                            button(
                                format!("type-var-w-{w}"),
                                &format!("{w}"),
                                if (weight - w as f32).abs() < 25.0 {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                move |s| {
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.detached = true;
                                        o.weight = Some(w as f32);
                                        t.set_overrides(o);
                                    });
                                },
                            )
                            .grow(1.)
                            .flex_basis(0.)
                            .h(22.)
                            .px(2.)
                        },
                    )),
                )
                .child(
                    row()
                        .center_y()
                        .gap(4.)
                        .child(label("Optical size", 11., 560., DIM).grow(1.))
                        .child(
                            button(
                                "type-auto-opsz",
                                if ov.auto_optical { "Auto" } else { "Manual" },
                                if ov.auto_optical {
                                    Kind::Selected
                                } else {
                                    Kind::Plain
                                },
                                true,
                                move |s| {
                                    let _ = mutate_text(s, |t, _| {
                                        let mut o = t.overrides_or_default();
                                        o.auto_optical = !o.auto_optical;
                                        if !o.auto_optical && o.optical_size.is_none() {
                                            o.optical_size = Some(size_px);
                                        }
                                        t.set_overrides(o);
                                    });
                                },
                            )
                            .h(22.)
                            .px(7.),
                        ),
                );
            if !ov.auto_optical {
                card = card.child(
                    row()
                        .gap(4.)
                        .center_y()
                        .child(
                            action("type-opsz-dec", "−", move |s| {
                                let next_o = (opsz - 2.0).clamp(6.0, 144.0);
                                let _ = mutate_text(s, |t, _| {
                                    let mut o = t.overrides_or_default();
                                    o.auto_optical = false;
                                    o.optical_size = Some(next_o);
                                    t.set_overrides(o);
                                });
                            })
                            .w(24.)
                            .h(22.),
                        )
                        .child(mono(format!("{:.0} pt", opsz), 11., INK).grow(1.).center())
                        .child(
                            action("type-opsz-inc", "+", move |s| {
                                let next_o = (opsz + 2.0).clamp(6.0, 144.0);
                                let _ = mutate_text(s, |t, _| {
                                    let mut o = t.overrides_or_default();
                                    o.auto_optical = false;
                                    o.optical_size = Some(next_o);
                                    t.set_overrides(o);
                                });
                            })
                            .w(24.)
                            .h(22.),
                        ),
                );
            }
        }
        p = p.child(card);
    }

    if draft.is_some() { return p; }
    if let Some(Target::Layer(id)) = e.current() {
        p = p.child(
            label("Edit text", 13., 550., INK)
                .key("type-edit")
                .role("button")
                .label("Edit text")
                .focusable(true)
                .px(8.)
                .py(7.)
                .center()
                .radius(6.)
                .fill(c(RAISED))
                .hover(c(HOVER))
                .on_press(move |s: &mut State, tx: &mut Tx| start(s, tx, Some(id), [0., 0.])),
        );
    }
    p = p
        .child(
            row()
                .gap(4.)
                .child(
                    action("manage-type", "Fonts", |s| {
                        s.editor.category = 1;
                        workspace::switch(s, workspace::Tab::System)
                    })
                    .grow(1.)
                    .h(26.),
                ),
        );
    p
}

pub(in crate::view) fn rebound(e: &Editor, p: &StylePack) -> Result<Option<Scene>, String> {
    if !e.scene.nodes.values().any(|n| n.text.is_some()) {
        return Ok(None);
    }
    let mut next = e.scene.clone();
    for n in next.nodes.values_mut() {
        if let Some(text) = &n.text {
            n.d = text.outline(p)?;
        }
    }
    Ok(e.prepare_geometry(&mut next)?.then_some(next))
}

#[cfg(test)]
mod draft_tests {
    use super::*;
    use crate::lettering::{TextAlign, TextBoxMode};

    fn editing() -> (State, Id) {
        let path = std::env::temp_dir().join(format!("atomic-type-{}", uuid::Uuid::new_v4()));
        let mut s = State::new(Document::new(&path.join("style.json"), editorial_warm()), false);
        let mut style = Text { role: "headline".into(), ..Text::default() };
        let mut ov = style.overrides_or_default();
        ov.align = TextAlign::Center;
        ov.box_mode = TextBoxMode::AutoHeight;
        ov.max_width = Some(320.);
        ov.size_px = Some(42.);
        ov.detached = true;
        style.set_overrides(ov);
        let mut n = Node::new("Title", 0., 0.);
        let text = Text { content: "Atomic".into(), ..style.clone() };
        n.d = text.outline(s.pack()).unwrap();
        n.text = Some(text);
        let id = s.editor.scene.add(n.clone());
        s.editor.sel = Some(id);
        s.editor.nav.typing = Some(Draft {
            input: TextEdit::new("Atomic"),
            style,
            original: Some((id, n)),
            parent: None,
            position: [0., 0.],
        });
        (s, id)
    }

    #[test]
    fn inline_role_preserves_area_and_alignment() {
        let (mut s, id) = editing();
        change_role(&mut s, "body").unwrap();
        let (preview, _) = build(&s).unwrap();
        let text = preview.nodes[id].text.as_ref().unwrap();
        assert_eq!(text.role, "body");
        let ov = text.overrides_or_default();
        assert_eq!(ov.size_px, None);
        assert_eq!(ov.align, TextAlign::Center);
        assert_eq!(ov.box_mode, TextBoxMode::AutoHeight);
        assert_eq!(ov.max_width, Some(320.));
    }

    #[test]
    fn inline_formatting_previews_without_invalidating_the_original() {
        let (mut s, id) = editing();
        let original = s.editor.scene.nodes[id].clone();
        nudge_font_size(&mut s, 2.).unwrap();
        set_align(&mut s, TextAlign::Right).unwrap();
        let (preview, _) = build(&s).unwrap();
        assert_eq!(s.editor.scene.nodes[id], original);
        assert_ne!(preview.nodes[id].d, original.d);
        let ov = preview.nodes[id].text.as_ref().unwrap().overrides_or_default();
        assert_eq!(ov.size_px, Some(44.));
        assert_eq!(ov.align, TextAlign::Right);
        assert!(s.editor.undo.is_empty());
    }
}
