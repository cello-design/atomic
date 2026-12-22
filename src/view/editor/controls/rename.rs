use super::*;

pub(super) struct Draft {
    target: Target,
    ids: Vec<Id>,
    old: String,
    input: TextEdit,
}

pub(super) fn begin(s: &mut State, tx: &mut Tx) {
    let e = &mut s.editor;
    if e.drag.is_some() || e.ask || e.nav.help {
        return;
    }
    let Some(target) = e.current() else {
        report(
            s,
            Err("Select a single frame, group or layer to rename".into()),
        );
        return;
    };
    let ids = target.ids(&e.scene);
    if let Err(err) = e.editable(&ids) {
        report(s, Err(err));
        return;
    }
    let old = target.name(&e.scene);
    let mut input = TextEdit::new(&old);
    input.anchor = 0;
    input.focus = old.len();
    e.nav.rename = Some(Draft {
        target,
        ids,
        input,
        old,
    });
    e.nav.hover = None;
    tx.focus("edit-name", true);
}

fn commit(e: &mut Editor) -> Result<String, String> {
    let draft = e.nav.rename.as_ref().ok_or("Choose a layer first")?;
    if e.current().as_ref() != Some(&draft.target)
        || draft.target.ids(&e.scene) != draft.ids
        || draft.target.name(&e.scene) != draft.old
    {
        return Err("The selection changed. Start the rename again.".into());
    }
    e.editable(&draft.ids)?;
    let name = draft.input.text.trim();
    if name.is_empty() || name.chars().count() > 100 || name.chars().any(char::is_control) {
        return Err("Use a name between 1 and 100 characters".into());
    }
    if draft.old == name {
        return Ok("Name unchanged".into());
    }
    let mut next = e.scene.clone();
    match &draft.target {
        Layer(id) if next.nodes[*id].is_frame() => next.nodes[*id].frame_title = Some(name.into()),
        Layer(id) => {
            // The original file format reserves this exact identifier for frame nodes.
            if name == "Frame" {
                return Err("Use a different layer name. Frame is reserved.".into());
            }
            next.nodes[*id].name = name.into()
        }
        Group(group) => {
            for &id in &draft.ids {
                next.nodes[id]
                    .groups
                    .iter_mut()
                    .find(|g| g.id == *group)
                    .ok_or("Group changed")?
                    .name = name.into();
            }
        }
    }
    next.validate()?;
    let message = format!("Renamed {} to {name}", draft.old);
    let old = std::mem::replace(&mut e.scene, next);
    e.record(old);
    Ok(message)
}

fn submit(s: &mut State, tx: &mut Tx) {
    let result = commit(&mut s.editor);
    if result.is_ok() {
        s.editor.nav.rename = None;
        tx.blur();
    } else {
        tx.focus("edit-name", true);
    }
    report(s, result);
}

pub(in super::super) fn title(e: &Editor) -> El {
    let quick_actions = row()
        .gap(2.)
        .center_y()
        .child(
            chrome::icon(
                "header-duplicate",
                if cfg!(target_os = "macos") {
                    "Duplicate  ·  ⌘ D"
                } else {
                    "Duplicate  ·  Ctrl D"
                },
                chrome::COPY,
                false,
                |s, _| {
                    let r = s.editor.duplicate_checked();
                    report(s, r);
                },
            )
            .size(26., 26.),
        )
        .child(
            chrome::icon("header-delete", "Delete  ·  Del / ⌫", chrome::CLOSE, false, |s, _| {
                let r = s.editor.delete_checked();
                report(s, r);
            })
            .size(26., 26.),
        );
    let Some(target) = e.current() else {
        return row()
            .pt(6.)
            .center_y()
            .gap(4.)
            .child(
                label(format!("{} layers", e.selection().len()), 17., 600., INK)
                    .grow(1.)
                    .min_w(0.)
                    .truncate(),
            )
            .child(quick_actions);
    };
    if let Some(draft) = &e.nav.rename
        && draft.target == target
    {
        return row()
            .center_y()
            .gap(5.)
            .pt(4.)
            .child(
                rune::text_input(&draft.input, TextStyle::new(14., 550.))
                    .key("edit-name")
                    .label("Rename selection")
                    .single_line()
                    .grow(1.)
                    .min_w(0.)
                    .h(34.)
                    .px(7.)
                    .radius(6.)
                    .fill(c(RAISED))
                    .color(c(INK))
                    .border(1., c(BLUE))
                    .on_edit_opt(|s: &mut State| s.editor.nav.rename.as_mut().map(|d| &mut d.input))
                    .on_submit(submit),
            )
            .child(
                label("Done", 13., 550., INK)
                    .key("rename-done")
                    .px(7.)
                    .py(9.)
                    .radius(6.)
                    .fill(c(RAISED))
                    .hover(c(HOVER))
                    .role("button")
                    .on_press(submit),
            );
    }
    row()
        .pt(6.)
        .center_y()
        .gap(4.)
        .child(
            label(target.name(&e.scene), 17., 600., INK)
                .key("rename-selection")
                .grow(1.)
                .min_w(0.)
                .truncate()
                .label("Rename selection")
                .role("button")
                .on_press(begin),
        )
        .child(quick_actions)
}
