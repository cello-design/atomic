//! Local human+agent multiplayer session with live cursor presence, renewable expiring node
//! locks, and race-safe scene exchange over a shared ephemeral directory inside the project
//! folder. No networking is used.
//!
//! Layout under `<project_dir>/.atomic-session/` (created lazily only after [`Session::enable`]):
//! - `.gitignore` (`*`) and `CACHEDIR.TAG` marking the directory ephemeral
//! - `presence/<client>.json` — per-client cursor + heartbeat lease
//! - `locks/<node>.lock.json` — per-node expiring lock lease (mutated under `<node>.guard`)
//! - `scene.json` — latest published scene snapshot (mutated under `scene.guard`)

use crate::scene::{Id, Node, Scene};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SESSION_DIR_NAME: &str = ".atomic-session";
const PRESENCE_DIR_NAME: &str = "presence";
const LOCKS_DIR_NAME: &str = "locks";
const SCENE_FILE_NAME: &str = "scene.json";
const SCENE_GUARD_NAME: &str = "scene.guard";
const AGENT_CLIENT_ID: &str = "agent";

const DEFAULT_LOCK_TTL_MS: u64 = 5_000;
const DEFAULT_PRESENCE_TTL_MS: u64 = 5_000;
const DEFAULT_CORRUPT_GRACE_MS: u64 = 500;
const DEFAULT_GUARD_STALE_MS: u64 = 2_000;
const GUARD_WAIT_MS: u64 = 2_000;

const CACHEDIR_TAG_CONTENT: &str = "\
Signature: 8a477f597d28d172789f06886806bc55
# This file is a cache directory tag created by atomic.
# Ephemeral local multiplayer session files; safe to delete.
";

static NEXT_NONCE: AtomicU64 = AtomicU64::new(1);

fn next_nonce() -> u64 {
    NEXT_NONCE.fetch_add(1, Ordering::Relaxed)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

fn system_time_ms(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn sanitize_prefix(s: &str, max_len: usize) -> String {
    let mut out = String::new();
    for ch in s.chars() {
        if out.len() >= max_len {
            break;
        }
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        out.push_str("client");
    }
    out
}

fn client_file_name(client_id: &str) -> String {
    let prefix = sanitize_prefix(client_id, 24);
    let hash = fnv1a_64(client_id.as_bytes());
    format!("p_{prefix}_{hash:016x}.json")
}

fn node_key(id: Id) -> String {
    if let Ok(serde_json::Value::Object(map)) = serde_json::to_value(id) {
        if let (Some(idx), Some(ver)) = (
            map.get("idx").and_then(|v| v.as_u64()),
            map.get("version").and_then(|v| v.as_u64()),
        ) {
            return format!("k_{idx}_{ver}");
        }
    }
    let raw = serde_json::to_string(&id).unwrap_or_default();
    format!("h_{}", hex_encode(raw.as_bytes()))
}

fn node_eq(a: &Node, b: &Node) -> bool {
    a==b
}

fn file_age_ms(path: &Path, now: u64) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(now.saturating_sub(system_time_ms(modified)))
}

fn read_bytes_retry(path: &Path) -> std::io::Result<Vec<u8>> {
    let mut last_err = None;
    for attempt in 0..5u32 {
        match fs::read(path) {
            Ok(bytes) => return Ok(bytes),
            Err(e) if e.kind() == ErrorKind::PermissionDenied && attempt < 4 => {
                last_err = Some(e);
                thread::sleep(Duration::from_millis(1 << attempt.min(3)));
            }
            Err(e) => return Err(e),
        }
    }
    Err(last_err.unwrap_or_else(|| std::io::Error::new(ErrorKind::PermissionDenied, "read retry failed")))
}

fn atomic_write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if path.parent().is_none() {
        return Err(format!("missing parent directory for {}", path.display()));
    }
    crate::pack::atomic_write_fast(path, bytes)
        .map_err(|e| format!("atomic write {}: {e}", path.display()))
}

#[allow(dead_code)]
#[derive(Clone, Debug, Serialize, Deserialize)]
struct GuardRecord {
    ephemeral: bool,
    owner: String,
    pid: u32,
    created_at_ms: u64,
}

struct GuardFile {
    path: PathBuf,
}

impl Drop for GuardFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn acquire_guard(guard_path: &Path, owner: &str, stale_ms: u64) -> Result<GuardFile, String> {
    if let Some(parent) = guard_path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create dir {}: {e}", parent.display()))?;
    }

    let deadline = now_ms().saturating_add(GUARD_WAIT_MS);
    loop {
        match OpenOptions::new().write(true).create_new(true).open(guard_path) {
            Ok(mut f) => {
                let rec = GuardRecord {
                    ephemeral: true,
                    owner: owner.to_string(),
                    pid: std::process::id(),
                    created_at_ms: now_ms(),
                };
                if let Ok(bytes) = serde_json::to_vec(&rec) {
                    let _ = f.write_all(&bytes);
                    let _ = f.flush();
                }
                return Ok(GuardFile {
                    path: guard_path.to_path_buf(),
                });
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                let now = now_ms();
                let stale = match read_bytes_retry(guard_path) {
                    Ok(bytes) => match serde_json::from_slice::<GuardRecord>(&bytes) {
                        Ok(rec) => now.saturating_sub(rec.created_at_ms) >= stale_ms,
                        Err(_) => file_age_ms(guard_path, now).is_some_and(|age| age >= stale_ms),
                    },
                    Err(read_err) if read_err.kind() == ErrorKind::NotFound => false,
                    Err(_) => file_age_ms(guard_path, now).is_some_and(|age| age >= stale_ms),
                };
                if stale {
                    let _ = fs::remove_file(guard_path);
                    continue;
                }
                if now >= deadline {
                    return Err(format!("timed out waiting for guard {}", guard_path.display()));
                }
                thread::sleep(Duration::from_millis(2));
            }
            Err(e) if e.kind() == ErrorKind::PermissionDenied => {
                if now_ms() >= deadline {
                    return Err(format!("permission denied creating guard {}: {e}", guard_path.display()));
                }
                thread::sleep(Duration::from_millis(2));
            }
            Err(e) => return Err(format!("create guard {}: {e}", guard_path.display())),
        }
    }
}

#[allow(dead_code)]
#[derive(Clone, Debug, Serialize, Deserialize)]
struct PresenceRecord {
    ephemeral: bool,
    client_id: String,
    pid: u32,
    x: f64,
    y: f64,
    updated_at_ms: u64,
    expires_at_ms: u64,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Serialize, Deserialize)]
struct LockRecord {
    ephemeral: bool,
    id: Id,
    owner: String,
    pid: u32,
    token: u64,
    acquired_at_ms: u64,
    expires_at_ms: u64,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Serialize, Deserialize)]
struct SceneSnapshot {
    ephemeral: bool,
    revision: u64,
    nonce: u64,
    publisher: String,
    updated_at_ms: u64,
    scene: Scene,
}

#[derive(Clone, Copy, Debug)]
struct HeldLock {
    token: u64,
    expires_at_ms: u64,
    last_renewed_ms: u64,
}

enum LockRead {
    Valid(LockRecord),
    NotFound,
    Corrupt,
    Io,
}

fn read_lock_file(path: &Path) -> LockRead {
    match read_bytes_retry(path) {
        Ok(bytes) => match serde_json::from_slice::<LockRecord>(&bytes) {
            Ok(rec) => LockRead::Valid(rec),
            Err(_) => LockRead::Corrupt,
        },
        Err(e) if e.kind() == ErrorKind::NotFound => LockRead::NotFound,
        Err(_) => LockRead::Io,
    }
}

/// Local filesystem-backed multiplayer session for cooperating human and agent clients.
///
/// Created disabled via [`Session::new`] with **zero disk IO** until [`Session::enable`] is
/// called. While disabled, all session methods are safe no-ops (`acquire` returns `true`, `tick`
/// returns empty, `publish` returns `Ok(())`, `receive` returns `None`).
pub struct Session {
    session_dir: PathBuf,
    client_id: String,
    enabled: bool,
    lock_ttl_ms: u64,
    presence_ttl_ms: u64,
    corrupt_grace_ms: u64,
    guard_stale_ms: u64,
    held_locks: HashMap<Id, HeldLock>,
    last_cursor: Option<(f64, f64)>,
    last_presence_write_ms: u64,
    last_reap_ms: u64,
    last_seen_revision: u64,
    last_seen_nonce: u64,
    pending_resync: bool,
    baseline: Option<Scene>,
}

impl Session {
    /// Creates a new session rooted at `<project_dir>/.atomic-session`.
    /// Performs no filesystem IO until [`Session::enable`] is called.
    pub fn new(project_dir: &Path) -> Self {
        let client_id = format!("human-{}-{}", std::process::id(), next_nonce());
        Self::with_client_id(project_dir, client_id)
    }

    /// Creates a new session with an explicit client identifier (e.g. `"agent"` or `"peer-b"`).
    /// Performs no filesystem IO until [`Session::enable`] is called.
    #[allow(dead_code)]
    pub fn with_client_id(project_dir: &Path, client_id: impl Into<String>) -> Self {
        Self {
            session_dir: project_dir.join(SESSION_DIR_NAME),
            client_id: client_id.into(),
            enabled: false,
            lock_ttl_ms: DEFAULT_LOCK_TTL_MS,
            presence_ttl_ms: DEFAULT_PRESENCE_TTL_MS,
            corrupt_grace_ms: DEFAULT_CORRUPT_GRACE_MS,
            guard_stale_ms: DEFAULT_GUARD_STALE_MS,
            held_locks: HashMap::new(),
            last_cursor: None,
            last_presence_write_ms: 0,
            last_reap_ms: 0,
            last_seen_revision: 0,
            last_seen_nonce: 0,
            pending_resync: false,
            baseline: None,
        }
    }

    /// Enables local multiplayer and initializes the ephemeral session directory.
    #[allow(dead_code)]
    pub fn enable(&mut self) -> Result<(), String> {
        self.init_dir()?;
        self.enabled = true;
        Ok(())
    }

    /// Disables local multiplayer and releases this client's locks and presence file.
    /// Does not remove the shared session directory so other cooperating clients stay unaffected.
    #[allow(dead_code)]
    pub fn disable(&mut self) {
        if !self.enabled {
            return;
        }
        let ids: Vec<Id> = self.held_locks.keys().copied().collect();
        for id in ids {
            self.release(id);
        }
        let _ = fs::remove_file(self.presence_path(&self.client_id));
        self.held_locks.clear();
        self.last_cursor = None;
        self.last_presence_write_ms = 0;
        self.pending_resync = false;
        self.baseline=None;
        self.enabled = false;
    }

    #[allow(dead_code)]
    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    #[allow(dead_code)]
    pub fn session_dir(&self) -> &Path {
        &self.session_dir
    }

    #[allow(dead_code)]
    pub fn set_lock_ttl(&mut self, ttl: Duration) {
        let ms = ttl.as_millis().clamp(1, u64::MAX as u128) as u64;
        self.lock_ttl_ms = ms;
        self.corrupt_grace_ms = ms.min(DEFAULT_CORRUPT_GRACE_MS);
    }

    #[allow(dead_code)]
    pub fn set_presence_ttl(&mut self, ttl: Duration) {
        self.presence_ttl_ms = ttl.as_millis().clamp(1, u64::MAX as u128) as u64;
    }

    /// Attempts to acquire (or renew if already owned) an expiring lock on node `id`.
    /// Recovers expired or aged corrupt locks safely. Returns `true` while disabled (solo mode).
    pub fn acquire(&mut self, id: Id) -> bool {
        if !self.enabled {
            return true;
        }
        let key = node_key(id);
        let guard_path = self.lock_guard_path(&key);
        let Ok(_guard) = acquire_guard(&guard_path, &self.client_id, self.guard_stale_ms) else {
            return false;
        };

        let lock_path = self.lock_path(&key);
        let now = now_ms();
        let new_expires = now.saturating_add(self.lock_ttl_ms);

        let token = match read_lock_file(&lock_path) {
            LockRead::Valid(existing) => {
                if existing.owner == self.client_id {
                    if existing.expires_at_ms > now {
                        existing.token
                    } else {
                        next_nonce()
                    }
                } else if existing.expires_at_ms > now {
                    self.held_locks.remove(&id);
                    return false;
                } else {
                    // Expired lock held by another client: recover it.
                    next_nonce()
                }
            }
            LockRead::NotFound => next_nonce(),
            LockRead::Corrupt => {
                let recoverable = file_age_ms(&lock_path, now)
                    .is_some_and(|age| age >= self.corrupt_grace_ms);
                if !recoverable {
                    return false;
                }
                next_nonce()
            }
            LockRead::Io => return false,
        };

        let rec = LockRecord {
            ephemeral: true,
            id,
            owner: self.client_id.clone(),
            pid: std::process::id(),
            token,
            acquired_at_ms: now,
            expires_at_ms: new_expires,
        };
        let Ok(bytes) = serde_json::to_vec(&rec) else {
            return false;
        };
        if atomic_write(&lock_path, &bytes).is_err() {
            return false;
        }
        self.held_locks.insert(
            id,
            HeldLock {
                token,
                expires_at_ms: new_expires,
                last_renewed_ms: now,
            },
        );
        true
    }

    /// Releases a lock on node `id` if currently owned by this client.
    pub fn release(&mut self, id: Id) {
        if !self.enabled {
            return;
        }
        let held = self.held_locks.remove(&id);
        let key = node_key(id);
        let guard_path = self.lock_guard_path(&key);
        let Ok(_guard) = acquire_guard(&guard_path, &self.client_id, self.guard_stale_ms) else {
            return;
        };
        let lock_path = self.lock_path(&key);
        if let LockRead::Valid(existing) = read_lock_file(&lock_path) {
            if existing.owner == self.client_id && held.is_none_or(|h| existing.token == h.token) {
                let _ = fs::remove_file(&lock_path);
            }
        }
    }

    /// Updates this client's cursor presence, renews active locks as needed, reaps aged stale
    /// files, and returns active cursors of all other clients as `(client_id, x, y)`.
    pub fn tick(&mut self, x: f64, y: f64) -> Vec<(String, f64, f64)> {
        if !self.enabled {
            return Vec::new();
        }
        let now = now_ms();
        self.update_own_presence(x, y, now);
        self.renew_held_locks(now);

        if now.saturating_sub(self.last_reap_ms) >= self.lock_ttl_ms {
            self.reap_stale_locks(now);
            self.last_reap_ms = now;
        }

        self.read_other_cursors(now)
    }

    /// Writes or updates the `"agent"` cursor presence in the shared session directory.
    /// No-op while disabled.
    pub fn agent_cursor(&mut self, x: f64, y: f64) {
        if !self.enabled || !x.is_finite() || !y.is_finite() {
            return;
        }
        let now = now_ms();
        let _ = self.write_presence_for(AGENT_CLIENT_ID, x, y, now);
    }

    /// Publishes a validated scene snapshot atomically to cooperating clients.
    /// Preserves any existing nodes currently locked by other active clients.
    pub fn publish(&mut self, scene: &Scene) -> Result<(), String> {
        if !self.enabled {
            return Ok(());
        }
        scene.validate()?;

        let _guard = acquire_guard(&self.scene_guard_path(), &self.client_id, self.guard_stale_ms)?;
        let now = now_ms();
        let disk = self.read_scene_snapshot();

        let mut merged = if let (Some(existing),Some(base))=(&disk,&self.baseline)
            && (existing.revision!=self.last_seen_revision || existing.nonce!=self.last_seen_nonce) {
            crate::reconcile::merge(base,scene,&existing.scene)?
        } else { scene.clone() };
        let mut preserved_other_lock = !crate::reconcile::same(&merged,scene);

        if let Some(ref existing) = disk {
            let other_locks = self.active_other_locks(now);
            for (locked_id, _) in other_locks {
                if existing.scene.nodes.contains_key(locked_id)&&!merged.nodes.contains_key(locked_id){
                    self.pending_resync=true;
                    return Err("Another participant is editing a deleted layer".into());
                }
                if let (Some(dst), Some(src)) = (
                    merged.nodes.get_mut(locked_id),
                    existing.scene.nodes.get(locked_id),
                ) {
                    if !node_eq(dst, src) {
                        *dst = src.clone();
                        preserved_other_lock = true;
                    }
                }
            }
        }

        merged.validate()?;

        let next_revision = disk.as_ref().map_or(1, |s| s.revision.saturating_add(1));
        let nonce = next_nonce();
        let snapshot = SceneSnapshot {
            ephemeral: true,
            revision: next_revision,
            nonce,
            publisher: self.client_id.clone(),
            updated_at_ms: now,
            scene: merged,
        };

        let bytes = serde_json::to_vec(&snapshot).map_err(|e| format!("serialize scene: {e}"))?;
        atomic_write(&self.scene_path(), &bytes)?;

        self.baseline=Some(snapshot.scene);
        if preserved_other_lock {
            self.pending_resync = true;
        } else {
            self.last_seen_revision = next_revision;
            self.last_seen_nonce = nonce;
            self.pending_resync = false;
        }
        Ok(())
    }

    /// Returns the latest validated scene published by another client (or a merged resync
    /// snapshot if another client's locked node was preserved during our own publish).
    pub fn receive(&mut self) -> Option<Scene> {
        if !self.enabled {
            return None;
        }
        let snapshot = self.read_scene_snapshot()?;
        if snapshot.scene.validate().is_err() {
            return None;
        }

        let is_newer = snapshot.revision > self.last_seen_revision
            || (snapshot.revision == self.last_seen_revision
                && snapshot.nonce != self.last_seen_nonce);

        if self.pending_resync || is_newer {self.baseline=Some(snapshot.scene.clone());}
        if self.pending_resync {
            self.last_seen_revision = snapshot.revision;
            self.last_seen_nonce = snapshot.nonce;
            self.pending_resync = false;
            return Some(snapshot.scene);
        }

        if !is_newer {
            return None;
        }

        self.last_seen_revision = snapshot.revision;
        self.last_seen_nonce = snapshot.nonce;

        if snapshot.publisher == self.client_id {
            return None;
        }
        Some(snapshot.scene)
    }

    /// Returns the current active owner of node `id`, if locked and unexpired.
    #[allow(dead_code)]
    pub fn lock_owner(&self, id: Id) -> Option<String> {
        if !self.enabled {
            return None;
        }
        let now = now_ms();
        match read_lock_file(&self.lock_path(&node_key(id))) {
            LockRead::Valid(rec) if rec.expires_at_ms > now => Some(rec.owner),
            _ => None,
        }
    }

    /// Returns all active `(Id, owner)` locks currently held by other clients.
    #[allow(dead_code)]
    pub fn locked_by_others(&self) -> Vec<(Id, String)> {
        if !self.enabled {
            return Vec::new();
        }
        self.active_other_locks(now_ms())
    }

    // -------------------------------------------------------------------------
    // Internal helpers
    // -------------------------------------------------------------------------

    fn presence_dir(&self) -> PathBuf {
        self.session_dir.join(PRESENCE_DIR_NAME)
    }

    fn locks_dir(&self) -> PathBuf {
        self.session_dir.join(LOCKS_DIR_NAME)
    }

    fn presence_path(&self, client_id: &str) -> PathBuf {
        self.presence_dir().join(client_file_name(client_id))
    }

    fn lock_path(&self, key: &str) -> PathBuf {
        self.locks_dir().join(format!("{key}.lock.json"))
    }

    fn lock_guard_path(&self, key: &str) -> PathBuf {
        self.locks_dir().join(format!("{key}.guard"))
    }

    fn scene_path(&self) -> PathBuf {
        self.session_dir.join(SCENE_FILE_NAME)
    }

    fn scene_guard_path(&self) -> PathBuf {
        self.session_dir.join(SCENE_GUARD_NAME)
    }

    fn init_dir(&self) -> Result<(), String> {
        fs::create_dir_all(self.presence_dir())
            .map_err(|e| format!("create presence dir: {e}"))?;
        fs::create_dir_all(self.locks_dir()).map_err(|e| format!("create locks dir: {e}"))?;

        let gitignore = self.session_dir.join(".gitignore");
        if !gitignore.exists() {
            atomic_write(&gitignore, b"*\n")?;
        }
        let cache_tag = self.session_dir.join("CACHEDIR.TAG");
        if !cache_tag.exists() {
            atomic_write(&cache_tag, CACHEDIR_TAG_CONTENT.as_bytes())?;
        }
        Ok(())
    }

    fn write_presence_for(&self, client_id: &str, x: f64, y: f64, now: u64) -> Result<(), String> {
        let rec = PresenceRecord {
            ephemeral: true,
            client_id: client_id.to_string(),
            pid: std::process::id(),
            x,
            y,
            updated_at_ms: now,
            expires_at_ms: now.saturating_add(self.presence_ttl_ms),
        };
        let bytes = serde_json::to_vec(&rec).map_err(|e| format!("serialize presence: {e}"))?;
        atomic_write(&self.presence_path(client_id), &bytes)
    }

    fn update_own_presence(&mut self, x: f64, y: f64, now: u64) {
        let coords = if x.is_finite() && y.is_finite() {
            (x, y)
        } else {
            self.last_cursor.unwrap_or((0.0, 0.0))
        };

        let moved = match self.last_cursor {
            Some((px, py)) => px.to_bits() != coords.0.to_bits() || py.to_bits() != coords.1.to_bits(),
            None => true,
        };
        let heartbeat_ms = (self.presence_ttl_ms / 3).clamp(1, 1_000);
        let heartbeat_due = now.saturating_sub(self.last_presence_write_ms) >= heartbeat_ms;

        if (moved || heartbeat_due)
            && self
                .write_presence_for(&self.client_id, coords.0, coords.1, now)
                .is_ok()
        {
            self.last_cursor = Some(coords);
            self.last_presence_write_ms = now;
        }
    }

    fn read_other_cursors(&self, now: u64) -> Vec<(String, f64, f64)> {
        let Ok(entries) = fs::read_dir(self.presence_dir()) else {
            return Vec::new();
        };
        let mut cursors = Vec::new();
        let reap_grace = self.presence_ttl_ms.max(self.corrupt_grace_ms);

        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with(".tmp-") || !name.ends_with(".json") {
                continue;
            }
            match read_bytes_retry(&path) {
                Ok(bytes) => match serde_json::from_slice::<PresenceRecord>(&bytes) {
                    Ok(rec) => {
                        if rec.client_id == self.client_id {
                            continue;
                        }
                        if rec.expires_at_ms > now && rec.x.is_finite() && rec.y.is_finite() {
                            cursors.push((rec.client_id, rec.x, rec.y));
                        } else if now >= rec.expires_at_ms.saturating_add(self.presence_ttl_ms) {
                            let _ = fs::remove_file(&path);
                        }
                    }
                    Err(_) => {
                        if file_age_ms(&path, now).is_some_and(|age| age >= reap_grace) {
                            let _ = fs::remove_file(&path);
                        }
                    }
                },
                Err(_) => {}
            }
        }
        cursors.sort_by(|a, b| a.0.cmp(&b.0));
        cursors
    }

    fn renew_held_locks(&mut self, now: u64) {
        if self.held_locks.is_empty() {
            return;
        }
        let renew_interval = (self.lock_ttl_ms / 3).max(1);
        let due: Vec<(Id, HeldLock)> = self
            .held_locks
            .iter()
            .filter(|(_, h)| {
                now.saturating_sub(h.last_renewed_ms) >= renew_interval || now >= h.expires_at_ms
            })
            .map(|(&id, &h)| (id, h))
            .collect();

        for (id, held) in due {
            let key = node_key(id);
            let guard_path = self.lock_guard_path(&key);
            let Ok(_guard) = acquire_guard(&guard_path, &self.client_id, self.guard_stale_ms)
            else {
                continue;
            };
            let lock_path = self.lock_path(&key);
            match read_lock_file(&lock_path) {
                LockRead::Valid(mut rec)
                    if rec.owner == self.client_id
                        && rec.token == held.token
                        && rec.expires_at_ms > now =>
                {
                    let new_expires = now.saturating_add(self.lock_ttl_ms);
                    rec.expires_at_ms = new_expires;
                    if let Ok(bytes) = serde_json::to_vec(&rec) {
                        if atomic_write(&lock_path, &bytes).is_ok() {
                            self.held_locks.insert(
                                id,
                                HeldLock {
                                    token: rec.token,
                                    expires_at_ms: new_expires,
                                    last_renewed_ms: now,
                                },
                            );
                        }
                    }
                }
                _ => {
                    self.held_locks.remove(&id);
                }
            }
        }
    }

    fn reap_stale_locks(&self, now: u64) {
        let Ok(entries) = fs::read_dir(self.locks_dir()) else {
            return;
        };
        let corrupt_reap = self.lock_ttl_ms.max(self.corrupt_grace_ms);

        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(key) = name.strip_suffix(".lock.json") else {
                continue;
            };
            let should_reap = match read_lock_file(&path) {
                LockRead::Valid(rec) => now >= rec.expires_at_ms.saturating_add(self.lock_ttl_ms),
                LockRead::Corrupt => file_age_ms(&path, now).is_some_and(|age| age >= corrupt_reap),
                LockRead::NotFound | LockRead::Io => false,
            };
            if !should_reap {
                continue;
            }
            let guard_path = self.lock_guard_path(key);
            if let Ok(_guard) = acquire_guard(&guard_path, &self.client_id, self.guard_stale_ms) {
                let still_stale = match read_lock_file(&path) {
                    LockRead::Valid(rec) => rec.expires_at_ms <= now,
                    LockRead::Corrupt => {
                        file_age_ms(&path, now).is_some_and(|age| age >= corrupt_reap)
                    }
                    LockRead::NotFound | LockRead::Io => false,
                };
                if still_stale {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }

    fn active_other_locks(&self, now: u64) -> Vec<(Id, String)> {
        let Ok(entries) = fs::read_dir(self.locks_dir()) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !name.ends_with(".lock.json") {
                continue;
            }
            if let LockRead::Valid(rec) = read_lock_file(&path) {
                if rec.owner != self.client_id && rec.expires_at_ms > now {
                    out.push((rec.id, rec.owner));
                }
            }
        }
        out
    }

    fn read_scene_snapshot(&self) -> Option<SceneSnapshot> {
        let bytes = read_bytes_retry(&self.scene_path()).ok()?;
        serde_json::from_slice::<SceneSnapshot>(&bytes).ok()
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if self.enabled {
            self.disable();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let path = std::env::temp_dir().join(format!(
                "atomic-session-{label}-{}-{}",
                std::process::id(),
                next_nonce()
            ));
            fs::create_dir_all(&path).expect("create temp project dir");
            Self { path }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn sample_scene() -> (Scene, Id, Id) {
        let mut scene = Scene::default();
        let a = scene.add(Node::new("Rect", 10.0, 20.0));
        let b = scene.add(Node::new("Circle", 100.0, 120.0));
        (scene, a, b)
    }

    #[test]
    fn no_io_until_enabled() {
        let dir = TempDir::new("no-io");
        let (scene, id_a, _) = sample_scene();

        {
            let mut s = Session::new(&dir.path);
            assert!(!s.is_enabled());
            assert!(!s.session_dir().exists());
            assert!(s.acquire(id_a));
            s.release(id_a);
            assert!(s.tick(10.0, 20.0).is_empty());
            s.agent_cursor(50.0, 60.0);
            assert!(s.publish(&scene).is_ok());
            assert!(s.receive().is_none());
            assert!(s.lock_owner(id_a).is_none());
            assert!(!s.session_dir().exists());
        }

        assert!(!dir.path.join(SESSION_DIR_NAME).exists());
    }

    #[test]
    fn marks_files_ephemeral_on_enable() {
        let dir = TempDir::new("ephemeral");
        let (scene, id_a, _) = sample_scene();

        let mut s = Session::with_client_id(&dir.path, "human");
        s.enable().expect("enable session");
        assert!(s.acquire(id_a));
        let _ = s.tick(12.0, 34.0);
        s.publish(&scene).expect("publish scene");

        let gitignore = fs::read_to_string(s.session_dir().join(".gitignore")).unwrap();
        assert_eq!(gitignore, "*\n");

        let tag = fs::read_to_string(s.session_dir().join("CACHEDIR.TAG")).unwrap();
        assert!(tag.starts_with("Signature: 8a477f597d28d172789f06886806bc55"));

        let scene_json = fs::read_to_string(s.scene_path()).unwrap();
        assert!(scene_json.contains("\"ephemeral\":true"));

        let lock_json = fs::read_to_string(s.lock_path(&node_key(id_a))).unwrap();
        assert!(lock_json.contains("\"ephemeral\":true"));

        let pres_json = fs::read_to_string(s.presence_path("human")).unwrap();
        assert!(pres_json.contains("\"ephemeral\":true"));
    }

    #[test]
    fn presence_agent_cursor_and_expiry() {
        let dir = TempDir::new("presence");

        let mut human = Session::with_client_id(&dir.path, "human-1");
        let mut peer = Session::with_client_id(&dir.path, "human-2");
        human.set_presence_ttl(Duration::from_millis(150));
        peer.set_presence_ttl(Duration::from_millis(150));
        human.enable().unwrap();
        peer.enable().unwrap();

        assert!(human.tick(10.0, 20.0).is_empty());
        assert_eq!(peer.tick(30.0, 40.0), vec![("human-1".into(), 10.0, 20.0)]);

        human.agent_cursor(77.5, 88.5);
        let cursors = human.tick(15.0, 25.0);
        assert_eq!(
            cursors,
            vec![
                ("agent".into(), 77.5, 88.5),
                ("human-2".into(), 30.0, 40.0),
            ]
        );

        // Wait past presence TTL; peer and agent cursors expire.
        thread::sleep(Duration::from_millis(220));
        assert!(human.tick(15.0, 25.0).is_empty());
    }

    #[test]
    fn lock_exclusivity_renewal_and_safe_release() {
        let dir = TempDir::new("locks");
        let (_, id_a, _) = sample_scene();

        let mut a = Session::with_client_id(&dir.path, "client-a");
        let mut b = Session::with_client_id(&dir.path, "client-b");
        a.set_lock_ttl(Duration::from_millis(1500));
        b.set_lock_ttl(Duration::from_millis(1500));
        a.enable().unwrap();
        b.enable().unwrap();

        assert!(a.acquire(id_a));
        assert!(!b.acquire(id_a));
        assert_eq!(b.lock_owner(id_a).as_deref(), Some("client-a"));

        // Keep renewing via tick past original TTL. Wide margins: shared CI runners can pause
        // a test for hundreds of milliseconds.
        for _ in 0..4 {
            thread::sleep(Duration::from_millis(450));
            let _ = a.tick(1.0, 2.0);
        }
        assert!(!b.acquire(id_a), "renewed lock must stay held");

        // Release transfers availability; duplicate release by a cannot delete b's lock.
        a.release(id_a);
        assert!(b.acquire(id_a));
        a.release(id_a);
        assert_eq!(a.lock_owner(id_a).as_deref(), Some("client-b"));
    }

    #[test]
    fn stale_and_corrupt_lock_recovery() {
        let dir = TempDir::new("stale-lock");
        let (_, id_a, id_b) = sample_scene();

        let mut a = Session::with_client_id(&dir.path, "crashed-a");
        let mut b = Session::with_client_id(&dir.path, "live-b");
        a.set_lock_ttl(Duration::from_millis(100));
        b.set_lock_ttl(Duration::from_millis(100));
        a.enable().unwrap();
        b.enable().unwrap();

        assert!(a.acquire(id_a));
        assert!(!b.acquire(id_a));

        // Let a's lock expire without ticking.
        thread::sleep(Duration::from_millis(160));
        assert!(b.acquire(id_a), "expired lock should be recovered");
        assert_eq!(a.lock_owner(id_a).as_deref(), Some("live-b"));

        // Write a corrupt aged lock file for id_b and verify recovery.
        let corrupt_path = b.lock_path(&node_key(id_b));
        {
            let mut f = OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&corrupt_path)
                .unwrap();
            f.write_all(b"{corrupt json").unwrap();
            f.flush().unwrap();
            let old_time = SystemTime::now() - Duration::from_secs(2);
            f.set_modified(old_time).unwrap();
        }
        assert!(b.acquire(id_b), "aged corrupt lock should be recovered");
        assert_eq!(b.lock_owner(id_b).as_deref(), Some("live-b"));
    }

    #[test]
    fn concurrent_lock_race_has_single_winner() {
        let dir = TempDir::new("race-lock");
        let (_, id_a, _) = sample_scene();
        let threads = 6usize;
        let barrier = Arc::new(Barrier::new(threads));

        let mut handles = Vec::with_capacity(threads);
        for idx in 0..threads {
            let root = dir.path.clone();
            let bar = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let mut s = Session::with_client_id(&root, format!("worker-{idx}"));
                s.set_lock_ttl(Duration::from_secs(2));
                s.enable().unwrap();
                bar.wait();
                let won = s.acquire(id_a);
                bar.wait();
                won
            }));
        }

        let winners: usize = handles
            .into_iter()
            .map(|h| usize::from(h.join().unwrap()))
            .sum();
        assert_eq!(winners, 1, "exactly one client may acquire a contested lock");
    }

    #[test]
    fn publish_receive_and_locked_node_preservation() {
        let dir = TempDir::new("scene-sync");
        let (mut scene_a, id_a, id_b) = sample_scene();

        let mut a = Session::with_client_id(&dir.path, "human");
        let mut b = Session::with_client_id(&dir.path, "agent");
        a.enable().unwrap();
        b.enable().unwrap();

        a.publish(&scene_a).unwrap();
        assert!(a.receive().is_none(), "publisher must not self-echo");

        let mut scene_b = b.receive().expect("peer receives initial scene");
        assert!(b.receive().is_none(), "no duplicate receive");

        // Human locks & edits id_a, publishes.
        assert!(a.acquire(id_a));
        scene_a.nodes[id_a].x = 250.0;
        a.publish(&scene_a).unwrap();

        // Agent (still holding older scene_b) locks & edits id_b, publishes.
        assert!(b.acquire(id_b));
        scene_b.nodes[id_b].y = 333.0;
        b.publish(&scene_b).unwrap();

        // Both clients converge with human's locked id_a preserved and agent's id_b applied.
        let recv_a = a.receive().expect("human receives agent edit");
        assert_eq!(recv_a.nodes[id_a].x, 250.0);
        assert_eq!(recv_a.nodes[id_b].y, 333.0);

        let recv_b = b.receive().expect("agent resyncs with preserved locked node");
        assert_eq!(recv_b.nodes[id_a].x, 250.0);
        assert_eq!(recv_b.nodes[id_b].y, 333.0);
        assert!(b.receive().is_none());
    }

    #[test]
    fn disjoint_unlocked_edits_merge_and_overlap_fails_closed() {
        let dir=TempDir::new("concurrent-edits");
        let (mut left,one,two)=sample_scene();
        let mut a=Session::with_client_id(&dir.path,"left");
        let mut b=Session::with_client_id(&dir.path,"right");
        a.enable().unwrap();b.enable().unwrap();
        a.publish(&left).unwrap();
        let mut right=b.receive().unwrap();
        left.nodes[one].x=224.;
        right.nodes[two].x=126.;
        a.publish(&left).unwrap();
        b.publish(&right).unwrap();
        left=a.receive().unwrap();
        right=b.receive().unwrap();
        assert_eq!(left.nodes[two].x,126.);
        assert_eq!(right.nodes[one].x,224.);
        left.nodes[one].x=332.;
        right.nodes[one].x=445.;
        b.publish(&right).unwrap();
        assert!(a.publish(&left).is_err());
        assert_eq!(a.receive().unwrap().nodes[one].x,445.);
    }
    #[test]
    fn concurrent_publish_is_race_safe() {
        let dir = TempDir::new("race-publish");
        let (base_scene, id_a, _) = sample_scene();
        let threads = 4usize;
        let barrier = Arc::new(Barrier::new(threads));

        let mut handles = Vec::with_capacity(threads);
        for idx in 0..threads {
            let root = dir.path.clone();
            let bar = Arc::clone(&barrier);
            let mut sc = base_scene.clone();
            handles.push(thread::spawn(move || {
                let mut s = Session::with_client_id(&root, format!("pub-{idx}"));
                s.enable().unwrap();
                bar.wait();
                for step in 0..8 {
                    sc.nodes[id_a].x = (idx * 100 + step) as f64;
                    if let Err(err)=s.publish(&sc) {
                        // Retrying a simultaneous write to one layer needs an explicit rebase.
                        assert!(err.contains("Both devices changed"),"{err}");
                        sc=s.receive().expect("conflict must retain the other publisher's copy");
                    }
                }
            }));
        }

        for h in handles {
            h.join().unwrap();
        }

        let mut reader = Session::with_client_id(&dir.path, "reader");
        reader.enable().unwrap();
        let final_scene = reader.receive().expect("final scene readable and valid");
        assert!(final_scene.validate().is_ok());
        assert_eq!(final_scene.nodes.len(), 2);
    }

    #[test]
    fn drop_releases_locks_and_presence() {
        let dir = TempDir::new("drop-cleanup");
        let (_, id_a, _) = sample_scene();

        let mut b = Session::with_client_id(&dir.path, "peer-b");
        b.enable().unwrap();

        {
            let mut a = Session::with_client_id(&dir.path, "peer-a");
            a.enable().unwrap();
            assert!(a.acquire(id_a));
            let _ = a.tick(5.0, 6.0);
            assert_eq!(b.tick(1.0, 2.0), vec![("peer-a".into(), 5.0, 6.0)]);
            assert!(!b.acquire(id_a));
        }

        assert!(b.tick(1.0, 2.0).is_empty(), "dropped client presence removed");
        assert!(b.acquire(id_a), "dropped client lock released immediately");
    }
}
