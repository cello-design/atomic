//! Native First Screen: resume the last unresolved decision, preview recents with keyboard
//! arrows, or start from private references without scanning folders at startup.
use crate::headless::Picker as _;
use super::*;
use crate::scene::Scene;
use std::hash::Hash;
use std::path::Path;

#[derive(Default)]
pub(super) struct Home {
    pub(super) open: bool,
    pub(super) selected: usize,
    pub(super) recent_filter: u8, // 0 = All, 1 = Mine, 2 = By Agents, 3 = Snoozed & Settled
    pub(super) search: rune::TextEdit,
    pub(super) missing: Option<PathBuf>,
    /// The file that kept the last project from opening at launch, and why.
    pub(super) failed: Option<(PathBuf, String)>,
    pub(super) prefs_stamp: (u64, u128),
    pub(super) queued: Vec<crate::recent::QueuedTask>,
    pub(super) calm_backdrop: bool,
    pub(super) hidden: bool,
    pub(super) blurred: bool,
    preview_until: Option<std::time::Instant>,
    pub(super) thumbs: std::collections::HashMap<String, Option<rune::Pixels>>,
    pub(super) vault_projects: Vec<crate::vault::VaultProjectSummary>,
    pub(super) vault_status: u8, // 0 = unconfigured, 1 = syncing, 2 = synced, 3 = offline
    pub(super) vault_rx: Option<
        std::sync::mpsc::Receiver<Result<Vec<crate::vault::VaultProjectSummary>, String>>,
    >,
    vault_open: Option<VaultOpen>,
    pub(super) dismissed_agent_reviews: Vec<String>,
    /// The quiet "Benchmarks & scratch" drawer at the foot of Home; collapsed by default.
    pub(super) bench_open: bool,
    /// Starter templates toggle when recent projects exist; collapsed by default.
    pub(super) templates_open: bool,
}

/// A project on its way from the Vault: its file, revision and what the sync had to say.
struct VaultOpen {
    name: String,
    review: bool,
    done: std::sync::mpsc::Receiver<Result<(PathBuf, u64, Option<String>), String>>,
}

#[derive(Clone)]
enum Entry {
    OpenTab(usize),
    ClosedRecent(PathBuf),
    AgentRecent(crate::recent::AgentBuildEntry),
    VaultProject(crate::vault::VaultProjectSummary),
}

impl Home {
    #[cfg(test)]
    pub(super) fn expire_preview_for_test(&mut self) {
        self.preview_until = Some(std::time::Instant::now());
    }
}

#[cfg(test)]
pub(super) fn effective_live_backdrop(s: &State) -> bool {
    editor::scheduler::Visibility::from_state(s).allows_decorative_when_open()
        && !s.shell.home.calm_backdrop
        && chrome::active_user_theme()
            .home_shader_enabled
            .unwrap_or(true)
}

/// True only when Home's backdrop region is actually visible on screen and permitted to animate.
pub(super) fn should_animate_backdrop(s: &State) -> bool {
    editor::scheduler::Visibility::from_state(s).allows_decorative_motion(
        editor::scheduler::Owner::Home,
        editor::scheduler::Region::HomeBackdrop,
    ) && !s.shell.home.calm_backdrop
        && chrome::active_user_theme()
            .home_shader_enabled
            .unwrap_or(true)
}

fn load_cached_thumb(project_id: &str) -> Option<rune::Pixels> {
    let path = crate::recent::thumb_path_for(project_id)?;
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > 256 * 1024 {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let rgba = crate::image_asset::decode_preview(&bytes).ok()?.into_rgba8();
    Some(rune::Pixels::from_rgba(rgba.width(), rgba.height(), rgba.into_raw()))
}

fn warm_thumbs(s: &mut State) {
    if !s.shell.persist || s.shell.prefs.gaming_sleep_mode {
        return;
    }
    let mut ids: Vec<String> = s.shell.prefs.recent_ids.values().cloned().collect();
    for entry in &s.shell.prefs.agent_recent {
        if !entry.project_id.is_empty() && !ids.contains(&entry.project_id) {
            ids.push(entry.project_id.clone());
        }
    }
    for vp in &s.shell.home.vault_projects {
        if !vp.project_id.is_empty() && !ids.contains(&vp.project_id) {
            ids.push(vp.project_id.clone());
        }
    }
    for pid in ids {
        s.shell
            .home
            .thumbs
            .entry(pid.clone())
            .or_insert_with(|| load_cached_thumb(&pid));
    }
}

pub(super) fn trigger_vault_sync(s: &mut State) {
    if !s.shell.persist || s.shell.home.vault_rx.is_some() {
        return;
    }
    let Some(cfg) = crate::vault::load_config() else {
        s.shell.home.vault_status = 0;
        return;
    };
    s.shell.home.vault_status = 1;
    let (tx, rx) = std::sync::mpsc::channel();
    s.shell.home.vault_rx = Some(rx);
    let _ = std::thread::Builder::new()
        .name("atomic-vault-index".into())
        .spawn(move || {
            let _ = tx.send(crate::vault::fetch_index(&cfg));
        });
}

/// Downloads a project that is only in the Vault, away from the window, which stays usable.
fn open_from_vault(s: &mut State, cfg: Option<crate::vault::VaultConfig>, vp: crate::vault::VaultProjectSummary, review: bool) {
    let Some(cfg) = cfg else {
        editor::report(s, Err("Vault configuration not found".into()));
        return;
    };
    if let Some(open) = &s.shell.home.vault_open {
        s.status = format!("Still downloading '{}'. Try again when it's done.", open.name);
        s.tone = Tone::Quiet;
        return;
    }
    let name = vp.name.clone();
    let (tx, done) = std::sync::mpsc::channel();
    let started = std::thread::Builder::new().name("atomic-vault-open".into()).spawn(move || {
        let dir = crate::vault::local_target_dir_for(&cfg, &vp);
        let _ = tx.send(crate::vault::pull_project(&cfg, &vp.project_id, &dir));
    });
    if let Err(err) = started {
        editor::report(s, Err(format!("Could not start the download: {err}")));
        return;
    }
    s.status = format!("Downloading '{name}' from the Vault. It opens when it's done.");
    s.tone = Tone::Quiet;
    s.shell.home.vault_open = Some(VaultOpen { name, review, done });
}

/// Opens the project once its download is done, unless the person has left Home by then.
pub(super) fn poll_vault_open(s: &mut State, tx: &mut Tx) -> bool {
    let Some(open) = &s.shell.home.vault_open else { return false };
    let result = match open.done.try_recv() {
        Ok(result) => result,
        Err(std::sync::mpsc::TryRecvError::Empty) => {
            tx.wake_after(std::time::Duration::from_millis(100));
            return false;
        }
        Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("The download stopped. Try again.".into()),
    };
    let Some(VaultOpen { name, review, .. }) = s.shell.home.vault_open.take() else { return false };
    let (file, rev, note) = match result {
        Ok(done) => done,
        Err(err) => {
            editor::report(s, Err(format!("'{name}' was not opened. {err}")));
            return true;
        }
    };
    if !s.shell.home.open {
        s.status = note.unwrap_or_else(|| format!("'{name}' is downloaded. Open it from Home."));
        s.tone = Tone::Good;
        return true;
    }
    match navigation::open_path(s, file, false) {
        Ok(()) => {
            if review {
                project::acknowledge_activity(s);
            }
            s.shell.home.open = false;
            s.tone = if note.is_some() { Tone::Bad } else { Tone::Good };
            s.status = note.unwrap_or_else(|| format!("Synced '{name}' rev {rev} from Vault"));
            tx.blur();
            tx.instant();
        }
        Err(err) => editor::report(s, Err(err)),
    }
    true
}

// A decorative clock must not keep the whole window rendering at rest.
// Registers Home's bounded preview deadline with the centralized scheduler and settles to static.
pub(super) fn settle_scheduled(
    s: &mut State,
    t: f64,
    now: std::time::Instant,
    vis: editor::scheduler::Visibility,
    sched: &mut editor::scheduler::FrameScheduler,
) {
    let home = &mut s.shell.home;
    if home.open && !home.calm_backdrop && home.preview_until.is_none() {
        home.preview_until = Some(now + editor::scheduler::HOME_PREVIEW_DURATION);
    }
    let Some(deadline) = home.preview_until else {
        sched.cancel(
            editor::scheduler::Owner::Home,
            editor::scheduler::Region::HomeBackdrop,
            editor::scheduler::WakeReason::Decorative,
        );
        return;
    };
    let remaining = deadline.saturating_duration_since(now);
    if !remaining.is_zero() {
        sched.schedule(
            editor::scheduler::ScheduledTask {
                owner: editor::scheduler::Owner::Home,
                region: editor::scheduler::Region::HomeBackdrop,
                reason: editor::scheduler::WakeReason::Decorative,
                next_wake_at: t + remaining.as_secs_f64(),
                deadline: Some(editor::scheduler::Deadline::Instant(deadline)),
            },
            vis,
        );
        return;
    }
    home.preview_until = None;
    home.calm_backdrop = true;
    sched.cancel(
        editor::scheduler::Owner::Home,
        editor::scheduler::Region::HomeBackdrop,
        editor::scheduler::WakeReason::Decorative,
    );
    if home.open {
        sched.mark_settle_dirty(
            editor::scheduler::Owner::Home,
            editor::scheduler::Region::HomeBackdrop,
            vis,
        );
    }
}

fn show_home(s: &mut State) {
    s.shell.home.open = true;
    if !s.shell.home.calm_backdrop {
        s.shell.home.preview_until =
            Some(std::time::Instant::now() + editor::scheduler::HOME_PREVIEW_DURATION);
    }
    s.shell.home.selected = 0;
    s.shell.home.missing = None;
}

pub(super) fn enter(s: &mut State, reload_recent: bool) {
    s.shell.popup = None;
    s.shell.settings = false;
    show_home(s);
    if s.shell.persist {
        s.shell.home.prefs_stamp = crate::recent::prefs_mtime_key();
        if reload_recent
            && let Ok(fresh) = crate::recent::Preferences::load()
        {
            s.shell.prefs.recent = fresh.recent;
            s.shell.prefs.recent_ids = fresh.recent_ids;
            s.shell.prefs.agent_recent = fresh.agent_recent;
            s.shell.prefs.bench_recent = fresh.bench_recent;
            s.shell.prefs.project_lifecycles = fresh.project_lifecycles;
            s.shell.prefs.home_texture_pct = fresh.home_texture_pct;
        }
        s.shell.home.queued = crate::recent::load_queued_tasks();
        warm_thumbs(s);
        trigger_vault_sync(s);
    }
}

pub(super) fn sync_recents_if_changed(s: &mut State) -> bool {
    if !s.shell.persist || !s.shell.home.open || s.shell.prefs.gaming_sleep_mode {
        return false;
    }
    let mut changed = false;
    if let Some(rx) = s.shell.home.vault_rx.as_ref()
        && let Ok(res) = rx.try_recv()
    {
        s.shell.home.vault_rx = None;
        match res {
            Ok(list) => {
                s.shell.home.vault_projects = list;
                s.shell.home.vault_status = 2;
                s.shell.home.thumbs.clear();
                warm_thumbs(s);
            }
            Err(_) => {
                s.shell.home.vault_status = 3;
            }
        }
        changed = true;
    }
    let stamp = crate::recent::prefs_mtime_key();
    if stamp != s.shell.home.prefs_stamp {
        s.shell.home.prefs_stamp = stamp;
        if let Ok(fresh) = crate::recent::Preferences::load() {
            s.shell.prefs.recent = fresh.recent;
            s.shell.prefs.recent_ids = fresh.recent_ids;
            s.shell.prefs.agent_recent = fresh.agent_recent;
            s.shell.prefs.bench_recent = fresh.bench_recent;
            s.shell.prefs.project_lifecycles = fresh.project_lifecycles;
            s.shell.prefs.home_texture_pct = fresh.home_texture_pct;
        }
        s.shell.home.queued = crate::recent::load_queued_tasks();
        s.shell.home.thumbs.clear();
        warm_thumbs(s);
        changed = true;
    }
    changed
}

const SNOOZE_1D_SECS: u64 = 24 * 60 * 60;

fn now_unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn entry_lifecycle_key(s: &State, entry: &Entry) -> String {
    match entry {
        Entry::OpenTab(index) => crate::recent::recent_id_key(&tab_ref(s, *index).editor.file),
        Entry::ClosedRecent(path) => crate::recent::recent_id_key(path),
        Entry::AgentRecent(agent) => crate::recent::recent_id_key(&agent.path),
        Entry::VaultProject(vp) => vp.project_id.clone(),
    }
}

fn format_lifecycle_status(state: &crate::recent::ProjectLifecycle, now: u64) -> String {
    match state {
        crate::recent::ProjectLifecycle::Snoozed { until_unix_secs } => {
            let rem = until_unix_secs.saturating_sub(now);
            if rem < 3600 {
                format!("Snoozed · {}m left", (rem / 60).max(1))
            } else {
                format!("Snoozed · {}h left", rem / 3600)
            }
        }
        crate::recent::ProjectLifecycle::Settled => "Settled".into(),
        crate::recent::ProjectLifecycle::Active => "Active".into(),
    }
}

fn collect_all_candidate_entries(s: &State) -> Vec<Entry> {
    let mut seen_pids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let norm_pid = |pid: Option<&str>| -> Option<String> {
        pid.map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_ascii_lowercase)
    };
    let has_pid = |set: &std::collections::HashSet<String>, pid: Option<&str>| -> bool {
        norm_pid(pid).is_some_and(|id| set.contains(&id))
    };
    let note_pid = |set: &mut std::collections::HashSet<String>, pid: Option<&str>| {
        if let Some(id) = norm_pid(pid) {
            set.insert(id);
        }
    };
    let bench = |p: &Path| crate::project_lookup::is_excluded_named_path(p);
    let mut out = Vec::new();
    let mut seen_paths: Vec<&Path> = Vec::new();
    if !s.shell.no_tabs {
        out.push(Entry::OpenTab(s.shell.active));
        seen_paths.push(&s.editor.file);
        note_pid(&mut seen_pids, Some(&s.editor.scene.project_id));
        for (i, tab) in navigation::tabs(s) {
            if i == s.shell.active {
                continue;
            }
            out.push(Entry::OpenTab(i));
            seen_paths.push(&tab.editor.file);
            note_pid(&mut seen_pids, Some(&tab.editor.scene.project_id));
        }
    }
    for path in s.shell.prefs.recent.iter().filter(|p| !bench(p)) {
        let pid = s.shell.prefs.project_id_for(path);
        if !seen_paths
            .iter()
            .any(|p| crate::recent::lexical_same_file(p, path))
            && !has_pid(&seen_pids, pid)
        {
            note_pid(&mut seen_pids, pid);
            out.push(Entry::ClosedRecent(path.clone()));
            seen_paths.push(path);
        }
    }
    for agent in s.shell.prefs.agent_recent.iter().filter(|a| !bench(&a.path)) {
        if !seen_paths
            .iter()
            .any(|p| crate::recent::lexical_same_file(p, &agent.path))
            && !has_pid(&seen_pids, Some(&agent.project_id))
        {
            note_pid(&mut seen_pids, Some(&agent.project_id));
            out.push(Entry::AgentRecent(agent.clone()));
            seen_paths.push(&agent.path);
        }
    }
    for vp in &s.shell.home.vault_projects {
        if has_pid(&seen_pids, Some(&vp.project_id)) {
            continue;
        }
        note_pid(&mut seen_pids, Some(&vp.project_id));
        out.push(Entry::VaultProject(vp.clone()));
    }
    out
}

fn hidden_entries(s: &State, now: u64) -> Vec<Entry> {
    collect_all_candidate_entries(s)
        .into_iter()
        .filter(|e| {
            s.shell
                .prefs
                .is_project_hidden_from_home(&entry_lifecycle_key(s, e), now)
        })
        .collect()
}

fn entries(s: &State) -> Vec<Entry> {
    let now = now_unix_secs();
    let filter = s.shell.home.recent_filter;
    if filter == 4 {
        return collect_all_candidate_entries(s).into_iter().filter(|entry| {
            let day = match entry {
                Entry::ClosedRecent(path) => s.shell.prefs.recent_days.get(&crate::recent::recent_id_key(path)).copied(),
                Entry::AgentRecent(a) if a.updated_at_ms > 0 => Some(a.updated_at_ms/86_400_000),
                _ => None,
            };
            day.is_some_and(|d| d > 0 && (now/86400).saturating_sub(d) >= 90)
                && !s.shell.prefs.is_project_hidden_from_home(&entry_lifecycle_key(s,entry),now)
        }).collect();
    }
    if filter == 3 {
        return hidden_entries(s, now);
    }
    let mut seen_pids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let norm_pid = |pid: Option<&str>| -> Option<String> {
        pid.map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_ascii_lowercase)
    };
    let has_pid = |set: &std::collections::HashSet<String>, pid: Option<&str>| -> bool {
        norm_pid(pid).is_some_and(|id| set.contains(&id))
    };
    let note_pid = |set: &mut std::collections::HashSet<String>, pid: Option<&str>| {
        if let Some(id) = norm_pid(pid) {
            set.insert(id);
        }
    };
    let bench = |p: &Path| crate::project_lookup::is_excluded_named_path(p);
    let is_hidden = |entry: &Entry| {
        s.shell
            .prefs
            .is_project_hidden_from_home(&entry_lifecycle_key(s, entry), now)
    };
    if filter == 2 {
        let mut out: Vec<Entry> = Vec::new();
        for agent in s.shell.prefs.agent_recent.iter().filter(|a| !bench(&a.path)) {
            if has_pid(&seen_pids, Some(&agent.project_id)) {
                continue;
            }
            let entry = Entry::AgentRecent(agent.clone());
            if !is_hidden(&entry) {
                note_pid(&mut seen_pids, Some(&agent.project_id));
                out.push(entry);
            }
        }
        for vp in &s.shell.home.vault_projects {
            if !vp.provider.is_empty() && !has_pid(&seen_pids, Some(&vp.project_id)) {
                let entry = Entry::VaultProject(vp.clone());
                if !is_hidden(&entry) {
                    note_pid(&mut seen_pids, Some(&vp.project_id));
                    out.push(entry);
                }
            }
        }
        return out;
    }
    let mut out = Vec::new();
    let mut seen_paths: Vec<&Path> = Vec::new();
    if !s.shell.no_tabs {
        // Active tab first so index 0 is always the current/resumable project.
        let active_entry = Entry::OpenTab(s.shell.active);
        seen_paths.push(&s.editor.file);
        note_pid(&mut seen_pids, Some(&s.editor.scene.project_id));
        if !is_hidden(&active_entry) {
            out.push(active_entry);
        }
        for (i, tab) in navigation::tabs(s) {
            if i == s.shell.active {
                continue;
            }
            let tab_entry = Entry::OpenTab(i);
            seen_paths.push(&tab.editor.file);
            note_pid(&mut seen_pids, Some(&tab.editor.scene.project_id));
            if !is_hidden(&tab_entry) {
                out.push(tab_entry);
            }
        }
    }
    for path in s.shell.prefs.recent.iter().filter(|p| !bench(p)) {
        let pid = s.shell.prefs.project_id_for(path);
        if !seen_paths
            .iter()
            .any(|p| crate::recent::lexical_same_file(p, path))
            && !has_pid(&seen_pids, pid)
        {
            let entry = Entry::ClosedRecent(path.clone());
            note_pid(&mut seen_pids, pid);
            seen_paths.push(path);
            if !is_hidden(&entry) {
                out.push(entry);
            }
        }
    }
    if filter == 0 {
        for agent in s.shell.prefs.agent_recent.iter().filter(|a| !bench(&a.path)) {
            if !seen_paths
                .iter()
                .any(|p| crate::recent::lexical_same_file(p, &agent.path))
                && !has_pid(&seen_pids, Some(&agent.project_id))
            {
                let entry = Entry::AgentRecent(agent.clone());
                note_pid(&mut seen_pids, Some(&agent.project_id));
                seen_paths.push(&agent.path);
                if !is_hidden(&entry) {
                    out.push(entry);
                }
            }
        }
    }
    for vp in &s.shell.home.vault_projects {
        if has_pid(&seen_pids, Some(&vp.project_id)) {
            continue;
        }
        if filter == 1 && !vp.provider.is_empty() {
            continue;
        }
        let entry = Entry::VaultProject(vp.clone());
        note_pid(&mut seen_pids, Some(&vp.project_id));
        if !is_hidden(&entry) {
            out.push(entry);
        }
    }
    out
}

/// Applies Home's local search query using the shared deterministic offline ranker (zero disk I/O).
fn ranked_entries(s: &State) -> Vec<(Entry, Option<String>)> {
    let base = entries(s);
    let q = s.shell.home.search.text.trim();
    if q.is_empty() {
        return base.into_iter().map(|e| (e, None)).collect();
    }
    struct OwnedMeta {
        project_id: String,
        title: String,
        path_hint: String,
        pages: Vec<String>,
        subtitle: String,
        provider: String,
    }
    let metas: Vec<OwnedMeta> = base
        .iter()
        .map(|entry| match entry {
            Entry::OpenTab(index) => {
                let tab = tab_ref(s, *index);
                let pages = tab
                    .editor
                    .page
                    .pages
                    .pages
                    .iter()
                    .map(|p| p.name.clone())
                    .collect();
                OwnedMeta {
                    project_id: tab.editor.scene.project_id.clone(),
                    title: project_title(&tab.editor.file),
                    path_hint: parent_hint(&tab.editor.file),
                    pages,
                    subtitle: "Open".into(),
                    provider: String::new(),
                }
            }
            Entry::ClosedRecent(path) => OwnedMeta {
                project_id: s.shell.prefs.project_id_for(path).unwrap_or("").to_owned(),
                title: project_title(path),
                path_hint: parent_hint(path),
                pages: Vec::new(),
                subtitle: String::new(),
                provider: String::new(),
            },
            Entry::AgentRecent(agent) => OwnedMeta {
                project_id: agent.project_id.clone(),
                title: project_title(&agent.path),
                path_hint: parent_hint(&agent.path),
                pages: agent.page.iter().cloned().collect(),
                subtitle: agent.summary.clone(),
                provider: agent.provider.clone(),
            },
            Entry::VaultProject(vp) => OwnedMeta {
                project_id: vp.project_id.clone(),
                title: vp.name.clone(),
                path_hint: vp.updated_by.clone(),
                pages: Vec::new(),
                subtitle: format!("rev {}", vp.rev),
                provider: vp.provider.clone(),
            },
        })
        .collect();
    let rank_items: Vec<crate::project_lookup::HomeRankItem<'_>> = metas
        .iter()
        .enumerate()
        .map(|(index, m)| crate::project_lookup::HomeRankItem {
            index,
            project_id: &m.project_id,
            title: &m.title,
            path_hint: &m.path_hint,
            pages: &m.pages,
            subtitle: &m.subtitle,
            provider: &m.provider,
        })
        .collect();
    crate::project_lookup::rank_home_items(q, &rank_items)
        .into_iter()
        .map(|hit| {
            let reason = (!hit.reason.is_empty()).then_some(hit.reason);
            (base[hit.index].clone(), reason)
        })
        .collect()
}

/// Benchmark runs and scratch projects for the Home drawer: `bench_recent` first, then any
/// legacy `recent`/`agent_recent` entries in a benchmark/scratch folder, one per project.
fn bench_entries(s: &State) -> Vec<crate::recent::AgentBuildEntry> {
    let prefs = &s.shell.prefs;
    let legacy_recent = prefs
        .recent
        .iter()
        .filter(|p| crate::recent::is_bench_named_path(p))
        .map(|p| crate::recent::AgentBuildEntry { path: p.clone(), ..Default::default() });
    let legacy_agent = prefs
        .agent_recent
        .iter()
        .filter(|a| crate::recent::is_bench_named_path(&a.path))
        .cloned();
    let mut out: Vec<crate::recent::AgentBuildEntry> = Vec::new();
    for entry in prefs.bench_recent.iter().cloned().chain(legacy_agent).chain(legacy_recent) {
        if !out.iter().any(|e| crate::recent::lexical_same_file(&e.path, &entry.path)) {
            out.push(entry);
        }
    }
    out
}

fn open_agent_entry(s: &mut State, agent: crate::recent::AgentBuildEntry, tx: &mut Tx) {
    s.shell.home.missing = None;
    match navigation::open_path(s, agent.path.clone(), false) {
        Ok(()) => {
            if let Some(pg) = agent.page.as_deref() {
                let _ = project::switch_page(s, pg);
            }
            s.shell.home.open = false;
            tx.blur();
            tx.instant();
        }
        Err(err) => {
            if !agent.path.is_file() {
                s.shell.home.missing = Some(agent.path);
            }
            editor::report(s, Err(err));
        }
    }
}

fn bench_drawer(s: &State, px_outer: f32) -> Option<(El, Option<El>)> {
    let items = bench_entries(s);
    if items.is_empty() {
        return None;
    }
    let open = s.shell.home.bench_open;
    let toggle = row()
        .key("home-bench-toggle")
        .role("button")
        .label(format!("Benchmarks & scratch ({})", items.len()))
        .focusable(true)
        .center_y()
        .h(22.)
        .px(8.)
        .gap(5.)
        .radius(5.)
        .fill(if open { Color::srgb_u8(30, 38, 52).alpha(0.9) } else { Color::TRANSPARENT })
        .hover(c(0x232b3a))
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.shell.home.bench_open = !s.shell.home.bench_open;
            tx.instant();
        })
        .child(label(
            format!(
                "{} Benchmarks & scratch ({})",
                if open { chrome::GLYPH_OPEN } else { chrome::GLYPH_CLOSED },
                items.len()
            ),
            11.5,
            500.,
            if open { 0xc9d6e8 } else { 0x86909e },
        ));
    if !open {
        return Some((toggle, None));
    }
    let mut list = col()
        .key("home-bench-drawer")
        .w_full()
        .max_h(150.)
        .px(px_outer)
        .pb(6.)
        .gap(4.)
        .scroll(ScrollSpec::default());
    for (i, entry) in items.into_iter().enumerate() {
        let name = project_title(&entry.path);
        let hint = parent_hint(&entry.path);
        list = list.child(
            row()
                .key(format!("home-bench-{i}"))
                .role("button")
                .label(&name)
                .focusable(true)
                .h(26.)
                .w_full()
                .px(9.)
                .gap(6.)
                .center_y()
                .radius(6.)
                .fill(Color::srgb_u8(18, 23, 32).alpha(0.82))
                .border(1., Color::srgb_u8(48, 58, 74).alpha(0.55))
                .hover(c(0x212832))
                .on_press(move |s: &mut State, tx: &mut Tx| open_agent_entry(s, entry.clone(), tx))
                .child(label(name, 11.5, 550., 0xb8c1cc).min_w(0.).truncate())
                .child(mono(hint, 11.5, 0x6f7b8e).min_w(0.).grow(1.).truncate()),
        );
    }
    Some((toggle, Some(list)))
}

fn tab_ref(s: &State, index: usize) -> &State {
    navigation::tabs(s)
        .find(|(i, _)| *i == index)
        .map(|(_, tab)| tab)
        .unwrap_or(s)
}

pub(super) fn open(s: &mut State, tx: &mut Tx) {
    if s.editor.interacting() {
        return;
    }
    enter(s, true);
    tx.blur();
    tx.instant();
}

pub(in crate::view) fn open_on_launch(s: &mut State) {
    enter(s, false);
}

pub(super) fn close(s: &mut State, tx: &mut Tx) {
    if s.shell.no_tabs {
        // Keep Home open when all project tabs are closed until a project opens or the user quits.
        s.shell.home.open = true;
        return;
    }
    s.shell.home.open = false;
    s.shell.home.preview_until = None;
    s.shell.home.missing = None;
    tx.blur();
    tx.instant();
}

pub(super) fn preview(s: &mut State) {
    if s.editor.pending.is_none() && !s.editor.scene.order.is_empty() {
        // Focus a non-frame artwork layer (preferring Upper wave) so the comparison wipe preview
        // mirrors the unresolved-decision launch flow without touching disk.
        if let Some(id) = s
            .editor
            .scene
            .order
            .iter()
            .copied()
            .find(|&id| s.editor.scene.nodes[id].label() == "Upper wave")
            .or_else(|| {
                s.editor
                    .scene
                    .order
                    .iter()
                    .copied()
                    .find(|&id| !s.editor.scene.nodes[id].is_frame())
            })
        {
            s.editor.select_ids(vec![id]);
        }
        agent::proof(s);
    }
    s.shell.settings = false;
    s.shell.popup = None;
    show_home(s);
}

fn activate_entry(s: &mut State, idx: usize, tx: &mut Tx) {
    let list = ranked_entries(s);
    if list.is_empty() {
        if !s.shell.home.search.text.trim().is_empty() {
            return;
        }
        if s.shell.no_tabs {
            editor::choose(s, true);
        } else {
            close(s, tx);
        }
        return;
    }
    let (chosen, _) = &list[idx.min(list.len() - 1)];
    match chosen.clone() {
        Entry::OpenTab(index) => {
            s.shell.home.missing = None;
            if navigation::activate(s, index) {
                s.shell.home.open = false;
                if s.editor.pending.as_ref().is_some_and(|p| p.ready()) {
                    agent::review(s, tx);
                } else {
                    tx.blur();
                    tx.instant();
                }
            }
        }
        Entry::ClosedRecent(path) => {
            s.shell.home.missing = None;
            match navigation::open_path(s, path.clone(), false) {
                Ok(()) => {
                    s.shell.home.open = false;
                    tx.blur();
                    tx.instant();
                }
                Err(err) => {
                    if !path.is_file() {
                        s.shell.home.missing = Some(path);
                    }
                    editor::report(s, Err(err));
                }
            }
        }
        Entry::AgentRecent(agent) => open_agent_entry(s, agent, tx),
        Entry::VaultProject(vp) => {
            s.shell.home.missing = None;
            open_from_vault(s, crate::vault::load_config(), vp, false);
        }
    }
}

fn forget_missing(s: &mut State, missing: PathBuf) {
    s.shell.prefs.forget(&missing);
    navigation::write_prefs(s);
    s.shell.home.missing = None;
    let count = ranked_entries(s).len();
    if count > 0 {
        s.shell.home.selected = s.shell.home.selected.min(count - 1);
    } else {
        s.shell.home.selected = 0;
    }
}

pub(super) fn capture(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    if !s.shell.home.open || s.shell.settings || s.shell.popup.is_some() {
        return false;
    }
    let cmd = k.mods.cmd || k.mods.ctrl;
    if cmd && editor::controls::shortcut_char(&k.key) == Some('f') {
        tx.focus("home-search-input", false);
        tx.instant();
        return true;
    }
    let search_focused = tx.focused() == Some("home-search-input");
    if search_focused {
        match k.key {
            Key::Escape => {
                if !s.shell.home.search.text.is_empty() {
                    s.shell.home.search = rune::TextEdit::default();
                    s.shell.home.selected = 0;
                } else {
                    tx.blur();
                }
                tx.instant();
                return true;
            }
            Key::Enter if !tx.key_repeat() => {
                let idx = s.shell.home.selected;
                activate_entry(s, idx, tx);
                return true;
            }
            _ => return false,
        }
    }
    if tx.focused() == Some("home-texture-fader") {
        let cur = s.shell.prefs.home_texture_pct();
        let step: u8 = if k.mods.shift {
            10
        } else if k.mods.alt {
            1
        } else {
            5
        };
        let next = match &k.key {
            Key::Left | Key::Down => Some(cur.saturating_sub(step)),
            Key::Right | Key::Up => Some(cur.saturating_add(step).min(100)),
            Key::Backspace => Some(100),
            Key::Text(t) if t == "0" => Some(0),
            Key::Escape => {
                tx.blur();
                tx.instant();
                return true;
            }
            _ => None,
        };
        if let Some(pct) = next {
            if cur != pct {
                s.shell.prefs.set_home_texture_pct(pct);
                navigation::write_prefs(s);
            }
            tx.instant();
            return true;
        }
    }
    let count = ranked_entries(s).len();
    match k.key {
        Key::Escape => {
            if !s.shell.home.search.text.is_empty() {
                s.shell.home.search = rune::TextEdit::default();
                s.shell.home.selected = 0;
                tx.instant();
            } else {
                close(s, tx);
            }
            true
        }
        Key::Left => {
            if count > 1 {
                let cur = s.shell.home.selected.min(count - 1);
                s.shell.home.selected = if cur == 0 { count - 1 } else { cur - 1 };
                s.shell.home.missing = None;
                tx.instant();
            }
            true
        }
        Key::Right => {
            if count > 1 {
                let cur = s.shell.home.selected.min(count - 1);
                s.shell.home.selected = (cur + 1) % count;
                s.shell.home.missing = None;
                tx.instant();
            }
            true
        }
        Key::Enter if !tx.key_repeat() => {
            let idx = s.shell.home.selected;
            activate_entry(s, idx, tx);
            true
        }
        _ => false,
    }
}

fn project_title(path: &Path) -> String {
    let raw = navigation::title(path);
    if raw == "First mark" {
        "Atomic identity".into()
    } else {
        raw
    }
}

fn parent_hint(path: &Path) -> String {
    path.parent()
        .and_then(Path::parent)
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "On this device".into())
}

fn active_frame_meta(tab: &State) -> (String, String, String, String) {
    let e = &tab.editor;
    let frame_node = e
        .sel
        .and_then(|id| e.scene.nodes.get(id))
        .and_then(|n| {
            if n.is_frame() {
                Some(n)
            } else {
                n.parent.and_then(|pid| e.scene.nodes.get(pid))
            }
        })
        .or_else(|| {
            e.scene
                .order
                .iter()
                .filter_map(|id| e.scene.nodes.get(*id))
                .find(|n| n.is_frame())
        });
    let (frame_name, dims) = if let Some(frame) = frame_node {
        let r = frame.bounds();
        (
            frame.label().to_owned(),
            format!("{} × {}", r.width().round() as i64, r.height().round() as i64),
        )
    } else {
        let b = e.scene.export_bounds();
        (
            "Canvas".into(),
            format!("{} × {}", b.width().round() as i64, b.height().round() as i64),
        )
    };
    let target = e
        .pending
        .as_ref()
        .map(|p| p.target().to_owned())
        .or_else(|| e.selection_name())
        .or_else(|| {
            e.sel
                .and_then(|id| e.scene.nodes.get(id))
                .map(|n| n.label().to_owned())
        })
        .unwrap_or_else(|| {
            if e.scene.order.is_empty() {
                "Empty canvas".into()
            } else {
                format!("{} layers", e.scene.order.len())
            }
        });
    let detail = if let Some(p) = &e.pending
        && p.ready()
    {
        if let Some((next, affected)) = agent::proposal(tab).ok()
            && let Some(first) = affected.first().and_then(|id| next.nodes.get(*id))
        {
            if !first.finish.flat() {
                format!("{} · Ready", first.finish.name())
            } else {
                format!("{} · Ready", first.fill)
            }
        } else {
            "Proposal ready".into()
        }
    } else {
        let mode = crate::system_tokens::active(tab.pack());
        format!("{mode} · {} layers", e.scene.order.len())
    };
    (frame_name, dims, target, detail)
}

fn hero_artwork(tab: &State, size: f32) -> El {
    let e = &tab.editor;
    if e.scene.order.is_empty() {
        return col()
            .key("home-empty-hero")
            .size(size, size)
            .radius(10.)
            .fill(c(0x161a20))
            .border(1., c(0x2a313b))
            .center()
            .px(28.)
            .gap(12.)
            .child(label("Start from references or a blank canvas", 16., 600., INK))
            .child(
                label(
                    "Drop PNG, JPEG, WebP, or token JSON here. Originals stay private until pinned.",
                    13.,
                    450.,
                    DIM,
                )
                .wrap()
                .w((size - 56.).max(180.)),
            )
            .child(
                row()
                    .gap(8.)
                    .pt(6.)
                    .child(
                        button(
                            "home-empty-images",
                            "Choose images",
                            Kind::Primary,
                            true,
                            |s| {
                                s.shell.home.open = false;
                                bank::add_images(s);
                            },
                        )
                        .h(34.),
                    )
                    .child(
                        button("home-empty-sample", "Try sample", Kind::Plain, true, |s| {
                            s.shell.home.open = false;
                            bank::try_samples_now(s);
                        })
                        .h(34.),
                    ),
            );
    }

    let proposal = e
        .pending
        .as_ref()
        .filter(|p| p.ready() && !p.response_only())
        .and_then(|_| agent::proposal(tab).ok());
    let wipe = e
        .pending
        .as_ref()
        .filter(|_| proposal.is_some())
        .and_then(agent::Pending::wipe)
        .or_else(|| proposal.as_ref().map(|_| 0.48));
    let focus_bounds = e
        .sel
        .and_then(|id| e.scene.nodes.get(id))
        .and_then(|n| {
            if n.is_frame() {
                Some(n.bounds())
            } else {
                n.parent
                    .and_then(|pid| e.scene.nodes.get(pid))
                    .map(crate::scene::Node::bounds)
            }
        })
        .unwrap_or_else(|| e.scene.export_bounds());

    let ver = workspace::hash_with(|h| {
        tab.tab_id.hash(h);
        size.to_bits().hash(h);
        focus_bounds.x0.to_bits().hash(h);
        focus_bounds.y0.to_bits().hash(h);
        focus_bounds.x1.to_bits().hash(h);
        focus_bounds.y1.to_bits().hash(h);
        wipe.map(f32::to_bits).hash(h);
        workspace::hash_scene(&e.scene, h);
        if let Some((next, _)) = &proposal {
            true.hash(h);
            workspace::hash_scene(next, h);
        } else {
            false.hash(h);
        }
        workspace::hash_pack(tab.pack(), h);
    });

    rune::memo(format!("home-hero-{}", tab.tab_id), ver, move || {
        let bg = hexc(&tab.pack().palette.bg);
        let base_art = workspace::artwork_in(&e.scene, tab.pack(), size, size, focus_bounds)
            .fill(bg)
            .radius(8.);
        if let (Some((next_scene, _)), Some(amount)) = (&proposal, wipe) {
            let split = (size * amount).clamp(24., (size - 24.).max(24.));
            let next_art = workspace::artwork_in(next_scene, tab.pack(), size, size, focus_bounds)
                .fill(bg)
                .radius(8.);
            el().size(size, size)
                .radius(8.)
                .clip_rounded(8.)
                .border(1., c(0x2e3540))
                .child(base_art.absolute(0., 0.))
                .child(
                    el().absolute(split, 0.)
                        .size((size - split).max(1.), size)
                        .clip_rounded(0.01)
                        .child(next_art.absolute(-split, 0.)),
                )
                .child(
                    el().absolute(split - 0.5, 0.)
                        .w(1.5)
                        .h_full()
                        .fill(c(0x98a4b3).alpha(0.75)),
                )
                .child(
                    el().absolute(split - 14., size * 0.62)
                        .size(28., 28.)
                        .radius(14.)
                        .center()
                        .fill(c(0x14181f))
                        .border(1.2, c(0xd5dde8))
                        .child(label("‹ ›", 12., 650., INK)),
                )
        } else {
            el().size(size, size)
                .radius(8.)
                .clip_rounded(8.)
                .border(1., c(0x2e3540))
                .child(base_art)
        }
    })
}

fn cached_thumb_for_id<'a>(
    s: &'a State,
    path: &Path,
    project_id: Option<&str>,
) -> Option<&'a rune::Pixels> {
    if let Some(pid) = project_id.filter(|id| !id.is_empty())
        && let Some(px) = s.shell.home.thumbs.get(pid).and_then(|o| o.as_ref())
    {
        return Some(px);
    }
    let pid = s.shell.prefs.project_id_for(path)?;
    s.shell.home.thumbs.get(pid).and_then(|o| o.as_ref())
}

fn closed_hero(s: &State, path: &Path, project_id: Option<&str>, size: f32) -> El {
    if let Some(px) = cached_thumb_for_id(s, path, project_id) {
        return el()
            .size(size, size)
            .radius(10.)
            .clip_rounded(10.)
            .fill(c(0x161a20))
            .border(1., c(0x2b323c))
            .pixels_fit(px, rune::SurfaceFit::Fit);
    }
    let name = project_title(path);
    let initial: String = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "A".into());
    let theme = chrome::active_user_theme().resolve();
    col()
        .size(size, size)
        .radius(10.)
        .fill(c(0x161a20))
        .border(1., c(0x2b323c))
        .center()
        .px(24.)
        .gap(12.)
        .child(
            el().size(74., 74.)
                .radius(16.)
                .center()
                .fill(c(0x1f252e))
                .border(1., c(0x36404e))
                .child(label(initial, 30., 700., theme.accent)),
        )
        .child(label(name, 18., 620., INK).truncate())
        .child(
            mono(parent_hint(path), 11.5, DIM)
                .max_w((size - 48.).max(140.))
                .truncate(),
        )
        .child(label(
            "Open once to cache preview · Press Enter",
            12.,
            450.,
            0x7e8894,
        ))
}

fn reference_fan() -> El {
    let card = |x: f32, y: f32, bg: u32, stripe: u32, dot: u32| {
        el().absolute(x, y)
            .size(66., 82.)
            .radius(6.)
            .fill(c(bg))
            .border(1., c(0x303742))
            .shadow(4., 12., Color::BLACK.alpha(0.35))
            .child(el().absolute(10., 10.).size(26., 5.).radius(2.).fill(c(stripe).alpha(0.55)))
            .child(el().absolute(21., 24.).size(24., 24.).radius(12.).fill(c(dot)))
            .child(el().absolute(8., 56.).size(50., 16.).radius(3.).fill(c(stripe).alpha(0.85)))
    };
    let accent = chrome::active_user_theme().resolve().accent;
    el().size(182., 94.)
        .child(card(14., 10., 0xdde5dc, 0x1e2c30, accent))
        .child(card(102., 10., 0x1c2832, 0xe8dfd0, accent))
        .child(card(58., 4., 0xf5f3ed, 0x13182a, accent))
}

fn recent_thumb(s: &State, entry: &Entry) -> El {
    match entry {
        Entry::OpenTab(index) => {
            let tab = tab_ref(s, *index);
            if tab.editor.scene.order.is_empty() {
                el().size(44., 44.)
                    .radius(8.)
                    .center()
                    .fill(c(0x1f252e))
                    .border(1., c(0x323b47))
                    .child(chrome::glyph(chrome::CANVAS, DIM))
            } else {
                let ver = workspace::hash_with(|h| {
                    tab.tab_id.hash(h);
                    workspace::hash_scene(&tab.editor.scene, h);
                    workspace::hash_pack(tab.pack(), h);
                });
                let bg = hexc(&tab.pack().palette.bg);
                rune::memo(format!("home-thumb-{}", tab.tab_id), ver, move || {
                    workspace::artwork_in(
                        &tab.editor.scene,
                        tab.pack(),
                        44.,
                        44.,
                        tab.editor.scene.export_bounds(),
                    )
                    .fill(bg)
                    .radius(8.)
                    .border(1., c(0x323b47))
                })
            }
        }
        Entry::ClosedRecent(path) => {
            if let Some(px) = cached_thumb_for_id(s, path, None) {
                el().size(44., 44.)
                    .radius(8.)
                    .clip_rounded(8.)
                    .fill(c(0x161a20))
                    .border(1., c(0x323b47))
                    .pixels_fit(px, rune::SurfaceFit::Fill)
            } else {
                el().size(44., 44.)
                    .radius(8.)
                    .center()
                    .fill(c(0x1c222a))
                    .border(1., c(0x303742))
                    .child(chrome::glyph(chrome::FOLDER, 0xa8b3c1))
            }
        }
        Entry::AgentRecent(agent) => {
            if let Some(px) = cached_thumb_for_id(s, &agent.path, Some(&agent.project_id)) {
                el().size(44., 44.)
                    .radius(8.)
                    .clip_rounded(8.)
                    .fill(c(0x161a20))
                    .border(1., c(0x475c88))
                    .pixels_fit(px, rune::SurfaceFit::Fill)
            } else {
                el().size(44., 44.)
                    .radius(8.)
                    .center()
                    .fill(c(0x182234))
                    .border(1., c(0x3b4e74))
                    .child(label("✦", 16., 700., 0x8db6ff))
            }
        }
        Entry::VaultProject(vp) => {
            if let Some(px) = s.shell.home.thumbs.get(&vp.project_id).and_then(|o| o.as_ref()) {
                el().size(44., 44.)
                    .radius(8.)
                    .clip_rounded(8.)
                    .fill(c(0x161a20))
                    .border(1., c(0x2f6356))
                    .pixels_fit(px, rune::SurfaceFit::Fill)
            } else {
                el().size(44., 44.)
                    .radius(8.)
                    .center()
                    .fill(c(0x132422))
                    .border(1., c(0x2d5b50))
                    .child(label("☁", 15., 650., 0x62e5b8))
            }
        }
    }
}

pub(super) fn view(s: &State, w: f32, h: f32, leading: f32, trailing: f32, top_inset: f32) -> El {
    let now = now_unix_secs();
    let hidden_count = hidden_entries(s, now).len();
    let viewing_hidden = s.shell.home.recent_filter == 3;
    let list = ranked_entries(s);
    let sel_idx = if list.is_empty() {
        0
    } else {
        s.shell.home.selected.min(list.len() - 1)
    };
    let selected = list.get(sel_idx).map(|(e, _)| e);
    let accent_hex = match selected {
        Some(Entry::OpenTab(index)) => tab_ref(s, *index).pack().palette.accent.as_str(),
        _ => "#3ef2a8",
    };
    let live_backdrop = should_animate_backdrop(s);
    let sleeping = s.shell.prefs.gaming_sleep_mode;
    let texture_pct = s.shell.prefs.home_texture_pct();
    let texture_intensity = texture_pct as f32 / 100.0;
    let wide = w >= 1340.;
    let px_outer: f32 = (w * 0.042).clamp(28., 72.);
    let stage_gap: f32 = (w * 0.05).clamp(28., 104.);
    let side_w: f32 = (w * 0.225).clamp(260., 392.);
    let max_hero_w: f32 = (w - px_outer * 2. - side_w * 2. - stage_gap * 2.).clamp(280., 620.);
    let hero_size: f32 = (h - 266.).clamp(290., 560.).min(max_hero_w);

    // Top bar — fully transparent & window-draggable so the live backdrop shader flows uninterrupted behind OS controls
    let top_bar = row()
        .key("home-header")
        .w_full()
        .h(56. + top_inset)
        .pt(top_inset)
        .pl(px_outer.max(leading + 14.))
        .pr(px_outer.max(trailing + 14.))
        .center_y()
        .gap(10.)
        .window_drag()
        .child(
            row()
                .key("home-brand")
                .center_y()
                .gap(9.)
                .role("button")
                .label("Return to canvas")
                .focusable(true)
                .on_press(|s: &mut State, tx: &mut Tx| close(s, tx))
                .child(rune::canvas(crate::brand::header_brand_shape()).size(24., 24.))
                .child(label("Atomic", 15., 650., INK)),
        )
        .child(spacer())
        .children(sleeping.then(|| {
            row()
                .key("home-gaming-sleep-wake")
                .role("button")
                .label("GPU sleeping · Wake")
                .focusable(true)
                .center_y()
                .h(28.)
                .px(11.)
                .gap(6.)
                .radius(14.)
                .fill(c(0x1f2b38))
                .border(1., c(0x4a6b8c))
                .hover(c(0x2b3c4e))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    navigation::wake_from_gaming_sleep(s);
                    tx.instant();
                })
                .child(el().size(6., 6.).radius(3.).fill(c(0x8fd4a4)))
                .child(label("GPU sleeping · Wake", 12., 580., 0xdceaff))
        }))
        .child(match s.shell.home.vault_status {
            2 => row()
                .key("home-vault-status")
                .role("button")
                .label("Refresh Sync Vault")
                .focusable(true)
                .center_y()
                .h(28.)
                .px(10.)
                .gap(6.)
                .radius(14.)
                .fill(Color::srgb_u8(18, 36, 32).alpha(0.85))
                .border(1., Color::srgb_u8(48, 108, 92).alpha(0.75))
                .hover(c(0x1a3832))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    trigger_vault_sync(s);
                    tx.instant();
                })
                .child(el().size(6., 6.).radius(3.).fill(c(0x3ef2a8)))
                .child(label(
                    format!("Vault · Synced ({})", s.shell.home.vault_projects.len()),
                    12.,
                    560.,
                    0xa6f5d5,
                )),
            1 => row()
                .key("home-vault-status")
                .center_y()
                .h(28.)
                .px(10.)
                .gap(6.)
                .radius(14.)
                .fill(Color::srgb_u8(20, 28, 42).alpha(0.82))
                .border(1., Color::srgb_u8(54, 72, 102).alpha(0.65))
                .child(el().size(6., 6.).radius(3.).fill(c(0x7caaff)))
                .child(label("Vault · Syncing…", 12., 520., 0xb8cff5)),
            3 => row()
                .key("home-vault-status")
                .role("button")
                .label("Retry Sync Vault")
                .focusable(true)
                .center_y()
                .h(28.)
                .px(10.)
                .gap(6.)
                .radius(14.)
                .fill(Color::srgb_u8(34, 24, 28).alpha(0.82))
                .border(1., Color::srgb_u8(88, 56, 62).alpha(0.65))
                .hover(c(0x2c2024))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    trigger_vault_sync(s);
                    tx.instant();
                })
                .child(el().size(6., 6.).radius(3.).fill(c(0xd99b66)))
                .child(label("Vault · Offline · Retry", 12., 520., 0xd8b498)),
            _ => row()
                .center_y()
                .gap(6.)
                .child(chrome::glyph(chrome::LOCK, DIM))
                .child(label("On this device", 12.5, 480., DIM)),
        })
        .child(
            row()
                .key("home-blank-project")
                .role("button")
                .label("Blank project")
                .focusable(true)
                .center_y()
                .h(34.)
                .px(13.)
                .gap(6.)
                .radius(8.)
                .fill(c(0x1b2027))
                .border(1., c(0x313844))
                .hover(c(HOVER))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    tx.blur();
                    editor::choose(s, true);
                })
                .child(chrome::glyph(chrome::PLUS, INK))
                .child(label("Blank project", 13., 560., INK)),
        );

    // Selected entry metadata for left & center columns
    let (status_dot, status_text, title_text, summary_text, cta_text, frame_name, dims, layer_name, layer_detail, hero) =
        match selected {
            Some(Entry::OpenTab(index)) => {
                let tab = tab_ref(s, *index);
                let (frame_name, dims, target, detail) = active_frame_meta(tab);
                let has_review = tab.editor.pending.as_ref().is_some_and(|p| p.ready());
                let (dot, badge, summary, cta) = if has_review {
                    (
                        0x69a7ff,
                        "Ready for review",
                        format!("Review the proposed changes to {frame_name}."),
                        "Resume review",
                    )
                } else if tab.editor.scene.order.is_empty() {
                    (
                        0x8fd4a4,
                        "Blank canvas",
                        "Drop references privately or start drawing on a fresh canvas.".into(),
                        "Open canvas",
                    )
                } else {
                    (
                        0x8fd4a4,
                        "Resume project",
                        format!("Continue editing {target} with your camera and token mode intact."),
                        "Resume canvas",
                    )
                };
                (
                    dot,
                    badge.to_string(),
                    {
                        let title = project_title(&tab.editor.file);
                        if title.strip_prefix("project-").is_some_and(|id| id.len() >= 10 && id.bytes().all(|b| b.is_ascii_digit()))
                            && !frame_name.trim().is_empty() && frame_name != "Canvas" {
                            frame_name.clone()
                        } else { title }
                    },
                    summary,
                    cta,
                    frame_name,
                    dims,
                    target,
                    detail,
                    hero_artwork(tab, hero_size),
                )
            }
            Some(Entry::ClosedRecent(path)) => {
                let title = project_title(path);
                let hint = parent_hint(path);
                (
                    0x949ca4,
                    "Recent project".to_string(),
                    title.clone(),
                    format!("Saved on this device in {hint}. Press Enter to verify and open."),
                    "Open project",
                    "Saved project".into(),
                    "On disk".into(),
                    title,
                    "Saved on this device".into(),
                    closed_hero(s, path, None, hero_size),
                )
            }
            Some(Entry::AgentRecent(agent)) => {
                let title = project_title(&agent.path);
                let prov = if agent.provider.is_empty() {
                    "Agent"
                } else {
                    agent.provider.as_str()
                };
                let page_label = agent
                    .page
                    .clone()
                    .unwrap_or_else(|| "Main canvas".into());
                let summary = if agent.summary.is_empty() {
                    format!("Updated {page_label} via {prov}. Press Enter to inspect on canvas.")
                } else {
                    agent.summary.clone()
                };
                (
                    0x7c9dff,
                    format!("Built by {prov}"),
                    title.clone(),
                    summary,
                    "Inspect build",
                    page_label,
                    prov.to_owned(),
                    title,
                    format!("Built by {prov} · On this device"),
                    closed_hero(s, &agent.path, Some(&agent.project_id), hero_size),
                )
            }
            Some(Entry::VaultProject(vp)) => {
                let device = if vp.updated_by.is_empty() {
                    "Private Vault"
                } else {
                    vp.updated_by.as_str()
                };
                let badge = if !vp.provider.is_empty() {
                    format!("Synced · Built by {}", vp.provider)
                } else {
                    format!("Synced from {device}")
                };
                let summary = format!(
                    "Rev {} · {} page{} · {} file{} on your Private Vault. Press Enter to download into Atomic Projects and open.",
                    vp.rev,
                    vp.page_count.max(1),
                    if vp.page_count == 1 { "" } else { "s" },
                    vp.file_count,
                    if vp.file_count == 1 { "" } else { "s" },
                );
                let hero_el = if let Some(px) = s.shell.home.thumbs.get(&vp.project_id).and_then(|o| o.as_ref()) {
                    el().size(hero_size, hero_size)
                        .radius(10.)
                        .clip_rounded(10.)
                        .fill(c(0x161a20))
                        .border(1., c(0x2d5b50))
                        .pixels_fit(px, rune::SurfaceFit::Fit)
                } else {
                    closed_hero(s, Path::new(&vp.name), Some(&vp.project_id), hero_size)
                };
                (
                    0x3ef2a8,
                    badge,
                    vp.name.clone(),
                    summary,
                    "Sync & open",
                    format!("Rev {}", vp.rev),
                    format!("{} KB", (vp.total_bytes / 1024).max(1)),
                    vp.name.clone(),
                    format!("Private Vault · {device}"),
                    hero_el,
                )
            }
            None => (
                0x8fd4a4,
                "New project".to_string(),
                "Atomic".into(),
                "Open a project or choose a starter.".into(),
                if s.shell.no_tabs { "New project" } else { "Resume canvas" },
                "Canvas".into(),
                "—".into(),
                "Empty".into(),
                "Ready".into(),
                hero_artwork(s, hero_size),
            ),
        };

    // Left column: Resume decision / open action
    let mut left = col()
        .w(side_w)
        .gap(14.)
        .child(
            row()
                .center_y()
                .gap(7.)
                .child(el().size(7., 7.).radius(4.).fill(c(status_dot)))
                .child(
                    text(status_text)
                        .font(TextStyle::new(11.5, 600.))
                        .color(c(DIM)),
                ),
        )
        .child(
            text(title_text)
                .font(TextStyle::new(if wide { 36. } else { 30. }, 700.).tracking(-0.5))
                .color(c(INK))
                .wrap()
                .w(side_w),
        )
        .child(label(summary_text, 14., 450., 0xadb6c2).wrap().w(side_w))
        .child({
            let user_theme = chrome::active_user_theme().resolve();
            row()
                .pt(6.)
                .child(
                    row()
                        .key("home-primary-action")
                        .role("button")
                        .label(cta_text)
                        .focusable(true)
                        .center_y()
                        .h(42.)
                        .px(16.)
                        .gap(10.)
                        .radius(9.)
                        .fill(c(user_theme.accent))
                        .hover(c(user_theme.accent_hover))
                        .on_press(move |s: &mut State, tx: &mut Tx| activate_entry(s, sel_idx, tx))
                        .child(label(cta_text, 14., 650., user_theme.accent_ink))
                        .child(
                            el().px(7.)
                                .py(3.)
                                .radius(5.)
                                .fill(Color::BLACK.alpha(0.16))
                                .border(1., Color::BLACK.alpha(0.22))
                                .child(mono("Enter", 11., user_theme.accent_ink)),
                        ),
                )
        })
        .child(
            row()
                .center_y()
                .gap(6.)
                .pt(2.)
                .child(chrome::glyph(chrome::COMMENTS, DIM))
                .child(label("Private thread · On this device", 12., 470., DIM)),
        );

    if let Some((file, err)) = s.shell.home.failed.clone() {
        left = left.child(
            col()
                .key("home-failed-banner")
                .mt(4.)
                .padding(10.)
                .gap(8.)
                .radius(8.)
                .fill(c(0x281c1d))
                .border(1., c(0x5b3134))
                .child(label("Your last project could not be opened.", 12.5, 600., FAIL))
                .child(label(format!("{} was not changed. {err}", file.display()), 12., 470., DIM).wrap())
                .child(
                    row()
                        .gap(6.)
                        .child(
                            button("home-failed-show", "Show file", Kind::Primary, true, move |s| {
                                if let Err(err) = crate::headless::reveal_path(&file) {
                                    editor::report(s, Err(err.to_string()));
                                }
                            })
                            .h(28.)
                            .px(10.),
                        )
                        .child(
                            button("home-failed-hide", "Hide", Kind::Plain, true, |s| {
                                s.shell.home.failed = None;
                            })
                            .h(28.)
                            .px(10.),
                        ),
                ),
        );
    }

    if let Some(missing) = s.shell.home.missing.clone() {
        let forget_path = missing.clone();
        left = left.child(
            col()
                .key("home-missing-banner")
                .mt(4.)
                .padding(10.)
                .gap(8.)
                .radius(8.)
                .fill(c(0x281c1d))
                .border(1., c(0x5b3134))
                .child(label("Project folder moved or missing.", 12.5, 600., FAIL))
                .child(
                    row()
                        .gap(6.)
                        .child(
                            button("home-locate", "Locate", Kind::Primary, true, move |s| {
                                let m = missing.clone();
                                let dialog = rfd::FileDialog::new()
                                    .set_title("Locate moved Atomic project folder");
    crate::headless::ask(s, dialog, |d| d.select_folder(), move |s, dir| {
                                    let next = dir.join("atomic.json");
                                    match navigation::open_path(s, next, false) {
                                        Ok(()) => {
                                            s.shell.prefs.forget(&m);
                                            navigation::write_prefs(s);
                                            s.shell.home.missing = None;
                                            s.shell.home.open = false;
                                        }
                                        Err(err) => editor::report(s, Err(err)),
                                    }
                                });
                            })
                            .h(28.)
                            .px(10.),
                        )
                        .child(
                            button("home-forget", "Remove", Kind::Plain, true, move |s| {
                                forget_missing(s, forget_path.clone());
                            })
                            .h(28.)
                            .px(10.),
                        ),
                ),
        );
    }

    // Center column: Hero viewport
    let center = col()
        .key("home-hero-column")
        .w(hero_size)
        .gap(8.)
        .child(
            row()
                .w(hero_size)
                .center_y()
                .child(label(format!("#  {frame_name}"), 12., 520., DIM).truncate())
                .child(spacer())
                .child(mono(dims, 11.5, DIM)),
        )
        .child(hero)
        .child(
            row()
                .w(hero_size)
                .center_y()
                .child(label(layer_name, 12., 540., 0xb8c1cc).truncate())
                .child(spacer())
                .child(mono(layer_detail, 11.5, DIM)),
        );

    // Right column: Built by Agents (To Review) + Queued next steps + Start with references
    let mut right = col()
        .key("home-references-column")
        .w(side_w)
        .gap(12.);

    // Collect new agent-created/updated projects across local MCP + Private Sync Vault for 1-click review.
    #[derive(Clone)]
    enum ReviewSource {
        Local(crate::recent::AgentBuildEntry),
        Vault(crate::vault::VaultProjectSummary),
    }
    let mut review_items: Vec<(String, String, String, String, Option<String>, ReviewSource)> = Vec::new();
    let mut review_seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for agent in s
        .shell
        .prefs
        .agent_recent
        .iter()
        .filter(|a| !crate::recent::is_bench_named_path(&a.path))
    {
        if s.shell
            .prefs
            .is_project_hidden_from_home(&crate::recent::recent_id_key(&agent.path), now)
        {
            continue;
        }
        let key_id = if !agent.project_id.is_empty() {
            agent.project_id.clone()
        } else {
            agent.path.display().to_string()
        };
        if s.shell.home.dismissed_agent_reviews.contains(&key_id) || !review_seen.insert(key_id.clone()) {
            continue;
        }
        let prov = if agent.provider.is_empty() { "Agent" } else { agent.provider.as_str() }.to_owned();
        let sub = if !agent.summary.is_empty() {
            agent.summary.clone()
        } else if let Some(pg) = agent.page.as_deref().filter(|p| !p.is_empty()) {
            format!("Updated {pg}")
        } else {
            "Ready to review on canvas".into()
        };
        let pid_opt = if agent.project_id.is_empty() { None } else { Some(agent.project_id.clone()) };
        review_items.push((key_id, project_title(&agent.path), prov, sub, pid_opt, ReviewSource::Local(agent.clone())));
    }
    for vp in &s.shell.home.vault_projects {
        if vp.provider.is_empty() {
            continue;
        }
        if s.shell.prefs.is_project_hidden_from_home(&vp.project_id, now) {
            continue;
        }
        if s.shell.home.dismissed_agent_reviews.contains(&vp.project_id)
            || !review_seen.insert(vp.project_id.clone())
        {
            continue;
        }
        let sub = format!(
            "Rev {} · {} page{} · Synced from {}",
            vp.rev,
            vp.page_count.max(1),
            if vp.page_count == 1 { "" } else { "s" },
            if vp.updated_by.is_empty() { "Vault" } else { vp.updated_by.as_str() }
        );
        review_items.push((
            vp.project_id.clone(),
            vp.name.clone(),
            vp.provider.clone(),
            sub,
            Some(vp.project_id.clone()),
            ReviewSource::Vault(vp.clone()),
        ));
    }

    if !review_items.is_empty() {
        let mut agent_col = col().key("home-agent-review-inbox").gap(7.).pb(4.).child(
            row()
                .center_y()
                .gap(7.)
                .child(el().size(7., 7.).radius(4.).fill(c(0x7c9dff)))
                .child(
                    text(format!("Built by agents · To review ({})", review_items.len()))
                        .font(TextStyle::new(11.5, 600.))
                        .color(c(0xa9c3ff)),
                ),
        );
        for (idx, (rid, title, prov, sub, pid_opt, src)) in review_items.into_iter().take(3).enumerate() {
            let thumb_el = if let Some(px) = pid_opt
                .as_deref()
                .and_then(|pid| s.shell.home.thumbs.get(pid).and_then(|o| o.as_ref()))
            {
                el().size(38., 38.)
                    .radius(7.)
                    .clip_rounded(7.)
                    .fill(c(0x141923))
                    .border(1., c(0x4a6394))
                    .pixels_fit(px, rune::SurfaceFit::Fill)
            } else {
                el().size(38., 38.)
                    .radius(7.)
                    .center()
                    .fill(c(0x192336))
                    .border(1., c(0x3f5580))
                    .child(label("✦", 15., 700., 0x8db6ff))
            };
            let rid_dismiss = rid.clone();
            let src_dismiss = src.clone();
            agent_col = agent_col.child(
                row()
                    .key(format!("home-agent-review-{idx}"))
                    .h(56.)
                    .px(9.)
                    .gap(9.)
                    .center_y()
                    .radius(9.)
                    .fill(Color::srgb_u8(20, 28, 44).alpha(0.86))
                    .border(1., Color::srgb_u8(66, 92, 138).alpha(0.72))
                    .hover(c(0x1d2940))
                    .role("button")
                    .label(format!("Review {title} by {prov}"))
                    .focusable(true)
                    .on_press(move |s: &mut State, tx: &mut Tx| match src.clone() {
                        ReviewSource::Local(agent) => match navigation::open_path(s, agent.path.clone(), false) {
                            Ok(()) => {
                                if let Some(pg) = agent.page.as_deref() {
                                    let _ = project::switch_page(s, pg);
                                }
                                project::acknowledge_activity(s);
                                s.shell.home.open = false;
                                tx.blur();
                                tx.instant();
                            }
                            Err(err) => editor::report(s, Err(err)),
                        },
                        ReviewSource::Vault(vp) => {
                            open_from_vault(s, crate::vault::load_config(), vp, true);
                        }
                    })
                    .child(thumb_el)
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(2.)
                            .child(
                                row()
                                    .center_y()
                                    .gap(6.)
                                    .child(label(&title, 12.5, 620., INK).min_w(0.).truncate())
                                    .child(
                                        el().px(5.)
                                            .py(1.5)
                                            .radius(4.)
                                            .fill(Color::srgb_u8(46, 68, 112).alpha(0.8))
                                            .child(label(prov, 11.5, 620., 0xc8ddff)),
                                    ),
                            )
                            .child(label(sub, 11., 450., 0x9ab0cf).truncate()),
                    )
                    .child(
                        el().key(format!("home-agent-review-done-{idx}"))
                            .role("button")
                            .label("Mark reviewed")
                            .focusable(true)
                            .size(22., 22.)
                            .center()
                            .radius(5.)
                            .hover(c(0x284038))
                            .on_press(move |s: &mut State, tx: &mut Tx| {
                                if !s.shell.home.dismissed_agent_reviews.contains(&rid_dismiss) {
                                    s.shell.home.dismissed_agent_reviews.push(rid_dismiss.clone());
                                }
                                if let ReviewSource::Local(ref agent) = src_dismiss {
                                    s.shell
                                        .prefs
                                        .agent_recent
                                        .retain(|e| !crate::recent::lexical_same_file(&e.path, &agent.path));
                                    navigation::write_prefs(s);
                                }
                                tx.instant();
                            })
                            .child(label("✓", 12., 650., 0x7be8b8)),
                    ),
            );
        }
        right = right.child(agent_col);
    }
    if !s.shell.home.queued.is_empty() {
        let mut queue_col = col().gap(6.).pb(4.).child(
            text("Next steps · Queued")
                .font(TextStyle::new(11.5, 600.))
                .color(c(0x89ecc0)),
        );
        for task in s.shell.home.queued.iter().take(3) {
            let tid = task.id.clone();
            let tid_del = task.id.clone();
            let proj = task.project.clone();
            let frame = task.frame.clone();
            let tab = task.tab.clone();
            let sub = if task.source.is_empty() {
                "Queued task".to_owned()
            } else {
                task.source.clone()
            };
            queue_col = queue_col.child(
                row()
                    .key(format!("home-queue-{tid}"))
                    .h(44.)
                    .px(10.)
                    .gap(8.)
                    .center_y()
                    .radius(8.)
                    .fill(c(0x162129))
                    .border(1., c(0x2a4052))
                    .hover(c(0x1f2e3a))
                    .role("button")
                    .label(&task.title)
                    .focusable(true)
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        let req = crate::recent::OpenRequest {
                            path: proj
                                .clone()
                                .unwrap_or_else(|| s.editor.file.clone()),
                            page: None,
                            frame: frame.clone(),
                            tab: tab.clone(),
                            proto: false,
                            ts_ms: 0,
                            ..Default::default()
                        };
                        if proj.is_some() {
                            match navigation::open_path(s, req.path.clone(), false) {
                                Ok(()) => {
                                    project::apply_open_request_initial(s, req);
                                    tx.blur();
                                    tx.instant();
                                }
                                Err(err) => editor::report(s, Err(err)),
                            }
                        } else {
                            project::apply_open_request_initial(s, req);
                            tx.blur();
                            tx.instant();
                        }
                    })
                    .child(
                        col()
                            .grow(1.)
                            .min_w(0.)
                            .gap(1.)
                            .child(label(&task.title, 12.5, 580., INK).truncate())
                            .child(label(sub, 11., 460., 0x8db6d4).truncate()),
                    )
                    .child(
                        el().key(format!("home-queue-del-{tid_del}"))
                            .role("button")
                            .label("Dismiss queued task")
                            .focusable(true)
                            .size(20., 20.)
                            .center()
                            .radius(4.)
                            .hover(c(0x2b3947))
                            .on_press(move |s: &mut State| {
                                crate::recent::dismiss_queued_task(&tid_del);
                                s.shell.home.queued.retain(|q| q.id != tid_del);
                            })
                            .child(label("×", 13., 500., DIM)),
                    ),
            );
        }
        right = right.child(queue_col);
    }
    let starters_expanded = list.is_empty() || s.shell.home.templates_open;
    let mut starters_col = col().key("home-starters").pt(8.).gap(6.);
    if list.is_empty() {
        starters_col = starters_col.child(
            text("Starter gallery")
                .font(TextStyle::new(11.5, 600.))
                .color(c(DIM)),
        );
    } else {
        starters_col = starters_col.child(
            row()
                .key("home-templates-toggle")
                .role("button")
                .label("Toggle starter templates")
                .focusable(true)
                .h(26.)
                .px(8.)
                .gap(6.)
                .center_y()
                .radius(6.)
                .fill(c(RAISED))
                .hover(c(HOVER))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.shell.home.templates_open = !s.shell.home.templates_open;
                    tx.instant();
                })
                .child(label(
                    format!(
                        "Templates {}",
                        if starters_expanded { chrome::GLYPH_OPEN } else { chrome::GLYPH_CLOSED }
                    ),
                    11.5,
                    600.,
                    DIM,
                )),
        );
    }
    if starters_expanded {
        starters_col = starters_col.children(crate::starters::STARTERS.iter().map(|st| {
            let sid = st.id;
            row()
                .key(format!("home-{}", st.slug))
                .role("button")
                .label(format!("{} · {}", st.title, st.subtitle))
                .focusable(true)
                .h(40.)
                .px(10.)
                .gap(8.)
                .center_y()
                .radius(8.)
                .fill(c(0x161b22))
                .border(1., c(0x28303b))
                .hover(c(0x202732))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    navigation::open_starter(s, sid);
                    tx.blur();
                    tx.instant();
                })
                .child(el().size(7., 7.).radius(4.).fill(c(st.accent)))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(1.)
                        .child(label(st.title, 12.5, 580., INK).truncate())
                        .child(label(st.subtitle, 11.5, 450., DIM).truncate()),
                )
                .child(mono(st.badge, 11.5, 0x8d97a6))
        }));
    }
    let right = right
        .child(reference_fan())
        .child(label("Start with references", 19., 640., INK))
        .child(
            label(
                "Pick colors from your images.",
                13.5,
                450.,
                0x9da7b4,
            )
            .wrap()
            .w((side_w - 32.0).max(160.0)),
        )
        .child(
            row()
                .center_y()
                .gap(10.)
                .pt(4.)
                .child(
                    row()
                        .key("home-add-images")
                        .role("button")
                        .label("Add images")
                        .focusable(true)
                        .center_y()
                        .h(36.)
                        .px(13.)
                        .gap(7.)
                        .radius(8.)
                        .fill(c(0x1b212a))
                        .border(1., c(0x343e4d))
                        .hover(c(HOVER))
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            if s.shell.no_tabs {
                                s.shell.no_tabs = false;
                                s.editor.scene = Scene::default();
                            }
                            s.shell.home.open = false;
                            bank::open(s, tx);
                            bank::add_images(s);
                        })
                        .child(chrome::glyph(chrome::IMPORT, INK))
                        .child(label("Add images", 13., 580., INK)),
                )
                .child(
                    el().key("home-try-sample")
                        .role("button")
                        .label("Try sample")
                        .focusable(true)
                        .h(36.)
                        .px(10.)
                        .center()
                        .radius(8.)
                        .hover(c(0x1c2128))
                        .on_press(|s: &mut State, tx: &mut Tx| {
                            if s.shell.no_tabs {
                                s.shell.no_tabs = false;
                                s.editor.scene = Scene::default();
                            }
                            s.shell.home.open = false;
                            bank::try_samples(s, tx);
                        })
                        .child(label("Try sample", 13., 580., INK)),
                ),
        )
        .child(starters_col);

    let main_stage = row()
        .key("home-stage")
        .grow(1.)
        .min_h(0.)
        .w_full()
        .px(px_outer)
        .center_y()
        .gap(stage_gap)
        .child(spacer())
        .child(left)
        .child(center)
        .child(right)
        .child(spacer());

    // Recent projects strip
    let visible_cards = if w >= 1640. { 5 } else if wide { 4 } else { 3 };
    let search_active = !s.shell.home.search.text.trim().is_empty();
    let mut cards = row().gap(14.).w_full();
    if list.is_empty() && search_active {
        cards = cards.child(
            row()
                .key("home-search-empty")
                .w_full()
                .h(66.)
                .px(14.)
                .gap(10.)
                .center_y()
                .radius(10.)
                .fill(Color::srgb_u8(16, 20, 28).alpha(0.68))
                .border(1., Color::srgb_u8(48, 58, 74).alpha(0.5))
                .child(chrome::glyph(chrome::SEARCH, DIM))
                .child(label(
                    format!(
                        "No results for “{}”. Esc clears search.",
                        s.shell.home.search.text.trim()
                    ),
                    12.5,
                    460.,
                    DIM,
                )),
        );
    } else if list.is_empty() && s.shell.home.recent_filter == 2 {
        cards = cards.child(
            row()
                .key("home-agent-empty")
                .w_full()
                .h(66.)
                .px(14.)
                .gap(10.)
                .center_y()
                .radius(10.)
                .fill(Color::srgb_u8(16, 20, 28).alpha(0.68))
                .border(1., Color::srgb_u8(48, 58, 74).alpha(0.5))
                .child(label("✦", 14., 650., 0x8db6ff))
                .child(label(
                    "No agent edits yet.",
                    12.5,
                    460.,
                    DIM,
                )),
        );
    }
    for (i, (entry, match_reason)) in list.iter().take(visible_cards).enumerate() {
        let is_selected = i == sel_idx;
        let (name, base_sub, is_agent) = match entry {
            Entry::OpenTab(index) => {
                let tab = tab_ref(s, *index);
                let status = if tab.editor.pending.as_ref().is_some_and(|p| p.ready()) {
                    "Ready for review"
                } else if tab.dirty() || tab.editor.changed {
                    "Open · Unsaved"
                } else {
                    "Open"
                };
                (project_title(&tab.editor.file), status.to_owned(), false)
            }
            Entry::ClosedRecent(path) => (project_title(path), parent_hint(path), false),
            Entry::AgentRecent(agent) => {
                let prov = if agent.provider.is_empty() {
                    "Agent"
                } else {
                    agent.provider.as_str()
                };
                let sub = if let Some(pg) = agent.page.as_deref().filter(|p| !p.is_empty()) {
                    format!("✦ {prov} · {pg}")
                } else if !agent.summary.is_empty() {
                    format!("✦ {prov} · {}", agent.summary)
                } else {
                    format!("✦ Built by {prov}")
                };
                (project_title(&agent.path), sub, true)
            }
            Entry::VaultProject(vp) => {
                let sub = if !vp.provider.is_empty() {
                    format!("☁ {} · rev {}", vp.provider, vp.rev)
                } else if !vp.updated_by.is_empty() {
                    format!("☁ {} · rev {}", vp.updated_by, vp.rev)
                } else {
                    format!("☁ Vault · rev {}", vp.rev)
                };
                (vp.name.clone(), sub, !vp.provider.is_empty())
            }
        };
        let lifecycle_key = entry_lifecycle_key(s, entry);
        let sub = if viewing_hidden {
            let lc = s.shell.prefs.project_lifecycle(&lifecycle_key, now);
            let lc_sub = format_lifecycle_status(&lc, now);
            if let Some(reason) = match_reason.as_deref() {
                format!("{reason} · {lc_sub}")
            } else {
                lc_sub
            }
        } else if let Some(reason) = match_reason.as_deref() {
            format!("{reason} · {base_sub}")
        } else {
            base_sub
        };
        let actions = if viewing_hidden {
            let resume_key = lifecycle_key.clone();
            row().gap(4.).center_y().child(
                el().key(format!("home-recent-resume-{i}"))
                    .role("button")
                    .label(format!("Resume {name}"))
                    .focusable(true)
                    .h(22.)
                    .px(8.)
                    .center()
                    .radius(5.)
                    .fill(Color::srgb_u8(28, 52, 44).alpha(0.9))
                    .border(1., Color::srgb_u8(54, 114, 92).alpha(0.75))
                    .hover(c(0x23443a))
                    .on_press(move |s: &mut State, tx: &mut Tx| {
                        s.shell.prefs.resume_project(&resume_key);
                        navigation::write_prefs(s);
                        if hidden_entries(s, now_unix_secs()).is_empty() {
                            s.shell.home.recent_filter = 0;
                        }
                        let remaining = ranked_entries(s).len();
                        s.shell.home.selected = if remaining == 0 {
                            0
                        } else {
                            s.shell.home.selected.min(remaining - 1)
                        };
                        tx.instant();
                    })
                    .child(label("Resume", 11.5, 600., 0x9df0cc)),
            )
        } else {
            let snooze_key = lifecycle_key.clone();
            let settle_key = lifecycle_key;
            row()
                .gap(4.)
                .center_y()
                .child(
                    el().key(format!("home-recent-snooze-{i}"))
                        .role("button")
                        .label(format!("Snooze {name} 1d"))
                        .focusable(true)
                        .h(20.)
                        .px(6.)
                        .center()
                        .radius(4.)
                        .fill(Color::srgb_u8(22, 27, 36).alpha(0.75))
                        .border(1., Color::srgb_u8(50, 60, 76).alpha(0.55))
                        .hover(c(0x283244))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            s.shell
                                .prefs
                                .set_project_snooze(snooze_key.clone(), now_unix_secs() + SNOOZE_1D_SECS);
                            navigation::write_prefs(s);
                            let remaining = ranked_entries(s).len();
                            s.shell.home.selected = if remaining == 0 {
                                0
                            } else {
                                s.shell.home.selected.min(remaining - 1)
                            };
                            tx.instant();
                        })
                        .child(label("Snooze 1d", 11.5, 500., 0x9aa6b8)),
                )
                .child(
                    el().key(format!("home-recent-settle-{i}"))
                        .role("button")
                        .label(format!("Settle {name}"))
                        .focusable(true)
                        .h(20.)
                        .px(6.)
                        .center()
                        .radius(4.)
                        .fill(Color::srgb_u8(22, 27, 36).alpha(0.75))
                        .border(1., Color::srgb_u8(50, 60, 76).alpha(0.55))
                        .hover(c(0x283244))
                        .on_press(move |s: &mut State, tx: &mut Tx| {
                            s.shell.prefs.set_project_settled(settle_key.clone());
                            navigation::write_prefs(s);
                            let remaining = ranked_entries(s).len();
                            s.shell.home.selected = if remaining == 0 {
                                0
                            } else {
                                s.shell.home.selected.min(remaining - 1)
                            };
                            tx.instant();
                        })
                        .child(label("Settle", 10., 500., 0x9aa6b8)),
                )
        };
        let card = row()
            .key(format!("home-recent-{i}"))
            .role("button")
            .label(format!("{name} · {sub}"))
            .focusable(true)
            .grow(1.)
            .flex_basis(0.)
            .min_w(0.)
            .max_w(480.)
            .h(66.)
            .px(11.)
            .gap(11.)
            .center_y()
            .radius(10.)
            .fill(if is_selected {
                Color::srgb_u8(26, 33, 43).alpha(0.82)
            } else {
                Color::srgb_u8(16, 20, 28).alpha(0.70)
            })
            .border(
                1.,
                if is_selected {
                    Color::srgb_u8(74, 92, 118).alpha(0.85)
                } else if is_agent {
                    Color::srgb_u8(62, 82, 118).alpha(0.60)
                } else {
                    Color::srgb_u8(48, 58, 74).alpha(0.55)
                },
            )
            .hover(c(0x212832))
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if s.shell.home.selected == i {
                    activate_entry(s, i, tx);
                } else {
                    s.shell.home.selected = i;
                    s.shell.home.missing = None;
                    tx.instant();
                }
            })
            .on_double_press(move |s: &mut State, tx: &mut Tx| activate_entry(s, i, tx))
            .child(recent_thumb(s, entry))
            .child(
                col()
                    .grow(1.)
                    .min_w(0.)
                    .gap(3.)
                    .child(label(name, 13.5, 600., INK).truncate())
                    .child(label(sub, 12., 450., if is_agent { 0x9bb7ff } else { DIM }).truncate()),
            )
            .child(actions);
        cards = cards.child(card);
    }

    let mut agent_ids: std::collections::HashSet<&str> = s
        .shell
        .prefs
        .agent_recent
        .iter()
        .filter(|a| !crate::recent::is_bench_named_path(&a.path))
        .map(|a| a.project_id.as_str())
        .filter(|id| !id.is_empty())
        .collect();
    for vp in &s.shell.home.vault_projects {
        if !vp.provider.is_empty() {
            agent_ids.insert(vp.project_id.as_str());
        }
    }
    let real_agent = s
        .shell
        .prefs
        .agent_recent
        .iter()
        .filter(|a| !crate::recent::is_bench_named_path(&a.path))
        .count();
    let agent_count = agent_ids.len().max(real_agent);
    let agent_pill_label = if agent_count > 0 {
        format!("By Agents · {agent_count}")
    } else {
        "By Agents".to_string()
    };
    let mut filter_pills = row()
        .gap(4.)
        .center_y()
        .px(3.)
        .py(2.)
        .radius(7.)
        .fill(Color::srgb_u8(16, 20, 28).alpha(0.72))
        .border(1., Color::srgb_u8(48, 58, 74).alpha(0.55));
    let mut pills = vec![
        (0u8, "home-filter-all", "All".to_string()),
        (1u8, "home-filter-mine", "Mine".to_string()),
        (2u8, "home-filter-agents", agent_pill_label),
        (4u8, "home-filter-idle", "Idle 90d+".to_string()),
    ];
    if hidden_count > 0 || viewing_hidden {
        pills.push((
            3u8,
            "home-filter-hidden",
            format!("Snoozed & Settled ({hidden_count})"),
        ));
    }
    for (idx, key_id, pill_lbl) in pills {
        let active = s.shell.home.recent_filter == idx;
        filter_pills = filter_pills.child(
            el().key(key_id)
                .role("button")
                .label(&pill_lbl)
                .focusable(true)
                .h(20.)
                .px(8.)
                .center()
                .radius(5.)
                .fill(if active {
                    Color::srgb_u8(44, 62, 88).alpha(0.92)
                } else {
                    Color::TRANSPARENT
                })
                .hover(c(0x222c3c))
                .on_press(move |s: &mut State, tx: &mut Tx| {
                    s.shell.home.recent_filter = idx;
                    s.shell.home.selected = 0;
                    s.shell.home.missing = None;
                    tx.instant();
                })
                .child(label(
                    pill_lbl,
                    11.,
                    if active { 600. } else { 480. },
                    if active { INK } else { DIM },
                )),
        );
    }

    let search_input = rune::text_input(&s.shell.home.search, TextStyle::new(11.5, 480.))
        .key("home-search-input")
        .label("Filter local projects")
        .single_line()
        .w(if wide { 210. } else { 165. })
        .h(20.)
        .color(c(INK))
        .placeholder("Filter projects, pages, ID…", c(0x7d8898))
        .on_edit(|s: &mut State| {
            s.shell.home.selected = 0;
            s.shell.home.missing = None;
            &mut s.shell.home.search
        })
        .on_submit(|s: &mut State, tx: &mut Tx| {
            let idx = s.shell.home.selected;
            activate_entry(s, idx, tx);
        });
    let mut search_box = row()
        .key("home-search-box")
        .center_y()
        .h(24.)
        .px(7.)
        .gap(6.)
        .radius(7.)
        .fill(Color::srgb_u8(16, 20, 28).alpha(0.76))
        .border(
            1.,
            if search_active {
                Color::srgb_u8(74, 108, 152).alpha(0.85)
            } else {
                Color::srgb_u8(48, 58, 74).alpha(0.55)
            },
        )
        .child(chrome::glyph(chrome::SEARCH, if search_active { INK } else { DIM }))
        .child(search_input);
    if search_active {
        search_box = search_box.child(
            el().key("home-search-clear")
                .role("button")
                .label("Clear project filter")
                .focusable(true)
                .size(16., 16.)
                .center()
                .radius(4.)
                .hover(c(0x283244))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.shell.home.search = rune::TextEdit::default();
                    s.shell.home.selected = 0;
                    s.shell.home.missing = None;
                    tx.instant();
                })
                .child(label("×", 11.5, 550., DIM)),
        );
    }

    let recents = col()
        .key("home-recents")
        .w_full()
        .px(px_outer)
        .pt(14.)
        .pb(12.)
        .gap(10.)
        .child(
            row()
                .w_full()
                .center_y()
                .gap(10.)
                .child(
                    text("Recent projects")
                        .font(TextStyle::new(11.5, 600.))
                        .color(c(DIM)),
                )
                .child(filter_pills)
                .child(search_box)
                .child(spacer())
                .child(
                    row()
                        .center_y()
                        .gap(6.)
                        .child(mono("←  →", 11.5, 0xa4aebc))
                        .child(label("Preview", 11.5, 450., DIM))
                        .child(
                            el().px(6.)
                                .py(2.)
                                .radius(4.)
                                .fill(c(chrome::KBD_BG))
                                .border(1., c(0x313844))
                                .child(mono("Enter", 11.5, chrome::KBD_INK)),
                        )
                        .child(label("Open", 11.5, 450., DIM)),
                ),
        )
        .child(cards);

    let (bench_toggle, bench_list) = match bench_drawer(s, px_outer) {
        Some((toggle, list)) => (Some(toggle), list),
        None => (None, None),
    };
    let mut footer = row()
        .key("home-footer")
        .w_full()
        .h(32.)
        .px(px_outer)
        .center_y()
        .gap(10.)
        .child(label("Private drafts stay in this window", 11.5, 450., 0x86909e));
    if let Some(toggle) = bench_toggle {
        footer = footer.child(toggle);
    }
    let track_w: f32 = 64.;
    let fill_w: f32 = (track_w * texture_intensity).clamp(0., track_w);
    let thumb_x: f32 = (fill_w - 4.).clamp(0., track_w - 8.);
    let texture_fader = row()
        .key("home-texture-fader-wrap")
        .center_y()
        .h(22.)
        .px(8.)
        .gap(6.)
        .radius(5.)
        .fill(Color::srgb_u8(24, 30, 42).alpha(0.85))
        .border(1., Color::srgb_u8(54, 66, 86).alpha(0.75))
        .child(mono("Texture", 10.5, 0x86909e))
        .child(
            el().key("home-texture-fader")
                .role("slider")
                .label(format!("Backdrop texture intensity {texture_pct}%"))
                .focusable(true)
                .size(track_w, 14.)
                .cursor(rune::Cursor::ResizeEw)
                .hit()
                .on_drag(|s: &mut State, d: &mut rune::Drag, tx| {
                    tx.instant();
                    if d.cancelled() {
                        return;
                    }
                    if d.phase == rune::Phase::Down {
                        tx.focus("home-texture-fader", false);
                    }
                    let next_pct = if d.clicks >= 2 {
                        100u8
                    } else {
                        let ratio = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
                        (ratio * 100.0).round() as u8
                    };
                    if s.shell.prefs.home_texture_pct() != next_pct {
                        s.shell.prefs.set_home_texture_pct(next_pct);
                    }
                    if d.phase == rune::Phase::Up {
                        navigation::write_prefs(s);
                    }
                })
                .child(
                    el().absolute(0., 5.)
                        .size(track_w, 4.)
                        .radius(2.)
                        .fill(Color::srgb_u8(46, 56, 74).alpha(0.85)),
                )
                .child(
                    el().absolute(0., 5.)
                        .size(fill_w, 4.)
                        .radius(2.)
                        .fill(c(if texture_pct > 0 { 0x3ef2a8 } else { 0x6f7b8e })),
                )
                .child(
                    el().absolute(thumb_x, 3.)
                        .size(8., 8.)
                        .radius(4.)
                        .fill(c(INK))
                        .border(1., Color::srgb_u8(18, 24, 34).alpha(0.9)),
                ),
        )
        .child(
            mono(
                format!("{texture_pct}%"),
                10.5,
                if texture_pct > 0 { 0xc9d6e8 } else { 0x86909e },
            )
            .w(28.),
        );

    let footer = footer
        .child(spacer())
        .child(texture_fader)
        .child(
            row()
                .key("home-backdrop-toggle")
                .role("button")
                .label(if live_backdrop {
                    "Switch atmosphere to static"
                } else {
                    "Preview atmosphere for three seconds"
                })
                .focusable(true)
                .center_y()
                .h(22.)
                .px(8.)
                .gap(5.)
                .radius(5.)
                .fill(Color::srgb_u8(24, 30, 42).alpha(0.85))
                .border(1., Color::srgb_u8(54, 66, 86).alpha(0.75))
                .hover(c(0x232b3a))
                .on_press(|s: &mut State, tx: &mut Tx| {
                    s.shell.home.calm_backdrop = !s.shell.home.calm_backdrop;
                    s.shell.home.preview_until = (!s.shell.home.calm_backdrop)
                        .then(|| std::time::Instant::now() + editor::scheduler::HOME_PREVIEW_DURATION);
                    tx.instant();
                })
                .child(
                    el().size(6., 6.)
                        .radius(3.)
                        .fill(c(if live_backdrop { 0x3ef2a8 } else { 0x6f7b8e })),
                )
                .child(mono(
                    if live_backdrop { "Shader · Live" } else { "Shader · Static" },
                    11.5,
                    if live_backdrop { 0xc9d6e8 } else { 0x86909e },
                )),
        )
        .child(mono("PNG · JPEG · WebP · TXT · ANSI · JSON", 11.5, 0x86909e));

    let mut backdrop = el()
        .key("home-backdrop")
        .absolute(0., 0.)
        .size(w, h)
        .fill(c(0x0b0e15));
    if !sleeping {
        backdrop = backdrop.shader(crate::shaders::home_backdrop_shader(
            accent_hex,
            live_backdrop,
            texture_intensity,
        ));
    }

    el().key("home-screen")
        .w_full()
        .h_full()
        .fill(c(0x0b0e15))
        .child(backdrop)
        .child(
            col()
                .w_full()
                .h_full()
                .child(top_bar)
                .child(main_stage)
                .child(recents)
                .children(bench_list)
                .child(footer),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Mods};

    #[test]
    fn opening_from_the_vault_does_not_hold_up_the_window() {
        use crate::vault::{VaultConfig, tests};
        let token = "test-vault-secret-token-0123456789abcdef";
        let base = std::env::temp_dir().join(format!("atomic-home-vault-{}", uuid::Uuid::new_v4()));
        let made = base.join("made");
        std::fs::create_dir_all(&made).unwrap();
        let scene = crate::scene::Scene::default();
        std::fs::write(made.join("atomic.json"), serde_json::to_vec(&scene).unwrap()).unwrap();
        std::fs::write(made.join("style.json"), serde_json::to_vec(&editorial_warm()).unwrap()).unwrap();
        let (url, _server) = tests::spawn_mock_vault(token);
        let cfg = |url: String| VaultConfig {
            url,
            token: token.into(),
            device_name: "Test".into(),
            library_dir: base.join("library"),
            auto_sync: true,
        };
        crate::vault::push_project(&cfg(url.clone()), &made, None).unwrap();
        let vp = crate::vault::fetch_index(&cfg(url.clone())).unwrap().remove(0);

        // The Vault answers only when told to. Waiting for it here would end in a time-out error.
        let (go, gate) = std::sync::mpsc::channel::<()>();
        let slow = tests::spawn_proxy(&url, move |_| {
            let _ = gate.recv();
        });
        let mut s = State::new(Document::new(&base.join("style.json"), editorial_warm()), true);
        s.shell.home.open = true;
        let mut tx = Tx::default();
        open_from_vault(&mut s, Some(cfg(slow.clone())), vp.clone(), false);
        assert!(s.status.contains("Downloading"));
        assert!(!poll_vault_open(&mut s, &mut tx) && s.shell.home.open);
        open_from_vault(&mut s, Some(cfg(slow)), vp, false);
        assert!(s.status.contains("Still downloading"));
        drop(go);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !poll_vault_open(&mut s, &mut tx) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!s.shell.home.open, "{}", s.status);
        assert_eq!(s.editor.file, base.join("library/made/atomic.json"));
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn decorative_motion_respects_focus_visibility_and_deadline() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        enter(&mut s, false);
        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        rt.window_focus(true);
        rt.window_focus(false);
        rt.frame(0.02);
        assert!(!effective_live_backdrop(&rt.state));
        rt.state.shell.prefs.keep_gpu_active_in_background = true;
        assert!(effective_live_backdrop(&rt.state));
        rt.state.shell.home.hidden = true;
        assert!(!effective_live_backdrop(&rt.state));
        rt.state.shell.home.hidden = false;
        rt.state.shell.prefs.reduce_motion = true;
        assert!(!effective_live_backdrop(&rt.state));
        rt.state.shell.prefs.reduce_motion = false;
        rt.state.shell.home.preview_until = Some(std::time::Instant::now());
        rt.frame(0.04);
        assert!(!effective_live_backdrop(&rt.state));
        assert!(rt.state.shell.home.preview_until.is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    fn key(rt: &mut rune::Runtime<State>, k: Key, mods: Mods) {
        rt.key(KeyEvent { key: k, mods });
        rt.frame(0.016);
    }

    #[test]
    fn a_damaged_last_project_opens_home_and_names_the_file() {
        let dir = std::env::temp_dir().join(format!("atomic-damaged-launch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let (style, art) = (dir.join("style.json"), dir.join("atomic.json"));
        let good = Document::new(&style, editorial_warm()).file_text();
        for (style_text, art_text, bad) in
            [("<<<<<<< HEAD", "{}", &style), ("{\"extends\":\"gone.json\"}", "{}", &style), (good.as_str(), "{\"nodes\":", &art)]
        {
            std::fs::write(&style, style_text).unwrap();
            std::fs::write(&art, art_text).unwrap();
            let mut s = navigation::resume(&style);
            crate::view::open_home_on_launch(&mut s);
            assert!(s.shell.home.open && s.shell.no_tabs && s.editor.file.as_os_str().is_empty());
            assert_eq!(&s.shell.home.failed.as_ref().unwrap().0, bad);
            let mut app = crate::native_app(s).into_saved_state_runtime((1100., 720.), Env::new(true, 1.));
            let rt = app.runtime_mut();
            rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
            rt.frame(0.);
            rt.frame(0.02);
            assert!(rt.find("home-failed-banner").is_some());
            assert_eq!(std::fs::read_to_string(&style).unwrap(), style_text);
            assert_eq!(std::fs::read_to_string(&art).unwrap(), art_text);
        }
        // A readable project still resumes.
        std::fs::remove_file(&art).unwrap();
        let s = navigation::resume(&style);
        assert!(s.shell.home.failed.is_none() && !s.shell.no_tabs);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn first_screen_navigates_recents_resumes_review_and_flags_missing_without_disk_scan() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        let missing = dir.join("Moved project/atomic.json");
        s.shell.prefs.recent = vec![s.editor.file.clone(), missing.clone()];
        preview(&mut s);
        assert!(s.shell.home.open);
        assert!(s.editor.pending.as_ref().is_some_and(|p| p.ready()));

        let mut app = crate::native_app(s).into_saved_state_runtime((1100., 720.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        rt.frame(0.02);

        assert!(rt.find("home-screen").is_some());
        assert!(rt.find("home-primary-action").is_some());
        assert!(rt.find("home-recent-0").is_some());
        assert!(rt.find("home-recent-1").is_some());

        // Arrow right previews the closed missing recent without touching disk.
        key(rt, Key::Right, Mods::NONE);
        assert_eq!(rt.state.shell.home.selected, 1);
        assert!(rt.state.shell.home.missing.is_none());

        // Pressing Enter on the missing closed recent offers Locate instead of crashing.
        key(rt, Key::Enter, Mods::NONE);
        assert!(rt.state.shell.home.open);
        assert_eq!(rt.state.shell.home.missing.as_ref(), Some(&missing));
        assert!(rt.find("home-locate").is_some());

        // Arrow left returns to the open project with unresolved decision, Enter resumes review.
        key(rt, Key::Left, Mods::NONE);
        assert_eq!(rt.state.shell.home.selected, 0);
        assert!(rt.state.shell.home.missing.is_none());
        key(rt, Key::Enter, Mods::NONE);
        assert!(!rt.state.shell.home.open);
        assert!(rt.state.editor.ask);

        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn first_screen_try_sample_opens_reference_bank_and_leaves_home() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        s.shell.home.open = true;
        let mut app = crate::native_app(s).into_saved_state_runtime((1100., 720.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.);
        rt.frame(0.02);

        let (x, y) = rt.find("home-try-sample").expect("missing home-try-sample");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        assert!(!rt.state.shell.home.open);
        assert!(rt.state.editor.page.bank.open);

        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn home_starter_gallery_opens_starter_even_when_zero_tabs_open() {
        let mut s = latency::identity();
        s.shell.no_tabs = true;
        s.shell.home.open = true;
        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        rt.frame(0.02);

        let (x, y) = rt
            .find("home-starter-brand-kit")
            .expect("missing home-starter-brand-kit");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);

        assert!(!rt.state.shell.no_tabs);
        assert!(!rt.state.shell.home.open);
        assert_eq!(navigation::tab_count(&rt.state), 1);
        assert!(rt.state.editor.scene.order.len() >= 6);
    }

    #[test]
    fn benchmark_projects_hide_from_recents_until_the_drawer_opens() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        let real = dir.join("Atomic Projects/MyApp/atomic.json");
        let legacy_bench = dir.join("design-bench-v2/hero/atomic.json");
        let legacy_agent = dir.join("runs-7/poster/atomic.json");
        let bench_only = dir.join("scratch/idea/atomic.json");
        s.shell.prefs.recent = vec![real.clone(), legacy_bench.clone()];
        s.shell.prefs.agent_recent = vec![
            crate::recent::AgentBuildEntry { path: legacy_agent.clone(), provider: "Claude".into(), ..Default::default() },
        ];
        s.shell.prefs.bench_recent = vec![
            crate::recent::AgentBuildEntry { path: bench_only.clone(), ..Default::default() },
        ];
        let paths = |s: &State| -> Vec<PathBuf> {
            entries(s)
                .into_iter()
                .filter_map(|e| match e {
                    Entry::ClosedRecent(p) => Some(p),
                    Entry::AgentRecent(a) => Some(a.path),
                    _ => None,
                })
                .collect()
        };
        for filter in 0..=2u8 {
            s.shell.home.recent_filter = filter;
            let shown = paths(&s);
            for hidden in [&legacy_bench, &legacy_agent, &bench_only] {
                assert!(!shown.contains(hidden), "filter {filter} shows {}", hidden.display());
            }
        }
        s.shell.home.recent_filter = 0;
        assert!(paths(&s).contains(&real));
        let drawer: Vec<PathBuf> = bench_entries(&s).into_iter().map(|e| e.path).collect();
        assert_eq!(drawer, vec![bench_only.clone(), legacy_agent.clone(), legacy_bench.clone()]);

        s.shell.home.open = true;
        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.);
        rt.frame(0.02);
        assert!(rt.find("home-bench-toggle").is_some(), "quiet footer button shows when N > 0");
        assert!(rt.find("home-bench-drawer").is_none(), "collapsed by default");
        assert!(rt.find("home-bench-0").is_none());
        let (x, y) = rt.find("home-bench-toggle").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.02);
        assert!(rt.state.shell.home.bench_open);
        assert!(rt.find("home-bench-drawer").is_some());
        assert!(rt.find("home-bench-2").is_some());
        assert!(rt.find("home-bench-3").is_none());
        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn home_project_snooze_and_settle_filter_and_resume() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        let active_proj = s.editor.file.clone();
        let beta = dir.join("Beta/atomic.json");
        let gamma = dir.join("Gamma/atomic.json");
        s.shell.prefs.recent = vec![active_proj.clone(), beta.clone(), gamma.clone()];
        s.shell.home.open = true;

        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.frame(0.);
        rt.frame(0.02);

        // Initially all 3 are visible in active feed and Snoozed & Settled pill is hidden.
        assert_eq!(entries(&rt.state).len(), 3);
        assert!(rt.find("home-filter-hidden").is_none());

        // Snooze index 1 (Beta) via inline Snooze 1d button.
        let (sx, sy) = rt
            .find("home-recent-snooze-1")
            .expect("missing inline Snooze 1d button");
        rt.pointer_down(sx, sy);
        rt.pointer_up(sx, sy);
        rt.frame(0.02);

        assert_eq!(entries(&rt.state).len(), 2);
        assert!(rt.find("home-filter-hidden").is_some(), "Snoozed & Settled pill shows when N > 0");

        // Settle index 1 (now Gamma) via inline Settle button.
        let (tx, ty) = rt
            .find("home-recent-settle-1")
            .expect("missing inline Settle button");
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(0.02);

        // Active feed now only contains active_proj; both Beta and Gamma are hidden.
        assert_eq!(entries(&rt.state).len(), 1);
        assert_eq!(hidden_entries(&rt.state, now_unix_secs()).len(), 2);

        // Switch to Snoozed & Settled filter.
        let (fx, fy) = rt
            .find("home-filter-hidden")
            .expect("missing Snoozed & Settled pill");
        rt.pointer_down(fx, fy);
        rt.pointer_up(fx, fy);
        rt.frame(0.02);
        assert_eq!(rt.state.shell.home.recent_filter, 3);
        assert_eq!(entries(&rt.state).len(), 2);
        assert!(rt.find("home-recent-resume-0").is_some());
        assert!(rt.find("home-recent-resume-1").is_some());

        // Resume first hidden project (Beta) -> returns to active feed.
        let (rx, ry) = rt
            .find("home-recent-resume-0")
            .expect("missing Resume button");
        rt.pointer_down(rx, ry);
        rt.pointer_up(rx, ry);
        rt.frame(0.02);
        assert_eq!(hidden_entries(&rt.state, now_unix_secs()).len(), 1);

        // Resume remaining hidden project (Gamma) -> automatically returns to Active filter and hides pill.
        let (rx2, ry2) = rt
            .find("home-recent-resume-0")
            .expect("missing second Resume button");
        rt.pointer_down(rx2, ry2);
        rt.pointer_up(rx2, ry2);
        rt.frame(0.02);
        assert_eq!(rt.state.shell.home.recent_filter, 0);
        assert_eq!(entries(&rt.state).len(), 3);
        assert!(rt.find("home-filter-hidden").is_none());

        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn home_search_filters_and_ranks_local_projects_without_disk_scan() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        let p_aurora = dir.join("Aurora Brand/atomic.json");
        let p_solaris = dir.join("Solaris Deck/atomic.json");
        s.shell.prefs.recent = vec![p_aurora.clone(), p_solaris.clone()];
        s.shell.prefs.recent_ids.insert(
            crate::recent::recent_id_key(&p_solaris),
            "abcdef1234567890abcdef1234567890".into(),
        );
        s.shell.home.open = true;

        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        rt.frame(0.02);

        assert!(rt.find("home-search-input").is_some());
        assert!(rt.find("home-search-clear").is_none());

        // Filter by exact projectId -> Solaris Deck ranks first and is the only match.
        rt.state.shell.home.search = rune::TextEdit::new("abcdef1234567890abcdef1234567890");
        let (all_x, all_y) = rt.find("home-filter-all").unwrap();
        rt.pointer_down(all_x, all_y);
        rt.pointer_up(all_x, all_y);
        rt.frame(0.02);
        let matches = ranked_entries(&rt.state);
        assert_eq!(matches.len(), 1);
        assert_eq!(matches[0].1.as_deref(), Some("Exact project ID"));
        assert!(rt.find("home-search-clear").is_some());

        // Non-matching query shows clean empty state.
        rt.state.shell.home.search = rune::TextEdit::new("NonexistentZebra");
        rt.pointer_down(all_x, all_y);
        rt.pointer_up(all_x, all_y);
        rt.frame(0.02);
        assert!(ranked_entries(&rt.state).is_empty());
        assert!(rt.find("home-search-empty").is_some());

        // Escape clears search first without closing Home.
        key(rt, Key::Escape, Mods::NONE);
        assert!(rt.state.shell.home.open);
        assert!(rt.state.shell.home.search.text.is_empty());

        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn home_texture_fader_updates_0_to_100_independently_of_shader_animation() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        s.shell.home.open = true;
        assert_eq!(s.shell.prefs.home_texture_pct(), 100);
        assert!(!s.shell.home.calm_backdrop);

        let mut app = crate::native_app(s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.));
        let rt = app.runtime_mut();
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        rt.frame(0.02);

        let (fx, fy) = rt.find("home-texture-fader").expect("missing home-texture-fader");
        let (tx, ty) = rt.find("home-backdrop-toggle").expect("missing home-backdrop-toggle");

        // Dragging fader far left sets texture to 0% without changing live/static animation state.
        rt.pointer_down(fx, fy);
        rt.pointer_move(fx - 40., fy);
        rt.pointer_up(fx - 40., fy);
        rt.frame(0.02);
        assert_eq!(rt.state.shell.prefs.home_texture_pct(), 0);
        assert!(!rt.state.shell.home.calm_backdrop, "texture fader must stay independent of live/static");

        // Toggling Shader Static does NOT reset texture intensity.
        rt.pointer_down(tx, ty);
        rt.pointer_up(tx, ty);
        rt.frame(0.02);
        assert!(rt.state.shell.home.calm_backdrop);
        assert_eq!(rt.state.shell.prefs.home_texture_pct(), 0);

        // Dragging fader far right restores 100% while keeping Static mode intact.
        rt.pointer_down(fx, fy);
        rt.pointer_move(fx + 40., fy);
        rt.pointer_up(fx + 40., fy);
        rt.frame(0.02);
        assert_eq!(rt.state.shell.prefs.home_texture_pct(), 100);
        assert!(rt.state.shell.home.calm_backdrop);

        // Verify keyboard support when home-texture-fader is focused (never cycles Home cards).
        let sel_before = rt.state.shell.home.selected;
        // Dragging focused the fader; Left decreases by 5%, Shift+Left decreases by 10%,
        // Alt+Right increases by 1%, '0' sets 0%, Backspace restores 100%, Escape blurs.
        key(rt, Key::Left, Mods::NONE);
        assert_eq!(rt.state.shell.prefs.home_texture_pct(), 95);
        assert_eq!(rt.state.shell.home.selected, sel_before);
        key(rt, Key::Left, Mods::SHIFT);
        assert_eq!(rt.state.shell.prefs.home_texture_pct(), 85);
        key(rt, Key::Right, Mods::ALT);
        assert_eq!(rt.state.shell.prefs.home_texture_pct(), 86);
        key(rt, Key::Text("0".into()), Mods::NONE);
        assert_eq!(rt.state.shell.prefs.home_texture_pct(), 0);
        key(rt, Key::Backspace, Mods::NONE);
        assert_eq!(rt.state.shell.prefs.home_texture_pct(), 100);
        key(rt, Key::Escape, Mods::NONE);
        assert!(rt.state.shell.home.open, "Escape on focused fader blurs without closing Home");

        // Verify shader builds cleanly across 0%, 50%, 100%, and invalid inputs.
        let _ = crate::shaders::home_backdrop_shader("#3ef2a8", true, 0.0);
        let _ = crate::shaders::home_backdrop_shader("#3ef2a8", false, 0.5);
        let _ = crate::shaders::home_backdrop_shader("#3ef2a8", true, 1.0);
        let _ = crate::shaders::home_backdrop_shader("#3ef2a8", false, f32::NAN);

        drop(app);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn home_entries_deduplicate_same_project_id_across_tabs_and_recents() {
        let mut s = latency::identity();
        let dir = s.editor.file.parent().unwrap().to_path_buf();
        let open_pid = s.editor.scene.project_id.clone();
        let alias_copy = dir.join("Alias Copy/atomic.json");
        let distinct = dir.join("Distinct Project/atomic.json");
        s.shell.prefs.recent = vec![alias_copy.clone(), distinct.clone()];
        s.shell.prefs.recent_ids.insert(
            crate::recent::recent_id_key(&alias_copy),
            open_pid.to_ascii_uppercase(),
        );
        s.shell.prefs.recent_ids.insert(
            crate::recent::recent_id_key(&distinct),
            "deadbeefdeadbeefdeadbeefdeadbeef".into(),
        );
        let list = entries(&s);
        // Active tab + distinct recent only; alias_copy with same projectId is deduplicated.
        assert_eq!(list.len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
