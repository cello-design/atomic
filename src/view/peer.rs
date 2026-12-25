use crate::headless::Picker as _;
use super::*;
use crate::link::{Link, Message};
use crate::movie_sync;
use crate::reconcile;
use crate::scene::{Id, Scene};
use serde::Deserialize;
use std::{
    net::Ipv4Addr,
    sync::mpsc::{self, Receiver},
    time::{Duration, Instant, SystemTime},
};
#[derive(Deserialize)]
struct Pair {
    pc: Ipv4Addr,
    mac: Ipv4Addr,
}
fn config_path() -> Option<PathBuf> {
    let home = std::env::var_os("USERPROFILE").or_else(|| std::env::var_os("HOME"))?;
    Some(PathBuf::from(home).join(".atomic-devices.json"))
}
/// True when a pair of devices has been set up on this computer.
pub(super) fn configured() -> bool {
    config_path().is_some_and(|p| p.is_file())
}
fn connect(host: bool) -> Result<Link, String> {
    let config = std::fs::read(config_path().ok_or("No home directory")?)
        .map_err(|_| "Set up the Tailscale pair in ~/.atomic-devices.json")?;
    let pair: Pair = serde_json::from_slice(&config).map_err(|e| e.to_string())?;
    if host {
        Link::host(pair.pc, pair.mac)
    } else {
        Link::join(pair.pc)
    }
}
enum Rendered {
    Picture(Vec<u8>),
    Movie(movie_sync::Sender),
}
struct PendingRender {
    movie: Option<movie_sync::Receiver>,
    activity: Instant,
    revision: u64,
    path: PathBuf,
    source: crate::receipt::Receipt,
    dimensions: (u32, u32),
    slate: bool,
}

#[derive(Default)]
struct Lease {
    ids: Vec<Id>,
    renewed: Option<Instant>,
}
impl Lease {
    fn set(&mut self, ids: Vec<Id>) {
        self.ids = ids;
        self.renewed = Some(Instant::now());
    }
    fn locked(&self, id: Id) -> bool {
        self.renewed
            .is_some_and(|t| t.elapsed() < Duration::from_secs(5))
            && self.ids.contains(&id)
    }
}

struct RenderPlan {
    movie: Option<u64>,
    transition: bool,
    revision: u64,
    selected: Vec<Id>,
    scale: u8,
    clear: bool,
    mono: bool,
    slate: bool,
}

fn render_on_pc(
    root: PathBuf,
    scene: crate::scene::Scene,
    pack: StylePack,
    plan: RenderPlan,
) -> Result<Rendered, String> {
    if let Some(job) = plan.movie {
        let task = if plan.transition {
            let &[start, end] = plan.selected.as_slice() else {
                return Err("Select a start and end frame".into());
            };
            let clip = crate::animation::Clip::new(&scene, start, end, &pack)?;
            crate::slate::Job::between(&root, clip, &pack, plan.scale as f64, plan.clear)?
        } else {
            crate::slate::Job::new(&root, scene, &pack, plan.scale as f64, plan.clear, true)?
        };
        let (path, _) = task.run()?;
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("mov"))
        {
            return Err("Install the Slate runner on the PC to verify movies".into());
        }
        return movie_sync::Sender::open(plan.revision, job, &path).map(Rendered::Movie);
    }
    let png = if plan.slate {
        let job =
            crate::slate::Job::new(&root, scene, &pack, plan.scale as f64, plan.clear, false)?;
        let (path, _) = job.run()?;
        if !path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("png"))
        {
            return Err("Install the Slate runner on the PC to verify picture jobs".into());
        }
        std::fs::read(path).map_err(|e| e.to_string())?
    } else {
        crate::output::gpu_png(&scene, &pack, plan.scale as f64, plan.clear)?
    };
    if png.len() > crate::link::MAX_PNG_BYTES {
        return Err("PC render is over 16 MiB. Try 1× or select a smaller frame.".into());
    }
    Ok(Rendered::Picture(png))
}

fn check_png(bytes: &[u8], dimensions: (u32, u32)) -> Result<(), String> {
    use image::ImageFormat;
    let reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), ImageFormat::Png);
    if reader.into_dimensions().ok() != Some(dimensions) {
        return Err("PC returned a different image size".into());
    }
    image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .map_err(|_| "PC returned an incomplete image")?;
    Ok(())
}

pub(super) struct Peer {
    comments_sent:std::collections::HashSet<String>,
    link: Link,
    media: crate::media_sync::MediaSync,
    host: bool,
    ready: bool,
    init: bool,
    rev: u64,
    pending: bool,
    lease: Lease,
    sent_lease: Vec<Id>,
    last_send: Instant,
    last_pack: StylePack,
    render: Option<(u64, Receiver<Result<Rendered, String>>)>,
    upload: Option<movie_sync::Sender>,
    waiting: Option<PendingRender>,
    sent_scene: Option<Scene>,
    confirmed: Option<(Scene, StylePack)>,
    deferred: Option<Message>,
    epoch: u64,
    #[cfg(test)]
    shared_root: Option<PathBuf>,
    last_cursor: Option<[f64; 2]>,
}
impl Peer {
    fn new(link: Link, host: bool, s: &State) -> Self {
        Self {
            link,
            comments_sent:Default::default(),
            media: Default::default(),
            host,
            ready: false,
            init: host,
            rev: 1,
            pending: false,
            lease: Lease::default(),
            sent_lease: vec![],
            last_send: Instant::now(),
            last_pack: s.doc.pack.clone(),
            render: None,
            upload: None,
            waiting: None,
            sent_scene: None,
            confirmed: None,
            deferred: None,
            epoch: 0,
            #[cfg(test)]
            shared_root: None,
            last_cursor: None,
        }
    }
    pub(super) fn locked(&self, id: Id) -> bool {
        self.lease.locked(id)
    }
    pub(super) fn is_client(&self) -> bool {
        !self.host
    }
    fn render_error(&self, revision: u64, reason: &str) -> Result<(), String> {
        self.link
            .send(Message::Error(format!("Render {revision} · {reason}")))
    }
    fn launch(&mut self, s: &mut State, plan: RenderPlan) -> Result<(), String> {
        if plan.revision != self.rev
            || self.render.is_some()
            || self.upload.is_some()
            || s.editor.drag.is_some()
            || s.editor.publish
            || s.pack() != &self.last_pack
        {
            return self.render_error(plan.revision, "Busy or stale revision · Retry render");
        }
        let scene = match s.editor.output_for(&plan.selected, plan.mono) {
            Ok(scene) => scene,
            Err(err) => return self.render_error(plan.revision, &err),
        };
        let (tx, rx) = mpsc::channel();
        let pack = s.doc.pack.clone();
        let root = s
            .editor
            .file
            .parent()
            .ok_or("Open a project first")?
            .to_owned();
        let revision = plan.revision;
        self.render = Some((revision, rx));
        std::thread::spawn(move || {
            let _ = tx.send(render_on_pc(root, scene, pack, plan));
        });
        s.status = format!("Rendering revision {revision} on the PC GPU…");
        Ok(())
    }
    fn snapshot(&mut self, s: &State) -> Result<(), String> {
        self.link.send(Message::Snapshot {
            revision: self.rev,
            scene: s.editor.scene.clone(),
            pack: s.doc.pack.clone(),
        })?;
        if !self.host {
            self.sent_scene = Some(s.editor.scene.clone())
        }
        self.last_pack = s.doc.pack.clone();
        Ok(())
    }
    fn offline(&mut self, s: &mut State) {
        self.ready = false;
        self.lease = Lease::default();
        self.sent_lease.clear();
        self.last_cursor = None;
        self.waiting = None;
        self.render = None;
        self.upload = None;
        self.deferred = None;
        s.editor.peers.clear();
        s.status = "Mac offline · Waiting for it to rejoin".into();
    }

    fn update(&mut self, s: &mut State) -> Result<bool, String> {
        // An in-flight send can race a disconnect between polls. Keep the listening socket
        // alive, and never resume an earlier connection's upload after a new handshake.
        let lost = self.host
            && self.ready
            && (!self.link.is_connected() || self.epoch != self.link.connection_epoch());
        if lost {
            self.offline(s);
        }
        match self.step(s) {
            Err(_)
                if self.host
                    && (!self.link.is_connected()
                        || self.epoch != self.link.connection_epoch()) =>
            {
                self.offline(s);
                Ok(true)
            }
            result => result.map(|changed| changed || lost),
        }
    }

    fn step(&mut self, s: &mut State) -> Result<bool, String> {
        let mut changed = false;
        if self
            .waiting
            .as_ref()
            .is_some_and(|j| j.activity.elapsed() > Duration::from_secs(600))
        {
            self.waiting = None;
            s.status = "No response from the PC in ten minutes. Try again.".into();
            s.tone = Tone::Bad;
            changed = true;
        }
        for _ in 0..32 {
            // Keep the control and render queues moving during long drags. Only document
            // replacement is deferred. The newest complete snapshot supersedes older ones.
            let deferred = if s.editor.drag.is_none() {
                self.deferred.take()
            } else {
                None
            };
            let Some(msg) = deferred.or_else(|| self.link.recv()) else {
                break;
            };
            if self.host
                && !self.ready
                && !matches!(msg, Message::Connected | Message::Disconnected(_))
            {
                continue;
            }
            if s.editor.drag.is_some() && matches!(msg, Message::Snapshot { .. }) {
                self.deferred = Some(msg);
                continue;
            }
            changed = true;
            match msg {
                Message::Comment(event) if self.init && event.project==s.editor.scene.project_id=>{
                    let id=event.id.clone();
                    if let Err(err)=comments::receive(&mut s.editor,event){
                        s.status=format!("Comment not saved · {err}");
                        s.tone=Tone::Bad;
                    }else{ self.comments_sent.insert(id); }
                }
                Message::Comment(_)=>{}
                Message::Connected => {
                    self.comments_sent.clear();
                    self.epoch = self.link.connection_epoch();
                    self.ready = true;
                    self.lease = Lease::default();
                    self.sent_lease.clear();
                    self.last_cursor = None;
                    if self.host {
                        self.snapshot(s)?;
                        s.editor.publish = false;
                        s.status = "Mac connected".into()
                    } else {
                        s.status = "Receiving the PC canvas…".into()
                    }
                }
                Message::Disconnected(_) if self.host => self.offline(s),
                Message::Disconnected(reason) => {
                    return Err(format!("Disconnected · Local work kept · {reason}"));
                }
                msg @ (Message::MediaRequest { .. }
                | Message::MediaChunk { .. }
                | Message::MediaUnavailable { .. })
                    if self.init && self.ready =>
                {
                    if let Some(dir) = s.editor.file.parent()
                        && self
                            .media
                            .handle(&self.link, dir, &s.editor.scene.media_refs, msg)?
                    {
                        board::refresh_missing();
                    }
                }
                Message::Cursor(x, y) => s.editor.peers = vec![("peer".into(), x, y)],
                Message::Lease(id) => self.lease.set(id.into_iter().collect()),
                Message::Leases(ids) => self.lease.set(ids),
                Message::Snapshot {
                    revision,
                    scene,
                    pack,
                } => {
                    scene.validate()?;
                    if self.init && scene.project_id != s.editor.scene.project_id {
                        return Err("This peer is editing a different project".into());
                    }
                    if REQUIRED_PALETTE
                        .iter()
                        .any(|name| pack.palette.get(name).and_then(parse_hex).is_none())
                    {
                        return Err("Unusable palette from peer".into());
                    }
                    if self.host && (s.editor.publish || self.last_pack != s.doc.pack) {
                        // The outgoing snapshot below will include our new local revision.
                        continue;
                    }
                    if self.host && revision != self.rev {
                        self.snapshot(s)?;
                        continue;
                    }
                    if !self.host && self.init && revision <= self.rev {
                        continue;
                    }
                    if !self.init {
                        let home = PathBuf::from(
                            std::env::var_os("HOME")
                                .or_else(|| std::env::var_os("USERPROFILE"))
                                .unwrap_or_default(),
                        );
                        let dir = home.join("Documents/Atomic Projects").join(format!(
                            "Shared {}",
                            SystemTime::now()
                                .duration_since(SystemTime::UNIX_EPOCH)
                                .unwrap_or_default()
                                .as_millis()
                        ));
                        #[cfg(test)]
                        let dir = self.shared_root.clone().unwrap_or(dir);
                        if s.editor.changed || s.dirty() || s.editor.job.is_some() {
                            return Err("Save this project before joining the PC".into());
                        }
                        if s.editor.file.is_file() {
                            s.editor.previous_copy = Some(s.editor.file.clone());
                        }
                        s.tab_id=navigation::fresh_id();
                        s.editor.page=Default::default();
                        s.editor.file = dir.join("atomic.json");
                        s.editor.baseline = Default::default();
                        workspace::load(&mut s.editor);
                        s.doc = Document::new(&dir.join("style.json"), pack.clone());
                        s.saved = None;
                    }
                    let joining = !self.init;
                    let own_ack = !self.host
                        && self.pending
                        && self.rev + 1 == revision
                        && self.last_pack == pack
                        && self
                            .sent_scene
                            .as_ref()
                            .is_some_and(|sent| reconcile::same(&scene, sent));
                    let remote = if !self.host {
                        Some((scene.clone(), pack.clone()))
                    } else {
                        None
                    };
                    if !own_ack {
                        let editing = !self.host
                            && self.init
                            && (self.pending || s.editor.publish || self.last_pack != s.doc.pack);
                        let mut next = scene;
                        let mut style = pack;
                        let mut needs_publish = false;
                        if editing {
                            let (base, old_pack) =
                                self.confirmed.as_ref().ok_or("Missing shared revision")?;
                            let merged = reconcile::merge(base, &s.editor.scene, &next);
                            let colors = reconcile::choose(old_pack, &s.doc.pack, &style);
                            match (merged, colors) {
                                (Ok(combined), Some(resolved)) => {
                                    needs_publish =
                                        !reconcile::same(&combined, &next) || *resolved != style;
                                    next = combined;
                                    style = resolved.clone();
                                }
                                (issue, _) => {
                                    project::checkpoint(s, "conflicting-copy")?;
                                    return Err(format!(
                                        "{} · Local copy in Versions. Save before rejoining.",
                                        issue.err().unwrap_or_else(|| {
                                            "Both devices changed the design system".into()
                                        })
                                    ));
                                }
                            }
                        }
                        if self.init {
                            project::before_sync(&mut s.editor, &s.doc.pack)?;
                        }
                        let mut next = next;
                        next.root = s.editor.file.parent().map(std::path::Path::to_path_buf);
                        s.editor.scene = next;
                        s.doc.pack = style;
                        s.editor.changed = true;
                        if joining {
                            super::agent::discard(&mut s.editor);
                            s.editor.reset_navigation();
                            s.editor.sequence = None;
                            s.editor.sel = None;
                            s.editor.extra.clear();
                            s.editor.agent = None;
                            s.editor.prompt = rune::TextEdit::default();
                            comments::load(&mut s.editor);
                        } else {
                            let e = &mut s.editor;
                            e.sel = e.sel.filter(|id| e.scene.nodes.contains_key(*id));
                            e.extra.retain(|id| e.scene.nodes.contains_key(*id));
                        }
                        s.editor.undo.clear();
                        s.editor.redo.clear();
                        if joining {
                            s.editor.reset();
                        }
                        sequence::refresh(s);
                        s.editor.publish = needs_publish;
                        self.last_pack = s.doc.pack.clone();
                    }
                    self.init = true;
                    self.pending = false;
                    self.sent_scene = None;
                    self.confirmed = remote;
                    if self.host {
                        self.rev += 1;
                        self.snapshot(s)?;
                    } else {
                        self.rev = revision;
                    }
                    s.status = if joining && s.editor.previous_copy.is_some() {
                        "Joined PC · Find the previous local copy in Versions".into()
                    } else {
                        format!("Shared canvas · revision {}", self.rev)
                    };
                }
                Message::Render(revision) if self.host => self.launch(
                    s,
                    RenderPlan {
                        movie: None,
                        transition: false,
                        revision,
                        selected: vec![],
                        scale: 2,
                        clear: false,
                        mono: false,
                        slate: false,
                    },
                )?,
                Message::RenderSelection {
                    revision,
                    selected,
                    scale,
                    clear,
                    mono,
                    slate,
                } if self.host => self.launch(
                    s,
                    RenderPlan {
                        movie: None,
                        transition: false,
                        revision,
                        selected,
                        scale,
                        clear,
                        mono,
                        slate,
                    },
                )?,
                Message::RenderMovie {
                    revision,
                    job,
                    selected,
                    scale,
                    clear,
                    mono,
                    transition,
                } if self.host => self.launch(
                    s,
                    RenderPlan {
                        movie: Some(job),
                        transition,
                        revision,
                        selected,
                        scale,
                        clear,
                        mono,
                        slate: true,
                    },
                )?,
                chunk @ Message::MovieChunk {
                    revision,
                    job: number,
                    ..
                } if !self.host => {
                    if let Some(job) = self.waiting.as_mut()
                        && let Some(movie) = job.movie.as_mut()
                        && movie.matches(revision, number)
                    {
                        job.activity = Instant::now();
                        match movie.handle(chunk) {
                            Ok(false) => {
                                s.status = format!(
                                    "Receiving Slate movie · {:.0}%",
                                    movie.progress() * 100.
                                );
                            }
                            Ok(true) => {
                                let job = self.waiting.take().unwrap();
                                match workspace::record(s, job.source, job.path.clone()) {
                                    Ok(()) => {
                                        s.status = format!(
                                            "Slate movie · revision {} · {}",
                                            job.revision,
                                            job.path.display()
                                        );
                                        s.tone = Tone::Good;
                                    }
                                    Err(err) => {
                                        s.status = err;
                                        s.tone = Tone::Bad;
                                    }
                                }
                            }
                            Err(err) => {
                                self.waiting = None;
                                s.status = err;
                                s.tone = Tone::Bad;
                            }
                        }
                    }
                }
                Message::Rendered { revision, png } if !self.host => {
                    if self
                        .waiting
                        .as_ref()
                        .is_some_and(|j| j.movie.is_some() || j.revision != revision)
                    {
                        continue;
                    }
                    if let Some(job) = self.waiting.take() {
                        let path = job.path;
                        let saved = check_png(&png, job.dimensions)
                            .and_then(|_| atomic_write(&path, &png).map_err(|e| e.to_string()))
                            .and_then(|_| workspace::record(s, job.source, path.clone()));
                        match saved {
                            Ok(()) => {
                                s.tone = Tone::Good;
                                s.status = format!(
                                    "{} · revision {revision} · {}",
                                    if job.slate {
                                        "Slate verified on PC"
                                    } else {
                                        "PC render"
                                    },
                                    path.display()
                                );
                            }
                            Err(err) => {
                                s.status = err;
                                s.tone = Tone::Bad;
                            }
                        }
                    }
                }
                Message::Error(err) => {
                    if let Some(info) = err.strip_prefix("Render ")
                        && let Some((version, reason)) = info.split_once(" · ")
                        && let Ok(version) = version.parse::<u64>()
                    {
                        if self
                            .waiting
                            .as_ref()
                            .is_none_or(|job| job.revision != version)
                        {
                            continue;
                        }
                        self.waiting = None;
                        s.status = reason.to_owned();
                    } else {
                        s.status = err;
                    }
                    s.tone = Tone::Bad;
                }
                _ => {}
            }
        }
        if let Some(ref mut upload) = self.upload {
            match upload.tick(&self.link) {
                Ok(true) => {
                    s.status = "Slate movie sent to Mac".into();
                    self.upload = None;
                    changed = true;
                }
                Ok(false) => {
                    let status = format!("Sending Slate movie · {:.0}%", upload.progress() * 100.);
                    if status != s.status {
                        s.status = status;
                        changed = true;
                    }
                }
                Err(err) => {
                    let revision = upload.revision();
                    self.upload = None;
                    s.tone = Tone::Bad;
                    s.status = err;
                    self.render_error(revision, "Movie transfer interrupted")?;
                    changed = true;
                }
            }
        }
        if let Some((revision, rx)) = &self.render {
            let revision = *revision;
            match rx.try_recv() {
                Ok(result) => {
                    self.render = None;
                    match result {
                        Ok(Rendered::Picture(png)) => {
                            self.link.send(Message::Rendered { revision, png })?;
                            s.status = format!("PC GPU rendered revision {revision}");
                        }
                        Ok(Rendered::Movie(upload)) => {
                            self.upload = Some(upload);
                            s.status = "Slate verified the movie · Sending to Mac".into();
                        }
                        Err(err) => {
                            s.status = err;
                            s.tone = Tone::Bad;
                            self.render_error(
                                revision,
                                "PC render failed. Check the project and Slate on the PC.",
                            )?;
                        }
                    }
                    changed = true
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.render = None;
                    self.waiting = None;
                    self.render_error(revision, "GPU job stopped")?;
                }
                Err(_) => {}
            }
        }
        if self.ready && self.init {
            let e = &mut s.editor;
            let all=e.page.comments.log.all();
            if all.len()>self.comments_sent.len() && self.link.outbound_len()<3 {
                for event in all {
                    if self.comments_sent.contains(&event.id) || event.project!=e.scene.project_id{continue;}
                    if self.link.outbound_len()>=6{break;}
                    self.link.send(Message::Comment(event.clone()))?;
                    self.comments_sent.insert(event.id.clone());
                }
            }
            if self.last_cursor != Some(e.cursor) {
                self.link.send(Message::Cursor(e.cursor[0], e.cursor[1]))?;
                self.last_cursor = Some(e.cursor);
            }
            let lease = if e.drag.is_some() {
                e.scene.scope(&e.selection())
            } else {
                vec![]
            };
            if lease != self.sent_lease
                || (!lease.is_empty() && self.last_send.elapsed() > Duration::from_secs(1))
            {
                self.link.send(Message::Leases(lease.clone()))?;
                self.sent_lease = lease;
                self.last_send = Instant::now();
            }
            if e.drag.is_none() && !self.pending && (e.publish || s.doc.pack != self.last_pack) {
                e.publish = false;
                if self.host {
                    self.rev += 1;
                } else {
                    self.pending = true
                }
                self.snapshot(s)?;
            }
        }
        if self.ready
            && self.init
            && let Some(dir) = s.editor.file.parent()
            && self
                .media
                .tick(&self.link, dir, &s.editor.scene.media_refs)?
        {
            board::refresh_missing();
            changed = true;
        }
        Ok(changed)
    }
    fn submit(&mut self, s: &mut State, path: PathBuf, slate: bool) -> Result<(), String> {
        if self.host
            || !self.ready
            || !self.init
            || self.pending
            || self.waiting.is_some()
            || s.editor.publish
            || s.editor.drag.is_some()
            || self.last_pack != s.doc.pack
        {
            return Err("Wait for sync before rendering".into());
        }
        let movie = slate
            && path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("mov"));
        if !movie && s.editor.sequence.is_some() {
            return Err("Choose a local still or a PC Slate movie for a transition".into());
        }
        if (!movie
            && !path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("png")))
            || path.components().any(|v| {
                v.as_os_str()
                    .to_string_lossy()
                    .to_lowercase()
                    .starts_with(".atomic-")
            })
        {
            return Err("Choose an output outside Atomic’s project data".into());
        }
        let scene = sequence::still(&s.editor)?;
        let (w, h, _) = crate::output::size(&scene, if s.editor.double { 2. } else { 1. })?;
        let next = if movie {
            if !(64..=3840).contains(&w) || !(64..=3840).contains(&h) || (w | h) & 1 != 0 {
                return Err("Slate movies need even dimensions from 64 to 3840 px".into());
            }
            let id = uuid::Uuid::new_v4().as_u128() as u64;
            Some((id, movie_sync::Receiver::new(self.rev, id, &path)?))
        } else {
            None
        };
        let source = workspace::source(
            s,
            if movie {
                "Slate PC MOV"
            } else if slate {
                "Slate PC PNG"
            } else {
                "PC PNG"
            },
        )?;
        let recv = if let Some((job, recv)) = next {
            let selected = if source.selected.is_empty() {
                s.editor.scene.order.clone()
            } else {
                source.selected.clone()
            };
            self.link.send(Message::RenderMovie {
                transition: s.editor.sequence.is_some(),
                revision: self.rev,
                job,
                selected,
                scale: source.scale as u8,
                clear: source.clear,
                mono: source.mono,
            })?;
            Some(recv)
        } else {
            self.link.send(Message::RenderSelection {
                revision: self.rev,
                selected: source.selected.clone(),
                scale: source.scale as u8,
                clear: source.clear,
                mono: source.mono,
                slate,
            })?;
            None
        };
        self.waiting = Some(PendingRender {
            movie: recv,
            activity: Instant::now(),
            revision: self.rev,
            path,
            source,
            dimensions: (w, h),
            slate,
        });
        s.status = if movie {
            "Rendering ProRes on the PC…"
        } else if slate {
            "Verifying artwork on the PC via Slate…"
        } else {
            "Rendering on the PC… "
        }
        .into();
        Ok(())
    }
}
impl Peer {
    pub(super) fn busy(&self)->bool {self.render.is_some() || self.upload.is_some() || self.waiting.is_some()}
}
pub(super) fn toggle(s: &mut State) {
    if s.editor.peer.as_ref().is_some_and(Peer::busy) {
        s.status="Finish the current transfer before disconnecting".into();
        s.tone=Tone::Bad;
        return;
    }
    if s.editor.peer.is_none() && navigation::other_peer(s) {
        s.status="Another project is already paired · Disconnect it in Settings first".into();
        s.tone=Tone::Bad;
        return;
    }
    if s.editor.peer.take().is_some() {
        s.editor.peers.clear();
        s.status = "Sharing stopped · Local copy kept".into();
        return;
    }
    if s.editor.session.is_some() {
        s.status = "Leave the local session first".into();
        return;
    }
    let host = cfg!(target_os = "windows");
    if !host && (s.editor.changed || s.dirty()) {
        editor::save_or_stop(s);
        if s.editor.changed || s.dirty() {
            return;
        }
    }
    match connect(host) {
        Ok(link) => {
            s.editor.peer = Some(Peer::new(link, host, s));
            s.status = if host {
                "Waiting for your Mac…"
            } else {
                "Connecting to PC…"
            }
            .into()
        }
        Err(e) => s.status = e,
    }
}
pub(super) fn request(s: &mut State) {
    choose(s, false, false)
}
pub(super) fn request_slate(s: &mut State) {
    choose(s, true, false)
}
pub(super) fn request_movie(s: &mut State) {
    choose(s, true, true)
}
fn choose(s: &mut State, slate: bool, movie: bool) {
    if s.editor.peer.is_none() {
        return;
    }
    let ext = if movie { "mov" } else { "png" };
    let name = if movie {
        "Slate PC.mov"
    } else if slate {
        "Slate PC.png"
    } else {
        "PC render.png"
    };
    let dialog = rfd::FileDialog::new()
        .set_file_name(name)
        .add_filter(ext.to_uppercase(), &[ext]);
    crate::headless::ask(s, dialog, |d| d.select_output(), move |s, mut path| {
        let Some(mut peer) = s.editor.peer.take() else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension(ext);
        }
        let result = if path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case(ext))
        {
            peer.submit(s, path, slate)
        } else {
            Err(format!("Use a .{ext} file"))
        };
        if let Err(err) = result {
            s.status = err;
            s.tone = Tone::Bad;
        }
        s.editor.peer = Some(peer);
    });
}
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let Some(mut peer) = s.editor.peer.take() else {
        return false;
    };
    tx.wake_after(Duration::from_millis(
        if peer.upload.is_some() || peer.waiting.as_ref().is_some_and(|w| w.movie.is_some()) {
            12
        } else {
            50
        },
    ));
    match peer.update(s) {
        Ok(dirty) => {
            s.editor.peer = Some(peer);
            dirty
        }
        Err(err) => {
            s.editor.peers.clear();
            s.status = err;
            s.tone = Tone::Bad;
            true
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct PairTest {
        root: PathBuf,
        pc: State,
        mac: State,
        host: Peer,
        client: Peer,
        frame: Id,
        child: Id,
    }
    impl PairTest {
        fn start() -> Self {
            let root = std::env::temp_dir().join(format!("atomic-loop-{}", uuid::Uuid::new_v4()));
            let pc_dir = root.join("pc");
            let mac_dir = root.join("mac");
            let art = crate::identity::observation_board();
            let frame = art
                .order
                .iter()
                .copied()
                .find(|id| art.nodes[*id].label() == "Rise")
                .unwrap();
            let child = art
                .order
                .iter()
                .copied()
                .find(|id| art.nodes[*id].label() == "Shadow")
                .unwrap();
            let mut pc = State::new(
                Document::new(
                    &pc_dir.join("style.json"),
                    crate::identity::observation_palette(),
                ),
                true,
            );
            pc.editor.file = pc_dir.join("atomic.json");
            pc.editor.scene = art;
            let mac = State::new(
                Document::new(&mac_dir.join("style.json"), editorial_warm()),
                true,
            );
            let (a, b) = Link::test_pair();
            let host = Peer::new(a, true, &pc);
            let mut client = Peer::new(b, false, &mac);
            client.shared_root = Some(mac_dir);
            let mut pair = Self {
                root,
                pc,
                mac,
                host,
                client,
                frame,
                child,
            };
            pair.run(|p| p.host.ready && p.client.init);
            pair
        }
        fn run(&mut self, success: impl Fn(&Self) -> bool) {
            let start = Instant::now();
            while !success(self) {
                assert!(
                    start.elapsed() < Duration::from_secs(30),
                    "host={} mac={}",
                    self.pc.status,
                    self.mac.status
                );
                self.host.update(&mut self.pc).unwrap();
                self.client.update(&mut self.mac).unwrap();
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
    impl Drop for PairTest {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
    #[test]
    fn paired_comments_replies_and_resolution_are_independent_of_the_artwork(){
        let mut p=PairTest::start();
        comments::load(&mut p.pc.editor);
        let art=serde_json::to_vec(&p.pc.editor.scene).unwrap();
        let id=p.pc.editor.scene.project_id.clone();
        let root=p.pc.editor.file.parent().unwrap();
        std::fs::create_dir_all(root).unwrap();
        let note=p.pc.editor.page.comments.log.post(root,&id,"PC",false,"/edit Use accent",&[p.child],[22.,35.],None,None).unwrap();
        p.run(|p|p.mac.editor.page.comments.log.all().len()==1);
        let dir=p.mac.editor.file.parent().unwrap();
        p.mac.editor.page.comments.log.post(dir,&id,"Studio",true,"Ready for review",&[],[22.,35.],Some(&note),None).unwrap();
        p.run(|p|p.pc.editor.page.comments.log.all().len()==2);
        let root=p.pc.editor.file.parent().unwrap();
        p.pc.editor.page.comments.log.post(root,&id,"PC",false,"",&[],[22.,35.],Some(&note),Some(true)).unwrap();
        p.run(|p|p.mac.editor.page.comments.log.resolved(&note));
        assert_eq!(p.pc.editor.page.comments.log.all(),p.mac.editor.page.comments.log.all());
        assert_eq!(serde_json::to_vec(&p.pc.editor.scene).unwrap(),art);
        assert!(p.mac.editor.pending.is_none());
        assert!(p.pc.editor.pending.is_none());
        assert_eq!(p.host.rev,1);
    }
    #[test]
    fn paired_frame_leases_and_edits_during_ack() {
        let mut p = PairTest::start();
        p.mac.editor.sel = Some(p.frame);
        p.mac.editor.drag = Some(p.mac.editor.scene.clone());
        p.mac.editor.cursor = [44., 37.];
        p.run(|p| p.host.locked(p.frame) && p.host.locked(p.child));
        assert_eq!(p.host.lease.ids.len(), 4);
        let other =
            p.pc.editor
                .scene
                .order
                .iter()
                .find(|id| p.pc.editor.scene.nodes[**id].label() == "North")
                .unwrap();
        assert!(!p.host.locked(*other));
        assert!(
            p.pc.editor
                .peers
                .iter()
                .any(|(_, x, y)| *x == 44. && *y == 37.)
        );
        p.host.lease.renewed = Some(Instant::now() - Duration::from_secs(6));
        assert!(!p.host.locked(p.child));
        p.client.last_send = Instant::now() - Duration::from_secs(2);
        p.run(|p| p.host.locked(p.child));
        p.mac.editor.drag = None;
        p.run(|p| !p.host.locked(p.frame) && !p.host.locked(p.child));
        let x = p.mac.editor.scene.nodes[p.child].x;
        p.mac.editor.scene.nodes[p.child].x = x + 3.;
        p.mac.editor.publish = true;
        p.client.update(&mut p.mac).unwrap();
        assert!(p.client.pending);
        p.mac.editor.scene.nodes[p.child].x = x + 11.;
        p.mac.editor.publish = true;
        p.run(|p| p.host.rev == 3 && p.client.rev == 3 && !p.client.pending);
        assert_eq!(p.pc.editor.scene.nodes[p.child].x, x + 11.);
        assert_eq!(p.mac.editor.scene.nodes[p.child].x, x + 11.);
        assert!(
            p.mac
                .editor
                .output_for(&[Id::from(slotmap::KeyData::from_ffi(123999999))], false)
                .is_err()
        );
    }
    #[test]
    fn reconnect_during_a_drag_leaves_pc_listening() {
        let mut p = PairTest::start();
        let old_epoch = p.host.epoch;
        p.pc.editor.sel = Some(p.frame);
        p.pc.editor.drag = Some(p.pc.editor.scene.clone());
        p.pc.editor.cursor = [901., 17.];
        let old = std::mem::replace(&mut p.client.link, Link::test_pair().0);
        drop(old);
        let started = Instant::now();
        while p.host.link.is_connected() {
            assert!(started.elapsed() < Duration::from_secs(4));
            std::thread::sleep(Duration::from_millis(3));
        }
        p.host.update(&mut p.pc).unwrap();
        assert!(!p.host.ready);
        assert!(p.host.sent_lease.is_empty());
        p.pc.editor.drag = None;
        p.pc.editor.scene.nodes[p.child].x += 12.;
        p.pc.editor.publish = true;
        project::save(&mut p.mac).unwrap();
        let previous = p.mac.editor.file.clone();
        p.client = Peer::new(p.host.link.test_reconnect(), false, &p.mac);
        p.client.shared_root = Some(p.root.join("second"));
        p.run(|p| p.host.ready && p.client.init);
        assert_ne!(p.host.epoch, old_epoch);
        assert!(reconcile::same(&p.pc.editor.scene, &p.mac.editor.scene));
        assert_eq!(p.mac.editor.previous_copy.as_ref(), Some(&previous));
        assert!(previous.is_file());
    }

    #[test]
    fn pc_changes_during_mac_drag_are_rebased_and_cursor_stays_live() {
        let mut p = PairTest::start();
        let other =
            p.pc.editor
                .scene
                .order
                .iter()
                .copied()
                .find(|id| p.pc.editor.scene.nodes[*id].label() == "North")
                .unwrap();
        let x = p.mac.editor.scene.nodes[p.child].x;
        p.mac.editor.sel = Some(p.child);
        p.mac.editor.drag = Some(p.mac.editor.scene.clone());
        p.mac.editor.scene.nodes[p.child].x = x + 11.;
        p.pc.editor.scene.nodes[other].y = 283.;
        p.pc.editor.publish = true;
        p.run(|p| p.client.deferred.is_some());
        p.pc.editor.cursor = [833., 21.];
        p.run(|p| {
            p.mac
                .editor
                .peers
                .iter()
                .any(|(_, x, y)| *x == 833. && *y == 21.)
        });
        assert_eq!(p.mac.editor.scene.nodes[p.child].x, x + 11.);
        p.mac.editor.drag = None;
        p.mac.editor.publish = true;
        p.run(|p| p.host.rev >= 3 && !p.client.pending && p.host.rev == p.client.rev);
        assert_eq!(p.pc.editor.scene.nodes[p.child].x, x + 11.);
        assert_eq!(p.mac.editor.scene.nodes[other].y, 283.);
        assert!(reconcile::same(&p.pc.editor.scene, &p.mac.editor.scene));
    }

    #[test]
    fn concurrent_changes_to_one_layer_preserve_both_copies() {
        let mut p = PairTest::start();
        let x = p.mac.editor.scene.nodes[p.child].x;
        p.mac.editor.scene.nodes[p.child].x = x + 501.;
        p.mac.editor.publish = true;
        p.pc.editor.scene.nodes[p.child].x = x - 71.;
        p.pc.editor.publish = true;
        p.host.update(&mut p.pc).unwrap();
        let start = Instant::now();
        let err = loop {
            if let Err(err) = p.client.update(&mut p.mac) {
                break err;
            }
            p.host.update(&mut p.pc).unwrap();
            assert!(start.elapsed() < Duration::from_secs(6));
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(err.contains("Versions"), "{err}");
        let backup = project::read_revision(&p.mac.editor.versions[0]).unwrap();
        assert_eq!(backup.scene.nodes[p.child].x, x + 501.);
        assert_eq!(p.pc.editor.scene.nodes[p.child].x, x - 71.);
    }

    #[test]
    fn earlier_reply_and_error_do_not_cancel_a_new_render() {
        let mut p = PairTest::start();
        let path = p.root.join("pending.png");
        let source = workspace::source(&mut p.mac, "png").unwrap();
        p.client.waiting = Some(PendingRender {
            source,
            path: path.clone(),
            dimensions: (512, 512),
            revision: 7,
            activity: Instant::now(),
            movie: None,
            slate: false,
        });
        p.host
            .link
            .send(Message::Rendered {
                revision: 6,
                png: vec![1, 2, 3],
            })
            .unwrap();
        p.host.render_error(6, "Late issue").unwrap();
        p.host
            .link
            .send(Message::Error("Other activity".into()))
            .unwrap();
        p.run(|p| p.mac.status == "Other activity");
        assert!(p.client.waiting.is_some());
        assert!(!path.exists());
        p.host.render_error(7, "Host busy").unwrap();
        p.run(|p| p.client.waiting.is_none());
        assert_eq!(p.mac.status, "Host busy");
    }

    #[test]
    fn invalid_render_replies_leave_files_alone() {
        let mut p = PairTest::start();
        p.mac.editor.sel = Some(p.frame);
        p.mac.editor.selected_only = true;
        let dest = p.root.join("client.png");
        std::fs::create_dir_all(&p.root).unwrap();
        std::fs::write(&dest, b"prior").unwrap();
        let source = workspace::source(&mut p.mac, "png").unwrap();
        p.client.waiting = Some(PendingRender {
            movie: None,
            activity: Instant::now(),
            revision: 1,
            path: dest.clone(),
            source,
            dimensions: (512, 512),
            slate: false,
        });
        p.host
            .link
            .send(Message::Rendered {
                revision: 1,
                png: b"\x89PNG\r\n\x1a\n".to_vec(),
            })
            .unwrap();
        p.run(|p| p.client.waiting.is_none());
        assert_eq!(std::fs::read(dest).unwrap(), b"prior");
        assert!(p.mac.editor.outputs.is_empty());
        assert_eq!(p.mac.tone, Tone::Bad);
    }
    #[test]
    #[ignore = "requires a GPU and the installed Slate picture runner"]
    fn paired_selection_gpu_and_slate() {
        let mut p = PairTest::start();
        p.mac.editor.sel = Some(p.frame);
        p.mac.editor.selected_only = true;
        p.mac.editor.double = true;
        p.mac.editor.clear = true;
        for slate in [false, true] {
            let path = p
                .root
                .join(if slate { "via-slate.png" } else { "direct.png" });
            p.client.submit(&mut p.mac, path.clone(), slate).unwrap();
            p.mac.editor.sel = Some(p.child);
            p.run(|p| p.client.waiting.is_none());
            assert!(path.exists(), "{}", p.mac.status);
            let im = image::open(&path).unwrap().to_rgba8();
            assert_eq!(im.dimensions(), (1024, 1024));
            assert_eq!(im.get_pixel(0, 0).0[3], 0);
            assert!(im.pixels().any(|px| px[3] > 240));
            assert_eq!(p.mac.editor.outputs[0].selected, vec![p.frame]);
            let version = p.mac.editor.outputs[0].revision.clone().unwrap();
            let source = project::read_revision(
                &p.mac
                    .editor
                    .file
                    .with_file_name(".atomic-history")
                    .join(version),
            )
            .unwrap();
            assert_eq!(source.scene.nodes[p.frame].label(), "Rise");
            println!("{}", p.mac.status);
            p.mac.editor.sel = Some(p.frame);
        }
        assert_eq!(
            std::fs::read(p.root.join("direct.png")).unwrap(),
            std::fs::read(p.root.join("via-slate.png")).unwrap()
        );
        println!(
            "Two native peers returned the selected 1024 × 1024 alpha plate with identical PC and Slate bytes"
        );
    }
    #[test]
    #[ignore = "needs both paired machines"]
    fn paired_render() {
        let host = cfg!(windows);
        let root = std::env::temp_dir().join(format!("atomic-pair-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut s = State::new(
            Document::new(&root.join("style.json"), crate::brand::style().unwrap()),
            true,
        );
        s.editor.file = s.doc.path.with_file_name("atomic.json");
        let mut board = crate::brand::board().unwrap();
        let start = board
            .order
            .iter()
            .copied()
            .find(|id| board.nodes[*id].label() == "Compact")
            .unwrap();
        let end = board
            .order
            .iter()
            .copied()
            .find(|id| board.nodes[*id].label() == "Reverse")
            .unwrap();
        if host {
            let file = root.join("Original.png");
            crate::output::file(&board.subset(&[start]), s.pack(), &file, "png", 0.5, true)
                .unwrap();
            board
                .media_refs
                .push(crate::references::pin(&root, &file).unwrap());
        }
        s.editor.scene = board;
        let mut peer = Peer::new(connect(host).unwrap(), host, &s);
        peer.shared_root = Some(root.join("copy"));
        let clock = Instant::now();
        let png = root.join("Atomic.png");
        let mov = root.join("Atomic.mov");
        let mut step = 0;
        while clock.elapsed() < Duration::from_secs(if host { 900 } else { 150 }) {
            peer.update(&mut s).unwrap();
            if host {
                if s.editor.peers.iter().any(|p| p.1 == 999. && p.2 == 888.) {
                    assert_eq!(peer.rev, 2);
                    let groups = s
                        .editor
                        .scene
                        .scope(&[start])
                        .into_iter()
                        .filter(|id| {
                            s.editor.scene.nodes[*id]
                                .groups
                                .iter()
                                .any(|g| g.name == "Waves")
                        })
                        .count();
                    assert_eq!(groups, 2, "Mac edits must preserve both grouped wave paths");
                    println!(
                        "Mac verified the reference, selected 1024px RGBA PNG and Slate MOV for revision 2 after {:?}.",
                        clock.elapsed()
                    );
                    return;
                }
            } else if peer.init {
                match step {
                    0 => {
                        let Some(photo) = s.editor.scene.media_refs.first() else {
                            continue;
                        };
                        if let Ok(data) =
                            crate::references::read(s.editor.file.parent().unwrap(), photo)
                        {
                            assert_eq!(image::load_from_memory(&data).unwrap().width(), 256);
                            println!("Verified the PC moodboard original on the Mac.");
                            assert_eq!(
                                s.editor
                                    .scene
                                    .scope(&[start])
                                    .into_iter()
                                    .filter(|id| s.editor.scene.nodes[*id]
                                        .groups
                                        .iter()
                                        .any(|g| g.name == "Waves"))
                                    .count(),
                                2
                            );
                            println!("Verified the PC wave group on the Mac.");
                            let nucleus = s
                                .editor
                                .scene
                                .scope(&[start])
                                .into_iter()
                                .find(|id| s.editor.scene.nodes[*id].label() == "Nucleus")
                                .unwrap();
                            s.editor.scene.nodes[nucleus].x += 16.;
                            s.editor.publish = true;
                            step = 1;
                        }
                    }
                    1 if peer.rev == 2 && !peer.pending => {
                        s.editor.sel = Some(start);
                        s.editor.selected_only = true;
                        s.editor.double = true;
                        s.editor.clear = true;
                        peer.submit(&mut s, png.clone(), false).unwrap();
                        step = 2;
                    }
                    2 if peer.waiting.is_none() => {
                        assert!(png.exists(), "{}", s.status);
                        let im = image::open(&png).unwrap().into_rgba8();
                        assert_eq!(im.dimensions(), (1024, 1024));
                        assert_eq!(im.get_pixel(0, 0).0[3], 0);
                        println!(
                            "Mac edit acknowledged. PC GPU returned the 1024px selected frame."
                        );
                        s.editor.double = false;
                        s.editor.clear = false;
                        sequence::begin(&mut s, [start, end], 0).unwrap();
                        peer.submit(&mut s, mov.clone(), true).unwrap();
                        step = 3;
                    }
                    3 if peer.waiting.is_none() => {
                        assert!(mov.exists(), "{}", s.status);
                        println!(
                            "Verified SHA-256 and QuickTime container for {} bytes at {}",
                            std::fs::metadata(&mov).unwrap().len(),
                            mov.display()
                        );
                        peer.link.send(Message::Cursor(999., 888.)).unwrap();
                        std::thread::sleep(Duration::from_millis(400));
                        return;
                    }
                    _ => {}
                }
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        panic!("Timed out at step {step}: {}", s.status);
    }
    #[test]
    #[ignore = "paired Slate ProRes jobs need the installed Slate runner, GPU and FFmpeg"]
    fn paired_movie_and_transition() {
        let mut p = PairTest::start();
        std::fs::create_dir_all(&p.root).unwrap();
        p.mac.editor.sel = Some(p.frame);
        p.mac.editor.clear = true;
        p.mac.editor.selected_only = true;
        let path = p.root.join("GPU finish.mov");
        p.client.submit(&mut p.mac, path.clone(), true).unwrap();
        p.mac.editor.sel = Some(p.child);
        p.run(|p| p.client.waiting.is_none());
        assert!(path.is_file(), "{} / {}", p.pc.status, p.mac.status);
        assert_eq!(p.mac.editor.outputs[0].selected, vec![p.frame]);
        assert_eq!(p.mac.editor.outputs[0].format, "Slate PC MOV");
        assert!(std::fs::metadata(&path).unwrap().len() > 256 * 1024);
        assert!(p.client.submit(&mut p.mac, path.clone(), true).is_err());
        let project = p.pc.editor.scene.project_id.clone();
        let mut scene = crate::brand::board().unwrap();
        scene.project_id = project;
        p.pc.editor.scene = scene;
        p.pc.doc.pack = crate::brand::style().unwrap();
        p.pc.editor.publish = true;
        p.run(|p| p.client.rev == 2);
        editor::focus(&mut p.mac, Some("Compact"), false).unwrap();
        editor::pair(&mut p.mac, "Reverse", Some(3)).unwrap();
        let dst = p.root.join("Animation.mov");
        p.client.submit(&mut p.mac, dst.clone(), true).unwrap();
        p.run(|p| p.client.waiting.is_none());
        assert!(dst.is_file(), "{} / {}", p.pc.status, p.mac.status);
        assert_eq!(p.mac.editor.outputs[0].label, "Compact → Reverse");
        assert_eq!(p.mac.editor.outputs[0].selected.len(), 2);
        for local in [path, dst] {
            let expected = std::fs::read(&local).unwrap();
            let root = p.pc.editor.file.parent().unwrap().join("Slate");
            let hit = std::fs::read_dir(root).unwrap().flatten().any(|entry| {
                std::fs::read(entry.path().join("artwork.mov")).is_ok_and(|data| data == expected)
            });
            assert!(hit);
            println!(
                "{} arrived unchanged from the PC · {} bytes",
                local.file_name().unwrap().to_string_lossy(),
                expected.len()
            );
        }
    }
}
