//! Private Atomic Sync Vault client — Figma-like cross-device library sync on plain local folders.
//!
//! Zero external HTTP crates: uses pure `std::net::TcpStream` HTTP/1.1 over the user's private
//! Tailscale/LAN vault (configured strictly in device-local `<app-data>/vault.json`, never in git).
//! Supports content-addressed blob deduplication, thumbnail syncing, automatic background push on
//! save/MCP commit, pull-on-open, and 3-way `reconcile::merge` on concurrent offline edits.

use crate::pack::{StylePack, atomic_write};
use crate::scene::Scene;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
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

const MAX_VAULT_RESPONSE_BYTES: u64 = 8 * 1024 * 1024;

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
    if matches!(
        parts[0],
        ".atomic-history"
            | ".atomic-generated"
            | ".atomic-session"
            | ".atomic-branches"
            | ".git"
            | "node_modules"
            | "target"
    ) {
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

fn get_blob(cfg: &VaultConfig, sha: &str) -> Result<Vec<u8>, String> {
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

fn get_manifest(cfg: &VaultConfig, project_id: &str, rev: Option<u64>) -> Result<VaultManifest, String> {
    let ep = match rev {
        Some(r) => format!("/v1/projects/{project_id}?rev={r}"),
        None => format!("/v1/projects/{project_id}"),
    };
    let resp = http_request(cfg, "GET", &ep, None, None)?;
    if resp.status != 200 {
        return Err(format!("GET manifest {project_id} failed ({})", resp.status));
    }
    serde_json::from_slice(&resp.body).map_err(|e| format!("Invalid vault manifest: {e}"))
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
    let idx: IndexResp =
        serde_json::from_slice(&resp.body).map_err(|e| format!("Invalid vault index JSON: {e}"))?;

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
    let trimmed = out.trim().trim_matches('.').to_owned();
    if trimmed.is_empty() {
        fallback_id.chars().take(16).collect()
    } else {
        trimmed
    }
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
        let short: String = summary.project_id.chars().take(6).collect();
        return base_dir.join(format!("{folder}-{short}"));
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

fn try_reconcile_conflict(
    cfg: &VaultConfig,
    root: &Path,
    current_manifest: &VaultManifest,
    base_manifest: Option<&VaultManifest>,
) -> Result<bool, String> {
    let local_raw = fs::read(root.join("atomic.json")).map_err(|e| e.to_string())?;
    let local_scene: Scene = serde_json::from_slice(&local_raw).map_err(|e| e.to_string())?;
    let Some(remote_entry) = current_manifest.files.get("atomic.json") else {
        return Err("Remote manifest missing atomic.json".into());
    };
    let remote_bytes = get_blob(cfg, &remote_entry.sha256)?;
    let remote_scene: Scene = serde_json::from_slice(&remote_bytes).map_err(|e| e.to_string())?;

    if crate::reconcile::same(&local_scene, &remote_scene) {
        return Ok(true);
    }

    if let Some(bm) = base_manifest
        && let Some(base_entry) = bm.files.get("atomic.json")
        && let Ok(base_bytes) = get_blob(cfg, &base_entry.sha256)
        && let Ok(base_scene) = serde_json::from_slice::<Scene>(&base_bytes)
        && let Ok(merged) = crate::reconcile::merge(&base_scene, &local_scene, &remote_scene)
    {
        let merged_bytes = serde_json::to_vec_pretty(&merged).map_err(|e| e.to_string())?;
        atomic_write(&root.join("atomic.json"), &merged_bytes).map_err(|e| e.to_string())?;
        // Also pull any non-atomic.json files that exist remotely and not locally.
        for (rel, entry) in &current_manifest.files {
            if rel == "atomic.json" || !is_syncable_rel_path(rel) {
                continue;
            }
            let dst = root.join(rel);
            if !dst.is_file()
                && let Ok(b) = get_blob(cfg, &entry.sha256)
            {
                if let Some(parent) = dst.parent() {
                    let _ = fs::create_dir_all(parent);
                }
                let _ = atomic_write(&dst, &b);
            }
        }
        return Ok(true);
    }

    // Same-layer conflict: preserve remote scene safely as a non-destructive branch!
    let remote_style = current_manifest
        .files
        .get("style.json")
        .and_then(|e| get_blob(cfg, &e.sha256).ok())
        .and_then(|b| serde_json::from_slice::<StylePack>(&b).ok())
        .unwrap_or_else(crate::pack::editorial_warm);
    let bid = format!("vault-conflict-r{}", current_manifest.rev);
    let bf = crate::branches::BranchFile {
        schema_version: 1,
        id: bid.clone(),
        status: crate::branches::BranchStatus::Pending,
        base_project_id: local_scene.project_id.clone(),
        provenance: Some(crate::branches::ActorProvenance {
            actor: if current_manifest.updated_by.is_empty() {
                "Vault".into()
            } else {
                current_manifest.updated_by.clone()
            },
            ticket: None,
            run_id: None,
            summary: Some(format!(
                "Vault conflict from rev {} — review in Branches to accept or dismiss",
                current_manifest.rev
            )),
        }),
        scene: remote_scene,
        style: remote_style,
        taste_conflicts: Vec::new(),
        updated_at_ms: crate::encoding::now_ms(),
    };
    let _ = crate::branches::save_branch(root, &bf);
    Ok(false)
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
    let scene_raw = fs::read(&atomic_path).map_err(|e| e.to_string())?;
    let scene: Scene = serde_json::from_slice(&scene_raw).map_err(|e| e.to_string())?;
    let pid = scene.project_id.trim().to_owned();
    if pid.is_empty() {
        return Err("Project has empty projectId".into());
    }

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
                let base_m: Option<VaultManifest> = v
                    .get("base")
                    .filter(|b| !b.is_null())
                    .and_then(|b| serde_json::from_value(b.clone()).ok());
                let merged = try_reconcile_conflict(cfg, root, &current, base_m.as_ref())?;
                if merged {
                    base_rev = current.rev;
                    continue;
                }
                return Err(format!(
                    "Vault conflict saved as branch vault-conflict-r{}",
                    current.rev
                ));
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

pub(crate) fn pull_project(
    cfg: &VaultConfig,
    project_id: &str,
    target_root: &Path,
) -> Result<(PathBuf, u64), String> {
    let manifest = get_manifest(cfg, project_id, None)?;
    fs::create_dir_all(target_root).map_err(|e| format!("Create {}: {e}", target_root.display()))?;

    let prev_state = read_sync_state(target_root).filter(|st| st.project_id == project_id);
    let atomic_dst = target_root.join("atomic.json");

    // If local atomic.json exists and differs from the base revision, run 3-way merge before overwriting!
    let mut preserve_merged_atomic = false;
    if atomic_dst.is_file()
        && let Some(ref st) = prev_state
        && st.synced_rev < manifest.rev
    {
        let base_m = if st.synced_rev > 0 {
            get_manifest(cfg, project_id, Some(st.synced_rev)).ok()
        } else {
            None
        };
        if let Some(bm) = base_m.as_ref()
            && let Some(be) = bm.files.get("atomic.json")
            && let Ok(local_bytes) = fs::read(&atomic_dst)
            && sha256_hex(&local_bytes) != be.sha256
        {
            // Local file changed since last sync -> reconcile 3-way!
            let merged = try_reconcile_conflict(cfg, target_root, &manifest, Some(bm))?;
            if merged {
                preserve_merged_atomic = true;
            } else {
                // Conflict saved to .atomic-branches/vault-conflict-r<rev>.json; keep local untouched.
                return Ok((atomic_dst, st.synced_rev));
            }
        }
    }

    for (rel, entry) in &manifest.files {
        if !is_syncable_rel_path(rel) {
            continue;
        }
        if preserve_merged_atomic && rel == "atomic.json" {
            continue;
        }
        let rel_p = Path::new(rel);
        if rel_p
            .components()
            .any(|c| !matches!(c, Component::Normal(_)))
        {
            continue;
        }
        let dst = target_root.join(rel_p);
        let up_to_date = fs::read(&dst)
            .map(|b| sha256_hex(&b) == entry.sha256)
            .unwrap_or(false);
        if !up_to_date {
            let bytes = get_blob(cfg, &entry.sha256)?;
            if let Some(parent) = dst.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            atomic_write(&dst, &bytes).map_err(|e| e.to_string())?;
        }
    }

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

    write_sync_state(
        target_root,
        &LocalSyncState {
            project_id: project_id.to_owned(),
            synced_rev: manifest.rev,
            last_sync_ms: crate::encoding::now_ms(),
        },
    );
    Ok((atomic_dst, manifest.rev))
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
    let _ = std::thread::Builder::new()
        .name("atomic-vault-push".into())
        .spawn(move || {
            let _ = push_project(&cfg, &root, provider.as_deref());
        });
}

/// Before opening a local project, check if Vault has a newer revision and pull it seamlessly.
pub(crate) fn ensure_latest_before_open(atomic_file: &Path) -> Option<String> {
    if cfg!(test) || crate::recent::is_temp_path(atomic_file) {
        return None;
    }
    let cfg = load_config()?;
    if !cfg.auto_sync {
        return None;
    }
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
    let remote = get_manifest(&cfg, pid, None).ok()?;
    if remote.rev > local_rev {
        if let Ok((_, rev)) = pull_project(&cfg, pid, &root) {
            return Some(format!("Synced latest rev {rev} from Vault"));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Node;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    struct MockState {
        blobs: BTreeMap<String, Vec<u8>>,
        manifests: BTreeMap<String, Vec<VaultManifest>>,
    }

    fn spawn_mock_vault(token: &str) -> (String, std::thread::JoinHandle<()>) {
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
        let (mac_file, pulled_rev) = pull_project(&cfg_mac, &pid, &mac_dir).unwrap();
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
