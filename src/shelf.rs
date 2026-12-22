//! Offline Tabor Design System Shelf payload generation and guarded CLI delivery.
//!
//! - `refresh(root, scene, pack)` reads `root/.atomic-generated/design-system.html` produced by
//!   `crate::article::refresh` and writes `root/.atomic-generated/tabor-design-system.json` using
//!   `crate::pack::atomic_write`.
//! - `deliver(payload, cli, dry_run)` invokes an explicit, caller-configured absolute non-project
//!   CLI executable directly (no shell) with fixed arguments, validates the response, and records
//!   the local receipt at `tabor-design-system.receipt.json` beside the payload only on verified
//!   non-stale live success.

use crate::{
    pack::{
        ContrastCheck, REQUIRED_PALETTE, REQUIRED_TYPE_ROLES, ShaderPreset, StylePack,
        atomic_write, normalize, num, parse_hex, to_hex,
    },
    scene::Scene,
    system_tokens::{active as active_mode, modes as pack_modes, switch as switch_mode},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fmt::Write as _,
    fs,
    path::{Component, Path, PathBuf},
    process::{Command, Stdio},
};

const SCHEMA_VERSION: u32 = 1;
const GENERATED_DIR: &str = ".atomic-generated";
const HTML_FILE: &str = "design-system.html";
const PAYLOAD_FILE: &str = "tabor-design-system.json";
const RECEIPT_FILE: &str = "tabor-design-system.receipt.json";

const MAX_PAYLOAD_BYTES: usize = 2_500_000;
const MAX_BUNDLE_BYTES: usize = 2_000_000;
const MAX_TITLE_CHARS: usize = 120;
const MAX_SUMMARY_CHARS: usize = 400;
const MAX_MARKDOWN_CHARS: usize = 30_000;
const MAX_TOKENS: usize = 500;
const MAX_COMPONENTS: usize = 200;
const MAX_COMPONENT_SUMMARY_CHARS: usize = 200;

const PALETTE_META: [(&str, &str, &str); 8] = [
    ("bg", "surface-canvas", "Page canvas"),
    ("surface", "surface-raised", "Raised card surface"),
    ("ink", "text-primary", "Primary copy"),
    ("muted", "text-muted", "Secondary metadata"),
    ("accent", "action-primary", "Primary action fill"),
    ("on_accent", "text-on-action", "Text on accent"),
    ("border", "border-default", "Rule and outline"),
    ("danger", "status-danger", "Error and destructive"),
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShelfPayload {
    schema_version: u32,
    project_id: String,
    source_revision: String,
    previous_revision: Option<String>,
    title: String,
    summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    markdown: Option<String>,
    bundle: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ticket: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tokens: Vec<ShelfToken>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    components: Vec<ShelfComponent>,
}

/// Content-addressed view used to compute deterministic `sourceRevision` without `previousRevision`.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RevisionContent<'a> {
    schema_version: u32,
    project_id: &'a str,
    title: &'a str,
    summary: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    markdown: Option<&'a str>,
    bundle: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    ticket: Option<&'a str>,
    #[serde(skip_serializing_if = "slice_is_empty")]
    tokens: &'a [ShelfToken],
    #[serde(skip_serializing_if = "slice_is_empty")]
    components: &'a [ShelfComponent],
}

fn slice_is_empty<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShelfToken {
    name: String,
    value: String,
    group: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShelfComponent {
    id: String,
    name: String,
    status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ShelfReceipt {
    schema_version: u32,
    id: String,
    project_id: String,
    version: u64,
    source_revision: String,
    previous_revision: Option<String>,
    changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    editorial_preserved: Option<bool>,
    url: String,
    updated_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliSuccessResponse {
    ok: bool,
    #[serde(default)]
    id: String,
    #[serde(default)]
    project_id: String,
    #[serde(default)]
    version: u64,
    #[serde(default)]
    source_revision: String,
    #[serde(default)]
    previous_revision: Option<String>,
    #[serde(default)]
    changed: bool,
    #[serde(default)]
    editorial_preserved: Option<bool>,
    #[serde(default)]
    url: String,
    #[serde(default)]
    updated_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliErrorEnvelope {
    ok: bool,
    #[serde(default)]
    error: Option<CliErrorBody>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CliErrorBody {
    #[serde(default)]
    code: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    current_revision: Option<String>,
    #[serde(default)]
    current_version: Option<u64>,
}

/// Generates `root/.atomic-generated/tabor-design-system.json` offline from
/// `root/.atomic-generated/design-system.html`, `s`, and `p`.
pub fn refresh(root: &std::path::Path, s: &Scene, p: &StylePack) -> Result<PathBuf, String> {
    s.validate()?;
    if !is_lower_hex(&s.project_id, 32) {
        return Err("Scene projectId must be 32 lowercase hex characters".into());
    }

    let gen_dir = root.join(GENERATED_DIR);
    let html_path = gen_dir.join(HTML_FILE);
    let raw_html = fs::read_to_string(&html_path)
        .map_err(|e| format!("Failed to read generated design-system.html: {e}"))?;

    let bundle = prepare_bundle(&raw_html, root)?;
    let checks = p.contrast();
    let title = build_title(p);
    let summary = build_summary(s, p, &checks);
    let markdown = Some(build_markdown(s, p, &checks));
    let ticket = std::env::var("ATOMIC_SHELF_TICKET")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let tokens = build_tokens(p);
    let components = build_components(s, &checks);

    let content_for_hash = RevisionContent {
        schema_version: SCHEMA_VERSION,
        project_id: &s.project_id,
        title: &title,
        summary: &summary,
        markdown: markdown.as_deref(),
        bundle: &bundle,
        ticket: ticket.as_deref(),
        tokens: &tokens,
        components: &components,
    };
    let canonical_bytes = serde_json::to_vec(&content_for_hash)
        .map_err(|e| format!("Failed to serialize revision content: {e}"))?;
    let source_revision = sha256_hex(&canonical_bytes);

    let receipt_path = gen_dir.join(RECEIPT_FILE);
    let previous_revision = match read_matching_receipt(&receipt_path, &s.project_id) {
        Some(r) if r.source_revision == source_revision => r.previous_revision,
        Some(r) => Some(r.source_revision),
        None => None,
    };

    let payload = ShelfPayload {
        schema_version: SCHEMA_VERSION,
        project_id: s.project_id.clone(),
        source_revision,
        previous_revision,
        title,
        summary,
        markdown,
        bundle,
        ticket,
        tokens,
        components,
    };

    validate_payload(&payload, Some(root))?;

    let mut json_bytes = serde_json::to_vec_pretty(&payload)
        .map_err(|e| format!("Failed to serialize Tabor shelf payload: {e}"))?;
    json_bytes.push(b'\n');
    if json_bytes.len() > MAX_PAYLOAD_BYTES {
        return Err(format!(
            "Tabor shelf payload exceeds {MAX_PAYLOAD_BYTES} bytes (got {} bytes)",
            json_bytes.len()
        ));
    }

    let out_path = gen_dir.join(PAYLOAD_FILE);
    atomic_write(&out_path, &json_bytes)
        .map_err(|e| format!("Failed to write Tabor shelf payload: {e}"))?;
    Ok(out_path)
}

// Routes live outside the artwork. Receiving or opening an Atomic file cannot opt a project
// into uploads, select a command, or grant permission to run a shipped executable.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    cli: PathBuf,
    #[serde(default)]
    distribution: Option<String>,
    #[serde(default)]
    projects: Vec<Binding>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Binding {
    folder: PathBuf,
    id: String,
}

fn settings_path() -> Result<PathBuf, String> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(|v| PathBuf::from(v).join(".atomic-tabor.json"))
        .filter(|p| p.is_absolute())
        .ok_or_else(|| "No user profile for Tabor settings".to_owned())
}

fn settings() -> Result<Settings, String> {
    let path = settings_path()?;
    let bytes = fs::read(&path).map_err(|_| "Configure the Tabor CLI on this device first")?;
    if bytes.len() > 256 * 1024 {
        return Err("The Tabor settings file is too large".into());
    }
    serde_json::from_slice(&bytes).map_err(|_| "Invalid Tabor settings".to_owned())
}

impl Settings {
    fn matches(&self, root: &Path, id: &str) -> bool {
        let path = normalize(root);
        self.projects
            .iter()
            .any(|b| b.id == id && path == b.folder && is_lower_hex(id, 32))
    }
    fn route(&self, payload: &Path) -> Result<(Command, PathBuf), String> {
        if self.distribution.is_none() {
            validate_cli_path(&self.cli, &infer_project_root(payload))?;
            return Ok((Command::new(&self.cli), payload.to_owned()));
        }
        #[cfg(not(windows))]
        return Err("This Tabor configuration needs Windows and WSL".into());
        #[cfg(windows)]
        {
            let distro = self.distribution.as_deref().unwrap_or("");
            let cli = self.cli.to_str().unwrap_or("");
            if distro.is_empty()
                || distro.len() > 64
                || !distro
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c))
                || !cli.starts_with("/home/")
                || !cli.ends_with("/.local/bin/tabor")
                || cli.contains("..")
                || cli.contains('\\')
            {
                return Err("Invalid WSL Tabor route".into());
            }
            let sys = std::env::var_os("SystemRoot")
                .map(PathBuf::from)
                .ok_or("Missing Windows folder")?;
            let exe = sys.join("System32/wsl.exe");
            validate_cli_path(&exe, &infer_project_root(payload))?;
            let mut cmd = Command::new(exe);
            cmd.args(["--distribution", distro, "--exec", cli]);
            Ok((
                cmd,
                wsl_path(payload.to_str().ok_or("Expected a Windows drive path")?)?.into(),
            ))
        }
    }
}

#[cfg(any(test, windows))]
fn wsl_path(s: &str) -> Result<String, String> {
    if s.chars().any(char::is_control) {
        return Err("Use a local drive to sync through WSL".into());
    }
    let p = s.replace('\\', "/");
    let path = p.strip_prefix("//?/").unwrap_or(&p);
    let unc_rest = path
        .strip_prefix("UNC/")
        .or_else(|| path.strip_prefix("unc/"))
        .or_else(|| path.strip_prefix("//"));
    if let Some(rest) = unc_rest {
        let lower = rest.to_ascii_lowercase();
        let after_host = if lower.starts_with("wsl.localhost/") {
            Some(&rest["wsl.localhost/".len()..])
        } else if lower.starts_with("wsl$/") {
            Some(&rest["wsl$/".len()..])
        } else {
            None
        };
        if let Some(after_host) = after_host {
            let (distro, linux_rel) = after_host.split_once('/').unwrap_or((after_host, ""));
            if distro.is_empty() || linux_rel.split('/').any(|v| matches!(v, "." | "..")) {
                return Err("Invalid WSL UNC path".into());
            }
            return Ok(if linux_rel.is_empty() {
                "/".into()
            } else {
                format!("/{linux_rel}")
            });
        }
    }
    let drive = path
        .as_bytes()
        .first()
        .copied()
        .filter(|c| c.is_ascii_alphabetic())
        .ok_or("Expected a drive letter")?;
    if !path[1..].starts_with(":/") || path.split('/').any(|v| matches!(v, "." | "..")) {
        return Err("Use a local drive to sync through WSL".into());
    }
    Ok(format!(
        "/mnt/{}/{}",
        (drive as char).to_ascii_lowercase(),
        &path[3..]
    ))
}

pub fn linked(root: &Path, id: &str) -> bool {
    settings().is_ok_and(|s| s.matches(root, id))
}

pub fn configure(root: &Path, id: &str, enabled: bool) -> Result<(), String> {
    if !is_lower_hex(id, 32) || !root.join("atomic.json").is_file() {
        return Err("Save this project first".into());
    }
    let mut config = settings()?;
    let folder = normalize(root);
    if enabled {
        config.route(&folder.join(GENERATED_DIR).join(PAYLOAD_FILE))?;
    }
    config.projects.retain(|p| p.folder != folder);
    if enabled {
        config.projects.push(Binding {
            folder,
            id: id.to_owned(),
        });
    }
    atomic_write(
        &settings_path()?,
        &serde_json::to_vec_pretty(&config).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())
}

pub fn version(root: &Path, id: &str) -> Option<u64> {
    read_matching_receipt(&root.join(GENERATED_DIR).join(RECEIPT_FILE), id).map(|r| r.version)
}

pub fn sync(root: &Path, id: &str, dry_run: bool) -> Result<String, String> {
    let config = settings()?;
    if !config.matches(root, id) {
        return Err("This project is not linked to Tabor".into());
    }
    let dir = normalize(root).join(GENERATED_DIR);
    let _guard = delivery_lock(&dir)?;
    let payload = dir.join(PAYLOAD_FILE);
    let mut sent = read_payload(&payload)?;
    if sent.project_id != id {
        return Err("The saved Tabor draft belongs to another project".into());
    }
    // Multiple quick saves may finish before the prior delivery. Chain only a verified,
    // matching local receipt. A newer remote revision still produces a visible conflict.
    if let Some(receipt) = read_matching_receipt(&dir.join(RECEIPT_FILE), id) {
        if receipt.source_revision != sent.source_revision {
            sent.previous_revision = Some(receipt.source_revision);
        }
    }
    let snapshot = dir.join(format!(".sending-{}.json", uuid::Uuid::new_v4()));
    let (cmd, argument) = config.route(&snapshot)?;
    atomic_write(
        &snapshot,
        &serde_json::to_vec(&sent).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    let result = invoke(&snapshot, &argument, cmd, &sent, dry_run);
    let _ = fs::remove_file(&snapshot);
    result
}
fn delivery_lock(dir: &Path) -> Result<fs::File, String> {
    let f = fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("tabor-delivery.lock"))
        .map_err(|e| e.to_string())?;
    f.try_lock().map_err(|_| {
        "A Tabor update is already running in another window. Save again to retry.".to_owned()
    })?;
    Ok(f)
}

#[cfg(test)]
pub fn deliver(payload: &Path, cli: &Path, dry_run: bool) -> Result<String, String> {
    let payload = normalize(payload);
    validate_cli_path(cli, &infer_project_root(&payload))?;
    let sent = read_payload(&payload)?;
    invoke(&payload, &payload, Command::new(cli), &sent, dry_run)
}

fn read_payload(payload: &Path) -> Result<ShelfPayload, String> {
    let payload_norm = normalize(payload);
    let project_root = infer_project_root(&payload_norm);
    if fs::symlink_metadata(&payload_norm)
        .map_err(|e| e.to_string())?
        .is_symlink()
    {
        return Err("Expected a regular Tabor draft file".into());
    }
    let raw_bytes =
        fs::read(&payload_norm).map_err(|e| format!("Failed to read payload file: {e}"))?;
    if raw_bytes.len() > MAX_PAYLOAD_BYTES {
        return Err(format!(
            "Payload exceeds {MAX_PAYLOAD_BYTES} bytes (got {} bytes)",
            raw_bytes.len()
        ));
    }
    let sent: ShelfPayload = serde_json::from_slice(&raw_bytes)
        .map_err(|e| format!("Invalid Tabor shelf payload JSON: {e}"))?;
    validate_payload(&sent, Some(&project_root))?;

    Ok(sent)
}

fn invoke(
    payload_norm: &Path,
    argument: &Path,
    mut cmd: Command,
    sent: &ShelfPayload,
    dry_run: bool,
) -> Result<String, String> {
    cmd.arg("design-system").arg("push").arg(argument);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    if dry_run {
        cmd.arg("--dry-run");
    }
    cmd.stdin(Stdio::null());

    let output = cmd
        .output()
        .map_err(|e| format!("Failed to invoke Tabor CLI: {e}"))?;

    let stdout_text = String::from_utf8_lossy(&output.stdout);
    let stderr_text = String::from_utf8_lossy(&output.stderr);
    let exit_code = output.status.code();

    if dry_run {
        if !output.status.success() {
            return Err(format_cli_error(exit_code, &stdout_text, &stderr_text));
        }
        if let Ok(env) = serde_json::from_str::<CliErrorEnvelope>(stdout_text.trim()) {
            if !env.ok {
                return Err(format_cli_error(exit_code, &stdout_text, &stderr_text));
            }
        }
        return Ok(format!(
            "Dry run valid for project {} (revision {})",
            sent.project_id,
            &sent.source_revision[..12]
        ));
    }

    if exit_code == Some(3) {
        return Err(format_conflict_error(&stdout_text, &stderr_text));
    }

    if !output.status.success() {
        if let Some(conflict) =
            try_format_conflict(&stdout_text).or_else(|| try_format_conflict(&stderr_text))
        {
            return Err(conflict);
        }
        return Err(format_cli_error(exit_code, &stdout_text, &stderr_text));
    }

    let trimmed = stdout_text.trim();
    if let Some(conflict) = try_format_conflict(trimmed) {
        return Err(conflict);
    }

    let resp: CliSuccessResponse = serde_json::from_str(trimmed)
        .map_err(|e| format!("Tabor CLI returned invalid JSON response: {e}"))?;

    if !resp.ok {
        return Err(format_cli_error(exit_code, trimmed, &stderr_text));
    }
    if resp.project_id != sent.project_id {
        return Err(format!(
            "Tabor CLI reply projectId mismatch (expected {}, got {})",
            sent.project_id,
            sanitize_single_line(&resp.project_id, 64)
        ));
    }
    if resp.source_revision != sent.source_revision {
        return Err(format!(
            "Tabor CLI reply sourceRevision mismatch (expected {}, got {})",
            sent.source_revision,
            sanitize_single_line(&resp.source_revision, 80)
        ));
    }
    if resp.version == 0 {
        return Err("Tabor CLI reply version must be >= 1".into());
    }
    let id = sanitize_single_line(&resp.id, 128);
    if id.is_empty() {
        return Err("Tabor CLI reply missing id".into());
    }
    let url = validate_reply_url(&resp.url)?;
    let updated_at = sanitize_single_line(&resp.updated_at, 64);
    if updated_at.is_empty() {
        return Err("Tabor CLI reply missing updatedAt".into());
    }
    let prev_rev = match resp.previous_revision {
        Some(ref rev) => {
            if !is_lower_hex(rev, 64) {
                return Err("Tabor CLI reply contained invalid previousRevision".into());
            }
            Some(rev.clone())
        }
        None => sent.previous_revision.clone(),
    };

    let receipt_path = payload_norm.with_file_name(RECEIPT_FILE);
    if let Some(existing) = read_matching_receipt(&receipt_path, &sent.project_id) {
        if resp.version < existing.version {
            return Err(format!(
                "Refusing to overwrite local receipt with stale reply (reply version {} < local version {})",
                resp.version, existing.version
            ));
        }
        if resp.version == existing.version && resp.source_revision != existing.source_revision {
            return Err(format!(
                "Refusing to overwrite local receipt for version {} with conflicting revision",
                resp.version
            ));
        }
    }

    let receipt = ShelfReceipt {
        schema_version: SCHEMA_VERSION,
        id: id.clone(),
        project_id: sent.project_id.clone(),
        version: resp.version,
        source_revision: sent.source_revision.clone(),
        previous_revision: prev_rev,
        changed: resp.changed,
        editorial_preserved: resp.editorial_preserved,
        url: url.clone(),
        updated_at,
    };

    let mut receipt_bytes = serde_json::to_vec_pretty(&receipt)
        .map_err(|e| format!("Failed to serialize local receipt: {e}"))?;
    receipt_bytes.push(b'\n');
    atomic_write(&receipt_path, &receipt_bytes)
        .map_err(|e| format!("Failed to write local receipt: {e}"))?;

    let state = if resp.changed {
        "published"
    } else {
        "unchanged"
    };
    Ok(format!(
        "Tabor shelf {state} v{} ({id}) at {url}",
        resp.version
    ))
}

// ---------------------------------------------------------------------------------------------
// Payload construction
// ---------------------------------------------------------------------------------------------

fn pack_label(p: &StylePack) -> String {
    let raw = if !p.name.trim().is_empty() {
        p.name.trim()
    } else if !p.id.trim().is_empty() {
        p.id.trim()
    } else {
        "Atomic"
    };
    let clean = strip_angle_brackets(&sanitize_single_line(raw, 80));
    if clean.is_empty() {
        "Atomic".to_owned()
    } else {
        clean
    }
}

fn build_title(p: &StylePack) -> String {
    let label = pack_label(p);
    let combined = format!("{label} design system");
    truncate_chars(&combined, MAX_TITLE_CHARS)
}

fn build_summary(s: &Scene, p: &StylePack, checks: &[ContrastCheck]) -> String {
    let label = pack_label(p);
    let pass_count = checks.iter().filter(|c| c.passes()).count();
    let total = checks.len();
    let active = strip_angle_brackets(&sanitize_single_line(&active_mode(p), 64));
    let specs = s.nodes.values().filter(|n| n.is_frame()).count();
    let combined = if is_atomic_identity(s, p) {
        format!(
            "Use the detailed Atomic mark for large artwork and the compact mark below 64 px. The two waves frame a single nucleus in orange and navy. In {active} mode, {pass_count} of {total} contrast checks pass."
        )
    } else {
        let noun = if specs == 1 { "frame" } else { "frames" };
        format!(
            "{label} has {specs} {noun}, eight color roles and six type styles. In {active} mode, {pass_count} of {total} contrast checks pass. The entrance animation uses the {} curve.",
            p.motion.curve.as_str()
        )
    };
    truncate_chars(
        &sanitize_single_line(&combined, MAX_SUMMARY_CHARS),
        MAX_SUMMARY_CHARS,
    )
}

fn is_atomic_identity(s: &Scene, p: &StylePack) -> bool {
    p.id == "atomic"
        && ["Atomic", "Compact", "Reverse", "App icon"]
            .iter()
            .all(|&name| {
                s.nodes
                    .values()
                    .any(|node| node.is_frame() && node.label() == name)
            })
}

fn build_markdown(s: &Scene, p: &StylePack, checks: &[ContrastCheck]) -> String {
    let label = pack_label(p);
    let modes = pack_modes(p);
    let active = md_safe(&active_mode(p));
    let pass_count = checks.iter().filter(|c| c.passes()).count();

    let mut md = String::with_capacity(2048);
    if is_atomic_identity(s, p) {
        let _ = writeln!(md, "## Using the Atomic mark\n");
        let _ = writeln!(
            md,
            "Keep the waves and the nucleus together. Use the detailed mark at 64 px and above. Below 64 px the two rings of dots disappear, so switch to Compact. Use Reverse on navy. Reserve the rounded tile for app icons.\n"
        );
        let _ = writeln!(
            md,
            "| Asset | Best use |\n| --- | --- |\n| Atomic | Large artwork, title cards and print |\n| Compact | Toolbars and small placements |\n| Reverse | Dark surfaces |\n| App icon | Dock, desktop and taskbar |\n"
        );
        let _ = writeln!(
            md,
            "For Slate, use the transparent SVG for a flat mark. Export a transparent PNG to keep a shader finish, or a ProRes 4444 MOV for motion with alpha.\n"
        );
    }
    let _ = writeln!(md, "## Overview");
    let _ = writeln!(
        md,
        "- {label} uses the `{}` pack.",
        md_safe(if p.id.trim().is_empty() {
            "untitled"
        } else {
            p.id.trim()
        })
    );
    let _ = writeln!(
        md,
        "- {active} is active across {} available modes.",
        modes.len()
    );
    let _ = writeln!(
        md,
        "- {pass_count} of {} required color pairs pass their contrast checks.",
        checks.len()
    );
    let _ = writeln!(md, "- The canvas contains {} vector layers.", s.order.len());
    let _ = writeln!(md);

    let _ = writeln!(md, "## Contrast checks");
    let _ = writeln!(md, "| Pair | Colors | Measured | Minimum | Status |");
    let _ = writeln!(md, "| --- | --- | --- | --- | --- |");
    for c in checks {
        let fg = role_hex(&p.palette, c.fg);
        let bg = role_hex(&p.palette, c.bg);
        let status = if c.passes() { "PASS" } else { "FAIL" };
        let _ = writeln!(
            md,
            "| `{}` / `{}` | `{fg}` / `{bg}` | {:.2}:1 | {:.1}:1 | {status} |",
            c.fg, c.bg, c.ratio, c.min
        );
    }
    let _ = writeln!(md);

    if modes.len() > 1 {
        let _ = writeln!(md, "## Design modes");
        let _ = writeln!(
            md,
            "| Mode | Canvas (`bg`) | Surface | Primary Ink | Accent |"
        );
        let _ = writeln!(md, "| --- | --- | --- | --- | --- |");
        for mode_name in &modes {
            let mode_pack = if *mode_name == active_mode(p) {
                Ok(p.clone())
            } else {
                switch_mode(p, mode_name)
            };
            if let Ok(mp) = mode_pack {
                let marker = if *mode_name == active_mode(p) {
                    " (active)"
                } else {
                    ""
                };
                let _ = writeln!(
                    md,
                    "| {}{marker} | `{}` | `{}` | `{}` | `{}` |",
                    md_safe(mode_name),
                    role_hex(&mp.palette, "bg"),
                    role_hex(&mp.palette, "surface"),
                    role_hex(&mp.palette, "ink"),
                    role_hex(&mp.palette, "accent"),
                );
            }
        }
        let _ = writeln!(md);
    }

    let enter_f = finite_clamped(&p.motion.enter_frames, 16.0, 1.0, 120.0);
    let exit_f = finite_clamped(&p.motion.exit_frames, 10.0, 1.0, 120.0);
    let enter_ms = (enter_f * 1000.0 / 30.0).round() as u32;
    let exit_ms = (exit_f * 1000.0 / 30.0).round() as u32;

    let _ = writeln!(md, "## Typography and motion");
    let _ = writeln!(
        md,
        "- Display uses {} at {:.0} px and weight {:.0}.",
        md_safe(&p.typography.display.family),
        finite_clamped(&p.typography.display.size_px, 96.0, 8.0, 320.0),
        finite_clamped(&p.typography.display.weight, 700.0, 100.0, 900.0),
    );
    let _ = writeln!(
        md,
        "- Body copy uses {} at {:.0} px and weight {:.0}.",
        md_safe(&p.typography.body.family),
        finite_clamped(&p.typography.body.size_px, 28.0, 8.0, 320.0),
        finite_clamped(&p.typography.body.weight, 400.0, 100.0, 900.0),
    );
    let _ = writeln!(
        md,
        "- Set numbers in {} at {:.0} px and weight {:.0}.",
        md_safe(&p.typography.mono.family),
        finite_clamped(&p.typography.mono.size_px, 24.0, 8.0, 320.0),
        finite_clamped(&p.typography.mono.weight, 500.0, 100.0, 900.0),
    );
    let _ = writeln!(
        md,
        "- The `{}` curve takes {enter_ms} ms to enter and {exit_ms} ms to exit. The spring uses stiffness {:.0} and damping {:.0}.",
        p.motion.curve.as_str(),
        finite_clamped(&p.motion.spring_stiffness, 260.0, 20.0, 1200.0),
        finite_clamped(&p.motion.spring_damping, 24.0, 1.0, 120.0),
    );
    let _ = writeln!(
        md,
        "- {} uses a {:.0} K key light, roughness {:.2} and a `{}` background.",
        p.scene3d.look.title(),
        finite_clamped(&p.scene3d.key_temp_k, 4800.0, 1800.0, 12000.0),
        finite_clamped(&p.scene3d.roughness_base, 0.45, 0.0, 1.0),
        safe_hex(&p.scene3d.world_bg),
    );

    if let Some(g) = &p.guardrails {
        let mut lines = Vec::new();
        if let Some(vp) = &g.voice_policy {
            lines.push(format!("- Follow voice policy `{}`.", md_safe(vp)));
        }
        if let Some(v) = g.ban_unrequested_gradients {
            if v {
                lines.push("- Use gradients only on request.".to_owned());
            }
        }
        if let Some(v) = g.ban_filler_badges {
            if v {
                lines.push("- Keep badges for meaningful states.".to_owned());
            }
        }
        if let Some(v) = g.require_source_for_charts {
            if v {
                lines.push("- Cite the source for each chart.".to_owned());
            }
        }
        if let Some(notes) = &g.notes {
            for note in notes {
                let clean = md_safe(note);
                if !clean.is_empty() {
                    lines.push(format!("- {clean}"));
                }
            }
        }
        if !lines.is_empty() {
            let _ = writeln!(md);
            let _ = writeln!(md, "## Guardrails");
            for line in lines {
                let _ = writeln!(md, "{line}");
            }
        }
    }

    truncate_chars(md.trim_end(), MAX_MARKDOWN_CHARS)
}

fn build_tokens(p: &StylePack) -> Vec<ShelfToken> {
    let mut tokens = Vec::new();
    let active = sanitize_single_line(&active_mode(p), 64);
    let modes = pack_modes(p);

    // 1. Active palette tokens
    for (role, kit_role, desc) in PALETTE_META {
        push_token(
            &mut tokens,
            format!("color.{role}"),
            role_hex(&p.palette, role),
            "color",
            Some(format!("--kit-{kit_role} ({desc})")),
        );
    }

    // 2. Typography tokens
    for role in REQUIRED_TYPE_ROLES {
        if let Some(tr) = p.typography.role(role) {
            let fam = sanitize_single_line(&tr.family, 64);
            let weight = finite_clamped(&tr.weight, 400.0, 100.0, 900.0).round() as u32;
            let size_px = finite_clamped(&tr.size_px, 16.0, 8.0, 320.0);
            let lh = finite_clamped(&tr.line_height, 1.3, 0.9, 2.4);
            let tracking = finite_clamped(&tr.tracking, 0.0, -0.1, 0.3);
            push_token(
                &mut tokens,
                format!("typography.{role}"),
                format!("{fam} {weight} {size_px:.0}px/{lh:.2}"),
                "typography",
                Some(format!("tracking {tracking:.2}em")),
            );
        }
    }

    // 3. Layout tokens
    push_token(
        &mut tokens,
        "layout.radius".into(),
        format!(
            "{:.1}px",
            finite_clamped(&p.layout.radius_px, 8.0, 0.0, 64.0)
        ),
        "layout",
        Some("Corner radius".into()),
    );
    push_token(
        &mut tokens,
        "layout.stroke".into(),
        format!(
            "{:.1}px",
            finite_clamped(&p.layout.stroke_px, 2.0, 0.0, 12.0)
        ),
        "layout",
        Some("Stroke width".into()),
    );
    push_token(
        &mut tokens,
        "layout.pad".into(),
        format!(
            "{:.1}px",
            finite_clamped(&p.layout.pad_px, 32.0, 0.0, 128.0)
        ),
        "layout",
        Some("Container padding".into()),
    );
    push_token(
        &mut tokens,
        "layout.safe_margin".into(),
        format!(
            "{:.1}%",
            finite_clamped(&p.layout.safe_margin_pct, 8.0, 0.0, 30.0)
        ),
        "layout",
        Some("Safe frame margin".into()),
    );
    push_token(
        &mut tokens,
        "layout.grain_opacity".into(),
        format!(
            "{:.3}",
            finite_clamped(&p.layout.grain_opacity, 0.04, 0.0, 0.25)
        ),
        "layout",
        Some("Film grain opacity".into()),
    );

    // 4. Motion tokens
    let enter_f = finite_clamped(&p.motion.enter_frames, 16.0, 1.0, 120.0);
    let exit_f = finite_clamped(&p.motion.exit_frames, 10.0, 1.0, 120.0);
    let enter_ms = (enter_f * 1000.0 / 30.0).round() as u32;
    let exit_ms = (exit_f * 1000.0 / 30.0).round() as u32;
    push_token(
        &mut tokens,
        "motion.curve".into(),
        p.motion.curve.as_str().to_owned(),
        "motion",
        Some("Primary easing profile".into()),
    );
    push_token(
        &mut tokens,
        "motion.enter".into(),
        format!("{enter_ms}ms"),
        "motion",
        Some(format!("{enter_f:.0} frames at 30 fps")),
    );
    push_token(
        &mut tokens,
        "motion.exit".into(),
        format!("{exit_ms}ms"),
        "motion",
        Some(format!("{exit_f:.0} frames at 30 fps")),
    );
    push_token(
        &mut tokens,
        "motion.spring_stiffness".into(),
        format!(
            "{:.0}",
            finite_clamped(&p.motion.spring_stiffness, 260.0, 20.0, 1200.0)
        ),
        "motion",
        None,
    );
    push_token(
        &mut tokens,
        "motion.spring_damping".into(),
        format!(
            "{:.0}",
            finite_clamped(&p.motion.spring_damping, 24.0, 1.0, 120.0)
        ),
        "motion",
        None,
    );

    // 5. 3D scene & shader tokens
    push_token(
        &mut tokens,
        "scene3d.look".into(),
        p.scene3d.look.as_str().to_owned(),
        "scene3d",
        Some(format!("3D look: {}", p.scene3d.look.title())),
    );
    push_token(
        &mut tokens,
        "scene3d.key_temp_k".into(),
        format!(
            "{:.0}K",
            finite_clamped(&p.scene3d.key_temp_k, 4800.0, 1800.0, 12000.0)
        ),
        "scene3d",
        Some("Key light color temperature".into()),
    );
    push_token(
        &mut tokens,
        "scene3d.key_fill_ratio".into(),
        format!(
            "{:.1}:1",
            finite_clamped(&p.scene3d.key_fill_ratio, 3.5, 1.0, 16.0)
        ),
        "scene3d",
        None,
    );
    push_token(
        &mut tokens,
        "scene3d.roughness_base".into(),
        format!(
            "{:.2}",
            finite_clamped(&p.scene3d.roughness_base, 0.45, 0.0, 1.0)
        ),
        "scene3d",
        None,
    );
    push_token(
        &mut tokens,
        "scene3d.freestyle_stroke".into(),
        format!(
            "{:.2}px",
            finite_clamped(&p.scene3d.freestyle_stroke_px, 1.5, 0.0, 8.0)
        ),
        "scene3d",
        None,
    );
    push_token(
        &mut tokens,
        "scene3d.world_bg".into(),
        safe_hex(&p.scene3d.world_bg),
        "scene3d",
        None,
    );
    if let Some(sh) = p.shader.as_ref().filter(|s| s.preset != ShaderPreset::None) {
        push_token(
            &mut tokens,
            "shader.preset".into(),
            sh.preset.as_str().to_owned(),
            "shader",
            Some(format!(
                "intensity {:.2}, scale {:.2}, animate {}",
                finite_clamped(&sh.intensity, 0.55, 0.0, 1.0),
                finite_clamped(&sh.scale, 1.0, 0.25, 4.0),
                sh.animate
            )),
        );
        push_token(
            &mut tokens,
            "shader.tint".into(),
            safe_hex(&sh.tint),
            "shader",
            None,
        );
    }

    // 6. Design modes metadata & per-mode token snapshots
    let mode_list: Vec<String> = modes
        .iter()
        .map(|m| sanitize_single_line(m, 64))
        .filter(|m| !m.is_empty())
        .collect();
    push_token(
        &mut tokens,
        "mode.active".into(),
        active.clone(),
        "mode",
        Some(format!("Modes: {}", mode_list.join(", "))),
    );

    if modes.len() > 1 {
        let mut used_mode_slugs = HashSet::new();
        for mode_name in &modes {
            let mode_pack = if *mode_name == active_mode(p) {
                Ok(p.clone())
            } else {
                switch_mode(p, mode_name)
            };
            let Ok(mp) = mode_pack else {
                continue;
            };
            let mslug = unique_slug(mode_name, "mode", &mut used_mode_slugs);
            let clean_mode = sanitize_single_line(mode_name, 64);
            for role in REQUIRED_PALETTE {
                push_token(
                    &mut tokens,
                    format!("mode.{mslug}.color.{role}"),
                    role_hex(&mp.palette, role),
                    "mode",
                    Some(format!("Mode {clean_mode} palette.{role}")),
                );
            }
            if mp.layout.radius_px != p.layout.radius_px {
                push_token(
                    &mut tokens,
                    format!("mode.{mslug}.layout.radius"),
                    format!(
                        "{:.1}px",
                        finite_clamped(&mp.layout.radius_px, 8.0, 0.0, 64.0)
                    ),
                    "mode",
                    Some(format!("Mode {clean_mode} radius override")),
                );
            }
            if mp.motion.curve != p.motion.curve {
                push_token(
                    &mut tokens,
                    format!("mode.{mslug}.motion.curve"),
                    mp.motion.curve.as_str().to_owned(),
                    "mode",
                    Some(format!("Mode {clean_mode} motion curve override")),
                );
            }
            if mp.scene3d.look != p.scene3d.look {
                push_token(
                    &mut tokens,
                    format!("mode.{mslug}.scene3d.look"),
                    mp.scene3d.look.as_str().to_owned(),
                    "mode",
                    Some(format!("Mode {clean_mode} 3D look override")),
                );
            }
        }
    }

    tokens
}

fn push_token(
    tokens: &mut Vec<ShelfToken>,
    name: String,
    value: String,
    group: &str,
    note: Option<String>,
) {
    if tokens.len() >= MAX_TOKENS {
        return;
    }
    let name = strip_angle_brackets(&sanitize_single_line(&name, 120));
    let value = strip_angle_brackets(&sanitize_single_line(&value, 200));
    if name.is_empty() || value.is_empty() {
        return;
    }
    let note = note
        .map(|n| strip_angle_brackets(&sanitize_single_line(&n, 200)))
        .filter(|n| !n.is_empty());
    tokens.push(ShelfToken {
        name,
        value,
        group: group.to_owned(),
        note,
    });
}

fn build_components(s: &Scene, checks: &[ContrastCheck]) -> Vec<ShelfComponent> {
    let mut out = Vec::new();
    let mut used_ids = HashSet::new();
    let ui_status = if checks.iter().all(ContrastCheck::passes) {
        "ready"
    } else {
        "draft"
    };

    // Real interactive UI specimens rendered in design-system.html by crate::article::refresh.
    let ui_specimens: [(&str, &str, &str); 6] = [
        (
            "button-specimens",
            "Buttons",
            "Compare primary, secondary, destructive and disabled buttons. Try the toggle to see its pressed state.",
        ),
        (
            "status-callouts",
            "Status and alerts",
            "Try the controls and check the messages that screen readers announce.",
        ),
        (
            "guardrails-disclosure",
            "Guidelines",
            "Expand the project guidelines to read the voice rules and notes.",
        ),
        (
            "accessible-form",
            "Form controls",
            "Choose an export target and check the field labels and error messages.",
        ),
        (
            "motion-stage",
            "Motion",
            "Replay the entrance and compare it with the timing curve. Reduced motion settings apply.",
        ),
        (
            "wcag-contrast-table",
            "Contrast checks",
            "Compare the measured and required ratios for each color pair.",
        ),
    ];

    for (id, name, summary) in ui_specimens {
        let slug = unique_slug(id, "specimen", &mut used_ids);
        push_component(&mut out, slug, name, ui_status, Some(summary.to_owned()));
    }

    // Real vector artwork / frame specimens from the current Scene.
    let mut frame_count = 0usize;
    for &id in &s.order {
        let Some(node) = s.nodes.get(id) else {
            continue;
        };
        if !node.is_frame() {
            continue;
        }
        frame_count += 1;
        let child_layers = s
            .order
            .iter()
            .filter_map(|&cid| s.nodes.get(cid))
            .filter(|n| n.parent == Some(id))
            .count();
        let bounds = node.bounds();
        let raw_label = node.label().trim();
        let display_name = if raw_label.is_empty() {
            format!("Frame {frame_count}")
        } else {
            strip_angle_brackets(&sanitize_single_line(raw_label, 80))
        };
        let slug = unique_slug(&display_name, "frame", &mut used_ids);
        let status = if child_layers > 0 { "ready" } else { "draft" };
        let summary = format!(
            "This {:.0} × {:.0} frame has {child_layers} child layers.",
            bounds.width().max(1.0),
            bounds.height().max(1.0)
        );
        push_component(&mut out, slug, &display_name, status, Some(summary));
    }

    if frame_count == 0 && !s.order.is_empty() {
        let bounds = s.export_bounds();
        let slug = unique_slug("scene-artwork", "artwork", &mut used_ids);
        let summary = format!(
            "The {} layers span {:.0} × {:.0} units.",
            s.order.len(),
            bounds.width().max(1.0),
            bounds.height().max(1.0)
        );
        push_component(&mut out, slug, "Scene Artwork", "ready", Some(summary));
    }

    out
}

fn push_component(
    out: &mut Vec<ShelfComponent>,
    id: String,
    name: &str,
    status: &str,
    summary: Option<String>,
) {
    if out.len() >= MAX_COMPONENTS {
        return;
    }
    let clean_name = strip_angle_brackets(&sanitize_single_line(name, 120));
    if id.is_empty() || clean_name.is_empty() {
        return;
    }
    let clean_summary = summary
        .map(|s| {
            truncate_chars(
                &strip_angle_brackets(&sanitize_single_line(&s, MAX_COMPONENT_SUMMARY_CHARS)),
                MAX_COMPONENT_SUMMARY_CHARS,
            )
        })
        .filter(|s| !s.is_empty());
    out.push(ShelfComponent {
        id,
        name: clean_name,
        status: status.to_owned(),
        summary: clean_summary,
    });
}

// ---------------------------------------------------------------------------------------------
// Bundle preparation & payload safety validation
// ---------------------------------------------------------------------------------------------

fn prepare_bundle(raw_html: &str, root: &Path) -> Result<String, String> {
    let cleaned = strip_local_links_block(raw_html);
    if cleaned.trim().is_empty() {
        return Err("Generated design-system.html bundle is empty".into());
    }
    if cleaned.len() > MAX_BUNDLE_BYTES {
        return Err(format!(
            "HTML bundle exceeds {MAX_BUNDLE_BYTES} UTF-8 bytes (got {} bytes)",
            cleaned.len()
        ));
    }
    validate_bundle_safety(&cleaned, Some(root))?;
    Ok(cleaned)
}

/// Removes the local-only `<div class="local-links">...</div>` block emitted by `article.rs`
/// so the hosted Tabor shelf bundle does not contain broken relative local links.
fn strip_local_links_block(html: &str) -> String {
    let marker = r#"<div class="local-links">"#;
    let Some(start) = html.find(marker) else {
        return html.to_owned();
    };
    let rest = &html[start + marker.len()..];
    let Some(end_rel) = rest.find("</div>") else {
        return html.to_owned();
    };
    let end = start + marker.len() + end_rel + "</div>".len();
    let mut out = String::with_capacity(html.len());
    out.push_str(&html[..start]);
    out.push_str(&html[end..]);
    out
}

fn validate_payload(payload: &ShelfPayload, root: Option<&Path>) -> Result<(), String> {
    if payload.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "Unsupported schemaVersion: {}",
            payload.schema_version
        ));
    }
    if !is_lower_hex(&payload.project_id, 32) {
        return Err("projectId must be 32 lowercase hex characters".into());
    }
    if !is_lower_hex(&payload.source_revision, 64) {
        return Err("sourceRevision must be 64 lowercase hex characters".into());
    }
    if let Some(prev) = &payload.previous_revision {
        if !is_lower_hex(prev, 64) {
            return Err("previousRevision must be 64 lowercase hex characters or null".into());
        }
    }
    if payload.title.is_empty()
        || payload.title.chars().count() > MAX_TITLE_CHARS
        || payload.title.contains('\n')
        || payload.title.contains('\r')
    {
        return Err("title must be a single line of 1..=120 characters".into());
    }
    if payload.summary.is_empty() || payload.summary.chars().count() > MAX_SUMMARY_CHARS {
        return Err("summary must be 1..=400 characters".into());
    }
    if let Some(md) = &payload.markdown {
        if md.chars().count() > MAX_MARKDOWN_CHARS {
            return Err("markdown exceeds 30,000 character cap".into());
        }
        if contains_raw_html_tag(md) {
            return Err("markdown must not contain raw HTML tags".into());
        }
        check_no_local_paths(md, root, "markdown")?;
    }
    if payload.bundle.is_empty() || payload.bundle.len() > MAX_BUNDLE_BYTES {
        return Err("bundle must be 1..=2,000,000 UTF-8 bytes".into());
    }
    validate_bundle_safety(&payload.bundle, root)?;

    if payload.tokens.len() > MAX_TOKENS {
        return Err(format!("tokens exceeds {MAX_TOKENS} item cap"));
    }
    if payload.components.len() > MAX_COMPONENTS {
        return Err(format!("components exceeds {MAX_COMPONENTS} item cap"));
    }

    check_no_local_paths(&payload.title, root, "title")?;
    check_no_local_paths(&payload.summary, root, "summary")?;
    if let Some(ticket) = &payload.ticket {
        check_no_local_paths(ticket, root, "ticket")?;
    }
    for tok in &payload.tokens {
        check_no_local_paths(&tok.name, root, "token.name")?;
        check_no_local_paths(&tok.value, root, "token.value")?;
        check_no_local_paths(&tok.group, root, "token.group")?;
        if let Some(note) = &tok.note {
            check_no_local_paths(note, root, "token.note")?;
        }
    }
    for comp in &payload.components {
        check_no_local_paths(&comp.id, root, "component.id")?;
        check_no_local_paths(&comp.name, root, "component.name")?;
        if let Some(sum) = &comp.summary {
            if sum.chars().count() > MAX_COMPONENT_SUMMARY_CHARS {
                return Err("component summary exceeds 200 character cap".into());
            }
            check_no_local_paths(sum, root, "component.summary")?;
        }
    }

    Ok(())
}

fn validate_bundle_safety(bundle: &str, root: Option<&Path>) -> Result<(), String> {
    let lower = bundle.to_ascii_lowercase();

    if lower.contains("data:image/svg+xml") {
        return Err("HTML bundle must not contain data:image/svg+xml URIs".into());
    }
    for forbidden in [
        "@import",
        "fetch(",
        "xmlhttprequest",
        "websocket",
        "eventsource",
        "sendbeacon(",
        "src=\"//",
        "src='//",
        "href=\"//",
        "href='//",
        "url(//",
        "url(\"//",
        "url('//",
    ] {
        if lower.contains(forbidden) {
            return Err(format!(
                "HTML bundle contains disallowed external network reference ({forbidden})"
            ));
        }
    }

    for scheme in ["http://", "https://"] {
        let mut offset = 0;
        while let Some(pos) = lower[offset..].find(scheme) {
            let abs = offset + pos;
            let tail = &lower[abs..];
            let allowed_ns = tail.starts_with("http://www.w3.org/2000/svg")
                || tail.starts_with("https://www.w3.org/2000/svg")
                || tail.starts_with("http://www.w3.org/1999/xlink");
            if !allowed_ns {
                return Err("HTML bundle must not contain external http(s) URLs".into());
            }
            offset = abs + scheme.len();
        }
    }

    check_no_local_paths(bundle, root, "bundle")
}

fn check_no_local_paths(text: &str, root: Option<&Path>, field: &str) -> Result<(), String> {
    let lower = text.to_ascii_lowercase();
    if lower.contains("file://") {
        return Err(format!("Payload {field} must not contain file:// URIs"));
    }
    for prefix in [
        "/users/",
        "/home/",
        "/mnt/",
        "/private/var/",
        "/var/folders/",
    ] {
        if lower.contains(prefix) {
            return Err(format!(
                "Payload {field} must not contain local filesystem paths"
            ));
        }
    }
    if contains_windows_drive_path(text) {
        return Err(format!(
            "Payload {field} must not contain local Windows drive paths"
        ));
    }
    if let Some(r) = root {
        let norm = normalize(r);
        for candidate in [r.to_string_lossy(), norm.to_string_lossy()] {
            let s = candidate.trim();
            if s.len() >= 4 {
                if text.contains(s) {
                    return Err(format!(
                        "Payload {field} must not contain project-local root path"
                    ));
                }
                let fwd = s.replace('\\', "/");
                if fwd.len() >= 4 && text.contains(&fwd) {
                    return Err(format!(
                        "Payload {field} must not contain project-local root path"
                    ));
                }
            }
        }
    }
    Ok(())
}

fn contains_windows_drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 3 {
        return false;
    }
    for i in 0..b.len() - 2 {
        if b[i].is_ascii_alphabetic() && b[i + 1] == b':' && (b[i + 2] == b'\\' || b[i + 2] == b'/')
        {
            let prev_ok = i == 0 || !b[i - 1].is_ascii_alphanumeric();
            if prev_ok {
                return true;
            }
        }
    }
    false
}

fn contains_raw_html_tag(s: &str) -> bool {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes[i] == b'<' {
            if let Some(&next) = bytes.get(i + 1) {
                if next.is_ascii_alphabetic() || next == b'/' || next == b'!' || next == b'?' {
                    return true;
                }
            }
        }
    }
    false
}

// ---------------------------------------------------------------------------------------------
// CLI path validation, receipt reading & response parsing
// ---------------------------------------------------------------------------------------------

fn infer_project_root(payload_norm: &Path) -> PathBuf {
    let Some(parent) = payload_norm.parent() else {
        return payload_norm.to_path_buf();
    };
    if parent.file_name().and_then(|n| n.to_str()) == Some(GENERATED_DIR) {
        if let Some(root) = parent.parent() {
            return root.to_path_buf();
        }
    }
    parent.to_path_buf()
}

fn validate_cli_path(cli: &Path, project_root: &Path) -> Result<(), String> {
    if cli.as_os_str().is_empty() || !cli.is_absolute() {
        return Err("Tabor CLI path must be an absolute path".into());
    }
    if cli.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err("Tabor CLI path must not contain parent-directory traversal".into());
    }
    if !cli.is_file() {
        return Err("Tabor CLI path does not exist or is not a regular file".into());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(cli)
            .map_err(|e| format!("Failed to inspect Tabor CLI executable: {e}"))?;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err("Tabor CLI path is not executable".into());
        }
    }

    let cli_norm = normalize(cli);
    let root_norm = normalize(project_root);
    if cli_norm.starts_with(&root_norm) {
        return Err("Tabor CLI path must not be inside the project directory".into());
    }

    if let (Ok(cli_canon), Ok(root_canon)) = (fs::canonicalize(cli), fs::canonicalize(project_root))
    {
        if cli_canon.starts_with(&root_canon) {
            return Err(
                "Tabor CLI executable must not resolve inside the project directory".into(),
            );
        }
    }

    Ok(())
}

fn read_matching_receipt(path: &Path, project_id: &str) -> Option<ShelfReceipt> {
    let raw = fs::read_to_string(path).ok()?;
    let receipt: ShelfReceipt = serde_json::from_str(&raw).ok()?;
    if receipt.schema_version != SCHEMA_VERSION {
        return None;
    }
    if receipt.project_id != project_id {
        return None;
    }
    if receipt.version == 0 || !is_lower_hex(&receipt.source_revision, 64) {
        return None;
    }
    if let Some(ref prev) = receipt.previous_revision {
        if !is_lower_hex(prev, 64) {
            return None;
        }
    }
    Some(receipt)
}

fn validate_reply_url(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 2048 {
        return Err("Tabor CLI reply url is empty or too long".into());
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err("Tabor CLI reply url contains invalid characters".into());
    }
    let after_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| "Tabor CLI reply url must use http:// or https://".to_owned())?;
    let authority = after_scheme.split('/').next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err("Tabor CLI reply url authority is invalid".into());
    }
    Ok(trimmed.to_owned())
}

fn try_format_conflict(text: &str) -> Option<String> {
    let env: CliErrorEnvelope = serde_json::from_str(text.trim()).ok()?;
    if env.ok {
        return None;
    }
    let err = env.error?;
    if err.code != "conflict" {
        return None;
    }
    let msg = if err.message.trim().is_empty() {
        "previousRevision does not match current revision".to_owned()
    } else {
        sanitize_single_line(&err.message, 200)
    };
    let rev = err
        .current_revision
        .as_deref()
        .filter(|r| is_lower_hex(r, 64))
        .unwrap_or("unknown");
    let ver = err
        .current_version
        .map(|v| format!("v{v}"))
        .unwrap_or_else(|| "unknown".into());
    Some(format!(
        "Tabor shelf 409 conflict ({ver}, currentRevision {rev}): {msg}. Manual reconcile required; local receipt unchanged."
    ))
}

fn format_conflict_error(stdout: &str, stderr: &str) -> String {
    try_format_conflict(stdout)
        .or_else(|| try_format_conflict(stderr))
        .unwrap_or_else(|| {
            "Tabor shelf 409 conflict: previousRevision does not match remote head. Manual reconcile required; local receipt unchanged."
                .into()
        })
}

fn format_cli_error(exit_code: Option<i32>, stdout: &str, stderr: &str) -> String {
    for candidate in [stdout.trim(), stderr.trim()] {
        if let Ok(env) = serde_json::from_str::<CliErrorEnvelope>(candidate) {
            if let Some(err) = env.error {
                let code = if err.code.trim().is_empty() {
                    "error".to_owned()
                } else {
                    sanitize_single_line(&err.code, 48)
                };
                let msg = sanitize_single_line(&err.message, 240);
                return if msg.is_empty() {
                    format!("Tabor CLI failed ({code})")
                } else {
                    format!("Tabor CLI failed ({code}): {msg}")
                };
            }
        }
    }
    let code_str = exit_code
        .map(|c| format!("exit {c}"))
        .unwrap_or_else(|| "terminated by signal".into());
    format!("Tabor CLI failed ({code_str})")
}

// ---------------------------------------------------------------------------------------------
// Small formatting & hashing helpers
// ---------------------------------------------------------------------------------------------

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest.iter() {
        let _ = write!(out, "{b:02x}");
    }
    out
}

fn is_lower_hex(s: &str, expected_len: usize) -> bool {
    s.len() == expected_len
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn role_hex(palette: &crate::pack::Palette, role: &str) -> String {
    palette
        .get(role)
        .and_then(parse_hex)
        .map(to_hex)
        .unwrap_or_else(|| "#000000".to_owned())
}

fn safe_hex(raw: &str) -> String {
    parse_hex(raw)
        .map(to_hex)
        .unwrap_or_else(|| "#000000".to_owned())
}

fn finite_clamped(n: &serde_json::Number, fallback: f64, lo: f64, hi: f64) -> f64 {
    let v = num(n);
    if v.is_finite() {
        v.clamp(lo, hi)
    } else {
        fallback
    }
}

fn sanitize_single_line(raw: &str, max_chars: usize) -> String {
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    truncate_chars(&cleaned, max_chars)
}

fn strip_angle_brackets(s: &str) -> String {
    s.chars().filter(|&c| c != '<' && c != '>').collect()
}

fn md_safe(raw: &str) -> String {
    strip_angle_brackets(&sanitize_single_line(raw, 240))
        .replace('|', "/")
        .replace('`', "'")
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        return s.to_owned();
    }
    if max_chars <= 3 {
        return s.chars().take(max_chars).collect();
    }
    let mut out: String = s.chars().take(max_chars - 3).collect();
    while out.ends_with(' ') {
        out.pop();
    }
    out.push_str("...");
    out
}

fn unique_slug(raw: &str, fallback: &str, used: &mut HashSet<String>) -> String {
    let mut base = String::new();
    let mut last_dash = false;
    for ch in raw.chars() {
        let c = ch.to_ascii_lowercase();
        if c.is_ascii_alphanumeric() {
            base.push(c);
            last_dash = false;
        } else if !last_dash && !base.is_empty() {
            base.push('-');
            last_dash = true;
        }
        if base.len() >= 48 {
            break;
        }
    }
    while base.ends_with('-') {
        base.pop();
    }
    if base.is_empty() {
        base.push_str(fallback);
    }
    if used.insert(base.clone()) {
        return base;
    }
    for n in 2..=9999 {
        let candidate = format!("{base}-{n}");
        if used.insert(candidate.clone()) {
            return candidate;
        }
    }
    format!("{base}-x")
}

// ---------------------------------------------------------------------------------------------
// Offline fixture tests
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        pack::{Nudge, editorial_warm, paper_daylight},
        scene::Node,
        system_tokens,
    };
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let n = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("atomic-shelf-{label}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_scene() -> Scene {
        let mut s = Scene::default();
        s.project_id = "0123456789abcdef0123456789abcdef".into();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.frame_title = Some("Orbit Mark".into());
        let fid = s.add(frame);
        let mut circle = Node::new("Circle", 40.0, 40.0);
        circle.name = "Nucleus".into();
        circle.parent = Some(fid);
        s.add(circle);
        s
    }

    fn write_fake_cli(
        bin_dir: &Path,
        name: &str,
        exit_code: i32,
        reply_json: &str,
    ) -> (PathBuf, PathBuf) {
        fs::create_dir_all(bin_dir).unwrap();
        let reply_path = bin_dir.join(format!("{name}.reply.json"));
        let args_path = bin_dir.join(format!("{name}.args.txt"));
        fs::write(&reply_path, reply_json).unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let script = bin_dir.join(name);
            let body = format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\"\ncat \"{}\"\nexit {exit_code}\n",
                args_path.display(),
                reply_path.display()
            );
            fs::write(&script, body).unwrap();
            let mut perms = fs::metadata(&script).unwrap().permissions();
            perms.set_mode(0o755);
            fs::set_permissions(&script, perms).unwrap();
            (script, args_path)
        }

        #[cfg(windows)]
        {
            let script = bin_dir.join(format!("{name}.cmd"));
            let body = format!(
                "@echo off\r\n(\r\nif not \"%~1\"==\"\" echo %~1\r\nif not \"%~2\"==\"\" echo %~2\r\nif not \"%~3\"==\"\" echo %~3\r\nif not \"%~4\"==\"\" echo %~4\r\n) > \"{}\"\r\ntype \"{}\"\r\nexit /b {exit_code}\r\n",
                args_path.display(),
                reply_path.display()
            );
            fs::write(&script, body).unwrap();
            (script, args_path)
        }
    }

    #[test]
    fn refresh_generates_deterministic_payload_with_modes_and_specimens() {
        let root = temp_dir("refresh");
        let scene = sample_scene();
        let base = editorial_warm();
        let mut pack = system_tokens::duplicate(&base, "Daylight").unwrap();
        pack = pack.with_preset_tokens(&paper_daylight());

        crate::article::refresh(&root, &scene, &pack).unwrap();
        let out1 = refresh(&root, &scene, &pack).unwrap();
        let bytes1 = fs::read(&out1).unwrap();
        let out2 = refresh(&root, &scene, &pack).unwrap();
        let bytes2 = fs::read(&out2).unwrap();

        assert_eq!(out1, out2);
        assert_eq!(
            bytes1, bytes2,
            "refresh output must be byte-for-byte deterministic"
        );
        assert!(bytes1.len() <= MAX_PAYLOAD_BYTES);

        let payload: ShelfPayload = serde_json::from_slice(&bytes1).unwrap();
        assert_eq!(payload.schema_version, 1);
        assert_eq!(payload.project_id, scene.project_id);
        assert!(is_lower_hex(&payload.source_revision, 64));
        assert_eq!(payload.previous_revision, None);
        assert_eq!(payload.ticket, None);
        assert!(payload.bundle.contains("<!doctype html>"));
        assert!(!payload.bundle.contains(r#"<div class="local-links">"#));
        assert!(!payload.bundle.contains(r#"href="./"#));
        assert!(!payload.bundle.contains(&root.to_string_lossy().to_string()));
        assert!(
            payload
                .tokens
                .iter()
                .any(|t| t.name == "mode.active" && t.value == "Daylight")
        );
        assert!(
            payload
                .tokens
                .iter()
                .any(|t| t.name == "mode.base.color.bg")
        );
        assert!(
            payload
                .tokens
                .iter()
                .any(|t| t.name == "mode.daylight.color.bg")
        );
        assert!(
            payload
                .components
                .iter()
                .any(|c| c.id == "button-specimens")
        );
        assert!(
            payload
                .components
                .iter()
                .any(|c| c.id == "orbit-mark" && c.name == "Orbit Mark")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn refresh_rejects_local_paths_and_disallowed_bundle_content() {
        let root = temp_dir("unsafe-bundle");
        let scene = sample_scene();
        let pack = editorial_warm();
        let html_path = root.join(GENERATED_DIR).join(HTML_FILE);
        fs::create_dir_all(html_path.parent().unwrap()).unwrap();

        fs::write(
            &html_path,
            "<!doctype html><img src=\"data:image/svg+xml,<svg/>\"/>",
        )
        .unwrap();
        assert!(refresh(&root, &scene, &pack).is_err());

        fs::write(
            &html_path,
            "<!doctype html><script>fetch('https://example.com')</script>",
        )
        .unwrap();
        assert!(refresh(&root, &scene, &pack).is_err());

        fs::write(
            &html_path,
            format!("<!doctype html><p>{}</p>", root.display()),
        )
        .unwrap();
        assert!(refresh(&root, &scene, &pack).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deliver_enforces_cli_path_and_dry_run_without_receipt() {
        let base = temp_dir("deliver-dry");
        let root = base.join("project");
        let bin = base.join("bin");
        let scene = sample_scene();
        let pack = editorial_warm();

        crate::article::refresh(&root, &scene, &pack).unwrap();
        let payload_path = refresh(&root, &scene, &pack).unwrap();

        // Relative CLI path rejected.
        assert!(deliver(&payload_path, Path::new("tabor"), true).is_err());

        // Project-local CLI path rejected.
        let (in_proj_cli, _) = write_fake_cli(&root.join("tools"), "tabor", 0, r#"{"ok":true}"#);
        assert!(deliver(&payload_path, &in_proj_cli, true).is_err());

        // External absolute CLI in dry-run mode succeeds and writes no receipt.
        let (cli, args_path) = write_fake_cli(&bin, "tabor-dry", 0, r#"{"ok":true}"#);
        let msg = deliver(&payload_path, &cli, true).unwrap();
        assert!(msg.contains("Dry run valid"));
        assert!(!payload_path.with_file_name(RECEIPT_FILE).exists());

        let recorded = fs::read_to_string(&args_path).unwrap();
        let args: Vec<&str> = recorded
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect();
        assert_eq!(args.len(), 4);
        assert_eq!(args[0], "design-system");
        assert_eq!(args[1], "push");
        assert_eq!(Path::new(args[2]), normalize(&payload_path));
        assert_eq!(args[3], "--dry-run");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn deliver_records_receipt_chains_previous_revision_and_blocks_stale_or_409() {
        let base = temp_dir("deliver-live");
        let root = base.join("project");
        let bin = base.join("bin");
        let scene = sample_scene();
        let pack1 = editorial_warm();

        crate::article::refresh(&root, &scene, &pack1).unwrap();
        let payload_path = refresh(&root, &scene, &pack1).unwrap();
        let p1: ShelfPayload = serde_json::from_slice(&fs::read(&payload_path).unwrap()).unwrap();

        // Mismatched project/revision reply must not write receipt.
        let wrong_rev = "a".repeat(64);
        let bad_reply = format!(
            r#"{{"ok":true,"id":"01M9BAD","projectId":"{}","version":1,"sourceRevision":"{wrong_rev}","previousRevision":null,"changed":true,"editorialPreserved":true,"url":"https://shelf.example/p/01M9BAD","updatedAt":"2026-12-15T03:10:00.000Z","secretToken":"must-not-leak"}}"#,
            p1.project_id
        );
        let (bad_cli, _) = write_fake_cli(&bin, "tabor-bad", 0, &bad_reply);
        assert!(deliver(&payload_path, &bad_cli, false).is_err());
        assert!(!payload_path.with_file_name(RECEIPT_FILE).exists());

        // Valid v1 reply writes receipt without leaking unknown secret fields.
        let ok_v1 = format!(
            r#"{{"ok":true,"id":"01M9ONE","projectId":"{}","version":1,"sourceRevision":"{}","previousRevision":null,"changed":true,"editorialPreserved":true,"url":"https://shelf.example/p/01M9ONE","updatedAt":"2026-12-15T03:10:00.000Z","apiKey":"top-secret"}}"#,
            p1.project_id, p1.source_revision
        );
        let (ok_cli, _) = write_fake_cli(&bin, "tabor-v1", 0, &ok_v1);
        let msg = deliver(&payload_path, &ok_cli, false).unwrap();
        assert!(msg.contains("v1"));

        let receipt_path = payload_path.with_file_name(RECEIPT_FILE);
        let receipt_raw = fs::read_to_string(&receipt_path).unwrap();
        assert!(!receipt_raw.contains("top-secret"));
        assert!(!receipt_raw.contains("apiKey"));
        let receipt_v1: ShelfReceipt = serde_json::from_str(&receipt_raw).unwrap();
        assert_eq!(receipt_v1.version, 1);
        assert_eq!(receipt_v1.source_revision, p1.source_revision);

        // Re-running refresh with unchanged content stays idempotent (keeps previousRevision: null).
        refresh(&root, &scene, &pack1).unwrap();
        let p1_retry: ShelfPayload =
            serde_json::from_slice(&fs::read(&payload_path).unwrap()).unwrap();
        assert_eq!(p1_retry.source_revision, p1.source_revision);
        assert_eq!(p1_retry.previous_revision, None);

        // Mutating pack advances sourceRevision and chains previousRevision to receipt v1.
        let pack2 = pack1.nudged(Nudge::Radius(4));
        crate::article::refresh(&root, &scene, &pack2).unwrap();
        refresh(&root, &scene, &pack2).unwrap();
        let p2: ShelfPayload = serde_json::from_slice(&fs::read(&payload_path).unwrap()).unwrap();
        assert_ne!(p2.source_revision, p1.source_revision);
        assert_eq!(
            p2.previous_revision.as_deref(),
            Some(p1.source_revision.as_str())
        );

        // 409 conflict (exit 3) must fail and must NOT rebase or touch the local receipt.
        let conflict_reply = format!(
            r#"{{"ok":false,"error":{{"code":"conflict","message":"previousRevision does not match current revision","currentRevision":"{}","currentVersion":2}}}}"#,
            "b".repeat(64)
        );
        let (conflict_cli, _) = write_fake_cli(&bin, "tabor-409", 3, &conflict_reply);
        let err = deliver(&payload_path, &conflict_cli, false).unwrap_err();
        assert!(err.contains("409 conflict"));
        let receipt_after_409: ShelfReceipt =
            serde_json::from_str(&fs::read_to_string(&receipt_path).unwrap()).unwrap();
        assert_eq!(receipt_after_409, receipt_v1);

        // Advance to v2, then verify a stale v1 reply cannot overwrite v2 receipt.
        let ok_v2 = format!(
            r#"{{"ok":true,"id":"01M9ONE","projectId":"{}","version":2,"sourceRevision":"{}","previousRevision":"{}","changed":true,"editorialPreserved":true,"url":"https://shelf.example/p/01M9ONE","updatedAt":"2026-12-15T03:15:00.000Z"}}"#,
            p2.project_id, p2.source_revision, p1.source_revision
        );
        let (ok_v2_cli, _) = write_fake_cli(&bin, "tabor-v2", 0, &ok_v2);
        deliver(&payload_path, &ok_v2_cli, false).unwrap();

        let stale_reply = format!(
            r#"{{"ok":true,"id":"01M9ONE","projectId":"{}","version":1,"sourceRevision":"{}","previousRevision":null,"changed":false,"editorialPreserved":true,"url":"https://shelf.example/p/01M9ONE","updatedAt":"2026-12-15T03:10:00.000Z"}}"#,
            p2.project_id, p2.source_revision
        );
        let (stale_cli, _) = write_fake_cli(&bin, "tabor-stale", 0, &stale_reply);
        let stale_err = deliver(&payload_path, &stale_cli, false).unwrap_err();
        assert!(stale_err.contains("stale"));
        let receipt_after_stale: ShelfReceipt =
            serde_json::from_str(&fs::read_to_string(&receipt_path).unwrap()).unwrap();
        assert_eq!(receipt_after_stale.version, 2);

        let _ = fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod sync_tests {
    use super::*;
    #[test]
    fn windows_route_local_drive_only() {
        assert_eq!(
            wsl_path(r"C:\Projects\Atomic identity\one.json").unwrap(),
            "/mnt/c/Projects/Atomic identity/one.json"
        );
        assert_eq!(wsl_path(r"\\?\D:\foo.json").unwrap(), "/mnt/d/foo.json");
        assert_eq!(
            wsl_path(r"\\wsl.localhost\Ubuntu\home\alice\proj\one.json").unwrap(),
            "/home/alice/proj/one.json"
        );
        assert_eq!(
            wsl_path(r"\\wsl$\Ubuntu-24.04\home\alice\proj\one.json").unwrap(),
            "/home/alice/proj/one.json"
        );
        assert_eq!(
            wsl_path(r"\\?\UNC\wsl.localhost\Ubuntu\home\alice\one.json").unwrap(),
            "/home/alice/one.json"
        );
        for bad in [
            r"C:local.json",
            r"\\server\foo.json",
            r"\\wsl.localhost\Ubuntu\..\etc\passwd",
            "/foo.json",
            "C:/../x",
            "C:/x/../../z",
            "🇧🇷",
        ] {
            assert!(wsl_path(bad).is_err());
        }
    }
    #[test]
    fn article_link_needs_both_folder_and_project_id() {
        let id = "a".repeat(32);
        let root = normalize(Path::new("Board"));
        let route = Settings {
            cli: PathBuf::from("noop"),
            distribution: None,
            projects: vec![Binding {
                folder: root.clone(),
                id: id.clone(),
            }],
        };
        assert!(route.matches(&root, &id));
        assert!(!route.matches(&root.join("Other"), &id));
        assert!(!route.matches(&root, &"b".repeat(32)));
    }
}
