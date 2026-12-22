//! Device-local user preferences and recent `atomic.json` project list.
//!
//! Stored only in the OS per-user application data/config directory:
//! - Windows: `%LOCALAPPDATA%\Atomic\preferences.json`
//! - macOS: `$HOME/Library/Application Support/Atomic/preferences.json`
//! - Linux / Unix: `$XDG_CONFIG_HOME/Atomic/preferences.json` (fallback `$HOME/.config/Atomic/preferences.json`)
//!
//! Never scans or opens project directories automatically.

use crate::pack::atomic_write;
use serde::{Deserialize, Serialize};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};

const MAX_RECENT: usize = 12;
const MAX_PREFS_BYTES: u64 = 64 * 1024;
const MAX_PATH_BYTES: usize = 4096;
const APP_DIR: &str = "Atomic";
const PREFS_FILE: &str = "preferences.json";
const OPEN_REQ_FILE: &str = "open-request.json";
#[cfg(not(test))]
const TELEMETRY_FILE: &str = "telemetry.jsonl";
#[cfg(not(test))]
const NEXT_STEPS_FILE: &str = "next-steps.json";
#[cfg(not(test))]
const MAX_TELEMETRY_BYTES: u64 = 2 * 1024 * 1024;
#[cfg(not(test))]
const MAX_NEXT_STEPS: usize = 24;
const PROJECT_FILE: &str = "atomic.json";

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct QueuedTask {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OpenRequest {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tab: Option<String>,
    /// Thread id to select in the Threads rail.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
    /// Layer/node uid, id or label to select and fit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub node: Option<String>,
    /// Reference/asset file (`<sha>.png`, `assets/<file>`) or Moodboard item id to select.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    #[serde(default)]
    pub proto: bool,
    #[serde(default)]
    pub ts_ms: u64,
}

/// Resolves a project directory, `style.json`, or `atomic.json` to the canonical `<dir>/atomic.json` path.
pub(crate) fn resolve_project_atomic_json(path: &Path) -> PathBuf {
    if path.is_dir() {
        return normalize_lexical(&path.join(PROJECT_FILE));
    }
    if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if name.eq_ignore_ascii_case("style.json") || name.eq_ignore_ascii_case("flow.json") {
            return normalize_lexical(&path.with_file_name(PROJECT_FILE));
        }
        if name.eq_ignore_ascii_case(PROJECT_FILE) {
            return normalize_lexical(path);
        }
    }
    // If path has no extension and looks like a project folder path (even before creation), join atomic.json.
    if path.extension().is_none() {
        return normalize_lexical(&path.join(PROJECT_FILE));
    }
    normalize_lexical(path)
}

fn percent_decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hi = (bytes[i + 1] as char).to_digit(16);
                let lo = (bytes[i + 2] as char).to_digit(16);
                match (hi, lo) {
                    (Some(h), Some(l)) => {
                        out.push(((h << 4) | l) as u8);
                        i += 3;
                    }
                    _ => return Err(format!("Invalid percent-encoding in atomic:// URL: {input}")),
                }
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    if out.contains(&0) {
        return Err("Null byte in atomic:// URL".into());
    }
    String::from_utf8(out).map_err(|_| "Invalid UTF-8 in atomic:// URL".into())
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 16);
    for b in input.bytes() {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/' | b':');
        if safe {
            out.push(b as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

/// Parses `atomic://open?path=...&page=...&frame=...&node=...&thread=...&asset=...&tab=...&proto=1`
/// (or `atomic:///path/to/project`).
pub(crate) fn parse_atomic_url(raw: &str) -> Result<OpenRequest, String> {
    let trimmed = raw.trim();
    let rest = trimmed
        .strip_prefix("atomic://")
        .or_else(|| trimmed.strip_prefix("ATOMIC://"))
        .ok_or_else(|| format!("Not an atomic:// URL: {trimmed}"))?;
    let (head, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut path_str: Option<String> = None;
    let mut page: Option<String> = None;
    let mut frame: Option<String> = None;
    let mut tab: Option<String> = None;
    let mut thread: Option<String> = None;
    let mut node: Option<String> = None;
    let mut asset: Option<String> = None;
    let mut proto = false;

    for pair in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let val = percent_decode(v)?;
        match k {
            "path" | "project" | "file" if !val.is_empty() => path_str = Some(val),
            "page" if !val.is_empty() => page = Some(val),
            "frame" | "select" if !val.is_empty() => frame = Some(val),
            "node" | "layer" if !val.is_empty() => node = Some(val),
            "thread" if !val.is_empty() => thread = Some(val),
            "asset" | "item" if !val.is_empty() => asset = Some(val),
            "tab" | "space" if !val.is_empty() => tab = Some(val),
            "proto" | "prototype" => proto = matches!(val.as_str(), "1" | "true" | "yes"),
            _ => {}
        }
    }

    if path_str.is_none() {
        let h = head.trim_end_matches('/');
        if !h.is_empty() && !h.eq_ignore_ascii_case("open") {
            let decoded = percent_decode(h)?;
            if !decoded.is_empty() {
                path_str = Some(decoded);
            }
        }
    }
    let raw_path = path_str.ok_or_else(|| "atomic:// URL missing ?path=...".to_string())?;
    let cleaned = if cfg!(windows) && raw_path.starts_with('/') && raw_path.as_bytes().get(2) == Some(&b':') {
        &raw_path[1..]
    } else {
        raw_path.as_str()
    };
    // Checked before anything touches the disk: on Windows, only looking at `\\server\share` contacts
    // that server.
    let slashes = cleaned.trim_start().bytes().take_while(|b| matches!(b, b'/' | b'\\')).count();
    if slashes > 1 || crate::encoding::is_unc_or_device_path(Path::new(cleaned)) {
        return Err("Atomic links can't open network folders. Copy the project to this computer first.".into());
    }
    let resolved = resolve_project_atomic_json(Path::new(cleaned));
    Ok(OpenRequest {
        path: resolved,
        page,
        frame,
        tab,
        thread,
        node,
        asset,
        proto,
        ts_ms: crate::encoding::now_ms(),
    })
}

/// Strips a `file://` URL prefix and translates a WSL `/mnt/<drive>/...` path into its
/// Windows form (`C:\\...`). Returns `None` when `raw` needs no Windows translation.
/// Pure string logic so it is testable on every OS.
pub(crate) fn normalize_windows_wsl_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    let url_body = file_url_body(trimmed);
    let body = url_body.as_deref().unwrap_or(trimmed);
    // `file:///C:/dir` leaves `/C:/dir`.
    let body_drive = body.strip_prefix('/').filter(|r| has_drive_prefix(r)).unwrap_or(body);
    if has_drive_prefix(body_drive) {
        return Some(body_drive.replace('/', "\\"));
    }
    if let Some(rest) = body.strip_prefix("/mnt/") {
        let mut chars = rest.chars();
        if let Some(drive) = chars.next()
            && drive.is_ascii_alphabetic()
        {
            let tail = chars.as_str();
            if tail.is_empty() || tail.starts_with('/') {
                let tail = tail.trim_start_matches('/').replace('/', "\\");
                return Some(format!("{}:\\{tail}", drive.to_ascii_uppercase()));
            }
        }
    }
    url_body
}

/// Returns the percent-decoded path of a `file://` URL, or `None` for anything else.
fn file_url_body(raw: &str) -> Option<String> {
    if !raw.get(..7)?.eq_ignore_ascii_case("file://") {
        return None;
    }
    let rest = &raw[7..];
    // `file://localhost/...` is equivalent to `file:///...`.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    Some(percent_decode(rest).unwrap_or_else(|_| rest.to_owned()))
}

fn has_drive_prefix(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'/' || b[2] == b'\\')
}

/// Normalizes a path received at an MCP boundary: strips `file://` and, on Windows, maps
/// WSL `/mnt/<drive>/...` paths to `<DRIVE>:\...` so agents running under WSL can pass
/// their own paths to a Windows Atomic.
pub(crate) fn normalize_platform_path(raw: &str) -> PathBuf {
    PathBuf::from(normalize_platform_str(raw))
}

/// String form of [`normalize_platform_path`].
pub(crate) fn normalize_platform_str(raw: &str) -> String {
    let trimmed = raw.trim();
    if cfg!(windows) {
        return normalize_windows_wsl_path(trimmed).unwrap_or_else(|| trimmed.to_owned());
    }
    file_url_body(trimmed).unwrap_or_else(|| trimmed.to_owned())
}

/// Formats a clickable `atomic://open?path=...` deep link for a project folder or `atomic.json`.
pub(crate) fn format_atomic_url(path: &Path, frame: Option<&str>, tab: Option<&str>) -> String {
    format_atomic_url_with_page(path, None, frame, tab)
}

/// Like [`format_atomic_url`], also carrying `&page=<pageId>` so the link opens that page.
pub(crate) fn format_atomic_url_with_page(
    path: &Path,
    page: Option<&str>,
    frame: Option<&str>,
    tab: Option<&str>,
) -> String {
    format_atomic_deeplink(path, &DeepLink { page, frame, tab, ..DeepLink::default() })
}

/// Optional targets inside a project for an `atomic://open?...` link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct DeepLink<'a> {
    /// Page id or slug (`main` is the default page and is left out).
    pub page: Option<&'a str>,
    pub frame: Option<&'a str>,
    pub thread: Option<&'a str>,
    /// Layer/node uid, id or label.
    pub node: Option<&'a str>,
    /// Reference/asset file or Moodboard item id.
    pub asset: Option<&'a str>,
    /// `design`, `board`, `flows`, `system`, `exports` or `versions`.
    pub tab: Option<&'a str>,
}

/// Formats `atomic://open?path=...` plus every set [`DeepLink`] target, percent-encoded so
/// [`parse_atomic_url`] reads each value back unchanged.
pub(crate) fn format_atomic_deeplink(path: &Path, link: &DeepLink<'_>) -> String {
    let resolved = resolve_project_atomic_json(path);
    let target = resolved.parent().unwrap_or(&resolved);
    let normalized = target.to_string_lossy().replace('\\', "/");
    let mut url = format!("atomic://open?path={}", percent_encode(&normalized));
    let page = link
        .page
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("main"));
    for (key, val) in [
        ("page", page),
        ("frame", link.frame),
        ("thread", link.thread),
        ("node", link.node),
        ("asset", link.asset),
        ("tab", link.tab),
    ] {
        if let Some(v) = val.filter(|s| !s.is_empty()) {
            url.push('&');
            url.push_str(key);
            url.push('=');
            url.push_str(&percent_encode(v));
        }
    }
    url
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentBuildEntry {
    pub path: PathBuf,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub provider: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub summary: String,
    #[serde(default)]
    pub updated_at_ms: u64,
}

fn build_entry(
    path: PathBuf,
    project_id: &str,
    page: Option<&str>,
    provider: &str,
    summary: &str,
    now_ms: u64,
) -> AgentBuildEntry {
    AgentBuildEntry {
        path,
        project_id: project_id.to_owned(),
        page: page.map(str::to_owned),
        provider: if provider.trim().is_empty() {
            "Agent".into()
        } else {
            provider.trim().to_owned()
        },
        summary: summary.chars().take(120).collect(),
        updated_at_ms: now_ms,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectActivity {
    pub provider: String,
    pub page_id: String,
    pub page_name: String,
    pub summary: String,
    #[serde(default)]
    pub changed_count: usize,
    #[serde(default)]
    pub updated_at_ms: u64,
    /// Set once the person has clicked the topbar capsule or opened the edited page, so a
    /// restart doesn't show the same activity again. A new agent edit rewrites the file
    /// without it, which brings the capsule back. `.atomic-session/` never syncs to the Vault.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub acknowledged: bool,
}

pub(crate) fn activity_file_for(root: &Path) -> PathBuf {
    root.join(".atomic-session").join("activity.json")
}

pub(crate) fn write_project_activity(root: &Path, activity: &ProjectActivity) {
    let path = activity_file_for(root);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(activity) {
        let _ = atomic_write(&path, &bytes);
    }
}

pub(crate) fn read_project_activity(root: &Path) -> Option<ProjectActivity> {
    let path = activity_file_for(root);
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 16 * 1024 {
        return None;
    }
    let text = fs::read_to_string(&path).ok()?;
    serde_json::from_str::<ProjectActivity>(&text).ok()
}

/// The activity the topbar capsule should show for this project: the latest one, unless the
/// person already acknowledged it.
pub(crate) fn unseen_project_activity(root: &Path) -> Option<ProjectActivity> {
    read_project_activity(root).filter(|a| !a.acknowledged)
}

/// Durably marks the project's latest agent activity as seen. With `page_id`, only when the
/// activity is about that page. Returns true when it wrote the file.
pub(crate) fn acknowledge_project_activity(root: &Path, page_id: Option<&str>) -> bool {
    let Some(mut act) = read_project_activity(root) else {
        return false;
    };
    if act.acknowledged || page_id.is_some_and(|id| id != act.page_id) {
        return false;
    }
    act.acknowledged = true;
    write_project_activity(root, &act);
    true
}

/// Records an agent/MCP build into `Preferences.agent_recent` without displacing the user's own `recent` list.
/// Skips system temp directories so scratch/smoke tests never clutter Home.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn record_agent_build(
    root: &Path,
    project_id: &str,
    page: Option<&str>,
    provider: &str,
    summary: &str,
) {
    let file = root.join("atomic.json");
    if is_temp_path(&file) || !file.is_file() {
        return;
    }
    let Ok(mut prefs) = Preferences::load() else {
        return;
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    if prefs.note_agent_build(&file, project_id, page, provider, summary, now_ms) {
        let _ = prefs.save();
    }
}

/// Most benchmark/scratch runs kept for the quiet Home drawer.
pub(crate) const MAX_BENCH_RECENT: usize = 12;

/// True for projects that are benchmark runs or scratch work rather than real projects:
/// system temp dirs, a path component named `design-bench`, `scratch` or `scratchpad`, or
/// starting `design-bench-`, `bench-` or `runs-` (any case), any path while `ATOMIC_BENCH=1`,
/// and projects whose `.atomic-session/meta.json` says `"ephemeral": true` or
/// `"kind": "benchmark"`. Takes a project folder or its `atomic.json`.
pub(crate) fn is_benchmark_or_scratch_path(path: &Path) -> bool {
    is_temp_path(path)
        || std::env::var("ATOMIC_BENCH").is_ok_and(|v| v.trim() == "1")
        || has_bench_component(path)
        || has_ephemeral_session_meta(path)
}

/// Lexical-only part of [`is_benchmark_or_scratch_path`]: a benchmark/scratch folder name
/// anywhere in the path. No disk access and no temp-dir or env check, so Home can call it
/// every frame on stored entries.
pub(crate) fn is_bench_named_path(path: &Path) -> bool {
    has_bench_component(path)
}

fn has_bench_component(path: &Path) -> bool {
    path.components().any(|c| {
        let Component::Normal(name) = c else {
            return false;
        };
        let name = name.to_string_lossy().to_ascii_lowercase();
        name == "design-bench"
            || name == "scratch"
            || name == "scratchpad"
            || name.starts_with("design-bench-")
            || name.starts_with("bench-")
            || name.starts_with("runs-")
    })
}

/// Where a project marks itself as a benchmark/scratch run, whatever its folder is called.
pub(crate) fn session_meta_file_for(root: &Path) -> PathBuf {
    root.join(".atomic-session").join("meta.json")
}

fn has_ephemeral_session_meta(path: &Path) -> bool {
    let file = resolve_project_atomic_json(path);
    let Some(root) = file.parent() else {
        return false;
    };
    let meta_path = session_meta_file_for(root);
    let Ok(meta) = fs::symlink_metadata(&meta_path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 16 * 1024 {
        return false;
    }
    let Ok(text) = fs::read_to_string(&meta_path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return false;
    };
    v.get("ephemeral").and_then(serde_json::Value::as_bool) == Some(true)
        || v.get("kind").and_then(serde_json::Value::as_str).is_some_and(|k| k.eq_ignore_ascii_case("benchmark"))
}

/// Marks a project as a benchmark/scratch run so it stays out of Home and the Vault.
pub(crate) fn write_ephemeral_session_meta(root: &Path) -> Result<(), String> {
    let path = session_meta_file_for(root);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("create {}: {e}", parent.display()))?;
    }
    atomic_write(&path, b"{\"ephemeral\": true, \"kind\": \"benchmark\"}\n")
        .map_err(|e| format!("write {}: {e}", path.display()))
}

/// Records an existing project in device-local `preferences.json` Recents (best-effort, atomic).
pub(crate) fn record_recent(path: &Path) {
    record_recent_with_id(path, None);
}

/// Records an existing project + optional `projectId` (for cached Home thumbnails) in `preferences.json`.
/// Skips system temp directories so scratch/MCP smoke projects never clutter Home.
pub(crate) fn record_recent_with_id(path: &Path, project_id: Option<&str>) {
    let file = resolve_project_atomic_json(path);
    // Temp dirs are deleted soon after; never write them, not even to the bench list.
    if is_temp_path(&file) {
        return;
    }
    let Ok(mut prefs) = Preferences::load() else {
        return;
    };
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    if prefs.note_open(&file, project_id, now_ms) {
        let _ = prefs.save();
    }
}

/// Shared O(1) `(len, modified_nanos)` stat key used by Home and external disk sync.
pub(crate) fn file_mtime_key(path: &Path) -> (u64, u128) {
    match fs::metadata(path) {
        Ok(m) => (
            m.len(),
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos()),
        ),
        Err(_) => (0, 0),
    }
}

/// Fast O(1) stat key for `preferences.json` so Home can refresh Recents without scanning projects.
pub(crate) fn prefs_mtime_key() -> (u64, u128) {
    let Ok(path) = preferences_path() else {
        return (0, 0);
    };
    file_mtime_key(&path)
}

/// Lexical path comparison without touching disk (case-insensitive on Windows/macOS).
pub(crate) fn lexical_same_file(a: &Path, b: &Path) -> bool {
    if a == b {
        return true;
    }
    let sa = a.to_string_lossy().replace('\\', "/");
    let sb = b.to_string_lossy().replace('\\', "/");
    if cfg!(windows) || cfg!(target_os = "macos") {
        sa.eq_ignore_ascii_case(&sb)
    } else {
        sa == sb
    }
}

pub(crate) fn recent_id_key(path: &Path) -> String {
    let norm = normalize_lexical(path).to_string_lossy().replace('\\', "/");
    if cfg!(windows) || cfg!(target_os = "macos") {
        norm.to_ascii_lowercase()
    } else {
        norm
    }
}

pub(crate) fn is_safe_project_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Device-local cached thumbnail path (`<app-data>/thumbs/<projectId>.png`) — never scans project folders.
pub(crate) fn thumb_path_for(project_id: &str) -> Option<PathBuf> {
    if !is_safe_project_id(project_id) {
        return None;
    }
    let dir = preferences_path().ok()?.with_file_name("thumbs");
    Some(dir.join(format!("{project_id}.png")))
}

// Only generated thumbnails in the device cache. Never visit project directories.
fn trim_thumbs(dir: &Path, keep: usize, ttl: std::time::Duration) {
    let Some(base) = dir.parent() else { return };
    if dir.file_name() != Some(OsStr::new("thumbs"))
        || crate::encoding::reject_symlink_chain(base, dir).is_err() { return; }
    let Ok(entries) = fs::read_dir(dir) else { return };
    let mut items = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        if p.extension() != Some(OsStr::new("png"))
            || !p.file_stem().and_then(OsStr::to_str).is_some_and(is_safe_project_id)
            || !e.file_type().is_ok_and(|t| t.is_file()) { continue; }
        let Ok(modified) = e.metadata().and_then(|m| m.modified()) else { continue };
        items.push((modified,p));
    }
    items.sort_unstable_by(|a,b| b.0.cmp(&a.0));
    for (rank,(mtime,path)) in items.into_iter().enumerate() {
        if (rank >= keep || mtime.elapsed().is_ok_and(|age| age > ttl))
            && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.modified().ok()==Some(mtime))
            && crate::encoding::reject_symlink_chain(base,&path).is_ok() {
            let _ = fs::remove_file(path);
        }
    }
}

#[test]
fn cache_trim_leaves_project_files_alone() {
    let root = std::env::temp_dir().join(format!("atomic-cache-{}",crate::encoding::history_key()));
    let dir = root.join("thumbs");
    fs::create_dir_all(&dir).unwrap();
    for f in ["one.png","two.png","manual copy.png","atomic.json"] { fs::write(dir.join(f),b"test").unwrap(); }
    fs::write(root.join("project.png"),b"test").unwrap();
    trim_thumbs(&dir,1,std::time::Duration::MAX);
    assert_eq!(fs::read_dir(&dir).unwrap().count(),3);
    trim_thumbs(&dir,0,std::time::Duration::ZERO);
    assert!(dir.join("manual copy.png").exists() && dir.join("atomic.json").exists());
    assert!(root.join("project.png").exists());
    fs::remove_dir_all(root).unwrap();
}

struct ThumbJob {
    out_path: PathBuf,
    scene: crate::scene::Scene,
    pack: crate::pack::StylePack,
}

struct ThumbQueue {
    pending: std::collections::HashMap<String, ThumbJob>,
}

fn thumb_worker() -> &'static std::sync::Arc<(std::sync::Mutex<ThumbQueue>, std::sync::Condvar)> {
    static WORKER: std::sync::OnceLock<
        std::sync::Arc<(std::sync::Mutex<ThumbQueue>, std::sync::Condvar)>,
    > = std::sync::OnceLock::new();
    WORKER.get_or_init(|| {
        let shared = std::sync::Arc::new((
            std::sync::Mutex::new(ThumbQueue {
                pending: std::collections::HashMap::new(),
            }),
            std::sync::Condvar::new(),
        ));
        let worker_shared = std::sync::Arc::clone(&shared);
        let _ = std::thread::Builder::new()
            .name("atomic-home-thumb".into())
            .spawn(move || {
                let (lock, cvar) = &*worker_shared;
                let mut until_trim = 0usize;
                loop {
                    let job = {
                        let mut q = lock
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        while q.pending.is_empty() {
                            q = cvar
                                .wait(q)
                                .unwrap_or_else(|poisoned| poisoned.into_inner());
                        }
                        let key = q.pending.keys().next().cloned().expect("non-empty");
                        q.pending.remove(&key).expect("key exists")
                    };
                    let b = job.scene.export_bounds();
                    let max_dim = b.width().max(b.height()).max(1.0);
                    let scale = (320.0 / max_dim).clamp(0.1, 1.0);
                    if let Ok((bytes, _)) = crate::output::png_bytes_with_fallback(
                        &job.scene,
                        &job.pack,
                        scale,
                        false,
                        true,
                    ) && bytes.len() <= 256 * 1024
                    {
                        if let Some(parent) = job.out_path.parent() {
                            if fs::create_dir_all(parent).is_err() || parent.parent().is_none_or(|base|
                                crate::encoding::reject_symlink_chain(base,parent).is_err()) { continue; }
                            if until_trim == 0 {
                                trim_thumbs(parent,128,std::time::Duration::from_secs(90*86400));
                                until_trim = 32;
                            }
                            until_trim -= 1;
                        }
                        let _ = crate::pack::atomic_write_fast(&job.out_path, &bytes);
                    }
                }
            });
        shared
    })
}

/// Generates and caches a lightweight (~320px) PNG thumbnail for Home on a single persistent
/// coalescing worker thread so rapid commits keep only the latest job per project and reuse
/// thread-local font parsing.
pub(crate) fn save_thumbnail_async(scene: crate::scene::Scene, pack: crate::pack::StylePack) {
    if cfg!(test) || scene.order.is_empty() {
        return;
    }
    let Some(out_path) = thumb_path_for(&scene.project_id) else {
        return;
    };
    let project_id = scene.project_id.clone();
    let shared = thumb_worker();
    let (lock, cvar) = &**shared;
    if let Ok(mut q) = lock.lock() {
        if q.pending.len() >= 8 && !q.pending.contains_key(&project_id) { return; }
        q.pending.insert(project_id, ThumbJob { out_path, scene, pack });
        cvar.notify_one();
    }
}

/// Appends one anonymized local-only diagnostic/failure event to `telemetry.jsonl` when opted in.
/// Strictly a no-op when `enabled == false` (default) or during tests; never leaves the device.
pub(crate) fn log_telemetry(enabled: bool, kind: &str, detail: &str) {
    #[cfg(test)]
    {
        let _ = (enabled, kind, detail);
        return;
    }
    #[cfg(not(test))]
    {
        if !enabled {
            return;
        }
        let Ok(prefs) = preferences_path() else {
            return;
        };
        let path = prefs.with_file_name(TELEMETRY_FILE);
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                return;
            }
            if meta.len() > MAX_TELEMETRY_BYTES {
                let _ = fs::remove_file(&path);
            }
        }
        let entry = serde_json::json!({
            "tsMs": crate::encoding::now_ms(),
            "kind": kind,
            "detail": detail.chars().take(280).collect::<String>(),
        });
        if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(&path) {
            use std::io::Write as _;
            let _ = writeln!(f, "{entry}");
        }
    }
}

/// Loads optional queued tasks dropped by external apps into `next-steps.json`.
/// Strictly O(1) stat when absent; bounded to 64 KB / 24 entries; never follows symlinks.
pub(crate) fn load_queued_tasks() -> Vec<QueuedTask> {
    #[cfg(test)]
    {
        return Vec::new();
    }
    #[cfg(not(test))]
    {
        let Ok(prefs) = preferences_path() else {
            return Vec::new();
        };
        let path = prefs.with_file_name(NEXT_STEPS_FILE);
        let Ok(meta) = fs::symlink_metadata(&path) else {
            return Vec::new();
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > MAX_PREFS_BYTES {
            return Vec::new();
        }
        let Ok(bytes) = fs::read(&path) else {
            return Vec::new();
        };
        let mut items: Vec<QueuedTask> = serde_json::from_slice(&bytes).unwrap_or_default();
        items.retain(|t| !t.id.trim().is_empty() && !t.title.trim().is_empty());
        items.truncate(MAX_NEXT_STEPS);
        items
    }
}

/// Removes one queued task from device-local `next-steps.json` after dismissal or completion.
pub(crate) fn dismiss_queued_task(id: &str) {
    #[cfg(test)]
    {
        let _ = id;
        return;
    }
    #[cfg(not(test))]
    {
        let Ok(prefs) = preferences_path() else {
            return;
        };
        let path = prefs.with_file_name(NEXT_STEPS_FILE);
        let mut items = load_queued_tasks();
        let before = items.len();
        items.retain(|t| t.id != id);
        if items.len() != before
            && let Ok(bytes) = serde_json::to_vec_pretty(&items)
        {
            let _ = atomic_write(&path, &bytes);
        }
    }
}

fn open_request_path() -> Result<PathBuf, String> {
    Ok(preferences_path()?.with_file_name(OPEN_REQ_FILE))
}

pub(crate) fn write_open_request(req: &OpenRequest) -> Result<PathBuf, String> {
    let path = open_request_path()?;
    let bytes = serde_json::to_vec_pretty(req)
        .map_err(|e| format!("failed to encode open request: {e}"))?;
    atomic_write(&path, &bytes)
        .map_err(|e| format!("failed to write open request {}: {e}", path.display()))?;
    Ok(path)
}

/// Consumes a pending `open-request.json` drop if present (O(1) single stat when absent).
pub(crate) fn take_open_request() -> Option<OpenRequest> {
    let path = open_request_path().ok()?;
    let meta = fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_PREFS_BYTES {
        let _ = fs::remove_file(&path);
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    let _ = fs::remove_file(&path);
    serde_json::from_slice::<OpenRequest>(&bytes).ok()
}

/// Drops `open-request.json` and waits briefly for an already-running Atomic window to consume it.
/// Returns `true` if a live window picked it up; cleans up and returns `false` otherwise.
pub(crate) fn try_handoff_to_running_window(req: &OpenRequest) -> bool {
    let Ok(path) = write_open_request(req) else {
        return false;
    };
    for _ in 0..24 {
        std::thread::sleep(std::time::Duration::from_millis(25));
        if !path.exists() {
            return true;
        }
    }
    let _ = fs::remove_file(&path);
    false
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum PreviewBrowser {
    #[default]
    SystemDefault,
    Chrome,
    Edge,
    Safari,
    Arc,
    Firefox,
    Custom { path: PathBuf },
}

impl PreviewBrowser {
    pub(crate) fn is_default(&self) -> bool {
        matches!(self, Self::SystemDefault)
    }
}

/// 3-mode Decision compute preference (zero secrets are ever stored in `preferences.json`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DecisionComputeMode {
    #[default]
    ByoKey,
    Hosted,
    Off,
}

impl DecisionComputeMode {
    pub fn is_default(&self) -> bool {
        matches!(self, Self::ByoKey)
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::ByoKey => "BYO Key",
            Self::Hosted => "Hosted Pass",
            Self::Off => "Off (SOTA only)",
        }
    }
}

const MAX_HOSTED_ENDPOINT_BYTES: usize = 256;

fn is_false(v: &bool) -> bool {
    !*v
}

/// Validates an optional hosted Decision endpoint URL: public `https://`, `<= 256` bytes, no whitespace/NUL/userinfo/private IPs.
pub(crate) fn is_valid_hosted_decision_endpoint(endpoint: &str) -> bool {
    endpoint.len() <= MAX_HOSTED_ENDPOINT_BYTES
        && crate::encoding::validate_public_https_url(endpoint).is_ok()
}

/// Persistent per-project Home lifecycle state (`active`, `snoozed`, `settled`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ProjectLifecycle {
    Active,
    Snoozed { until_unix_secs: u64 },
    Settled,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Preferences {
    pub recent: Vec<PathBuf>,
    /// Optional normalized path -> projectId map for instant cached Home thumbnails without disk scans.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub recent_days: std::collections::BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub recent_ids: std::collections::BTreeMap<String, String>,
    /// Projects recently created or updated by external agents/MCP (kept separate from user's own `recent`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agent_recent: Vec<AgentBuildEntry>,
    /// Benchmark runs and scratch projects, newest first, kept out of `recent` and
    /// `agent_recent` and shown only in Home's collapsed "Benchmarks & scratch" drawer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub bench_recent: Vec<AgentBuildEntry>,
    /// Persistent per-project lifecycle state (Snoozed / Settled), keyed by normalized `recent_id_key(path)` or project id.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub project_lifecycles: std::collections::BTreeMap<String, ProjectLifecycle>,
    pub hide_grid: bool,
    pub compact_layers: bool,
    pub hide_hints: bool,
    pub reduce_motion: bool,
    /// Optional device-local hook command invoked when Atomic dispatches an External/Bridge agent
    /// request (never read from project folders; wires into user's own Claude/Codex/Hive runner).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_hook: Option<String>,
    /// Optional device-local image generation hook for `genStack` frames (`ATOMIC_GEN_PROMPT`,
    /// `ATOMIC_GEN_PROVIDER`, `ATOMIC_GEN_OUT_PNG`). Never read from project folders.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_gen_hook: Option<String>,
    /// Optional device-local remote update command used by the Update Machines dialog.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_update_hook: Option<String>,
    /// Opt-in local-only diagnostic & failure log (`telemetry.jsonl`, OFF by default, zero network).
    #[serde(default)]
    pub telemetry_enabled: bool,
    /// Browser used when opening local component and prototype previews.
    #[serde(default, skip_serializing_if = "PreviewBrowser::is_default")]
    pub preview_browser: PreviewBrowser,
    /// Decision compute mode (`byo_key`, `hosted`, `off`). Never stores API keys or bearer tokens.
    #[serde(default, skip_serializing_if = "DecisionComputeMode::is_default")]
    pub decision_mode: DecisionComputeMode,
    /// Optional HTTPS endpoint for Hosted Decision mode (no credentials stored here).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hosted_decision_endpoint: Option<String>,
    /// Home backdrop texture intensity percentage (0..=100; None defaults to 100%).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home_texture_pct: Option<u8>,
    /// When true, Atomic sleeps GPU/shaders and drops heavy render targets when minimized/unfocused.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gaming_sleep_mode: bool,
    /// User opt-in override to keep GPU warm in background.
    #[serde(default, skip_serializing_if = "is_false")]
    pub keep_gpu_active_in_background: bool,
    /// Persists first-launch onboarding completion.
    #[serde(default, skip_serializing_if = "is_false")]
    pub onboarding_done: bool,
    /// Optional user custom skills directory path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_skills_dir: Option<String>,
}

impl Preferences {
    /// Loads preferences from the device-only preferences file.
    ///
    /// Returns defaults when the file does not exist. Returns an error on symlinked,
    /// oversized, unreadable, or corrupt files without modifying the file on disk.
    pub(crate) fn load() -> Result<Self, String> {
        let path = preferences_path()?;
        Self::load_from(&path)
    }

    /// Saves preferences atomically to the device-only preferences file.
    ///
    /// Refuses to follow a symlinked preferences file or overwrite an existing corrupt file.
    pub(crate) fn save(&self) -> Result<(), String> {
        let path = preferences_path()?;
        self.save_to(&path)
    }

    /// Moves an active, existing, absolute `atomic.json` file (not a directory) to the front
    /// of `recent`, deduplicating and trimming the list to 12 entries.
    pub(crate) fn touch(&mut self, file: &Path) {
        if !file.is_absolute() || !is_atomic_json_name(file) {
            return;
        }
        let Ok(meta) = fs::metadata(file) else {
            return;
        };
        if !meta.is_file() {
            return;
        }
        let normalized = normalize_lexical(file);
        if !is_valid_recent_path(&normalized) {
            return;
        }
        let key = canonical_compare_key(&normalized);
        self.recent.retain(|entry| {
            !paths_equal(entry, &normalized, cfg!(windows))
                && !paths_equal(&canonical_compare_key(entry), &key, cfg!(windows))
        });
        self.recent.insert(0, normalized);
        self.recent.truncate(MAX_RECENT);
    }

    /// Records a project the person opened or saved: real work goes to `recent`, a
    /// benchmark/scratch project goes only to `bench_recent`. Returns true when anything changed.
    pub(crate) fn note_open(&mut self, file: &Path, project_id: Option<&str>, now_ms: u64) -> bool {
        let before = self.clone();
        if is_benchmark_or_scratch_path(file) {
            let pid = project_id.map(str::trim).unwrap_or_default();
            self.note_bench(file, pid, None, "", "", now_ms);
            return *self != before;
        }
        self.touch(file);
        let keys: std::collections::HashSet<_> = self.recent.iter().map(|p| recent_id_key(p)).collect();
        self.recent_days.retain(|key,_| keys.contains(key));
        self.recent_ids.retain(|key,_| keys.contains(key));
        if keys.contains(&recent_id_key(file)) {
            self.recent_days.insert(recent_id_key(file),now_ms/86_400_000);
        }
        if let Some(pid) = project_id.map(str::trim).filter(|s| is_safe_project_id(s)) {
            let key = recent_id_key(file);
            self.recent_ids.insert(key, pid.to_owned());
        }
        *self != before
    }

    /// Records an agent/MCP build: real work goes to `agent_recent`, a benchmark/scratch
    /// project goes only to `bench_recent`. Returns true when anything changed.
    pub(crate) fn note_agent_build(
        &mut self,
        file: &Path,
        project_id: &str,
        page: Option<&str>,
        provider: &str,
        summary: &str,
        now_ms: u64,
    ) -> bool {
        let normalized = normalize_lexical(file);
        if !is_valid_recent_path(&normalized) {
            return false;
        }
        let pid = project_id.trim();
        if is_benchmark_or_scratch_path(&normalized) {
            self.note_bench(&normalized, pid, page, provider, summary, now_ms);
            return true;
        }
        if is_safe_project_id(pid) {
            self.recent_ids
                .insert(recent_id_key(&normalized), pid.to_owned());
        }
        self.agent_recent
            .retain(|e| !lexical_same_file(&e.path, &normalized));
        self.agent_recent
            .insert(0, build_entry(normalized, pid, page, provider, summary, now_ms));
        self.agent_recent.truncate(8);
        true
    }

    fn note_bench(
        &mut self,
        file: &Path,
        project_id: &str,
        page: Option<&str>,
        provider: &str,
        summary: &str,
        now_ms: u64,
    ) {
        let normalized = normalize_lexical(file);
        if !is_valid_recent_path(&normalized) {
            return;
        }
        self.bench_recent
            .retain(|e| !lexical_same_file(&e.path, &normalized));
        self.bench_recent
            .insert(0, build_entry(normalized, project_id, page, provider, summary, now_ms));
        self.bench_recent.truncate(MAX_BENCH_RECENT);
    }

    /// Removes any entry matching `file` from `recent`, even if `file` no longer exists on disk.
    pub(crate) fn forget(&mut self, file: &Path) {
        self.recent.retain(|entry| !same_file(entry, file));
        self.agent_recent
            .retain(|entry| !same_file(&entry.path, file));
        self.bench_recent
            .retain(|entry| !same_file(&entry.path, file));
        let key = recent_id_key(file);
        self.recent_days.remove(&key);
        self.recent_ids.remove(&key);
        self.project_lifecycles.remove(&key);
    }

    pub(crate) fn project_id_for(&self, file: &Path) -> Option<&str> {
        self.recent_ids.get(&recent_id_key(file)).map(String::as_str)
    }

    /// Returns the effective lifecycle for `key` at `now_unix_secs`, automatically waking
    /// an expired `Snoozed` entry back to `Active`.
    pub fn project_lifecycle(&self, key: &str, now_unix_secs: u64) -> ProjectLifecycle {
        match self.project_lifecycles.get(key) {
            Some(ProjectLifecycle::Snoozed { until_unix_secs }) => {
                if now_unix_secs >= *until_unix_secs {
                    ProjectLifecycle::Active
                } else {
                    ProjectLifecycle::Snoozed {
                        until_unix_secs: *until_unix_secs,
                    }
                }
            }
            Some(ProjectLifecycle::Settled) => ProjectLifecycle::Settled,
            Some(ProjectLifecycle::Active) | None => ProjectLifecycle::Active,
        }
    }

    /// Snoozes a project until `until_unix_secs`.
    pub fn set_project_snooze(&mut self, key: String, until_unix_secs: u64) {
        self.project_lifecycles
            .insert(key, ProjectLifecycle::Snoozed { until_unix_secs });
    }

    /// Marks a project as settled (hidden from the active Home feed until resumed).
    pub fn set_project_settled(&mut self, key: String) {
        self.project_lifecycles
            .insert(key, ProjectLifecycle::Settled);
    }

    /// Restores a project to `Active` by removing its lifecycle entry so `preferences.json` stays lean.
    pub fn resume_project(&mut self, key: &str) {
        self.project_lifecycles.remove(key);
    }

    /// True when the project is currently snoozed (not yet expired) or settled.
    pub fn is_project_hidden_from_home(&self, key: &str, now_unix_secs: u64) -> bool {
        !matches!(
            self.project_lifecycle(key, now_unix_secs),
            ProjectLifecycle::Active
        )
    }

    pub(crate) fn home_texture_pct(&self) -> u8 {
        self.home_texture_pct.unwrap_or(100).min(100)
    }

    pub(crate) fn set_home_texture_pct(&mut self, pct: u8) {
        let clamped = pct.min(100);
        self.home_texture_pct = if clamped == 100 { None } else { Some(clamped) };
    }

    fn load_from(path: &Path) -> Result<Self, String> {
        let Some(text) = read_prefs_file_bounded(path)? else {
            return Ok(Self::default());
        };
        let mut prefs = parse_preferences(path, &text)?;
        sanitize_loaded_recent(&mut prefs.recent);
        Ok(prefs)
    }

    fn save_to(&self, path: &Path) -> Result<(), String> {
        validate_for_save(self)?;
        if let Some(existing) = read_prefs_file_bounded(path)? {
            let _ = parse_preferences(path, &existing)?;
        }
        let mut json = serde_json::to_string_pretty(self)
            .map_err(|e| format!("failed to serialize preferences: {e}"))?;
        json.push('\n');
        atomic_write(path, json.as_bytes())
            .map_err(|e| format!("failed to write preferences {}: {e}", path.display()))
    }
}

/// Returns `true` when `a` and `b` refer to the same file path, resolving canonical parent
/// folders when `atomic.json` itself is missing, normalizing `.`/`..`, and comparing
/// case-insensitively on Windows.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    if a.as_os_str().is_empty() || b.as_os_str().is_empty() {
        return false;
    }
    let ka = canonical_compare_key(a);
    let kb = canonical_compare_key(b);
    paths_equal(&ka, &kb, cfg!(windows))
}

// ---------------------------------------------------------------------------------------------
// Path resolution and comparison
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Windows,
    MacOs,
    Unix,
}

impl Platform {
    const fn current() -> Self {
        if cfg!(target_os = "windows") {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Unix
        }
    }
}

pub(crate) fn app_data_dir() -> Result<PathBuf, String> {
    preferences_path()?
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "could not determine Atomic app data directory".into())
}

/// The searchable MCP manual, embedded so a packaged app can open it offline.
const MCP_MANUAL_HTML: &str = include_str!("../docs/mcp-manual.html");
const MCP_MANUAL_FILE: &str = "mcp-manual.html";

/// Writes the embedded MCP manual to `<app data>/Atomic/mcp-manual.html` and returns its path.
pub(crate) fn materialize_mcp_manual() -> Result<PathBuf, String> {
    materialize_mcp_manual_to(&app_data_dir()?)
}

/// Writes the embedded MCP manual into `dir` atomically, leaving an identical copy untouched.
pub(crate) fn materialize_mcp_manual_to(dir: &Path) -> Result<PathBuf, String> {
    let path = dir.join(MCP_MANUAL_FILE);
    if fs::read(&path).is_ok_and(|have| have == MCP_MANUAL_HTML.as_bytes()) {
        return Ok(path);
    }
    atomic_write(&path, MCP_MANUAL_HTML.as_bytes())
        .map_err(|e| format!("could not write {}: {e}", path.display()))?;
    Ok(path)
}

pub(crate) fn preferences_path() -> Result<PathBuf, String> {
    let path = preferences_path_for(Platform::current(), |k| std::env::var_os(k))?;
    if !path.is_absolute() {
        return Err(format!("preferences path is not absolute: {}", path.display()));
    }
    Ok(path)
}

fn preferences_path_for<F>(platform: Platform, mut get_env: F) -> Result<PathBuf, String>
where
    F: FnMut(&str) -> Option<OsString>,
{
    let mut non_empty = |key: &str| get_env(key).filter(|v| !v.is_empty());

    let base = match platform {
        Platform::Windows => {
            if let Some(local) = non_empty("LOCALAPPDATA") {
                PathBuf::from(local)
            } else if let Some(profile) = non_empty("USERPROFILE") {
                PathBuf::from(profile).join("AppData").join("Local")
            } else {
                return Err(
                    "could not determine preferences directory: LOCALAPPDATA is not set".into(),
                );
            }
        }
        Platform::MacOs => {
            if let Some(home) = non_empty("HOME") {
                PathBuf::from(home).join("Library").join("Application Support")
            } else if let Some(xdg) = non_empty("XDG_CONFIG_HOME").filter(|v| is_unix_abs(v)) {
                PathBuf::from(xdg)
            } else {
                return Err("could not determine preferences directory: HOME is not set".into());
            }
        }
        Platform::Unix => {
            if let Some(xdg) = non_empty("XDG_CONFIG_HOME").filter(|v| is_unix_abs(v)) {
                PathBuf::from(xdg)
            } else if let Some(home) = non_empty("HOME").filter(|v| is_unix_abs(v)) {
                PathBuf::from(home).join(".config")
            } else {
                return Err(
                    "could not determine preferences directory: neither XDG_CONFIG_HOME nor HOME is set"
                        .into(),
                );
            }
        }
    };

    Ok(base.join(APP_DIR).join(PREFS_FILE))
}

fn is_unix_abs(val: &OsStr) -> bool {
    val.to_str().is_some_and(|s| s.starts_with('/')) || Path::new(val).is_absolute()
}

fn is_atomic_json_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if cfg!(windows) {
        name.eq_ignore_ascii_case(PROJECT_FILE)
    } else {
        name == PROJECT_FILE
    }
}

pub(crate) fn is_temp_path(path: &Path) -> bool {
    let norm = normalize_lexical(path);
    let temp = normalize_lexical(&std::env::temp_dir());
    if norm.starts_with(&temp) {
        return true;
    }
    let s = norm.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    s.starts_with("/tmp/")
        || s.starts_with("/private/tmp/")
        || s.starts_with("/var/folders/")
        || s.starts_with("/private/var/folders/")
        || s.contains("/appdata/local/temp/")
}

fn is_valid_recent_path(path: &Path) -> bool {
    let raw = path.as_os_str();
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES {
        return false;
    }
    if raw.to_str().is_some_and(|s| s.as_bytes().contains(&0)) {
        return false;
    }
    path.is_absolute() && is_atomic_json_name(path)
}

pub(crate) fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    if let Some(s) = path.to_str() {
        if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
            return PathBuf::from(format!(r"\\{rest}"));
        }
        if let Some(rest) = s.strip_prefix(r"\\?\") {
            return PathBuf::from(rest);
        }
    }
    path
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let abs = strip_verbatim_prefix(abs);
    let mut out = PathBuf::new();
    for c in abs.components() {
        match c {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(c.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => match out.components().next_back() {
                Some(Component::Normal(_)) => {
                    out.pop();
                }
                Some(Component::Prefix(_)) | Some(Component::RootDir) => {}
                None | Some(Component::ParentDir) | Some(Component::CurDir) => {
                    out.push(c.as_os_str());
                }
            },
            Component::Normal(s) => out.push(s),
        }
    }
    out
}

fn canonical_compare_key(path: &Path) -> PathBuf {
    let norm = normalize_lexical(path);
    if let Ok(canon) = fs::canonicalize(&norm) {
        return strip_verbatim_prefix(canon);
    }

    // Walk up to the deepest existing ancestor (typically the folder holding a missing
    // `atomic.json`), canonicalize that folder, and re-join the missing tail.
    let mut tail: Vec<OsString> = Vec::new();
    let mut cur: &Path = &norm;
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        if let Ok(canon_parent) = fs::canonicalize(parent) {
            let mut resolved = strip_verbatim_prefix(canon_parent);
            for part in tail.into_iter().rev() {
                resolved.push(part);
            }
            return resolved;
        }
        cur = parent;
    }

    norm
}

fn paths_equal(a: &Path, b: &Path, case_insensitive: bool) -> bool {
    if case_insensitive {
        a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase()
    } else {
        a == b
    }
}

// ---------------------------------------------------------------------------------------------
// Bounded reading and validation
// ---------------------------------------------------------------------------------------------

/// Reads `path` if it exists, rejecting symlinks, non-regular files, oversized files, and
/// invalid UTF-8. Returns `Ok(None)` when the file does not exist.
fn read_prefs_file_bounded(path: &Path) -> Result<Option<String>, String> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("cannot read preferences {}: {e}", path.display())),
    };
    if meta.file_type().is_symlink() {
        return Err(format!("refusing to follow symlink preferences file {}", path.display()));
    }
    if !meta.file_type().is_file() {
        return Err(format!("preferences path is not a regular file: {}", path.display()));
    }
    if meta.len() > MAX_PREFS_BYTES {
        return Err(format!(
            "preferences file {} exceeds {} bytes",
            path.display(),
            MAX_PREFS_BYTES
        ));
    }

    let file = fs::File::open(path)
        .map_err(|e| format!("cannot open preferences {}: {e}", path.display()))?;
    let mut buf = Vec::with_capacity((meta.len() as usize).min(MAX_PREFS_BYTES as usize));
    file.take(MAX_PREFS_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("cannot read preferences {}: {e}", path.display()))?;
    if buf.len() as u64 > MAX_PREFS_BYTES {
        return Err(format!(
            "preferences file {} exceeds {} bytes",
            path.display(),
            MAX_PREFS_BYTES
        ));
    }
    let text = String::from_utf8(buf)
        .map_err(|e| format!("preferences file {} is not valid UTF-8: {e}", path.display()))?;
    Ok(Some(text))
}

fn parse_preferences(path: &Path, text: &str) -> Result<Preferences, String> {
    serde_json::from_str::<Preferences>(text)
        .map_err(|e| format!("corrupt preferences file {}: {e}", path.display()))
}

/// Validates and cleans `recent` entries loaded from disk without touching any project directory.
fn sanitize_loaded_recent(recent: &mut Vec<PathBuf>) {
    let mut cleaned:Vec<PathBuf> = Vec::with_capacity(recent.len().min(MAX_RECENT));
    for path in recent.drain(..) {
        if !is_valid_recent_path(&path) {
            continue;
        }
        let norm = normalize_lexical(&path);
        if !is_valid_recent_path(&norm) {
            continue;
        }
        if cleaned.iter().any(|existing| paths_equal(existing, &norm, cfg!(windows))) {
            continue;
        }
        cleaned.push(norm);
        if cleaned.len() >= MAX_RECENT {
            break;
        }
    }
    *recent = cleaned;
}

fn is_valid_preview_browser_path(path: &Path) -> bool {
    let raw = path.as_os_str();
    if raw.is_empty() || raw.len() > MAX_PATH_BYTES {
        return false;
    }
    if raw.as_encoded_bytes().contains(&0) || crate::encoding::is_unc_or_device_path(path) {
        return false;
    }
    path.is_absolute()
}

fn validate_for_save(prefs: &Preferences) -> Result<(), String> {
    if prefs.recent.len() > MAX_RECENT {
        return Err(format!(
            "preferences recent list has {} entries (max {})",
            prefs.recent.len(),
            MAX_RECENT
        ));
    }
    for entry in &prefs.recent {
        if !is_valid_recent_path(entry) {
            return Err(format!(
                "invalid recent project path in preferences: {}",
                entry.display()
            ));
        }
    }
    if let PreviewBrowser::Custom { path } = &prefs.preview_browser
        && !is_valid_preview_browser_path(path)
    {
        return Err(format!(
            "invalid custom preview browser path in preferences: {}",
            path.display()
        ));
    }
    if let Some(endpoint) = &prefs.hosted_decision_endpoint
        && !is_valid_hosted_decision_endpoint(endpoint)
    {
        return Err(format!(
            "invalid hosted_decision_endpoint in preferences (must start with https://, <= {MAX_HOSTED_ENDPOINT_BYTES} bytes, no whitespace/NUL): {endpoint}"
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    #[test]
    fn materialize_mcp_manual_writes_once_and_refreshes_stale_copies() {
        let dir = TempDir::new("mcp-manual");
        let path = materialize_mcp_manual_to(&dir.path).unwrap();
        assert_eq!(path, dir.path.join("mcp-manual.html"));
        let html = fs::read_to_string(&path).unwrap();
        assert!(html.trim_start().to_ascii_lowercase().starts_with("<!doctype html"));
        assert!(html.contains("<title>Atomic MCP Manual</title>"));
        let stamp = fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        assert_eq!(materialize_mcp_manual_to(&dir.path).unwrap(), path);
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), stamp, "unchanged copy rewritten");
        fs::write(&path, "<html>stale</html>").unwrap();
        materialize_mcp_manual_to(&dir.path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), MCP_MANUAL_HTML);
    }

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("atomic-recent-{}-{}-{}", label, std::process::id(), n));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }

        fn make_project(&self, name: &str) -> PathBuf {
            let dir = self.path.join(name);
            fs::create_dir_all(&dir).expect("create project dir");
            let file = dir.join(PROJECT_FILE);
            fs::write(&file, "{}\n").expect("write atomic.json");
            normalize_lexical(&file)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[test]
    fn absent_file_loads_defaults() {
        let tmp = TempDir::new("absent");
        let prefs_file = tmp.path().join("Atomic").join("preferences.json");
        let prefs = Preferences::load_from(&prefs_file).expect("absent gives defaults");
        assert_eq!(prefs, Preferences::default());
        assert!(!prefs_file.exists(), "load must not create file");
    }

    #[test]
    fn save_and_load_round_trip() {
        let tmp = TempDir::new("roundtrip");
        let prefs_file = tmp.path().join("Atomic").join("preferences.json");
        let proj = tmp.make_project("alpha");

        let mut prefs = Preferences::default();
        prefs.hide_grid = true;
        prefs.compact_layers = true;
        prefs.hide_hints = false;
        prefs.touch(&proj);

        prefs.save_to(&prefs_file).expect("save preferences");
        let loaded = Preferences::load_from(&prefs_file).expect("load preferences");
        assert_eq!(loaded, prefs);

        let leftovers: Vec<_> = fs::read_dir(prefs_file.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty(), "no leftover temp files");
    }

    #[test]
    fn partial_json_fills_defaults() {
        let tmp = TempDir::new("partial");
        let prefs_file = tmp.path().join("preferences.json");
        fs::write(&prefs_file, r#"{"hide_hints": true}"#).unwrap();
        let loaded = Preferences::load_from(&prefs_file).unwrap();
        assert_eq!(
            loaded,
            Preferences {
                recent: Vec::new(),
                recent_days: Default::default(),
                recent_ids: std::collections::BTreeMap::new(),
                agent_recent: Vec::new(),
                bench_recent: Vec::new(),
                project_lifecycles: std::collections::BTreeMap::new(),
                hide_grid: false,
                compact_layers: false,
                hide_hints: true,
                reduce_motion: false,
                agent_hook: None,
                image_gen_hook: None,
                remote_update_hook: None,
                telemetry_enabled: false,
                preview_browser: PreviewBrowser::SystemDefault,
                decision_mode: DecisionComputeMode::ByoKey,
                hosted_decision_endpoint: None,
                home_texture_pct: None,
                gaming_sleep_mode: false,
                keep_gpu_active_in_background: false,
                onboarding_done: false,
                custom_skills_dir: None,
            }
        );
    }

    #[test]
    fn touch_moves_to_front_dedups_and_trims_to_12() {
        let tmp = TempDir::new("touch");
        let mut prefs = Preferences::default();

        let projects: Vec<PathBuf> =
            (0..14).map(|i| tmp.make_project(&format!("proj-{i:02}"))).collect();
        for p in &projects {
            prefs.touch(p);
        }

        assert_eq!(prefs.recent.len(), MAX_RECENT);
        assert_eq!(prefs.recent[0], projects[13]);
        assert_eq!(prefs.recent[11], projects[2]);

        // Re-touching an older entry via an unnormalized path moves it to the front without dup.
        let dotted = projects[5].parent().unwrap().join(".").join(PROJECT_FILE);
        prefs.touch(&dotted);
        assert_eq!(prefs.recent.len(), MAX_RECENT);
        assert_eq!(prefs.recent[0], projects[5]);
        assert_eq!(prefs.recent.iter().filter(|p| same_file(p, &projects[5])).count(), 1);
    }

    #[test]
    fn touch_ignores_invalid_targets() {
        let tmp = TempDir::new("touch-invalid");
        let mut prefs = Preferences::default();

        // Missing atomic.json
        prefs.touch(&tmp.path().join("missing").join(PROJECT_FILE));
        // Relative path
        prefs.touch(Path::new("atomic.json"));
        // Non-atomic.json existing file
        let other = tmp.path().join("style.json");
        fs::write(&other, "{}").unwrap();
        prefs.touch(&other);
        // Directory named atomic.json
        let dir_named = tmp.path().join(PROJECT_FILE);
        fs::create_dir_all(&dir_named).unwrap();
        prefs.touch(&dir_named);

        assert!(prefs.recent.is_empty());
    }

    #[test]
    fn forget_removes_existing_and_missing_entries() {
        let tmp = TempDir::new("forget");
        let a = tmp.make_project("a");
        let b = tmp.make_project("b");

        let mut prefs = Preferences::default();
        prefs.touch(&a);
        prefs.touch(&b);
        assert_eq!(prefs.recent, vec![b.clone(), a.clone()]);

        // Remove `a` after deleting its file from disk, using a non-canonical spelling.
        fs::remove_file(&a).unwrap();
        let a_via_dot = a.parent().unwrap().join(".").join(PROJECT_FILE);
        prefs.forget(&a_via_dot);
        assert_eq!(prefs.recent, vec![b]);
    }

    #[test]
    fn same_file_handles_missing_file_normalized_paths_and_case() {
        let tmp = TempDir::new("same-file");
        let folder = tmp.path().join("proj");
        fs::create_dir_all(&folder).unwrap();

        let missing_a = folder.join(PROJECT_FILE);
        let missing_b = folder.join("sub").join("..").join(PROJECT_FILE);
        assert!(same_file(&missing_a, &missing_b));
        assert!(!same_file(Path::new(""), Path::new("")));

        // Case-insensitive comparison (Windows semantics).
        assert!(paths_equal(
            Path::new(r"C:\Users\Alex\Proj\atomic.json"),
            Path::new(r"c:\users\alex\proj\ATOMIC.JSON"),
            true,
        ));
        assert!(!paths_equal(
            Path::new("/tmp/Proj/atomic.json"),
            Path::new("/tmp/proj/atomic.json"),
            false,
        ));

        #[cfg(unix)]
        {
            let link = tmp.path().join("proj-link");
            std::os::unix::fs::symlink(&folder, &link).unwrap();
            assert!(same_file(&link.join(PROJECT_FILE), &missing_a));
        }
    }

    #[test]
    fn corrupt_file_errors_and_save_does_not_clobber() {
        let tmp = TempDir::new("corrupt");
        let prefs_file = tmp.path().join("preferences.json");
        let corrupt = b"{ not valid json";
        fs::write(&prefs_file, corrupt).unwrap();

        assert!(Preferences::load_from(&prefs_file).is_err());
        assert!(Preferences::default().save_to(&prefs_file).is_err());
        assert_eq!(fs::read(&prefs_file).unwrap(), corrupt, "corrupt file must not be clobbered");
    }

    #[test]
    fn bounded_read_rejects_oversized_file() {
        let tmp = TempDir::new("oversized");
        let prefs_file = tmp.path().join("preferences.json");
        let big = vec![b' '; (MAX_PREFS_BYTES as usize) + 16];
        fs::write(&prefs_file, &big).unwrap();

        assert!(Preferences::load_from(&prefs_file).is_err());
        assert!(Preferences::default().save_to(&prefs_file).is_err());
        assert_eq!(fs::read(&prefs_file).unwrap().len(), big.len());
    }

    #[cfg(unix)]
    #[test]
    fn symlink_preferences_file_is_rejected() {
        let tmp = TempDir::new("symlink");
        let target = tmp.path().join("real.json");
        let link = tmp.path().join("preferences.json");
        let original = b"{\"hide_grid\":false}\n";
        fs::write(&target, original).unwrap();
        std::os::unix::fs::symlink(&target, &link).unwrap();

        assert!(Preferences::load_from(&link).is_err());
        assert!(Preferences::default().save_to(&link).is_err());
        assert_eq!(fs::read(&target).unwrap(), original, "symlink target must not be modified");
    }

    #[test]
    fn load_sanitizes_without_scanning_and_save_validates() {
        let tmp = TempDir::new("validate");
        let prefs_file = tmp.path().join("preferences.json");
        let nonexistent_valid = tmp.path().join("never-created").join(PROJECT_FILE);
        let duplicate_spelling =
            tmp.path().join("never-created").join(".").join(PROJECT_FILE);
        let raw = serde_json::json!({
            "recent": [
                nonexistent_valid,
                "relative/atomic.json",
                tmp.path().join("not-atomic.json"),
                duplicate_spelling
            ],
            "hide_grid": true
        });
        fs::write(&prefs_file, serde_json::to_string(&raw).unwrap()).unwrap();

        let loaded = Preferences::load_from(&prefs_file).unwrap();
        assert_eq!(loaded.recent, vec![normalize_lexical(&nonexistent_valid)]);
        assert!(loaded.hide_grid);

        let mut bad = Preferences::default();
        bad.recent.push(PathBuf::from("relative/atomic.json"));
        assert!(bad.save_to(&tmp.path().join("out.json")).is_err());
    }

    #[test]
    fn device_only_preferences_paths() {
        let win = preferences_path_for(Platform::Windows, |k| match k {
            "LOCALAPPDATA" => Some(OsString::from(r"C:\Users\alex\AppData\Local")),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            win,
            PathBuf::from(r"C:\Users\alex\AppData\Local").join("Atomic").join("preferences.json")
        );

        let mac = preferences_path_for(Platform::MacOs, |k| match k {
            "HOME" => Some(OsString::from("/Users/alex")),
            _ => None,
        })
        .unwrap();
        assert_eq!(
            mac,
            PathBuf::from("/Users/alex/Library/Application Support/Atomic/preferences.json")
        );

        let xdg = preferences_path_for(Platform::Unix, |k| match k {
            "XDG_CONFIG_HOME" => Some(OsString::from("/home/alex/.xdg")),
            "HOME" => Some(OsString::from("/home/alex")),
            _ => None,
        })
        .unwrap();
        assert_eq!(xdg, PathBuf::from("/home/alex/.xdg/Atomic/preferences.json"));

        let xdg_fallback = preferences_path_for(Platform::Unix, |k| match k {
            "XDG_CONFIG_HOME" => Some(OsString::from("relative/ignored")),
            "HOME" => Some(OsString::from("/home/alex")),
            _ => None,
        })
        .unwrap();
        assert_eq!(xdg_fallback, PathBuf::from("/home/alex/.config/Atomic/preferences.json"));
    }

    #[test]
    fn atomic_url_roundtrip_and_query_params() {
        let tmp = TempDir::new("deeplink");
        let proj = tmp.make_project("brand-demo");
        let dir = proj.parent().unwrap();
        let url = format_atomic_url(dir, Some("06 · Alloy & Ember"), Some("design"));
        assert!(url.starts_with("atomic://open?path="));
        assert!(url.contains("&frame="));
        assert!(url.contains("&tab=design"));
        let parsed = parse_atomic_url(&url).expect("parse atomic:// URL");
        assert!(same_file(&parsed.path, &proj));
        assert_eq!(parsed.frame.as_deref(), Some("06 · Alloy & Ember"));
        assert_eq!(parsed.tab.as_deref(), Some("design"));
        assert!(!parsed.proto);
        let proto_url = format!("{url}&proto=1");
        assert!(parse_atomic_url(&proto_url).unwrap().proto);
        assert!(parse_atomic_url("https://example.com").is_err());
        for path in [r"\\server\share", "//server/share", r"/\server\share", "%5C%5Cserver%5Cshare", r"\\?\UNC\server\share"] {
            let refused = parse_atomic_url(&format!("atomic://open?path={path}")).unwrap_err();
            assert!(refused.contains("network folders"), "{path}: {refused}");
        }
    }

    #[test]
    fn temp_paths_detected_and_activity_roundtrips() {
        let tmp = TempDir::new("temp-filter");
        let scratch = tmp.make_project("atomic-smoke");
        assert!(is_temp_path(&scratch), "temp_dir project must be flagged as temp");

        let root = scratch.parent().unwrap();
        let act = ProjectActivity {
            provider: "Claude".into(),
            page_id: "poster".into(),
            page_name: "Poster".into(),
            summary: "Added glow ring".into(),
            changed_count: 4,
            updated_at_ms: 12345,
            acknowledged: false,
        };
        write_project_activity(root, &act);
        let loaded = read_project_activity(root).expect("read activity");
        assert_eq!(loaded, act);
    }

    #[test]
    fn acknowledged_activity_stays_hidden_across_restart_until_a_new_agent_edit() {
        let tmp = TempDir::new("activity-ack");
        let project = tmp.make_project("acked");
        let root = project.parent().unwrap();
        let act = ProjectActivity {
            provider: "Antigravity".into(),
            page_id: "canvas".into(),
            page_name: "Canvas".into(),
            summary: "Reworked hero".into(),
            changed_count: 2,
            updated_at_ms: 1_000,
            acknowledged: false,
        };
        write_project_activity(root, &act);
        assert_eq!(unseen_project_activity(root).as_ref(), Some(&act), "fresh edit shows");

        // Acknowledging another page leaves it; acknowledging this one hides it.
        assert!(!acknowledge_project_activity(root, Some("other")));
        assert!(unseen_project_activity(root).is_some());
        assert!(acknowledge_project_activity(root, Some("canvas")));
        assert!(!acknowledge_project_activity(root, None), "already acknowledged: no rewrite");
        // Simulated restart: a fresh read from disk still hides it.
        assert!(unseen_project_activity(root).is_none());
        let on_disk = std::fs::read_to_string(activity_file_for(root)).unwrap();
        assert!(on_disk.contains("\"acknowledged\":true"));

        // A newer agent edit (written without the flag, as MCP does) brings it back.
        let newer = ProjectActivity { updated_at_ms: 2_000, summary: "Added footer".into(), ..act.clone() };
        write_project_activity(root, &newer);
        assert_eq!(unseen_project_activity(root), Some(newer));
    }

    #[test]
    fn normalize_windows_wsl_path_maps_mnt_drives_and_file_urls() {
        assert_eq!(
            normalize_windows_wsl_path("/mnt/c/Users/demo/proj").as_deref(),
            Some(r"C:\Users\demo\proj")
        );
        assert_eq!(normalize_windows_wsl_path("/mnt/d").as_deref(), Some(r"D:\"));
        assert_eq!(
            normalize_windows_wsl_path("file:///mnt/c/Users/demo/My%20Proj").as_deref(),
            Some(r"C:\Users\demo\My Proj")
        );
        assert_eq!(
            normalize_windows_wsl_path("file:///C:/Users/demo/proj").as_deref(),
            Some(r"C:\Users\demo\proj")
        );
        assert_eq!(
            normalize_windows_wsl_path("file:///home/demo/proj").as_deref(),
            Some("/home/demo/proj")
        );
        assert_eq!(normalize_windows_wsl_path("/mnt/wsl/share"), None);
        assert_eq!(normalize_windows_wsl_path("/home/demo/proj"), None);
        assert_eq!(normalize_windows_wsl_path("relative/dir"), None);
        if !cfg!(windows) {
            assert_eq!(
                normalize_platform_path("file:///home/demo/proj"),
                PathBuf::from("/home/demo/proj")
            );
            assert_eq!(normalize_platform_path("/mnt/c/x"), PathBuf::from("/mnt/c/x"));
        } else {
            assert_eq!(normalize_platform_path("/mnt/c/x"), PathBuf::from(r"C:\x"));
        }
    }

    #[test]
    fn atomic_url_round_trips_page() {
        let url = format_atomic_url_with_page(Path::new("demo-proj/atomic.json"), Some("launch-deck"), Some("Hero"), None);
        assert!(url.contains("&page=launch-deck"), "{url}");
        let req = parse_atomic_url(&url).unwrap();
        assert_eq!(req.page.as_deref(), Some("launch-deck"));
        assert_eq!(req.frame.as_deref(), Some("Hero"));
        let main = format_atomic_url_with_page(Path::new("demo-proj/atomic.json"), Some("main"), None, None);
        assert!(!main.contains("page="), "{main}");
    }

    #[test]
    fn benchmark_and_scratch_paths_are_classified() {
        // Real projects stay real.
        assert!(!is_bench_named_path(Path::new("/home/someone/Documents/Atomic Projects/MyApp/atomic.json")));
        assert!(!is_bench_named_path(Path::new("/home/someone/Documents/Atomic Projects/Benchmark Report/atomic.json")));
        // Folder-name conventions, any case, anywhere in the path.
        for p in [
            "/home/someone/design-bench/run-1/atomic.json",
            "/home/someone/Design-Bench-v2/atomic.json",
            "/home/someone/projects/bench-hero/atomic.json",
            "/home/someone/RUNS-2026/poster/atomic.json",
            "/home/someone/scratchpad/atomic.json",
            "/home/someone/Scratch/idea",
        ] {
            assert!(is_bench_named_path(Path::new(p)), "{p}");
            assert!(is_benchmark_or_scratch_path(Path::new(p)), "{p}");
        }
        // Temp dirs count, so does a session meta that marks the project ephemeral.
        let tmp = TempDir::new("bench-meta");
        let proj = tmp.make_project("plain-name");
        assert!(is_temp_path(&proj) && is_benchmark_or_scratch_path(&proj));
        let root = proj.parent().unwrap();
        assert!(!has_ephemeral_session_meta(&proj));
        write_ephemeral_session_meta(root).unwrap();
        assert!(has_ephemeral_session_meta(&proj));
        assert!(has_ephemeral_session_meta(root), "folder form reads the same meta");
        let other = tmp.make_project("kind-only");
        let other_root = other.parent().unwrap();
        fs::create_dir_all(other_root.join(".atomic-session")).unwrap();
        fs::write(session_meta_file_for(other_root), r#"{"kind":"benchmark"}"#).unwrap();
        assert!(has_ephemeral_session_meta(&other));
        fs::write(session_meta_file_for(other_root), r#"{"ephemeral":false,"kind":"project"}"#).unwrap();
        assert!(!has_ephemeral_session_meta(&other));
    }

    #[test]
    fn benchmark_builds_route_to_bench_recent_only() {
        let mut prefs = Preferences::default();
        let real = PathBuf::from(if cfg!(windows) { r"C:\Work\Atomic Projects\MyApp\atomic.json" } else { "/work/Atomic Projects/MyApp/atomic.json" });
        let bench = PathBuf::from(if cfg!(windows) { r"C:\Work\design-bench-v2\hero\atomic.json" } else { "/work/design-bench-v2/hero/atomic.json" });
        assert!(prefs.note_agent_build(&real, "real-id", Some("main"), "Claude", "Built hero", 10));
        assert!(prefs.note_agent_build(&bench, "bench-id", None, "Claude", "Run 1", 11));
        assert_eq!(prefs.agent_recent.len(), 1);
        assert_eq!(prefs.agent_recent[0].path, normalize_lexical(&real));
        assert_eq!(prefs.bench_recent.len(), 1);
        assert_eq!(prefs.bench_recent[0].path, normalize_lexical(&bench));
        assert!(!prefs.recent_ids.values().any(|v| v == "bench-id"));

        // Opening a bench project never touches `recent` (even if the file doesn't exist).
        prefs.note_open(&bench, Some("bench-id"), 12);
        assert!(prefs.recent.is_empty());
        assert_eq!(prefs.bench_recent.len(), 1, "deduplicated");

        // Newest first, capped.
        for n in 0..20 {
            let p = PathBuf::from(if cfg!(windows) { format!(r"C:\Work\runs-{n}\atomic.json") } else { format!("/work/runs-{n}/atomic.json") });
            prefs.note_agent_build(&p, "", None, "", "", 100 + n);
        }
        assert_eq!(prefs.bench_recent.len(), MAX_BENCH_RECENT);
        assert!(prefs.bench_recent[0].path.to_string_lossy().contains("runs-19"));
        assert_eq!(prefs.agent_recent.len(), 1);

        // It survives a save/load round trip and `forget` clears it.
        let tmp = TempDir::new("bench-prefs");
        let file = tmp.path().join("Atomic").join("preferences.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        prefs.save_to(&file).unwrap();
        let loaded = Preferences::load_from(&file).unwrap();
        assert_eq!(loaded.bench_recent, prefs.bench_recent);
        let first = prefs.bench_recent[0].path.clone();
        prefs.forget(&first);
        assert!(!prefs.bench_recent.iter().any(|e| e.path == first));
    }

    #[test]
    fn deep_link_round_trips_every_target() {
        let tmp = TempDir::new("deeplink-all");
        let proj = tmp.make_project("Slate Flow v2");
        let link = DeepLink {
            page: Some("launch-deck"),
            frame: None,
            thread: Some("t-42 & more"),
            node: Some("Hero / Title #1"),
            asset: Some("assets/ref 01+final.png"),
            tab: Some("board"),
        };
        let url = format_atomic_deeplink(proj.parent().unwrap(), &link);
        assert!(url.starts_with("atomic://open?path="), "{url}");
        for key in ["&page=", "&thread=", "&node=", "&asset=", "&tab=board"] {
            assert!(url.contains(key), "{key} missing: {url}");
        }
        assert!(!url.contains(' ') && !url.contains('#') && !url.contains('+'), "{url}");
        let req = parse_atomic_url(&url).unwrap();
        assert!(same_file(&req.path, &proj));
        assert_eq!(req.page.as_deref(), Some("launch-deck"));
        assert_eq!(req.thread.as_deref(), Some("t-42 & more"));
        assert_eq!(req.node.as_deref(), Some("Hero / Title #1"));
        assert_eq!(req.asset.as_deref(), Some("assets/ref 01+final.png"));
        assert_eq!(req.tab.as_deref(), Some("board"));
        assert_eq!(req.frame, None);
        assert!(!req.proto);

        // Older links keep working.
        let old = format!("{}&frame=Hero&tab=design&proto=1", format_atomic_url(proj.parent().unwrap(), None, None));
        let req = parse_atomic_url(&old).unwrap();
        assert_eq!(req.frame.as_deref(), Some("Hero"));
        assert_eq!(req.tab.as_deref(), Some("design"));
        assert!(req.proto);
        assert_eq!((req.thread, req.node, req.asset), (None, None, None));
    }

    #[test]
    fn preview_browser_serde_and_validate_for_save() {
        let tmp = TempDir::new("preview-browser");
        let prefs_file = tmp.path().join("preferences.json");

        // Default is omitted when serialized.
        let default_prefs = Preferences::default();
        let default_json = serde_json::to_string(&default_prefs).unwrap();
        assert!(
            !default_json.contains("preview_browser"),
            "default preview_browser must be skipped: {default_json}"
        );

        // Tagged variants round-trip cleanly.
        let valid_abs = if cfg!(windows) {
            PathBuf::from(r"C:\Program Files\Browser\browser.exe")
        } else {
            PathBuf::from("/usr/bin/chromium")
        };
        for browser in [
            PreviewBrowser::SystemDefault,
            PreviewBrowser::Chrome,
            PreviewBrowser::Edge,
            PreviewBrowser::Safari,
            PreviewBrowser::Arc,
            PreviewBrowser::Firefox,
            PreviewBrowser::Custom { path: valid_abs.clone() },
        ] {
            let mut prefs = Preferences::default();
            prefs.preview_browser = browser.clone();
            prefs.save_to(&prefs_file).expect("valid preview_browser should save");
            let loaded = Preferences::load_from(&prefs_file).expect("load saved preview_browser");
            assert_eq!(loaded.preview_browser, browser);
        }

        // Custom tagged JSON shape check.
        let custom_json = serde_json::to_value(&PreviewBrowser::Chrome).unwrap();
        assert_eq!(custom_json, serde_json::json!({"kind": "chrome"}));
        let custom_path_json =
            serde_json::to_value(&PreviewBrowser::Custom { path: valid_abs.clone() }).unwrap();
        assert_eq!(custom_path_json["kind"], "custom");
        assert_eq!(custom_path_json["path"], valid_abs.to_string_lossy().as_ref());

        // Reject relative custom path.
        let mut rel = Preferences::default();
        rel.preview_browser = PreviewBrowser::Custom { path: PathBuf::from("relative/browser") };
        assert!(validate_for_save(&rel).is_err());

        // Reject empty custom path.
        let mut empty = Preferences::default();
        empty.preview_browser = PreviewBrowser::Custom { path: PathBuf::new() };
        assert!(validate_for_save(&empty).is_err());

        // Reject oversized custom path (> MAX_PATH_BYTES).
        let mut too_long = Preferences::default();
        let prefix = if cfg!(windows) { r"C:\" } else { "/" };
        let huge = format!("{prefix}{}", "a".repeat(MAX_PATH_BYTES + 1));
        too_long.preview_browser = PreviewBrowser::Custom { path: PathBuf::from(huge) };
        assert!(validate_for_save(&too_long).is_err());

        // Reject NUL byte in custom path.
        let mut nul = Preferences::default();
        let with_nul = if cfg!(windows) {
            r"C:\Program Files\bad\0browser.exe".replace(r"\0", "\0")
        } else {
            "/usr/bin/bad\0browser".to_string()
        };
        nul.preview_browser = PreviewBrowser::Custom { path: PathBuf::from(with_nul) };
        assert!(validate_for_save(&nul).is_err());
    }

    #[test]
    fn decision_compute_mode_serde_and_endpoint_validation() {
        let tmp = TempDir::new("decision-mode");
        let prefs_file = tmp.path().join("preferences.json");

        // Defaults are omitted when serialized.
        let default_prefs = Preferences::default();
        assert_eq!(default_prefs.decision_mode, DecisionComputeMode::ByoKey);
        assert!(default_prefs.decision_mode.is_default());
        assert_eq!(default_prefs.hosted_decision_endpoint, None);
        let default_json = serde_json::to_string(&default_prefs).unwrap();
        assert!(
            !default_json.contains("decision_mode")
                && !default_json.contains("hosted_decision_endpoint"),
            "default decision compute fields must be skipped: {default_json}"
        );

        // Labels and snake_case serde round-trip for every variant.
        let cases = [
            (DecisionComputeMode::ByoKey, "\"byo_key\"", "BYO Key"),
            (DecisionComputeMode::Hosted, "\"hosted\"", "Hosted Pass"),
            (DecisionComputeMode::Off, "\"off\"", "Off (SOTA only)"),
        ];
        for (mode, expected_json, expected_label) in cases {
            assert_eq!(mode.label(), expected_label);
            assert_eq!(serde_json::to_string(&mode).unwrap(), expected_json);
            assert_eq!(serde_json::from_str::<DecisionComputeMode>(expected_json).unwrap(), mode);
            let mut prefs = Preferences::default();
            prefs.decision_mode = mode;
            prefs.hosted_decision_endpoint =
                Some("https://decision.cello.design/v1/decisions".into());
            prefs.save_to(&prefs_file).expect("valid decision prefs should save");
            let loaded = Preferences::load_from(&prefs_file).expect("load decision prefs");
            assert_eq!(loaded.decision_mode, mode);
            assert_eq!(
                loaded.hosted_decision_endpoint.as_deref(),
                Some("https://decision.cello.design/v1/decisions")
            );
        }

        // Exact 256-byte HTTPS endpoint passes; 257 bytes fails.
        let exact_256 = format!("https://example.com/{}", "a".repeat(256 - "https://example.com/".len()));
        assert_eq!(exact_256.len(), 256);
        let mut ok_max = Preferences::default();
        ok_max.hosted_decision_endpoint = Some(exact_256);
        assert!(validate_for_save(&ok_max).is_ok());

        let too_long = format!("https://example.com/{}", "a".repeat(257 - "https://example.com/".len()));
        assert_eq!(too_long.len(), 257);
        for bad in [
            "",
            "https://",
            "http://decision.cello.design/v1/decisions",
            "https://decision.cello.design/v1 /decisions",
            " https://decision.cello.design/v1/decisions",
            "https://decision.cello.design/v1\n/decisions",
            "https://decision.cello.design/v1\0/decisions",
            &too_long,
        ] {
            let mut prefs = Preferences::default();
            prefs.hosted_decision_endpoint = Some(bad.to_owned());
            assert!(
                validate_for_save(&prefs).is_err(),
                "expected invalid endpoint to be rejected: {bad:?}"
            );
        }
    }

    #[test]
    fn project_lifecycle_snooze_auto_wake_settle_persistence_and_resume_cleanup() {
        let tmp = TempDir::new("project-lifecycle");
        let prefs_file = tmp.path().join("preferences.json");
        let proj_a = tmp.make_project("alpha");
        let proj_b = tmp.make_project("beta");
        let key_a = recent_id_key(&proj_a);
        let key_b = recent_id_key(&proj_b);

        // Zero bloat when all projects are active.
        let mut prefs = Preferences::default();
        assert_eq!(prefs.project_lifecycle(&key_a, 1_000), ProjectLifecycle::Active);
        assert!(!prefs.is_project_hidden_from_home(&key_a, 1_000));
        let empty_json = serde_json::to_string(&prefs).unwrap();
        assert!(
            !empty_json.contains("project_lifecycles"),
            "active-only preferences must omit project_lifecycles: {empty_json}"
        );

        // Snooze hides before expiry and auto-wakes once now >= until.
        prefs.set_project_snooze(key_a.clone(), 5_000);
        assert_eq!(
            prefs.project_lifecycle(&key_a, 4_999),
            ProjectLifecycle::Snoozed { until_unix_secs: 5_000 }
        );
        assert!(prefs.is_project_hidden_from_home(&key_a, 4_999));
        assert_eq!(prefs.project_lifecycle(&key_a, 5_000), ProjectLifecycle::Active);
        assert!(!prefs.is_project_hidden_from_home(&key_a, 5_000));
        assert_eq!(prefs.project_lifecycle(&key_a, 9_999), ProjectLifecycle::Active);
        assert!(!prefs.is_project_hidden_from_home(&key_a, 9_999));

        // Settle persists cleanly across save/load round-trip.
        prefs.set_project_settled(key_b.clone());
        assert_eq!(prefs.project_lifecycle(&key_b, 9_999), ProjectLifecycle::Settled);
        assert!(prefs.is_project_hidden_from_home(&key_b, 9_999));

        prefs.save_to(&prefs_file).expect("save lifecycle prefs");
        let mut loaded = Preferences::load_from(&prefs_file).expect("load lifecycle prefs");
        assert_eq!(loaded.project_lifecycle(&key_a, 4_999), ProjectLifecycle::Snoozed { until_unix_secs: 5_000 });
        assert_eq!(loaded.project_lifecycle(&key_b, 9_999), ProjectLifecycle::Settled);

        // Resume removes entries so preferences.json stays lean.
        loaded.resume_project(&key_a);
        loaded.resume_project(&key_b);
        assert!(loaded.project_lifecycles.is_empty());
        let cleaned_json = serde_json::to_string(&loaded).unwrap();
        assert!(
            !cleaned_json.contains("project_lifecycles"),
            "resumed preferences must omit project_lifecycles: {cleaned_json}"
        );
    }

    #[test]
    fn home_texture_pct_defaults_to_100_clamps_and_persists() {
        let tmp = TempDir::new("texture-pct");
        let prefs_file = tmp.path.join("preferences.json");

        let mut prefs = Preferences::default();
        assert_eq!(prefs.home_texture_pct(), 100);

        prefs.set_home_texture_pct(42);
        assert_eq!(prefs.home_texture_pct(), 42);
        prefs.save_to(&prefs_file).unwrap();
        let reloaded = Preferences::load_from(&prefs_file).unwrap();
        assert_eq!(reloaded.home_texture_pct(), 42);

        // 0% persists cleanly.
        prefs.set_home_texture_pct(0);
        prefs.save_to(&prefs_file).unwrap();
        assert_eq!(Preferences::load_from(&prefs_file).unwrap().home_texture_pct(), 0);

        // 100% omits the field cleanly and reloads as 100%.
        prefs.set_home_texture_pct(100);
        assert_eq!(prefs.home_texture_pct, None);
        prefs.save_to(&prefs_file).unwrap();
        let raw = fs::read_to_string(&prefs_file).unwrap();
        assert!(!raw.contains("home_texture_pct"), "default 100% should omit field: {raw}");
        assert_eq!(Preferences::load_from(&prefs_file).unwrap().home_texture_pct(), 100);

        // Out-of-range values on disk clamp to 100%.
        fs::write(&prefs_file, r#"{"home_texture_pct": 250}"#).unwrap();
        assert_eq!(Preferences::load_from(&prefs_file).unwrap().home_texture_pct(), 100);
    }
}
