//! One live project per tab. Rune callbacks always belong to one tab instance.
//! A tab can outlive a modal, clipboard request, local export or remote transfer.
use super::workspace::Tab;
use super::*;
use crate::recent::{Preferences, same_file};
use crate::scene::{Id, Scene};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

mod display;
mod fuzzy;
mod picker;
mod threads;
pub(super) use display::{header, overlay, settings, tab_key};
pub(super) use picker::compose;
pub(super) use picker::{FORMATS, SPACES};
pub(super) use picker::{Menu, Popup, context, show};
pub(super) use threads::{Notebook, open_thread, rail as thread_rail, toggle as toggle_ask};

pub(super) fn fresh_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

#[derive(Default)]
pub(super) struct Shell {
    // The active project is the root State. No parked state owns other projects.
    parked: Vec<Box<State>>,
    pub(super) active: usize,
    /// True once all open project tabs have been closed; Home remains open until a project opens or the user quits.
    pub(super) no_tabs: bool,
    pub(super) prefs: Preferences,
    // Available on Rune's view context, but not its poll transaction.
    pub(super) os_reduce_motion: std::cell::Cell<bool>,
    pub(super) persist: bool,
    pub(super) popup: Option<Popup>,
    pub(super) settings: bool,
    pub(super) home: home::Home,
    pub(super) rail_hidden: bool,
    pub(super) focus_mode: bool,
    section: display::Section,
    settings_query: rune::TextEdit,
    pub(super) custom_browser_path: rune::TextEdit,
    pub(super) decision_secret_input: rune::TextEdit,
    /// Cached OS-keychain sealed status for `[byo, hosted]` decision slots.
    /// Refreshed only on Settings open, mode switch, save, or clear — never in `view()`.
    pub(super) decision_secret_sealed: [bool; 2],
    /// Optional tools set up on this computer. Refreshed at launch and when Settings opens.
    pub(super) setup: Setup,
    pub(super) palette: palette::PaletteState,
    pub(super) onboarding: onboarding::OnboardingState,
    pub(super) update: Option<crate::updater::UpdateStatus>,
    pub(super) update_stamp: (u64, u128),
    pub(super) update_dialog: bool,
    pub(super) update_postponed: bool,
    pub(super) update_job: Option<crate::updater::RemoteUpdateJob>,
    pub(super) update_check_job: Option<crate::updater::ReleaseCheckJob>,
    pub(super) update_countdown_until: Option<std::time::Instant>,
    pub(super) scheduler: editor::scheduler::FrameScheduler,
    pub(super) keeper: Option<std::rc::Rc<project::recover::Keeper>>,
    /// Unsaved work from a window that ended early, on offer until someone chooses.
    pub(super) left: Vec<project::recover::Left>,
}

impl Shell {
    pub(super) fn parked_mut(&mut self) -> impl Iterator<Item = &mut State> {
        self.parked.iter_mut().map(|tab| &mut **tab)
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct Setup {
    pub(super) slate: bool,
    pub(super) pairing: bool,
    pub(super) hosted: bool,
}

/// Slate controls show only where a Slate job can really run: here, or on the paired PC.
pub(super) fn has_slate(s: &State) -> bool {
    s.shell.setup.slate
        || s.editor.peer.as_ref().is_some_and(peer::Peer::is_client)
        || s.editor.slate_context.is_some()
}
pub(super) fn has_pairing(s: &State) -> bool {
    s.shell.setup.pairing || s.editor.peer.is_some()
}
pub(super) fn has_hosted_pass(s: &State) -> bool {
    s.shell.setup.hosted
        || s.shell.decision_secret_sealed[1]
        || s.shell.prefs.hosted_decision_endpoint.is_some()
        || s.shell.prefs.decision_mode == crate::recent::DecisionComputeMode::Hosted
}
fn refresh_setup(s: &mut State) {
    let pairing = peer::configured();
    s.shell.setup = Setup {
        // The runner is Windows only. A Mac prepares jobs for the PC it is paired with.
        slate: crate::slate::installed() || !cfg!(windows) && pairing,
        pairing,
        hosted: std::env::var_os("ATOMIC_HOSTED_DECISION_URL").is_some(),
    };
}

impl Shell {
    #[cfg(test)]
    pub(super) fn push_parked_for_test(&mut self, state: Box<State>) {
        self.parked.push(state);
    }

    #[cfg(test)]
    pub(super) fn parked_for_test(&self) -> &[Box<State>] {
        &self.parked
    }
}

#[derive(Default)]
pub(super) struct Page {
    pub(super) bank: bank::Bank,
    pub(super) previews: board::Previews,
    pub(super) book: Notebook,
    pub(super) pages: crate::pages::PageManifest,
    pub(super) pages_collapsed: bool,
    pub(super) new_page_open: bool,
    pub(super) new_page_name: rune::TextEdit,
    pub(super) new_page_kind: crate::pages::PageKind,
    pub(super) new_thread_title: rune::TextEdit,
    pub(super) comments: comments::Panel,
    pub(super) comment_origin: Option<String>,
    pub(super) threads: bool,
    pub(super) components_tab: bool,
    pub(super) palette_open: bool,
    pub(super) alignment_open: bool,
    pub(super) type_styles_open: bool,
    pub(super) type_styles_query: rune::TextEdit,
    pub(super) type_details_tab: Option<u8>,
    pub(super) surface_popover_tab: u8,
    /// Active Figma-style floating detail popover beside the right sidebar:
    /// 0 = None, 1 = Fill, 2 = Shader, 3 = Stroke, 4 = Effects.
    pub(super) inspector_popover: u8,
    /// Selected fill sublayer index targeted by the floating Fill popover.
    pub(super) active_fill_idx: Option<usize>,
    /// Mesh gradient control point picked in the Fill popover for recoloring.
    pub(super) active_mesh_point: Option<usize>,
    /// Baseline scene + starting value for drag-to-scrub numeric inspector fields (1 undo step on release).
    pub(super) scrub_drag: Option<(Scene, f64)>,
    pub(super) selection_color_swap: Option<String>,
    pub(super) color_group: String,
    pub(super) prototype_mode: bool,
    pub(super) proto_playing: Option<usize>,
    /// The copy taps change while playing. The open design stays the real one, so saves, edits and agent
    /// updates never see play state. Set exactly while `proto_playing` is.
    pub(super) proto_scene: Option<Scene>,
    /// The screen change being animated, and the screens a link can go back to.
    pub(super) proto_slide: Option<editor::ProtoSlide>,
    pub(super) proto_trail: Vec<Id>,
    pub(super) proto_vars: std::collections::BTreeMap<String, serde_json::Value>,
    /// Floating interactive prototype pop-up position in viewport coordinates `[x, y]`.
    pub(super) proto_pos: Option<[f32; 2]>,
    /// Drag start offset while moving the floating prototype pop-up.
    pub(super) proto_drag_origin: Option<[f32; 2]>,
    /// Export Clickable HTML button feedback state: 0=Idle, 1=Waiting, 2=Success, 3=Error.
    pub(super) proto_html_status: u8,
    pub(super) proto_html_path: Option<PathBuf>,
    /// Inline feedback pill inside the floating prototype preview `(message, is_error)`.
    pub(super) proto_notice: Option<(String, bool)>,
    /// Variables the last prototype interaction changed (highlighted in the Vars drawer).
    pub(super) proto_changed_vars: Vec<String>,
    /// Vars drawer open inside the floating prototype preview.
    pub(super) proto_vars_open: bool,
    /// Live stat stamps for reactive multi-page manifest & external provider activity polling.
    pub(super) pages_manifest_stamp: (u64, u128),
    pub(super) activity_stamp: (u64, u128),
    pub(super) page_activity: std::collections::HashMap<String, crate::recent::ProjectActivity>,
    pub(super) latest_activity: Option<crate::recent::ProjectActivity>,
    pub(super) nudges: bool,
    pub(super) shader_open: bool,
    pub(super) contrast: bool,
    pub(super) delivery_options: bool,
    pub(super) format: String,
    pub(super) ffmpeg: editor::FfmpegCheck,
    pub(super) receipt: Option<(PathBuf, Option<String>)>,
    index: std::cell::RefCell<picker::WarmIndex>,
    recent: Vec<picker::Action>,
}

pub(super) fn title(path: &Path) -> String {
    crate::pages::project_root_for(path)
        .as_deref()
        .or_else(|| path.parent())
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Untitled".into())
}

pub(crate) fn initialize(s: &mut State) {
    let _ = chrome::load_user_theme();
    refresh_setup(s);
    match Preferences::load() {
        Ok(prefs) => {
            if let crate::recent::PreviewBrowser::Custom { path } = &prefs.preview_browser {
                s.shell.custom_browser_path = rune::TextEdit::new(&path.display().to_string());
            }
            s.shell.prefs = prefs;
            s.shell.persist = true;
            remember_project(s);
            s.shell.update_stamp = crate::updater::status_mtime_key();
            s.shell.update = crate::updater::load_status();
            if !s.shell.prefs.onboarding_done {
                onboarding::start(s);
            }
            if let Ok(dir) = crate::recent::app_data_dir() {
                project::recover::start(s, dir.join("recovery"));
            }
        }
        Err(err) => {
            s.tone = Tone::Bad;
            s.status = format!("Could not open local settings · {err}");
        }
    }
}

/// Activates Gaming / Sleep Mode: releases GPU renderer & image caches, pauses Home shaders
/// and background polling, and persists `prefs.gaming_sleep_mode = true`.
pub fn enter_gaming_sleep(s: &mut State) {
    s.shell.prefs.gaming_sleep_mode = true;
    crate::gpu::release_cached_studio();
    crate::image_asset::clear_cache();
    s.shell.home.thumbs.clear();
    write_prefs(s);
    s.status = "Gaming / Sleep Mode active · GPU released & shaders paused".into();
    s.tone = Tone::Quiet;
}

/// Wakes Atomic from Gaming / Sleep Mode and persists `prefs.gaming_sleep_mode = false`.
pub fn wake_from_gaming_sleep(s: &mut State) {
    s.shell.prefs.gaming_sleep_mode = false;
    write_prefs(s);
    s.status = "Atomic awake · GPU & shaders resumed".into();
    s.tone = Tone::Good;
}

/// Immediately drops cached GPU renderer and decoded image caches without entering Sleep Mode.
pub fn release_gpu_memory_now(s: &mut State) {
    crate::gpu::release_cached_studio();
    crate::image_asset::clear_cache();
    s.shell.home.thumbs.clear();
    s.status = "Released GPU renderer & image cache".into();
    s.tone = Tone::Good;
}

pub(super) fn devices(s:&mut State,tx:&mut Tx){display::section(s,display::Section::Devices,tx);}

pub(super) fn refresh_decision_secrets(s: &mut State) {
    s.shell.decision_secret_sealed = [
        crate::decision::has_sealed_secret(crate::decision::SLOT_DECISION_BYO),
        crate::decision::has_sealed_secret(crate::decision::SLOT_DECISION_HOSTED),
    ];
}

pub(super) fn open_settings_section(
    s: &mut State,
    cat: palette::SettingsCategory,
    tx: &mut Tx,
) {
    use display::Section;
    let target = match cat {
        palette::SettingsCategory::General | palette::SettingsCategory::Appearance | palette::SettingsCategory::Canvas => Section::Canvas,
        palette::SettingsCategory::Export => Section::ExportPreview,
        palette::SettingsCategory::Agents => Section::Devices,
        palette::SettingsCategory::Libraries => Section::Projects,
        palette::SettingsCategory::Shortcuts => Section::Keys,
    };
    display::section(s, target, tx);
}

pub(super) fn capture(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    let ch = editor::controls::shortcut_char(&k.key);
    let cmd = k.mods.cmd || matches!(k.key, Key::Command(_));
    let key_str = ch.map(|c| c.to_string()).unwrap_or_default();
    let matched = if key_str.is_empty() {
        None
    } else {
        keymap::match_shortcut(cmd, k.mods.shift, k.mods.alt, &key_str)
    };

    if s.shell.onboarding.open {
        match &k.key {
            Key::Escape => {
                if !tx.key_repeat() {
                    onboarding::skip(s);
                    tx.instant();
                }
                return Some(true);
            }
            Key::Enter => {
                if !tx.key_repeat() {
                    onboarding::next_step(s);
                    tx.instant();
                }
                return Some(true);
            }
            _ => return Some(true),
        }
    }

    if s.shell.palette.open {
        if matched == Some(keymap::Action::CommandPalette) {
            if !tx.key_repeat() {
                s.shell.palette.close();
                tx.instant();
            }
            return Some(true);
        }
        match &k.key {
            Key::Escape => {
                s.shell.palette.handle_key(palette::PaletteKey::Escape);
                tx.instant();
                return Some(true);
            }
            Key::Up => {
                s.shell.palette.handle_key(palette::PaletteKey::Up);
                tx.instant();
                return Some(true);
            }
            Key::Down => {
                s.shell.palette.handle_key(palette::PaletteKey::Down);
                tx.instant();
                return Some(true);
            }
            Key::Enter => {
                if !tx.key_repeat()
                    && let palette::PaletteOutcome::Execute(item) =
                        s.shell.palette.handle_key(palette::PaletteKey::Enter)
                {
                    palette::execute(s, item.id, tx);
                }
                return Some(true);
            }
            Key::Backspace => {
                let mut q = s.shell.palette.query.clone();
                q.pop();
                s.shell.palette.set_query(q);
                tx.instant();
                return Some(true);
            }
            Key::Text(t) if !cmd && !k.mods.ctrl && !k.mods.alt => {
                let mut q = s.shell.palette.query.clone();
                q.push_str(t);
                s.shell.palette.set_query(q);
                tx.instant();
                return Some(true);
            }
            _ => return Some(true),
        }
    }

    if !tx.text_focused()
        && !cmd
        && !k.mods.ctrl
        && !k.mods.alt
        && !k.mods.shift
        && ch == Some('/')
        && s.shell.popup.is_none()
        && !s.shell.settings
        && !s.editor.help_open()
    {
        if !tx.key_repeat() {
            s.shell.palette.open(has_slate(s));
            tx.instant();
        }
        return Some(true);
    }

    if let Some(action) = matched {
        match action {
            keymap::Action::CommandPalette if s.shell.no_tabs => {
                if !tx.key_repeat() {
                    s.shell.palette.open(has_slate(s));
                    tx.instant();
                }
                return Some(true);
            }
            keymap::Action::Keymap if s.shell.popup.is_none() => {
                if !tx.key_repeat() {
                    s.editor.set_help(!s.editor.help_open());
                    tx.instant();
                }
                return Some(true);
            }
            keymap::Action::Settings if s.shell.popup.is_none() => {
                if !tx.key_repeat() {
                    display::section(s, display::Section::Canvas, tx);
                    tx.instant();
                }
                return Some(true);
            }
            _ => {}
        }
    }

    picker::capture(s, k, tx)
}

/// Writes the bundled MCP manual to the app data folder and opens it in the default browser.
pub(super) fn open_mcp_manual(s: &mut State) {
    let opened = crate::recent::materialize_mcp_manual()
        .and_then(|path| crate::headless::open_path(&path).map_err(|err| err.to_string()));
    match opened {
        Ok(()) => editor::report(s, Ok("Opened MCP manual".into())),
        Err(err) => editor::report(s, Err(format!("Could not open MCP manual · {err}"))),
    }
}

pub(super) fn write_prefs(s: &mut State) {
    if s.shell.persist
        && let Err(err) = s.shell.prefs.save()
    {
        s.status = format!("Settings only changed for this window · {err}");
        s.tone = Tone::Bad;
    }
}

pub(super) fn remember_project(s: &mut State) {
    if !s.shell.persist || s.editor.file.as_os_str().is_empty() {
        return;
    }
    let root_atomic = crate::pages::project_root_for(&s.editor.file)
        .map(|r| r.join("atomic.json"))
        .unwrap_or_else(|| s.editor.file.clone());
    let Ok(file) = std::path::absolute(&root_atomic) else {
        return;
    };
    if crate::recent::is_temp_path(&file) {
        return;
    }
    let prev = s.shell.prefs.clone();
    s.shell.prefs.touch(&file);
    let pid = s.editor.scene.project_id.trim();
    if !pid.is_empty() {
        s.shell
            .prefs
            .recent_ids
            .insert(crate::recent::recent_id_key(&file), pid.to_owned());
    }
    if prev != s.shell.prefs {
        write_prefs(s)
    }
}

pub(super) fn other_peer(s: &State) -> bool {
    s.shell.parked.iter().any(|p| p.editor.peer.is_some())
}

fn project_at(s: &State, index: usize) -> &State {
    if index == s.shell.active {
        s
    } else {
        &s.shell.parked[index - usize::from(index > s.shell.active)]
    }
}
pub(super) fn tab_count(s: &State) -> usize {
    if s.shell.no_tabs {
        0
    } else {
        s.shell.parked.len() + 1
    }
}
pub(super) fn tabs(s: &State) -> impl Iterator<Item = (usize, &State)> {
    (0..tab_count(s)).map(|i| (i, project_at(s, i)))
}
pub(super) fn folder_open(s: &State, file: &Path) -> bool {
    tabs(s).any(|(_, p)| same_file(file, &p.editor.file))
}
fn dismiss(s: &mut State, tx: &mut Tx) {
    s.shell.popup = None;
    tx.blur();
    tx.instant();
}
fn movable(s: &mut State) -> bool {
    if s.editor.interacting() {
        s.status = "Finish the current drag before switching tabs".into();
        s.tone = Tone::Bad;
        return false;
    }
    true
}
pub(super) fn activate(s: &mut State, i: usize) -> bool {
    if s.shell.no_tabs || i > s.shell.parked.len() || !movable(s) {
        return false;
    }
    s.shell.popup = None;
    s.shell.settings = false;
    s.shell.home.open = false;
    if i == s.shell.active {
        return true;
    }
    let old_tab_id = s.tab_id;
    s.editor.park();
    s.editor.cancel_camera_glide();
    s.editor.live_motion.reset();
    s.editor.external_cursors.clear();
    if let Some(seq) = &mut s.editor.sequence {
        seq.pause();
    }
    let mut shell = std::mem::take(&mut s.shell);
    shell
        .scheduler
        .cancel_owner_animations(editor::scheduler::Owner::Tab(old_tab_id));
    let at = shell.active;
    let mut next = shell.parked.remove(i - usize::from(i > at));
    std::mem::swap(s, &mut *next);
    shell.parked.insert(at - usize::from(at > i), next);
    shell.active = i;
    s.shell = shell;
    // Switching a warm project must never stat its folder or flush preferences.
    // Recents track successful opens and saves, including the first save of a new tab.
    true
}

fn cycle(s: &mut State, back: bool, tx: &mut Tx) {
    let n = tab_count(s);
    if n <= 1 {
        return;
    }
    let i = (s.shell.active + if back { n - 1 } else { 1 }) % n;
    dismiss(s, tx);
    activate(s, i);
}

pub(super) fn open_state(s: &mut State, mut next: Box<State>) {
    if s.shell.no_tabs {
        let mut shell = std::mem::take(&mut s.shell);
        shell.no_tabs = false;
        shell.active = 0;
        shell.home.open = false;
        shell.home.missing = None;
        shell.home.failed = None;
        shell.settings = false;
        shell.popup = None;
        next.shell = shell;
        *s = *next;
    } else {
        s.shell.parked.push(next);
        activate(s, s.shell.parked.len());
    }
}

pub(super) fn open_starter(s: &mut State, id: crate::starters::StarterId) {
    let (scene, pack, slug) = crate::starters::build(id);
    let doc = Document::new(Path::new(""), pack);
    let mut next = Box::new(State::new(doc, false));
    next.editor.styles = false;
    next.editor.file = PathBuf::from(slug).join("atomic.json");
    next.editor.scene = scene;
    next.editor.sel = None;
    next.editor.changed = true;
    next.editor.reset();
    next.status = format!("Starter ready ({slug}) · Save to pick a project folder");
    next.tone = Tone::Good;
    open_state(s, next);
}

/// The project Atomic picks by itself at launch. If it can't be read, Atomic still opens, on Home
/// with nothing open, and the files stay as they are.
pub(crate) fn resume(style: &Path) -> State {
    let file = style.with_file_name("atomic.json");
    let opened = (|| {
        let saved = style.exists();
        let doc = if saved {
            Document::open(style).map_err(|e| (style, e.to_string()))?
        } else {
            Document::new(style, editorial_warm())
        };
        let mut s = State::new(doc, saved);
        editor::open(&mut s, file.clone()).map_err(|e| (file.as_path(), e))?;
        Ok(s)
    })();
    opened.unwrap_or_else(|(path, err): (&Path, String)| {
        let mut s = State::new(Document::new(Path::new(""), editorial_warm()), false);
        s.editor.styles = false;
        s.shell.no_tabs = true;
        s.shell.home.failed = Some((path.to_path_buf(), err));
        s
    })
}

pub(super) fn open_path(s: &mut State, file: PathBuf, new: bool) -> Result<(), String> {
    if !movable(s) {
        return Err(s.status.clone());
    }
    if file.file_name().is_none_or(|n| n != "atomic.json") {
        return Err("Choose an Atomic project folder".into());
    }
    let existing = tabs(s)
        .find(|(_, p)| same_file(&p.editor.file, &file))
        .map(|(i, _)| i);
    if let Some(i) = existing {
        if new {
            return Err("This folder is already open. Choose a new folder.".into());
        }
        activate(s, i);
        return Ok(());
    }
    let style = file.with_file_name("style.json");
    if new
        && (file.try_exists().map_err(|e| e.to_string())?
            || style.try_exists().map_err(|e| e.to_string())?
            || file.with_file_name(".atomic-history").exists()
            || file.with_file_name(".atomic-session").exists())
    {
        return Err("Use an empty folder for a new project".into());
    }
    if !new && !file.is_file() {
        return Err("Project missing · Choose a folder containing atomic.json".into());
    }
    let saved = style.try_exists().map_err(|err| err.to_string())?;
    let doc = if saved {
        Document::open(&style).map_err(|e| e.to_string())?
    } else {
        Document::new(&style, editorial_warm())
    };
    let mut next = Box::new(State::new(doc, saved));
    if !new {
        next.vault_pull = crate::vault::pull_newer_async(&file);
    }
    editor::open(&mut next, file)?;
    if new {
        next.editor.scene = Scene::default();
        next.editor.sel = None;
        next.editor.changed = true;
        next.editor.reset();
        next.status = "New project · Choose a tool to start drawing".into()
    }
    open_state(s, next);
    if !new {
        remember_project(s);
    }
    Ok(())
}

fn close_active(s: &mut State, tx: &mut Tx) {
    if s.shell.no_tabs {
        s.shell.home.open = true;
        return;
    }
    if !movable(s) || editor::confirm_close(s) != rune::CloseResponse::Close {
        crate::headless::close_after_answer(close_active);
        return;
    }
    project::recover::closed(s);
    let closed_tab_id = s.tab_id;
    if s.shell.parked.is_empty() {
        let mut shell = std::mem::take(&mut s.shell);
        shell
            .scheduler
            .cancel_owner(editor::scheduler::Owner::Tab(closed_tab_id));
        let doc = Document::new(Path::new(""), editorial_warm());
        *s = State::new(doc, false);
        s.editor.styles = false;
        s.editor.file = PathBuf::new();
        s.editor.scene = Scene::default();
        s.editor.changed = false;
        shell.active = 0;
        shell.no_tabs = true;
        s.shell = shell;
        home::enter(s, true);
        dismiss(s, tx);
        return;
    }
    let mut shell = std::mem::take(&mut s.shell);
    shell
        .scheduler
        .cancel_owner(editor::scheduler::Owner::Tab(closed_tab_id));
    let i = shell.active.min(shell.parked.len() - 1);
    *s = *shell.parked.remove(i);
    shell.active = i;
    shell.settings = false;
    s.shell = shell;
    dismiss(s, tx);
}

pub(super) fn close_all(s: &mut State) -> rune::CloseResponse {
    use rune::CloseResponse::{Close, Defer};
    crate::pages::finish_remembering();
    if s.shell.no_tabs {
        return Close;
    }
    let again: fn(&mut State, &mut Tx) = |s, tx| {
        if close_all(s) == Close {
            tx.close_window();
        }
    };
    if editor::confirm_close(s) == Defer {
        crate::headless::close_after_answer(again);
        return Defer;
    }
    for i in 0..s.shell.parked.len() {
        if editor::confirm_close(&mut s.shell.parked[i]) == Defer {
            crate::headless::close_after_answer(again);
            activate(s, i + usize::from(i >= s.shell.active));
            return Defer;
        }
    }
    // Detached requests are owned by their project inbox until explicit resolution.
    project::recover::all_closed(s);
    Close
}

/// Saves every tab with unsaved work before a restart. Stops on the first tab that is busy or
/// could not be saved, brings it to the front with its own message, and returns false.
pub(super) fn save_all(s: &mut State) -> bool {
    crate::pages::finish_remembering();
    if s.shell.no_tabs {
        return true;
    }
    for i in 0..tab_count(s) {
        let tab = if i == s.shell.active {
            &mut *s
        } else {
            let at = i - usize::from(i > s.shell.active);
            &mut *s.shell.parked[at]
        };
        if !editor::save_before_restart(tab) {
            activate(s, i);
            return false;
        }
    }
    true
}

pub(crate) fn focus(s: &mut State, focused: bool, tx: &mut Tx) {
    s.shell.home.blurred = !focused;
    if !focused && !s.shell.prefs.keep_gpu_active_in_background {
        s.shell.scheduler.cancel(
            editor::scheduler::Owner::Home,
            editor::scheduler::Region::HomeBackdrop,
            editor::scheduler::WakeReason::Decorative,
        );
    }
    tx.instant();
}

pub(crate) fn visibility(s: &mut State, visible: bool, tx: &mut Tx) {
    s.shell.home.hidden = !visible;
    if !visible {
        s.shell.scheduler.cancel(
            editor::scheduler::Owner::Home,
            editor::scheduler::Region::HomeBackdrop,
            editor::scheduler::WakeReason::Decorative,
        );
    }
    tx.instant();
}

pub(super) fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    let answered = crate::headless::finish_dialog(s);
    if answered {
        crate::headless::finish_close(s, tx);
    }
    if crate::headless::take_dialog_failure() {
        editor::report(s, Err(crate::headless::NO_FILE_WINDOW.into()));
    }
    if crate::headless::dialog_open() {
        tx.wake_after(std::time::Duration::from_millis(50));
    }
    let answered = project::recover::poll(s, t, tx) | answered;
    if s.shell.prefs.gaming_sleep_mode {
        s.shell.scheduler.clear_for_sleep();
        return answered;
    }
    let now = std::time::Instant::now();
    let vis = editor::scheduler::Visibility::from_state(s);
    let mut sched = std::mem::take(&mut s.shell.scheduler);
    sched.begin_tick(t, now, vis);

    s.editor.page.comments.parked = false;
    if s.shell.no_tabs {
        if project::poll_external_sync(s, t, tx, false, vis, &mut sched) {
            sched.mark_dirty(
                editor::scheduler::Owner::Shell,
                editor::scheduler::Region::Chrome,
                editor::scheduler::WakeReason::ExternalPoll,
                vis,
            );
        }
    } else {
        editor::poll_active(s, t, tx, vis, &mut sched);
    }

    home::settle_scheduled(s, t, now, vis, &mut sched);

    let active_owner = editor::scheduler::Owner::Tab(s.tab_id);
    if !s.shell.no_tabs && vis.is_visible(active_owner, editor::scheduler::Region::Canvas) {
        if project::poll_presence(s, t, tx) {
            sched.mark_dirty(
                active_owner,
                editor::scheduler::Region::Canvas,
                editor::scheduler::WakeReason::ActiveAnimation,
                vis,
            );
        }
    }

    if home::poll_vault_open(s, tx) {
        sched.mark_dirty(
            editor::scheduler::Owner::Shell,
            editor::scheduler::Region::Chrome,
            editor::scheduler::WakeReason::BackgroundJob,
            vis,
        );
    }
    if let Some(note) = crate::vault::take_note_for(&s.editor.file) {
        s.status = note;
        s.tone = Tone::Bad;
        sched.mark_dirty(
            editor::scheduler::Owner::Shell,
            editor::scheduler::Region::Chrome,
            editor::scheduler::WakeReason::BackgroundJob,
            vis,
        );
    }
    let pulled = s.vault_pull.as_ref().map(std::sync::mpsc::Receiver::try_recv);
    if let Some(Ok(note)) = &pulled {
        editor::report(s, Ok(note.clone()));
    }
    if pulled.is_some_and(|got| got != Err(std::sync::mpsc::TryRecvError::Empty)) {
        s.vault_pull = None;
        sched.mark_dirty(
            editor::scheduler::Owner::Shell,
            editor::scheduler::Region::Chrome,
            editor::scheduler::WakeReason::BackgroundJob,
            vis,
        );
    }
    if editor::poll_image_take(s) {
        sched.mark_dirty(
            active_owner,
            editor::scheduler::Region::Canvas,
            editor::scheduler::WakeReason::BackgroundJob,
            vis,
        );
    }
    if picker::poll(s, tx) {
        sched.mark_dirty(
            editor::scheduler::Owner::Shell,
            editor::scheduler::Region::Chrome,
            editor::scheduler::WakeReason::BackgroundJob,
            vis,
        );
    }

    for p in &mut s.shell.parked {
        p.editor.page.comments.parked = true;
        editor::poll_parked(p, t, tx, vis, &mut sched);
    }

    let dirty = sched.finish_tick(t, now, tx);
    s.shell.scheduler = sched;
    dirty || answered
}

pub(super) fn preview(s: &mut State, name: &str) {
    match name {
        "threads" => s.editor.page.threads = true,
        "settings" => s.shell.settings = true,
        name if name.starts_with("settings-") => {
            use display::Section::*;
            s.shell.settings = true;
            s.shell.section = match &name[9..] {
                "projects"=>Projects, "export"=>ExportPreview, "keys"=>Keys,
                "devices"=>Devices, "help"=>Help, _=>Canvas,
            };
        }
        "comments"=>s.editor.page.comments.open=true,
        "bank" | "intake"=>bank::preview(s,name=="intake"),
        "home" => home::preview(s),
        "onboarding" => onboarding::start(s),
        "review"=>agent::proof(s),
        "chat"|"act"=>picker::present(s,name=="act"),
        "search" => s.shell.popup = Some(Popup::new(Menu::All)),
        "projects" => s.shell.popup = Some(Popup::new(Menu::Projects)),
        "shapes" => s.shell.popup = Some(Popup::new(Menu::Shapes)),
        "workspaces" => s.shell.popup = Some(Popup::new(Menu::Spaces)),
        "context" => s.shell.popup = Some(Popup::new(Menu::Context([477., 172.]))),
        _ => {}
    }
}
#[cfg(test)]
mod tests;

#[cfg(test)]
mod gaming_sleep_tests {
    use super::*;

    #[test]
    fn gaming_sleep_mode_clears_caches_suppresses_shader_and_persists_prefs() {
        let dir = std::env::temp_dir().join(format!(
            "atomic-gaming-sleep-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut s = State::new(
            Document::new(&dir.join("style.json"), editorial_warm()),
            false,
        );
        s.shell.home.thumbs.insert("demo-project".into(), None);
        assert!(home::effective_live_backdrop(&s));
        assert!(!s.shell.prefs.gaming_sleep_mode);

        enter_gaming_sleep(&mut s);
        assert!(s.shell.prefs.gaming_sleep_mode);
        assert!(
            s.shell.home.thumbs.is_empty(),
            "entering gaming sleep clears cached home thumbnails"
        );
        assert!(
            !home::effective_live_backdrop(&s),
            "gaming sleep must suppress Home live backdrop shader"
        );

        // Verify Preferences persistence round-trip for gaming_sleep_mode & keep_gpu_active_in_background.
        s.shell.prefs.keep_gpu_active_in_background = true;
        let json = serde_json::to_string(&s.shell.prefs).expect("serialize prefs");
        let loaded: Preferences = serde_json::from_str(&json).expect("deserialize prefs");
        assert!(loaded.gaming_sleep_mode);
        assert!(loaded.keep_gpu_active_in_background);

        wake_from_gaming_sleep(&mut s);
        assert!(!s.shell.prefs.gaming_sleep_mode);
        assert!(home::effective_live_backdrop(&s));

        let json_awake = serde_json::to_string(&s.shell.prefs).expect("serialize woken prefs");
        let loaded_awake: Preferences =
            serde_json::from_str(&json_awake).expect("deserialize woken prefs");
        assert!(!loaded_awake.gaming_sleep_mode);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
