//! Local Visual & UI Sourcing Engine & Tabor Mobile Capture Feeder/Snapshot bridge.
//!
//! Strict security & offline-first guarantees:
//! - Never runs on canvas render, open, or save — every network call is an explicit user or MCP action.
//! - Uses OS-native `curl` directly (zero external HTTP crates, zero shell invocation).
//! - Enforces HTTPS-only (`--proto =https`), strict timeouts, and byte limits (`<= 16 MB`).
//! - Never bypasses CAPTCHAs or auth walls — sanctioned APIs/MCPs/public boards & user exports only.
//! - Every sourced image is validated through `crate::references` (SHA-256 content-addressed under
//!   `<project>/references/`) with a mandatory canonical `SourceMapProvenance` `.source-map.json` sidecar.

use crate::pack::atomic_write;
use crate::references::{self, Reference};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const MAX_FETCH_BYTES: usize = 16 * 1024 * 1024;
const TASTE_BANK_REFS_DIR: &str = ".atomic-taste-bank/references";
const SOURCING_PREFS_REL: &str = ".atomic-taste-bank/sourcing-prefs.json";
const VALID_USE_BASES: [&str; 6] = [
    "design-reference",
    "public-domain",
    "cc-licensed",
    "editorial-reference",
    "transformative-sample",
    "own-footage",
];

pub const ALL_ADAPTERS: [(&str, &str); 7] = [
    ("tabor-feeder", "Tabor Inbox"),
    ("taste-bank", "Taste Bank"),
    ("inspicado", "Inspicado"),
    ("arena", "Are.na"),
    ("wikimedia", "Wikimedia"),
    ("glsl_studies", "GLSL Studies"),
    ("url", "HTTPS URL"),
];

/// Canonical `SourceMapProvenance` JSON sidecar persisted beside every sourced asset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceMapProvenance {
    pub schema_version: u32,
    pub source_url: String,
    pub creator: String,
    pub title: String,
    pub media_kind: String,
    pub fetched_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_ref: String,
    pub use_basis: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub attribution_note: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub adapter: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tabor_inbox_id: Option<String>,
}

/// Input metadata passed into `build_reference` / `store_sourced_bytes`.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceMapMeta {
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub creator: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub media_kind: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub project_ref: String,
    #[serde(default)]
    pub use_basis: String,
    #[serde(default)]
    pub license: String,
    #[serde(default)]
    pub adapter: String,
    #[serde(default)]
    pub tabor_inbox_id: Option<String>,
}

/// Candidate item returned by `search_*` adapters before the user or agent imports it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceCandidate {
    pub id: String,
    pub adapter: String,
    pub title: String,
    pub creator: String,
    pub media_kind: String,
    pub source_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub local_file: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    pub use_basis: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub attribution_note: String,
}

/// User-customizable sourcing modal preferences (enabled adapters, board presets, default use basis).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SourcingPrefs {
    pub schema_version: u32,
    pub enabled_adapters: Vec<String>,
    #[serde(default)]
    pub board_presets: Vec<String>,
    #[serde(default = "default_use_basis")]
    pub default_use_basis: String,
}

fn default_use_basis() -> String {
    "design-reference".into()
}

impl Default for SourcingPrefs {
    fn default() -> Self {
        Self {
            schema_version: 1,
            enabled_adapters: ALL_ADAPTERS.iter().map(|(id, _)| (*id).to_owned()).collect(),
            board_presets: vec![
                "UI Screens".into(),
                "Typography & Grids".into(),
                "Editorial / Archival".into(),
            ],
            default_use_basis: default_use_basis(),
        }
    }
}

impl SourcingPrefs {
    pub fn is_enabled(&self, adapter: &str) -> bool {
        self.enabled_adapters.iter().any(|a| a == adapter)
    }

    pub fn toggle_adapter(&mut self, adapter: &str) {
        if let Some(pos) = self.enabled_adapters.iter().position(|a| a == adapter) {
            if self.enabled_adapters.len() > 1 {
                self.enabled_adapters.remove(pos);
            }
        } else if ALL_ADAPTERS.iter().any(|(id, _)| *id == adapter) {
            self.enabled_adapters.push(adapter.to_owned());
        }
    }
}

pub fn load_sourcing_prefs(root: &Path) -> SourcingPrefs {
    let p = root.join(SOURCING_PREFS_REL);
    fs::read(&p)
        .ok()
        .and_then(|b| serde_json::from_slice::<SourcingPrefs>(&b).ok())
        .filter(|prefs| !prefs.enabled_adapters.is_empty())
        .unwrap_or_default()
}

pub fn save_sourcing_prefs(root: &Path, prefs: &SourcingPrefs) -> Result<PathBuf, String> {
    let p = root.join(SOURCING_PREFS_REL);
    let bytes = serde_json::to_vec_pretty(prefs).map_err(|e| e.to_string())?;
    atomic_write(&p, &bytes).map_err(|e| format!("Save sourcing prefs failed: {e}"))?;
    Ok(p)
}

#[derive(Clone, Debug)]
pub struct TaborEndpoint {
    pub base_url: String,
    pub token: Option<String>,
}

fn curl_bin() -> &'static str {
    if cfg!(windows) { "curl.exe" } else { "curl" }
}

/// Real RFC-3339 UTC ISO-8601 timestamp (`YYYY-MM-DDTHH:MM:SSZ`) with zero external date crates.
pub(crate) fn now_iso8601() -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix_rfc3339(secs)
}

pub(crate) fn format_unix_rfc3339(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3600;
    let min = (rem % 3600) / 60;
    let sec = rem % 60;
    // Howard Hinnant's civil_from_days algorithm (exact proleptic Gregorian calendar).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

pub(crate) fn normalize_use_basis(raw: &str) -> String {
    let clean = raw.trim().to_ascii_lowercase();
    if VALID_USE_BASES.iter().any(|&v| v == clean) {
        clean
    } else {
        "design-reference".to_owned()
    }
}

pub(crate) fn normalize_media_kind(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "ui-screen" | "screen" | "ui" => "ui-screen".into(),
        "flow" | "user-flow" => "flow".into(),
        "brand" | "identity" => "brand".into(),
        "artwork" | "illustration" => "artwork".into(),
        "site" | "page" | "section" => "ui-screen".into(),
        "reference" => "reference".into(),
        _ => "image".into(),
    }
}

pub(crate) fn validate_https_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    crate::encoding::validate_public_https_url(trimmed)?;
    Ok(trimmed.to_owned())
}

fn curl_cfg_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' | '\0' => {}
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

fn sanitize_bearer(bearer: Option<&str>) -> Result<Option<&str>, String> {
    let Some(tok) = bearer.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(None);
    };
    if tok.chars().any(|c| matches!(c, '\r' | '\n' | '\0')) {
        return Err("Authorization bearer token contains invalid control characters".into());
    }
    Ok(Some(tok))
}

struct TempPayloadFile(PathBuf);

impl TempPayloadFile {
    fn create(bytes: &[u8]) -> Result<Self, String> {
        let path = std::env::temp_dir().join(format!(
            "atomic-curl-body-{}-{}.json",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        let mut opts = fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts
            .open(&path)
            .map_err(|e| format!("Failed staging request body: {e}"))?;
        use std::io::Write as _;
        file.write_all(bytes)
            .map_err(|e| format!("Failed writing request body: {e}"))?;
        Ok(Self(path))
    }
}

impl Drop for TempPayloadFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else if b == b' ' {
            out.push_str("%20");
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn curl_get_bytes(url: &str, bearer: Option<&str>, accept: &str) -> Result<Vec<u8>, String> {
    let url = validate_https_url(url)?;
    let token = sanitize_bearer(bearer)?;
    let mut cmd = Command::new(curl_bin());
    cmd.args([
        "-fsSL",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "3",
        "--max-time",
        "15",
        "--max-filesize",
        &MAX_FETCH_BYTES.to_string(),
        "-H",
        "User-Agent: AtomicDesignStudio/0.1 (+https://atomic.local)",
        "-H",
        &format!("Accept: {accept}"),
    ]);
    let out = if let Some(tok) = token {
        // Pass Authorization header via stdin (--config -) so the bearer token never appears in argv.
        let cfg = format!("header = {}\n", curl_cfg_quote(&format!("Authorization: Bearer {tok}")));
        cmd.args(["--config", "-", &url]);
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to invoke curl: {e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            stdin
                .write_all(cfg.as_bytes())
                .map_err(|e| format!("Failed passing curl config: {e}"))?;
        }
        child
            .wait_with_output()
            .map_err(|e| format!("Failed waiting for curl: {e}"))?
    } else {
        cmd.arg(&url);
        cmd.stdin(Stdio::null());
        cmd.output()
            .map_err(|e| format!("Failed to invoke curl: {e}"))?
    };
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr.trim();
        return Err(if msg.is_empty() {
            format!("Request failed ({})", out.status)
        } else {
            format!("Request failed: {msg}")
        });
    }
    if out.stdout.len() > MAX_FETCH_BYTES {
        return Err("Downloaded asset exceeds 16 MB limit".into());
    }
    Ok(out.stdout)
}

fn curl_post_json(url: &str, bearer: Option<&str>, body: &Value) -> Result<Value, String> {
    let url = validate_https_url(url)?;
    let token = sanitize_bearer(bearer)?;
    let payload = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let body_file = TempPayloadFile::create(&payload)?;
    let mut cfg = format!(
        "url = {}\ndata-binary = {}\n",
        curl_cfg_quote(&url),
        curl_cfg_quote(&format!("@{}", body_file.0.display()))
    );
    if let Some(tok) = token {
        cfg.push_str(&format!(
            "header = {}\n",
            curl_cfg_quote(&format!("Authorization: Bearer {tok}"))
        ));
    }
    let mut cmd = Command::new(curl_bin());
    cmd.args([
        "-fsSL",
        "--proto",
        "=https",
        "--proto-redir",
        "=https",
        "--max-redirs",
        "3",
        "--max-time",
        "20",
        "--max-filesize",
        &MAX_FETCH_BYTES.to_string(),
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json",
        "-H",
        "Accept: application/json",
        "--config",
        "-",
    ]);
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to invoke curl: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use std::io::Write;
        stdin
            .write_all(cfg.as_bytes())
            .map_err(|e| format!("Failed passing curl config: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("Failed waiting for curl: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr.trim();
        return Err(if msg.is_empty() {
            format!("Tabor request failed ({})", out.status)
        } else {
            format!("Tabor request failed: {msg}")
        });
    }
    if out.stdout.len() > MAX_FETCH_BYTES {
        return Err("Tabor response exceeds 16 MB limit".into());
    }
    serde_json::from_slice(&out.stdout).or_else(|_| Ok(json!({ "ok": true })))
}

/// Resolves optional Tabor Shelf HTTP endpoint from env vars (`TABOR_SHELF_URL` / `TABOR_SHELF_TOKEN`)
/// or `~/.atomic-tabor-http.json` (`{ "baseUrl": "https://...", "tokenFile": "..." }`).
pub fn resolve_tabor_endpoint() -> Result<TaborEndpoint, String> {
    if let Ok(url) = std::env::var("TABOR_SHELF_URL")
        && !url.trim().is_empty()
    {
        let base_url = validate_https_url(url.trim_end_matches('/'))?;
        let token = std::env::var("TABOR_SHELF_TOKEN")
            .ok()
            .filter(|t| !t.trim().is_empty());
        return Ok(TaborEndpoint { base_url, token });
    }
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        let cfg_path = PathBuf::from(home).join(".atomic-tabor-http.json");
        if let Ok(raw) = fs::read(&cfg_path)
            && let Ok(v) = serde_json::from_slice::<Value>(&raw)
            && let Some(url) = v.get("baseUrl").and_then(Value::as_str)
        {
            let base_url = validate_https_url(url.trim_end_matches('/'))?;
            let token = v
                .get("tokenFile")
                .and_then(Value::as_str)
                .and_then(|p| fs::read_to_string(p).ok())
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty());
            return Ok(TaborEndpoint { base_url, token });
        }
    }
    Err("Set TABOR_SHELF_URL (or ~/.atomic-tabor-http.json) to connect Tabor".into())
}

pub fn provenance_from_reference(r: &Reference) -> SourceMapProvenance {
    SourceMapProvenance {
        schema_version: 1,
        source_url: r.source.clone(),
        creator: if r.creator.is_empty() {
            r.credit.clone()
        } else {
            r.creator.clone()
        },
        title: r.title.clone(),
        media_kind: if r.media_kind.is_empty() {
            "image".into()
        } else {
            r.media_kind.clone()
        },
        fetched_at: if r.fetched_at.is_empty() {
            now_iso8601()
        } else {
            r.fetched_at.clone()
        },
        tags: r.tags.clone(),
        project_ref: r.project_ref.clone(),
        use_basis: if r.use_basis.is_empty() {
            "design-reference".into()
        } else {
            r.use_basis.clone()
        },
        license: r.license.clone(),
        attribution_note: r.note.clone(),
        adapter: if r.adapter.is_empty() {
            "local".into()
        } else {
            r.adapter.clone()
        },
        tabor_inbox_id: r.tabor_inbox_id.clone(),
    }
}

pub fn sidecar_rel_path(file: &str) -> String {
    let stem = file.split('.').next().unwrap_or(file);
    format!("references/{stem}.source-map.json")
}

/// Builds a validated `Reference` + canonical `SourceMapProvenance` sidecar JSON bytes without touching disk.
pub fn build_reference_with_sidecar(
    bytes: &[u8],
    meta: SourceMapMeta,
) -> Result<(Reference, SourceMapProvenance, Vec<u8>), String> {
    let file = references::identify(bytes)?;
    references::decode(bytes)?;
    let source = if meta.source.trim().is_empty() {
        String::new()
    } else {
        validate_https_url(&meta.source)?
    };
    let title = if meta.title.trim().is_empty() {
        "Sourced reference".to_owned()
    } else {
        meta.title.trim().chars().take(300).collect()
    };
    let creator: String = meta.creator.trim().chars().take(200).collect();
    let photo = Reference {
        file,
        title,
        credit: creator.clone(),
        source,
        note: meta.note.trim().chars().take(1000).collect(),
        creator,
        media_kind: normalize_media_kind(&meta.media_kind),
        fetched_at: now_iso8601(),
        tags: meta
            .tags
            .into_iter()
            .map(|t| t.trim().to_ascii_lowercase())
            .filter(|t| !t.is_empty())
            .take(12)
            .collect(),
        project_ref: meta.project_ref.trim().chars().take(120).collect(),
        use_basis: normalize_use_basis(&meta.use_basis),
        license: meta.license.trim().chars().take(120).collect(),
        adapter: if meta.adapter.trim().is_empty() {
            "local".to_owned()
        } else {
            meta.adapter.trim().to_ascii_lowercase()
        },
        tabor_inbox_id: meta.tabor_inbox_id,
    };
    let prov = provenance_from_reference(&photo);
    let sidecar = serde_json::to_vec_pretty(&prov).map_err(|e| e.to_string())?;
    Ok((photo, prov, sidecar))
}

/// Persists a content-addressed reference + mandatory `.source-map.json` sidecar under `<project>/references/`.
pub fn store_sourced_bytes(
    root: &Path,
    bytes: &[u8],
    meta: SourceMapMeta,
) -> Result<Reference, String> {
    let (photo, _prov, sidecar) = build_reference_with_sidecar(bytes, meta)?;
    references::accept(root, &photo, bytes)?;
    let sidecar_path = root.join(sidecar_rel_path(&photo.file));
    atomic_write(&sidecar_path, &sidecar).map_err(|e| format!("Write Source Map sidecar failed: {e}"))?;
    Ok(photo)
}

/// Saves a reference image + `SourceMapProvenance` sidecar into the project's local NVMe Taste Bank
/// (`<project>/.atomic-taste-bank/references/`) for instant offline search and reuse.
pub fn save_to_taste_bank(root: &Path, photo: &Reference, bytes: &[u8]) -> Result<PathBuf, String> {
    let dir = root.join(TASTE_BANK_REFS_DIR);
    let img_path = dir.join(&photo.file);
    let stem = photo.file.split('.').next().unwrap_or(&photo.file);
    let sidecar_path = dir.join(format!("{stem}.source-map.json"));
    let prov = provenance_from_reference(photo);
    let sidecar_bytes = serde_json::to_vec_pretty(&prov).map_err(|e| e.to_string())?;
    atomic_write(&img_path, bytes).map_err(|e| format!("Write Taste Bank asset failed: {e}"))?;
    atomic_write(&sidecar_path, &sidecar_bytes)
        .map_err(|e| format!("Write Taste Bank sidecar failed: {e}"))?;
    Ok(img_path)
}

/// Searches the embedded 1,001-study `gokayfem/glsl-studies` (MIT) catalog locally in `< 1 ms`.
pub fn search_glsl_studies(query: &str, limit: usize) -> Vec<SourceCandidate> {
    crate::glsl_studies::search_candidates(query, limit)
}

/// Searches Atomic's local NVMe Taste Bank (`<project>/.atomic-taste-bank/references/` + optional
/// `~/.atomic-taste-bank/references/`) with zero network calls.
pub fn search_taste_bank(root: &Path, query: &str, limit: usize) -> Vec<SourceCandidate> {
    let q = query.trim().to_ascii_lowercase();
    let cap = limit.clamp(1, 32);
    let mut dirs = vec![root.join(TASTE_BANK_REFS_DIR)];
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        dirs.push(PathBuf::from(home).join(TASTE_BANK_REFS_DIR));
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if !p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with(".source-map.json"))
            {
                continue;
            }
            let Ok(raw) = fs::read(&p) else {
                continue;
            };
            let Ok(prov) = serde_json::from_slice::<SourceMapProvenance>(&raw) else {
                continue;
            };
            let stem = p
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("")
                .trim_end_matches(".source-map.json");
            if !seen.insert(stem.to_owned()) {
                continue;
            }
            if !q.is_empty() {
                let hay = format!(
                    "{} {} {} {} {}",
                    prov.title,
                    prov.creator,
                    prov.tags.join(" "),
                    prov.attribution_note,
                    prov.media_kind
                )
                .to_ascii_lowercase();
                if !hay.contains(&q) {
                    continue;
                }
            }
            let local_file = ["png", "jpg", "webp"]
                .iter()
                .map(|ext| dir.join(format!("{stem}.{ext}")))
                .find(|cand| cand.is_file())
                .map(|cand| cand.display().to_string());
            let Some(local_file) = local_file else {
                continue;
            };
            out.push(SourceCandidate {
                id: format!("bank-{stem}"),
                adapter: "taste-bank".into(),
                title: prov.title,
                creator: prov.creator,
                media_kind: prov.media_kind,
                source_url: prov.source_url,
                image_url: None,
                local_file: Some(local_file),
                tags: prov.tags,
                use_basis: prov.use_basis,
                license: prov.license,
                attribution_note: prov.attribution_note,
            });
            if out.len() >= cap {
                return out;
            }
        }
    }
    out
}

/// Imports a direct HTTPS image URL into `<project>/references/` with Source Map provenance sidecar.
pub fn import_image_url(root: &Path, url: &str, mut meta: SourceMapMeta) -> Result<Reference, String> {
    let valid_url = validate_https_url(url)?;
    let bytes = curl_get_bytes(&valid_url, None, "image/*")?;
    if meta.source.trim().is_empty() {
        meta.source = valid_url;
    }
    if meta.adapter.trim().is_empty() {
        meta.adapter = "url".into();
    }
    store_sourced_bytes(root, &bytes, meta)
}

/// Imports a `SourceCandidate` (either local NVMe Taste Bank file or HTTPS image URL) into `<project>/references/`.
pub fn import_candidate(
    root: &Path,
    cand: &SourceCandidate,
    project_ref: &str,
    save_bank: bool,
) -> Result<Reference, String> {
    let bytes = if let Some(local) = cand.local_file.as_deref() {
        references::bytes(Path::new(local))?
    } else if let Some(url) = cand.image_url.as_deref() {
        curl_get_bytes(url, None, "image/*")?
    } else {
        return Err("Candidate has neither a localFile nor an imageUrl".into());
    };
    let photo = store_sourced_bytes(
        root,
        &bytes,
        SourceMapMeta {
            title: cand.title.clone(),
            creator: cand.creator.clone(),
            source: cand.source_url.clone(),
            media_kind: cand.media_kind.clone(),
            note: cand.attribution_note.clone(),
            tags: cand.tags.clone(),
            project_ref: project_ref.to_owned(),
            use_basis: cand.use_basis.clone(),
            license: cand.license.clone(),
            adapter: cand.adapter.clone(),
            tabor_inbox_id: None,
        },
    )?;
    if save_bank {
        let _ = save_to_taste_bank(root, &photo, &bytes);
    }
    Ok(photo)
}

/// Parses Are.na blocks JSON (`contents` or `blocks`) into `SourceCandidate`s.
pub(crate) fn parse_arena_candidates(doc: &Value, default_tag: &str, cap: usize) -> Vec<SourceCandidate> {
    let list = doc
        .get("blocks")
        .or_else(|| doc.get("contents"))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let mut out = Vec::new();
    for block in list.iter().take(cap) {
        let Some(img_url) = block
            .pointer("/image/display/url")
            .or_else(|| block.pointer("/image/original/url"))
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
        else {
            continue;
        };
        let bid = block
            .get("id")
            .map(|v| v.to_string())
            .unwrap_or_else(|| format!("{}", out.len() + 1));
        let title = block
            .get("title")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(default_tag)
            .to_owned();
        let creator = block
            .pointer("/user/full_name")
            .or_else(|| block.pointer("/user/username"))
            .and_then(Value::as_str)
            .unwrap_or("Are.na")
            .to_owned();
        let source_url = block
            .pointer("/source/url")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned)
            .unwrap_or_else(|| format!("https://www.are.na/block/{bid}"));
        out.push(SourceCandidate {
            id: format!("arena-{bid}"),
            adapter: "arena".into(),
            title,
            creator,
            media_kind: "reference".into(),
            source_url,
            image_url: Some(img_url.to_owned()),
            local_file: None,
            tags: vec!["arena".into(), default_tag.to_ascii_lowercase()],
            use_basis: "design-reference".into(),
            license: String::new(),
            attribution_note: format!("Curated from Are.na ({default_tag})"),
        });
    }
    out
}

/// Searches public Are.na blocks (`https://api.are.na/v2/search/blocks?q=...`) or fetches a channel if a slug is passed.
pub fn search_arena(query: &str, limit: usize) -> Result<Vec<SourceCandidate>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("Enter an Are.na search query or channel slug".into());
    }
    let cap = limit.clamp(1, 12);
    let url = if q.starts_with("https://www.are.na/") || q.starts_with("https://are.na/") {
        let slug = q
            .trim_start_matches("https://www.are.na/")
            .trim_start_matches("https://are.na/")
            .split('/')
            .filter(|s| !s.is_empty())
            .next_back()
            .unwrap_or("");
        format!("https://api.are.na/v2/channels/{slug}/contents?per={cap}")
    } else {
        format!(
            "https://api.are.na/v2/search/blocks?q={}&per={cap}",
            url_encode_query(q)
        )
    };
    let token = std::env::var("ARENA_ACCESS_TOKEN")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let raw = curl_get_bytes(&url, token.as_deref(), "application/json").map_err(|e| {
        if e.contains("403") || e.contains("401") {
            "Are.na search requires ARENA_ACCESS_TOKEN (or paste a public channel URL/slug)".into()
        } else {
            e
        }
    })?;
    let doc: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid Are.na response: {e}"))?;
    Ok(parse_arena_candidates(&doc, q, cap))
}

/// Pulls public image blocks from an Are.na channel (`https://api.are.na/v2/channels/<slug>/contents`).
pub fn pull_arena_channel(
    root: &Path,
    raw_slug: &str,
    limit: usize,
) -> Result<Vec<Reference>, String> {
    let slug = raw_slug
        .trim()
        .trim_start_matches("https://www.are.na/")
        .trim_start_matches("https://are.na/")
        .split('/')
        .filter(|s| !s.is_empty())
        .next_back()
        .unwrap_or("");
    if slug.is_empty()
        || slug.len() > 120
        || !slug
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
    {
        return Err("Enter an Are.na channel slug (letters, numbers, hyphens)".into());
    }
    let cap = limit.clamp(1, 12);
    let api_url = format!("https://api.are.na/v2/channels/{slug}/contents?per={cap}");
    let token = std::env::var("ARENA_ACCESS_TOKEN")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let raw = curl_get_bytes(&api_url, token.as_deref(), "application/json")?;
    let doc: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid Are.na response: {e}"))?;
    let cands = parse_arena_candidates(&doc, slug, cap);
    let mut out = Vec::new();
    for cand in cands {
        if let Ok(r) = import_candidate(root, &cand, "", false) {
            out.push(r);
        }
    }
    if out.is_empty() {
        return Err("No downloadable PNG/JPEG/WebP blocks found in that Are.na channel".into());
    }
    Ok(out)
}

fn strip_simple_html_tags(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parses Wikimedia Commons API JSON into `SourceCandidate`s with extracted CC / Public Domain license + artist.
pub(crate) fn parse_wikimedia_candidates(doc: &Value, query: &str, cap: usize) -> Vec<SourceCandidate> {
    let Some(pages) = doc.pointer("/query/pages").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (pid, page) in pages {
        let Some(info) = page
            .get("imageinfo")
            .and_then(Value::as_array)
            .and_then(|a| a.first())
        else {
            continue;
        };
        let Some(img_url) = info
            .get("thumburl")
            .or_else(|| info.get("url"))
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
        else {
            continue;
        };
        let mime = info.get("mime").and_then(Value::as_str).unwrap_or("");
        if !matches!(mime, "image/jpeg" | "image/png" | "image/webp" | "") {
            continue;
        }
        let title = page
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Wikimedia Archive")
            .trim_start_matches("File:")
            .to_owned();
        let desc_url = info
            .get("descriptionurl")
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .unwrap_or(img_url)
            .to_owned();
        let meta = info.get("extmetadata");
        let creator = meta
            .and_then(|m| m.pointer("/Artist/value"))
            .and_then(Value::as_str)
            .map(strip_simple_html_tags)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "Wikimedia Commons".into());
        let license = meta
            .and_then(|m| m.pointer("/LicenseShortName/value"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("CC / Open Archive")
            .to_owned();
        let use_basis = if license.to_ascii_lowercase().contains("public domain")
            || license.to_ascii_lowercase().contains("cc0")
        {
            "public-domain"
        } else {
            "cc-licensed"
        };
        out.push(SourceCandidate {
            id: format!("wiki-{pid}"),
            adapter: "wikimedia".into(),
            title,
            creator: creator.clone(),
            media_kind: "artwork".into(),
            source_url: desc_url,
            image_url: Some(img_url.to_owned()),
            local_file: None,
            tags: vec!["wikimedia".into(), query.trim().to_ascii_lowercase()],
            use_basis: use_basis.into(),
            license: license.clone(),
            attribution_note: format!("{creator} · {license} via Wikimedia Commons"),
        });
        if out.len() >= cap {
            break;
        }
    }
    out
}

/// Searches public Wikimedia Commons visual/museum archives via the official MediaWiki API.
pub fn search_wikimedia(query: &str, limit: usize) -> Result<Vec<SourceCandidate>, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("Enter a Wikimedia Commons search query".into());
    }
    let cap = limit.clamp(1, 12);
    let url = format!(
        "https://commons.wikimedia.org/w/api.php?action=query&generator=search&gsrnamespace=6&gsrsearch={}&gsrlimit={cap}&prop=imageinfo&iiprop=url|mime|extmetadata&iiurlwidth=1200&format=json",
        url_encode_query(q)
    );
    let token = std::env::var("ARENA_ACCESS_TOKEN")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let raw = curl_get_bytes(&url, token.as_deref(), "application/json").map_err(|e| {
        if e.contains("403") || e.contains("401") {
            "Are.na search requires ARENA_ACCESS_TOKEN (or paste a public channel URL/slug)".into()
        } else {
            e
        }
    })?;
    let doc: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid Wikimedia response: {e}"))?;
    Ok(parse_wikimedia_candidates(&doc, q, cap))
}

/// Parses Inspicado / Mobbin catalog JSON (`items` / `screens` / `flows` / `brands` / `sites` / `hooks`)
/// into `SourceCandidate`s.
pub(crate) fn parse_inspicado_catalog(
    doc: &Value,
    query: &str,
    kind: &str,
    cap: usize,
) -> Vec<SourceCandidate> {
    let items = doc
        .get("items")
        .or_else(|| doc.get("screens"))
        .or_else(|| doc.get("results"))
        .or_else(|| doc.as_array().map(|_| doc))
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let q = query.trim().to_ascii_lowercase();
    let k_norm = kind.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let title = item
            .get("title")
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .unwrap_or("UI Reference")
            .to_owned();
        let creator = item
            .get("app")
            .or_else(|| item.get("brand"))
            .or_else(|| item.get("creator"))
            .and_then(Value::as_str)
            .unwrap_or("Inspicado")
            .to_owned();
        let item_kind = item
            .get("kind")
            .or_else(|| item.get("category"))
            .and_then(Value::as_str)
            .unwrap_or(if k_norm.is_empty() { "ui-screen" } else { &k_norm });
        let tags: Vec<String> = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(|s| s.trim().to_ascii_lowercase())
                    .filter(|s| !s.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if !k_norm.is_empty()
            && k_norm != "all"
            && !item_kind.to_ascii_lowercase().contains(&k_norm)
            && !tags.iter().any(|t| t.contains(&k_norm))
        {
            continue;
        }
        if !q.is_empty() {
            let hay = format!("{} {} {} {}", title, creator, item_kind, tags.join(" "))
                .to_ascii_lowercase();
            if !hay.contains(&q) {
                continue;
            }
        }
        let image_url = item
            .get("imageUrl")
            .or_else(|| item.get("image_url"))
            .or_else(|| item.get("thumbnailUrl"))
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned);
        let local_file = item
            .get("localFile")
            .or_else(|| item.get("path"))
            .and_then(Value::as_str)
            .filter(|p| Path::new(p).is_file())
            .map(str::to_owned);
        if image_url.is_none() && local_file.is_none() {
            continue;
        }
        let source_url = item
            .get("sourceUrl")
            .or_else(|| item.get("url"))
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .map(str::to_owned)
            .or_else(|| image_url.clone())
            .unwrap_or_default();
        let adapter = item
            .get("adapter")
            .and_then(Value::as_str)
            .unwrap_or("inspicado")
            .to_owned();
        out.push(SourceCandidate {
            id: item
                .get("id")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| format!("insp-{}", idx + 1)),
            adapter,
            title,
            creator,
            media_kind: normalize_media_kind(item_kind),
            source_url,
            image_url,
            local_file,
            tags,
            use_basis: "design-reference".into(),
            license: String::new(),
            attribution_note: item
                .get("note")
                .and_then(Value::as_str)
                .unwrap_or("UI/Flow reference")
                .to_owned(),
        });
        if out.len() >= cap {
            break;
        }
    }
    out
}

/// Searches local/cached Inspicado & Mobbin export catalogs (`<project>/.atomic-taste-bank/inspicado-catalog.json`
/// or `~/.atomic-taste-bank/inspicado-catalog.json`), plus optional `INSPICADO_API_URL` if configured.
pub fn search_inspicado(
    root: &Path,
    query: &str,
    kind: &str,
    limit: usize,
) -> Result<Vec<SourceCandidate>, String> {
    let cap = limit.clamp(1, 24);
    let mut out = Vec::new();
    let mut paths = vec![
        root.join(".atomic-taste-bank/inspicado-catalog.json"),
        root.join(".atomic-taste-bank/mobbin-export.json"),
    ];
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        let h = PathBuf::from(home);
        paths.push(h.join(".atomic-taste-bank/inspicado-catalog.json"));
        paths.push(h.join(".atomic-taste-bank/mobbin-export.json"));
    }
    for p in paths {
        if let Ok(raw) = fs::read(&p)
            && let Ok(doc) = serde_json::from_slice::<Value>(&raw)
        {
            out.extend(parse_inspicado_catalog(&doc, query, kind, cap));
            if out.len() >= cap {
                out.truncate(cap);
                return Ok(out);
            }
        }
    }
    if let Ok(api) = std::env::var("INSPICADO_API_URL")
        && !api.trim().is_empty()
    {
        let base = validate_https_url(api.trim_end_matches('/'))?;
        let token = std::env::var("INSPICADO_API_TOKEN").ok();
        let url = format!(
            "{base}/search?q={}&kind={}&limit={cap}",
            url_encode_query(query),
            url_encode_query(if kind.is_empty() { "screens" } else { kind })
        );
        if let Ok(raw) = curl_get_bytes(&url, token.as_deref(), "application/json")
            && let Ok(doc) = serde_json::from_slice::<Value>(&raw)
        {
            out.extend(parse_inspicado_catalog(&doc, query, kind, cap));
            out.truncate(cap);
        }
    }
    Ok(out)
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InboxPullReport {
    pub imported: Vec<Reference>,
    pub acked: usize,
    pub skipped: usize,
    pub dry_run: bool,
}

/// Pulls pending mobile captures targeted for Atomic from Tabor's Mobile Capture Feeder
/// (`GET /api/inbox/pull?target=atomic`), stores valid image assets + `.source-map.json` sidecars locally,
/// optionally saves to Taste Bank, and idempotently acks each imported item (`POST /api/inbox/:id/ack`).
pub fn pull_tabor_inbox_with_options(
    root: &Path,
    existing: &[Reference],
    ack: bool,
    save_bank: bool,
    dry_run: bool,
    project_ref: &str,
) -> Result<InboxPullReport, String> {
    let ep = resolve_tabor_endpoint()?;
    let url = format!("{}/api/inbox/pull?target=atomic", ep.base_url);
    let raw = curl_get_bytes(&url, ep.token.as_deref(), "application/json")?;
    let doc: Value =
        serde_json::from_slice(&raw).map_err(|e| format!("Invalid Tabor inbox JSON: {e}"))?;
    let items = doc
        .get("items")
        .or_else(|| doc.get("captures"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let mut imported = Vec::new();
    let mut acked = 0usize;
    let mut skipped = 0usize;
    for item in items {
        let Some(id) = item.get("id").and_then(Value::as_str) else {
            skipped += 1;
            continue;
        };
        if existing
            .iter()
            .any(|r| r.tabor_inbox_id.as_deref() == Some(id))
        {
            skipped += 1;
            continue;
        }
        let img_url = item
            .get("imageUrl")
            .or_else(|| item.get("image_url"))
            .or_else(|| item.get("url"))
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"));
        let Some(img_url) = img_url else {
            skipped += 1;
            continue;
        };
        let title = item
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Tabor Mobile Capture")
            .to_owned();
        let source = item
            .get("sourceUrl")
            .or_else(|| item.get("url"))
            .and_then(Value::as_str)
            .filter(|u| u.starts_with("https://"))
            .unwrap_or(img_url)
            .to_owned();
        let note = item
            .get("note")
            .or_else(|| item.get("summary"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let tags = item
            .get("tags")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_else(|| vec!["mobile-capture".into()]);

        let meta = SourceMapMeta {
            title,
            creator: item
                .get("creator")
                .and_then(Value::as_str)
                .unwrap_or("Tabor Inbox")
                .to_owned(),
            source,
            media_kind: "reference".into(),
            note,
            tags,
            project_ref: project_ref.to_owned(),
            use_basis: "design-reference".into(),
            license: String::new(),
            adapter: "tabor-feeder".into(),
            tabor_inbox_id: Some(id.to_owned()),
        };

        let Ok(bytes) = curl_get_bytes(img_url, None, "image/*") else {
            skipped += 1;
            continue;
        };
        let Ok((photo, _prov, sidecar)) = build_reference_with_sidecar(&bytes, meta) else {
            skipped += 1;
            continue;
        };
        if !dry_run {
            if references::accept(root, &photo, &bytes).is_err() {
                skipped += 1;
                continue;
            }
            let _ = atomic_write(&root.join(sidecar_rel_path(&photo.file)), &sidecar);
            if save_bank {
                let _ = save_to_taste_bank(root, &photo, &bytes);
            }
            if ack {
                let ack_url = format!("{}/api/inbox/{}/ack", ep.base_url, id);
                if curl_post_json(&ack_url, ep.token.as_deref(), &json!({ "target": "atomic" }))
                    .is_ok()
                {
                    acked += 1;
                }
            }
        }
        imported.push(photo);
    }
    Ok(InboxPullReport {
        imported,
        acked,
        skipped,
        dry_run,
    })
}

pub fn pull_tabor_inbox(root: &Path, existing: &[Reference]) -> Result<(Vec<Reference>, usize), String> {
    let rep = pull_tabor_inbox_with_options(root, existing, true, true, false, "")?;
    Ok((rep.imported, rep.acked))
}

/// Publishes a read-only HTML snapshot (`journey_preview` or `design_system_preview`) to Tabor.
pub fn publish_tabor_snapshot(
    kind: &str,
    title: &str,
    project_id: &str,
    html_path: &Path,
) -> Result<String, String> {
    if !matches!(kind, "journey_preview" | "design_system_preview") {
        return Err(format!("Unsupported Tabor snapshot kind '{kind}'"));
    }
    let html = fs::read_to_string(html_path)
        .map_err(|e| format!("Failed reading HTML snapshot: {e}"))?;
    if html.len() > 2_000_000 {
        return Err("HTML snapshot exceeds Tabor's 2 MB cap".into());
    }
    let ep = resolve_tabor_endpoint()?;
    let url = format!("{}/v1/pages", ep.base_url);
    let resp = curl_post_json(
        &url,
        ep.token.as_deref(),
        &json!({
            "kind": kind,
            "title": title,
            "projectId": project_id,
            "readOnly": true,
            "html": html,
        }),
    )?;
    let link = resp
        .get("url")
        .or_else(|| resp.pointer("/page/url"))
        .and_then(Value::as_str)
        .unwrap_or(&ep.base_url);
    Ok(format!("Published read-only {kind} to {link}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_png() -> Vec<u8> {
        let mut png = Vec::new();
        let im = image::RgbaImage::from_pixel(16, 16, image::Rgba([240, 120, 40, 255]));
        image::DynamicImage::ImageRgba8(im)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        png
    }

    #[test]
    fn source_map_sidecar_taste_bank_search_and_prefs_roundtrip() {
        let dir = std::env::temp_dir().join(format!("atomic-insp-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let png = sample_png();

        assert_eq!(format_unix_rfc3339(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_unix_rfc3339(1_765_848_000), "2025-12-16T01:20:00Z");

        let photo = store_sourced_bytes(
            &dir,
            &png,
            SourceMapMeta {
                title: "Editorial Grid Study".into(),
                creator: "Josef Müller-Brockmann".into(),
                source: "https://example.com/grid".into(),
                media_kind: "ui-screen".into(),
                note: "Baseline proportion reference".into(),
                tags: vec!["Grid".into(), "Typography".into()],
                project_ref: "PROJ-101".into(),
                use_basis: "design-reference".into(),
                license: "CC-BY-4.0".into(),
                adapter: "inspicado".into(),
                tabor_inbox_id: Some("cap-123".into()),
            },
        )
        .unwrap();

        // Mandatory .source-map.json sidecar exists and deserializes cleanly to SourceMapProvenance.
        let sidecar = dir.join(sidecar_rel_path(&photo.file));
        assert!(sidecar.is_file());
        let prov: SourceMapProvenance =
            serde_json::from_slice(&fs::read(&sidecar).unwrap()).unwrap();
        assert_eq!(prov.schema_version, 1);
        assert_eq!(prov.source_url, "https://example.com/grid");
        assert_eq!(prov.media_kind, "ui-screen");
        assert_eq!(prov.project_ref, "PROJ-101");
        assert_eq!(prov.license, "CC-BY-4.0");
        assert!(prov.fetched_at.ends_with('Z'));

        // Local NVMe Taste Bank save + instant zero-network search.
        save_to_taste_bank(&dir, &photo, &png).unwrap();
        let hits = search_taste_bank(&dir, "grid", 8);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].title, "Editorial Grid Study");
        assert!(hits[0].local_file.as_ref().is_some_and(|p| Path::new(p).is_file()));

        // Customizable SourcingPrefs roundtrip.
        let mut prefs = SourcingPrefs::default();
        prefs.toggle_adapter("wikimedia");
        assert!(!prefs.is_enabled("wikimedia"));
        save_sourcing_prefs(&dir, &prefs).unwrap();
        let reloaded = load_sourcing_prefs(&dir);
        assert_eq!(reloaded, prefs);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn wikimedia_arena_and_inspicado_parsers_extract_source_map_fields() {
        let wiki_doc = json!({
            "query": {
                "pages": {
                    "42": {
                        "title": "File:Bauhaus_Poster.jpg",
                        "imageinfo": [{
                            "thumburl": "https://upload.wikimedia.org/thumb.jpg",
                            "descriptionurl": "https://commons.wikimedia.org/wiki/File:Bauhaus_Poster.jpg",
                            "mime": "image/jpeg",
                            "extmetadata": {
                                "Artist": { "value": "<a href=\"#\">Herbert Bayer</a>" },
                                "LicenseShortName": { "value": "Public domain" }
                            }
                        }]
                    }
                }
            }
        });
        let w = parse_wikimedia_candidates(&wiki_doc, "bauhaus", 5);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].creator, "Herbert Bayer");
        assert_eq!(w[0].use_basis, "public-domain");
        assert_eq!(w[0].license, "Public domain");

        let insp_doc = json!({
            "items": [{
                "id": "scr-1",
                "title": "Linear Inbox Flow",
                "app": "Linear",
                "kind": "flow",
                "imageUrl": "https://cdn.example.com/linear.png",
                "sourceUrl": "https://inspicado.example/flows/linear",
                "tags": ["dark", "inbox"]
            }]
        });
        let insp = parse_inspicado_catalog(&insp_doc, "linear", "flow", 5);
        assert_eq!(insp.len(), 1);
        assert_eq!(insp[0].media_kind, "flow");
        assert_eq!(insp[0].creator, "Linear");
    }
}
