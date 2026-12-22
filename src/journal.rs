//! Opt-in local per-project step & diff journal (`.atomic-journal/steps.jsonl`).
//!
//! Each MCP commit to a saved, non-ephemeral project folder appends one line: who acted, which
//! tool, what changed (matched by stable `Node.uid`, the same convention as
//! [`crate::branches`]), the lint counts after the step and an `atomic://` deep link. The file
//! is append-only, rotated to `steps.1.jsonl` at about 1 MiB, and never leaves the machine.

use crate::pack::StylePack;
use crate::scene::{Node, Scene};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub(crate) const JOURNAL_DIR: &str = ".atomic-journal";
pub(crate) const STEPS_FILE: &str = "steps.jsonl";
const ROTATED_FILE: &str = "steps.1.jsonl";
/// `steps.jsonl` is rotated once it reaches this size.
pub(crate) const ROTATE_BYTES: u64 = 1024 * 1024;
/// Most uids kept per list in one entry, so a huge import stays a short line.
const MAX_UIDS: usize = 64;

/// One recorded step.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct JournalEntry {
    pub at_ms: u64,
    /// Provider or agent that made the commit (`agent` when unknown).
    pub actor: String,
    /// Commit kind / tool, e.g. `edit`, `create`, `flow_edit`.
    pub tool: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub page: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub summary: String,
    /// `.atomic-history` checkpoint written by the same commit.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub checkpoint: String,
    pub diff: FrameDiff,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lint: Option<LintSummary>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub deeplink: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames_touched: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components_touched: Vec<String>,
}

/// Compact provenance index linking threads to touched pages, frames, and components.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProvenanceSummary {
    pub steps_scanned: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_thread: Vec<ThreadProvenance>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_page: Vec<PageProvenance>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ThreadProvenance {
    pub thread_id: String,
    pub step_count: usize,
    pub last_at_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pages: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageProvenance {
    pub page: String,
    pub step_count: usize,
    pub last_at_ms: u64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub threads: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub frames: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<String>,
}

/// What changed between two scenes, by `Node.uid`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct FrameDiff {
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub added: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    /// Style or content changed (fill, text, effects…), position aside.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub styled: Vec<String>,
    /// Position, size or path changed.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moved: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub tokens: Vec<TokenChange>,
    /// Uid of the frame that holds most of the change, for the deep link.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<String>,
}

impl FrameDiff {
    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.styled.is_empty()
            && self.moved.is_empty()
            && self.tokens.is_empty()
    }
    /// First node a reader would want to look at.
    pub(crate) fn focus_node(&self) -> Option<&str> {
        self.added
            .first()
            .or_else(|| self.styled.first())
            .or_else(|| self.moved.first())
            .map(String::as_str)
    }
}

/// A colour reference that changed on one node.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct TokenChange {
    pub uid: String,
    /// `fill` or `stroke`.
    pub prop: String,
    pub before: String,
    pub after: String,
    /// Whether `after` names a role in the style pack (rather than a raw colour).
    pub token: bool,
}

/// Lint counts after a step, and the change from the step before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct LintSummary {
    pub errors: usize,
    pub warnings: usize,
    pub error_delta: i64,
    pub warning_delta: i64,
}

impl LintSummary {
    /// Counts with deltas against `prev` (zero deltas when there is no earlier step).
    pub(crate) fn after(errors: usize, warnings: usize, prev: Option<&LintSummary>) -> Self {
        let (pe, pw) = prev.map_or((errors, warnings), |p| (p.errors, p.warnings));
        Self {
            errors,
            warnings,
            error_delta: errors as i64 - pe as i64,
            warning_delta: warnings as i64 - pw as i64,
        }
    }
}

/// Keys that describe where a node sits rather than how it looks.
const GEOMETRY_KEYS: [&str; 5] = ["x", "y", "scale", "d", "rotation_deg"];
/// Keys that are bookkeeping, not a visible change.
const IGNORED_KEYS: [&str; 4] = ["uid", "taste_pins", "provenance", "parent"];

fn split(n: &Node) -> (serde_json::Value, serde_json::Value) {
    let mut style = serde_json::to_value(n).unwrap_or_default();
    let mut geom = serde_json::Map::new();
    if let Some(map) = style.as_object_mut() {
        for k in GEOMETRY_KEYS {
            if let Some(v) = map.remove(k) {
                geom.insert(k.to_owned(), v);
            }
        }
        for k in IGNORED_KEYS {
            map.remove(k);
        }
    }
    (style, serde_json::Value::Object(geom))
}

fn is_token(pack: &StylePack, value: &str) -> bool {
    pack.palette.get(value).is_some()
}

fn push_capped(list: &mut Vec<String>, uid: &str) {
    if list.len() < MAX_UIDS {
        list.push(uid.to_owned());
    }
}

fn push_unique_capped(list: &mut Vec<String>, val: &str) {
    if !val.is_empty() && list.len() < MAX_UIDS && !list.iter().any(|s| s == val) {
        list.push(val.to_owned());
    }
}

/// Collects touched frame UIDs (touched frames + ancestor frames of touched nodes) and
/// touched component IDs (instances on touched nodes + added/removed/modified `scene.components`).
pub(crate) fn collect_touched_targets(
    before: &Scene,
    after: &Scene,
    diff: &FrameDiff,
) -> (Vec<String>, Vec<String>) {
    let mut frames: Vec<String> = Vec::new();
    let mut components: Vec<String> = Vec::new();

    fn by_uid(s: &Scene) -> HashMap<&str, crate::scene::Id> {
        s.nodes
            .iter()
            .filter_map(|(id, n)| n.uid.as_deref().map(|u| (u, id)))
            .collect()
    }
    let inspect_node = |s: &Scene,
                        start: crate::scene::Id,
                        frames: &mut Vec<String>,
                        components: &mut Vec<String>| {
        if let Some(inst) = s.nodes.get(start).and_then(|n| n.instance.as_ref()) {
            push_unique_capped(components, &inst.component_id);
        }
        let mut cur = Some(start);
        let mut hops = 0usize;
        while let Some(id) = cur {
            if hops > 64 {
                break;
            }
            hops += 1;
            let Some(n) = s.nodes.get(id) else { break };
            if n.is_frame()
                && let Some(u) = n.uid.as_deref()
            {
                push_unique_capped(frames, u);
            }
            cur = n.parent;
        }
    };

    let after_map = by_uid(after);
    for uid in diff
        .added
        .iter()
        .chain(diff.styled.iter())
        .chain(diff.moved.iter())
    {
        if let Some(&id) = after_map.get(uid.as_str()) {
            inspect_node(after, id, &mut frames, &mut components);
        }
    }
    let before_map = by_uid(before);
    for uid in &diff.removed {
        if let Some(&id) = before_map.get(uid.as_str()) {
            inspect_node(before, id, &mut frames, &mut components);
        }
    }

    let before_comps: HashMap<&str, _> = before
        .components
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    let after_comps: HashMap<&str, _> = after
        .components
        .iter()
        .map(|c| (c.id.as_str(), c))
        .collect();
    for c in &after.components {
        match before_comps.get(c.id.as_str()) {
            Some(prev) if *prev == c => {}
            _ => push_unique_capped(&mut components, &c.id),
        }
    }
    for c in &before.components {
        if !after_comps.contains_key(c.id.as_str()) {
            push_unique_capped(&mut components, &c.id);
        }
    }

    (frames, components)
}

/// Diffs two scenes by `Node.uid`. Nodes without a uid can't be matched and are left out.
pub(crate) fn diff_scenes_by_uid(before: &Scene, after: &Scene, pack: &StylePack) -> FrameDiff {
    let by_uid = |s: &Scene| -> HashMap<String, crate::scene::Id> {
        s.nodes
            .iter()
            .filter_map(|(id, n)| n.uid.clone().map(|u| (u, id)))
            .collect()
    };
    let old = by_uid(before);
    let mut diff = FrameDiff::default();
    let mut frame_hits: HashMap<String, usize> = HashMap::new();
    let mut hit = |s: &Scene, id: crate::scene::Id| {
        let Some(n) = s.nodes.get(id) else { return };
        let frame = if n.is_frame() { Some(n) } else { n.parent.and_then(|p| s.nodes.get(p)) };
        if let Some(u) = frame.and_then(|f| f.uid.clone()) {
            *frame_hits.entry(u).or_default() += 1;
        }
    };
    for &id in &after.order {
        let Some(n) = after.nodes.get(id) else { continue };
        let Some(uid) = n.uid.as_deref() else { continue };
        let Some(prev) = old.get(uid).and_then(|&pid| before.nodes.get(pid)) else {
            push_capped(&mut diff.added, uid);
            hit(after, id);
            continue;
        };
        if prev == n {
            continue;
        }
        let (ps, pg) = split(prev);
        let (ns, ng) = split(n);
        if ps != ns {
            push_capped(&mut diff.styled, uid);
            hit(after, id);
        }
        if pg != ng {
            push_capped(&mut diff.moved, uid);
            hit(after, id);
        }
        if prev.fill != n.fill && diff.tokens.len() < MAX_UIDS {
            diff.tokens.push(TokenChange {
                uid: uid.to_owned(),
                prop: "fill".into(),
                before: prev.fill.clone(),
                after: n.fill.clone(),
                token: is_token(pack, &n.fill),
            });
        }
        let (pc, nc) = (prev.stroke.as_ref().map(|s| &s.color), n.stroke.as_ref().map(|s| &s.color));
        if pc != nc && diff.tokens.len() < MAX_UIDS {
            let after_c = nc.cloned().unwrap_or_default();
            diff.tokens.push(TokenChange {
                uid: uid.to_owned(),
                prop: "stroke".into(),
                before: pc.cloned().unwrap_or_default(),
                token: is_token(pack, &after_c),
                after: after_c,
            });
        }
    }
    let new: std::collections::HashSet<&str> = after.nodes.values().filter_map(|n| n.uid.as_deref()).collect();
    for &id in &before.order {
        if let Some(uid) = before.nodes.get(id).and_then(|n| n.uid.as_deref())
            && !new.contains(uid)
        {
            push_capped(&mut diff.removed, uid);
        }
    }
    diff.frame = frame_hits
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
        .map(|(u, _)| u);
    diff
}

pub(crate) fn journal_dir(project_dir: &Path) -> PathBuf {
    project_dir.join(JOURNAL_DIR)
}

/// Appends `entry` to `<project>/.atomic-journal/steps.jsonl`, rotating first when the file
/// has reached [`ROTATE_BYTES`].
pub(crate) fn append_step(project_dir: &Path, entry: &JournalEntry) -> Result<(), String> {
    let dir = crate::encoding::ensure_non_symlink_dir(project_dir, Path::new(JOURNAL_DIR))?;
    let path = dir.join(STEPS_FILE);
    let rotated = dir.join(ROTATED_FILE);
    crate::encoding::reject_symlink_chain(project_dir, &path)?;
    crate::encoding::reject_symlink_chain(project_dir, &rotated)?;
    if fs::symlink_metadata(&path).is_ok_and(|m| !m.file_type().is_symlink() && m.len() >= ROTATE_BYTES) {
        fs::rename(&path, &rotated).map_err(|e| e.to_string())?;
    }
    let mut line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
    line.push('\n');
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    f.write_all(line.as_bytes()).map_err(|e| e.to_string())
}

const TAIL_CHUNK_BYTES: u64 = 16 * 1024;

/// Reads up to `limit - out.len()` valid [`JournalEntry`] lines from the end of `path`,
/// pushing them newest-first into `out` without loading the entire file.
fn read_tail_entries(path: &Path, limit: usize, out: &mut Vec<JournalEntry>) {
    if out.len() >= limit {
        return;
    }
    let Ok(meta) = fs::symlink_metadata(path) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return;
    }
    let Ok(mut file) = fs::File::open(path) else {
        return;
    };
    let Ok(mut pos) = file.seek(SeekFrom::End(0)) else {
        return;
    };
    let mut carry: Vec<u8> = Vec::new();
    while pos > 0 && out.len() < limit {
        let chunk_len = pos.min(TAIL_CHUNK_BYTES);
        pos -= chunk_len;
        if file.seek(SeekFrom::Start(pos)).is_err() {
            return;
        }
        let mut buf = vec![0u8; chunk_len as usize];
        if file.read_exact(&mut buf).is_err() {
            return;
        }
        if !carry.is_empty() {
            buf.extend_from_slice(&carry);
            carry.clear();
        }
        let complete = if pos > 0 {
            if let Some(first_nl) = buf.iter().position(|&b| b == b'\n') {
                carry.extend_from_slice(&buf[..first_nl]);
                &buf[first_nl + 1..]
            } else {
                carry = buf;
                continue;
            }
        } else {
            &buf[..]
        };
        for raw_line in complete.rsplit(|&b| b == b'\n') {
            if raw_line.is_empty() {
                continue;
            }
            if let Ok(text) = std::str::from_utf8(raw_line) {
                let trimmed = text.trim();
                if !trimmed.is_empty()
                    && let Ok(entry) = serde_json::from_str::<JournalEntry>(trimmed)
                {
                    out.push(entry);
                    if out.len() >= limit {
                        return;
                    }
                }
            }
        }
    }
}

/// Up to `limit` most recent steps, newest first. Unreadable lines are skipped.
pub(crate) fn read_recent_steps(project_dir: &Path, limit: usize) -> Vec<JournalEntry> {
    if limit == 0 {
        return Vec::new();
    }
    let dir = journal_dir(project_dir);
    let mut out = Vec::with_capacity(limit.min(64));
    read_tail_entries(&dir.join(STEPS_FILE), limit, &mut out);
    if out.len() < limit {
        read_tail_entries(&dir.join(ROTATED_FILE), limit, &mut out);
    }
    out
}

/// Deep link for a step: the project, page, busiest frame and first changed node.
pub(crate) fn step_deeplink(project_dir: &Path, page: &str, diff: &FrameDiff) -> String {
    crate::recent::format_atomic_deeplink(
        project_dir,
        &crate::recent::DeepLink {
            page: Some(page),
            frame: diff.frame.as_deref(),
            node: diff.focus_node(),
            ..Default::default()
        },
    )
}

/// Builds and appends the step for one MCP commit. `before` is the scene on disk before the
/// write (`None` for a new file). Errors are returned for the caller to ignore: the journal
/// never blocks a commit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn record_commit(
    project_dir: &Path,
    before: Option<&Scene>,
    after: &Scene,
    pack: &StylePack,
    actor: &str,
    tool: &str,
    page: &str,
    summary: &str,
    checkpoint: &str,
    thread_id: Option<&str>,
) -> Result<(), String> {
    let empty = Scene::default();
    let prev_scene = before.unwrap_or(&empty);
    let diff = diff_scenes_by_uid(prev_scene, after, pack);
    let (frames_touched, components_touched) = collect_touched_targets(prev_scene, after, &diff);
    let resolved_thread = thread_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            std::env::var("ATOMIC_THREAD_ID")
                .ok()
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
        });
    let report = crate::lint::check(after, pack);
    let prev = read_recent_steps(project_dir, 1).into_iter().next().and_then(|e| e.lint);
    let entry = JournalEntry {
        at_ms: crate::encoding::now_ms(),
        actor: if actor.trim().is_empty() { "agent".into() } else { actor.to_owned() },
        tool: tool.to_owned(),
        page: page.to_owned(),
        summary: summary.to_owned(),
        checkpoint: checkpoint.to_owned(),
        deeplink: step_deeplink(project_dir, page, &diff),
        lint: Some(LintSummary::after(report.error_count, report.warning_count, prev.as_ref())),
        diff,
        thread_id: resolved_thread,
        frames_touched,
        components_touched,
    };
    append_step(project_dir, &entry)
}

/// Groups recent journaled steps by `thread_id` and by `page` so callers can see which
/// threads touched which pages, frames, and components.
pub(crate) fn summarize_provenance(root: &Path, limit: usize) -> ProvenanceSummary {
    let steps = read_recent_steps(root, limit);
    let mut threads: HashMap<String, ThreadProvenance> = HashMap::new();
    let mut pages: HashMap<String, PageProvenance> = HashMap::new();

    for step in &steps {
        let mut step_frames: Vec<&str> = step.frames_touched.iter().map(String::as_str).collect();
        if let Some(f) = step.diff.frame.as_deref()
            && !step_frames.contains(&f)
        {
            step_frames.push(f);
        }

        if let Some(tid) = step.thread_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            let entry = threads.entry(tid.to_owned()).or_insert_with(|| ThreadProvenance {
                thread_id: tid.to_owned(),
                ..Default::default()
            });
            entry.step_count += 1;
            entry.last_at_ms = entry.last_at_ms.max(step.at_ms);
            push_unique_capped(&mut entry.actors, &step.actor);
            push_unique_capped(&mut entry.pages, &step.page);
            for f in &step_frames {
                push_unique_capped(&mut entry.frames, f);
            }
            for c in &step.components_touched {
                push_unique_capped(&mut entry.components, c);
            }
        }

        let page_key = step.page.trim();
        if !page_key.is_empty() {
            let entry = pages.entry(page_key.to_owned()).or_insert_with(|| PageProvenance {
                page: page_key.to_owned(),
                ..Default::default()
            });
            entry.step_count += 1;
            entry.last_at_ms = entry.last_at_ms.max(step.at_ms);
            if let Some(tid) = step.thread_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                push_unique_capped(&mut entry.threads, tid);
            }
            for f in &step_frames {
                push_unique_capped(&mut entry.frames, f);
            }
            for c in &step.components_touched {
                push_unique_capped(&mut entry.components, c);
            }
        }
    }

    let mut by_thread: Vec<ThreadProvenance> = threads.into_values().collect();
    by_thread.sort_by(|a, b| {
        b.last_at_ms
            .cmp(&a.last_at_ms)
            .then_with(|| a.thread_id.cmp(&b.thread_id))
    });
    let mut by_page: Vec<PageProvenance> = pages.into_values().collect();
    by_page.sort_by(|a, b| {
        b.last_at_ms
            .cmp(&a.last_at_ms)
            .then_with(|| a.page.cmp(&b.page))
    });

    ProvenanceSummary {
        steps_scanned: steps.len(),
        by_thread,
        by_page,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Node;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("atomic-journal-{tag}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&d).unwrap();
        d
    }

    fn node(kind: &str, uid: &str) -> Node {
        let mut n = Node::new(kind, 0.0, 0.0);
        n.uid = Some(uid.into());
        n
    }

    #[test]
    fn diff_matches_nodes_by_uid() {
        let pack = crate::pack::editorial_warm();
        let mut before = Scene::default();
        let f = before.add(node("Frame", "frame-1"));
        let mut a = node("Rect", "a");
        a.parent = Some(f);
        before.add(a);
        before.add(node("Rect", "gone"));
        before.add(node("Rect", "moved"));

        let mut after = before.clone();
        let ids: HashMap<String, crate::scene::Id> =
            after.nodes.iter().map(|(id, n)| (n.uid.clone().unwrap(), id)).collect();
        after.nodes[ids["a"]].fill = "ink".into();
        after.nodes[ids["moved"]].x += 10.0;
        let gone = ids["gone"];
        after.nodes.remove(gone);
        after.order.retain(|&i| i != gone);
        let mut b = node("Rect", "b");
        b.parent = Some(ids["frame-1"]);
        after.add(b);

        let d = diff_scenes_by_uid(&before, &after, &pack);
        assert_eq!(d.added, vec!["b"]);
        assert_eq!(d.removed, vec!["gone"]);
        assert_eq!(d.styled, vec!["a"]);
        assert_eq!(d.moved, vec!["moved"]);
        assert_eq!(d.tokens.len(), 1);
        assert_eq!(d.tokens[0].after, "ink");
        assert!(d.tokens[0].token);
        assert_eq!(d.frame.as_deref(), Some("frame-1"));
        assert_eq!(d.focus_node(), Some("b"));
        assert!(diff_scenes_by_uid(&after, &after, &pack).is_empty());
    }

    #[test]
    fn append_read_and_rotate() {
        let dir = tmp("rotate");
        assert!(read_recent_steps(&dir, 5).is_empty());
        for i in 0..3 {
            let e = JournalEntry { actor: "codex".into(), tool: format!("t{i}"), ..Default::default() };
            append_step(&dir, &e).unwrap();
        }
        let got = read_recent_steps(&dir, 2);
        assert_eq!(got.iter().map(|e| e.tool.as_str()).collect::<Vec<_>>(), vec!["t2", "t1"]);

        // Force a rotation: the full file moves to steps.1.jsonl and reads still see it.
        let path = journal_dir(&dir).join(STEPS_FILE);
        let f = fs::OpenOptions::new().write(true).open(&path).unwrap();
        f.set_len(ROTATE_BYTES).unwrap();
        drop(f);
        append_step(&dir, &JournalEntry { tool: "t3".into(), ..Default::default() }).unwrap();
        assert!(journal_dir(&dir).join(ROTATED_FILE).is_file());
        assert!(fs::metadata(&path).unwrap().len() < 1024);
        let got = read_recent_steps(&dir, 10);
        assert_eq!(got.first().map(|e| e.tool.as_str()), Some("t3"));
        assert!(got.iter().any(|e| e.tool == "t0"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn deeplink_carries_page_frame_and_node() {
        let dir = tmp("link");
        let diff = FrameDiff { added: vec!["n 1".into()], frame: Some("f1".into()), ..Default::default() };
        let url = step_deeplink(&dir, "launch-deck", &diff);
        assert!(url.starts_with("atomic://open?path="));
        let req = crate::recent::parse_atomic_url(&url).unwrap();
        assert_eq!(req.page.as_deref(), Some("launch-deck"));
        assert_eq!(req.frame.as_deref(), Some("f1"));
        assert_eq!(req.node.as_deref(), Some("n 1"));
        assert!(!step_deeplink(&dir, "main", &FrameDiff::default()).contains("page="));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_commit_tracks_lint_delta() {
        let dir = tmp("record");
        let pack = crate::pack::editorial_warm();
        let mut s = Scene::default();
        s.add(node("Frame", "f"));
        record_commit(&dir, None, &s, &pack, "", "create", "main", "first", "ck1", None).unwrap();
        let before = s.clone();
        s.add(node("Rect", "r"));
        record_commit(&dir, Some(&before), &s, &pack, "claude", "edit", "main", "", "ck2", None).unwrap();
        let steps = read_recent_steps(&dir, 5);
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1].actor, "agent");
        assert_eq!(steps[0].diff.added, vec!["r"]);
        let (a, b) = (steps[0].lint.unwrap(), steps[1].lint.unwrap());
        assert_eq!(a.error_delta, a.errors as i64 - b.errors as i64);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn record_commit_persists_provenance_and_summarizes_threads() {
        let dir = tmp("provenance");
        let pack = crate::pack::editorial_warm();

        // Legacy step without threadId/framesTouched/componentsTouched still parses cleanly.
        let legacy_dir = journal_dir(&dir);
        fs::create_dir_all(&legacy_dir).unwrap();
        fs::write(
            legacy_dir.join(STEPS_FILE),
            "{\"atMs\":10,\"actor\":\"codex\",\"tool\":\"edit\",\"page\":\"main\",\"diff\":{\"added\":[\"n0\"]}}\n",
        )
        .unwrap();

        let mut s = Scene::default();
        let f = s.add(node("Frame", "frame-hero"));
        let mut child = node("Rect", "btn-1");
        child.parent = Some(f);
        child.instance = Some(crate::components::InstanceBinding {
            component_id: "comp-cta".into(),
            synced_rev: 1,
            props: Default::default(),
            overrides: Default::default(),
            declared_break: None,
        });
        s.add(child);
        record_commit(
            &dir,
            None,
            &s,
            &pack,
            "claude",
            "mcp-create",
            "main",
            "hero pass",
            "ck1",
            Some("thread-alpha"),
        )
        .unwrap();

        // Second step on a sibling page with another thread and a modified component definition.
        let mut s2 = Scene::default();
        s2.add(node("Frame", "frame-guide"));
        s2.components.push(crate::components::ComponentDef {
            id: "comp-badge".into(),
            name: "Badge".into(),
            rev: 1,
            frame_class: None,
            code_link: None,
            disqualifier: None,
            props: Vec::new(),
            variants: Vec::new(),
            slots: Vec::new(),
            transitions: Vec::new(),
            template: Vec::new(),
        });
        record_commit(
            &dir,
            None,
            &s2,
            &pack,
            "gemini",
            "mcp-edit",
            "brand-guide",
            "badge spec",
            "ck2",
            Some("thread-beta"),
        )
        .unwrap();

        let raw = fs::read_to_string(legacy_dir.join(STEPS_FILE)).unwrap();
        assert!(raw.contains("\"threadId\":\"thread-alpha\""), "{raw}");
        assert!(raw.contains("\"framesTouched\":[\"frame-hero\"]"), "{raw}");
        assert!(raw.contains("\"componentsTouched\":[\"comp-cta\"]"), "{raw}");
        assert!(raw.contains("\"componentsTouched\":[\"comp-badge\"]"), "{raw}");

        let summary = summarize_provenance(&dir, 20);
        assert_eq!(summary.steps_scanned, 3);
        assert_eq!(summary.by_thread.len(), 2);
        let alpha = summary
            .by_thread
            .iter()
            .find(|t| t.thread_id == "thread-alpha")
            .unwrap();
        assert_eq!(alpha.pages, vec!["main"]);
        assert_eq!(alpha.frames, vec!["frame-hero"]);
        assert_eq!(alpha.components, vec!["comp-cta"]);

        let beta = summary
            .by_thread
            .iter()
            .find(|t| t.thread_id == "thread-beta")
            .unwrap();
        assert_eq!(beta.pages, vec!["brand-guide"]);
        assert_eq!(beta.frames, vec!["frame-guide"]);
        assert_eq!(beta.components, vec!["comp-badge"]);

        let main_page = summary.by_page.iter().find(|p| p.page == "main").unwrap();
        assert_eq!(main_page.step_count, 2);
        assert_eq!(main_page.threads, vec!["thread-alpha"]);
        assert_eq!(main_page.frames, vec!["frame-hero"]);
        assert_eq!(main_page.components, vec!["comp-cta"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tail_read_handles_multi_chunk_utf8_corrupt_lines_and_rotated_fallback() {
        let dir = std::env::temp_dir().join(format!("atomic-journal-tail-{}", uuid::Uuid::new_v4()));
        let jdir = journal_dir(&dir);
        fs::create_dir_all(&jdir).unwrap();

        // Populate rotated file with 2 older steps.
        let mut rotated = String::new();
        for i in 0..2u64 {
            let e = JournalEntry {
                at_ms: i,
                actor: "agent".into(),
                tool: "mcp-edit".into(),
                summary: format!("rotated-{i}"),
                ..Default::default()
            };
            rotated.push_str(&serde_json::to_string(&e).unwrap());
            rotated.push('\n');
        }
        fs::write(jdir.join(ROTATED_FILE), rotated).unwrap();

        // Populate current steps.jsonl > 32 KiB so reverse chunking crosses multiple 16 KiB boundaries,
        // including multi-byte UTF-8 and a corrupted line near the end.
        let mut current = String::new();
        let pad = "é".repeat(120);
        for i in 10..210u64 {
            let e = JournalEntry {
                at_ms: i,
                actor: "agent".into(),
                tool: "mcp-edit".into(),
                summary: format!("step-{i}-{pad}"),
                ..Default::default()
            };
            current.push_str(&serde_json::to_string(&e).unwrap());
            current.push('\n');
            if i == 207 {
                current.push_str("{corrupt json line\n");
            }
        }
        assert!(current.len() > (TAIL_CHUNK_BYTES as usize) * 2);
        fs::write(jdir.join(STEPS_FILE), current).unwrap();

        assert!(read_recent_steps(&dir, 0).is_empty());

        let last3 = read_recent_steps(&dir, 3);
        assert_eq!(last3.len(), 3);
        assert_eq!(last3[0].at_ms, 209);
        assert_eq!(last3[1].at_ms, 208);
        assert_eq!(last3[2].at_ms, 207);
        assert!(last3[0].summary.starts_with("step-209-é"));

        // Requesting more than current file's 200 entries falls back into steps.1.jsonl.
        let all = read_recent_steps(&dir, 205);
        assert_eq!(all.len(), 202);
        assert_eq!(all.first().unwrap().at_ms, 209);
        assert_eq!(all[199].at_ms, 10);
        assert_eq!(all[200].at_ms, 1);
        assert_eq!(all[201].at_ms, 0);

        let _ = fs::remove_dir_all(&dir);
    }
}
