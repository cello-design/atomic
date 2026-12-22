//! Ephemeral local project-scoped per-actor presence records for headless MCP agents.
//!
//! Layout under `<project_root>/.atomic-session/cursors/`:
//! - `a_<sanitized_prefix>_<fnv1a64>.json` — one small ephemeral JSON file per stable actor/run.
//!
//! Design invariants:
//! - Completely outside project content (`atomic.json`, `pages/*.json`, `style.json`), undo stack,
//!   exports, and Vault sync (`.atomic-session/` is marked with `.gitignore` + `CACHEDIR.TAG`).
//! - Independent of enabling Local Session (`crate::session::Session`) and preserves both
//!   `session::agent_cursor` and `.atomic-session/activity.json`.
//! - Strict privacy/hygiene: no raw prompts, filesystem paths, URLs, or private text are stored.
//! - Deterministic color assignment per actor key; strict project_id + page_id filtering + TTL.

use crate::pack::atomic_write;
use crate::scene::{Id, Scene};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const SESSION_DIR_NAME: &str = ".atomic-session";
pub(crate) const CURSORS_DIR_NAME: &str = "cursors";
pub(crate) const SCHEMA_VERSION: u32 = 1;

pub(crate) const DEFAULT_COMMIT_TTL_MS: u64 = 12_000;
pub(crate) const DEFAULT_HEARTBEAT_TTL_MS: u64 = 10_000;
pub(crate) const MIN_TTL_MS: u64 = 1_500;
pub(crate) const MAX_TTL_MS: u64 = 30_000;
const REAP_AFTER_EXPIRED_MS: u64 = 60_000;
const MAX_RECORD_BYTES: u64 = 16 * 1024;
const MAX_ACTIVE_ACTORS: usize = 16;
pub(crate) const MAX_TARGET_IDS: usize = 8;
const MAX_RECEIPTS: usize = 4;
pub(crate) const FRESH_MS: u64 = 1_000;

/// The on-disk after-image of a specific layer. IDs include the slot generation.
/// Keep private layer content out of the transient sidecar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Target {
    pub id: Id,
    pub bounds: [f64; 4],
    fingerprint: u64,
}

impl Target {
    pub fn capture(scene: &Scene, id: Id) -> Option<Self> {
        let node = scene.nodes.get(id)?;
        if node.hidden || node.opacity <= 0. {
            return None;
        }
        let mut rect = node.bounds();
        let mut parent = node.parent;
        for _ in 0..64 {
            let Some(pid) = parent else { break };
            let n = scene.nodes.get(pid)?;
            if n.hidden || n.opacity <= 0. {
                return None;
            }
            if n.clip_content {
                rect = rect.intersect(n.bounds());
                if rect.width() <= 0. || rect.height() <= 0. {
                    return None;
                }
            }
            parent = n.parent;
        }
        let bounds = [rect.x0, rect.y0, rect.x1, rect.y1];
        if parent.is_some() || !valid_bounds(bounds) || (rect.width() == 0. && rect.height() == 0.)
        {
            return None;
        }
        Some(Self {
            id,
            bounds,
            fingerprint: fnv1a_64(&serde_json::to_vec(node).ok()?),
        })
    }
}

/// A short rolling tail survives two commits or a commit + heartbeat between UI polls.
/// The hashes are the exact page + style bytes used by the existing save transaction.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Receipt {
    pub id: String,
    pub at_ms: u64,
    pub expires_ms: u64,
    pub before: Option<String>,
    pub after: String,
    pub targets: Vec<Target>,
}

const CACHEDIR_TAG_CONTENT: &str = "\
Signature: 8a477f597d28d172789f06886806bc55
# This file is a cache directory tag created by atomic.
# Ephemeral local agent presence files; safe to delete.
";

/// Curated high-contrast palette for concurrent agent pointers on dark/light canvases.
pub(crate) const CURSOR_PALETTE: [u32; 8] = [
    0x5eead4, // teal
    0xff8153, // coral orange
    0x818cf8, // indigo
    0xf472b6, // rose
    0xfbbf24, // amber
    0x60a5fa, // sky
    0xa78bfa, // violet
    0x4ade80, // emerald
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PresenceMode {
    MainCommit,
    BranchProposal,
    Working,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PresenceAction {
    Select,
    Draw,
    Type,
    Fill,
    Resize,
    Animate,
    Comment,
    Applied,
}

impl PresenceAction {
    pub(crate) fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "select" | "focus" | "inspect" => Some(Self::Select),
            "draw" | "create" | "shape" | "path" | "frame" => Some(Self::Draw),
            "type" | "text" | "copy" => Some(Self::Type),
            "fill" | "style" | "token" | "color" | "shader" => Some(Self::Fill),
            "resize" | "layout" | "move" | "align" => Some(Self::Resize),
            "animate" | "motion" => Some(Self::Animate),
            "comment" | "review" | "pin" => Some(Self::Comment),
            "applied" | "apply" | "accept" | "merge" | "commit" => Some(Self::Applied),
            _ => None,
        }
    }

    pub(crate) fn glyph(self) -> &'static str {
        match self {
            Self::Select => "◎",
            Self::Draw => "✎",
            Self::Type => "T",
            Self::Fill => "◈",
            Self::Resize => "⤢",
            Self::Animate => "▶",
            Self::Comment => "❖",
            Self::Applied => "✓",
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Select => "Select",
            Self::Draw => "Draw",
            Self::Type => "Type",
            Self::Fill => "Fill",
            Self::Resize => "Resize",
            Self::Animate => "Animate",
            Self::Comment => "Comment",
            Self::Applied => "Applied",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AgentPresenceRecord {
    pub(crate) ephemeral: bool,
    pub(crate) schema_version: u32,
    pub(crate) actor_key: String,
    pub(crate) actor_id: String,
    pub(crate) display_name: String,
    pub(crate) color_index: u8,
    pub(crate) project_id: String,
    pub(crate) page_id: String,
    pub(crate) mode: PresenceMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) branch_id: Option<String>,
    pub(crate) action: PresenceAction,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) target_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) target_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) bounds: Option<[f64; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) point: Option<[f64; 2]>,
    #[serde(default)]
    pub(crate) added_count: usize,
    #[serde(default)]
    pub(crate) changed_count: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) targets: Vec<Target>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) receipts: Vec<Receipt>,
    pub(crate) updated_at_ms: u64,
    pub(crate) expires_at_ms: u64,
}

impl AgentPresenceRecord {
    pub(crate) fn color_hex(&self) -> u32 {
        CURSOR_PALETTE[(self.color_index as usize) % CURSOR_PALETTE.len()]
    }

    pub(crate) fn is_valid_at(&self, now: u64) -> bool {
        self.ephemeral
            && self.schema_version == SCHEMA_VERSION
            && !self.actor_key.is_empty()
            && !self.project_id.is_empty()
            && !self.page_id.is_empty()
            && self.updated_at_ms <= now
            && self.expires_at_ms > now
            && self.expires_at_ms.saturating_sub(self.updated_at_ms) <= MAX_TTL_MS
            && self.targets.len() <= MAX_TARGET_IDS
            && self.targets.iter().all(|t| valid_bounds(t.bounds))
            && self.receipts.len() <= MAX_RECEIPTS
            && self.receipts.iter().all(|r| {
                r.targets.len() <= MAX_TARGET_IDS
                    && r.targets.iter().all(|t| valid_bounds(t.bounds))
            })
            && self.bounds.is_none_or(valid_bounds)
            && self.point.is_none_or(valid_point)
    }

    /// World-space cursor anchor: explicit `point`, else top-right of `bounds`.
    pub(crate) fn anchor_world(&self) -> Option<[f64; 2]> {
        if let Some(pt) = self.point
            && valid_point(pt)
        {
            return Some(pt);
        }
        if let Some([x0, y0, x1, _y1]) = self.bounds
            && valid_bounds([x0, y0, x1, _y1])
        {
            return Some([x1, y0]);
        }
        None
    }

    /// Short factual pill text for the canvas cursor (never contains prompts or paths).
    pub(crate) fn pill_summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.added_count > 0 {
            parts.push(format!("+{}", self.added_count));
        }
        if self.changed_count > 0 {
            parts.push(format!("{} Δ", self.changed_count));
        }
        match self.mode {
            PresenceMode::BranchProposal => {
                if let Some(ref bid) = self.branch_id {
                    parts.push(format!("proposal:{bid}"));
                } else {
                    parts.push("proposal".into());
                }
            }
            PresenceMode::Working => {
                parts.push(self.action.label().to_ascii_lowercase());
                if let Some(bid) = &self.branch_id {
                    parts.push(format!("branch:{bid}"));
                }
            }
            PresenceMode::MainCommit => {
                parts.insert(0, "applied".into());
            }
        }
        let glyph = if self.mode == PresenceMode::BranchProposal
            && self.action == PresenceAction::Applied
        {
            "◇"
        } else {
            self.action.glyph()
        };
        format!("{} {} · {}", glyph, self.display_name, parts.join(" · "))
    }
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u64::MAX as u128) as u64
}

pub(crate) fn cursors_dir_for(root: &Path) -> PathBuf {
    root.join(SESSION_DIR_NAME).join(CURSORS_DIR_NAME)
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

fn valid_point(p: [f64; 2]) -> bool {
    p[0].is_finite() && p[1].is_finite() && p[0].abs() < 1.0e7 && p[1].abs() < 1.0e7
}

fn valid_bounds(b: [f64; 4]) -> bool {
    b.iter().all(|v| v.is_finite() && v.abs() < 1.0e7) && b[2] >= b[0] && b[3] >= b[1]
}

fn looks_like_path_or_url(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    trimmed.starts_with('/')
        || trimmed.starts_with("~/")
        || trimmed.starts_with("\\\\")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("file://")
        || lower.contains("/users/")
        || lower.contains("/home/")
        || lower.contains("c:\\")
        || lower.contains("d:\\")
        || trimmed.contains("..")
}

/// Sanitize an identifier (actor_key, actor_id, branch_id, target_id) to safe ASCII slug chars.
pub(crate) fn sanitize_id(raw: &str, max_len: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || looks_like_path_or_url(trimmed) {
        return String::new();
    }
    let mut out = String::new();
    for ch in trimmed.chars() {
        if out.len() >= max_len {
            break;
        }
        if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.' | ':') {
            out.push(ch);
        } else if ch.is_whitespace() {
            if !out.ends_with('-') && !out.is_empty() {
                out.push('-');
            }
        }
    }
    out.trim_matches(|c| matches!(c, '-' | '_' | '.' | ':'))
        .to_owned()
}

/// Sanitize a short human-readable display label (actor name or target node label).
/// Rejects path-like strings, URLs, control chars, and truncates tightly.
pub(crate) fn sanitize_label(raw: &str, max_len: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || looks_like_path_or_url(trimmed) {
        return String::new();
    }
    let mut out = String::new();
    let mut prev_space = false;
    for ch in trimmed.chars() {
        if ch.is_whitespace() {
            if !prev_space && !out.is_empty() {
                out.push(' ');
                prev_space = true;
            }
            continue;
        }
        if ch.is_control() || matches!(ch, '/' | '\\' | '<' | '>' | '{' | '}' | '`') {
            continue;
        }
        prev_space = false;
        if out.chars().count() >= max_len {
            break;
        }
        out.push(ch);
    }
    out.trim().to_owned()
}

/// Build a validated `(actor_key, actor_id, display_name, color_index)` tuple from
/// provenance/provider metadata. Never leaks raw prompts or filesystem paths.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn resolve_actor_identity(
    provider: &str,
    run_id: Option<&str>,
    ticket: Option<&str>,
    task_name: Option<&str>,
) -> (String, String, String, u8) {
    resolve_actor_identity_scoped(None, provider, run_id, ticket, task_name)
}

/// Session-scoped variant of `resolve_actor_identity` used by `Server` so independent clients
/// cannot overwrite or clear each other's cursor records by self-asserting another actor's
/// `provider` or `runId`, and clients omitting optional actor info still get distinct cursors.
pub(crate) fn resolve_actor_identity_scoped(
    session_id: Option<&str>,
    provider: &str,
    run_id: Option<&str>,
    ticket: Option<&str>,
    task_name: Option<&str>,
) -> (String, String, String, u8) {
    let clean_provider = {
        let s = sanitize_label(provider, 18);
        if s.is_empty() { "Agent".to_owned() } else { s }
    };
    let clean_session = session_id
        .map(|s| sanitize_id(s, 24))
        .filter(|s| !s.is_empty());
    let clean_run = run_id.map(|r| sanitize_id(r, 36)).filter(|s| !s.is_empty());
    let clean_ticket = ticket.map(|t| sanitize_id(t, 24)).filter(|s| !s.is_empty());
    let clean_task = task_name
        .map(|n| sanitize_label(n, 18))
        .filter(|s| !s.is_empty());

    let actor_id = clean_run
        .clone()
        .or_else(|| clean_ticket.clone())
        .or_else(|| clean_session.clone())
        .unwrap_or_else(|| format!("pid-{}", std::process::id()));

    let provider_slug = sanitize_id(&clean_provider, 18).to_ascii_lowercase();
    let base_key = if provider_slug.is_empty() {
        actor_id.clone()
    } else {
        format!("{provider_slug}:{actor_id}")
    };
    let actor_key = match clean_session.as_deref() {
        Some(sess) => format!("s:{sess}:{base_key}"),
        None => base_key,
    };

    let session_tag = clean_session
        .as_deref()
        .map(|s| {
            let short: String = s
                .chars()
                .rev()
                .take(6)
                .collect::<String>()
                .chars()
                .rev()
                .collect();
            sanitize_label(&short, 8)
        })
        .filter(|s| !s.is_empty());
    let suffix = clean_task
        .or(clean_ticket)
        .or_else(|| {
            clean_run
                .map(|r| sanitize_label(&r, 14))
                .filter(|s| !s.is_empty())
        })
        .or(session_tag);
    let display_name = match suffix {
        Some(suf) if !suf.eq_ignore_ascii_case(&clean_provider) => {
            sanitize_label(&format!("{clean_provider} · {suf}"), 28)
        }
        _ => clean_provider,
    };

    let color_index = (fnv1a_64(actor_key.as_bytes()) % (CURSOR_PALETTE.len() as u64)) as u8;
    (actor_key, actor_id, display_name, color_index)
}

fn actor_file_name(actor_key: &str) -> String {
    let prefix: String = sanitize_id(actor_key, 20)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let prefix = prefix.trim_matches('_');
    let prefix = if prefix.is_empty() { "actor" } else { prefix };
    let hash = fnv1a_64(actor_key.as_bytes());
    format!("a_{prefix}_{hash:016x}.json")
}

fn ensure_ephemeral_markers(root: &Path) -> Result<PathBuf, String> {
    let session_dir = crate::encoding::ensure_non_symlink_dir(root, Path::new(SESSION_DIR_NAME))?;
    let cursors_dir = crate::encoding::ensure_non_symlink_dir(
        root,
        &Path::new(SESSION_DIR_NAME).join(CURSORS_DIR_NAME),
    )?;
    let gitignore = session_dir.join(".gitignore");
    if crate::encoding::reject_symlink_chain(root, &gitignore).is_ok()
        && fs::symlink_metadata(&gitignore).is_err()
    {
        let _ = atomic_write(&gitignore, b"*\n");
    }
    let cachedir = session_dir.join("CACHEDIR.TAG");
    if crate::encoding::reject_symlink_chain(root, &cachedir).is_ok()
        && fs::symlink_metadata(&cachedir).is_err()
    {
        let _ = atomic_write(&cachedir, CACHEDIR_TAG_CONTENT.as_bytes());
    }
    Ok(cursors_dir)
}

/// Classify the primary `PresenceAction` from a slice of MCP edit/create ops.
pub(crate) fn classify_ops_action(ops: &[Value]) -> PresenceAction {
    use PresenceAction::*;
    let classify = |op: &Value| {
        let any = |keys: &[&str]| keys.iter().any(|k| op.get(*k).is_some());
        match op.get("op").and_then(Value::as_str).unwrap_or_default() {
            "add_text" => Type,
            "set_motion" => Animate,
            "set_flow" | "align_nodes" | "reattach_frame" => Resize,
            "set_token" | "set_mask" => Fill,
            "add_comment" | "comment" => Comment,
            "add_frame" | "add_shape" | "add_path" | "add_image" | "import_svg"
            | "add_isometric" | "boolean_op" | "outline_node" | "instantiate_vessel"
            | "insert_instance" | "duplicate_node" | "create_component" => Draw,
            "update_node" => {
                let text = any(&[
                    "textContent",
                    "content",
                    "textRole",
                    "role",
                    "family",
                    "fontFamily",
                    "font_family",
                    "fontSize",
                    "sizePx",
                    "size_px",
                    "font_size",
                    "line_height",
                    "font_weight",
                    "weight",
                    "fontWeight",
                    "tracking",
                    "lineHeight",
                ]);
                let fill = any(&[
                    "fill",
                    "stroke",
                    "gradient",
                    "shader",
                    "finish",
                    "wgsl",
                    "shaderParams",
                    "blend",
                    "shimmer",
                    "lightDeg",
                ]);
                let resize = any(&[
                    "x", "y", "width", "height", "w", "h", "moveBy", "scale", "parent",
                ]);
                match (text, fill, resize, any(&["d"])) {
                    (true, false, false, false) => Type,
                    (false, true, false, false) => Fill,
                    (false, false, true, false) => Resize,
                    (false, false, false, true) => Draw,
                    _ => Applied,
                }
            }
            _ => Applied,
        }
    };
    // A mixed batch has no single operation and no observable intermediate states.
    ops.iter()
        .map(classify)
        .reduce(|a, b| if a == b { a } else { Applied })
        .unwrap_or(Applied)
}

/// Compare final nodes, including reflow and cascaded moves, excluding metadata-only
/// provenance changes. Directly addressed nodes take precedence over derived changes.
pub(crate) fn changes(
    before: Option<&Scene>,
    scene: &Scene,
    direct: &[Id],
) -> (Vec<Id>, usize, usize) {
    let mut ids = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let (mut added, mut edited) = (0, 0);
    for &id in direct.iter().chain(&scene.order) {
        let Some(node) = scene.nodes.get(id) else {
            continue;
        };
        if !seen.insert(id) {
            continue;
        }
        if let Some(old) = before.and_then(|s| s.nodes.get(id)) {
            if old == node {
                continue;
            }
            if old.provenance != node.provenance {
                let mut without_stamp = node.clone();
                without_stamp.provenance.clone_from(&old.provenance);
                if old == &without_stamp {
                    continue;
                }
            }
            edited += 1;
        } else {
            added += 1;
        }
        ids.push(id);
    }
    (ids, added, edited)
}

pub(crate) fn summarize_targets(scene: &Scene, ids: &[Id]) -> (Vec<String>, Vec<Target>) {
    let mut targets = Vec::new();
    let mut names = Vec::new();
    for &id in ids {
        if targets.len() == MAX_TARGET_IDS {
            break;
        }
        if targets.iter().any(|t: &Target| t.id == id) {
            continue;
        }
        if let Some(target) = Target::capture(scene, id) {
            names.push(
                scene.nodes[id]
                    .uid
                    .as_deref()
                    .map(|u| sanitize_id(u, 36))
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| crate::lint::node_id_str(id)),
            );
            targets.push(target);
        }
    }
    (names, targets)
}

/// Write (or refresh) a single per-actor presence record atomically under `<root>/.atomic-session/cursors/`.
pub(crate) fn write_record(root: &Path, record: &AgentPresenceRecord) -> Result<(), String> {
    if !record.ephemeral
        || record.actor_key.is_empty()
        || record.project_id.is_empty()
        || record.page_id.is_empty()
    {
        return Err("Invalid agent presence record".into());
    }
    let dir = ensure_ephemeral_markers(root)?;
    let path = dir.join(actor_file_name(&record.actor_key));
    crate::encoding::reject_symlink_chain(root, &path)?;
    let mut current = record.clone();
    if let Some(previous) = read_record(&path)
        && previous.actor_key == record.actor_key
        && previous.project_id == record.project_id
        && previous.page_id == record.page_id
        && previous.branch_id.is_none()
        && record.branch_id.is_none()
        && previous.is_valid_at(record.updated_at_ms)
    {
        for event in previous.receipts {
            if current.receipts.len() >= MAX_RECEIPTS {
                break;
            }
            if event.expires_ms > record.updated_at_ms
                && record.updated_at_ms.saturating_sub(event.at_ms) <= FRESH_MS
                && !current.receipts.iter().any(|e| e.id == event.id)
            {
                current.receipts.push(event);
            }
        }
    }
    let bytes = serde_json::to_vec(&current).map_err(|e| e.to_string())?;
    if bytes.len() > MAX_RECORD_BYTES as usize {
        return Err("Presence record too large".into());
    }
    atomic_write(&path, &bytes).map_err(|e| e.to_string())
}

/// Remove a specific actor's presence record (e.g. explicit clear heartbeat).
pub(crate) fn clear_actor(root: &Path, actor_key: &str) {
    if actor_key.is_empty() {
        return;
    }
    let path = cursors_dir_for(root).join(actor_file_name(actor_key));
    if crate::encoding::reject_symlink_chain(root, &path).is_ok()
        && fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink() && m.is_file())
    {
        let _ = fs::remove_file(path);
    }
}

fn read_record(path: &Path) -> Option<AgentPresenceRecord> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_RECORD_BYTES {
        return None;
    }
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

/// Read all active, valid presence records for a specific `project_id` and `page_id` at `now`.
/// Ignores symlinks, oversized files, malformed JSON, wrong project/page, and expired entries.
/// Lazily reaps long-expired cursor files so `.atomic-session/cursors/` never accumulates garbage.
pub(crate) fn read_active_for_page(
    root: &Path,
    project_id: &str,
    page_id: &str,
    now: u64,
) -> Vec<AgentPresenceRecord> {
    read_active_for_page_with_cleanup(root, project_id, page_id, now, true)
}

pub(crate) fn read_active_for_page_with_cleanup(
    root: &Path,
    project_id: &str,
    page_id: &str,
    now: u64,
    reap: bool,
) -> Vec<AgentPresenceRecord> {
    if project_id.is_empty() || page_id.is_empty() {
        return Vec::new();
    }
    let dir = cursors_dir_for(root);
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if !name.starts_with("a_") || !name.ends_with(".json") {
            continue;
        }
        let Some(rec) = read_record(&path) else {
            continue;
        };
        if name != actor_file_name(&rec.actor_key) {
            continue;
        }
        if rec.expires_at_ms <= now {
            if reap && now.saturating_sub(rec.expires_at_ms) >= REAP_AFTER_EXPIRED_MS {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if !rec.is_valid_at(now) {
            continue;
        }
        if rec.project_id == project_id && rec.page_id == page_id {
            out.push(rec);
        }
    }
    // Stable deterministic ordering: most recently updated first, tie-break by actor_key.
    out.sort_by(|a, b| {
        b.updated_at_ms
            .cmp(&a.updated_at_ms)
            .then_with(|| a.actor_key.cmp(&b.actor_key))
    });
    out.truncate(MAX_ACTIVE_ACTORS);
    out
}

/// Fast directory stamp for `cursors/` so polling is O(1) when absent or unchanged.
pub(crate) fn cursors_dir_stamp(root: &Path) -> (u64, u128) {
    let dir = cursors_dir_for(root);
    let Ok(meta) = fs::metadata(&dir) else {
        return (0, 0);
    };
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    (1, mtime)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_files_are_portable_and_distinct_after_sanitizing() {
        let key = "s:p123-abc:agent:run";
        let name = actor_file_name(key);
        assert!(name.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c)));
        assert_ne!(name, actor_file_name("s_p123-abc_agent_run"));
        let root = temp_dir("portable");
        let rec = sample_record(key, "Agent", "project", "main", 1000, 5000);
        write_record(&root, &rec).unwrap();
        assert!(cursors_dir_for(&root).join(name).is_file());
        assert_eq!(read_active_for_page(&root, "project", "main", 1100), vec![rec]);
        clear_actor(&root, key);
        assert_eq!(fs::read_dir(cursors_dir_for(&root)).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atomic-agent-presence-{name}-{}-{}",
            std::process::id(),
            now_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn sample_record(
        actor_key: &str,
        display_name: &str,
        project_id: &str,
        page_id: &str,
        now: u64,
        ttl_ms: u64,
    ) -> AgentPresenceRecord {
        let color_index = (fnv1a_64(actor_key.as_bytes()) % (CURSOR_PALETTE.len() as u64)) as u8;
        AgentPresenceRecord {
            ephemeral: true,
            schema_version: SCHEMA_VERSION,
            actor_key: actor_key.into(),
            actor_id: actor_key.into(),
            display_name: display_name.into(),
            color_index,
            project_id: project_id.into(),
            page_id: page_id.into(),
            mode: PresenceMode::MainCommit,
            branch_id: None,
            action: PresenceAction::Draw,
            target_ids: vec!["frame-1".into()],
            target_label: Some("Hero".into()),
            bounds: Some([10.0, 20.0, 210.0, 120.0]),
            point: Some([210.0, 20.0]),
            added_count: 2,
            changed_count: 2,
            targets: vec![],
            receipts: vec![],
            updated_at_ms: now,
            expires_at_ms: now + ttl_ms,
        }
    }

    #[test]
    fn multi_actor_coexistence_page_filtering_and_ttl() {
        let dir = temp_dir("coexist");
        let now = 1_700_000_000_000u64;

        let r1 = sample_record("claude:run-a", "Claude · A", "proj-1", "main", now, 10_000);
        let r2 = sample_record(
            "codex:run-b",
            "Codex · B",
            "proj-1",
            "main",
            now + 10,
            10_000,
        );
        let r3 = sample_record(
            "gemini:run-c",
            "Gemini · C",
            "proj-1",
            "main",
            now + 20,
            5_000,
        );
        let other_page = sample_record(
            "claude:run-d",
            "Claude · D",
            "proj-1",
            "poster",
            now,
            10_000,
        );
        let other_proj = sample_record("claude:run-e", "Claude · E", "proj-2", "main", now, 10_000);

        for r in [&r1, &r2, &r3, &other_page, &other_proj] {
            write_record(&dir, r).unwrap();
        }

        // Ephemeral markers exist inside .atomic-session/
        assert!(dir.join(".atomic-session/.gitignore").is_file());
        assert!(dir.join(".atomic-session/CACHEDIR.TAG").is_file());

        // Same project + main page sees exactly the 3 actors.
        let active = read_active_for_page(&dir, "proj-1", "main", now + 100);
        assert_eq!(active.len(), 3);
        let keys: Vec<&str> = active.iter().map(|r| r.actor_key.as_str()).collect();
        assert!(keys.contains(&"claude:run-a"));
        assert!(keys.contains(&"codex:run-b"));
        assert!(keys.contains(&"gemini:run-c"));

        // Poster page only sees poster actor.
        let poster = read_active_for_page(&dir, "proj-1", "poster", now + 100);
        assert_eq!(poster.len(), 1);
        assert_eq!(poster[0].actor_key, "claude:run-d");

        // After r3 TTL expires (now + 5_500), only r1 and r2 remain.
        let after_short = read_active_for_page(&dir, "proj-1", "main", now + 5_500);
        assert_eq!(after_short.len(), 2);

        // After all TTLs expire, none remain.
        let after_all = read_active_for_page(&dir, "proj-1", "main", now + 20_000);
        assert!(after_all.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn sanitization_strips_paths_urls_and_control_chars() {
        assert_eq!(sanitize_label("/Users/alice/secret/prompt.txt", 28), "");
        assert_eq!(sanitize_label("https://evil.example/token=123", 28), "");
        assert_eq!(sanitize_label("C:\\Windows\\System32", 28), "");
        assert_eq!(
            sanitize_label("Hero\nCard\t<script>", 28),
            "Hero Card script"
        );
        assert_eq!(sanitize_id("../etc/passwd", 24), "");

        let (key, _id, name, _color) = resolve_actor_identity(
            "/Users/private/agent",
            Some("../escape"),
            Some("TASK-42"),
            Some("https://leak.test"),
        );
        assert!(!key.contains('/'));
        assert!(!key.contains(".."));
        assert!(!name.contains('/'));
        assert!(!name.contains("https"));
        assert!(name.contains("TASK-42"));
    }

    #[test]
    fn classify_ops_covers_all_action_types() {
        assert_eq!(
            classify_ops_action(&[serde_json::json!({ "op": "set_motion" })]),
            PresenceAction::Animate
        );
        assert_eq!(
            classify_ops_action(&[serde_json::json!({ "op": "add_text", "text": "Hi" })]),
            PresenceAction::Type
        );
        assert_eq!(
            classify_ops_action(&[serde_json::json!({ "op": "add_frame", "name": "Card" })]),
            PresenceAction::Draw
        );
        assert_eq!(
            classify_ops_action(&[
                serde_json::json!({ "op": "set_token", "name": "accent", "value": "#ff0000" })
            ]),
            PresenceAction::Fill
        );
        assert_eq!(
            classify_ops_action(&[
                serde_json::json!({ "op": "update_node", "target": "f1", "w": 300 })
            ]),
            PresenceAction::Resize
        );
        assert_eq!(
            classify_ops_action(&[serde_json::json!({ "op": "add_comment" })]),
            PresenceAction::Comment
        );
    }
    #[test]
    fn target_budget_uses_post_layout_bounds_and_skips_no_ops_and_hidden_layers() {
        use crate::scene::Node;
        let mut scene = Scene::default();
        let parent = scene.add(Node::new("Frame", 0., 0.));
        scene.nodes[parent].clip_content = true;
        let mut child = Node::new("Square", 380., 100.);
        child.parent = Some(parent);
        let id = scene.add(child);
        let before = scene.clone();
        scene.nodes[id].rotation_deg = 45.;
        let mut hidden = Node::new("Square", 0., 0.);
        hidden.hidden = true;
        let invisible = scene.add(hidden);
        for i in 0..10 {
            scene.add(Node::new("Circle", 600. * f64::from(i + 1), 10.));
        }
        let (ids, added, edited) = changes(Some(&before), &scene, &[parent, invisible, id, id]);
        assert_eq!((added, edited), (11, 1));
        let (_, targets) = summarize_targets(&scene, &ids);
        assert_eq!(targets.len(), MAX_TARGET_IDS);
        assert_eq!(targets[0].id, id);
        let [left, top, right, _] = targets[0].bounds;
        assert!(left < 380. && top < 100.);
        assert_eq!(right, 440.);
        assert!(!targets.iter().any(|t| t.id == invisible || t.id == parent));
        assert!(changes(Some(&scene), &scene, &[id, id]).0.is_empty());
        assert_eq!(
            classify_ops_action(&[serde_json::json!({"op":"update_node","textContent":"Hello"})]),
            PresenceAction::Type
        );
        assert_eq!(
            classify_ops_action(&[
                serde_json::json!({"op":"add_frame"}),
                serde_json::json!({"op":"add_text"})
            ]),
            PresenceAction::Applied
        );
    }

    #[test]
    fn rapid_writes_survive_a_focus_refresh_with_bounded_session_history() {
        let root = temp_dir("rapid");
        let mut rec = sample_record("s:server:actor", "Agent", "project", "main", 100, 2000);
        for i in 0..6 {
            rec.receipts = vec![Receipt {
                id: format!("save-{i}"),
                at_ms: 100,
                expires_ms: 2100,
                before: Some(i.to_string()),
                after: (i + 1).to_string(),
                targets: vec![],
            }];
            write_record(&root, &rec).unwrap();
        }
        rec.mode = PresenceMode::Working;
        rec.receipts.clear();
        write_record(&root, &rec).unwrap();
        let latest = read_active_for_page(&root, "project", "main", 150).remove(0);
        assert_eq!(latest.receipts.len(), MAX_RECEIPTS);
        assert_eq!(latest.receipts[0].id, "save-5");
        assert_eq!(latest.receipts[3].id, "save-2");
        rec.page_id = "other".into();
        write_record(&root, &rec).unwrap();
        assert!(
            read_active_for_page(&root, "project", "other", 150)[0]
                .receipts
                .is_empty()
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn actor_file_name_is_ntfs_safe() {
        for key in ["claude:run-a", "s:server:actor", "a.b:c/d"] {
            let name = actor_file_name(key);
            assert!(name.starts_with("a_") && name.ends_with(".json"), "{name}");
            let stem = &name[..name.len() - 5];
            assert!(
                stem.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')),
                "illegal filename chars in {name}"
            );
        }
    }
}
