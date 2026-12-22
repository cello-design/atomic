//! Bounded, verified QuickTime `.mov` stream transfer over a paired [`Link`].
//!
//! - Streams a ProRes 4444 `.mov` in-order in bounded chunks (`1..=256 KiB`, total `1..=512 MiB`)
//!   paced by `Link::outbound_len() < 3` so movie transfer never starves control frames.
//! - Computes SHA-256 on open (called from a worker thread) and verifies in-order assembly,
//!   exact byte length, SHA-256 digest, and QuickTime container structure (`ftyp`, `mdat`, `moov`)
//!   before finalizing without clobbering any existing destination.
//! - Writes to a per-transfer sibling temp file removed unconditionally in `Drop` on failure or
//!   interruption; leaves no persistent temp files or config.

use crate::link::{Link, MAX_MOVIE_BYTES, MAX_MOVIE_CHUNK_BYTES, Message};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use uuid::Uuid;

const MAX_OUTBOUND_QUEUE_FOR_MOVIE: usize = 3;
const MAX_FTYP_PAYLOAD_BYTES: u64 = 1024;
const MAX_TOP_LEVEL_ATOMS: usize = 1024;

pub(crate) struct Sender {
    revision: u64,
    job: u64,
    sha256: [u8; 32],
    total: u64,
    sent: u64,
    file: File,
    buf: Vec<u8>,
}

impl Sender {
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }
    /// Opens a rendered movie file, validates its size (`1..=512 MiB`), and computes its SHA-256
    /// digest. Intended to be called from a background worker thread.
    pub(crate) fn open(revision: u64, job: u64, path: &Path) -> Result<Self, String> {
        let link_meta =
            fs::symlink_metadata(path).map_err(|e| format!("inspect movie source: {e}"))?;
        if link_meta.file_type().is_symlink() || !link_meta.is_file() {
            return Err("movie source must be a regular file".into());
        }

        let mut file = File::open(path).map_err(|e| format!("open movie source: {e}"))?;
        let meta = file
            .metadata()
            .map_err(|e| format!("stat movie source: {e}"))?;
        if !meta.is_file() {
            return Err("movie source must be a regular file".into());
        }
        let total = meta.len();
        if total == 0 || total > MAX_MOVIE_BYTES {
            return Err(format!("movie size {total} outside 1..={MAX_MOVIE_BYTES}"));
        }

        let mut buf = vec![0u8; MAX_MOVIE_CHUNK_BYTES];
        let mut hasher = Sha256::new();
        let mut hashed: u64 = 0;
        loop {
            match file.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    hashed = hashed.saturating_add(n as u64);
                    if hashed > MAX_MOVIE_BYTES {
                        return Err(format!("movie size exceeds max {MAX_MOVIE_BYTES}"));
                    }
                    hasher.update(&buf[..n]);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("hash movie source: {e}")),
            }
        }
        if hashed != total {
            return Err(format!(
                "movie source size changed during hashing: expected {total}, read {hashed}"
            ));
        }

        let sha256: [u8; 32] = hasher.finalize().into();
        file.seek(SeekFrom::Start(0))
            .map_err(|e| format!("rewind movie source: {e}"))?;

        Ok(Self {
            revision,
            job,
            sha256,
            total,
            sent: 0,
            file,
            buf,
        })
    }

    /// Enqueues chunks while `link.outbound_len() < 3`. Returns `Ok(true)` once all chunks have
    /// been enqueued.
    pub(crate) fn tick(&mut self, link: &Link) -> Result<bool, String> {
        if self.sent >= self.total {
            return Ok(true);
        }
        if !link.is_connected() {
            return Err("link disconnected".into());
        }

        while self.sent < self.total && link.outbound_len() < MAX_OUTBOUND_QUEUE_FOR_MOVIE {
            let want = ((self.total - self.sent) as usize).min(MAX_MOVIE_CHUNK_BYTES);
            read_exact_retry(&mut self.file, &mut self.buf[..want])
                .map_err(|e| format!("read movie chunk at {}: {e}", self.sent))?;
            let msg = Message::MovieChunk {
                revision: self.revision,
                job: self.job,
                sha256: self.sha256,
                total: self.total,
                offset: self.sent,
                data: self.buf[..want].to_vec(),
            };
            link.send(msg)?;
            self.sent += want as u64;
        }

        Ok(self.sent >= self.total)
    }

    pub(crate) fn progress(&self) -> f32 {
        if self.total == 0 {
            return 0.0;
        }
        (self.sent as f64 / self.total as f64).clamp(0.0, 1.0) as f32
    }
}

pub(crate) struct Receiver {
    revision: u64,
    job: u64,
    dest: PathBuf,
    temp_path: Option<PathBuf>,
    file: Option<File>,
    expected: Option<(u64, [u8; 32])>,
    received: u64,
    hasher: Sha256,
    finished: bool,
    failed: bool,
}

impl Drop for Receiver {
    fn drop(&mut self) {
        self.cleanup_temp();
    }
}

impl Receiver {
    pub(crate) fn matches(&self, revision: u64, job: u64) -> bool {
        self.revision == revision && self.job == job
    }
    /// Prepares a bounded, atomic movie receiver targeting `path`. Refuses any already-existing
    /// destination path.
    pub(crate) fn new(revision: u64, job: u64, path: &Path) -> Result<Self, String> {
        if path.file_name().is_none() {
            return Err("movie destination must be a file path".into());
        }
        let parent = match path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p,
            _ => Path::new("."),
        };
        let parent_meta =
            fs::metadata(parent).map_err(|e| format!("inspect destination directory: {e}"))?;
        if !parent_meta.is_dir() {
            return Err("movie destination parent is not a directory".into());
        }

        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Ok(_) => {
                return Err(format!("destination already exists: {}", path.display()));
            }
            Err(e) => {
                return Err(format!("inspect destination: {e}"));
            }
        }

        let temp_path = parent.join(format!(".atomic-movie-{}.part", Uuid::new_v4().simple()));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&temp_path)
            .map_err(|e| format!("create movie temp file: {e}"))?;

        Ok(Self {
            revision,
            job,
            dest: path.to_path_buf(),
            temp_path: Some(temp_path),
            file: Some(file),
            expected: None,
            received: 0,
            hasher: Sha256::new(),
            finished: false,
            failed: false,
        })
    }

    /// Consumes a [`Message`], verifying identity, order, bounds, length, SHA-256 digest, and
    /// QuickTime `.mov` container structure. Returns `Ok(true)` only once the verified `.mov` has
    /// been finalized at the destination without clobbering.
    pub(crate) fn handle(&mut self, msg: Message) -> Result<bool, String> {
        if self.failed {
            return Err("movie transfer already failed".into());
        }

        match msg {
            Message::Disconnected(reason) => {
                if self.finished {
                    Ok(false)
                } else {
                    self.fail(format!("link disconnected during movie transfer: {reason}"))
                }
            }
            Message::MovieChunk {
                revision,
                job,
                sha256,
                total,
                offset,
                data,
            } => {
                if self.finished {
                    return Err("movie transfer already completed".into());
                }
                if revision != self.revision || job != self.job {
                    return self.fail(format!(
                        "movie chunk identity mismatch: expected rev={} job={}, got rev={} job={}",
                        self.revision, self.job, revision, job
                    ));
                }
                if total == 0 || total > MAX_MOVIE_BYTES {
                    return self.fail(format!(
                        "movie chunk total {total} outside 1..={MAX_MOVIE_BYTES}"
                    ));
                }
                if data.is_empty() || data.len() > MAX_MOVIE_CHUNK_BYTES {
                    return self.fail(format!(
                        "movie chunk data size {} outside 1..={MAX_MOVIE_CHUNK_BYTES}",
                        data.len()
                    ));
                }
                let Some(end) = offset.checked_add(data.len() as u64) else {
                    return self.fail(format!(
                        "movie chunk range {offset}..+{} overflows u64",
                        data.len()
                    ));
                };
                if end > total {
                    return self.fail(format!(
                        "movie chunk range {offset}..+{} exceeds total {total}",
                        data.len()
                    ));
                }
                if offset != self.received {
                    return self.fail(format!(
                        "out-of-order movie chunk: expected offset {}, got {offset}",
                        self.received
                    ));
                }

                match self.expected {
                    None => self.expected = Some((total, sha256)),
                    Some((exp_total, exp_sha)) => {
                        if total != exp_total || sha256 != exp_sha {
                            return self.fail("movie chunk metadata changed mid-transfer");
                        }
                    }
                }

                if let Some(file) = self.file.as_mut() {
                    if let Err(e) = file.write_all(&data) {
                        return self.fail(format!("write movie chunk: {e}"));
                    }
                } else {
                    return self.fail("movie temp file unavailable");
                }

                self.hasher.update(&data);
                self.received += data.len() as u64;

                if self.received < total {
                    return Ok(false);
                }

                let actual: [u8; 32] = self.hasher.clone().finalize().into();
                if actual != sha256 {
                    return self.fail("movie sha256 digest mismatch");
                }

                let Some(mut file) = self.file.take() else {
                    return self.fail("movie temp file unavailable");
                };
                if let Err(e) = file.flush() {
                    drop(file);
                    return self.fail(format!("flush movie temp file: {e}"));
                }
                let on_disk = match file.metadata() {
                    Ok(m) => m.len(),
                    Err(e) => {
                        drop(file);
                        return self.fail(format!("stat movie temp file: {e}"));
                    }
                };
                if on_disk != total {
                    drop(file);
                    return self.fail(format!(
                        "movie length mismatch: expected {total}, got {on_disk}"
                    ));
                }
                if let Err(e) = validate_quicktime_mov(&mut file, total) {
                    drop(file);
                    return self.fail(e);
                }
                if let Err(e) = file.sync_all() {
                    drop(file);
                    return self.fail(format!("sync movie temp file: {e}"));
                }
                // Close file handle before linking/removing temp file (required on Windows).
                drop(file);

                let Some(temp_path) = self.temp_path.clone() else {
                    return self.fail("movie temp path missing");
                };
                match fs::hard_link(&temp_path, &self.dest) {
                    Ok(()) => {
                        if let Some(t) = self.temp_path.take() {
                            let _ = fs::remove_file(t);
                        }
                        self.finished = true;
                        Ok(true)
                    }
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => self.fail(format!(
                        "destination already exists: {}",
                        self.dest.display()
                    )),
                    Err(e) if e.kind() == ErrorKind::Unsupported => {
                        match fs::symlink_metadata(&self.dest) {
                            Err(me) if me.kind() == ErrorKind::NotFound => {}
                            Ok(_) => {
                                return self.fail(format!(
                                    "destination already exists: {}",
                                    self.dest.display()
                                ));
                            }
                            Err(me) => {
                                return self.fail(format!("inspect destination: {me}"));
                            }
                        }
                        if let Err(re) = fs::rename(&temp_path, &self.dest) {
                            return self.fail(format!("finalize movie: {re}"));
                        }
                        self.temp_path = None;
                        self.finished = true;
                        Ok(true)
                    }
                    Err(e) => self.fail(format!("finalize movie: {e}")),
                }
            }
            _ => Ok(false),
        }
    }

    pub(crate) fn progress(&self) -> f32 {
        if self.finished {
            return 1.0;
        }
        match self.expected {
            Some((total, _)) if total > 0 => {
                (self.received as f64 / total as f64).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        }
    }

    fn cleanup_temp(&mut self) {
        self.file.take();
        if let Some(temp) = self.temp_path.take() {
            let _ = fs::remove_file(temp);
        }
    }

    fn fail<T>(&mut self, msg: impl Into<String>) -> Result<T, String> {
        self.failed = true;
        self.cleanup_temp();
        Err(msg.into())
    }
}

fn read_exact_retry(file: &mut File, mut buf: &mut [u8]) -> std::io::Result<()> {
    while !buf.is_empty() {
        match file.read(buf) {
            Ok(0) => {
                return Err(std::io::Error::new(
                    ErrorKind::UnexpectedEof,
                    "unexpected EOF",
                ));
            }
            Ok(n) => {
                buf = &mut buf[n..];
            }
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Validates that `file` has a sane QuickTime `ftyp` header (`qt  ` brand) at offset 0, well-formed
/// top-level atoms spanning `file_len` exactly, and non-empty `mdat` and `moov` atoms.
fn validate_quicktime_mov(file: &mut File, file_len: u64) -> Result<(), String> {
    let mut pos: u64 = 0;
    let mut atoms: usize = 0;
    let mut has_ftyp = false;
    let mut has_mdat = false;
    let mut has_moov = false;

    while pos < file_len {
        atoms += 1;
        if atoms > MAX_TOP_LEVEL_ATOMS {
            return Err("QuickTime file exceeds maximum top-level atom count".into());
        }
        if file_len - pos < 8 {
            return Err("truncated QuickTime atom header".into());
        }

        file.seek(SeekFrom::Start(pos))
            .map_err(|e| format!("seek QuickTime atom: {e}"))?;
        let mut hdr = [0u8; 8];
        read_exact_retry(file, &mut hdr).map_err(|e| format!("read QuickTime atom header: {e}"))?;

        let size32 = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]);
        let kind = [hdr[4], hdr[5], hdr[6], hdr[7]];

        let (header_len, atom_size) = match size32 {
            0 => (8u64, file_len - pos),
            1 => {
                if file_len - pos < 16 {
                    return Err("truncated QuickTime extended atom header".into());
                }
                let mut ext = [0u8; 8];
                read_exact_retry(file, &mut ext)
                    .map_err(|e| format!("read QuickTime extended atom size: {e}"))?;
                let size64 = u64::from_be_bytes(ext);
                if size64 < 16 {
                    return Err(format!("invalid QuickTime extended atom size {size64}"));
                }
                (16u64, size64)
            }
            2..=7 => {
                return Err(format!("invalid QuickTime atom size {size32}"));
            }
            n => (8u64, u64::from(n)),
        };

        let Some(next_pos) = pos.checked_add(atom_size) else {
            return Err("QuickTime atom size overflow".into());
        };
        if next_pos > file_len {
            return Err("truncated QuickTime atom payload".into());
        }
        let payload_len = atom_size - header_len;

        if atoms == 1 {
            if kind != *b"ftyp" {
                return Err("QuickTime movie must start with ftyp atom".into());
            }
            if payload_len < 8 || payload_len > MAX_FTYP_PAYLOAD_BYTES || (payload_len - 8) % 4 != 0
            {
                return Err(format!("invalid QuickTime ftyp payload size {payload_len}"));
            }
            let mut ftyp_payload = vec![0u8; payload_len as usize];
            read_exact_retry(file, &mut ftyp_payload)
                .map_err(|e| format!("read QuickTime ftyp payload: {e}"))?;
            let major = &ftyp_payload[0..4];
            let has_qt_brand = major == b"qt  "
                || ftyp_payload[8..]
                    .chunks_exact(4)
                    .any(|brand| brand == b"qt  ");
            if !has_qt_brand {
                return Err("QuickTime ftyp header missing qt brand".into());
            }
            has_ftyp = true;
        } else if kind == *b"mdat" && payload_len > 0 {
            has_mdat = true;
        } else if kind == *b"moov" && payload_len > 0 {
            has_moov = true;
        }

        pos = next_pos;
    }

    if !has_ftyp {
        return Err("missing QuickTime ftyp atom".into());
    }
    if !has_mdat {
        return Err("missing QuickTime mdat atom".into());
    }
    if !has_moov {
        return Err("missing QuickTime moov atom".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::{Duration, Instant};

    struct TestDir(PathBuf);

    impl TestDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "atomic-movie-sync-{label}-{}",
                Uuid::new_v4().simple()
            ));
            fs::create_dir_all(&path).expect("create test dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }

        fn part_files(&self) -> Vec<PathBuf> {
            fs::read_dir(&self.0)
                .expect("read test dir")
                .filter_map(|e| e.ok().map(|entry| entry.path()))
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with(".part"))
                })
                .collect()
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn atom(kind: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let len = (8 + payload.len()) as u32;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&len.to_be_bytes());
        out.extend_from_slice(kind);
        out.extend_from_slice(payload);
        out
    }

    fn make_valid_mov(mdat_size: usize, moov_first: bool, seed: u8) -> Vec<u8> {
        let mut ftyp_payload = Vec::with_capacity(12);
        ftyp_payload.extend_from_slice(b"qt  ");
        ftyp_payload.extend_from_slice(&0x0000_0200u32.to_be_bytes());
        ftyp_payload.extend_from_slice(b"qt  ");

        let mdat_payload: Vec<u8> = (0..mdat_size)
            .map(|i| (i.wrapping_mul(37).wrapping_add(seed as usize) & 0xff) as u8)
            .collect();
        let moov_payload = atom(b"mvhd", &[0u8; 16]);

        let mut out = Vec::new();
        out.extend_from_slice(&atom(b"ftyp", &ftyp_payload));
        if moov_first {
            out.extend_from_slice(&atom(b"moov", &moov_payload));
            out.extend_from_slice(&atom(b"mdat", &mdat_payload));
        } else {
            out.extend_from_slice(&atom(b"mdat", &mdat_payload));
            out.extend_from_slice(&atom(b"moov", &moov_payload));
        }
        out
    }

    fn sha256_bytes(data: &[u8]) -> [u8; 32] {
        let mut hasher = Sha256::new();
        hasher.update(data);
        hasher.finalize().into()
    }

    fn recv_wait(link: &Link, timeout: Duration) -> Message {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            if let Some(msg) = link.recv() {
                return msg;
            }
            thread::sleep(Duration::from_millis(2));
        }
        panic!("timed out waiting for link message");
    }

    #[test]
    fn packet_validation() {
        let dir = TestDir::new("packet-validation");

        // Sender::open rejects missing, directory, and empty files.
        assert!(Sender::open(1, 1, &dir.path().join("missing.mov")).is_err());
        assert!(Sender::open(1, 1, dir.path()).is_err());
        let empty = dir.path().join("empty.mov");
        fs::write(&empty, b"").unwrap();
        assert!(Sender::open(1, 1, &empty).is_err());

        // Receiver::handle rejects invalid chunk bounds and out-of-order / metadata drift.
        let digest = [0x11; 32];
        let bad_packets = [
            Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: 0,
                offset: 0,
                data: vec![1],
            },
            Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: MAX_MOVIE_BYTES + 1,
                offset: 0,
                data: vec![1],
            },
            Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: 10,
                offset: 0,
                data: vec![],
            },
            Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: MAX_MOVIE_BYTES,
                offset: 0,
                data: vec![1; MAX_MOVIE_CHUNK_BYTES + 1],
            },
            Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: 10,
                offset: 8,
                data: vec![1, 2, 3],
            },
            Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: 10,
                offset: u64::MAX,
                data: vec![1],
            },
            Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: 10,
                offset: 4,
                data: vec![1, 2],
            },
        ];

        for (i, msg) in bad_packets.into_iter().enumerate() {
            let dest = dir.path().join(format!("bad-{i}.mov"));
            let mut rx = Receiver::new(5, 9, &dest).unwrap();
            assert!(rx.handle(msg).is_err(), "expected error on bad packet {i}");
            assert!(!dest.exists());
            assert!(dir.part_files().is_empty());
        }

        // Changing total or sha256 on the second chunk is rejected.
        let dest = dir.path().join("drift-total.mov");
        let mut rx = Receiver::new(5, 9, &dest).unwrap();
        assert!(
            !rx.handle(Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: 10,
                offset: 0,
                data: vec![1, 2, 3, 4],
            })
            .unwrap()
        );
        assert!(
            rx.handle(Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: 12,
                offset: 4,
                data: vec![5, 6],
            })
            .is_err()
        );
        assert!(!dest.exists());
        assert!(dir.part_files().is_empty());

        let dest2 = dir.path().join("drift-sha.mov");
        let mut rx2 = Receiver::new(5, 9, &dest2).unwrap();
        assert!(
            !rx2.handle(Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: digest,
                total: 10,
                offset: 0,
                data: vec![1, 2, 3, 4],
            })
            .unwrap()
        );
        assert!(
            rx2.handle(Message::MovieChunk {
                revision: 5,
                job: 9,
                sha256: [0x22; 32],
                total: 10,
                offset: 4,
                data: vec![5, 6],
            })
            .is_err()
        );
        assert!(!dest2.exists());
        assert!(dir.part_files().is_empty());
    }

    #[test]
    fn roundtrip_over_link_test_pair() {
        let dir = TestDir::new("roundtrip");
        let (host, client) = Link::test_pair();
        assert!(matches!(
            recv_wait(&host, Duration::from_secs(2)),
            Message::Connected
        ));
        assert!(matches!(
            recv_wait(&client, Duration::from_secs(2)),
            Message::Connected
        ));

        for (idx, moov_first) in [false, true].into_iter().enumerate() {
            let mov = make_valid_mov(MAX_MOVIE_CHUNK_BYTES * 2 + 17_321, moov_first, idx as u8);
            let src = dir.path().join(format!("src-{idx}.mov"));
            let dst = dir.path().join(format!("dst-{idx}.mov"));
            fs::write(&src, &mov).unwrap();

            let rev = 10 + idx as u64;
            let job = 100 + idx as u64;
            let mut tx = Sender::open(rev, job, &src).unwrap();
            let mut rx = Receiver::new(rev, job, &dst).unwrap();
            assert_eq!(tx.progress(), 0.0);
            assert_eq!(rx.progress(), 0.0);

            let deadline = Instant::now() + Duration::from_secs(5);
            let mut tx_done = false;
            let mut rx_done = false;
            let mut last_tx_prog = 0.0f32;
            let mut last_rx_prog = 0.0f32;

            while !rx_done {
                assert!(Instant::now() < deadline, "roundtrip timed out");
                if !tx_done {
                    tx_done = tx.tick(&host).unwrap();
                    let p = tx.progress();
                    assert!((0.0..=1.0).contains(&p) && p >= last_tx_prog);
                    last_tx_prog = p;
                }
                while let Some(msg) = client.recv() {
                    let done = rx.handle(msg).unwrap();
                    let p = rx.progress();
                    assert!((0.0..=1.0).contains(&p) && p >= last_rx_prog);
                    last_rx_prog = p;
                    if done {
                        rx_done = true;
                        break;
                    }
                }
                if !rx_done {
                    thread::sleep(Duration::from_millis(2));
                }
            }

            assert!(tx_done);
            assert_eq!(tx.progress(), 1.0);
            assert_eq!(rx.progress(), 1.0);
            assert_eq!(fs::read(&dst).unwrap(), mov);
            assert!(dir.part_files().is_empty());
        }
    }

    #[test]
    fn mismatched_ids_rejected() {
        let dir = TestDir::new("mismatch");
        let mov = make_valid_mov(64, false, 1);
        let sha = sha256_bytes(&mov);

        let dst_rev = dir.path().join("wrong-rev.mov");
        let mut rx_rev = Receiver::new(7, 42, &dst_rev).unwrap();
        assert!(
            rx_rev
                .handle(Message::MovieChunk {
                    revision: 8,
                    job: 42,
                    sha256: sha,
                    total: mov.len() as u64,
                    offset: 0,
                    data: mov.clone(),
                })
                .is_err()
        );
        assert!(!dst_rev.exists());
        assert!(dir.part_files().is_empty());

        let dst_job = dir.path().join("wrong-job.mov");
        let mut rx_job = Receiver::new(7, 42, &dst_job).unwrap();
        assert!(
            rx_job
                .handle(Message::MovieChunk {
                    revision: 7,
                    job: 43,
                    sha256: sha,
                    total: mov.len() as u64,
                    offset: 0,
                    data: mov,
                })
                .is_err()
        );
        assert!(!dst_job.exists());
        assert!(dir.part_files().is_empty());
    }

    #[test]
    fn corruption_rejected() {
        let dir = TestDir::new("corruption");

        // 1. SHA-256 mismatch (flipped byte).
        let mov = make_valid_mov(128, false, 3);
        let sha = sha256_bytes(&mov);
        let mut flipped = mov.clone();
        flipped[mov.len() - 1] ^= 0xff;
        let dst = dir.path().join("bad-sha.mov");
        let mut rx = Receiver::new(1, 1, &dst).unwrap();
        assert!(
            rx.handle(Message::MovieChunk {
                revision: 1,
                job: 1,
                sha256: sha,
                total: flipped.len() as u64,
                offset: 0,
                data: flipped,
            })
            .is_err()
        );
        assert!(!dst.exists());
        assert!(dir.part_files().is_empty());

        // 2. Valid SHA-256 of invalid QuickTime containers.
        let mut mp4_ftyp = Vec::new();
        mp4_ftyp.extend_from_slice(b"mp42");
        mp4_ftyp.extend_from_slice(&0u32.to_be_bytes());
        mp4_ftyp.extend_from_slice(b"isom");

        let mut qt_ftyp = Vec::new();
        qt_ftyp.extend_from_slice(b"qt  ");
        qt_ftyp.extend_from_slice(&0u32.to_be_bytes());

        let not_qt = [
            atom(b"ftyp", &mp4_ftyp),
            atom(b"mdat", &[1, 2, 3, 4]),
            atom(b"moov", &[5, 6, 7, 8]),
        ]
        .concat();
        let no_moov = [atom(b"ftyp", &qt_ftyp), atom(b"mdat", &[1, 2, 3, 4])].concat();
        let no_mdat = [atom(b"ftyp", &qt_ftyp), atom(b"moov", &[5, 6, 7, 8])].concat();
        let mut truncated = make_valid_mov(64, false, 4);
        truncated.pop();

        let bad_containers: Vec<(&str, Vec<u8>)> = vec![
            ("png-bytes", b"\x89PNG\r\n\x1a\n0123456789abcdef".to_vec()),
            ("non-qt-brand", not_qt),
            ("missing-moov", no_moov),
            ("missing-mdat", no_mdat),
            ("truncated-atom", truncated),
        ];

        for (name, bytes) in bad_containers {
            let d = dir.path().join(format!("{name}.mov"));
            let mut r = Receiver::new(2, 2, &d).unwrap();
            let digest = sha256_bytes(&bytes);
            assert!(
                r.handle(Message::MovieChunk {
                    revision: 2,
                    job: 2,
                    sha256: digest,
                    total: bytes.len() as u64,
                    offset: 0,
                    data: bytes,
                })
                .is_err(),
                "expected corruption rejection for {name}"
            );
            assert!(!d.exists(), "{name} should not create destination");
            assert!(dir.part_files().is_empty(), "{name} leaked temp file");
        }
    }

    #[test]
    fn contention_refuses_existing_and_no_clobber() {
        let dir = TestDir::new("contention");

        // Receiver::new refuses an existing destination.
        let existing = dir.path().join("existing.mov");
        fs::write(&existing, b"keep-me").unwrap();
        assert!(Receiver::new(1, 1, &existing).is_err());
        assert_eq!(fs::read(&existing).unwrap(), b"keep-me");
        assert!(dir.part_files().is_empty());

        // Two receivers race for the same destination; second must fail without clobbering first.
        let dest = dir.path().join("race.mov");
        let mut rx_a = Receiver::new(1, 10, &dest).unwrap();
        let mut rx_b = Receiver::new(1, 11, &dest).unwrap();

        let mov_a = make_valid_mov(64, false, 0x10);
        let mov_b = make_valid_mov(64, false, 0x20);
        assert_ne!(mov_a, mov_b);

        assert!(
            rx_a.handle(Message::MovieChunk {
                revision: 1,
                job: 10,
                sha256: sha256_bytes(&mov_a),
                total: mov_a.len() as u64,
                offset: 0,
                data: mov_a.clone(),
            })
            .unwrap()
        );

        assert!(
            rx_b.handle(Message::MovieChunk {
                revision: 1,
                job: 11,
                sha256: sha256_bytes(&mov_b),
                total: mov_b.len() as u64,
                offset: 0,
                data: mov_b,
            })
            .is_err()
        );

        assert_eq!(fs::read(&dest).unwrap(), mov_a);
        assert!(dir.part_files().is_empty());
    }

    #[test]
    fn interruption_cleanup_on_drop_and_disconnect() {
        let dir = TestDir::new("interruption");
        let mov = make_valid_mov(MAX_MOVIE_CHUNK_BYTES + 128, false, 9);
        let sha = sha256_bytes(&mov);

        // Drop mid-transfer removes temp file and never creates destination.
        let dst_drop = dir.path().join("dropped.mov");
        {
            let mut rx = Receiver::new(3, 1, &dst_drop).unwrap();
            assert!(
                !rx.handle(Message::MovieChunk {
                    revision: 3,
                    job: 1,
                    sha256: sha,
                    total: mov.len() as u64,
                    offset: 0,
                    data: mov[..MAX_MOVIE_CHUNK_BYTES].to_vec(),
                })
                .unwrap()
            );
            assert_eq!(dir.part_files().len(), 1);
            assert!(rx.progress() > 0.0 && rx.progress() < 1.0);
        }
        assert!(!dst_drop.exists());
        assert!(dir.part_files().is_empty());

        // Disconnect mid-transfer errors and removes temp file immediately.
        let dst_disc = dir.path().join("disconnected.mov");
        let mut rx = Receiver::new(3, 2, &dst_disc).unwrap();
        assert!(
            !rx.handle(Message::MovieChunk {
                revision: 3,
                job: 2,
                sha256: sha,
                total: mov.len() as u64,
                offset: 0,
                data: mov[..MAX_MOVIE_CHUNK_BYTES].to_vec(),
            })
            .unwrap()
        );
        assert_eq!(dir.part_files().len(), 1);
        assert!(
            rx.handle(Message::Disconnected("peer closed".into()))
                .is_err()
        );
        assert!(!dst_disc.exists());
        assert!(dir.part_files().is_empty());
    }
}
