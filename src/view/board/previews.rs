//! Bounded, per-tab Moodboard thumbnail cache backed by a single background decoder per tab.
//! Disk reads, SHA-256 verification and image decoding run off the UI thread into plain RGBA
//! bytes; `rune::Pixels` is constructed only on the UI thread in `poll`.
use crate::references::{self, Reference};
use crate::view::{State, workspace};
use rune::{Pixels, Tx};
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, TryRecvError},
    },
    time::Duration,
};

const POLL_INTERVAL: Duration = Duration::from_millis(16);
const MAX_THUMB_W: u32 = 1080;
const MAX_THUMB_H: u32 = 800;

static MISSING_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Notify every tab that previously missing reference images may now exist on disk
/// (for example after a paired device finishes transferring a reference).
pub(in crate::view) fn refresh_missing() {
    MISSING_EPOCH.fetch_add(1, Ordering::Relaxed);
}

fn missing_epoch() -> u64 {
    MISSING_EPOCH.load(Ordering::Relaxed)
}

pub(super) enum Preview<'a> {
    Ready(&'a Pixels),
    Loading,
    Missing,
}

struct DecodedRgba {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

struct InFlight {
    root: PathBuf,
    file: String,
    retry_gen: u64,
    rx: Receiver<Result<DecodedRgba, String>>,
}

enum EntryState {
    Ready(Pixels),
    Missing,
}

struct Entry {
    file: String,
    state: EntryState,
}

pub(in crate::view) struct Previews {
    root: Option<PathBuf>,
    entries: VecDeque<Entry>,
    in_flight: Option<InFlight>,
    seen_missing_epoch: u64,
    retry_gen: u64,
    rev: u64,
    #[cfg(test)]
    decode_count: usize,
}

impl Default for Previews {
    fn default() -> Self {
        Self {
            root: None,
            entries: VecDeque::new(),
            in_flight: None,
            seen_missing_epoch: missing_epoch(),
            retry_gen: 0,
            rev: 0,
            #[cfg(test)]
            decode_count: 0,
        }
    }
}

impl Previews {
    pub(in crate::view) fn rev(&self) -> u64 {
        self.rev
    }
    /// Read-only lookup used during `board::view`. Never performs disk I/O or decoding.
    pub(super) fn lookup(&self, root: Option<&Path>, file: &str) -> Preview<'_> {
        let Some(root) = root else {
            return Preview::Missing;
        };
        if self.root.as_deref() != Some(root) {
            return Preview::Loading;
        }
        match self.entries.iter().find(|e| e.file == file) {
            Some(Entry {
                state: EntryState::Ready(pixels),
                ..
            }) => Preview::Ready(pixels),
            Some(Entry {
                state: EntryState::Missing,
                ..
            }) => {
                if self.seen_missing_epoch != missing_epoch() {
                    Preview::Loading
                } else {
                    Preview::Missing
                }
            }
            None => Preview::Loading,
        }
    }

    /// Drop negative-cached entries in this tab while keeping ready thumbnails warm.
    pub(super) fn clear_missing(&mut self) {
        self.entries
            .retain(|e| matches!(e.state, EntryState::Ready(_)));
        self.retry_gen = self.retry_gen.wrapping_add(1);
    }

    fn sync_root(&mut self, root: Option<&Path>) -> bool {
        if self.root.as_deref() == root {
            return false;
        }
        self.root = root.map(Path::to_path_buf);
        let had_entries = !self.entries.is_empty();
        self.entries.clear();
        if had_entries {
            self.rev = self.rev.wrapping_add(1);
        }
        had_entries
    }

    fn sync_missing_epoch(&mut self) -> bool {
        let epoch = missing_epoch();
        if epoch == self.seen_missing_epoch {
            return false;
        }
        self.seen_missing_epoch = epoch;
        let before = self.entries.len();
        self.entries
            .retain(|e| matches!(e.state, EntryState::Ready(_)));
        self.retry_gen = self.retry_gen.wrapping_add(1);
        if self.entries.len() != before {
            self.rev = self.rev.wrapping_add(1);
            true
        } else {
            false
        }
    }

    fn insert(&mut self, file: String, state: EntryState, refs: &[Reference]) {
        if let Some(pos) = self.entries.iter().position(|e| e.file == file) {
            self.entries.remove(pos);
        }
        while self.entries.len() >= references::LIMIT {
            if let Some(pos) = self
                .entries
                .iter()
                .rposition(|e| !refs.iter().any(|r| r.file == e.file))
            {
                self.entries.remove(pos);
            } else {
                self.entries.pop_back();
            }
        }
        self.entries.push_front(Entry { file, state });
        self.rev = self.rev.wrapping_add(1);
    }

    fn poll_with<F>(
        &mut self,
        root: Option<&Path>,
        refs: &[Reference],
        active: bool,
        tx: &mut Tx,
        decode: F,
    ) -> bool
    where
        F: FnOnce(&Path, &Reference) -> Result<DecodedRgba, String> + Send + 'static,
    {
        let mut dirty = false;
        if self.sync_root(root) && active {
            dirty = true;
        }
        if self.sync_missing_epoch() && active {
            dirty = true;
        }

        if let Some(job) = self.in_flight.take() {
            match job.rx.try_recv() {
                Ok(result) => {
                    let still_wanted =
                        root == Some(job.root.as_path()) && refs.iter().any(|r| r.file == job.file);
                    if still_wanted {
                        match result {
                            Ok(decoded) => {
                                let pixels = Pixels::from_rgba(
                                    decoded.width,
                                    decoded.height,
                                    decoded.rgba,
                                );
                                self.insert(job.file, EntryState::Ready(pixels), refs);
                                if active {
                                    dirty = true;
                                }
                            }
                            Err(_) if job.retry_gen == self.retry_gen => {
                                self.insert(job.file, EntryState::Missing, refs);
                                if active {
                                    dirty = true;
                                }
                            }
                            Err(_) => {}
                        }
                    }
                }
                Err(TryRecvError::Empty) => {
                    self.in_flight = Some(job);
                    tx.wake_after(POLL_INTERVAL);
                    return dirty;
                }
                Err(TryRecvError::Disconnected) => {
                    let still_wanted =
                        root == Some(job.root.as_path()) && refs.iter().any(|r| r.file == job.file);
                    if still_wanted && job.retry_gen == self.retry_gen {
                        self.insert(job.file, EntryState::Missing, refs);
                        if active {
                            dirty = true;
                        }
                    }
                }
            }
        }

        if active
            && let Some(root) = root
            && let Some(next) = refs
                .iter()
                .find(|r| !self.entries.iter().any(|e| e.file == r.file))
        {
            let job_root = root.to_path_buf();
            let photo = next.clone();
            let file = photo.file.clone();
            let retry_gen = self.retry_gen;
            let (sender, rx) = mpsc::channel();
            #[cfg(test)]
            {
                self.decode_count += 1;
            }
            std::thread::spawn(move || {
                let _ = sender.send(decode(&job_root, &photo));
            });
            self.in_flight = Some(InFlight {
                root: root.to_path_buf(),
                file,
                retry_gen,
                rx,
            });
            tx.wake_after(POLL_INTERVAL);
        }

        dirty
    }
}

fn decode_rgba(root: &Path, photo: &Reference) -> Result<DecodedRgba, String> {
    let im = references::decode(&references::read(root, photo)?)?;
    let im = if im.width() > MAX_THUMB_W || im.height() > MAX_THUMB_H {
        im.thumbnail(MAX_THUMB_W, MAX_THUMB_H)
    } else {
        im
    }
    .into_rgba8();
    Ok(DecodedRgba {
        width: im.width(),
        height: im.height(),
        rgba: im.into_raw(),
    })
}

pub(in crate::view) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let e = &mut s.editor;
    let root = e.file.parent();
    let active = e.tab == workspace::Tab::Mood && !e.specimens;
    e.page
        .previews
        .poll_with(root, &e.scene.media_refs, active, tx, decode_rgba)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{Document, editorial_warm};
    use std::{fs, sync::Mutex, time::Instant};

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("atomic-board-{tag}-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn pin_solid(root: &Path, name: &str, rgba: [u8; 4]) -> Reference {
        let src = root.join(name);
        image::RgbaImage::from_pixel(32, 24, image::Rgba(rgba))
            .save(&src)
            .unwrap();
        references::pin(root, &src).unwrap()
    }

    fn fake_ref(id: usize) -> Reference {
        Reference {
            file: format!("{id:064x}.png"),
            title: format!("Ref {id}"),
            ..Default::default()
        }
    }

    fn solid_rgba(_: &Path, _: &Reference) -> Result<DecodedRgba, String> {
        Ok(DecodedRgba {
            width: 4,
            height: 4,
            rgba: vec![255; 4 * 4 * 4],
        })
    }

    fn drain_until_idle<F>(
        previews: &mut Previews,
        root: Option<&Path>,
        refs: &[Reference],
        active: bool,
        decode: F,
    ) -> bool
    where
        F: Fn(&Path, &Reference) -> Result<DecodedRgba, String> + Copy + Send + 'static,
    {
        let mut tx = Tx::default();
        let mut any_dirty = false;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            any_dirty |= previews.poll_with(root, refs, active, &mut tx, move |r, p| decode(r, p));
            if previews.in_flight.is_none() {
                return any_dirty;
            }
            assert!(Instant::now() < deadline, "timed out waiting for preview decode");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn view_does_not_decode_synchronously_and_warm_polls_do_no_disk_work() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = temp_root("warm");
        let photo = pin_solid(&root, "a.png", [240, 180, 60, 255]);

        let mut s = State::new(
            Document::new(&root.join("style.json"), editorial_warm()),
            false,
        );
        s.editor.file = root.join("atomic.json");
        s.editor.tab = workspace::Tab::Mood;
        s.editor.scene.media_refs = vec![photo.clone()];

        // Painting Moodboard must not perform synchronous disk reads or decodes.
        let _ = super::super::view(&s, 1200.);
        assert_eq!(s.editor.page.previews.decode_count, 0);
        assert!(matches!(
            s.editor.page.previews.lookup(Some(&root), &photo.file),
            Preview::Loading
        ));

        // Background poll decodes once and builds Pixels on the UI thread.
        let mut tx = Tx::default();
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_dirty = false;
        loop {
            saw_dirty |= poll(&mut s, &mut tx);
            if matches!(
                s.editor.page.previews.lookup(Some(&root), &photo.file),
                Preview::Ready(_)
            ) && s.editor.page.previews.in_flight.is_none()
            {
                break;
            }
            assert!(Instant::now() < deadline, "timed out waiting for board::poll");
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(saw_dirty);
        assert_eq!(s.editor.page.previews.decode_count, 1);
        match s.editor.page.previews.lookup(Some(&root), &photo.file) {
            Preview::Ready(px) => assert_eq!(px.size(), (32, 24)),
            _ => panic!("expected ready thumbnail"),
        }

        // Deleting the file on disk proves warm frames do zero disk work.
        fs::remove_file(references::resolve(&root, &photo).unwrap()).unwrap();
        for _ in 0..5 {
            assert!(!poll(&mut s, &mut tx));
            let _ = super::super::view(&s, 1200.);
        }
        assert_eq!(s.editor.page.previews.decode_count, 1);
        assert!(s.editor.page.previews.in_flight.is_none());
        assert!(matches!(
            s.editor.page.previews.lookup(Some(&root), &photo.file),
            Preview::Ready(_)
        ));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn missing_is_not_retried_until_refresh_missing_and_keeps_ready_entries() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = temp_root("missing");
        let ready = pin_solid(&root, "ready.png", [40, 200, 120, 255]);
        let missing = pin_solid(&root, "missing.png", [220, 70, 90, 255]);
        let missing_path = references::resolve(&root, &missing).unwrap();
        let missing_bytes = fs::read(&missing_path).unwrap();
        fs::remove_file(&missing_path).unwrap();

        let refs = vec![ready.clone(), missing.clone()];
        let mut previews = Previews::default();
        assert!(drain_until_idle(
            &mut previews,
            Some(&root),
            &refs,
            true,
            decode_rgba
        ));
        assert_eq!(previews.decode_count, 2);
        assert!(matches!(
            previews.lookup(Some(&root), &ready.file),
            Preview::Ready(_)
        ));
        assert!(matches!(
            previews.lookup(Some(&root), &missing.file),
            Preview::Missing
        ));

        // Paired file arrives on disk, but without refresh_missing() there is no retry.
        fs::write(&missing_path, &missing_bytes).unwrap();
        let mut tx = Tx::default();
        for _ in 0..5 {
            assert!(!previews.poll_with(Some(&root), &refs, true, &mut tx, decode_rgba));
        }
        assert_eq!(previews.decode_count, 2);
        assert!(matches!(
            previews.lookup(Some(&root), &missing.file),
            Preview::Missing
        ));

        // Triggering refresh_missing() retries only the missing entry and keeps the ready one.
        refresh_missing();
        assert!(matches!(
            previews.lookup(Some(&root), &ready.file),
            Preview::Ready(_)
        ));
        assert!(matches!(
            previews.lookup(Some(&root), &missing.file),
            Preview::Loading
        ));
        assert!(drain_until_idle(
            &mut previews,
            Some(&root),
            &refs,
            true,
            decode_rgba
        ));
        assert_eq!(previews.decode_count, 3);
        assert!(matches!(
            previews.lookup(Some(&root), &missing.file),
            Preview::Ready(_)
        ));

        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn two_tabs_do_not_thrash_and_cache_stays_bounded() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root_a = PathBuf::from("/virtual/project-a");
        let root_b = PathBuf::from("/virtual/project-b");
        let refs_a: Vec<_> = (0..references::LIMIT).map(fake_ref).collect();
        let refs_b: Vec<_> = (100..100 + references::LIMIT).map(fake_ref).collect();

        let mut tab_a = Previews::default();
        let mut tab_b = Previews::default();

        assert!(drain_until_idle(
            &mut tab_a,
            Some(&root_a),
            &refs_a,
            true,
            solid_rgba
        ));
        assert!(drain_until_idle(
            &mut tab_b,
            Some(&root_b),
            &refs_b,
            true,
            solid_rgba
        ));
        assert_eq!(tab_a.decode_count, references::LIMIT);
        assert_eq!(tab_b.decode_count, references::LIMIT);

        // Switching back and forth requires zero re-decodes in either tab.
        let mut tx = Tx::default();
        for _ in 0..3 {
            assert!(!tab_a.poll_with(Some(&root_a), &refs_a, true, &mut tx, solid_rgba));
            assert!(!tab_b.poll_with(Some(&root_b), &refs_b, true, &mut tx, solid_rgba));
        }
        assert_eq!(tab_a.decode_count, references::LIMIT);
        assert_eq!(tab_b.decode_count, references::LIMIT);
        assert!(refs_a
            .iter()
            .all(|r| matches!(tab_a.lookup(Some(&root_a), &r.file), Preview::Ready(_))));
        assert!(refs_b
            .iter()
            .all(|r| matches!(tab_b.lookup(Some(&root_b), &r.file), Preview::Ready(_))));

        // Replacing one ref in a full cache evicts the removed ref and stays bounded at LIMIT.
        let mut next_a = refs_a[1..].to_vec();
        let added = fake_ref(999);
        next_a.push(added.clone());
        assert!(drain_until_idle(
            &mut tab_a,
            Some(&root_a),
            &next_a,
            true,
            solid_rgba
        ));
        assert_eq!(tab_a.entries.len(), references::LIMIT);
        assert!(matches!(
            tab_a.lookup(Some(&root_a), &added.file),
            Preview::Ready(_)
        ));
        assert!(matches!(
            tab_a.lookup(Some(&root_a), &refs_a[0].file),
            Preview::Loading
        ));
    }

    #[test]
    fn max_one_in_flight_and_stale_results_are_discarded() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root_a = PathBuf::from("/virtual/stale-a");
        let root_b = PathBuf::from("/virtual/stale-b");
        let r0 = fake_ref(1);
        let r1 = fake_ref(2);
        let mut previews = Previews::default();
        let mut tx = Tx::default();

        // 1. Hold first decode in flight; repeated polls must not spawn a second decode.
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let refs = vec![r0.clone(), r1.clone()];
        previews.poll_with(Some(&root_a), &refs, true, &mut tx, move |_, _| {
            let _ = gate_rx.recv();
            Ok(DecodedRgba {
                width: 2,
                height: 2,
                rgba: vec![255; 16],
            })
        });
        assert_eq!(previews.decode_count, 1);
        assert!(previews.in_flight.is_some());
        for _ in 0..4 {
            previews.poll_with(Some(&root_a), &refs, true, &mut tx, solid_rgba);
        }
        assert_eq!(previews.decode_count, 1);

        // Remove r0 from scene before its decode finishes; stale result must be discarded.
        let only_r1 = vec![r1.clone()];
        gate_tx.send(()).unwrap();
        assert!(drain_until_idle(
            &mut previews,
            Some(&root_a),
            &only_r1,
            true,
            solid_rgba
        ));
        assert!(matches!(
            previews.lookup(Some(&root_a), &r0.file),
            Preview::Loading
        ));
        assert!(matches!(
            previews.lookup(Some(&root_a), &r1.file),
            Preview::Ready(_)
        ));

        // 2. Root change while a decode is in flight discards old result and keeps max 1 decode.
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        let only_r0 = vec![r0.clone()];
        previews.poll_with(Some(&root_a), &only_r0, true, &mut tx, move |_, _| {
            let _ = gate_rx.recv();
            Ok(DecodedRgba {
                width: 2,
                height: 2,
                rgba: vec![255; 16],
            })
        });
        let count_before_switch = previews.decode_count;
        // Switching root clears old entries but does not launch a concurrent second decode.
        assert!(previews.poll_with(Some(&root_b), &only_r0, true, &mut tx, solid_rgba));
        assert_eq!(previews.decode_count, count_before_switch);
        gate_tx.send(()).unwrap();
        assert!(drain_until_idle(
            &mut previews,
            Some(&root_b),
            &only_r0,
            true,
            solid_rgba
        ));
        assert_eq!(previews.decode_count, count_before_switch + 1);
        assert!(matches!(
            previews.lookup(Some(&root_b), &r0.file),
            Preview::Ready(_)
        ));

        // 3. refresh_missing() during an in-flight failure prevents negative caching so it retries.
        let r2 = fake_ref(3);
        let only_r2 = vec![r2.clone()];
        let (gate_tx, gate_rx) = mpsc::channel::<()>();
        previews.poll_with(Some(&root_b), &only_r2, true, &mut tx, move |_, _| {
            let _ = gate_rx.recv();
            Err("not yet synced".into())
        });
        refresh_missing();
        gate_tx.send(()).unwrap();
        assert!(drain_until_idle(
            &mut previews,
            Some(&root_b),
            &only_r2,
            true,
            solid_rgba
        ));
        assert!(matches!(
            previews.lookup(Some(&root_b), &r2.file),
            Preview::Ready(_)
        ));
    }
}
