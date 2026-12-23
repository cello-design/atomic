//! Moodboard / References workspace: a FigJam-style infinite whiteboard where reference images,
//! sticky notes, sections and connectors move freely. Reference materials live with the project
//! and previews decode off the UI thread (`previews.rs`). No network access on a canvas or save.
mod previews;
pub(super) use previews::{Previews, poll, refresh_missing};

use crate::headless::Picker as _;
use super::*;
use crate::moodboard::{self, Board, BoardRect, ItemKind, SECTION_TINTS, STICKY_COLORS, STROKE_COLORS};
use crate::references;
use rune::{Drag, Phase, TextEdit};
use std::fmt::Write as _;
use std::path::Path;
use std::sync::mpsc::{TryRecvError, channel};

pub(super) fn poll_curate(s: &mut State, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(rx) = s.editor.curate_search_job.as_ref() {
        match rx.try_recv() {
            Ok(Ok(items)) => {
                s.editor.curate_search_job = None;
                let count = items.len();
                s.editor.curate_results = items;
                s.status = if count == 0 {
                    "No matching references found".into()
                } else {
                    format!("Found {count} sourced reference{}", if count == 1 { "" } else { "s" })
                };
                s.tone = Tone::Quiet;
                changed = true;
            }
            Ok(Err(err)) => {
                s.editor.curate_search_job = None;
                s.status = err;
                s.tone = Tone::Bad;
                changed = true;
            }
            Err(TryRecvError::Empty) => {
                tx.wake_after(std::time::Duration::from_millis(120));
            }
            Err(TryRecvError::Disconnected) => {
                s.editor.curate_search_job = None;
                changed = true;
            }
        }
    }
    let Some(rx) = s.editor.curate_job.as_ref() else {
        return changed;
    };
    let result = match rx.try_recv() {
        Ok(res) => res,
        Err(TryRecvError::Empty) => {
            tx.wake_after(std::time::Duration::from_millis(120));
            return changed;
        }
        Err(TryRecvError::Disconnected) => Err("Inspiration import interrupted".into()),
    };
    s.editor.curate_job = None;
    match result {
        Ok((items, msg)) => {
            let e = &mut s.editor;
            let mut photos = e.scene.media_refs.clone();
            let mut added = 0usize;
            for item in items {
                if photos.len() >= references::LIMIT {
                    break;
                }
                if !photos.iter().any(|r| r.file == item.file) {
                    photos.push(item);
                    added += 1;
                }
            }
            if added > 0 {
                e.record(e.scene.clone());
                e.scene.media_refs = photos;
                e.page.previews.clear_missing();
                // New imports land in the middle of what the board is showing.
                let before = e.board.doc.clone();
                e.board.push_undo(Undo::Scene(before));
                e.board.drop_anchor = Some(e.board.center_world());
                e.board.bump();
                s.status = format!("{msg} (+{added} · Save to keep)");
                s.tone = Tone::Good;
            } else {
                s.status = msg;
                s.tone = Tone::Quiet;
            }
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
    true
}

fn start_curate_search(s: &mut State, source: u8) {
    if s.editor.curate_search_job.is_some() {
        return;
    }
    let Some(root) = s.editor.file.parent().map(PathBuf::from) else {
        s.status = "Save this project first".into();
        s.tone = Tone::Bad;
        return;
    };
    let query = s.editor.curate_input.text.trim().to_owned();
    let (tx_ch, rx_ch) = channel();
    s.editor.curate_search_job = Some(rx_ch);
    s.status = match source {
        0 => "Searching local Taste Bank…".into(),
        1 => format!("Searching Inspicado for '{query}'…"),
        2 => format!("Searching Are.na for '{query}'…"),
        3 => format!("Searching Wikimedia Commons for '{query}'…"),
        4 => format!("Searching 1,001 GLSL Studies (MIT) for '{query}'…"),
        _ => format!("Searching for '{query}'…"),
    };
    s.tone = Tone::Quiet;
    std::thread::spawn(move || {
        let res = match source {
            0 => Ok(crate::inspiration::search_taste_bank(&root, &query, 12)),
            1 => crate::inspiration::search_inspicado(&root, &query, "", 12),
            2 => crate::inspiration::search_arena(&query, 10),
            3 => crate::inspiration::search_wikimedia(&query, 10),
            4 => Ok(crate::inspiration::search_glsl_studies(&query, 16)),
            _ => Ok(Vec::new()),
        };
        let _ = tx_ch.send(res);
    });
}

fn import_candidate_bg(s: &mut State, cand: crate::inspiration::SourceCandidate, save_bank: bool) {
    if s.editor.curate_job.is_some() {
        return;
    }
    let Some(root) = s.editor.file.parent().map(PathBuf::from) else {
        return;
    };
    let project_ref = s.pack().name.clone();
    let title = cand.title.clone();
    let (tx_ch, rx_ch) = channel();
    s.editor.curate_job = Some(rx_ch);
    s.status = format!("Importing '{title}'…");
    s.tone = Tone::Quiet;
    std::thread::spawn(move || {
        let res = if cand.adapter == "glsl_studies" {
            let study_key = cand
                .local_file
                .as_deref()
                .unwrap_or(cand.id.trim_start_matches("glsl-study:"));
            crate::glsl_studies::import_study_on_demand(study_key, &project_ref).and_then(|imp| {
                let mut pinned = Vec::new();
                if let Some(prev_url) = imp.study.preview_url.as_deref() {
                    let mut prev_cand = cand.clone();
                    prev_cand.local_file = None;
                    prev_cand.image_url = Some(prev_url.to_owned());
                    if let Ok(photo) = crate::inspiration::import_candidate(
                        &root,
                        &prev_cand,
                        &project_ref,
                        save_bank,
                    ) {
                        pinned.push(photo);
                    }
                }
                let mode = if imp.transpiled_direct {
                    "GLSL→WGSL direct"
                } else {
                    "palette-calibrated WGSL fallback"
                };
                let msg = format!(
                    "Imported '{}' ({mode}) -> {}",
                    imp.study.title,
                    imp.wgsl_path.display()
                );
                Ok((pinned, msg))
            })
        } else {
            crate::inspiration::import_candidate(&root, &cand, &project_ref, save_bank).map(
                |photo| {
                    let msg = if save_bank {
                        format!("Pinned '{title}' + saved to Taste Bank")
                    } else {
                        format!("Pinned '{title}'")
                    };
                    (vec![photo], msg)
                },
            )
        };
        let _ = tx_ch.send(res);
    });
}

fn save_ref_to_bank(s: &mut State, idx: usize) {
    let Some(root) = s.editor.file.parent().map(PathBuf::from) else {
        return;
    };
    let Some(photo) = s.editor.scene.media_refs.get(idx).cloned() else {
        return;
    };
    let res = references::read(&root, &photo)
        .and_then(|bytes| crate::inspiration::save_to_taste_bank(&root, &photo, &bytes));
    match res {
        Ok(_) => {
            s.status = format!("Saved '{}' to local Taste Bank", photo.title);
            s.tone = Tone::Good;
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

fn start_curate_fetch(s: &mut State, source: u8) {
    if s.editor.curate_job.is_some() {
        return;
    }
    let Some(root) = s.editor.file.parent().map(PathBuf::from) else {
        s.status = "Save this project first".into();
        s.tone = Tone::Bad;
        return;
    };
    let query = s.editor.curate_input.text.trim().to_owned();
    let default_basis = s.editor.sourcing_prefs.default_use_basis.clone();
    let project_ref = s.pack().name.clone();
    let (tx_ch, rx_ch) = channel();
    s.editor.curate_job = Some(rx_ch);
    s.status = match source {
        2 => format!("Pulling Are.na channel '{query}'…"),
        _ => "Importing HTTPS reference image…".into(),
    };
    s.tone = Tone::Quiet;
    std::thread::spawn(move || {
        let res = match source {
            2 => crate::inspiration::pull_arena_channel(&root, &query, 8)
                .map(|items| (items, format!("Curated from Are.na '{query}'"))),
            _ => crate::inspiration::import_image_url(
                &root,
                &query,
                crate::inspiration::SourceMapMeta {
                    title: "Sourced reference".into(),
                    source: query.clone(),
                    project_ref,
                    use_basis: default_basis,
                    adapter: "url".into(),
                    ..Default::default()
                },
            )
            .map(|r| (vec![r], "Imported reference URL".to_owned())),
        };
        let _ = tx_ch.send(res);
    });
}

fn drop_on_canvas(s: &mut State, idx: usize) {
    let Some(root) = s.editor.file.parent().map(PathBuf::from) else {
        return;
    };
    let Some(photo) = s.editor.scene.media_refs.get(idx).cloned() else {
        return;
    };
    let res = references::resolve(&root, &photo).and_then(|src_path| {
        let (rel, iw, ih) = crate::image_asset::import_file(&root, &src_path)?;
        let mut next = s.editor.scene.clone();
        let target_frame = frame(s);
        let (x, y) = if let Some(fid) = target_frame {
            let b = next.nodes[fid].bounds();
            (b.x0 + 24., b.y0 + 24.)
        } else {
            (40., 40.)
        };
        let max_side = 360.0_f64;
        let scale = (max_side / (iw.max(ih).max(1) as f64)).min(1.0);
        let w = (iw as f64 * scale).max(48.);
        let h = (ih as f64 * scale).max(48.);
        let mut node = crate::scene::Node::new("Rectangle", x, y);
        node.name = if photo.title.is_empty() {
            "Reference".into()
        } else {
            photo.title.clone()
        };
        node.d = format!("M0 0H{w:.2}V{h:.2}H0Z");
        node.image = Some(rel);
        node.parent = target_frame;
        let id = next.add(node);
        s.editor.commit_scene(next)?;
        s.editor.select_ids(vec![id]);
        workspace::switch(s, workspace::Tab::Design);
        Ok(format!("Dropped '{}' onto canvas", photo.title))
    });
    match res {
        Ok(msg) => {
            s.status = msg;
            s.tone = Tone::Good;
        }
        Err(err) => {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}

pub(super) fn pin(s: &mut State) {
    let dialog = rfd::FileDialog::new()
        .set_title("Add reference images")
        .add_filter("Pictures", &["jpg", "jpeg", "png", "webp"]);
    crate::headless::ask(s, dialog, |d| d.select_files(), move |s, files| {
    let e = &mut s.editor;
    let mut photos = e.scene.media_refs.clone();
    let mut failure = None;
    for f in files {
        if photos.len() >= references::LIMIT {
            failure = Some(format!("A board holds {} images", references::LIMIT));
            break;
        }
        match references::pin(e.file.parent().unwrap(), &f) {
            Ok(photo) => {
                if !photos.iter().any(|r| r.file == photo.file) {
                    photos.push(photo)
                }
            }
            Err(err) => {
                failure = Some(err);
                break;
            }
        }
    }
    if photos != e.scene.media_refs {
        e.record(e.scene.clone());
        e.scene.media_refs = photos;
        e.page.previews.clear_missing();
        s.status = "References added · Save to keep the board".into();
        s.tone = Tone::Good
    } else {
        s.status = "No new images".into()
    }
    if let Some(err) = failure {
        s.status = err;
        s.tone = Tone::Bad
    }
    });
}
fn frame(s: &State) -> Option<crate::scene::Id> {
    let e = &s.editor;
    e.sel
        .and_then(|id| {
            e.scene
                .nodes
                .get(id)
                .and_then(|n| if n.is_frame() { Some(id) } else { n.parent })
        })
        .or_else(|| {
            e.scene
                .order
                .iter()
                .rev()
                .copied()
                .find(|&id| e.scene.nodes[id].is_frame())
        })
}
pub(super) fn next_frame(s: &mut State) {
    let frames = s
        .editor
        .scene
        .order
        .iter()
        .rev()
        .copied()
        .filter(|&id| s.editor.scene.nodes[id].is_frame())
        .collect::<Vec<_>>();
    if frames.is_empty() {
        return;
    }
    let idx = frames
        .iter()
        .position(|&id| Some(id) == frame(s))
        .map_or(0, |i| (i + 1) % frames.len());
    s.editor.sel = Some(frames[idx]);
    s.editor.extra.clear();
}
fn strip(s: &State) -> El {
    let mut strip = row().h(40.).gap(3.);
    // These are the actual palette values, with role, hex and edit affordance on focus.
    for k in REQUIRED_PALETTE {
        let hex=s.pack().palette.get(k).unwrap_or_default();
        let key=format!("mood-{k}");
        let swatch=el().key(&key).grow(1.).min_w(0.).flex_basis(0.).radius(4.)
          .border(1.,c(0x41444a)).fill(hexc(hex)).role("button").label(format!("Edit {k} {hex}"))
          .focusable(true).on_press(move|s:&mut State|{
              workspace::switch(s,workspace::Tab::System);
              s.editor.category=0;
              s.role=k;
              s.editor.hex=rune::TextEdit::default()
          });
        strip=strip.child(chrome::tip(swatch,&key,&format!("{k}  {hex}")));
    }
    strip
}

// ---------------------------------------------------------------------------------------------
// Infinite whiteboard (FigJam-style). `<project>/board.json` holds where every reference sits
// plus stickies, sections and connectors; it loads lazily the first time the tab is shown.
// ---------------------------------------------------------------------------------------------

pub(super) const MIN_ZOOM: f32 = 0.25;
pub(super) const MAX_ZOOM: f32 = 2.5;
const BLUE: u32 = 0x2e90ff;
const STAGE: u32 = 0x17191c;
const UNDO_LIMIT: usize = 64;
/// Pen sizes in the dock: name, world width, opacity.
const PEN_SIZES: [(&str, f32, f32); 3] = [("Fine", 2., 1.), ("Marker", 5., 1.), ("Highlighter", 18., 0.38)];
/// Screen points of slack around the stage when culling, so title bars and shadows stay drawn.
const CULL_PAD: f32 = 80.;
const DOCK_ROW_H: f32 = 56.;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::view) enum Tool {
    #[default]
    Select,
    Hand,
    Sticky,
    Section,
    Connect,
    Pen,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(in crate::view) enum Pick {
    Item(String),
    Link(String),
}

enum Gesture {
    Pan { start: [f32; 2], moved: bool },
    Move { carry: Vec<String>, before: Board, last: [f32; 2], moved: bool },
    Resize { id: String, before: Board, start: BoardRect, aspect: Option<f32> },
    Wire { from: String },
    /// Pen: world points so far (raw; `Board::add_stroke` decimates on release).
    Draw { before: Board, start: [f32; 2], points: Vec<[f32; 2]> },
}

enum Undo {
    Board(Board),
    /// The board before a change someone else saved landed.
    Outside(Board),
    /// A scene change (reference added or removed); `Some` also restores the board as it was.
    Scene(Option<Board>),
}

/// Camera, tools, selection and history for the whiteboard. Lives on the editor, one per tab.
#[derive(Default)]
pub(in crate::view) struct Canvas {
    pub(in crate::view) doc: Option<Board>,
    /// `board.json` as last read or written here. `doc` differs from it only by unsaved edits.
    base: Board,
    /// The last save couldn't get the lock. The edit stays here and `retry` saves it.
    waiting: bool,
    /// Closing was already held back once for the waiting edit.
    held_close: bool,
    root: Option<PathBuf>,
    error: Option<String>,
    /// `board.json` could not be read, so `doc` is a stand-in that nobody has edited yet.
    damaged: bool,
    pan: [f32; 2],
    zoom: f32,
    viewport: [f32; 2],
    framed: bool,
    tool: Tool,
    color: usize,
    pick: Option<Pick>,
    connect_from: Option<String>,
    wire_to: Option<[f32; 2]>,
    pub(in crate::view) editing: Option<String>,
    edit: TextEdit,
    gesture: Option<Gesture>,
    undo: Vec<Undo>,
    pub(in crate::view) rev: u64,
    swatches: Option<(String, Vec<String>)>,
    space: bool,
    drop_anchor: Option<[f32; 2]>,
    strip: bool,
    tags_open: bool,
    pen_color: usize,
    pen_size: usize,
    /// `board.json` length + mtime as last read or written here; a change means another writer.
    disk_stamp: (u64, u128),
}

impl Canvas {
    fn z(&self) -> f32 {
        if self.zoom > 0. { self.zoom } else { 1. }
    }
    fn bump(&mut self) {
        self.rev = self.rev.wrapping_add(1);
    }
    fn to_world(&self, x: f32, y: f32) -> [f32; 2] {
        let z = self.z();
        [(x - self.pan[0]) / z, (y - self.pan[1]) / z]
    }
    fn center_world(&self) -> [f32; 2] {
        let [w, h] = self.viewport;
        let [x, y] = self.to_world(w * 0.5, h * 0.4);
        [x - moodboard::IMAGE_W * 0.5, y]
    }
    fn zoom_at(&mut self, factor: f32, sx: f32, sy: f32) {
        let z = self.z();
        let next = (z * factor).clamp(MIN_ZOOM, MAX_ZOOM);
        if !next.is_finite() || (next - z).abs() < 1e-5 {
            return;
        }
        self.pan[0] = sx - (sx - self.pan[0]) * (next / z);
        self.pan[1] = sy - (sy - self.pan[1]) * (next / z);
        self.zoom = next;
    }
    fn zoom_center(&mut self, factor: f32) {
        let [w, h] = self.viewport;
        self.zoom_at(factor, w * 0.5, h * 0.5);
    }
    fn fit(&mut self, files: &[String]) {
        let [vw, vh] = self.viewport;
        if vw <= 0. || vh <= 0. {
            return;
        }
        let Some(b) = self.doc.as_ref().and_then(|d| d.bounds(files)) else {
            self.zoom = 1.;
            self.pan = [vw * 0.5 - moodboard::IMAGE_W * 0.5, vh * 0.35];
            return;
        };
        // Leave room for the top edge and the floating dock.
        let z = ((vw - 120.) / b.w.max(1.)).min((vh - 180.) / b.h.max(1.)).clamp(MIN_ZOOM, 1.);
        self.zoom = z;
        self.pan = [vw * 0.5 - (b.x + b.w * 0.5) * z, (vh - 70.) * 0.5 - (b.y + b.h * 0.5) * z];
    }
    fn push_undo(&mut self, u: Undo) {
        self.undo.push(u);
        if self.undo.len() > UNDO_LIMIT {
            self.undo.remove(0);
        }
    }
    /// Saves the board, with whatever others saved since it was last read. `placed` are pictures
    /// the app put down itself. When something did land, returns the board both sides started
    /// from and the other side's board.
    fn persist(&mut self, placed: &[String]) -> Option<(Board, Board)> {
        self.bump();
        let (root, doc) = (self.root.as_ref()?, self.doc.as_ref()?);
        // An agent reads and writes the board under this lock. Saving without it can lose an edit
        // as soon as there are two, so the edit waits here instead.
        let lock = crate::pack::SaveLock::acquire(&root.join(".atomic-history"), "busy");
        self.waiting = lock.is_err();
        self.held_close &= self.waiting;
        let Ok(_lock) = lock else {
            self.error = Some("Waiting for an agent to finish saving".into());
            return None;
        };
        let saved = match moodboard::save_over(root, &self.base, doc, placed) {
            Ok(saved) => saved,
            Err(err) => {
                self.error = Some(err);
                return None;
            }
        };
        self.disk_stamp = disk_stamp(root);
        self.error = saved.clash.then(|| {
            "Yours was kept. Copy in .atomic-history/conflicts. An item you changed was also changed outside this window.".into()
        });
        let repaired = std::mem::take(&mut self.damaged);
        let started = std::mem::replace(&mut self.base, saved.board.clone());
        self.doc = Some(saved.board);
        self.drop_gone();
        // Undo must not bring back the stand-in for a file that has since been repaired.
        saved.theirs.filter(|_| !repaired).map(|theirs| (started, theirs))
    }
    /// Saves an edit that was waiting for the lock. Runs from the poll, so it never waits itself.
    fn retry(&mut self) -> bool {
        if !self.waiting || self.gesture.is_some() || self.editing.is_some() {
            return false;
        }
        let Some(root) = &self.root else { return false; };
        if crate::pack::SaveLock::try_once(&root.join(".atomic-history")).is_err() {
            return false;
        }
        self.save_waiting();
        true
    }
    /// Whatever landed with the edit is its own undo step.
    fn save_waiting(&mut self) {
        let mine = self.doc.clone();
        if self.persist(&[]).is_some()
            && let Some(mine) = mine
        {
            self.push_undo(Undo::Outside(mine));
        }
    }
    /// Before this board goes away. An edit that still can't be saved is kept as a copy. False
    /// when not even that worked.
    fn leave(&mut self) -> bool {
        if self.waiting {
            self.save_waiting();
        }
        if !self.waiting {
            return true;
        }
        let (Some(root), Some(doc)) = (&self.root, &self.doc) else { return true; };
        serde_json::to_vec_pretty(doc)
            .is_ok_and(|bytes| crate::reconcile::keep_copy(root, "unsaved", "board.json", &bytes).is_ok())
    }
    /// Saves the change made since `before` as one undo step. Anything that landed with it is its
    /// own step below, so undoing the change keeps it.
    fn persist_step(&mut self, before: Board, step: fn(Board) -> Undo) {
        if let Some((base, theirs)) = self.persist(&[]) {
            let landed = moodboard::merge(&base, &before, &theirs).0;
            self.push_undo(Undo::Outside(before));
            self.push_undo(step(landed));
        } else {
            self.push_undo(step(before));
        }
    }
    /// Puts back an earlier board, together with anything saved outside in the meantime.
    fn go_back(&mut self, prev: Board) {
        self.doc = Some(prev.clone());
        self.pick = None;
        if self.persist(&[]).is_some() {
            self.push_undo(Undo::Outside(prev));
        }
    }
    /// Lets go of items that no longer exist.
    fn drop_gone(&mut self) {
        let Some(doc) = &self.doc else { return };
        let gone = |id: &str| doc.kind(id).is_none() && !doc.connectors.iter().any(|c| c.id == id);
        let connect_gone = self.connect_from.as_deref().is_some_and(gone);
        if self.pick.as_ref().is_some_and(|p| match p {
            Pick::Item(id) | Pick::Link(id) => gone(id),
        }) {
            self.pick = None;
            self.swatches = None;
        }
        if connect_gone {
            self.connect_from = None;
        }
    }
    /// The world rectangle the stage shows, padded by `pad` screen points; None before layout.
    fn visible_world(&self, pad: f32) -> Option<BoardRect> {
        let [vw, vh] = self.viewport;
        if vw <= 0. || vh <= 0. {
            return None;
        }
        let z = self.z();
        let [x, y] = self.to_world(-pad, -pad);
        Some(BoardRect::new(x, y, (vw + pad * 2.) / z, (vh + pad * 2.) / z))
    }
    fn pen(&self) -> (&'static str, f32, f32) {
        let (_, w, o) = PEN_SIZES[self.pen_size % PEN_SIZES.len()];
        (STROKE_COLORS[self.pen_color % STROKE_COLORS.len()], w, o)
    }
    /// Re-reads `board.json` when another writer (an agent through `atomic_board`) changed it.
    /// Waits while a drag or text edit is in flight so neither is clobbered; the change lands
    /// as one undo step.
    fn reload_from_disk(&mut self) -> bool {
        let Some(root) = self.root.clone() else {
            return false;
        };
        if self.doc.is_none() || self.gesture.is_some() || self.editing.is_some() {
            return false;
        }
        if self.waiting {
            return self.retry();
        }
        let stamp = disk_stamp(&root);
        if stamp == self.disk_stamp {
            return false;
        }
        let Ok(next) = moodboard::load(&root) else { return false; };
        self.apply_reload(stamp, next)
    }

    fn apply_reload(&mut self, stamp: (u64, u128), next: Board) -> bool {
        if self.waiting {
            return self.retry();
        }
        self.disk_stamp = stamp;
        if !self.damaged
            && let Some(mine) = self.doc.clone().filter(|doc| *doc != self.base)
        {
            // An edit here isn't safely on disk yet: merge it in and save again.
            if self.persist(&[]).is_some() {
                self.push_undo(Undo::Outside(mine));
            }
            return true;
        }
        self.base = next.clone();
        if self.doc.as_ref() == Some(&next) {
            return false;
        }
        // Undo must not bring back the stand-in for a file that has since been repaired.
        if let Some(prev) = self.doc.replace(next)
            && !std::mem::take(&mut self.damaged)
        {
            self.push_undo(Undo::Outside(prev));
        }
        self.drop_gone();
        self.error = None;
        self.bump();
        true
    }
    fn commit(&mut self, before: Board) {
        if self.doc.as_ref() != Some(&before) {
            self.persist_step(before, Undo::Board);
        }
    }
    fn pick_id(&self) -> Option<&str> {
        match &self.pick {
            Some(Pick::Item(id)) => Some(id),
            _ => None,
        }
    }
}

/// Right-click on a board item: select it and copy its `atomic://` deep link.
fn copy_item_link(s: &mut State, id: &str, tx: &mut Tx) {
    let b = &mut s.editor.board;
    b.pick = Some(Pick::Item(id.to_owned()));
    b.bump();
    let link = crate::recent::DeepLink { tab: Some("board"), asset: Some(id), ..Default::default() };
    project::copy_deep_link(s, &link, tx);
}

/// A deep link's `asset`: selects that reference (by file, `assets/<file>` or bare name) or
/// sticky/section id on the Moodboard and centers it. False when the board has no such item.
pub(super) fn focus_item(s: &mut State, asset: &str) -> bool {
    let e = &mut s.editor;
    if e.specimens {
        e.specimens = false;
        open(e);
    }
    let Some(doc) = e.board.doc.as_ref() else {
        return false;
    };
    let want = asset.trim_start_matches("./");
    let name = want.rsplit('/').next().unwrap_or(want);
    let id = [want, name]
        .into_iter()
        .find(|k| doc.kind(k).is_some())
        .map(str::to_owned)
        .or_else(|| doc.placements.keys().find(|k| k.rsplit('/').next() == Some(name)).cloned());
    let Some(id) = id else {
        return false;
    };
    let rect = doc.rect(&id);
    let b = &mut e.board;
    b.pick = Some(Pick::Item(id));
    if let Some(r) = rect
        && b.viewport[0] > 0.
    {
        let z = b.z();
        b.pan = [b.viewport[0] * 0.5 - (r.x + r.w * 0.5) * z, b.viewport[1] * 0.45 - (r.y + r.h * 0.5) * z];
        b.framed = true;
    }
    b.bump();
    true
}

fn disk_stamp(root: &Path) -> (u64, u128) {
    crate::recent::file_mtime_key(&root.join(moodboard::FILE))
}

/// True when `r` lies wholly outside the padded visible world rect (`None` shows everything).
fn culled(view: Option<BoardRect>, r: &BoardRect) -> bool {
    view.is_some_and(|v| !v.overlaps(r))
}

/// Top of the dock row: pinned above the stage's bottom edge, never above its top.
fn dock_top(vh: f32) -> f32 {
    (vh - DOCK_ROW_H - 10.).max(0.)
}

fn board_root(file: &Path) -> Option<PathBuf> {
    if file.as_os_str().is_empty() {
        return None;
    }
    crate::pages::project_root_for(file)
}

fn ref_files(e: &editor::Editor) -> Vec<String> {
    e.scene.media_refs.iter().map(|r| r.file.clone()).collect()
}

/// Lazy load when the Moodboard tab opens (zero project-open cost), then place new references.
pub(super) fn open(e: &mut editor::Editor) {
    sync(e);
}

/// Saves an edit that waited for an agent, on whichever tab the window shows.
pub(super) fn retry_save(s: &mut State) -> bool {
    s.editor.board.retry()
}

/// False holds the window open: an edit is still waiting for an agent. Closing again closes it
/// and keeps the edit as a copy, so a lock nobody lets go of can't trap the window.
pub(super) fn ready_to_close(s: &mut State) -> bool {
    let b = &mut s.editor.board;
    if b.waiting {
        b.save_waiting();
    }
    if !b.waiting || (b.held_close && b.leave()) {
        return true;
    }
    b.held_close = true;
    status(
        s,
        "Moodboard edit not saved yet. Close again to keep a copy in .atomic-history/unsaved",
        Tone::Bad,
    );
    false
}

/// Auto-place new references and fit image heights once previews are known. Runs from the
/// poll loop only while the Moodboard tab is showing references.
pub(super) fn tick(s: &mut State) -> bool {
    let e = &mut s.editor;
    if e.tab != workspace::Tab::Mood || e.specimens {
        return false;
    }
    sync(e)
}

fn sync(e: &mut editor::Editor) -> bool {
    let root = board_root(&e.file);
    let mut changed = false;
    if e.board.root != root {
        e.board.leave();
        let keep_view = (e.board.zoom, e.board.viewport, e.board.strip, e.board.rev);
        e.board = Canvas::default();
        (e.board.zoom, e.board.viewport, e.board.strip, e.board.rev) = keep_view;
        e.board.root = root.clone();
        e.board.bump();
        changed = true;
    }
    let Some(root) = root else {
        return changed;
    };
    if e.board.doc.is_none() {
        e.board.disk_stamp = disk_stamp(&root);
        match moodboard::load(&root) {
            Ok(d) => {
                e.board.base = d.clone();
                e.board.doc = Some(d);
            }
            Err(err) => {
                // Keep the broken file untouched until the first edit rewrites it.
                e.board.error = Some(format!("This board can't be read. Your next edit saves a copy of it first. {err}"));
                e.board.damaged = true;
                e.board.doc = Some(Board::default());
            }
        }
        e.board.bump();
        changed = true;
    }
    if e.board.gesture.is_some() || e.board.editing.is_some() {
        return changed;
    }
    let files = ref_files(e);
    // An agent may have placed new references in board.json before atomic.json reloaded:
    // read its placements first instead of auto-placing over them.
    if files.iter().any(|f| e.board.doc.as_ref().is_some_and(|d| !d.placements.contains_key(f))) {
        changed |= e.board.reload_from_disk();
    }
    let file_root = e.file.parent();
    let previews = &e.page.previews;
    let aspect = |f: &str| match previews.lookup(file_root, f) {
        previews::Preview::Ready(px) => {
            let (w, h) = px.size();
            (w > 0 && h > 0).then(|| h as f32 / w as f32)
        }
        _ => None,
    };
    let anchor = e.board.drop_anchor;
    let doc = e.board.doc.get_or_insert_with(Board::default);
    let mut placed = doc.place_missing(&files, anchor, aspect);
    if !placed.is_empty() {
        e.board.drop_anchor = None;
    }
    for f in &files {
        if let Some(r) = doc.placements.get_mut(f)
            && !r.fitted
            && let Some(a) = aspect(f)
        {
            r.h = (r.w * a).clamp(40., 4000.);
            r.fitted = true;
            placed.push(f.clone());
        }
    }
    if !placed.is_empty() {
        // Placing images is not an edit: it never replaces a file that can't be read.
        if e.board.damaged || moodboard::load(&root).is_err() {
            for f in &placed {
                if let Some(r) = e.board.doc.as_ref().and_then(|d| d.placements.get(f)) {
                    e.board.base.placements.insert(f.clone(), *r);
                }
            }
            e.board.bump();
        } else {
            let mine = e.board.doc.clone();
            if e.board.persist(&placed).is_some()
                && let Some(mine) = mine
            {
                e.board.push_undo(Undo::Outside(mine));
            }
        }
        changed = true;
    }
    if !e.board.framed && e.board.viewport[0] > 0. {
        e.board.fit(&files);
        e.board.framed = true;
        e.board.bump();
        changed = true;
    }
    changed
}

/// Live reload: picks up `board.json` writes from other processes (throttled stat, Mood tab only).
pub(super) struct BoardRequest {
    root: PathBuf,
    rev: u64,
    stamp: (u64, u128),
}

pub(super) fn refresh_request(e: &editor::Editor) -> Option<BoardRequest> {
    let b = &e.board;
    if e.tab != workspace::Tab::Mood || e.specimens || b.doc.is_none()
        || b.gesture.is_some() || b.editing.is_some() { return None; }
    let root = b.root.clone()?;
    let stamp = disk_stamp(&root);
    (stamp != b.disk_stamp).then_some(BoardRequest { root, rev: b.rev, stamp })
}

/// `None` when `board.json` could not be loaded.
pub(super) struct BoardUpdate(BoardRequest, Option<Board>);

impl BoardRequest {
    pub(super) fn read(self) -> BoardUpdate {
        let doc = moodboard::load(&self.root).ok();
        BoardUpdate(self, doc)
    }
}

impl BoardUpdate {
    pub(super) fn apply(self, s: &mut State) -> bool {
        let Some(now) = refresh_request(&s.editor) else { return false; };
        if now.root != self.0.root || now.rev != self.0.rev || now.stamp != self.0.stamp { return false; }
        let Some(doc) = self.1 else {
            // Damaged: wait for the next write instead of reading it on every poll.
            s.editor.board.disk_stamp = now.stamp;
            return false;
        };
        if !s.editor.board.apply_reload(now.stamp, doc) { return false; }
        status(s, "Board updated on disk · Undo to revert", Tone::Quiet);
        true
    }
}

fn status(s: &mut State, msg: impl Into<String>, tone: Tone) {
    s.status = msg.into();
    s.tone = tone;
}

fn commit_edit(s: &mut State) {
    let b = &mut s.editor.board;
    let Some(id) = b.editing.take() else {
        return;
    };
    let text = b.edit.text.clone();
    b.edit = TextEdit::default();
    if let Some(doc) = b.doc.as_mut()
        && doc.text(&id).is_some_and(|t| t != text)
    {
        let before = doc.clone();
        doc.set_text(&id, &text);
        b.commit(before);
    }
    b.bump();
}

fn begin_edit(s: &mut State, id: &str, tx: &mut Tx) {
    if s.editor.board.editing.as_deref() == Some(id) {
        return;
    }
    commit_edit(s);
    let b = &mut s.editor.board;
    let Some(text) = b.doc.as_ref().and_then(|d| d.text(id)) else {
        return;
    };
    let link = b.doc.as_ref().is_some_and(|d| d.connectors.iter().any(|c| c.id == id));
    b.edit = TextEdit::new(text);
    b.editing = Some(id.to_owned());
    b.pick = Some(if link { Pick::Link(id.to_owned()) } else { Pick::Item(id.to_owned()) });
    b.bump();
    tx.focus("board-edit", false);
}

fn set_tool(s: &mut State, tool: Tool) {
    commit_edit(s);
    let b = &mut s.editor.board;
    b.tool = tool;
    b.connect_from = None;
    b.bump();
}

/// Runs a board command from the palette on the open whiteboard.
pub(super) fn command(s: &mut State, id: &str) {
    s.editor.specimens = false;
    workspace::switch(s, workspace::Tab::Mood);
    let (tool, hint) = match id {
        "board.sticky" => (Tool::Sticky, "Click the board to add a sticky note"),
        "board.section" => (Tool::Section, "Drag on the board to draw a section"),
        "board.connect" => (Tool::Connect, "Click two items to connect them"),
        _ => {
            let files = ref_files(&s.editor);
            let b = &mut s.editor.board;
            b.fit(&files);
            // A board that was never shown has no size yet: let it fit itself on its first frame.
            b.framed = b.viewport[0] > 0.;
            b.bump();
            return;
        }
    };
    set_tool(s, tool);
    status(s, hint, Tone::Quiet);
}

pub(super) fn undo(s: &mut State) {
    commit_edit(s);
    let b = &mut s.editor.board;
    match b.undo.pop() {
        Some(Undo::Board(prev)) => {
            b.go_back(prev);
            status(s, "Board change undone", Tone::Quiet);
        }
        Some(Undo::Outside(prev)) => {
            // The board has no redo, so the change stays available as a copy.
            let kept = b.root.as_ref().zip(b.doc.as_ref()).map_or(Ok(()), |(root, doc)| {
                let bytes = serde_json::to_vec_pretty(doc).map_err(std::io::Error::other)?;
                crate::reconcile::keep_copy(root, "conflicts", "board.json", &bytes).map(drop)
            });
            if let Err(err) = kept {
                b.push_undo(Undo::Outside(prev));
                status(s, format!("Not undone. Could not keep a copy of the board: {err}"), Tone::Bad);
                return;
            }
            b.go_back(prev);
            status(s, "Undid a change made outside this window. A copy is in .atomic-history/conflicts", Tone::Quiet);
        }
        Some(Undo::Scene(prev)) => {
            if let Some(prev) = prev {
                b.go_back(prev);
            }
            s.history(false);
        }
        None => s.history(false),
    }
}

fn can_undo(e: &editor::Editor) -> bool {
    !e.board.undo.is_empty() || !e.undo.is_empty()
}

fn delete_ref(s: &mut State, file: &str) {
    let e = &mut s.editor;
    let Some(idx) = e.scene.media_refs.iter().position(|r| r.file == file) else {
        return;
    };
    e.record(e.scene.clone());
    e.scene.media_refs.remove(idx);
    if let Some(tag) = e.curate_tag_filter.as_deref()
        && !e.scene.media_refs.iter().any(|r| r.tags.iter().any(|t| t == tag))
    {
        e.curate_tag_filter = None;
    }
    let b = &mut e.board;
    let before = b.doc.clone();
    if let Some(doc) = b.doc.as_mut() {
        doc.remove(file);
    }
    b.pick = None;
    b.swatches = None;
    match before {
        Some(before) => b.persist_step(before, |b| Undo::Scene(Some(b))),
        None => b.push_undo(Undo::Scene(None)),
    }
    status(s, "Reference removed · Undo to restore", Tone::Quiet);
}

fn delete_selected(s: &mut State) {
    commit_edit(s);
    let Some(pick) = s.editor.board.pick.clone() else {
        return;
    };
    match pick {
        Pick::Item(id) => {
            let kind = s.editor.board.doc.as_ref().and_then(|d| d.kind(&id));
            if kind == Some(ItemKind::Image) {
                delete_ref(s, &id);
                return;
            }
            let b = &mut s.editor.board;
            if let Some(doc) = b.doc.as_mut() {
                let before = doc.clone();
                doc.remove(&id);
                b.commit(before);
            }
            b.pick = None;
            b.bump();
        }
        Pick::Link(id) => {
            let b = &mut s.editor.board;
            if let Some(doc) = b.doc.as_mut() {
                let before = doc.clone();
                doc.disconnect(&id);
                b.commit(before);
            }
            b.pick = None;
            b.bump();
        }
    }
}

fn connect(s: &mut State, from: &str, to: &str) {
    let b = &mut s.editor.board;
    b.connect_from = None;
    b.wire_to = None;
    let Some(doc) = b.doc.as_mut() else {
        return;
    };
    let before = doc.clone();
    if let Some(link) = doc.connect(from, to) {
        b.commit(before);
        b.pick = Some(Pick::Link(link));
        b.tool = Tool::Select;
        status(s, "Connected · Delete removes the arrow", Tone::Good);
    }
    s.editor.board.bump();
}

/// Background, middle-button, Space and Hand-tool drags all pan the camera.
fn pan_drag(s: &mut State, d: &Drag) -> bool {
    let b = &mut s.editor.board;
    match d.phase {
        Phase::Down => b.gesture = Some(Gesture::Pan { start: b.pan, moved: false }),
        Phase::Move | Phase::Up => {
            if let Some(Gesture::Pan { start, moved }) = &mut b.gesture {
                *moved |= d.dx.abs() + d.dy.abs() > 3.;
                b.pan = [start[0] + d.dx, start[1] + d.dy];
            }
        }
    }
    let moved = matches!(b.gesture, Some(Gesture::Pan { moved: true, .. }));
    if d.phase == Phase::Up {
        b.gesture = None;
    }
    b.bump();
    moved
}

fn wants_pan(s: &State, tx: &Tx) -> bool {
    let b = &s.editor.board;
    tx.button() == rune::PointerButton::Middle || b.space || b.tool == Tool::Hand
}

fn stage_drag(s: &mut State, d: &mut Drag, tx: &mut Tx) {
    tx.instant();
    let primary = tx.button() == rune::PointerButton::Primary;
    let tool = s.editor.board.tool;
    if d.phase == Phase::Down && s.editor.board.editing.is_some() {
        commit_edit(s);
        tx.blur();
    }
    if primary && !wants_pan(s, tx) && matches!(tool, Tool::Sticky | Tool::Section) {
        create_drag(s, d, tx, tool);
        return;
    }
    if matches!(s.editor.board.gesture, Some(Gesture::Draw { .. }))
        || (d.phase == Phase::Down && primary && !wants_pan(s, tx) && tool == Tool::Pen)
    {
        let origin = s.editor.board.to_world(0., 0.);
        pen_drag(s, d, origin);
        return;
    }
    if matches!(s.editor.board.gesture, Some(Gesture::Move { .. })) {
        move_phase(s, d);
        return;
    }
    if d.phase == Phase::Down && primary && !wants_pan(s, tx) && tool == Tool::Select {
        let at = s.editor.board.to_world(d.x, d.y);
        if pick_stroke(s, at) {
            return;
        }
    }
    let moved = pan_drag(s, d);
    if d.phase == Phase::Up && !moved && primary {
        let b = &mut s.editor.board;
        b.pick = None;
        b.connect_from = None;
        b.swatches = None;
        b.bump();
    }
}

/// Sticky tool: press drops a note and drags it. Section tool: press-drag draws the section.
fn create_drag(s: &mut State, d: &mut Drag, tx: &mut Tx, tool: Tool) {
    let b = &mut s.editor.board;
    match d.phase {
        Phase::Down => {
            let [wx, wy] = b.to_world(d.x, d.y);
            let color = STICKY_COLORS[b.color % STICKY_COLORS.len()];
            let Some(doc) = b.doc.as_mut() else {
                return;
            };
            let before = doc.clone();
            if tool == Tool::Sticky {
                let id = doc.add_sticky(wx - 100., wy - 100., color);
                b.pick = Some(Pick::Item(id.clone()));
                b.gesture = Some(Gesture::Move { carry: vec![id], before, last: [0., 0.], moved: true });
            } else {
                let id = doc.add_section(wx, wy, 80., 80.);
                let start = doc.rect(&id).unwrap_or_default();
                b.pick = Some(Pick::Item(id.clone()));
                b.gesture = Some(Gesture::Resize { id, before, start, aspect: None });
            }
        }
        Phase::Move | Phase::Up => {
            let z = b.z();
            match &mut b.gesture {
                Some(Gesture::Move { carry, last, .. }) => {
                    let (dx, dy) = ((d.dx - last[0]) / z, (d.dy - last[1]) / z);
                    *last = [d.dx, d.dy];
                    if let Some(doc) = b.doc.as_mut() {
                        doc.shift(carry, dx, dy);
                    }
                }
                Some(Gesture::Resize { id, .. }) => {
                    let (w, h) = (d.dx / z, d.dy / z);
                    let (w, h) = if d.dx.abs() < 8. && d.dy.abs() < 8. { (480., 320.) } else { (w, h) };
                    if let Some(doc) = b.doc.as_mut() {
                        doc.resize(id, w.max(80.), h.max(80.));
                    }
                }
                _ => {}
            }
            if d.phase == Phase::Up {
                let created = match b.gesture.take() {
                    Some(Gesture::Move { before, carry, .. }) => Some((before, carry[0].clone())),
                    Some(Gesture::Resize { before, id, .. }) => Some((before, id)),
                    _ => None,
                };
                b.tool = Tool::Select;
                if let Some((before, id)) = created {
                    if d.cancelled() {
                        b.doc = Some(before);
                        b.pick = None;
                    } else {
                        b.commit(before);
                        if tool == Tool::Sticky {
                            begin_edit(s, &id, tx);
                        }
                    }
                }
            }
        }
    }
    s.editor.board.bump();
}

/// Freehand pen: records world points as the pointer moves, stored as one stroke on release.
/// `origin` is the world point at the dragged element's top-left.
fn pen_drag(s: &mut State, d: &mut Drag, origin: [f32; 2]) {
    let b = &mut s.editor.board;
    let z = b.z();
    match d.phase {
        Phase::Down => {
            let Some(doc) = b.doc.as_ref() else {
                return;
            };
            let start = [origin[0] + d.x / z, origin[1] + d.y / z];
            b.pick = None;
            b.swatches = None;
            b.gesture = Some(Gesture::Draw { before: doc.clone(), start, points: vec![start] });
        }
        Phase::Move | Phase::Up => {
            if let Some(Gesture::Draw { start, points, .. }) = &mut b.gesture {
                let p = [start[0] + d.dx / z, start[1] + d.dy / z];
                let last = points.last().copied().unwrap_or(p);
                let far = (p[0] - last[0]).hypot(p[1] - last[1]) >= moodboard::MIN_STEP;
                if (far || d.phase == Phase::Up) && points.len() < moodboard::MAX_POINTS * 8 {
                    points.push(p);
                }
            }
            if d.phase == Phase::Up
                && let Some(Gesture::Draw { before, points, .. }) = b.gesture.take()
                && !d.cancelled()
            {
                let (hex, width, opacity) = b.pen();
                if let Some(doc) = b.doc.as_mut()
                    && doc.add_stroke(&points, hex, width, opacity).is_some()
                {
                    b.commit(before);
                }
            }
        }
    }
    b.bump();
}

/// Selects the topmost pen stroke near world point `at` and starts moving it.
fn pick_stroke(s: &mut State, at: [f32; 2]) -> bool {
    let b = &mut s.editor.board;
    let Some(doc) = b.doc.as_ref() else {
        return false;
    };
    let Some(id) = doc.stroke_at(at, 6. / b.z()).map(str::to_owned) else {
        return false;
    };
    commit_edit(s);
    let b = &mut s.editor.board;
    let Some(doc) = b.doc.as_ref() else {
        return false;
    };
    b.swatches = None;
    b.gesture = Some(Gesture::Move { carry: vec![id.clone()], before: doc.clone(), last: [0., 0.], moved: false });
    b.pick = Some(Pick::Item(id));
    b.bump();
    true
}

/// Move/Up phases of a move gesture (items and strokes alike).
fn move_phase(s: &mut State, d: &mut Drag) {
    let b = &mut s.editor.board;
    if d.phase == Phase::Down {
        return;
    }
    let z = b.z();
    if let Some(Gesture::Move { carry, last, moved, .. }) = &mut b.gesture {
        let (dx, dy) = ((d.dx - last[0]) / z, (d.dy - last[1]) / z);
        *last = [d.dx, d.dy];
        *moved |= d.dx.abs() + d.dy.abs() > 2.;
        if *moved && let Some(doc) = b.doc.as_mut() {
            doc.shift(carry, dx, dy);
        }
    }
    if d.phase == Phase::Up
        && let Some(Gesture::Move { before, moved, .. }) = b.gesture.take()
    {
        if d.cancelled() {
            b.doc = Some(before);
        } else if moved {
            b.commit(before);
        }
    }
    b.bump();
}

/// `title` marks a section's title bar, which sits above the section's own top-left corner.
fn item_drag(s: &mut State, d: &mut Drag, tx: &mut Tx, id: &str, title: bool) {
    tx.instant();
    if wants_pan(s, tx) {
        pan_drag(s, d);
        return;
    }
    let b = &mut s.editor.board;
    let z = b.z();
    let origin = b.doc.as_ref().and_then(|doc| doc.rect(id)).map(|r| {
        let lift = if title { (26. * z.max(0.3) + 6.) / z } else { 0. };
        [r.x, r.y - lift]
    });
    if matches!(b.gesture, Some(Gesture::Draw { .. })) || (b.tool == Tool::Pen && d.phase == Phase::Down) {
        if let Some(o) = origin {
            pen_drag(s, d, o);
        }
        return;
    }
    if d.phase == Phase::Down
        && b.tool == Tool::Select
        && b.editing.as_deref() != Some(id)
        && let Some(o) = origin
        && pick_stroke(s, [o[0] + d.x / z, o[1] + d.y / z])
    {
        return;
    }
    let b = &mut s.editor.board;
    if b.tool == Tool::Connect {
        if d.phase == Phase::Down {
            match b.connect_from.clone() {
                Some(from) if from != id => connect(s, &from, id),
                _ => {
                    b.connect_from = Some(id.to_owned());
                    b.pick = Some(Pick::Item(id.to_owned()));
                    b.bump();
                    status(s, "Now click the item to connect to", Tone::Quiet);
                }
            }
        }
        return;
    }
    match d.phase {
        Phase::Down => {
            if b.editing.as_deref() != Some(id) {
                commit_edit(s);
            }
            let b = &mut s.editor.board;
            if b.tool != Tool::Select {
                b.tool = Tool::Select;
            }
            if b.pick_id() != Some(id) {
                b.swatches = None;
            }
            b.pick = Some(Pick::Item(id.to_owned()));
            let Some(doc) = b.doc.as_ref() else {
                return;
            };
            let kind = doc.kind(id);
            if d.clicks >= 2 && matches!(kind, Some(ItemKind::Sticky | ItemKind::Section)) {
                begin_edit(s, id, tx);
                return;
            }
            b.gesture = Some(Gesture::Move {
                carry: doc.carried(id),
                before: doc.clone(),
                last: [0., 0.],
                moved: false,
            });
        }
        Phase::Move | Phase::Up => move_phase(s, d),
    }
    s.editor.board.bump();
}

/// Connector midpoint handle: click selects, double-click edits the label.
fn link_drag(s: &mut State, d: &mut Drag, tx: &mut Tx, id: &str) {
    tx.instant();
    if d.phase != Phase::Down {
        return;
    }
    if d.clicks >= 2 {
        begin_edit(s, id, tx);
        return;
    }
    if s.editor.board.editing.as_deref() != Some(id) {
        commit_edit(s);
    }
    let b = &mut s.editor.board;
    b.pick = Some(Pick::Link(id.to_owned()));
    b.swatches = None;
    b.bump();
}

fn resize_drag(s: &mut State, d: &mut Drag, tx: &mut Tx, id: &str) {
    tx.instant();
    let b = &mut s.editor.board;
    let z = b.z();
    match d.phase {
        Phase::Down => {
            let Some(doc) = b.doc.as_ref() else {
                return;
            };
            let Some(start) = doc.rect(id) else {
                return;
            };
            let aspect = (doc.kind(id) == Some(ItemKind::Image) && start.w > 0.).then(|| start.h / start.w);
            b.gesture = Some(Gesture::Resize { id: id.to_owned(), before: doc.clone(), start, aspect });
        }
        Phase::Move | Phase::Up => {
            if let Some(Gesture::Resize { id, start, aspect, .. }) = &b.gesture {
                let w = start.w + d.dx / z;
                let h = aspect.map_or(start.h + d.dy / z, |a| w.max(40.) * a);
                let id = id.clone();
                if let Some(doc) = b.doc.as_mut() {
                    doc.resize(&id, w, h);
                }
            }
            if d.phase == Phase::Up
                && let Some(Gesture::Resize { before, .. }) = b.gesture.take()
            {
                if d.cancelled() {
                    b.doc = Some(before);
                } else {
                    b.commit(before);
                }
            }
        }
    }
    b.bump();
}

/// Drag from the blue handle of a selected item and release over another to link them.
fn wire_drag(s: &mut State, d: &mut Drag, tx: &mut Tx, id: &str, origin: [f32; 2]) {
    tx.instant();
    let files = ref_files(&s.editor);
    let b = &mut s.editor.board;
    let z = b.z();
    let at = [origin[0] + d.dx / z, origin[1] + d.dy / z];
    match d.phase {
        Phase::Down => {
            b.gesture = Some(Gesture::Wire { from: id.to_owned() });
            b.connect_from = Some(id.to_owned());
            b.wire_to = Some(at);
        }
        Phase::Move => b.wire_to = Some(at),
        Phase::Up => {
            let from = match b.gesture.take() {
                Some(Gesture::Wire { from, .. }) => from,
                _ => id.to_owned(),
            };
            b.wire_to = None;
            b.connect_from = None;
            let target = b.doc.as_ref().and_then(|doc| doc.hit(&files, at));
            match target {
                Some(to) if !d.cancelled() && to != from => connect(s, &from, &to),
                _ => {}
            }
        }
    }
    s.editor.board.bump();
}

pub(super) fn capture(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    let e = &s.editor;
    if e.tab != workspace::Tab::Mood || e.specimens || e.file.as_os_str().is_empty() {
        return false;
    }
    if e.board.editing.is_some() {
        if k.key == Key::Escape || (k.key == Key::Enter && (k.mods.cmd || k.mods.ctrl)) {
            commit_edit(s);
            tx.blur();
            return true;
        }
        return false;
    }
    if tx.text_focused() {
        return false;
    }
    let cmd = k.mods.cmd || matches!(k.key, Key::Command(_));
    let ch = editor::controls::shortcut_char(&k.key);
    if cmd {
        if ch == Some('z') && !k.mods.shift {
            if !tx.key_repeat() {
                undo(s);
            }
            return true;
        }
        return false;
    }
    if k.mods.alt {
        return false;
    }
    let b = &mut s.editor.board;
    match k.key {
        Key::Escape => {
            if b.pick.is_none() && b.tool == Tool::Select && b.connect_from.is_none() {
                return false;
            }
            b.pick = None;
            b.connect_from = None;
            b.tool = Tool::Select;
            b.swatches = None;
            b.bump();
            return true;
        }
        Key::Delete | Key::Backspace => {
            if b.pick.is_none() {
                return false;
            }
            if !tx.key_repeat() {
                delete_selected(s);
            }
            return true;
        }
        Key::Left | Key::Right | Key::Up | Key::Down => {
            let Some(id) = b.pick_id().map(str::to_owned) else {
                return false;
            };
            let step = if k.mods.shift { 40. } else { 4. };
            let (dx, dy) = match k.key {
                Key::Left => (-step, 0.),
                Key::Right => (step, 0.),
                Key::Up => (0., -step),
                _ => (0., step),
            };
            if let Some(doc) = b.doc.as_mut() {
                let before = doc.clone();
                doc.move_by(&id, dx, dy);
                b.commit(before);
            }
            return true;
        }
        Key::Enter => {
            let id = match &b.pick {
                Some(Pick::Item(id) | Pick::Link(id)) => id.clone(),
                None => return false,
            };
            if b.doc.as_ref().and_then(|d| d.text(&id)).is_some() {
                begin_edit(s, &id, tx);
                return true;
            }
            return false;
        }
        _ => {}
    }
    match ch {
        Some(' ') => {
            if !b.space {
                b.space = true;
                b.bump();
            }
        }
        Some('v') => set_tool(s, Tool::Select),
        Some('h') => set_tool(s, Tool::Hand),
        Some('s') => set_tool(s, Tool::Sticky),
        Some('g') => set_tool(s, Tool::Section),
        Some('c') => set_tool(s, Tool::Connect),
        Some('p') => set_tool(s, Tool::Pen),
        Some('=' | '+') => {
            b.zoom_center(1.25);
            b.bump();
        }
        Some('-') => {
            b.zoom_center(0.8);
            b.bump();
        }
        Some('0') => {
            let z = b.z();
            b.zoom_center(1. / z);
            b.bump();
        }
        Some('1' | '!') if k.mods.shift => {
            let files = ref_files(&s.editor);
            let b = &mut s.editor.board;
            b.fit(&files);
            b.bump();
        }
        _ => return false,
    }
    true
}

pub(super) fn release(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    let b = &mut s.editor.board;
    if b.space && editor::controls::shortcut_char(&k.key) == Some(' ') {
        b.space = false;
        b.bump();
        tx.instant();
        return true;
    }
    false
}

/// Up to six dominant colours of a reference, from its already-decoded preview (no disk I/O).
fn extract_swatches(px: &rune::Pixels) -> Vec<String> {
    px.with_rgba(|w, h, rgba| {
        let total = (w as usize) * (h as usize);
        let step = (total / 4096).max(1);
        let mut buckets: HashMap<u16, (u64, u64, u64, u64)> = HashMap::new();
        let mut i = 0;
        while i < total {
            let p = &rgba[i * 4..i * 4 + 4];
            if p[3] > 128 {
                let key = (u16::from(p[0] >> 4) << 8) | (u16::from(p[1] >> 4) << 4) | u16::from(p[2] >> 4);
                let e = buckets.entry(key).or_default();
                e.0 += u64::from(p[0]);
                e.1 += u64::from(p[1]);
                e.2 += u64::from(p[2]);
                e.3 += 1;
            }
            i += step;
        }
        let mut ranked: Vec<_> = buckets.into_values().collect();
        ranked.sort_by(|a, b| b.3.cmp(&a.3));
        let mut out: Vec<[u8; 3]> = Vec::new();
        for (r, g, b, n) in ranked {
            let rgb = [(r / n) as u8, (g / n) as u8, (b / n) as u8];
            let far = out.iter().all(|o| {
                o.iter().zip(rgb).map(|(a, b)| (i32::from(*a) - i32::from(b)).abs()).sum::<i32>() > 60
            });
            if far {
                out.push(rgb);
            }
            if out.len() == 6 {
                break;
            }
        }
        out.into_iter().map(to_hex).collect()
    })
    .unwrap_or_default()
}

fn pick_palette(s: &mut State, file: &str) {
    let root = s.editor.file.parent().map(Path::to_path_buf);
    let found = match s.editor.page.previews.lookup(root.as_deref(), file) {
        previews::Preview::Ready(px) => extract_swatches(px),
        _ => Vec::new(),
    };
    if found.is_empty() {
        status(s, "Preview still loading · try again in a moment", Tone::Quiet);
        return;
    }
    let b = &mut s.editor.board;
    b.swatches = Some((file.to_owned(), found));
    b.bump();
    status(s, format!("Click a swatch to set palette {}", s.role), Tone::Quiet);
}

fn apply_swatch(s: &mut State, hex: &str) {
    let mut p = s.doc.pack.clone();
    let Some(slot) = p.palette.get_mut(s.role) else {
        return;
    };
    *slot = hex.to_owned();
    if !s.set(p) {
        return;
    }
    status(s, format!("Set {} to {hex} · Undo to revert", s.role), Tone::Good);
}

fn next_role(s: &mut State) {
    let i = REQUIRED_PALETTE.iter().position(|r| *r == s.role).map_or(0, |i| (i + 1) % REQUIRED_PALETTE.len());
    s.role = REQUIRED_PALETTE[i];
    s.editor.board.bump();
}

fn add_images(s: &mut State) {
    commit_edit(s);
    let before = s.editor.scene.media_refs.len();
    let board_before = s.editor.board.doc.clone();
    pin(s);
    if s.editor.scene.media_refs.len() != before {
        let b = &mut s.editor.board;
        b.drop_anchor = Some(b.center_world());
        b.push_undo(Undo::Scene(board_before));
        sync(&mut s.editor);
    }
}

fn ref_index(s: &State, file: &str) -> Option<usize> {
    s.editor.scene.media_refs.iter().position(|r| r.file == file)
}

// ------------------------------------------------------------------------------------------
// View
// ------------------------------------------------------------------------------------------

fn pill(key: impl Into<String>, title: &str, active: bool, f: impl Fn(&mut State) + 'static) -> El {
    compact_btn(key, title, if active { Kind::Selected } else { Kind::Plain }, true, f).h(28.).px(9.)
}

fn pill_tx(key: &str, title: &str, f: impl Fn(&mut State, &mut Tx) + 'static) -> El {
    el().key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .h(28.)
        .px(9.)
        .radius(5.)
        .center()
        .fill(c(RAISED))
        .hover(c(HOVER))
        .child(label(title, 11.5, 540., INK).a11y_hidden())
        .on_press(f)
}

fn dot(key: String, hex: &str, on: bool, size: f32, f: impl Fn(&mut State) + 'static) -> El {
    el().key(key)
        .size(size, size)
        .radius(size * 0.5)
        .fill(hexc(hex))
        .border(if on { 2. } else { 1. }, if on { c(INK) } else { c(0x000000).alpha(0.35) })
        .role("button")
        .label(format!("Colour {hex}"))
        .focusable(true)
        .on_press(f)
}

fn top_bar(s: &State) -> El {
    let e = &s.editor;
    let mut head = row()
        .key("board-top")
        .w_full()
        .h(52.)
        .px(14.)
        .gap(9.)
        .center_y()
        .fill(c(PANEL))
        .child(
            chrome::menu(
                "board-menu",
                if e.specimens { "Specimens" } else { "References" },
                if e.specimens { chrome::CANVAS } else { chrome::IMAGES },
                navigation::Menu::Board,
            )
            .w(183.),
        );
    if !e.specimens {
        head = head.child(chrome::icon(
            "board-palette",
            if e.board.strip { "Hide palette strip" } else { "Show palette strip" },
            chrome::SWATCHES,
            e.board.strip,
            |s, _| {
                let b = &mut s.editor.board;
                b.strip = !b.strip;
                b.bump();
            },
        ));
        if e.board.strip {
            head = head.child(strip(s).w(300.).h(28.));
        }
        // Tag chips dim the references that don't carry the chosen tag.
        // Cap visible pills cleanly and fold overflow behind a compact `Tags` toggle.
        const MAX_VISIBLE_TAGS: usize = 3;
        let mut tags: Vec<&str> = Vec::new();
        for r in &e.scene.media_refs {
            for t in &r.tags {
                if !tags.contains(&t.as_str()) {
                    tags.push(t);
                }
            }
        }
        if !tags.is_empty() {
            let active = e.curate_tag_filter.as_deref();
            let overflow = tags.len().saturating_sub(MAX_VISIBLE_TAGS);
            let show_all = e.board.tags_open || overflow == 0;
            head = head.child(pill("tag-all", "All", active.is_none(), |s| {
                s.editor.curate_tag_filter = None;
                s.editor.board.bump();
            }));
            let visible_count = if show_all { tags.len().min(8) } else { MAX_VISIBLE_TAGS };
            for &tag in tags.iter().take(visible_count) {
                let t = tag.to_owned();
                head = head.child(pill(format!("tag-{tag}"), tag, active == Some(tag), move |s| {
                    s.editor.curate_tag_filter = Some(t.clone());
                    s.editor.board.bump();
                }));
            }
            if !show_all
                && let Some(act) = active
                && !tags.iter().take(visible_count).any(|&t| t == act)
                && tags.contains(&act)
            {
                let t = act.to_owned();
                head = head.child(pill(format!("tag-{act}"), act, true, move |s| {
                    s.editor.curate_tag_filter = Some(t.clone());
                    s.editor.board.bump();
                }));
            }
            if overflow > 0 {
                let toggle_label = if e.board.tags_open {
                    "Tags ▾".to_owned()
                } else {
                    format!("Tags +{overflow}")
                };
                head = head.child(pill("board-tags-toggle", &toggle_label, e.board.tags_open, |s| {
                    s.editor.board.tags_open = !s.editor.board.tags_open;
                    s.editor.board.bump();
                }));
            }
        }
    }
    head = head.child(spacer());
    if let Some(err) = &e.board.error {
        head = head.child(chrome::tip(label(err, 12., 500., FAIL).max_w(320.).truncate(), "board-error", err));
    }
    if can_undo(e) {
        head = head.child(chrome::icon("mood-undo", "Undo", chrome::UNDO, false, |s, _| undo(s)));
    }
    head
}

fn specimens(s: &State, width: f32) -> El {
    let p = s.pack();
    let w = (width - 56.).min(1640.);
    let half = (w - 16.) / 2.;
    let h = half * 0.5625;
    let f = Frame { k: half / 1920. };
    col().key("board-workspace").w_full().h_full().child(top_bar(s)).child(
        col()
            .key("stylescape")
            .grow(1.)
            .min_h(0.)
            .w_full()
            .scroll(ScrollSpec::default())
            .px(28.)
            .pt(18.)
            .pb(30.)
            .gap(15.)
            .child(strip(s).w(w))
            .child(
                row()
                    .gap(16.)
                    .child(shaded(title_card(p, f, half, h), p))
                    .child(shaded(mood_board(p, f, half, h), p)),
            )
            .child(
                row()
                    .gap(16.)
                    .child(shaded(lower_third(p, Frame { k: half / 960. }, half, h), p))
                    .child(shaded(data_callout(p, Frame { k: half / 960. }, half, h), p)),
            )
            .child(button("replay", "Replay motion", Kind::Plain, true, |s| s.flip = !s.flip))
            .child(motion_board(s, Frame { k: w / 960. }, w, h)),
    )
}

pub(super) fn view(s: &State, width: f32) -> El {
    if s.editor.specimens {
        return specimens(s, width);
    }
    col().key("board-workspace").w_full().h_full().child(top_bar(s)).child(stage(s))
}

/// Where the edge of `r` meets the line from its centre toward `to`.
fn edge_point(r: [f32; 4], to: [f32; 2]) -> [f32; 2] {
    let [x, y, w, h] = r;
    let (cx, cy) = (x + w * 0.5, y + h * 0.5);
    let (dx, dy) = (to[0] - cx, to[1] - cy);
    if dx.abs() < 1e-3 && dy.abs() < 1e-3 {
        return [cx, cy];
    }
    let tx = if dx.abs() > 1e-3 { (w * 0.5 + 6.) / dx.abs() } else { f32::MAX };
    let ty = if dy.abs() > 1e-3 { (h * 0.5 + 6.) / dy.abs() } else { f32::MAX };
    let t = tx.min(ty).min(1.);
    [cx + dx * t, cy + dy * t]
}

fn arrow(shape: Shape, a: [f32; 2], b: [f32; 2], width: f32, color: Color) -> Shape {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = (dx * dx + dy * dy).sqrt().max(0.001);
    let (ux, uy) = (dx / len, dy / len);
    let head = (8. + width * 2.).min(len * 0.5);
    let (lx, ly) = (b[0] - ux * head - uy * head * 0.55, b[1] - uy * head + ux * head * 0.55);
    let (rx, ry) = (b[0] - ux * head + uy * head * 0.55, b[1] - uy * head - ux * head * 0.55);
    // A gentle curve reads as a hand-drawn flow line rather than a CAD rule.
    let (mx, my) = ((a[0] + b[0]) * 0.5 - uy * len * 0.08, (a[1] + b[1]) * 0.5 + ux * len * 0.08);
    let line = rune::Path::from_svg(&format!(
        "M {} {} Q {mx} {my} {} {}",
        a[0], a[1], b[0], b[1]
    ));
    let tip = rune::Path::from_svg(&format!("M {lx} {ly} L {} {} L {rx} {ry}", b[0], b[1]));
    shape
        .stroke_path(&line, width, LineCap::Round, color)
        .stroke_path(&tip, width, LineCap::Round, color)
}

/// Point at t = 0.5 on the curved connector `arrow` draws from `a` to `b`.
fn curve_mid(a: [f32; 2], b: [f32; 2]) -> [f32; 2] {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    // Control point sits 0.08·len off the midpoint; a quadratic passes halfway to it.
    [(a[0] + b[0]) * 0.5 - dy * 0.04, (a[1] + b[1]) * 0.5 + dx * 0.04]
}

fn label_pill_w(text: &str) -> f32 {
    (text.chars().count() as f32 * 6.6 + 20.).clamp(32., 240.)
}

/// Smooth freehand line through world `points` (quadratic segments through midpoints).
fn ink_path(shape: Shape, points: &[[f32; 2]], width: f32, color: Color, pan: [f32; 2], z: f32) -> Shape {
    let sp = |p: &[f32; 2]| [pan[0] + p[0] * z, pan[1] + p[1] * z];
    let pts: Vec<[f32; 2]> = points.iter().map(sp).collect();
    let w = (width * z).max(0.75);
    let d = match pts.as_slice() {
        [] => return shape,
        [p] => format!("M {} {} L {} {}", p[0], p[1], p[0] + 0.01, p[1]),
        [a, b] => format!("M {} {} L {} {}", a[0], a[1], b[0], b[1]),
        ps => {
            let mut d = String::with_capacity(ps.len() * 28);
            let _ = write!(d, "M {} {}", ps[0][0], ps[0][1]);
            for i in 1..ps.len() - 1 {
                let (p, n) = (ps[i], ps[i + 1]);
                let _ = write!(d, " Q {} {} {} {}", p[0], p[1], (p[0] + n[0]) * 0.5, (p[1] + n[1]) * 0.5);
            }
            let l = ps[ps.len() - 1];
            let _ = write!(d, " L {} {}", l[0], l[1]);
            d
        }
    };
    shape.stroke_path(&rune::Path::from_svg(&d), w, LineCap::Round, color)
}

fn ink_for(hex: &str) -> u32 {
    let [r, g, b] = parse_hex(hex).unwrap_or([255, 255, 255]);
    let lum = 0.2126 * f32::from(r) + 0.7152 * f32::from(g) + 0.0722 * f32::from(b);
    if lum > 140. { 0x16181c } else { INK }
}

fn stage(s: &State) -> El {
    let e = &s.editor;
    let b = &e.board;
    let z = b.z();
    let [px, py] = b.pan;
    let [vw, vh] = b.viewport;
    let cursor = if matches!(b.gesture, Some(Gesture::Pan { .. })) {
        rune::Cursor::Grabbing
    } else if b.space || b.tool == Tool::Hand {
        rune::Cursor::Grab
    } else if matches!(b.tool, Tool::Sticky | Tool::Section | Tool::Connect | Tool::Pen) {
        rune::Cursor::Crosshair
    } else {
        rune::Cursor::Default
    };
    let mut stage = el()
        .key("board-stage")
        .grow(1.)
        .min_h(0.)
        .w_full()
        .fill(c(STAGE))
        .clip_rounded(0.1)
        .cursor(cursor)
        .role("application")
        .label("Moodboard whiteboard")
        .on_layout_tx(|s: &mut State, r, tx| {
            let files = ref_files(&s.editor);
            let b = &mut s.editor.board;
            let old = b.viewport;
            if old == [r[2], r[3]] {
                tx.live_only();
                return;
            }
            b.viewport = [r[2], r[3]];
            if old[0] > 0. && old[1] > 0. {
                b.pan[0] += (r[2] - old[0]) * 0.5;
                b.pan[1] += (r[3] - old[1]) * 0.5;
            }
            if !b.framed && b.doc.is_some() && r[2] > 0. {
                b.fit(&files);
                b.framed = true;
            }
            b.bump();
        })
        .hit()
        .pointer_buttons([rune::PointerButton::Middle])
        .on_drag(stage_drag)
        .on_wheel(|s: &mut State, v: rune::WheelEvent, tx| {
            let b = &mut s.editor.board;
            let zoom = v.mods.cmd || v.mods.ctrl || v.mods.alt || (!v.precise && !v.mods.shift);
            if zoom {
                b.zoom_at((v.dy * 0.0024).exp(), v.x, v.y);
            } else if v.mods.shift {
                b.pan[0] += if v.dx.abs() > 0.01 { v.dx } else { v.dy };
            } else {
                b.pan[0] += v.dx;
                b.pan[1] += v.dy;
            }
            b.bump();
            tx.instant();
            true
        })
        .on_magnify(|s: &mut State, v: rune::MagnifyEvent, tx| {
            let b = &mut s.editor.board;
            b.zoom_at(1. + v.delta, v.x, v.y);
            b.bump();
            tx.instant();
            true
        });

    // Infinite dot grid: one GPU-tiled quad offset by the pan, spacing following the zoom.
    let mut step = 24. * z;
    while step < 12. {
        step *= 2.;
    }
    stage = stage.child(
        el().key("board-grid")
            .absolute(0., 0.)
            .w_full()
            .h_full()
            .pixels_wrap(
                &editor::dot_grid_tile(),
                [px.rem_euclid(step), py.rem_euclid(step), step, step],
                rune::PixelsWrap::Repeat,
            )
            .a11y_hidden(),
    );

    let Some(doc) = b.doc.as_ref() else {
        let msg = if board_root(&e.file).is_some() {
            "Opening board…"
        } else {
            "Save this project to a folder to start a board"
        };
        return stage.child(
            label(msg, 14., 500., DIM).absolute((vw * 0.5 - 160.).max(12.), (vh * 0.45).max(12.)),
        );
    };

    let sr = |r: &BoardRect| [px + r.x * z, py + r.y * z, r.w * z, r.h * z];
    // Frustum culling: anything outside the padded visible world rect builds no element.
    let view = b.visible_world(CULL_PAD);
    let picked = b.pick_id();
    let text_z = z.max(0.3);
    let root = e.file.parent();
    let active_tag = e.curate_tag_filter.as_deref();

    // Sections sit behind everything else.
    for sec in &doc.sections {
        let r = BoardRect::new(sec.x, sec.y, sec.w, sec.h);
        if culled(view, &r) {
            continue;
        }
        let q = sr(&r);
        let tint = hexc(&sec.tint);
        let id = sec.id.clone();
        let id_t = sec.id.clone();
        stage = stage.child(
            el().key(format!("board-sec-{}", sec.id))
                .absolute(q[0], q[1])
                .size(q[2], q[3])
                .radius(12. * z.min(1.))
                .fill(tint.alpha(0.08))
                .border(1.5, tint.alpha(0.55))
                .role("group")
                .label(format!("Section {}", sec.title))
                .hit()
                .on_secondary_press({
                    let id = sec.id.clone();
                    move |s: &mut State, _, tx| copy_item_link(s, &id, tx)
                })
                .on_drag(move |s: &mut State, d: &mut Drag, tx| item_drag(s, d, tx, &id, false)),
        );
        let title_h = 26. * text_z;
        let title = if b.editing.as_deref() == Some(sec.id.as_str()) {
            rune::text_input(&b.edit, TextStyle::new(13. * text_z, 600.))
                .key("board-edit")
                .single_line()
                .w((q[2] * 0.6).max(160.))
                .h(title_h)
                .px(8.)
                .radius(6.)
                .fill(c(RAISED))
                .border(1.5, c(BLUE))
                .color(c(INK))
                .placeholder("Section title", c(DIM))
                .on_edit(|s: &mut State| &mut s.editor.board.edit)
                .on_submit(|s: &mut State, _| commit_edit(s))
        } else {
            row()
                .key(format!("board-sec-title-{}", sec.id))
                .h(title_h)
                .px(9.)
                .radius(6.)
                .center_y()
                .fill(tint.alpha(0.9))
                .hit()
                .cursor(rune::Cursor::Move)
                .on_secondary_press({
                    let id = sec.id.clone();
                    move |s: &mut State, _, tx| copy_item_link(s, &id, tx)
                })
                .on_drag(move |s: &mut State, d: &mut Drag, tx| item_drag(s, d, tx, &id_t, true))
                .child(
                    label(
                        if sec.title.is_empty() { "Untitled section" } else { &sec.title },
                        13. * text_z,
                        620.,
                        ink_for(&sec.tint),
                    )
                    .max_w(q[2].max(120.))
                    .truncate(),
                )
        };
        stage = stage.child(title.absolute(q[0], q[1] - title_h - 6.));
    }

    // Connectors, drawn in screen space in one canvas.
    let files: std::collections::HashSet<&str> = e.scene.media_refs.iter().map(|r| r.file.as_str()).collect();
    let screen_rect = |id: &str| doc.rect(id).map(|r| sr(&r));
    let mut links = Shape::new();
    let mut mids: Vec<(String, [f32; 2], Option<String>, bool)> = Vec::new();
    for link in &doc.connectors {
        let (Some(ra), Some(rb)) = (doc.rect(&link.from_id), doc.rect(&link.to_id)) else {
            continue;
        };
        if doc.kind(&link.from_id) == Some(ItemKind::Image) && !files.contains(link.from_id.as_str())
            || doc.kind(&link.to_id) == Some(ItemKind::Image) && !files.contains(link.to_id.as_str())
        {
            continue;
        }
        let x0 = ra.x.min(rb.x);
        let y0 = ra.y.min(rb.y);
        let span = BoardRect::new(x0, y0, (ra.x + ra.w).max(rb.x + rb.w) - x0, (ra.y + ra.h).max(rb.y + rb.h) - y0);
        if culled(view, &span) {
            continue;
        }
        let (a, bq) = (sr(&ra), sr(&rb));
        let ca = [a[0] + a[2] * 0.5, a[1] + a[3] * 0.5];
        let cb = [bq[0] + bq[2] * 0.5, bq[1] + bq[3] * 0.5];
        let p1 = edge_point(a, cb);
        let p2 = edge_point(bq, ca);
        let on = b.pick == Some(Pick::Link(link.id.clone()));
        links = arrow(links, p1, p2, if on { 3. } else { 2. } * z.clamp(0.6, 1.4), c(if on { BLUE } else { 0xc9d1da }));
        mids.push((link.id.clone(), curve_mid(p1, p2), link.label.clone(), on));
    }
    if let (Some(from), Some(to)) = (b.connect_from.as_deref().and_then(screen_rect), b.wire_to) {
        let end = [px + to[0] * z, py + to[1] * z];
        let start = edge_point(from, end);
        links = arrow(links, start, end, 2., c(BLUE));
    }
    if vw > 0. && vh > 0. {
        stage = stage.child(rune::canvas(links).key("board-links").absolute(0., 0.).size(vw, vh).a11y_hidden());
    }
    for (id, [mx, my], text, on) in mids {
        if b.editing.as_deref() == Some(id.as_str()) {
            stage = stage.child(
                rune::text_input(&b.edit, TextStyle::new(12.5, 560.))
                    .key("board-edit")
                    .label("Connector label")
                    .single_line()
                    .absolute(mx - 100., my - 15.)
                    .w(200.)
                    .h(30.)
                    .px(10.)
                    .radius(15.)
                    .fill(c(0x101216))
                    .border(1.5, c(BLUE))
                    .color(c(INK))
                    .placeholder("Label this link", c(DIM))
                    .on_edit(|s: &mut State| &mut s.editor.board.edit)
                    .on_submit(|s: &mut State, _| commit_edit(s)),
            );
            continue;
        }
        let lid = id.clone();
        let mut handle = row()
            .key(format!("board-link-{id}"))
            .absolute(mx - 7., my - 7.)
            .h(14.)
            .min_w(14.)
            .radius(7.)
            .center()
            .fill(c(if on { BLUE } else { 0x3a414a }))
            .border(1.5, c(STAGE))
            .role("button")
            .label("Connector · double-click to label")
            .focusable(true)
            .hit()
            .on_drag(move |s: &mut State, d: &mut Drag, tx| link_drag(s, d, tx, &lid));
        if let Some(t) = text.filter(|t| !t.is_empty()) {
            // A dark pill centred on the curve; width estimated from the text so it stays centred.
            let w = label_pill_w(&t);
            handle = handle
                .absolute(mx - w * 0.5, my - 11.)
                .w(w)
                .h(22.)
                .px(9.)
                .radius(11.)
                .fill(c(0x101216))
                .border(1., c(if on { BLUE } else { 0x3a414a }))
                .shadow(2., 8., Color::BLACK.alpha(0.4))
                .label(format!("Connector {t}"))
                .child(label(&t, 11.5, 580., INK).truncate().a11y_hidden());
        }
        stage = stage.child(handle);
    }

    // Reference images.
    for r in &e.scene.media_refs {
        let Some(rect) = doc.placements.get(&r.file) else {
            continue;
        };
        if culled(view, rect) {
            continue;
        }
        let q = sr(rect);
        let id = r.file.clone();
        let mut img = el()
            .key(format!("board-img-{}", r.file.chars().take(24).collect::<String>()))
            .absolute(q[0], q[1])
            .size(q[2], q[3])
            .radius(6.)
            .clip_rounded(6.)
            .fill(c(0x070809))
            .role("img")
            .label(if r.title.is_empty() { "Reference" } else { r.title.as_str() })
            .hit()
            .on_secondary_press({
                let id = id.clone();
                move |s: &mut State, _, tx| copy_item_link(s, &id, tx)
            })
            .on_drag(move |s: &mut State, d: &mut Drag, tx| item_drag(s, d, tx, &id, false));
        img = match e.page.previews.lookup(root, &r.file) {
            previews::Preview::Ready(pixels) => img.pixels_fit(pixels, rune::SurfaceFit::Fill),
            previews::Preview::Loading => img
                .fill(c(RAISED))
                .border(1., c(EDGE))
                .center()
                .child(label("Loading preview…", 12. * text_z, 480., DIM)),
            previews::Preview::Missing => img
                .border(1., c(EDGE))
                .center()
                .child(label("Image unavailable on this device", 12. * text_z, 500., DIM)),
        };
        if active_tag.is_some_and(|t| !r.tags.iter().any(|rt| rt == t)) {
            img = img.opacity(0.22);
        }
        stage = stage.child(img);
        if z >= 0.55 && !r.title.is_empty() {
            stage = stage.child(
                label(&r.title, 12. * z.min(1.3), 560., DIM)
                    .absolute(q[0], q[1] + q[3] + 5.)
                    .w(q[2])
                    .truncate()
                    .a11y_hidden(),
            );
        }
    }

    // Sticky notes on top.
    for st in &doc.stickies {
        let r = BoardRect::new(st.x, st.y, st.w, st.h);
        if culled(view, &r) {
            continue;
        }
        let q = sr(&r);
        let ink = ink_for(&st.color);
        let id = st.id.clone();
        let mut note = col()
            .key(format!("board-sticky-{}", st.id))
            .absolute(q[0], q[1])
            .size(q[2], q[3])
            .radius(4. * z.min(1.))
            .fill(hexc(&st.color))
            .shadow(3. * z, 14. * z, Color::BLACK.alpha(0.38))
            .px(14. * z)
            .py(12. * z)
            .role("note")
            .label(if st.text.is_empty() { "Empty sticky note" } else { st.text.as_str() })
            .hit()
            .on_secondary_press({
                let id = id.clone();
                move |s: &mut State, _, tx| copy_item_link(s, &id, tx)
            })
            .on_drag(move |s: &mut State, d: &mut Drag, tx| item_drag(s, d, tx, &id, false));
        if b.editing.as_deref() == Some(st.id.as_str()) {
            note = note.child(
                rune::text_input(&b.edit, TextStyle::new(16. * text_z, 520.))
                    .key("board-edit")
                    .w_full()
                    .grow(1.)
                    .min_h(0.)
                    .color(c(ink))
                    .placeholder("Type an idea…", c(ink).alpha(0.5))
                    .on_edit(|s: &mut State| &mut s.editor.board.edit),
            );
        } else if st.text.is_empty() {
            note = note.child(label("Double-click to type", 14. * text_z, 480., ink).opacity(0.45).a11y_hidden());
        } else {
            note = note.child(
                label(&st.text, 16. * text_z, 520., ink)
                    .wrap()
                    .w((q[2] - 28. * z).max(8.))
                    .a11y_hidden(),
            );
        }
        stage = stage.child(note);
    }

    // Pen strokes over everything, plus the stroke being drawn, in one canvas.
    let mut ink = Shape::new();
    let mut inked = false;
    for st in &doc.strokes {
        if st.bounds().is_none_or(|r| culled(view, &r)) {
            continue;
        }
        ink = ink_path(ink, &st.points, st.width, hexc(&st.color).alpha(st.opacity), b.pan, z);
        inked = true;
    }
    if let Some(Gesture::Draw { points, .. }) = &b.gesture {
        let (hex, w, o) = b.pen();
        ink = ink_path(ink, points, w, hexc(hex).alpha(o), b.pan, z);
        inked = true;
    }
    if inked && vw > 0. && vh > 0. {
        stage = stage.child(rune::canvas(ink).key("board-ink").absolute(0., 0.).size(vw, vh).a11y_hidden());
    }

    // Selection chrome: outline, resize corner, connect handle and the floating action pill.
    if let Some(id) = picked
        && let Some(rect) = doc.rect(id)
    {
        let kind = doc.kind(id);
        let q = sr(&rect);
        stage = stage.child(
            el().key("board-sel")
                .absolute(q[0] - 3., q[1] - 3.)
                .size(q[2] + 6., q[3] + 6.)
                .radius(8.)
                .border(2., c(BLUE))
                .a11y_hidden(),
        );
        let rid = id.to_owned();
        let wid = id.to_owned();
        let origin = [rect.x + rect.w + 14. / z, rect.y + rect.h * 0.5];
        if kind != Some(ItemKind::Stroke) {
            stage = stage.child(
                el().key("board-resize")
                    .absolute(q[0] + q[2] - 6., q[1] + q[3] - 6.)
                    .size(14., 14.)
                    .radius(3.)
                    .fill(c(0xffffff))
                    .border(2., c(BLUE))
                    .cursor(rune::Cursor::ResizeNwse)
                    .role("slider")
                    .label("Resize")
                    .hit()
                    .on_drag(move |s: &mut State, d: &mut Drag, tx| resize_drag(s, d, tx, &rid)),
            );
            stage = stage.child(
                el().key("board-wire")
                    .absolute(q[0] + q[2] + 6., q[1] + q[3] * 0.5 - 8.)
                    .size(16., 16.)
                    .radius(8.)
                    .fill(c(BLUE))
                    .border(2., c(0xffffff))
                    .cursor(rune::Cursor::Crosshair)
                    .role("button")
                    .label("Drag to connect")
                    .hit()
                    .on_drag(move |s: &mut State, d: &mut Drag, tx| wire_drag(s, d, tx, &wid, origin)),
            );
        }
        let mut bar = row().key("board-pill").h(40.).px(6.).gap(4.).center_y().radius(10.).fill(c(PANEL)).border(1., c(EDGE)).shadow(4., 18., Color::BLACK.alpha(0.45));
        match kind {
            Some(ItemKind::Image) => {
                let f = id.to_owned();
                let (f1, f2, f3, f4) = (f.clone(), f.clone(), f.clone(), f);
                bar = bar
                    .child(pill("board-drop", "Drop on Design", false, move |s| {
                        if let Some(i) = ref_index(s, &f1) {
                            drop_on_canvas(s, i)
                        }
                    }))
                    .child(pill("board-bank", "Save to Taste Bank", false, move |s| {
                        if let Some(i) = ref_index(s, &f2) {
                            save_ref_to_bank(s, i)
                        }
                    }))
                    .child(pill(
                        "board-swatch",
                        "Pick Palette Color",
                        b.swatches.as_ref().is_some_and(|(sf, _)| sf == id),
                        move |s| pick_palette(s, &f3),
                    ))
                    .child(pill("board-del", "Delete", false, move |s| delete_ref(s, &f4)));
            }
            Some(k @ (ItemKind::Sticky | ItemKind::Section)) => {
                let current = if k == ItemKind::Sticky {
                    doc.stickies.iter().find(|x| x.id == id).map(|x| x.color.as_str())
                } else {
                    doc.sections.iter().find(|x| x.id == id).map(|x| x.tint.as_str())
                };
                let colors: &[&str] = if k == ItemKind::Sticky { &STICKY_COLORS } else { &SECTION_TINTS };
                for (ci, hex) in colors.iter().enumerate() {
                    let cid = id.to_owned();
                    bar = bar.child(dot(format!("board-color-{ci}"), hex, current == Some(*hex), 20., move |s| {
                        let b = &mut s.editor.board;
                        if let Some(doc) = b.doc.as_mut() {
                            let before = doc.clone();
                            doc.set_color(&cid, hex);
                            b.commit(before);
                        }
                    }));
                }
                let eid = id.to_owned();
                bar = bar
                    .child(pill_tx(
                        "board-edit-btn",
                        if k == ItemKind::Sticky { "Edit text" } else { "Rename" },
                        move |s: &mut State, tx: &mut Tx| begin_edit(s, &eid, tx),
                    ))
                    .child(pill("board-del", "Delete", false, delete_selected));
            }
            Some(ItemKind::Stroke) => {
                let current = doc.strokes.iter().find(|x| x.id == id).map(|x| x.color.as_str());
                for (ci, hex) in STROKE_COLORS.iter().enumerate() {
                    let cid = id.to_owned();
                    bar = bar.child(dot(format!("board-color-{ci}"), hex, current == Some(*hex), 20., move |s| {
                        let b = &mut s.editor.board;
                        if let Some(doc) = b.doc.as_mut() {
                            let before = doc.clone();
                            doc.set_color(&cid, hex);
                            b.commit(before);
                        }
                    }));
                }
                bar = bar.child(pill("board-del", "Delete stroke", false, delete_selected));
            }
            None => {}
        }
        let bar_y = if q[1] - 56. > 8. { q[1] - 56. - if kind == Some(ItemKind::Section) { 30. } else { 0. } } else { q[1] + q[3] + 14. };
        stage = stage.child(bar.absolute(q[0].clamp(8., (vw - 420.).max(8.)), bar_y.max(8.)));
        if let Some((sf, swatches)) = &b.swatches
            && sf == id
        {
            let mut sw = row().key("board-swatches").h(40.).px(8.).gap(6.).center_y().radius(10.).fill(c(PANEL)).border(1., c(EDGE));
            for (si, hex) in swatches.iter().enumerate() {
                let h = hex.clone();
                sw = sw.child(chrome::tip(
                    dot(format!("board-sw-{si}"), hex, false, 24., move |s| apply_swatch(s, &h)),
                    &format!("board-sw-{si}"),
                    &format!("Set {} to {hex}", s.role),
                ));
            }
            sw = sw.child(pill("board-role", &format!("→ {}", s.role), true, next_role));
            stage = stage.child(sw.absolute(q[0].clamp(8., (vw - 360.).max(8.)), (bar_y + 46.).max(8.)));
        }
    } else if let Some(Pick::Link(lid)) = &b.pick {
        let lid = lid.clone();
        if let Some(link) = doc.connectors.iter().find(|l| l.id == lid)
            && b.editing.as_deref() != Some(lid.as_str())
            && let (Some(a), Some(bq)) = (screen_rect(&link.from_id), screen_rect(&link.to_id))
        {
            let mx = (a[0] + a[2] * 0.5 + bq[0] + bq[2] * 0.5) * 0.5;
            let my = (a[1] + a[3] * 0.5 + bq[1] + bq[3] * 0.5) * 0.5;
            let has_label = link.label.as_deref().is_some_and(|t| !t.is_empty());
            let eid = lid.clone();
            stage = stage.child(
                row().key("board-pill").h(40.).px(6.).gap(4.).center_y().radius(10.).fill(c(PANEL)).border(1., c(EDGE))
                    .child(chrome::tip(
                        pill_tx("board-label-btn", if has_label { "Edit label" } else { "Add label" }, move |s: &mut State, tx: &mut Tx| begin_edit(s, &eid, tx)),
                        "board-label-btn",
                        "Label this connector (Enter or double-click)",
                    ))
                    .child(pill("board-del", "Delete connector", false, delete_selected))
                    .absolute((mx - 120.).clamp(8., (vw - 260.).max(8.)), (my - 60.).max(8.)),
            );
        }
    }

    // Empty-board hint.
    if doc.placements.is_empty() && doc.stickies.is_empty() && doc.sections.is_empty() && doc.strokes.is_empty() && e.scene.media_refs.is_empty() && vw > 0. {
        // Stays above the dock on short windows.
        let top = (vh * 0.38 - 60.).min(dock_top(vh) - 132.).max(12.);
        stage = stage.child(
            col()
                .key("board-empty")
                .absolute((vw * 0.5 - 190.).max(8.), top)
                .w(380.)
                .px(18.)
                .py(16.)
                .gap(8.)
                .radius(12.)
                .fill(c(PANEL))
                .border(1., c(EDGE))
                .child(row().gap(8.).center_y().child(chrome::glyph(chrome::STICKY,DIM)).child(label("Start a moodboard",chrome::metrics::TITLE,580.,INK)))
                .child(row().gap(chrome::metrics::GAP).center_y()
                    .child(button("board-empty-images","Add images",Kind::Primary,true,add_images))
                    .child(button("board-empty-note","Sticky note",Kind::Plain,true,|s|set_tool(s,Tool::Sticky))))
                .child(label("Or drop images here",12.,460.,DIM)),
        );
    }

    if vw > 0. {
        stage = stage.child(dock(s, vw, vh));
    }
    if e.curate_open && vw > 0. {
        stage = stage.child(curate_panel(s, vw, vh));
    }
    stage
}

fn dock(s: &State, vw: f32, vh: f32) -> El {
    let b = &s.editor.board;
    let tool = |key: &'static str, name: &str, hint: &str, t: Tool| {
        chrome::tip(
            pill(key, name, b.tool == t, move |s| set_tool(s, t)),
            key,
            hint,
        )
    };
    // Quick colours follow the tool: pen colours and sizes while drawing, sticky colours otherwise.
    let mut colors = row().gap(4.).center_y().px(2.);
    if b.tool == Tool::Pen {
        for (ci, hex) in STROKE_COLORS.iter().enumerate() {
            colors = colors.child(dot(format!("board-pen-color-{ci}"), hex, b.pen_color == ci, 14., move |s| {
                let b = &mut s.editor.board;
                b.pen_color = ci;
                b.bump();
            }));
        }
        for (si, (name, _, _)) in PEN_SIZES.iter().enumerate() {
            colors = colors.child(pill(format!("board-pen-size-{si}"), name, b.pen_size == si, move |s| {
                let b = &mut s.editor.board;
                b.pen_size = si;
                b.bump();
            }));
        }
    } else {
        for (ci, hex) in STICKY_COLORS.iter().enumerate() {
            colors = colors.child(dot(format!("board-sticky-color-{ci}"), hex, b.color == ci, 14., move |s| {
                let b = &mut s.editor.board;
                b.color = ci;
                b.tool = Tool::Sticky;
                b.bump();
            }));
        }
    }
    let sep = || el().w(1.).h(22.).fill(c(EDGE)).mx(3.);
    let pct = format!("{:.0}%", b.z() * 100.);
    let bar = row()
        .key("board-dock")
        .h(48.)
        .px(8.)
        .gap(4.)
        .center_y()
        .radius(14.)
        .fill(c(PANEL))
        .border(1., c(EDGE))
        .shadow(6., 24., Color::BLACK.alpha(0.5))
        .child(tool("board-tool-select", "Select", "Select and move (V)", Tool::Select))
        .child(tool("board-tool-hand", "Hand", "Pan the board (H, or hold Space)", Tool::Hand))
        .child(sep())
        .child(tool("board-tool-sticky", "+ Sticky", "Click to drop a sticky note (S)", Tool::Sticky))
        .child(colors)
        .child(tool("board-tool-section", "+ Section", "Drag to draw a section (G)", Tool::Section))
        .child(tool("board-tool-connect", "Connect", "Click two items to link them (C)", Tool::Connect))
        .child(tool("board-tool-pen", "Pen", "Draw freehand marker lines (P)", Tool::Pen))
        .child(sep())
        .child(chrome::tip(pill("board-add-images", "+ Images", false, add_images), "board-add-images", "Add PNG, JPEG or WebP references"))
        .child(chrome::tip(
            pill("curate-toggle", "Curate", s.editor.curate_open, |s| {
                s.editor.curate_open = !s.editor.curate_open;
                s.editor.board.bump();
            }),
            "curate-toggle",
            "Taste Bank, Are.na, Wikimedia and URL imports",
        ))
        .child(sep())
        .child(pill("board-zoom-out", "−", false, |s| {
            let b = &mut s.editor.board;
            b.zoom_center(0.8);
            b.bump();
        }))
        .child(chrome::tip(
            pill("board-zoom-100", &pct, false, |s| {
                let b = &mut s.editor.board;
                let z = b.z();
                b.zoom_center(1. / z);
                b.bump();
            }),
            "board-zoom-100",
            "Zoom to 100% (0)",
        ))
        .child(pill("board-zoom-in", "+", false, |s| {
            let b = &mut s.editor.board;
            b.zoom_center(1.25);
            b.bump();
        }))
        .child(chrome::tip(
            pill("board-fit", "Fit", false, |s| {
                let files = ref_files(&s.editor);
                let b = &mut s.editor.board;
                b.fit(&files);
                b.bump();
            }),
            "board-fit",
            "Fit everything (Shift+1)",
        ));
    row().key("board-dock-row").absolute(0., dock_top(vh)).w(vw).h(DOCK_ROW_H).center().child(bar)
}

/// The words in the empty Curate field. The field fits about 34 characters.
fn curate_hint(src: u8) -> &'static str {
    match src {
        0 => "Search your Taste Bank",
        1 => "Search Inspicado and Mobbin",
        2 => "Search Are.na or paste a link",
        3 => "Search Wikimedia Commons",
        4 => "Search GLSL Studies",
        _ => "Paste a link to an image",
    }
}

fn curate_panel(s: &State, vw: f32, vh: f32) -> El {
    let e = &s.editor;
    let pw = 380.0_f32.min(vw - 24.);
    let w = pw - 28.;
    let src = (e.curate_source as usize).min(crate::inspiration::ALL_ADAPTERS.len() - 1) as u8;
    let busy = e.curate_job.is_some() || e.curate_search_job.is_some();
    let placeholder = curate_hint(src);
    let mut tabs = col().gap(5.).w(w);
    let mut line = row().gap(5.);
    let mut in_line = 0;
    for (idx, (aid, alabel)) in crate::inspiration::ALL_ADAPTERS.iter().enumerate() {
        if !e.sourcing_prefs.is_enabled(aid) {
            continue;
        }
        let s_idx = idx as u8;
        line = line.child(pill(format!("cur-src-{idx}"), alabel, src == s_idx, move |s| {
            s.editor.curate_source = s_idx;
            s.editor.curate_results.clear();
            s.editor.board.bump();
        }));
        in_line += 1;
        if in_line == 3 {
            tabs = tabs.child(line);
            line = row().gap(5.);
            in_line = 0;
        }
    }
    line = line.child(pill(
        "cur-customize",
        if e.curate_customize { "Done" } else { "Customize" },
        e.curate_customize,
        |s| s.editor.curate_customize = !s.editor.curate_customize,
    ));
    tabs = tabs.child(line);
    let mut panel = col()
        .key("curate-modal")
        .absolute(vw - pw - 12., 12.)
        .w(pw)
        .h((vh - 92.).max(200.))
        .scroll(ScrollSpec::default())
        .px(14.)
        .py(12.)
        .gap(10.)
        .radius(12.)
        .fill(c(PANEL))
        .border(1., c(0x5ea2ff).alpha(0.45))
        .shadow(6., 28., Color::BLACK.alpha(0.5))
        .child(
            row()
                .center_y()
                .gap(8.)
                .w(w)
                .child(heading("Curate · drops onto the board"))
                .child(spacer())
                .child(chrome::icon("curate-close", "Close Curate", chrome::CLOSE, false, |s, _| {
                    s.editor.curate_open = false;
                    s.editor.board.bump();
                })),
        )
        .child(tabs);
    if e.curate_customize {
        let mut cust = col().gap(5.).w(w).child(mono("ADAPTERS", 10.5, DIM));
        for (aid, alabel) in crate::inspiration::ALL_ADAPTERS {
            let on = e.sourcing_prefs.is_enabled(aid);
            cust = cust.child(pill(format!("cur-adp-{aid}"), alabel, on, move |s| {
                s.editor.sourcing_prefs.toggle_adapter(aid);
                if let Some(root) = s.editor.file.parent().map(PathBuf::from) {
                    let _ = crate::inspiration::save_sourcing_prefs(&root, &s.editor.sourcing_prefs);
                }
            }));
        }
        panel = panel.child(cust);
    }
    let is_search = matches!(src, 0..=4);
    let go_label = if busy {
        "Working…"
    } else if is_search {
        "Search"
    } else {
        "Import URL"
    };
    panel = panel.child(
        row()
            .center_y()
            .gap(8.)
            .w(w)
            .child(
                rune::text_input(&e.curate_input, TextStyle::new(13., 480.))
                    .key("curate-input")
                    .single_line()
                    .grow(1.)
                    .min_w(0.)
                    .h(32.)
                    .px(10.)
                    .py(7.)
                    .radius(6.)
                    .fill(c(RAISED))
                    .border(1., c(EDGE))
                    .color(c(INK))
                    .placeholder(placeholder, c(DIM))
                    .on_edit(|s: &mut State| &mut s.editor.curate_input)
                    .on_submit(move |s: &mut State, _| {
                        if is_search {
                            start_curate_search(s, src);
                        } else {
                            start_curate_fetch(s, src);
                        }
                    }),
            )
            .child(
                button("cur-go", go_label, Kind::Primary, !busy, move |s| {
                    if is_search {
                        start_curate_search(s, src);
                    } else {
                        start_curate_fetch(s, src);
                    }
                })
                .px(11.),
            ),
    );
    for (ci, cand) in e.curate_results.iter().take(12).enumerate() {
        let c_pin = cand.clone();
        let c_bank = cand.clone();
        let mut meta = vec![cand.adapter.as_str(), cand.use_basis.as_str()];
        if !cand.creator.is_empty() {
            meta.push(cand.creator.as_str());
        }
        if !cand.license.is_empty() {
            meta.push(cand.license.as_str());
        }
        let glsl = cand.adapter == "glsl_studies";
        panel = panel.child(
            col()
                .key(format!("cur-res-{ci}"))
                .w(w)
                .gap(6.)
                .px(10.)
                .py(8.)
                .radius(8.)
                .fill(c(RAISED))
                .border(1., c(EDGE))
                .child(label(&cand.title, 12.5, 580., INK).truncate())
                .child(mono(meta.join(" · "), 10.5, DIM).truncate())
                .child(
                    row()
                        .gap(6.)
                        .child(
                            compact_btn(format!("cur-pin-{ci}"), if glsl { "Import WGSL" } else { "Add to board" }, Kind::Plain, !busy, move |s| {
                                import_candidate_bg(s, c_pin.clone(), false);
                            })
                            .h(26.)
                            .px(8.),
                        )
                        .child(
                            compact_btn(format!("cur-bank-{ci}"), if glsl { "Import + Apply" } else { "Add + Bank" }, Kind::Selected, !busy, move |s| {
                                if c_bank.adapter == "glsl_studies" && !s.editor.selection().is_empty() {
                                    let key = c_bank.local_file.as_deref().unwrap_or(c_bank.id.trim_start_matches("glsl-study:"));
                                    let proj = s.pack().name.clone();
                                    match crate::glsl_studies::import_study_on_demand(key, &proj) {
                                        Ok(imp) => {
                                            let r = editor::apply_wgsl(s, &imp.wgsl_path);
                                            editor::report(s, r);
                                        }
                                        Err(err) => editor::report(s, Err(err)),
                                    }
                                } else {
                                    import_candidate_bg(s, c_bank.clone(), true);
                                }
                            })
                            .h(26.)
                            .px(8.),
                        ),
                ),
        );
    }
    panel
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Mods, Runtime};

    fn file(n: u8) -> String {
        format!("{}.png", format!("{n:02x}").repeat(32))
    }

    fn frame(rt: &mut Runtime<State>) {
        for _ in 0..3 {
            rt.frame(0.02);
        }
    }
    fn key(rt: &mut Runtime<State>, k: Key, m: Mods) {
        rt.key(KeyEvent { key: k, mods: m });
        frame(rt);
    }
    fn drag(rt: &mut Runtime<State>, (x, y): (f32, f32), (dx, dy): (f32, f32)) {
        rt.pointer_down(x, y);
        rt.pointer_move(x + dx * 0.5, y + dy * 0.5);
        rt.pointer_move(x + dx, y + dy);
        rt.pointer_up(x + dx, y + dy);
        frame(rt);
    }
    fn click(rt: &mut Runtime<State>, at: (f32, f32)) {
        drag(rt, at, (0., 0.));
    }
    fn press(rt: &mut Runtime<State>, id: &str) {
        let at = rt.find(id).unwrap_or_else(|| panic!("Missing {id}"));
        click(rt, at);
    }
    /// Window point of a stage-local point.
    fn stage_at(rt: &Runtime<State>, x: f32, y: f32) -> (f32, f32) {
        let (cx, cy) = rt.find("board-stage").unwrap();
        let [vw, vh] = rt.state.editor.board.viewport;
        (cx - vw / 2. + x, cy - vh / 2. + y)
    }
    fn doc(rt: &Runtime<State>) -> &Board {
        rt.state.editor.board.doc.as_ref().unwrap()
    }

    #[test]
    fn curate_hints_fit_the_search_field() {
        for src in 0..=5 {
            assert!(curate_hint(src).chars().count() <= 32, "{}", curate_hint(src));
        }
    }

    #[test]
    fn opening_mood_never_replaces_a_damaged_board() {
        let dir = std::env::temp_dir().join(format!("atomic-damaged-board-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let broken = b"{\"stickies\":[{\"text\":\"keep me\"";
        let path = dir.join(moodboard::FILE);
        std::fs::write(&path, broken).unwrap();
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), true);
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        s.editor.scene.media_refs.push(crate::references::Reference { file: file(1), ..Default::default() });
        workspace::switch(&mut s, workspace::Tab::Mood);
        tick(&mut s);
        tick(&mut s);
        assert_eq!(std::fs::read(&path).unwrap(), broken, "opening is not an edit");
        assert!(s.editor.board.error.is_some());
        assert!(s.editor.board.doc.as_ref().unwrap().placements.contains_key(&file(1)), "images still show");

        // Repaired by hand: loads, and Undo can't put the empty stand-in over it.
        let mut fixed = Board::default();
        fixed.add_sticky(0., 0., STICKY_COLORS[0]);
        std::fs::write(&path, serde_json::to_vec(&fixed).unwrap()).unwrap();
        assert!(s.editor.board.reload_from_disk());
        assert!(s.editor.board.error.is_none() && s.editor.board.undo.is_empty());

        // Damaged again while open: a new image must not replace it, an edit keeps a copy.
        std::fs::write(&path, broken).unwrap();
        s.editor.scene.media_refs.push(crate::references::Reference { file: file(2), ..Default::default() });
        tick(&mut s);
        assert_eq!(std::fs::read(&path).unwrap(), broken);
        let b = &mut s.editor.board;
        let before = b.doc.clone().unwrap();
        b.doc.as_mut().unwrap().add_sticky(400., 0., STICKY_COLORS[0]);
        b.commit(before);
        assert_eq!(moodboard::load(&dir).unwrap().stickies.len(), 2);
        let kept = std::fs::read_dir(dir.join(".atomic-history/damaged")).unwrap().flatten().next().unwrap();
        assert_eq!(std::fs::read(kept.path()).unwrap(), broken);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn saving_and_undo_keep_what_an_agent_saved() {
        let dir = std::env::temp_dir().join(format!("atomic-board-merge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = Canvas { doc: Some(Board::default()), root: Some(dir.clone()), ..Default::default() };
        let agent = |text: &str| {
            let mut board = moodboard::load(&dir).unwrap();
            let id = board.add_sticky(900., 900., STICKY_COLORS[1]);
            board.set_text(&id, text);
            moodboard::save(&dir, &board).unwrap();
            id
        };
        let edit = |b: &mut Canvas| {
            let before = b.doc.clone().unwrap();
            let id = b.doc.as_mut().unwrap().add_sticky(0., 0., STICKY_COLORS[0]);
            b.commit(before);
            id
        };
        let on_disk = |id: &str| moodboard::load(&dir).unwrap().kind(id).is_some();
        let undo = |b: &mut Canvas| match b.undo.pop() {
            Some(Undo::Board(prev) | Undo::Outside(prev)) => b.go_back(prev),
            _ => panic!(),
        };

        // Saved since the board was read, not reloaded yet: it is kept and shown.
        let first = edit(&mut b);
        let theirs = agent("one");
        let second = edit(&mut b);
        assert!([&first, &theirs, &second].iter().all(|id| on_disk(id)));
        assert!(b.doc.as_ref().unwrap().kind(&theirs).is_some());
        // Undo takes back only my edit, also when something new landed since.
        let later = agent("two");
        undo(&mut b);
        assert!(!on_disk(&second) && on_disk(&first) && on_disk(&theirs) && on_disk(&later));
        // The agent's changes are their own steps.
        undo(&mut b);
        assert!(!on_disk(&later) && on_disk(&theirs));
        undo(&mut b);
        assert!(!on_disk(&theirs) && on_disk(&first));

        // An edit made while an agent saves waits for it, and both are kept.
        let stale = moodboard::load(&dir).unwrap();
        let lock = crate::pack::SaveLock::acquire(&dir.join(".atomic-history"), "busy").unwrap();
        let mine = edit(&mut b);
        assert!(!on_disk(&mine) && b.waiting && b.error.is_some());
        let mut board = stale;
        let note = board.add_sticky(500., 0., STICKY_COLORS[2]);
        moodboard::save(&dir, &board).unwrap();
        drop(lock);
        assert!(b.reload_from_disk());
        assert!(on_disk(&mine) && on_disk(&note));
        assert_eq!(b.doc, Some(moodboard::load(&dir).unwrap()));

        // Undoing an agent's change from the window keeps a copy, as there is no redo.
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), true);
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        workspace::switch(&mut s, workspace::Tab::Mood);
        let theirs = agent("three");
        s.editor.board.disk_stamp = (0, 0);
        assert!(s.editor.board.reload_from_disk());
        super::undo(&mut s);
        assert!(!on_disk(&theirs));
        let kept = std::fs::read_dir(dir.join(".atomic-history/conflicts")).unwrap().flatten().next().unwrap();
        assert!(std::fs::read_to_string(kept.path()).unwrap().contains(&theirs));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Two edits saved while an agent holds the lock, then the agent writes the board it read first.
    #[test]
    fn edits_made_while_an_agent_saves_are_all_kept() {
        for edits in [1, 2, 3] {
            let dir = std::env::temp_dir().join(format!("atomic-board-wait-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).unwrap();
            let mut b = Canvas { doc: Some(Board::default()), root: Some(dir.clone()), ..Default::default() };
            let lock = crate::pack::SaveLock::acquire(&dir.join(".atomic-history"), "busy").unwrap();
            let mut agent = moodboard::load(&dir).unwrap();
            let mut ids = vec![];
            for n in 0..edits {
                let before = b.doc.clone().unwrap();
                ids.push(b.doc.as_mut().unwrap().add_sticky(n as f32 * 300., 0., STICKY_COLORS[0]));
                b.commit(before);
            }
            ids.push(agent.add_sticky(900., 900., STICKY_COLORS[1]));
            moodboard::save(&dir, &agent).unwrap();
            drop(lock);
            b.reload_from_disk();
            assert!(!b.waiting && b.error.is_none());
            let disk = moodboard::load(&dir).unwrap();
            let kept: Vec<bool> = ids.iter().map(|id| disk.kind(id).is_some()).collect();
            assert_eq!(kept, vec![true; edits + 1]);
            assert_eq!(b.doc, Some(disk));
            std::fs::remove_dir_all(dir).unwrap();
        }
    }

    /// A waiting edit is saved from another tab, on close, or kept as a copy.
    #[test]
    fn a_waiting_edit_survives_leaving_the_board() {
        let dir = std::env::temp_dir().join(format!("atomic-board-leave-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), true);
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        s.saved = Some(s.doc.pack.clone());
        s.editor.changed = false;
        workspace::switch(&mut s, workspace::Tab::Mood);
        let hold = || crate::pack::SaveLock::acquire(&dir.join(".atomic-history"), "busy").unwrap();
        let add = |s: &mut State| {
            let b = &mut s.editor.board;
            let before = b.doc.clone().unwrap();
            let id = b.doc.as_mut().unwrap().add_sticky(0., 0., STICKY_COLORS[0]);
            b.commit(before);
            assert!(b.waiting);
            id
        };
        let on_disk = |id: &str| moodboard::load(&dir).unwrap().kind(id).is_some();

        // Another tab is showing when the agent finishes. The shared poll saves the edit.
        let lock = hold();
        let first = add(&mut s);
        workspace::switch(&mut s, workspace::Tab::Design);
        let mut sched = editor::scheduler::FrameScheduler::default();
        let mut poll = |s: &mut State| {
            s.editor.next_disk_check = 0.;
            let vis = editor::scheduler::Visibility::from_state(s);
            project::poll_external_sync(s, 1., &mut Tx::default(), false, vis, &mut sched);
        };
        poll(&mut s);
        assert!(!on_disk(&first) && s.editor.board.waiting);
        drop(lock);
        poll(&mut s);
        assert!(on_disk(&first) && !s.editor.board.waiting);

        // The agent finishes before the window closes.
        let lock = hold();
        let second = add(&mut s);
        drop(lock);
        assert!(editor::confirm_close(&mut s) == rune::CloseResponse::Close && on_disk(&second));

        // It doesn't: the first close is held back, the next one keeps a copy.
        let lock = hold();
        let third = add(&mut s);
        assert!(!editor::save_before_restart(&mut s) && s.tone == Tone::Bad);
        assert!(!dir.join(".atomic-history/unsaved").exists());
        assert!(editor::confirm_close(&mut s) == rune::CloseResponse::Close && !on_disk(&third));
        let kept = std::fs::read_dir(dir.join(".atomic-history/unsaved")).unwrap().flatten().next().unwrap();
        assert!(std::fs::read_to_string(kept.path()).unwrap().contains(&third));
        drop(lock);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn whiteboard_drives_stickies_sections_connectors_and_saves_board_json() {
        let dir = std::env::temp_dir().join(format!("atomic-whiteboard-{}", uuid::Uuid::new_v4()));
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), true);
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        workspace::switch(&mut s, workspace::Tab::Mood);
        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.);
        frame(rt);
        assert!(rt.state.editor.board.doc.is_some(), "board loads lazily on the Moodboard tab");
        assert!(rt.state.editor.board.viewport[0] > 400.);
        assert!(rt.find("open-infinite-board").is_none(), "the Design-page workaround is gone");
        let z = rt.state.editor.board.z();

        // + Sticky, click the board, type, Escape commits.
        press(rt, "board-tool-sticky");
        assert_eq!(rt.state.editor.board.tool, Tool::Sticky);
        let at = stage_at(rt, 700., 420.);
        click(rt, at);
        assert_eq!(doc(rt).stickies.len(), 1);
        assert_eq!(rt.state.editor.board.tool, Tool::Select);
        let sticky = doc(rt).stickies[0].id.clone();
        assert_eq!(rt.state.editor.board.editing.as_deref(), Some(sticky.as_str()));
        key(rt, Key::Text("Checkout idea".into()), Mods::NONE);
        key(rt, Key::Escape, Mods::NONE);
        assert!(rt.state.editor.board.editing.is_none());
        assert_eq!(doc(rt).stickies[0].text, "Checkout idea");
        let saved = moodboard::load(&dir).unwrap();
        assert_eq!(saved.stickies[0].text, "Checkout idea", "board.json is written on commit");

        // Drag to move.
        let before = doc(rt).rect(&sticky).unwrap();
        let at = rt.find(&format!("board-sticky-{sticky}")).unwrap();
        drag(rt, at, (120., 60.));
        let after = doc(rt).rect(&sticky).unwrap();
        assert!((after.x - before.x - 120. / z).abs() < 0.5 && (after.y - before.y - 60. / z).abs() < 0.5, "{before:?} -> {after:?}");

        // Corner resize on the selection.
        let at = rt.find("board-resize").unwrap();
        drag(rt, at, (80., 40.));
        let sized = doc(rt).rect(&sticky).unwrap();
        assert!((sized.w - after.w - 80. / z).abs() < 0.5 && (sized.h - after.h - 40. / z).abs() < 0.5);

        // Section tool (G) draws a section by dragging empty space.
        key(rt, Key::Text("g".into()), Mods::NONE);
        assert_eq!(rt.state.editor.board.tool, Tool::Section);
        let at = stage_at(rt, 60., 90.);
        drag(rt, at, (220., 160.));
        assert_eq!(doc(rt).sections.len(), 1);
        let section = doc(rt).sections[0].id.clone();

        // Connect tool: click the sticky, then the section's title.
        press(rt, "board-tool-connect");
        press(rt, &format!("board-sticky-{sticky}"));
        press(rt, &format!("board-sec-title-{section}"));
        assert_eq!(doc(rt).connectors.len(), 1);
        assert_eq!(doc(rt).connectors[0].from_id, sticky);
        assert_eq!(doc(rt).connectors[0].to_id, section);

        // Delete removes the selected connector; Undo brings it back.
        key(rt, Key::Backspace, Mods::NONE);
        assert!(doc(rt).connectors.is_empty());
        key(rt, Key::Command('z'), Mods::CMD);
        assert_eq!(doc(rt).connectors.len(), 1);

        // Deleting the sticky drops its connector too, and disk matches memory.
        press(rt, &format!("board-sticky-{sticky}"));
        key(rt, Key::Delete, Mods::NONE);
        assert!(doc(rt).stickies.is_empty() && doc(rt).connectors.is_empty());
        assert_eq!(&moodboard::load(&dir).unwrap().sections, &doc(rt).sections);

        // Zoom controls stay in range.
        for _ in 0..12 {
            press(rt, "board-zoom-in");
        }
        assert_eq!(rt.state.editor.board.z(), MAX_ZOOM);
        press(rt, "board-fit");
        assert!(rt.state.editor.board.z() <= 1.);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn references_land_on_the_board_and_keep_their_actions() {
        let dir = std::env::temp_dir().join(format!("atomic-whiteboard-refs-{}", uuid::Uuid::new_v4()));
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), true);
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let mut refs = Vec::new();
        for (i, (w, h, rgb)) in [(64, 32, [240, 90, 40]), (30, 60, [20, 40, 200]), (50, 50, [40, 200, 90])].into_iter().enumerate() {
            let src = dir.join(format!("ref-{i}.png"));
            image::RgbaImage::from_pixel(w, h, image::Rgba([rgb[0], rgb[1], rgb[2], 255])).save(&src).unwrap();
            refs.push(references::pin(&dir, &src).unwrap());
        }
        s.editor.scene.media_refs = refs.clone();
        workspace::switch(&mut s, workspace::Tab::Mood);
        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.);
        for _ in 0..200 {
            frame(rt);
            let d = doc(rt);
            if refs.iter().all(|r| d.placements.get(&r.file).is_some_and(|p| p.fitted)) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let placements = doc(rt).placements.clone();
        assert_eq!(placements.len(), 3, "every reference is auto-placed");
        let wide = placements[&refs[0].file];
        assert!(wide.fitted && (wide.h / wide.w - 0.5).abs() < 0.01, "height follows the image: {wide:?}");
        let rects: Vec<_> = placements.values().collect();
        for (i, a) in rects.iter().enumerate() {
            for c in &rects[i + 1..] {
                assert!(!a.overlaps(c));
            }
        }
        assert_eq!(moodboard::load(&dir).unwrap().placements, placements);

        // Select an image: the action pill offers palette picking that writes the style.
        let img = format!("board-img-{}", &refs[0].file[..24]);
        press(rt, &img);
        assert_eq!(rt.state.editor.board.pick, Some(Pick::Item(refs[0].file.clone())));
        press(rt, "board-swatch");
        let swatches = rt.state.editor.board.swatches.clone().expect("swatches extracted").1;
        assert_eq!(parse_hex(&swatches[0]), Some([240, 90, 40]));
        let role = rt.state.role;
        press(rt, "board-sw-0");
        assert_eq!(rt.state.pack().palette.get(role).map(|h| parse_hex(&h)), Some(Some([240, 90, 40])));

        // Move the image, then delete it and undo: reference and its spot come back.
        let at = rt.find(&img).unwrap();
        drag(rt, at, (50., 0.));
        let moved = doc(rt).placements[&refs[0].file];
        assert!(moved.x > wide.x);
        press(rt, &img);
        press(rt, "board-del");
        assert_eq!(rt.state.editor.scene.media_refs.len(), 2);
        assert!(!doc(rt).placements.contains_key(&refs[0].file));
        key(rt, Key::Command('z'), Mods::CMD);
        assert_eq!(rt.state.editor.scene.media_refs.len(), 3);
        assert_eq!(doc(rt).placements[&refs[0].file], moved);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn open_board(dir: &std::path::Path, size: (f32, f32)) -> rune::SavedStateRuntime<State> {
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), true);
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        workspace::switch(&mut s, workspace::Tab::Mood);
        let mut app = crate::native_app(s).into_saved_state_runtime(size, Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.);
        frame(rt);
        app
    }

    /// Every dock control's centre sits inside the window.
    fn assert_dock_visible(rt: &Runtime<State>, (w, h): (f32, f32)) {
        for k in ["board-dock", "board-tool-select", "board-tool-pen", "board-fit", "board-zoom-in"] {
            let (x, y) = rt.find(k).unwrap_or_else(|| panic!("{k} missing at {w}x{h}"));
            assert!(x > 0. && x < w && y > 0. && y < h, "{k} at ({x}, {y}) is off a {w}x{h} window");
        }
    }

    fn scribble(rt: &mut Runtime<State>, (x, y): (f32, f32), n: usize) {
        rt.pointer_down(x, y);
        for i in 1..=n {
            let t = i as f32;
            rt.pointer_move(x + t * 3., y + (t * 0.3).sin() * 30.);
        }
        rt.pointer_up(x + n as f32 * 3., y + (n as f32 * 0.3).sin() * 30.);
        frame(rt);
    }

    #[test]
    fn pen_strokes_connector_labels_live_reload_and_dock_on_an_empty_board() {
        let dir = std::env::temp_dir().join(format!("atomic-board-pen-{}", uuid::Uuid::new_v4()));
        let mut app = open_board(&dir, (1280., 820.));
        let rt = app.runtime_mut();
        assert!(rt.find("board-empty").is_some(), "empty-board hint shows");
        assert_dock_visible(rt, (1280., 820.));

        // P picks the Pen; the dock swaps in pen colours and sizes and stays on screen.
        key(rt, Key::Text("p".into()), Mods::NONE);
        assert_eq!(rt.state.editor.board.tool, Tool::Pen);
        assert!(rt.find("board-pen-size-1").is_some() && rt.find("board-sticky-color-0").is_none());
        assert_dock_visible(rt, (1280., 820.));

        // Dragging draws one decimated stroke, saved to board.json; the Pen stays active.
        let at = stage_at(rt, 300., 300.);
        scribble(rt, at, 60);
        assert_eq!(doc(rt).strokes.len(), 1);
        let first = doc(rt).strokes[0].clone();
        assert!(first.points.len() >= 20 && first.points.len() <= 61, "{}", first.points.len());
        for w in first.points.windows(2) {
            assert!((w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]) >= moodboard::MIN_STEP - 1e-3);
        }
        assert_eq!(first.color, STROKE_COLORS[0]);
        assert_eq!(moodboard::load(&dir).unwrap().strokes, doc(rt).strokes);
        assert_eq!(rt.state.editor.board.tool, Tool::Pen);
        assert!(rt.find("board-ink").is_some());

        // Colour + highlighter chips style the next stroke; Undo removes it.
        press(rt, "board-pen-color-1");
        press(rt, "board-pen-size-2");
        let at = stage_at(rt, 300., 520.);
        scribble(rt, at, 30);
        assert_eq!(doc(rt).strokes.len(), 2);
        let hl = doc(rt).strokes[1].clone();
        assert_eq!((hl.color.as_str(), hl.width, hl.opacity), (STROKE_COLORS[1], 18., 0.38));
        key(rt, Key::Command('z'), Mods::CMD);
        assert_eq!(doc(rt).strokes.len(), 1);

        // Select (V), click the stroke, Delete; Undo brings it back.
        key(rt, Key::Text("v".into()), Mods::NONE);
        let b = &rt.state.editor.board;
        let p = first.points[first.points.len() / 2];
        let (sx, sy) = (b.pan[0] + p[0] * b.z(), b.pan[1] + p[1] * b.z());
        let at = stage_at(rt, sx, sy);
        click(rt, at);
        assert_eq!(rt.state.editor.board.pick, Some(Pick::Item(first.id.clone())));
        assert!(rt.find("board-resize").is_none(), "strokes move but don't resize");
        key(rt, Key::Backspace, Mods::NONE);
        assert!(doc(rt).strokes.is_empty());
        key(rt, Key::Command('z'), Mods::CMD);
        assert_eq!(doc(rt).strokes, vec![first.clone()]);

        // Connector labels: Enter on a selected connector edits inline; Enter commits + saves.
        let mut link = String::new();
        rt.update(|s, _| {
            let b = &mut s.editor.board;
            let d = b.doc.as_mut().unwrap();
            let a = d.add_sticky(-200., 120., STICKY_COLORS[0]);
            let c = d.add_sticky(420., 120., STICKY_COLORS[2]);
            link = d.connect(&a, &c).unwrap();
            b.persist(&[]);
        });
        frame(rt);
        press(rt, &format!("board-link-{link}"));
        assert_eq!(rt.state.editor.board.pick, Some(Pick::Link(link.clone())));
        key(rt, Key::Enter, Mods::NONE);
        assert_eq!(rt.state.editor.board.editing.as_deref(), Some(link.as_str()));
        key(rt, Key::Text("leads to".into()), Mods::NONE);
        key(rt, Key::Enter, Mods::NONE);
        assert!(rt.state.editor.board.editing.is_none());
        assert_eq!(doc(rt).connectors[0].label.as_deref(), Some("leads to"));
        assert_eq!(moodboard::load(&dir).unwrap().connectors[0].label.as_deref(), Some("leads to"));
        // The pill is centred on the curve.
        let (ra, rb) = (doc(rt).rect(&doc(rt).connectors[0].from_id).unwrap(), doc(rt).rect(&doc(rt).connectors[0].to_id).unwrap());
        let b = &rt.state.editor.board;
        let sq = |r: BoardRect| [b.pan[0] + r.x * b.z(), b.pan[1] + r.y * b.z(), r.w * b.z(), r.h * b.z()];
        let (qa, qb) = (sq(ra), sq(rb));
        let mid = curve_mid(edge_point(qa, [qb[0] + qb[2] * 0.5, qb[1] + qb[3] * 0.5]), edge_point(qb, [qa[0] + qa[2] * 0.5, qa[1] + qa[3] * 0.5]));
        let pill_at = rt.find(&format!("board-link-{link}")).unwrap();
        let want = stage_at(rt, mid[0], mid[1]);
        assert!((pill_at.0 - want.0).abs() < 1. && (pill_at.1 - want.1).abs() < 1., "{pill_at:?} vs {want:?}");
        // Double-click the pill to edit again; Escape commits.
        let at = pill_at;
        click(rt, at);
        click(rt, at);
        assert_eq!(rt.state.editor.board.editing.as_deref(), Some(link.as_str()), "double-click edits the label");
        key(rt, Key::Backspace, Mods::CMD);
        rt.update(|s, _| s.editor.board.edit = TextEdit::new("then"));
        key(rt, Key::Escape, Mods::NONE);
        assert_eq!(doc(rt).connectors[0].label.as_deref(), Some("then"));
        assert_eq!(moodboard::load(&dir).unwrap().connectors[0].label.as_deref(), Some("then"));

        // Live reload: an outside write to board.json lands, but waits for an in-flight edit.
        let mut outside = moodboard::load(&dir).unwrap();
        let agent_note = outside.add_sticky(900., 900., STICKY_COLORS[1]);
        std::thread::sleep(std::time::Duration::from_millis(20));
        moodboard::save(&dir, &outside).unwrap();
        let sticky = doc(rt).stickies[0].id.clone();
        press(rt, &format!("board-sticky-{sticky}"));
        key(rt, Key::Enter, Mods::NONE);
        assert!(rt.state.editor.board.editing.is_some());
        for _ in 0..12 {
            rt.frame(0.1);
        }
        assert!(doc(rt).kind(&agent_note).is_none(), "no reload during a text edit");
        rt.update(|s, _| {
            s.editor.board.editing = None;
            s.editor.board.edit = TextEdit::default();
        });
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while doc(rt).kind(&agent_note).is_none() && std::time::Instant::now() < until {
            rt.frame(0.1);
            std::thread::yield_now();
        }
        assert_eq!(doc(rt).kind(&agent_note), Some(ItemKind::Sticky), "outside edit reloads live");
        key(rt, Key::Command('z'), Mods::CMD);
        assert!(doc(rt).kind(&agent_note).is_none(), "the reload is one undo step");

        // A damaged board.json is read once, then left alone until it changes.
        let kept = doc(rt).clone();
        std::fs::write(dir.join(moodboard::FILE), b"{bad").unwrap();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while refresh_request(&rt.state.editor).is_some() && std::time::Instant::now() < until {
            rt.frame(0.1);
            std::thread::yield_now();
        }
        assert!(refresh_request(&rt.state.editor).is_none(), "damaged board is not polled forever");
        assert_eq!(doc(rt), &kept);
        drop(app);

        // Shorter and narrower windows keep the dock pinned inside the viewport.
        for size in [(1280., 560.), (1100., 480.), (1280., 820.)] {
            let empty = std::env::temp_dir().join(format!("atomic-board-dock-{}", uuid::Uuid::new_v4()));
            let mut app = open_board(&empty, size);
            let rt = app.runtime_mut();
            assert_dock_visible(rt, size);
            key(rt, Key::Text("p".into()), Mods::NONE);
            assert_dock_visible(rt, size);
            if let Some((_, y)) = rt.find("board-empty") {
                assert!(y < rt.find("board-dock").unwrap().1, "hint stays above the dock");
            }
            drop(app);
            let _ = std::fs::remove_dir_all(empty);
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn frustum_culling_skips_items_outside_the_padded_view() {
        let mut doc = Board::default();
        // 64 images in an 8×8 grid, 400 apart: only a corner fits a 1000×800 view at 100%.
        let files: Vec<String> = (0..64).map(file).collect();
        for (i, f) in files.iter().enumerate() {
            let (x, y) = ((i % 8) as f32 * 400., (i / 8) as f32 * 400.);
            doc.placements.insert(f.clone(), BoardRect::new(x, y, 320., 240.));
        }
        let mut b = Canvas { viewport: [1000., 800.], zoom: 1., doc: Some(doc), ..Default::default() };
        let view = b.visible_world(CULL_PAD);
        let shown = |b: &Canvas, v| b.doc.as_ref().unwrap().placements.values().filter(|r| !culled(v, r)).count();
        assert_eq!(shown(&b, view), 9, "3×3 corner in view (with padding)");
        assert_eq!(view.unwrap().x, -CULL_PAD);
        // Panning far away culls everything; zooming out to the minimum shows more.
        b.pan = [-100000., 0.];
        assert_eq!(shown(&b, b.visible_world(CULL_PAD)), 0);
        b.pan = [0., 0.];
        b.zoom = MIN_ZOOM;
        assert!(shown(&b, b.visible_world(CULL_PAD)) > 30);
        // Before the first layout nothing is culled.
        assert!(!culled(Canvas::default().visible_world(CULL_PAD), &BoardRect::new(1e5, 1e5, 1., 1.)));
        // Strokes cull by their bounds.
        let mut d = Board::default();
        d.add_stroke(&[[5000., 5000.], [5100., 5100.]], "#FFFFFF", 4., 1.);
        let r = d.strokes[0].bounds().unwrap();
        b.zoom = 1.;
        assert!(culled(b.visible_world(CULL_PAD), &r));
        assert!(dock_top(820. - 52.) > 600. && dock_top(30.) == 0.);
    }

    #[test]
    fn off_screen_items_build_no_elements() {
        let dir = std::env::temp_dir().join(format!("atomic-board-cull-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = Board::default();
        let near = b.add_sticky(0., 0., STICKY_COLORS[0]);
        let far = b.add_sticky(90000., 90000., STICKY_COLORS[1]);
        let far_sec = b.add_section(-90000., 0., 400., 300.);
        moodboard::save(&dir, &b).unwrap();
        let mut app = open_board(&dir, (1280., 820.));
        let rt = app.runtime_mut();
        // Fit frames everything; zoom to 100% around the near note so the far ones leave view.
        rt.update(|s, _| {
            let b = &mut s.editor.board;
            b.zoom = 1.;
            b.pan = [200., 200.];
            b.bump();
        });
        frame(rt);
        assert!(rt.find(&format!("board-sticky-{near}")).is_some());
        assert!(rt.find(&format!("board-sticky-{far}")).is_none());
        assert!(rt.find(&format!("board-sec-{far_sec}")).is_none());
        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn camera_zooms_about_the_pointer_and_clamps() {
        let mut b = Canvas { viewport: [1000., 800.], ..Default::default() };
        let before = b.to_world(300., 200.);
        b.zoom_at(2., 300., 200.);
        let after = b.to_world(300., 200.);
        assert!((before[0] - after[0]).abs() < 1e-3 && (before[1] - after[1]).abs() < 1e-3);
        b.zoom_at(100., 0., 0.);
        assert_eq!(b.z(), MAX_ZOOM);
        b.zoom_at(0.0001, 0., 0.);
        assert_eq!(b.z(), MIN_ZOOM);
    }

    #[test]
    fn fit_frames_every_item_inside_the_viewport() {
        let mut doc = Board::default();
        let files: Vec<String> = (1..=9).map(file).collect();
        doc.place_missing(&files, Some([-2000., 500.]), |_| Some(0.75));
        doc.add_sticky(1500., -300., STICKY_COLORS[0]);
        let mut b = Canvas { viewport: [1200., 800.], doc: Some(doc), ..Default::default() };
        b.fit(&files);
        let bounds = b.doc.as_ref().unwrap().bounds(&files).unwrap();
        let tl = [b.pan[0] + bounds.x * b.z(), b.pan[1] + bounds.y * b.z()];
        let br = [tl[0] + bounds.w * b.z(), tl[1] + bounds.h * b.z()];
        assert!(tl[0] >= 0. && tl[1] >= 0. && br[0] <= 1200. && br[1] <= 800., "{tl:?} {br:?}");
        assert!(b.z() >= MIN_ZOOM && b.z() <= 1.);
    }

    #[test]
    fn undo_restores_board_snapshots_in_order() {
        let mut b = Canvas { doc: Some(Board::default()), ..Default::default() };
        let before = b.doc.clone().unwrap();
        let id = b.doc.as_mut().unwrap().add_sticky(0., 0., STICKY_COLORS[0]);
        b.commit(before.clone());
        let mid = b.doc.clone().unwrap();
        b.doc.as_mut().unwrap().move_by(&id, 50., 0.);
        b.commit(mid.clone());
        // No-op commits don't pollute history.
        b.commit(b.doc.clone().unwrap());
        assert_eq!(b.undo.len(), 2);
        let Some(Undo::Board(prev)) = b.undo.pop() else { panic!() };
        assert_eq!(prev, mid);
        let Some(Undo::Board(prev)) = b.undo.pop() else { panic!() };
        assert_eq!(prev, before);
    }

    #[test]
    fn swatches_come_from_the_decoded_preview() {
        let mut rgba = Vec::new();
        for i in 0..64 * 64 {
            let px = if i % 64 < 40 { [240, 90, 40, 255] } else { [20, 40, 200, 255] };
            rgba.extend_from_slice(&px);
        }
        let px = rune::Pixels::from_rgba(64, 64, rgba);
        let sw = extract_swatches(&px);
        assert_eq!(sw.len(), 2);
        assert_eq!(parse_hex(&sw[0]), Some([240, 90, 40]));
    }

    #[test]
    fn connector_endpoints_sit_on_item_edges() {
        let p = edge_point([0., 0., 100., 50.], [500., 25.]);
        assert!((p[0] - 106.).abs() < 1e-3 && (p[1] - 25.).abs() < 1e-3);
        let p = edge_point([0., 0., 100., 50.], [50., -400.]);
        assert!((p[1] + 6.).abs() < 1e-3);
    }
}
