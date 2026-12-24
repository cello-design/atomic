use super::*;
use chrome::{glyph, icon};

pub(in crate::view) fn header(s: &State, w: f32, leading: f32, trailing: f32, top_inset: f32) -> El {
    let count = tab_count(s);
    let dirty = s.dirty() || s.editor.changed;
    let bar_h = 44. + top_inset;
    let sleeping = s.shell.prefs.gaming_sleep_mode;
    // The project strip is decoration, independent of live artwork.
    let live_backdrop = false;
    let accent_hex = s.pack().palette.accent.as_str();
    let mut bar = row()
        .key("project-strip")
        .w_full()
        .h(bar_h)
        .pt(top_inset)
        .center_y()
        .gap(4.)
        // Windows draws `- ☐ ×` caption buttons on the trailing edge and leaves leading at zero:
        // give the logo breathing room from the rounded corner and the last control clearance.
        .pl(leading + if leading > 0. { 10. } else { 14. })
        .pr(trailing + if trailing > 0. { 14. } else { 10. })
        .border_sides([0., 0., 1., 0.], Color::srgb_u8(255, 255, 255).alpha(0.06))
        .window_drag()
        .child(chrome::tip(
            el().key("open-home")
                .role("button")
                .label("Home")
                .focusable(true)
                .size(30., 30.)
                .center()
                .radius(7.)
                .hover(Color::srgb_u8(255, 255, 255).alpha(0.09))
                .on_press(|s: &mut State, tx: &mut Tx| home::open(s, tx))
                .child(rune::canvas(crate::brand::header_brand_shape()).size(24., 24.)),
            "open-home",
            "Home",
        ));
    let avail = (w - 390. - leading - trailing).max(260.);
    let slots = (avail / 152.).floor().max(2.) as usize;
    let first = s.shell.active.saturating_sub(slots - 1);
    let width = (avail / (count.min(slots) as f32)).clamp(126., 212.);
    for (i, p) in tabs(s).skip(first).take(slots) {
        let selected = s.shell.active == i;
        let name = title(&p.editor.file);
        // One key per tab, never shared by whichever tab is active: a shared key let the
        // tooltip keep the previous tab's path when the selection moved under the pointer.
        let key = tab_key(p.tab_id);
        let mut tab = row()
            .h(34.)
            .w(width)
            .px(10.)
            .center_y()
            .gap(7.)
            .key(&key)
            .radius(7.)
            .fill(if selected {
                Color::srgb_u8(24, 30, 42).alpha(0.76)
            } else {
                Color::srgb_u8(16, 20, 30).alpha(0.32)
            })
            .border(
                1.,
                if selected {
                    Color::srgb_u8(94, 118, 148).alpha(0.42)
                } else {
                    Color::srgb_u8(255, 255, 255).alpha(0.0)
                },
            )
            .hover(Color::srgb_u8(255, 255, 255).alpha(0.09))
            .role("tab")
            .label(&name)
            .focusable(true)
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if i == s.shell.active {
                    show(s, Menu::Files, tx)
                } else {
                    dismiss(s, tx);
                    activate(s, i);
                }
            })
            .on_secondary_press(move |s: &mut State, _, tx| {
                if activate(s, i) {
                    show(s, Menu::Files, tx)
                }
            });
        if p.dirty()
            || p.editor.changed
            || p.editor.peer.is_some()
            || p.editor.pending.is_some()
            || p.editor.job.is_some()
        {
            let (status, ink) = if p.editor.pending.as_ref().is_some_and(|q| q.ready()) {
                ("Reply ready", PASS)
            } else if p.editor.pending.is_some() || p.editor.job.is_some() {
                ("Working", 0x73b6fa)
            } else if p.editor.changed || p.dirty() {
                ("Unsaved", 0xff865d)
            } else {
                ("Sharing", PASS)
            };
            tab = tab.child(el().size(7., 7.).radius(4.).fill(c(ink)).label(status));
        }
        tab = tab.child(
            label(
                name,
                13.,
                if selected { 600. } else { 480. },
                if selected { INK } else { 0xa6b1be },
            )
            .min_w(0.)
            .grow(1.)
            .truncate(),
        );
        if selected {
            tab = tab.child(
                icon(
                    "close-tab",
                    "Close project",
                    chrome::CLOSE,
                    false,
                    close_active,
                )
                .size(24., 24.)
                .fill(Color::srgb_u8(24, 30, 42).alpha(0.0)),
            );
        }
        let info = p
            .editor
            .file
            .parent()
            .unwrap_or(Path::new(""))
            .display()
            .to_string();
        bar = bar.child(chrome::tip(tab, &key, &info));
    }
    bar = bar.child(
        icon(
            "add-project",
            "New or open project",
            chrome::PLUS,
            false,
            |s, tx| show(s, Menu::Projects, tx),
        )
        .fill(Color::srgb_u8(16, 20, 30).alpha(0.0)),
    );
    if count > slots {
        bar = bar.child(label(
            format!("{}/{}", s.shell.active + 1, count),
            12.,
            500.,
            DIM,
        ));
    }
    bar = bar.child(spacer());
    if sleeping {
        let wake_pill = row()
            .key("gaming-sleep-wake-pill")
            .role("button")
            .label("Wake GPU")
            .focusable(true)
            .center_y()
            .h(28.)
            .px(10.)
            .gap(6.)
            .radius(14.)
            .fill(c(0x1f2b38))
            .border(1., c(0x4a6b8c))
            .hover(c(0x2b3c4e))
            .on_press(|s: &mut State, tx: &mut Tx| {
                navigation::wake_from_gaming_sleep(s);
                tx.instant();
            })
            .child(el().size(6., 6.).radius(3.).fill(c(PASS)))
            .child(label("Wake GPU", 11.5, 580., 0xdceaff));
        bar = bar.child(chrome::tip(
            wake_pill,
            "gaming-sleep-wake-pill",
            "Gaming / Sleep Mode active · Click to wake GPU & shaders",
        ));
    }
    if let Some((i,p))=tabs(s).find(|(_,tab)|tab.editor.pending.as_ref().is_some_and(|job|job.unread())){
        let job=p.editor.pending.as_ref().unwrap();
        let tid=p.tab_id;
        let hint=if i==s.shell.active{format!("{} · Ready",job.target())}else{format!("{} · Ready",title(&p.editor.file))};
        bar=bar.child(row().key("ready-nudge").center_y().h(30.).px(10.).max_w(172.).gap(7.).radius(15.)
            .role("button").focusable(true).label(&hint)
            .fill(c(0x16342b)).hover(c(0x24483e)).on_press(move|s:&mut State,tx:&mut Tx|{
                 let i=tabs(s).find(|(_,v)|v.tab_id==tid).map(|(i,_)|i);
                 if let Some(i)=i && activate(s,i){agent::review(s,tx);}
            }).child(el().size(7.,7.).radius(4.).fill(c(0x89ecc0)))
            .child(label(hint,12.,550.,0xa1f2cf).min_w(0.).truncate()));
    }
    if let Some(act) = s.editor.page.latest_activity.as_ref() {
        let prov = if act.provider.is_empty() {
            "Agent"
        } else {
            act.provider.as_str()
        };
        let pg_id = act.page_id.clone();
        let pg_name = act.page_name.clone();
        let pill_text = "Show edits".to_owned();
        let tip_text = format!(
            "Unread edit by {prov} on '{}' · Click to inspect edited layers{}",
            act.page_name,
            if act.summary.is_empty() {
                String::new()
            } else {
                format!(" ({})", act.summary)
            }
        );
        let status_summary = if act.summary.is_empty() {
            if act.page_name.is_empty() {
                "Edited layers highlighted in sidebar".to_owned()
            } else {
                format!("Edited '{}' · changed layers highlighted", act.page_name)
            }
        } else {
            act.summary.clone()
        };
        let prov_copy = prov.to_owned();
        let capsule = row()
            .key("provider-activity-capsule")
            .role("button")
            .label(&pill_text)
            .focusable(true)
            .center_y()
            .h(28.)
            .px(10.)
            .max_w(260.)
            .gap(6.)
            .radius(14.)
            .fill(Color::srgb_u8(31, 38, 48).alpha(0.94))
            .border(1., Color::srgb_u8(68, 81, 98).alpha(0.65))
            .hover(c(0x303b4d))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                match project::switch_page(s, &pg_id) {
                    Ok(()) => {
                        project::load_page_edit_markers(s, &pg_id, &pg_name, Some(&prov_copy));
                        s.editor.page.page_activity.remove(&pg_id);
                        project::acknowledge_activity(s);
                        s.status = format!("✦ {prov_copy}: {status_summary}");
                        s.tone = Tone::Good;
                    }
                    Err(err) => {
                        editor::report(s, Err(err));
                    }
                }
                tx.instant();
            })
            .child(el().size(6., 6.).radius(3.).fill(c(0x8bbaff)))
            .child(label(pill_text, 11.5, 580., 0xdceaff).min_w(0.).truncate());
        bar = bar.child(chrome::tip(capsule, "provider-activity-capsule", &tip_text));
    }
    if let Some(upd) = s.shell.update.as_ref()
        && upd.should_show_capsule()
        && !s.shell.update_postponed
    {
        let countdown_secs = s.shell.update_countdown_until.map(|d| {
            d.saturating_duration_since(std::time::Instant::now())
                .as_secs()
                .min(99) as u8
        });
        let pill_text = upd.capsule_label(countdown_secs);
        let failed = upd.phase == crate::updater::UpdatePhase::Error || upd.failed_machine_count() > 0;
        let fill_col = if failed { 0x3f2026 } else { 0x263b32 };
        let hover_col = if failed { 0x522931 } else { 0x314d41 };
        let ink_col = if failed { 0xffb3ba } else { 0xf0f6f3 };
        let btn = if countdown_secs.is_some() {
            row()
                .key("header-update-capsule")
                .role("button")
                .label(&pill_text)
                .focusable(true)
                .center_y()
                .h(28.)
                .px(9.)
                .gap(6.)
                .radius(14.)
                .fill(c(fill_col))
                .hover(c(hover_col))
                .on_press(|s: &mut State| {
                    s.shell.update_dialog = true;
                })
                .child(chrome::glyph_sized(chrome::UPDATE_UP, ink_col, 16.))
                .child(label(&pill_text, 11.5, 580., ink_col))
        } else {
            el().key("header-update-capsule")
                .role("button")
                .label(&pill_text)
                .focusable(true)
                .size(28., 28.)
                .center()
                .radius(14.)
                .fill(c(fill_col))
                .hover(c(hover_col))
                .on_press(|s: &mut State| {
                    s.shell.update_dialog = true;
                })
                .child(chrome::glyph_sized(chrome::UPDATE_UP, ink_col, 18.))
        };
        bar = bar.child(chrome::tip(btn, "header-update-capsule", &pill_text));
    }
    if dirty {
        bar = bar.child(
            icon("save", "Save version", chrome::SAVE, false, |s, _| {
                editor::save(s)
            })
            .fill(Color::srgb_u8(16, 20, 30).alpha(0.0)),
        );
    }
    let (_, name, image) = picker::SPACES
        .iter()
        .find(|(tab, _, _)| *tab == s.editor.tab)
        .unwrap();
    let fg = bar
        .child(chrome::tip(
            el().key("ask")
                .role("button")
                .label(if s.editor.pending.is_some() {
                    "Review agent request"
                } else {
                    "Ask an agent"
                })
                .focusable(true)
                .size(26., 26.)
                .center()
                .radius(7.)
                .hover(Color::srgb_u8(255, 255, 255).alpha(0.09))
                .on_press(navigation::toggle_ask)
                .child(chrome::glyph_sized(chrome::AGENT, if s.editor.ask || s.editor.pending.is_some() {
                    chrome::FOCUS_RING
                } else {
                    INK
                },20.)),
            "ask",
            if s.editor.pending.is_some() {
                "Review agent request"
            } else {
                "Ask an agent"
            },
        ))
        .child(
            row()
                .key("spaces")
                .role("button")
                .label(format!("Workspace · {name}"))
                .focusable(true)
                .center_y()
                .px(9.)
                .gap(7.)
                .h(32.)
                .radius(7.)
                .fill(Color::srgb_u8(24, 30, 42).alpha(0.72))
                .border(1., Color::srgb_u8(94, 118, 148).alpha(0.34))
                .hover(Color::srgb_u8(255, 255, 255).alpha(0.10))
                .on_press(|s: &mut State, tx: &mut Tx| show(s, Menu::Spaces, tx))
                .child(glyph(image, 0xb4d6ff))
                .child(label(*name, 13., 570., INK))
                .child(glyph(chrome::CHEVRON, DIM)),
        )
        .child(
            icon("settings", "Settings", chrome::SLIDERS, false, |s, tx| {
                section(s, Section::Canvas, tx)
            })
            .fill(Color::srgb_u8(16, 20, 30).alpha(0.0)),
        );
    let mut strip_backdrop = el()
        .key("project-strip-backdrop")
        .absolute(0., 0.)
        .size(w, bar_h)
        .fill(c(0x0b0e16));
    if !sleeping {
        strip_backdrop =
            strip_backdrop.shader(crate::shaders::topbar_shader(accent_hex, live_backdrop));
    }
    el().key("project-strip-wrap")
        .w_full()
        .h(bar_h)
        .fill(c(0x0b0e16))
        .child(strip_backdrop)
        .child(fg)
}
pub(in crate::view) fn overlay(s: &State, root: El, w: f32, h: f32) -> El {
    let mut root = bank::overlay(s,root,w,h);
    if let Some(overlay) = picker::dialog(s, w, h) {
        root = root.child(overlay)
    }
    if s.shell.palette.open {
        root = root.child(crate::view::palette::overlay(&s.shell.palette, w, h));
    }
    if s.editor.help_open() {
        root = root.child(crate::view::keymap::overlay(s, w, h));
    }
    if s.shell.update_dialog
        && let Some(upd) = s.shell.update.as_ref()
    {
        root = root.child(update_machines_dialog(s, upd, w, h));
    }
    if s.shell.onboarding.open {
        root = root.child(crate::view::onboarding::overlay(s, w, h));
    } else if !s.shell.left.is_empty() {
        root = root.child(recovery_dialog(s, w, h));
    }
    root
}

/// Offers unsaved work from a window that ended early. Closing it keeps the copies for the next start.
fn recovery_dialog(s: &State, w: f32, h: f32) -> El {
    let mut list = col().gap(6.);
    for (i, left) in s.shell.left.iter().enumerate() {
        list = list.child(
            row().key(format!("recovery-{i}")).px(12.).py(8.).gap(8.).center_y().radius(8.)
                .fill(c(0x1c2129)).border(1., c(EDGE))
                .child(
                    col().grow(1.).min_w(0.).gap(1.)
                        .child(label(&left.name, 13., 580., INK).truncate())
                        .child(label(&left.when, 12., 480., DIM)),
                )
                .child(button(format!("recovery-discard-{i}"), "Discard", Kind::Plain, true, move |s| {
                    project::recover::discard(s, i);
                }).h(30.).px(12.))
                .child(button(format!("recovery-restore-{i}"), "Restore", Kind::Primary, true, move |s| {
                    project::recover::bring_back(s, i);
                }).h(30.).px(12.)),
        );
    }
    let card = col().key("recovery-dialog").role("dialog").label("Restore unsaved edits?").hit()
        .w(460.).max_h(h - 80.).px(20.).py(18.).gap(12.).radius(12.)
        .fill(c(0x161a20)).border(1., c(0x313a47)).shadow(16., 36., c(0x000000).alpha(0.6))
        .child(
            row().center_y()
                .child(label("Restore unsaved edits?", 17., 650., INK).grow(1.))
                .child(icon("close-recovery", "Decide later", chrome::CLOSE, false, |s, _| s.shell.left.clear()).size(26., 26.)),
        )
        .child(label("Atomic closed before these were saved. Restoring doesn't change your saved files.", 12.5, 480., DIM).wrap())
        .child(list);
    el().key("recovery-backdrop").absolute(0., 0.).size(w, h).center()
        .fill(Color::BLACK.alpha(0.55)).on_press(|_: &mut State| {}).child(card)
}

fn update_machines_dialog(s: &State, upd: &crate::updater::UpdateStatus, w: f32, h: f32) -> El {
    let pending = upd.pending_machine_count();
    let title_txt = if pending > 1 {
        format!("Update {pending} machines?")
    } else if !upd.downloaded_version.is_empty() {
        format!("Update Atomic to {}?", upd.downloaded_version)
    } else if !upd.available_version.is_empty() {
        format!("Update Atomic to {}?", upd.available_version)
    } else {
        "Update Atomic?".into()
    };
    let dirty = (!s.shell.no_tabs && (s.dirty() || s.editor.changed))
        || s.shell.parked.iter().any(|t| t.dirty() || t.editor.changed);
    let exe = upd.executable.clone();
    let ready = upd.ready_to_restart();

    let mut card = col()
        .key("update-machines-dialog")
        .hit()
        .w(460.)
        .px(20.)
        .py(18.)
        .gap(12.)
        .radius(12.)
        .fill(c(0x161a20))
        .border(1., c(0x313a47))
        .shadow(16., 36., c(0x000000).alpha(0.6))
        .child(
            row()
                .center_y()
                .child(label(title_txt, 17., 650., INK).grow(1.))
                .child(
                    icon("close-update-dialog", "Close", chrome::CLOSE, false, |s, _| {
                        s.shell.update_dialog = false;
                    })
                    .size(26., 26.),
                ),
        )
        .child(
            label(
                format!("Running build {}", crate::updater::BUILD_SHA),
                12.,
                480.,
                DIM,
            ),
        );

    if !upd.machines.is_empty() {
        let mut mlist = col().gap(6.);
        for m in &upd.machines {
            let dot = match m.status {
                crate::updater::MachineUpdateStatus::Done
                | crate::updater::MachineUpdateStatus::UpToDate => PASS,
                crate::updater::MachineUpdateStatus::Failed => FAIL,
                crate::updater::MachineUpdateStatus::ReadyToRestart => 0x6ce3ad,
                crate::updater::MachineUpdateStatus::Updating => 0x67b6ff,
                crate::updater::MachineUpdateStatus::Available => 0xf5c451,
            };
            let ver = if !m.current_version.is_empty() && !m.target_version.is_empty() && m.current_version != m.target_version {
                format!("{} → {}", m.current_version, m.target_version)
            } else if !m.target_version.is_empty() {
                m.target_version.clone()
            } else {
                m.platform.clone()
            };
            let m_id_retry = m.id.clone();
            let remote_cmd = upd
                .remote_command
                .clone()
                .or_else(|| s.shell.prefs.remote_update_hook.clone());
            let target_ver_retry = m.target_version.clone();
            let mut mrow = row()
                .key(format!("update-machine-{}", m.id))
                .h(38.)
                .px(10.)
                .gap(8.)
                .center_y()
                .radius(8.)
                .fill(c(0x1c2129))
                .border(1., c(EDGE))
                .child(el().size(7., 7.).radius(4.).fill(c(dot)))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(1.)
                        .child(label(&m.label, 12.5, 580., INK).truncate())
                        .child(label(ver, 11.5, 480., DIM).truncate()),
                )
                .child(label(m.status.label(), 11., 560., 0xb8c5d6));
            if m.status == crate::updater::MachineUpdateStatus::Failed
                && !m.is_local
                && let Some(cmd) = remote_cmd
            {
                mrow = mrow.child(
                    button(
                        format!("update-retry-{}", m.id),
                        "Retry",
                        Kind::Plain,
                        s.shell.update_job.is_none(),
                        move |s| {
                            if let Some(u) = s.shell.update.as_mut() {
                                if let Some(row_m) = u.machines.iter_mut().find(|x| x.id == m_id_retry) {
                                    row_m.status = crate::updater::MachineUpdateStatus::Updating;
                                    row_m.detail = None;
                                }
                                u.message = None;
                            }
                            s.shell.update_job = Some(crate::updater::spawn_remote_update(
                                &cmd,
                                vec![m_id_retry.clone()],
                                target_ver_retry.clone(),
                            ));
                        },
                    )
                    .h(22.)
                    .px(8.),
                );
            }
            mlist = mlist.child(mrow);
        }
        card = card.child(mlist);
    }

    if !upd.release_notes.is_empty() {
        let mut notes = col()
            .gap(4.)
            .px(10.)
            .py(8.)
            .radius(8.)
            .fill(c(0x12161b))
            .child(label("WHAT'S NEW", 10., 640., DIM));
        for line in upd.release_notes.iter().take(6) {
            notes = notes.child(label(format!("• {line}"), 12., 460., 0xc8d2de).wrap());
        }
        card = card.child(notes);
    }

    if let Some(msg) = &upd.message {
        card = card.child(label(msg, 12., 500., FAIL).wrap());
    }

    if dirty && ready {
        card = card.child(
            row()
                .px(10.)
                .py(7.)
                .radius(7.)
                .fill(c(0x2b2214))
                .border(1., c(0x614921))
                .child(
                    label(
                        "You have unsaved edits. Save & Restart keeps your work intact before relaunching.",
                        11.5,
                        500.,
                        0xf7d794,
                    )
                    .wrap(),
                ),
        );
    }

    let exe_save = exe.clone();
    let remote_cmd_all = upd
        .remote_command
        .clone()
        .or_else(|| s.shell.prefs.remote_update_hook.clone());
    let pending_remote_ids: Vec<String> = upd
        .machines
        .iter()
        .filter(|m| {
            !m.is_local
                && matches!(
                    m.status,
                    crate::updater::MachineUpdateStatus::Available
                        | crate::updater::MachineUpdateStatus::Failed
                )
        })
        .map(|m| m.id.clone())
        .collect();
    let target_ver_all = if !upd.downloaded_version.is_empty() {
        upd.downloaded_version.clone()
    } else {
        upd.available_version.clone()
    };
    let mut actions = row().gap(8.).pt(4.).child(spacer()).child(
        button("update-later", "Later", Kind::Plain, true, |s| {
            s.shell.update_dialog = false;
            s.shell.update_postponed = true;
            s.shell.update_countdown_until = None;
        })
        .h(32.)
        .px(12.),
    );
    if !pending_remote_ids.is_empty()
        && let Some(cmd) = remote_cmd_all
    {
        let ids_run = pending_remote_ids.clone();
        actions = actions.child(
            button(
                "update-remote-machines",
                &format!("Update {} remote", pending_remote_ids.len()),
                Kind::Plain,
                s.shell.update_job.is_none(),
                move |s| {
                    if let Some(u) = s.shell.update.as_mut() {
                        for m in &mut u.machines {
                            if ids_run.contains(&m.id) {
                                m.status = crate::updater::MachineUpdateStatus::Updating;
                                m.detail = None;
                            }
                        }
                        u.message = None;
                    }
                    s.shell.update_job = Some(crate::updater::spawn_remote_update(
                        &cmd,
                        ids_run.clone(),
                        target_ver_all.clone(),
                    ));
                },
            )
            .h(32.)
            .px(12.),
        );
    }
    if !ready {
        let page = upd.download_page();
        actions = actions.child(
            button("update-download", "Download", Kind::Primary, true, move |s| {
                editor::report(
                    s,
                    crate::preview_server::open_web_page(&page)
                        .map(|()| "Opened the download page in your browser".into()),
                );
            })
            .h(32.)
            .px(14.),
        );
    } else if dirty {
        actions = actions.child(
            button("update-save-restart", "Save & Restart", Kind::Primary, true, move |s| {
                if !navigation::save_all(s) {
                    s.shell.update_dialog = false;
                    return;
                }
                match crate::updater::relaunch_local(exe_save.as_ref(), Some(&s.editor.file)) {
                    Ok(()) => std::process::exit(0),
                    Err(err) => editor::report(s, Err(err)),
                }
            })
            .h(32.)
            .px(14.),
        );
    } else {
        actions = actions.child(
            button("update-restart-now", "Update & Restart", Kind::Primary, true, move |s| {
                match crate::updater::relaunch_local(exe.as_ref(), Some(&s.editor.file)) {
                    Ok(()) => std::process::exit(0),
                    Err(err) => editor::report(s, Err(err)),
                }
            })
            .h(32.)
            .px(14.),
        );
    }
    card = card.child(actions);

    el().key("update-machines-backdrop")
        .absolute(0., 0.)
        .size(w, h)
        .center()
        .fill(Color::BLACK.alpha(0.55))
        .on_press(|s: &mut State| {
            s.shell.update_dialog = false;
        })
        .child(card)
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(super) enum Section {
    #[default]
    Canvas,
    Projects,
    ExportPreview,
    Keys,
    Devices,
    Help,
}
use Section::*;
pub(super) const SECTIONS: [(Section, &str, &str, &str); 6] = [
    (
        Canvas,
        "Canvas",
        chrome::CANVAS,
        "grid dots, compact layers, icon hints, tooltips, reduce motion, animation, telemetry, diagnostic, log, gaming, sleep, gpu, memory, theme, preset, onboarding",
    ),
    (
        Projects,
        "Recent projects",
        chrome::FOLDER,
        "folders and local history",
    ),
    (
        ExportPreview,
        "Export & Preview",
        chrome::EXPORT,
        "preview browser, chrome, edge, safari, arc, firefox, custom, export, html, prototype, decision, secret, key, hosted, sota, compute",
    ),
    (
        Keys,
        "Keyboard shortcuts",
        chrome::PANEL,
        "commands, search, keys, drawing tools",
    ),
    (
        Devices,
        "Collaboration",
        chrome::DEVICES,
        "connect Mac PC, render, sharing, agents and local sessions",
    ),
    (
        Help,
        "Help",
        chrome::SEARCH,
        "mcp manual docs reference tools ops help",
    ),
];
pub(super) fn section(s: &mut State, id: Section, tx: &mut Tx) {
    if !movable(s) {
        return;
    }
    dismiss(s, tx);
    if !s.shell.settings {
        s.shell.settings_query = Default::default();
        if let crate::recent::PreviewBrowser::Custom { path } = &s.shell.prefs.preview_browser {
            s.shell.custom_browser_path = rune::TextEdit::new(&path.display().to_string());
        }
        s.editor.park();
        if let Some(seq) = &mut s.editor.sequence {
            seq.pause()
        }
    }
    refresh_decision_secrets(s);
    if s.shell.persist {
        refresh_setup(s);
    }
    s.shell.settings = true;
    s.shell.section = id
}
pub(super) fn exit_settings(s: &mut State, tx: &mut Tx) {
    dismiss(s, tx);
    s.shell.settings = false;
    s.shell.settings_query = Default::default()
}
fn matches(s: &State, name: &str, hint: &str) -> bool {
    let query=fuzzy::Query::new(&s.shell.settings_query.text);
    query.is_empty() || query.score(&fuzzy::Entry::new(name,"","",hint)).is_some()
}
pub(super) fn first_match(s: &mut State, tx: &mut Tx) {
    if let Some(&(id, ..)) = SECTIONS.iter().find(|(_, n, _, t)| matches(s, n, t)) {
        section(s, id, tx)
    }
}
fn toggle(key: &str, name: &str, value: bool, f: fn(&mut Preferences)) -> El {
    let mut track = row()
        .key(key)
        .role("button")
        .focusable(true)
        .label(format!("{name} · {}", if value { "On" } else { "Off" }))
        .w(40.)
        .h(23.)
        .px(3.)
        .radius(12.)
        .center_y()
        .fill(c(if value { 0x3875bd } else { 0x39404a }))
        .hover(c(if value { 0x4484d8 } else { 0x4b515a }))
        .on_press(move |s: &mut State, tx: &mut Tx| {
            let was_reduced = chrome::reduced(s);
            f(&mut s.shell.prefs);
            if was_reduced || chrome::reduced(s) {
                tx.instant();
            } else {
                tx.motion_curve(rune::Curve::tween(0.2, rune::Easing::cubic(0.2, 0., 0., 1.)));
            }
            write_prefs(s)
        });
    if value {
        track = track.child(spacer());
    }
    track.child(el().key(format!("{key}-thumb")).size(17., 17.).radius(9.).fill(c(0xf4f6f9)))
}
fn pref(name: &str, info: &str, control: El) -> El {
    col()
        .child(
            row()
                .center_y()
                .py(16.)
                .gap(16.)
                .child(
                    col()
                        .gap(5.)
                        .min_w(0.)
                        .grow(1.)
                        .child(label(name, 14., 560., INK).wrap())
                        .child(label(info, 13., 440., DIM).wrap()),
                )
                .child(control),
        )
        .child(el().h(1.).w_full().fill(c(EDGE)))
}
fn general(s: &State, body: El) -> El {
    let p = &s.shell.prefs;
    body.child(pref(
        "Dot grid",
        "Show a grid behind your artwork.",
        toggle("grid", "Dot grid", !p.hide_grid, |p| {
            p.hide_grid = !p.hide_grid
        }),
    ))
    .child(pref(
        "Compact layers",
        "Fit more rows in the layers panel.",
        toggle("compact", "Compact layers", p.compact_layers, |p| {
            p.compact_layers = !p.compact_layers
        }),
    ))
    .child(pref(
        "Icon hints",
        "Show names and shortcuts when you point at controls.",
        toggle("hints", "Icon hints", !p.hide_hints, |p| {
            p.hide_hints = !p.hide_hints
        }),
    ))
    .child(pref(
        "Reduce motion",
        "Switch projects, workspaces and menus instantly.",
        toggle("reduce-motion", "Reduce motion", p.reduce_motion, |p| {
            p.reduce_motion = !p.reduce_motion
        }),
    ))
    .child(pref(
        "Local diagnostic log",
        "Keep local error counts and timing events on this device.",
        toggle("telemetry", "Local diagnostic log", p.telemetry_enabled, |p| {
            p.telemetry_enabled = !p.telemetry_enabled
        }),
    ))
    .child(pref(
        "Bug report",
        "Copy the app version, system and event counts. No file names or prompts.",
        el().key("copy-diagnostics").role("button").label("Copy report").focusable(true)
            .fill(c(RAISED)).hover(c(HOVER)).radius(6.).center()
            .child(label("Copy report", 13., 550., INK).a11y_hidden())
            .on_press(|s: &mut State, tx: &mut Tx| {
            match crate::diagnostics::report() {
                Ok(text) => tx.copy_formats_then(rune::ClipboardOffer::new().text(text), |s: &mut State, res, _| {
                    s.status = if res.is_ok() { "Copied diagnostic report" } else { "Clipboard unavailable" }.into();
                }),
                Err(message) => s.status = message,
            }
        }).h(30.).px(12.),
    ))
    .child(pref(
        "Sleep mode",
        "Free GPU memory and pause background work until you wake Atomic.",
        {
            let value = p.gaming_sleep_mode;
            let mut track = row()
                .key("gaming-sleep-mode")
                .role("button")
                .focusable(true)
                .label(format!(
                    "Gaming / Sleep Mode · {}",
                    if value { "On" } else { "Off" }
                ))
                .w(40.)
                .h(23.)
                .px(3.)
                .radius(12.)
                .center_y()
                .fill(c(if value { 0x3875bd } else { 0x39404a }))
                .hover(c(if value { 0x4484d8 } else { 0x4b515a }))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    if s.shell.prefs.gaming_sleep_mode {
                        navigation::wake_from_gaming_sleep(s);
                    } else {
                        navigation::enter_gaming_sleep(s);
                    }
                    tx.instant();
                });
            if value {
                track = track.child(spacer());
            }
            track.child(el().size(17., 17.).radius(9.).fill(c(0xf4f6f9)))
        },
    ))
    .child(pref(
        "Keep GPU active in background",
        "Keep resources ready when switching apps.",
        toggle(
            "keep-gpu-active-bg",
            "Keep GPU active in background",
            p.keep_gpu_active_in_background,
            |p| p.keep_gpu_active_in_background = !p.keep_gpu_active_in_background,
        ),
    ))
    .child(pref(
        "GPU & image memory",
        "Clear cached images and GPU resources.",
        button(
            "free-gpu-memory-now",
            "Clear cache",
            Kind::Plain,
            true,
            navigation::release_gpu_memory_now,
        )
        .h(30.)
        .px(12.),
    ))
    .child(pref(
        "Workspace theme",
        "Choose a preset or edit theme.json.",
        {
            let active_preset = chrome::active_user_theme()
                .preset
                .unwrap_or_else(|| "slate".into());
            row()
                .gap(6.)
                .children([("slate", "Slate"), ("paper", "Paper"), ("midnight", "Midnight")].into_iter().map(
                    |(id, name)| {
                        button(
                            format!("theme-preset-{id}"),
                            name,
                            if active_preset == id {
                                Kind::Selected
                            } else {
                                Kind::Plain
                            },
                            true,
                            move |s| match chrome::apply_user_theme_preset(id) {
                                Ok(_) => {
                                    s.status = format!("Applied {name} theme");
                                    s.tone = Tone::Good;
                                }
                                Err(err) => {
                                    s.status = format!("Could not save theme · {err}");
                                    s.tone = Tone::Bad;
                                }
                            },
                        )
                        .h(30.)
                        .px(11.)
                    },
                ))
                .child(
                    button("theme-preset-reset", "Reset", Kind::Plain, true, |s| {
                        match chrome::reset_user_theme() {
                            Ok(_) => {
                                s.status = "Reset workspace theme to Slate".into();
                                s.tone = Tone::Good;
                            }
                            Err(err) => {
                                s.status = format!("Could not reset theme · {err}");
                                s.tone = Tone::Bad;
                            }
                        }
                    })
                    .h(30.)
                    .px(11.),
                )
        },
    ))
    .child(pref(
        "Setup",
        "Review theme, agent and privacy choices.",
        row()
            .key("replay-onboarding")
            .role("button")
            .label("Replay onboarding")
            .focusable(true)
            .h(30.)
            .px(12.)
            .center_y()
            .radius(7.)
            .fill(c(RAISED))
            .hover(c(HOVER))
            .on_press(|s: &mut State, tx: &mut Tx| {
                exit_settings(s, tx);
                onboarding::start(s);
                tx.instant();
            })
            .child(label("Replay onboarding", 13., 550., INK)),
    ))
}
fn recent(s: &State, mut body: El) -> El {
    if s.shell.prefs.recent.is_empty() {
        return body.child(
            label(
                "Projects you open on this device will appear here.",
                14.,
                450.,
                DIM,
            )
            .pt(20.),
        );
    }
    for (i, file) in s.shell.prefs.recent.iter().enumerate() {
        let path = file.clone();
        let forget = file.clone();
        body = body.child(pref(
            &title(file),
            &file.parent().unwrap_or(Path::new("")).display().to_string(),
            row()
                .gap(7.)
                .child(icon(
                    format!("reopen-{i}"),
                    "Open project",
                    chrome::FOLDER,
                    false,
                    move |s, tx| match open_path(s, path.clone(), false) {
                        Ok(()) => exit_settings(s, tx),
                        Err(err) => editor::report(s, Err(err)),
                    },
                ))
                .child(icon(
                    format!("forget-{i}"),
                    "Remove from recent projects",
                    chrome::CLOSE,
                    false,
                    move |s, _| {
                        s.shell.prefs.forget(&forget);
                        write_prefs(s)
                    },
                )),
        ));
    }
    body.child(
        button(
            "clear-recent",
            "Clear recent projects",
            Kind::Plain,
            true,
            |s| {
                s.shell.prefs.recent.clear();
                write_prefs(s)
            },
        )
        .mt(18.),
    )
}
fn apply_custom_preview_browser(s: &mut State) {
    let trimmed = s.shell.custom_browser_path.text.trim().to_owned();
    let path = PathBuf::from(&trimmed);
    if trimmed.is_empty() || !path.is_absolute() {
        s.status = "Enter an absolute path to a browser executable".into();
        s.tone = Tone::Bad;
        return;
    }
    s.shell.prefs.preview_browser = crate::recent::PreviewBrowser::Custom { path };
    s.status = "Updated preview browser".into();
    s.tone = Tone::Good;
    write_prefs(s);
}

fn apply_decision_secret(s: &mut State) {
    use crate::recent::DecisionComputeMode;
    let slot = match s.shell.prefs.decision_mode {
        DecisionComputeMode::Hosted => crate::decision::SLOT_DECISION_HOSTED,
        DecisionComputeMode::ByoKey => crate::decision::SLOT_DECISION_BYO,
        DecisionComputeMode::Off => return,
    };
    let trimmed = s.shell.decision_secret_input.text.trim().to_owned();
    if trimmed.is_empty() {
        s.status = "Paste a key or token first".into();
        s.tone = Tone::Bad;
        return;
    }
    match crate::decision::save_sealed_secret(slot, &trimmed) {
        Ok(()) => {
            s.shell.decision_secret_input = rune::TextEdit::new("");
            refresh_decision_secrets(s);
            s.status = "Saved secret to OS keychain (never stored in project files)".into();
            s.tone = Tone::Good;
        }
        Err(err) => {
            s.status = format!("Could not store secret · {err}");
            s.tone = Tone::Bad;
        }
    }
}

fn export_preview(s: &State, body: El) -> El {
    use crate::recent::{DecisionComputeMode, PreviewBrowser};
    let current = &s.shell.prefs.preview_browser;
    let is_custom = matches!(current, PreviewBrowser::Custom { .. });
    let presets: [(&str, &str, PreviewBrowser); 6] = [
        ("preview-browser-default", "System default", PreviewBrowser::SystemDefault),
        ("preview-browser-chrome", "Chrome", PreviewBrowser::Chrome),
        ("preview-browser-edge", "Edge", PreviewBrowser::Edge),
        ("preview-browser-safari", "Safari", PreviewBrowser::Safari),
        ("preview-browser-arc", "Arc", PreviewBrowser::Arc),
        ("preview-browser-firefox", "Firefox", PreviewBrowser::Firefox),
    ];
    let mut row1 = row().gap(6.);
    let mut row2 = row().gap(6.);
    for (idx, (key, name, variant)) in presets.into_iter().enumerate() {
        let selected = current == &variant;
        let btn = button(
            key,
            name,
            if selected { Kind::Selected } else { Kind::Plain },
            true,
            move |s| {
                s.shell.prefs.preview_browser = variant.clone();
                write_prefs(s);
            },
        )
        .h(30.)
        .px(11.);
        if idx < 4 {
            row1 = row1.child(btn);
        } else {
            row2 = row2.child(btn);
        }
    }
    row2 = row2.child(
        button(
            "preview-browser-custom",
            "Custom",
            if is_custom { Kind::Selected } else { Kind::Plain },
            true,
            |s| {
                let trimmed = s.shell.custom_browser_path.text.trim().to_owned();
                let path = PathBuf::from(&trimmed);
                if !trimmed.is_empty() && path.is_absolute() {
                    s.shell.prefs.preview_browser = PreviewBrowser::Custom { path };
                    write_prefs(s);
                } else {
                    s.status = "Enter an absolute browser path below and click Apply".into();
                    s.tone = Tone::Quiet;
                }
            },
        )
        .h(30.)
        .px(11.),
    );

    let custom_row = row()
        .gap(8.)
        .center_y()
        .child(
            rune::text_input(&s.shell.custom_browser_path, TextStyle::new(13., 450.))
                .key("preview-browser-custom-path")
                .label("Custom browser path")
                .single_line()
                .grow(1.)
                .min_w(220.)
                .h(32.)
                .px(10.)
                .py(7.)
                .radius(7.)
                .fill(c(RAISED))
                .color(c(INK))
                .placeholder("/path/to/browser or C:\\...\\browser.exe", c(DIM))
                .on_edit(|s: &mut State| &mut s.shell.custom_browser_path)
                .on_submit(|s: &mut State, _| apply_custom_preview_browser(s)),
        )
        .child(
            button(
                "preview-browser-custom-apply",
                "Apply",
                Kind::Plain,
                true,
                apply_custom_preview_browser,
            )
            .h(32.)
            .px(12.),
        );

    let dmode = s.shell.prefs.decision_mode;
    let hosted = has_hosted_pass(s);
    let mode_row = row().gap(6.).children([
        (
            "decision-mode-byo",
            DecisionComputeMode::ByoKey,
        ),
        (
            "decision-mode-hosted",
            DecisionComputeMode::Hosted,
        ),
        (
            "decision-mode-off",
            DecisionComputeMode::Off,
        ),
    ].into_iter().filter(|(_, mode)| hosted || *mode != DecisionComputeMode::Hosted).map(|(key, mode)| {
        button(
            key,
            mode.label(),
            if dmode == mode { Kind::Selected } else { Kind::Plain },
            true,
            move |s| {
                s.shell.prefs.decision_mode = mode;
                refresh_decision_secrets(s);
                write_prefs(s);
            },
        )
        .h(30.)
        .px(11.)
    }));

    let mut out = body
        .child(pref(
            "Preview browser",
            "Browser used when opening local component and prototype previews.",
            col().gap(6.).child(row1).child(row2),
        ))
        .child(pref(
            "Custom browser path",
            "Optional absolute path to a browser binary when using Custom preview browser.",
            custom_row,
        ))
        .child(pref(
            "Visual check compute",
            if hosted {
                "Use your own Decision 2 key, a hosted convenience pass, or turn off decision models to rely on local Rust lint + your SOTA agent."
            } else {
                "Use your own Decision 2 key, or turn off decision models to rely on local Rust lint + your SOTA agent."
            },
            mode_row,
        ));

    if dmode != DecisionComputeMode::Off {
        let slot = if dmode == DecisionComputeMode::Hosted {
            crate::decision::SLOT_DECISION_HOSTED
        } else {
            crate::decision::SLOT_DECISION_BYO
        };
        let sealed_idx = usize::from(dmode == DecisionComputeMode::Hosted);
        let sealed = s.shell.decision_secret_sealed[sealed_idx];
        let placeholder = if dmode == DecisionComputeMode::Hosted {
            if sealed { "•••••••• (hosted token sealed)" } else { "Paste hosted pass link or token" }
        } else if sealed {
            "•••••••• (key sealed in OS keychain)"
        } else {
            "Paste Gemini Decision 2 API key"
        };
        let secret_row = row()
            .gap(8.)
            .center_y()
            .child(
                rune::text_input(&s.shell.decision_secret_input, TextStyle::new(13., 450.))
                    .key("decision-secret-input")
                    .label("Decision secret")
                    .single_line()
                    .grow(1.)
                    .min_w(220.)
                    .h(32.)
                    .px(10.)
                    .py(7.)
                    .radius(7.)
                    .fill(c(RAISED))
                    .color(c(INK))
                    .placeholder(placeholder, c(DIM))
                    .on_edit(|s: &mut State| &mut s.shell.decision_secret_input)
                    .on_submit(|s: &mut State, _| apply_decision_secret(s)),
            )
            .child(
                button(
                    "decision-secret-save",
                    if sealed { "Replace" } else { "Save" },
                    Kind::Plain,
                    true,
                    apply_decision_secret,
                )
                .h(32.)
                .px(12.),
            )
            .child(
                button(
                    "decision-secret-clear",
                    "Clear",
                    Kind::Plain,
                    sealed,
                    move |s| {
                        let _ = crate::decision::clear_sealed_secret(slot);
                        s.shell.decision_secret_sealed[sealed_idx] = false;
                        s.shell.decision_secret_input = rune::TextEdit::new("");
                        s.status = "Cleared sealed secret".into();
                        s.tone = Tone::Quiet;
                    },
                )
                .h(32.)
                .px(12.),
            );
        out = out.child(pref(
            if dmode == DecisionComputeMode::Hosted {
                "Hosted pass token"
            } else {
                "Decision 2 API key"
            },
            if cfg!(target_os = "linux") {
                "Stored unencrypted in a file only your account can read. Never written to style.json or preferences.json."
            } else {
                "Stored in OS-sealed secret storage (Windows DPAPI / macOS Keychain). Never written to style.json or preferences.json."
            },
            secret_row,
        ));
    }
    out
}

fn help(body: El) -> El {
    body.child(pref(
        "MCP manual",
        "Every Atomic MCP tool, op, lint code and export in one searchable page. Opens in your browser.",
        button("open-mcp-manual", "Open MCP Manual", Kind::Plain, true, open_mcp_manual)
            .h(30.)
            .px(12.),
    ))
}
fn keys(mut body: El) -> El {
    for &cat in crate::view::keymap::CATEGORIES {
        body = body.child(heading(cat).pt(10.));
        for entry in crate::view::keymap::ALL
            .iter()
            .filter(|e| e.category == cat)
        {
            body = body.child(
                row()
                    .center_y()
                    .h(34.)
                    .child(super::label(entry.label, 13.5, 500., INK).grow(1.))
                    .child(mono(
                        crate::view::keymap::format_keys(entry.keys),
                        12.,
                        0xb7c9e3,
                    )),
            );
        }
    }
    body
}
fn share(s: &State, mut body: El) -> El {
    let peer = s.editor.peer.is_some();
    let session = s.editor.session.is_some();
    if has_pairing(s) {
        body = body.child(pref(
            "Paired device",
            "Share this project over Tailscale and render on the PC.",
            button(
                "pair",
                if peer {
                    "Disconnect"
                } else if cfg!(windows) {
                    "Share with Mac"
                } else {
                    "Join PC"
                },
                Kind::Plain,
                !session,
                peer::toggle,
            ),
        ));
    }
    if !cfg!(windows) && peer {
        body = body.child(pref(
            "PC rendering",
            "Send the current selection to the PC.",
            button("offload", "Render on PC", Kind::Plain, true, peer::request),
        ))
    }
    body = body.child(pref(
        "App updates",
        &format!(
            "Running v{} ({}) · Checks GitHub Releases only when you click.",
            crate::updater::APP_VERSION,
            crate::updater::BUILD_SHA
        ),
        button(
            "check-github-updates",
            if s.shell.update_check_job.is_some() {
                "Checking…"
            } else {
                "Check for updates"
            },
            Kind::Plain,
            s.shell.update_check_job.is_none(),
            |s| {
                s.shell.update_check_job =
                    Some(crate::updater::spawn_github_release_check(None));
                s.status = "Checking GitHub Releases…".into();
                s.tone = Tone::Quiet;
            },
        ),
    ));
    body.child(pref(
        "Local session",
        "Share the canvas with another window on this device.",
        button(
            "live",
            if session {
                "Leave session"
            } else {
                "Join session"
            },
            Kind::Plain,
            !peer,
            editor::toggle,
        ),
    ))
}
pub(in crate::view) fn settings(s: &State, w: f32, leading: f32, trailing: f32) -> El {
    let mut nav = col()
        .w(240.)
        .h_full()
        .px(12.)
        .pt(if leading > 0. { 38. } else { 12. })
        .pb(12.)
        .gap(6.)
        .fill(c(PANEL))
        .child(
            row()
                .h(38.)
                .center_y()
                .pl(9.)
                .child(label("Settings", 18., 640., INK)),
        )
        .child(
            row()
                .h(36.)
                .center_y()
                .gap(8.)
                .px(9.)
                .radius(7.)
                .fill(c(RAISED))
                .child(glyph(chrome::SEARCH, DIM))
                .child(
                    rune::text_input(&s.shell.settings_query, TextStyle::new(14., 450.))
                        .key("settings-query")
                        .label("Search settings")
                        .single_line()
                        .grow(1.)
                        .min_w(0.)
                        .h(34.)
                        .py(8.)
                        .color(c(INK))
                        .placeholder("Search settings", c(DIM))
                        .on_edit(|s: &mut State| &mut s.shell.settings_query)
                        .on_submit(first_match),
                ),
        );
    let mut found = false;
    let category = s.shell.section;
    for (i, &(id, name, svg, hint)) in SECTIONS.iter().enumerate() {
        if i == 0 || i == 4 || i == 5 {
            let (end, group) = match i {
                0 => (4, "This device"),
                4 => (5, "This project"),
                _ => (SECTIONS.len(), "Help"),
            };
            if !SECTIONS[i..end]
                .iter()
                .any(|(_, name, _, hint)| matches(s, name, hint))
            {
                continue;
            }
            nav = nav.child(heading(group).pt(19.).pl(10.));
            if i == 4 {
                nav = nav.child(
                    label(title(&s.editor.file), 13., 510., 0xb9c1cd)
                        .pl(10.)
                        .truncate(),
                );
            }
        }
        if !matches(s, name, hint) {
            continue;
        }
        found = true;
        let selected = category == id;
        nav = nav.child(
            row()
                .key(format!("settings-{id:?}"))
                .role("button")
                .label(name)
                .focusable(true)
                .h(36.)
                .center_y()
                .gap(10.)
                .px(10.)
                .radius(7.)
                .fill(c(if selected { chrome::SELECTED_ROW } else { PANEL }))
                .hover(c(HOVER))
                .on_press(move |s: &mut State, tx: &mut Tx| section(s, id, tx))
                .child(glyph(svg, if selected { 0xb5d7ff } else { DIM }))
                .child(label(name, 13., 540., INK)),
        );
    }
    if !found {
        nav = nav.child(label("No matching settings", 13., 450., DIM).px(9.).pt(10.));
    }
    let (_, name, _, _) = SECTIONS.iter().find(|v| v.0 == category).unwrap();
    let scope = if category == Devices {
        title(&s.editor.file)
    } else {
        "This device".into()
    };
    let pad = (((w - 240.) - 740.) / 2.).max(40.);
    let body = col()
        .key(format!("preferences-{category:?}"))
        .grow(1.)
        .min_h(0.)
        .scroll(ScrollSpec::default())
        .px(pad)
        .pt(46.)
        .pb(36.)
        .child(label(*name, 24., 630., INK).pb(18.));
    let body=match category{
        Canvas=>general(s,body),Projects=>recent(s,body),ExportPreview=>export_preview(s,body),Keys=>keys(body),Devices=>share(s,body),Help=>help(body),
    };
    let right = col()
        .min_w(0.)
        .grow(1.)
        .h_full()
        .fill(c(BG))
        .child(
            row()
                .h(56.)
                .center_y()
                .pl(20.)
                // Windows' own buttons sit over this corner and take the click.
                .pr(trailing + if trailing > 0. { 14. } else { 20. })
                .gap(9.)
                .child(label(scope, 13., 500., DIM).truncate())
                .child(label("/", 14., 400., DIM))
                .child(label(*name, 14., 550., INK))
                .child(spacer())
                .child(icon(
                    "close-settings",
                    "Back to project  ·  Esc",
                    chrome::CLOSE,
                    false,
                    exit_settings,
                )),
        )
        .child(el().h(1.).fill(c(EDGE)))
        .child(body)
        .children(
            (matches!(s.tone, Tone::Bad) || category == Devices).then(|| {
                label(
                    &s.status,
                    13.,
                    500.,
                    if matches!(s.tone, Tone::Bad) {
                        FAIL
                    } else {
                        DIM
                    },
                )
                .px(24.)
                .h(32.)
                .truncate()
            }),
        );
    row()
        .key("settings-view")
        .w_full()
        .h_full()
        .child(nav)
        .child(right)
}

/// Stable per-tab element key; the Files menu anchors to the active tab's key.
pub(in crate::view) fn tab_key(tab_id: impl std::fmt::Display) -> String {
    format!("tab-tip-{tab_id}")
}
