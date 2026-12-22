//! Private Atomic Sync Vault client — Figma-like cross-device library sync on plain local folders.
//!
//! Zero external HTTP crates: uses pure `std::net::TcpStream` HTTP/1.1 over the user's private
//! Tailscale/LAN vault (configured strictly in device-local `<app-data>/vault.json`, never in git).
//! Supports content-addressed blob deduplication, thumbnail syncing, automatic background push on
//! save/MCP commit, pull-on-open, and 3-way merges of concurrent offline edits. A sync never
//! replaces a file changed here since the last one: it merges, or keeps both versions.

use crate::pack::{StylePack, atomic_write};
use crate::scene::Scene;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::mpsc::Receiver;
use std::time::Duration;

const VAULT_CONFIG_FILE: &str = "vault.json";
const SYNC_STATE_REL: &str = ".atomic-session/sync-state.json";
const MAX_UPLOAD_FILE_BYTES: u64 = 24 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
const IO_TIMEOUT: Duration = Duration::from_secs(15);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultConfig {
    pub url: String,
    pub token: String,
    #[serde(default)]
    pub device_name: String,
    #[serde(default)]
    pub library_dir: PathBuf,
    #[serde(default = "default_true")]
    pub auto_sync: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultProjectSummary {
    pub project_id: String,
    pub name: String,
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub page_count: usize,
    #[serde(default)]
    pub thumb_sha256: String,
    #[serde(default)]
    pub file_count: usize,
    #[serde(default)]
    pub total_bytes: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultFileEntry {
    pub sha256: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VaultManifest {
    pub project_id: String,
    pub name: String,
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub updated_at_ms: u64,
    #[serde(default)]
    pub updated_by: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub page_count: usize,
    #[serde(default)]
    pub thumb_sha256: String,
    #[serde(default)]
    pub files: BTreeMap<String, VaultFileEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LocalSyncState {
    pub project_id: String,
    pub synced_rev: u64,
    #[serde(default)]
    pub last_sync_ms: u64,
    /// What each file was at `synced_rev`, by checksum. A file that differs was changed here.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub files: BTreeMap<String, String>,
}

pub(crate) fn config_path() -> Option<PathBuf> {
    crate::recent::app_data_dir()
        .ok()
        .map(|d| d.join(VAULT_CONFIG_FILE))
}

pub(crate) fn load_config() -> Option<VaultConfig> {
    if cfg!(test) {
        return None;
    }
    let path = config_path()?;
    load_config_from(&path)
}

pub(crate) fn load_config_from(path: &Path) -> Option<VaultConfig> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 64 * 1024 {
        return None;
    }
    let raw = fs::read_to_string(path).ok()?;
    let cfg: VaultConfig = serde_json::from_str(&raw).ok()?;
    if cfg.url.trim().is_empty() || cfg.token.trim().len() < 16 {
        return None;
    }
    Some(cfg)
}

pub(crate) fn read_sync_state(root: &Path) -> Option<LocalSyncState> {
    let path = root.join(SYNC_STATE_REL);
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

pub(crate) fn write_sync_state(root: &Path, state: &LocalSyncState) {
    let path = root.join(SYNC_STATE_REL);
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(bytes) = serde_json::to_vec(state) {
        let _ = atomic_write(&path, &bytes);
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// Every file Atomic uploads must be able to come back, with room for the response headers.
const MAX_VAULT_RESPONSE_BYTES: u64 = MAX_UPLOAD_FILE_BYTES + 1024 * 1024;

pub(crate) fn is_private_or_tailscale_ip(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            let is_tailscale_cgnat = a == 100 && (b & 0b1100_0000) == 64;
            v4.is_loopback() || v4.is_private() || is_tailscale_cgnat
        }
        std::net::IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_private_or_tailscale_ip(std::net::IpAddr::V4(v4));
            }
            let is_ula = (v6.segments()[0] & 0xfe00) == 0xfc00;
            v6.is_loopback() || is_ula
        }
    }
}

fn has_header_ctl(s: &str) -> bool {
    s.chars().any(|c| matches!(c, '\r' | '\n' | '\0'))
}

fn parse_http_url(raw: &str) -> Result<(String, u16, String), String> {
    let trimmed = raw.trim().trim_end_matches('/');
    if has_header_ctl(trimmed) || trimmed.chars().any(char::is_whitespace) {
        return Err("Vault URL contains invalid control or whitespace characters".into());
    }
    let rest = trimmed
        .strip_prefix("http://")
        .ok_or_else(|| format!("Vault URL must use http:// on private Tailscale/LAN: {trimmed}"))?;
    let (host_port, base_path) = match rest.find('/') {
        Some(ix) => (&rest[..ix], rest[ix..].trim_end_matches('/').to_owned()),
        None => (rest, String::new()),
    };
    if host_port.contains('@') {
        return Err("Vault URL must not embed credentials".into());
    }
    let (host, port) = if let Some(after_open) = host_port.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            return Err("Invalid IPv6 host in vault URL".into());
        };
        let ipv6 = after_open[..close].to_owned();
        let trailing = &after_open[close + 1..];
        let port = if trailing.is_empty() {
            80
        } else if let Some(p) = trailing.strip_prefix(':') {
            p.parse::<u16>()
                .map_err(|_| format!("Invalid vault port: {p}"))?
        } else {
            return Err(format!("Invalid vault host/port: {host_port}"));
        };
        (ipv6, port)
    } else {
        match host_port.rsplit_once(':') {
            Some((h, p)) => (
                h.to_owned(),
                p.parse::<u16>()
                    .map_err(|_| format!("Invalid vault port: {p}"))?,
            ),
            None => (host_port.to_owned(), 80),
        }
    };
    if host.is_empty() || has_header_ctl(&host) || has_header_ctl(&base_path) {
        return Err("Vault URL missing or invalid host".into());
    }
    Ok((host, port, base_path))
}

struct HttpResp {
    status: u16,
    body: Vec<u8>,
}

fn http_request(
    cfg: &VaultConfig,
    method: &str,
    endpoint: &str,
    body: Option<&[u8]>,
    content_type: Option<&str>,
) -> Result<HttpResp, String> {
    let token = cfg.token.trim();
    if has_header_ctl(method)
        || has_header_ctl(endpoint)
        || has_header_ctl(token)
        || content_type.is_some_and(has_header_ctl)
    {
        return Err("Vault HTTP request contains invalid CR/LF/NUL characters".into());
    }
    let (host, port, base_path) = parse_http_url(&cfg.url)?;
    let addrs: Vec<std::net::SocketAddr> = format!("{host}:{port}")
        .to_socket_addrs()
        .map_err(|e| format!("Vault DNS/addr error: {e}"))?
        .collect();
    if addrs.is_empty() {
        return Err(format!("Cannot resolve vault host {host}:{port}"));
    }
    if let Some(public_addr) = addrs.iter().find(|a| !is_private_or_tailscale_ip(a.ip())) {
        return Err(format!(
            "Refusing plaintext http:// vault request to non-private IP {}",
            public_addr.ip()
        ));
    }
    let addr = addrs[0];

    let mut stream =
        TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(|e| format!("Vault unreachable: {e}"))?;
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let payload = body.unwrap_or(&[]);
    let full_path = format!("{base_path}{endpoint}");
    let mut header = format!(
        "{method} {full_path} HTTP/1.1\r\nHost: {host}:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\nConnection: close\r\n",
        payload.len()
    );
    if let Some(ct) = content_type {
        header.push_str(&format!("Content-Type: {ct}\r\n"));
    }
    header.push_str("\r\n");

    stream
        .write_all(header.as_bytes())
        .map_err(|e| format!("Vault write header failed: {e}"))?;
    if !payload.is_empty() {
        stream
            .write_all(payload)
            .map_err(|e| format!("Vault write body failed: {e}"))?;
    }
    let _ = stream.flush();

    let mut raw = Vec::new();
    stream
        .take(MAX_VAULT_RESPONSE_BYTES + 1)
        .read_to_end(&mut raw)
        .map_err(|e| format!("Vault read failed: {e}"))?;
    if raw.len() as u64 > MAX_VAULT_RESPONSE_BYTES {
        return Err(format!(
            "Vault response exceeded {} byte limit",
            MAX_VAULT_RESPONSE_BYTES
        ));
    }
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "Malformed HTTP response from vault".to_string())?;
    let head_str = std::str::from_utf8(&raw[..sep]).map_err(|_| "Invalid UTF-8 in vault headers")?;
    let status_line = head_str.lines().next().unwrap_or("");
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("Invalid HTTP status line: {status_line}"))?;
    let body_bytes = raw[sep + 4..].to_vec();
    Ok(HttpResp {
        status,
        body: body_bytes,
    })
}

fn is_syncable_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.len() > 512 || rel.contains('\\') || rel.starts_with('/') {
        return false;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..") {
        return false;
    }
    // Windows and macOS don't tell capitals apart, so `.Git` is the same folder there.
    if matches!(
        parts[0].to_ascii_lowercase().as_str(),
        ".atomic-history"
            | ".atomic-generated"
            | ".atomic-session"
            | ".atomic-branches"
            | "node_modules"
            | "target"
    ) || parts.iter().any(|p| p.eq_ignore_ascii_case(".git"))
    {
        return false;
    }
    let lower = rel.to_ascii_lowercase();
    if lower.ends_with(".lock")
        || lower.ends_with(".tmp")
        || lower.ends_with(".mov")
        || lower.ends_with(".mp4")
        || lower.ends_with(".webm")
        || lower.ends_with(".ds_store")
    {
        return false;
    }
    true
}

fn collect_project_files(
    root: &Path,
) -> Result<(BTreeMap<String, VaultFileEntry>, BTreeMap<String, Vec<u8>>), String> {
    let mut entries = BTreeMap::new();
    let mut blobs = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let rd = fs::read_dir(&dir).map_err(|e| format!("Scan {}: {e}", dir.display()))?;
        for item in rd.flatten() {
            let path = item.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            let Ok(rel_path) = path.strip_prefix(root) else {
                continue;
            };
            let rel = rel_path.to_string_lossy().replace('\\', "/");
            if meta.is_dir() {
                let first = rel.split('/').next().unwrap_or("");
                if matches!(
                    first,
                    ".atomic-history"
                        | ".atomic-generated"
                        | ".atomic-session"
                        | ".atomic-branches"
                        | ".git"
                        | "node_modules"
                        | "target"
                ) {
                    continue;
                }
                stack.push(path);
            } else if meta.is_file() && meta.len() <= MAX_UPLOAD_FILE_BYTES && is_syncable_rel_path(&rel) {
                let Ok(bytes) = fs::read(&path) else {
                    continue;
                };
                let sha = sha256_hex(&bytes);
                let size = bytes.len() as u64;
                entries.insert(rel, VaultFileEntry { sha256: sha.clone(), size });
                blobs.entry(sha).or_insert(bytes);
            }
        }
    }
    if !entries.contains_key("atomic.json") {
        return Err("Project folder missing atomic.json".into());
    }
    Ok((entries, blobs))
}

fn put_blob(cfg: &VaultConfig, sha: &str, bytes: &[u8]) -> Result<(), String> {
    let resp = http_request(
        cfg,
        "PUT",
        &format!("/v1/blobs/{sha}"),
        Some(bytes),
        Some("application/octet-stream"),
    )?;
    if resp.status == 200 {
        Ok(())
    } else {
        Err(format!(
            "PUT blob {sha} failed ({}): {}",
            resp.status,
            String::from_utf8_lossy(&resp.body)
        ))
    }
}

fn is_sha(sha: &str) -> bool {
    sha.len() == 64 && sha.bytes().all(|b| b.is_ascii_hexdigit())
}

fn get_blob(cfg: &VaultConfig, sha: &str) -> Result<Vec<u8>, String> {
    if !is_sha(sha) {
        return Err("The Vault sent an invalid checksum".into());
    }
    let resp = http_request(cfg, "GET", &format!("/v1/blobs/{sha}"), None, None)?;
    if resp.status != 200 {
        return Err(format!("GET blob {sha} failed ({})", resp.status));
    }
    let actual = sha256_hex(&resp.body);
    if actual != sha {
        return Err(format!("Blob checksum mismatch for {sha}"));
    }
    Ok(resp.body)
}

fn check_project_id(project_id: &str) -> Result<(), String> {
    if crate::recent::is_safe_project_id(project_id) {
        Ok(())
    } else {
        Err("This project's id has characters the Vault can't use".into())
    }
}

/// A path that stays inside its folder. Windows gives extra meaning to some names, so there
/// those don't count.
fn is_plain_rel_path(rel: &str, windows: bool) -> bool {
    !rel.is_empty()
        && rel.len() <= 512
        && rel.split('/').all(|part| {
            let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_lowercase();
            !matches!(part, "" | "." | "..")
                && !part.contains('\\')
                && !part.chars().any(char::is_control)
                && !(windows
                    && (part.ends_with(['.', ' '])
                        || part.contains([':', '*', '?', '"', '<', '>', '|'])
                        || crate::pages::is_windows_reserved_stem(&stem)))
        })
        && Path::new(rel).components().all(|c| matches!(c, Component::Normal(_)))
}

/// Refuses a manifest for another project, or one that names files outside the project folder.
fn check_manifest(manifest: &VaultManifest, project_id: &str) -> Result<(), String> {
    if manifest.project_id != project_id {
        return Err("The Vault answered with another project".into());
    }
    for (rel, entry) in &manifest.files {
        if !is_plain_rel_path(rel, cfg!(windows)) {
            return Err(format!("The Vault has a file with an unsafe name, so nothing was changed here: {rel:?}"));
        }
        if !is_sha(&entry.sha256) {
            return Err("The Vault sent an invalid checksum".into());
        }
    }
    Ok(())
}

fn get_manifest(cfg: &VaultConfig, project_id: &str, rev: Option<u64>) -> Result<VaultManifest, String> {
    check_project_id(project_id)?;
    let ep = match rev {
        Some(r) => format!("/v1/projects/{project_id}?rev={r}"),
        None => format!("/v1/projects/{project_id}"),
    };
    let resp = http_request(cfg, "GET", &ep, None, None)?;
    if resp.status != 200 {
        return Err(format!("GET manifest {project_id} failed ({})", resp.status));
    }
    let manifest = serde_json::from_slice(&resp.body).map_err(|e| format!("Invalid vault manifest: {e}"))?;
    check_manifest(&manifest, project_id)?;
    Ok(manifest)
}

pub(crate) fn fetch_index(cfg: &VaultConfig) -> Result<Vec<VaultProjectSummary>, String> {
    let resp = http_request(cfg, "GET", "/v1/index", None, None)?;
    if resp.status != 200 {
        return Err(format!("Vault index failed ({})", resp.status));
    }
    #[derive(Deserialize)]
    struct IndexResp {
        #[serde(default)]
        projects: Vec<VaultProjectSummary>,
    }
    let mut idx: IndexResp =
        serde_json::from_slice(&resp.body).map_err(|e| format!("Invalid vault index JSON: {e}"))?;

    idx.projects.retain(|p| crate::recent::is_safe_project_id(&p.project_id));

    // Warm missing Home thumbnails from Vault blobs (<= 256 KB each) so remote projects render immediately!
    if !cfg!(test) {
        for p in &idx.projects {
            if p.thumb_sha256.len() == 64
                && let Some(tpath) = crate::recent::thumb_path_for(&p.project_id)
            {
                let needs = fs::read(&tpath)
                    .map(|b| sha256_hex(&b) != p.thumb_sha256)
                    .unwrap_or(true);
                if needs
                    && let Ok(bytes) = get_blob(cfg, &p.thumb_sha256)
                    && bytes.len() <= 256 * 1024
                {
                    if let Some(parent) = tpath.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = atomic_write(&tpath, &bytes);
                }
            }
        }
    }
    Ok(idx.projects)
}

fn safe_folder_name(name: &str, fallback_id: &str) -> String {
    let mut out = String::new();
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, ' ' | '-' | '_' | '.') {
            out.push(ch);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
        if out.len() >= 64 {
            break;
        }
    }
    // Dots and spaces at either end are special to some systems, together as well.
    let trimmed = out.trim_matches([' ', '.']).to_owned();
    if trimmed.is_empty() {
        format!("Project-{}", short_id(fallback_id, 16))
    } else if is_plain_rel_path(&trimmed, true) {
        trimmed
    } else {
        format!("Project-{trimmed}")
    }
}

/// The start of a project id, with only characters that are safe in a folder name.
fn short_id(id: &str, len: usize) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(len).collect()
}

pub(crate) fn local_target_dir_for(cfg: &VaultConfig, summary: &VaultProjectSummary) -> PathBuf {
    let base_dir = if !cfg.library_dir.as_os_str().is_empty() {
        cfg.library_dir.clone()
    } else {
        crate::recent::app_data_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join("Projects")
    };
    let folder = safe_folder_name(&summary.name, &summary.project_id);
    let candidate = base_dir.join(&folder);
    let atomic_file = candidate.join("atomic.json");
    if atomic_file.is_file()
        && let Ok(raw) = fs::read_to_string(&atomic_file)
        && let Ok(sc) = serde_json::from_str::<Scene>(&raw)
        && !sc.project_id.is_empty()
        && sc.project_id != summary.project_id
    {
        return base_dir.join(format!("{folder}-{}", short_id(&summary.project_id, 6)));
    }
    candidate
}

fn project_name_for(root: &Path) -> String {
    root.file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Untitled")
        .to_owned()
}

/// One sync at a time per project, across threads and across Atomic processes. Held until dropped.
/// A folder that can't be locked still syncs.
fn sync_lock(root: &Path) -> Option<fs::File> {
    let dir = root.join(".atomic-session");
    fs::create_dir_all(&dir).ok()?;
    let file = fs::File::options().create(true).write(true).truncate(false).open(dir.join("vault.lock")).ok()?;
    file.lock().ok()?;
    Some(file)
}

fn sha_on_disk(path: &Path) -> Option<String> {
    fs::read(path).ok().map(|b| sha256_hex(&b))
}

/// What pushes had to say about two versions, by project folder, until a window shows it. Saves
/// push in the background, so there is nobody to return it to.
static NOTES: Mutex<BTreeMap<PathBuf, String>> = Mutex::new(BTreeMap::new());

fn note(root: &Path, text: String) {
    NOTES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(root.to_owned(), text);
}

/// The message about the project in `root`, once.
pub(crate) fn take_note(root: &Path) -> Option<String> {
    NOTES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(root)
}

/// The same for the project of an open page. Cheap enough for every frame.
pub(crate) fn take_note_for(file: &Path) -> Option<String> {
    if NOTES.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_empty() {
        return None;
    }
    take_note(&crate::pages::project_root_for(file)?)
}

/// One file a sync wants to write.
struct Change {
    rel: String,
    /// Checksum of the file the sync read, `None` when there was none.
    before: Option<String>,
    /// New contents, `None` to leave the file here alone.
    write: Option<Vec<u8>>,
    /// The Vault's version, when it could not be merged in full.
    copy: Option<Vec<u8>>,
}

/// Writes every change, if all those files are still as the sync read them. A save that landed
/// meanwhile is newer work, so then nothing is written and the next sync merges it.
fn apply_changes(root: &Path, changes: &[Change]) -> Result<(), String> {
    if changes.is_empty() {
        return Ok(());
    }
    let _lock = crate::pack::SaveLock::acquire(&root.join(".atomic-history"), "The project is being saved. Try syncing again.")?;
    let _pages = if changes.iter().any(|c| c.rel == crate::pages::MANIFEST_FILE) {
        Some(crate::pages::lock_manifest(root)?)
    } else {
        None
    };
    for change in changes {
        let path = root.join(&change.rel);
        crate::pages::reject_links_inside(root, &path)?;
        if sha_on_disk(&path) != change.before {
            return Err("The project was saved during the sync, so your copy was kept.".into());
        }
    }
    for Change { rel, copy, .. } in changes {
        if let Some(bytes) = copy {
            // A page's other version goes where Versions lists it.
            let kept = if rel.starts_with("pages/") {
                atomic_write(&crate::history::new_path(&root.join(rel), "vault-conflict"), bytes)
            } else {
                crate::reconcile::keep_copy(root, "conflicts", rel, bytes).map(drop)
            };
            kept.map_err(|e| format!("Not synced. Could not keep a copy of the Vault's {rel}: {e}"))?;
        }
    }
    for Change { rel, write, .. } in changes {
        if let Some(bytes) = write {
            let path = root.join(rel);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            atomic_write(&path, bytes).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

fn is_scene(rel: &str) -> bool {
    rel == "atomic.json" || (rel.starts_with("pages/") && rel.ends_with(".json"))
}

fn read_scene(root: &Path, bytes: &[u8]) -> Result<Scene, String> {
    let mut scene: Scene = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    scene.root = Some(root.to_path_buf());
    Ok(scene)
}

/// Refuses a file from the Vault that Atomic could not open.
fn check_incoming(root: &Path, rel: &str, bytes: &[u8]) -> Result<(), String> {
    let checked = if is_scene(rel) {
        read_scene(root, bytes).map(drop)
    } else if rel == "style.json" {
        serde_json::from_slice::<StylePack>(bytes).map(drop).map_err(|e| e.to_string())
    } else if rel == crate::pages::MANIFEST_FILE {
        serde_json::from_slice::<crate::pages::PageManifest>(bytes)
            .map_err(|e| e.to_string())
            .and_then(|list| list.pages.iter().try_for_each(|p| crate::pages::validate_page_file(&p.file)))
    } else {
        Ok(())
    };
    checked.map_err(|e| format!("The Vault's {rel} can't be read, so nothing was changed here. ({e})"))
}

/// Merges one file both sides changed. True when a clash left something of `theirs` out. `None`
/// when the two can't be merged at all.
fn merge_file(root: &Path, rel: &str, base: Option<&[u8]>, mine: &[u8], theirs: &[u8]) -> Option<(Vec<u8>, bool)> {
    fn read<T: serde::de::DeserializeOwned>(bytes: &[u8]) -> Option<T> {
        serde_json::from_slice(bytes).ok()
    }
    let pretty = |v: serde_json::Result<Vec<u8>>| v.ok();
    if is_scene(rel) {
        let (mine_scene, theirs) = (read_scene(root, mine).ok()?, read_scene(root, theirs).ok()?);
        if crate::reconcile::same(&mine_scene, &theirs) {
            return Some((mine.to_vec(), false));
        }
        let base = read_scene(root, base?).ok()?;
        // Font lookups are per thread, and the merged page is checked with them.
        crate::lettering::register_project_fonts(root);
        let merged = crate::reconcile::merge(&base, &mine_scene, &theirs).ok()?;
        return Some((pretty(serde_json::to_vec_pretty(&merged))?, false));
    }
    // Without the last synced version nothing counts as removed, so both sides' items stay.
    match rel {
        "board.json" => {
            let load = |bytes| {
                read::<crate::moodboard::Board>(bytes).map(|mut board| {
                    board.sanitize();
                    board
                })
            };
            let base = base.and_then(load).unwrap_or_default();
            let (merged, clash) = crate::moodboard::merge(&base, &load(mine)?, &load(theirs)?);
            Some((pretty(serde_json::to_vec_pretty(&merged))?, clash))
        }
        "flow.json" => {
            let base = base.and_then(read).unwrap_or_default();
            let (merged, clash) = crate::journey::merge(&base, &read(mine)?, &read(theirs)?);
            merged.validate().ok()?;
            Some((pretty(serde_json::to_vec_pretty(&merged))?, clash))
        }
        crate::pages::MANIFEST_FILE => {
            let base = base.and_then(read).unwrap_or_default();
            let (merged, clash) = crate::pages::merge_manifests(&base, &read(mine)?, &read(theirs)?);
            Some((pretty(serde_json::to_vec_pretty(&merged))?, clash))
        }
        "style.json" => {
            let (merged, clash) = crate::reconcile::merge_json(Some(&read(base?)?), &read(mine)?, &read(theirs)?);
            let bytes = pretty(serde_json::to_vec_pretty(&merged))?;
            read::<StylePack>(&bytes)?;
            Some((bytes, clash))
        }
        _ => None,
    }
}

/// What the files were at the last sync. Empty when that is unknown, and then every file that
/// differs counts as changed on both sides.
fn last_synced(
    cfg: &VaultConfig,
    root: &Path,
    remote: &VaultManifest,
    base: Option<&VaultManifest>,
) -> BTreeMap<String, String> {
    let hashes = |m: &VaultManifest| m.files.iter().map(|(rel, e)| (rel.clone(), e.sha256.clone())).collect();
    let Some(state) = read_sync_state(root).filter(|st| st.project_id == remote.project_id && st.synced_rev > 0) else {
        return BTreeMap::new();
    };
    // A Vault that went back, or was started over, no longer has what was synced here.
    if remote.rev < state.synced_rev
        || (remote.rev == state.synced_rev
            && remote.files.iter().any(|(rel, e)| state.files.get(rel).is_some_and(|sha| *sha != e.sha256)))
    {
        return BTreeMap::new();
    }
    if !state.files.is_empty() {
        return state.files;
    }
    // Synced by an older Atomic, which only noted the revision.
    if let Some(base) = base.filter(|m| m.rev == state.synced_rev && check_manifest(m, &remote.project_id).is_ok()) {
        return hashes(base);
    }
    get_manifest(cfg, &remote.project_id, Some(state.synced_rev)).map(|m| hashes(&m)).unwrap_or_default()
}

enum Synced {
    /// The folder has everything now. The message says which files were kept in both versions.
    Merged(Option<String>),
    /// The artwork itself can't be merged. Nothing changed, except that the Vault's version is a
    /// branch to review.
    Review(String),
}

/// Brings the Vault's version into the folder. Files only the Vault changed are replaced, files
/// only changed here stay, and files both changed are merged or kept in both versions.
fn bring_in(
    cfg: &VaultConfig,
    root: &Path,
    remote: &VaultManifest,
    base: Option<&VaultManifest>,
) -> Result<Synced, String> {
    if !remote.files.contains_key("atomic.json") {
        return Err("Remote manifest missing atomic.json".into());
    }
    let read_local = |rel: &str| {
        let path = root.join(rel);
        crate::pages::reject_links_inside(root, &path)?;
        match fs::read(&path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("Can't read {}: {e}", path.display())),
        }
    };
    let mut known = BTreeMap::new();
    if let Some(bytes) = read_local("atomic.json")? {
        let scene = read_scene(root, &bytes)
            .map_err(|e| format!("The project in {} can't be read, so it was left as it is. ({e})", root.display()))?;
        let id = scene.project_id.trim();
        if !id.is_empty() && id != remote.project_id {
            return Err(format!("{} holds another project, so nothing was changed.", root.display()));
        }
        known = last_synced(cfg, root, remote, base);
    }

    let mut changes: Vec<Change> = Vec::new();
    // Artwork first: when that needs a review, the rest waits for it.
    let main = remote.files.iter().filter(|(rel, _)| *rel == "atomic.json");
    for (rel, entry) in main.chain(remote.files.iter().filter(|(rel, _)| *rel != "atomic.json")) {
        if !is_syncable_rel_path(rel) {
            continue;
        }
        let mine = read_local(rel)?;
        let before = mine.as_deref().map(sha256_hex);
        let was = known.get(rel);
        if before.as_ref() == Some(&entry.sha256) || was == Some(&entry.sha256) {
            // The same, or only changed or removed here.
            continue;
        }
        let theirs = get_blob(cfg, &entry.sha256)?;
        check_incoming(root, rel, &theirs)?;
        let Some(mine) = mine.filter(|_| before.as_ref() != was) else {
            changes.push(Change { rel: rel.clone(), before, write: Some(theirs), copy: None });
            continue;
        };
        let last = was.and_then(|sha| get_blob(cfg, sha).ok());
        let merged = merge_file(root, rel, last.as_deref(), &mine, &theirs);
        if merged.is_none() && rel == "atomic.json" {
            if review_as_branch(cfg, root, remote, theirs)? {
                return Ok(Synced::Review(format!(
                    "The Vault has a different version of this project. Yours was kept. Review theirs in Branches ({}). Syncing continues after that.",
                    conflict_branch(remote.rev)
                )));
            }
            // That version was reviewed here already, so what is here now is the answer to it.
            continue;
        }
        let (write, clash) = merged.map_or((None, true), |(bytes, clash)| (Some(bytes), clash));
        changes.push(Change {
            rel: rel.clone(),
            before,
            write: write.filter(|bytes| *bytes != mine),
            copy: clash.then_some(theirs),
        });
    }
    apply_changes(root, &changes)?;

    let kept: Vec<&str> = changes.iter().filter(|c| c.copy.is_some()).map(|c| c.rel.as_str()).collect();
    let message = (!kept.is_empty()).then(|| {
        let place = match (kept.iter().any(|r| r.starts_with("pages/")), kept.iter().any(|r| !r.starts_with("pages/"))) {
            (true, false) => "that page's Versions",
            (true, true) => "that page's Versions and .atomic-history/conflicts",
            _ => ".atomic-history/conflicts",
        };
        format!("Changed here and in the Vault: {}. Yours was kept. The Vault's version is in {place}.", kept.join(", "))
    });
    write_sync_state(
        root,
        &LocalSyncState {
            project_id: remote.project_id.clone(),
            synced_rev: remote.rev,
            last_sync_ms: crate::encoding::now_ms(),
            files: remote.files.iter().map(|(rel, e)| (rel.clone(), e.sha256.clone())).collect(),
        },
    );
    Ok(Synced::Merged(message))
}

fn conflict_branch(rev: u64) -> String {
    format!("vault-conflict-r{rev}")
}

/// Adds the Vault's artwork as a branch, once. `false` when that branch was already accepted or
/// dismissed.
fn review_as_branch(cfg: &VaultConfig, root: &Path, remote: &VaultManifest, artwork: Vec<u8>) -> Result<bool, String> {
    let id = conflict_branch(remote.rev);
    let scene = read_scene(root, &artwork)?;
    let style = match remote.files.get("style.json") {
        Some(e) => serde_json::from_slice::<StylePack>(&get_blob(cfg, &e.sha256)?).map_err(|e| e.to_string())?,
        None => crate::pack::editorial_warm(),
    };
    let lock = crate::branches::lock(root)?;
    let existing = crate::branches::load_existing(root, &id)?;
    if let Some(branch) = existing.filter(|b| b.base_project_id == remote.project_id) {
        return Ok(branch.status == crate::branches::BranchStatus::Pending);
    }
    let by = if remote.updated_by.is_empty() { "Vault" } else { &remote.updated_by };
    let branch = crate::branches::BranchFile {
        schema_version: 1,
        id,
        status: crate::branches::BranchStatus::Pending,
        base_project_id: remote.project_id.clone(),
        provenance: Some(crate::branches::ActorProvenance {
            actor: by.to_owned(),
            ticket: None,
            run_id: None,
            summary: Some(format!("Vault conflict from rev {} — review in Branches to accept or dismiss", remote.rev)),
        }),
        scene,
        style,
        taste_conflicts: Vec::new(),
        updated_at_ms: crate::encoding::now_ms(),
    };
    crate::branches::save_branch_locked(root, &branch, &lock)?;
    Ok(true)
}

pub(crate) fn push_project(
    cfg: &VaultConfig,
    root: &Path,
    provider: Option<&str>,
) -> Result<u64, String> {
    let atomic_path = root.join("atomic.json");
    if !atomic_path.is_file() {
        return Err("Missing atomic.json".into());
    }
    let _sync = sync_lock(root);
    let scene_raw = fs::read(&atomic_path).map_err(|e| e.to_string())?;
    let scene: Scene = serde_json::from_slice(&scene_raw).map_err(|e| e.to_string())?;
    let pid = scene.project_id.trim().to_owned();
    if pid.is_empty() {
        return Err("Project has empty projectId".into());
    }
    check_project_id(&pid)?;

    let mut base_rev = read_sync_state(root)
        .filter(|st| st.project_id == pid)
        .map_or(0, |st| st.synced_rev);

    for _attempt in 0..3 {
        let (files, mut blobs) = collect_project_files(root)?;
        let mut thumb_sha = String::new();
        if !cfg!(test)
            && let Some(tpath) = crate::recent::thumb_path_for(&pid)
            && let Ok(tbytes) = fs::read(&tpath)
            && !tbytes.is_empty()
            && tbytes.len() <= 256 * 1024
        {
            let sha = sha256_hex(&tbytes);
            thumb_sha = sha.clone();
            blobs.entry(sha).or_insert(tbytes);
        }
        let manifest_pages = crate::pages::load_manifest(root);
        let req_body = serde_json::json!({
            "name": project_name_for(root),
            "baseRev": base_rev,
            "updatedBy": cfg.device_name,
            "provider": provider.unwrap_or(""),
            "pageCount": manifest_pages.pages.len(),
            "thumbSha256": thumb_sha,
            "files": files,
        });
        let req_bytes = serde_json::to_vec(&req_body).map_err(|e| e.to_string())?;
        let resp = http_request(
            cfg,
            "POST",
            &format!("/v1/projects/{pid}/push"),
            Some(&req_bytes),
            Some("application/json"),
        )?;
        match resp.status {
            200 => {
                let v: serde_json::Value =
                    serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
                let rev = v.get("rev").and_then(|x| x.as_u64()).unwrap_or(base_rev);
                write_sync_state(
                    root,
                    &LocalSyncState {
                        project_id: pid,
                        synced_rev: rev,
                        last_sync_ms: crate::encoding::now_ms(),
                        files: files.into_iter().map(|(rel, e)| (rel, e.sha256)).collect(),
                    },
                );
                return Ok(rev);
            }
            202 => {
                let v: serde_json::Value =
                    serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
                let missing = v
                    .get("missingBlobs")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default();
                for item in missing {
                    if let Some(sha) = item.as_str()
                        && let Some(data) = blobs.get(sha)
                    {
                        put_blob(cfg, sha, data)?;
                    }
                }
            }
            409 => {
                let v: serde_json::Value =
                    serde_json::from_slice(&resp.body).map_err(|e| e.to_string())?;
                let current: VaultManifest = serde_json::from_value(
                    v.get("current").cloned().unwrap_or(serde_json::Value::Null),
                )
                .map_err(|e| format!("Invalid conflict manifest: {e}"))?;
                check_manifest(&current, &pid)?;
                let base_m: Option<VaultManifest> = v
                    .get("base")
                    .filter(|b| !b.is_null())
                    .and_then(|b| serde_json::from_value(b.clone()).ok());
                match bring_in(cfg, root, &current, base_m.as_ref())? {
                    Synced::Merged(message) => {
                        if let Some(message) = message {
                            note(root, message);
                        }
                        base_rev = current.rev;
                    }
                    Synced::Review(message) => {
                        note(root, message);
                        return Err(format!("Vault conflict saved as branch {}", conflict_branch(current.rev)));
                    }
                }
            }
            code => {
                return Err(format!(
                    "Vault push failed ({code}): {}",
                    String::from_utf8_lossy(&resp.body)
                ));
            }
        }
    }
    Err("Vault push exceeded retry limit".into())
}

/// Gets the newest version into `target_root`. The message says when both versions were kept.
pub(crate) fn pull_project(
    cfg: &VaultConfig,
    project_id: &str,
    target_root: &Path,
) -> Result<(PathBuf, u64, Option<String>), String> {
    let manifest = get_manifest(cfg, project_id, None)?;
    fs::create_dir_all(target_root).map_err(|e| format!("Create {}: {e}", target_root.display()))?;

    let _sync = sync_lock(target_root);
    let file = target_root.join("atomic.json");
    let message = match bring_in(cfg, target_root, &manifest, None)? {
        Synced::Merged(message) => message,
        Synced::Review(message) => {
            let state = read_sync_state(target_root).filter(|st| st.project_id == project_id);
            return Ok((file, state.map_or(0, |st| st.synced_rev), Some(message)));
        }
    };

    if !cfg!(test)
        && manifest.thumb_sha256.len() == 64
        && let Some(tpath) = crate::recent::thumb_path_for(project_id)
        && let Ok(tbytes) = get_blob(cfg, &manifest.thumb_sha256)
        && tbytes.len() <= 256 * 1024
    {
        if let Some(parent) = tpath.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = atomic_write(&tpath, &tbytes);
    }
    Ok((file, manifest.rev, message))
}

/// Returns true only when `root` should auto-sync to the Private Sync Vault on background edits.
/// Excludes OS temp dirs and arbitrary scratch/benchmark folders outside `Documents/Atomic Projects`,
/// unless the project already has a local Vault sync state (explicitly pushed/pulled before).
pub(crate) fn is_auto_vault_eligible(root: &Path) -> bool {
    if crate::recent::is_benchmark_or_scratch_path(root) {
        return false;
    }
    if read_sync_state(root).is_some() {
        return true;
    }
    let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) else {
        return false;
    };
    let projects_root = PathBuf::from(home).join("Documents").join("Atomic Projects");
    let norm_root = root.to_string_lossy().replace('\\', "/");
    let norm_proj = projects_root.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        let r = norm_root.to_ascii_lowercase();
        let p = norm_proj.to_ascii_lowercase();
        r == p || r.starts_with(&format!("{p}/"))
    } else {
        norm_root == norm_proj || norm_root.starts_with(&format!("{norm_proj}/"))
    }
}

/// Fire-and-forget background push to the configured Private Sync Vault (skips tests, temp dirs,
/// and non-opted-in folders outside `Documents/Atomic Projects`).
pub(crate) fn push_project_async(root: PathBuf, provider: Option<String>) {
    if cfg!(test) || !is_auto_vault_eligible(&root) {
        return;
    }
    let Some(cfg) = load_config() else {
        return;
    };
    if !cfg.auto_sync {
        return;
    }
    queue_push(root, provider, move |root, provider| {
        let _ = push_project(&cfg, root, provider);
    });
}

/// Projects being pushed now. The value is the provider of a save that arrived meanwhile.
static PUSHING: Mutex<BTreeMap<PathBuf, Option<Option<String>>>> = Mutex::new(BTreeMap::new());

/// Runs one push at a time per project. Saves made during a push share one push after it, which
/// reads the files again, so the newest save always goes last.
fn queue_push(root: PathBuf, provider: Option<String>, push: impl Fn(&Path, Option<&str>) + Send + 'static) {
    let pushing = || PUSHING.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    {
        let mut all = pushing();
        if let Some(waiting) = all.get_mut(&root) {
            *waiting = Some(provider);
            return;
        }
        all.insert(root.clone(), None);
    }
    let key = root.clone();
    let spawned = std::thread::Builder::new().name("atomic-vault-push".into()).spawn(move || {
        let mut provider = provider;
        loop {
            // A failed push must not leave this project marked as busy.
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| push(&root, provider.as_deref())));
            let mut all = pushing();
            match all.get_mut(&root).and_then(Option::take) {
                Some(next) => provider = next,
                None => {
                    all.remove(&root);
                    break;
                }
            }
        }
    });
    if spawned.is_err() {
        pushing().remove(&key);
    }
}

/// After a local project opens, pulls a newer Vault revision in the background. The open window
/// picks up the new files like any other outside edit. Sends a note when something was pulled.
pub(crate) fn pull_newer_async(atomic_file: &Path) -> Option<Receiver<String>> {
    if cfg!(test) || crate::recent::is_temp_path(atomic_file) {
        return None;
    }
    let cfg = load_config()?;
    if !cfg.auto_sync {
        return None;
    }
    Some(pull_newer_with(cfg, atomic_file.to_owned()))
}

fn pull_newer_with(cfg: VaultConfig, atomic_file: PathBuf) -> Receiver<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let _ = std::thread::Builder::new().name("atomic-vault-pull".into()).spawn(move || {
        if let Some(note) = pull_newer(&cfg, &atomic_file) {
            let _ = tx.send(note);
        }
    });
    rx
}

fn pull_newer(cfg: &VaultConfig, atomic_file: &Path) -> Option<String> {
    let root = crate::pages::project_root_for(atomic_file)?;
    let raw = fs::read(&root.join("atomic.json")).ok()?;
    let scene: Scene = serde_json::from_slice(&raw).ok()?;
    let pid = scene.project_id.trim();
    if pid.is_empty() {
        return None;
    }
    let local_rev = read_sync_state(&root)
        .filter(|s| s.project_id == pid)
        .map_or(0, |s| s.synced_rev);
    let remote = get_manifest(cfg, pid, None).ok()?;
    if remote.rev > local_rev {
        return match pull_project(cfg, pid, &root) {
            Ok((_, rev, message)) => Some(message.unwrap_or_else(|| format!("Synced latest rev {rev} from Vault"))),
            Err(err) => Some(format!("The Vault has a newer version that was not synced. {err}")),
        };
    }
    None
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::scene::Node;
    use std::net::TcpListener;
    use std::sync::Arc;

    struct MockState {
        blobs: BTreeMap<String, Vec<u8>>,
        manifests: BTreeMap<String, Vec<VaultManifest>>,
    }

    pub(crate) fn spawn_mock_vault(token: &str) -> (String, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let url = format!("http://{addr}");
        let state = Arc::new(Mutex::new(MockState {
            blobs: BTreeMap::new(),
            manifests: BTreeMap::new(),
        }));
        let expected = format!("Bearer {token}");
        let handle = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut s = stream;
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                // Read headers first, then exact Content-Length bytes.
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let Ok(n) = s.read(&mut chunk) else { break };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none()
                        && let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let hdr = std::str::from_utf8(&buf[..pos]).unwrap_or("");
                        for line in hdr.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.trim().eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(he) = header_end
                        && buf.len() >= he + content_len
                    {
                        break;
                    }
                }
                let Some(he) = header_end else { continue };
                let hdr = std::str::from_utf8(&buf[..he - 4]).unwrap_or("");
                let mut lines = hdr.lines();
                let first = lines.next().unwrap_or("");
                let parts: Vec<&str> = first.split_whitespace().collect();
                if parts.len() < 2 {
                    continue;
                }
                let (method, path_q) = (parts[0], parts[1]);
                let auth_ok = lines.any(|l| {
                    l.split_once(':').is_some_and(|(k, v)| {
                        k.trim().eq_ignore_ascii_case("authorization") && v.trim() == expected
                    })
                });
                let body = &buf[he..he + content_len.min(buf.len() - he)];

                let reply = |s: &mut TcpStream, code: u16, data: &[u8]| {
                    let h = format!(
                        "HTTP/1.1 {code} OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        data.len()
                    );
                    let _ = s.write_all(h.as_bytes());
                    let _ = s.write_all(data);
                };

                if !auth_ok {
                    reply(&mut s, 401, br#"{"error":"unauthorized"}"#);
                    continue;
                }
                if path_q == "/v1/shutdown" {
                    reply(&mut s, 200, b"{}");
                    break;
                }
                let mut st = state.lock().unwrap();
                if method == "PUT" && path_q.starts_with("/v1/blobs/") {
                    let sha = &path_q["/v1/blobs/".len()..];
                    st.blobs.insert(sha.to_owned(), body.to_vec());
                    reply(&mut s, 200, br#"{"ok":true}"#);
                } else if method == "GET" && path_q.starts_with("/v1/blobs/") {
                    let sha = &path_q["/v1/blobs/".len()..];
                    if let Some(b) = st.blobs.get(sha) {
                        reply(&mut s, 200, b);
                    } else {
                        reply(&mut s, 404, b"{}");
                    }
                } else if method == "GET" && path_q == "/v1/index" {
                    let items: Vec<VaultProjectSummary> = st
                        .manifests
                        .values()
                        .filter_map(|v| v.last())
                        .map(|m| VaultProjectSummary {
                            project_id: m.project_id.clone(),
                            name: m.name.clone(),
                            rev: m.rev,
                            updated_at_ms: m.updated_at_ms,
                            updated_by: m.updated_by.clone(),
                            provider: m.provider.clone(),
                            page_count: m.page_count,
                            thumb_sha256: m.thumb_sha256.clone(),
                            file_count: m.files.len(),
                            total_bytes: m.files.values().map(|f| f.size).sum(),
                        })
                        .collect();
                    let raw = serde_json::to_vec(&serde_json::json!({ "projects": items })).unwrap();
                    reply(&mut s, 200, &raw);
                } else if method == "GET" && path_q.starts_with("/v1/projects/") {
                    let rest = &path_q["/v1/projects/".len()..];
                    let (pid, rev_q) = rest.split_once("?rev=").map_or((rest, None), |(a, b)| {
                        (a, b.parse::<u64>().ok())
                    });
                    let found = st.manifests.get(pid).and_then(|list| match rev_q {
                        Some(r) => list.iter().find(|m| m.rev == r),
                        None => list.last(),
                    });
                    if let Some(m) = found {
                        reply(&mut s, 200, &serde_json::to_vec(m).unwrap());
                    } else {
                        reply(&mut s, 404, b"{}");
                    }
                } else if method == "POST"
                    && path_q.starts_with("/v1/projects/")
                    && path_q.ends_with("/push")
                {
                    let pid = &path_q["/v1/projects/".len()..path_q.len() - "/push".len()];
                    let v: serde_json::Value = serde_json::from_slice(body).unwrap();
                    let base_rev = v["baseRev"].as_u64().unwrap_or(0);
                    let files: BTreeMap<String, VaultFileEntry> =
                        serde_json::from_value(v["files"].clone()).unwrap();
                    let cur_rev = st
                        .manifests
                        .get(pid)
                        .and_then(|l| l.last())
                        .map_or(0, |m| m.rev);
                    if cur_rev > 0 && base_rev != cur_rev {
                        let list = st.manifests.get(pid).unwrap();
                        let cur = list.last().unwrap().clone();
                        let base_m = list.iter().find(|m| m.rev == base_rev).cloned();
                        let raw = serde_json::to_vec(&serde_json::json!({
                            "error": "conflict",
                            "currentRev": cur_rev,
                            "current": cur,
                            "base": base_m,
                        }))
                        .unwrap();
                        reply(&mut s, 409, &raw);
                        continue;
                    }
                    let missing: Vec<String> = files
                        .values()
                        .map(|f| f.sha256.clone())
                        .filter(|sha| !st.blobs.contains_key(sha))
                        .collect();
                    if !missing.is_empty() {
                        let raw = serde_json::to_vec(
                            &serde_json::json!({ "ok": false, "missingBlobs": missing }),
                        )
                        .unwrap();
                        reply(&mut s, 202, &raw);
                        continue;
                    }
                    let next_rev = cur_rev + 1;
                    let m = VaultManifest {
                        project_id: pid.to_owned(),
                        name: v["name"].as_str().unwrap_or(pid).to_owned(),
                        rev: next_rev,
                        updated_at_ms: 1000 + next_rev,
                        updated_by: v["updatedBy"].as_str().unwrap_or("").to_owned(),
                        provider: v["provider"].as_str().unwrap_or("").to_owned(),
                        page_count: v["pageCount"].as_u64().unwrap_or(1) as usize,
                        thumb_sha256: v["thumbSha256"].as_str().unwrap_or("").to_owned(),
                        files,
                    };
                    st.manifests.entry(pid.to_owned()).or_default().push(m.clone());
                    let raw = serde_json::to_vec(
                        &serde_json::json!({ "ok": true, "rev": next_rev, "manifest": m }),
                    )
                    .unwrap();
                    reply(&mut s, 200, &raw);
                } else {
                    reply(&mut s, 404, b"{}");
                }
            }
        });
        (url, handle)
    }

    #[test]
    fn saves_during_a_push_share_one_later_push() {
        let root = PathBuf::from(format!("/vault-queue-{}", uuid::Uuid::new_v4()));
        let (began_tx, began) = std::sync::mpsc::channel();
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let gate = Arc::new(Mutex::new(gate));
        for n in 0..6 {
            let (began_tx, gate) = (began_tx.clone(), gate.clone());
            queue_push(root.clone(), Some(format!("save {n}")), move |_, provider| {
                began_tx.send(provider.unwrap().to_owned()).unwrap();
                gate.lock().unwrap().recv().unwrap();
            });
        }
        let wait = Duration::from_secs(20);
        assert_eq!(began.recv_timeout(wait).unwrap(), "save 0");
        go.send(()).unwrap();
        // The newest save goes last, and the four between it and the first are not pushed at all.
        assert_eq!(began.recv_timeout(wait).unwrap(), "save 5");
        go.send(()).unwrap();
        drop(began_tx);
        assert!(began.recv_timeout(wait).is_err());
    }

    /// Passes requests on to the mock vault, calling `on` with each request line first.
    pub(crate) fn spawn_proxy(target: &str, on: impl Fn(&str) + Send + 'static) -> String {
        let target = target.trim_start_matches("http://").to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut client in listener.incoming().flatten() {
                let mut buf = [0u8; 8192];
                let n = client.read(&mut buf).unwrap_or(0);
                on(String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or(""));
                let mut server = TcpStream::connect(&target).unwrap();
                server.write_all(&buf[..n]).unwrap();
                let _ = std::io::copy(&mut server, &mut client);
            }
        });
        url
    }

    #[test]
    fn opening_never_waits_for_the_vault_and_a_save_meanwhile_is_kept() {
        let token = "test-vault-secret-token-0123456789abcdef";
        let (url, _server) = spawn_mock_vault(token);
        let base = std::env::temp_dir().join(format!("atomic-vault-open-{}", uuid::Uuid::new_v4()));
        let (here, there) = (base.join("here"), base.join("there"));
        fs::create_dir_all(&here).unwrap();
        let cfg = |url: &str| VaultConfig {
            url: url.into(),
            token: token.into(),
            device_name: "Test".into(),
            library_dir: PathBuf::new(),
            auto_sync: true,
        };
        let file = here.join("atomic.json");
        let mut scene = Scene::default();
        scene.project_id = "feedfacefeedfacefeedfacefeedface".into();
        let save = |root: &Path, scene: &Scene| {
            fs::write(root.join("atomic.json"), serde_json::to_vec_pretty(scene).unwrap()).unwrap();
        };
        save(&here, &scene);
        push_project(&cfg(&url), &here, None).unwrap();
        pull_project(&cfg(&url), &scene.project_id, &there).unwrap();
        let id = scene.add(Node::new("Square", 10.0, 20.0));
        save(&there, &scene);
        push_project(&cfg(&url), &there, None).unwrap();
        let newer = fs::read(there.join("atomic.json")).unwrap();

        // The vault answers only when the test says so. Waiting here would hang until a time-out.
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let slow = spawn_proxy(&url, move |_| {
            let _ = gate.recv();
        });
        let note = pull_newer_with(cfg(&slow), file.clone());
        assert!(note.try_recv().is_err());
        assert_ne!(fs::read(&file).unwrap(), newer);
        drop(go);
        assert!(note.recv_timeout(Duration::from_secs(30)).unwrap().contains("rev 2"));
        assert_eq!(fs::read(&file).unwrap(), newer);

        // A third revision arrives, and the person saves while it is downloading.
        scene.nodes[id].x = 300.0;
        save(&there, &scene);
        push_project(&cfg(&url), &there, None).unwrap();
        let wanted = sha_on_disk(&there.join("atomic.json")).unwrap();
        scene.nodes[id].x = 640.0;
        let mine = serde_json::to_vec_pretty(&scene).unwrap();
        let (saved_file, saved) = (file.clone(), mine.clone());
        let busy = spawn_proxy(&url, move |line| {
            if line.contains(&wanted) {
                fs::write(&saved_file, &saved).unwrap();
            }
        });
        assert!(pull_project(&cfg(&busy), &scene.project_id, &here).is_err());
        assert_eq!(fs::read(&file).unwrap(), mine);
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn the_largest_upload_can_come_back() {
        let token = "test-vault-secret-token-0123456789abcdef";
        let (url, _server) = spawn_mock_vault(token);
        let cfg = VaultConfig {
            url,
            token: token.into(),
            device_name: "Test".into(),
            library_dir: PathBuf::new(),
            auto_sync: true,
        };
        let bytes = vec![7u8; MAX_UPLOAD_FILE_BYTES as usize];
        let sha = sha256_hex(&bytes);
        put_blob(&cfg, &sha, &bytes).unwrap();
        assert!(get_blob(&cfg, &sha).unwrap() == bytes);
    }

    #[test]
    fn vault_push_pull_and_three_way_reconcile_merge_disjoint_edits() {
        let token = "test-vault-secret-token-0123456789abcdef";
        let (url, server_handle) = spawn_mock_vault(token);
        let root_tmp = std::env::temp_dir().join(format!("atomic-vault-test-{}", uuid::Uuid::new_v4()));
        let pc_dir = root_tmp.join("pc-proj");
        let mac_dir = root_tmp.join("mac-proj");
        fs::create_dir_all(&pc_dir).unwrap();

        let cfg_pc = VaultConfig {
            url: url.clone(),
            token: token.into(),
            device_name: "PC".into(),
            library_dir: root_tmp.clone(),
            auto_sync: true,
        };
        let cfg_mac = VaultConfig {
            url: url.clone(),
            token: token.into(),
            device_name: "Mac".into(),
            library_dir: root_tmp.clone(),
            auto_sync: true,
        };

        // 1. PC creates project with two layers and pushes rev 1.
        let mut base = Scene::default();
        let a = base.add(Node::new("Square", 10.0, 20.0));
        let b = base.add(Node::new("Circle", 100.0, 40.0));
        let pid = base.project_id.clone();
        fs::write(pc_dir.join("atomic.json"), serde_json::to_vec_pretty(&base).unwrap()).unwrap();
        fs::write(
            pc_dir.join("style.json"),
            serde_json::to_vec_pretty(&crate::pack::editorial_warm()).unwrap(),
        )
        .unwrap();

        let rev1 = push_project(&cfg_pc, &pc_dir, Some("Claude")).unwrap();
        assert_eq!(rev1, 1);

        // 2. Mac fetches index and pulls project into fresh folder.
        let idx = fetch_index(&cfg_mac).unwrap();
        assert_eq!(idx.len(), 1);
        assert_eq!(idx[0].project_id, pid);
        assert_eq!(idx[0].rev, 1);
        let (mac_file, pulled_rev, _) = pull_project(&cfg_mac, &pid, &mac_dir).unwrap();
        assert_eq!(pulled_rev, 1);
        assert!(mac_file.is_file());

        // 3. Offline concurrent disjoint edits: PC moves Square `a`, Mac moves Circle `b`.
        let mut pc_scene: Scene = serde_json::from_slice(&fs::read(pc_dir.join("atomic.json")).unwrap()).unwrap();
        pc_scene.nodes[a].x = 55.0;
        fs::write(pc_dir.join("atomic.json"), serde_json::to_vec_pretty(&pc_scene).unwrap()).unwrap();
        let rev2 = push_project(&cfg_pc, &pc_dir, None).unwrap();
        assert_eq!(rev2, 2);

        let mut mac_scene: Scene = serde_json::from_slice(&fs::read(mac_dir.join("atomic.json")).unwrap()).unwrap();
        mac_scene.nodes[b].y = 140.0;
        fs::write(mac_dir.join("atomic.json"), serde_json::to_vec_pretty(&mac_scene).unwrap()).unwrap();

        // Mac pushes from baseRev=1 against currentRev=2 -> 409 -> automatic 3-way reconcile::merge -> rev 3!
        let rev3 = push_project(&cfg_mac, &mac_dir, None).unwrap();
        assert_eq!(rev3, 3);

        // Verify both PC's edit (a.x == 55) AND Mac's edit (b.y == 140) survived!
        let merged_mac: Scene = serde_json::from_slice(&fs::read(mac_dir.join("atomic.json")).unwrap()).unwrap();
        assert_eq!(merged_mac.nodes[a].x, 55.0);
        assert_eq!(merged_mac.nodes[b].y, 140.0);

        let _ = http_request(&cfg_pc, "GET", "/v1/shutdown", None, None);
        let _ = server_handle.join();
        let _ = fs::remove_dir_all(root_tmp);
    }

    const TOKEN: &str = "test-vault-secret-token-0123456789abcdef";

    fn test_cfg(url: &str, library: &Path) -> VaultConfig {
        VaultConfig {
            url: url.into(),
            token: TOKEN.into(),
            device_name: "Test".into(),
            library_dir: library.into(),
            auto_sync: true,
        }
    }

    fn put(root: &Path, rel: &str, value: &impl Serialize) {
        let path = root.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, serde_json::to_vec_pretty(value).unwrap()).unwrap();
    }

    fn get<T: serde::de::DeserializeOwned>(root: &Path, rel: &str) -> T {
        serde_json::from_slice(&fs::read(root.join(rel)).unwrap()).unwrap()
    }

    fn files_in(dir: PathBuf) -> Vec<PathBuf> {
        fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_file()).collect()
    }

    /// Two folders synced at revision 1: artwork, style, one extra page, a board and a flow.
    struct Pair {
        base: PathBuf,
        here: PathBuf,
        there: PathBuf,
        cfg: VaultConfig,
        id: String,
        layer: crate::scene::Id,
    }

    impl Pair {
        fn new() -> Self {
            let (url, _server) = spawn_mock_vault(TOKEN);
            let base = std::env::temp_dir().join(format!("atomic-vault-pair-{}", uuid::Uuid::new_v4()));
            let (here, there) = (base.join("here"), base.join("there"));
            let cfg = test_cfg(&url, &base);
            let mut scene = Scene::default();
            let layer = scene.add(Node::new("Square", 10., 20.));
            put(&there, "atomic.json", &scene);
            put(&there, "pages/about.json", &scene);
            put(&there, "style.json", &crate::pack::editorial_warm());
            let mut pages = crate::pages::PageManifest::default();
            pages.pages.push(page("about"));
            put(&there, "pages.json", &pages);
            let mut board = crate::moodboard::Board { version: 1, ..Default::default() };
            board.add_sticky(0., 0., crate::moodboard::STICKY_COLORS[0]);
            put(&there, "board.json", &board);
            put(&there, "flow.json", &crate::journey::JourneyGraph::default());
            fs::write(there.join("notes.txt"), "one").unwrap();
            push_project(&cfg, &there, None).unwrap();
            pull_project(&cfg, &scene.project_id, &here).unwrap();
            assert_eq!(sha_on_disk(&here.join("board.json")), sha_on_disk(&there.join("board.json")));
            Pair { base, here, there, cfg, id: scene.project_id.clone(), layer }
        }

        fn change<T: Serialize + serde::de::DeserializeOwned>(root: &Path, rel: &str, change: impl FnOnce(&mut T)) {
            let mut value: T = get(root, rel);
            change(&mut value);
            put(root, rel, &value);
        }

        fn pull(&self) -> String {
            pull_project(&self.cfg, &self.id, &self.here).unwrap().2.unwrap_or_default()
        }
    }

    impl Drop for Pair {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.base);
        }
    }

    fn page(id: &str) -> crate::pages::PageMeta {
        crate::pages::PageMeta {
            id: id.into(),
            name: id.into(),
            kind: crate::pages::PageKind::Canvas,
            file: format!("pages/{id}.json"),
            group: None,
        }
    }

    type Pack = StylePack;
    type Pages = crate::pages::PageManifest;
    type Mood = crate::moodboard::Board;
    type Flow = crate::journey::JourneyGraph;

    /// `push` true: the changes meet when this side pushes. False: when it pulls.
    fn both_sides_meet(push: bool) {
        let p = Pair::new();
        let color = crate::moodboard::STICKY_COLORS[1];
        Pair::change::<Scene>(&p.there, "pages/about.json", |s| {
            s.add(Node::new("Circle", 90., 0.));
        });
        Pair::change::<Pack>(&p.there, "style.json", |s| s.palette.accent = "#123456".into());
        Pair::change::<Pages>(&p.there, "pages.json", |m| m.pages.push(page("theirs")));
        put(&p.there, "pages/theirs.json", &get::<Scene>(&p.there, "atomic.json"));
        Pair::change::<Mood>(&p.there, "board.json", |b| drop(b.add_sticky(300., 0., color)));
        Pair::change::<Flow>(&p.there, "flow.json", |f| f.title = "Theirs".into());
        push_project(&p.cfg, &p.there, None).unwrap();

        Pair::change::<Pack>(&p.here, "style.json", |s| s.palette.ink = "#654321".into());
        Pair::change::<Pages>(&p.here, "pages.json", |m| {
            m.pages.push(page("ours"));
            m.active = "ours".into();
        });
        put(&p.here, "pages/ours.json", &get::<Scene>(&p.here, "atomic.json"));
        Pair::change::<Mood>(&p.here, "board.json", |b| drop(b.add_sticky(600., 0., color)));
        let flow_node = crate::journey::FlowNode {
            id: "ours".into(), kind: crate::journey::FlowNodeKind::Note, title: "Ours".into(), subtitle: None,
            frame_uid: None, route: None, x: 0., y: 0., captures: Default::default(),
        };
        Pair::change::<Flow>(&p.here, "flow.json", |f| f.nodes.push(flow_node));
        Pair::change::<Scene>(&p.here, "pages/about.json", |s| s.nodes[p.layer].x = 77.);
        fs::remove_file(p.here.join("notes.txt")).unwrap();

        let message = if push {
            assert_eq!(push_project(&p.cfg, &p.here, None).unwrap(), 3);
            take_note(&p.here).unwrap_or_default()
        } else {
            p.pull()
        };
        assert_eq!(message, "");
        let style: Pack = get(&p.here, "style.json");
        assert_eq!((style.palette.accent.as_str(), style.palette.ink.as_str()), ("#123456", "#654321"));
        let pages: Pages = get(&p.here, "pages.json");
        assert!(pages.find("theirs").is_some() && pages.find("ours").is_some() && pages.active == "ours");
        assert!(p.here.join("pages/theirs.json").is_file());
        assert_eq!(get::<Mood>(&p.here, "board.json").stickies.len(), 3);
        let flow: Flow = get(&p.here, "flow.json");
        assert_eq!((flow.title.as_str(), flow.nodes.len()), ("Theirs", 1));
        // Both sides changed the layer list or a layer of this page, in ways that fit together.
        let about: Scene = get(&p.here, "pages/about.json");
        assert_eq!((about.order.len(), about.nodes[p.layer].x), (2, 77.));
        assert!(!p.here.join("notes.txt").exists(), "a file removed here stays removed");
        assert!(files_in(p.here.join(".atomic-history/conflicts")).is_empty());
    }

    #[test]
    fn a_pull_merges_every_file_changed_on_both_sides() {
        both_sides_meet(false);
    }

    #[test]
    fn a_push_that_meets_newer_work_merges_every_file() {
        both_sides_meet(true);
    }

    #[test]
    fn what_cannot_merge_is_kept_in_both_versions() {
        let p = Pair::new();
        Pair::change::<Pack>(&p.there, "style.json", |s| s.palette.accent = "#111111".into());
        Pair::change::<Scene>(&p.there, "pages/about.json", |s| s.nodes[p.layer].x = 1.);
        fs::write(p.there.join("notes.txt"), "theirs").unwrap();
        push_project(&p.cfg, &p.there, None).unwrap();
        Pair::change::<Pack>(&p.here, "style.json", |s| s.palette.accent = "#222222".into());
        Pair::change::<Scene>(&p.here, "pages/about.json", |s| s.nodes[p.layer].x = 2.);
        fs::write(p.here.join("notes.txt"), "ours").unwrap();
        let ours: Vec<_> = ["pages/about.json", "notes.txt"].map(|f| fs::read(p.here.join(f)).unwrap()).into();

        let note = p.pull();
        assert_eq!(get::<Pack>(&p.here, "style.json").palette.accent, "#222222");
        assert_eq!(ours, ["pages/about.json", "notes.txt"].map(|f| fs::read(p.here.join(f)).unwrap()));
        let mut kept: Vec<_> = files_in(p.here.join(".atomic-history/conflicts")).iter().map(|f| fs::read(f).unwrap()).collect();
        kept.sort();
        let mut want = ["style.json", "notes.txt"].map(|f| fs::read(p.there.join(f)).unwrap());
        want.sort();
        assert_eq!(kept, want);
        let versions = crate::history::list(&p.here.join("pages/about.json"));
        assert_eq!(fs::read(&versions[0]).unwrap(), fs::read(p.there.join("pages/about.json")).unwrap());
        assert!(note.contains("style.json") && note.contains("notes.txt") && note.contains("Versions"), "{note}");

        // That was the answer to it: the next sync neither asks again nor adds copies.
        assert_eq!((p.pull().as_str(), files_in(p.here.join(".atomic-history/conflicts")).len()), ("", 2));
        assert_eq!(push_project(&p.cfg, &p.here, None).unwrap(), 3);
    }

    #[test]
    fn without_the_last_synced_version_nothing_here_is_replaced() {
        // No sync record at all, one from an older Atomic whose revision is gone, and a Vault
        // that was started over.
        for case in 0..3 {
            let p = Pair::new();
            let mut state = read_sync_state(&p.here).unwrap();
            Pair::change::<Scene>(&p.there, "atomic.json", |s| s.nodes[p.layer].x = 500.);
            Pair::change::<Pack>(&p.there, "style.json", |s| s.palette.accent = "#111111".into());
            push_project(&p.cfg, &p.there, None).unwrap();
            match case {
                0 => fs::remove_file(p.here.join(SYNC_STATE_REL)).unwrap(),
                1 => {
                    // Revision 1 becomes unknown: the record says 0 < rev < 2 but holds no files.
                    state.files.clear();
                    write_sync_state(&p.here, &state);
                }
                _ => {
                    state.synced_rev = 40;
                    write_sync_state(&p.here, &state);
                }
            }
            let cfg = if case == 1 {
                let url = spawn_gone(&p.cfg.url, "?rev=1");
                test_cfg(&url, &p.base)
            } else {
                p.cfg.clone()
            };
            Pair::change::<Scene>(&p.here, "atomic.json", |s| s.nodes[p.layer].y = 300.);
            let before = ["atomic.json", "style.json"].map(|f| fs::read(p.here.join(f)).unwrap());
            let (_, rev, message) = pull_project(&cfg, &p.id, &p.here).unwrap();
            assert_ne!(rev, 2, "case {case}");
            assert_eq!(before, ["atomic.json", "style.json"].map(|f| fs::read(p.here.join(f)).unwrap()), "case {case}");
            assert!(message.unwrap().contains("vault-conflict-r2"), "case {case}");
            let mut branch = crate::branches::load_branch(&p.here, "vault-conflict-r2").unwrap();
            assert_eq!(branch.scene.nodes[p.layer].x, 500.);

            // Work on the branch survives another sync, and an answer to it lets syncing go on.
            branch.scene.nodes[p.layer].x = 501.;
            crate::branches::save_branch(&p.here, &branch).unwrap();
            assert!(push_project(&cfg, &p.here, None).is_err());
            assert!(take_note_for(&p.here.join("pages/about.json")).unwrap().contains("vault-conflict-r2"));
            assert_eq!(crate::branches::load_branch(&p.here, "vault-conflict-r2").unwrap().scene.nodes[p.layer].x, 501.);
            branch.status = crate::branches::BranchStatus::Dismissed;
            crate::branches::save_branch(&p.here, &branch).unwrap();
            assert_eq!(push_project(&cfg, &p.here, None).unwrap(), 3, "case {case}");
            assert_eq!(before[0], fs::read(p.here.join("atomic.json")).unwrap());
        }
    }

    /// The mock vault, but requests with `needle` in them find nothing.
    fn spawn_gone(target: &str, needle: &'static str) -> String {
        let target = target.trim_start_matches("http://").to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut client in listener.incoming().flatten() {
                let target = target.clone();
                std::thread::spawn(move || {
                    let mut buf = vec![0u8; 65536];
                    let n = client.read(&mut buf).unwrap_or(0);
                    if String::from_utf8_lossy(&buf[..n]).lines().next().unwrap_or("").contains(needle) {
                        let _ = client.write_all(b"HTTP/1.1 404 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
                        return;
                    }
                    let mut server = TcpStream::connect(&target).unwrap();
                    server.write_all(&buf[..n]).unwrap();
                    let (mut up, mut from) = (server.try_clone().unwrap(), client.try_clone().unwrap());
                    std::thread::spawn(move || std::io::copy(&mut from, &mut up));
                    let _ = std::io::copy(&mut server, &mut client);
                    let _ = client.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        url
    }

    #[test]
    fn a_sync_waits_for_the_save_lock_and_leaves_other_or_damaged_projects_alone() {
        let p = Pair::new();
        Pair::change::<Scene>(&p.there, "atomic.json", |s| s.nodes[p.layer].x = 500.);
        fs::write(p.there.join("new.txt"), "new").unwrap();
        push_project(&p.cfg, &p.there, None).unwrap();
        let before = fs::read(p.here.join("atomic.json")).unwrap();
        let lock = crate::pack::SaveLock::acquire(&p.here.join(".atomic-history"), "busy").unwrap();
        assert!(pull_project(&p.cfg, &p.id, &p.here).is_err());
        assert!(fs::read(p.here.join("atomic.json")).unwrap() == before && !p.here.join("new.txt").exists());
        drop(lock);
        pull_project(&p.cfg, &p.id, &p.here).unwrap();
        assert_eq!(get::<Scene>(&p.here, "atomic.json").nodes[p.layer].x, 500.);

        let other = p.base.join("other");
        put(&other, "atomic.json", &Scene::default());
        let damaged = p.base.join("damaged");
        fs::create_dir_all(&damaged).unwrap();
        fs::write(damaged.join("atomic.json"), b"{bad").unwrap();
        for root in [other, damaged] {
            let before = fs::read(root.join("atomic.json")).unwrap();
            assert!(pull_project(&p.cfg, &p.id, &root).is_err());
            assert_eq!(fs::read(root.join("atomic.json")).unwrap(), before);
            assert!(!root.join("style.json").exists());
        }

        // A version from the Vault that can't be opened never lands.
        fs::write(p.there.join("pages/about.json"), b"{bad").unwrap();
        push_project(&p.cfg, &p.there, None).unwrap();
        let before = fs::read(p.here.join("pages/about.json")).unwrap();
        assert!(pull_project(&p.cfg, &p.id, &p.here).unwrap_err().contains("pages/about.json"));
        assert_eq!(fs::read(p.here.join("pages/about.json")).unwrap(), before);
    }

    #[test]
    fn nothing_from_the_vault_lands_outside_the_library() {
        let summary = |id: &str, name: &str| VaultProjectSummary { project_id: id.into(), name: name.into(), ..Default::default() };
        let library = std::env::temp_dir().join(format!("atomic-vault-names-{}", uuid::Uuid::new_v4()));
        let cfg = test_cfg("http://127.0.0.1:9", &library);
        for (id, name) in [("../../escape", "..."), ("../../escape", "Ω"), ("/etc", ""), ("a", "..\\.."), ("a", ". ."), ("a", "CON"), ("a", "nul.txt")] {
            let dir = local_target_dir_for(&cfg, &summary(id, name));
            assert_eq!(dir.parent(), Some(library.as_path()), "{id} {name}");
            let folder = dir.file_name().unwrap().to_str().unwrap().to_owned();
            assert!(is_plain_rel_path(&folder, true), "{folder}");
        }
        // The name is taken by another project.
        put(&library.join("Poster"), "atomic.json", &Scene::default());
        let dir = local_target_dir_for(&cfg, &summary("../../x", "Poster"));
        assert_eq!(dir.parent(), Some(library.as_path()));

        for id in ["../x", "a/b", "a?rev=1", "a b", "", "a#b"] {
            let target = library.join("target");
            assert!(pull_project(&cfg, id, &target).unwrap_err().contains("id"), "{id}");
            assert!(!target.exists());
        }

        let entry = VaultFileEntry { sha256: "a".repeat(64), size: 1 };
        let manifest = |id: &str, rel: &str, entry: &VaultFileEntry| VaultManifest {
            project_id: id.into(), name: "A".into(), rev: 1, updated_at_ms: 0, updated_by: String::new(), provider: String::new(),
            page_count: 1, thumb_sha256: String::new(), files: [(rel.to_owned(), entry.clone())].into(),
        };
        assert!(check_manifest(&manifest("a", "pages/a b.json", &entry), "a").is_ok());
        assert!(check_manifest(&manifest("b", "atomic.json", &entry), "a").is_err());
        let bad = VaultFileEntry { sha256: "../index".into(), size: 1 };
        assert!(check_manifest(&manifest("a", "atomic.json", &bad), "a").is_err());
        for rel in ["../a", "/a", "a/../../b", "a\\b", "a//b", "", "a/./b", "a\nb"] {
            assert!(check_manifest(&manifest("a", rel, &entry), "a").is_err(), "{rel:?}");
        }
        for rel in ["C:a", "a/nul", "a/COM1.txt", "a. ", "a./b"] {
            assert!(!is_plain_rel_path(rel, true), "{rel:?}");
        }
        for rel in [".Git/hooks/x", "a/.git/config", ".Atomic-History/x.json"] {
            assert!(!is_syncable_rel_path(rel), "{rel}");
        }
        let _ = fs::remove_dir_all(library);
    }

    #[cfg(unix)]
    #[test]
    fn a_pull_does_not_write_through_links() {
        let p = Pair::new();
        let outside = p.base.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::create_dir_all(p.there.join("assets")).unwrap();
        fs::write(p.there.join("assets/a.txt"), "a").unwrap();
        push_project(&p.cfg, &p.there, None).unwrap();
        std::os::unix::fs::symlink(&outside, p.here.join("assets")).unwrap();
        assert!(pull_project(&p.cfg, &p.id, &p.here).is_err());
        assert!(files_in(outside).is_empty());
    }

    #[test]
    fn auto_vault_eligibility_skips_scratch_and_temp_paths() {
        let scratch = std::env::temp_dir().join(format!("atomic-vault-elig-{}", uuid::Uuid::new_v4()));
        assert!(!is_auto_vault_eligible(&scratch));

        let fake_bench = PathBuf::from("/nonexistent/design-bench-v2/cat11-repair/project");
        assert!(!is_auto_vault_eligible(&fake_bench));

        // Projects inside Documents/Atomic Projects are eligible when home is set.
        if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
            let proj = PathBuf::from(home).join("Documents").join("Atomic Projects").join("Demo");
            assert!(is_auto_vault_eligible(&proj));
        }
    }
}
