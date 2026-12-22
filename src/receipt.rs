//! Local export ledger (`.atomic-exports.json`) for an Atomic project.
//!
//! Records structured export receipts beside `atomic.json` while remaining backward compatible
//! with legacy `.atomic-exports.json` files stored as a JSON array of path strings.

use crate::pack::atomic_write;
use crate::scene::Id;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

const LEDGER_FILE_NAME: &str = ".atomic-exports.json";
const LOCK_FILE_NAME: &str = ".atomic-exports.lock";
const LEDGER_VERSION: u32 = 1;

pub const MAX_ENTRIES: usize = 200;
pub const MAX_BYTES: usize = 256 * 1024;

const MAX_REVISION_BYTES: usize = 255;
const MAX_LABEL_BYTES: usize = 512;
const MAX_FORMAT_BYTES: usize = 64;
const MAX_SELECTED_IDS: usize = 4096;

const LOCK_WAIT: Duration = Duration::from_millis(250);
const LOCK_RETRY_STEP: Duration = Duration::from_millis(5);

#[derive(Clone, Debug, PartialEq)]
pub struct Receipt {
    pub path: PathBuf,
    pub revision: Option<String>,
    pub selected: Vec<Id>,
    pub scale: f64,
    pub clear: bool,
    pub mono: bool,
    pub label: String,
    pub format: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct StoredLedger {
    version: u32,
    entries: Vec<StoredReceipt>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct StoredReceipt {
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    selected: Vec<Id>,
    scale: f64,
    #[serde(default)]
    clear: bool,
    #[serde(default)]
    mono: bool,
    #[serde(default)]
    label: String,
    #[serde(default)]
    format: String,
}

struct LedgerLock(File);

impl Drop for LedgerLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Loads all recorded export receipts for `project` (path to `atomic.json`).
///
/// Returns `Ok(Vec::new())` when `.atomic-exports.json` does not exist yet.
/// Returns `Err` if the ledger file is unreadable, oversized, malformed, or contains
/// unsafe paths, invalid revisions, or non-finite scales.
pub fn load(project: &Path) -> Result<Vec<Receipt>, String> {
    let dir = project_dir(project)?;
    let ledger_path = dir.join(LEDGER_FILE_NAME);
    let Some(bytes) = read_ledger_bytes(&ledger_path)? else {
        return Ok(Vec::new());
    };
    parse_ledger(&dir, &bytes)
}

/// Validates and records `receipt` into the project's `.atomic-exports.json` ledger.
///
/// Acquires a short exclusive lock around read + update + atomic write so concurrent
/// windows do not race. Skips inserting exact duplicate entries, caps entry count and
/// total serialized bytes, and never overwrites a corrupted ledger file.
pub fn record(project: &Path, receipt: Receipt) -> Result<Vec<Receipt>, String> {
    let dir = project_dir(project)?;
    let normalized = normalize_receipt(&dir, receipt)?;
    let _lock = acquire_lock(&dir)?;

    let ledger_path = dir.join(LEDGER_FILE_NAME);
    let (mut entries, was_legacy) = match read_ledger_bytes(&ledger_path)? {
        Some(bytes) => parse_ledger_with_kind(&dir, &bytes)?,
        None => (Vec::new(), false),
    };

    if entries.contains(&normalized) {
        if !was_legacy {
            return Ok(entries);
        }
    } else {
        entries.insert(0, normalized);
    }

    if entries.len() > MAX_ENTRIES {
        entries.truncate(MAX_ENTRIES);
    }

    let (stored_bytes, kept) = encode_capped_ledger(&dir, entries)?;
    atomic_write(&ledger_path, &stored_bytes)
        .map_err(|e| format!("Cannot write export ledger: {e}"))?;
    Ok(kept)
}

fn project_dir(project: &Path) -> Result<PathBuf, String> {
    let raw = project
        .to_str()
        .ok_or_else(|| "Project path must be valid UTF-8".to_string())?;
    if raw.is_empty() || raw.contains('\0') {
        return Err("Invalid project path".into());
    }
    let dir = project
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // Entries are loaded as absolute paths, then persisted relative to this one root.
    // A relative project argument must never be prepended on each ledger rewrite.
    Ok(lexical_normalize(
        &std::path::absolute(dir).map_err(|e| e.to_string())?,
    ))
}

fn acquire_lock(dir: &Path) -> Result<LedgerLock, String> {
    fs::create_dir_all(dir).map_err(|e| format!("Cannot prepare project directory: {e}"))?;
    let lock_path = dir.join(LOCK_FILE_NAME);
    let file = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&lock_path)
        .map_err(|e| format!("Cannot open export ledger lock: {e}"))?;

    let deadline = Instant::now() + LOCK_WAIT;
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(LedgerLock(file)),
            Err(TryLockError::WouldBlock) => {
                if Instant::now() >= deadline {
                    return Err("Another window is updating the export ledger. Try again.".into());
                }
                thread::sleep(LOCK_RETRY_STEP);
            }
            Err(TryLockError::Error(e)) => {
                return Err(format!("Cannot lock export ledger: {e}"));
            }
        }
    }
}

fn read_ledger_bytes(path: &Path) -> Result<Option<Vec<u8>>, String> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read export ledger: {e}")),
    };
    if let Ok(meta) = file.metadata()
        && meta.len() > MAX_BYTES as u64
    {
        return Err(format!(
            "Export ledger exceeds maximum size ({MAX_BYTES} bytes)"
        ));
    }
    let mut buf = Vec::new();
    let limit = (MAX_BYTES as u64).saturating_add(1);
    file.take(limit)
        .read_to_end(&mut buf)
        .map_err(|e| format!("Cannot read export ledger: {e}"))?;
    if buf.len() > MAX_BYTES {
        return Err(format!(
            "Export ledger exceeds maximum size ({MAX_BYTES} bytes)"
        ));
    }
    Ok(Some(buf))
}

fn parse_ledger(dir: &Path, bytes: &[u8]) -> Result<Vec<Receipt>, String> {
    Ok(parse_ledger_with_kind(dir, bytes)?.0)
}

fn parse_ledger_with_kind(dir: &Path, bytes: &[u8]) -> Result<(Vec<Receipt>, bool), String> {
    let value: Value =
        serde_json::from_slice(bytes).map_err(|e| format!("Malformed export ledger JSON: {e}"))?;
    match value {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                let raw = item
                    .as_str()
                    .ok_or_else(|| "Malformed legacy export ledger entry".to_string())?;
                let path = decode_path(dir, raw)?;
                let label = legacy_label(&path);
                let format = legacy_format(&path);
                out.push(Receipt {
                    path,
                    revision: None,
                    selected: Vec::new(),
                    scale: 1.0,
                    clear: false,
                    mono: false,
                    label,
                    format,
                });
            }
            Ok((out, true))
        }
        Value::Object(_) => {
            let ledger: StoredLedger = serde_json::from_value(value)
                .map_err(|e| format!("Malformed export ledger: {e}"))?;
            if ledger.version != LEDGER_VERSION {
                return Err(format!(
                    "Unsupported export ledger version: {}",
                    ledger.version
                ));
            }
            let mut out = Vec::with_capacity(ledger.entries.len());
            for entry in ledger.entries {
                out.push(decode_receipt(dir, entry)?);
            }
            Ok((out, false))
        }
        _ => Err("Malformed export ledger: expected JSON array or object".into()),
    }
}

fn encode_capped_ledger(
    dir: &Path,
    mut entries: Vec<Receipt>,
) -> Result<(Vec<u8>, Vec<Receipt>), String> {
    let mut stored: Vec<StoredReceipt> = entries
        .iter()
        .map(|r| encode_receipt(dir, r))
        .collect::<Result<Vec<_>, _>>()?;

    loop {
        let payload = StoredLedger {
            version: LEDGER_VERSION,
            entries: stored.clone(),
        };
        let bytes = serde_json::to_vec_pretty(&payload)
            .map_err(|e| format!("Cannot serialize export ledger: {e}"))?;
        if bytes.len() <= MAX_BYTES {
            return Ok((bytes, entries));
        }
        if entries.len() <= 1 {
            return Err(format!(
                "Export receipt exceeds maximum ledger size ({MAX_BYTES} bytes)"
            ));
        }
        entries.pop();
        stored.pop();
    }
}

fn normalize_receipt(dir: &Path, receipt: Receipt) -> Result<Receipt, String> {
    validate_fields(&receipt)?;
    let (_, runtime_path) = encode_path(dir, &receipt.path)?;
    Ok(Receipt {
        path: runtime_path,
        ..receipt
    })
}

fn encode_receipt(dir: &Path, receipt: &Receipt) -> Result<StoredReceipt, String> {
    validate_fields(receipt)?;
    let (stored_path, _) = encode_path(dir, &receipt.path)?;
    Ok(StoredReceipt {
        path: stored_path,
        revision: receipt.revision.clone(),
        selected: receipt.selected.clone(),
        scale: receipt.scale,
        clear: receipt.clear,
        mono: receipt.mono,
        label: receipt.label.clone(),
        format: receipt.format.clone(),
    })
}

fn decode_receipt(dir: &Path, stored: StoredReceipt) -> Result<Receipt, String> {
    let path = decode_path(dir, &stored.path)?;
    let receipt = Receipt {
        path,
        revision: stored.revision,
        selected: stored.selected,
        scale: stored.scale,
        clear: stored.clear,
        mono: stored.mono,
        label: stored.label,
        format: stored.format,
    };
    validate_fields(&receipt)?;
    Ok(receipt)
}

fn validate_fields(receipt: &Receipt) -> Result<(), String> {
    if !receipt.scale.is_finite() || receipt.scale <= 0.0 {
        return Err("Export scale must be a positive finite number".into());
    }
    if let Some(rev) = &receipt.revision {
        validate_revision(rev)?;
    }
    if receipt.selected.len() > MAX_SELECTED_IDS {
        return Err("Export receipt has too many selected layers".into());
    }
    if receipt.label.len() > MAX_LABEL_BYTES || receipt.label.contains('\0') {
        return Err("Invalid export label".into());
    }
    if receipt.format.len() > MAX_FORMAT_BYTES || receipt.format.contains('\0') {
        return Err("Invalid export format".into());
    }
    Ok(())
}

fn validate_revision(rev: &str) -> Result<(), String> {
    if rev.is_empty() || rev.len() > MAX_REVISION_BYTES {
        return Err("Invalid revision filename".into());
    }
    if !rev.ends_with(".json") || rev.len() <= ".json".len() {
        return Err("Revision must be a .json filename".into());
    }
    if rev.contains('/')
        || rev.contains('\\')
        || rev.contains(':')
        || rev.contains('\0')
        || rev.contains("..")
        || rev.chars().any(char::is_control)
    {
        return Err("Revision must be a single safe .json basename".into());
    }
    let mut components = Path::new(rev).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Ok(()),
        _ => Err("Revision must be a single safe .json basename".into()),
    }
}

fn is_windows_abs(s: &str) -> bool {
    let b = s.as_bytes();
    (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        || s.starts_with(r"\\")
}

fn is_windows_drive_relative(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && !is_windows_abs(s)
}

fn has_traversal_str(s: &str) -> bool {
    s.split(['/', '\\']).any(|seg| seg == "..")
}

fn has_traversal_path(p: &Path) -> bool {
    p.components().any(|c| matches!(c, Component::ParentDir))
        || p.to_str().is_some_and(has_traversal_str)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn join_segments(base: &Path, segments: &[&str]) -> PathBuf {
    let mut out = base.to_path_buf();
    for seg in segments {
        out.push(seg);
    }
    out
}

fn encode_path(dir: &Path, raw: &Path) -> Result<(String, PathBuf), String> {
    let raw_str = raw
        .to_str()
        .ok_or_else(|| "Export path must be valid UTF-8".to_string())?;
    if raw_str.is_empty() || raw_str.contains('\0') {
        return Err("Export path cannot be empty".into());
    }
    if has_traversal_path(raw) || is_windows_drive_relative(raw_str) {
        return Err("Export path cannot traverse parent directories".into());
    }

    if raw.is_absolute() || raw_str.starts_with('/') || is_windows_abs(raw_str) {
        if raw.is_absolute() {
            let abs_dir = lexical_normalize(dir);
            let abs_raw = lexical_normalize(raw);
            if let Ok(rel) = abs_raw.strip_prefix(&abs_dir) {
                let mut segs = Vec::new();
                for c in rel.components() {
                    match c {
                        Component::Normal(os) => {
                            let s = os
                                .to_str()
                                .ok_or_else(|| "Export path must be valid UTF-8".to_string())?;
                            segs.push(s);
                        }
                        Component::CurDir => {}
                        _ => return Err("Invalid relative export path".into()),
                    }
                }
                if segs.is_empty() {
                    return Err("Export path cannot be the project directory".into());
                }
                let portable = segs.join("/");
                let runtime = join_segments(dir, &segs);
                return Ok((portable, runtime));
            }
            if abs_raw.file_name().is_none() {
                return Err("Export path must name a file".into());
            }
            let stored = abs_raw
                .to_str()
                .ok_or_else(|| "Export path must be valid UTF-8".to_string())?
                .to_string();
            return Ok((stored, abs_raw));
        }
        return Ok((raw_str.to_string(), PathBuf::from(raw_str)));
    }

    let mut segs = Vec::new();
    for seg in raw_str.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("Export path cannot traverse parent directories".into());
        }
        segs.push(seg);
    }
    if segs.is_empty() {
        return Err("Export path cannot be empty".into());
    }
    let portable = segs.join("/");
    let runtime = join_segments(dir, &segs);
    Ok((portable, runtime))
}

fn decode_path(dir: &Path, stored: &str) -> Result<PathBuf, String> {
    if stored.is_empty() || stored.contains('\0') {
        return Err("Export path cannot be empty".into());
    }
    if has_traversal_str(stored) || is_windows_drive_relative(stored) {
        return Err("Export path cannot traverse parent directories".into());
    }
    let as_path = Path::new(stored);
    if as_path
        .components()
        .any(|c| matches!(c, Component::ParentDir))
    {
        return Err("Export path cannot traverse parent directories".into());
    }
    if as_path.is_absolute() || stored.starts_with('/') || is_windows_abs(stored) {
        return Ok(as_path.to_path_buf());
    }

    let mut segs = Vec::new();
    for seg in stored.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err("Export path cannot traverse parent directories".into());
        }
        segs.push(seg);
    }
    if segs.is_empty() {
        return Err("Export path cannot be empty".into());
    }
    Ok(join_segments(dir, &segs))
}

fn legacy_label(path: &Path) -> String {
    let raw = path
        .file_stem()
        .or_else(|| path.file_name())
        .and_then(|s| s.to_str())
        .unwrap_or("");
    let mut out = String::new();
    for ch in raw.chars() {
        if ch == '\0' || out.len() + ch.len_utf8() > MAX_LABEL_BYTES {
            break;
        }
        out.push(ch);
    }
    out
}

fn legacy_format(path: &Path) -> String {
    path.extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| s.len() <= MAX_FORMAT_BYTES && !s.contains('\0'))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    struct TempProject {
        root: PathBuf,
        project: PathBuf,
    }

    impl TempProject {
        fn new(tag: &str) -> Self {
            let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let root = std::env::temp_dir()
                .join(format!("atomic-receipt-{tag}-{}-{n}", std::process::id()));
            fs::create_dir_all(&root).unwrap();
            let project = root.join("atomic.json");
            Self { root, project }
        }

        fn ledger(&self) -> PathBuf {
            self.root.join(LEDGER_FILE_NAME)
        }
    }

    impl Drop for TempProject {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.root);
        }
    }

    fn sample_id(idx: u32, version: u32) -> Id {
        serde_json::from_str(&format!(r#"{{"idx":{idx},"version":{version}}}"#)).unwrap()
    }

    fn sample_receipt(path: impl Into<PathBuf>) -> Receipt {
        Receipt {
            path: path.into(),
            revision: Some("1700000000-42-saved.json".into()),
            selected: vec![sample_id(1, 1), sample_id(2, 1)],
            scale: 2.0,
            clear: true,
            mono: false,
            label: "Hero frame".into(),
            format: "png".into(),
        }
    }

    #[test]
    fn roundtrip_portable_relative_and_external_absolute_paths() {
        let tmp = TempProject::new("roundtrip");
        let inside_abs = tmp.root.join("exports").join("hero.png");
        let outside_abs = std::env::temp_dir().join("atomic-receipt-outside-mark.svg");

        let r1 = sample_receipt(&inside_abs);
        let r2 = Receipt {
            path: PathBuf::from("renders/card.webp"),
            revision: None,
            selected: Vec::new(),
            scale: 1.5,
            clear: false,
            mono: true,
            label: "Card".into(),
            format: "webp".into(),
        };
        let r3 = Receipt {
            path: outside_abs.clone(),
            revision: Some("1700000001-42-saved.json".into()),
            selected: vec![sample_id(3, 1)],
            scale: 1.0,
            clear: false,
            mono: false,
            label: "External".into(),
            format: "svg".into(),
        };

        record(&tmp.project, r1.clone()).unwrap();
        record(&tmp.project, r2.clone()).unwrap();
        let after = record(&tmp.project, r3.clone()).unwrap();

        let expected = vec![
            r3.clone(),
            Receipt {
                path: tmp.root.join("renders").join("card.webp"),
                ..r2
            },
            Receipt {
                path: tmp.root.join("exports").join("hero.png"),
                ..r1
            },
        ];
        assert_eq!(after, expected);
        assert_eq!(load(&tmp.project).unwrap(), expected);

        // On disk, inside-project paths use portable forward slashes; outside paths stay absolute.
        let raw: Value = serde_json::from_slice(&fs::read(tmp.ledger()).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["entries"][0]["path"], outside_abs.to_str().unwrap());
        assert_eq!(raw["entries"][1]["path"], "renders/card.webp");
        assert_eq!(raw["entries"][2]["path"], "exports/hero.png");

        // Copying the ledger into a moved project directory resolves relative entries there.
        let moved = TempProject::new("moved");
        fs::copy(tmp.ledger(), moved.ledger()).unwrap();
        let moved_entries = load(&moved.project).unwrap();
        assert_eq!(moved_entries[0].path, outside_abs);
        assert_eq!(
            moved_entries[1].path,
            moved.root.join("renders").join("card.webp")
        );
        assert_eq!(
            moved_entries[2].path,
            moved.root.join("exports").join("hero.png")
        );
    }

    #[test]
    fn migrates_legacy_path_string_array() {
        let tmp = TempProject::new("legacy");
        let inside_abs = tmp.root.join("out").join("mark.svg");
        let outside_abs = std::env::temp_dir().join("atomic-legacy-outside.png");
        let legacy = serde_json::to_vec_pretty(&vec![
            inside_abs.to_str().unwrap(),
            "exports/poster.webp",
            outside_abs.to_str().unwrap(),
        ])
        .unwrap();
        fs::write(tmp.ledger(), &legacy).unwrap();

        let loaded = load(&tmp.project).unwrap();
        assert_eq!(loaded.len(), 3);
        assert_eq!(loaded[0].path, inside_abs);
        assert_eq!(loaded[0].scale, 1.0);
        assert_eq!(loaded[0].revision, None);
        assert_eq!(loaded[0].label, "mark");
        assert_eq!(loaded[0].format, "svg");
        assert_eq!(loaded[1].path, tmp.root.join("exports").join("poster.webp"));
        assert_eq!(loaded[1].format, "webp");
        assert_eq!(loaded[2].path, outside_abs);

        // Recording a new receipt migrates the file to modern v1 while preserving legacy entries.
        let fresh = sample_receipt(tmp.root.join("exports").join("fresh.png"));
        let updated = record(&tmp.project, fresh.clone()).unwrap();
        assert_eq!(updated.len(), 4);
        assert_eq!(updated[0], fresh);
        assert_eq!(updated[1].path, inside_abs);

        let raw: Value = serde_json::from_slice(&fs::read(tmp.ledger()).unwrap()).unwrap();
        assert_eq!(raw["version"], 1);
        assert_eq!(raw["entries"][0]["path"], "exports/fresh.png");
        assert_eq!(raw["entries"][1]["path"], "out/mark.svg");
        assert_eq!(raw["entries"][2]["path"], "exports/poster.webp");
        assert_eq!(raw["entries"][3]["path"], outside_abs.to_str().unwrap());

        // Empty legacy array loads cleanly.
        let empty = TempProject::new("legacy-empty");
        fs::write(empty.ledger(), b"[]").unwrap();
        assert_eq!(load(&empty.project).unwrap(), Vec::<Receipt>::new());
    }

    #[test]
    fn rejects_unsafe_paths_revisions_and_scales() {
        let tmp = TempProject::new("invalid");

        for bad_path in [
            "",
            ".",
            "../escape.png",
            "exports/../../escape.png",
            r"exports\..\escape.png",
            "C:relative.png",
            "bad\0name.png",
        ] {
            let err = record(&tmp.project, sample_receipt(bad_path));
            assert!(err.is_err(), "expected error for path {bad_path:?}");
        }

        // Absolute path containing traversal and project directory itself are rejected.
        assert!(
            record(
                &tmp.project,
                sample_receipt(tmp.root.join("..").join("out.png"))
            )
            .is_err()
        );
        assert!(record(&tmp.project, sample_receipt(&tmp.root)).is_err());

        for bad_rev in [
            "",
            ".json",
            "saved.txt",
            "/abs/saved.json",
            r"C:\abs\saved.json",
            "../saved.json",
            "sub/saved.json",
            r"sub\saved.json",
            ".atomic-history/saved.json",
            "bad..name.json",
            "bad:stream.json",
            "bad\0.json",
        ] {
            let mut r = sample_receipt("exports/ok.png");
            r.revision = Some(bad_rev.into());
            assert!(
                record(&tmp.project, r).is_err(),
                "expected error for revision {bad_rev:?}"
            );
        }

        for bad_scale in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -1.0] {
            let mut r = sample_receipt("exports/ok.png");
            r.scale = bad_scale;
            assert!(
                record(&tmp.project, r).is_err(),
                "expected error for scale {bad_scale:?}"
            );
        }

        assert!(
            !tmp.ledger().exists(),
            "rejected inputs must not create a ledger"
        );
    }

    #[test]
    fn missing_ledger_and_missing_targets_succeed() {
        let tmp = TempProject::new("missing");
        assert_eq!(load(&tmp.project).unwrap(), Vec::<Receipt>::new());

        let r = sample_receipt("nonexistent/folder/ghost.png");
        let saved = record(&tmp.project, r).unwrap();
        assert_eq!(saved.len(), 1);
        assert!(!saved[0].path.exists());
        assert_eq!(load(&tmp.project).unwrap(), saved);
    }

    #[test]
    fn malformed_and_corrupted_ledger_is_never_overwritten() {
        let cases: &[(&str, &[u8])] = &[
            ("truncated", br#"{"version": 1, "entries": [{"#),
            ("wrong-root", b"42"),
            ("bad-version", br#"{"version": 99, "entries": []}"#),
            ("legacy-non-string", br#"["ok.png", 123]"#),
            ("legacy-traversal", br#"["../secret.png"]"#),
            (
                "modern-traversal",
                br#"{"version":1,"entries":[{"path":"../secret.png","scale":1.0}]}"#,
            ),
            (
                "modern-abs-revision",
                br#"{"version":1,"entries":[{"path":"ok.png","revision":"/etc/passwd.json","scale":1.0}]}"#,
            ),
            (
                "modern-bad-scale",
                br#"{"version":1,"entries":[{"path":"ok.png","scale":0.0}]}"#,
            ),
        ];

        for (name, bytes) in cases {
            let tmp = TempProject::new(name);
            fs::write(tmp.ledger(), bytes).unwrap();
            assert!(load(&tmp.project).is_err(), "load must reject {name}");
            assert!(
                record(&tmp.project, sample_receipt("exports/ok.png")).is_err(),
                "record must reject {name}"
            );
            assert_eq!(
                fs::read(tmp.ledger()).unwrap(),
                *bytes,
                "corrupted ledger {name} must never be overwritten"
            );
        }

        // Oversized ledger is rejected and never overwritten.
        let big = TempProject::new("oversized");
        let oversized = vec![b' '; MAX_BYTES + 16];
        fs::write(big.ledger(), &oversized).unwrap();
        assert!(load(&big.project).is_err());
        assert!(record(&big.project, sample_receipt("exports/ok.png")).is_err());
        assert_eq!(fs::read(big.ledger()).unwrap().len(), oversized.len());
    }

    #[test]
    fn skips_duplicate_exact_entries_and_caps_entries_and_bytes() {
        let tmp = TempProject::new("dedup-cap");
        let r_rel = sample_receipt("exports/mark.png");
        let r_abs = Receipt {
            path: tmp.root.join("exports").join("mark.png"),
            ..r_rel.clone()
        };

        let first = record(&tmp.project, r_rel).unwrap();
        let second = record(&tmp.project, r_abs.clone()).unwrap();
        assert_eq!(first, second);
        assert_eq!(second.len(), 1);

        // Different scale is not an exact duplicate.
        let mut r_2x = r_abs;
        r_2x.scale = 3.0;
        let third = record(&tmp.project, r_2x).unwrap();
        assert_eq!(third.len(), 2);

        // Cap entries to MAX_ENTRIES (newest kept).
        let cap_tmp = TempProject::new("cap-entries");
        for i in 0..(MAX_ENTRIES + 5) {
            let mut r = sample_receipt(format!("exports/item-{i}.png"));
            r.label = format!("Item {i}");
            record(&cap_tmp.project, r).unwrap();
        }
        let entries = load(&cap_tmp.project).unwrap();
        assert_eq!(entries.len(), MAX_ENTRIES);
        assert_eq!(entries[0].label, format!("Item {}", MAX_ENTRIES + 4));

        // Cap total serialized bytes to MAX_BYTES.
        let byte_tmp = TempProject::new("cap-bytes");
        let big_selected: Vec<Id> = (1..=600).map(|i| sample_id(i, 1)).collect();
        for i in 0..40 {
            let mut r = sample_receipt(format!("exports/heavy-{i}.png"));
            r.selected = big_selected.clone();
            r.label = format!("Heavy {i}");
            record(&byte_tmp.project, r).unwrap();
        }
        let disk_len = fs::read(byte_tmp.ledger()).unwrap().len();
        assert!(
            disk_len <= MAX_BYTES,
            "ledger size {disk_len} exceeded {MAX_BYTES}"
        );
        let kept = load(&byte_tmp.project).unwrap();
        assert!(!kept.is_empty() && kept.len() < 40);
        assert_eq!(kept[0].label, "Heavy 39");
    }

    #[test]
    fn repeated_relative_project_exports_keep_a_single_prefix() {
        let dir = project_dir(Path::new("out/portable/atomic.json")).unwrap();
        assert!(dir.is_absolute());
        let mut path = PathBuf::from("images/mark.png");
        for _ in 0..5 {
            let (stored, actual) = encode_path(&dir, &path).unwrap();
            assert_eq!(stored, "images/mark.png");
            assert_eq!(actual, dir.join("images/mark.png"));
            path = decode_path(&dir, &stored).unwrap();
        }
    }

    #[test]
    fn lock_contention_returns_error_without_corrupting() {
        let tmp = TempProject::new("lock");
        let initial = sample_receipt("exports/initial.png");
        let stored = record(&tmp.project, initial.clone()).unwrap();

        let lock_file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(tmp.root.join(LOCK_FILE_NAME))
            .unwrap();
        lock_file.try_lock().unwrap();

        let err = record(&tmp.project, sample_receipt("exports/blocked.png")).unwrap_err();
        assert!(err.contains("Another window"), "unexpected error: {err}");
        let _ = lock_file.unlock();
        drop(lock_file);

        assert_eq!(load(&tmp.project).unwrap(), stored);
    }
}
