//! Protect project saves across independent Atomic windows and link revisions to their source.
use crate::headless::Picker as _;
use super::*;
use crate::scene::{Id, Node, Scene};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::ErrorKind,
    path::Path,
};

pub(crate) mod record_live;
pub(super) mod refresh;

/// A byte-for-byte baseline includes edits by Slate or a text editor between Atomic saves.
#[derive(Default)]
pub(super) struct Baseline {
    identity: std::sync::Arc<()>,
    pub artwork: Option<Vec<u8>>,
    style: Option<Vec<u8>>,
    revision: OnceLock<String>,
    // Disk conflict detection stays byte-exact. History compares saved artwork in memory.
    saved_scene: OnceLock<Box<Scene>>,
}
impl PartialEq for Baseline {
    fn eq(&self, other: &Self) -> bool {
        self.artwork == other.artwork && self.style == other.style
    }
}
fn optional(path: &Path) -> Result<Option<Vec<u8>>, String> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(format!("Cannot read {} · {err}", path.display())),
    }
}
impl Baseline {
    fn revision(&self) -> &str {
        self.revision.get_or_init(|| {
            crate::mcp::state_hash_bytes(
                self.artwork.as_deref().unwrap_or_default(),
                self.style.as_deref().unwrap_or_default(),
            )
        })
    }

    pub(super) fn cache_scene(&self, scene: &Scene) {
        let _ = self.saved_scene.set(Box::new(scene.clone()));
    }

    pub(super) fn matches(&self, scene: &Scene) -> bool {
        let Some(data) = self.artwork.as_deref() else { return false; };
        if self.saved_scene.get().is_none() {
            // Disk sync may supply only bytes. Decode once, never on each shortcut.
            let Ok(saved) = serde_json::from_slice::<Scene>(data) else { return false; };
            let _ = self.saved_scene.set(Box::new(saved));
        }
        let saved = self.saved_scene.get().unwrap();
        // Exclude root, which is a runtime-only path. Destructure exhaustively so
        // new persisted scene fields must be accounted for here.
        let Scene { project_id, media_refs, components, libraries, deck_manifest,
            datasets, proto_vars, nodes, order, root: _ } = scene;
        saved.project_id == *project_id && saved.order == *order
            && saved.nodes.len() == nodes.len() && saved.proto_vars == *proto_vars
            && saved.media_refs == *media_refs && saved.components == *components
            && saved.libraries == *libraries && saved.deck_manifest == *deck_manifest
            && saved.datasets == *datasets
            && nodes.iter().all(|(id,n)| saved.nodes.get(id) == Some(n))
    }

    pub(super) fn read(path: &Path) -> Result<Self, String> {
        let style_path = crate::pages::project_root_for(path)
            .map(|r| r.join("style.json"))
            .unwrap_or_else(|| path.with_file_name("style.json"));
        Ok(Self {
            artwork: optional(path)?,
            style: optional(&style_path)?,
            identity: Default::default(),
            revision: Default::default(),
            saved_scene: Default::default(),
        })
    }
}
pub(super) fn key() -> String {
    crate::encoding::history_key()
}
fn history_dir(path: &Path) -> std::path::PathBuf {
    crate::pages::project_root_for(path)
        .map(|r| r.join(".atomic-history"))
        .unwrap_or_else(|| path.with_file_name(".atomic-history"))
}

fn guard(path: &Path) -> Result<crate::pack::SaveLock, String> {
    crate::pack::SaveLock::acquire(&history_dir(path), "Another window is saving this project. Try again.")
}

pub(super) fn save(s: &mut State) -> Result<String, String> {
    s.editor.scene.validate()?;
    let path = s.editor.file.clone();
    let root = crate::pages::project_root_for(&path)
        .unwrap_or_else(|| path.parent().unwrap_or(Path::new(".")).to_path_buf());
    let _lock = guard(&path)?;
    let disk = Baseline::read(&path)?;
    if disk != s.editor.baseline {
        checkpoint(s, "conflicting-copy")?;
        return Err(
            "Project changed on disk. Your edits are in Versions. Save a copy to keep both.".into(),
        );
    }
    s.editor.scene.write_materials(&root)?;
    let style = root.join("style.json");
    let art = serde_json::to_vec_pretty(&s.editor.scene).map_err(|e| e.to_string())?;
    let style_bytes = s.doc.file_text().into_bytes();
    // Snapshot before replacing either file. On a failed second write, roll the first one back.
    let snapshot = write_revision(&path, &s.editor.scene, &s.doc.pack, "saved", &[])?;
    let write = (|| -> Result<(), String> {
        atomic_write(&style, &style_bytes).map_err(|e| e.to_string())?;
        if let Err(e) = atomic_write(&path, &art) {
            let rollback = if let Some(old) = disk.style.as_ref() {
                atomic_write(&style, old)
            } else {
                fs::remove_file(&style)
            };
            if rollback.is_err() {
                return Err(format!(
                    "Save interrupted. Check style.json before continuing · {e}"
                ));
            }
            return Err(e.to_string());
        }
        Ok(())
    })();
    if let Err(err) = write {
        let recovery = root
            .join(".atomic-history")
            .join(format!("{}-unsaved.json", key()));
        if fs::rename(&snapshot, &recovery).is_ok() {
            s.editor.versions.insert(0, recovery)
        }
        return Err(format!("Save failed · {err}"));
    }
    s.editor.versions.insert(0, snapshot);
    s.editor.baseline = Baseline {
        artwork: Some(art),
        style: Some(style_bytes),
        saved_scene: OnceLock::from(Box::new(s.editor.scene.clone())),
        identity: Default::default(),
        revision: Default::default(),
    };
    s.editor.live_motion.refresh = true;
    s.saved = Some(s.doc.pack.clone());
    s.editor.changed = false;
    crate::article::refresh(&root, &s.editor.scene, &s.doc.pack)
        .map_err(|err| format!("Artwork saved. Reference update failed · {err}"))?;
    crate::shelf::refresh(&root, &s.editor.scene, &s.doc.pack)
        .map_err(|err| format!("Artwork saved. Tabor draft failed · {err}"))?;
    publish::saved(&mut s.editor);
    if path
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case("atomic.json"))
    {
        crate::recent::save_thumbnail_async(s.editor.scene.clone(), s.doc.pack.clone());
    }
    crate::vault::push_project_async(root, None);
    Ok(format!("Saved {}", path.display()))
}

pub(super) fn load_pages(e: &mut editor::Editor) {
    let Some(root) = crate::pages::project_root_for(&e.file) else {
        e.page.pages = crate::pages::PageManifest::default();
        return;
    };
    let mut manifest = crate::pages::load_manifest(&root);
    if let Some(found) = manifest.find_by_file(&root, &e.file) {
        manifest.active = found.id.clone();
    }
    e.page.pages = manifest;
}

/// Active canvas only. Poll the sidecar independently of reload, Home and activity
/// notifications. Rune consumes the earliest wake, so re-arm even on an early poll.
pub(super) fn poll_presence(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    if s.shell.no_tabs
        || s.shell.home.open
        || s.shell.settings
        || s.editor.tab != workspace::Tab::Design
        || s.editor.page.prototype_mode
        || s.editor.file.as_os_str().is_empty()
    {
        s.editor.live_motion.reset();
        return !std::mem::take(&mut s.editor.external_cursors).is_empty();
    }
    let reduce = s.shell.prefs.reduce_motion || s.shell.os_reduce_motion.get();
    let clean = !s.editor.changed
        && s.editor.preview.is_none()
        && s.editor.drag.is_none()
        && s.editor.pending.is_none()
        && !s.dirty();
    let e = &mut s.editor;
    let now = crate::agent_presence::now_ms();
    let (changed, moving) = refresh_external_cursors(e, reduce || !clean, t, now);
    if moving {
        tx.wake_after(std::time::Duration::ZERO);
    } else {
        tx.wake_after(std::time::Duration::from_secs_f64(
            (e.live_motion.next_read - t).max(0.001),
        ));
    }
    changed
}

pub(super) fn refresh_external_cursors(
    e: &mut editor::Editor,
    reduce_motion: bool,
    t: f64,
    now: u64,
) -> (bool, bool) {
    let page = if e.page.pages.active.is_empty() {
        "main"
    } else {
        e.page.pages.active.as_str()
    };
    let branch = e.branch_preview.as_ref().map(|b| b.id.as_str());
    let first = e.live_motion.scope_changed(
        &e.scene.project_id,
        page,
        branch,
        e.branch_compare_mode,
        now,
    );
    let animate = !reduce_motion && branch.is_none();
    let expired = e.external_cursors.iter().any(|r| r.expires_at_ms <= now);
    let mut changed = first;
    // In a movie even the first focus may last only a few frames. Check
    // the directory stamp on each sample without waking the idle desktop.
    if first || expired || e.live_motion.refresh || e.live_recording || t >= e.live_motion.next_read {
        let root = crate::pages::project_root_for(&e.file);
        let stamp = root
            .as_deref()
            .map(crate::agent_presence::cursors_dir_stamp)
            .unwrap_or_default();
        if first || expired || e.live_motion.refresh || stamp != e.external_cursors_stamp {
            let next = root
                .as_deref()
                .filter(|_| stamp != (0, 0))
                .map(|r| {
                    if e.live_recording {
                        crate::agent_presence::read_active_for_page_with_cleanup(
                            r, &e.scene.project_id, page, now, false,
                        )
                    } else {
                        crate::agent_presence::read_active_for_page(r, &e.scene.project_id, page, now)
                    }
                })
                .unwrap_or_default();
            let revision = if next.iter().any(|r| !r.receipts.is_empty()) {
                e.baseline.revision()
            } else {
                ""
            };
            e.live_motion.observe(
                &e.external_cursors,
                &next,
                &e.scene,
                revision,
                now,
                t,
                e.z,
                animate && !first,
            );
            changed |= next != e.external_cursors || e.live_motion.refresh;
            e.external_cursors = next;
            e.external_cursors_stamp = stamp;
            e.live_motion.refresh = false;
        }
        let working = e.external_cursors.iter().any(|r| {
            r.mode == crate::agent_presence::PresenceMode::Working
                && now.saturating_sub(r.updated_at_ms) < crate::agent_presence::FRESH_MS
        });
        let interval = if working { 0.06_f64 } else { 0.35 };
        let ttl = e
            .external_cursors
            .iter()
            .map(|r| r.expires_at_ms.saturating_sub(now))
            .min()
            .unwrap_or(400);
        e.live_motion.next_read = t + interval.min(ttl as f64 / 1000.);
    }
    let (tick, moving) = e.live_motion.advance(t, now, e.z, animate);
    (changed || tick, moving)
}

pub(super) fn switch_page(s: &mut State, page_id: &str) -> Result<(), String> {
    let Some(root) = crate::pages::project_root_for(&s.editor.file) else {
        return Err("Save this project to a folder before switching pages".into());
    };
    crate::lettering::register_project_fonts(&root);
    if s.editor.pending.is_some() || s.editor.job.is_some() {
        return Err("Finish or cancel the active job before switching pages".into());
    }
    let fresh_manifest = crate::pages::load_manifest(&root);
    if fresh_manifest.pages.len() > s.editor.page.pages.pages.len()
        || fresh_manifest.find(page_id).is_some()
    {
        let prev_active = s.editor.page.pages.active.clone();
        s.editor.page.pages = fresh_manifest;
        if s.editor.page.pages.find(&prev_active).is_some() {
            s.editor.page.pages.active = prev_active;
        }
    }
    let meta = s
        .editor
        .page
        .pages
        .find(page_id)
        .cloned()
        .ok_or_else(|| format!("Page '{page_id}' not found"))?;
    let target_file = root.join(&meta.file);
    let pending_act = s.editor.page.page_activity.get(&meta.id).cloned();
    if target_file == s.editor.file {
        // Reload fresh external disk edits if clean, then re-frame the canvas so clicks always give visual feedback.
        if !s.editor.changed && !s.dirty()
            && let Ok(bytes) = fs::read(&target_file)
            && let Ok(mut next_scene) = serde_json::from_slice::<Scene>(&bytes)
        {
            next_scene.root = Some(root.clone());
            if next_scene.project_id.trim().is_empty() {
                next_scene.project_id = s.editor.scene.project_id.clone();
            }
            if next_scene.validate().is_ok()
                && let Ok(baseline) = Baseline::read(&target_file)
            {
                s.editor.scene = next_scene;
                s.editor.baseline = baseline;
                s.editor.last_disk_stamp = Some(disk_stamp(&s.editor.file));
            }
        }
        s.editor.live_motion.reset();
        s.editor.external_cursors.clear();
        s.editor.page.pages.active = meta.id.clone();
        workspace::switch(s, workspace::Tab::Design);
        mark_page_activity_seen(s, &root, &meta.id);
        if let Some(act) = pending_act {
            load_page_edit_markers(s, &meta.id, &meta.name, Some(&act.provider));
        }
        s.editor.reset();
        return Ok(());
    }
    // Persist edits on the departing page automatically so switching pages never drops work.
    if s.editor.changed || s.dirty() {
        let _ = save(s)?;
    }
    let bytes = fs::read(&target_file)
        .map_err(|e| format!("Cannot open page '{}': {e}", meta.name))?;
    let mut next_scene: Scene = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid page '{}': {e}", meta.name))?;
    // Self-heal legacy pages created before pages::add_page preserved node.name == "Frame".
    for node in next_scene.nodes.values_mut() {
        if node.frame_title.is_some() && !node.is_frame() {
            node.name = "Frame".into();
        }
    }
    next_scene.root = Some(root.clone());
    if next_scene.project_id.trim().is_empty() {
        next_scene.project_id = s.editor.scene.project_id.clone();
    }
    next_scene.validate()?;
    let baseline = Baseline::read(&target_file)?;
    editor::stop_prototype(s);
    s.editor.file = target_file;
    s.editor.scene = next_scene;
    s.editor.baseline = baseline;
    s.editor.changed = false;
    s.editor.undo.clear();
    s.editor.redo.clear();
    s.editor.sel = None;
    s.editor.extra.clear();
    s.editor.reset_navigation();
    s.editor.last_disk_stamp = Some(disk_stamp(&s.editor.file));
    s.editor.page.pages.active = meta.id.clone();
    s.editor.live_motion.reset();
    s.editor.external_cursors.clear();
    workspace::switch(s, workspace::Tab::Design);
    mark_page_activity_seen(s, &root, &meta.id);
    if let Some(act) = pending_act {
        load_page_edit_markers(s, &meta.id, &meta.name, Some(&act.provider));
    } else {
        s.editor.clear_edit_markers();
    }
    if s.editor.page.pages.pages.len() > 1 {
        let _ = crate::pages::save_manifest(&root, &s.editor.page.pages);
    }
    workspace::load(&mut s.editor);
    s.editor.reset();
    s.status = format!("Switched to page · {}", meta.name);
    s.tone = Tone::Quiet;
    Ok(())
}

pub(super) fn add_page(
    s: &mut State,
    name: &str,
    kind: crate::pages::PageKind,
) -> Result<(), String> {
    let Some(root) = crate::pages::project_root_for(&s.editor.file) else {
        return Err("Save this project to a folder before adding pages".into());
    };
    let project_id = s.editor.scene.project_id.clone();
    let (meta, _) =
        crate::pages::create_page(&root, &mut s.editor.page.pages, name, kind, &project_id)?;
    switch_page(s, &meta.id)?;
    s.status = format!("Added {} page · {}", kind.label(), meta.name);
    s.tone = Tone::Good;
    Ok(())
}

/// Opening a page counts as seeing the agent edit on it: clear it in memory and record it in
/// `.atomic-session/activity.json` so a restart doesn't bring the topbar capsule back.
fn mark_page_activity_seen(s: &mut State, root: &Path, page_id: &str) {
    s.editor.page.page_activity.remove(page_id);
    if s.editor
        .page
        .latest_activity
        .as_ref()
        .is_some_and(|a| a.page_id == page_id)
    {
        s.editor.page.latest_activity = None;
    }
    if crate::recent::acknowledge_project_activity(root, Some(page_id)) {
        s.editor.page.activity_stamp = file_stamp(&crate::recent::activity_file_for(root));
    }
}

/// Marks the open project's latest agent activity seen, whatever page it is on (topbar capsule
/// click, opening a project from Home's Built by Agents review queue).
pub(in crate::view) fn acknowledge_activity(s: &mut State) {
    s.editor.page.latest_activity = None;
    if let Some(root) = crate::pages::project_root_for(&s.editor.file) {
        if let Some(act) = crate::recent::read_project_activity(&root) {
            s.editor.page.page_activity.remove(&act.page_id);
        }
        if crate::recent::acknowledge_project_activity(&root, None) {
            s.editor.page.activity_stamp = file_stamp(&crate::recent::activity_file_for(&root));
        }
    }
}

fn entry_matches_page(entry: &crate::journal::JournalEntry, page_id: &str, page_name: &str) -> bool {
    entry.page.eq_ignore_ascii_case(page_id)
        || (!page_name.is_empty() && entry.page.eq_ignore_ascii_case(page_name))
        || (entry.page.is_empty() && (page_id.is_empty() || page_id == "main"))
}

/// Loads the latest matching journal diff markers onto the active `LAYERS` rail so frames and
/// layers touched by an agent are highlighted directly in the sidebar.
pub(in crate::view) fn load_page_edit_markers(
    s: &mut State,
    page_id: &str,
    page_name: &str,
    fallback_actor: Option<&str>,
) {
    let Some(root) = crate::pages::project_root_for(&s.editor.file)
        .or_else(|| s.editor.scene.root.clone())
    else {
        s.editor.clear_edit_markers();
        return;
    };
    let steps = crate::journal::read_recent_steps(&root, 12);
    apply_edit_markers(s, page_id, page_name, fallback_actor, &steps);
}

fn apply_edit_markers(s: &mut State, page_id: &str, page_name: &str, fallback_actor: Option<&str>, steps: &[crate::journal::JournalEntry]) {
    for entry in steps {
        if !entry_matches_page(entry, page_id, page_name) {
            continue;
        }
        let (layers, frames) = editor::compute_sidebar_edit_markers(&s.editor.scene, entry);
        if !layers.is_empty() || !frames.is_empty() {
            let actor = if !entry.actor.trim().is_empty() {
                entry.actor.clone()
            } else if let Some(fb) = fallback_actor.filter(|a| !a.trim().is_empty()) {
                fb.to_owned()
            } else {
                "Agent".to_owned()
            };
            s.editor.edited_layers = layers;
            s.editor.edited_frames = frames;
            s.editor.edited_actor = Some(actor);
            return;
        }
    }
    s.editor.clear_edit_markers();
}

fn file_stamp(path: &Path) -> (u64, u128) {
    crate::recent::file_mtime_key(path)
}

fn disk_stamp(path: &Path) -> (u64, u128, u64, u128) {
    let (al, am) = file_stamp(path);
    let style_path = crate::pages::project_root_for(path)
        .map(|r| r.join("style.json"))
        .unwrap_or_else(|| path.with_file_name("style.json"));
    let (sl, sm) = file_stamp(&style_path);
    (al, am, sl, sm)
}

fn apply_open_options(s: &mut State, req: &crate::recent::OpenRequest) {
    s.shell.home.open = false;
    s.shell.home.missing = None;
    if let Some(page) = req.page.as_deref() {
        let _ = switch_page(s, page);
    }
    if let Some(tab) = req.tab.as_deref() {
        let target = match tab.to_ascii_lowercase().as_str() {
            "system" | "tokens" | "variables" => Some(workspace::Tab::System),
            "mood" | "moodboard" | "board" => Some(workspace::Tab::Mood),
            "flows" | "flow" | "journey" => Some(workspace::Tab::Flows),
            "exports" | "export" => Some(workspace::Tab::Exports),
            "versions" | "history" => Some(workspace::Tab::Versions),
            "design" | "canvas" => Some(workspace::Tab::Design),
            _ => None,
        };
        if let Some(t) = target {
            workspace::switch(s, t);
        }
    }
    if req.proto {
        workspace::switch(s, workspace::Tab::Design);
        s.editor.enter_prototype_mode();
    }
    if let Some(frame_q) = req.frame.as_deref() {
        let found = s.editor.scene.find_by_uid(frame_q).or_else(|| {
            s.editor.scene.order.iter().copied().find(|&id| {
                let n = &s.editor.scene.nodes[id];
                n.label().eq_ignore_ascii_case(frame_q)
                    || n.frame_title
                        .as_deref()
                        .is_some_and(|t| t.eq_ignore_ascii_case(frame_q))
            })
        });
        if let Some(fid) = found {
            s.editor.focus_target(editor::controls::Target::Layer(fid));
        }
    }
    if let Some(node_q) = req.node.as_deref() {
        if s.editor.tab != workspace::Tab::Design {
            workspace::switch(s, workspace::Tab::Design);
        }
        if let Some(id) = find_node(&s.editor.scene, node_q) {
            s.editor.focus_target(editor::controls::Target::Layer(id));
        }
    }
    if let Some(thread) = req.thread.as_deref() {
        navigation::open_thread(s, thread);
    }
    if let Some(asset) = req.asset.as_deref() {
        let on_design = s.editor.tab == workspace::Tab::Design && req.tab.is_none();
        let canvas_hit = on_design
            .then(|| find_asset_node(&s.editor.scene, asset))
            .flatten();
        if let Some(id) = canvas_hit {
            s.editor.focus_target(editor::controls::Target::Layer(id));
        } else {
            workspace::switch(s, workspace::Tab::Mood);
            board::focus_item(s, asset);
        }
    }
}

/// A layer by uid, then by label or frame title (any case).
fn find_node(scene: &Scene, q: &str) -> Option<crate::scene::Id> {
    scene.find_by_uid(q).or_else(|| {
        scene.order.iter().copied().find(|&id| {
            let n = &scene.nodes[id];
            n.label().eq_ignore_ascii_case(q)
                || n.frame_title.as_deref().is_some_and(|t| t.eq_ignore_ascii_case(q))
        })
    })
}

/// A canvas layer that draws the image `asset` (`<sha>.png` or `assets/<file>`).
fn find_asset_node(scene: &Scene, asset: &str) -> Option<crate::scene::Id> {
    let want = asset.trim_start_matches("./");
    let want_name = want.rsplit('/').next().unwrap_or(want);
    scene.order.iter().copied().find(|&id| {
        scene.nodes[id].image.as_deref().is_some_and(|img| {
            let img = img.trim_start_matches("./");
            img == want || img.rsplit('/').next() == Some(want_name)
        })
    })
}

/// Copies an `atomic://open?...` link to this project (and `link`'s targets) to the clipboard.
pub(in crate::view) fn copy_deep_link(s: &mut State, link: &crate::recent::DeepLink<'_>, tx: &mut Tx) {
    let Some(root) = (!s.editor.file.as_os_str().is_empty())
        .then(|| crate::pages::project_root_for(&s.editor.file))
        .flatten()
    else {
        editor::report(s, Err("Save this project to a folder to copy a deep link".into()));
        return;
    };
    let url = crate::recent::format_atomic_deeplink(&root, link);
    let tab = s.tab_id;
    tx.copy_formats_then(rune::ClipboardOffer::new().text(url), move |s: &mut State, res, _| {
        if s.tab_id != tab {
            return;
        }
        editor::report(
            s,
            if res.is_ok() { Ok("Copied deep link".into()) } else { Err("Clipboard unavailable".into()) },
        );
    });
}

pub(crate) fn apply_open_request_initial(s: &mut State, req: crate::recent::OpenRequest) {
    apply_open_options(s, &req);
}

/// Live-sync external disk commits (such as `atomic --mcp`) and `atomic://` deep-link open requests
/// into an open Atomic window.
/// Never reads mid-write (uses non-blocking `save.lock`), never overwrites unsaved local edits,
/// and pushes the previous scene onto `undo` so `Cmd+Z` reverts an external MCP update in one step.
pub(super) fn poll_external_sync(
    s: &mut State,
    t: f64,
    tx: &mut Tx,
    parked: bool,
    vis: editor::scheduler::Visibility,
    sched: &mut editor::scheduler::FrameScheduler,
) -> bool {
    use editor::scheduler::{Owner, Region, ScheduledTask, WakeReason, PARKED_EXTERNAL_POLL_SECS};
    let disk_changed = refresh::collect(s);
    let due = t >= s.editor.next_disk_check;
    if due {
        s.editor.next_disk_check = t + if parked { PARKED_EXTERNAL_POLL_SECS } else { 0.35 };
        // Activity notifications must never starve the artwork check.
        refresh::request(s);
    }
    let next = if s.refresh.in_flight() { (t + 0.04).min(s.editor.next_disk_check) }
               else { s.editor.next_disk_check };
    sched.schedule(ScheduledTask {
        owner: Owner::Tab(s.tab_id),
        region: Region::Chrome,
        reason: WakeReason::ExternalPoll,
        next_wake_at: next,
        deadline: None,
    }, vis);
    if !due { return disk_changed; }

    // 1. Live-refresh Home screen Recents + Agent builds when an agent adds a project via MCP/CLI.
    if home::sync_recents_if_changed(s) {
        return true;
    }

    // 1a. Live-refresh pages.json and external provider activity (.atomic-session/activity.json).
    if let Some(root) = crate::pages::project_root_for(&s.editor.file) {
        let mkey = file_stamp(&root.join(crate::pages::MANIFEST_FILE));
        if mkey != s.editor.page.pages_manifest_stamp {
            s.editor.page.pages_manifest_stamp = mkey;
            load_pages(&mut s.editor);
        }
        let akey = file_stamp(&crate::recent::activity_file_for(&root));
        if akey.0 > 0 && akey != s.editor.page.activity_stamp {
            s.editor.page.activity_stamp = akey;
            if let Some(act) = crate::recent::unseen_project_activity(&root) {
                let on_active = act.page_id == s.editor.page.pages.active
                    || (s.editor.page.pages.active.is_empty() && act.page_id == "main");
                let act_page_id = act.page_id.clone();
                let act_page_name = act.page_name.clone();
                let act_provider = act.provider.clone();
                s.editor
                    .page
                    .page_activity
                    .insert(act.page_id.clone(), act.clone());
                s.editor.page.latest_activity = Some(act);
                if on_active {
                    load_page_edit_markers(
                        s,
                        &act_page_id,
                        &act_page_name,
                        Some(&act_provider),
                    );
                }
                return true;
            }
        }
    }

    // 1b. T3-Code-style live poll for staged desktop/machine updates (O(1) single stat).
    if s.shell.persist {
        let ukey = crate::updater::status_mtime_key();
        if ukey != s.shell.update_stamp {
            s.shell.update_stamp = ukey;
            s.shell.update = crate::updater::load_status();
            s.shell.update_postponed = false;
            return true;
        }
    }

    // 1c. Poll background GitHub Releases feed check & remote machine update job.
    if let Some(job) = s.shell.update_check_job.as_ref()
        && let Ok(res) = job.rx.try_recv()
    {
        s.shell.update_check_job = None;
        match res {
            Ok(upd) => {
                let msg = upd
                    .message
                    .clone()
                    .unwrap_or_else(|| format!("Checked GitHub Releases ({})", upd.available_version));
                if upd.should_show_capsule() {
                    let _ = crate::updater::save_status(&upd);
                    s.shell.update_stamp = crate::updater::status_mtime_key();
                    s.shell.update_postponed = false;
                }
                s.shell.update = Some(upd);
                s.status = msg;
                s.tone = Tone::Good;
            }
            Err(err) => {
                s.status = err;
                s.tone = Tone::Quiet;
            }
        }
        return true;
    }
    if let Some(job) = s.shell.update_job.as_ref()
        && let Ok(res) = job.rx.try_recv()
    {
        let ids = s.shell.update_job.take().unwrap().machine_ids;
        let any_dirty = navigation::tabs(s).any(|(_, t)| t.dirty() || t.editor.changed);
        if let Some(upd) = s.shell.update.as_mut() {
            match res {
                Ok(msg) => {
                    for m in &mut upd.machines {
                        if ids.contains(&m.id) {
                            m.status = crate::updater::MachineUpdateStatus::Done;
                            m.detail = Some(msg.clone());
                        }
                    }
                    upd.message = None;
                    let local_ready = upd.phase == crate::updater::UpdatePhase::Downloaded
                        || upd.machines.iter().any(|m| {
                            m.is_local
                                && m.status == crate::updater::MachineUpdateStatus::ReadyToRestart
                        });
                    if local_ready && !any_dirty && upd.failed_machine_count() == 0 {
                        upd.phase = crate::updater::UpdatePhase::Countdown;
                        s.shell.update_countdown_until =
                            Some(std::time::Instant::now() + std::time::Duration::from_secs(5));
                    }
                }
                Err(err) => {
                    for m in &mut upd.machines {
                        if ids.contains(&m.id) {
                            m.status = crate::updater::MachineUpdateStatus::Failed;
                            m.detail = Some(err.clone());
                        }
                    }
                    upd.phase = crate::updater::UpdatePhase::Error;
                    upd.message = Some(err);
                }
            }
            let _ = crate::updater::save_status(upd);
            s.shell.update_stamp = crate::updater::status_mtime_key();
        }
        return true;
    }
    if let Some(deadline) = s.shell.update_countdown_until {
        let now = std::time::Instant::now();
        if now >= deadline {
            s.shell.update_countdown_until = None;
            let any_dirty = navigation::tabs(s).any(|(_, t)| t.dirty() || t.editor.changed);
            if !any_dirty
                && let Some(upd) = s.shell.update.as_ref()
            {
                if crate::updater::relaunch_local(upd.executable.as_ref(), Some(&s.editor.file))
                    .is_ok()
                {
                    std::process::exit(0);
                }
            }
        } else {
            tx.wake_after(std::time::Duration::from_millis(250));
            return true;
        }
    }

    // 2. Consume incoming `atomic://` deep-link or MCP `atomic_open` requests inside this window!
    if !s.editor.interacting()
        && let Some(req) = crate::recent::take_open_request()
    {
        match navigation::open_path(s, req.path.clone(), false) {
            Ok(()) => {
                apply_open_options(s, &req);
                s.status = format!("Opened {}", navigation::title(&req.path));
                s.tone = Tone::Good;
                tx.blur();
                tx.instant();
                return true;
            }
            Err(err) => {
                editor::report(s, Err(err));
                tx.instant();
                return true;
            }
        }
    }

    disk_changed
}

#[cfg(test)]
pub(super) fn sync_from_disk(s: &mut State) -> bool {
    let Ok(next) = refresh::read(&s.editor.file, s.editor.last_disk_stamp.is_none()) else { return false; };
    apply_snapshot(s, next)
}

fn apply_snapshot(s: &mut State, next: refresh::Snapshot) -> bool {
    let refresh::Snapshot {stamp, disk, scene: next_scene, pack: next_pack, steps, metadata} = next;
    if next_scene.project_id != s.editor.scene.project_id { return false; }
    s.editor.last_disk_stamp = Some(stamp);
    if disk == s.editor.baseline { return false; }
    if s.editor.changed || s.dirty() {
        // Respect local unsaved work: notify without stomping.
        s.status = "External MCP update on disk · Save a copy or reload to merge".into();
        s.tone = Tone::Quiet;
        return true;
    }

    if let Some(root) = &next_scene.root { crate::lettering::register_project_fonts(root); }
    let prev_scene = std::mem::replace(&mut s.editor.scene, next_scene);
    let prev_sel = s.editor.selection();
    s.editor.remember(editor::Change::Canvas(prev_scene, prev_sel));
    if let Some(pack) = next_pack {
        s.doc.pack = pack.clone();
        s.saved = Some(pack);
    }
    s.editor.baseline = disk;
    s.editor.live_motion.refresh = true;
    s.editor.changed = false;
    s.editor.reset_navigation();
    // Keep selection valid if referenced nodes still exist.
    let valid_sel: Vec<Id> = s
        .editor
        .selection()
        .into_iter()
        .filter(|id| s.editor.scene.nodes.contains_key(*id))
        .collect();
    s.editor.sel = valid_sel.first().copied();
    s.editor.extra = valid_sel.into_iter().skip(1).collect();
    let active_id = if s.editor.page.pages.active.is_empty() {
        "main".to_owned()
    } else {
        s.editor.page.pages.active.clone()
    };
    let active_name = s
        .editor
        .page
        .pages
        .find(&active_id)
        .map(|p| p.name.clone())
        .unwrap_or_default();
    let fallback_actor = s
        .editor
        .page
        .page_activity
        .get(&active_id)
        .or(s.editor.page.latest_activity.as_ref())
        .map(|a| a.provider.clone());
    apply_edit_markers(s, &active_id, &active_name, fallback_actor.as_deref(), &steps);
    metadata.apply(&mut s.editor);
    s.status = format!(
        "Synced live MCP update · {} layers · Undo to revert",
        s.editor.scene.order.len()
    );
    s.tone = Tone::Good;
    true
}

pub(super) fn copy_to(s: &mut State, dir: &Path) -> Result<(), String> {
    if s.editor.job.is_some() || s.editor.publication.running() || s.editor.peer.is_some() || s.editor.session.is_some() {
        return Err("Finish exporting and leave shared sessions before saving a copy".into());
    }
    let file = dir.join("atomic.json");
    if navigation::folder_open(s,&file) || file.exists() || dir.join("style.json").exists() || dir.join(".atomic-history").exists() {
        return Err("Pick a new folder for this copy".into());
    }
    let mut copy = State::new(
        Document::new(&dir.join("style.json"), s.pack().clone()),
        false,
    );
    copy.editor.file = file;
    copy.editor.scene = s.editor.scene.clone();
    copy.editor.scene.project_id = uuid::Uuid::new_v4().simple().to_string();
    crate::references::copy_all(
        s.editor.file.parent().unwrap(),
        dir,
        &copy.editor.scene.media_refs,
    )?;
    crate::image_asset::copy_all(
        s.editor.file.parent().unwrap(),
        dir,
        &copy.editor.scene,
    )?;
    copy.editor.scene.root = Some(dir.to_path_buf());
    save(&mut copy)?;
    // Changing folders must not redirect pending requests, undo history or exports.
    s.tab_id=copy.tab_id;
    s.doc = copy.doc;
    s.saved = copy.saved;
    let e = &mut s.editor;
    e.scene.project_id = copy.editor.scene.project_id;
    e.undo.clear();
    e.redo.clear();
    e.scope.clear();
    e.held.clear();
    e.page=Default::default();
    e.clear_edit_markers();
    e.live_motion.reset();
    e.external_cursors.clear();
    e.file = copy.editor.file;
    e.baseline = copy.editor.baseline;
    e.changed = false;
    super::agent::discard(e);
    e.sequence = None;
    e.reset_navigation();
    workspace::load(e);
    publish::load(e);
    navigation::remember_project(s);
    Ok(())
}
pub(super) fn save_copy(s: &mut State) {
    if let Some(dir) = rfd::FileDialog::new()
        .set_title("Choose a new folder for this copy")
        .select_folder()
    {
        match copy_to(s, &dir) {
            Ok(()) => {
                s.tone = Tone::Good;
                s.status = "Working in the new copy".into()
            }
            Err(e) => {
                s.tone = Tone::Bad;
                s.status = e
            }
        }
    }
}

/// Keep the exact post-edit targets so a selective reversal cannot overwrite newer work.
#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Revision {
    pub scene: Scene,
    pub style: StylePack,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub applied: Vec<(Id, Node)>,
}
pub(super) fn write_revision(
    file: &Path,
    scene: &Scene,
    pack: &StylePack,
    kind: &str,
    applied: &[(Id, Node)],
) -> Result<PathBuf, String> {
    #[derive(Serialize)]
    struct Save<'a> {
        scene: &'a Scene,
        style: &'a StylePack,
        applied: &'a [(Id, Node)],
    }
    let path = file
        .with_file_name(".atomic-history")
        .join(format!("{}-{kind}.json", key()));
    let bytes = serde_json::to_vec(&Save {
        scene,
        style: pack,
        applied,
    })
    .map_err(|e| e.to_string())?;
    atomic_write(&path, &bytes).map_err(|e| format!("Snapshot failed · {e}"))?;
    Ok(path)
}
pub(super) fn checkpoint(s: &mut State, kind: &str) -> Result<(), String> {
    let path = write_revision(&s.editor.file, &s.editor.scene, s.pack(), kind, &[])?;
    s.editor.versions.insert(0, path);
    Ok(())
}
/// Acquire first, then snapshot. A refused publication must not leave a rollback entry
/// for a change that never happened.
pub(super) fn protect_change(
    s: &mut State,
    kind: &str,
    next: &Scene,
    affected: &[Id],
    lease_ids: &[Id],
) -> Result<(), String> {
    next.validate()?;
    let mut locks = Vec::new();
    if let Some(live) = &mut s.editor.session {
        for &id in lease_ids {
            if !live.acquire(id) {
                for old in locks {
                    live.release(old);
                }
                return Err("A selected layer is busy".into());
            }
            locks.push(id);
        }
    }
    if let Err(err) = before_change(s, kind, next, affected) {
        if let Some(live) = &mut s.editor.session {
            for id in locks {
                live.release(id);
            }
        }
        return Err(err);
    }
    let checkpoint = s.editor.versions.first().cloned();
    if let Some(live) = &mut s.editor.session {
        let result = live.publish(next);
        for id in locks {
            live.release(id);
        }
        if let Err(err) = result {
            if let Some(path) = checkpoint {
                if let Some(pos) = s.editor.versions.iter().position(|p| p == &path) {
                    s.editor.versions.remove(pos);
                }
                let _ = fs::remove_file(&path);
            }
            return Err(err);
        }
    }
    Ok(())
}
pub(super) fn before_change(
    s: &mut State,
    kind: &str,
    next: &Scene,
    targets: &[Id],
) -> Result<(), String> {
    let applied = targets
        .iter()
        .filter_map(|id| next.nodes.get(*id).cloned().map(|n| (*id, n)))
        .collect::<Vec<_>>();
    let path = write_revision(&s.editor.file, &s.editor.scene, s.pack(), kind, &applied)?;
    s.editor.versions.insert(0, path);
    Ok(())
}
pub(super) fn read_revision(path: &Path) -> Result<Revision, String> {
    let bytes = fs::read(path).map_err(|e| format!("Cannot open version · {e}"))?;
    let v: Revision = if bytes.iter().find(|b| !b.is_ascii_whitespace()) == Some(&b'[') {
        let (scene, style) = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
        Revision {
            scene,
            style,
            applied: vec![],
        }
    } else {
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())?
    };
    v.scene.validate()?;
    if REQUIRED_PALETTE
        .into_iter()
        .any(|k| v.style.palette.get(k).and_then(parse_hex).is_none())
    {
        return Err("Invalid style in version".into());
    }
    Ok(v)
}
pub(super) fn preview(s: &mut State, path: PathBuf) -> Result<(), String> {
    if !s.editor.versions.contains(&path) {
        return Err("The source version is missing".into());
    }
    let v = read_revision(&path)?;
    s.editor.preview = Some((path, v));
    workspace::switch(s, workspace::Tab::Versions);
    Ok(())
}
pub(super) fn restore(s: &mut State, path: &Path, only_targets: bool) -> Result<(), String> {
    if s.editor.peer.is_some() || s.editor.session.is_some() {
        return Err("Leave the shared session before restoring".into());
    }
    let v = read_revision(path)?;
    if let Some((file, prior)) = &s.editor.preview
        && (file != path || serde_json::to_vec(prior).ok() != serde_json::to_vec(&v).ok())
    {
        return Err("Version changed on disk. Preview it again.".into());
    }
    let mut scene = if only_targets {
        if v.applied.is_empty() {
            return Err("This version has no scoped edits".into());
        }
        let mut current = s.editor.scene.clone();
        for (id, expected) in &v.applied {
            if current.nodes.get(*id) != Some(expected) {
                return Err(
                    "A target changed again. Compare the full version before restoring.".into(),
                );
            }
            if let Some(n) = v.scene.nodes.get(*id) {
                current.nodes[*id] = n.clone()
            } else {
                current.nodes.remove(*id);
                current.order.retain(|i| i != id);
            }
        }
        current.validate()?;
        current
    } else {
        v.scene
    };
    scene.project_id = s.editor.scene.project_id.clone();
    checkpoint(s, "before-restore")?;
    let e = &mut s.editor;
    e.preview = None;
    e.scope.clear();
    e.agent = None;
    e.anchor = None;
    e.points = false;
    e.sel = None;
    e.extra.clear();
    super::agent::discard(e);
    e.sequence = None;
    e.reset_navigation();
    let mut scene = scene;
    scene.root = e.file.parent().map(Path::to_path_buf);
    if only_targets {
        let old = std::mem::replace(&mut e.scene, scene);
        e.record(old);
        s.status = "Reverted the targeted edits. Other work is unchanged.".into();
    } else {
        e.scene = scene;
        e.undo.clear();
        e.redo.clear();
        e.changed = true;
        e.reset();
        s.doc.pack = v.style;

        s.status = "Restored version · Save to keep it".into();
    }
    e.tab = workspace::Tab::Design;
    e.styles = false;
    s.tone = Tone::Good;
    Ok(())
}

pub(super) fn before_sync(e: &mut editor::Editor, pack: &StylePack) -> Result<(), String> {
    if e.undo.is_empty() && e.redo.is_empty() && !e.publish {
        return Ok(());
    }
    let path = write_revision(&e.file, &e.scene, pack, "before-sync", &[])?;
    e.versions.insert(0, path);
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fresh(dir: &Path) -> State {
        let style = dir.join("style.json");
        let doc = if style.exists() {
            Document::open(&style).unwrap()
        } else {
            Document::new(&style, editorial_warm())
        };
        let mut s = State::new(doc, style.exists());
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        s
    }
    #[test]
    fn undo_large_scene_tracks_new_save_point_and_locks() {
        let root = std::env::temp_dir().join(format!("atomic-undo-{}", key()));
        let mut s = fresh(&root);
        let id = s.editor.sel.unwrap();
        for i in 0..306 {
            s.editor.scene.add(Node::new("Rectangle", i as f64, 0.));
        }
        save(&mut s).unwrap();
        let old = s.editor.scene.clone();
        s.editor.scene.nodes[id].x += 1.;
        s.editor.record(old);
        s.history(false);
        assert!(!s.editor.changed);
        s.history(true);
        assert!(s.editor.changed);
        save(&mut s).unwrap();
        s.history(false);
        assert!(s.editor.changed);
        s.history(true);
        assert!(!s.editor.changed);
        let t = std::time::Instant::now();
        for _ in 0..20 {
            s.history(false);
            s.history(true);
        }
        let elapsed = t.elapsed();
        let t = std::time::Instant::now();
        for _ in 0..40 {
            std::hint::black_box(serde_json::to_vec_pretty(&s.editor.scene).unwrap());
        }
        eprintln!("40 history swaps {:?}, 40 previous JSON encodes alone {:?}", elapsed, t.elapsed());
        let mut next = s.editor.scene.clone();
        next.proto_vars.insert("test".into(),serde_json::json!(true));
        assert!(!s.editor.baseline.matches(&next));
        s.editor.scene.nodes[id].locked = true;
        let old = s.editor.scene.clone();
        s.editor.scene.nodes[id].x += 1.;
        let x = s.editor.scene.nodes[id].x;
        s.editor.record(old);
        s.history(false);
        assert_eq!(s.editor.scene.nodes[id].x, x);
        assert!(s.status.contains("busy"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn stale_save_branches_without_overwriting() {
        let root = std::env::temp_dir().join(format!("atomic-stale-{}", key()));
        let mut a = fresh(&root);
        save(&mut a).unwrap();
        let mut b = fresh(&root);
        let id = a.editor.scene.order[1];
        a.editor.scene.nodes[id].x = 123.;
        a.preset(1);
        save(&mut a).unwrap();
        b.editor.scene.nodes[id].x = 47.;
        b.editor.changed = true;
        assert!(save(&mut b).unwrap_err().contains("changed on disk"));
        assert!(b.editor.changed);
        assert_eq!(fresh(&root).editor.scene.nodes[id].x, 123.);
        let copy = root.join("separate");
        copy_to(&mut b, &copy).unwrap();
        assert_eq!(fresh(&copy).editor.scene.nodes[id].x, 47.);
        assert_eq!(fresh(&root).pack(), a.pack());
        assert!(copy_to(&mut b, &root).is_err());
        let _guard = guard(&b.editor.file).unwrap();
        assert!(save(&mut b).unwrap_err().contains("Another window"));
        drop(_guard);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn revert_only_agent_targets_after_reopening() {
        let root = std::env::temp_dir().join(format!("atomic-targeted-{}", key()));
        let mut s = fresh(&root);
        let id = s.editor.scene.order[1];
        let other = s.editor.scene.order[2];
        let original = s.editor.scene.nodes[id].clone();
        let mut next = s.editor.scene.clone();
        next.nodes[id].x += 40.;
        before_change(&mut s, "before-agent", &next, &[id]).unwrap();
        let path = s.editor.versions[0].clone();
        s.editor.scene = next;
        s.editor.scene.nodes[other].x = 72.;
        s.preset(1);
        save(&mut s).unwrap();
        let mut s = fresh(&root);
        preview(&mut s, path.clone()).unwrap();
        s.editor.scene.nodes[id].y += 10.;
        assert!(restore(&mut s, &path, true).is_err());
        s.editor.scene.nodes[id].y -= 10.;
        let style = s.pack().clone();
        restore(&mut s, &path, true).unwrap();
        assert_eq!(s.editor.scene.nodes[id], original);
        assert_eq!(s.editor.scene.nodes[other].x, 72.);
        assert_eq!(s.pack(), &style);
        s.history(false);
        assert_eq!(s.editor.scene.nodes[id].x, original.x + 40.);
        fs::remove_dir_all(root).unwrap()
    }
    #[test]
    fn chronological_history_survives_view_switch_and_sync() {
        let root = std::env::temp_dir().join(format!("atomic-order-{}", key()));
        let mut s = fresh(&root);
        let id = s.editor.sel.unwrap();
        let old = s.editor.scene.clone();
        let x = old.nodes[id].x;
        s.editor.record(old);
        s.editor.scene.nodes[id].x += 70.;
        let initial = s.pack().clone();
        s.preset(1);
        workspace::switch(&mut s, workspace::Tab::Mood);
        s.history(false);
        assert_eq!(s.pack(), &initial);
        assert_eq!(s.editor.scene.nodes[id].x, x + 70.);
        s.history(false);
        assert_eq!(s.editor.scene.nodes[id].x, x);
        assert_eq!(s.editor.sel, Some(id));
        s.history(true);
        s.history(true);
        assert_ne!(s.pack(), &initial);
        before_sync(&mut s.editor, &s.doc.pack).unwrap();
        let prior = read_revision(&s.editor.versions[0]).unwrap();
        assert_eq!(prior.scene.nodes[id].x, x + 70.);
        assert_eq!(prior.style, s.doc.pack);
        fs::remove_dir_all(root).unwrap();
    }
    fn finish_refresh(s: &mut State) -> bool {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while s.refresh.in_flight() {
            if refresh::collect(s) { return true; }
            assert!(std::time::Instant::now() < deadline, "refresh stalled");
            std::thread::yield_now();
        }
        false
    }

    #[test]
    fn refresh_coalesces_writes_discards_stale_snapshot_and_preserves_undo() {
        let root = std::env::temp_dir().join(format!("atomic-coalesce-{}", key()));
        let mut s = fresh(&root);
        save(&mut s).unwrap();
        let id = s.editor.sel.unwrap();
        let orig = s.editor.scene.nodes[id].x;
        let mut ext = s.editor.scene.clone();
        ext.nodes[id].x += 200.;
        atomic_write(&s.editor.file, &serde_json::to_vec(&ext).unwrap()).unwrap();
        refresh::request(&mut s);
        // Receive the closure but hold it back, simulating a busy UI between frames.
        let first = s.refresh.take_ready();
        ext.nodes[id].x += 31.;
        atomic_write(&s.editor.file, &serde_json::to_vec_pretty(&ext).unwrap()).unwrap();
        assert!(!first(&mut s));
        assert_eq!(s.editor.scene.nodes[id].x, orig);
        for _ in 0..50 { refresh::request(&mut s); }
        assert!(finish_refresh(&mut s));
        assert_eq!(s.editor.scene.nodes[id].x, orig + 231.);
        refresh::request(&mut s);
        assert!(!s.refresh.in_flight());
        s.history(false);
        assert_eq!(s.editor.scene.nodes[id].x, orig);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refresh_checks_busy_tab_revision_and_local_edits_at_delivery() {
        let root = std::env::temp_dir().join(format!("atomic-delivery-{}", key()));
        let mut s = fresh(&root);
        save(&mut s).unwrap();
        let id = s.editor.sel.unwrap();
        let orig = s.editor.scene.nodes[id].x;
        let mut ext = s.editor.scene.clone();
        ext.nodes[id].x += 100.;
        let lock = guard(&s.editor.file).unwrap();
        atomic_write(&s.editor.file, &serde_json::to_vec(&ext).unwrap()).unwrap();
        refresh::request(&mut s);
        assert!(!finish_refresh(&mut s));
        drop(lock);
        refresh::request(&mut s);
        let first = s.refresh.take_ready();
        s.tab_id += 1;
        assert!(!first(&mut s));
        refresh::request(&mut s);
        let second = s.refresh.take_ready();
        s.editor.baseline.identity = Default::default();
        assert!(!second(&mut s));
        refresh::request(&mut s);
        s.editor.scene.nodes[id].x += 1.;
        s.editor.changed = true;
        assert!(finish_refresh(&mut s));
        assert_eq!(s.editor.scene.nodes[id].x, orig + 1.);
        assert!(s.status.contains("External MCP update"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refresh_never_applies_half_of_an_invalid_pair() {
        let root = std::env::temp_dir().join(format!("atomic-pair-{}", key()));
        let mut s = fresh(&root);
        save(&mut s).unwrap();
        let id = s.editor.sel.unwrap();
        let mut ext = s.editor.scene.clone();
        ext.nodes[id].x += 100.;
        let style = fs::read(root.join("style.json")).unwrap();
        atomic_write(&s.editor.file, &serde_json::to_vec(&ext).unwrap()).unwrap();
        atomic_write(&root.join("style.json"), b"{bad").unwrap();
        refresh::request(&mut s);
        assert!(!finish_refresh(&mut s));
        assert_ne!(s.editor.scene.nodes[id].x, ext.nodes[id].x);
        // The damaged pair is read once, not on every poll.
        refresh::request(&mut s);
        assert!(!s.refresh.in_flight());
        atomic_write(&root.join("style.json"), &style).unwrap();
        refresh::request(&mut s);
        assert!(finish_refresh(&mut s));
        assert_eq!(s.editor.scene.nodes[id].x, ext.nodes[id].x);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refresh_reads_a_foreign_project_once() {
        let root = std::env::temp_dir().join(format!("atomic-foreign-{}", key()));
        let mut s = fresh(&root);
        save(&mut s).unwrap();
        let mut other = s.editor.scene.clone();
        other.project_id = "someone-else".into();
        atomic_write(&s.editor.file, &serde_json::to_vec(&other).unwrap()).unwrap();
        refresh::request(&mut s);
        assert!(s.refresh.in_flight());
        assert!(!finish_refresh(&mut s));
        refresh::request(&mut s);
        assert!(!s.refresh.in_flight());
        assert_ne!(s.editor.scene.project_id, other.project_id);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn busy_project_defers_sync_without_sleeping_or_losing_the_edit() {
        let root = std::env::temp_dir().join(format!("atomic-busy-{}", key()));
        let mut s = fresh(&root);
        save(&mut s).unwrap();
        let id = s.editor.sel.unwrap();
        let original = s.editor.scene.nodes[id].x;
        let lock = guard(&s.editor.file).unwrap();
        let mut external = s.editor.scene.clone();
        external.nodes[id].x += 90.;
        atomic_write(&s.editor.file, &serde_json::to_vec_pretty(&external).unwrap()).unwrap();
        let start = std::time::Instant::now();
        assert!(!sync_from_disk(&mut s));
        assert!(start.elapsed() < std::time::Duration::from_millis(250));
        assert_eq!(s.editor.scene.nodes[id].x, original);
        drop(lock);
        assert!(sync_from_disk(&mut s));
        assert_eq!(s.editor.scene.nodes[id].x, original + 90.);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn live_external_mcp_sync_hot_reloads_when_clean_and_protects_when_dirty() {
        let root = std::env::temp_dir().join(format!("atomic-sync-{}", key()));
        let mut s = fresh(&root);
        save(&mut s).unwrap();
        let id = s.editor.sel.unwrap();
        let orig_x = s.editor.scene.nodes[id].x;
        // Simulate external MCP commit changing atomic.json while editor is clean.
        let mut ext = s.editor.scene.clone();
        ext.nodes[id].x = orig_x + 125.0;
        let bytes = serde_json::to_vec_pretty(&ext).unwrap();
        atomic_write(&s.editor.file, &bytes).unwrap();

        assert!(sync_from_disk(&mut s));
        assert_eq!(s.editor.scene.nodes[id].x, orig_x + 125.0);
        assert!(s.status.contains("Synced live MCP update"));

        // 1-step Undo restores pre-reload scene!
        s.history(false);
        assert_eq!(s.editor.scene.nodes[id].x, orig_x);

        // Now mark editor dirty and simulate another external edit -> must NOT stomp local work.
        s.editor.changed = true;
        ext.nodes[id].x = orig_x + 250.0;
        atomic_write(&s.editor.file, &serde_json::to_vec_pretty(&ext).unwrap()).unwrap();
        assert!(sync_from_disk(&mut s));
        assert_eq!(s.editor.scene.nodes[id].x, orig_x);
        assert!(s.status.contains("External MCP update on disk"));

        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn live_motion_receipts_match_loaded_mcp_targets_and_never_replay() {
        use crate::agent_presence::{self as presence, PresenceAction, PresenceMode};
        use serde_json::{Value, json};
        let root = std::env::temp_dir().join(format!("atomic-motion-{}", key()));
        let file = root.join("atomic.json");
        let mut server = crate::mcp::Server::new(Some(file.clone()));
        let mut call = |name: &str, args: Value| {
            let reply = server
                .handle_line(
                    &json!({
                        "jsonrpc":"2.0","id":1,"method":"tools/call",
                        "params":{"name":name,"arguments":args}
                    })
                    .to_string(),
                )
                .unwrap();
            assert_eq!(reply["result"]["isError"], false, "{reply}");
            serde_json::from_str::<Value>(reply["result"]["content"][0]["text"].as_str().unwrap())
                .unwrap()
        };
        let created = call(
            "atomic_create",
            json!({
                "project":root, "renderPng":false,
                "ops":[{"op":"add_frame","label":"Main","width":600,"height":400,"x":0,"y":0,"fill":"bg"},
                       {"op":"add_shape","label":"One","parent":"Main","kind":"Rectangle","x":20,"y":20,"width":70,"height":50,"fill":"accent"},
                       {"op":"add_shape","label":"Two","parent":"Main","kind":"Rectangle","x":250,"y":20,"width":70,"height":50,"fill":"accent"}]
            }),
        );
        assert_eq!(created["committed"], true, "{created}");
        let mut s = fresh(&root);
        let pid = s.editor.scene.project_id.clone();
        let read =
            || presence::read_active_for_page(&root, &pid, "main", presence::now_ms()).remove(0);
        let first = read();
        // A new viewer must seed the event watermark silently, even for a fresh save.
        assert!(!refresh_external_cursors(&mut s.editor, false, 0., first.updated_at_ms).1);
        let edit = call(
            "atomic_edit",
            json!({
                "renderPng":false,"ops":[
                    {"op":"update_node","target":"One","moveBy":[10,0]},
                    {"op":"update_node","target":"One","width":90},
                    {"op":"update_node","target":"Two","y":80}]
            }),
        );
        assert_eq!(edit["committed"], true, "{edit}");
        let r = read();
        assert_eq!(r.action, PresenceAction::Resize);
        assert_eq!((r.added_count, r.changed_count), (0, 2));
        assert_eq!(r.targets.len(), 2);
        assert_eq!(r.targets[0].bounds, [30., 20., 120., 70.]);
        assert_eq!(r.targets[1].bounds, [250., 80., 320., 130.]);
        assert_eq!(r.anchor_world(), Some([120., 20.]));
        assert_eq!(r.receipts[0].after, edit["stateHash"]);
        assert_ne!(r.receipts[0].id, first.receipts[0].id);
        // Control the event boundary exactly even on filesystems where two commits share a millisecond.
        let mut timed = r.clone();
        timed.receipts[0].at_ms = first.updated_at_ms + 1;
        timed.updated_at_ms = timed.receipts[0].at_ms;
        presence::write_record(&root, &timed).unwrap();
        let now = timed.updated_at_ms + 10;
        s.editor.live_motion.refresh = true;
        assert!(
            !refresh_external_cursors(&mut s.editor, false, 0.35, now).1,
            "disk hasn't been loaded"
        );
        assert!(sync_from_disk(&mut s));
        assert!(refresh_external_cursors(&mut s.editor, false, 0.36, now).1);
        assert_eq!(
            refresh_external_cursors(&mut s.editor, false, 0.40, now + 40),
            (true, true)
        );
        assert_eq!(
            refresh_external_cursors(&mut s.editor, false, 0.95, now + 590),
            (true, false)
        );
        s.editor.live_motion.refresh = true;
        assert!(!refresh_external_cursors(&mut s.editor, false, 1., now + 640).1);
        let mut reopened = fresh(&root);
        assert!(!refresh_external_cursors(&mut reopened.editor, false, 0., now + 650).1);

        let hb = call(
            "atomic_inspect",
            json!({"action":"presence","select":"Main","point":[25,30]}),
        );
        assert_eq!(hb["published"], true);
        let focus = read();
        assert_eq!(focus.mode, PresenceMode::Working);
        assert_eq!(
            focus.targets.len(),
            1,
            "a frame selection is not its descendants"
        );
        assert_eq!(focus.anchor_world(), Some([25., 30.]));
        let token = call(
            "atomic_edit",
            json!({"renderPng":false,"ops":[
            {"op":"set_token","name":"accent","value":"#7dd3fc"}]}),
        );
        assert_eq!(token["committed"], true, "{token}");
        let token = read();
        assert!(token.targets.is_empty());
        assert_eq!(token.anchor_world(), None);
        fs::remove_dir_all(root).unwrap();
    }
}
