//! Copies of unsaved edits, so a crash, a forced quit or a sign-out doesn't lose them.
//!
//! Each open tab with unsaved work has one file in Atomic's own data folder, never in the project.
//! It is written shortly after an edit and removed on Save or when someone chooses not to save.
//! A window holds the lock beside its copies while it runs, so a copy whose lock is free was left
//! behind, and the next start offers it.
use super::*;
use std::fs::{File, TryLockError};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

/// The least time between two looks for new edits, in seconds.
const QUICK: f64 = 0.05;
/// The longest an edit waits to be looked at, and how long a failed copy waits to be told and tried again.
const PAUSE: f64 = 2.;
/// A large project takes longer to look through and write, so its copies are further apart: at most a tenth of the time goes into them.
const SHARE: u32 = 10;
const NO_COPY: &str = "Atomic can't keep a copy of your unsaved edits. Save often to be safe.";
/// How long the window may spend copying layers before it draws again.
const TURN: std::time::Duration = std::time::Duration::from_millis(3);

/// This window's place for copies. A window that never opened its settings, such as a scripted one, has none.
pub(in crate::view) struct Keeper {
    dir: PathBuf,
    id: String,
    _lock: File,
    /// The window is closing and everything unsaved was saved or let go, so nothing writes it again.
    settled: AtomicBool,
}

/// One tab's copy.
#[derive(Default)]
pub(in crate::view) struct Slot {
    /// The work as it was last read, and whether it has been handed over to be written.
    last: Option<Arc<Work>>,
    given: bool,
    next: f64,
    /// Someone was told that copies can't be kept. Once is enough until one works again.
    told: bool,
    file: Arc<CopyFile>,
}

/// Writes happen on other threads. Only the newest request counts, so a slow write can't bring
/// back a copy that was removed since.
#[derive(Default)]
struct CopyFile {
    newest: AtomicU64,
    /// The last write didn't reach the disk, so the next pause tries again.
    failed: AtomicBool,
    /// Writes under way, and when the next may start.
    writing: AtomicU64,
    rested: Mutex<Option<std::time::Instant>>,
    disk: Mutex<()>,
}

/// Unsaved work read from the window. Layers that didn't change are shared with the reading before,
/// so an edit to a large project copies only what it touched.
struct Work {
    /// Everything but the layers.
    rest: Scene,
    layers: Vec<(Id, Arc<Node>)>,
    style: StylePack,
}

impl Work {
    /// Reads the window's work. `None` when nothing changed since `last`. The second value is false
    /// when `turn` ran out first, and the next reading carries on from this one.
    fn read(s: &State, last: Option<&Work>, turn: Option<std::time::Duration>) -> (Option<Work>, bool) {
        let started = std::time::Instant::now();
        let e = &s.editor.scene;
        let old = last.map(|l| l.layers.as_slice()).unwrap_or_default();
        let (mut layers, mut at, mut copied, mut whole) = (Vec::with_capacity(e.nodes.len()), 0, 0u32, true);
        for (id, node) in &e.nodes {
            // Both lists run in the order of their places.
            while old.get(at).is_some_and(|(o, _)| place(*o).0 < place(id).0) {
                at += 1;
            }
            match old.get(at).filter(|(o, kept)| *o == id && **kept == *node) {
                Some((_, kept)) => layers.push((id, kept.clone())),
                None if !whole => {}
                None => {
                    layers.push((id, Arc::new(node.clone())));
                    copied += 1;
                    // A few at least, so it always gets there.
                    whole = !(copied.is_multiple_of(64) && turn.is_some_and(|t| started.elapsed() > t));
                }
            }
        }
        let Scene { project_id, media_refs, components, libraries, deck_manifest, datasets, proto_vars, nodes: _, order, root: _ } = e;
        let rest = Scene {
            project_id: project_id.clone(),
            media_refs: media_refs.clone(),
            components: components.clone(),
            libraries: libraries.clone(),
            deck_manifest: deck_manifest.clone(),
            datasets: datasets.clone(),
            proto_vars: proto_vars.clone(),
            nodes: Default::default(),
            order: order.clone(),
            root: None,
        };
        let same = whole && copied == 0 && last.is_some_and(|l| l.layers.len() == layers.len() && l.style == s.doc.pack && same_scene(&l.rest, &rest));
        ((!same).then(|| Work { rest, layers, style: s.doc.pack.clone() }), whole)
    }

    /// The same text a saved scene has.
    fn scene(&self) -> Result<Whole<'_>, serde_json::Error> {
        let serde_json::Value::Object(mut rest) = serde_json::to_value(&self.rest)? else { unreachable!("a scene is an object") };
        rest.remove("nodes");
        Ok(Whole { rest, nodes: Layers(&self.layers) })
    }
}

/// A layer's place in the project's table, and which layer has held that place.
fn place(id: Id) -> (u32, u32) {
    let n = slotmap::Key::data(&id).as_ffi();
    (n as u32, (n >> 32) as u32)
}

#[derive(Serialize)]
struct Whole<'a> {
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
    nodes: Layers<'a>,
}

struct Layers<'a>(&'a [(Id, Arc<Node>)]);

impl Serialize for Layers<'_> {
    fn serialize<S: serde::Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Place<'a> {
            value: Option<&'a Node>,
            version: u32,
        }
        use serde::ser::SerializeSeq;
        let mut out = to.serialize_seq(None)?;
        let mut next = 0;
        for (id, node) in self.0 {
            let (at, version) = place(*id);
            // Even versions are empty places. The table's first is always empty.
            for n in next..at {
                out.serialize_element(&Place { value: None, version: if n == 0 { 0 } else { 2 } })?;
            }
            out.serialize_element(&Place { value: Some(node), version })?;
            next = at + 1;
        }
        if next == 0 {
            out.serialize_element(&Place { value: None, version: 0 })?;
        }
        out.end()
    }
}

#[derive(Serialize)]
struct Writing<'a> {
    file: &'a Path,
    revision: &'a str,
    existed: bool,
    at: u64,
    scene: Whole<'a>,
    style: &'a StylePack,
}

#[derive(Deserialize)]
struct Copy {
    file: PathBuf,
    revision: String,
    existed: bool,
    at: u64,
    scene: Scene,
    style: StylePack,
}

/// A copy left behind by a window that ended with unsaved work.
pub(in crate::view) struct Left {
    path: PathBuf,
    pub(in crate::view) name: String,
    pub(in crate::view) when: String,
    // Held while it is on offer, so a second window doesn't offer it too.
    _lock: Rc<File>,
}

impl Keeper {
    pub(in crate::view) fn new(dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let id = uuid::Uuid::new_v4().simple().to_string();
        let lock = File::create(dir.join(format!("{id}.lock"))).map_err(|e| e.to_string())?;
        // A disk without locks still keeps copies. Another window might offer them early, which loses nothing.
        let _ = lock.try_lock();
        Ok(Self { dir, id, _lock: lock, settled: AtomicBool::new(false) })
    }

    fn path(&self, tab: u64) -> PathBuf {
        self.dir.join(format!("{}.{tab}.json", self.id))
    }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}

fn when(at: u64) -> String {
    let count = |n: u64, unit: &str| format!("{n} {unit}{} ago", plural(n as usize));
    match now().saturating_sub(at) / 60 {
        0 => "Just now".into(),
        m if m < 60 => count(m, "minute"),
        m if m < 60 * 24 => count(m / 60, "hour"),
        m => count(m / 60 / 24, "day"),
    }
}

/// Unsaved work that would be missed. An untouched new project has nothing in it yet.
fn worth_keeping(s: &State) -> bool {
    !s.editor.file.as_os_str().is_empty()
        && editor::unsaved(s)
        && !(s.editor.scene.nodes.is_empty() && s.editor.baseline.artwork.is_none())
}

/// Starts keeping copies and collects the ones left behind.
pub(in crate::view) fn start(s: &mut State, dir: PathBuf) {
    s.shell.left = left_behind(&dir);
    match Keeper::new(dir) {
        Ok(keeper) => s.shell.keeper = Some(Rc::new(keeper)),
        Err(_) => editor::report(s, Err(NO_COPY.into())),
    }
}

fn left_behind(dir: &Path) -> Vec<Left> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut owners: std::collections::BTreeMap<String, Vec<PathBuf>> = Default::default();
    let mut locks = Vec::new();
    // Half-written copies from a window that was ended in the middle of a write.
    let mut unfinished = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        let name = file_name(&path);
        if let Some((id, _)) = name.strip_prefix('.').filter(|n| n.ends_with(".tmp")).and_then(|n| n.split_once('.')) {
            unfinished.push((id.to_owned(), path));
        } else if let Some(id) = name.strip_suffix(".lock") {
            locks.push((id.to_owned(), path));
        } else if name.ends_with(".json")
            && let Some((id, _)) = name.split_once('.')
        {
            owners.entry(id.to_owned()).or_default().push(path);
        }
    }
    for (id, path) in unfinished {
        let lock = File::open(dir.join(format!("{id}.lock")));
        if !lock.is_ok_and(|f| matches!(f.try_lock(), Err(TryLockError::WouldBlock))) {
            let _ = fs::remove_file(path);
        }
    }
    // Locks of windows that ended long ago without leaving a copy.
    for (id, path) in locks {
        let old = fs::metadata(&path).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() > 60));
        if old && !owners.contains_key(&id) && File::open(&path).is_ok_and(|f| f.try_lock().is_ok()) {
            let _ = fs::remove_file(path);
        }
    }
    let mut found = Vec::new();
    for (id, paths) in owners {
        let Ok(lock) = File::options().create(true).truncate(false).write(true).open(dir.join(format!("{id}.lock"))) else { continue };
        if matches!(lock.try_lock(), Err(TryLockError::WouldBlock)) {
            continue;
        }
        let lock = Rc::new(lock);
        for path in paths {
            // One that can't be read stays where it is.
            let Ok(copy) = read(&path) else { continue };
            found.push((copy.at, Left { path, name: navigation::title(&copy.file), when: when(copy.at), _lock: lock.clone() }));
        }
    }
    found.sort_by_key(|(at, _)| std::cmp::Reverse(*at));
    found.into_iter().map(|(_, left)| left).collect()
}

fn read(path: &Path) -> Result<Copy, String> {
    let bytes = crate::encoding::read_limited(path, crate::encoding::MAX_SCENE_BYTES).map_err(|e| e.to_string())?;
    let copy: Copy = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    copy.scene.validate()?;
    Ok(copy)
}

/// Keeps every tab's copy in step with its unsaved work. Says whether there is something new to show.
pub(in crate::view) fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    let Some(keeper) = s.shell.keeper.clone().filter(|k| !k.settled.load(Ordering::Relaxed)) else { return false };
    let mut told = false;
    if !s.shell.no_tabs {
        told |= tick(&keeper, s, t, tx);
    }
    for tab in s.shell.parked_mut() {
        told |= tick(&keeper, tab, t, tx);
    }
    told
}

fn tick(keeper: &Keeper, s: &mut State, t: f64, tx: &mut Tx) -> bool {
    let looked = std::time::Instant::now();
    let next = || t + (looked.elapsed() * SHARE).as_secs_f64().clamp(QUICK, PAUSE);
    let wait = t < s.recovery.next || s.editor.interacting();
    // Without a copy there is nothing to remove, so the look for unsaved work can wait too.
    if !(wait && s.recovery.last.is_none()) && !worth_keeping(s) {
        forget(keeper, s, false);
        s.recovery.next = next();
        return false;
    }
    if wait {
        tx.wake_after(std::time::Duration::from_secs_f64((s.recovery.next - t).clamp(QUICK, PAUSE)));
        return false;
    }
    let slot = &s.recovery.file;
    let resting = slot.rested.lock().unwrap_or_else(|e| e.into_inner()).map_or(0., |t| t.saturating_duration_since(looked).as_secs_f64());
    if resting > 0. || slot.writing.load(Ordering::SeqCst) > 0 {
        s.recovery.next = t + resting.clamp(QUICK, PAUSE);
        tx.wake_after(std::time::Duration::from_secs_f64(s.recovery.next - t));
        return false;
    }
    let failed = slot.failed.swap(false, Ordering::SeqCst);
    let tell = failed && !s.recovery.told;
    if tell {
        s.recovery.told = true;
        editor::report(s, Err(NO_COPY.into()));
    } else if !failed {
        s.recovery.told = false;
    }
    let (work, whole) = Work::read(s, s.recovery.last.as_deref(), Some(TURN));
    let changed = work.is_some();
    if let Some(work) = work {
        s.recovery.last = Some(Arc::new(work));
        s.recovery.given = false;
    }
    if !whole {
        // The window draws, then this carries on.
        s.recovery.next = t;
        tx.wake_after(std::time::Duration::from_millis(1));
    } else if changed || failed || !s.recovery.given {
        write(keeper, s, false);
        s.recovery.next = if failed { t + PAUSE } else { next() };
        // Looks again once it is done, so a failure is said without waiting for another edit.
        tx.wake_after(std::time::Duration::from_secs_f64(PAUSE));
    } else {
        s.recovery.next = next();
    }
    tell
}

/// Reads this tab's work and writes its copy, all on this thread, for when there may be no later.
fn write_now(keeper: &Keeper, s: &mut State) -> bool {
    if let (Some(work), _) = Work::read(s, s.recovery.last.as_deref(), None) {
        s.recovery.last = Some(Arc::new(work));
    }
    write(keeper, s, true)
}

/// Writes the work that was last read.
fn write(keeper: &Keeper, s: &mut State, wait: bool) -> bool {
    let Some(work) = s.recovery.last.clone() else { return false };
    s.recovery.given = true;
    let slot = s.recovery.file.clone();
    let mine = slot.newest.fetch_add(1, Ordering::SeqCst) + 1;
    let (path, file) = (keeper.path(s.tab_id), s.editor.file.clone());
    let (revision, existed) = (s.editor.baseline.revision_later(), s.editor.baseline.artwork.is_some());
    slot.writing.fetch_add(1, Ordering::SeqCst);
    let job = move || {
        let started = std::time::Instant::now();
        let bytes = work.scene().and_then(|scene| {
            serde_json::to_vec(&Writing { file: &file, revision: &revision(), existed, at: now(), scene, style: &work.style })
        });
        let kept = {
            let _disk = slot.disk.lock().unwrap_or_else(|e| e.into_inner());
            if slot.newest.load(Ordering::SeqCst) == mine {
                let kept = bytes.is_ok_and(|bytes| atomic_write(&path, &bytes).is_ok());
                slot.failed.store(!kept, Ordering::SeqCst);
                kept
            } else {
                false
            }
        };
        let done = std::time::Instant::now();
        *slot.rested.lock().unwrap_or_else(|e| e.into_inner()) = Some(done + (done - started) * SHARE);
        slot.writing.fetch_sub(1, Ordering::SeqCst);
        kept
    };
    if wait {
        return job();
    }
    std::thread::spawn(job);
    true
}

/// Removes this tab's copy: its work is saved, or someone chose to let it go.
fn forget(keeper: &Keeper, s: &mut State, wait: bool) {
    let Some(last) = s.recovery.last.take() else { return };
    let slot = s.recovery.file.clone();
    let mine = slot.newest.fetch_add(1, Ordering::SeqCst) + 1;
    let path = keeper.path(s.tab_id);
    let job = move || {
        drop(last);
        let _disk = slot.disk.lock().unwrap_or_else(|e| e.into_inner());
        if slot.newest.load(Ordering::SeqCst) == mine {
            let _ = fs::remove_file(path);
        }
    };
    if wait { job() } else { drop(std::thread::spawn(job)) }
}

/// This tab closed, with its question answered.
pub(in crate::view) fn closed(s: &mut State) {
    if let Some(keeper) = s.shell.keeper.clone() {
        forget(&keeper, s, true);
    }
}

/// The whole window closed, with every question answered.
pub(in crate::view) fn all_closed(s: &mut State) {
    let Some(keeper) = s.shell.keeper.clone() else { return };
    forget(&keeper, s, true);
    for tab in s.shell.parked_mut() {
        forget(&keeper, tab, true);
    }
    keeper.settled.store(true, Ordering::Relaxed);
}

/// The app is ending. When the system ends it, nobody was asked, so the last edits are written now.
pub(in crate::view) fn quitting(s: &mut State) {
    let Some(keeper) = s.shell.keeper.clone() else { return };
    if keeper.settled.load(Ordering::Relaxed) {
        return;
    }
    if !s.shell.no_tabs {
        last_look(&keeper, s);
    }
    for tab in s.shell.parked_mut() {
        last_look(&keeper, tab);
    }
}

fn last_look(keeper: &Keeper, s: &mut State) {
    if worth_keeping(s) {
        write_now(keeper, s);
    } else {
        forget(keeper, s, true);
    }
}

/// Throws a copy away.
pub(in crate::view) fn discard(s: &mut State, i: usize) {
    if i < s.shell.left.len() {
        let left = s.shell.left.remove(i);
        if let Err(err) = fs::remove_file(&left.path) {
            editor::report(s, Err(format!("Could not remove the copy · {err}")));
        }
    }
}

/// Opens the project with the edits back in it, unsaved. The project's own files stay as they are.
pub(in crate::view) fn bring_back(s: &mut State, i: usize) {
    let Some(left) = s.shell.left.get(i) else { return };
    let (path, name) = (left.path.clone(), left.name.clone());
    match read(&path).and_then(|copy| put_back(s, copy)) {
        Ok(message) => {
            s.shell.left.remove(i);
            // Its own copy first, so there is always one on disk. Ones in Versions are on disk already.
            let kept = s.shell.keeper.clone().is_none_or(|keeper| !worth_keeping(s) || write_now(&keeper, s));
            if kept && fs::remove_file(path).is_ok() {
                editor::report(s, Ok(message));
            } else {
                editor::report(s, Ok(format!("{message}. The old copy stays, so Atomic may offer it again.")));
            }
        }
        Err(err) => editor::report(s, Err(format!("Could not restore {name} · {err}"))),
    }
}

fn put_back(s: &mut State, copy: Copy) -> Result<String, String> {
    let main = crate::pages::project_root_for(&copy.file).map(|root| root.join("atomic.json")).unwrap_or_else(|| copy.file.clone());
    if !copy.file.is_file() {
        let open = navigation::tabs(s).find(|(_, tab)| crate::recent::same_file(&tab.editor.file, &copy.file)).map(|(i, _)| i);
        if let Some(i) = open.filter(|_| !copy.existed) {
            navigation::activate(s, i);
        } else {
            // Never saved, or its folder is gone. A missing folder means Save asks for a new one.
            let file = if copy.existed || !copy.file.is_absolute() {
                PathBuf::from(navigation::title(&copy.file)).join("atomic.json")
            } else {
                copy.file.clone()
            };
            let style = if file.is_absolute() { file.with_file_name("style.json") } else { PathBuf::new() };
            let mut next = Box::new(State::new(Document::new(&style, copy.style.clone()), false));
            next.editor.styles = false;
            next.editor.scene.root = file.is_absolute().then(|| file.parent().map(Path::to_path_buf)).flatten();
            next.editor.file = file;
            navigation::open_state(s, next);
        }
        show(s, copy);
        return Ok("Unsaved edits restored · Save to keep them".into());
    }
    navigation::open_path(s, main, false)?;
    if s.editor.file != copy.file && !crate::recent::same_file(&s.editor.file, &copy.file) {
        let page = s.editor.page.pages.find_by_file(&crate::pages::project_root_for(&copy.file).unwrap_or_default(), &copy.file).map(|p| p.id.clone());
        switch_page(s, &page.ok_or("Its page is no longer in the project")?)?;
    }
    // The project moved on since: saved again, or holding other unsaved edits. Keep both, as a
    // save over a changed project does.
    let saved_since = s.editor.baseline.revision() != copy.revision;
    if saved_since || editor::unsaved(s) {
        let version = write_revision(&s.editor.file, &copy.scene, &copy.style, "unsaved", &[])?;
        s.editor.versions.insert(0, version);
        let why = if saved_since { "This project was saved again after these edits" } else { "This project already has other unsaved edits" };
        return Ok(format!("{why}. The restored ones are in Versions."));
    }
    show(s, copy);
    Ok("Unsaved edits restored · Save to keep them".into())
}

fn show(s: &mut State, copy: Copy) {
    let e = &mut s.editor;
    let mut scene = copy.scene;
    scene.root = e.scene.root.clone();
    let old = std::mem::replace(&mut e.scene, scene);
    let style = std::mem::replace(&mut s.doc.pack, copy.style);
    e.sel = None;
    e.extra.clear();
    e.reset_navigation();
    // One undo goes back to what was saved.
    e.remember(editor::Change::Merge(old, Vec::new(), Box::new(style)));
    e.publish = true;
    e.changed = true;
    e.reset();
}

#[cfg(test)]
mod tests;
