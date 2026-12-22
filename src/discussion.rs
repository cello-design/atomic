//! Local append-only plain-JSON comment exchange for an Atomic project.
//!
//! Each comment event is stored as an individual pretty-printed JSON file under
//! `<project_dir>/.atomic-comments/<event.id>.json`, sibling to `atomic.json`.
//! Files are authoritative for human and agent edits, but comment text (including
//! `/edit ...` prompts) is treated strictly as inert data—never executed as commands.
//!
//! # Avoiding Disk IO on Warm Frame Updates
//! - Hold one `Log` in memory on the open document/session state. Both [`Log::all`] and
//!   [`Log::resolved`] are O(1), allocation-free, and perform zero disk IO.
//! - Call [`Log::load`] only on document open or explicit refresh—never inside the render
//!   or frame-tick loop.
//! - Local [`Log::post`] and peer-wire [`Log::push`] update the in-memory `Log` directly
//!   and write only the single new `<id>.json` file (no full-log rewrite or directory scan).
//! - To pick up external human/agent file edits without per-frame disk IO, either watch
//!   `.atomic-comments` on a background thread (sending new events over a channel) or
//!   throttle a single directory `metadata().modified()` stat to idle intervals (e.g. 500ms–1s)
//!   and only re-read when the directory mtime changes.

use crate::scene::Id;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const COMMENTS_DIR: &str = ".atomic-comments";

pub(crate) const MAX_FILE_BYTES: usize = 128 * 1024;
pub(crate) const MAX_TARGETS: usize = 2048;
pub(crate) const MAX_TEXT_BYTES: usize = 2048;
pub(crate) const MAX_EVENTS: usize = 512;
pub(crate) const MAX_TOTAL_BYTES: usize = 2 * 1024 * 1024;

const MAX_ID_BYTES: usize = 64;
const MAX_PROJECT_BYTES: usize = 128;
const MAX_AUTHOR_BYTES: usize = 128;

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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Event {
    pub id: String,
    pub project: String,
    pub at: u64,
    pub author: String,
    #[serde(default)]
    pub agent: bool,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub targets: Vec<Id>,
    pub anchor: [f64; 2],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved: Option<bool>,
}

impl Event {
    pub(crate) fn validate(&self) -> Result<(), String> {
        validate_id(&self.id, "event id")?;
        validate_project(&self.project)?;
        validate_author(&self.author)?;

        if !self.anchor[0].is_finite() || !self.anchor[1].is_finite() {
            return Err("Comment anchor coordinates must be finite".into());
        }
        if self.targets.len() > MAX_TARGETS {
            return Err(format!(
                "Comment targets exceed limit ({} > {MAX_TARGETS})",
                self.targets.len()
            ));
        }
        if self.text.len() > MAX_TEXT_BYTES {
            return Err(format!(
                "Comment text exceeds {MAX_TEXT_BYTES} UTF-8 bytes"
            ));
        }
        if self.text.contains('\0') {
            return Err("Comment text must not contain NUL bytes".into());
        }

        match (&self.parent, self.resolved) {
            (None, None) => {
                if self.text.trim().is_empty() {
                    return Err("Root comment text must not be empty".into());
                }
            }
            (Some(parent), None) => {
                validate_id(parent, "parent id")?;
                if parent == &self.id {
                    return Err("Reply comment cannot reference itself as parent".into());
                }
                if self.text.trim().is_empty() {
                    return Err("Reply comment text must not be empty".into());
                }
            }
            (Some(parent), Some(_)) => {
                validate_id(parent, "parent id")?;
                if parent == &self.id {
                    return Err("Resolve/reopen event cannot reference itself as parent".into());
                }
                if !self.text.is_empty() {
                    return Err("Resolve/reopen event text must be empty".into());
                }
            }
            (None, Some(_)) => {
                return Err("Resolve/reopen event requires a parent thread id".into());
            }
        }

        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Log {
    project: Option<String>,
    events: Vec<Event>,
    total_bytes: usize,
    resolutions: HashMap<String, (u64, String, bool)>,
}

impl Log {
    fn with_project(project: &str) -> Self {
        Self {
            project: Some(project.to_string()),
            events: Vec::new(),
            total_bytes: 0,
            resolutions: HashMap::new(),
        }
    }

    /// Loads all comment events for `project` from `<root>/.atomic-comments/`.
    ///
    /// Performs no directory creation or writes when `root` or `.atomic-comments` is absent.
    pub(crate) fn load(root: &Path, project: &str) -> Result<Self, String> {
        validate_project(project)?;
        if !inspect_root(root)? {
            return Ok(Self::with_project(project));
        }

        let dir = root.join(COMMENTS_DIR);
        let dir_meta = match fs::symlink_metadata(&dir) {
            Ok(meta) => meta,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Self::with_project(project)),
            Err(e) => return Err(format!("Cannot inspect comments directory: {e}")),
        };
        if dir_meta.file_type().is_symlink() {
            return Err("Comments directory must not be a symlink".into());
        }
        if !dir_meta.file_type().is_dir() {
            return Err("Comments path must be a directory".into());
        }

        let mut entries = Vec::new();
        for entry in fs::read_dir(&dir).map_err(|e| format!("Cannot read comments directory: {e}"))?
        {
            let entry = entry.map_err(|e| format!("Cannot read comments entry: {e}"))?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)
                .map_err(|e| format!("Cannot inspect comments entry: {e}"))?;
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "Refusing to follow symlink in comments directory: {}",
                    entry.file_name().to_string_lossy()
                ));
            }
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.') {
                continue;
            }
            let Some(stem) = name_str.strip_suffix(".json") else {
                continue;
            };
            if !meta.file_type().is_file() {
                return Err(format!("Comment entry '{name_str}' must be a regular file"));
            }
            validate_id(stem, "filename event id")?;
            entries.push((stem.to_string(), path));
        }

        if entries.len() > MAX_EVENTS {
            return Err(format!(
                "Comments directory exceeds {MAX_EVENTS} events limit"
            ));
        }
        entries.sort_by(|a, b| a.0.cmp(&b.0));

        let mut log = Self::with_project(project);
        let mut seen_ids = HashSet::with_capacity(entries.len());

        for (stem, path) in entries {
            let (event, byte_len) = read_event_file(&path, &stem)?;
            if event.project != project {
                return Err(format!(
                    "Comment event '{}' belongs to project '{}', expected '{project}'",
                    event.id, event.project
                ));
            }
            if !seen_ids.insert(event.id.clone()) {
                return Err(format!("Duplicate comment event id '{}'", event.id));
            }
            if log.total_bytes.saturating_add(byte_len) > MAX_TOTAL_BYTES {
                return Err(format!(
                    "Comments directory exceeds {MAX_TOTAL_BYTES} total bytes limit"
                ));
            }
            log.insert_in_memory(event, byte_len);
        }

        Ok(log)
    }

    /// Returns all events ordered ascending by `(at, id)`.
    pub(crate) fn all(&self) -> &[Event] {
        &self.events
    }

    /// Stores an imported event idempotently without clobbering existing files.
    ///
    /// Returns `Ok(true)` if newly stored, `Ok(false)` if an identical event was already present,
    /// or `Err` on validation failure, project mismatch, capacity limit, or conflicting id.
    pub(crate) fn push(&mut self, root: &Path, event: Event) -> Result<bool, String> {
        let _ = inspect_root(root)?;
        event.validate()?;

        if let Some(expected) = &self.project {
            if &event.project != expected {
                return Err(format!(
                    "Comment event project '{}' does not match log project '{expected}'",
                    event.project
                ));
            }
        }

        if let Some(existing) = self.events.iter().find(|e| e.id == event.id) {
            return if existing == &event {
                Ok(false)
            } else {
                Err(format!(
                    "Refusing to clobber conflicting comment event '{}'",
                    event.id
                ))
            };
        }

        if self.events.len() >= MAX_EVENTS {
            return Err(format!("Project comment log reached {MAX_EVENTS} events cap"));
        }

        let bytes = serde_json::to_vec_pretty(&event)
            .map_err(|e| format!("Cannot serialize comment event: {e}"))?;
        if bytes.len() > MAX_FILE_BYTES {
            return Err(format!(
                "Serialized comment event exceeds {MAX_FILE_BYTES} bytes limit"
            ));
        }
        if self.total_bytes.saturating_add(bytes.len()) > MAX_TOTAL_BYTES {
            return Err(format!(
                "Project comment log would exceed {MAX_TOTAL_BYTES} total bytes cap"
            ));
        }

        let dir = ensure_comments_dir(root)?;
        let path = dir.join(format!("{}.json", event.id));

        if write_file_no_clobber(&dir, &path, &bytes)? {
            self.insert_in_memory(event, bytes.len());
            Ok(true)
        } else {
            let (existing, existing_len) = read_event_file(&path, &event.id)?;
            if existing == event {
                if self.total_bytes.saturating_add(existing_len) > MAX_TOTAL_BYTES {
                    return Err(format!(
                        "Project comment log would exceed {MAX_TOTAL_BYTES} total bytes cap"
                    ));
                }
                self.insert_in_memory(existing, existing_len);
                Ok(false)
            } else {
                Err(format!(
                    "Refusing to clobber existing comment file '{}'",
                    event.id
                ))
            }
        }
    }

    /// Creates a new comment event with a fresh id and current Unix-ms timestamp,
    /// persists it under `<root>/.atomic-comments/<id>.json`, and returns its id.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn post(
        &mut self,
        root: &Path,
        project: &str,
        author: &str,
        agent: bool,
        text: &str,
        targets: &[Id],
        anchor: [f64; 2],
        parent: Option<&str>,
        resolved: Option<bool>,
    ) -> Result<String, String> {
        let id = uuid::Uuid::new_v4().simple().to_string();
        let event = Event {
            id: id.clone(),
            project: project.to_string(),
            at: now_ms().max(self.events.last().map_or(0,|e|e.at.saturating_add(1))),
            author: author.to_string(),
            agent,
            text: text.to_string(),
            targets: targets.to_vec(),
            anchor,
            parent: parent.map(str::to_string),
            resolved,
        };
        self.push(root, event)?;
        Ok(id)
    }

    /// Returns the newest resolution state for thread `id`, defaulting to `false`.
    pub(crate) fn resolved(&self, id: &str) -> bool {
        self.resolutions.get(id).is_some_and(|(_, _, state)| *state)
    }

    fn insert_in_memory(&mut self, event: Event, byte_len: usize) {
        if self.project.is_none() {
            self.project = Some(event.project.clone());
        }
        if let (Some(parent), Some(state)) = (&event.parent, event.resolved) {
            let newer = match self.resolutions.get(parent) {
                Some((cur_at, cur_id, _)) => {
                    (event.at, event.id.as_str()) > (*cur_at, cur_id.as_str())
                }
                None => true,
            };
            if newer {
                self.resolutions
                    .insert(parent.clone(), (event.at, event.id.clone(), state));
            }
        }
        let pos = self
            .events
            .binary_search_by(|e| (e.at, e.id.as_str()).cmp(&(event.at, event.id.as_str())))
            .unwrap_or_else(|i| i);
        self.events.insert(pos, event);
        self.total_bytes = self.total_bytes.saturating_add(byte_len);
    }
}

fn inspect_root(root: &Path) -> Result<bool, String> {
    let raw = root
        .to_str()
        .ok_or_else(|| "Project root path must be valid UTF-8".to_string())?;
    if raw.is_empty() || raw.contains('\0') {
        return Err("Invalid project root path".into());
    }
    match fs::symlink_metadata(root) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err("Project root must not be a symlink".into());
            }
            if !meta.file_type().is_dir() {
                return Err("Project root must be a directory".into());
            }
            Ok(true)
        }
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("Cannot inspect project root: {e}")),
    }
}

fn ensure_comments_dir(root: &Path) -> Result<std::path::PathBuf, String> {
    if !inspect_root(root)? {
        fs::create_dir_all(root).map_err(|e| format!("Cannot create project root: {e}"))?;
        let _ = inspect_root(root)?;
    }
    let dir = root.join(COMMENTS_DIR);
    match fs::symlink_metadata(&dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err("Comments directory must not be a symlink".into());
            }
            if !meta.file_type().is_dir() {
                return Err("Comments path must be a directory".into());
            }
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            fs::create_dir(&dir).or_else(|ce| {
                if ce.kind() == ErrorKind::AlreadyExists {
                    Ok(())
                } else {
                    Err(format!("Cannot create comments directory: {ce}"))
                }
            })?;
            let meta = fs::symlink_metadata(&dir)
                .map_err(|e| format!("Cannot verify comments directory: {e}"))?;
            if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
                return Err("Comments path must be a real directory".into());
            }
        }
        Err(e) => return Err(format!("Cannot inspect comments directory: {e}")),
    }
    Ok(dir)
}

fn read_event_file(path: &Path, expected_id: &str) -> Result<(Event, usize), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("Cannot inspect comment file '{expected_id}': {e}"))?;
    if meta.file_type().is_symlink() {
        return Err(format!("Comment file '{expected_id}' must not be a symlink"));
    }
    if !meta.file_type().is_file() {
        return Err(format!(
            "Comment file '{expected_id}' must be a regular file"
        ));
    }
    if meta.len() > MAX_FILE_BYTES as u64 {
        return Err(format!(
            "Comment file '{expected_id}' exceeds {MAX_FILE_BYTES} bytes limit"
        ));
    }

    let file =
        File::open(path).map_err(|e| format!("Cannot open comment file '{expected_id}': {e}"))?;
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(MAX_FILE_BYTES));
    file.take((MAX_FILE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Cannot read comment file '{expected_id}': {e}"))?;
    if bytes.len() > MAX_FILE_BYTES {
        return Err(format!(
            "Comment file '{expected_id}' exceeds {MAX_FILE_BYTES} bytes limit"
        ));
    }

    let event: Event = serde_json::from_slice(&bytes)
        .map_err(|e| format!("Invalid comment JSON in '{expected_id}': {e}"))?;
    event.validate()?;
    if event.id != expected_id {
        return Err(format!(
            "Comment file '{expected_id}.json' has mismatched event id '{}'",
            event.id
        ));
    }
    Ok((event, bytes.len()))
}

fn write_file_no_clobber(dir: &Path, path: &Path, bytes: &[u8]) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err("Comment event path must not be a symlink".into());
            }
            return Ok(false);
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(e) => return Err(format!("Cannot inspect comment file: {e}")),
    }

    let tmp = dir.join(format!(".tmp-{}-{}.part", std::process::id(), next_nonce()));
    let write_res = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.flush()
    })();
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return Err(format!("Cannot write temporary comment file: {e}"));
    }

    let link_res = fs::hard_link(&tmp, path);
    let _ = fs::remove_file(&tmp);

    match link_res {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
        Err(e) if matches!(e.kind(), ErrorKind::Unsupported | ErrorKind::PermissionDenied) => {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(mut f) => {
                    if let Err(w) = f.write_all(bytes).and_then(|()| f.flush()) {
                        let _ = fs::remove_file(path);
                        return Err(format!("Cannot write comment file: {w}"));
                    }
                    Ok(true)
                }
                Err(ce) if ce.kind() == ErrorKind::AlreadyExists => Ok(false),
                Err(ce) => Err(format!("Cannot create comment file: {ce}")),
            }
        }
        Err(e) => Err(format!("Cannot finalize comment file: {e}")),
    }
}

fn validate_id(id: &str, label: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > MAX_ID_BYTES {
        return Err(format!(
            "Invalid {label}: length must be 1..={MAX_ID_BYTES}"
        ));
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return Err(format!(
            "Invalid {label} '{id}': only ASCII letters, digits, '-' and '_' are allowed"
        ));
    }
    if is_windows_reserved_name(id) {
        return Err(format!("Invalid {label} '{id}': reserved filename"));
    }
    Ok(())
}

fn is_windows_reserved_name(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

fn validate_project(project: &str) -> Result<(), String> {
    if project.trim().is_empty()
        || project.len() > MAX_PROJECT_BYTES
        || project.chars().any(char::is_control)
    {
        return Err("Invalid project id".into());
    }
    Ok(())
}

fn validate_author(author: &str) -> Result<(), String> {
    if author.trim().is_empty()
        || author.len() > MAX_AUTHOR_BYTES
        || author.chars().any(char::is_control)
    {
        return Err("Invalid comment author".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use slotmap::SlotMap;
    use std::path::PathBuf;

    struct TempDir {
        root: PathBuf,
    }

    impl TempDir {
        fn new(tag: &str) -> Self {
            let root = std::env::temp_dir().join(format!(
                "atomic-discussion-{tag}-{}-{}",
                std::process::id(),
                next_nonce()
            ));
            fs::create_dir_all(&root).unwrap();
            Self { root }
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn make_ids(n: usize) -> Vec<Id> {
        let mut sm: SlotMap<Id, ()> = SlotMap::with_key();
        (0..n).map(|_| sm.insert(())).collect()
    }

    fn sample_event(id: &str, project: &str, at: u64, text: &str) -> Event {
        Event {
            id: id.into(),
            project: project.into(),
            at,
            author: "cello".into(),
            agent: false,
            text: text.into(),
            targets: Vec::new(),
            anchor: [12.5, -4.0],
            parent: None,
            resolved: None,
        }
    }

    #[test]
    fn load_absent_dir_does_no_writes() {
        let missing = std::env::temp_dir().join(format!(
            "atomic-discussion-absent-{}-{}",
            std::process::id(),
            next_nonce()
        ));
        let log = Log::load(&missing, "proj-1").unwrap();
        assert!(log.all().is_empty());
        assert!(!missing.exists());

        let tmp = TempDir::new("empty-root");
        let log2 = Log::load(&tmp.root, "proj-1").unwrap();
        assert!(log2.all().is_empty());
        assert!(!tmp.root.join(COMMENTS_DIR).exists());
    }

    #[test]
    fn post_reply_resolve_reopen_and_reload() {
        let tmp = TempDir::new("lifecycle");
        let ids = make_ids(2);
        let mut log = Log::load(&tmp.root, "proj-a").unwrap();

        let root_id = log
            .post(
                &tmp.root,
                "proj-a",
                "cello",
                false,
                "/edit tighten kerning on hero",
                &ids,
                [100.0, 200.0],
                None,
                None,
            )
            .unwrap();
        assert!(!log.resolved(&root_id));

        let reply_id = log
            .post(
                &tmp.root,
                "proj-a",
                "agent",
                true,
                "Adjusted tracking to -0.02em.",
                &[],
                [100.0, 200.0],
                Some(&root_id),
                None,
            )
            .unwrap();
        let resolve_id = log
            .post(
                &tmp.root,
                "proj-a",
                "cello",
                false,
                "",
                &[],
                [100.0, 200.0],
                Some(&root_id),
                Some(true),
            )
            .unwrap();
        assert!(log.resolved(&root_id));

        let reload = Log::load(&tmp.root, "proj-a").unwrap();
        assert_eq!(reload.all(), log.all());
        assert_eq!(reload.all().len(), 3);
        assert!(reload.resolved(&root_id));
        assert!(tmp.root.join(COMMENTS_DIR).join(format!("{reply_id}.json")).is_file());
        assert!(tmp.root.join(COMMENTS_DIR).join(format!("{resolve_id}.json")).is_file());
    }

    #[test]
    fn default_log_adopts_first_project_then_enforces() {
        let tmp = TempDir::new("default-proj");
        let mut log = Log::default();

        // Failed first event must not bind the project.
        let bad = sample_event("bad1", "proj-x", 10, "   ");
        assert!(log.push(&tmp.root, bad).is_err());

        let ev1 = sample_event("ev1", "proj-a", 10, "Looks sharp");
        assert!(log.push(&tmp.root, ev1).unwrap());

        let wrong_proj = sample_event("ev2", "proj-b", 20, "Cross-project");
        assert!(log.push(&tmp.root, wrong_proj).is_err());
        assert_eq!(log.all().len(), 1);
    }

    #[test]
    fn idempotent_push_and_no_clobber() {
        let tmp = TempDir::new("idempotent");
        let mut log = Log::load(&tmp.root, "proj-a").unwrap();
        let ev = sample_event("ev1", "proj-a", 100, "Original");

        assert!(log.push(&tmp.root, ev.clone()).unwrap());
        assert!(!log.push(&tmp.root, ev.clone()).unwrap());

        let mut mutated = ev.clone();
        mutated.text = "Tampered".into();
        assert!(log.push(&tmp.root, mutated.clone()).is_err());

        // Fresh log hitting existing file on disk: identical is Ok(false), different is Err.
        let mut fresh = Log::default();
        assert!(fresh.push(&tmp.root, mutated).is_err());
        assert!(!fresh.push(&tmp.root, ev.clone()).unwrap());
        assert_eq!(fresh.all(), &[ev]);
    }

    #[test]
    fn deterministic_out_of_order_arrival_and_newest_resolution() {
        let tmp_a = TempDir::new("ooo-a");
        let tmp_b = TempDir::new("ooo-b");

        let root = sample_event("root1", "proj-o", 100, "Question?");
        let reply = Event {
            id: "rep1".into(),
            parent: Some("root1".into()),
            at: 200,
            text: "Answer".into(),
            ..root.clone()
        };
        let resolve = Event {
            id: "res1".into(),
            parent: Some("root1".into()),
            at: 300,
            text: String::new(),
            resolved: Some(true),
            ..root.clone()
        };
        let reopen = Event {
            id: "res2".into(),
            parent: Some("root1".into()),
            at: 400,
            text: String::new(),
            resolved: Some(false),
            ..root.clone()
        };

        // Order A: forward
        let mut log_a = Log::default();
        for ev in [&root, &reply, &resolve, &reopen] {
            log_a.push(&tmp_a.root, ev.clone()).unwrap();
        }
        // Order B: reversed (reopen, resolve, reply before root)
        let mut log_b = Log::default();
        for ev in [&reopen, &resolve, &reply, &root] {
            log_b.push(&tmp_b.root, ev.clone()).unwrap();
        }

        assert_eq!(log_a.all(), log_b.all());
        assert!(!log_a.resolved("root1"));
        assert!(!log_b.resolved("root1"));

        // Tie on timestamp breaks deterministically by id ascending.
        let tie_resolve = Event {
            id: "res3".into(),
            parent: Some("root1".into()),
            at: 400,
            text: String::new(),
            resolved: Some(true),
            ..root
        };
        log_a.push(&tmp_a.root, tie_resolve.clone()).unwrap();
        log_b.push(&tmp_b.root, tie_resolve).unwrap();
        assert!(log_a.resolved("root1"));
        assert!(log_b.resolved("root1"));
        assert_eq!(log_a.all(), log_b.all());
    }

    #[test]
    fn validation_deny_unknown_path_injection_and_limits() {
        // Deny unknown fields
        let unknown_json = r#"{
            "id": "e1", "project": "p1", "at": 1, "author": "a",
            "agent": false, "text": "hi", "targets": [], "anchor": [0.0, 0.0],
            "extra": 123
        }"#;
        assert!(serde_json::from_str::<Event>(unknown_json).is_err());

        // Path injection & reserved names
        for bad_id in ["../evil", "a/b", r"a\b", "..", ".", "CON", "nul", "bad id", ""] {
            assert!(sample_event(bad_id, "p1", 1, "ok").validate().is_err());
        }

        // Non-finite anchor
        let mut nan_ev = sample_event("e1", "p1", 1, "ok");
        nan_ev.anchor = [f64::NAN, 0.0];
        assert!(nan_ev.validate().is_err());

        // Text byte cap (2048 UTF-8 bytes)
        let ok_text = "a".repeat(MAX_TEXT_BYTES);
        assert!(sample_event("e1", "p1", 1, &ok_text).validate().is_ok());
        let too_long = "a".repeat(MAX_TEXT_BYTES + 1);
        assert!(sample_event("e1", "p1", 1, &too_long).validate().is_err());

        // Target ids cap (2048)
        let mut ev = sample_event("e1", "p1", 1, "ok");
        ev.targets = make_ids(MAX_TARGETS);
        assert!(ev.validate().is_ok());
        ev.targets.push(make_ids(1)[0]);
        assert!(ev.validate().is_err());

        // Resolve/reopen invariants
        let mut res_no_parent = sample_event("e2", "p1", 1, "");
        res_no_parent.resolved = Some(true);
        assert!(res_no_parent.validate().is_err());

        let mut res_with_text = sample_event("e2", "p1", 1, "not empty");
        res_with_text.parent = Some("e1".into());
        res_with_text.resolved = Some(true);
        assert!(res_with_text.validate().is_err());

        // Self-parent rejected
        let mut self_parent = sample_event("e1", "p1", 1, "loop");
        self_parent.parent = Some("e1".into());
        assert!(self_parent.validate().is_err());
    }

    #[test]
    fn enforces_file_size_event_count_and_total_byte_caps() {
        // Oversized single file (>128 KiB) rejected on load
        let tmp_size = TempDir::new("file-cap");
        let dir = tmp_size.root.join(COMMENTS_DIR);
        fs::create_dir_all(&dir).unwrap();
        let big_pad = " ".repeat(MAX_FILE_BYTES + 16);
        fs::write(dir.join("big.json"), big_pad).unwrap();
        assert!(Log::load(&tmp_size.root, "p1").is_err());

        // Event count cap (512)
        let tmp_count = TempDir::new("count-cap");
        let mut log = Log::load(&tmp_count.root, "p1").unwrap();
        for i in 0..MAX_EVENTS {
            let ev = sample_event(&format!("e{i:04}"), "p1", i as u64, "ok");
            assert!(log.push(&tmp_count.root, ev).unwrap());
        }
        let overflow = sample_event("e_over", "p1", 9999, "too many");
        assert!(log.push(&tmp_count.root, overflow).is_err());
        assert_eq!(log.all().len(), MAX_EVENTS);

        // Total bytes cap (2 MiB) using heavy target lists (~90 KiB each, ~24 events)
        let tmp_bytes = TempDir::new("bytes-cap");
        let mut blog = Log::load(&tmp_bytes.root, "p1").unwrap();
        let heavy_targets = make_ids(1800);
        let mut hit_cap = false;
        for i in 0..40 {
            let mut ev = sample_event(&format!("h{i:02}"), "p1", i as u64, "heavy");
            ev.targets = heavy_targets.clone();
            if blog.push(&tmp_bytes.root, ev).is_err() {
                hit_cap = true;
                break;
            }
        }
        assert!(hit_cap, "expected total bytes cap to trigger");
        assert!(blog.all().len() < 40);
    }

    #[test]
    fn rejects_filename_id_mismatch_and_wrong_project_on_load() {
        let tmp = TempDir::new("mismatch");
        let dir = tmp.root.join(COMMENTS_DIR);
        fs::create_dir_all(&dir).unwrap();

        let ev = sample_event("real_id", "proj-a", 10, "hello");
        fs::write(
            dir.join("spoofed_id.json"),
            serde_json::to_vec_pretty(&ev).unwrap(),
        )
        .unwrap();
        assert!(Log::load(&tmp.root, "proj-a").is_err());

        fs::remove_file(dir.join("spoofed_id.json")).unwrap();
        fs::write(
            dir.join("real_id.json"),
            serde_json::to_vec_pretty(&ev).unwrap(),
        )
        .unwrap();
        assert!(Log::load(&tmp.root, "proj-other").is_err());
        assert_eq!(Log::load(&tmp.root, "proj-a").unwrap().all(), &[ev]);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinks_for_dir_and_files() {
        use std::os::unix::fs::symlink;

        let tmp = TempDir::new("symlink");
        let outside = TempDir::new("symlink-outside");

        // Symlinked .atomic-comments directory
        symlink(&outside.root, tmp.root.join(COMMENTS_DIR)).unwrap();
        assert!(Log::load(&tmp.root, "p1").is_err());
        let mut log = Log::default();
        assert!(log.push(&tmp.root, sample_event("e1", "p1", 1, "hi")).is_err());

        // Real dir with symlinked event file
        fs::remove_file(tmp.root.join(COMMENTS_DIR)).unwrap();
        let dir = tmp.root.join(COMMENTS_DIR);
        fs::create_dir_all(&dir).unwrap();
        let target_file = outside.root.join("real.json");
        let ev = sample_event("e1", "p1", 1, "hi");
        fs::write(&target_file, serde_json::to_vec_pretty(&ev).unwrap()).unwrap();
        symlink(&target_file, dir.join("e1.json")).unwrap();

        assert!(Log::load(&tmp.root, "p1").is_err());
        assert!(log.push(&tmp.root, ev).is_err());
    }
}
