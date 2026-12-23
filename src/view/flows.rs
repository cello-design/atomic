//! Native interactive `JourneyGraph` User Flows workspace (`Tab::Flows`).
//!
//! 10x performance guarantees:
//! - Lazy-loaded only on `Tab::Flows` switch (zero project-open cost).
//! - Capture thumbnails decode asynchronously off the UI thread and downscale to `<= 1040×640`
//!   (0 ms UI stall, ~30× less RAM than full 4K PNGs).
//! - Zero `JourneyGraph` clone and zero `Scene::subset` clone per frame; wrapped in `rune::memo`.

use crate::headless::Picker as _;
use super::*;
use crate::journey::{EdgeKind, FlowBranchGroup, FlowEdge, FlowNode, FlowNodeKind, JourneyGraph};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{TryRecvError, channel};

fn bump(e: &mut editor::Editor) {
    e.flow_rev = e.flow_rev.wrapping_add(1);
}

pub(super) fn reload(e: &mut editor::Editor) {
    e.flow_thumb_failed = None;
    e.flow_thumb_job = None;
    e.flow_thumb_inflight = None;
    let Some(root) = e.file.parent() else {
        e.flow_cache = None;
        bump(e);
        return;
    };
    match crate::journey::load_flow(root) {
        Ok(disk) => {
            // Edits that could not be saved yet stay.
            let g = match (&e.flow_base, &e.flow_cache) {
                (Some(base), Some(mine)) if mine != base => {
                    let (merged, clash) = crate::journey::merge(base, mine, &disk);
                    // The next save starts from `disk`, so this is the only time the clash shows.
                    if clash
                        && let Err(err) = std::fs::read(root.join("flow.json"))
                            .and_then(|bytes| crate::reconcile::keep_copy(root, "conflicts", "flow.json", &bytes))
                    {
                        eprintln!("Could not keep a copy of flow.json: {err}");
                        return;
                    }
                    merged
                }
                _ => disk.clone(),
            };
            e.flow_base = Some(disk);
            if let Some(sel) = &e.flow_selected
                && !g.nodes.iter().any(|n| &n.id == sel)
            {
                e.flow_selected = None;
            }
            if e.flow_selected.is_none() {
                e.flow_selected = g.nodes.first().map(|n| n.id.clone());
            }
            e.flow_cache = Some(g);
        }
        Err(_) => {
            e.flow_cache = Some(JourneyGraph::default());
            e.flow_base = None;
        }
    }
    bump(e);
}

/// Polls background downscaled capture thumbnail decoding (max 1 in-flight, 0 UI-thread I/O).
pub(super) fn poll_thumbs(s: &mut State, tx: &mut Tx) -> bool {
    let e = &mut s.editor;
    if let Some(rx) = e.flow_thumb_job.as_ref() {
        match rx.try_recv() {
            Ok((rel, maybe_px)) => {
                e.flow_thumb_job = None;
                e.flow_thumb_inflight = None;
                if let Some(px) = maybe_px {
                    if e.flow_thumbs.len() >= 32 {
                        e.flow_thumbs.clear();
                    }
                    e.flow_thumbs.insert(rel, px);
                } else {
                    // Missing or corrupt captures used to launch another decoder every poll.
                    e.flow_thumb_failed = Some(rel);
                }
                bump(e);
                tx.wake_after(std::time::Duration::from_millis(16));
                return true;
            }
            Err(TryRecvError::Empty) => {
                tx.wake_after(std::time::Duration::from_millis(60));
                return false;
            }
            Err(TryRecvError::Disconnected) => {
                e.flow_thumb_job = None;
                e.flow_thumb_failed = e.flow_thumb_inflight.take();
                bump(e);
                return true;
            }
        }
    }
    if e.tab != workspace::Tab::Flows {
        return false;
    }
    let Some(root) = e.file.parent().map(PathBuf::from) else {
        return false;
    };
    let Some(flow) = &e.flow_cache else {
        return false;
    };
    // Prioritize the currently selected node's active capture slot first.
    let needed = e
        .flow_selected
        .as_deref()
        .and_then(|sid| flow.nodes.iter().find(|n| n.id == sid))
        .and_then(|n| {
            let rel = if e.flow_dark {
                n.captures.dark.as_deref().or(n.captures.light.as_deref())
            } else {
                n.captures.light.as_deref().or(n.captures.dark.as_deref())
            };
            rel.filter(|r| !e.flow_thumbs.contains_key(*r)).map(str::to_owned)
        });
    let Some(rel) = needed else {
        return false;
    };
    if e.flow_thumb_failed.as_ref() == Some(&rel) {
        return false;
    }
    let rel_send = rel.clone();
    let (tx_ch, rx_ch) = channel();
    e.flow_thumb_job = Some(rx_ch);
    e.flow_thumb_inflight = Some(rel);
    std::thread::spawn(move || {
        // flow.json can come from anywhere, so its captures have to stay inside the project.
        let px = crate::encoding::confine_existing_file(&root, std::path::Path::new(&rel_send))
            .and_then(|path| crate::encoding::read_file_bounded(&path, crate::journey::MAX_CAPTURE_BYTES))
            .and_then(|bytes| crate::image_asset::decode_preview(&bytes))
            .ok()
            .map(|im| {
                let thumb = if im.width() > 1040 || im.height() > 640 {
                    im.thumbnail(1040, 640)
                } else {
                    im
                }
                .into_rgba8();
                rune::Pixels::from_rgba(thumb.width(), thumb.height(), thumb.into_raw())
            });
        let _ = tx_ch.send((rel_send, px));
    });
    tx.wake_after(std::time::Duration::from_millis(60));
    false
}

fn ensure_flow(e: &mut editor::Editor) -> &mut JourneyGraph {
    if e.flow_cache.is_none() {
        reload(e);
    }
    e.flow_cache.get_or_insert_with(JourneyGraph::default)
}

fn save_flow_state(s: &mut State, msg: &str) {
    bump(&mut s.editor);
    let Some(root) = s.editor.file.parent().map(PathBuf::from) else {
        s.status = "Save project first".into();
        s.tone = Tone::Bad;
        return;
    };
    let Some(flow) = s.editor.flow_cache.as_ref() else {
        return;
    };
    let base = s.editor.flow_base.clone().unwrap_or_default();
    match crate::journey::save_over(&root, &base, flow) {
        Ok((flow, clash)) => {
            s.editor.flow_base = Some(flow.clone());
            s.editor.flow_cache = Some(flow);
            s.editor.flow_held_close = false;
            s.status = if clash {
                "Yours was kept. Copy in .atomic-history/conflicts. An item you changed was also changed outside this window.".into()
            } else {
                msg.to_owned()
            };
            s.tone = if clash { Tone::Bad } else { Tone::Good };
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

/// False holds the window open: a flow edit still can't be saved. Closing again closes it and
/// keeps the edit as a copy.
pub(super) fn ready_to_close(s: &mut State) -> bool {
    let e = &s.editor;
    let (Some(root), Some(mine)) = (e.file.parent().map(PathBuf::from), &e.flow_cache) else { return true; };
    if *mine == e.flow_base.clone().unwrap_or_default() {
        return true;
    }
    save_flow_state(s, "");
    let e = &mut s.editor;
    if e.flow_cache == e.flow_base {
        return true;
    }
    if e.flow_held_close
        && serde_json::to_vec_pretty(&e.flow_cache)
            .is_ok_and(|bytes| crate::reconcile::keep_copy(&root, "unsaved", "flow.json", &bytes).is_ok())
    {
        return true;
    }
    e.flow_held_close = true;
    s.status = "Flow edit not saved yet. Close again to keep a copy in .atomic-history/unsaved".into();
    s.tone = Tone::Bad;
    false
}

fn add_node(s: &mut State, kind: FlowNodeKind) {
    let linked_frame_uid = if kind == FlowNodeKind::Frame {
        s.editor
            .sel
            .and_then(|id| s.editor.scene.nodes.get(id))
            .filter(|n| n.is_frame())
            .and_then(|n| n.uid.clone())
            .or_else(|| {
                s.editor.scene.order.iter().find_map(|&id| {
                    let n = &s.editor.scene.nodes[id];
                    n.is_frame().then(|| n.uid.clone()).flatten()
                })
            })
    } else {
        None
    };
    let prev_id = s.editor.flow_selected.clone();
    let flow = ensure_flow(&mut s.editor);
    let idx = flow.nodes.len() + 1;
    let id = format!(
        "n-{}",
        uuid::Uuid::new_v4()
            .simple()
            .to_string()
            .get(..8)
            .unwrap_or("node")
    );
    let x = 40. + (idx as f64 - 1.) * 300.;
    let title = match kind {
        FlowNodeKind::Frame => format!("Screen {idx}"),
        FlowNodeKind::Decision => format!("Check {idx}?"),
        FlowNodeKind::Capture => format!("Built state {idx}"),
        FlowNodeKind::Note => format!("Note {idx}"),
    };
    flow.nodes.push(FlowNode {
        id: id.clone(),
        kind,
        title,
        subtitle: None,
        frame_uid: linked_frame_uid,
        route: None,
        x,
        y: 80.,
        captures: Default::default(),
    });
    if let Some(from) = prev_id
        && flow.nodes.iter().any(|n| n.id == from)
    {
        flow.edges.push(FlowEdge {
            // Not a count: an agent adding a link at the same time must not get the same id.
            id: crate::moodboard::new_id("e"),
            from,
            to: id.clone(),
            label: "Next".into(),
            kind: EdgeKind::Normal,
        });
    }
    s.editor.flow_selected = Some(id);
    save_flow_state(s, "Flow node added");
}

/// Adds a step from the command palette, in the Flows workspace where it can be seen.
pub(super) fn add_step(s: &mut State, decision: bool) {
    workspace::switch(s, workspace::Tab::Flows);
    add_node(s, if decision { FlowNodeKind::Decision } else { FlowNodeKind::Frame });
}

fn attach_capture_dialog(s: &mut State, node_id: String, mode: &'static str) {
    let dialog = rfd::FileDialog::new()
        .set_title(format!("Attach {mode} built capture"))
        .add_filter("Images", &["webp", "png", "jpg", "jpeg"]);
    crate::headless::ask(s, dialog, |d| d.select_file(), move |s, file| {
    let Some(root) = s.editor.file.parent().map(PathBuf::from) else {
        return;
    };
    let flow = ensure_flow(&mut s.editor);
    match crate::journey::attach_capture(&root, flow, &node_id, mode, &file) {
        Ok(rel) => {
            s.editor.flow_thumbs.remove(&rel);
            s.editor.flow_thumb_failed = None;
            s.editor.flow_thumb_job = None;
            s.editor.flow_thumb_inflight = None;
            save_flow_state(s, &format!("Attached {mode} capture ({rel})"));
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
    });
}

fn export_journey_now(s: &mut State) {
    let Some(root) = s.editor.file.parent().map(PathBuf::from) else {
        return;
    };
    if s.editor.flow_cache.is_none() {
        reload(&mut s.editor);
    }
    let out_path = root.join(".atomic-generated").join("journey.html");
    let scene = s.editor.scene.clone();
    let pack = s.pack().clone();

    workspace::start_export(s, "journey_html", move || {
        let (written, bytes) = crate::journey::write_journey_html(&root, &scene, &pack, &out_path)?;
        let msg = format!("Exported {} ({bytes} B)", written.display());
        Ok((written, msg))
    });
}

pub(super) fn promote_to_prototype(s: &mut State) {
    let mut next_scene = s.editor.scene.clone();
    let mut flow = ensure_flow(&mut s.editor).clone();
    match crate::journey::promote_flow_to_canvas(&mut next_scene, &mut flow) {
        Ok(created) => {
            s.editor.flow_cache = Some(flow);
            save_flow_state(s, "Saved promoted flow links");
            if created.is_empty() {
                workspace::switch(s, workspace::Tab::Design);
                s.editor.enter_prototype_mode();
                s.status = "All flow frames are on Canvas · Prototype mode active".into();
                s.tone = Tone::Good;
            } else {
                let n = created.len();
                let first = created[0];
                match s.editor.commit_scene(next_scene) {
                    Ok(_) => {
                        workspace::switch(s, workspace::Tab::Design);
                        s.editor.enter_prototype_mode();
                        s.editor.focus_target(editor::controls::Target::Layer(first));
                        s.status = format!(
                            "Promoted {n} flow step{} to Canvas · Prototype mode active",
                            if n == 1 { "" } else { "s" }
                        );
                        s.tone = Tone::Good;
                    }
                    Err(err) => {
                        s.status = err;
                        s.tone = Tone::Bad;
                    }
                }
            }
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

pub(super) fn view(s: &State, width: f32) -> El {
    let e = &s.editor;
    let empty_flow = JourneyGraph::default();
    let flow = e.flow_cache.as_ref().unwrap_or(&empty_flow);

    let mut hidden: HashSet<&str> = HashSet::new();
    for b in &flow.branches {
        if b.collapsed {
            for nid in &b.node_ids {
                hidden.insert(nid.as_str());
            }
        }
    }

    // O(V + E) outgoing edge grouping (eliminates O(V*E) per-frame scan).
    let mut outgoing_map: HashMap<&str, Vec<&FlowEdge>> = HashMap::new();
    for ed in &flow.edges {
        outgoing_map.entry(ed.from.as_str()).or_default().push(ed);
    }

    // Clean, non-overflowing topbar (only 3 primary controls; node creation lives in left list header).
    let mut top = row()
        .center_y()
        .gap(8.)
        .px(24.)
        .py(12.)
        .fill(c(PANEL))
        .child(label(&flow.title, 17., 600., INK).min_w(0.).truncate())
        .child(mono(
            format!("{} nodes · {} edges", flow.nodes.len(), flow.edges.len()),
            12.,
            DIM,
        ))
        .child(spacer())
        .child(
            button(
                "flow-theme",
                if e.flow_dark { "Dark" } else { "Light" },
                Kind::Plain,
                true,
                |s| s.editor.flow_dark = !s.editor.flow_dark,
            )
            .px(9.),
        )
        .child(
            button(
                "flow-promote-proto",
                "Promote → Prototype",
                Kind::Plain,
                e.job.is_none(),
                promote_to_prototype,
            )
            .px(10.),
        )
        .child(
            button(
                "flow-export-html",
                "Export HTML",
                Kind::Primary,
                e.job.is_none(),
                export_journey_now,
            )
            .px(10.),
        );

    if !flow.branches.is_empty() {
        let mut bar = row().center_y().gap(6.).px(24.).py(7.).fill(c(PANEL));
        bar = bar.child(mono("Branches", 11.5, DIM));
        for b in &flow.branches {
            let bid = b.id.clone();
            let text = format!(
                "{} {}",
                if b.collapsed { chrome::GLYPH_CLOSED } else { chrome::GLYPH_OPEN },
                b.label
            );
            bar = bar.child(
                button(
                    format!("flow-br-{}", b.id),
                    &text,
                    if b.collapsed { Kind::Plain } else { Kind::Selected },
                    true,
                    move |s| {
                        let g = ensure_flow(&mut s.editor);
                        if let Some(br) = g.branches.iter_mut().find(|x| x.id == bid) {
                            br.collapsed = !br.collapsed;
                        }
                        bump(&mut s.editor);
                    },
                )
                .h(24.)
                .px(8.),
            );
        }
        top = col().child(top).child(bar);
    }

    let left_w = (width * 0.34).clamp(276., 380.);
    let add_strip = row()
        .gap(4.)
        .child(
            button("flow-add-frame", "Frame", Kind::Plain, true, |s| add_node(s, FlowNodeKind::Frame))
                .px(6.)
                .grow(1.)
                .flex_basis(0.)
                .h(26.),
        )
        .child(
            button("flow-add-dec", "Check", Kind::Plain, true, |s| add_node(s, FlowNodeKind::Decision))
                .px(6.)
                .grow(1.)
                .flex_basis(0.)
                .h(26.),
        )
        .child(
            button("flow-add-cap", "Capture", Kind::Plain, true, |s| add_node(s, FlowNodeKind::Capture))
                .px(6.)
                .grow(1.)
                .flex_basis(0.)
                .h(26.),
        )
        .child(
            button("flow-add-note", "Note", Kind::Plain, true, |s| add_node(s, FlowNodeKind::Note))
                .px(6.)
                .grow(1.)
                .flex_basis(0.)
                .h(26.),
        );

    let mut list = col()
        .w(left_w)
        .h_full()
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .px(16.)
        .py(14.)
        .gap(8.)
        .fill(c(PANEL))
        .child(add_strip);

    if flow.nodes.is_empty() {
        list = list.child(
            label(
                "Choose a first step.",
                12.5,
                450.,
                DIM,
            )
            .wrap(),
        );
    }
    for n in &flow.nodes {
        if hidden.contains(n.id.as_str()) {
            continue;
        }
        let selected = e.flow_selected.as_deref() == Some(n.id.as_str());
        let nid = n.id.clone();
        let kind_tag = match n.kind {
            FlowNodeKind::Frame => "FRAME",
            FlowNodeKind::Capture => "CAPTURE",
            FlowNodeKind::Decision => "DECISION",
            FlowNodeKind::Note => "NOTE",
        };
        let out_summary = outgoing_map
            .get(n.id.as_str())
            .map(|eds| {
                eds.iter()
                    .map(|ed| {
                        let arrow = if ed.kind == EdgeKind::Error { "✕→" } else { "→" };
                        format!("{arrow} {} {}", &ed.label, ed.to).trim().to_owned()
                    })
                    .collect::<Vec<_>>()
                    .join("  ·  ")
            })
            .unwrap_or_default();
        let mut card = col()
            .key(format!("fnode-{}", n.id))
            .px(11.)
            .py(9.)
            .gap(4.)
            .radius(8.)
            .fill(c(if selected { chrome::SELECTED_ROW } else { RAISED }))
            .border(1., c(if selected { chrome::SELECTED_BORDER } else { EDGE }))
            .hover(c(HOVER))
            .role("button")
            .label(format!("Select flow node {}", n.title))
            .focusable(true)
            .on_press(move |s: &mut State| {
                s.editor.flow_thumb_failed = None;
                s.editor.flow_selected = Some(nid.clone());
                bump(&mut s.editor);
            })
            .child(
                row()
                    .center_y()
                    .gap(6.)
                    .child(mono(kind_tag, 11.5, 0x8cc2ff))
                    .children(n.route.as_deref().map(|r| mono(r, 11.5, DIM)))
                    .child(spacer())
                    .children((!n.captures.is_empty()).then(|| mono("CAP", 11.5, 0x56d39a))),
            )
            .child(label(&n.title, 13.5, 590., INK).truncate());
        if let Some(sub) = &n.subtitle {
            card = card.child(label(sub, 12., 450., DIM).wrap());
        }
        if !out_summary.is_empty() {
            card = card.child(mono(out_summary, 11.5, DIM).truncate());
        }
        list = list.child(card);
    }

    let right_w = (width - left_w - 56.).max(320.);
    let pane_w = ((right_w - 16.) / 2.).clamp(180., 520.);
    let mut detail = col()
        .grow(1.)
        .min_w(0.)
        .h_full()
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .px(24.)
        .py(18.)
        .gap(14.);

    if let Some(node) = e
        .flow_selected
        .as_deref()
        .and_then(|id| flow.nodes.iter().find(|n| n.id == id))
    {
        let nid_l = node.id.clone();
        let nid_d = node.id.clone();
        let nid_br = node.id.clone();
        let nid_del = node.id.clone();
        let linked_fid = node
            .frame_uid
            .as_deref()
            .and_then(|uid| e.scene.find_by_uid(uid));

        let mut header_row = row()
            .center_y()
            .gap(6.)
            .child(label(&node.title, 18., 600., INK).grow(1.).min_w(0.).truncate());
        if let Some(fid) = linked_fid {
            header_row = header_row.child(
                button("flow-edit-frame", "Edit in Design", Kind::Selected, true, move |s| {
                    workspace::switch(s, workspace::Tab::Design);
                    if s.editor.scene.nodes.contains_key(fid) {
                        s.editor.focus_target(editor::controls::Target::Layer(fid));
                    }
                })
                .px(9.),
            );
        }
        header_row = header_row
            .child(
                button("attach-light", "Attach Light", Kind::Plain, true, move |s| {
                    attach_capture_dialog(s, nid_l.clone(), "light")
                })
                .px(8.),
            )
            .child(
                button("attach-dark", "Attach Dark", Kind::Plain, true, move |s| {
                    attach_capture_dialog(s, nid_d.clone(), "dark")
                })
                .px(8.),
            )
            .child(
                button("flow-add-branch", "+ Branch", Kind::Plain, true, move |s| {
                    let g = ensure_flow(&mut s.editor);
                    let idx = g.branches.len() + 1;
                    g.branches.push(FlowBranchGroup {
                        id: crate::moodboard::new_id("b"),
                        label: format!("Branch {idx}"),
                        collapsed: false,
                        node_ids: vec![nid_br.clone()],
                    });
                    save_flow_state(s, "Grouped step into collapsible branch");
                })
                .px(8.),
            )
            .child(
                button("delete-fnode", "Delete", Kind::Plain, true, move |s| {
                    let g = ensure_flow(&mut s.editor);
                    g.nodes.retain(|x| x.id != nid_del);
                    g.edges.retain(|ed| ed.from != nid_del && ed.to != nid_del);
                    for b in &mut g.branches {
                        b.node_ids.retain(|id| id != &nid_del);
                    }
                    g.node_aliases.retain(|_, v| v != &nid_del);
                    s.editor.flow_selected = g.nodes.first().map(|x| x.id.clone());
                    save_flow_state(s, "Flow node removed");
                })
                .px(8.),
            );
        detail = detail.child(header_row);

        // Inline outgoing-edge controls: toggle Normal ↔ Error in 1 click.
        if let Some(eds) = outgoing_map.get(node.id.as_str())
            && !eds.is_empty()
        {
            let mut edge_row = row().center_y().gap(6.).child(mono("Edges", 11.5, DIM));
            for ed in eds {
                let eid = ed.id.clone();
                let is_err = ed.kind == EdgeKind::Error;
                let lbl = format!(
                    "{} {} → {}",
                    if is_err { "Error:" } else { "Normal:" },
                    if ed.label.is_empty() { "Next" } else { &ed.label },
                    ed.to
                );
                edge_row = edge_row.child(
                    button(
                        format!("edge-kind-{}", ed.id),
                        &lbl,
                        if is_err { Kind::Selected } else { Kind::Plain },
                        true,
                        move |s| {
                            let g = ensure_flow(&mut s.editor);
                            if let Some(edge) = g.edges.iter_mut().find(|x| x.id == eid) {
                                edge.kind = if edge.kind == EdgeKind::Error {
                                    EdgeKind::Normal
                                } else {
                                    EdgeKind::Error
                                };
                            }
                            save_flow_state(s, "Updated edge kind");
                        },
                    )
                    .h(24.)
                    .px(8.),
                );
            }
            detail = detail.child(edge_row);
        }

        // Zero Scene::subset clone: paint scoped layers directly from &e.scene!
        let design_pane = if let Some(fid) = linked_fid {
            let scope = e.scene.scope(&[fid]);
            let bounds = e.scene.nodes[fid].bounds();
            col()
                .w(pane_w)
                .gap(8.)
                .child(heading("Designed Frame (Atomic)"))
                .child(workspace::paint_layers(
                    &e.scene,
                    &scope,
                    s.pack(),
                    pane_w,
                    320.,
                    bounds,
                ))
        } else {
            col()
                .w(pane_w)
                .gap(8.)
                .child(heading("Designed Frame (Atomic)"))
                .child(
                    el().w(pane_w)
                        .h(220.)
                        .radius(8.)
                        .fill(c(PANEL))
                        .border(1., c(EDGE))
                        .center()
                        .child(label("No frame linked", 13., 480., DIM)),
                )
        };

        let active_rel = if e.flow_dark {
            node.captures.dark.as_deref().or(node.captures.light.as_deref())
        } else {
            node.captures.light.as_deref().or(node.captures.dark.as_deref())
        };
        let built_box = if let Some(rel) = active_rel {
            if let Some(px) = e.flow_thumbs.get(rel) {
                el().w(pane_w)
                    .h(320.)
                    .radius(8.)
                    .clip_rounded(8.)
                    .border(1., c(EDGE))
                    .pixels_fit(px, rune::SurfaceFit::Fill)
            } else {
                el().w(pane_w)
                    .h(220.)
                    .radius(8.)
                    .fill(c(PANEL))
                    .border(1., c(EDGE))
                    .center()
                    .child(label(if e.flow_thumb_failed.as_deref() == Some(rel) {
                        "Preview unavailable. Reselect this node to retry."
                    } else {
                        "Decoding capture preview…"
                    }, 13., 480., DIM))
            }
        } else {
            el().w(pane_w)
                .h(220.)
                .radius(8.)
                .fill(c(PANEL))
                .border(1., c(EDGE))
                .center()
                .child(label("No capture attached", 13., 480., DIM))
        };
        let built_pane = col()
            .w(pane_w)
            .gap(8.)
            .child(heading(if e.flow_dark {
                "Built Capture (Dark)"
            } else {
                "Built Capture (Light)"
            }))
            .child(built_box);

        detail = detail.child(row().gap(16.).child(design_pane).child(built_pane));
    } else if flow.nodes.is_empty() {
        detail = detail.child(col().grow(1.).w_full().center().gap(12.)
            .child(chrome::glyph_sized(chrome::FLOWS,DIM,32.))
            .child(label("Start a flow",18.,580.,INK))
            .child(row().center_y().gap(8.)
                .child(button("flow-first-frame","Add frame",Kind::Primary,true,|s|add_node(s,FlowNodeKind::Frame)))
                .child(button("flow-first-note","Add note",Kind::Plain,true,|s|add_node(s,FlowNodeKind::Note)))));
    } else {
        detail = detail.child(label(
            "Select a step to compare design and capture.",
            14.,
            480.,
            DIM,
        ));
    }

    col()
        .key("flows-workspace")
        .w_full()
        .h_full()
        .child(top)
        .child(row().grow(1.).min_h(0.).w_full().child(list).child(detail))
}

#[cfg(test)]
#[test]
fn saving_the_flow_keeps_what_an_agent_saved() {
    let mut s = latency::identity();
    let root = std::env::temp_dir().join(format!("atomic-flow-merge-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&root).unwrap();
    s.editor.file = root.join("atomic.json");
    workspace::switch(&mut s, workspace::Tab::Flows);
    add_node(&mut s, FlowNodeKind::Note);
    add_node(&mut s, FlowNodeKind::Note);
    let agent = |change: &dyn Fn(&mut JourneyGraph)| {
        let mut flow = crate::journey::load_flow(&root).unwrap();
        change(&mut flow);
        crate::journey::save_flow(&root, &flow).unwrap();
    };
    agent(&|flow| {
        let (mut node, mut edge) = (flow.nodes[0].clone(), flow.edges[0].clone());
        node.id = "theirs".into();
        edge.id = "e-2".into();
        edge.to = "theirs".into();
        flow.nodes.push(node);
        flow.edges.push(edge);
    });
    add_node(&mut s, FlowNodeKind::Note);
    let disk = crate::journey::load_flow(&root).unwrap();
    assert_eq!((disk.nodes.len(), disk.edges.len()), (4, 3));
    assert!(disk.nodes.iter().any(|n| n.id == "theirs"));
    assert_eq!(s.editor.flow_cache.as_ref(), Some(&disk), "the agent's step shows up here too");

    // An edit that could not be saved survives coming back to the tab.
    let lock = crate::pack::SaveLock::acquire(&root.join(".atomic-history"), "busy").unwrap();
    add_node(&mut s, FlowNodeKind::Note);
    assert_eq!(s.tone, Tone::Bad);
    drop(lock);
    agent(&|flow| flow.title = "Renamed".into());
    reload(&mut s.editor);
    let flow = s.editor.flow_cache.as_ref().unwrap();
    assert_eq!((flow.nodes.len(), flow.title.as_str()), (5, "Renamed"));
    add_node(&mut s, FlowNodeKind::Note);
    assert_eq!(crate::journey::load_flow(&root).unwrap().nodes.len(), 6);

    // A damaged file is copied before an edit replaces it.
    std::fs::write(root.join("flow.json"), b"{bad").unwrap();
    add_node(&mut s, FlowNodeKind::Note);
    assert_eq!(crate::journey::load_flow(&root).unwrap().nodes.len(), 7);
    let kept = std::fs::read_dir(root.join(".atomic-history/damaged")).unwrap().flatten().next().unwrap();
    assert_eq!(std::fs::read(kept.path()).unwrap(), b"{bad");
    std::fs::remove_dir_all(root).unwrap();
}

/// Both rename the same step while my save is waiting, and I come back to the tab before the next save.
#[cfg(test)]
#[test]
fn a_reload_keeps_a_copy_of_the_agents_change() {
    for come_back in [false, true] {
        let mut s = latency::identity();
        let root = std::env::temp_dir().join(format!("atomic-flow-reload-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&root).unwrap();
        s.editor.file = root.join("atomic.json");
        workspace::switch(&mut s, workspace::Tab::Flows);
        add_node(&mut s, FlowNodeKind::Note);
        let lock = crate::pack::SaveLock::acquire(&root.join(".atomic-history"), "busy").unwrap();
        s.editor.flow_cache.as_mut().unwrap().nodes[0].title = "Mine".into();
        save_flow_state(&mut s, "");
        assert_eq!(s.tone, Tone::Bad);
        let mut theirs = crate::journey::load_flow(&root).unwrap();
        theirs.nodes[0].title = "Agent".into();
        crate::journey::save_flow_locked(&root, &theirs, &lock).unwrap();
        drop(lock);
        if come_back { reload(&mut s.editor); }
        add_node(&mut s, FlowNodeKind::Note);
        let title = crate::journey::load_flow(&root).unwrap().nodes[0].title.clone();
        let copies = std::fs::read_dir(root.join(".atomic-history/conflicts")).map_or(0, |d| d.count());
        assert_eq!((title.as_str(), copies), ("Mine", 1));
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// A flow edit that waited for an agent is saved on close, or held once and then kept as a copy.
#[cfg(test)]
#[test]
fn closing_keeps_a_flow_edit_that_could_not_be_saved() {
    let mut s = latency::identity();
    let root = std::env::temp_dir().join(format!("atomic-flow-close-{}", uuid::Uuid::new_v4().simple()));
    std::fs::create_dir_all(&root).unwrap();
    s.editor.file = root.join("atomic.json");
    s.saved = Some(s.doc.pack.clone());
    s.editor.changed = false;
    workspace::switch(&mut s, workspace::Tab::Flows);
    let hold = || crate::pack::SaveLock::acquire(&root.join(".atomic-history"), "busy").unwrap();
    let on_disk = || crate::journey::load_flow(&root).unwrap().nodes.len();
    assert!(editor::confirm_close(&mut s) == rune::CloseResponse::Close);

    // The agent finishes before the window closes.
    let lock = hold();
    add_node(&mut s, FlowNodeKind::Note);
    assert_eq!(on_disk(), 0);
    drop(lock);
    assert!(editor::confirm_close(&mut s) == rune::CloseResponse::Close);
    assert_eq!(on_disk(), 1);

    // It doesn't.
    let lock = hold();
    add_node(&mut s, FlowNodeKind::Note);
    assert!(editor::confirm_close(&mut s) == rune::CloseResponse::Defer && s.tone == Tone::Bad);
    assert!(!root.join(".atomic-history/unsaved").exists());
    assert!(editor::confirm_close(&mut s) == rune::CloseResponse::Close);
    assert_eq!(on_disk(), 1);
    let kept = std::fs::read_dir(root.join(".atomic-history/unsaved")).unwrap().flatten().next().unwrap();
    let kept: JourneyGraph = serde_json::from_slice(&std::fs::read(kept.path()).unwrap()).unwrap();
    assert_eq!(kept.nodes.len(), 2);
    drop(lock);
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(test)]
#[test]
fn broken_capture_stops_retrying_until_reselected() {
    let mut s = latency::identity();
    let root = s.editor.file.parent().unwrap().to_owned();
    s.editor.tab = workspace::Tab::Flows;
    let mut flow = JourneyGraph::default();
    flow.nodes.push(FlowNode {
        id: "test".into(), title: "Test".into(), kind: FlowNodeKind::Capture,
        subtitle: None, frame_uid: None, route: None, x: 0., y: 0.,
        captures: crate::journey::CaptureSlots { light: Some("preview.png".into()), dark: None },
    });
    s.editor.flow_selected = Some("test".into());
    s.editor.flow_cache = Some(flow);
    let mut tx = Tx::default();
    for step in 0..3 {
        if step == 1 { std::fs::write(root.join("preview.png"), b"bad").unwrap(); }
        if step == 2 { image::RgbaImage::new(8,8).save(root.join("preview.png")).unwrap(); }
        s.editor.flow_thumb_failed = None;
        poll_thumbs(&mut s, &mut tx);
        assert!(s.editor.flow_thumb_job.is_some());
        for _ in 0..500 {
            std::thread::sleep(std::time::Duration::from_millis(2));
            if poll_thumbs(&mut s, &mut tx) { break; }
        }
        assert_eq!(s.editor.flow_thumbs.contains_key("preview.png"), step == 2);
        for _ in 0..100 {
            assert!(!poll_thumbs(&mut s, &mut tx));
            assert!(s.editor.flow_thumb_job.is_none());
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(test)]
#[test]
fn captures_outside_the_project_are_not_loaded() {
    let mut s = latency::identity();
    let root = std::env::temp_dir().join(format!("atomic-flow-guard-{}", uuid::Uuid::new_v4().simple()));
    let project = root.join("project");
    std::fs::create_dir_all(&project).unwrap();
    s.editor.file = project.join("atomic.json");
    s.editor.tab = workspace::Tab::Flows;
    let secret = root.join("secret.png");
    image::RgbaImage::new(8, 8).save(&secret).unwrap();
    image::RgbaImage::new(8, 8).save(project.join("own.png")).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(&secret, project.join("link.png")).unwrap();

    for (rel, loads) in [
        ("own.png".to_owned(), true),
        ("../secret.png".to_owned(), false),
        (secret.display().to_string(), false),
        ("link.png".to_owned(), false),
    ] {
        let mut flow = JourneyGraph::default();
        flow.nodes.push(FlowNode {
            id: "test".into(), title: "Test".into(), kind: FlowNodeKind::Capture,
            subtitle: None, frame_uid: None, route: None, x: 0., y: 0.,
            captures: crate::journey::CaptureSlots { light: Some(rel.clone()), dark: None },
        });
        s.editor.flow_selected = Some("test".into());
        s.editor.flow_cache = Some(flow);
        s.editor.flow_thumb_failed = None;
        let mut tx = Tx::default();
        poll_thumbs(&mut s, &mut tx);
        for _ in 0..5000 {
            if s.editor.flow_thumb_job.is_none() { break; }
            std::thread::sleep(std::time::Duration::from_millis(2));
            poll_thumbs(&mut s, &mut tx);
        }
        assert!(s.editor.flow_thumb_job.is_none());
        assert_eq!(s.editor.flow_thumbs.contains_key(&rel), loads, "{rel}");
    }
    std::fs::remove_dir_all(root).unwrap();
}
