//! Run the optional private Tabor handoff outside the render loop. Keep at most one
//! outbound job and coalesce overlapping saves to the latest revision on disk.
use super::*;
use crate::shelf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

#[derive(Default)]
pub(super) struct Publication {
    linked: bool,
    version: Option<u64>,
    job: Option<Receiver<Result<String, String>>>,
    queued: bool,
    failed: bool,
}

impl Publication {
    pub(super) fn running(&self) -> bool {
        self.job.is_some()
    }
}

pub(super) fn load(e: &mut editor::Editor) {
    let Some(root) = e.file.parent() else {
        return;
    };
    let id = &e.scene.project_id;
    e.publication = Publication {
        linked: shelf::linked(root, id),
        version: shelf::version(root, id),
        ..Default::default()
    };
}

pub(super) fn saved(e: &mut editor::Editor) {
    let Some(root) = e.file.parent().map(|p| p.to_owned()) else {
        return;
    };
    let id = e.scene.project_id.clone();
    let state = &mut e.publication;
    state.linked = shelf::linked(&root, &id);
    if !state.linked {
        return;
    }
    if state.running() {
        state.queued = true;
        return;
    }
    let (tx, rx) = channel();
    state.job = Some(rx);
    state.failed = false;
    std::thread::spawn(move || {
        let _ = tx.send(shelf::sync(&root, &id, false));
    });
}

fn toggle(s: &mut State) {
    let e = &mut s.editor;
    if e.publication.running() {
        return;
    }
    let Some(root) = e.file.parent() else {
        return;
    };
    let next = !e.publication.linked;
    match shelf::configure(root, &e.scene.project_id, next) {
        Ok(()) => {
            e.publication.linked = next;
            e.publication.failed = false;
            if next {
                editor::save(s)
            } else {
                s.status = "Tabor updates paused for this project".into();
                s.tone = Tone::Quiet;
            }
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let e = &mut s.editor;
    let Some(job) = e.publication.job.as_ref() else {
        return false;
    };
    let result = match job.try_recv() {
        Ok(result) => result,
        Err(TryRecvError::Empty) => {
            tx.wake_after(std::time::Duration::from_millis(120));
            return false;
        }
        Err(TryRecvError::Disconnected) => Err("Tabor update interrupted".into()),
    };
    e.publication.job = None;
    e.publication.version = e
        .file
        .parent()
        .and_then(|root| shelf::version(root, &e.scene.project_id));
    let again = std::mem::take(&mut e.publication.queued);
    if result.is_ok() && again {
        saved(e);
        tx.wake_after(std::time::Duration::from_millis(120));
    } else {
        match result {
            Ok(_) => {
                if s.tone != Tone::Bad {
                    s.status = format!(
                        "Private Tabor article updated · v{}",
                        e.publication.version.unwrap_or_default()
                    );
                    s.tone = Tone::Good;
                }
            }
            Err(err) => {
                e.publication.failed = true;
                s.status = format!("Saved locally · {err}");
                s.tone = Tone::Bad;
            }
        }
    }
    true
}

pub(super) fn panel(s: &State) -> El {
    let p = &s.editor.publication;
    let status = if p.running() {
        "Updating private article".into()
    } else if p.failed {
        "Update failed · Save to retry".into()
    } else if p.linked {
        if let Some(version) = p.version {
            format!("Private Tabor article · v{version}")
        } else {
            "Tabor updates on save".into()
        }
    } else {
        "Local article only".into()
    };
    row()
        .gap(8.)
        .center_y()
        .child(label(status, 13., 520., if p.failed { FAIL } else { DIM }))
        .child(spacer())
        .child(button(
            "publish-article",
            if p.linked {
                "Pause updates"
            } else {
                "Link private Tabor"
            },
            Kind::Plain,
            !p.running(),
            toggle,
        ))
}
