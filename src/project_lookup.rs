//! Offline-first local project discovery, identity deduplication, deterministic ranking,
//! and duplicate new-project guard shared by `atomic --mcp` and Atomic Home.
//!
//! Strictly read-only and bounded:
//! - Never scans arbitrary folders or unrelated files.
//! - Never sends data over the network or contacts a model automatically.
//! - Never infers consent to write; returns ranked candidates and explicit next-step choices.

use crate::pages::PageKind;
use crate::recent::{AgentBuildEntry, Preferences};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

const MAX_CANDIDATES: usize = 20;
const MAX_SEEDS: usize = 128;
const DEFAULT_LIMIT: usize = 8;
const MAX_SCENE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_STYLE_BYTES: u64 = 256 * 1024;
const MAX_BOARD_BYTES: u64 = 2 * 1024 * 1024;
const MAX_THREAD_FILES: usize = 32;
const MAX_THREAD_BYTES: u64 = 256 * 1024;
const MAX_SECTIONS_PER_PROJECT: usize = 12;
const MAX_FRAMES_PER_PROJECT: usize = 16;
const MAX_THREADS_PER_PROJECT: usize = 10;

/// Single generic words that must NEVER trigger a duplicate new-project guard on their own.
const GENERIC_TOKENS: &[&str] = &[
    "app",
    "application",
    "archive",
    "atomic",
    "board",
    "brand",
    "brief",
    "canvas",
    "concept",
    "copy",
    "deck",
    "demo",
    "design",
    "doc",
    "docs",
    "draft",
    "example",
    "experiment",
    "file",
    "final",
    "folder",
    "guide",
    "home",
    "idea",
    "kit",
    "landing",
    "main",
    "mobile",
    "mock",
    "mockup",
    "motion",
    "my",
    "new",
    "notes",
    "page",
    "pages",
    "pitch",
    "playground",
    "presentation",
    "project",
    "projects",
    "proto",
    "prototype",
    "redesign",
    "sample",
    "sandbox",
    "scratch",
    "scratchpad",
    "screen",
    "site",
    "slides",
    "starter",
    "studio",
    "style",
    "system",
    "temp",
    "template",
    "test",
    "the",
    "ui",
    "untitled",
    "ux",
    "v1",
    "v2",
    "v3",
    "web",
    "website",
    "wip",
    "work",
    "workspace",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CandidateSource {
    Bound,
    Recent,
    AgentRecent,
    Explicit,
}

impl CandidateSource {
    fn priority(self) -> u8 {
        match self {
            Self::Bound => 4,
            Self::Explicit => 3,
            Self::Recent => 2,
            Self::AgentRecent => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum MatchStrength {
    ExactId,
    StrongName,
    Partial,
    Recent,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiscoveredPage {
    pub id: String,
    pub name: String,
    pub kind: PageKind,
    pub file: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiscoveredThread {
    pub key: String,
    pub title: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NextChoice {
    pub action: String,
    pub tool: String,
    pub summary: String,
    pub args: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectCandidate {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project_id: String,
    pub name: String,
    pub folder_name: String,
    pub project: String,
    pub file: String,
    pub source: CandidateSource,
    pub score: i32,
    pub match_strength: MatchStrength,
    pub reasons: Vec<String>,
    pub pages: Vec<DiscoveredPage>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub board_sections: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<DiscoveredThread>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub suggested_next: NextChoice,
    pub alternatives: Vec<NextChoice>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LookupQuery {
    pub query: String,
    pub project_id: Option<String>,
    pub limit: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) struct LookupScope {
    /// When set, discovery stays strictly within this bound project root.
    pub bound_project: Option<PathBuf>,
    /// Optional explicit project path supplied in the request (when unbound).
    pub explicit_project: Option<PathBuf>,
    /// Device-local bounded preferences (recent + agent_recent).
    pub prefs: Preferences,
    /// Exclude system temp directories (true in production; tests with temp fixtures can allow a prefix).
    pub allow_temp_prefix: Option<PathBuf>,
    /// Respect `ATOMIC_BENCH=1` env var (true in production; unit tests can isolate from host env).
    pub check_bench_env: bool,
}

impl LookupScope {
    #[cfg_attr(test, allow(dead_code))]
    pub(crate) fn for_mcp(bound_project: Option<PathBuf>, explicit_project: Option<PathBuf>) -> Self {
        let prefs = Preferences::load().unwrap_or_default();
        Self {
            bound_project,
            explicit_project,
            prefs,
            allow_temp_prefix: None,
            check_bench_env: true,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DiscoveryResult {
    pub action: &'static str,
    pub offline: bool,
    pub ranking_mode: &'static str,
    pub scope: &'static str,
    pub query: String,
    pub candidate_count: usize,
    pub candidates: Vec<ProjectCandidate>,
    pub write_consent_inferred: bool,
}

/// Normalizes a project folder, `atomic.json`, `style.json`, `flow.json`, or `pages/<slug>.json`
/// to the canonical project root directory and `<root>/atomic.json` file.
pub(crate) fn normalize_project_root_file(path: &Path) -> Option<(PathBuf, PathBuf)> {
    let raw = if path.is_dir() {
        path.join("atomic.json")
    } else if let Some(name) = path.file_name().and_then(|n| n.to_str()) {
        if name.eq_ignore_ascii_case("atomic.json") {
            path.to_path_buf()
        } else if name.eq_ignore_ascii_case("style.json")
            || name.eq_ignore_ascii_case("flow.json")
            || name.eq_ignore_ascii_case("pages.json")
            || name.eq_ignore_ascii_case("board.json")
        {
            path.with_file_name("atomic.json")
        } else if name.ends_with(".json")
            && path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .is_some_and(|p| p.eq_ignore_ascii_case("pages"))
        {
            let root = crate::pages::project_root_for(path)?;
            root.join("atomic.json")
        } else if path.extension().is_none() {
            path.join("atomic.json")
        } else {
            return None;
        }
    } else {
        return None;
    };

    let resolved = crate::recent::resolve_project_atomic_json(&raw);
    let root = crate::pages::project_root_for(&resolved)?;
    Some((root, resolved))
}

/// Returns true if `path` belongs to a scratch, benchmark, ephemeral, history, or generated/sync copy.
pub(crate) fn is_excluded_project_path(
    path: &Path,
    allow_temp_prefix: Option<&Path>,
    check_bench_env: bool,
) -> bool {
    let allow_temp = allow_temp_prefix.is_some_and(|prefix| {
        let p_norm = canonical_or_lexical(path);
        let pre_norm = canonical_or_lexical(prefix);
        p_norm.starts_with(&pre_norm)
    });

    if !allow_temp && crate::recent::is_temp_path(path) {
        return true;
    }
    if check_bench_env && std::env::var("ATOMIC_BENCH").is_ok_and(|v| v.trim() == "1") {
        return true;
    }
    if crate::recent::is_bench_named_path(path) {
        return true;
    }
    if has_excluded_component(path) {
        return true;
    }
    if let Some((root, _)) = normalize_project_root_file(path)
        && has_excluded_session_meta(&root)
    {
        return true;
    }
    false
}

/// Lexical-only exclusion check (no disk I/O), safe to call on every frame in Home.
pub(crate) fn is_excluded_named_path(path: &Path) -> bool {
    crate::recent::is_bench_named_path(path) || has_excluded_component(path)
}

fn os_temp_component_prefix_len(path: &Path) -> usize {
    let temp = std::env::temp_dir();
    for base in [temp.clone(), canonical_or_lexical(&temp)] {
        let t_comps: Vec<Component<'_>> = base.components().collect();
        if t_comps.is_empty() {
            continue;
        }
        let p_comps: Vec<Component<'_>> = path.components().collect();
        if p_comps.len() < t_comps.len() {
            continue;
        }
        let matches = p_comps.iter().zip(t_comps.iter()).all(|(a, b)| {
            if cfg!(windows) {
                a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
            } else {
                a == b
            }
        });
        if matches {
            return t_comps.len();
        }
    }
    0
}

fn has_excluded_component(path: &Path) -> bool {
    let skip = os_temp_component_prefix_len(path);
    path.components().skip(skip).any(|c| {
        let Component::Normal(raw) = c else {
            return false;
        };
        let name = raw.to_string_lossy().to_ascii_lowercase();
        matches!(
            name.as_str(),
            ".atomic-history"
                | ".atomic-branches"
                | ".atomic-session"
                | ".atomic-sync"
                | "deleted-pages"
                | "history"
                | "checkpoints"
                | "backups"
                | "backup"
                | "sync"
                | "sync-copy"
                | "sync-copies"
                | "vault-cache"
                | "generated"
                | "exports"
                | "export"
                | "dist"
                | "build"
                | "artifacts"
                | "tmp"
                | "temp"
                | ".git"
                | "node_modules"
                | "target"
        ) || name.starts_with("sync-")
            || name.starts_with("copy-of-")
            || name.starts_with("generated-")
            || name.starts_with(".vault-")
            || name.ends_with("-sync-copy")
            || name.ends_with("-backup")
            || name.ends_with("-export")
    })
}

fn has_excluded_session_meta(root: &Path) -> bool {
    let session_dir = root.join(".atomic-session");
    if fs::symlink_metadata(&session_dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return false;
    }
    let meta_path = crate::recent::session_meta_file_for(root);
    let Ok(meta) = fs::symlink_metadata(&meta_path) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 16 * 1024 {
        return false;
    }
    let Ok(text) = fs::read_to_string(&meta_path) else {
        return false;
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return false;
    };
    if v.get("ephemeral").and_then(Value::as_bool) == Some(true)
        || v.get("generated").and_then(Value::as_bool) == Some(true)
        || v.get("syncCopy").and_then(Value::as_bool) == Some(true)
        || v.get("sync_copy").and_then(Value::as_bool) == Some(true)
    {
        return true;
    }
    v.get("kind")
        .and_then(Value::as_str)
        .is_some_and(|k| {
            matches!(
                k.trim().to_ascii_lowercase().as_str(),
                "benchmark" | "scratch" | "ephemeral" | "sync_copy" | "sync-copy" | "generated" | "history"
            )
        })
}

fn canonical_or_lexical(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let mut tail = Vec::new();
    let mut cur = path;
    while let Some(name) = cur.file_name() {
        tail.push(name.to_os_string());
        let Some(parent) = cur.parent() else {
            break;
        };
        if parent.as_os_str().is_empty() {
            break;
        }
        if let Ok(canon_parent) = fs::canonicalize(parent) {
            let mut out = canon_parent;
            for part in tail.into_iter().rev() {
                out.push(part);
            }
            return out;
        }
        cur = parent;
    }
    path.to_path_buf()
}

#[derive(Clone, Debug)]
struct RawCandidate {
    root: PathBuf,
    file: PathBuf,
    canon_file: PathBuf,
    project_id: String,
    name: String,
    folder_name: String,
    source: CandidateSource,
    recency_rank: usize,
    provider: Option<String>,
    summary: Option<String>,
    pages: Vec<DiscoveredPage>,
    board_sections: Vec<String>,
    frames: Vec<String>,
    threads: Vec<DiscoveredThread>,
}

/// Discovers and deterministically ranks bounded local Atomic projects.
pub(crate) fn discover_projects(scope: &LookupScope, query: &LookupQuery) -> DiscoveryResult {
    let limit = query
        .limit
        .unwrap_or(DEFAULT_LIMIT)
        .clamp(1, MAX_CANDIDATES);

    let mut seeds: Vec<(PathBuf, CandidateSource, usize, Option<&AgentBuildEntry>)> = Vec::new();
    let scope_label = if let Some(bound) = scope.bound_project.as_ref() {
        seeds.push((bound.clone(), CandidateSource::Bound, 0, None));
        "bound"
    } else {
        let mut rank = 0usize;
        if let Some(explicit) = scope.explicit_project.as_ref() {
            seeds.push((explicit.clone(), CandidateSource::Explicit, rank, None));
            rank += 1;
        }
        for path in &scope.prefs.recent {
            seeds.push((path.clone(), CandidateSource::Recent, rank, None));
            rank += 1;
        }
        for entry in &scope.prefs.agent_recent {
            seeds.push((
                entry.path.clone(),
                CandidateSource::AgentRecent,
                rank,
                Some(entry),
            ));
            rank += 1;
        }
        "local_recent"
    };

    seeds.truncate(MAX_SEEDS);
    let mut collected: Vec<RawCandidate> = Vec::new();
    for (raw_path, source, recency_rank, agent_meta) in seeds {
        let Some((root, file)) = normalize_project_root_file(&raw_path) else {
            continue;
        };
        if fs::symlink_metadata(&root).is_ok_and(|m| m.file_type().is_symlink()) {
            continue;
        }
        if is_excluded_project_path(
            &file,
            scope.allow_temp_prefix.as_deref(),
            scope.check_bench_env,
        ) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&file) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.file_type().is_file() || meta.len() > MAX_SCENE_BYTES {
            continue;
        }
        let canon_file = canonical_or_lexical(&file);
        if is_excluded_project_path(
            &canon_file,
            scope.allow_temp_prefix.as_deref(),
            scope.check_bench_env,
        ) {
            continue;
        }
        let canon_root = crate::pages::project_root_for(&canon_file).unwrap_or_else(|| root.clone());
        let Some(cand) = read_project_metadata(
            &canon_root,
            &canon_file,
            source,
            recency_rank,
            agent_meta,
            &scope.prefs,
        ) else {
            continue;
        };
        collected.push(cand);
    }

    let deduped = dedup_candidates(collected);
    let q_trimmed = query.query.trim();
    let pid_filter = query
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut ranked: Vec<ProjectCandidate> = deduped
        .into_iter()
        .filter_map(|raw| score_candidate(raw, q_trimmed, pid_filter))
        .collect();

    ranked.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| b.source.priority().cmp(&a.source.priority()))
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.project_id.cmp(&b.project_id))
            .then_with(|| a.project.cmp(&b.project))
    });
    ranked.truncate(limit);

    DiscoveryResult {
        action: "discover",
        offline: true,
        ranking_mode: "deterministic",
        scope: scope_label,
        query: q_trimmed.to_owned(),
        candidate_count: ranked.len(),
        candidates: ranked,
        write_consent_inferred: false,
    }
}

/// Checks whether creating a brand-new project root at `target_root` (with optional `display_name`
/// and optional `requested_project_id`) strongly matches an existing local project.
///
/// Only returns matches with `MatchStrength::ExactId` or `MatchStrength::StrongName`.
/// Never triggers on empty strings or single generic tokens.
pub(crate) fn find_duplicate_project_candidates(
    scope: &LookupScope,
    target_root: &Path,
    display_name: Option<&str>,
    requested_project_id: Option<&str>,
) -> Vec<ProjectCandidate> {
    let target_canon = canonical_or_lexical(target_root);
    let folder_name = target_root
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .unwrap_or("");
    let explicit_name = display_name.map(str::trim).filter(|s| !s.is_empty());
    let req_pid = requested_project_id
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut probe_names: Vec<&str> = Vec::new();
    if let Some(n) = explicit_name {
        probe_names.push(n);
    }
    if !folder_name.is_empty() && !probe_names.iter().any(|p| p.eq_ignore_ascii_case(folder_name)) {
        probe_names.push(folder_name);
    }

    // If neither an explicit projectId nor any non-generic probe name exists, do not trigger.
    let has_specific_name = probe_names.iter().any(|n| is_specific_project_name(n));
    if req_pid.is_none() && !has_specific_name {
        return Vec::new();
    }

    // Gather all eligible local candidates without query filtering first.
    let all = discover_projects(
        scope,
        &LookupQuery {
            query: String::new(),
            project_id: None,
            limit: Some(MAX_CANDIDATES),
        },
    );

    let mut matches: Vec<ProjectCandidate> = Vec::new();
    for mut cand in all.candidates {
        let cand_root = canonical_or_lexical(Path::new(&cand.project));
        if cand_root == target_canon {
            continue;
        }
        let mut best_strength: Option<MatchStrength> = None;
        let mut best_score = 0i32;
        let mut reasons: Vec<String> = Vec::new();

        if let Some(pid) = req_pid
            && !cand.project_id.is_empty()
            && cand.project_id.eq_ignore_ascii_case(pid)
        {
            best_strength = Some(MatchStrength::ExactId);
            best_score = 1000;
            reasons.push(format!("exact projectId match ({})", cand.project_id));
        }

        for probe in &probe_names {
            if !is_specific_project_name(probe) {
                continue;
            }
            if let Some((score, reason)) = strong_name_match(probe, &cand.name, &cand.folder_name) {
                if score > best_score {
                    best_score = score;
                    if best_strength != Some(MatchStrength::ExactId) {
                        best_strength = Some(MatchStrength::StrongName);
                    }
                }
                if !reasons.contains(&reason) {
                    reasons.push(reason);
                }
            }
        }

        if let Some(strength) = best_strength {
            cand.match_strength = strength;
            cand.score = best_score;
            cand.reasons = reasons;
            matches.push(cand);
        }
    }

    matches.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()))
            .then_with(|| a.project_id.cmp(&b.project_id))
    });
    matches.truncate(5);
    matches
}

#[cfg(test)]
impl ProjectCandidate {
    pub(crate) fn for_test(project_id: &str) -> Self {
        Self {
            project_id: project_id.into(),
            name: "Name".into(),
            folder_name: "name".into(),
            project: "/p".into(),
            file: "/p/atomic.json".into(),
            source: CandidateSource::Recent,
            score: 1,
            match_strength: MatchStrength::StrongName,
            reasons: vec![],
            pages: vec![],
            board_sections: vec![],
            frames: vec![],
            threads: vec![],
            provider: None,
            summary: None,
            suggested_next: NextChoice { action: String::new(), tool: String::new(), summary: String::new(), args: Value::Null },
            alternatives: vec![],
        }
    }
}

/// Builds actionable, structured reuse choices for a duplicate-project interception payload.
///
/// When multiple distinct projects match (e.g. duplicated display names), never picks one
/// automatically — emits per-candidate read-only inspect choices so the caller explicitly selects.
pub(crate) fn duplicate_guard_choices(
    candidates: &[ProjectCandidate],
    requested_page_hint: Option<&str>,
) -> Vec<Value> {
    let mut out = Vec::new();
    let page_suggestion = requested_page_hint
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("New Deliverable");
    if candidates.len() > 1 {
        for cand in candidates.iter().take(4) {
            let id_hint = if !cand.project_id.is_empty() {
                format!("projectId {}", cand.project_id.chars().take(8).collect::<String>())
            } else {
                cand.folder_name.clone()
            };
            out.push(json!({
                "choice": "inspect_existing_project",
                "label": format!("Inspect '{}' ({id_hint}) at {} before choosing", cand.name, cand.project),
                "tool": "atomic_inspect",
                "args": {
                    "project": cand.project,
                    "summaryOnly": true
                }
            }));
        }
    } else if let Some(top) = candidates.first() {
        let first_page_id = top.pages.first().map(|p| p.id.as_str()).unwrap_or("main");
        out.push(json!({
            "choice": "add_page_in_existing_project",
            "label": format!("Add a page inside '{}' (shares style.json & components)", top.name),
            "tool": "atomic_page",
            "args": {
                "project": top.project,
                "action": "create",
                "name": page_suggestion,
                "kind": "canvas"
            }
        }));
        out.push(json!({
            "choice": "add_moodboard_reference",
            "label": format!("Inspect or add moodboard references/sections in '{}'", top.name),
            "tool": "atomic_board",
            "args": {
                "project": top.project,
                "action": "inspect"
            }
        }));
        out.push(json!({
            "choice": "add_canvas_frame",
            "label": format!("Add a canvas frame or edit page '{}' in '{}'", first_page_id, top.name),
            "tool": "atomic_edit",
            "args": {
                "project": top.project,
                "page": first_page_id,
                "ops": []
            }
        }));
        out.push(json!({
            "choice": "update_shared_style",
            "label": format!("Update shared style tokens in '{}'", top.name),
            "tool": "atomic_edit",
            "args": {
                "project": top.project,
                "ops": [{ "op": "set_token", "token": "accent", "value": "#ff5934" }]
            }
        }));
        if let Some(th) = top.threads.first() {
            let mut open_args = json!({ "project": top.project });
            if let Some(pid) = th.page_id.as_deref() {
                open_args["page"] = Value::String(pid.to_owned());
            }
            out.push(json!({
                "choice": "open_thread_in_app",
                "label": format!(
                    "Open '{}' in Atomic desktop to view thread '{}' (app-only; no MCP thread write tool)",
                    top.name, th.title
                ),
                "tool": "atomic_open",
                "args": open_args
            }));
        }
    }
    out.push(json!({
        "choice": "create_separate_project",
        "label": "Create a genuinely separate new project root",
        "tool": "atomic_create",
        "args": {
            "allowNewProject": true
        }
    }));
    out
}

/// In-memory deterministic ranking for Atomic Home search/filter (zero disk scans per frame).
#[derive(Clone, Debug)]
pub(crate) struct HomeRankItem<'a> {
    pub index: usize,
    pub project_id: &'a str,
    pub title: &'a str,
    pub path_hint: &'a str,
    pub pages: &'a [String],
    pub subtitle: &'a str,
    pub provider: &'a str,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct HomeRankHit {
    pub index: usize,
    pub score: i32,
    pub reason: String,
}

pub(crate) fn rank_home_items(query: &str, items: &[HomeRankItem<'_>]) -> Vec<HomeRankHit> {
    let q = query.trim();
    if q.is_empty() {
        return items
            .iter()
            .map(|it| HomeRankHit {
                index: it.index,
                score: 0,
                reason: String::new(),
            })
            .collect();
    }
    let q_norm = normalize_text(q);
    let q_tokens = tokenize(q);
    let mut hits = Vec::new();
    for (pos, it) in items.iter().enumerate() {
        let mut score = 0i32;
        let mut reason = String::new();
        if !it.project_id.is_empty() && it.project_id.eq_ignore_ascii_case(q) {
            score = 1000;
            reason = "Exact project ID".into();
        } else if !it.project_id.is_empty()
            && q.len() >= 4
            && it.project_id.to_ascii_lowercase().starts_with(&q.to_ascii_lowercase())
        {
            score = 650;
            reason = "Project ID prefix".into();
        } else {
            let title_norm = normalize_text(it.title);
            let title_tokens = tokenize(it.title);
            if !q_norm.is_empty() && title_norm == q_norm {
                score = 500;
                reason = "Exact name".into();
            } else if !q_norm.is_empty() && title_norm.starts_with(&q_norm) {
                score = 360;
                reason = "Name prefix".into();
            } else if !q_norm.is_empty() && title_norm.contains(&q_norm) {
                score = 260;
                reason = "Name match".into();
            } else if !q_tokens.is_empty() && all_tokens_match(&q_tokens, &title_tokens) {
                score = 240;
                reason = "Name tokens".into();
            }

            for pg in it.pages {
                let pg_norm = normalize_text(pg);
                if !q_norm.is_empty() && pg_norm.contains(&q_norm) {
                    if score < 210 {
                        score = 210;
                        reason = format!("Page · {pg}");
                    }
                    break;
                }
            }

            if score == 0 {
                let hay = format!("{} {} {}", it.subtitle, it.provider, it.path_hint);
                let hay_norm = normalize_text(&hay);
                let hay_tokens = tokenize(&hay);
                if !q_norm.is_empty() && hay_norm.contains(&q_norm) {
                    score = 120;
                    reason = if !it.provider.is_empty()
                        && normalize_text(it.provider).contains(&q_norm)
                    {
                        format!("Agent · {}", it.provider)
                    } else {
                        "Context match".into()
                    };
                } else if !q_tokens.is_empty() && all_tokens_match(&q_tokens, &hay_tokens) {
                    score = 100;
                    reason = "Context tokens".into();
                }
            }
        }
        if score > 0 {
            // Small deterministic tie-breaker preserving original Home order.
            let tie = (20i32 - pos as i32).max(0);
            hits.push(HomeRankHit {
                index: it.index,
                score: score + tie,
                reason,
            });
        }
    }
    hits.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.index.cmp(&b.index)));
    hits
}

// ---------------------------------------------------------------------------------------------
// Metadata reading (bounded, read-only, symlink-safe)
// ---------------------------------------------------------------------------------------------

#[derive(Deserialize)]
struct SceneHeader {
    #[serde(default, rename = "projectId")]
    project_id: String,
    #[serde(default)]
    nodes: slotmap::SlotMap<crate::scene::Id, SceneNodeHeader>,
}

#[derive(Deserialize)]
struct SceneNodeHeader {
    #[serde(default)]
    name: String,
    #[serde(default)]
    frame_title: Option<String>,
    #[serde(default)]
    parent: Option<Value>,
}

#[derive(Deserialize)]
struct StyleHeader {
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct BoardHeader {
    #[serde(default)]
    sections: Vec<BoardSectionHeader>,
}

#[derive(Deserialize)]
struct BoardSectionHeader {
    #[serde(default)]
    title: String,
}

#[derive(Deserialize)]
struct ThreadHeader {
    #[serde(default)]
    key: String,
    #[serde(default)]
    owner: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    status: String,
    #[serde(default)]
    page_id: Option<String>,
    #[serde(default)]
    updated_ms: u64,
}

fn read_project_metadata(
    root: &Path,
    canon_file: &Path,
    source: CandidateSource,
    recency_rank: usize,
    agent_meta: Option<&AgentBuildEntry>,
    prefs: &Preferences,
) -> Option<RawCandidate> {
    let raw_scene = fs::read(canon_file).ok()?;
    let header: SceneHeader = serde_json::from_slice(&raw_scene).ok()?;

    let mut project_id = header.project_id.trim().to_owned();
    if project_id.is_empty() {
        if let Some(a) = agent_meta
            && !a.project_id.trim().is_empty()
        {
            project_id = a.project_id.trim().to_owned();
        } else if let Some(pid) = prefs.project_id_for(canon_file) {
            project_id = pid.trim().to_owned();
        }
    }

    let folder_name = root
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Atomic Project")
        .to_owned();

    let style_name = read_style_name(root);
    let name = style_name
        .filter(|s| !is_generic_pack_name(s))
        .unwrap_or_else(|| folder_name.clone());

    let mut frames: Vec<String> = header
        .nodes
        .values()
        .filter(|n| n.name.eq_ignore_ascii_case("frame") && n.parent.is_none())
        .filter_map(|n| {
            n.frame_title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .collect();
    frames.sort();
    frames.dedup();
    frames.truncate(MAX_FRAMES_PER_PROJECT);

    let manifest = crate::pages::load_manifest(root);
    let pages: Vec<DiscoveredPage> = manifest
        .pages
        .into_iter()
        .map(|p| DiscoveredPage {
            id: p.id,
            name: p.name,
            kind: p.kind,
            file: p.file,
        })
        .collect();

    let board_sections = read_board_sections(root);
    let threads = read_local_threads(root, &project_id);

    let provider = agent_meta
        .map(|a| a.provider.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let summary = agent_meta
        .map(|a| a.summary.trim())
        .filter(|s| !s.is_empty())
        .map(str::to_owned);

    Some(RawCandidate {
        root: root.to_path_buf(),
        file: canon_file.to_path_buf(),
        canon_file: canon_file.to_path_buf(),
        project_id,
        name,
        folder_name,
        source,
        recency_rank,
        provider,
        summary,
        pages,
        board_sections,
        frames,
        threads,
    })
}

fn read_style_name(root: &Path) -> Option<String> {
    let path = root.join("style.json");
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_STYLE_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    let style: StyleHeader = serde_json::from_slice(&bytes).ok()?;
    let trimmed = style.name.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn is_generic_pack_name(name: &str) -> bool {
    matches!(
        name.trim().to_ascii_lowercase().as_str(),
        "editorial warm"
            | "paper daylight"
            | "paper light"
            | "studio slate"
            | "studio dusk"
            | "atomic brand"
            | "untitled"
            | "default"
            | "atomic"
    )
}

fn read_board_sections(root: &Path) -> Vec<String> {
    let path = root.join("board.json");
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return Vec::new();
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_BOARD_BYTES {
        return Vec::new();
    }
    let Ok(bytes) = fs::read(&path) else {
        return Vec::new();
    };
    let Ok(board) = serde_json::from_slice::<BoardHeader>(&bytes) else {
        return Vec::new();
    };
    let mut titles: Vec<String> = board
        .sections
        .into_iter()
        .map(|s| s.title.trim().to_owned())
        .filter(|t| !t.is_empty())
        .collect();
    titles.sort();
    titles.dedup();
    titles.truncate(MAX_SECTIONS_PER_PROJECT);
    titles
}

fn read_local_threads(root: &Path, project_id: &str) -> Vec<DiscoveredThread> {
    let session_dir = root.join(".atomic-session");
    if fs::symlink_metadata(&session_dir).is_ok_and(|m| m.file_type().is_symlink()) {
        return Vec::new();
    }
    let threads_dir = session_dir.join("threads");
    let Ok(dir_meta) = fs::symlink_metadata(&threads_dir) else {
        return Vec::new();
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.is_dir() {
        return Vec::new();
    }
    let Ok(rd) = fs::read_dir(&threads_dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    files.truncate(MAX_THREAD_FILES);

    let mut collected: Vec<(u64, DiscoveredThread)> = Vec::new();
    for path in files {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_THREAD_BYTES {
            continue;
        }
        let Ok(bytes) = fs::read(&path) else {
            continue;
        };
        let Ok(th) = serde_json::from_slice::<ThreadHeader>(&bytes) else {
            continue;
        };
        let title = th.title.trim();
        let key = th.key.trim();
        if title.is_empty() || key.is_empty() {
            continue;
        }
        if !project_id.is_empty() && th.owner != project_id {
            continue;
        }
        collected.push((
            th.updated_ms,
            DiscoveredThread {
                key: key.to_owned(),
                title: title.chars().take(80).collect(),
                status: if th.status.trim().is_empty() {
                    "active".into()
                } else {
                    th.status.trim().to_owned()
                },
                page_id: th.page_id.filter(|s| !s.trim().is_empty()),
            },
        ));
    }
    collected.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.key.cmp(&b.1.key)));
    collected.truncate(MAX_THREADS_PER_PROJECT);
    collected.into_iter().map(|(_, th)| th).collect()
}

// ---------------------------------------------------------------------------------------------
// Deduplication: preserve distinct projectIds even when names are identical
// ---------------------------------------------------------------------------------------------

fn dedup_candidates(items: Vec<RawCandidate>) -> Vec<RawCandidate> {
    let mut by_path: HashMap<String, RawCandidate> = HashMap::new();
    for item in items {
        let path_key = crate::recent::recent_id_key(&item.canon_file);
        match by_path.get_mut(&path_key) {
            Some(existing) => merge_candidate(existing, item),
            None => {
                by_path.insert(path_key, item);
            }
        }
    }

    let mut by_pid: HashMap<String, RawCandidate> = HashMap::new();
    let mut no_pid: Vec<RawCandidate> = Vec::new();
    for item in by_path.into_values() {
        if item.project_id.is_empty() {
            no_pid.push(item);
        } else {
            let pid_key = item.project_id.to_ascii_lowercase();
            match by_pid.get_mut(&pid_key) {
                Some(existing) => merge_candidate(existing, item),
                None => {
                    by_pid.insert(pid_key, item);
                }
            }
        }
    }

    let mut out: Vec<RawCandidate> = by_pid.into_values().collect();
    out.extend(no_pid);
    out
}

fn merge_candidate(existing: &mut RawCandidate, incoming: RawCandidate) {
    let prefer_incoming = incoming.source.priority() > existing.source.priority()
        || (incoming.source.priority() == existing.source.priority()
            && incoming.recency_rank < existing.recency_rank);
    if prefer_incoming {
        let old_provider = existing.provider.take();
        let old_summary = existing.summary.take();
        *existing = incoming;
        if existing.provider.is_none() {
            existing.provider = old_provider;
        }
        if existing.summary.is_none() {
            existing.summary = old_summary;
        }
    } else {
        if existing.provider.is_none() {
            existing.provider = incoming.provider;
        }
        if existing.summary.is_none() {
            existing.summary = incoming.summary;
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Deterministic scoring & next-step suggestions
// ---------------------------------------------------------------------------------------------

fn score_candidate(
    raw: RawCandidate,
    query: &str,
    pid_filter: Option<&str>,
) -> Option<ProjectCandidate> {
    let mut score = 0i32;
    let mut strength = MatchStrength::Recent;
    let mut reasons: Vec<String> = Vec::new();
    let mut matched_page: Option<&DiscoveredPage> = None;
    let mut matched_board: Option<&str> = None;
    let mut matched_thread: Option<&DiscoveredThread> = None;

    if let Some(pid) = pid_filter {
        if !raw.project_id.is_empty() && raw.project_id.eq_ignore_ascii_case(pid) {
            score += 1000;
            strength = MatchStrength::ExactId;
            reasons.push(format!("exact projectId match ({})", raw.project_id));
        } else {
            return None;
        }
    }

    if !query.is_empty() {
        let q_norm = normalize_text(query);
        let q_tokens = tokenize(query);

        if !raw.project_id.is_empty() && raw.project_id.eq_ignore_ascii_case(query) {
            score += 1000;
            strength = MatchStrength::ExactId;
            reasons.push(format!("exact projectId match ({})", raw.project_id));
        } else if let Some((s, r)) = strong_name_match(query, &raw.name, &raw.folder_name) {
            score += s;
            if strength != MatchStrength::ExactId {
                strength = MatchStrength::StrongName;
            }
            reasons.push(r);
        } else {
            let name_norm = normalize_text(&raw.name);
            let folder_norm = normalize_text(&raw.folder_name);
            let name_tokens = union_tokens(&raw.name, &raw.folder_name);
            if !q_norm.is_empty() && (name_norm.contains(&q_norm) || folder_norm.contains(&q_norm)) {
                score += 220;
                strength = MatchStrength::Partial;
                reasons.push(format!("project name contains '{query}'"));
            } else {
                let overlap = token_overlap_count(&q_tokens, &name_tokens);
                if overlap > 0 {
                    score += 110 * overlap as i32;
                    strength = MatchStrength::Partial;
                    reasons.push(format!("name matches {overlap} query token(s)"));
                }
            }
        }

        // Pages match
        for pg in &raw.pages {
            let pg_norm = normalize_text(&pg.name);
            let pg_id_norm = normalize_text(&pg.id);
            let pg_tokens = union_tokens(&pg.name, &pg.id);
            if !q_norm.is_empty()
                && (pg_norm == q_norm
                    || pg_id_norm == q_norm
                    || pg_norm.contains(&q_norm)
                    || (!q_tokens.is_empty() && all_tokens_match(&q_tokens, &pg_tokens)))
            {
                score += 160;
                if strength == MatchStrength::Recent {
                    strength = MatchStrength::Partial;
                }
                matched_page = Some(pg);
                reasons.push(format!("matching page '{}' ({})", pg.name, pg.kind.label()));
                break;
            }
        }

        // Board sections match
        for sec in &raw.board_sections {
            let sec_norm = normalize_text(sec);
            let sec_tokens = tokenize(sec);
            if !q_norm.is_empty()
                && (sec_norm.contains(&q_norm)
                    || (!q_tokens.is_empty() && token_overlap_count(&q_tokens, &sec_tokens) > 0))
            {
                score += 120;
                if strength == MatchStrength::Recent {
                    strength = MatchStrength::Partial;
                }
                matched_board = Some(sec.as_str());
                reasons.push(format!("matching board section '{sec}'"));
                break;
            }
        }

        // Frames match
        for fr in &raw.frames {
            let fr_norm = normalize_text(fr);
            let fr_tokens = tokenize(fr);
            if !q_norm.is_empty()
                && (fr_norm.contains(&q_norm)
                    || (!q_tokens.is_empty() && token_overlap_count(&q_tokens, &fr_tokens) > 0))
            {
                score += 100;
                if strength == MatchStrength::Recent {
                    strength = MatchStrength::Partial;
                }
                reasons.push(format!("matching frame '{fr}'"));
                break;
            }
        }

        // Local threads match
        for th in &raw.threads {
            let th_norm = normalize_text(&th.title);
            let th_tokens = tokenize(&th.title);
            if !q_norm.is_empty()
                && (th_norm.contains(&q_norm)
                    || (!q_tokens.is_empty() && token_overlap_count(&q_tokens, &th_tokens) > 0))
            {
                score += 95;
                if strength == MatchStrength::Recent {
                    strength = MatchStrength::Partial;
                }
                matched_thread = Some(th);
                reasons.push(format!("matching thread '{}' ({})", th.title, th.status));
                break;
            }
        }

        // Agent summary match
        if let Some(sum) = raw.summary.as_deref() {
            let sum_norm = normalize_text(sum);
            if !q_norm.is_empty() && sum_norm.contains(&q_norm) {
                score += 70;
                if strength == MatchStrength::Recent {
                    strength = MatchStrength::Partial;
                }
                reasons.push("matching recent agent summary".into());
            }
        }

        if score == 0 {
            return None;
        }
    } else if pid_filter.is_none() {
        score = 50 + (raw.source.priority() as i32) * 10 - (raw.recency_rank as i32).min(20);
        let reason = match raw.source {
            CandidateSource::Bound => "bound project".to_owned(),
            CandidateSource::Explicit => "explicitly specified local project".to_owned(),
            CandidateSource::Recent => "recent local project".to_owned(),
            CandidateSource::AgentRecent => match raw.provider.as_deref() {
                Some(p) => format!("recent project built by {p}"),
                None => "recent agent project".to_owned(),
            },
        };
        reasons.push(reason);
    }

    // Small deterministic recency bonus so ties break cleanly.
    score += (raw.source.priority() as i32) * 3 + (15i32 - raw.recency_rank as i32).max(0);

    let (suggested_next, alternatives) =
        build_next_choices(&raw, query, matched_page, matched_board, matched_thread);

    Some(ProjectCandidate {
        project_id: raw.project_id,
        name: raw.name,
        folder_name: raw.folder_name,
        project: raw.root.display().to_string(),
        file: raw.file.display().to_string(),
        source: raw.source,
        score,
        match_strength: strength,
        reasons,
        pages: raw.pages,
        board_sections: raw.board_sections,
        frames: raw.frames,
        threads: raw.threads,
        provider: raw.provider,
        summary: raw.summary,
        suggested_next,
        alternatives,
    })
}

fn build_next_choices(
    raw: &RawCandidate,
    query: &str,
    matched_page: Option<&DiscoveredPage>,
    matched_board: Option<&str>,
    matched_thread: Option<&DiscoveredThread>,
) -> (NextChoice, Vec<NextChoice>) {
    let project_str = raw.root.display().to_string();
    let mut choices: Vec<NextChoice> = Vec::new();

    if let Some(sec) = matched_board {
        choices.push(NextChoice {
            action: "edit_existing_board".into(),
            tool: "atomic_board".into(),
            summary: format!("Inspect or add moodboard references in section '{sec}' of '{}'", raw.name),
            args: json!({ "project": project_str, "action": "inspect" }),
        });
    }

    if let Some(pg) = matched_page {
        choices.push(NextChoice {
            action: "edit_existing_page".into(),
            tool: "atomic_edit".into(),
            summary: format!("Add a canvas frame or edit page '{}' ({}) in '{}'", pg.name, pg.id, raw.name),
            args: json!({ "project": project_str, "page": pg.id, "ops": [] }),
        });
    }

    if let Some(th) = matched_thread {
        let mut open_args = json!({ "project": project_str });
        if let Some(pid) = th.page_id.as_deref() {
            open_args["page"] = Value::String(pid.to_owned());
        }
        choices.push(NextChoice {
            action: "open_thread_in_app".into(),
            tool: "atomic_open".into(),
            summary: format!(
                "Open '{}' in Atomic desktop to view thread '{}' (app-only; no MCP thread write tool)",
                raw.name, th.title
            ),
            args: open_args,
        });
    }

    let q_lower = query.to_ascii_lowercase();
    let wants_style = q_lower.contains("style")
        || q_lower.contains("token")
        || q_lower.contains("palette")
        || q_lower.contains("color")
        || q_lower.contains("font");
    if wants_style {
        choices.push(NextChoice {
            action: "update_style".into(),
            tool: "atomic_edit".into(),
            summary: format!("Update shared style tokens in '{}'", raw.name),
            args: json!({ "project": project_str, "ops": [{ "op": "set_token" }] }),
        });
    }

    // Default primary/alternative reuse choices covering canvas frame, page, moodboard, tokens, and app-only thread.
    if !choices.iter().any(|c| c.action == "edit_existing_page") {
        let first_page = raw.pages.first();
        let page_id = first_page.map(|p| p.id.as_str()).unwrap_or("main");
        let page_name = first_page.map(|p| p.name.as_str()).unwrap_or("Canvas");
        choices.push(NextChoice {
            action: "edit_existing_page".into(),
            tool: "atomic_edit".into(),
            summary: format!("Add a canvas frame or edit page '{}' in '{}'", page_name, raw.name),
            args: json!({ "project": project_str, "page": page_id, "ops": [] }),
        });
    }

    choices.push(NextChoice {
        action: "add_page".into(),
        tool: "atomic_page".into(),
        summary: format!(
            "Add a related page inside '{}' (shares style.json & components)",
            raw.name
        ),
        args: json!({ "project": project_str, "action": "create", "name": "New Page", "kind": "canvas" }),
    });

    if !choices.iter().any(|c| c.action == "edit_existing_board") {
        choices.push(NextChoice {
            action: "edit_existing_board".into(),
            tool: "atomic_board".into(),
            summary: format!("Inspect or add moodboard references/sections in '{}'", raw.name),
            args: json!({ "project": project_str, "action": "inspect" }),
        });
    }

    if !wants_style {
        choices.push(NextChoice {
            action: "update_style".into(),
            tool: "atomic_edit".into(),
            summary: format!("Update shared style tokens in '{}'", raw.name),
            args: json!({ "project": project_str, "ops": [{ "op": "set_token" }] }),
        });
    }

    if let Some(th) = raw.threads.first()
        && !choices.iter().any(|c| c.action == "open_thread_in_app")
    {
        let mut open_args = json!({ "project": project_str });
        if let Some(pid) = th.page_id.as_deref() {
            open_args["page"] = Value::String(pid.to_owned());
        }
        choices.push(NextChoice {
            action: "open_thread_in_app".into(),
            tool: "atomic_open".into(),
            summary: format!(
                "Open '{}' in Atomic desktop to view thread '{}' (app-only; no MCP thread write tool)",
                raw.name, th.title
            ),
            args: open_args,
        });
    }

    let primary = choices.remove(0);
    choices.truncate(4);
    (primary, choices)
}

// ---------------------------------------------------------------------------------------------
// Text normalization & strong-name matching (no generic substring traps)
// ---------------------------------------------------------------------------------------------

pub(crate) fn normalize_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = true;
    for ch in input.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim().to_owned()
}

fn tokenize(input: &str) -> Vec<String> {
    normalize_text(input)
        .split_whitespace()
        .map(str::to_owned)
        .collect()
}

fn meaningful_tokens(input: &str) -> Vec<String> {
    let mut out: Vec<String> = tokenize(input)
        .into_iter()
        .filter(|t| t.len() >= 2 && !is_generic_token(t))
        .collect();
    out.sort();
    out.dedup();
    out
}

fn is_generic_token(tok: &str) -> bool {
    if GENERIC_TOKENS.contains(&tok) {
        return true;
    }
    if !tok.is_empty() && tok.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if tok.len() >= 2
        && tok.as_bytes()[0] == b'v'
        && tok.as_bytes()[1..].iter().all(|b| b.is_ascii_digit())
    {
        return true;
    }
    false
}

fn is_specific_project_name(name: &str) -> bool {
    let norm = normalize_text(name);
    if norm.len() < 3 {
        return false;
    }
    !meaningful_tokens(name).is_empty()
}

fn union_tokens(a: &str, b: &str) -> Vec<String> {
    let mut set: HashSet<String> = tokenize(a).into_iter().collect();
    set.extend(tokenize(b));
    set.into_iter().collect()
}

fn all_tokens_match(needle: &[String], hay: &[String]) -> bool {
    !needle.is_empty()
        && needle
            .iter()
            .all(|nt| hay.iter().any(|ht| ht == nt || ht.starts_with(nt)))
}

fn token_overlap_count(a: &[String], b: &[String]) -> usize {
    let mut seen = HashSet::new();
    let mut count = 0;
    for tok in a {
        if !is_generic_token(tok)
            && tok.len() >= 2
            && b.iter().any(|bt| bt == tok)
            && seen.insert(tok)
        {
            count += 1;
        }
    }
    count
}

/// Evaluates whether `probe` is a strong match against a candidate's display `name` or `folder_name`.
/// Rejects empty strings, <3 char strings, and single generic words.
fn strong_name_match(probe: &str, cand_name: &str, cand_folder: &str) -> Option<(i32, String)> {
    let p_norm = normalize_text(probe);
    if p_norm.len() < 3 {
        return None;
    }
    let p_meaningful = meaningful_tokens(probe);
    if p_meaningful.is_empty() {
        return None;
    }

    for (label, target) in [("name", cand_name), ("folder", cand_folder)] {
        let t_norm = normalize_text(target);
        if t_norm.is_empty() {
            continue;
        }
        if p_norm == t_norm {
            return Some((500, format!("exact project {label} match ('{target}')")));
        }
        let t_meaningful = meaningful_tokens(target);
        if t_meaningful.is_empty() {
            continue;
        }
        // Identical meaningful token set (e.g. "Acme Brand" vs "acme-brand-v2" where "v2" is generic)
        if p_meaningful == t_meaningful && (p_meaningful.len() >= 2 || p_meaningful[0].len() >= 4) {
            return Some((420, format!("strong project {label} match ('{target}')")));
        }
        // Multi-token strong overlap: >= 2 shared meaningful tokens and high containment
        let shared = p_meaningful
            .iter()
            .filter(|t| t_meaningful.contains(t))
            .count();
        let min_len = p_meaningful.len().min(t_meaningful.len());
        let max_len = p_meaningful.len().max(t_meaningful.len());
        if shared >= 2 && (shared == min_len || (shared * 3 >= max_len * 2)) {
            return Some((
                360,
                format!("strong project {label} match ('{target}', {shared} shared tokens)"),
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pack::{Document, editorial_warm};
    use crate::scene::{Node, Scene};
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct FixtureRoot {
        path: PathBuf,
    }

    impl FixtureRoot {
        fn new(label: &str) -> Self {
            let n = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "atomic-lookup-test-{}-{n}-{label}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self { path }
        }
    }

    impl Drop for FixtureRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_fixture_project(
        dir: &Path,
        project_id: &str,
        style_name: &str,
        frame_title: Option<&str>,
    ) -> PathBuf {
        fs::create_dir_all(dir).unwrap();
        let mut scene = Scene::default();
        scene.project_id = project_id.to_owned();
        if let Some(ft) = frame_title {
            let mut f = Node::new("Frame", 0., 0.);
            f.d = "M0 0H800V600H0Z".into();
            f.frame_title = Some(ft.to_owned());
            scene.add(f);
        }
        let atomic_path = dir.join("atomic.json");
        fs::write(&atomic_path, serde_json::to_vec_pretty(&scene).unwrap()).unwrap();
        let mut pack = editorial_warm();
        pack.name = style_name.to_owned();
        let style_path = dir.join("style.json");
        let text = Document::new(&style_path, pack).file_text();
        fs::write(&style_path, text).unwrap();
        atomic_path
    }

    #[test]
    fn normalizes_aliases_dedups_by_id_and_preserves_distinct_ids_with_same_name() {
        let root = FixtureRoot::new("identity");
        let p1_dir = root.path.join("Aurora Brand");
        let p1_file = write_fixture_project(
            &p1_dir,
            "11111111111111111111111111111111",
            "Aurora Brand",
            Some("Hero Poster"),
        );
        // Add a second page, board section, and local thread to p1
        let mut manifest = crate::pages::load_manifest(&p1_dir);
        crate::pages::create_page(
            &p1_dir,
            &mut manifest,
            "Launch Deck",
            PageKind::Deck,
            "11111111111111111111111111111111",
        )
        .unwrap();
        let mut board = crate::moodboard::Board::default();
        board.add_section(0., 0., 400., 300.);
        board.sections[0].title = "Packaging References".into();
        crate::moodboard::save(&p1_dir, &board).unwrap();
        let th_dir = p1_dir.join(".atomic-session").join("threads");
        fs::create_dir_all(&th_dir).unwrap();
        fs::write(
            th_dir.join("th-1.json"),
            r#"{"key":"th-1","owner":"11111111111111111111111111111111","title":"Refine hero typography","status":"active"}"#,
        )
        .unwrap();

        // Duplicate copy of same projectId in another path should dedup to 1 candidate
        let p1_dup_dir = root.path.join("Aurora Alias");
        let p1_dup_file = write_fixture_project(
            &p1_dup_dir,
            "11111111111111111111111111111111",
            "Aurora Brand",
            None,
        );

        // Distinct projectId with the SAME name MUST be preserved!
        let p2_dir = root.path.join("Aurora Brand 2");
        let p2_file = write_fixture_project(
            &p2_dir,
            "22222222222222222222222222222222",
            "Aurora Brand",
            Some("App Shell"),
        );

        // Aliases (page path, style.json, folder) normalize to p1_file
        assert_eq!(
            normalize_project_root_file(&p1_dir.join("pages/launch-deck.json")).unwrap().1,
            p1_file
        );
        assert_eq!(
            normalize_project_root_file(&p1_dir.join("style.json")).unwrap().1,
            p1_file
        );

        let mut prefs = Preferences::default();
        prefs.recent = vec![p1_file.clone(), p1_dup_file, p2_file.clone()];
        prefs.agent_recent = vec![AgentBuildEntry {
            path: p1_dir.join("pages/launch-deck.json"),
            project_id: "11111111111111111111111111111111".into(),
            provider: "Claude".into(),
            summary: "Added launch deck slides".into(),
            ..Default::default()
        }];

        let scope = LookupScope {
            bound_project: None,
            explicit_project: None,
            prefs,
            allow_temp_prefix: Some(root.path.clone()),
            check_bench_env: false,
        };

        let res = discover_projects(
            &scope,
            &LookupQuery {
                query: "Aurora Brand".into(),
                ..Default::default()
            },
        );
        assert!(res.offline);
        assert_eq!(res.ranking_mode, "deterministic");
        assert!(!res.write_consent_inferred);
        assert_eq!(res.candidates.len(), 2, "must dedup same projectId and preserve distinct projectIds");
        let ids: Vec<&str> = res.candidates.iter().map(|c| c.project_id.as_str()).collect();
        assert!(ids.contains(&"11111111111111111111111111111111"));
        assert!(ids.contains(&"22222222222222222222222222222222"));

        let c1 = res
            .candidates
            .iter()
            .find(|c| c.project_id == "11111111111111111111111111111111")
            .unwrap();
        assert_eq!(c1.pages.len(), 2);
        assert_eq!(c1.board_sections, vec!["Packaging References"]);
        assert_eq!(c1.frames, vec!["Hero Poster"]);
        assert_eq!(c1.threads.len(), 1);
        assert_eq!(c1.threads[0].title, "Refine hero typography");

        // Exact projectId lookup returns only that project
        let by_id = discover_projects(
            &scope,
            &LookupQuery {
                query: String::new(),
                project_id: Some("22222222222222222222222222222222".into()),
                limit: None,
            },
        );
        assert_eq!(by_id.candidates.len(), 1);
        assert_eq!(by_id.candidates[0].match_strength, MatchStrength::ExactId);
    }

    #[test]
    fn excludes_missing_scratch_benchmark_ephemeral_history_and_sync_copies() {
        let root = FixtureRoot::new("exclusions");
        let real = write_fixture_project(
            &root.path.join("Solstice Studio"),
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "Solstice Studio",
            None,
        );
        let missing = root.path.join("Ghost Project/atomic.json");
        let scratch = write_fixture_project(
            &root.path.join("scratch/Solstice Studio"),
            "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
            "Solstice Studio",
            None,
        );
        let bench = write_fixture_project(
            &root.path.join("design-bench-v2/Solstice Studio"),
            "cccccccccccccccccccccccccccccccc",
            "Solstice Studio",
            None,
        );
        let history = write_fixture_project(
            &root.path.join(".atomic-history/Solstice Studio"),
            "dddddddddddddddddddddddddddddddd",
            "Solstice Studio",
            None,
        );
        let sync_copy = write_fixture_project(
            &root.path.join("sync-copy/Solstice Studio"),
            "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
            "Solstice Studio",
            None,
        );
        let ephemeral_dir = root.path.join("Ephemeral Run");
        let ephemeral = write_fixture_project(
            &ephemeral_dir,
            "ffffffffffffffffffffffffffffffff",
            "Solstice Studio",
            None,
        );
        crate::recent::write_ephemeral_session_meta(&ephemeral_dir).unwrap();

        let generated_dir = root.path.join("Generated Copy");
        let generated = write_fixture_project(
            &generated_dir,
            "99999999999999999999999999999999",
            "Solstice Studio",
            None,
        );
        fs::create_dir_all(generated_dir.join(".atomic-session")).unwrap();
        fs::write(
            generated_dir.join(".atomic-session/meta.json"),
            r#"{"syncCopy": true}"#,
        )
        .unwrap();

        let mut prefs = Preferences::default();
        prefs.recent = vec![
            real.clone(),
            missing,
            scratch,
            bench,
            history,
            sync_copy,
            ephemeral,
            generated,
        ];
        let scope = LookupScope {
            bound_project: None,
            explicit_project: None,
            prefs,
            allow_temp_prefix: Some(root.path.clone()),
            check_bench_env: false,
        };
        let res = discover_projects(&scope, &LookupQuery::default());
        assert_eq!(res.candidates.len(), 1);
        assert_eq!(res.candidates[0].project_id, "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");

        // Without allow_temp_prefix, system temp dir paths are also excluded
        let strict_scope = LookupScope {
            allow_temp_prefix: None,
            ..scope
        };
        let strict_res = discover_projects(&strict_scope, &LookupQuery::default());
        assert!(strict_res.candidates.is_empty());
    }

    #[test]
    fn duplicate_guard_matches_exact_id_and_strong_names_without_generic_traps() {
        let root = FixtureRoot::new("dup-guard");
        let existing = write_fixture_project(
            &root.path.join("Meridian Brand"),
            "1234567890abcdef1234567890abcdef",
            "Meridian Brand",
            None,
        );
        let mut prefs = Preferences::default();
        prefs.recent = vec![existing];
        let scope = LookupScope {
            bound_project: None,
            explicit_project: None,
            prefs,
            allow_temp_prefix: Some(root.path.clone()),
            check_bench_env: false,
        };

        // Strong name match triggers
        let strong = find_duplicate_project_candidates(
            &scope,
            &root.path.join("Meridian Brand Deck"),
            Some("Meridian Brand"),
            None,
        );
        assert_eq!(strong.len(), 1);
        assert_eq!(strong[0].match_strength, MatchStrength::StrongName);

        // Exact projectId match triggers even with unrelated folder name
        let exact_id = find_duplicate_project_candidates(
            &scope,
            &root.path.join("Completely Other Folder"),
            None,
            Some("1234567890abcdef1234567890abcdef"),
        );
        assert_eq!(exact_id.len(), 1);
        assert_eq!(exact_id[0].match_strength, MatchStrength::ExactId);

        // Generic/empty names NEVER trigger
        for generic in ["", "New Project", "Design", "Brand", "Web App", "My Site"] {
            let hits = find_duplicate_project_candidates(
                &scope,
                &root.path.join(if generic.is_empty() { "app" } else { generic }),
                Some(generic),
                None,
            );
            assert!(hits.is_empty(), "generic name '{generic}' must not trigger duplicate guard");
        }

        // Genuine new project NEVER triggers
        let genuine = find_duplicate_project_candidates(
            &scope,
            &root.path.join("Helios Commerce"),
            Some("Helios Commerce"),
            None,
        );
        assert!(genuine.is_empty());

        // Version/year-only generic names NEVER trigger
        for generic in ["v4", "2026", "Draft 2026", "Concept v12", "Motion Sandbox"] {
            let hits = find_duplicate_project_candidates(
                &scope,
                &root.path.join(generic),
                Some(generic),
                None,
            );
            assert!(hits.is_empty(), "generic name '{generic}' must not trigger duplicate guard");
        }
    }

    #[test]
    fn duplicate_display_names_never_auto_pick_and_next_steps_stay_accurate() {
        let root = FixtureRoot::new("dup-names-choices");
        let p1_dir = root.path.join("Atlas One");
        let p1 = write_fixture_project(
            &p1_dir,
            "11111111111111111111111111111111",
            "Atlas Studio",
            Some("Landing Frame"),
        );
        // Add real thread with private turns/draft and board with sticky body text
        let mut board = crate::moodboard::Board::default();
        board.add_section(0., 0., 400., 300.);
        board.sections[0].title = "Mobile References".into();
        board.add_sticky(20., 20., "#fff2a6");
        board.stickies[0].text = "SECRET_STICKY_BODY_DO_NOT_LEAK".into();
        crate::moodboard::save(&p1_dir, &board).unwrap();

        let th_dir = p1_dir.join(".atomic-session").join("threads");
        fs::create_dir_all(&th_dir).unwrap();
        fs::write(
            th_dir.join("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.json"),
            r#"{"key":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","owner":"11111111111111111111111111111111","title":"Refine motion curve","status":"active","page_id":"main","updated_ms":200,"turns":[["user","PRIVATE_TURN_SECRET"]],"draft":"PRIVATE_DRAFT_SECRET"}"#,
        )
        .unwrap();

        let p2_dir = root.path.join("Atlas Two");
        let p2 = write_fixture_project(
            &p2_dir,
            "22222222222222222222222222222222",
            "Atlas Studio",
            None,
        );

        // Built-in preset name "Studio Dusk" must fall back to folder name, not collide as "Studio Dusk"
        let p3_dir = root.path.join("Cobalt Press");
        let p3 = write_fixture_project(
            &p3_dir,
            "33333333333333333333333333333333",
            "Studio Dusk",
            None,
        );

        let mut prefs = Preferences::default();
        prefs.recent = vec![p1, p2, p3];
        let scope = LookupScope {
            bound_project: None,
            explicit_project: None,
            prefs,
            allow_temp_prefix: Some(root.path.clone()),
            check_bench_env: false,
        };

        let disc = discover_projects(&scope, &LookupQuery::default());
        let serialized = serde_json::to_string(&disc).unwrap();
        assert!(!serialized.contains("SECRET_STICKY_BODY_DO_NOT_LEAK"));
        assert!(!serialized.contains("PRIVATE_TURN_SECRET"));
        assert!(!serialized.contains("PRIVATE_DRAFT_SECRET"));

        let cobalt = disc
            .candidates
            .iter()
            .find(|c| c.project_id == "33333333333333333333333333333333")
            .unwrap();
        assert_eq!(cobalt.name, "Cobalt Press");

        let atlas1 = disc
            .candidates
            .iter()
            .find(|c| c.project_id == "11111111111111111111111111111111")
            .unwrap();
        // Verify next choices: add_page uses atomic_page, board uses atomic_board, thread uses atomic_open with NO fake `thread` arg
        let all_choices: Vec<&NextChoice> = std::iter::once(&atlas1.suggested_next)
            .chain(atlas1.alternatives.iter())
            .collect();
        let add_page = all_choices.iter().find(|c| c.action == "add_page").unwrap();
        assert_eq!(add_page.tool, "atomic_page");
        assert_eq!(add_page.args["action"], "create");
        let board_choice = all_choices.iter().find(|c| c.action == "edit_existing_board").unwrap();
        assert_eq!(board_choice.tool, "atomic_board");
        let thread_choice = all_choices.iter().find(|c| c.action == "open_thread_in_app").unwrap();
        assert_eq!(thread_choice.tool, "atomic_open");
        assert!(thread_choice.args.get("thread").is_none());
        assert!(thread_choice.summary.contains("no MCP thread write"));

        // Duplicated display name returns BOTH candidates and duplicate_guard_choices does NOT auto-pick candidate 0
        let dupes = find_duplicate_project_candidates(
            &scope,
            &root.path.join("Atlas Three"),
            Some("Atlas Studio"),
            None,
        );
        assert_eq!(dupes.len(), 2);
        let choices = duplicate_guard_choices(&dupes, Some("Mobile"));
        let inspect_choices: Vec<&Value> = choices
            .iter()
            .filter(|c| c["choice"] == "inspect_existing_project")
            .collect();
        assert_eq!(inspect_choices.len(), 2);
        assert!(choices.iter().all(|c| c["choice"] != "add_page_in_existing_project"));
        assert!(choices.iter().any(|c| c["choice"] == "create_separate_project"));
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_roots_and_metadata_never_open_unrelated_trees() {
        use std::os::unix::fs::symlink;

        let root = FixtureRoot::new("symlinks");
        let secret_dir = root.path.join("unrelated-secret-tree");
        let secret_file = write_fixture_project(
            &secret_dir,
            "99999999999999999999999999999999",
            "Secret Unrelated Project",
            Some("Secret Frame"),
        );
        let mut secret_board = crate::moodboard::Board::default();
        secret_board.add_section(0., 0., 200., 200.);
        secret_board.sections[0].title = "Secret Section".into();
        crate::moodboard::save(&secret_dir, &secret_board).unwrap();
        let secret_threads = secret_dir.join(".atomic-session").join("threads");
        fs::create_dir_all(&secret_threads).unwrap();
        fs::write(
            secret_threads.join("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.json"),
            r#"{"key":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb","owner":"77777777777777777777777777777777","title":"Secret Thread","status":"active"}"#,
        )
        .unwrap();

        // 1. Symlinked project root directory
        let linked_root = root.path.join("Linked Project");
        symlink(&secret_dir, &linked_root).unwrap();

        // 2. Real project directory with symlinked style.json, board.json, and .atomic-session
        let real_dir = root.path.join("Real Project");
        let real_file = write_fixture_project(
            &real_dir,
            "77777777777777777777777777777777",
            "Editorial Warm",
            Some("Safe Frame"),
        );
        fs::remove_file(real_dir.join("style.json")).unwrap();
        symlink(secret_dir.join("style.json"), real_dir.join("style.json")).unwrap();
        symlink(secret_dir.join("board.json"), real_dir.join("board.json")).unwrap();
        symlink(secret_dir.join(".atomic-session"), real_dir.join(".atomic-session")).unwrap();

        // 3. Symlinked atomic.json
        let linked_scene_dir = root.path.join("Linked Scene");
        fs::create_dir_all(&linked_scene_dir).unwrap();
        symlink(&secret_file, linked_scene_dir.join("atomic.json")).unwrap();

        let mut prefs = Preferences::default();
        prefs.recent = vec![
            linked_root.join("atomic.json"),
            linked_scene_dir.join("atomic.json"),
            real_file,
        ];
        let scope = LookupScope {
            bound_project: None,
            explicit_project: None,
            prefs,
            allow_temp_prefix: Some(root.path.clone()),
            check_bench_env: false,
        };

        let disc = discover_projects(&scope, &LookupQuery::default());
        assert_eq!(disc.candidates.len(), 1, "only the non-symlinked project should be discovered");
        let c = &disc.candidates[0];
        assert_eq!(c.project_id, "77777777777777777777777777777777");
        assert_eq!(c.name, "Real Project", "symlinked style.json must not be read");
        assert!(c.board_sections.is_empty(), "symlinked board.json must not be read");
        assert!(c.threads.is_empty(), "symlinked .atomic-session must not be read");
    }
}
