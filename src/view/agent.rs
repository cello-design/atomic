//! Opt-in per-request exchange for local agents. No tool commands or paths in replies.
use super::*;
pub(super) mod alternative;
mod jobs;
mod presence;
pub(super) use jobs::{Kind as RunKind, launch, recover, target_name};
pub(super) use presence::{acknowledge as acknowledge_ready, badge, review};
pub(crate) use jobs::worker;
use crate::finish::Finish;
use crate::scene::{Id, Node};
use kurbo::{BezPath, PathEl, Shape as _};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{
        OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// The hook runs in the project folder, and `cmd.exe` normally looks there for programs before it
/// looks in PATH. The variable turns that off, so a project can't bring its own `claude.exe`.
fn windows_hook_command(hook: &str) -> std::process::Command {
    let mut c = std::process::Command::new("cmd.exe");
    c.args(["/C", hook]).env("NoDefaultCurrentDirectoryInExePath", "1");
    c
}

const MAX_REPLY_BYTES: u64 = 512 * 1024;
const REPLY_GRACE: Duration = Duration::from_millis(500);
const POLL_INTERVAL: Duration = Duration::from_millis(120);
const GRACE_POLL_INTERVAL: Duration = Duration::from_millis(150);

const CACHEDIR_TAG: &str = "\
Signature: 8a477f597d28d172789f06886806bc55
# This file is a cache directory tag created by atomic.
# Ephemeral local agent/session files; safe to delete.
";

static REQUEST_SEQ: AtomicU64 = AtomicU64::new(1);

fn next_request_id() -> String {
    let seq = REQUEST_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}-{nanos}-{seq}", std::process::id())
}

fn ensure_ephemeral_session_dir(session_dir: &Path) -> std::io::Result<()> {
    fs::create_dir_all(session_dir)?;
    let gitignore = session_dir.join(".gitignore");
    if !gitignore.exists() {
        atomic_write(&gitignore, b"*\n")?;
    }
    let cache_tag = session_dir.join("CACHEDIR.TAG");
    if !cache_tag.exists() {
        atomic_write(&cache_tag, CACHEDIR_TAG.as_bytes())?;
    }
    Ok(())
}

#[derive(Serialize)]
struct Target<'a> {
    target: usize,
    layer: &'a Node,
}
#[derive(Serialize)]
struct Request<'a> {
    version: u8,
    request: String,
    prompt: &'a str,
    targets: Vec<Target<'a>>,
    cursor: [f64; 2],
    allowed: &'static str,
}
#[derive(Serialize)]
struct CancelMarker<'a> {
    version: u8,
    request: &'a str,
    cancelled: bool,
}
#[derive(Deserialize, Serialize, Clone, Debug)]
#[serde(tag = "op", rename_all = "snake_case")]
pub(super) enum SceneOp {
    Align { kind: crate::arrangement::Align },
    Tidy { gap: f64 },
    Swap,
    MatchSize { width: bool, height: bool },
    WrapFrame { auto_layout: bool, axis: Option<crate::arrangement::Axis> },
    Group { ungroup: bool },
    Duplicate { finish: Option<Finish>, fill: Option<String> },
    Rename { name: String },
    Reorder { up: bool, extreme: bool },
    Delete,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    request: String,
    summary: String,
    #[serde(default)]
    edits: Vec<Edit>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    scene_op: Option<SceneOp>,
}
#[derive(Deserialize, Serialize, Default)]
#[serde(deny_unknown_fields)]
struct Edit {
    target: usize,
    fill: Option<String>,
    blend: Option<String>,
    finish: Option<Finish>,
    shimmer: Option<bool>,
    move_by: Option<[f64; 2]>,
    scale: Option<f64>,
    path: Option<String>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}
struct BadReply {
    first_seen: Instant,
    stamp: FileStamp,
}
pub(super) struct Pending {
    run: jobs::Run,
    request: String,
    selection: Vec<Id>,
    targets: Vec<Id>,
    original: Vec<Vec<u8>>,
    file: PathBuf,
    reply: Option<Reply>,
    auto_apply: bool,
    try_copy: bool,
    bad_reply: Option<BadReply>,
    #[cfg(test)]
    parse_attempts: usize,
}
impl Pending {
    pub(super) fn wipe(&self)->Option<f32>{(self.run.wipe>0.).then_some(self.run.wipe)}
    pub(super) fn set_wipe(&mut self,start:bool,dx:f32){
        if start { self.run.initial=self.run.wipe; }
        self.run.wipe=(self.run.initial+dx).clamp(0.04,0.96);
    }
    pub(super) fn on_device(&self) -> bool { self.run.kind != RunKind::Bridge }
    pub(super) fn response_only(&self) -> bool {
        self.reply
            .as_ref()
            .is_some_and(|r| r.edits.is_empty() && r.scene_op.is_none())
    }
    pub(super) fn target(&self) -> &str { &self.run.name }
    #[cfg(test)]
    pub(super) fn path(&self) -> &Path { &self.file }
    pub(super) fn unread(&self)->bool {self.run.unread}
    pub(super) fn mark_read(&mut self){ self.run.unread=false; }
    pub(super) fn title(&self) -> String {
        self.reply
            .as_ref()
            .map(|r| r.summary.clone())
            .unwrap_or_else(|| "Waiting for a local agent".into())
    }
    pub(super) fn ready(&self) -> bool {
        self.reply.is_some()
    }
    pub(super) fn auto_apply(&self) -> bool {
        self.auto_apply
    }
    pub(super) fn target_count(&self) -> usize {
        self.targets.len()
    }
    pub(super) fn can_reselect(&self, s: &State) -> bool {
        self.selection != s.editor.selection() && targets_intact(&s.editor, self)
    }
}
fn bytes(n: &Node) -> Vec<u8> {
    serde_json::to_vec(n).unwrap_or_default()
}
fn scoped_targets(scene: &crate::scene::Scene, selection: &[Id]) -> Option<Vec<Id>> {
    if selection.is_empty() || !scene.order.iter().all(|id| scene.nodes.contains_key(*id)) {
        return None;
    }
    let mut targets = Vec::with_capacity(selection.len());
    let mut seen = HashSet::with_capacity(selection.len());
    let mut frames = Vec::new();
    for &id in selection {
        let node = scene.nodes.get(id)?;
        if !seen.insert(id) {
            return None;
        }
        if node.is_frame() {
            frames.push(id);
        }
        targets.push(id);
    }
    if !frames.is_empty() {
        for id in scene.scope(&frames) {
            if seen.insert(id) {
                targets.push(id);
            }
        }
    }
    if targets.iter().any(|&id| {
        let node = &scene.nodes[id];
        node.parent
            .is_some_and(|parent| !scene.nodes.get(parent).is_some_and(Node::is_frame))
    }) {
        return None;
    }
    Some(targets)
}
fn targets_intact(e: &editor::Editor, p: &Pending) -> bool {
    if p.selection.is_empty() || p.targets.is_empty() || p.targets.len() != p.original.len() {
        return false;
    }
    let Some(current) = scoped_targets(&e.scene, &p.selection) else {
        return false;
    };
    if current != p.targets {
        return false;
    }
    let mut seen = HashSet::with_capacity(p.targets.len());
    p.targets.iter().zip(&p.original).all(|(&id, orig)| {
        seen.insert(id) && e.scene.nodes.get(id).is_some_and(|n| bytes(n) == *orig)
    })
}
fn write_cancel_marker(p: &Pending) {
    jobs::retire(p);
    let Some(dir) = p
        .file
        .parent()
        .filter(|d| !d.as_os_str().is_empty() && d.is_dir())
    else {
        return;
    };
    let marker = CancelMarker {
        version: 1,
        request: &p.request,
        cancelled: true,
    };
    if let Ok(bytes) = serde_json::to_vec_pretty(&marker) {
        let _ = atomic_write(&dir.join("cancel.json"), &bytes);
    }
}
fn allowed_instructions() -> &'static str {
    static ALLOWED: OnceLock<String> = OnceLock::new();
    ALLOWED.get_or_init(|| {
        let finishes = Finish::STUDIO
            .iter()
            .chain(Finish::COLLECTIONS.iter().flat_map(|group| group.iter()))
            .filter_map(|finish| {
                serde_json::to_value(finish)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
            })
            .collect::<Vec<_>>()
            .join("/");
        format!(
            "Write reply.json beside request.json (prefer atomic temp-file + rename). Echo request, add summary and edits. Each edit has one numeric target and optional fill (#rrggbb or palette role), blend (normal/multiply/screen/lighten), finish ({finishes}), shimmer (bool), move_by [dx,dy], scale (absolute) or path (SVG d). One edit per target. No other operations."
        )
    })
}
pub(super) fn invite(s: &mut State) {
    send(s, RunKind::Bridge)
}
fn send(s: &mut State, kind: RunKind) {
    let e = &mut s.editor;
    if e.branch_preview.is_some() {
        s.status = "Return to Main before requesting edits".into();
        return;
    }
    if e.drag.is_some() {
        s.status = "Finish dragging before sending a request".into();
        s.tone = Tone::Bad;
        return;
    }
    if e.scope.is_empty() || e.scope != e.selection() || e.prompt.text.trim().is_empty() {
        s.status = "Select layers and enter a request first".into();
        s.tone = Tone::Bad;
        return;
    }
    let Some(targets) = scoped_targets(&e.scene, &e.scope) else {
        s.status = "Selection is stale · Reselect layers first".into();
        s.tone = Tone::Bad;
        return;
    };
    if kind!=RunKind::Chat && targets.iter().any(|&id| e.is_locked(id)) {
        s.status = "A selected layer is busy".into();
        s.tone = Tone::Bad;
        return;
    }
    let Some(project_dir) = e.file.parent().filter(|p| !p.as_os_str().is_empty()) else {
        s.status = "Save or open a project before inviting a local agent".into();
        s.tone = Tone::Bad;
        return;
    };
    let session_dir = project_dir.join(".atomic-session");
    if session_dir.is_symlink(){s.status="Cannot use a redirected session folder".into();s.tone=Tone::Bad;return;}
    if let Err(err) = ensure_ephemeral_session_dir(&session_dir) {
        s.status = err.to_string();
        s.tone = Tone::Bad;
        return;
    }
    let id = next_request_id();
    let folder = session_dir.join(kind.channel()).join(&id);
    let file = folder.join("request.json");
    let req_targets = targets
        .iter()
        .enumerate()
        .map(|(target, i)| Target {
            target,
            layer: &e.scene.nodes[*i],
        })
        .collect();
    let cursor = if e.prompt_at[0].is_finite() && e.prompt_at[1].is_finite() {
        e.prompt_at
    } else {
        [0.0, 0.0]
    };
    let req = Request {
        version: 1,
        request: id.clone(),
        prompt: &e.prompt.text,
        targets: req_targets,
        cursor,
        allowed: allowed_instructions(),
    };
    let payload = match serde_json::to_vec_pretty(&req) {
        Ok(bytes) => bytes,
        Err(err) => {
            s.status = err.to_string();
            s.tone = Tone::Bad;
            return;
        }
    };
    let run = match jobs::prepare(e, &s.doc.pack.palette, &folder, kind, &id, &targets, &payload) {
        Ok(run) => run,
        Err(err) => {s.status=err;s.tone=Tone::Bad;return;}
    };
    if let Err(err) = atomic_write(&file, &payload) {
        s.status = err.to_string();
        s.tone = Tone::Bad;
        return;
    }
    if let Some(old) = e.pending.take() {
        write_cancel_marker(&old);
    }
    let auto_apply = e.auto_apply && kind==RunKind::Bridge;
    let try_copy = std::mem::take(&mut e.try_copy) && auto_apply;
    e.auto_apply = false;
    let original = targets.iter().map(|i| bytes(&e.scene.nodes[*i])).collect();
    e.pending = Some(Pending {
        run,
        request: id.clone(),
        selection: e.scope.clone(),
        targets,
        original,
        file: folder.join("reply.json"),
        reply: None,
        auto_apply,
        try_copy,
        bad_reply: None,
        #[cfg(test)]
        parse_attempts: 0,
    });
    s.tone = Tone::Quiet;
    s.status = format!("Local agent request · .atomic-session/requests/{id}/request.json");
    e.agent=None;
    if kind == RunKind::Bridge {
        #[cfg(not(test))]
        {
            let hook_cmd = s
                .shell
                .prefs
                .agent_hook
                .clone()
                .filter(|v| !v.trim().is_empty())
                .or_else(|| std::env::var("ATOMIC_AGENT_HOOK").ok().filter(|v| !v.trim().is_empty()));
            if let Some(hook) = hook_cmd {
                let req_path = file.clone();
                let reply_path = folder.join("reply.json");
                let proj_dir = project_dir.to_path_buf();
                let atomic_bin = crate::updater::app_exe().ok();
                let mut cmd = if cfg!(windows) {
                    // Never interpolate untrusted project paths into cmd.exe /C arguments;
                    // pass request/reply/project paths exclusively via environment variables
                    // and current_dir to prevent shell metacharacter injection.
                    windows_hook_command(&hook)
                } else {
                    let mut c = std::process::Command::new("sh");
                    c.args(["-c", &hook, "atomic-hook"]);
                    c.arg(&req_path).arg(&reply_path).arg(&proj_dir);
                    c
                };
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    cmd.creation_flags(0x08000000);
                }
                cmd.current_dir(&proj_dir)
                    .env("ATOMIC_REQUEST_FILE", &req_path)
                    .env("ATOMIC_REPLY_FILE", &reply_path)
                    .env("ATOMIC_PROJECT_DIR", &proj_dir)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null());
                if let Some(bin) = atomic_bin {
                    cmd.env("ATOMIC_BIN", bin);
                }
                match cmd.spawn() {
                    Ok(mut child) => {
                        s.status = "Agent hook running · waiting for reply".into();
                        let _ = std::thread::Builder::new()
                            .name("atomic-agent-hook".into())
                            .spawn(move || {
                                let _ = child.wait();
                            });
                    }
                    Err(err) => {
                        s.status = format!("Agent hook failed to start · {err}");
                        s.tone = Tone::Bad;
                    }
                }
            }
        }
    }
    if kind!=RunKind::Bridge {
        #[cfg(not(test))]
        {
            // Run on-device Chat/Act synchronously in-process (<1 ms) with immediate live preview.
            let instant_reply = jobs::compose_instant(
                &s.editor,
                &s.doc.pack.palette,
                kind,
                &id,
                &s.editor.prompt.text,
            );
            if let Ok(buf) = serde_json::to_vec(&instant_reply) {
                let _ = atomic_write(&folder.join("reply.json"), &buf);
            }
            let readonly = instant_reply.edits.is_empty() && instant_reply.scene_op.is_none();
            if let Some(p) = s.editor.pending.as_mut() {
                p.reply = Some(instant_reply);
                p.run.previous = 1;
                p.run.unread = false;
            }
            s.editor.ask = true;
            s.status = if readonly {
                "Answer ready · Press Enter to close".into()
            } else {
                "Preview ready · Press Enter to apply or Esc to discard".into()
            };
            s.tone = Tone::Good;
        }
        #[cfg(test)]
        {
            e.ask=false;
            s.status="Working on this device".into();
            if let Err(err)=jobs::dispatch(&folder) {
                discard(e);
                s.tone=Tone::Bad;
                s.status=err;
            }
        }
    }
}
fn valid_color(c: &str) -> bool {
    parse_hex(c).is_some()
        || matches!(
            c,
            "ink" | "accent" | "danger" | "surface" | "bg" | "muted" | "on_accent" | "border"
        )
}
fn validate_path(d: &str) -> Result<(), String> {
    if d.trim().is_empty() || d.len() > 65536 {
        return Err("Invalid path".into());
    }
    let parsed = BezPath::from_svg(d).map_err(|_| "Invalid path")?;
    let has_segment = parsed.elements().iter().any(|el| {
        matches!(
            el,
            PathEl::LineTo(_) | PathEl::QuadTo(_, _) | PathEl::CurveTo(_, _, _)
        )
    });
    let bounds = parsed.bounding_box();
    if parsed.is_empty()
        || !has_segment
        || !parsed.is_finite()
        || !bounds.is_finite()
        || (bounds.width() <= 0.0 && bounds.height() <= 0.0)
    {
        return Err("Invalid path".into());
    }
    Ok(())
}
enum ReplyReadError {
    Missing,
    Io,
    Invalid,
}
fn read_capped_reply(path: &Path) -> Result<(Vec<u8>, FileStamp), ReplyReadError> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == ErrorKind::NotFound => return Err(ReplyReadError::Missing),
        Err(_) => return Err(ReplyReadError::Io),
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_REPLY_BYTES {
        return Err(ReplyReadError::Invalid);
    }
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Err(ReplyReadError::Missing),
        Err(_) => return Err(ReplyReadError::Io),
    };
    let opened_meta = file.metadata().map_err(|_| ReplyReadError::Io)?;
    if !opened_meta.is_file() || opened_meta.len() > MAX_REPLY_BYTES {
        return Err(ReplyReadError::Invalid);
    }
    let cap = usize::try_from(opened_meta.len().min(MAX_REPLY_BYTES)).unwrap_or(0);
    let mut data = Vec::with_capacity(cap);
    file.take(MAX_REPLY_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|_| ReplyReadError::Io)?;
    if data.len() as u64 > MAX_REPLY_BYTES {
        return Err(ReplyReadError::Invalid);
    }
    let stamp = FileStamp {
        len: data.len() as u64,
        modified: opened_meta.modified().ok(),
    };
    Ok((data, stamp))
}
fn valid_reply_envelope(r: &Reply, expected_request: &str, target_count: usize) -> bool {
    if r.request != expected_request || r.summary.len() > 240 {
        return false;
    }
    if r.scene_op.is_some() {
        return r.edits.is_empty();
    }
    if r.edits.is_empty() || r.edits.len() > target_count {
        return false;
    }
    let mut seen = HashSet::with_capacity(r.edits.len());
    r.edits
        .iter()
        .all(|edit| edit.target < target_count && seen.insert(edit.target))
}
fn reject_pending(s: &mut State, message: &str) -> bool {
    if let Some(p)=&s.editor.pending { jobs::retire(p); }
    s.status = message.into();
    s.tone = Tone::Bad;
    s.editor.pending = None;
    true
}
fn poll_pending(s: &mut State) -> bool {
    poll_pending_at(s, Instant::now())
}
fn poll_pending_at(s: &mut State, now: Instant) -> bool {
    let (file, expected_request, target_count, auto_apply) = {
        let Some(p) = s.editor.pending.as_ref() else {
            return false;
        };
        if p.ready() {
            return false;
        }
        (
            p.file.clone(),
            p.request.clone(),
            p.target_count(),
            p.auto_apply,
        )
    };
    let Ok(meta) = fs::symlink_metadata(&file) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_REPLY_BYTES {
        return reject_pending(s, "Invalid agent response");
    }
    let stamp = FileStamp {
        len: meta.len(),
        modified: meta.modified().ok(),
    };
    if let Some(bad) = s.editor.pending.as_ref().and_then(|p| p.bad_reply.as_ref())
        && bad.stamp == stamp
    {
        if now.saturating_duration_since(bad.first_seen) < REPLY_GRACE {
            return false;
        }
        return reject_pending(s, "Agent response rejected · Send a new request");
    }
    let (data, read_stamp) = match read_capped_reply(&file) {
        Ok(res) => res,
        Err(ReplyReadError::Invalid) => return reject_pending(s, "Invalid agent response"),
        Err(ReplyReadError::Missing | ReplyReadError::Io) => return false,
    };
    #[cfg(test)]
    if let Some(p) = s.editor.pending.as_mut() {
        p.parse_attempts += 1;
    }
    match serde_json::from_slice::<Reply>(&data) {
        Ok(r) if s.editor.pending.as_ref().is_some_and(|p|match p.run.kind {
            RunKind::Chat => jobs::answer(&r,&expected_request),
            RunKind::Act => jobs::answer(&r,&expected_request) || valid_reply_envelope(&r,&expected_request,target_count),
            RunKind::Bridge => valid_reply_envelope(&r,&expected_request,target_count)
        }) => {
            let readonly=r.edits.is_empty() && r.scene_op.is_none();
            if let Some(p) = s.editor.pending.as_mut() {
                p.bad_reply = None;
                p.reply = Some(r);
                p.run.unread=true;
            }
            if readonly {
                s.status="Answer ready · Open the reply on the canvas".into();
                s.tone=Tone::Good;
            } else if auto_apply {
                if let Err(err) = apply_optimistic(s) {
                    if let Some(p) = s.editor.pending.as_mut() {
                        p.auto_apply = false;
                    }
                    s.status = format!("Auto-apply paused · {err}");
                    s.tone = Tone::Bad;
                }
            } else {
                s.status = "Review the proposed changes".into();
                s.tone = Tone::Quiet;
            }
            true
        }
        Ok(_) => reject_pending(s, "Agent response rejected · Send a new request"),
        Err(_) => {
            let expired = if let Some(p) = s.editor.pending.as_mut() {
                if let Some(bad) = p.bad_reply.as_mut() {
                    if now.saturating_duration_since(bad.first_seen) >= REPLY_GRACE {
                        true
                    } else {
                        bad.stamp = read_stamp;
                        false
                    }
                } else {
                    p.bad_reply = Some(BadReply {
                        first_seen: now,
                        stamp: read_stamp,
                    });
                    false
                }
            } else {
                false
            };
            if expired {
                reject_pending(s, "Agent response rejected · Send a new request")
            } else {
                false
            }
        }
    }
}
pub(super) fn check(s: &mut State, tx: &mut Tx) -> bool {
    let now=Instant::now();
    let due=s.editor.pending.as_ref().is_some_and(|p| !p.ready() && now>=p.run.next);
    let mut changed = due && poll_pending_at(s,now);
    let reduced = crate::view::chrome::reduced(s);
    if let Some(p)=s.editor.pending.as_mut() {
        if due {p.run.next=now+if p.bad_reply.is_some(){GRACE_POLL_INTERVAL}else{POLL_INTERVAL};}
        if !p.ready(){tx.wake_after(p.run.next.saturating_duration_since(now));}
        let visible=s.editor.tab==workspace::Tab::Design && !s.shell.settings && s.shell.popup.is_none();
        if visible && !reduced && p.run.flying(now) {
            tx.wake_after(Duration::from_millis(16));
            changed=true;
        } else if visible && !p.ready() && p.run.advance(now) {
            changed=true;
        }
    }
    changed
}
pub(super) fn apply(s: &mut State) {
    let result = apply_checked(s);
    if let Err(err) = result {
        s.status = err;
        s.tone = Tone::Bad
    }
}
#[allow(dead_code)]
pub(super) fn reselect(s: &mut State) {
    let e = &mut s.editor;
    let Some(p) = e.pending.as_ref() else {
        s.status = "No pending agent request".into();
        s.tone = Tone::Bad;
        return;
    };
    if !targets_intact(e, p) {
        s.status = "Target layers changed · Send a new request".into();
        s.tone = Tone::Bad;
        return;
    }
    let ids = p.selection.clone();
    let ready = p.ready();
    e.sel = ids.first().copied();
    e.extra = ids.iter().skip(1).copied().collect();
    e.scope = ids;
    s.tone = Tone::Quiet;
    s.status = if ready {
        "Restored original selection · Review or apply".into()
    } else {
        "Restored original selection".into()
    };
}
#[allow(dead_code)]
pub(super) fn cancel(s: &mut State) {
    let e = &mut s.editor;
    if let Some(p) = e.pending.take() {
        write_cancel_marker(&p);
        s.status = "Cancelled local agent request".into();
        s.tone = Tone::Quiet;
    }
    e.ask = false;
}
pub(super) fn discard(e: &mut editor::Editor) {
    if let Some(p) = e.pending.take() {
        write_cancel_marker(&p);
    }
    e.scope.clear();
    e.auto_apply = false;
    e.try_copy = false;
    e.ask = false;
}
pub(super) fn proposal(s: &State) -> Result<(crate::scene::Scene, Vec<Id>), String> {
    let e = &s.editor;
    let p = e.pending.as_ref().ok_or("No request")?;
    if p.run.kind==RunKind::Chat || p.response_only(){return Err("Read-only response".into());}
    if !targets_intact(e, p) {
        return Err("Artwork changed · Send a new request".into());
    }
    if p.selection != e.selection() {
        return Err("Selection changed · Reselect or send a new request".into());
    }
    if p.targets.iter().any(|&id| e.is_locked(id)) {
        return Err("A selected layer is busy".into());
    }
    let r = p.reply.as_ref().ok_or("Waiting for reply")?;
    if r.request != p.request || r.summary.len() > 240 {
        return Err("Invalid agent response".into());
    }
    if let Some(op) = &r.scene_op {
        let mut next = e.scene.clone();
        let selection = &p.selection;
        match op {
            SceneOp::Align { kind } => {
                crate::arrangement::align(&mut next, selection, *kind)?;
            }
            SceneOp::Tidy { gap } => {
                crate::arrangement::tidy(&mut next, selection, *gap)?;
            }
            SceneOp::Swap => {
                crate::arrangement::swap(&mut next, selection)?;
            }
            SceneOp::MatchSize { width, height } => {
                crate::arrangement::match_size(&mut next, selection, *width, *height)?;
            }
            SceneOp::WrapFrame { auto_layout, axis } => {
                if selection.len() == 1 && next.nodes[selection[0]].is_frame() {
                    let mut flow = next.nodes[selection[0]].flow.unwrap_or_default();
                    if let Some(ax) = axis {
                        flow.axis = *ax;
                    }
                    next.nodes[selection[0]].flow = (*auto_layout).then_some(flow);
                } else {
                    if selection.iter().any(|&id| next.nodes[id].is_frame()) {
                        return Err("Select layers to wrap in a frame".into());
                    }
                    let b = selection
                        .iter()
                        .map(|&id| next.nodes[id].bounds())
                        .reduce(|a, b| a.union(b))
                        .ok_or("Select layers to wrap")?
                        .inflate(24., 24.);
                    let mut frame = Node::new("Frame", b.x0, b.y0);
                    frame.d = format!("M0 0 H{} V{} H0 Z", b.width(), b.height());
                    frame.frame_title = Some(format!(
                        "Frame {}",
                        next.nodes.values().filter(|n| n.is_frame()).count() + 1
                    ));
                    if *auto_layout {
                        let mut flow = crate::arrangement::Flow::default();
                        if let Some(ax) = axis {
                            flow.axis = *ax;
                        }
                        frame.flow = Some(flow);
                    }
                    let fid = next.add(frame);
                    for &id in selection {
                        next.nodes[id].groups.clear();
                        next.nodes[id].parent = Some(fid);
                    }
                }
            }
            SceneOp::Group { ungroup } => {
                if *ungroup {
                    let Some(editor::controls::Target::Group(gid)) = e.current() else {
                        return Err("Select a group to ungroup".into());
                    };
                    next.ungroup(&gid)?;
                } else {
                    next.new_group(selection)?;
                }
            }
            SceneOp::Duplicate { finish, fill } => {
                let copies = next.duplicate(selection);
                if copies.is_empty() {
                    return Err("Nothing to duplicate".into());
                }
                if let Some(b) = editor::controls::bounds(&e.scene, selection) {
                    let shift_x = b.width() + 24.0 - 16.0;
                    for &cid in &next.scope(&copies) {
                        next.nodes[cid].x += shift_x;
                        next.nodes[cid].y -= 16.0;
                        if let Some(f) = *finish
                            && !next.nodes[cid].is_frame()
                        {
                            next.nodes[cid].set_finish(f);
                        }
                        if let Some(c) = fill
                            && valid_color(c)
                            && !next.nodes[cid].is_frame()
                        {
                            next.nodes[cid].fill = c.clone();
                            next.nodes[cid].gradient = None;
                        }
                    }
                }
            }
            SceneOp::Rename { name } => {
                let trimmed = name.trim();
                if trimmed.is_empty() || trimmed.len() > 80 {
                    return Err("Use a name between 1 and 80 characters".into());
                }
                for (idx, &id) in selection.iter().enumerate() {
                    let label = if selection.len() > 1 {
                        format!("{trimmed} {}", idx + 1)
                    } else {
                        trimmed.to_string()
                    };
                    if next.nodes[id].is_frame() {
                        next.nodes[id].frame_title = Some(label);
                    } else if label != "Frame" {
                        next.nodes[id].name = label;
                    }
                }
            }
            SceneOp::Reorder { up, extreme } => {
                let scope: HashSet<Id> = next.scope(selection).into_iter().collect();
                let mut moved = false;
                if *extreme {
                    let (mut rest, mut sel_ids): (Vec<Id>, Vec<Id>) = next
                        .order
                        .iter()
                        .copied()
                        .partition(|id| !scope.contains(id));
                    if *up {
                        rest.append(&mut sel_ids);
                        moved = rest != next.order;
                        next.order = rest;
                    } else {
                        sel_ids.append(&mut rest);
                        moved = sel_ids != next.order;
                        next.order = sel_ids;
                    }
                } else if *up {
                    for i in (1..next.order.len()).rev() {
                        if scope.contains(&next.order[i - 1]) && !scope.contains(&next.order[i]) {
                            next.order.swap(i - 1, i);
                            moved = true;
                        }
                    }
                } else {
                    for i in 1..next.order.len() {
                        if !scope.contains(&next.order[i - 1]) && scope.contains(&next.order[i]) {
                            next.order.swap(i - 1, i);
                            moved = true;
                        }
                    }
                }
                if !moved {
                    return Err("Already at that edge of the layer order".into());
                }
            }
            SceneOp::Delete => {
                let scoped = next.scope(selection);
                for id in scoped {
                    next.nodes.remove(id);
                }
                next.order.retain(|id| next.nodes.contains_key(*id));
            }
        }
        e.prepare_geometry(&mut next)?;
        let affected: Vec<Id> = next
            .order
            .iter()
            .copied()
            .filter(|id| e.scene.nodes.get(*id) != next.nodes.get(*id))
            .collect();
        let changed = !affected.is_empty() || next.order != e.scene.order;
        if !changed {
            return Err("No changes to apply".into());
        }
        let fallback_affected = if affected.is_empty() {
            p.targets.clone()
        } else {
            affected
        };
        return Ok((next, fallback_affected));
    }
    if r.edits.is_empty() || r.edits.len() > p.targets.len() {
        return Err("Invalid agent response".into());
    }
    let mut next = e.scene.clone();
    let target_set:HashSet<_> = p.targets.iter().copied().collect();
    let mut seen = HashSet::with_capacity(r.edits.len());
    let mut affected = Vec::with_capacity(r.edits.len());
    for edit in &r.edits {
        let id = *p.targets.get(edit.target).ok_or("Outside the selection")?;
        if !seen.insert(id) || e.is_locked(id) {
            return Err("Repeated or locked layer".into());
        }
        let n = next.nodes.get_mut(id).ok_or("Missing layer")?;
        if let Some(c) = &edit.fill {
            if !valid_color(c) {
                return Err("Invalid fill".into());
            }
            n.fill = c.clone();
            n.gradient = None;
        }
        if let Some(b) = &edit.blend {
            if !matches!(b.as_str(), "normal" | "multiply" | "screen" | "lighten") {
                return Err("Invalid blend".into());
            }
            n.blend = b.clone();
        }
        if let Some(f) = edit.finish {
            n.set_finish(f);
            if f.flat() {
                n.shimmer = false;
            }
        }
        if let Some(active) = edit.shimmer {
            n.shimmer = active && n.shaded();
        }
        if let Some([dx, dy]) = edit.move_by {
            if !dx.is_finite() || !dy.is_finite() || dx.abs() > 1e5 || dy.abs() > 1e5 {
                return Err("Invalid move".into());
            }
            n.x += dx;
            n.y += dy;
        }
        if let Some(k) = edit.scale {
            if !k.is_finite() || !(0.01..=100.).contains(&k) {
                return Err("Invalid scale".into());
            }
            n.scale = k;
        }
        if let Some(d) = &edit.path {
            if n.text.is_some() {
                return Err("Outline text before replacing its path".into());
            }
            validate_path(d)?;
            n.d = d.clone();
        }
    }
    e.prepare_geometry(&mut next)?;
    for &id in &next.order {
        if next.nodes[id] != e.scene.nodes[id] {
            if !target_set.contains(&id) {
                return Err(
                    "Auto layout would change other layers. Select the frame and ask again.".into(),
                );
            }
            affected.push(id);
        }
    }
    if affected.is_empty() {
        return Err("No changes to apply".into());
    }
    Ok((next, affected))
}
pub(super) fn proof(s:&mut State){
    // In-memory example for --scene review. This has no job directory or persistence.
    if s.editor.pending.is_some(){return;}
    let e=&mut s.editor;
    let ids=e.selection();
    let Some(targets)=scoped_targets(&e.scene,&ids)else{return;};
    let run=jobs::Run{kind:RunKind::Act,name:target_name(e),previous:1,wipe:0.48,..Default::default()};
    let original=targets.iter().map(|id|bytes(&e.scene.nodes[*id])).collect();
    let edits=targets.iter().enumerate().filter(|(_,id)|!e.scene.nodes[**id].is_frame())
        .map(|(i,_)|Edit{target:i,finish:Some(Finish::Alloy),..Default::default()}).collect();
    let reply=Reply{request:"study".into(),summary:"Alloy · Preview on the selected artwork".into(),edits,scene_op:None};
    e.pending=Some(Pending{run,request:"study".into(),selection:ids.clone(),targets,original,file:PathBuf::new(),reply:Some(reply),auto_apply:false,try_copy:false,bad_reply:None,#[cfg(test)]parse_attempts:0});
    e.ask=true;e.scope=ids;
}
fn apply_optimistic(s: &mut State) -> Result<(), String> {
    let e = &s.editor;
    if e.branch_preview.is_some() || e.interacting() || e.editing_text() {
        return Err("Finish the current edit first".into());
    }
    let pending = e.pending.as_ref().ok_or("No request")?;
    if pending.reply.as_ref().is_some_and(|r| matches!(r.scene_op, Some(SceneOp::Delete))) {
        return Err("Review removal before applying".into());
    }
    apply_proposal(s, true)
}

fn apply_checked(s: &mut State) -> Result<(), String> {
    apply_proposal(s, false)
}

fn apply_proposal(s: &mut State, optimistic: bool) -> Result<(), String> {
    if s.editor.drag.is_some() {
        return Err("Finish dragging before applying".into());
    }
    let (mut next, mut affected) = proposal(s)?;
    let mut selected_copy = Vec::new();
    let pending = s.editor.pending.as_mut().ok_or("No request")?;
    if optimistic || pending.try_copy {
        let mut copy = pending.try_copy || pending.selection.iter().any(|&id| {
            let mut cursor = Some(id);
            while let Some(layer) = cursor {
                let node = &s.editor.scene.nodes[layer];
                if !node.taste_pins.is_empty() { return true; }
                cursor = node.parent;
            }
            false
        });
        for &id in &s.editor.scene.order {
            let before = &s.editor.scene.nodes[id];
            if !before.taste_pins.is_empty() && next.nodes.get(id) != Some(before) {
                copy = true;
                break;
            }
        }
        if copy {
            pending.try_copy = true;
            let targets = &pending.selection;
            (next, affected, selected_copy) = crate::variation::beside(&s.editor.scene, next, targets)?;
        }
    }
    let leases = if selected_copy.is_empty() { affected.as_slice() } else { &[] };
    project::protect_change(s, "before-agent", &next, &affected, leases)?;
    let e = &mut s.editor;
    let old = std::mem::replace(&mut e.scene, next);
    e.record(old);
    e.try_copy = false;
    if !selected_copy.is_empty() {
        let mut both = e.selection();
        both.extend_from_slice(&selected_copy);
        e.select_ids(both);
        if e.viewport[0] > 104. && e.viewport[1] > 138. { e.zoom_selected(); }
        e.select_ids(selected_copy.clone());
    }
    // Keep selection valid if Delete removed selected nodes.
    let valid_sel: Vec<Id> = e
        .selection()
        .into_iter()
        .filter(|id| e.scene.nodes.contains_key(*id))
        .collect();
    if valid_sel.is_empty() {
        e.sel = None;
        e.extra.clear();
    } else {
        e.sel = valid_sel.first().copied();
        e.extra = valid_sel.into_iter().skip(1).collect();
    }
    e.agent = affected
        .first()
        .and_then(|id| e.scene.nodes.get(*id))
        .map(|n| {
            let r = n.bounds();
            [r.x1, r.y0]
        });
    if let Some(live) = &mut e.session
        && let Some([ax, ay]) = e.agent
    {
        live.agent_cursor(ax, ay);
        e.publish = false;
    }
    let comment=e.pending.as_ref().and_then(|p|p.run.comment.clone());
    if let Some(p)=&e.pending {jobs::retire(p);let summary=p.title();navigation::Notebook::finish(e,&summary);}
    e.pending = None;
    e.prompt = rune::TextEdit::default();
    e.ask = false;
    s.tone = Tone::Good;
    s.status = if selected_copy.is_empty() {
        format!("Applied {} agent edits · Undo to revert", affected.len())
    } else {
        "Created an alternative. Original unchanged.".into()
    };
    if let Some(id)=comment{
        let receipt = if !selected_copy.is_empty() {
            "Created a copy alongside the original.".to_owned()
        } else {
            "Applied the edit.".to_owned()
        };
        if let Err(err)=comments::record(e,&id,&receipt){
            s.status=format!("Edit applied. Could not post the receipt · {err}");s.tone=Tone::Bad;
        }
    }
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;

    fn fresh_project(name: &str) -> (PathBuf, State) {
        let root = std::env::temp_dir().join(format!("atomic-agent-{name}-{}", project::key()));
        let s = open_project(&root);
        (root, s)
    }

    fn open_project(dir: &Path) -> State {
        let style = dir.join("style.json");
        let doc = if style.exists() {
            Document::open(&style).unwrap()
        } else {
            Document::new(&style, editorial_warm())
        };
        let mut s = State::new(doc, style.exists());
        editor::open(&mut s, dir.join("atomic.json")).unwrap();
        s
    }

    #[test]
    fn windows_hook_does_not_run_programs_from_the_project() {
        let cmd = windows_hook_command("claude --print");
        let set = cmd.get_envs().any(|(k, v)| {
            k == "NoDefaultCurrentDirectoryInExePath" && v.is_some_and(|v| v == "1")
        });
        assert!(set, "cmd.exe would look in the project folder first");
    }

    fn write_reply(p: &Pending, body: &str) {
        atomic_write(&p.file, body.as_bytes()).unwrap();
    }

    #[test]
    fn invalid_target_rolls_back_every_change() {
        let root = std::env::temp_dir().join(format!("atomic-agent-rollback-{}", project::key()));
        let mut s = State::new(
            Document::new(&root.join("style.json"), editorial_warm()),
            true,
        );
        s.editor.file = root.join("atomic.json");
        let e = &mut s.editor;
        let id = e.scene.add(Node::new("Circle", 5., 8.));
        let other = e.scene.add(Node::new("Square", 0., 0.));
        e.sel = Some(id);
        let before = bytes(&e.scene.nodes[id]);
        e.pending = Some(Pending {
            run: jobs::Run::default(),
            request: "a".into(),
            selection: vec![id],
            targets: vec![id],
            original: vec![before.clone()],
            file: PathBuf::new(),
            reply: Some(
                serde_json::from_str(
                    r#"{"request":"a","summary":"move","edits":[{"target":0,"move_by":[2,2]},{"target":1,"move_by":[9,9]}]}"#,
                )
                .unwrap(),
            ),
            auto_apply: false, try_copy: false,
            bad_reply: None,
            parse_attempts: 0,
        });
        assert!(apply_checked(&mut s).is_err());
        assert_eq!(bytes(&s.editor.scene.nodes[id]), before);
        assert!(s.editor.versions.is_empty());
        s.editor
            .pending
            .as_mut()
            .unwrap()
            .reply
            .as_mut()
            .unwrap()
            .edits
            .pop();
        let preview = proposal(&s).unwrap().0;
        assert_eq!(preview.nodes[id].x, 7.);
        assert_eq!(s.editor.scene.nodes[id].x, 5.);
        assert!(s.editor.versions.is_empty());
        s.editor.scene.nodes[id].x = 4.;
        assert!(apply_checked(&mut s).is_err());
        assert!(s.editor.versions.is_empty());
        s.editor.scene.nodes[id].x = 5.;
        apply_checked(&mut s).unwrap();
        assert_eq!(s.editor.scene.nodes[id].x, 7.);
        assert_eq!(s.editor.scene.nodes[other].x, 0.);
        assert_eq!(s.editor.versions.len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn request_publication_is_ephemeral_and_path_free() {
        let (root, mut s) = fresh_project("publish");
        let id = s.editor.scene.order[1];
        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt_at = [42.5, 99.0];
        s.editor.prompt = rune::TextEdit::new("Make it prism");
        s.editor.auto_apply = true;
        assert!(s.editor.session.is_none());

        invite(&mut s);

        assert!(!s.editor.auto_apply);
        let p = s.editor.pending.as_ref().expect("pending request");
        assert!(p.auto_apply());

        let session_dir = root.join(".atomic-session");
        assert_eq!(
            fs::read_to_string(session_dir.join(".gitignore")).unwrap(),
            "*\n"
        );
        let tag = fs::read_to_string(session_dir.join("CACHEDIR.TAG")).unwrap();
        assert!(tag.starts_with("Signature: 8a477f597d28d172789f06886806bc55"));

        let req_path = p.file.with_file_name("request.json");
        let raw = fs::read_to_string(&req_path).unwrap();
        assert!(!raw.contains(&root.display().to_string()));
        assert!(!raw.contains("atomic.json"));
        assert!(!s.status.contains(&root.display().to_string()));

        let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["request"], p.request);
        assert_eq!(parsed["cursor"], serde_json::json!([42.5, 99.0]));
        assert_eq!(parsed["targets"].as_array().unwrap().len(), 1);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn optimistic_apply_and_selective_rollback_after_save_reopen() {
        let (root, mut s) = fresh_project("optimistic");
        let id = s.editor.scene.order[1];
        let other = s.editor.scene.order[2];
        let original = s.editor.scene.nodes[id].clone();

        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Prism shimmer and nudge");
        s.editor.auto_apply = true;
        invite(&mut s);

        assert!(!s.editor.auto_apply);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Prism finish","edits":[{{"target":0,"finish":"prism","shimmer":true,"move_by":[15,-5]}}]}}"#
            ),
        );

        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.editor.scene.nodes[id].finish, Finish::Prism);
        assert!(s.editor.scene.nodes[id].shimmer);
        assert_eq!(s.editor.scene.nodes[id].x, original.x + 15.);
        assert_eq!(s.editor.scene.nodes[id].y, original.y - 5.);
        assert_eq!(s.editor.versions.len(), 1);
        let checkpoint = s.editor.versions[0].clone();

        // Unrelated edit on another layer, then save and reopen.
        s.editor.scene.nodes[other].x = 188.;
        project::save(&mut s).unwrap();

        let mut reopened = open_project(&root);
        assert_eq!(reopened.editor.scene.nodes[id].finish, Finish::Prism);
        assert!(reopened.editor.scene.nodes[id].shimmer);
        assert_eq!(reopened.editor.scene.nodes[other].x, 188.);

        project::preview(&mut reopened, checkpoint.clone()).unwrap();
        project::restore(&mut reopened, &checkpoint, true).unwrap();

        assert_eq!(reopened.editor.scene.nodes[id], original);
        assert_eq!(reopened.editor.scene.nodes[other].x, 188.);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn interactive_bridge_edits_are_undoable_and_pins_get_a_copy() {
        for pinned in [false, true] {
            let (root, mut s) = fresh_project("optimistic-bridge");
            let id = s.editor.scene.order[1];
            s.editor.select_ids(vec![id]);
            if pinned { s.editor.scene.nodes[id].taste_pins.pin_prop("fill"); }
            let original = s.editor.scene.nodes[id].clone();
            navigation::Notebook::start(&mut s.editor);
            assert!(s.editor.auto_apply);
            s.editor.prompt = rune::TextEdit::new("Recolor");
            invite(&mut s);
            let p = s.editor.pending.as_ref().unwrap();
            write_reply(p, &format!(r##"{{"request":"{}","summary":"Recolor","edits":[{{"target":0,"fill":"#1267ef"}}]}}"##, p.request));
            assert!(poll_pending(&mut s));
            if pinned {
                assert!(s.editor.pending.is_none(), "{}", s.status);
                assert_eq!(s.editor.scene.nodes[id],original);
                let copy = s.editor.sel.unwrap();
                assert_ne!(copy, id);
                let scene = &s.editor.scene;
                assert!(scene.nodes[copy].alternative_of.is_some());
                alternative::replace(&mut s.editor, copy).unwrap();
                assert_ne!(s.editor.scene.nodes[id].fill,original.fill);
                s.history(false);
                assert!(s.editor.scene.nodes.contains_key(copy));
                s.history(false);
            } else {
                assert!(s.editor.pending.is_none(), "{}", s.status);
                assert_eq!(s.editor.versions.len(), 1);
                assert_ne!(s.editor.scene.nodes[id].fill, original.fill);
                s.history(false);
            }
            assert_eq!(s.editor.scene.nodes[id], original);
            let _ = fs::remove_dir_all(root);
        }
    }

    #[test]
    fn removal_waits_and_undo_restores_the_layer() {
        let (root, mut s) = fresh_project("remove-checkpoint");
        let id = s.editor.scene.order[1];
        s.editor.select_ids(vec![id]);
        navigation::Notebook::start(&mut s.editor);
        s.editor.prompt = rune::TextEdit::new("Delete");
        invite(&mut s);
        let p = s.editor.pending.as_ref().unwrap();
        write_reply(p, &format!(r#"{{"request":"{}","summary":"Delete","edits":[],"scene_op":{{"op":"delete"}}}}"#, p.request));
        assert!(poll_pending(&mut s));
        assert!(s.editor.scene.nodes.contains_key(id));
        apply_checked(&mut s).unwrap();
        assert!(!s.editor.scene.nodes.contains_key(id));
        s.history(false);
        assert!(s.editor.scene.nodes.contains_key(id));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn frame_option_survives_serialization_and_rejects_missing_children() {
        let (root, mut s) = fresh_project("frame-option");
        let (frame, _, child, sibling, _, _) = setup_two_frames(&mut s);
        let original = &s.editor.scene;
        let mut candidate = original.clone();
        candidate.nodes[child].x += 10.;
        let (next, copies, roots) = crate::variation::beside(original,candidate,&[child]).unwrap();
        assert_eq!(copies.len(),3);
        for id in [frame,child,sibling] { assert_eq!(original.nodes[id],next.nodes[id]); }
        s.editor.scene = serde_json::from_slice(&serde_json::to_vec(&next).unwrap()).unwrap();
        let copy = roots[0];
        let mut promoted = next.clone();
        let (_,instance) = crate::components::create_from_frame(&mut promoted,copy,None,s.pack()).unwrap();
        assert!(promoted.nodes[instance].instance.is_some());
        assert_eq!(promoted.nodes[frame],next.nodes[frame]);
        let other = copies.into_iter().find(|&id|id!=copy).unwrap();
        assert_eq!(s.editor.scene.nodes[other].parent,Some(copy));
        s.editor.scene.nodes.remove(other);
        s.editor.scene.order.retain(|&id|id!=other);
        assert!(alternative::replace(&mut s.editor,copy).is_err());
        assert!(s.editor.scene.nodes.contains_key(copy));
        assert!(s.editor.scene.nodes.contains_key(frame));
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn delayed_replies_conflicts_reselect_and_cancel() {
        let (root, mut s) = fresh_project("delayed");
        let id = s.editor.scene.order[1];
        let other = s.editor.scene.order[2];
        let original = s.editor.scene.nodes[id].clone();

        // Preview is the default when auto_apply is false.
        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Use alloy");
        assert!(!s.editor.auto_apply);
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Alloy","edits":[{{"target":0,"finish":"alloy"}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.as_ref().unwrap().ready());
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());

        // Cancel writes sibling cancel.json without local paths and discards pending.
        let reply_path = s.editor.pending.as_ref().unwrap().file.clone();
        let cancel_path = reply_path.with_file_name("cancel.json");
        cancel(&mut s);
        assert!(s.editor.pending.is_none());
        assert!(!s.editor.ask);
        let cancel_raw = fs::read_to_string(&cancel_path).unwrap();
        assert!(!cancel_raw.contains(&root.display().to_string()));
        let cancel_json: serde_json::Value = serde_json::from_str(&cancel_raw).unwrap();
        assert_eq!(cancel_json["request"], req_id);
        assert_eq!(cancel_json["cancelled"], true);
        // Delayed reply after cancel is ignored.
        assert!(!poll_pending(&mut s));
        assert_eq!(s.editor.scene.nodes[id], original);

        // Auto-apply with selection conflict pauses without overwriting and allows reselect + apply.
        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Ember finish");
        s.editor.auto_apply = true;
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        s.editor.sel = Some(other);
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Ember","edits":[{{"target":0,"finish":"ember","shimmer":true}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());
        assert!(s.editor.pending.as_ref().unwrap().ready());
        assert!(!s.editor.pending.as_ref().unwrap().auto_apply());
        assert!(s.editor.pending.as_ref().unwrap().can_reselect(&s));

        // While dragging, apply still fails closed without consuming a checkpoint.
        reselect(&mut s);
        assert_eq!(s.editor.selection(), vec![id]);
        s.editor.drag = Some(s.editor.scene.clone());
        apply(&mut s);
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());
        s.editor.drag = None;

        // Mutating the target causes reselect to fail closed.
        s.editor.sel = Some(other);
        s.editor.scene.nodes[id].x += 1.;
        reselect(&mut s);
        assert_eq!(s.editor.selection(), vec![other]);
        assert_eq!(s.tone, Tone::Bad);
        s.editor.scene.nodes[id].x -= 1.;

        // Restoring original state lets reselect + apply succeed.
        reselect(&mut s);
        assert_eq!(s.editor.selection(), vec![id]);
        apply(&mut s);
        assert!(s.editor.pending.is_none());
        assert_eq!(s.editor.scene.nodes[id].finish, Finish::Ember);
        assert!(s.editor.scene.nodes[id].shimmer);
        assert_eq!(s.editor.versions.len(), 1);
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn locked_missing_and_invalid_edits_fail_closed_without_checkpoint() {
        let (root, mut s) = fresh_project("fail-closed");
        let id = s.editor.scene.order[1];
        let original = s.editor.scene.nodes[id].clone();

        // Enable local session and lock the target from another client.
        let mut human = crate::session::Session::new(&root);
        human.enable().unwrap();
        let mut peer = crate::session::Session::with_client_id(&root, "peer-b");
        peer.enable().unwrap();
        assert!(peer.acquire(id));
        s.editor.session = Some(human);

        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Edit locked");
        invite(&mut s);
        assert!(s.editor.pending.is_none());
        assert_eq!(s.tone, Tone::Bad);

        // Release lock, invite with auto_apply, then re-lock before reply arrives.
        peer.release(id);
        s.editor.auto_apply = true;
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        assert!(peer.acquire(id));
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Locked reply","edits":[{{"target":0,"move_by":[4,4]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());
        assert!(s.editor.pending.as_ref().unwrap().ready());
        peer.release(id);
        peer.disable();
        if let Some(mut live) = s.editor.session.take() {
            live.disable();
        }

        // Invalid paths, empty geometry, non-finite deltas, and no-ops consume no checkpoint.
        let before = bytes(&s.editor.scene.nodes[id]);
        let bad_edits = vec![
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: None,
                move_by: None,
                scale: None,
                path: Some("".into()),
            },
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: None,
                move_by: None,
                scale: None,
                path: Some("M0 0 Z".into()),
            },
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: None,
                move_by: None,
                scale: None,
                path: Some("M0 0 M10 10".into()),
            },
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: None,
                move_by: None,
                scale: None,
                path: Some("not-svg".into()),
            },
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: None,
                move_by: Some([f64::NAN, 1.0]),
                scale: None,
                path: None,
            },
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: None,
                move_by: Some([f64::INFINITY, 0.0]),
                scale: None,
                path: None,
            },
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: None,
                move_by: None,
                scale: Some(f64::NAN),
                path: None,
            },
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: None,
                move_by: Some([0.0, 0.0]),
                scale: None,
                path: None,
            },
            Edit {
                target: 0,
                fill: None,
                blend: None,
                finish: None,
                shimmer: Some(true),
                move_by: None,
                scale: None,
                path: None,
            },
        ];
        for edit in bad_edits {
            s.editor.pending = Some(Pending {
            run: jobs::Run::default(),
                request: "r".into(),
                selection: vec![id],
                targets: vec![id],
                original: vec![before.clone()],
                file: PathBuf::new(),
                reply: Some(Reply {
                    request: "r".into(),
                    summary: "bad".into(),
                    edits: vec![edit],
                    scene_op: None,
                }),
                auto_apply: false, try_copy: false,
                bad_reply: None,
                parse_attempts: 0,
            });
            assert!(apply_checked(&mut s).is_err());
            assert_eq!(s.editor.scene.nodes[id], original);
            assert!(s.editor.versions.is_empty());
            assert!(s.editor.undo.is_empty());
        }

        // Missing target layer fails closed for proposal, apply, and reselect.
        s.editor.pending = Some(Pending {
            run: jobs::Run::default(),
            request: "m".into(),
            selection: vec![id],
            targets: vec![id],
            original: vec![before],
            file: PathBuf::new(),
            reply: Some(Reply {
                request: "m".into(),
                summary: "move".into(),
                edits: vec![Edit {
                    target: 0,
                    fill: None,
                    blend: None,
                    finish: None,
                    shimmer: None,
                    move_by: Some([5.0, 0.0]),
                    scale: None,
                    path: None,
                }],
                scene_op: None,
            }),
            auto_apply: false, try_copy: false,
            bad_reply: None,
            parse_attempts: 0,
        });
        s.editor.scene.nodes.remove(id);
        s.editor.scene.order.retain(|i| *i != id);
        assert!(proposal(&s).is_err());
        assert!(apply_checked(&mut s).is_err());
        reselect(&mut s);
        assert_eq!(s.tone, Tone::Bad);
        assert!(s.editor.versions.is_empty());

        let _ = fs::remove_dir_all(root);
    }

    fn setup_two_frames(s: &mut State) -> (Id, Id, Id, Id, Id, Id) {
        let mut frame_a_node = Node::new("Frame", 0., 0.);
        frame_a_node.frame_title = Some("Frame A".into());
        let frame_a = s.editor.scene.add(frame_a_node);

        let mut frame_b_node = Node::new("Frame", 500., 0.);
        frame_b_node.frame_title = Some("Frame B".into());
        let frame_b = s.editor.scene.add(frame_b_node);

        let mut a1_node = Node::new("Circle", 20., 20.);
        a1_node.parent = Some(frame_a);
        let a1 = s.editor.scene.add(a1_node);

        let mut b1_node = Node::new("Square", 520., 20.);
        b1_node.parent = Some(frame_b);
        let b1 = s.editor.scene.add(b1_node);

        let mut a2_node = Node::new("Triangle", 160., 20.);
        a2_node.parent = Some(frame_a);
        let a2 = s.editor.scene.add(a2_node);

        let loose = s.editor.scene.add(Node::new("Diamond", 1000., 0.));
        (frame_a, frame_b, a1, a2, b1, loose)
    }

    #[test]
    fn auto_layout_only_changes_the_approved_scope() {
        let (root, mut s) = fresh_project("layout-targets");
        let (frame, _, child, sibling, _, _) = setup_two_frames(&mut s);
        s.editor.scene.nodes[frame].flow = Some(Default::default());
        crate::arrangement::reflow_all(&mut s.editor.scene).unwrap();
        let before = s.editor.scene.nodes[sibling].clone();
        let history = s.editor.versions.len();
        for (selected, index) in [(child, 0), (frame, 1)] {
            s.editor.sel = Some(selected);
            s.editor.extra.clear();
            s.editor.scope = vec![selected];
            s.editor.prompt = rune::TextEdit::new("Scale the circle");
            s.editor.auto_apply = true;
            invite(&mut s);
            let pending = s.editor.pending.as_ref().unwrap();
            let body = serde_json::json!({"request":pending.request,"edits":[{"target":index,"scale":1.4}],"summary":"Resized"});
            write_reply(pending, &body.to_string());
            assert!(poll_pending(&mut s));
            if selected == child {
                assert!(s.editor.pending.is_some());
                assert_eq!(s.editor.scene.nodes[sibling], before);
                assert_eq!(s.editor.versions.len(), history);
                assert!(proposal(&s).unwrap_err().contains("Auto layout"));
                cancel(&mut s);
            } else {
                assert!(s.editor.pending.is_none());
                assert_ne!(s.editor.scene.nodes[sibling], before);
                assert_eq!(s.editor.versions.len(), history + 1);
                let path = s.editor.versions[0].clone();
                project::restore(&mut s, &path, true).unwrap();
                assert_eq!(s.editor.scene.nodes[sibling], before);
            }
        }
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    fn frame_selection_scopes_children_across_two_frames_and_reverses_selectively() {
        let (root, mut s) = fresh_project("frames-scope");
        let (frame_a, frame_b, a1, a2, b1, loose) = setup_two_frames(&mut s);

        // Selecting a single frame exports only that frame and its children, preserving e.scope.
        s.editor.sel = Some(frame_a);
        s.editor.extra.clear();
        s.editor.scope = vec![frame_a];
        s.editor.prompt = rune::TextEdit::new("Polish Frame A");
        invite(&mut s);

        assert_eq!(s.editor.scope, vec![frame_a]);
        {
            let p = s.editor.pending.as_ref().expect("pending request");
            assert_eq!(p.target_count(), 3);
            let raw = fs::read_to_string(p.file.with_file_name("request.json")).unwrap();
            let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let targets = parsed["targets"].as_array().unwrap();
            assert_eq!(targets.len(), 3);
            assert_eq!(targets[0]["target"], 0);
            assert_eq!(targets[0]["layer"]["frame_title"], "Frame A");
            assert_eq!(targets[1]["target"], 1);
            assert_eq!(targets[1]["layer"]["name"], "Circle");
            assert_eq!(targets[2]["target"], 2);
            assert_eq!(targets[2]["layer"]["name"], "Triangle");
            assert!(!raw.contains("Frame B"));
            assert!(!raw.contains("Diamond"));
        }

        // Reselect restores the explicit selection (just frame_a), not expanded children.
        s.editor.sel = Some(frame_b);
        s.editor.extra.clear();
        assert!(s.editor.pending.as_ref().unwrap().can_reselect(&s));
        reselect(&mut s);
        assert_eq!(s.editor.selection(), vec![frame_a]);
        assert_eq!(s.editor.scope, vec![frame_a]);
        cancel(&mut s);
        assert!(s.editor.pending.is_none());

        // Selecting two frames plus an already-included child freezes explicit order first,
        // then appends remaining frame children in scene order with no duplicates.
        let orig_frame_a = s.editor.scene.nodes[frame_a].clone();
        let orig_frame_b = s.editor.scene.nodes[frame_b].clone();
        let orig_a1 = s.editor.scene.nodes[a1].clone();
        let orig_a2 = s.editor.scene.nodes[a2].clone();
        let orig_b1 = s.editor.scene.nodes[b1].clone();

        s.editor.sel = Some(frame_a);
        s.editor.extra = vec![frame_b, a2];
        s.editor.scope = vec![frame_a, frame_b, a2];
        s.editor.prompt = rune::TextEdit::new("Update both frames");
        s.editor.auto_apply = true;
        invite(&mut s);

        assert_eq!(s.editor.scope, vec![frame_a, frame_b, a2]);
        let req_id = {
            let p = s.editor.pending.as_ref().expect("pending request");
            assert_eq!(p.target_count(), 5);
            let raw = fs::read_to_string(p.file.with_file_name("request.json")).unwrap();
            let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let targets = parsed["targets"].as_array().unwrap();
            assert_eq!(targets.len(), 5);
            assert_eq!(targets[0]["layer"]["frame_title"], "Frame A");
            assert_eq!(targets[1]["layer"]["frame_title"], "Frame B");
            assert_eq!(targets[2]["layer"]["name"], "Triangle");
            assert_eq!(targets[3]["layer"]["name"], "Circle");
            assert_eq!(targets[4]["layer"]["name"], "Square");
            assert!(!raw.contains("Diamond"));
            p.request.clone()
        };

        // Edit frame_b (target 1), a1 (target 3), and b1 (target 4); leave frame_a and a2 untouched.
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Two-frame polish","edits":[{{"target":1,"fill":"ink"}},{{"target":3,"finish":"prism","shimmer":true,"move_by":[10,5]}},{{"target":4,"finish":"alloy","move_by":[-8,4]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.editor.versions.len(), 1);
        let checkpoint = s.editor.versions[0].clone();

        assert_eq!(s.editor.scene.nodes[frame_a], orig_frame_a);
        assert_eq!(s.editor.scene.nodes[frame_b].fill, "ink");
        assert_eq!(s.editor.scene.nodes[a1].finish, Finish::Prism);
        assert!(s.editor.scene.nodes[a1].shimmer);
        assert_eq!(s.editor.scene.nodes[a1].x, orig_a1.x + 10.);
        assert_eq!(s.editor.scene.nodes[a2], orig_a2);
        assert_eq!(s.editor.scene.nodes[b1].finish, Finish::Alloy);
        assert_eq!(s.editor.scene.nodes[b1].x, orig_b1.x - 8.);

        // Subsequent unrelated edits on loose layer and untouched sibling survive selective rollback.
        s.editor.scene.nodes[loose].x = 1234.;
        s.editor.scene.nodes[a2].y = 222.;
        project::save(&mut s).unwrap();

        let mut reopened = open_project(&root);
        project::preview(&mut reopened, checkpoint.clone()).unwrap();
        project::restore(&mut reopened, &checkpoint, true).unwrap();

        assert_eq!(reopened.editor.scene.nodes[frame_b], orig_frame_b);
        assert_eq!(reopened.editor.scene.nodes[a1], orig_a1);
        assert_eq!(reopened.editor.scene.nodes[b1], orig_b1);
        assert_eq!(reopened.editor.scene.nodes[loose].x, 1234.);
        assert_eq!(reopened.editor.scene.nodes[a2].y, 222.);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn individually_selected_child_never_permits_sibling_or_parent() {
        let (root, mut s) = fresh_project("child-only");
        let (frame_a, _frame_b, a1, a2, _b1, _loose) = setup_two_frames(&mut s);
        let orig_frame_a = s.editor.scene.nodes[frame_a].clone();
        let orig_a1 = s.editor.scene.nodes[a1].clone();
        let orig_a2 = s.editor.scene.nodes[a2].clone();

        s.editor.sel = Some(a1);
        s.editor.extra.clear();
        s.editor.scope = vec![a1];
        s.editor.prompt = rune::TextEdit::new("Only this circle");
        invite(&mut s);

        let req_id = {
            let p = s.editor.pending.as_ref().expect("pending request");
            assert_eq!(p.target_count(), 1);
            let raw = fs::read_to_string(p.file.with_file_name("request.json")).unwrap();
            let parsed: serde_json::Value = serde_json::from_str(&raw).unwrap();
            let targets = parsed["targets"].as_array().unwrap();
            assert_eq!(targets.len(), 1);
            assert_eq!(targets[0]["layer"]["name"], "Circle");
            p.request.clone()
        };

        // Attempting to edit target 1 (sibling) alongside target 0 is rejected.
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Touch sibling","edits":[{{"target":0,"move_by":[4,0]}},{{"target":1,"move_by":[9,0]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.editor.scene.nodes[a1], orig_a1);
        assert_eq!(s.editor.scene.nodes[a2], orig_a2);
        assert_eq!(s.editor.scene.nodes[frame_a], orig_frame_a);
        assert!(s.editor.versions.is_empty());

        // Single out-of-range edit targeting index 1 also fails closed.
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Sibling only","edits":[{{"target":1,"move_by":[9,0]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert!(proposal(&s).is_err());
        assert!(apply_checked(&mut s).is_err());
        assert_eq!(s.editor.scene.nodes[a1], orig_a1);
        assert_eq!(s.editor.scene.nodes[a2], orig_a2);
        assert!(s.editor.versions.is_empty());

        // Breaking the selected child's parent frame dependency invalidates the pending request.
        cancel(&mut s);
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Move child","edits":[{{"target":0,"move_by":[3,0]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert!(proposal(&s).is_ok());
        s.editor.scene.nodes[frame_a].name = "Square".into();
        s.editor.scene.nodes[frame_a].frame = false;
        s.editor.scene.nodes[frame_a].frame_title = None;
        assert!(proposal(&s).is_err());
        assert!(apply_checked(&mut s).is_err());
        reselect(&mut s);
        assert_eq!(s.tone, Tone::Bad);
        assert!(s.editor.versions.is_empty());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn changed_frame_membership_and_child_locks_fail_closed() {
        let (root, mut s) = fresh_project("membership");
        let (frame_a, frame_b, a1, a2, _b1, loose) = setup_two_frames(&mut s);
        let orig_a1 = s.editor.scene.nodes[a1].clone();

        // Moving another layer INTO the selected frame invalidates a pending reply,
        // even when every original target's bytes are unchanged.
        s.editor.sel = Some(frame_a);
        s.editor.extra.clear();
        s.editor.scope = vec![frame_a];
        s.editor.prompt = rune::TextEdit::new("Adjust Frame A");
        s.editor.auto_apply = true;
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        s.editor.scene.nodes[loose].parent = Some(frame_a);
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Move child","edits":[{{"target":1,"move_by":[6,0]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert_eq!(s.editor.scene.nodes[a1], orig_a1);
        assert!(s.editor.versions.is_empty());
        assert!(proposal(&s).is_err());
        assert!(apply_checked(&mut s).is_err());
        s.editor.sel = Some(frame_b);
        assert!(!s.editor.pending.as_ref().unwrap().can_reselect(&s));
        reselect(&mut s);
        assert_eq!(s.tone, Tone::Bad);
        assert_eq!(s.editor.selection(), vec![frame_b]);
        cancel(&mut s);

        // Moving a child OUT of the selected frame invalidates the reply even if the edited child stayed.
        s.editor.scene.nodes[loose].parent = None;
        s.editor.sel = Some(frame_a);
        s.editor.extra.clear();
        s.editor.scope = vec![frame_a];
        s.editor.auto_apply = true;
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        s.editor.scene.nodes[a2].parent = Some(frame_b);
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Move remaining child","edits":[{{"target":1,"move_by":[6,0]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert_eq!(s.editor.scene.nodes[a1], orig_a1);
        assert!(s.editor.versions.is_empty());
        assert!(proposal(&s).is_err());
        assert!(apply_checked(&mut s).is_err());
        cancel(&mut s);

        // Locking a child of a selected frame blocks invite and pauses auto-apply.
        s.editor.scene.nodes[a2].parent = Some(frame_a);
        let mut human = crate::session::Session::new(&root);
        human.enable().unwrap();
        let mut peer = crate::session::Session::with_client_id(&root, "peer-b");
        peer.enable().unwrap();
        assert!(peer.acquire(a1));
        s.editor.session = Some(human);

        invite(&mut s);
        assert!(s.editor.pending.is_none());
        assert_eq!(s.tone, Tone::Bad);

        peer.release(a1);
        s.editor.auto_apply = true;
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        assert!(peer.acquire(a2));
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Move unlocked child","edits":[{{"target":1,"move_by":[6,0]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert_eq!(s.editor.scene.nodes[a1], orig_a1);
        assert!(s.editor.versions.is_empty());
        assert!(proposal(&s).is_err());

        peer.release(a2);
        peer.disable();
        if let Some(mut live) = s.editor.session.take() {
            live.disable();
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn partial_reply_grace_recovers_and_skips_reprocessing_unchanged_bad_reply() {
        let (root, mut s) = fresh_project("partial-grace");
        let id = s.editor.scene.order[1];
        let original = s.editor.scene.nodes[id].clone();

        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Transient write");
        s.editor.auto_apply = true;
        invite(&mut s);

        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        let reply_path = s.editor.pending.as_ref().unwrap().file.clone();

        // Non-atomic truncated write enters grace period without rejecting pending.
        fs::write(&reply_path, format!(r#"{{"request":"{req_id}","summary":"#)).unwrap();
        let t0 = Instant::now();
        assert!(!poll_pending_at(&mut s, t0));
        assert!(s.editor.pending.is_some());
        assert_eq!(s.editor.pending.as_ref().unwrap().parse_attempts, 1);
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());

        // Polling again while unchanged within grace skips re-reading/re-parsing.
        assert!(!poll_pending_at(&mut s, t0 + Duration::from_millis(200)));
        assert!(s.editor.pending.is_some());
        assert_eq!(s.editor.pending.as_ref().unwrap().parse_attempts, 1);

        // Completing the write within grace recovers and applies cleanly.
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Recovered","edits":[{{"target":0,"move_by":[12,0]}}]}}"#
            ),
        );
        assert!(poll_pending_at(&mut s, t0 + Duration::from_millis(250)));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.editor.scene.nodes[id].x, original.x + 12.);
        assert_eq!(s.editor.versions.len(), 1);

        // A permanently broken reply is not reprocessed while unchanged and is rejected once grace expires.
        s.editor.prompt = rune::TextEdit::new("Broken write");
        invite(&mut s);
        let reply_path = s.editor.pending.as_ref().unwrap().file.clone();
        fs::write(&reply_path, b"{\"request\":\"broken").unwrap();
        let t1 = Instant::now();
        assert!(!poll_pending_at(&mut s, t1));
        assert_eq!(s.editor.pending.as_ref().unwrap().parse_attempts, 1);
        assert!(!poll_pending_at(&mut s, t1 + Duration::from_millis(250)));
        assert_eq!(s.editor.pending.as_ref().unwrap().parse_attempts, 1);
        assert!(poll_pending_at(&mut s, t1 + REPLY_GRACE));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.tone, Tone::Bad);
        assert_eq!(s.editor.versions.len(), 1);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn capped_io_and_bad_envelope_reject_without_applying() {
        let (root, mut s) = fresh_project("capped-envelope");
        let id = s.editor.scene.order[1];
        let original = s.editor.scene.nodes[id].clone();

        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Check caps");
        s.editor.auto_apply = true;
        invite(&mut s);

        // Oversized reply (> 512 KiB) is rejected immediately without applying or checkpointing.
        let reply_path = s.editor.pending.as_ref().unwrap().file.clone();
        fs::write(&reply_path, vec![b' '; (MAX_REPLY_BYTES + 1) as usize]).unwrap();
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.tone, Tone::Bad);
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());

        // Wrong request ID is rejected immediately without grace or applying.
        s.editor.auto_apply = true;
        invite(&mut s);
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            r#"{"request":"wrong-id","summary":"Wrong","edits":[{"target":0,"move_by":[8,0]}]}"#,
        );
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.tone, Tone::Bad);
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());

        // Out-of-scope target index is rejected immediately without applying.
        s.editor.auto_apply = true;
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Out of scope","edits":[{{"target":4,"move_by":[8,0]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.tone, Tone::Bad);
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn apply_checked_avoids_phantom_revisions_on_publish_failure_and_keeps_checkpoint_on_success() {
        let (root, mut s) = fresh_project("no-phantom");
        let id = s.editor.scene.order[1];
        let original = s.editor.scene.nodes[id].clone();
        let history_dir = root.join(".atomic-history");

        let mut human = crate::session::Session::new(&root);
        human.enable().unwrap();
        let mut peer = crate::session::Session::with_client_id(&root, "peer-b");
        peer.enable().unwrap();

        // Peer publishes an extra locked node unknown to human so human.publish(&next) fails.
        let mut peer_scene = s.editor.scene.clone();
        let extra = peer_scene.add(Node::new("Square", 400., 400.));
        peer.publish(&peer_scene).unwrap();
        assert!(peer.acquire(extra));
        s.editor.session = Some(human);

        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Nudge right");
        invite(&mut s);
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Nudge","edits":[{{"target":0,"move_by":[10,0]}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.as_ref().unwrap().ready());

        // Publish fails -> no phantom version in memory or on disk, and target lock is released.
        assert!(apply_checked(&mut s).is_err());
        assert_eq!(s.editor.scene.nodes[id], original);
        assert!(s.editor.versions.is_empty());
        let disk_revisions = fs::read_dir(&history_dir)
            .map(|entries| entries.count())
            .unwrap_or(0);
        assert_eq!(disk_revisions, 0);
        assert!(peer.acquire(id));
        peer.release(id);

        // Once the peer releases the conflicting lock, apply succeeds and the pre-apply checkpoint survives.
        peer.release(extra);
        apply_checked(&mut s).unwrap();
        assert_eq!(s.editor.scene.nodes[id].x, original.x + 10.);
        assert_eq!(s.editor.versions.len(), 1);
        assert!(s.editor.versions[0].is_file());

        peer.disable();
        if let Some(mut live) = s.editor.session.take() {
            live.disable();
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn discard_clears_agent_state_and_writes_cancel_marker_without_touching_status() {
        let (root, mut s) = fresh_project("discard");
        let id = s.editor.scene.order[1];

        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Pending request");
        invite(&mut s);

        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        let cancel_path = s
            .editor
            .pending
            .as_ref()
            .unwrap()
            .file
            .with_file_name("cancel.json");
        s.editor.auto_apply = true;
        s.editor.ask = true;
        s.status = "Switching project".into();
        s.tone = Tone::Good;

        discard(&mut s.editor);

        assert!(s.editor.pending.is_none());
        assert!(s.editor.scope.is_empty());
        assert!(!s.editor.auto_apply);
        assert!(!s.editor.ask);
        assert_eq!(s.status, "Switching project");
        assert_eq!(s.tone, Tone::Good);

        let cancel_raw = fs::read_to_string(&cancel_path).unwrap();
        let cancel_json: serde_json::Value = serde_json::from_str(&cancel_raw).unwrap();
        assert_eq!(cancel_json["version"], 1);
        assert_eq!(cancel_json["request"], req_id);
        assert_eq!(cancel_json["cancelled"], true);

        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn request_allowed_lists_all_builtin_finishes_in_kebab_case_and_accepts_them() {
        let (root, mut s) = fresh_project("finishes");
        let id = s.editor.scene.order[1];

        s.editor.sel = Some(id);
        s.editor.extra.clear();
        s.editor.scope = vec![id];
        s.editor.prompt = rune::TextEdit::new("Try halftone");
        s.editor.auto_apply = true;
        invite(&mut s);

        let req_path = s
            .editor
            .pending
            .as_ref()
            .unwrap()
            .file
            .with_file_name("request.json");
        let req_id = s.editor.pending.as_ref().unwrap().request.clone();
        let parsed: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&req_path).unwrap()).unwrap();
        assert_eq!(parsed["version"], 1);
        let allowed = parsed["allowed"].as_str().expect("allowed string");

        for finish in Finish::STUDIO
            .iter()
            .chain(Finish::COLLECTIONS.iter().flat_map(|group| group.iter()))
        {
            let name = serde_json::to_value(finish)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned();
            assert!(
                allowed.contains(&name),
                "request.allowed missing built-in finish {name}"
            );
        }

        write_reply(
            s.editor.pending.as_ref().unwrap(),
            &format!(
                r#"{{"request":"{req_id}","summary":"Halftone CMYK","edits":[{{"target":0,"finish":"halftone-cmyk","shimmer":true}}]}}"#
            ),
        );
        assert!(poll_pending(&mut s));
        assert!(s.editor.pending.is_none());
        assert_eq!(s.editor.scene.nodes[id].finish, Finish::HalftoneCmyk);
        assert!(s.editor.scene.nodes[id].shimmer);

        let _ = fs::remove_dir_all(root);
    }
}
