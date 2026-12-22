//! T3-Code-style desktop & multi-machine update state machine.
//!
//! Reads a lightweight device-local `update-status.json` manifest beside `preferences.json`
//! (written by `out/update.ps1`, the Mac sync installer, or a release feed checker) so any
//! running Atomic window shows a quiet capsule pill ONLY when an update is available, staged,
//! installing, or needs retry — and opens a T3-style "Update N machines?" dialog with release
//! notes, per-machine status rows, unsaved-edits protection, `Later` postpone, and one-click
//! restart preserving the active project.

#[cfg(not(test))]
use crate::pack::atomic_write;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub(crate) const BUILD_SHA: &str = env!("ATOMIC_BUILD_SHA");
pub(crate) const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub(crate) const DEFAULT_GITHUB_REPO: &str = "cello-design/atomic";
#[cfg(not(test))]
const UPDATE_STATUS_FILE: &str = "update-status.json";
#[cfg(not(test))]
const MAX_UPDATE_BYTES: u64 = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UpdatePhase {
    #[default]
    UpToDate,
    Checking,
    Available,
    Downloading,
    Downloaded,
    Countdown,
    Installing,
    Error,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MachineUpdateStatus {
    #[default]
    UpToDate,
    Available,
    Updating,
    ReadyToRestart,
    Done,
    Failed,
}

impl MachineUpdateStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::UpToDate => "Up to date",
            Self::Available => "Update available",
            Self::Updating => "Updating…",
            Self::ReadyToRestart => "Ready to restart",
            Self::Done => "Updated",
            Self::Failed => "Failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MachineUpdateRow {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub current_version: String,
    #[serde(default)]
    pub target_version: String,
    #[serde(default)]
    pub status: MachineUpdateStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default)]
    pub is_local: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    #[serde(default)]
    pub phase: UpdatePhase,
    #[serde(default)]
    pub available_version: String,
    #[serde(default)]
    pub downloaded_version: String,
    #[serde(default)]
    pub download_percent: Option<u8>,
    #[serde(default)]
    pub release_notes: Vec<String>,
    #[serde(default)]
    pub machines: Vec<MachineUpdateRow>,
    #[serde(default)]
    pub executable: Option<PathBuf>,
    #[serde(default)]
    pub remote_command: Option<String>,
    #[serde(default)]
    pub release_url: Option<String>,
    #[serde(default)]
    pub message: Option<String>,
}

impl UpdateStatus {
    /// True when a newer build is already on this computer, so a restart is enough.
    pub fn ready_to_restart(&self) -> bool {
        self.executable.is_some()
            || matches!(
                self.phase,
                UpdatePhase::Downloaded | UpdatePhase::Countdown | UpdatePhase::Installing
            )
            || self
                .machines
                .iter()
                .any(|m| m.is_local && m.status == MachineUpdateStatus::ReadyToRestart)
    }

    /// The page a person downloads this release from. Status files written by 0.1.1 can hold a
    /// direct link to any asset, so only a release page on GitHub is trusted.
    pub fn download_page(&self) -> String {
        self.release_url
            .as_deref()
            .filter(|u| {
                u.starts_with("https://github.com/")
                    && u.contains("/releases/tag/")
                    && !u.chars().any(|c| c.is_control() || c.is_whitespace())
            })
            .map_or_else(
                || format!("https://github.com/{DEFAULT_GITHUB_REPO}/releases/latest"),
                str::to_owned,
            )
    }

    /// True when the quiet capsule pill should be visible (strictly hidden when up-to-date).
    pub fn should_show_capsule(&self) -> bool {
        if matches!(
            self.phase,
            UpdatePhase::Available
                | UpdatePhase::Downloading
                | UpdatePhase::Downloaded
                | UpdatePhase::Countdown
                | UpdatePhase::Installing
                | UpdatePhase::Error
        ) {
            return true;
        }
        self.pending_machine_count() > 0
    }

    pub fn pending_machine_count(&self) -> usize {
        self.machines
            .iter()
            .filter(|m| {
                matches!(
                    m.status,
                    MachineUpdateStatus::Available
                        | MachineUpdateStatus::ReadyToRestart
                        | MachineUpdateStatus::Updating
                        | MachineUpdateStatus::Failed
                )
            })
            .count()
    }

    pub fn failed_machine_count(&self) -> usize {
        self.machines
            .iter()
            .filter(|m| m.status == MachineUpdateStatus::Failed)
            .count()
    }

    /// Short T3-Code-style pill label.
    pub fn capsule_label(&self, countdown_secs: Option<u8>) -> String {
        if let Some(secs) = countdown_secs {
            return format!("Restart in {secs}s");
        }
        if self.phase == UpdatePhase::Error || self.failed_machine_count() > 0 {
            return "Update failed".into();
        }
        let pending = self.pending_machine_count();
        if pending > 1 {
            return format!("Update {pending} machines");
        }
        match self.phase {
            UpdatePhase::Downloading => match self.download_percent {
                Some(pct) => format!("Downloading {pct}%"),
                None => "Downloading update…".into(),
            },
            UpdatePhase::Installing => "Restarting…".into(),
            UpdatePhase::Downloaded => {
                if self.downloaded_version.is_empty() {
                    "Update ready".into()
                } else {
                    format!("Update ready · {}", self.downloaded_version)
                }
            }
            UpdatePhase::Available => {
                if self.available_version.is_empty() {
                    "Update available".into()
                } else {
                    format!("Update · {}", self.available_version)
                }
            }
            UpdatePhase::Checking => "Checking updates…".into(),
            UpdatePhase::Countdown => "Restarting…".into(),
            UpdatePhase::Error => "Update failed".into(),
            UpdatePhase::UpToDate => {
                if pending == 1 {
                    "Update 1 machine".into()
                } else {
                    "Up to date".into()
                }
            }
        }
    }

    /// Normalizes a loaded manifest against the currently running `BUILD_SHA`. Returns true when
    /// the manifest changed, so the caller can persist the reconciled state: once Atomic restarts
    /// onto the staged build, `update-status.json` must stop saying `downloaded`/`ready-to-restart`
    /// or the restart badge comes back on every launch.
    pub fn normalize_for_running_build(&mut self, running_sha: &str) -> bool {
        let before = self.clone();
        let running = running_sha.trim();
        let versionless = self.available_version.trim().is_empty()
            && self.downloaded_version.trim().is_empty()
            && self
                .machines
                .iter()
                .all(|m| m.target_version.trim().is_empty());
        if versionless && matches!(self.phase, UpdatePhase::Downloaded | UpdatePhase::Available) {
            self.phase = UpdatePhase::UpToDate;
            self.message = None;
            for m in &mut self.machines {
                if m.is_local {
                    m.current_version = running.to_owned();
                    m.status = MachineUpdateStatus::UpToDate;
                }
            }
            return *self != before;
        }
        let matches_running =
            |v: &str| build_versions_match(v, running) || release_is_installed(v, APP_VERSION);
        let staged_matches =
            matches_running(&self.downloaded_version) || matches_running(&self.available_version);
        for m in &mut self.machines {
            if m.is_local {
                m.current_version = running.to_owned();
                let target_matches = matches_running(&m.target_version)
                    || (m.target_version.trim().is_empty() && staged_matches);
                if target_matches && m.status != MachineUpdateStatus::UpToDate {
                    m.status = MachineUpdateStatus::UpToDate;
                    m.detail = None;
                }
            }
        }
        let local_target_matches = self
            .machines
            .iter()
            .any(|m| m.is_local && matches_running(&m.target_version));
        if (staged_matches || local_target_matches)
            && self.pending_machine_count() == 0
            && self.phase != UpdatePhase::UpToDate
        {
            self.phase = UpdatePhase::UpToDate;
            self.download_percent = None;
            self.message = None;
        }
        *self != before
    }
}

/// True when `version` names the running build: both are git SHAs of at least 7 hex digits and
/// one is a case-insensitive prefix of the other (`git rev-parse --short` grows past 7 digits in
/// larger repos, and installers may record full SHAs). Semver tags and `dev` builds never match.
pub(crate) fn build_versions_match(version: &str, running_sha: &str) -> bool {
    let a = version.trim().to_ascii_lowercase();
    let b = running_sha.trim().to_ascii_lowercase();
    let is_sha = |s: &str| s.len() >= 7 && s.bytes().all(|c| c.is_ascii_hexdigit());
    if !is_sha(&a) || !is_sha(&b) {
        return false;
    }
    a.starts_with(&b) || b.starts_with(&a)
}

/// True when `version` is a release tag (such as `v0.1.2`) that `running` already includes.
fn release_is_installed(version: &str, running: &str) -> bool {
    version.contains('.')
        && is_newer_semver(version, "0.0.0")
        && !is_newer_semver(version, running)
}

/// Only installers and archives count as a download, never checksums or signatures.
fn is_download_asset(name: &str) -> bool {
    [".dmg", ".zip", ".exe", ".msi", ".tar.gz", ".appimage", ".deb"]
        .iter()
        .any(|ext| name.ends_with(ext))
}

/// Fast O(1) stat key for `update-status.json` so running windows detect newly staged updates
/// without disk reads on every frame.
pub(crate) fn status_mtime_key() -> (u64, u128) {
    #[cfg(test)]
    {
        return (0, 0);
    }
    #[cfg(not(test))]
    {
        let Ok(prefs) = crate::recent::preferences_path() else {
            return (0, 0);
        };
        let path = prefs.with_file_name(UPDATE_STATUS_FILE);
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
}

/// Parses `update-status.json` bytes (tolerating a leading UTF-8 BOM from Windows tools) and
/// normalizes against the currently running build SHA.
#[cfg(test)]
pub(crate) fn parse_status_bytes(bytes: &[u8], running_sha: &str) -> Option<UpdateStatus> {
    parse_and_reconcile(bytes, running_sha).map(|(status, _)| status)
}

/// Like [`parse_status_bytes`], also reporting whether reconciling against the running build
/// changed the manifest (so `load_status` writes the settled state back once).
pub(crate) fn parse_and_reconcile(bytes: &[u8], running_sha: &str) -> Option<(UpdateStatus, bool)> {
    let clean = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);
    let mut status: UpdateStatus = serde_json::from_slice(clean).ok()?;
    if let Some(ref exe) = status.executable
        && (!exe.is_absolute()
            || crate::encoding::is_unc_or_device_path(exe)
            || fs::symlink_metadata(exe).is_ok_and(|m| m.file_type().is_symlink()))
    {
        status.executable = None;
    }
    let changed = status.normalize_for_running_build(running_sha);
    Some((status, changed))
}

pub(crate) fn load_status() -> Option<UpdateStatus> {
    #[cfg(test)]
    {
        return None;
    }
    #[cfg(not(test))]
    {
        let Ok(prefs) = crate::recent::preferences_path() else {
            return None;
        };
        let path = prefs.with_file_name(UPDATE_STATUS_FILE);
        let meta = fs::symlink_metadata(&path).ok()?;
        if meta.file_type().is_symlink()
            || !meta.file_type().is_file()
            || meta.len() > MAX_UPDATE_BYTES
        {
            return None;
        }
        let bytes = fs::read(&path).ok()?;
        let (status, changed) = parse_and_reconcile(&bytes, BUILD_SHA)?;
        // Persist only when this build is the staged one settling to up-to-date: an older window
        // still running must not rewrite a fresh `downloaded` manifest it merely annotated.
        if changed && status.phase == UpdatePhase::UpToDate && !status.should_show_capsule() {
            let _ = save_status(&status);
        }
        Some(status)
    }
}

#[allow(dead_code)]
pub(crate) fn save_status(status: &UpdateStatus) -> Result<(), String> {
    #[cfg(test)]
    {
        let _ = status;
        return Ok(());
    }
    #[cfg(not(test))]
    {
        let prefs = crate::recent::preferences_path()?;
        let path = prefs.with_file_name(UPDATE_STATUS_FILE);
        let bytes = serde_json::to_vec_pretty(status).map_err(|e| e.to_string())?;
        atomic_write(&path, &bytes).map_err(|e| e.to_string())
    }
}

/// Background remote-machine update job (T3-Code-style non-blocking orchestration).
pub(crate) struct RemoteUpdateJob {
    pub machine_ids: Vec<String>,
    pub rx: std::sync::mpsc::Receiver<Result<String, String>>,
}

/// Executes a device-local remote update command on a background thread (`ATOMIC_UPDATE_MACHINES`,
/// `ATOMIC_UPDATE_VERSION`), never blocking the UI thread.
pub(crate) fn spawn_remote_update(
    command: &str,
    machine_ids: Vec<String>,
    version: String,
) -> RemoteUpdateJob {
    let cmd_str = command.trim().to_owned();
    let ids_env = machine_ids.join(",");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut proc = if cfg!(windows) {
            let mut c = crate::encoding::quiet_command("cmd");
            c.args(["/C", &cmd_str]);
            c
        } else {
            let mut c = std::process::Command::new("/bin/sh");
            c.args(["-c", &cmd_str]);
            c
        };
        proc.env("ATOMIC_UPDATE_MACHINES", &ids_env)
            .env("ATOMIC_UPDATE_VERSION", &version);
        let res = match proc.output() {
            Ok(out) if out.status.success() => {
                let text = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                Ok(if text.is_empty() {
                    format!("Updated {version}")
                } else {
                    text.chars().take(180).collect()
                })
            }
            Ok(out) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                let msg = if err.is_empty() {
                    format!("Remote updater exited with {}", out.status)
                } else {
                    err.chars().take(180).collect()
                };
                Err(msg)
            }
            Err(e) => Err(format!("Could not launch remote updater: {e}")),
        };
        let _ = tx.send(res);
    });
    RemoteUpdateJob { machine_ids, rx }
}

/// Background GitHub Releases check job (triggered explicitly by user action, never on startup/canvas).
pub(crate) struct ReleaseCheckJob {
    pub rx: std::sync::mpsc::Receiver<Result<UpdateStatus, String>>,
}

/// Compares dotted semantic versions (e.g. `v0.2.0` vs `0.1.0`), returning true when `candidate` is newer.
pub(crate) fn is_newer_semver(candidate: &str, current: &str) -> bool {
    let parse = |s: &str| -> Option<(u64, u64, u64)> {
        let trimmed = s.trim().trim_start_matches('v').trim_start_matches('V');
        let core = trimmed.split('-').next().unwrap_or(trimmed);
        let mut parts = core.split('.');
        let major = parts.next()?.parse::<u64>().ok()?;
        let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
        Some((major, minor, patch))
    };
    match (parse(candidate), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Parses a GitHub `/releases/latest` JSON payload into an `UpdateStatus` matched against `current_version`.
pub(crate) fn parse_github_release_json(
    body: &str,
    current_version: &str,
) -> Result<UpdateStatus, String> {
    let val: serde_json::Value =
        serde_json::from_str(body).map_err(|e| format!("Invalid GitHub release JSON: {e}"))?;
    if let Some(msg) = val.get("message").and_then(|v| v.as_str()) {
        return Err(format!("GitHub Releases: {msg}"));
    }
    let tag = val
        .get("tag_name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or("GitHub release missing tag_name")?;
    let html_url = val
        .get("html_url")
        .and_then(|v| v.as_str())
        .filter(|u| u.starts_with("https://"))
        .map(str::to_owned);
    let notes: Vec<String> = val
        .get("body")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .lines()
        .map(|l| l.trim().trim_start_matches(['-', '*', '•', ' ']).trim())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .take(5)
        .map(|l| l.chars().take(120).collect())
        .collect();

    let platform_hint = if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else {
        "linux"
    };
    let mut asset_url = None;
    if let Some(assets) = val.get("assets").and_then(|v| v.as_array()) {
        for a in assets {
            let name = a
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let dl = a.get("browser_download_url").and_then(|v| v.as_str());
            if let Some(u) = dl
                && u.starts_with("https://")
                && is_download_asset(&name)
                && (name.contains(platform_hint)
                    || (cfg!(target_os = "macos") && (name.ends_with(".dmg") || name.ends_with(".zip") && name.contains("arm64")))
                    || (cfg!(windows) && (name.ends_with(".exe") || name.ends_with(".msi"))))
            {
                asset_url = Some(u.to_owned());
                break;
            }
        }
    }

    let newer = is_newer_semver(tag, current_version);
    Ok(UpdateStatus {
        phase: if newer {
            UpdatePhase::Available
        } else {
            UpdatePhase::UpToDate
        },
        available_version: tag.to_owned(),
        downloaded_version: String::new(),
        download_percent: None,
        release_notes: notes,
        machines: vec![MachineUpdateRow {
            id: "local".into(),
            label: if cfg!(target_os = "macos") {
                "This Mac".into()
            } else if cfg!(windows) {
                "This PC".into()
            } else {
                "This machine".into()
            },
            platform: platform_hint.into(),
            current_version: format!("v{current_version} ({BUILD_SHA})"),
            target_version: tag.to_owned(),
            status: if newer {
                MachineUpdateStatus::Available
            } else {
                MachineUpdateStatus::UpToDate
            },
            detail: asset_url.clone(),
            is_local: true,
        }],
        executable: None,
        remote_command: None,
        release_url: html_url.or(asset_url),
        message: if newer {
            Some(format!("Release {tag} is available on GitHub Releases."))
        } else {
            Some(format!("Up to date (v{current_version} · {BUILD_SHA})"))
        },
    })
}

pub(crate) fn is_valid_github_repo_slug(s: &str) -> bool {
    let Some((owner, repo)) = s.split_once('/') else {
        return false;
    };
    let valid_seg = |seg: &str| {
        !seg.is_empty()
            && seg.len() <= 100
            && seg != "."
            && !seg.contains("..")
            && seg
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    valid_seg(owner) && valid_seg(repo)
}

/// Checks GitHub Releases off the UI thread using native HTTPS-only `curl`.
pub(crate) fn spawn_github_release_check(repo: Option<&str>) -> ReleaseCheckJob {
    let repo_slug = repo
        .map(str::trim)
        .filter(|s| is_valid_github_repo_slug(s))
        .unwrap_or(DEFAULT_GITHUB_REPO)
        .to_owned();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let url = format!("https://api.github.com/repos/{repo_slug}/releases/latest");
        let out = crate::encoding::quiet_command("curl")
            .args([
                "-fsSL",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--max-redirs",
                "3",
                "--max-time",
                "12",
                "-H",
                "Accept: application/vnd.github+json",
                "-H",
                "User-Agent: Atomic-Desktop-Updater",
                &url,
            ])
            .output();
        let res = match out {
            Ok(o) if o.status.success() => {
                let text = String::from_utf8_lossy(&o.stdout);
                parse_github_release_json(&text, APP_VERSION)
            }
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr).trim().to_owned();
                if err.contains("404") {
                    Err("No public GitHub release published yet.".into())
                } else if err.is_empty() {
                    Err(format!("GitHub release check failed ({})", o.status))
                } else {
                    Err(err.chars().take(160).collect())
                }
            }
            Err(e) => Err(format!("Could not run curl to check GitHub releases: {e}")),
        };
        let _ = tx.send(res);
    });
    ReleaseCheckJob { rx }
}

/// The file that starts Atomic again. Inside an AppImage the running program sits in a mount that
/// goes away when this process ends, so the AppImage itself has to be started instead.
pub(crate) fn app_exe() -> std::io::Result<PathBuf> {
    let exe = std::env::current_exe()?;
    Ok(outer_app(exe, |k| std::env::var_os(k).map(PathBuf::from)))
}

fn outer_app(exe: PathBuf, env: impl Fn(&str) -> Option<PathBuf>) -> PathBuf {
    match (env("APPIMAGE"), env("APPDIR")) {
        (Some(image), Some(dir)) if image.is_absolute() && dir.is_absolute() && exe.starts_with(&dir) => image,
        _ => exe,
    }
}

/// Spawns the updated local Atomic executable passing the current project path so the user
/// lands right back in their active canvas after restart.
pub(crate) fn relaunch_local(
    executable: Option<&PathBuf>,
    active_file: Option<&std::path::Path>,
) -> Result<(), String> {
    let exe = match executable {
        Some(p) => {
            if !p.is_absolute() || crate::encoding::is_unc_or_device_path(p) {
                return Err(format!(
                    "Refusing untrusted or relative updater executable path: {}",
                    p.display()
                ));
            }
            let meta = fs::symlink_metadata(p).map_err(|e| {
                format!("Cannot inspect updater executable {}: {e}", p.display())
            })?;
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(format!(
                    "Refusing symlink or non-file updater executable: {}",
                    p.display()
                ));
            }
            p.clone()
        }
        None => app_exe().map_err(|e| format!("Cannot locate Atomic binary: {e}"))?,
    };
    let mut cmd = std::process::Command::new(&exe);
    if let Some(file) = active_file
        && !file.as_os_str().is_empty()
        && !crate::encoding::is_unc_or_device_path(file)
        && fs::symlink_metadata(file).is_ok_and(|m| !m.file_type().is_symlink())
    {
        cmd.arg(file);
    }
    cmd.spawn()
        .map_err(|e| format!("Could not relaunch {}: {e}", exe.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn an_appimage_restarts_itself_and_not_its_mounted_program() {
        let env = |k: &str| match k {
            "APPIMAGE" => Some(PathBuf::from("/home/me/Atomic.AppImage")),
            _ => Some(PathBuf::from("/tmp/.mount_Atomic")),
        };
        let inside = PathBuf::from("/tmp/.mount_Atomic/usr/bin/atomic");
        assert_eq!(outer_app(inside.clone(), env), PathBuf::from("/home/me/Atomic.AppImage"));
        assert_eq!(outer_app(inside.clone(), |_| None), inside);
        // Another AppImage, such as a terminal, passes its own variables on to what it starts.
        let own = PathBuf::from("/opt/atomic/bin/atomic");
        assert_eq!(outer_app(own.clone(), env), own);
    }

    #[test]
    fn update_machine_capsule_and_normalization_match_t3_behavior() {
        let mut st = UpdateStatus {
            phase: UpdatePhase::Downloaded,
            available_version: "723b68e".into(),
            downloaded_version: "723b68e".into(),
            release_notes: vec!["Live shader controls".into()],
            machines: vec![
                MachineUpdateRow {
                    id: "local-pc".into(),
                    label: "This PC (Windows)".into(),
                    platform: "windows".into(),
                    current_version: "f695046".into(),
                    target_version: "723b68e".into(),
                    status: MachineUpdateStatus::ReadyToRestart,
                    detail: None,
                    is_local: true,
                },
                MachineUpdateRow {
                    id: "macbook".into(),
                    label: "MacBook Pro (Apple Silicon)".into(),
                    platform: "macos".into(),
                    current_version: "c12bc20".into(),
                    target_version: "723b68e".into(),
                    status: MachineUpdateStatus::Available,
                    detail: None,
                    is_local: false,
                },
            ],
            ..Default::default()
        };
        assert!(st.should_show_capsule());
        assert_eq!(st.pending_machine_count(), 2);
        assert_eq!(st.capsule_label(None), "Update 2 machines");
        assert_eq!(st.capsule_label(Some(4)), "Restart in 4s");

        // Once both machines match the running build, the capsule hides completely.
        st.machines[1].status = MachineUpdateStatus::UpToDate;
        st.normalize_for_running_build("723b68e");
        assert_eq!(st.phase, UpdatePhase::UpToDate);
        assert!(!st.should_show_capsule());
    }

    #[test]
    fn github_release_feed_parses_semver_and_notes() {
        assert!(is_newer_semver("v0.2.0", "0.1.0"));
        assert!(is_newer_semver("0.1.1", "0.1.0"));
        assert!(!is_newer_semver("v0.1.0", "0.1.0"));
        assert!(!is_newer_semver("0.0.9", "0.1.0"));

        let sample = r###"{
            "tag_name": "v0.2.0",
            "html_url": "https://github.com/cello-design/atomic/releases/tag/v0.2.0",
            "body": "## Highlights\n- Direct Bezier handles\n- Vector clipping masks\n",
            "assets": [
                {"name": "Atomic-macos-arm64.dmg", "browser_download_url": "https://github.com/cello-design/atomic/releases/download/v0.2.0/Atomic-macos-arm64.dmg"},
                {"name": "Atomic-windows-x64.exe", "browser_download_url": "https://github.com/cello-design/atomic/releases/download/v0.2.0/Atomic-windows-x64.exe"}
            ]
        }"###;
        let parsed = parse_github_release_json(sample, "0.1.0").unwrap();
        assert_eq!(parsed.phase, UpdatePhase::Available);
        assert_eq!(parsed.available_version, "v0.2.0");
        assert_eq!(parsed.release_notes.len(), 2);
        assert!(parsed.should_show_capsule());
        assert!(parsed.release_url.as_deref().unwrap().starts_with("https://"));

        let same = parse_github_release_json(sample, "0.2.0").unwrap();
        assert_eq!(same.phase, UpdatePhase::UpToDate);
        assert!(!same.should_show_capsule());
    }

    #[test]
    fn github_release_offers_its_page_and_never_a_checksum_file() {
        let sample = r###"{
            "tag_name": "v9.0.0",
            "html_url": "https://github.com/cello-design/atomic/releases/tag/v9.0.0",
            "assets": [
                {"name": "Atomic-macos-windows-linux.zip.sha256", "browser_download_url": "https://github.com/x/sums"},
                {"name": "Atomic-macos-windows-linux.zip", "browser_download_url": "https://github.com/x/app.zip"}
            ]
        }"###;
        let mut parsed = parse_github_release_json(sample, "0.1.0").unwrap();
        assert_eq!(parsed.machines[0].detail.as_deref(), Some("https://github.com/x/app.zip"));
        assert_eq!(parsed.download_page(), "https://github.com/cello-design/atomic/releases/tag/v9.0.0");
        assert!(!parsed.ready_to_restart());
        parsed.release_url = Some("https://github.com/x/sums".into());
        assert_eq!(parsed.download_page(), "https://github.com/cello-design/atomic/releases/latest");
        parsed.phase = UpdatePhase::Downloaded;
        assert!(parsed.ready_to_restart(), "an in-place install only needs a restart");
    }

    #[test]
    fn update_notice_clears_once_the_released_version_runs() {
        let saved = |tag: &str| {
            let body = format!(r#"{{"tag_name":"{tag}"}}"#);
            serde_json::to_vec(&parse_github_release_json(&body, "0.0.1").unwrap()).unwrap()
        };
        let (now, changed) =
            parse_and_reconcile(&saved(&format!("v{APP_VERSION}")), "d1af0e7").unwrap();
        assert!(changed);
        assert_eq!(now.phase, UpdatePhase::UpToDate);
        assert!(!now.should_show_capsule());
        let (later, _) = parse_and_reconcile(&saved("v999.0.0"), "d1af0e7").unwrap();
        assert!(later.should_show_capsule());
    }

    #[test]
    fn bom_prefixed_update_status_parses_cleanly() {
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(
            br#"{
                "phase": "downloaded",
                "availableVersion": "7241e64",
                "downloadedVersion": "7241e64",
                "releaseNotes": ["In-place update ready"],
                "machines": [{
                    "id": "local-pc",
                    "label": "This PC (Windows)",
                    "platform": "windows",
                    "currentVersion": "",
                    "targetVersion": "7241e64",
                    "status": "ready-to-restart",
                    "isLocal": true
                }]
            }"#,
        );
        let parsed = parse_status_bytes(&bytes, "a1db36f").expect("BOM JSON must parse");
        assert_eq!(parsed.phase, UpdatePhase::Downloaded);
        assert!(parsed.should_show_capsule());

        // When already running the target build, normalizes to UpToDate and hides the icon.
        let same = parse_status_bytes(&bytes, "7241e64").expect("BOM JSON must parse");
        assert_eq!(same.phase, UpdatePhase::UpToDate);
        assert!(!same.should_show_capsule());
    }

    #[test]
    fn staged_update_matching_running_build_settles_and_hides_restart_badge() {
        let staged = |target: &str| {
            format!(
                r#"{{
                    "phase": "downloaded",
                    "availableVersion": "{target}",
                    "downloadedVersion": "{target}",
                    "executable": "C:\\Atomic\\current\\Atomic.exe",
                    "machines": [{{
                        "id": "local-pc",
                        "label": "This PC (Windows)",
                        "platform": "windows",
                        "currentVersion": "",
                        "targetVersion": "{target}",
                        "status": "ready-to-restart",
                        "isLocal": true
                    }}]
                }}"#
            )
        };
        // Restarted onto the staged build: the running SHA is longer than the staged short SHA
        // and differs in case, which exact matching used to miss.
        let (st, changed) =
            parse_and_reconcile(staged("D1AF0E7").as_bytes(), "d1af0e7b9").expect("parses");
        assert!(changed, "reconciled state must be persisted");
        assert_eq!(st.phase, UpdatePhase::UpToDate);
        assert_eq!(st.machines[0].status, MachineUpdateStatus::UpToDate);
        assert_eq!(st.machines[0].current_version, "d1af0e7b9");
        assert!(!st.should_show_capsule(), "no ↑ badge after restarting into the update");
        // Saved JSON is BOM-free and stays settled on the next launch.
        let saved = serde_json::to_vec_pretty(&st).unwrap();
        assert!(!saved.starts_with(&[0xEF, 0xBB, 0xBF]));
        let (again, changed_again) = parse_and_reconcile(&saved, "d1af0e7b9").unwrap();
        assert!(!changed_again);
        assert!(!again.should_show_capsule());

        // A genuinely newer staged build still asks for a restart.
        let (newer, newer_changed) =
            parse_and_reconcile(staged("552c962").as_bytes(), "d1af0e7").unwrap();
        assert_eq!(newer.phase, UpdatePhase::Downloaded);
        assert_eq!(newer.machines[0].status, MachineUpdateStatus::ReadyToRestart);
        assert!(newer.should_show_capsule());
        assert!(newer_changed, "only annotates currentVersion; load_status won't persist it");

        // Too-short, semver and dev versions never count as a match.
        assert!(!build_versions_match("d1af0e", "d1af0e7"));
        assert!(!build_versions_match("v0.2.0", "d1af0e7"));
        assert!(!build_versions_match("d1af0e7", "dev"));
        assert!(build_versions_match("d1af0e7", "D1AF0E7"));
    }
}
