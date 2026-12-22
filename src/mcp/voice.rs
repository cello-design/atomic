//! Offline operator-controlled Kit Voice integration for explicit MCP agent boundaries.
//!
//! Security & boundary invariants:
//! - Invoked ONLY at explicit MCP boundaries (`atomic_lint`, `atomic_create`, `atomic_edit`,
//!   `atomic_branch` accept), NEVER from continuous UI lint (`crate::lint::check*`).
//! - Resolves only an operator-controlled absolute executable from `ATOMIC_VOICE_CLI` or
//!   user-owned `~/.local/bin/kit-work` / `~/.local/bin/kit`. Never searches `PATH`, never
//!   executes from project directories, never accepts CLI paths from project files or tool args.
//! - Runs directly with fixed args `["voice", "check", "--mode", "longform", "--json", "-"]`
//!   via stdin, with no shell, no network, bounded input, bounded stdout/stderr, and a hard timeout.
//! - Redacts potentially sensitive matches before returning structured reports.

use crate::lint::{self, node_id_str, owning_frame};
use crate::pack::StylePack;
use crate::scene::{Id, Node, Scene};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

pub(crate) const VOICE_CLI_ENV: &str = "ATOMIC_VOICE_CLI";
pub(crate) const MAX_INPUT_BYTES: usize = 64 * 1024;
pub(crate) const MAX_INPUT_LINES: usize = 500;
pub(crate) const MAX_STDOUT_BYTES: usize = 256 * 1024;
pub(crate) const MAX_STDERR_BYTES: usize = 16 * 1024;
pub(crate) const DEFAULT_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REPORTED_ISSUES: usize = 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VoiceCheckStatus {
    Passed,
    WarningsOnly,
    Partial,
    PolicyFailure,
    NoRelevantCopy,
    Unavailable,
    Malformed,
    TimedOut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum VoiceScope {
    Scene,
    Selection,
    ChangedCopy,
    BranchDelta,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VoiceSkippedCounts {
    #[serde(skip_serializing_if = "is_zero")]
    pub baseline_unchanged: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub pinned: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub declared_break: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub moodboard_or_note: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub code_or_technical: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub non_prose: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub hidden_or_draft: usize,
}

fn is_zero(v: &usize) -> bool {
    *v == 0
}

impl VoiceSkippedCounts {
    fn is_empty(&self) -> bool {
        self.baseline_unchanged == 0
            && self.pinned == 0
            && self.declared_break == 0
            && self.moodboard_or_note == 0
            && self.code_or_technical == 0
            && self.non_prose == 0
            && self.hidden_or_draft == 0
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VoiceIssue {
    pub rule: String,
    pub severity: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub match_preview: Option<String>,
    pub lines: Vec<usize>,
    pub node_ids: Vec<String>,
    pub labels: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct VoiceCheckReport {
    pub status: VoiceCheckStatus,
    pub verified: bool,
    pub blocking: bool,
    pub scope: VoiceScope,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub policy_version: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub word_count: Option<usize>,
    pub checked_node_count: usize,
    pub fail_count: usize,
    pub warning_count: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fails: Vec<VoiceIssue>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<VoiceIssue>,
    #[serde(skip_serializing_if = "is_zero")]
    pub truncated_fail_count: usize,
    #[serde(skip_serializing_if = "is_zero")]
    pub truncated_warning_count: usize,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub input_truncated: bool,
    #[serde(skip_serializing_if = "VoiceSkippedCounts::is_empty")]
    pub skipped: VoiceSkippedCounts,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl VoiceCheckReport {
    pub(crate) fn is_blocking(&self) -> bool {
        self.blocking
    }

    pub(crate) fn is_full_scene_verified(&self) -> bool {
        self.verified && matches!(self.scope, VoiceScope::Scene)
    }

    pub(crate) fn is_delta_verified(&self) -> bool {
        self.verified
            && matches!(
                self.scope,
                VoiceScope::Selection | VoiceScope::ChangedCopy | VoiceScope::BranchDelta
            )
    }

    pub(crate) fn status_str(&self) -> &'static str {
        match self.status {
            VoiceCheckStatus::Passed => "passed",
            VoiceCheckStatus::WarningsOnly => "warnings_only",
            VoiceCheckStatus::Partial => "partial",
            VoiceCheckStatus::PolicyFailure => "policy_failure",
            VoiceCheckStatus::NoRelevantCopy => "no_relevant_copy",
            VoiceCheckStatus::Unavailable => "unavailable",
            VoiceCheckStatus::Malformed => "malformed",
            VoiceCheckStatus::TimedOut => "timed_out",
        }
    }
}

/// Environment inputs for trusted CLI discovery, injectable for isolated tests.
#[derive(Clone, Debug)]
pub(crate) struct VoiceEnv {
    pub explicit_cli: Option<OsString>,
    pub home_dir: Option<PathBuf>,
}

impl VoiceEnv {
    pub(crate) fn from_process() -> Self {
        Self {
            explicit_cli: std::env::var_os(VOICE_CLI_ENV),
            home_dir: std::env::var_os("HOME").map(PathBuf::from),
        }
    }
}

/// Execution limits, injectable for fast deterministic tests.
#[derive(Clone, Copy, Debug)]
pub(crate) struct VoiceLimits {
    pub max_input_bytes: usize,
    pub max_input_lines: usize,
    pub max_stdout_bytes: usize,
    pub max_stderr_bytes: usize,
    pub timeout: Duration,
}

impl Default for VoiceLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_INPUT_BYTES,
            max_input_lines: MAX_INPUT_LINES,
            max_stdout_bytes: MAX_STDOUT_BYTES,
            max_stderr_bytes: MAX_STDERR_BYTES,
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

/// Snapshot of eligible text nodes from a baseline scene so unrelated edits stay usable.
pub(crate) enum BaselineCopy {
    ById(HashMap<Id, String>),
    ByUid(HashMap<String, String>),
}

impl BaselineCopy {
    pub(crate) fn from_scene_ids(scene: &Scene, pack: &StylePack, skip_drafts: bool) -> Self {
        let mut map = HashMap::new();
        for &id in &scene.order {
            if let Some(n) = scene.nodes.get(id)
                && let Some(txt) = &n.text
                && classify_node_skip(scene, id, n, txt, pack, skip_drafts).is_none()
            {
                map.insert(id, txt.content.clone());
            }
        }
        Self::ById(map)
    }

    pub(crate) fn from_scene_uids(scene: &Scene, pack: &StylePack, skip_drafts: bool) -> Self {
        let mut map = HashMap::new();
        for &id in &scene.order {
            if let Some(n) = scene.nodes.get(id)
                && let Some(uid) = n.uid.as_ref()
                && let Some(txt) = &n.text
                && classify_node_skip(scene, id, n, txt, pack, skip_drafts).is_none()
            {
                map.insert(uid.clone(), txt.content.clone());
            }
        }
        Self::ByUid(map)
    }

    fn matches_unchanged(&self, id: Id, node: &Node, content: &str) -> bool {
        match self {
            Self::ById(map) => map.get(&id).is_some_and(|prev| prev == content),
            Self::ByUid(map) => node
                .uid
                .as_ref()
                .and_then(|u| map.get(u))
                .is_some_and(|prev| prev == content),
        }
    }
}

#[derive(Clone, Debug)]
struct LineTarget {
    node_id: String,
    label: String,
}

struct ExtractedCopy {
    stdin_text: String,
    line_map: HashMap<usize, LineTarget>,
    checked_node_count: usize,
    input_truncated: bool,
    skipped: VoiceSkippedCounts,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawKitVoiceOutput {
    ok: bool,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    word_count: Option<usize>,
    #[serde(default)]
    fails: Vec<RawKitVoiceIssue>,
    #[serde(default)]
    warnings: Vec<RawKitVoiceIssue>,
    #[serde(default)]
    policy_version: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawKitVoiceIssue {
    #[serde(default)]
    rule: String,
    #[serde(rename = "match", default)]
    match_text: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    severity: String,
    #[serde(default)]
    lines: Vec<usize>,
}

#[derive(Debug, PartialEq, Eq)]
enum CliResolution {
    Available(PathBuf),
    Unavailable(String),
}

/// Runs the offline trusted Kit Voice check for a scene using process environment and default limits.
#[cfg(not(test))]
pub(crate) fn check_scene(
    scene: &Scene,
    pack: &StylePack,
    scope: VoiceScope,
    baseline: Option<&BaselineCopy>,
    skip_drafts: bool,
) -> VoiceCheckReport {
    check_scene_with(
        scene,
        pack,
        scope,
        baseline,
        skip_drafts,
        &VoiceEnv::from_process(),
        VoiceLimits::default(),
    )
}

/// Runs the offline trusted Kit Voice check with explicit environment and limits (used by tests).
pub(crate) fn check_scene_with(
    scene: &Scene,
    pack: &StylePack,
    scope: VoiceScope,
    baseline: Option<&BaselineCopy>,
    skip_drafts: bool,
    env: &VoiceEnv,
    limits: VoiceLimits,
) -> VoiceCheckReport {
    let extracted = extract_copy(scene, pack, baseline, skip_drafts, limits);
    if extracted.checked_node_count == 0 || extracted.stdin_text.trim().is_empty() {
        return VoiceCheckReport {
            status: VoiceCheckStatus::NoRelevantCopy,
            verified: false,
            blocking: false,
            scope,
            policy_version: None,
            mode: None,
            word_count: None,
            checked_node_count: 0,
            fail_count: 0,
            warning_count: 0,
            fails: Vec::new(),
            warnings: Vec::new(),
            truncated_fail_count: 0,
            truncated_warning_count: 0,
            input_truncated: false,
            skipped: extracted.skipped,
            reason: Some(match scope {
                VoiceScope::ChangedCopy | VoiceScope::BranchDelta => {
                    "No newly added or modified user-facing prose to voice-check.".to_owned()
                }
                VoiceScope::Scene | VoiceScope::Selection => {
                    "No eligible user-facing prose to voice-check.".to_owned()
                }
            }),
        };
    }

    let cli_path = match resolve_trusted_cli(env) {
        CliResolution::Available(p) => p,
        CliResolution::Unavailable(reason) => {
            return VoiceCheckReport {
                status: VoiceCheckStatus::Unavailable,
                verified: false,
                blocking: false,
                scope,
                policy_version: None,
                mode: None,
                word_count: None,
                checked_node_count: extracted.checked_node_count,
                fail_count: 0,
                warning_count: 0,
                fails: Vec::new(),
                warnings: Vec::new(),
                truncated_fail_count: 0,
                truncated_warning_count: 0,
                input_truncated: extracted.input_truncated,
                skipped: extracted.skipped,
                reason: Some(reason),
            };
        }
    };

    run_trusted_cli(&cli_path, &extracted, scope, limits)
}

fn resolve_trusted_cli(env: &VoiceEnv) -> CliResolution {
    if let Some(raw) = env.explicit_cli.as_ref() {
        let s = raw.to_string_lossy();
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            let lower = trimmed.to_ascii_lowercase();
            if matches!(lower.as_str(), "off" | "none" | "disabled" | "false" | "0") {
                return CliResolution::Unavailable(
                    "Trusted local voice CLI disabled via operator environment; external voice policy remains unverified.".to_owned(),
                );
            }
            let path = PathBuf::from(trimmed);
            if !path.is_absolute() {
                return CliResolution::Unavailable(
                    "Configured ATOMIC_VOICE_CLI must be an absolute executable path; ignoring non-absolute path.".to_owned(),
                );
            }
            return match validate_trusted_executable(&path, None) {
                Ok(()) => CliResolution::Available(path),
                Err(msg) => CliResolution::Unavailable(format!(
                    "Configured ATOMIC_VOICE_CLI is unavailable ({msg}); external voice policy remains unverified."
                )),
            };
        }
    }

    if let Some(home) = env.home_dir.as_ref().filter(|p| p.is_absolute()) {
        let local_bin = home.join(".local").join("bin");
        for name in ["kit-work", "kit"] {
            let candidate = local_bin.join(name);
            if candidate.exists() && validate_trusted_executable(&candidate, Some(home)).is_ok() {
                return CliResolution::Available(candidate);
            }
        }
    }

    CliResolution::Unavailable(
        "No trusted local voice CLI found (~/.local/bin/kit-work, ~/.local/bin/kit, or operator ATOMIC_VOICE_CLI); external voice policy remains unverified.".to_owned(),
    )
}

fn validate_trusted_executable(path: &Path, expected_owner_home: Option<&Path>) -> Result<(), &'static str> {
    let meta = std::fs::metadata(path).map_err(|_| "executable not found or unreadable")?;
    if !meta.is_file() {
        return Err("target is not a regular file");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mode = meta.mode();
        if (mode & 0o111) == 0 {
            return Err("target is not executable");
        }
        if (mode & 0o002) != 0 {
            return Err("target is world-writable");
        }
        if let Ok(sym) = std::fs::symlink_metadata(path) {
            if (sym.mode() & 0o002) != 0 {
                return Err("symlink entry is world-writable");
            }
            if let Some(home) = expected_owner_home
                && let Ok(home_meta) = std::fs::metadata(home)
                && sym.uid() != home_meta.uid()
            {
                return Err("entry is not owned by the current user");
            }
        }
        if let Some(parent) = path.parent()
            && let Ok(pmeta) = std::fs::metadata(parent)
            && (pmeta.mode() & 0o002) != 0
        {
            return Err("parent directory is world-writable");
        }
    }
    let _ = expected_owner_home;
    Ok(())
}

fn neutral_working_dir() -> PathBuf {
    let tmp = std::env::temp_dir();
    if tmp.is_dir() {
        return tmp;
    }
    #[cfg(unix)]
    {
        PathBuf::from("/")
    }
    #[cfg(not(unix))]
    {
        tmp
    }
}

#[cfg(unix)]
fn terminate_process_group(child: &mut std::process::Child) {
    unsafe extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    let pid = child.id() as i32;
    if pid > 0 {
        // Child was spawned with process_group(0), so -pid targets the child and any grandchildren.
        unsafe {
            let _ = kill(-pid, 9);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(not(unix))]
fn terminate_process_group(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn run_trusted_cli(
    cli_path: &Path,
    extracted: &ExtractedCopy,
    scope: VoiceScope,
    limits: VoiceLimits,
) -> VoiceCheckReport {
    let mut cmd = Command::new(cli_path);
    cmd.args(["voice", "check", "--mode", "longform", "--json", "-"])
        .current_dir(neutral_working_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            let status = if err.kind() == std::io::ErrorKind::NotFound
                || err.kind() == std::io::ErrorKind::PermissionDenied
            {
                VoiceCheckStatus::Unavailable
            } else {
                VoiceCheckStatus::Malformed
            };
            return VoiceCheckReport {
                status,
                verified: false,
                blocking: false,
                scope,
                policy_version: None,
                mode: None,
                word_count: None,
                checked_node_count: extracted.checked_node_count,
                fail_count: 0,
                warning_count: 0,
                fails: Vec::new(),
                warnings: Vec::new(),
                truncated_fail_count: 0,
                truncated_warning_count: 0,
                input_truncated: extracted.input_truncated,
                skipped: extracted.skipped.clone(),
                reason: Some(format!("Failed to launch trusted voice CLI ({}).", err.kind())),
            };
        }
    };

    let input_bytes = extracted.stdin_text.as_bytes().to_vec();
    let stdin_handle = child.stdin.take().map(|mut stdin| {
        std::thread::spawn(move || {
            let _ = stdin.write_all(&input_bytes);
            let _ = stdin.flush();
        })
    });

    let max_out = limits.max_stdout_bytes;
    let stdout_handle = child.stdout.take().map(|stdout| {
        std::thread::spawn(move || read_bounded(stdout, max_out))
    });

    let max_err = limits.max_stderr_bytes;
    let stderr_handle = child.stderr.take().map(|stderr| {
        std::thread::spawn(move || read_bounded(stderr, max_err))
    });

    let deadline = Instant::now() + limits.timeout;
    let exit_status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= deadline {
                    terminate_process_group(&mut child);
                    break None;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(_) => {
                terminate_process_group(&mut child);
                break None;
            }
        }
    };

    if let Some(h) = stdin_handle {
        let _ = h.join();
    }
    let (stdout_bytes, stdout_overflow) = stdout_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();
    let (_stderr_bytes, _stderr_overflow) = stderr_handle
        .and_then(|h| h.join().ok())
        .unwrap_or_default();

    let Some(status) = exit_status else {
        return VoiceCheckReport {
            status: VoiceCheckStatus::TimedOut,
            verified: false,
            blocking: false,
            scope,
            policy_version: None,
            mode: None,
            word_count: None,
            checked_node_count: extracted.checked_node_count,
            fail_count: 0,
            warning_count: 0,
            fails: Vec::new(),
            warnings: Vec::new(),
            truncated_fail_count: 0,
            truncated_warning_count: 0,
            input_truncated: extracted.input_truncated,
            skipped: extracted.skipped.clone(),
            reason: Some(format!(
                "Trusted voice CLI timed out after {} ms; external voice policy remains unverified.",
                limits.timeout.as_millis()
            )),
        };
    };

    if stdout_overflow {
        return VoiceCheckReport {
            status: VoiceCheckStatus::Malformed,
            verified: false,
            blocking: false,
            scope,
            policy_version: None,
            mode: None,
            word_count: None,
            checked_node_count: extracted.checked_node_count,
            fail_count: 0,
            warning_count: 0,
            fails: Vec::new(),
            warnings: Vec::new(),
            truncated_fail_count: 0,
            truncated_warning_count: 0,
            input_truncated: extracted.input_truncated,
            skipped: extracted.skipped.clone(),
            reason: Some(
                "Trusted voice CLI stdout exceeded size cap; external voice policy remains unverified.".to_owned(),
            ),
        };
    }

    let stdout_str = match std::str::from_utf8(&stdout_bytes) {
        Ok(s) => s.trim(),
        Err(_) => {
            return malformed_report(
                extracted,
                scope,
                "Trusted voice CLI emitted non-UTF-8 output; external voice policy remains unverified.".to_owned(),
            );
        }
    };

    if stdout_str.is_empty() {
        let code_note = status
            .code()
            .map(|c| format!(" (exit code {c})"))
            .unwrap_or_default();
        return malformed_report(
            extracted,
            scope,
            format!(
                "Trusted voice CLI produced empty output{code_note}; external voice policy remains unverified."
            ),
        );
    }

    // Normal policy failure returns nonzero exit code WITH valid JSON on stdout.
    let parsed: RawKitVoiceOutput = match serde_json::from_str(stdout_str) {
        Ok(p) => p,
        Err(_) => {
            let code_note = status
                .code()
                .map(|c| format!(" (exit code {c})"))
                .unwrap_or_default();
            return malformed_report(
                extracted,
                scope,
                format!(
                    "Trusted voice CLI returned malformed JSON{code_note}; external voice policy remains unverified."
                ),
            );
        }
    };

    let all_fails: Vec<VoiceIssue> = parsed
        .fails
        .into_iter()
        .map(|raw| map_issue(raw, "fail", &extracted.line_map))
        .collect();
    let all_warnings: Vec<VoiceIssue> = parsed
        .warnings
        .into_iter()
        .map(|raw| map_issue(raw, "warn", &extracted.line_map))
        .collect();

    let fail_count = all_fails.len();
    let warning_count = all_warnings.len();
    let truncated_fail_count = fail_count.saturating_sub(MAX_REPORTED_ISSUES);
    let truncated_warning_count = warning_count.saturating_sub(MAX_REPORTED_ISSUES);
    let fails: Vec<VoiceIssue> = all_fails.into_iter().take(MAX_REPORTED_ISSUES).collect();
    let warnings: Vec<VoiceIssue> = all_warnings.into_iter().take(MAX_REPORTED_ISSUES).collect();

    let (check_status, verified, blocking, reason) = if !parsed.ok || fail_count > 0 {
        (
            VoiceCheckStatus::PolicyFailure,
            false,
            true,
            if fail_count == 0 {
                Some("Trusted voice CLI reported ok:false without structured fail items.".to_owned())
            } else {
                None
            },
        )
    } else if extracted.input_truncated {
        (
            VoiceCheckStatus::Partial,
            false,
            false,
            Some("Extracted copy exceeded input cap and was truncated; external voice policy remains unverified.".to_owned()),
        )
    } else if warning_count > 0 {
        (VoiceCheckStatus::WarningsOnly, true, false, None)
    } else {
        (VoiceCheckStatus::Passed, true, false, None)
    };

    VoiceCheckReport {
        status: check_status,
        verified,
        blocking,
        scope,
        policy_version: parsed
            .policy_version
            .map(|v| sanitize_short_token(&v, 32))
            .filter(|v| !v.is_empty()),
        mode: parsed
            .mode
            .map(|m| sanitize_short_token(&m, 32))
            .filter(|m| !m.is_empty()),
        word_count: parsed.word_count,
        checked_node_count: extracted.checked_node_count,
        fail_count,
        warning_count,
        fails,
        warnings,
        truncated_fail_count,
        truncated_warning_count,
        input_truncated: extracted.input_truncated,
        skipped: extracted.skipped.clone(),
        reason,
    }
}

fn malformed_report(
    extracted: &ExtractedCopy,
    scope: VoiceScope,
    reason: String,
) -> VoiceCheckReport {
    VoiceCheckReport {
        status: VoiceCheckStatus::Malformed,
        verified: false,
        blocking: false,
        scope,
        policy_version: None,
        mode: None,
        word_count: None,
        checked_node_count: extracted.checked_node_count,
        fail_count: 0,
        warning_count: 0,
        fails: Vec::new(),
        warnings: Vec::new(),
        truncated_fail_count: 0,
        truncated_warning_count: 0,
        input_truncated: extracted.input_truncated,
        skipped: extracted.skipped.clone(),
        reason: Some(reason),
    }
}

fn read_bounded<R: Read>(mut reader: R, cap: usize) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut overflow = false;
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if buf.len() + n > cap {
                    let take = cap.saturating_sub(buf.len());
                    buf.extend_from_slice(&chunk[..take]);
                    overflow = true;
                    // Drain remaining bytes without storing so child does not block on pipe.
                    let mut drain = [0u8; 4096];
                    while matches!(reader.read(&mut drain), Ok(m) if m > 0) {}
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(_) => break,
        }
    }
    (buf, overflow)
}

fn map_issue(
    raw: RawKitVoiceIssue,
    default_severity: &str,
    line_map: &HashMap<usize, LineTarget>,
) -> VoiceIssue {
    let mut node_ids: Vec<String> = Vec::new();
    let mut labels: Vec<String> = Vec::new();
    let mut seen_nodes: HashSet<String> = HashSet::new();
    let mut seen_labels: HashSet<String> = HashSet::new();
    let mut lines_dedup: BTreeSet<usize> = BTreeSet::new();
    for line in raw.lines {
        lines_dedup.insert(line);
        if let Some(target) = line_map.get(&line) {
            if seen_nodes.insert(target.node_id.clone()) {
                node_ids.push(target.node_id.clone());
            }
            if seen_labels.insert(target.label.clone()) {
                labels.push(target.label.clone());
            }
        }
    }

    let severity = if raw.severity.trim().is_empty() {
        default_severity.to_owned()
    } else {
        sanitize_short_token(&raw.severity, 16)
    };
    let rule = if raw.rule.trim().is_empty() {
        "voice_policy".to_owned()
    } else {
        sanitize_short_token(&raw.rule, 64)
    };
    let reason = sanitize_reason(&raw.reason);
    let match_preview = redact_sensitive_match(&raw.match_text);

    VoiceIssue {
        rule,
        severity,
        reason,
        match_preview,
        lines: lines_dedup.into_iter().collect(),
        node_ids,
        labels,
    }
}

fn sanitize_short_token(s: &str, max_chars: usize) -> String {
    s.trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(max_chars)
        .collect()
}

fn sanitize_reason(raw: &str) -> String {
    let compact: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if compact.is_empty() {
        return "Voice policy violation".to_owned();
    }
    if looks_sensitive(&compact) {
        return "Voice policy violation (details redacted)".to_owned();
    }
    truncate_chars(&compact, 220)
}

/// Never emit raw secrets, credentials, tokens, emails, or personal filesystem paths in reports.
pub(crate) fn redact_sensitive_match(raw: &str) -> Option<String> {
    let compact: String = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if compact.is_empty() {
        return None;
    }
    if looks_sensitive(&compact) {
        return Some("[redacted]".to_owned());
    }
    Some(truncate_chars(&compact, 60))
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in s.chars().enumerate() {
        if idx >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

fn looks_sensitive(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    const SENSITIVE_MARKERS: &[&str] = &[
        "sk-",
        "pk_live_",
        "pk_test_",
        "rk_live_",
        "ghp_",
        "gho_",
        "ghu_",
        "github_pat_",
        "aiza",
        "xoxb-",
        "xoxp-",
        "bearer ",
        "authorization:",
        "api_key",
        "apikey",
        "access_token",
        "refresh_token",
        "secret_key",
        "private_key",
        "password=",
        "passwd=",
        "token=",
        "-----begin ",
        "/users/",
        "/home/",
        "c:\\users\\",
    ];
    if SENSITIVE_MARKERS.iter().any(|m| lower.contains(m)) {
        return true;
    }
    // Email-like token (`local@domain.tld`).
    for tok in s.split_whitespace() {
        let cleaned = tok.trim_matches(|c: char| matches!(c, ',' | '.' | ';' | ':' | '"' | '\'' | '(' | ')' | '<' | '>'));
        if let Some((local, domain)) = cleaned.split_once('@')
            && !local.is_empty()
            && domain.contains('.')
            && !domain.starts_with('.')
            && !domain.ends_with('.')
        {
            return true;
        }
        // Long opaque credential-like token (mixed digits + letters, >= 20 chars, no spaces).
        if cleaned.len() >= 20
            && cleaned
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '+' | '/' | '='))
            && cleaned.chars().any(|c| c.is_ascii_digit())
            && cleaned.chars().any(|c| c.is_ascii_alphabetic())
        {
            return true;
        }
    }
    false
}

#[derive(Clone, Copy)]
enum SkipReason {
    HiddenOrDraft,
    Pinned,
    DeclaredBreak,
    MoodboardOrNote,
    CodeOrTechnical,
    NonProse,
}

fn extract_copy(
    scene: &Scene,
    pack: &StylePack,
    baseline: Option<&BaselineCopy>,
    skip_drafts: bool,
    limits: VoiceLimits,
) -> ExtractedCopy {
    let mut stdin_text = String::new();
    let mut line_map: HashMap<usize, LineTarget> = HashMap::new();
    let mut skipped = VoiceSkippedCounts::default();
    let mut checked_node_count = 0usize;
    let mut input_truncated = false;
    let mut current_line = 0usize;

    for &id in &scene.order {
        let Some(node) = scene.nodes.get(id) else {
            continue;
        };
        let Some(txt) = &node.text else {
            continue;
        };

        if let Some(reason) = classify_node_skip(scene, id, node, txt, pack, skip_drafts) {
            match reason {
                SkipReason::HiddenOrDraft => skipped.hidden_or_draft += 1,
                SkipReason::Pinned => skipped.pinned += 1,
                SkipReason::DeclaredBreak => skipped.declared_break += 1,
                SkipReason::MoodboardOrNote => skipped.moodboard_or_note += 1,
                SkipReason::CodeOrTechnical => skipped.code_or_technical += 1,
                SkipReason::NonProse => skipped.non_prose += 1,
            }
            continue;
        }

        if let Some(base) = baseline
            && base.matches_unchanged(id, node, &txt.content)
        {
            skipped.baseline_unchanged += 1;
            continue;
        }

        let prose_lines = extract_prose_lines(&txt.content);
        if prose_lines.is_empty() {
            skipped.code_or_technical += 1;
            continue;
        }

        let mut node_added_any = false;
        let node_id = node_id_str(id);
        let label = node.label().to_owned();

        for (idx, line) in prose_lines.iter().enumerate() {
            let needs_blank_sep = idx == 0 && !stdin_text.is_empty();
            let extra_bytes = line.len() + 1 + usize::from(needs_blank_sep);
            let extra_lines = 1 + usize::from(needs_blank_sep);
            if stdin_text.len() + extra_bytes > limits.max_input_bytes
                || current_line + extra_lines > limits.max_input_lines
            {
                input_truncated = true;
                break;
            }
            if needs_blank_sep {
                stdin_text.push('\n');
                current_line += 1;
            }
            stdin_text.push_str(line);
            stdin_text.push('\n');
            current_line += 1;
            line_map.insert(
                current_line,
                LineTarget {
                    node_id: node_id.clone(),
                    label: label.clone(),
                },
            );
            node_added_any = true;
        }

        if node_added_any {
            checked_node_count += 1;
        }
        if input_truncated {
            break;
        }
    }

    ExtractedCopy {
        stdin_text,
        line_map,
        checked_node_count,
        input_truncated,
        skipped,
    }
}

fn classify_node_skip(
    scene: &Scene,
    id: Id,
    node: &Node,
    txt: &crate::lettering::Text,
    pack: &StylePack,
    skip_drafts: bool,
) -> Option<SkipReason> {
    if node.hidden || node_is_explore(scene, id) {
        return Some(SkipReason::HiddenOrDraft);
    }
    if skip_drafts && node_is_draft(scene, id) {
        return Some(SkipReason::HiddenOrDraft);
    }
    if node_has_pinned_copy(scene, id) {
        return Some(SkipReason::Pinned);
    }
    if lint::effective_declared_break(scene, id).is_some() {
        return Some(SkipReason::DeclaredBreak);
    }
    let owner_frame = owning_frame(scene, id).and_then(|fid| scene.nodes.get(fid));
    if owner_frame.is_some_and(is_moodboard_or_reference_frame)
        || is_moodboard_or_note_label(node.label())
    {
        return Some(SkipReason::MoodboardOrNote);
    }
    let trimmed = txt.content.trim();
    if trimmed.is_empty() {
        return Some(SkipReason::NonProse);
    }
    let in_technical_doc = owner_frame.is_some_and(is_technical_doc_frame);
    if is_code_sample(node, txt, pack, in_technical_doc) {
        return Some(SkipReason::CodeOrTechnical);
    }
    if is_non_prose_string(trimmed) {
        return Some(SkipReason::NonProse);
    }
    None
}

fn node_is_explore(scene: &Scene, id: Id) -> bool {
    let mut cur = Some(id);
    let mut hops = 0usize;
    while let Some(cid) = cur {
        if hops > 32 {
            break;
        }
        hops += 1;
        let Some(n) = scene.nodes.get(cid) else {
            break;
        };
        if n.explore {
            return true;
        }
        cur = n.parent;
    }
    false
}

fn node_is_draft(scene: &Scene, id: Id) -> bool {
    let mut cur = Some(id);
    let mut hops = 0usize;
    while let Some(cid) = cur {
        if hops > 32 {
            break;
        }
        hops += 1;
        if lint::frame_draft_kind(scene, cid).is_some() {
            return true;
        }
        cur = scene.nodes.get(cid).and_then(|n| n.parent);
    }
    false
}

fn node_has_pinned_copy(scene: &Scene, id: Id) -> bool {
    let mut cur = Some(id);
    let mut hops = 0usize;
    while let Some(cid) = cur {
        if hops > 32 {
            break;
        }
        hops += 1;
        let Some(n) = scene.nodes.get(cid) else {
            break;
        };
        if n.taste_pins.node
            || n.taste_pins
                .props
                .iter()
                .any(|p| matches!(p.as_str(), "text" | "text.content" | "copy" | "content"))
        {
            return true;
        }
        cur = n.parent;
    }
    false
}

fn is_moodboard_or_reference_frame(node: &Node) -> bool {
    if !node.is_frame() {
        return false;
    }
    let lower = node.label().trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.split(|c: char| !c.is_alphanumeric()).any(|tok| {
        matches!(
            tok,
            "moodboard" | "references" | "reference" | "swatches" | "swatch" | "specimen" | "wireframe" | "notes"
        )
    }) || lower.contains("mood board")
        || lower.contains("type specimen")
        || lower.contains("color palette")
        || lower.contains("colour palette")
        || lower.contains("icon sheet")
}

fn is_moodboard_or_note_label(label: &str) -> bool {
    let lower = label.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.split(|c: char| !c.is_alphanumeric()).any(|tok| {
        matches!(tok, "moodboard" | "annotation" | "sticky" | "stickynote")
    }) || lower.contains("moodboard note")
        || lower.contains("mood board")
        || lower.contains("sticky note")
        || lower.starts_with("note:")
}

fn is_technical_doc_frame(node: &Node) -> bool {
    if !node.is_frame() {
        return false;
    }
    let lower = node.label().trim().to_ascii_lowercase();
    if lower.is_empty() {
        return false;
    }
    lower.split(|c: char| !c.is_alphanumeric()).any(|tok| {
        matches!(
            tok,
            "docs" | "documentation" | "api" | "cli" | "schema" | "changelog" | "rfc" | "sdk"
        )
    }) || lower.contains("technical spec")
        || lower.contains("tech spec")
        || lower.contains("release notes")
        || lower.contains("architecture")
}

fn is_code_sample(
    node: &Node,
    txt: &crate::lettering::Text,
    pack: &StylePack,
    in_technical_doc: bool,
) -> bool {
    let role_lower = txt.role.trim().to_ascii_lowercase();
    if matches!(role_lower.as_str(), "code" | "mono" | "monospace" | "terminal") {
        return true;
    }

    let label_lower = node.label().trim().to_ascii_lowercase();
    let label_is_code = label_lower
        .split(|c: char| !c.is_alphanumeric())
        .any(|tok| matches!(tok, "code" | "snippet" | "terminal" | "console" | "cli" | "json" | "sql"));

    let font_is_mono = txt
        .family
        .as_deref()
        .or_else(|| pack.typography.role(&txt.role).map(|r| r.family.as_str()))
        .is_some_and(|fam| {
            let fl = fam.to_ascii_lowercase();
            fl.contains("mono")
                || fl.contains("code")
                || fl.contains("menlo")
                || fl.contains("consolas")
                || fl.contains("courier")
        });

    let trimmed = txt.content.trim();
    if trimmed.starts_with("```") && trimmed.ends_with("```") {
        return true;
    }
    if (label_is_code || font_is_mono || in_technical_doc) && looks_like_code_line(trimmed) {
        return true;
    }
    if looks_like_pure_command_or_json(trimmed) {
        return true;
    }
    false
}

fn looks_like_pure_command_or_json(trimmed: &str) -> bool {
    if (trimmed.starts_with('{') && trimmed.ends_with('}'))
        || (trimmed.starts_with('[') && trimmed.ends_with(']'))
    {
        return true;
    }
    if trimmed.starts_with("$ ")
        || trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("SELECT ")
        || trimmed.starts_with("fn ")
        || trimmed.starts_with("pub fn ")
        || trimmed.starts_with("const ")
        || trimmed.starts_with("let ")
        || trimmed.starts_with("import ")
        || trimmed.starts_with("export ")
        || trimmed.starts_with("curl ")
        || trimmed.starts_with("git ")
        || trimmed.starts_with("cargo ")
        || trimmed.starts_with("npm ")
        || trimmed.starts_with("npx ")
    {
        return true;
    }
    false
}

fn looks_like_code_line(trimmed: &str) -> bool {
    if looks_like_pure_command_or_json(trimmed) {
        return true;
    }
    trimmed.contains("=>")
        || trimmed.contains("::")
        || trimmed.contains("();")
        || trimmed.starts_with("//")
        || trimmed.starts_with("/*")
        || (trimmed.contains("--") && !trimmed.contains(" — ") && trimmed.split_whitespace().any(|w| w.starts_with("--") && w.len() > 2))
}

fn is_non_prose_string(trimmed: &str) -> bool {
    // Pure numbers, metrics, currency, percentages, timestamps, version numbers.
    let alpha_words = trimmed
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() >= 2)
        .count();
    if alpha_words == 0 {
        return true;
    }
    // Single-token identifier/path/version (no spaces, contains punctuation like `_`, `/`, `.`, `:`).
    if !trimmed.contains(char::is_whitespace)
        && (trimmed.contains('/')
            || trimmed.contains('\\')
            || trimmed.contains('_')
            || trimmed.starts_with('#')
            || (trimmed.starts_with('v')
                && trimmed[1..].chars().all(|c| c.is_ascii_digit() || c == '.')))
    {
        return true;
    }
    false
}

/// Extracts non-empty prose lines from a text node, stripping fenced code blocks and raw CLI lines.
fn extract_prose_lines(content: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_fence = false;
    for raw_line in content.lines() {
        let line = raw_line.trim_end_matches('\r').trim();
        if line.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || line.is_empty() {
            continue;
        }
        if looks_like_pure_command_or_json(line) {
            continue;
        }
        out.push(line.to_owned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Node, Scene};
    use std::fs;

    fn add_text(scene: &mut Scene, label: &str, content: &str, role: &str, parent: Option<Id>) -> Id {
        let mut n = Node::new("Text", 10.0, 10.0);
        n.frame_title = Some(label.to_owned());
        n.text = Some(crate::lettering::Text {
            content: content.to_owned(),
            role: role.to_owned(),
            family: None,
            overrides: None,
        });
        n.parent = parent;
        let id = scene.nodes.insert(n);
        scene.order.push(id);
        id
    }

    fn add_frame(scene: &mut Scene, label: &str) -> Id {
        let mut n = Node::new("Frame", 0.0, 0.0);
        n.frame_title = Some(label.to_owned());
        let id = scene.nodes.insert(n);
        scene.order.push(id);
        id
    }

    #[cfg(unix)]
    fn write_fake_cli(dir: &Path, name: &str, script_body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(dir).unwrap();
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{script_body}\n")).unwrap();
        let mut perms = fs::metadata(&path).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&path, perms).unwrap();
        path
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atomic-voice-test-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn redacts_sensitive_matches_and_keeps_safe_snippets() {
        assert_eq!(
            redact_sensitive_match("sk-1234567890abcdef1234567890").as_deref(),
            Some("[redacted]")
        );
        assert_eq!(
            redact_sensitive_match("contact alice@example.com today").as_deref(),
            Some("[redacted]")
        );
        assert_eq!(
            redact_sensitive_match("/Users/someone/private/key.pem").as_deref(),
            Some("[redacted]")
        );
        assert_eq!(
            redact_sensitive_match("Bearer eyJhbGciOiJIUzI1NiJ9").as_deref(),
            Some("[redacted]")
        );
        assert_eq!(
            redact_sensitive_match("revolutionary game-changer").as_deref(),
            Some("revolutionary game-changer")
        );
    }

    #[test]
    fn excludes_code_pinned_moodboard_and_declared_break_copy() {
        let mut scene = Scene::default();
        let pack = crate::pack::editorial_warm();

        let main_frame = add_frame(&mut scene, "Hero");
        let mood_frame = add_frame(&mut scene, "Moodboard Notes");

        let _eligible = add_text(
            &mut scene,
            "Headline",
            "Direct concrete product copy for editors.",
            "headline",
            Some(main_frame),
        );
        let _code = add_text(
            &mut scene,
            "Code Snippet",
            "cargo test --release",
            "code",
            Some(main_frame),
        );
        let _cli_line = add_text(
            &mut scene,
            "CLI",
            "$ curl https://example.com/api",
            "body",
            Some(main_frame),
        );
        let pinned_id = add_text(
            &mut scene,
            "Pinned Quote",
            "It's not just a tool, it's a revolutionary game-changer.",
            "body",
            Some(main_frame),
        );
        scene.nodes[pinned_id].taste_pins.props.push("text".into());

        let break_id = add_text(
            &mut scene,
            "Intentional Break",
            "Revolutionary seamless hype kept intentionally.",
            "body",
            Some(main_frame),
        );
        scene.nodes[break_id].declared_break = Some("Intentional parody quote".into());

        let _mood_note = add_text(
            &mut scene,
            "Ref Note",
            "It's not just a moodboard, it's seamless inspiration.",
            "body",
            Some(mood_frame),
        );

        let _metric = add_text(&mut scene, "Stat", "99.4%", "body", Some(main_frame));

        let extracted = extract_copy(&scene, &pack, None, false, VoiceLimits::default());
        assert_eq!(extracted.checked_node_count, 1);
        assert_eq!(
            extracted.stdin_text.trim(),
            "Direct concrete product copy for editors."
        );
        assert_eq!(extracted.skipped.pinned, 1);
        assert_eq!(extracted.skipped.declared_break, 1);
        assert_eq!(extracted.skipped.moodboard_or_note, 1);
        assert_eq!(extracted.skipped.code_or_technical, 2);
        assert_eq!(extracted.skipped.non_prose, 1);
    }

    #[test]
    fn baseline_skips_unchanged_copy_and_checks_only_new_or_modified() {
        let mut base = Scene::default();
        let pack = crate::pack::editorial_warm();
        let frame = add_frame(&mut base, "Card");
        let t1 = add_text(&mut base, "Old Copy", "Existing untouched copy.", "body", Some(frame));
        let t2 = add_text(&mut base, "Edited Copy", "Original subhead.", "body", Some(frame));

        let mut cand = base.clone();
        cand.nodes[t2].text.as_mut().unwrap().content = "Updated concrete subhead.".into();
        let _t3 = add_text(&mut cand, "New Copy", "Brand new paragraph.", "body", Some(frame));

        let baseline = BaselineCopy::from_scene_ids(&base, &pack, false);
        let extracted = extract_copy(&cand, &pack, Some(&baseline), false, VoiceLimits::default());
        assert_eq!(extracted.checked_node_count, 2);
        assert_eq!(extracted.skipped.baseline_unchanged, 1);
        assert!(!extracted.stdin_text.contains("Existing untouched copy."));
        assert!(extracted.stdin_text.contains("Updated concrete subhead."));
        assert!(extracted.stdin_text.contains("Brand new paragraph."));
        let _ = t1;
    }

    #[test]
    fn missing_cli_in_isolated_home_reports_unavailable_without_blocking() {
        let dir = temp_dir("missing");
        let mut scene = Scene::default();
        let pack = crate::pack::editorial_warm();
        let frame = add_frame(&mut scene, "Hero");
        add_text(&mut scene, "Title", "Direct copy for testing.", "headline", Some(frame));

        let env = VoiceEnv {
            explicit_cli: None,
            home_dir: Some(dir.clone()),
        };
        let rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &env,
            VoiceLimits::default(),
        );
        assert_eq!(rep.status, VoiceCheckStatus::Unavailable);
        assert!(!rep.verified);
        assert!(!rep.blocking);
        assert!(rep.reason.is_some());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn rejects_non_absolute_explicit_cli_env() {
        let dir = temp_dir("rel");
        let env = VoiceEnv {
            explicit_cli: Some(OsString::from("kit")),
            home_dir: Some(dir.clone()),
        };
        match resolve_trusted_cli(&env) {
            CliResolution::Unavailable(msg) => assert!(msg.contains("absolute"), "{msg}"),
            other => panic!("expected Unavailable, got {other:?}"),
        }
        let _ = fs::remove_dir_all(dir);
    }

    #[cfg(unix)]
    #[test]
    fn fake_cli_covers_pass_warn_fail_malformed_timeout_and_output_cap() {
        let dir = temp_dir("matrix");
        let local_bin = dir.join(".local").join("bin");

        let mut scene = Scene::default();
        let pack = crate::pack::editorial_warm();
        let frame = add_frame(&mut scene, "Hero");
        let h_id = add_text(&mut scene, "Hero Headline", "First clean line.", "headline", Some(frame));
        let b_id = add_text(&mut scene, "Hero Body", "Second line with issue.", "body", Some(frame));

        // 1. Positive (passed) via ~/.local/bin/kit-work
        let _kit = write_fake_cli(
            &local_bin,
            "kit-work",
            r#"cat >/dev/null
printf '{"ok":true,"mode":"longform","wordCount":7,"fails":[],"warnings":[],"policyVersion":"1.6.1","structure":"markdown","scope":"document"}\n'"#,
        );
        let home_env = VoiceEnv {
            explicit_cli: None,
            home_dir: Some(dir.clone()),
        };
        let passed = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &home_env,
            VoiceLimits::default(),
        );
        assert_eq!(passed.status, VoiceCheckStatus::Passed);
        assert!(passed.verified);
        assert!(!passed.blocking);
        assert_eq!(passed.policy_version.as_deref(), Some("1.6.1"));

        // 2. Warnings only
        let warn_cli = write_fake_cli(
            &dir,
            "cli-warn",
            r#"cat >/dev/null
printf '{"ok":true,"mode":"longform","wordCount":7,"fails":[],"warnings":[{"rule":"tells:p29","match":"seamless","reason":"cliche (line 3)","severity":"warn","lines":[3]}],"policyVersion":"1.6.1"}\n'"#,
        );
        let warn_rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &VoiceEnv {
                explicit_cli: Some(warn_cli.into_os_string()),
                home_dir: Some(dir.clone()),
            },
            VoiceLimits::default(),
        );
        assert_eq!(warn_rep.status, VoiceCheckStatus::WarningsOnly);
        assert!(warn_rep.verified);
        assert!(!warn_rep.blocking);
        assert_eq!(warn_rep.warning_count, 1);
        assert_eq!(warn_rep.warnings[0].node_ids, vec![node_id_str(b_id)]);
        assert_eq!(warn_rep.warnings[0].labels, vec!["Hero Body"]);

        // 3. Policy failure with nonzero exit code + sensitive match redaction
        let fail_cli = write_fake_cli(
            &dir,
            "cli-fail",
            r#"cat >/dev/null
printf '{"ok":false,"mode":"longform","wordCount":7,"fails":[{"rule":"tells:p27","match":"sk-secret1234567890abcdef","reason":"hype claim (line 1)","severity":"fail","lines":[1]}],"warnings":[],"policyVersion":"1.6.1"}\n'
exit 1"#,
        );
        let fail_rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &VoiceEnv {
                explicit_cli: Some(fail_cli.into_os_string()),
                home_dir: Some(dir.clone()),
            },
            VoiceLimits::default(),
        );
        assert_eq!(fail_rep.status, VoiceCheckStatus::PolicyFailure);
        assert!(!fail_rep.verified);
        assert!(fail_rep.blocking);
        assert_eq!(fail_rep.fail_count, 1);
        assert_eq!(fail_rep.fails[0].node_ids, vec![node_id_str(h_id)]);
        assert_eq!(fail_rep.fails[0].match_preview.as_deref(), Some("[redacted]"));

        // 4. Malformed output
        let bad_cli = write_fake_cli(&dir, "cli-bad", "cat >/dev/null\necho 'not-json'\nexit 2");
        let bad_rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &VoiceEnv {
                explicit_cli: Some(bad_cli.into_os_string()),
                home_dir: Some(dir.clone()),
            },
            VoiceLimits::default(),
        );
        assert_eq!(bad_rep.status, VoiceCheckStatus::Malformed);
        assert!(!bad_rep.verified);
        assert!(!bad_rep.blocking);

        // 5. Timeout bound
        let slow_cli = write_fake_cli(&dir, "cli-slow", "sleep 2\necho '{}'");
        let mut fast_limits = VoiceLimits::default();
        fast_limits.timeout = Duration::from_millis(120);
        let timeout_rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &VoiceEnv {
                explicit_cli: Some(slow_cli.into_os_string()),
                home_dir: Some(dir.clone()),
            },
            fast_limits,
        );
        assert_eq!(timeout_rep.status, VoiceCheckStatus::TimedOut);
        assert!(!timeout_rep.verified);
        assert!(!timeout_rep.blocking);

        // 6. Output cap bound
        let loud_cli = write_fake_cli(
            &dir,
            "cli-loud",
            "cat >/dev/null\nhead -c 4096 /dev/zero | tr '\\0' 'a'",
        );
        let mut small_out = VoiceLimits::default();
        small_out.max_stdout_bytes = 256;
        let cap_rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &VoiceEnv {
                explicit_cli: Some(loud_cli.into_os_string()),
                home_dir: Some(dir.clone()),
            },
            small_out,
        );
        assert_eq!(cap_rep.status, VoiceCheckStatus::Malformed);
        assert!(!cap_rep.verified);
        assert!(!cap_rep.blocking);

        // 7. Runs outside untrusted project cwd (neutral working directory)
        let pwd_out = dir.join("observed-cwd.txt");
        let pwd_cli = write_fake_cli(
            &dir,
            "cli-pwd",
            &format!(
                "cat >/dev/null\npwd -P > '{}'\nprintf '{{\"ok\":true,\"mode\":\"longform\",\"wordCount\":7,\"fails\":[],\"warnings\":[],\"policyVersion\":\"1.6.1\"}}\\n'",
                pwd_out.display()
            ),
        );
        let pwd_rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &VoiceEnv {
                explicit_cli: Some(pwd_cli.into_os_string()),
                home_dir: Some(dir.clone()),
            },
            VoiceLimits::default(),
        );
        assert_eq!(pwd_rep.status, VoiceCheckStatus::Passed);
        let observed_cwd = fs::read_to_string(&pwd_out).unwrap();
        let expected_neutral = fs::canonicalize(neutral_working_dir()).unwrap_or_else(|_| neutral_working_dir());
        assert_eq!(
            Path::new(observed_cwd.trim()),
            expected_neutral.as_path(),
            "voice CLI must execute in neutral cwd, not inherited project cwd"
        );

        // 8. Timeout kills grandchild processes holding stdout/stderr pipes without hanging
        let child_leak_cli = write_fake_cli(
            &dir,
            "cli-grandchild",
            "sleep 30 &\nsleep 30",
        );
        let start = Instant::now();
        let gc_rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &VoiceEnv {
                explicit_cli: Some(child_leak_cli.into_os_string()),
                home_dir: Some(dir.clone()),
            },
            fast_limits,
        );
        assert_eq!(gc_rep.status, VoiceCheckStatus::TimedOut);
        assert!(!gc_rep.verified);
        assert!(!gc_rep.blocking);
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "process-group timeout kill must not hang on grandchild pipes (elapsed {:?})",
            start.elapsed()
        );

        // 9. Truncated input must NEVER return Passed / verified:true even when CLI returns ok:true
        let mut tiny_in = VoiceLimits::default();
        tiny_in.max_input_lines = 1;
        let partial_rep = check_scene_with(
            &scene,
            &pack,
            VoiceScope::Scene,
            None,
            false,
            &home_env,
            tiny_in,
        );
        assert!(partial_rep.input_truncated, "input should be marked truncated");
        assert_eq!(partial_rep.status, VoiceCheckStatus::Partial);
        assert!(!partial_rep.verified, "truncated input must never be marked verified");
        assert!(!partial_rep.blocking);
        assert!(partial_rep.reason.as_deref().is_some_and(|r| r.contains("truncated")));

        let _ = fs::remove_dir_all(dir);
    }
}
