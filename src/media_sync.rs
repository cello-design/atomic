//! Safe, bidirectional original moodboard image sync over a paired [`Link`].
//!
//! - Scoped strictly to references present in the current validated scene in both directions.
//! - Identifies images only by their validated 32-byte SHA-256 digest (never paths).
//! - Caps originals at 32 MiB and chunks at 256 KiB; reassembles strictly in order, one file
//!   at a time per direction, and paces outbound chunks by outbound queue depth so media
//!   transfers never swamp the control channel.
//! - Runs all heavy work (full-file read/hash via `references::read` and full-image
//!   verify/decode/store via `references::accept`) on a lazily spawned background worker thread
//!   so `tick`/`handle` never block the UI frame loop.

use crate::link::{Link, MAX_MEDIA_BYTES, MAX_MEDIA_CHUNK_BYTES, MEDIA_SHA256_BYTES, Message};
use crate::references::{self, Reference};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

type Digest = [u8; MEDIA_SHA256_BYTES];

/// Maximum frames allowed in `Link`'s outbound queue before media sends yield to control frames.
const MAX_OUTBOUND_QUEUE_FOR_MEDIA: usize = 2;
/// Interval between periodic local-presence metadata scans when `photos` has not changed.
const SCAN_INTERVAL: Duration = Duration::from_millis(500);
/// Stall timeout waiting for the next chunk or response for an active inbound transfer.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);
/// Cooldown after a peer reports a digest unavailable before re-asking on the same connection.
const UNAVAILABLE_COOLDOWN: Duration = Duration::from_secs(15);
/// Cooldown after a corrupt, out-of-order, or timed-out transfer before retrying.
const FAILED_COOLDOWN: Duration = Duration::from_secs(5);

enum WorkerJob {
    Read {
        seq: u64,
        root: PathBuf,
        sha256: Digest,
        photo: Reference,
    },
    Accept {
        seq: u64,
        root: PathBuf,
        sha256: Digest,
        photo: Reference,
        data: Vec<u8>,
    },
}

enum WorkerResult {
    Read {
        seq: u64,
        sha256: Digest,
        result: Result<Vec<u8>, String>,
    },
    Accepted {
        seq: u64,
        root: PathBuf,
        sha256: Digest,
        result: Result<(), String>,
    },
}

struct Worker {
    tx: Option<mpsc::Sender<WorkerJob>>,
    rx: mpsc::Receiver<WorkerResult>,
    handle: Option<JoinHandle<()>>,
}

impl Worker {
    fn spawn() -> Result<Self, String> {
        let (job_tx, job_rx) = mpsc::channel::<WorkerJob>();
        let (res_tx, res_rx) = mpsc::channel::<WorkerResult>();
        let handle = thread::Builder::new()
            .name("atomic-media-sync".into())
            .spawn(move || {
                while let Ok(job) = job_rx.recv() {
                    let out = match job {
                        WorkerJob::Read {
                            seq,
                            root,
                            sha256,
                            photo,
                        } => WorkerResult::Read {
                            seq,
                            sha256,
                            result: references::read(&root, &photo),
                        },
                        WorkerJob::Accept {
                            seq,
                            root,
                            sha256,
                            photo,
                            data,
                        } => {
                            let result = references::accept(&root, &photo, &data);
                            WorkerResult::Accepted {
                                seq,
                                root,
                                sha256,
                                result,
                            }
                        }
                    };
                    if res_tx.send(out).is_err() {
                        break;
                    }
                }
            })
            .map_err(|e| format!("spawn media sync worker: {e}"))?;
        Ok(Self {
            tx: Some(job_tx),
            rx: res_rx,
            handle: Some(handle),
        })
    }
}

enum InboundState {
    Requested {
        started: Instant,
    },
    Receiving {
        total: u32,
        buf: Vec<u8>,
        last_chunk: Instant,
    },
    Verifying,
}

struct InboundTransfer {
    seq: u64,
    sha256: Digest,
    photo: Reference,
    state: InboundState,
}

enum OutboundState {
    Reading,
    Sending { data: Vec<u8>, offset: usize },
}

struct OutboundTransfer {
    seq: u64,
    sha256: Digest,
    state: OutboundState,
}

#[derive(Default)]
pub struct MediaSync {
    worker: Option<Worker>,
    inbound: Option<InboundTransfer>,
    outbound: Option<OutboundTransfer>,
    outbound_queue: VecDeque<Digest>,
    cooldowns: HashMap<Digest, Instant>,
    missing_cache: Vec<Digest>,
    last_files: Vec<String>,
    last_root: Option<PathBuf>,
    last_scan: Option<Instant>,
    was_connected: bool,
    last_epoch: u64,
    seq: u64,
}

impl Drop for MediaSync {
    fn drop(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            drop(worker.tx.take());
            if let Some(handle) = worker.handle.take() {
                let _ = handle.join();
            }
        }
    }
}

impl MediaSync {
    /// Advances media sync for the current frame without blocking on disk reads, hashing, or
    /// image decode. Returns `Ok(true)` when a newly synced original has been verified and
    /// stored locally so the caller can refresh its thumbnail.
    pub fn tick(&mut self, link: &Link, root: &Path, photos: &[Reference]) -> Result<bool, String> {
        references::validate(photos)?;
        self.sync_connection_state(link, root);
        let newly_available = self.drain_worker(link, root, photos);
        self.prune_out_of_scene(link, photos);

        if !link.is_connected() {
            return Ok(newly_available);
        }

        self.refresh_missing(root, photos);
        self.pump_outbound(link, root, photos)?;
        self.pump_inbound(link, photos);
        Ok(newly_available)
    }

    /// Handles an incoming [`Message`]. Ignores all unrelated variants and returns `Ok(true)`
    /// when a newly synced original has become available on disk.
    pub fn handle(
        &mut self,
        link: &Link,
        root: &Path,
        photos: &[Reference],
        msg: Message,
    ) -> Result<bool, String> {
        references::validate(photos)?;
        self.sync_connection_state(link, root);
        let newly_available = self.drain_worker(link, root, photos);
        self.prune_out_of_scene(link, photos);

        match msg {
            Message::Connected => {
                self.on_reconnect();
            }
            Message::Disconnected(_) => {
                self.on_disconnect();
            }
            Message::MediaRequest { sha256 } => {
                self.handle_request(link, root, photos, sha256)?;
            }
            Message::MediaUnavailable { sha256 } => {
                self.handle_unavailable(photos, sha256);
            }
            Message::MediaChunk {
                sha256,
                total,
                offset,
                data,
            } => {
                self.handle_chunk(root, photos, sha256, total, offset, data)?;
            }
            _ => {}
        }

        Ok(newly_available)
    }

    fn next_seq(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1).max(1);
        self.seq
    }

    fn ensure_worker(&mut self) -> Result<&Worker, String> {
        if self.worker.is_none() {
            self.worker = Some(Worker::spawn()?);
        }
        Ok(self.worker.as_ref().expect("worker initialized"))
    }

    fn send_worker_job(&mut self, job: WorkerJob) -> Result<(), String> {
        let worker = self.ensure_worker()?;
        let tx = worker
            .tx
            .as_ref()
            .ok_or_else(|| "media sync worker closed".to_string())?;
        tx.send(job)
            .map_err(|_| "media sync worker disconnected".to_string())
    }

    fn reset_transfers(&mut self) {
        self.inbound = None;
        self.outbound = None;
        self.outbound_queue.clear();
    }

    fn on_disconnect(&mut self) {
        if !matches!(
            self.inbound.as_ref().map(|t| &t.state),
            Some(InboundState::Verifying)
        ) {
            self.inbound = None;
        }
        self.outbound = None;
        self.outbound_queue.clear();
    }

    fn on_reconnect(&mut self) {
        self.on_disconnect();
        self.cooldowns.clear();
        self.last_scan = None;
    }

    fn sync_connection_state(&mut self, link: &Link, root: &Path) {
        if self.last_root.as_deref() != Some(root) {
            self.reset_transfers();
            self.cooldowns.clear();
            self.missing_cache.clear();
            self.last_files.clear();
            self.last_scan = None;
            self.last_root = Some(root.to_path_buf());
        }

        let connected = link.is_connected();
        let epoch = link.connection_epoch();
        if self.was_connected && !connected {
            self.on_disconnect();
        } else if connected && (!self.was_connected || epoch != self.last_epoch) {
            self.on_reconnect();
        }
        self.was_connected = connected;
        self.last_epoch = epoch;
    }

    fn prune_out_of_scene(&mut self, link: &Link, photos: &[Reference]) {
        if let Some(active) = self.inbound.as_ref() {
            if !matches!(active.state, InboundState::Verifying)
                && find_photo(photos, active.sha256).is_none()
            {
                self.inbound = None;
            }
        }

        self.outbound_queue
            .retain(|sha256| find_photo(photos, *sha256).is_some());

        if let Some(active) = self.outbound.as_ref() {
            if find_photo(photos, active.sha256).is_none() {
                let sha256 = active.sha256;
                self.outbound = None;
                send_unavailable_best_effort(link, sha256);
            }
        }
    }

    fn drain_worker(&mut self, link: &Link, root: &Path, photos: &[Reference]) -> bool {
        let mut results = Vec::new();
        if let Some(worker) = self.worker.as_ref() {
            while let Ok(item) = worker.rx.try_recv() {
                results.push(item);
            }
        }

        let mut newly_available = false;
        for item in results {
            match item {
                WorkerResult::Read {
                    seq,
                    sha256,
                    result,
                } => {
                    let matches_active = matches!(
                        self.outbound.as_ref(),
                        Some(OutboundTransfer {
                            seq: s,
                            sha256: d,
                            state: OutboundState::Reading,
                        }) if *s == seq && *d == sha256
                    );
                    if !matches_active {
                        continue;
                    }
                    if !link.is_connected() || find_photo(photos, sha256).is_none() {
                        self.outbound = None;
                        send_unavailable_best_effort(link, sha256);
                        continue;
                    }
                    match result {
                        Ok(data) if !data.is_empty() && data.len() <= MAX_MEDIA_BYTES as usize => {
                            self.outbound = Some(OutboundTransfer {
                                seq,
                                sha256,
                                state: OutboundState::Sending { data, offset: 0 },
                            });
                        }
                        _ => {
                            self.outbound = None;
                            send_unavailable_best_effort(link, sha256);
                        }
                    }
                }
                WorkerResult::Accepted {
                    seq,
                    root: job_root,
                    sha256,
                    result,
                } => {
                    if self.inbound.as_ref().is_some_and(|t| t.seq == seq) {
                        self.inbound = None;
                    }
                    if job_root != root {
                        continue;
                    }
                    match result {
                        Ok(()) => {
                            self.missing_cache.retain(|d| *d != sha256);
                            self.cooldowns.remove(&sha256);
                            if find_photo(photos, sha256).is_some() {
                                newly_available = true;
                            }
                        }
                        Err(_) => {
                            self.cooldowns
                                .insert(sha256, Instant::now() + FAILED_COOLDOWN);
                        }
                    }
                }
            }
        }

        newly_available
    }

    fn refresh_missing(&mut self, root: &Path, photos: &[Reference]) {
        let files_changed = self.last_files.len() != photos.len()
            || self
                .last_files
                .iter()
                .zip(photos.iter())
                .any(|(prev, p)| prev != &p.file);
        let due = self
            .last_scan
            .is_none_or(|last| last.elapsed() >= SCAN_INTERVAL);
        if !files_changed && !due {
            return;
        }

        self.last_files = photos.iter().map(|p| p.file.clone()).collect();
        self.missing_cache.clear();
        let mut seen = HashSet::with_capacity(photos.len());
        for photo in photos {
            let Some(sha256) = parse_digest(&photo.file) else {
                continue;
            };
            if !seen.insert(sha256) {
                continue;
            }
            if references::resolve(root, photo).is_err() {
                self.missing_cache.push(sha256);
            }
        }
        self.last_scan = Some(Instant::now());
    }

    fn handle_request(
        &mut self,
        link: &Link,
        root: &Path,
        photos: &[Reference],
        sha256: Digest,
    ) -> Result<(), String> {
        let Some(photo) = find_photo(photos, sha256) else {
            send_unavailable_best_effort(link, sha256);
            return Ok(());
        };
        if references::resolve(root, photo).is_err() {
            send_unavailable_best_effort(link, sha256);
            return Ok(());
        }
        if self.outbound.as_ref().is_some_and(|t| t.sha256 == sha256)
            || self.outbound_queue.contains(&sha256)
        {
            return Ok(());
        }
        if self.outbound_queue.len() < references::LIMIT {
            self.outbound_queue.push_back(sha256);
        }
        self.pump_outbound(link, root, photos)
    }

    fn handle_unavailable(&mut self, photos: &[Reference], sha256: Digest) {
        if let Some(active) = self.inbound.as_ref() {
            if active.sha256 == sha256 && !matches!(active.state, InboundState::Verifying) {
                self.inbound = None;
            }
        }
        if find_photo(photos, sha256).is_some() {
            self.cooldowns
                .insert(sha256, Instant::now() + UNAVAILABLE_COOLDOWN);
        }
    }

    fn handle_chunk(
        &mut self,
        root: &Path,
        photos: &[Reference],
        sha256: Digest,
        total: u32,
        offset: u32,
        data: Vec<u8>,
    ) -> Result<(), String> {
        // Ignore chunks for anything outside the current validated scene or not actively requested.
        if find_photo(photos, sha256).is_none() {
            return Ok(());
        }
        if !self.inbound.as_ref().is_some_and(|t| t.sha256 == sha256) {
            return Ok(());
        }

        let valid_bounds = total > 0
            && total <= MAX_MEDIA_BYTES
            && !data.is_empty()
            && data.len() <= MAX_MEDIA_CHUNK_BYTES
            && u64::from(offset).saturating_add(data.len() as u64) <= u64::from(total);
        if !valid_bounds {
            self.abort_inbound(sha256);
            return Ok(());
        }

        let mut finish_payload: Option<(u64, Reference, Vec<u8>)> = None;
        let mut abort = false;

        if let Some(active) = self.inbound.as_mut() {
            match &mut active.state {
                InboundState::Requested { .. } => {
                    if offset != 0 {
                        abort = true;
                    } else {
                        let initial_cap = (total as usize).min(MAX_MEDIA_CHUNK_BYTES);
                        let mut buf = Vec::with_capacity(initial_cap);
                        buf.extend_from_slice(&data);
                        if buf.len() == total as usize {
                            active.state = InboundState::Verifying;
                            finish_payload = Some((active.seq, active.photo.clone(), buf));
                        } else {
                            active.state = InboundState::Receiving {
                                total,
                                buf,
                                last_chunk: Instant::now(),
                            };
                        }
                    }
                }
                InboundState::Receiving {
                    total: expected_total,
                    buf,
                    last_chunk,
                } => {
                    let expected_offset = buf.len() as u32;
                    if total != *expected_total
                        || offset != expected_offset
                        || buf.len().saturating_add(data.len()) > *expected_total as usize
                    {
                        abort = true;
                    } else {
                        buf.extend_from_slice(&data);
                        *last_chunk = Instant::now();
                        if buf.len() == *expected_total as usize {
                            let complete = std::mem::take(buf);
                            active.state = InboundState::Verifying;
                            finish_payload = Some((active.seq, active.photo.clone(), complete));
                        }
                    }
                }
                InboundState::Verifying => {}
            }
        }

        if abort {
            self.abort_inbound(sha256);
            return Ok(());
        }

        if let Some((seq, photo, complete)) = finish_payload {
            if let Err(err) = self.send_worker_job(WorkerJob::Accept {
                seq,
                root: root.to_path_buf(),
                sha256,
                photo,
                data: complete,
            }) {
                self.inbound = None;
                return Err(err);
            }
        }

        Ok(())
    }

    fn abort_inbound(&mut self, sha256: Digest) {
        self.inbound = None;
        self.cooldowns
            .insert(sha256, Instant::now() + FAILED_COOLDOWN);
    }

    fn pump_outbound(
        &mut self,
        link: &Link,
        root: &Path,
        photos: &[Reference],
    ) -> Result<(), String> {
        if !link.is_connected() {
            return Ok(());
        }

        if self.outbound.is_none() {
            while let Some(sha256) = self.outbound_queue.pop_front() {
                let Some(photo) = find_photo(photos, sha256) else {
                    send_unavailable_best_effort(link, sha256);
                    continue;
                };
                if references::resolve(root, photo).is_err() {
                    send_unavailable_best_effort(link, sha256);
                    continue;
                }
                let seq = self.next_seq();
                self.send_worker_job(WorkerJob::Read {
                    seq,
                    root: root.to_path_buf(),
                    sha256,
                    photo: photo.clone(),
                })?;
                self.outbound = Some(OutboundTransfer {
                    seq,
                    sha256,
                    state: OutboundState::Reading,
                });
                break;
            }
        }

        if link.outbound_len() > MAX_OUTBOUND_QUEUE_FOR_MEDIA {
            return Ok(());
        }

        let mut finished = false;
        let mut disconnected = false;
        if let Some(active) = self.outbound.as_mut() {
            if let OutboundState::Sending { data, offset } = &mut active.state {
                let end = (*offset + MAX_MEDIA_CHUNK_BYTES).min(data.len());
                let msg = Message::MediaChunk {
                    sha256: active.sha256,
                    total: data.len() as u32,
                    offset: *offset as u32,
                    data: data[*offset..end].to_vec(),
                };
                match link.send(msg) {
                    Ok(()) => {
                        *offset = end;
                        if *offset >= data.len() {
                            finished = true;
                        }
                    }
                    Err(_) => {
                        if !link.is_connected() {
                            disconnected = true;
                        }
                    }
                }
            }
        }
        if disconnected {
            self.on_disconnect();
        } else if finished {
            self.outbound = None;
        }
        Ok(())
    }

    fn pump_inbound(&mut self, link: &Link, photos: &[Reference]) {
        if !link.is_connected() {
            return;
        }

        if let Some(active) = self.inbound.as_ref() {
            let timed_out = match &active.state {
                InboundState::Requested { started } => started.elapsed() >= REQUEST_TIMEOUT,
                InboundState::Receiving { last_chunk, .. } => {
                    last_chunk.elapsed() >= REQUEST_TIMEOUT
                }
                InboundState::Verifying => false,
            };
            if timed_out {
                let sha256 = active.sha256;
                self.abort_inbound(sha256);
            }
        }

        if self.inbound.is_some() || link.outbound_len() > MAX_OUTBOUND_QUEUE_FOR_MEDIA {
            return;
        }

        let now = Instant::now();
        self.cooldowns.retain(|_, until| *until > now);

        let next = self.missing_cache.iter().copied().find_map(|sha256| {
            if self.cooldowns.contains_key(&sha256) {
                return None;
            }
            find_photo(photos, sha256).map(|photo| (sha256, photo.clone()))
        });

        if let Some((sha256, photo)) = next {
            if link.send(Message::MediaRequest { sha256 }).is_ok() {
                let seq = self.next_seq();
                self.inbound = Some(InboundTransfer {
                    seq,
                    sha256,
                    photo,
                    state: InboundState::Requested {
                        started: Instant::now(),
                    },
                });
            }
        }
    }
}

fn send_unavailable_best_effort(link: &Link, sha256: Digest) {
    if link.is_connected() && link.outbound_len() <= MAX_OUTBOUND_QUEUE_FOR_MEDIA {
        let _ = link.send(Message::MediaUnavailable { sha256 });
    }
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    }
}

fn parse_digest(file: &str) -> Option<Digest> {
    let (stem, ext) = file.split_once('.')?;
    if stem.len() != MEDIA_SHA256_BYTES * 2 || !matches!(ext, "png" | "jpg" | "webp") {
        return None;
    }
    let bytes = stem.as_bytes();
    let mut out = [0u8; MEDIA_SHA256_BYTES];
    for (i, slot) in out.iter_mut().enumerate() {
        let hi = hex_nibble(bytes[i * 2])?;
        let lo = hex_nibble(bytes[i * 2 + 1])?;
        *slot = (hi << 4) | lo;
    }
    Some(out)
}

fn find_photo(photos: &[Reference], sha256: Digest) -> Option<&Reference> {
    photos
        .iter()
        .find(|photo| parse_digest(&photo.file) == Some(sha256))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("atomic-media-{label}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    use uuid::Uuid;

    fn pin_solid_png(root: &Path, name: &str, rgba: [u8; 4]) -> (Reference, Vec<u8>) {
        let src = root.join(format!("{name}.png"));
        image::RgbaImage::from_pixel(32, 24, image::Rgba(rgba))
            .save(&src)
            .unwrap();
        let photo = references::pin(root, &src).unwrap();
        let raw = fs::read(&src).unwrap();
        let _ = fs::remove_file(&src);
        (photo, raw)
    }

    fn pin_large_png(root: &Path, name: &str) -> (Reference, Vec<u8>) {
        // Deterministic pseudo-random RGBA pixels produce an uncompressible PNG > 256 KiB.
        let (w, h) = (360u32, 360u32);
        let mut img = image::RgbaImage::new(w, h);
        let mut state = 0x9e37_79b9_7f4a_7c15u64;
        for px in img.pixels_mut() {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            *px = image::Rgba([
                (state & 0xff) as u8,
                ((state >> 8) & 0xff) as u8,
                ((state >> 16) & 0xff) as u8,
                255,
            ]);
        }
        let src = root.join(format!("{name}.png"));
        img.save(&src).unwrap();
        let raw = fs::read(&src).unwrap();
        assert!(
            raw.len() > MAX_MEDIA_CHUNK_BYTES,
            "expected multi-chunk PNG > {MAX_MEDIA_CHUNK_BYTES}, got {}",
            raw.len()
        );
        let photo = references::pin(root, &src).unwrap();
        let _ = fs::remove_file(&src);
        (photo, raw)
    }

    fn connect_pair() -> (Link, Link) {
        let (a, b) = Link::test_pair();
        let deadline = Instant::now() + Duration::from_secs(3);
        let mut a_ok = false;
        let mut b_ok = false;
        while !(a_ok && b_ok) && Instant::now() < deadline {
            if matches!(a.recv(), Some(Message::Connected)) {
                a_ok = true;
            }
            if matches!(b.recv(), Some(Message::Connected)) {
                b_ok = true;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(a_ok && b_ok, "test_pair failed to connect");
        (a, b)
    }

    fn pump_once(
        link: &Link,
        sync: &mut MediaSync,
        root: &Path,
        photos: &[Reference],
    ) -> Result<bool, String> {
        let mut ready = sync.tick(link, root, photos)?;
        while let Some(msg) = link.recv() {
            if sync.handle(link, root, photos, msg)? {
                ready = true;
            }
        }
        Ok(ready)
    }

    #[test]
    fn bidirectional_sync_real_portable_png() {
        let dir_a = TempDir::new("bidir-a");
        let dir_b = TempDir::new("bidir-b");

        let (photo_a, raw_a) = pin_solid_png(dir_a.path(), "warm", [240, 180, 70, 255]);
        let (photo_b, raw_b) = pin_solid_png(dir_b.path(), "cool", [40, 140, 220, 255]);
        let photos = vec![photo_a.clone(), photo_b.clone()];

        let (link_a, link_b) = connect_pair();
        let mut sync_a = MediaSync::default();
        let mut sync_b = MediaSync::default();

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut a_got_new = false;
        let mut b_got_new = false;
        while !(a_got_new && b_got_new) && Instant::now() < deadline {
            if pump_once(&link_a, &mut sync_a, dir_a.path(), &photos).unwrap() {
                a_got_new = true;
            }
            if pump_once(&link_b, &mut sync_b, dir_b.path(), &photos).unwrap() {
                b_got_new = true;
            }
            thread::sleep(Duration::from_millis(2));
        }

        assert!(a_got_new, "peer A should receive photo B");
        assert!(b_got_new, "peer B should receive photo A");
        assert_eq!(references::read(dir_b.path(), &photo_a).unwrap(), raw_a);
        assert_eq!(references::read(dir_a.path(), &photo_b).unwrap(), raw_b);
        assert_eq!(
            references::thumbnail(dir_b.path(), &photo_a)
                .unwrap()
                .size(),
            (32, 24)
        );
        assert_eq!(
            references::thumbnail(dir_a.path(), &photo_b)
                .unwrap()
                .size(),
            (32, 24)
        );
    }

    #[test]
    fn multi_chunk_png_reassembles_and_ignores_unrelated_messages() {
        let dir_a = TempDir::new("chunk-a");
        let dir_b = TempDir::new("chunk-b");

        let (photo, raw) = pin_large_png(dir_a.path(), "large");
        let photos = vec![photo.clone()];

        let (link_a, link_b) = connect_pair();
        let mut sync_a = MediaSync::default();
        let mut sync_b = MediaSync::default();

        // Send unrelated control messages alongside media sync; handle must ignore them cleanly.
        link_a.send(Message::Cursor(12.0, 34.0)).unwrap();
        link_b.send(Message::Render(5)).unwrap();

        let deadline = Instant::now() + Duration::from_secs(6);
        let mut b_got_new = false;
        while !b_got_new && Instant::now() < deadline {
            assert!(!pump_once(&link_a, &mut sync_a, dir_a.path(), &photos).unwrap());
            if pump_once(&link_b, &mut sync_b, dir_b.path(), &photos).unwrap() {
                b_got_new = true;
            }
            thread::sleep(Duration::from_millis(2));
        }

        assert!(b_got_new, "multi-chunk PNG should complete");
        assert_eq!(references::read(dir_b.path(), &photo).unwrap(), raw);
        assert_eq!(
            references::thumbnail(dir_b.path(), &photo).unwrap().size(),
            (360, 360)
        );
    }

    #[test]
    fn scopes_to_validated_scene_and_rejects_path_injection() {
        let dir_a = TempDir::new("scope-a");
        let dir_b = TempDir::new("scope-b");

        let (scene_photo, _) = pin_solid_png(dir_a.path(), "scene", [10, 20, 30, 255]);
        let (secret_photo, secret_raw) = pin_solid_png(dir_a.path(), "secret", [99, 11, 22, 255]);
        let secret_digest = parse_digest(&secret_photo.file).unwrap();

        let (link_a, link_b) = connect_pair();
        let mut sync_a = MediaSync::default();
        let mut sync_b = MediaSync::default();

        // Peer B asks for a file that exists in dir_a/references/ but is NOT in A's scene.
        link_b
            .send(Message::MediaRequest {
                sha256: secret_digest,
            })
            .unwrap();

        let scene_a = vec![scene_photo.clone()];
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut got_unavailable = false;
        while !got_unavailable && Instant::now() < deadline {
            let _ = pump_once(&link_a, &mut sync_a, dir_a.path(), &scene_a).unwrap();
            while let Some(msg) = link_b.recv() {
                match msg {
                    Message::MediaUnavailable { sha256 } if sha256 == secret_digest => {
                        got_unavailable = true;
                    }
                    Message::MediaChunk { sha256, .. } if sha256 == secret_digest => {
                        panic!("peer A must never serve a file outside current scene");
                    }
                    _ => {}
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(got_unavailable);

        // Unsolicited chunk for a digest not in B's scene must be ignored and not stored.
        let empty: Vec<Reference> = Vec::new();
        assert!(
            !sync_b
                .handle(
                    &link_b,
                    dir_b.path(),
                    &empty,
                    Message::MediaChunk {
                        sha256: secret_digest,
                        total: secret_raw.len() as u32,
                        offset: 0,
                        data: secret_raw,
                    },
                )
                .unwrap()
        );
        assert!(references::resolve(dir_b.path(), &secret_photo).is_err());

        // Path injection in Reference::file must be rejected by validation.
        let mut evil = scene_photo;
        evil.file = "../escape.png".into();
        let evil_scene = vec![evil];
        assert!(sync_a.tick(&link_a, dir_a.path(), &evil_scene).is_err());
        assert!(
            sync_a
                .handle(
                    &link_a,
                    dir_a.path(),
                    &evil_scene,
                    Message::MediaRequest {
                        sha256: secret_digest
                    }
                )
                .is_err()
        );
    }

    #[test]
    fn rejects_corrupt_and_out_of_order_chunks_without_persistent_error() {
        let dir_a = TempDir::new("corrupt-a");
        let dir_b = TempDir::new("corrupt-b");

        let (photo, _raw) = pin_solid_png(dir_a.path(), "real", [200, 50, 80, 255]);
        let digest = parse_digest(&photo.file).unwrap();
        let photos = vec![photo.clone()];

        let (link_a, link_b) = connect_pair();
        let mut sync_b = MediaSync::default();

        // Trigger B to request `photo`.
        assert!(!sync_b.tick(&link_b, dir_b.path(), &photos).unwrap());
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut saw_req = false;
        while !saw_req && Instant::now() < deadline {
            if matches!(link_a.recv(), Some(Message::MediaRequest { sha256 }) if sha256 == digest) {
                saw_req = true;
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(saw_req);

        // Out-of-order first chunk (offset != 0) must abort cleanly without error.
        assert!(
            !sync_b
                .handle(
                    &link_b,
                    dir_b.path(),
                    &photos,
                    Message::MediaChunk {
                        sha256: digest,
                        total: 32,
                        offset: 8,
                        data: vec![0u8; 8],
                    },
                )
                .unwrap()
        );
        assert!(references::resolve(dir_b.path(), &photo).is_err());

        // Reconnect clears cooldown so B requests again, then feed corrupt PNG bytes.
        assert!(
            !sync_b
                .handle(&link_b, dir_b.path(), &photos, Message::Connected)
                .unwrap()
        );
        assert!(!sync_b.tick(&link_b, dir_b.path(), &photos).unwrap());

        let corrupt = b"not a valid png payload".to_vec();
        assert!(
            !sync_b
                .handle(
                    &link_b,
                    dir_b.path(),
                    &photos,
                    Message::MediaChunk {
                        sha256: digest,
                        total: corrupt.len() as u32,
                        offset: 0,
                        data: corrupt,
                    },
                )
                .unwrap()
        );

        // Wait for background worker to reject via references::accept; tick must stay Ok(false).
        let wait_until = Instant::now() + Duration::from_millis(250);
        while Instant::now() < wait_until {
            assert!(!sync_b.tick(&link_b, dir_b.path(), &photos).unwrap());
            thread::sleep(Duration::from_millis(5));
        }
        assert!(references::resolve(dir_b.path(), &photo).is_err());
    }

    #[test]
    fn recovers_on_missing_file_and_disconnect() {
        let dir_a = TempDir::new("recover-a");
        let dir_b = TempDir::new("recover-b");
        let dir_tmp = TempDir::new("recover-missing");

        let (missing_photo, _) = pin_solid_png(dir_tmp.path(), "ghost", [1, 2, 3, 255]);
        let (present_photo, present_raw) = pin_large_png(dir_a.path(), "present");
        let photos = vec![missing_photo.clone(), present_photo.clone()];

        // Phase 1: missing_photo is unavailable on A; B should move on to present_photo,
        // receive partial transfer, and recover cleanly after a disconnect.
        let (link_a1, link_b1) = connect_pair();
        let mut sync_a = MediaSync::default();
        let mut sync_b = MediaSync::default();

        let present_digest = parse_digest(&present_photo.file).unwrap();
        let mut saw_first_chunk = false;
        let deadline = Instant::now() + Duration::from_secs(4);
        while !saw_first_chunk && Instant::now() < deadline {
            let _ = pump_once(&link_a1, &mut sync_a, dir_a.path(), &photos).unwrap();
            let _ = sync_b.tick(&link_b1, dir_b.path(), &photos).unwrap();
            while let Some(msg) = link_b1.recv() {
                let is_first = matches!(
                    &msg,
                    Message::MediaChunk {
                        sha256,
                        offset: 0,
                        ..
                    } if *sha256 == present_digest
                );
                let _ = sync_b.handle(&link_b1, dir_b.path(), &photos, msg).unwrap();
                if is_first {
                    saw_first_chunk = true;
                    break;
                }
            }
            thread::sleep(Duration::from_millis(2));
        }
        assert!(
            saw_first_chunk,
            "B should skip unavailable file and start present_photo"
        );

        // Simulate abrupt disconnect mid-transfer.
        drop(link_a1);
        drop(link_b1);

        // Phase 2: fresh paired connection; both MediaSync instances recover and complete sync.
        let (link_a2, link_b2) = connect_pair();
        let deadline2 = Instant::now() + Duration::from_secs(6);
        let mut completed = false;
        while !completed && Instant::now() < deadline2 {
            let _ = pump_once(&link_a2, &mut sync_a, dir_a.path(), &photos).unwrap();
            if pump_once(&link_b2, &mut sync_b, dir_b.path(), &photos).unwrap() {
                completed = true;
            }
            thread::sleep(Duration::from_millis(2));
        }

        assert!(completed, "sync should recover after disconnect and finish");
        assert_eq!(
            references::read(dir_b.path(), &present_photo).unwrap(),
            present_raw
        );
        assert!(references::resolve(dir_b.path(), &missing_photo).is_err());
    }
}
