//! Unified Decision Router: typed `noul` (yes / no / unknown), `choice` and `score` verdicts
//! from two hosted decision APIs behind one Rust API.
//!
//! - **Jev** (`POST https://api.typesafe.ai/v1/systemone`): text-only fast lane.
//! - **Gemini Decision 2** (`POST https://generativelanguage.googleapis.com/v1beta/decisions`):
//!   multimodal, high-accuracy lane.
//!
//! Nothing here runs unless a caller opts in (`atomic_lint` with `visualCheck: true`,
//! `atomic --decision-shadow`, `atomic --decision-status`). Every failure (missing key, spend cap,
//! offline, timeout, HTTP error) comes back as a structured, non-fatal fallback
//! (`{ ok: false, fallback: true, reason }`) so the deterministic core never depends on it.
//!
//! Requests go through the OS `curl` (no HTTP crates). The API key travels in a curl config read
//! from stdin (`--config -`), so it never appears on argv, on disk, in logs or in the ledger.

use crate::pack::atomic_write;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Instant;

pub(crate) const JEV_ENDPOINT: &str = "https://api.typesafe.ai/v1/systemone";
pub(crate) const DECISION2_ENDPOINT: &str =
    "https://generativelanguage.googleapis.com/v1beta/decisions";
pub(crate) const DECISION2_MODEL: &str = "gemini-decision-2";
pub(crate) const JEV_MODEL: &str = "systemone";

pub(crate) const SLOT_DECISION_BYO: &str = "decision2-byo";
pub(crate) const SLOT_DECISION_HOSTED: &str = "decision2-hosted";
#[cfg(target_os = "macos")]
const MACOS_KEYCHAIN_SERVICE: &str = "design.cello.atomic";
const MAX_SEALED_SECRET_BYTES: u64 = 16 * 1024;

pub(crate) const DEFAULT_MIN_CONFIDENCE: f64 = 0.85;
pub(crate) const DEFAULT_SOFT_WARN_USD: f64 = 8.0;
pub(crate) const DEFAULT_HARD_CAP_USD: f64 = 10.0;
const DEFAULT_TIMEOUT_SECS: u64 = 30;
/// Conservative pre-flight estimate for one media part (one image tile set).
const MEDIA_PART_TOKENS: u64 = 1290;
const MAX_SHADOW_ASSET_BYTES: u64 = 20 * 1024 * 1024;
const MAX_BORDERLINE_STRINGS: usize = 8;
const MAX_BATCH_PAGES: usize = 8;
const STATUS_MARKER: &str = "__ATOMIC_HTTP_STATUS__";

// ---------------------------------------------------------------------------------------------
// Providers & keys
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Provider {
    Jev,
    Decision2,
}

impl Provider {
    pub(crate) fn endpoint(self) -> &'static str {
        match self {
            Self::Jev => JEV_ENDPOINT,
            Self::Decision2 => DECISION2_ENDPOINT,
        }
    }

    pub(crate) fn model(self) -> &'static str {
        match self {
            Self::Jev => JEV_MODEL,
            Self::Decision2 => DECISION2_MODEL,
        }
    }

    /// Input price in USD per million tokens; output is free on both lanes.
    pub(crate) fn usd_per_million_input(self) -> f64 {
        match self {
            Self::Jev => 0.042,
            Self::Decision2 => 0.10,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Jev => "jev",
            Self::Decision2 => "decision2",
        }
    }

    fn auth_header_name(self) -> &'static str {
        match self {
            Self::Jev => "Authorization",
            Self::Decision2 => "x-goog-api-key",
        }
    }

    fn auth_header_value(self, key: &Secret) -> String {
        match self {
            Self::Jev => format!("Bearer {}", key.expose()),
            Self::Decision2 => key.expose().to_owned(),
        }
    }

    pub(crate) fn cost_usd(self, input_tokens: u64) -> f64 {
        input_tokens as f64 * self.usd_per_million_input() / 1_000_000.0
    }
}

/// An API key. Never `Serialize`, and `Debug` / `Display` print `<redacted>`.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Secret(String);

impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl fmt::Display for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<redacted>")
    }
}

impl Secret {
    /// Accepts a trimmed single-line printable ASCII key without quotes or backslashes.
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        let k = raw.lines().next().unwrap_or("").trim();
        let valid = (8..=512).contains(&k.len())
            && k.bytes().all(|b| b.is_ascii_graphic() && b != b'"' && b != b'\\');
        valid.then(|| Self(k.to_owned()))
    }

    fn expose(&self) -> &str {
        &self.0
    }

    /// Replaces every occurrence of the key in `text`.
    pub(crate) fn redact(&self, text: &str) -> String {
        text.replace(&self.0, "[redacted]")
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Keys {
    pub jev: Option<Secret>,
    pub decision2: Option<Secret>,
    pub mode: crate::recent::DecisionComputeMode,
    pub hosted_endpoint: Option<String>,
}

impl Keys {
    pub(crate) fn get(&self, p: Provider) -> Option<&Secret> {
        match p {
            Provider::Jev => self.jev.as_ref(),
            Provider::Decision2 => self.decision2.as_ref(),
        }
    }

    /// Key presence only (booleans), never key material.
    pub(crate) fn presence(&self) -> Value {
        json!({ "jev": self.jev.is_some(), "decision2": self.decision2.is_some() })
    }

    fn hosted_endpoint_if_active(&self) -> Option<&str> {
        (self.mode == crate::recent::DecisionComputeMode::Hosted)
            .then_some(self.hosted_endpoint.as_deref())
            .flatten()
    }
}

/// Explicit optimized fallback returned when `DecisionComputeMode::Off` is active.
pub(crate) fn off_mode_fallback(provider: Option<Provider>) -> Fallback {
    Fallback::new("decision_disabled_sota_fallback", provider).detail(
        "Decision compute is Off; deterministic Rust lint runs first and SOTA agent inspects only when needed",
    )
}

fn hosted_not_signed_in_fallback() -> Fallback {
    Fallback::new("hosted_not_signed_in", Some(Provider::Decision2))
        .detail("Hosted Decision mode is not signed in or has no HTTPS endpoint configured")
}

// ---------------------------------------------------------------------------------------------
// OS-sealed secret container (zero new crates)
// ---------------------------------------------------------------------------------------------

fn is_valid_secret_slot(slot: &str) -> bool {
    !slot.is_empty()
        && slot.len() <= 64
        && slot
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn secret_dir_override() -> Option<PathBuf> {
    std::env::var_os("ATOMIC_SECRET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

#[allow(dead_code)]
fn save_secret_file(dir: &Path, slot: &str, secret: &Secret) -> Result<(), String> {
    use std::io::Write;
    std::fs::create_dir_all(dir)
        .map_err(|e| format!("could not create secret dir {}: {e}", dir.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    }
    let path = dir.join(format!("{slot}.secret"));
    let tmp = dir.join(format!(".{slot}-{}.tmp", uuid::Uuid::new_v4().simple()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(&tmp)
        .map_err(|e| format!("could not create secret temp file: {e}"))?;
    if let Err(e) = file.write_all(secret.expose().as_bytes()).and_then(|()| file.sync_all()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not write secret file: {e}"));
    }
    drop(file);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    if let Err(e) = std::fs::rename(&tmp, &path) {
        #[cfg(windows)]
        {
            let _ = std::fs::remove_file(&path);
            if std::fs::rename(&tmp, &path).is_ok() {
                return Ok(());
            }
        }
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("could not commit secret file: {e}"));
    }
    Ok(())
}

fn load_secret_file(dir: &Path, slot: &str) -> Option<Secret> {
    let path = dir.join(format!("{slot}.secret"));
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_SEALED_SECRET_BYTES {
        return None;
    }
    Secret::parse(&std::fs::read_to_string(&path).ok()?)
}

#[allow(dead_code)]
fn clear_secret_file(dir: &Path, slot: &str) -> Result<(), String> {
    let path = dir.join(format!("{slot}.secret"));
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("could not remove secret file: {e}")),
    }
}

#[cfg(target_os = "windows")]
#[allow(dead_code)]
fn dpapi_secret_path(slot: &str) -> Result<PathBuf, String> {
    Ok(crate::recent::app_data_dir()?.join("secrets").join(format!("{slot}.dpapi")))
}

#[cfg(target_os = "windows")]
#[allow(dead_code)]
fn save_dpapi_secret(slot: &str, secret: &Secret) -> Result<(), String> {
    use std::io::Write;
    let path = dpapi_secret_path(slot)?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("could not create secrets dir {}: {e}", parent.display()))?;
    }
    let script = concat!(
        "Add-Type -AssemblyName System.Security; ",
        "$raw = [Console]::In.ReadToEnd(); ",
        "$bytes = [System.Text.Encoding]::UTF8.GetBytes($raw); ",
        "$enc = [System.Security.Cryptography.ProtectedData]::Protect($bytes, $null, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); ",
        "[Console]::Out.Write([Convert]::ToBase64String($enc))"
    );
    let mut child = crate::encoding::quiet_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not launch powershell.exe for DPAPI: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(secret.expose().as_bytes())
            .map_err(|e| format!("could not pipe secret to DPAPI: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("DPAPI protect failed: {e}"))?;
    if !out.status.success() {
        return Err("DPAPI protect returned non-zero status".into());
    }
    let b64 = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    if b64.is_empty() {
        return Err("DPAPI protect produced empty ciphertext".into());
    }
    atomic_write(&path, b64.as_bytes())
        .map_err(|e| format!("could not write sealed secret: {e}"))
}

#[cfg(target_os = "windows")]
fn load_dpapi_secret(slot: &str) -> Option<Secret> {
    use std::io::Write;
    let path = dpapi_secret_path(slot).ok()?;
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SEALED_SECRET_BYTES {
        return None;
    }
    let b64 = std::fs::read_to_string(&path).ok()?;
    let script = concat!(
        "Add-Type -AssemblyName System.Security; ",
        "$b64 = [Console]::In.ReadToEnd().Trim(); ",
        "$enc = [Convert]::FromBase64String($b64); ",
        "$dec = [System.Security.Cryptography.ProtectedData]::Unprotect($enc, $null, [System.Security.Cryptography.DataProtectionScope]::CurrentUser); ",
        "[Console]::Out.Write([System.Text.Encoding]::UTF8.GetString($dec))"
    );
    let mut child = crate::encoding::quiet_command("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(b64.trim().as_bytes()).ok()?;
    }
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None;
    }
    Secret::parse(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(target_os = "windows")]
#[allow(dead_code)]
fn clear_dpapi_secret(slot: &str) -> Result<(), String> {
    let path = dpapi_secret_path(slot)?;
    match std::fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("could not remove sealed secret: {e}")),
    }
}

#[cfg(target_os = "windows")]
#[allow(dead_code)]
fn has_dpapi_secret(slot: &str) -> bool {
    dpapi_secret_path(slot)
        .ok()
        .and_then(|p| std::fs::symlink_metadata(p).ok())
        .is_some_and(|m| !m.file_type().is_symlink() && m.is_file() && m.len() > 0 && m.len() <= MAX_SEALED_SECRET_BYTES)
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
fn save_keychain_secret(slot: &str, secret: &Secret) -> Result<(), String> {
    use std::io::Write;
    let mut child = crate::encoding::quiet_command("security")
        .arg("-i")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not launch macOS security tool: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        let line = format!(
            "add-generic-password -U -s {MACOS_KEYCHAIN_SERVICE} -a {slot} -w \"{}\"\n",
            secret.expose()
        );
        stdin
            .write_all(line.as_bytes())
            .map_err(|e| format!("could not pipe secret to macOS Keychain: {e}"))?;
    }
    let out = child
        .wait_with_output()
        .map_err(|e| format!("macOS Keychain save failed: {e}"))?;
    if !out.status.success() {
        return Err("macOS Keychain add-generic-password failed".into());
    }
    Ok(())
}

#[cfg(target_os = "macos")]
fn load_keychain_secret(slot: &str) -> Option<Secret> {
    let out = crate::encoding::quiet_command("security")
        .args(["find-generic-password", "-s", MACOS_KEYCHAIN_SERVICE, "-a", slot, "-w"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Secret::parse(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
fn clear_keychain_secret(slot: &str) -> Result<(), String> {
    let _ = crate::encoding::quiet_command("security")
        .args(["delete-generic-password", "-s", MACOS_KEYCHAIN_SERVICE, "-a", slot])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .output();
    Ok(())
}

#[cfg(target_os = "macos")]
#[allow(dead_code)]
fn has_keychain_secret(slot: &str) -> bool {
    crate::encoding::quiet_command("security")
        .args(["find-generic-password", "-s", MACOS_KEYCHAIN_SERVICE, "-a", slot])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn sealed_secret_cache() -> &'static std::sync::Mutex<std::collections::HashMap<String, Option<String>>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, Option<String>>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Saves a secret into the OS-sealed container (or `ATOMIC_SECRET_DIR` when overridden).
#[allow(dead_code)]
pub(crate) fn save_sealed_secret(slot: &str, value: &str) -> Result<(), String> {
    if !is_valid_secret_slot(slot) {
        return Err(format!("invalid secret slot name: {slot}"));
    }
    let secret = Secret::parse(value)
        .ok_or_else(|| "secret value must be 8..=512 printable ASCII characters without quotes or backslashes".to_owned())?;
    if let Some(dir) = secret_dir_override() {
        return save_secret_file(&dir, slot, &secret);
    }
    if cfg!(test) {
        return Err("ATOMIC_SECRET_DIR must be set when saving secrets in tests".into());
    }
    let res = {
        #[cfg(target_os = "windows")]
        {
            save_dpapi_secret(slot, &secret)
        }
        #[cfg(target_os = "macos")]
        {
            save_keychain_secret(slot, &secret)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let dir = crate::recent::app_data_dir()?.join("secrets");
            save_secret_file(&dir, slot, &secret)
        }
    };
    if res.is_ok()
        && let Ok(mut guard) = sealed_secret_cache().lock()
    {
        guard.insert(slot.to_owned(), Some(secret.expose().to_owned()));
    }
    res
}

/// Loads a secret from the OS-sealed container (or `ATOMIC_SECRET_DIR` when overridden).
pub(crate) fn load_sealed_secret(slot: &str) -> Option<Secret> {
    if !is_valid_secret_slot(slot) {
        return None;
    }
    if let Some(dir) = secret_dir_override() {
        return load_secret_file(&dir, slot);
    }
    if cfg!(test) {
        return None;
    }
    if let Ok(guard) = sealed_secret_cache().lock()
        && let Some(cached) = guard.get(slot)
    {
        return cached.as_deref().and_then(Secret::parse);
    }
    let loaded = {
        #[cfg(target_os = "windows")]
        {
            load_dpapi_secret(slot)
        }
        #[cfg(target_os = "macos")]
        {
            load_keychain_secret(slot)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let dir = crate::recent::app_data_dir().ok()?.join("secrets");
            load_secret_file(&dir, slot)
        }
    };
    if let Ok(mut guard) = sealed_secret_cache().lock() {
        guard.insert(
            slot.to_owned(),
            loaded.as_ref().map(|s| s.expose().to_owned()),
        );
    }
    loaded
}

/// Clears a secret from the OS-sealed container (or `ATOMIC_SECRET_DIR` when overridden).
#[allow(dead_code)]
pub(crate) fn clear_sealed_secret(slot: &str) -> Result<(), String> {
    if !is_valid_secret_slot(slot) {
        return Err(format!("invalid secret slot name: {slot}"));
    }
    if let Some(dir) = secret_dir_override() {
        return clear_secret_file(&dir, slot);
    }
    if cfg!(test) {
        return Ok(());
    }
    let res = {
        #[cfg(target_os = "windows")]
        {
            clear_dpapi_secret(slot)
        }
        #[cfg(target_os = "macos")]
        {
            clear_keychain_secret(slot)
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        {
            let dir = crate::recent::app_data_dir()?.join("secrets");
            clear_secret_file(&dir, slot)
        }
    };
    if res.is_ok()
        && let Ok(mut guard) = sealed_secret_cache().lock()
    {
        guard.insert(slot.to_owned(), None);
    }
    res
}

/// Returns true if a secret is stored in `slot`.
#[allow(dead_code)]
pub(crate) fn has_sealed_secret(slot: &str) -> bool {
    if !is_valid_secret_slot(slot) {
        return false;
    }
    if let Some(dir) = secret_dir_override() {
        return load_secret_file(&dir, slot).is_some();
    }
    if cfg!(test) {
        return false;
    }
    #[cfg(target_os = "windows")]
    {
        has_dpapi_secret(slot)
    }
    #[cfg(target_os = "macos")]
    {
        has_keychain_secret(slot)
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        crate::recent::app_data_dir()
            .ok()
            .is_some_and(|d| load_secret_file(&d.join("secrets"), slot).is_some())
    }
}

/// Resolves keys respecting `Preferences.decision_mode`, sealed secret slots, env vars, and
/// standard config paths. Tests always see no keys.
pub(crate) fn resolve_keys() -> Keys {
    if cfg!(test) {
        return Keys::default();
    }
    let prefs = crate::recent::Preferences::load().ok();
    let mode = prefs
        .as_ref()
        .map_or(crate::recent::DecisionComputeMode::ByoKey, |p| p.decision_mode);
    let prefs_endpoint = prefs.and_then(|p| p.hosted_decision_endpoint);
    // The second folder is where keys lived before; existing setups keep working.
    let earlier = std::env::var_os("HOME")
        .filter(|v| !v.is_empty())
        .or_else(|| std::env::var_os("USERPROFILE").filter(|v| !v.is_empty()))
        .map(|home| PathBuf::from(home).join(".config").join("cello-kit"));
    let folders: Vec<PathBuf> = crate::recent::app_data_dir().ok().into_iter().chain(earlier).collect();
    resolve_keys_for_mode(
        mode,
        prefs_endpoint.as_deref(),
        &|k| std::env::var(k).ok(),
        &folders,
        &load_sealed_secret,
    )
}

/// Resolves keys for an explicit `DecisionComputeMode` without touching global state.
pub(crate) fn resolve_keys_for_mode(
    mode: crate::recent::DecisionComputeMode,
    prefs_hosted_endpoint: Option<&str>,
    env: &dyn Fn(&str) -> Option<String>,
    folders: &[PathBuf],
    load_sealed: &dyn Fn(&str) -> Option<Secret>,
) -> Keys {
    use crate::recent::{DecisionComputeMode, is_valid_hosted_decision_endpoint};
    match mode {
        DecisionComputeMode::Off => Keys {
            jev: None,
            decision2: None,
            mode: DecisionComputeMode::Off,
            hosted_endpoint: None,
        },
        DecisionComputeMode::Hosted => {
            let endpoint = prefs_hosted_endpoint
                .filter(|s| is_valid_hosted_decision_endpoint(s))
                .map(str::to_owned)
                .or_else(|| {
                    env("ATOMIC_HOSTED_DECISION_URL")
                        .filter(|s| is_valid_hosted_decision_endpoint(s))
                });
            Keys {
                jev: None,
                decision2: load_sealed(SLOT_DECISION_HOSTED),
                mode: DecisionComputeMode::Hosted,
                hosted_endpoint: endpoint,
            }
        }
        DecisionComputeMode::ByoKey => {
            let mut keys = resolve_keys_with(env, folders);
            if let Some(sealed) = load_sealed(SLOT_DECISION_BYO) {
                keys.decision2 = Some(sealed);
            }
            keys.mode = DecisionComputeMode::ByoKey;
            keys
        }
    }
}

/// Order per provider: `*_KEY_FILE` env, then `*_API_KEY` env, then `*.key` in each of `folders`.
pub(crate) fn resolve_keys_with(env: &dyn Fn(&str) -> Option<String>, folders: &[PathBuf]) -> Keys {
    let pick = |file_var: &str, key_var: &str, file_name: &str| -> Option<Secret> {
        if let Some(path) = env(file_var).filter(|v| !v.trim().is_empty())
            && let Some(k) = read_key_file(Path::new(path.trim()))
        {
            return Some(k);
        }
        if let Some(raw) = env(key_var)
            && let Some(k) = Secret::parse(&raw)
        {
            return Some(k);
        }
        folders.iter().find_map(|folder| read_key_file(&folder.join(file_name)))
    };
    Keys {
        jev: pick("JEV_KEY_FILE", "JEV_API_KEY", "jev.key"),
        decision2: pick("GEMINI_DECISION_KEY_FILE", "GEMINI_API_KEY", "gemini-decision.key"),
        mode: crate::recent::DecisionComputeMode::ByoKey,
        hosted_endpoint: None,
    }
}

fn read_key_file(path: &Path) -> Option<Secret> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > 4096 {
        return None;
    }
    Secret::parse(&std::fs::read_to_string(path).ok()?)
}

// ---------------------------------------------------------------------------------------------
// Questions & inputs
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum QuestionKind {
    /// Yes / no / unknown.
    Noul,
    Choice(Vec<String>),
    Score { min: u8, max: u8 },
}

impl QuestionKind {
    fn type_name(&self) -> &'static str {
        match self {
            Self::Noul => "noul",
            Self::Choice(_) => "choice",
            Self::Score { .. } => "score",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Question {
    pub id: String,
    pub prompt: String,
    pub kind: QuestionKind,
}

impl Question {
    pub(crate) fn noul(id: &str, prompt: &str) -> Self {
        Self { id: id.into(), prompt: prompt.into(), kind: QuestionKind::Noul }
    }

    pub(crate) fn choice(id: &str, prompt: &str, options: &[&str]) -> Self {
        Self {
            id: id.into(),
            prompt: prompt.into(),
            kind: QuestionKind::Choice(options.iter().map(|s| (*s).to_owned()).collect()),
        }
    }

    pub(crate) fn score(id: &str, prompt: &str, min: u8, max: u8) -> Self {
        Self { id: id.into(), prompt: prompt.into(), kind: QuestionKind::Score { min, max } }
    }

    fn to_json(&self) -> Value {
        let mut q = json!({ "type": self.kind.type_name(), "instructions": self.prompt });
        match &self.kind {
            QuestionKind::Noul => {}
            QuestionKind::Choice(opts) => {
                let mut criteria = serde_json::Map::new();
                for opt in opts {
                    criteria.insert(opt.clone(), Value::Null);
                }
                q["criteria"] = Value::Object(criteria);
            }
            QuestionKind::Score { min, max } => {
                let levels: Vec<String> = (*min..=*max).map(|n| n.to_string()).collect();
                q["criteria"] = json!(levels);
            }
        }
        q
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MediaKind {
    Image,
    Audio,
    Video,
    Document,
}

impl MediaKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Image => "image",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Document => "document",
        }
    }

    /// Media kind and MIME type from a file extension.
    pub(crate) fn from_extension(ext: &str) -> Option<(Self, &'static str)> {
        Some(match ext.to_ascii_lowercase().as_str() {
            "png" => (Self::Image, "image/png"),
            "jpg" | "jpeg" => (Self::Image, "image/jpeg"),
            "webp" => (Self::Image, "image/webp"),
            "gif" => (Self::Image, "image/gif"),
            "mp3" => (Self::Audio, "audio/mpeg"),
            "wav" => (Self::Audio, "audio/wav"),
            "mp4" => (Self::Video, "video/mp4"),
            "mov" => (Self::Video, "video/quicktime"),
            "webm" => (Self::Video, "video/webm"),
            "pdf" => (Self::Document, "application/pdf"),
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Part {
    Text(String),
    Media { kind: MediaKind, mime_type: String, data_b64: String },
}

impl Part {
    fn to_json(&self) -> Value {
        match self {
            Self::Text(t) => json!({ "type": "text", "text": t }),
            Self::Media { kind, mime_type, data_b64 } => {
                json!({ "type": kind.as_str(), "mime_type": mime_type, "data": data_b64 })
            }
        }
    }
}

/// One asset per request: a plain string, or a multimodal part list.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DecisionInput {
    Text(String),
    Parts(Vec<Part>),
}

impl DecisionInput {
    pub(crate) fn is_multimodal(&self) -> bool {
        matches!(self, Self::Parts(parts) if parts.iter().any(|p| matches!(p, Part::Media { .. })))
    }

    fn to_json(&self) -> Value {
        match self {
            Self::Text(t) => Value::String(t.clone()),
            Self::Parts(parts) => Value::Array(parts.iter().map(Part::to_json).collect()),
        }
    }

    /// Text-only form for the Jev lane (text parts joined); `None` when media is present.
    fn as_text(&self) -> Option<String> {
        match self {
            Self::Text(t) => Some(t.clone()),
            Self::Parts(parts) => {
                let mut out = Vec::new();
                for p in parts {
                    match p {
                        Part::Text(t) => out.push(t.as_str()),
                        Part::Media { .. } => return None,
                    }
                }
                Some(out.join("\n\n"))
            }
        }
    }

    fn estimate_tokens(&self) -> u64 {
        match self {
            Self::Text(t) => text_tokens(t),
            Self::Parts(parts) => parts
                .iter()
                .map(|p| match p {
                    Part::Text(t) => text_tokens(t),
                    Part::Media { .. } => MEDIA_PART_TOKENS,
                })
                .sum(),
        }
    }
}

fn text_tokens(t: &str) -> u64 {
    (t.chars().count() as u64).div_ceil(4)
}

/// Builds the single prefill request body for one asset and a batch of questions.
pub(crate) fn build_request(
    provider: Provider,
    input: &DecisionInput,
    questions: &[Question],
) -> Result<Value, Fallback> {
    let mut qs = serde_json::Map::new();
    for q in questions {
        qs.insert(q.id.clone(), q.to_json());
    }
    let questions_obj = Value::Object(qs);
    match provider {
        Provider::Decision2 => Ok(json!({
            "model": DECISION2_MODEL,
            "input": input.to_json(),
            "questions": questions_obj,
        })),
        Provider::Jev => {
            let text = input.as_text().ok_or_else(|| {
                Fallback::new("unsupported_input", Some(provider))
                    .detail("Jev is text-only; send media to Gemini Decision 2")
            })?;
            Ok(json!({
                "model": "jev-latest",
                "state": text,
                "questions": questions_obj,
            }))
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Verdicts & responses
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Verdict {
    pub id: String,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub answer: Value,
    pub confidence: Option<f64>,
    pub low_confidence: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub missing: bool,
}

fn first<'a>(v: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|k| v.get(*k)).filter(|x| !x.is_null())
}

fn normalize_answer(kind: &QuestionKind, raw: &Value, answer_obj: &Value) -> (Value, bool) {
    match kind {
        QuestionKind::Noul => {
            if let Some(p) = raw.as_f64()
                && p.is_finite()
                && (0.0..=1.0).contains(&p)
            {
                return (Value::String(if p >= 0.5 { "yes" } else { "no" }.into()), true);
            }
            let s = match raw {
                Value::Bool(true) => "yes".to_owned(),
                Value::Bool(false) => "no".to_owned(),
                Value::String(s) => s.trim().to_ascii_lowercase(),
                _ => String::new(),
            };
            let s = match s.as_str() {
                "yes" | "true" | "y" => "yes",
                "no" | "false" | "n" => "no",
                "unknown" | "unsure" | "n/a" => "unknown",
                _ => return (Value::String("unknown".into()), false),
            };
            (Value::String(s.into()), true)
        }
        QuestionKind::Choice(opts) => {
            let s = raw.as_str().map(str::trim).unwrap_or_default();
            match opts.iter().find(|o| o.eq_ignore_ascii_case(s)) {
                Some(o) => (Value::String(o.clone()), true),
                None => (raw.clone(), false),
            }
        }
        QuestionKind::Score { min, max } => match raw.as_f64() {
            Some(mut n) if n.is_finite() => {
                // Live Decisions API returns 0-indexed expected values (`0..=(max-min)`)
                // alongside a `legend` map (`{"0": "1", ...}`) even when criteria start at `min`.
                let zero_indexed = *min > 0
                    && answer_obj
                        .get("legend")
                        .and_then(Value::as_object)
                        .is_some_and(|l| l.contains_key("0"));
                if zero_indexed && (0.0..=f64::from(max.saturating_sub(*min))).contains(&n) {
                    n += f64::from(*min);
                }
                if n >= f64::from(*min) && n <= f64::from(*max) {
                    (json!(n), true)
                } else {
                    (raw.clone(), false)
                }
            }
            _ => (raw.clone(), false),
        },
    }
}

/// Parses a decision response, applying the confidence floor. Returns verdicts and input tokens.
pub(crate) fn parse_response(
    body: &Value,
    questions: &[Question],
    min_confidence: f64,
) -> Result<(Vec<Verdict>, Option<u64>), String> {
    let container = first(body, &["answers", "decisions", "results"])
        .ok_or("response has no answers map or array")?;
    let mut by_id: BTreeMap<&str, &Value> = BTreeMap::new();
    if let Some(obj) = container.as_object() {
        for (k, v) in obj {
            by_id.insert(k.as_str(), v);
        }
    } else if let Some(answers) = container.as_array() {
        for (ix, a) in answers.iter().enumerate() {
            let id = first(a, &["id", "question_id", "questionId"])
                .and_then(Value::as_str)
                .or_else(|| questions.get(ix).map(|q| q.id.as_str()));
            if let Some(id) = id {
                by_id.insert(id, a);
            }
        }
    } else {
        return Err("response answers must be an object or array".into());
    }
    let verdicts = questions
        .iter()
        .map(|q| {
            let Some(a) = by_id.get(q.id.as_str()) else {
                return Verdict {
                    id: q.id.clone(),
                    kind: q.kind.type_name(),
                    answer: Value::Null,
                    confidence: None,
                    low_confidence: true,
                    missing: true,
                };
            };
            let raw = match &q.kind {
                QuestionKind::Noul => first(a, &["noul", "probability", "answer", "value", "verdict"]),
                QuestionKind::Choice(_) => first(a, &["choice", "answer", "value", "verdict"]),
                QuestionKind::Score { .. } => first(a, &["score", "level", "answer", "value", "verdict"]),
            }
            .cloned()
            .unwrap_or(Value::Null);
            let (answer, valid) = normalize_answer(&q.kind, &raw, a);
            let confidence = first(a, &["confidence", "probability"])
                .and_then(Value::as_f64)
                .or_else(|| {
                    if matches!(q.kind, QuestionKind::Noul) {
                        raw.as_f64()
                            .filter(|p| p.is_finite() && (0.0..=1.0).contains(p))
                            .map(|p| p.max(1.0 - p))
                    } else {
                        None
                    }
                })
                .filter(|c| c.is_finite())
                .map(|c| c.clamp(0.0, 1.0));
            let low_confidence = !valid || confidence.is_none_or(|c| c < min_confidence);
            Verdict {
                id: q.id.clone(),
                kind: q.kind.type_name(),
                answer,
                confidence,
                low_confidence,
                missing: false,
            }
        })
        .collect();
    let usage = first(body, &["usage", "usageMetadata", "usage_metadata"]);
    let tokens = usage
        .and_then(|u| {
            first(
                u,
                &[
                    "total_input_tokens",
                    "input_tokens",
                    "prompt_tokens",
                    "inputTokens",
                    "promptTokenCount",
                    "prompt_token_count",
                    "total_tokens",
                ],
            )
        })
        .and_then(Value::as_u64);
    Ok((verdicts, tokens))
}

// ---------------------------------------------------------------------------------------------
// Fallbacks
// ---------------------------------------------------------------------------------------------

/// Non-fatal failure: serializes as `{ ok: false, fallback: true, reason, ... }`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct Fallback {
    pub ok: bool,
    pub fallback: bool,
    pub reason: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<Provider>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Fallback {
    pub(crate) fn new(reason: &'static str, provider: Option<Provider>) -> Self {
        Self { ok: false, fallback: true, reason, provider, detail: None }
    }

    fn detail(mut self, d: impl Into<String>) -> Self {
        let mut d: String = d.into();
        if d.len() > 240 {
            let mut cut = 240;
            while !d.is_char_boundary(cut) {
                cut -= 1;
            }
            d.truncate(cut);
        }
        self.detail = Some(d);
        self
    }

    pub(crate) fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or_else(|_| json!({ "ok": false, "fallback": true }))
    }
}

// ---------------------------------------------------------------------------------------------
// Transport
// ---------------------------------------------------------------------------------------------

/// One outgoing POST. Deliberately not `Debug`: `auth_value` holds the key.
pub(crate) struct HttpRequest<'a> {
    pub url: &'a str,
    pub auth_name: &'static str,
    pub auth_value: String,
    pub body: &'a Value,
    pub timeout_secs: u64,
}

pub(crate) struct HttpResponse {
    pub status: u16,
    pub body: Value,
}

#[derive(Debug)]
pub(crate) enum TransportError {
    Timeout,
    Offline(String),
    Other(String),
}

pub(crate) trait Transport {
    fn post(&self, req: &HttpRequest<'_>) -> Result<HttpResponse, TransportError>;
}

impl<F> Transport for F
where
    F: Fn(&HttpRequest<'_>) -> Result<HttpResponse, TransportError>,
{
    fn post(&self, req: &HttpRequest<'_>) -> Result<HttpResponse, TransportError> {
        self(req)
    }
}

/// HTTPS POST through the OS `curl`. The key rides in a curl config on stdin; the body goes in a
/// private temp file that is removed after the call.
pub(crate) struct CurlTransport;

struct TempFile(PathBuf);

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn write_private_temp(bytes: &[u8]) -> std::io::Result<TempFile> {
    use std::io::Write;
    let path = std::env::temp_dir()
        .join(format!("atomic-decision-{}.json", uuid::Uuid::new_v4().simple()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let guard = TempFile(path);
    let mut f = opts.open(&guard.0)?;
    f.write_all(bytes)?;
    f.sync_all()?;
    Ok(guard)
}

/// Quotes a value for a curl config file line.
fn curl_cfg_quote(v: &str) -> String {
    let mut out = String::with_capacity(v.len() + 2);
    out.push('"');
    for ch in v.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' => {}
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Transport for CurlTransport {
    fn post(&self, req: &HttpRequest<'_>) -> Result<HttpResponse, TransportError> {
        use std::io::Write;
        if let Err(msg) = crate::encoding::validate_public_https_url(req.url) {
            return Err(TransportError::Other(format!(
                "refusing invalid decision endpoint: {msg}"
            )));
        }
        let payload =
            serde_json::to_vec(req.body).map_err(|e| TransportError::Other(e.to_string()))?;
        let body_file = write_private_temp(&payload)
            .map_err(|e| TransportError::Other(format!("could not stage request body: {e}")))?;
        let config = format!(
            "url = {}\nheader = \"Content-Type: application/json\"\nheader = \"Accept: application/json\"\nheader = {}\ndata-binary = {}\n",
            curl_cfg_quote(req.url),
            curl_cfg_quote(&format!("{}: {}", req.auth_name, req.auth_value)),
            curl_cfg_quote(&format!("@{}", body_file.0.display())),
        );
        let curl = if cfg!(windows) { "curl.exe" } else { "curl" };
        let mut child = crate::encoding::quiet_command(curl)
            .args([
                "-sS",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-time",
                &req.timeout_secs.max(1).to_string(),
                "-X",
                "POST",
                "--write-out",
                &format!("\n{STATUS_MARKER}%{{http_code}}"),
                "--config",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| TransportError::Offline(format!("curl unavailable: {e}")))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(config.as_bytes())
                .map_err(|e| TransportError::Other(format!("could not pass request config: {e}")))?;
        }
        let out = child
            .wait_with_output()
            .map_err(|e| TransportError::Other(format!("curl did not finish: {e}")))?;
        drop(body_file);
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        match out.status.code() {
            Some(0) => {}
            Some(28) => return Err(TransportError::Timeout),
            Some(5 | 6 | 7) => return Err(TransportError::Offline(stderr)),
            _ => return Err(TransportError::Other(stderr)),
        }
        let text = String::from_utf8_lossy(&out.stdout);
        let (body_text, status_text) =
            text.rsplit_once(STATUS_MARKER).unwrap_or((text.as_ref(), "0"));
        let status = status_text.trim().parse::<u16>().unwrap_or(0);
        let body_text = body_text.trim_end_matches('\n');
        let body = serde_json::from_str(body_text)
            .unwrap_or_else(|_| Value::String(body_text.chars().take(400).collect()));
        Ok(HttpResponse { status, body })
    }
}

// ---------------------------------------------------------------------------------------------
// Spend ledger
// ---------------------------------------------------------------------------------------------

fn default_soft() -> f64 {
    DEFAULT_SOFT_WARN_USD
}
fn default_hard() -> f64 {
    DEFAULT_HARD_CAP_USD
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct MonthUsage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub calls: u64,
    #[serde(default)]
    pub estimated_usd: f64,
    #[serde(default)]
    pub refused: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warned_on: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capped_on: Option<String>,
}

/// `{ softWarnUsd, hardCapUsd, months: { "YYYY-MM": MonthUsage } }`, shared by both providers.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Ledger {
    #[serde(rename = "softWarnUsd", default = "default_soft")]
    pub soft_warn_usd: f64,
    #[serde(rename = "hardCapUsd", default = "default_hard")]
    pub hard_cap_usd: f64,
    #[serde(default)]
    pub months: BTreeMap<String, MonthUsage>,
}

impl Default for Ledger {
    fn default() -> Self {
        Self {
            soft_warn_usd: DEFAULT_SOFT_WARN_USD,
            hard_cap_usd: DEFAULT_HARD_CAP_USD,
            months: BTreeMap::new(),
        }
    }
}

impl Ledger {
    pub(crate) fn load(path: &Path) -> Result<Self, String> {
        match std::fs::read_to_string(path) {
            Ok(raw) => serde_json::from_str(&raw)
                .map_err(|e| format!("spend ledger is unreadable ({e}); fix or remove it")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("could not read spend ledger: {e}")),
        }
    }

    pub(crate) fn save(&self, path: &Path) -> Result<(), String> {
        let mut raw = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        raw.push('\n');
        atomic_write(path, raw.as_bytes()).map_err(|e| format!("could not write spend ledger: {e}"))
    }

    pub(crate) fn status(&self, month: &str) -> &'static str {
        let usd = self.months.get(month).map_or(0.0, |m| m.estimated_usd);
        if usd >= self.hard_cap_usd {
            "capped"
        } else if usd >= self.soft_warn_usd {
            "warn"
        } else {
            "ok"
        }
    }
}

pub(crate) fn today() -> String {
    crate::inspiration::now_iso8601()[..10].to_owned()
}

/// `ATOMIC_DECISION_LEDGER`, else `<app data>/Atomic/decision-usage.json`. Tests use a temp file.
pub(crate) fn default_ledger_path() -> Option<PathBuf> {
    if cfg!(test) {
        return Some(
            std::env::temp_dir().join(format!("atomic-decision-test-{}.json", std::process::id())),
        );
    }
    if let Some(p) = std::env::var_os("ATOMIC_DECISION_LEDGER").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    crate::recent::app_data_dir().ok().map(|d| d.join("decision-usage.json"))
}

// ---------------------------------------------------------------------------------------------
// Evaluate & route
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub(crate) struct EvalOptions {
    pub min_confidence: f64,
    pub timeout_secs: u64,
    pub ledger_path: Option<PathBuf>,
}

impl Default for EvalOptions {
    fn default() -> Self {
        Self {
            min_confidence: DEFAULT_MIN_CONFIDENCE,
            timeout_secs: DEFAULT_TIMEOUT_SECS,
            ledger_path: default_ledger_path(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Spend {
    pub month: String,
    pub month_usd: f64,
    pub warn: bool,
    pub capped: bool,
    pub soft_warn_usd: f64,
    pub hard_cap_usd: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ledger_error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Evaluation {
    pub ok: bool,
    pub provider: Provider,
    pub model: &'static str,
    pub verdicts: Vec<Verdict>,
    pub low_confidence_count: usize,
    pub min_confidence: f64,
    pub latency_ms: u64,
    pub input_tokens: u64,
    pub estimated_usd: f64,
    pub spend: Spend,
}

impl Evaluation {
    pub(crate) fn verdict(&self, id: &str) -> Option<&Verdict> {
        self.verdicts.iter().find(|v| v.id == id)
    }
}

/// Serializes an evaluation or its fallback.
pub(crate) fn outcome_json(r: &Result<Evaluation, Fallback>) -> Value {
    match r {
        Ok(e) => serde_json::to_value(e).unwrap_or_else(|e| {
            Fallback::new("bad_response", None).detail(e.to_string()).to_value()
        }),
        Err(f) => f.to_value(),
    }
}

/// Sends ONE batched request for one asset to `provider`, checking and recording spend.
#[allow(dead_code)]
pub(crate) fn evaluate(
    provider: Provider,
    key: &Secret,
    input: &DecisionInput,
    questions: &[Question],
    opts: &EvalOptions,
    transport: &dyn Transport,
) -> Result<Evaluation, Fallback> {
    evaluate_with_target(provider, key, None, input, questions, opts, transport)
}

fn evaluate_with_target(
    provider: Provider,
    key: &Secret,
    hosted_endpoint: Option<&str>,
    input: &DecisionInput,
    questions: &[Question],
    opts: &EvalOptions,
    transport: &dyn Transport,
) -> Result<Evaluation, Fallback> {
    let fb = |reason| Fallback::new(reason, Some(provider));
    if questions.is_empty() {
        return Err(fb("no_questions"));
    }
    let body = build_request(provider, input, questions)?;
    let ledger_path = opts
        .ledger_path
        .clone()
        .ok_or_else(|| fb("ledger_error").detail("no spend ledger path"))?;
    let day = today();
    let month = day[..7].to_owned();

    // Pre-flight cap check: fail closed before any network call.
    let mut ledger = Ledger::load(&ledger_path).map_err(|e| fb("ledger_error").detail(e))?;
    let estimate = input.estimate_tokens()
        + questions.iter().map(|q| text_tokens(&q.prompt) + 8).sum::<u64>();
    {
        let hard = ledger.hard_cap_usd;
        let entry = ledger.months.entry(month.clone()).or_default();
        if entry.estimated_usd >= hard || entry.estimated_usd + provider.cost_usd(estimate) > hard {
            entry.refused += 1;
            entry.capped_on.get_or_insert_with(|| day.clone());
            let spent = entry.estimated_usd;
            let _ = ledger.save(&ledger_path);
            return Err(fb("cap_exceeded")
                .detail(format!("monthly spend ${spent:.4} reached the ${hard:.2} cap")));
        }
    }

    let (url, auth_name, auth_value) = if let Some(endpoint) = hosted_endpoint {
        (endpoint, "Authorization", format!("Bearer {}", key.expose()))
    } else {
        (provider.endpoint(), provider.auth_header_name(), provider.auth_header_value(key))
    };
    let req = HttpRequest {
        url,
        auth_name,
        auth_value,
        body: &body,
        timeout_secs: opts.timeout_secs,
    };
    let started = Instant::now();
    let resp = transport.post(&req).map_err(|e| match e {
        TransportError::Timeout => fb("timeout"),
        TransportError::Offline(d) => fb("offline").detail(key.redact(&d)),
        TransportError::Other(d) => fb("transport_error").detail(key.redact(&d)),
    })?;
    let latency_ms = started.elapsed().as_millis() as u64;
    if !(200..300).contains(&resp.status) {
        let msg = resp
            .body
            .pointer("/error/message")
            .and_then(Value::as_str)
            .or_else(|| resp.body.as_str())
            .unwrap_or("");
        return Err(fb("http_error").detail(key.redact(&format!("HTTP {} {msg}", resp.status))));
    }
    let (verdicts, tokens) = parse_response(&resp.body, questions, opts.min_confidence)
        .map_err(|e| fb("bad_response").detail(e))?;
    let input_tokens = tokens.unwrap_or(estimate);
    let cost = provider.cost_usd(input_tokens);

    // Re-read so concurrent writers aren't clobbered, then record.
    let mut ledger = Ledger::load(&ledger_path).unwrap_or(ledger);
    let (soft, hard) = (ledger.soft_warn_usd, ledger.hard_cap_usd);
    let entry = ledger.months.entry(month.clone()).or_default();
    entry.input_tokens += input_tokens;
    entry.calls += 1;
    entry.estimated_usd += cost;
    let month_usd = entry.estimated_usd;
    let warn = month_usd >= soft;
    let capped = month_usd >= hard;
    if warn {
        entry.warned_on.get_or_insert_with(|| day.clone());
    }
    if capped {
        entry.capped_on.get_or_insert_with(|| day.clone());
    }
    let ledger_error = ledger.save(&ledger_path).err();
    let low_confidence_count = verdicts.iter().filter(|v| v.low_confidence).count();
    Ok(Evaluation {
        ok: true,
        provider,
        model: provider.model(),
        verdicts,
        low_confidence_count,
        min_confidence: opts.min_confidence,
        latency_ms,
        input_tokens,
        estimated_usd: cost,
        spend: Spend {
            month,
            month_usd,
            warn,
            capped,
            soft_warn_usd: soft,
            hard_cap_usd: hard,
            ledger_error,
        },
    })
}

/// Text-only goes to Jev (or Gemini Decision 2 when only that key exists); media or
/// `prefer_decision2` goes to Gemini Decision 2.
pub(crate) fn route(
    input: &DecisionInput,
    keys: &Keys,
    prefer_decision2: bool,
) -> Result<Provider, Fallback> {
    match keys.mode {
        crate::recent::DecisionComputeMode::Off => return Err(off_mode_fallback(None)),
        crate::recent::DecisionComputeMode::Hosted => {
            if keys.decision2.is_some() && keys.hosted_endpoint.is_some() {
                return Ok(Provider::Decision2);
            }
            return Err(hosted_not_signed_in_fallback());
        }
        crate::recent::DecisionComputeMode::ByoKey => {}
    }
    if input.is_multimodal() || prefer_decision2 {
        return keys
            .decision2
            .as_ref()
            .map(|_| Provider::Decision2)
            .ok_or_else(|| {
                Fallback::new("missing_key", Some(Provider::Decision2))
                    .detail("no Gemini Decision 2 key configured")
            });
    }
    if keys.jev.is_some() {
        Ok(Provider::Jev)
    } else if keys.decision2.is_some() {
        Ok(Provider::Decision2)
    } else {
        Err(Fallback::new("missing_key", None).detail("no Jev or Gemini Decision 2 key configured"))
    }
}

pub(crate) fn route_and_evaluate(
    input: &DecisionInput,
    questions: &[Question],
    keys: &Keys,
    prefer_decision2: bool,
    opts: &EvalOptions,
    transport: &dyn Transport,
) -> Result<Evaluation, Fallback> {
    let provider = route(input, keys, prefer_decision2)?;
    let key = keys.get(provider).ok_or_else(|| Fallback::new("missing_key", Some(provider)))?;
    evaluate_with_target(
        provider,
        key,
        keys.hosted_endpoint_if_active(),
        input,
        questions,
        opts,
        transport,
    )
}

// ---------------------------------------------------------------------------------------------
// Visual check (atomic_lint visualCheck: true)
// ---------------------------------------------------------------------------------------------

pub(crate) fn visual_questions() -> Vec<Question> {
    vec![
        Question::noul(
            "visual_hierarchy_clear",
            "Is the visual hierarchy clear and easy to scan (one clear focal point for a single screen, or clean intentional grouping and order for a multi-card grid, brand guide, or moodboard)?",
        ),
        Question::noul(
            "no_awkward_crop_or_clip",
            "Is everything free of awkward crops, clipped text or elements cut off at the edges?",
        ),
        Question::noul(
            "balanced_whitespace_and_alignment",
            "Are margins, padding, alignment, and breathing room balanced without cramped sections or awkward dead space?",
        ),
        Question::noul(
            "looks_polished_not_slop",
            "Does this look like deliberate, polished design rather than generic AI-generated filler?",
        ),
        Question::noul(
            "text_readable_at_glance",
            "Is all of the text readable at a glance (size, contrast, line length)? Answer yes if the frame has no text.",
        ),
        Question::score(
            "overall_craft_score",
            "Rate the overall craft: 1 broken, 2 rough, 3 acceptable, 4 strong, 5 exemplary.",
            1,
            5,
        ),
    ]
}

/// One `real_ui_vs_slop` choice per borderline string flagged by the deterministic lint.
pub(crate) fn slop_questions(strings: &[String]) -> Vec<Question> {
    strings
        .iter()
        .take(MAX_BORDERLINE_STRINGS)
        .enumerate()
        .map(|(i, s)| {
            let id = if i == 0 { "real_ui_vs_slop".to_owned() } else { format!("real_ui_vs_slop_{}", i + 1) };
            Question {
                id,
                prompt: format!(
                    "Is the on-screen string \"{s}\" real product UI copy, or slop (leaked prompt, filler, fake chrome)?"
                ),
                kind: QuestionKind::Choice(vec!["real_ui".into(), "slop".into()]),
            }
        })
        .collect()
}

/// Advisory visual check: one batched Gemini Decision 2 call with the rendered frame and any
/// borderline lint strings. Never changes deterministic lint results.
pub(crate) fn visual_check(
    render_png: impl FnOnce() -> Result<Vec<u8>, String>,
    borderline: &[String],
    keys: &Keys,
    opts: &EvalOptions,
    transport: &dyn Transport,
) -> Value {
    let wrap = |mut v: Value| {
        v["advisory"] = Value::Bool(true);
        v["mode"] = Value::String("shadow".into());
        v
    };
    if keys.mode == crate::recent::DecisionComputeMode::Off {
        return wrap(off_mode_fallback(Some(Provider::Decision2)).to_value());
    }
    if keys.mode == crate::recent::DecisionComputeMode::Hosted
        && (keys.decision2.is_none() || keys.hosted_endpoint.is_none())
    {
        return wrap(hosted_not_signed_in_fallback().to_value());
    }
    let Some(key) = keys.decision2.as_ref() else {
        return wrap(
            Fallback::new("missing_key", Some(Provider::Decision2))
                .detail("visualCheck needs a Gemini Decision 2 key")
                .to_value(),
        );
    };
    let png = match render_png() {
        Ok(b) => b,
        Err(e) => {
            return wrap(Fallback::new("render_failed", Some(Provider::Decision2)).detail(e).to_value());
        }
    };
    let mut questions = visual_questions();
    let slop = slop_questions(borderline);
    let mut parts = vec![Part::Media {
        kind: MediaKind::Image,
        mime_type: "image/png".into(),
        data_b64: crate::encoding::base64_encode(&png),
    }];
    let mut context = String::from("A rendered UI frame from a design tool, checked for craft.");
    if !slop.is_empty() {
        context.push_str(" A text linter flagged these on-screen strings as borderline:");
        for s in borderline.iter().take(MAX_BORDERLINE_STRINGS) {
            context.push_str(&format!("\n- {s}"));
        }
    }
    parts.push(Part::Text(context));
    questions.extend(slop);
    let result = evaluate_with_target(
        Provider::Decision2,
        key,
        keys.hosted_endpoint_if_active(),
        &DecisionInput::Parts(parts),
        &questions,
        opts,
        transport,
    );
    let mut v = wrap(outcome_json(&result));
    v["borderlineStrings"] = json!(borderline.len().min(MAX_BORDERLINE_STRINGS));
    v
}

/// One rendered page for single-call multi-page visual batching.
pub(crate) struct BatchVisualPage {
    pub id: String,
    pub name: String,
    pub png: Vec<u8>,
}

fn sanitize_question_slug(raw: &str) -> String {
    let s: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    let trimmed = s.trim_matches('_');
    if trimmed.is_empty() { "page".into() } else { trimmed.chars().take(32).collect() }
}

/// Advisory multi-page batch visual check: renders up to 8 pages and evaluates all of them plus
/// any borderline strings in ONE single-prefill Gemini Decision 2 call.
pub(crate) fn visual_check_batch(
    render_pages: impl FnOnce() -> Result<Vec<BatchVisualPage>, String>,
    borderline: &[String],
    keys: &Keys,
    opts: &EvalOptions,
    transport: &dyn Transport,
) -> Value {
    let wrap = |mut v: Value| {
        v["advisory"] = Value::Bool(true);
        v["mode"] = Value::String("shadow".into());
        v["batched"] = Value::Bool(true);
        v
    };
    if keys.mode == crate::recent::DecisionComputeMode::Off {
        return wrap(off_mode_fallback(Some(Provider::Decision2)).to_value());
    }
    if keys.mode == crate::recent::DecisionComputeMode::Hosted
        && (keys.decision2.is_none() || keys.hosted_endpoint.is_none())
    {
        return wrap(hosted_not_signed_in_fallback().to_value());
    }
    let Some(key) = keys.decision2.as_ref() else {
        return wrap(
            Fallback::new("missing_key", Some(Provider::Decision2))
                .detail("visualCheck needs a Gemini Decision 2 key")
                .to_value(),
        );
    };
    let pages = match render_pages() {
        Ok(p) if !p.is_empty() => p,
        Ok(_) => {
            return wrap(
                Fallback::new("no_pages", Some(Provider::Decision2))
                    .detail("no non-empty pages to render")
                    .to_value(),
            );
        }
        Err(e) => {
            return wrap(
                Fallback::new("render_failed", Some(Provider::Decision2)).detail(e).to_value(),
            );
        }
    };
    let batch: Vec<BatchVisualPage> = pages.into_iter().take(MAX_BATCH_PAGES).collect();
    let mut parts = Vec::with_capacity(batch.len() * 2 + 1);
    let mut questions = Vec::with_capacity(batch.len() * 3 + MAX_BORDERLINE_STRINGS);
    let mut page_meta = Vec::with_capacity(batch.len());
    for (idx, p) in batch.iter().enumerate() {
        let num = idx + 1;
        let slug = sanitize_question_slug(&p.id);
        let key_suffix = format!("{num}_{slug}");
        parts.push(Part::Text(format!("Page {num} ({}):", p.name)));
        parts.push(Part::Media {
            kind: MediaKind::Image,
            mime_type: "image/png".into(),
            data_b64: crate::encoding::base64_encode(&p.png),
        });
        questions.push(Question::noul(
            &format!("clean_{key_suffix}"),
            &format!(
                "Is ONLY Page {num} ({}) visually clean, readable, and free of clipping, broken contrast, or slop?",
                p.name
            ),
        ));
        questions.push(Question::noul(
            &format!("balanced_{key_suffix}"),
            &format!(
                "For ONLY Page {num} ({}), are hierarchy, grouping, margins, and alignment balanced without cramped sections or awkward dead space?",
                p.name
            ),
        ));
        questions.push(Question::score(
            &format!("craft_{key_suffix}"),
            &format!(
                "Rate ONLY Page {num} ({}) visual craft: 1 broken, 2 rough, 3 acceptable, 4 strong, 5 exemplary.",
                p.name
            ),
            1,
            5,
        ));
        page_meta.push(json!({ "index": num, "id": p.id, "name": p.name, "keyPrefix": key_suffix }));
    }
    let slop = slop_questions(borderline);
    if !slop.is_empty() {
        let mut ctx = String::from("Borderline on-screen strings flagged across these pages:");
        for s in borderline.iter().take(MAX_BORDERLINE_STRINGS) {
            ctx.push_str(&format!("\n- {s}"));
        }
        parts.push(Part::Text(ctx));
        questions.extend(slop);
    }
    let result = evaluate_with_target(
        Provider::Decision2,
        key,
        keys.hosted_endpoint_if_active(),
        &DecisionInput::Parts(parts),
        &questions,
        opts,
        transport,
    );
    let mut v = wrap(outcome_json(&result));
    v["pagesChecked"] = json!(page_meta);
    v["borderlineStrings"] = json!(borderline.len().min(MAX_BORDERLINE_STRINGS));
    v
}

/// True when a `visual_check` payload succeeded AND every binary `noul` verdict passed (`"yes"`)
/// at or above `min_confidence` (and no borderline string was classified as `"slop"`).
/// Deliberately ignores the continuous `overall_craft_score` decimal so agents never Goodhart
/// noisy score fluctuations (e.g. 3.97 vs 4.00) into extra frontier retry loops.
pub(crate) fn visual_check_passed(v: &Value, min_confidence: f64) -> bool {
    if v.get("ok").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    let Some(verdicts) = v.get("verdicts").and_then(Value::as_array) else {
        return false;
    };
    let mut saw_binary = false;
    for item in verdicts {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
        let conf = item.get("confidence").and_then(Value::as_f64).unwrap_or(0.0);
        if kind == "noul" {
            saw_binary = true;
            if item.get("answer").and_then(Value::as_str) != Some("yes") || conf < min_confidence {
                return false;
            }
        } else if kind == "choice"
            && item.get("id").and_then(Value::as_str).is_some_and(|id| id.starts_with("real_ui_vs_slop"))
            && item.get("answer").and_then(Value::as_str) == Some("slop")
        {
            return false;
        }
    }
    saw_binary
}

/// One typed input for the general-purpose `atomic_decide` tool.
#[derive(Clone, Debug)]
pub(crate) enum DecideInput {
    Text { label: Option<String>, text: String },
    Media { label: Option<String>, kind: MediaKind, mime_type: String, bytes: Vec<u8> },
}

impl DecideInput {
    fn label(&self) -> Option<&str> {
        match self {
            Self::Text { label, .. } | Self::Media { label, .. } => label.as_deref(),
        }
    }

    fn set_label(&mut self, next: Option<String>) {
        match self {
            Self::Text { label, .. } | Self::Media { label, .. } => *label = next,
        }
    }
}

fn decide_inputs_to_decision_input(inputs: &[DecideInput]) -> DecisionInput {
    let any_media = inputs.iter().any(|i| matches!(i, DecideInput::Media { .. }));
    if !any_media {
        if inputs.len() == 1
            && let DecideInput::Text { label: None, text } = &inputs[0]
        {
            return DecisionInput::Text(text.clone());
        }
        let mut lines = Vec::with_capacity(inputs.len());
        for (idx, item) in inputs.iter().enumerate() {
            if let DecideInput::Text { label, text } = item {
                let tag = label.as_deref().unwrap_or("");
                if tag.is_empty() {
                    lines.push(format!("[{}] {text}", idx + 1));
                } else {
                    lines.push(format!("[{}] ({tag}) {text}", idx + 1));
                }
            }
        }
        return DecisionInput::Text(lines.join("\n"));
    }
    let mut parts = Vec::with_capacity(inputs.len() * 2);
    for (idx, item) in inputs.iter().enumerate() {
        match item {
            DecideInput::Text { label, text } => {
                let prefix = label
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|s| format!("{s}: "))
                    .unwrap_or_default();
                parts.push(Part::Text(format!("{prefix}{text}")));
            }
            DecideInput::Media { label, kind, mime_type, bytes } => {
                let tag = label
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(|s| s.to_owned())
                    .unwrap_or_else(|| format!("Item {}", idx + 1));
                parts.push(Part::Text(format!("{tag}:")));
                parts.push(Part::Media {
                    kind: *kind,
                    mime_type: mime_type.clone(),
                    data_b64: crate::encoding::base64_encode(bytes),
                });
            }
        }
    }
    DecisionInput::Parts(parts)
}

/// General-purpose typed single-call batch evaluator for frontier agents (`atomic_decide`).
/// Routes text + multimodal inputs to Gemini Decision 2 (single prefill pass, 0 output tokens).
/// When `swap_verify` is true with exactly 2 inputs and a choice question having `a`/`b` or
/// `image_a`/`image_b` options, runs `(A, B)` and `(B, A)` and reports order-swap invariance.
pub(crate) fn run_decide(
    inputs: &[DecideInput],
    questions: &[Question],
    swap_verify: bool,
    keys: &Keys,
    opts: &EvalOptions,
    transport: &dyn Transport,
) -> Value {
    if inputs.is_empty() {
        return Fallback::new("invalid_input", Some(Provider::Decision2))
            .detail("at least one input is required")
            .to_value();
    }
    if questions.is_empty() {
        return Fallback::new("no_questions", Some(Provider::Decision2)).to_value();
    }
    if keys.mode == crate::recent::DecisionComputeMode::Off {
        return off_mode_fallback(Some(Provider::Decision2)).to_value();
    }
    if keys.mode == crate::recent::DecisionComputeMode::Hosted
        && (keys.decision2.is_none() || keys.hosted_endpoint.is_none())
    {
        return hosted_not_signed_in_fallback().to_value();
    }
    let Some(key) = keys.decision2.as_ref() else {
        return Fallback::new("missing_key", Some(Provider::Decision2))
            .detail("atomic_decide needs a Gemini Decision 2 key (GEMINI_API_KEY)")
            .to_value();
    };
    let hosted_ep = keys.hosted_endpoint_if_active();
    let forward_in = decide_inputs_to_decision_input(inputs);
    let forward =
        evaluate_with_target(Provider::Decision2, key, hosted_ep, &forward_in, questions, opts, transport);
    let mut out = outcome_json(&forward);
    out["inputCount"] = json!(inputs.len());
    out["questionCount"] = json!(questions.len());

    if swap_verify && inputs.len() == 2 && let Ok(ref ev_ab) = forward {
        let mut swapped = [inputs[1].clone(), inputs[0].clone()];
        let slot0_label = inputs[0].label().map(str::to_owned);
        let slot1_label = inputs[1].label().map(str::to_owned);
        swapped[0].set_label(slot0_label);
        swapped[1].set_label(slot1_label);
        let rev_in = decide_inputs_to_decision_input(&swapped);
        let reverse =
            evaluate_with_target(Provider::Decision2, key, hosted_ep, &rev_in, questions, opts, transport);
        if let Ok(ev_ba) = reverse {
            let mut checks = Vec::new();
            for q in questions {
                if let QuestionKind::Choice(opts_vec) = &q.kind
                    && let (Some(va), Some(vb)) = (ev_ab.verdict(&q.id), ev_ba.verdict(&q.id))
                {
                    let a_str = va.answer.as_str().unwrap_or("");
                    let b_str = vb.answer.as_str().unwrap_or("");
                    let first_opt = opts_vec.first().map(String::as_str).unwrap_or("");
                    let second_opt = opts_vec.get(1).map(String::as_str).unwrap_or("");
                    let map_ab = if a_str == first_opt {
                        "first"
                    } else if a_str == second_opt {
                        "second"
                    } else {
                        "tie"
                    };
                    let map_ba = if b_str == first_opt {
                        "second"
                    } else if b_str == second_opt {
                        "first"
                    } else {
                        "tie"
                    };
                    let min_c = va.confidence.unwrap_or(0.0).min(vb.confidence.unwrap_or(0.0));
                    let invariant = map_ab == map_ba && min_c >= opts.min_confidence;
                    checks.push(json!({
                        "id": q.id,
                        "abPick": map_ab,
                        "baPick": map_ba,
                        "minConfidence": min_c,
                        "invariant": invariant,
                        "winner": if invariant { map_ab } else { "tie_or_abstain" },
                    }));
                }
            }
            out["swapVerify"] = json!({
                "ran": true,
                "reverseLatencyMs": ev_ba.latency_ms,
                "reverseInputTokens": ev_ba.input_tokens,
                "checks": checks,
            });
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// Shadow pilot runner
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct Manifest {
    items: Vec<ManifestItem>,
    #[serde(default, rename = "minConfidence")]
    min_confidence: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct ManifestItem {
    id: String,
    kind: String,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    expected: BTreeMap<String, Value>,
    #[serde(default, rename = "preferDecision2")]
    prefer_decision2: bool,
}

pub(crate) fn copy_questions() -> Vec<Question> {
    vec![
        Question::choice(
            "real_ui_vs_slop",
            "Is this real product UI copy, or slop (leaked prompt, filler, fake chrome)?",
            &["real_ui", "slop"],
        ),
        Question::noul(
            "sounds_human_not_generated",
            "Does this read as written by a person for a real product, not generated filler?",
        ),
        Question::score(
            "copy_craft_score",
            "Rate the copy craft: 1 broken, 2 rough, 3 acceptable, 4 strong, 5 exemplary.",
            1,
            5,
        ),
    ]
}

fn answers_agree(expected: &Value, got: &Value) -> bool {
    let norm = |v: &Value| -> Option<String> {
        match v {
            Value::Bool(true) => Some("yes".into()),
            Value::Bool(false) => Some("no".into()),
            Value::String(s) => Some(s.trim().to_ascii_lowercase()),
            Value::Number(n) => n.as_f64().map(|f| format!("{:.3}", f)),
            _ => None,
        }
    };
    matches!((norm(expected), norm(got)), (Some(a), Some(b)) if a == b)
}

fn item_input(item: &ManifestItem, base: &Path) -> Result<(DecisionInput, Vec<Question>), String> {
    match item.kind.as_str() {
        "image" => {
            let rel = item.path.as_deref().ok_or("image item needs a path")?;
            let path = base.join(rel);
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let (kind, mime) =
                MediaKind::from_extension(ext).ok_or_else(|| format!("unsupported file type .{ext}"))?;
            let meta = std::fs::metadata(&path).map_err(|e| format!("cannot read {rel}: {e}"))?;
            if meta.len() > MAX_SHADOW_ASSET_BYTES {
                return Err(format!("{rel} is over 20 MB"));
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("cannot read {rel}: {e}"))?;
            let input = DecisionInput::Parts(vec![Part::Media {
                kind,
                mime_type: mime.into(),
                data_b64: crate::encoding::base64_encode(&bytes),
            }]);
            Ok((input, visual_questions()))
        }
        "copy" => {
            let text = match (&item.text, &item.path) {
                (Some(t), _) => t.clone(),
                (None, Some(rel)) => std::fs::read_to_string(base.join(rel))
                    .map_err(|e| format!("cannot read {rel}: {e}"))?,
                (None, None) => return Err("copy item needs text or a path".into()),
            };
            Ok((DecisionInput::Text(text), copy_questions()))
        }
        other => Err(format!("unknown item kind '{other}' (use image or copy)")),
    }
}

/// Runs every manifest item through the router and returns the structured report.
pub(crate) fn run_shadow(
    manifest_path: &Path,
    keys: &Keys,
    opts: &EvalOptions,
    transport: &dyn Transport,
) -> Result<Value, String> {
    let raw = std::fs::read_to_string(manifest_path)
        .map_err(|e| format!("cannot read manifest {}: {e}", manifest_path.display()))?;
    let manifest: Manifest =
        serde_json::from_str(&raw).map_err(|e| format!("invalid manifest: {e}"))?;
    let base = manifest_path.parent().unwrap_or(Path::new("."));
    let mut opts = opts.clone();
    if let Some(mc) = manifest.min_confidence {
        opts.min_confidence = mc.clamp(0.0, 1.0);
    }

    let mut items = Vec::new();
    let (mut ok_n, mut fallback_n, mut compared, mut matched, mut low_n) = (0usize, 0, 0, 0, 0);
    let (mut tokens, mut usd, mut latency_sum, mut latency_max) = (0u64, 0.0f64, 0u64, 0u64);
    let mut by_provider: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut reasons: BTreeMap<&'static str, usize> = BTreeMap::new();

    for item in &manifest.items {
        let mut row = Map::new();
        row.insert("id".into(), json!(item.id));
        row.insert("kind".into(), json!(item.kind));
        let result = item_input(item, base)
            .map_err(|e| Fallback::new("bad_item", None).detail(e))
            .and_then(|(input, qs)| {
                route_and_evaluate(&input, &qs, keys, item.prefer_decision2, &opts, transport)
            });
        match &result {
            Ok(ev) => {
                ok_n += 1;
                *by_provider.entry(ev.provider.as_str()).or_default() += 1;
                tokens += ev.input_tokens;
                usd += ev.estimated_usd;
                latency_sum += ev.latency_ms;
                latency_max = latency_max.max(ev.latency_ms);
                low_n += ev.low_confidence_count;
                let (mut c, mut m) = (0usize, 0usize);
                let mut mismatches = Vec::new();
                for (qid, want) in &item.expected {
                    let Some(v) = ev.verdict(qid) else { continue };
                    c += 1;
                    if answers_agree(want, &v.answer) {
                        m += 1;
                    } else {
                        mismatches.push(json!({ "id": qid, "expected": want, "got": v.answer }));
                    }
                }
                compared += c;
                matched += m;
                row.insert("ok".into(), json!(true));
                row.insert("provider".into(), json!(ev.provider));
                row.insert("verdicts".into(), json!(ev.verdicts));
                row.insert("latencyMs".into(), json!(ev.latency_ms));
                row.insert("inputTokens".into(), json!(ev.input_tokens));
                row.insert("estimatedUsd".into(), json!(ev.estimated_usd));
                row.insert("lowConfidence".into(), json!(ev.low_confidence_count));
                if c > 0 {
                    row.insert(
                        "agreement".into(),
                        json!({ "compared": c, "matched": m, "pct": pct(m, c), "mismatches": mismatches }),
                    );
                }
            }
            Err(f) => {
                fallback_n += 1;
                *reasons.entry(f.reason).or_default() += 1;
                row.insert("ok".into(), json!(false));
                row.insert("fallback".into(), f.to_value());
            }
        }
        items.push(Value::Object(row));
    }

    let summary = json!({
        "items": manifest.items.len(),
        "ok": ok_n,
        "fallbacks": fallback_n,
        "fallbackReasons": reasons,
        "byProvider": by_provider,
        "compared": compared,
        "matched": matched,
        "agreementPct": (compared > 0).then(|| pct(matched, compared)),
        "lowConfidence": low_n,
        "meanLatencyMs": if ok_n > 0 { latency_sum / ok_n as u64 } else { 0 },
        "maxLatencyMs": latency_max,
        "totalInputTokens": tokens,
        "totalEstimatedUsd": usd,
        "minConfidence": opts.min_confidence,
    });
    Ok(json!({
        "manifest": manifest_path.display().to_string(),
        "ranAt": crate::inspiration::now_iso8601(),
        "summary": summary,
        "items": items,
    }))
}

fn pct(m: usize, c: usize) -> f64 {
    ((m as f64 / c as f64) * 1000.0).round() / 10.0
}

/// One-paragraph stdout summary of a shadow report.
pub(crate) fn shadow_summary_text(report: &Value) -> String {
    let s = &report["summary"];
    let agreement = s["agreementPct"]
        .as_f64()
        .map_or_else(|| "n/a".to_owned(), |p| format!("{p:.1}%"));
    format!(
        "Decision shadow: {} items · {} ok · {} fallback · agreement {} ({}/{}) · {} low-confidence · mean {} ms · {} input tokens · ${:.6}",
        s["items"], s["ok"], s["fallbacks"], agreement, s["matched"], s["compared"],
        s["lowConfidence"], s["meanLatencyMs"], s["totalInputTokens"],
        s["totalEstimatedUsd"].as_f64().unwrap_or(0.0)
    )
}

/// Key presence (booleans only), this month's spend and cap status.
pub(crate) fn status_json(keys: &Keys, ledger_path: Option<&Path>) -> Value {
    let month = today()[..7].to_owned();
    let provider = |p: Provider| {
        json!({
            "keyPresent": keys.get(p).is_some(),
            "model": p.model(),
            "endpoint": p.endpoint(),
            "usdPerMillionInput": p.usd_per_million_input(),
        })
    };
    let ledger = match ledger_path.map(Ledger::load) {
        Some(Ok(l)) => {
            let usage = l.months.get(&month).cloned().unwrap_or_default();
            json!({
                "path": ledger_path.map(|p| p.display().to_string()),
                "month": month,
                "usage": usage,
                "softWarnUsd": l.soft_warn_usd,
                "hardCapUsd": l.hard_cap_usd,
                "status": l.status(&month),
            })
        }
        Some(Err(e)) => json!({ "path": ledger_path.map(|p| p.display().to_string()), "error": e }),
        None => json!({ "error": "no spend ledger path" }),
    };
    json!({
        "decisionMode": keys.mode,
        "decisionModeLabel": keys.mode.label(),
        "hostedEndpointConfigured": keys.hosted_endpoint.is_some(),
        "keysPresent": keys.presence(),
        "providers": { "jev": provider(Provider::Jev), "decision2": provider(Provider::Decision2) },
        "ledger": ledger,
    })
}

// ---------------------------------------------------------------------------------------------
// Tests (mock transport only: zero network)
// ---------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const FAKE_GEMINI: &str = "AIzaFAKEdecisionKEY0123456789";
    const FAKE_JEV: &str = "jev_FAKEkey_9876543210abcdef";

    fn temp_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("atomic-decision-{tag}-{}.json", uuid::Uuid::new_v4().simple()))
    }

    fn opts(tag: &str) -> EvalOptions {
        EvalOptions { ledger_path: Some(temp_path(tag)), ..EvalOptions::default() }
    }

    fn keys(jev: bool, gem: bool) -> Keys {
        Keys {
            jev: jev.then(|| Secret::parse(FAKE_JEV).unwrap()),
            decision2: gem.then(|| Secret::parse(FAKE_GEMINI).unwrap()),
            ..Keys::default()
        }
    }

    #[derive(Clone)]
    struct Captured {
        url: String,
        auth_name: &'static str,
        auth_value: String,
        body: Value,
    }

    /// Mock transport that records each request and answers from `reply(body)`.
    fn mock<'a>(
        log: &'a RefCell<Vec<Captured>>,
        reply: impl Fn(&Value) -> Result<HttpResponse, TransportError> + 'a,
    ) -> impl Fn(&HttpRequest<'_>) -> Result<HttpResponse, TransportError> + 'a {
        move |req: &HttpRequest<'_>| {
            log.borrow_mut().push(Captured {
                url: req.url.to_owned(),
                auth_name: req.auth_name,
                auth_value: req.auth_value.clone(),
                body: req.body.clone(),
            });
            reply(req.body)
        }
    }

    /// Answers every question with a plausible verdict at confidence 0.95 (real Decisions API / Jev object-map format).
    fn auto_answers(body: &Value, tokens: u64) -> Value {
        let mut answers = serde_json::Map::new();
        for (id, q) in body["questions"].as_object().unwrap() {
            let ans = match q["type"].as_str().unwrap() {
                "noul" => json!({ "type": "noul", "noul": 0.96, "confidence": 0.95 }),
                "choice" => {
                    let first_opt = q["criteria"].as_object().unwrap().keys().next().unwrap();
                    json!({ "type": "choice", "choice": first_opt, "confidence": 0.95 })
                }
                _ => json!({ "type": "score", "score": 4.0, "confidence": 0.95 }),
            };
            answers.insert(id.clone(), ans);
        }
        json!({ "answers": Value::Object(answers), "usage": { "input_tokens": tokens } })
    }

    #[test]
    fn decision2_multimodal_request_and_response_roundtrip() {
        let input = DecisionInput::Parts(vec![
            Part::Media { kind: MediaKind::Image, mime_type: "image/png".into(), data_b64: "iVBORw0KGgo=".into() },
            Part::Text("Pricing card for a design tool".into()),
        ]);
        let questions = vec![
            Question::noul("clear", "Is the hierarchy clear?"),
            Question::choice("tone", "Which tone?", &["calm", "loud"]),
            Question::score("craft", "Rate craft", 1, 5),
        ];
        let log = RefCell::new(Vec::new());
        let t = mock(&log, |_| {
            Ok(HttpResponse {
                status: 200,
                body: json!({
                    "answers": {
                        "clear": { "type": "noul", "noul": 0.97, "confidence": 0.97 },
                        "tone": { "type": "choice", "choice": "Calm", "confidence": 0.9 },
                        "craft": { "type": "score", "score": 4.0, "confidence": 0.88 }
                    },
                    "usageMetadata": { "promptTokenCount": 1400 }
                }),
            })
        });
        let o = opts("d2");
        let ev = route_and_evaluate(&input, &questions, &keys(true, true), false, &o, &t).unwrap();
        assert_eq!(ev.provider, Provider::Decision2);
        let sent = log.borrow()[0].clone();
        assert_eq!(sent.url, DECISION2_ENDPOINT);
        assert_eq!(sent.auth_name, "x-goog-api-key");
        assert_eq!(sent.auth_value, FAKE_GEMINI);
        assert_eq!(sent.body["model"], "gemini-decision-2");
        assert_eq!(sent.body["input"][0], json!({ "type": "image", "mime_type": "image/png", "data": "iVBORw0KGgo=" }));
        assert_eq!(sent.body["input"][1], json!({ "type": "text", "text": "Pricing card for a design tool" }));
        assert_eq!(sent.body["questions"]["clear"], json!({ "type": "noul", "instructions": "Is the hierarchy clear?" }));
        assert_eq!(sent.body["questions"]["tone"]["criteria"], json!({ "calm": null, "loud": null }));
        assert_eq!(sent.body["questions"]["craft"]["criteria"], json!(["1", "2", "3", "4", "5"]));
        assert_eq!(log.borrow().len(), 1, "one batched request per asset");

        assert_eq!(ev.verdict("clear").unwrap().answer, json!("yes"));
        assert_eq!(ev.verdict("tone").unwrap().answer, json!("calm"));
        assert_eq!(ev.verdict("craft").unwrap().answer, json!(4.0));
        assert_eq!(ev.low_confidence_count, 0);
        assert_eq!(ev.input_tokens, 1400);
        assert!((ev.estimated_usd - 1400.0 * 0.10 / 1e6).abs() < 1e-12);
        let out = outcome_json(&Ok(ev));
        assert_eq!(out["ok"], true);
        assert_eq!(out["verdicts"][0]["low_confidence"], false);
        let _ = std::fs::remove_file(o.ledger_path.unwrap());
    }

    #[test]
    fn jev_text_request_and_router_selection() {
        let text = DecisionInput::Text("Start your free trial".into());
        let image = DecisionInput::Parts(vec![Part::Media {
            kind: MediaKind::Image,
            mime_type: "image/png".into(),
            data_b64: "AAAA".into(),
        }]);
        assert_eq!(route(&text, &keys(true, true), false).unwrap(), Provider::Jev);
        assert_eq!(route(&text, &keys(true, true), true).unwrap(), Provider::Decision2);
        assert_eq!(route(&image, &keys(true, true), false).unwrap(), Provider::Decision2);
        assert_eq!(route(&text, &keys(false, true), false).unwrap(), Provider::Decision2);
        assert_eq!(route(&image, &keys(true, false), false).unwrap_err().reason, "missing_key");
        assert_eq!(route(&text, &keys(false, false), false).unwrap_err().reason, "missing_key");
        // Jev refuses media outright.
        assert_eq!(build_request(Provider::Jev, &image, &copy_questions()).unwrap_err().reason, "unsupported_input");

        let log = RefCell::new(Vec::new());
        let t = mock(&log, |b| Ok(HttpResponse { status: 200, body: auto_answers(b, 12) }));
        let o = opts("jev");
        let ev = route_and_evaluate(&text, &copy_questions(), &keys(true, true), false, &o, &t).unwrap();
        let sent = log.borrow()[0].clone();
        assert_eq!(sent.url, JEV_ENDPOINT);
        assert_eq!(sent.auth_name, "Authorization");
        assert_eq!(sent.auth_value, format!("Bearer {FAKE_JEV}"));
        assert_eq!(sent.body["state"], "Start your free trial");
        assert_eq!(sent.body["model"], "jev-latest");
        assert_eq!(sent.body["questions"].as_object().unwrap().len(), 3);
        assert_eq!(ev.provider, Provider::Jev);
        assert_eq!(ev.verdict("real_ui_vs_slop").unwrap().answer, json!("real_ui"));
        assert!((ev.estimated_usd - 12.0 * 0.042 / 1e6).abs() < 1e-15);

        // Fallback lane: text with only a Gemini key goes to Decision 2.
        let ev2 = route_and_evaluate(&text, &copy_questions(), &keys(false, true), false, &o, &t).unwrap();
        assert_eq!(ev2.provider, Provider::Decision2);
        assert_eq!(log.borrow()[1].url, DECISION2_ENDPOINT);
        assert_eq!(log.borrow()[1].body["input"], "Start your free trial");
        let _ = std::fs::remove_file(o.ledger_path.unwrap());
    }

    #[test]
    fn ledger_warns_at_soft_cap_and_fails_closed_at_hard_cap_without_leaking_keys() {
        let o = opts("ledger");
        let path = o.ledger_path.clone().unwrap();
        let month = today()[..7].to_owned();
        let text = DecisionInput::Text("Save changes".into());
        let qs = vec![Question::noul("real", "Is this real UI copy?")];
        let log = RefCell::new(Vec::new());
        // 10M tokens at $0.10 / 1M = $1.00 per call.
        let t = mock(&log, |b| Ok(HttpResponse { status: 200, body: auto_answers(b, 10_000_000) }));
        let k = keys(false, true);

        let ev = route_and_evaluate(&text, &qs, &k, false, &o, &t).unwrap();
        assert!(!ev.spend.warn);
        let l = Ledger::load(&path).unwrap();
        let m = &l.months[&month];
        assert_eq!((m.calls, m.input_tokens), (1, 10_000_000));
        assert!((m.estimated_usd - 1.0).abs() < 1e-9);
        assert!(m.warned_on.is_none());

        // Seed $7.50, next $1 call crosses $8 -> warn.
        let mut l = Ledger::load(&path).unwrap();
        l.months.get_mut(&month).unwrap().estimated_usd = 7.5;
        l.save(&path).unwrap();
        let ev = route_and_evaluate(&text, &qs, &k, false, &o, &t).unwrap();
        assert!(ev.spend.warn && !ev.spend.capped);
        assert!((ev.spend.month_usd - 8.5).abs() < 1e-9);
        let l = Ledger::load(&path).unwrap();
        assert_eq!(l.months[&month].warned_on.as_deref(), Some(today().as_str()));
        assert_eq!(l.status(&month), "warn");

        // At $10 -> refused before any request, counted, capped_on stamped.
        let mut l = Ledger::load(&path).unwrap();
        l.months.get_mut(&month).unwrap().estimated_usd = 10.0;
        l.save(&path).unwrap();
        let before = log.borrow().len();
        let err = route_and_evaluate(&text, &qs, &k, false, &o, &t).unwrap_err();
        assert_eq!(err.reason, "cap_exceeded");
        assert_eq!(log.borrow().len(), before, "no request once capped");
        let l = Ledger::load(&path).unwrap();
        assert_eq!(l.months[&month].refused, 1);
        assert!(l.months[&month].capped_on.is_some());
        assert_eq!(l.status(&month), "capped");

        // Just under the cap but this call would cross it -> refused too.
        let mut l = Ledger::load(&path).unwrap();
        l.months.get_mut(&month).unwrap().estimated_usd = 9.999_999_99;
        l.save(&path).unwrap();
        let big = DecisionInput::Text("x".repeat(4000));
        assert_eq!(route_and_evaluate(&big, &qs, &k, false, &o, &t).unwrap_err().reason, "cap_exceeded");

        // HTTP and transport errors echo nothing secret.
        let mut l = Ledger::load(&path).unwrap();
        l.months.clear();
        l.save(&path).unwrap();
        let leaky = mock(&log, |_| Err(TransportError::Other(format!("bad header x-goog-api-key: {FAKE_GEMINI}"))));
        let e = route_and_evaluate(&text, &qs, &k, false, &o, &leaky).unwrap_err();
        assert_eq!(e.reason, "transport_error");
        let http = mock(&log, |_| {
            Ok(HttpResponse { status: 401, body: json!({ "error": { "message": format!("key {FAKE_GEMINI} invalid") } }) })
        });
        let e2 = route_and_evaluate(&text, &qs, &k, false, &o, &http).unwrap_err();
        assert_eq!(e2.reason, "http_error");
        let timeout = mock(&log, |_| Err(TransportError::Timeout));
        assert_eq!(route_and_evaluate(&text, &qs, &k, false, &o, &timeout).unwrap_err().reason, "timeout");
        let offline = mock(&log, |_| Err(TransportError::Offline("could not resolve host".into())));
        assert_eq!(route_and_evaluate(&text, &qs, &k, false, &o, &offline).unwrap_err().reason, "offline");

        let ledger_raw = std::fs::read_to_string(&path).unwrap();
        for blob in [
            ledger_raw,
            e.to_value().to_string(),
            e2.to_value().to_string(),
            format!("{e:?} {e2:?} {k:?}"),
            status_json(&k, Some(&path)).to_string(),
        ] {
            assert!(!blob.contains(FAKE_GEMINI) && !blob.contains(FAKE_JEV), "key leaked: {blob}");
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn confidence_floor_marks_low_confidence_cleanly() {
        let qs = vec![
            Question::noul("a", "A?"),
            Question::choice("b", "B?", &["x", "y"]),
            Question::score("c", "C?", 1, 5),
            Question::noul("d", "D?"),
            Question::score("e", "E?", 1, 5),
        ];
        let body = json!({ "answers": [
            { "id": "a", "answer": "yes", "confidence": 0.84 },
            { "id": "b", "answer": "y", "confidence": 0.85 },
            { "id": "c", "answer": 9, "confidence": 0.99 },
            { "id": "e", "answer": 3 }
        ] });
        let (v, tokens) = parse_response(&body, &qs, 0.85).unwrap();
        assert_eq!(tokens, None);
        assert!(v[0].low_confidence, "below floor");
        assert!(!v[1].low_confidence, "at floor passes");
        assert!(v[2].low_confidence, "out-of-range score");
        assert!(v[3].low_confidence && v[3].missing && v[3].answer.is_null(), "missing answer");
        assert!(v[4].low_confidence && v[4].confidence.is_none(), "no confidence given");
        assert!(parse_response(&json!({ "nope": 1 }), &qs, 0.85).is_err());
    }

    #[test]
    fn visual_check_batches_five_checks_plus_borderline_strings_in_one_call() {
        let o = opts("visual");
        let missing = visual_check(|| panic!("must not render without a key"), &[], &keys(true, false), &o, &|_: &HttpRequest<'_>| -> Result<HttpResponse, TransportError> { panic!("no network without a key") });
        assert_eq!(missing["ok"], false);
        assert_eq!(missing["fallback"], true);
        assert_eq!(missing["reason"], "missing_key");
        assert_eq!(missing["advisory"], true);

        let log = RefCell::new(Vec::new());
        let t = mock(&log, |b| Ok(HttpResponse { status: 200, body: auto_answers(b, 1500) }));
        let strings = vec!["As an AI language model".to_owned(), "01 — Overview".to_owned()];
        let v = visual_check(|| Ok(vec![0x89, b'P', b'N', b'G']), &strings, &keys(false, true), &o, &t);
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(log.borrow().len(), 1);
        let sent = log.borrow()[0].body.clone();
        let ids: Vec<&str> = sent["questions"].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(ids.len(), 8);
        for k in [
            "visual_hierarchy_clear",
            "no_awkward_crop_or_clip",
            "balanced_whitespace_and_alignment",
            "looks_polished_not_slop",
            "text_readable_at_glance",
            "overall_craft_score",
            "real_ui_vs_slop",
            "real_ui_vs_slop_2",
        ] {
            assert!(ids.contains(&k), "missing {k}");
        }
        assert_eq!(sent["input"][0]["type"], "image");
        assert_eq!(sent["input"][0]["data"], crate::encoding::base64_encode(&[0x89, b'P', b'N', b'G']));
        assert!(sent["input"][1]["text"].as_str().unwrap().contains("01 — Overview"));
        assert_eq!(v["borderlineStrings"], 2);
        let _ = std::fs::remove_file(o.ledger_path.unwrap());
    }

    #[test]
    fn shadow_runner_reports_agreement_and_metrics() {
        let dir = std::env::temp_dir().join(format!("atomic-shadow-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("card.png"), [0x89, b'P', b'N', b'G', 1, 2, 3]).unwrap();
        let manifest = dir.join("manifest.json");
        std::fs::write(
            &manifest,
            json!({ "items": [
                { "id": "card", "kind": "image", "path": "card.png",
                  "expected": { "visual_hierarchy_clear": true, "overall_craft_score": 3 } },
                { "id": "cta", "kind": "copy", "text": "Start free trial",
                  "expected": { "real_ui_vs_slop": "real_ui", "sounds_human_not_generated": "yes" } },
                { "id": "broken", "kind": "image", "path": "missing.png" },
                { "id": "odd", "kind": "video-ish", "text": "?" }
            ] })
            .to_string(),
        )
        .unwrap();
        let log = RefCell::new(Vec::new());
        let t = mock(&log, |b| Ok(HttpResponse { status: 200, body: auto_answers(b, 1000) }));
        let o = opts("shadow");
        let report = run_shadow(&manifest, &keys(true, true), &o, &t).unwrap();
        let s = &report["summary"];
        assert_eq!(s["items"], 4);
        assert_eq!(s["ok"], 2);
        assert_eq!(s["fallbacks"], 2);
        assert_eq!(s["fallbackReasons"]["bad_item"], 2);
        assert_eq!(s["byProvider"]["decision2"], 1);
        assert_eq!(s["byProvider"]["jev"], 1);
        assert_eq!(s["compared"], 4);
        assert_eq!(s["matched"], 3, "craft score 4 vs expected 3 disagrees");
        assert_eq!(s["agreementPct"], 75.0);
        assert_eq!(s["totalInputTokens"], 2000);
        let usd = s["totalEstimatedUsd"].as_f64().unwrap();
        assert!((usd - (1000.0 * 0.10 + 1000.0 * 0.042) / 1e6).abs() < 1e-12);
        assert_eq!(report["items"][0]["agreement"]["pct"], 50.0);
        assert_eq!(report["items"][0]["agreement"]["mismatches"][0]["id"], "overall_craft_score");
        assert_eq!(report["items"][1]["provider"], "jev");
        assert_eq!(report["items"][2]["fallback"]["reason"], "bad_item");
        let text = shadow_summary_text(&report);
        assert!(text.contains("agreement 75.0% (3/4)"), "{text}");

        // No keys at all: every item falls back, nothing is sent.
        let before = log.borrow().len();
        let none = run_shadow(&manifest, &Keys::default(), &o, &t).unwrap();
        assert_eq!(none["summary"]["ok"], 0);
        assert_eq!(none["summary"]["fallbackReasons"]["missing_key"], 2);
        assert_eq!(log.borrow().len(), before);
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_file(o.ledger_path.unwrap());
    }

    #[test]
    fn keys_resolve_from_file_env_then_home_and_never_print() {
        let dir = std::env::temp_dir().join(format!("atomic-keys-{}", uuid::Uuid::new_v4().simple()));
        let (own, earlier) = (dir.join("own"), dir.join("earlier"));
        let folders = [own.clone(), earlier.clone()];
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&earlier).unwrap();
        std::fs::write(earlier.join("jev.key"), format!("{FAKE_JEV}\n")).unwrap();
        let file = dir.join("gem.key");
        std::fs::write(&file, FAKE_GEMINI).unwrap();
        let file_s = file.display().to_string();
        let env = |k: &str| match k {
            "GEMINI_DECISION_KEY_FILE" => Some(file_s.clone()),
            "GEMINI_API_KEY" => Some("ignored-because-file-wins".into()),
            _ => None,
        };
        let k = resolve_keys_with(&env, &folders);
        assert_eq!(k.decision2.as_ref().map(Secret::expose), Some(FAKE_GEMINI));
        assert_eq!(k.jev.as_ref().map(Secret::expose), Some(FAKE_JEV));
        assert_eq!(k.presence(), json!({ "jev": true, "decision2": true }));
        assert!(!format!("{k:?}").contains(FAKE_JEV));
        std::fs::write(own.join("jev.key"), "own-folder-key-0123456789").unwrap();
        let k = resolve_keys_with(&env, &folders);
        assert_eq!(k.jev.as_ref().map(Secret::expose), Some("own-folder-key-0123456789"));

        let env2 = |k: &str| (k == "JEV_API_KEY").then(|| "short".to_owned());
        let k2 = resolve_keys_with(&env2, &[]);
        assert!(k2.jev.is_none() && k2.decision2.is_none(), "too-short key rejected");
        assert!(Secret::parse("has\"quote-in-key").is_none());
        assert!(resolve_keys().decision2.is_none(), "tests never see real keys");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn visual_check_batch_evaluates_multiple_pages_in_one_call() {
        let o = opts("visual-batch");
        let log = RefCell::new(Vec::new());
        let t = mock(&log, |b| Ok(HttpResponse { status: 200, body: auto_answers(b, 3200) }));
        let pages = || {
            Ok(vec![
                BatchVisualPage { id: "main".into(), name: "Logo".into(), png: vec![0x89, b'P', b'N', b'G', 1] },
                BatchVisualPage { id: "brand-guide".into(), name: "Brand Guide".into(), png: vec![0x89, b'P', b'N', b'G', 2] },
            ])
        };
        let strings = vec!["Edit Title in Atomic".to_owned()];
        let v = visual_check_batch(pages, &strings, &keys(false, true), &o, &t);
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(v["batched"], true);
        assert_eq!(v["pagesChecked"].as_array().unwrap().len(), 2);
        assert_eq!(log.borrow().len(), 1, "all pages must go in ONE HTTP request");
        let sent = &log.borrow()[0].body;
        let qmap = sent["questions"].as_object().unwrap();
        assert_eq!(qmap.len(), 7, "3 questions x 2 pages + 1 borderline string");
        assert!(qmap.contains_key("craft_1_main"));
        assert!(qmap.contains_key("clean_2_brand_guide"));
        assert!(qmap.contains_key("balanced_2_brand_guide"));
        assert!(qmap.contains_key("real_ui_vs_slop"));
        let _ = std::fs::remove_file(o.ledger_path.unwrap());
    }

    #[test]
    fn visual_check_passed_gates_only_on_binary_checks_and_run_decide_swap_verifies() {
        let pass_payload = json!({
            "ok": true,
            "verdicts": [
                { "id": "visual_hierarchy_clear", "type": "noul", "answer": "yes", "confidence": 0.91 },
                { "id": "balanced_whitespace_and_alignment", "type": "noul", "answer": "yes", "confidence": 0.88 },
                { "id": "overall_craft_score", "type": "score", "answer": 3.97, "confidence": 0.64 }
            ]
        });
        assert!(visual_check_passed(&pass_payload, 0.85), "noisy 3.97 score must not fail binary gate");

        let fail_payload = json!({
            "ok": true,
            "verdicts": [
                { "id": "visual_hierarchy_clear", "type": "noul", "answer": "yes", "confidence": 0.91 },
                { "id": "balanced_whitespace_and_alignment", "type": "noul", "answer": "no", "confidence": 0.98 }
            ]
        });
        assert!(!visual_check_passed(&fail_payload, 0.85));

        let o = opts("decide-swap");
        let log = RefCell::new(Vec::new());
        let calls = RefCell::new(0usize);
        let t = mock(&log, |_| {
            let mut n = calls.borrow_mut();
            *n += 1;
            // First call (A, B) picks image_b (second); swapped call (B, A) picks image_a (also original second!)
            let pick = if *n == 1 { "image_b" } else { "image_a" };
            Ok(HttpResponse {
                status: 200,
                body: json!({
                    "answers": { "winner": { "type": "choice", "choice": pick, "confidence": 0.91 } },
                    "usage": { "total_input_tokens": 2500 }
                }),
            })
        });
        let inputs = vec![
            DecideInput::Text { label: Some("A".into()), text: "Draft A".into() },
            DecideInput::Text { label: Some("B".into()), text: "Draft B".into() },
        ];
        let qs = vec![Question::choice("winner", "Pick stronger", &["image_a", "image_b", "tie"])];
        let out = run_decide(&inputs, &qs, true, &keys(false, true), &o, &t);
        assert_eq!(out["ok"], true, "{out}");
        assert_eq!(out["swapVerify"]["checks"][0]["invariant"], true);
        assert_eq!(out["swapVerify"]["checks"][0]["winner"], "second");
        assert_eq!(log.borrow().len(), 2);
        let _ = std::fs::remove_file(o.ledger_path.unwrap());
    }

    #[test]
    fn live_decision2_wire_shape_parses_total_input_tokens_and_legend_shifted_score() {
        let qs = vec![
            Question::noul("visual_hierarchy_clear", "Clear?"),
            Question::score("overall_craft_score", "Craft 1..5", 1, 5),
        ];
        let body = json!({
            "answers": {
                "visual_hierarchy_clear": { "type": "noul", "noul": 0.97, "confidence": 0.97 },
                "overall_craft_score": {
                    "type": "score",
                    "score": 0.23,
                    "legend": { "0": "1", "1": "2", "2": "3", "3": "4", "4": "5" },
                    "confidence": 0.88
                }
            },
            "usage": {
                "total_tokens": 1456,
                "total_input_tokens": 1456,
                "total_output_tokens": 0
            }
        });
        let (verdicts, tokens) = parse_response(&body, &qs, 0.85).unwrap();
        assert_eq!(tokens, Some(1456));
        assert_eq!(verdicts[0].answer, json!("yes"));
        assert!(!verdicts[0].low_confidence);
        let craft = verdicts[1].answer.as_f64().unwrap();
        assert!((craft - 1.23).abs() < 1e-9, "expected 1.23, got {craft}");
        assert!(!verdicts[1].low_confidence);
    }

    #[test]
    fn curl_config_quoting_escapes_paths_and_quotes() {
        assert_eq!(curl_cfg_quote(r"@C:\Temp\a.json"), r#""@C:\\Temp\\a.json""#);
        assert_eq!(curl_cfg_quote("a\"b\nc"), r#""a\"bc""#);
    }

    #[test]
    fn sealed_secret_round_trip_in_isolated_secret_dir_and_redacts_debug() {
        static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());

        struct EnvReset(Option<std::ffi::OsString>, PathBuf);
        impl Drop for EnvReset {
            fn drop(&mut self) {
                match &self.0 {
                    Some(prev) => unsafe { std::env::set_var("ATOMIC_SECRET_DIR", prev) },
                    None => unsafe { std::env::remove_var("ATOMIC_SECRET_DIR") },
                }
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }

        let dir = std::env::temp_dir()
            .join(format!("atomic-sealed-secrets-{}", uuid::Uuid::new_v4().simple()));
        let prev = std::env::var_os("ATOMIC_SECRET_DIR");
        let _reset = EnvReset(prev, dir.clone());
        unsafe {
            std::env::set_var("ATOMIC_SECRET_DIR", &dir);
        }

        assert!(!has_sealed_secret(SLOT_DECISION_BYO));
        assert!(load_sealed_secret(SLOT_DECISION_BYO).is_none());

        save_sealed_secret(SLOT_DECISION_BYO, FAKE_GEMINI).expect("save sealed BYO secret");
        assert!(has_sealed_secret(SLOT_DECISION_BYO));
        let loaded = load_sealed_secret(SLOT_DECISION_BYO).expect("load sealed BYO secret");
        assert_eq!(loaded.expose(), FAKE_GEMINI);
        assert_eq!(format!("{loaded:?}"), "<redacted>");
        assert_eq!(format!("{loaded}"), "<redacted>");
        assert!(!format!("{loaded:?}").contains(FAKE_GEMINI));

        // Slot traversal / invalid slot names are rejected.
        assert!(save_sealed_secret("../escape", FAKE_GEMINI).is_err());
        assert!(!has_sealed_secret("../escape"));

        // Clear removes the secret cleanly.
        clear_sealed_secret(SLOT_DECISION_BYO).expect("clear sealed secret");
        assert!(!has_sealed_secret(SLOT_DECISION_BYO));
        assert!(load_sealed_secret(SLOT_DECISION_BYO).is_none());
        clear_sealed_secret(SLOT_DECISION_BYO).expect("clearing absent secret is idempotent");
    }

    #[test]
    fn decision_compute_modes_off_and_hosted_and_byo_priority() {
        use crate::recent::DecisionComputeMode;

        // Off mode: zero network I/O and explicit decision_disabled_sota_fallback across all paths.
        let off_keys = resolve_keys_for_mode(
            DecisionComputeMode::Off,
            Some("https://decision.cello.design/v1/decisions"),
            &|_| Some(FAKE_GEMINI.to_owned()),
            &[],
            &|_| Secret::parse(FAKE_GEMINI),
        );
        assert_eq!(off_keys.mode, DecisionComputeMode::Off);
        assert!(off_keys.decision2.is_none() && off_keys.jev.is_none());

        let o = opts("mode-off");
        let no_network = |_: &HttpRequest<'_>| -> Result<HttpResponse, TransportError> {
            panic!("DecisionComputeMode::Off must never perform network I/O");
        };
        let err = route_and_evaluate(
            &DecisionInput::Text("Hello".into()),
            &copy_questions(),
            &off_keys,
            false,
            &o,
            &no_network,
        )
        .unwrap_err();
        assert_eq!(err.ok, false);
        assert_eq!(err.fallback, true);
        assert_eq!(err.reason, "decision_disabled_sota_fallback");

        let vc = visual_check(
            || panic!("Off mode must not render PNG"),
            &[],
            &off_keys,
            &o,
            &no_network,
        );
        assert_eq!(vc["fallback"], true);
        assert_eq!(vc["reason"], "decision_disabled_sota_fallback");

        let decide_out = run_decide(
            &[DecideInput::Text { label: None, text: "Check".into() }],
            &copy_questions(),
            false,
            &off_keys,
            &o,
            &no_network,
        );
        assert_eq!(decide_out["fallback"], true);
        assert_eq!(decide_out["reason"], "decision_disabled_sota_fallback");

        // Hosted mode: missing token falls back gracefully; signed-in uses Bearer + hosted URL.
        let hosted_unsigned = resolve_keys_for_mode(
            DecisionComputeMode::Hosted,
            Some("https://decision.cello.design/v1/decisions"),
            &|_| None,
            &[],
            &|_| None,
        );
        let unsigned_err = route_and_evaluate(
            &DecisionInput::Text("Hello".into()),
            &copy_questions(),
            &hosted_unsigned,
            false,
            &o,
            &no_network,
        )
        .unwrap_err();
        assert_eq!(unsigned_err.fallback, true);
        assert_eq!(unsigned_err.reason, "hosted_not_signed_in");

        let hosted_signed = resolve_keys_for_mode(
            DecisionComputeMode::Hosted,
            Some("https://decision.cello.design/v1/decisions"),
            &|_| None,
            &[],
            &|slot| (slot == SLOT_DECISION_HOSTED).then(|| Secret::parse("hosted_bearer_tok_12345").unwrap()),
        );
        let log = RefCell::new(Vec::new());
        let t = mock(&log, |b| Ok(HttpResponse { status: 200, body: auto_answers(b, 50) }));
        let ev = route_and_evaluate(
            &DecisionInput::Text("Hello".into()),
            &copy_questions(),
            &hosted_signed,
            false,
            &o,
            &t,
        )
        .unwrap();
        assert_eq!(ev.provider, Provider::Decision2);
        let sent = log.borrow()[0].clone();
        assert_eq!(sent.url, "https://decision.cello.design/v1/decisions");
        assert_eq!(sent.auth_name, "Authorization");
        assert_eq!(sent.auth_value, "Bearer hosted_bearer_tok_12345");

        // ByoKey mode: sealed BYO slot takes precedence over GEMINI_API_KEY env var.
        let byo_sealed = resolve_keys_for_mode(
            DecisionComputeMode::ByoKey,
            None,
            &|k| (k == "GEMINI_API_KEY").then(|| "env_fallback_key_12345".to_owned()),
            &[],
            &|slot| (slot == SLOT_DECISION_BYO).then(|| Secret::parse(FAKE_GEMINI).unwrap()),
        );
        assert_eq!(byo_sealed.decision2.as_ref().map(Secret::expose), Some(FAKE_GEMINI));

        let _ = std::fs::remove_file(o.ledger_path.unwrap());
    }
}
