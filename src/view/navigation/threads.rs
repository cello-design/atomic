//! Project-scoped Lifecycle Threads: open design tasks & agent workstreams within a project.
//! Each thread carries a lifecycle status (`Active`, `Waiting`, `Snoozed`, `Sleeping`, `Settled`)
//! and may anchor to the whole Project, a specific Page, or selected layers.
//! Stored locally under `<project_root>/.atomic-session/threads/*.json` (gitignored) so private
//! prompts and task drafts never leak into exported graphics or public repos.
use super::*;
use crate::scene::Id;
use rune::TextEdit;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;

const LIMIT: usize = 64;
const MAX_BYTES: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(in crate::view) enum ThreadStatus {
    #[default]
    Active,
    Waiting,
    Snoozed,
    Sleeping,
    Settled,
}

impl ThreadStatus {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Waiting => "Waiting",
            Self::Snoozed => "Snoozed",
            Self::Sleeping => "Sleeping",
            Self::Settled => "Settled",
        }
    }

    pub(super) fn short(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Waiting => "Wait",
            Self::Snoozed => "Snooze",
            Self::Sleeping => "Sleep",
            Self::Settled => "Settle",
        }
    }

    pub(super) fn dot_color(self) -> u32 {
        match self {
            Self::Active => 0x67b6ff,
            Self::Waiting => 0xf5c451,
            Self::Snoozed => 0xb39dff,
            Self::Sleeping => 0x7e8a9a,
            Self::Settled => 0x62d99b,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(in crate::view) enum ThreadFilter {
    #[default]
    Open,
    Snoozed,
    Sleeping,
    Settled,
    All,
}

impl ThreadFilter {
    fn label(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::Snoozed => "Snoozed",
            Self::Sleeping => "Sleeping",
            Self::Settled => "Settled",
            Self::All => "All",
        }
    }

    fn matches(self, status: ThreadStatus) -> bool {
        match self {
            Self::Open => matches!(status, ThreadStatus::Active | ThreadStatus::Waiting),
            Self::Snoozed => status == ThreadStatus::Snoozed,
            Self::Sleeping => status == ThreadStatus::Sleeping,
            Self::Settled => status == ThreadStatus::Settled,
            Self::All => true,
        }
    }
}

#[derive(Default)]
pub(in crate::view) struct Notebook {
    entries: Vec<Thread>,
    active: Option<String>,
    pub(super) filter: ThreadFilter,
}

#[derive(Clone, Serialize, Deserialize)]
struct Thread {
    key: String,
    owner: String,
    title: String,
    targets: Vec<Id>,
    at: [f64; 2],
    pan: [f32; 2],
    zoom: f32,
    turns: Vec<(String, String)>,
    #[serde(default)]
    status: ThreadStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page_id: Option<String>,
    #[serde(default)]
    updated_ms: u64,
    #[serde(skip)]
    ephemeral: bool,
    #[serde(skip)]
    draft: String,
}

fn clip(t: &str, n: usize) -> String {
    t.chars().take(n).collect()
}

fn archive(e: &editor::Editor) -> Option<PathBuf> {
    let root = crate::pages::project_root_for(&e.file)?;
    let dir = root.join(".atomic-session");
    if dir.is_symlink() {
        return None;
    }
    let path = dir.join("threads");
    (!path.is_symlink()).then_some(path)
}

fn persist_entry(e: &editor::Editor, item: &Thread) {
    // Reuse a thread only in its original project. Never serialize prompts or private tasks
    // into exported artwork, tokens, Tabor pages, or public git trees.
    if let Some(dir) = archive(e)
        && item.owner == e.scene.project_id
        && !e.file.as_os_str().is_empty()
        && let Ok(buf) = serde_json::to_vec(item)
        && buf.len() <= MAX_BYTES
    {
        let file = dir.join(format!("{}.json", item.key));
        if !file.is_symlink() && fs::create_dir_all(&dir).is_ok() {
            let ignore = dir.parent().unwrap().join(".gitignore");
            if !ignore.exists() && !ignore.is_symlink() {
                let _ = crate::pack::atomic_write(&ignore, b"*\n");
            }
            let _ = crate::pack::atomic_write(&file, &buf);
        }
    }
}

impl Notebook {
    pub(in crate::view) fn load(e: &mut editor::Editor) {
        let Some(dir) = archive(e) else { return };
        let Ok(files) = fs::read_dir(dir) else { return };
        let mut files = files
            .flatten()
            .filter(|f| {
                f.file_type().is_ok_and(|ty| ty.is_file())
                    && f.path().extension().is_some_and(|ext| ext == "json")
            })
            .take(512)
            .collect::<Vec<_>>();
        files.sort_by_cached_key(|f| {
            std::cmp::Reverse(f.metadata().ok().and_then(|m| m.modified().ok()))
        });
        let mut entries = Vec::new();
        for file in files.into_iter().take(LIMIT) {
            let Ok(f) = fs::File::open(file.path()) else {
                continue;
            };
            let mut buf = Vec::new();
            if f.take(MAX_BYTES as u64 + 1).read_to_end(&mut buf).is_err() || buf.len() > MAX_BYTES
            {
                continue;
            }
            let Ok(item) = serde_json::from_slice::<Thread>(&buf) else {
                continue;
            };
            if item.owner != e.scene.project_id
                || item.targets.len() > 4096
                || item.turns.len() > 12
                || item.key.len() != 32
                || !item.key.bytes().all(|b| b.is_ascii_hexdigit())
                || file.file_name().to_string_lossy() != format!("{}.json", item.key)
                || !item.pan.into_iter().all(|x| x.is_finite() && x.abs() < 1e9)
                || !item.at.into_iter().all(|x| x.is_finite() && x.abs() < 1e9)
                || !(0.001..=20.).contains(&item.zoom)
            {
                continue;
            }
            entries.push(item)
        }
        e.page.book = Notebook {
            entries,
            active: None,
            filter: ThreadFilter::Open,
        };
    }

    fn current(&self) -> Option<usize> {
        let k = self.active.as_deref()?;
        self.entries.iter().position(|entry| entry.key == k)
    }

    pub(super) fn list(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|t| (t.key.as_str(), t.title.as_str()))
    }

    pub(in crate::view) fn set_status(e: &mut editor::Editor, key: &str, status: ThreadStatus) {
        let Some(pos) = e.page.book.entries.iter().position(|t| t.key == key) else {
            return;
        };
        e.page.book.entries[pos].status = status;
        e.page.book.entries[pos].updated_ms = crate::encoding::now_ms();
        let snapshot = e.page.book.entries[pos].clone();
        persist_entry(e, &snapshot);
    }

    fn stash(e: &mut editor::Editor) {
        if let Some(i) = e.page.book.current() {
            if e.page.book.entries[i].ephemeral
                && e.prompt.text.trim().is_empty()
                && e.page.book.entries[i].turns.is_empty()
            {
                e.page.book.entries.remove(i);
                e.page.book.active = None;
            } else {
                e.page.book.entries[i].draft = e.prompt.text.clone();
            }
        }
    }

    pub(in crate::view) fn start(e: &mut editor::Editor) {
        Self::stash(e);
        let ids = e.selection();
        let active_page = e.page.pages.active_meta();
        let title = e.selection_name().unwrap_or_else(|| {
            if ids.is_empty() {
                format!("{} task", active_page.name)
            } else {
                format!("{} layers", ids.len())
            }
        });
        let key = uuid::Uuid::new_v4().simple().to_string();
        let entry = Thread {
            key: key.clone(),
            title,
            owner: e.scene.project_id.clone(),
            targets: ids.clone(),
            at: e.cursor,
            pan: e.pan,
            zoom: e.z,
            turns: vec![],
            status: ThreadStatus::Active,
            page_id: Some(active_page.id.clone()),
            updated_ms: crate::encoding::now_ms(),
            ephemeral: true,
            draft: String::new(),
        };
        let book = &mut e.page.book;
        book.entries.insert(0, entry);
        book.entries.truncate(LIMIT);
        book.active = Some(key);
        book.filter = ThreadFilter::Open;
        e.scope = ids;
        e.try_copy = false; e.auto_apply = !e.scope.is_empty();
        e.prompt_at = e.cursor;
        e.prompt = TextEdit::default();
        e.ask = true;
    }

    /// Creates a quick project/page task thread directly without opening the canvas prompt bar.
    pub(in crate::view) fn add_task(e: &mut editor::Editor, raw_title: &str) {
        let clean = clip(raw_title.trim(), 120);
        if clean.is_empty() {
            return;
        }
        let ids = e.selection();
        let page_id = Some(e.page.pages.active_meta().id.clone());
        let key = uuid::Uuid::new_v4().simple().to_string();
        let item = Thread {
            key: key.clone(),
            owner: e.scene.project_id.clone(),
            title: clean,
            targets: ids,
            at: e.cursor,
            pan: e.pan,
            zoom: e.z,
            turns: vec![],
            status: ThreadStatus::Active,
            page_id,
            updated_ms: crate::encoding::now_ms(),
            ephemeral: false,
            draft: String::new(),
        };
        persist_entry(e, &item);
        let book = &mut e.page.book;
        book.entries.insert(0, item);
        book.entries.truncate(LIMIT);
        book.active = Some(key);
        book.filter = ThreadFilter::Open;
    }

    pub(in crate::view) fn finish(e: &mut editor::Editor, summary: &str) {
        let Some(i) = e.page.book.current() else {
            return;
        };
        let mut item = e.page.book.entries.remove(i);
        let q = clip(e.prompt.text.trim(), 2048);
        if item.turns.is_empty() && !q.is_empty() {
            item.title = clip(&q, 70);
        }
        item.draft.clear();
        item.turns.push((q, clip(summary, 1024)));
        if item.turns.len() > 12 {
            item.turns.remove(0);
        }
        item.status = ThreadStatus::Waiting;
        item.ephemeral = false;
        item.updated_ms = crate::encoding::now_ms();
        persist_entry(e, &item);
        e.page.book.entries.insert(0, item);
    }
}

pub(super) fn start(s: &mut State, tx: &mut Tx) {
    if !movable(s) {
        return;
    }
    if s.editor.tab != Tab::Design {
        workspace::switch(s, Tab::Design);
    }
    s.shell.settings = false;
    let e = &mut s.editor;
    if e.pending.is_some() {
        e.ask = true;
        s.status = "Review or cancel this request before starting another".into();
        return;
    }
    Notebook::start(e);
    tx.focus("input", false);
}

pub(in crate::view) fn toggle(s: &mut State, tx: &mut Tx) {
    bank::minimize(s);
    let e = &mut s.editor;
    if e.ask {
        e.ask = false;
        tx.blur();
        return;
    }
    if e.pending.is_some() {
        agent::review(s, tx);
        return;
    }
    if let Some(i) = e.page.book.current()
        && e.page.book.entries[i].targets == e.selection()
    {
        e.ask = true;
        tx.focus("input", false)
    } else {
        start(s, tx)
    }
}

pub(super) fn resume(s: &mut State, key: &str, tx: &mut Tx) {
    if select(s, key) && s.editor.ask {
        tx.focus("input", false);
    }
}

/// Opens the Threads rail on `key` (a deep link's `thread`). Unknown keys only open the rail.
pub(in crate::view) fn open_thread(s: &mut State, key: &str) {
    s.editor.page.threads = true;
    s.shell.rail_hidden = false;
    s.shell.focus_mode = false;
    if s.editor.page.book.entries.iter().any(|t| t.key == key) {
        select(s, key);
    }
}

/// Resumes thread `key`: its page, targets and camera. False when it could not switch.
fn select(s: &mut State, key: &str) -> bool {
    if !movable(s) {
        return false;
    }
    if s.editor.pending.is_some() {
        s.editor.ask = true;
        s.status = "Review the pending request before switching threads".into();
        return false;
    }
    if s.editor.tab != Tab::Design {
        workspace::switch(s, Tab::Design);
    }
    let Some(t) = s.editor.page.book.entries.iter().find(|t| t.key == key).cloned() else {
        return false;
    };
    if let Some(pid) = t.page_id.as_deref()
        && pid != s.editor.page.pages.active
        && let Err(err) = project::switch_page(s, pid)
    {
        s.status = err;
        s.tone = Tone::Bad;
        return false;
    }
    let e = &mut s.editor;
    Notebook::stash(e);
    if t.owner != e.scene.project_id {
        s.status = "Thread belongs to another project".into();
        s.tone = Tone::Bad;
        return false;
    }
    let ids: Vec<Id> = t
        .targets
        .iter()
        .copied()
        .filter(|id| e.scene.nodes.contains_key(*id))
        .collect();
    if !t.targets.is_empty() && ids.is_empty() {
        s.status = "Original target layers were removed · Thread reopened at project level".into();
        s.tone = Tone::Quiet;
    }
    e.prompt = TextEdit::new(&t.draft);
    e.prompt_at = t.at;
    e.pan = t.pan;
    e.z = t.zoom;
    e.page.book.active = Some(key.to_owned());
    e.select_ids(ids.clone());
    e.scope = ids;
    e.ask = !t.targets.is_empty() || !t.turns.is_empty();
    e.try_copy = false; e.auto_apply = !e.scope.is_empty();
    e.page.threads = true;
    s.shell.rail_hidden = false;
    s.shell.focus_mode = false;
    true
}

pub(in crate::view) fn rail(s: &State) -> El {
    let e = &s.editor;
    let book = &e.page.book;
    let mut open_count = 0usize;
    let mut snoozed_count = 0usize;
    let mut sleeping_count = 0usize;
    let mut settled_count = 0usize;
    for t in &book.entries {
        match t.status {
            ThreadStatus::Active | ThreadStatus::Waiting => open_count += 1,
            ThreadStatus::Snoozed => snoozed_count += 1,
            ThreadStatus::Sleeping => sleeping_count += 1,
            ThreadStatus::Settled => settled_count += 1,
        }
    }
    let count_for = |f: ThreadFilter| match f {
        ThreadFilter::Open => open_count,
        ThreadFilter::Snoozed => snoozed_count,
        ThreadFilter::Sleeping => sleeping_count,
        ThreadFilter::Settled => settled_count,
        ThreadFilter::All => book.entries.len(),
    };

    let make_pill = |f: ThreadFilter| {
        let active = book.filter == f;
        let count = count_for(f);
        let text_label = if count > 0 && f != ThreadFilter::All {
            format!("{} {count}", f.label())
        } else {
            f.label().to_owned()
        };
        el().key(format!("thread-filter-{f:?}"))
            .role("tab")
            .label(f.label())
            .focusable(true)
            .grow(1.)
            .flex_basis(0.)
            .min_w(0.)
            .h(21.)
            .center()
            .radius(5.)
            .fill(c(if active { 0x2a3b52 } else { RAISED }))
            .hover(c(HOVER))
            .on_press(move |s: &mut State| {
                s.editor.page.book.filter = f;
            })
            .child(
                label(
                    text_label,
                    10.5,
                    if active { 600. } else { 500. },
                    if active { INK } else { DIM },
                )
                .truncate(),
            )
    };
    let filter_bar = col()
        .gap(3.)
        .child(
            row()
                .gap(3.)
                .child(make_pill(ThreadFilter::Open))
                .child(make_pill(ThreadFilter::Snoozed))
                .child(make_pill(ThreadFilter::Sleeping)),
        )
        .child(
            row()
                .gap(3.)
                .child(make_pill(ThreadFilter::Settled))
                .child(make_pill(ThreadFilter::All)),
        );

    let mut rail = col()
        .grow(1.)
        .min_h(0.)
        .gap(6.)
        .child(
            row()
                .center_y()
                .gap(5.)
                .child(heading(&format!("Threads · {open_count}")).grow(1.))
                .child(chrome::icon(
                    "new-thread",
                    "New thread or task",
                    chrome::PLUS,
                    false,
                    start,
                )),
        )
        .child(
            row()
                .h(26.)
                .px(7.)
                .gap(4.)
                .center_y()
                .radius(6.)
                .fill(c(RAISED))
                .child(
                    rune::text_input(&e.page.new_thread_title, TextStyle::new(11.5, 480.))
                        .key("new-thread-input")
                        .label("Add project task thread")
                        .single_line()
                        .grow(1.)
                        .min_w(0.)
                        .h(24.)
                        .color(c(INK))
                        .placeholder("Add task or open item…", c(DIM))
                        .on_edit(|s: &mut State| &mut s.editor.page.new_thread_title)
                        .on_submit(|s: &mut State, tx: &mut Tx| {
                            let text = s.editor.page.new_thread_title.text.clone();
                            Notebook::add_task(&mut s.editor, &text);
                            s.editor.page.new_thread_title = TextEdit::default();
                            tx.blur();
                        }),
                ),
        )
        .child(filter_bar);

    let mut list = col()
        .min_h(0.)
        .grow(1.)
        .gap(4.)
        .scroll(ScrollSpec::default());

    let visible: Vec<(usize, &Thread)> = book
        .entries
        .iter()
        .enumerate()
        .filter(|(_, t)| book.filter.matches(t.status))
        .collect();

    if visible.is_empty() {
        let empty = match book.filter {
            ThreadFilter::Open => "No open threads. Use + to start one.",
            ThreadFilter::Snoozed => "No snoozed threads.",
            ThreadFilter::Sleeping => "No sleeping threads.",
            ThreadFilter::Settled => "No settled threads yet.",
            ThreadFilter::All => "No threads in this project yet.",
        };
        list = list.child(label(empty, 12., 450., DIM).w_full().wrap().px(2.));
    }

    for (i, t) in visible {
        let key = t.key.clone();
        let current = book.current() == Some(i);
        let eff_status = if current && e.pending.is_some() {
            if e.pending.as_ref().unwrap().ready() {
                ThreadStatus::Waiting
            } else {
                ThreadStatus::Active
            }
        } else {
            t.status
        };
        let page_tag = t
            .page_id
            .as_deref()
            .and_then(|pid| e.page.pages.find(pid))
            .filter(|_| e.page.pages.pages.len() > 1)
            .map(|p| p.name.as_str());
        let status_detail = if current && e.pending.is_some() {
            if e.pending.as_ref().unwrap().ready() {
                "Waiting · Review ready".to_owned()
            } else {
                "Active · Working…".to_owned()
            }
        } else if t.turns.is_empty() {
            eff_status.label().to_owned()
        } else {
            format!(
                "{} · {} turn{}",
                eff_status.label(),
                t.turns.len(),
                plural(t.turns.len())
            )
        };
        let detail = match page_tag {
            Some(pg) => format!("{status_detail} · {pg}"),
            None => status_detail,
        };
        let title = if t.turns.is_empty() && current && !e.prompt.text.is_empty() {
            &e.prompt.text
        } else if t.turns.is_empty() && !t.draft.is_empty() {
            &t.draft
        } else {
            &t.title
        };
        list = list.child(
            col()
                .key(format!("thread-{i}"))
                .role("button")
                .label(title)
                .focusable(true)
                .px(8.)
                .py(7.)
                .gap(3.)
                .radius(7.)
                .fill(c(if current { 0x283c58 } else { PANEL }))
                .hover(c(HOVER))
                .on_secondary_press({
                    let key = key.clone();
                    move |s: &mut State, _, tx| {
                        let link = crate::recent::DeepLink { thread: Some(&key), ..Default::default() };
                        project::copy_deep_link(s, &link, tx);
                    }
                })
                .on_press(move |s: &mut State, tx: &mut Tx| resume(s, &key, tx))
                .child(
                    row()
                        .center_y()
                        .gap(6.)
                        .child(el().size(6., 6.).radius(3.).fill(c(eff_status.dot_color())))
                        .child(label(title, 12.5, 560., INK).grow(1.).min_w(0.).truncate()),
                )
                .child(label(detail, 10.5, 500., DIM).truncate()),
        );
        if current {
            let make_st = |st: ThreadStatus| {
                let is_st = t.status == st;
                let k_st = t.key.clone();
                el().key(format!("thread-st-{i}-{st:?}"))
                    .role("button")
                    .label(st.label())
                    .focusable(true)
                    .grow(1.)
                    .flex_basis(0.)
                    .min_w(0.)
                    .h(19.)
                    .center()
                    .radius(4.)
                    .fill(c(if is_st { 0x2c415f } else { RAISED }))
                    .hover(c(HOVER))
                    .on_press(move |s: &mut State| {
                        Notebook::set_status(&mut s.editor, &k_st, st);
                    })
                    .child(
                        label(
                            st.short(),
                            10.,
                            if is_st { 600. } else { 480. },
                            if is_st { INK } else { DIM },
                        )
                        .truncate(),
                    )
            };
            let pills = col()
                .gap(3.)
                .px(4.)
                .child(
                    row()
                        .gap(3.)
                        .child(make_st(ThreadStatus::Active))
                        .child(make_st(ThreadStatus::Waiting))
                        .child(make_st(ThreadStatus::Snoozed)),
                )
                .child(
                    row()
                        .gap(3.)
                        .child(make_st(ThreadStatus::Sleeping))
                        .child(make_st(ThreadStatus::Settled)),
                );
            list = list.child(pills);
            for (a, b) in t.turns.iter().rev().take(4) {
                list = list.child(
                    col()
                        .px(8.)
                        .py(4.)
                        .gap(4.)
                        .child(label(a, 12., 550., INK))
                        .child(label(b, 12., 460., DIM)),
                );
            }
        }
    }
    rail = rail.child(list);
    rail
}
