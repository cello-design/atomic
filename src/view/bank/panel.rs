//! Reference bank drawer and selective preview modal.
//! Warmed references stay private to the active project tab until explicitly pinned or applied.
use super::mix::{self, ROLES, TYPE};
use super::*;

fn swatch(hex: &str, size: f32) -> El {
    el().size(size, size)
        .radius(4.)
        .fill(hexc(hex))
        .border(1., c(0x414852))
}

fn source_card(s: &State, source: &Source, i: usize) -> El {
    let busy = s.editor.page.bank.busy();
    let pinned = s
        .editor
        .scene
        .media_refs
        .iter()
        .any(|r| r.file.starts_with(&source.study.digest));
    let thumb = if let Some(px) = &source.pixels {
        el().size(74., 52.)
            .radius(6.)
            .clip_rounded(6.)
            .fill(c(BG))
            .pixels_fit(px, rune::SurfaceFit::Fill)
    } else {
        row()
            .size(74., 52.)
            .radius(6.)
            .clip_rounded(6.)
            .border(1., c(EDGE))
            .child(el().grow(1.).h_full().fill(hexc(mix::color(&source.study, mix::PAPER))))
            .child(el().grow(1.).h_full().fill(hexc(mix::color(&source.study, mix::INK_ROLE))))
            .child(el().grow(1.).h_full().fill(hexc(mix::color(&source.study, mix::ACCENT))))
    };
    let chips = row()
        .center_y()
        .gap(4.)
        .child(swatch(mix::color(&source.study, mix::PAPER), 14.))
        .child(swatch(mix::color(&source.study, mix::INK_ROLE), 14.))
        .child(swatch(mix::color(&source.study, mix::ACCENT), 14.))
        .child(swatch(mix::color(&source.study, mix::LIGHT), 14.))
        .child(
            mono(
                format!(
                    "{} · {:.0}°",
                    mix::face(&source.study, "headline"),
                    source.study.angle
                ),
                11.,
                DIM,
            )
            .min_w(0.)
            .grow(1.)
            .truncate(),
        );
    let mut actions = row().center_y().gap(6.);
    if source.pixels.is_some() {
        actions = actions.child(
            button(
                format!("bank-pin-{i}"),
                if pinned { "Pinned" } else { "Pin to board" },
                Kind::Plain,
                !busy && !pinned,
                move |s| pin(s, i),
            )
            .h(26.)
            .px(9.),
        );
    }
    actions = actions.child(spacer()).child(
        button(
            format!("bank-remove-{i}"),
            "Remove",
            Kind::Plain,
            !busy,
            move |s| s.editor.page.bank.remove(i),
        )
        .h(26.)
        .px(9.),
    );
    row()
        .key(format!("bank-source-{i}"))
        .gap(10.)
        .padding(9.)
        .radius(10.)
        .fill(c(0x1d2228))
        .border(1., c(0x2b323b))
        .child(
            el()
                .size(74., 52.)
                .child(thumb)
                .child(
                    el().absolute(4., 4.)
                        .size(18., 18.)
                        .radius(9.)
                        .center()
                        .fill(c(BG).alpha(0.84))
                        .border(1., c(0x47515e))
                        .child(mono(format!("{}", i + 1), 10.5, INK)),
                ),
        )
        .child(
            col()
                .grow(1.)
                .min_w(0.)
                .gap(5.)
                .child(
                    row()
                        .center_y()
                        .gap(6.)
                        .child(
                            label(&source.study.title, 13.5, 600., INK)
                                .min_w(0.)
                                .grow(1.)
                                .truncate(),
                        )
                        .child(label(
                            if source.study.style.is_some() {
                                "Tokens"
                            } else {
                                "Image"
                            },
                            11.,
                            480.,
                            DIM,
                        )),
                )
                .child(chips)
                .child(label(&source.study.note, 11.5, 450., DIM).truncate())
                .child(actions),
        )
}

fn shelf(s: &State, w: f32, h: f32) -> El {
    let e = &s.editor;
    let b = &e.page.bank;
    let width = 414f32.min((w - 20.).max(300.));
    let height = (h - 96.).clamp(320., 504.);
    let x = if w > 860. { w - width - 16. } else { (w - width) * 0.5 };
    let y = (h - height - 76.).max(8.);

    let mut body = col()
        .key("bank-panel")
        .role("dialog")
        .label("Reference bank")
        .absolute(x.max(8.), y)
        .w(width)
        .h(height)
        .gap(8.)
        .px(12.)
        .py(12.)
        .radius(12.)
        .fill(c(chrome::MODAL_BG))
        .border(1., c(if b.hovering { 0x6ea8fe } else { 0x39414c }))
        .shadow(8., 27., Color::BLACK.alpha(0.55))
        .hit()
        .child(
            row()
                .center_y()
                .px(2.)
                .h(28.)
                .gap(8.)
                .child(chrome::glyph(chrome::BANK, 0x8fbfff))
                .child(label("Reference bank", 15., 580., INK).grow(1.))
                .child(label("Private until pinned", 11., 460., DIM))
                .child(
                    chrome::icon("close-bank", "Close reference bank", chrome::CLOSE, false, toggle)
                        .size(28., 28.),
                ),
        );

    let mut list = col()
        .key("bank-sources")
        .scroll(ScrollSpec::default())
        .min_h(0.)
        .grow(1.)
        .gap(8.);
    if b.sources.is_empty() && !b.busy() {
        let mut empty_actions = row()
            .center()
            .gap(8.)
            .child(button("bank-choose", "Choose files", Kind::Primary, true, files).h(32.).px(12.))
            .child(
                el().key("bank-samples")
                    .role("button")
                    .label("Try sample references")
                    .focusable(true)
                    .h(32.)
                    .px(12.)
                    .radius(8.)
                    .center()
                    .fill(c(RAISED))
                    .hover(c(HOVER))
                    .on_press(|s: &mut State, tx: &mut Tx| {
                        s.editor.page.bank.samples();
                        tx.wake_after(Duration::from_millis(20));
                    })
                    .child(label("Try samples", 13., 550., INK)),
            );
        if !e.scene.media_refs.is_empty() {
            empty_actions = empty_actions.child(
                button("bank-from-board", "From Moodboard", Kind::Plain, true, board_sources)
                    .h(32.)
                    .px(11.),
            );
        }
        list = list.child(
            col()
                .grow(1.)
                .center()
                .gap(10.)
                .px(16.)
                .child(chrome::glyph(chrome::BANK, DIM))
                .child(label("Drop images or style.json here", 14.5, 580., INK))
                .child(
                    label(
                        "Choose up to six references.",
                        12.5,
                        460.,
                        DIM,
                    )
                    .w(width - 64.),
                )
                .child(empty_actions),
        );
    } else {
        for (i, source) in b.sources.iter().enumerate() {
            list = list.child(source_card(s, source, i));
        }
        if b.busy() {
            list = list.child(
                row()
                    .key("bank-busy")
                    .h(34.)
                    .px(10.)
                    .radius(8.)
                    .center_y()
                    .gap(8.)
                    .fill(c(0x1b2027))
                    .child(el().size(7., 7.).radius(4.).fill(c(0x8fbfff)))
                    .child(label("Analyzing staged reference…", 12.5, 500., DIM)),
            );
        }
    }
    body = body.child(list);

    if !b.error.is_empty() {
        body = body.child(label(&b.error, 12., 520., FAIL).w(width - 28.));
    } else if !b.note.is_empty() {
        body = body.child(label(&b.note, 12., 500., PASS).w(width - 28.));
    }

    let ready = !b.sources.is_empty() && !b.busy();
    let has_sel = !e.selection().is_empty();
    let mut tools = row()
        .center_y()
        .gap(6.)
        .child(
            button("bank-add-files", "Add files", Kind::Plain, !b.busy() && b.sources.len() < LIMIT, files)
                .h(29.)
                .px(10.),
        );
    if b.sources.len() < 3 && !b.busy() {
        tools = tools.child(
            el().key("bank-add-samples")
                .role("button")
                .label("Load sample references")
                .focusable(true)
                .h(29.)
                .px(10.)
                .radius(8.)
                .center()
                .fill(c(RAISED))
                .hover(c(HOVER))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.editor.page.bank.samples();
                    tx.wake_after(Duration::from_millis(20));
                })
                .child(label("Samples", 12.5, 540., INK)),
        );
    }
    if !e.scene.media_refs.is_empty() && b.sources.len() < LIMIT && !b.busy() {
        tools = tools.child(
            button("bank-load-board", "Board", Kind::Plain, true, board_sources)
                .h(29.)
                .px(10.),
        );
    }
    tools = tools
        .child(spacer())
        .child(mono(format!("{}/{LIMIT}", b.sources.len()), 11.5, DIM));

    let sel_title = if has_sel {
        format!("Preview on {}", agent::target_name(e))
    } else {
        "Select layers to preview".into()
    };
    let release_row = row()
        .center_y()
        .gap(7.)
        .child(
            button("bank-release-sel", &sel_title, Kind::Plain, ready && has_sel, |s| {
                release(s, false)
            })
            .h(33.)
            .px(11.)
            .min_w(0.)
            .grow(1.),
        )
        .child(
            button(
                "bank-release-guide",
                "Design system",
                Kind::Primary,
                ready,
                |s| release(s, true),
            )
            .h(33.)
            .px(13.),
        );

    body.child(tools).child(release_row)
}

fn role_row(s: &State, proof: &Proof, r: usize) -> El {
    let sources = &s.editor.page.bank.sources;
    let allowed = proof.allowed[r];
    let enabled = proof.enabled[r];
    let chosen = proof.chosen[r].min(sources.len().saturating_sub(1));
    let study = &sources[chosen].study;

    let preview = if r == TYPE {
        label(mix::face(study, "headline"), 12., 540., if enabled { INK } else { DIM })
            .min_w(0.)
            .grow(1.)
            .truncate()
    } else {
        let hex = mix::color(study, r);
        row()
            .center_y()
            .gap(6.)
            .min_w(0.)
            .grow(1.)
            .child(swatch(hex, 15.))
            .child(mono(hex, 11.5, if enabled { INK } else { DIM }).truncate())
    };

    let mut picks = row().center_y().gap(4.);
    for i in 0..sources.len() {
        let active = enabled && chosen == i;
        picks = picks.child(
            el().key(format!("bank-role-{r}-src-{i}"))
                .role("button")
                .label(format!("Use source {} ({}) for {}", i + 1, sources[i].study.title, ROLES[r]))
                .focusable(allowed)
                .size(24., 24.)
                .radius(6.)
                .center()
                .fill(c(if active { 0x2c415f } else { RAISED }))
                .hover(c(if allowed { HOVER } else { RAISED }))
                .border(1., c(if active { 0x7cb3ff } else { EDGE }))
                .on_press(move |s: &mut State| {
                    let b = &mut s.editor.page.bank;
                    let sources = &b.sources;
                    if let Some(p) = b.proof.as_mut()
                        && p.allowed[r]
                        && i < sources.len()
                    {
                        p.enabled[r] = true;
                        p.chosen[r] = i;
                        p.remix(sources);
                    }
                })
                .child(mono(
                    format!("{}", i + 1),
                    11.,
                    if active { 0xf0f6ff } else if allowed { INK } else { DIM },
                )),
        );
    }

    row()
        .key(format!("bank-role-{r}"))
        .h(38.)
        .px(9.)
        .radius(9.)
        .center_y()
        .gap(8.)
        .fill(c(if enabled { 0x1d232b } else { 0x161a1f }))
        .border(1., c(if enabled { 0x35404d } else { 0x252b33 }))
        .child(
            el().key(format!("bank-toggle-{r}"))
                .role("button")
                .label(format!("Toggle {}", ROLES[r]))
                .focusable(allowed)
                .w(66.)
                .h(26.)
                .px(8.)
                .radius(6.)
                .center_y()
                .gap(6.)
                .fill(c(if enabled { 0x293b52 } else { RAISED }))
                .hover(c(if allowed { HOVER } else { RAISED }))
                .on_press(move |s: &mut State| {
                    let b = &mut s.editor.page.bank;
                    let sources = &b.sources;
                    if let Some(p) = b.proof.as_mut() && p.allowed[r] {
                        p.enabled[r] = !p.enabled[r];
                        p.remix(sources);
                    }
                })
                .child(
                    el().size(8., 8.)
                        .radius(4.)
                        .fill(c(if enabled { 0x8fbfff } else { 0x48515c })),
                )
                .child(label(ROLES[r], 12.5, 580., if enabled { INK } else { DIM })),
        )
        .child(preview)
        .child(picks)
}

fn proof_modal(s: &State, proof: &Proof, w: f32, h: f32) -> El {
    let e = &s.editor;
    let b = &e.page.bank;
    let mw = (w - 44.).clamp(540., 770.);
    let mh = (h - 52.).clamp(410., 548.);
    let left = ((w - mw) * 0.5).max(8.);
    let top = ((h - mh) * 0.5).max(8.);

    let preview_w = (mw * 0.48).clamp(240., 356.);
    let preview_h = (mh - 176.).clamp(190., 320.);
    let scene = if proof.comparing { &proof.before } else { &proof.after };
    let pack = if proof.comparing { &proof.base } else { &proof.pack };
    let bounds = proof.before.export_bounds();
    let canvas = workspace::artwork_in(scene, pack, preview_w, preview_h, bounds);

    let contrast_fails = proof.pack.contrast().iter().filter(|c| !c.passes()).count();
    let summary = if proof.guide {
        if contrast_fails == 0 {
            "All WCAG AA contrast checks pass".into()
        } else {
            format!("{contrast_fails} contrast check(s) failing — adjust Ink, Paper, or Accent")
        }
    } else if proof.changed == 0 {
        "No layers changed yet".into()
    } else {
        format!(
            "{} layer{} affected · Original untouched until Apply",
            proof.changed,
            if proof.changed == 1 { "" } else { "s" }
        )
    };

    let has_sel = !e.selection().is_empty();
    let title = if proof.guide {
        "Design system preview".into()
    } else {
        format!("Selection preview · {}", agent::target_name(e))
    };

    let header = row()
        .center_y()
        .h(30.)
        .gap(8.)
        .child(chrome::glyph(chrome::BANK, 0xff9865))
        .child(label(title, 15., 610., INK).min_w(0.).grow(1.).truncate())
        .child(
            row()
                .gap(4.)
                .child(
                    button(
                        "bank-mode-sel",
                        "Selection",
                        if !proof.guide { Kind::Selected } else { Kind::Plain },
                        has_sel,
                        |s| release(s, false),
                    )
                    .h(28.)
                    .px(10.),
                )
                .child(
                    button(
                        "bank-mode-guide",
                        "Design system",
                        if proof.guide { Kind::Selected } else { Kind::Plain },
                        true,
                        |s| release(s, true),
                    )
                    .h(28.)
                    .px(10.),
                ),
        )
        .child(
            chrome::icon("close-bank-proof", "Close preview", chrome::CLOSE, false, |s, tx| {
                s.editor.page.bank.proof = None;
                minimize(s);
                tx.blur();
            })
            .size(28., 28.),
        );

    let left_col = col()
        .w(preview_w)
        .gap(8.)
        .child(canvas)
        .child(
            row()
                .center_y()
                .gap(8.)
                .child(
                    button(
                        "bank-compare",
                        if proof.comparing { "Show preview" } else { "Compare original" },
                        if proof.comparing { Kind::Selected } else { Kind::Plain },
                        true,
                        |s| {
                            if let Some(p) = s.editor.page.bank.proof.as_mut() {
                                p.comparing = !p.comparing;
                            }
                        },
                    )
                    .h(28.)
                    .px(10.),
                )
                .child(label(
                    if proof.comparing {
                        "Showing original"
                    } else if proof.specimen {
                        "Specimen preview"
                    } else {
                        "Live preview"
                    },
                    11.5,
                    500.,
                    DIM,
                )),
        )
        .child(label(
            summary,
            12.,
            500.,
            if proof.guide && contrast_fails > 0 { FAIL } else { DIM },
        ));

    let mut roles = col().grow(1.).min_w(0.).gap(7.);
    let mut legend = row().center_y().gap(6.);
    for (i, src) in b.sources.iter().enumerate() {
        legend = legend.child(
            row()
                .px(7.)
                .h(22.)
                .radius(6.)
                .center_y()
                .gap(4.)
                .fill(c(0x1b2027))
                .child(mono(format!("{}", i + 1), 10.5, 0x8fbfff))
                .child(label(&src.study.title, 11., 500., DIM).max_w(82.).truncate()),
        );
    }
    roles = roles
        .child(label("Pick what to take from each reference", 12.5, 560., INK))
        .child(legend);
    for r in 0..ROLES.len() {
        roles = roles.child(role_row(s, proof, r));
    }

    let err_msg = if !proof.error.is_empty() {
        &proof.error
    } else {
        &b.error
    };
    let can_apply = proof.changed > 0
        && proof.error.is_empty()
        && (!proof.guide || contrast_fails == 0);
    let apply_label = if proof.guide {
        "Update design system"
    } else {
        "Apply to selection"
    };

    let mut card = col()
        .key("bank-proof")
        .role("dialog")
        .label("Reference mix preview")
        .absolute(left, top)
        .w(mw)
        .h(mh)
        .gap(11.)
        .px(16.)
        .py(14.)
        .radius(16.)
        .fill(c(0x14181d))
        .border(1., c(0x414a56))
        .shadow(10., 32., Color::BLACK.alpha(0.65))
        .hit()
        .child(header)
        .child(
            row()
                .grow(1.)
                .min_h(0.)
                .gap(14.)
                .child(left_col)
                .child(roles),
        );
    if !err_msg.is_empty() {
        card = card.child(label(err_msg, 12., 520., FAIL));
    }
    card = card.child(
        row()
            .center_y()
            .gap(8.)
            .child(
                button("bank-back", "Back to bank", Kind::Plain, true, |s| {
                    s.editor.page.bank.proof = None;
                    s.editor.page.bank.error.clear();
                })
                .h(32.)
                .px(12.),
            )
            .child(
                button("bank-discard", "Discard", Kind::Plain, true, |s| {
                    s.editor.page.bank.proof = None;
                    minimize(s);
                })
                .h(32.)
                .px(12.),
            )
            .child(spacer())
            .child(
                button("bank-apply", apply_label, Kind::Primary, can_apply, apply)
                    .h(32.)
                    .px(14.),
            ),
    );

    el().key("bank-scrim")
        .absolute(0., 0.)
        .size(w, h)
        .fill(Color::BLACK.alpha(0.52))
        .on_press(|s: &mut State| {
            s.editor.page.bank.proof = None;
            minimize(s);
        })
        .child(chrome::arrive(s, card, 8.))
}

pub(in crate::view) fn overlay(s: &State, mut root: El, w: f32, h: f32) -> El {
    let b = &s.editor.page.bank;
    if b.hovering && !b.open {
        let bw = 340f32.min((w - 24.).max(220.));
        root = root.child(
            row()
                .key("bank-drop-hint")
                .absolute(((w - bw) * 0.5).max(8.), (h - 118.).max(12.))
                .w(bw)
                .h(40.)
                .px(14.)
                .radius(12.)
                .center()
                .gap(8.)
                .fill(c(0x182230))
                .border(1.5, c(0x6ea8fe))
                .shadow(6., 20., Color::BLACK.alpha(0.5))
                .child(chrome::glyph(chrome::BANK, 0x8fbfff))
                .child(label("Drop into Reference bank · Private until pinned", 12.5, 560., INK)),
        );
    }
    if !b.open {
        return root;
    }
    if let Some(proof) = &b.proof {
        root.child(proof_modal(s, proof, w, h))
    } else {
        root.child(chrome::arrive(s, shelf(s, w, h), 6.))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::Document;

    fn test_state() -> State {
        let mut s = State::new(Document::new(Path::new("test/style.json"), editorial_warm()), false);
        s.editor.scene = crate::brand::board().expect("brand board");
        s
    }

    #[test]
    fn samples_mix_independently_and_keep_originals_until_applied() {
        let mut s = test_state();
        let first_frame = s.editor.scene.order[0];
        s.editor.sel = Some(first_frame);
        let original_scene = serde_json::to_string(&s.editor.scene).unwrap();
        let original_pack = s.pack().clone();

        preview(&mut s, false);
        assert_eq!(s.editor.page.bank.sources.len(), 3);
        assert_eq!(
            serde_json::to_string(&s.editor.scene).unwrap(),
            original_scene,
            "staging samples must not edit the scene"
        );
        assert!(s.editor.scene.media_refs.is_empty(), "staging samples must not pin to moodboard");

        release(&mut s, false);
        let proof = s.editor.page.bank.proof.as_mut().expect("selection proof");
        proof.chosen[mix::INK_ROLE] = 0;
        proof.chosen[mix::ACCENT] = 1;
        proof.chosen[mix::PAPER] = 2;
        {
            let b = &mut s.editor.page.bank;
            let sources = &b.sources;
            b.proof.as_mut().unwrap().remix(sources);
        }
        assert!(s.editor.page.bank.proof.as_ref().unwrap().changed > 0);
        assert_eq!(
            serde_json::to_string(&s.editor.scene).unwrap(),
            original_scene,
            "preview must leave live scene untouched"
        );
        assert_eq!(*s.pack(), original_pack, "selection preview must leave project tokens untouched");
    }

    #[test]
    fn guide_preview_checks_contrast_and_stays_isolated_from_selection() {
        let mut s = test_state();
        preview(&mut s, true);
        let proof = s.editor.page.bank.proof.as_ref().expect("guide proof");
        assert!(proof.guide);
        assert!(proof.changed > 0);
        assert!(
            proof.pack.contrast().iter().all(|c| c.passes()),
            "default mixed sample guide should pass WCAG AA contrast"
        );
    }

    #[test]
    fn stale_scene_edit_blocks_apply() {
        let mut s = test_state();
        let target = s.editor.scene.order[0];
        s.editor.sel = Some(target);
        preview(&mut s, false);
        release(&mut s, false);
        // Mutate live target behind the preview's back
        s.editor.scene.nodes[target].fill = "#123456".into();
        apply(&mut s);
        assert!(
            s.editor.page.bank.proof.is_some(),
            "apply must refuse stale preview when target changed"
        );
        assert!(s.editor.page.bank.error.contains("changed"));
    }
}
