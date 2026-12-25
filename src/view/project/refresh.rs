//! One outstanding snapshot per tab. A busy worker coalesces later changes:
//! the next poll compares live stamps again instead of replaying stale requests.
use super::*;
use std::sync::{
    Arc,
    mpsc::{self, TryRecvError},
};
#[cfg(test)]
use std::time::Duration;

type Apply = Box<dyn FnOnce(&mut State) -> bool + Send>;
type Job = Box<dyn FnOnce() + Send>;
type Stamp = (u64, u128, u64, u128);

/// Why a read produced nothing to apply.
pub(super) enum Skip {
    /// A writer is mid-save or the files moved underneath us. Try again next poll.
    Busy,
    /// These exact bytes cannot be loaded. Wait until the files change.
    Unreadable(Stamp),
}

#[derive(Default)]
pub(in crate::view) struct Refresh {
    worker: Option<mpsc::SyncSender<Job>>,
    pending: Option<Mutex<mpsc::Receiver<Apply>>>,
    /// Damaged or foreign files already read once, so polling doesn't read them forever.
    rejected: Option<(PathBuf, Stamp)>,
    /// The open page's versions and exports are not listed yet.
    history_due: bool,
}

impl Refresh {
    #[cfg(test)]
    pub(in crate::view) fn take_ready(&mut self) -> Apply {
        self.pending
            .take()
            .unwrap()
            .into_inner()
            .unwrap()
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
    }

    pub(in crate::view) fn in_flight(&self) -> bool {
        self.pending.is_some()
    }
    fn submit(&mut self, job: Box<dyn FnOnce() -> Apply + Send>) {
        if self.pending.is_some() {
            return;
        }
        let (done, result) = mpsc::sync_channel(1);
        let job: Job = Box::new(move || {
            let _ = done.send(job());
        });
        if self.worker.is_none() {
            let (tx, rx) = mpsc::sync_channel::<Job>(1);
            if std::thread::Builder::new()
                .name("atomic-refresh".into())
                .spawn(move || {
                    while let Ok(work) = rx.recv() {
                        work();
                    }
                })
                .is_err()
            {
                return;
            }
            self.worker = Some(tx);
        }
        if self.worker.as_ref().unwrap().try_send(job).is_ok() {
            self.pending = Some(Mutex::new(result));
        } else {
            self.worker = None;
        }
    }
}

/// Lists the page's versions and exports on the worker at the next poll.
pub(super) fn list_history_soon(s: &mut State) {
    s.refresh.history_due = true;
    s.editor.next_disk_check = 0.;
}

/// Lists them right away, for a tab that shows them.
pub(in crate::view) fn list_history_now(s: &mut State) {
    if std::mem::take(&mut s.refresh.history_due) {
        workspace::Metadata::read(&s.editor.file).fill(&mut s.editor);
    }
}

pub(super) fn collect(s: &mut State) -> bool {
    let Some(rx) = s.refresh.pending.as_mut() else {
        return false;
    };
    match rx.get_mut().unwrap().try_recv() {
        Ok(apply) => {
            s.refresh.pending = None;
            apply(s)
        }
        Err(TryRecvError::Empty) => false,
        Err(TryRecvError::Disconnected) => {
            s.refresh = Refresh::default();
            false
        }
    }
}

pub(super) fn available(e: &editor::Editor) -> bool {
    !e.interacting() && e.peer.is_none() && e.session.is_none() && e.job.is_none()
}

pub(in crate::view) fn request(s: &mut State) {
    let e = &s.editor;
    if e.file.as_os_str().is_empty() || s.refresh.pending.is_some() {
        return;
    }
    let path = e.file.clone();
    let Some(root) = crate::pages::project_root_for(&path) else {
        return;
    };
    let stamp = disk_stamp(&path);
    let rejected = s.refresh.rejected.as_ref().is_some_and(|(p, at)| *p == path && *at == stamp);
    let art = available(e) && stamp.0 != 0 && e.last_disk_stamp != Some(stamp) && !rejected;
    let branches = workspace::branches_stamp(&root);
    let scan = branches != e.branches_stamp;
    let board = board::refresh_request(e);
    let history = s.refresh.history_due;
    if !art && !scan && !history && board.is_none() {
        return;
    }
    let tab = s.tab_id;
    let token = e.baseline.identity.clone();
    let initial = e.last_disk_stamp.is_none();
    s.refresh.submit(Box::new(move || {
        let snapshot = if art { read(&path, initial) } else { Err(Skip::Busy) };
        let summaries = scan.then(|| crate::branches::list_branches(&root));
        let board = board.map(|r| r.read());
        let listed = history.then(|| workspace::Metadata::read(&path));
        Box::new(move |s| {
            if s.tab_id != tab || s.editor.file != path {
                return false;
            }
            let mut changed = false;
            if let Some(listed) = listed
                && std::mem::take(&mut s.refresh.history_due)
            {
                listed.fill(&mut s.editor);
                changed |= s.editor.tab != workspace::Tab::Design;
            }
            match snapshot {
                Ok(next)
                    if Arc::ptr_eq(&token, &s.editor.baseline.identity)
                        && available(&s.editor)
                        && next.stamp == disk_stamp(&path) =>
                {
                    if next.scene.project_id == s.editor.scene.project_id {
                        changed |= apply_snapshot(s, next);
                    } else {
                        s.refresh.rejected = Some((path, next.stamp));
                    }
                }
                Err(Skip::Unreadable(stamp)) => s.refresh.rejected = Some((path, stamp)),
                Ok(_) | Err(Skip::Busy) => {}
            }
            if let Some(list) = summaries
                && branches == workspace::branches_stamp(&root)
            {
                s.editor.branches_stamp = branches;
                s.editor.branches = list;
                workspace::refresh_branch_compare(s);
                changed = true;
            }
            if let Some(update) = board {
                changed |= update.apply(s);
            }
            changed
        })
    }));
}

pub(super) struct Snapshot {
    pub(super) stamp: Stamp,
    pub(super) disk: Baseline,
    pub(super) scene: Scene,
    pub(super) pack: Option<StylePack>,
    pub(super) steps: Vec<crate::journal::JournalEntry>,
    pub(super) metadata: workspace::Metadata,
}

pub(super) fn read(path: &Path, initial: bool) -> Result<Snapshot, Skip> {
    let history = crate::history::dir(path);
    // Do not create a lock file just to open an unchanged project. If a writer
    // creates the lock during this first read, discard the pair and retry.
    let unlocked =
        initial && !history.join("save.lock").exists() && !history.join("save.lock.excl").exists();
    let lock = if unlocked {
        None
    } else {
        Some(crate::pack::SaveLock::try_once(&history).map_err(|_| Skip::Busy)?)
    };
    let stamp = disk_stamp(path);
    let disk = Baseline::read(path).map_err(|_| Skip::Busy)?;
    if stamp != disk_stamp(path)
        || (unlocked
            && (history.join("save.lock").exists() || history.join("save.lock.excl").exists()))
    {
        return Err(Skip::Busy);
    }
    drop(lock);
    let bad = || Skip::Unreadable(stamp);
    let root = crate::pages::project_root_for(path).ok_or(Skip::Busy)?;
    let artwork = disk.artwork.as_ref().ok_or(Skip::Busy)?;
    let mut scene: Scene = serde_json::from_slice(artwork).map_err(|_| bad())?;
    scene.root = Some(root.clone());
    // Font lookups are per thread, and this runs on the refresh worker.
    crate::lettering::register_project_fonts(&root);
    scene.validate().map_err(|_| bad())?;
    let pack = disk
        .style
        .as_deref()
        .map(|style| serde_json::from_slice::<StylePack>(style))
        .transpose()
        .map_err(|_| bad())?;
    disk.cache_scene(&scene);
    let steps = crate::journal::read_recent_steps(&root, 12);
    let metadata = workspace::Metadata::read(path);
    Ok(Snapshot {
        stamp,
        disk,
        scene,
        pack,
        steps,
        metadata,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The refresh worker starts with none of the project's fonts loaded.
    #[test]
    fn a_fresh_thread_reads_a_project_that_uses_its_own_font() {
        // A font Atomic doesn't bundle. Skipped where the system doesn't have it.
        let Some(font) = [
            r"C:\Windows\Fonts\comic.ttf",
            "/System/Library/Fonts/Supplemental/Comic Sans MS.ttf",
        ]
        .into_iter()
        .find_map(|p| std::fs::read(p).ok()) else {
            return;
        };
        let dir = std::env::temp_dir().join(format!("atomic-refresh-font-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("fonts")).unwrap();
        std::fs::write(dir.join("fonts/comic.ttf"), font).unwrap();
        let mut scene = Scene::default();
        let mut label = crate::scene::Node::new("Label", 0.0, 0.0);
        label.d = "M0 0H100V20H0Z".into();
        label.text = Some(crate::lettering::Text {
            content: "Hello".into(),
            role: "body".into(),
            family: Some("Comic Sans MS".into()),
            overrides: None,
        });
        scene.add(label);
        let file = dir.join("atomic.json");
        std::fs::write(&file, serde_json::to_vec(&scene).unwrap()).unwrap();
        std::fs::write(
            dir.join("style.json"),
            serde_json::to_vec(&crate::pack::editorial_warm()).unwrap(),
        )
        .unwrap();
        let read = std::thread::spawn(move || read(&file, true).is_ok()).join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(read);
    }
}
