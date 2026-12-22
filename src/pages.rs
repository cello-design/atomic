//! Project-scoped Pages: split related brand deliverables (Logo Redesign, Brand Style Guide,
//! Launch Deck, Motion) inside one project folder while sharing a single live `style.json`,
//! `components/`, `flow.json`, `assets/`, and project `Threads`.
//!
//! Backwards compatibility:
//! - Page 0 (`id = "main"`) ALWAYS points to `atomic.json`.
//! - Extra pages live as plain JSON scenes under `<project_dir>/pages/<slug>.json`.
//! - `pages.json` is written atomically only when a project has >1 page or custom page metadata;
//!   single-page projects work identically without requiring `pages.json`.

use crate::pack::{SaveLock, atomic_write};
use crate::scene::{Node, Scene};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Component, Path, PathBuf};

pub(crate) const MANIFEST_FILE: &str = "pages.json";
const MAX_PAGES: usize = 48;
const MAX_MANIFEST_BYTES: u64 = 128 * 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PageKind {
    #[default]
    Canvas,
    Board,
    Deck,
    BrandGuide,
    Motion,
}

impl PageKind {
    pub const ALL: [Self; 5] = [
        Self::Canvas,
        Self::Board,
        Self::Deck,
        Self::BrandGuide,
        Self::Motion,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Canvas => "Canvas",
            Self::Board => "Board",
            Self::Deck => "Deck",
            Self::BrandGuide => "Guide",
            Self::Motion => "Motion",
        }
    }

    pub fn badge(self) -> Option<&'static str> {
        match self {
            Self::Canvas => None,
            Self::Board => Some("Board"),
            Self::Deck => Some("Deck"),
            Self::BrandGuide => Some("Guide"),
            Self::Motion => Some("Motion"),
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "board" | "moodboard" | "whiteboard" | "references" | "figjam" => Self::Board,
            "deck" | "slides" | "presentation" => Self::Deck,
            "guide" | "brand-guide" | "brand_guide" | "brandguide" | "style-guide" => {
                Self::BrandGuide
            }
            "motion" | "slate" | "video" | "animation" => Self::Motion,
            _ => Self::Canvas,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageMeta {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: PageKind,
    /// Relative path inside the project folder: `"atomic.json"` or `"pages/<slug>.json"`.
    pub file: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// Returns the effective collapsible group name for a page: explicit `group` when non-empty,
/// otherwise a deterministic bucket (`"Brand & System"`, `"Explorations"`, or `"Screens"`).
pub(crate) fn effective_page_group(entry: &PageMeta) -> &str {
    if let Some(g) = entry.group.as_deref().map(str::trim).filter(|g| !g.is_empty()) {
        return g;
    }
    let id_lc = entry.id.to_ascii_lowercase();
    let name_lc = entry.name.to_ascii_lowercase();
    if entry.kind == PageKind::BrandGuide
        || ["brand", "guide", "style", "tokens", "system"]
            .iter()
            .any(|kw| id_lc.contains(kw) || name_lc.contains(kw))
    {
        return "Brand & System";
    }
    let is_kebab_workspace = entry.id == entry.name
        && entry.name.contains('-')
        && !entry.name.chars().any(|c| c.is_ascii_uppercase());
    if is_kebab_workspace
        || ["explor", "concept", "draft", "scratch"]
            .iter()
            .any(|kw| id_lc.contains(kw) || name_lc.contains(kw))
    {
        return "Explorations";
    }
    "Screens"
}

/// Sets (or clears when `None` or blank) a page's explicit group in `pages.json`.
pub(crate) fn set_page_group(
    root: &Path,
    page_ref: &str,
    group: Option<String>,
) -> Result<PageManifest, String> {
    let normalized = group
        .map(|g| g.trim().to_owned())
        .filter(|g| !g.is_empty());
    update_manifest(root, |manifest| {
        page_slot(manifest, page_ref)?.group = normalized;
        Ok(manifest.clone())
    })
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PageManifest {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_main_id")]
    pub active: String,
    pub pages: Vec<PageMeta>,
}

fn default_version() -> u32 {
    1
}

fn default_main_id() -> String {
    "main".to_owned()
}

impl Default for PageManifest {
    fn default() -> Self {
        Self {
            version: 1,
            active: "main".to_owned(),
            pages: vec![PageMeta {
                id: "main".to_owned(),
                name: "Canvas".to_owned(),
                kind: PageKind::Canvas,
                file: "atomic.json".to_owned(),
                group: None,
            }],
        }
    }
}

impl PageManifest {
    pub fn find(&self, id_or_name: &str) -> Option<&PageMeta> {
        let needle = id_or_name.trim();
        self.pages
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(needle) || p.name.eq_ignore_ascii_case(needle))
    }

    pub fn find_by_file(&self, project_dir: &Path, file: &Path) -> Option<&PageMeta> {
        let rel = file.strip_prefix(project_dir).ok()?;
        let rel_str = rel.to_string_lossy().replace('\\', "/");
        self.pages.iter().find(|p| p.file == rel_str)
    }

    pub fn active_meta(&self) -> &PageMeta {
        self.pages
            .iter()
            .find(|p| p.id == self.active)
            .unwrap_or(&self.pages[0])
    }

    pub fn page_path(&self, project_dir: &Path, id: &str) -> Option<PathBuf> {
        let meta = self.find(id)?;
        validate_page_file(&meta.file).ok()?;
        let path = project_dir.join(&meta.file);
        reject_links_inside(project_dir, &path).ok()?;
        Some(path)
    }
}

/// Errors when anything between `project_dir` and `path` is a link, so a page file can't lead out
/// of the project. The project folder itself may be reached through a link.
pub(crate) fn reject_links_inside(project_dir: &Path, path: &Path) -> Result<(), String> {
    let rel = path.strip_prefix(project_dir).map_err(|e| e.to_string())?;
    let mut cur = project_dir.to_path_buf();
    for comp in rel.components() {
        cur.push(comp);
        if fs::symlink_metadata(&cur).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err(format!("{} is a link. Replace it with a real folder or file", cur.display()));
        }
    }
    Ok(())
}

/// Validates that a page file path is strictly `"atomic.json"` or `"pages/<safe>.json"` with no traversal.
pub fn validate_page_file(rel: &str) -> Result<(), String> {
    if rel == "atomic.json" {
        return Ok(());
    }
    let Some(rest) = rel.strip_prefix("pages/") else {
        return Err(format!(
            "Page file must be 'atomic.json' or under 'pages/': {rel}"
        ));
    };
    if rest.is_empty()
        || !rest.ends_with(".json")
        || rest.contains('/')
        || rest.contains('\\')
        || rest.contains("..")
    {
        return Err(format!("Invalid page file path: {rel}"));
    }
    let p = Path::new(rel);
    for c in p.components() {
        if !matches!(c, Component::Normal(_)) {
            return Err(format!("Invalid page path component: {rel}"));
        }
    }
    Ok(())
}

pub(crate) fn is_windows_reserved_stem(stem: &str) -> bool {
    matches!(
        stem,
        "con"
            | "prn"
            | "aux"
            | "nul"
            | "com1"
            | "com2"
            | "com3"
            | "com4"
            | "com5"
            | "com6"
            | "com7"
            | "com8"
            | "com9"
            | "lpt1"
            | "lpt2"
            | "lpt3"
            | "lpt4"
            | "lpt5"
            | "lpt6"
            | "lpt7"
            | "lpt8"
            | "lpt9"
    )
}

/// Converts an arbitrary page title into a clean, filesystem-safe ASCII slug.
pub fn slugify(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_dash = false;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 48 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_owned();
    if trimmed.is_empty() {
        "page".to_owned()
    } else if is_windows_reserved_stem(&trimmed) {
        format!("page-{trimmed}")
    } else {
        trimmed
    }
}

/// Resolves the root project directory whether `file` is `<dir>/atomic.json` or `<dir>/pages/<slug>.json`.
pub fn project_root_for(file: &Path) -> Option<PathBuf> {
    let parent = file.parent()?;
    if parent.file_name().and_then(|n| n.to_str()) == Some("pages") {
        parent.parent().map(Path::to_path_buf)
    } else {
        Some(parent.to_path_buf())
    }
}

/// [`read_manifest`] for callers that only look: a file that can't be read counts as one page.
/// Never write what this returns.
pub fn load_manifest(project_dir: &Path) -> PageManifest {
    read_manifest(project_dir).unwrap_or_default()
}

/// Reads `<project_dir>/pages.json`. Only a missing file means a single-page project; anything
/// that can't be read in full is an error, so no caller mistakes it for an empty list.
pub fn read_manifest(project_dir: &Path) -> Result<PageManifest, String> {
    let path = project_dir.join(MANIFEST_FILE);
    let bad = |why: String| {
        format!("The page list can't be read, so Atomic left it as it is. Fix {}, then try again. ({why})", path.display())
    };
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(PageManifest::default()),
        Err(e) => return Err(bad(e.to_string())),
    };
    if !meta.file_type().is_file() {
        return Err(bad("it is not a regular file".into()));
    }
    if meta.len() > MAX_MANIFEST_BYTES {
        return Err(bad(format!("it is over {} KB", MAX_MANIFEST_BYTES / 1024)));
    }
    let bytes = fs::read(&path).map_err(|e| bad(e.to_string()))?;
    let mut manifest: PageManifest = serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
    if manifest.version > default_version() {
        return Err(bad("it comes from a newer Atomic".into()));
    }
    for p in &manifest.pages {
        validate_page_file(&p.file).map_err(&bad)?;
        if p.id.trim().is_empty() || p.name.trim().is_empty() {
            return Err(bad("a page has no id or name".into()));
        }
    }
    if !manifest.pages.iter().any(|p| p.file == "atomic.json") {
        manifest.pages.insert(
            0,
            PageMeta {
                id: "main".to_owned(),
                name: "Canvas".to_owned(),
                kind: PageKind::Canvas,
                file: "atomic.json".to_owned(),
                group: None,
            },
        );
    }
    if !manifest.pages.iter().any(|p| p.id == manifest.active) {
        manifest.active = manifest.pages[0].id.clone();
    }
    Ok(manifest)
}

/// Writes `pages.json`, unless the file already there can't be read.
fn save_manifest(project_dir: &Path, manifest: &PageManifest) -> Result<(), String> {
    read_manifest(project_dir)?;
    let bytes = serde_json::to_vec_pretty(manifest).map_err(|e| e.to_string())?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("The page list is too large. Use shorter page names or remove a page.".into());
    }
    atomic_write(&project_dir.join(MANIFEST_FILE), &bytes).map_err(|e| e.to_string())
}

/// One writer of `pages.json` at a time. Not the project's save lock, which some callers hold.
pub(crate) fn lock_manifest(project_dir: &Path) -> Result<SaveLock, String> {
    SaveLock::acquire(
        &project_dir.join(".atomic-history/pages-lock"),
        "Another window is changing the pages. Try again.",
    )
}

#[cfg(test)]
pub(crate) fn hold_list(project_dir: &Path) -> SaveLock {
    lock_manifest(project_dir).unwrap()
}

/// Changes the page list as it is on disk right now, so pages another window added stay.
pub fn update_manifest<T>(
    project_dir: &Path,
    change: impl FnOnce(&mut PageManifest) -> Result<T, String>,
) -> Result<T, String> {
    let _lock = lock_manifest(project_dir)?;
    let mut manifest = read_manifest(project_dir)?;
    let out = change(&mut manifest)?;
    save_manifest(project_dir, &manifest)?;
    Ok(out)
}

/// Merges two page lists that both started from `base`, page by page. True when both sides changed
/// the same page and mine stayed. Which page is open is mine alone.
pub(crate) fn merge_manifests(base: &PageManifest, mine: &PageManifest, theirs: &PageManifest) -> (PageManifest, bool) {
    let (pages, clash) = crate::reconcile::merge_items(&base.pages, &mine.pages, &theirs.pages, |p| &p.id);
    let active = if pages.iter().any(|p| p.id == mine.active) { mine.active.clone() } else { default_main_id() };
    (PageManifest { version: mine.version.max(theirs.version), active, pages }, clash)
}

enum Remember {
    Active(PathBuf, String),
    Flush(std::sync::mpsc::Sender<()>),
}

/// Records which page is open without making the window wait for the disk. Only the newest page
/// of a project is written, and the list itself belongs to whoever changed it last.
pub fn remember_active(project_dir: &Path, id: &str) {
    send_remember(Remember::Active(project_dir.to_path_buf(), id.to_owned()));
}

/// Waits for [`remember_active`], so closing right after a switch opens the same page next time.
pub fn finish_remembering() {
    let (done, wait) = std::sync::mpsc::channel();
    send_remember(Remember::Flush(done));
    let _ = wait.recv_timeout(std::time::Duration::from_secs(5));
}

fn send_remember(message: Remember) {
    use std::sync::{Mutex, OnceLock, mpsc};
    static WRITER: OnceLock<Mutex<mpsc::Sender<Remember>>> = OnceLock::new();
    let writer = WRITER.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Remember>();
        std::thread::spawn(move || {
            while let Ok(first) = rx.recv() {
                let mut newest = std::collections::BTreeMap::new();
                let mut waiting = Vec::new();
                for message in std::iter::once(first).chain(rx.try_iter()) {
                    match message {
                        Remember::Active(dir, id) => {
                            newest.insert(dir, id);
                        }
                        Remember::Flush(done) => waiting.push(done),
                    }
                }
                for (dir, id) in newest {
                    let _ = update_manifest(&dir, |list| {
                        // The page can be gone by now.
                        if list.pages.iter().any(|p| p.id == id) {
                            list.active = id;
                        }
                        Ok(())
                    });
                }
                for done in waiting {
                    let _ = done.send(());
                }
            }
        });
        Mutex::new(tx)
    });
    if let Ok(writer) = writer.lock() {
        let _ = writer.send(message);
    }
}

fn page_slot<'a>(manifest: &'a mut PageManifest, page: &str) -> Result<&'a mut PageMeta, String> {
    let id = find_meta(manifest, page)?.id;
    manifest
        .pages
        .iter_mut()
        .find(|p| p.id == id)
        .ok_or_else(|| "Page vanished from manifest".to_string())
}

/// Lists a page whose file is about to be written. Fails when another writer took the name first.
pub fn register_page(project_dir: &Path, meta: PageMeta) -> Result<(), String> {
    update_manifest(project_dir, |manifest| {
        if manifest.pages.iter().any(|p| p.id == meta.id || p.file == meta.file)
            || project_dir.join(&meta.file).exists()
        {
            return Err(format!("Page '{}' was just added by another window. Try again.", meta.name));
        }
        manifest.pages.push(meta);
        Ok(())
    })
}

/// Creates a new page file under `<project_dir>/pages/<slug>.json`, registers it in `pages.json`,
/// and seeds an appropriate starter frame for Deck / BrandGuide / Motion pages.
pub fn create_page(
    project_dir: &Path,
    manifest: &mut PageManifest,
    name: &str,
    kind: PageKind,
    project_id: &str,
) -> Result<(PageMeta, PathBuf), String> {
    create_page_with_scene(project_dir, manifest, name, kind, project_id, None)
}

/// Allocates a fresh `pages/<slug>.json` path for `name` without touching disk.
pub fn allocate_page_slot(project_dir: &Path, manifest: &PageManifest, name: &str) -> Result<(String, String), String> {
    let clean_name = name.trim();
    if clean_name.is_empty() {
        return Err("Page name cannot be empty".into());
    }
    if manifest.pages.len() >= MAX_PAGES {
        return Err(format!("Project reached maximum page limit ({MAX_PAGES})"));
    }
    let base = slugify(clean_name);
    let mut slug = base.clone();
    let mut n = 2usize;
    while manifest.pages.iter().any(|p| p.id == slug || p.file == format!("pages/{slug}.json"))
        || slug == "main"
        || project_dir.join(format!("pages/{slug}.json")).exists()
    {
        slug = format!("{base}-{n}");
        n += 1;
    }
    let rel = format!("pages/{slug}.json");
    validate_page_file(&rel)?;
    Ok((slug, rel))
}

/// Builds the starter scene a new page of `kind` begins with (one frame, or a sticky on Boards).
pub fn seed_scene(project_dir: &Path, kind: PageKind, project_id: &str) -> Scene {
    let mut scene = Scene::default();
    let pid = project_id.trim();
    if pid.len() == 32 && pid.bytes().all(|b| b.is_ascii_hexdigit()) {
        scene.project_id = pid.to_owned();
    }
    scene.root = Some(project_dir.to_path_buf());
    // Seed one helpful starter frame matching the deliverable kind (Board stays open & freeform).
    if kind == PageKind::Board {
        let mut note = Node::new("Rectangle", 80.0, 80.0);
        note.name = "Sticky Note".to_owned();
        note.d = "M0 0H280V180H0Z".to_owned();
        note.fill = "surface".to_owned();
        note.set_corner_radius(14.0);
        let id = scene.nodes.insert(note);
        scene.order.push(id);
    } else {
        let (frame_name, w, h, fill) = match kind {
            PageKind::Deck => ("01 · Cover Slide", 1280.0, 720.0, "bg"),
            PageKind::BrandGuide => ("Brand Overview", 1200.0, 900.0, "bg"),
            PageKind::Motion => ("Motion Stage", 1920.0, 1080.0, "bg"),
            PageKind::Canvas | PageKind::Board => ("Frame", 800.0, 600.0, "surface"),
        };
        let mut frame = Node::new("Frame", 80.0, 80.0);
        frame.frame_title = Some(frame_name.to_owned());
        frame.d = format!("M0 0H{w}V{h}H0Z");
        frame.fill = fill.to_owned();
        let id = scene.nodes.insert(frame);
        scene.order.push(id);
    }
    scene
}

/// Like [`create_page`], but writes `scene` (when given) instead of the starter frame.
pub fn create_page_with_scene(
    project_dir: &Path,
    manifest: &mut PageManifest,
    name: &str,
    kind: PageKind,
    project_id: &str,
    scene: Option<Scene>,
) -> Result<(PageMeta, PathBuf), String> {
    let clean_name = name.trim();
    let _lock = lock_manifest(project_dir)?;
    // The caller's list may be older than the one on disk.
    let active = std::mem::replace(manifest, read_manifest(project_dir)?).active;
    if manifest.pages.iter().any(|p| p.id == active) {
        manifest.active = active;
    }
    let (slug, rel) = allocate_page_slot(project_dir, manifest, clean_name)?;
    let mut scene = scene.unwrap_or_else(|| seed_scene(project_dir, kind, project_id));
    let pid = project_id.trim();
    if pid.len() == 32 && pid.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()) {
        scene.project_id = pid.to_owned();
    }
    scene.root = Some(project_dir.to_path_buf());
    write_page_scene(project_dir, &rel, &scene)?;

    let meta = PageMeta {
        id: slug,
        name: clean_name.to_owned(),
        kind,
        file: rel,
        group: None,
    };
    manifest.pages.push(meta.clone());
    if let Err(err) = save_manifest(project_dir, manifest) {
        manifest.pages.pop();
        let _ = fs::remove_file(project_dir.join(&meta.file));
        return Err(err);
    }
    let abs = project_dir.join(&meta.file);
    Ok((meta, abs))
}

/// Validates `scene` and writes it atomically to `<project_dir>/<rel>` (never through a symlink).
pub fn write_page_scene(project_dir: &Path, rel: &str, scene: &Scene) -> Result<(), String> {
    validate_page_file(rel)?;
    scene.validate()?;
    if rel != "atomic.json" {
        let pages_dir = project_dir.join("pages");
        if fs::symlink_metadata(&pages_dir).is_ok_and(|m| m.file_type().is_symlink()) {
            return Err("Refusing to follow symlink for pages directory".into());
        }
        fs::create_dir_all(&pages_dir).map_err(|e| format!("Cannot create pages directory: {e}"))?;
    }
    let abs = project_dir.join(rel);
    if fs::symlink_metadata(&abs).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Refusing to write page file through symlink".into());
    }
    scene.write_materials(project_dir)?;
    let bytes = serde_json::to_vec_pretty(scene).map_err(|e| e.to_string())?;
    atomic_write(&abs, &bytes).map_err(|e| format!("Cannot write page file: {e}"))
}

// ---------------------------------------------------------------------------------------------
// Page management (`atomic_page`): list, rename, reorder, duplicate, delete, cross-project move,
// pass import, and multi-pass synthesis. Every write is validated in memory first and lands
// through `atomic_write`; page paths always pass `validate_page_file`.
// ---------------------------------------------------------------------------------------------

/// One row of `atomic_page` `list`.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageSummary {
    pub id: String,
    pub name: String,
    pub kind: PageKind,
    pub file: String,
    pub is_main: bool,
    pub frame_count: usize,
    pub layer_count: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    pub effective_group: String,
}

/// What a cross-project copy carried along with the page scene.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferReport {
    pub page: Option<PageMeta>,
    pub assets: Vec<String>,
    pub components: Vec<String>,
    pub tokens: Vec<String>,
    pub removed_source: bool,
}

/// Where an imported pass comes from.
#[derive(Clone, Copy, Debug)]
pub enum PassSource<'a> {
    Page(&'a str),
    Branch(&'a str),
}

/// One source of `synthesize`: a sibling page plus the frames to pick from it.
#[derive(Clone, Debug, Default)]
pub struct SynthSource {
    pub page: String,
    /// Frame ids, uids or names; empty picks every top-level frame on the page.
    pub frames: Vec<String>,
    pub offset_x: Option<f64>,
    pub offset_y: Option<f64>,
}

/// Where one picked frame landed on the synthesized page.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SynthFrame {
    pub source_page: String,
    pub source_frame: String,
    pub new_frame_id: String,
    pub new_frame_uid: String,
    pub x: f64,
    pub y: f64,
}

fn is_main_meta(meta: &PageMeta) -> bool {
    meta.file == "atomic.json"
}

fn find_meta(manifest: &PageManifest, page: &str) -> Result<PageMeta, String> {
    manifest
        .find(page)
        .cloned()
        .ok_or_else(|| format!("Page '{}' not found", page.trim()))
}

/// Reads and validates the scene stored for `meta` (an empty scene when the file is missing).
pub fn read_page_scene(project_dir: &Path, meta: &PageMeta) -> Result<Scene, String> {
    validate_page_file(&meta.file)?;
    let path = project_dir.join(&meta.file);
    reject_links_inside(project_dir, &path)?;
    let mut scene = if path.is_file() {
        let raw = crate::encoding::read_limited(&path, crate::encoding::MAX_SCENE_BYTES)
            .map_err(|e| format!("Failed reading {}: {e}", path.display()))?;
        let sc: Scene = serde_json::from_slice(&raw)
            .map_err(|e| format!("Invalid page scene {}: {e}", meta.file))?;
        sc.validate()?;
        sc
    } else {
        let mut sc = Scene::default();
        if let Some(pid) = project_id_of(project_dir) {
            sc.project_id = pid;
        }
        sc
    };
    scene.root = Some(project_dir.to_path_buf());
    Ok(scene)
}

/// The project id stored in `<project_dir>/atomic.json`, if it can be read.
pub fn project_id_of(project_dir: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct IdOnly {
        #[serde(rename = "projectId")]
        project_id: String,
    }
    let raw = crate::encoding::read_limited(&project_dir.join("atomic.json"), crate::encoding::MAX_SCENE_BYTES).ok()?;
    serde_json::from_slice::<IdOnly>(&raw).ok().map(|v| v.project_id)
}

fn require_project(project_dir: &Path) -> Result<(), String> {
    if project_dir.join("atomic.json").is_file() {
        Ok(())
    } else {
        Err(format!(
            "No Atomic project at {} (atomic.json missing)",
            project_dir.display()
        ))
    }
}

fn ensure_name_free(manifest: &PageManifest, name: &str, except_id: Option<&str>) -> Result<(), String> {
    let clean = name.trim();
    if clean.is_empty() {
        return Err("Page name cannot be empty".into());
    }
    if let Some(other) = manifest.find(clean)
        && Some(other.id.as_str()) != except_id
    {
        return Err(format!("A page named '{}' already exists (id '{}')", other.name, other.id));
    }
    Ok(())
}

/// Lists pages in manifest order with frame and layer counts.
pub fn list_pages(project_dir: &Path) -> Result<Vec<PageSummary>, String> {
    let manifest = read_manifest(project_dir)?;
    Ok(manifest
        .pages
        .iter()
        .map(|meta| {
            let (frames, layers) = read_page_scene(project_dir, meta)
                .map(|sc| {
                    let frames = sc
                        .order
                        .iter()
                        .filter(|&&id| sc.nodes[id].is_frame() && sc.nodes[id].parent.is_none())
                        .count();
                    (frames, sc.order.len())
                })
                .unwrap_or((0, 0));
            PageSummary {
                id: meta.id.clone(),
                name: meta.name.clone(),
                kind: meta.kind,
                file: meta.file.clone(),
                is_main: is_main_meta(meta),
                frame_count: frames,
                layer_count: layers,
                group: meta.group.clone(),
                effective_group: effective_page_group(meta).to_owned(),
            }
        })
        .collect())
}

/// Changes a page's display name in `pages.json` (the file and id stay put).
pub fn rename_page(project_dir: &Path, page: &str, name: &str) -> Result<PageMeta, String> {
    update_manifest(project_dir, |manifest| {
        let meta = find_meta(manifest, page)?;
        ensure_name_free(manifest, name, Some(&meta.id))?;
        let slot = page_slot(manifest, &meta.id)?;
        slot.name = name.trim().to_owned();
        Ok(slot.clone())
    })
}

/// Changes what a page is for (`pages.json` only).
pub fn set_page_kind(project_dir: &Path, page: &str, kind: PageKind) -> Result<PageMeta, String> {
    update_manifest(project_dir, |manifest| {
        let slot = page_slot(manifest, page)?;
        slot.kind = kind;
        Ok(slot.clone())
    })
}

/// Moves a page to `index` (clamped) in `pages.json` and returns the new order.
pub fn reorder_page(project_dir: &Path, page: &str, index: usize) -> Result<Vec<PageMeta>, String> {
    update_manifest(project_dir, |manifest| {
        let meta = find_meta(manifest, page)?;
        let from = manifest
            .pages
            .iter()
            .position(|p| p.id == meta.id)
            .ok_or("Page vanished from manifest")?;
        let item = manifest.pages.remove(from);
        let to = index.min(manifest.pages.len());
        manifest.pages.insert(to, item);
        Ok(manifest.pages.clone())
    })
}

/// Gives every node a fresh uid and every group a fresh id, remapping motion targets, so a
/// copied scene never shares identities with its source.
pub fn refresh_identities(scene: &mut Scene) {
    let mut uid_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut group_map: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let ids: Vec<crate::scene::Id> = scene.order.clone();
    for &id in &ids {
        let n = &mut scene.nodes[id];
        let fresh = crate::scene::new_node_uid();
        if let Some(old) = n.uid.replace(fresh.clone()) {
            uid_map.insert(old, fresh);
        }
        for g in &mut n.groups {
            let new_id = group_map
                .entry(g.id.clone())
                .or_insert_with(crate::scene::new_group_id)
                .clone();
            g.id = new_id;
        }
    }
    for &id in &ids {
        for m in &mut scene.nodes[id].motion {
            if let Some(t) = m.target_frame_uid.as_ref().and_then(|t| uid_map.get(t)) {
                m.target_frame_uid = Some(t.clone());
            }
        }
    }
}

/// Clones a page onto a new page named `name` (fresh node identities).
pub fn duplicate_page(project_dir: &Path, page: &str, name: Option<&str>) -> Result<PageMeta, String> {
    let mut manifest = read_manifest(project_dir)?;
    let meta = find_meta(&manifest, page)?;
    let new_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{} copy", meta.name));
    ensure_name_free(&manifest, &new_name, None)?;
    let mut scene = read_page_scene(project_dir, &meta)?;
    refresh_identities(&mut scene);
    let pid = scene.project_id.clone();
    let (out, _) = create_page_with_scene(project_dir, &mut manifest, &new_name, meta.kind, &pid, Some(scene))?;
    Ok(out)
}

/// A page id as part of a file name. Ids come from pages.json, which anyone can edit.
fn file_safe_id(id: &str) -> String {
    id.chars()
        .take(64)
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect()
}

/// Deletes a non-main page: drops it from `pages.json`, keeps a recovery copy under
/// `.atomic-history/deleted-pages/`, then removes its file. Main can't be deleted.
pub fn delete_page(project_dir: &Path, page: &str) -> Result<PageMeta, String> {
    let _lock = lock_manifest(project_dir)?;
    let mut manifest = read_manifest(project_dir)?;
    let meta = find_meta(&manifest, page)?;
    if is_main_meta(&meta) {
        return Err(
            "Refusing to delete the main page (atomic.json); move its content to another page or delete the other pages instead"
                .into(),
        );
    }
    if manifest.pages.len() <= 1 {
        return Err("Refusing to delete the last remaining page".into());
    }
    let abs = project_dir.join(&meta.file);
    reject_links_inside(project_dir, &abs)?;
    // Only a file that is already gone has nothing to back up.
    let bytes = match fs::read(&abs) {
        Ok(bytes) => Some(bytes),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("Page not deleted. Atomic can't read it to keep a recovery copy: {e}")),
    };
    if let Some(bytes) = bytes {
        let backup = project_dir
            .join(".atomic-history")
            .join("deleted-pages")
            .join(format!("{}-{}.json", crate::encoding::history_key(), file_safe_id(&meta.id)));
        reject_links_inside(project_dir, &backup)?;
        if let Some(parent) = backup.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Page not deleted. Cannot create the recovery folder: {e}"))?;
        }
        atomic_write(&backup, &bytes).map_err(|e| format!("Page not deleted. Cannot write its recovery copy: {e}"))?;
    }
    manifest.pages.retain(|p| p.id != meta.id);
    if manifest.active == meta.id {
        manifest.active = manifest.pages[0].id.clone();
    }
    save_manifest(project_dir, &manifest)?;
    if abs.is_file() {
        fs::remove_file(&abs).map_err(|e| format!("Page removed from pages.json but its file stayed: {e}"))?;
    }
    Ok(meta)
}

/// Every project-relative asset path a scene references (images, image fills, generation stacks).
pub fn scene_asset_rels(scene: &Scene) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |rel: &str| {
        if !rel.is_empty() && !out.iter().any(|r| r == rel) {
            out.push(rel.to_owned());
        }
    };
    for n in scene.nodes.values() {
        if let Some(rel) = n.image.as_deref() {
            push(rel);
        }
        if let Some(stack) = &n.gen_stack {
            for v in &stack.versions {
                push(&v.file);
            }
        }
        for f in &n.fills {
            if let crate::scene::FillKind::Image { asset } = &f.kind {
                push(asset);
            }
        }
    }
    out
}

/// Copies referenced assets from one project into another, never overwriting existing files.
fn copy_assets(from_root: &Path, to_root: &Path, rels: &[String]) -> Result<Vec<String>, String> {
    let mut copied = Vec::new();
    if from_root == to_root {
        return Ok(copied);
    }
    for rel in rels {
        let src = crate::image_asset::safe_relative_path(from_root, rel)?;
        let dst = to_root.join(Path::new(rel));
        if dst.exists() {
            continue;
        }
        reject_links_inside(to_root, &dst)?;
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Cannot create asset folder: {e}"))?;
        }
        let bytes = fs::read(&src).map_err(|e| format!("Cannot copy asset {rel}: {e}"))?;
        atomic_write(&dst, &bytes).map_err(|e| format!("Cannot write asset {rel}: {e}"))?;
        copied.push(rel.clone());
    }
    Ok(copied)
}

/// Adds component definitions the scene's instances use but `scene.components` lacks, looking
/// them up in `donors` in order. Returns the ids added.
fn fill_missing_components(scene: &mut Scene, donors: &[&Scene]) -> Vec<String> {
    let wanted: Vec<String> = scene
        .nodes
        .values()
        .filter_map(|n| n.instance.as_ref().map(|i| i.component_id.clone()))
        .collect();
    let mut added = Vec::new();
    for cid in wanted {
        if scene.components.iter().any(|c| c.id == cid) || added.contains(&cid) {
            continue;
        }
        if let Some(def) = donors
            .iter()
            .find_map(|d| d.components.iter().find(|c| c.id == cid))
        {
            scene.components.push(def.clone());
            added.push(cid);
        }
    }
    added
}

fn load_style(project_dir: &Path) -> Result<Option<crate::pack::StylePack>, String> {
    let path = project_dir.join("style.json");
    if !path.is_file() {
        return Ok(None);
    }
    crate::pack::Document::open(&path)
        .map(|d| Some(d.pack))
        .map_err(|e| format!("Cannot read {}: {e}", path.display()))
}

/// Adds the source pack's custom palette tokens that `to_root`'s style.json lacks. Existing
/// tokens are never overwritten. Returns the token names added.
fn merge_palette_tokens(src: &crate::pack::StylePack, to_root: &Path) -> Result<Vec<String>, String> {
    let current = load_style(to_root)?;
    let mut pack = current.clone().unwrap_or_else(crate::pack::editorial_warm);
    let mut added = Vec::new();
    for (k, v) in &src.palette.extra {
        if !pack.palette.extra.contains_key(k) {
            pack.palette.extra.insert(k.clone(), v.clone());
            added.push(k.clone());
        }
    }
    if added.is_empty() {
        return Ok(added);
    }
    let path = to_root.join("style.json");
    if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err("Refusing to write style.json through symlink".into());
    }
    let text = crate::pack::Document::new(&path, pack).file_text();
    atomic_write(&path, text.as_bytes()).map_err(|e| format!("Cannot write style.json: {e}"))?;
    Ok(added)
}

/// Copies (or moves, with `remove_source`) a page into another project with its assets,
/// components and missing palette tokens. Existing target tokens are never overwritten.
pub fn move_page(
    from_root: &Path,
    page: &str,
    to_root: &Path,
    as_name: Option<&str>,
    remove_source: bool,
) -> Result<TransferReport, String> {
    require_project(from_root)?;
    require_project(to_root)?;
    let src_manifest = read_manifest(from_root)?;
    let meta = find_meta(&src_manifest, page)?;
    if remove_source && is_main_meta(&meta) {
        return Err("Cannot remove the main page from its project; pass removeSource:false to copy it".into());
    }
    let same_project = same_dir(from_root, to_root);
    if same_project && remove_source {
        return Err("Source and target are the same project; use rename or reorder instead".into());
    }
    let name = as_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&meta.name)
        .to_owned();
    let mut report = import_scene(from_root, PassSource::Page(&meta.id), to_root, &name, meta.kind, same_project)?;
    if remove_source {
        delete_page(from_root, &meta.id)?;
        report.removed_source = true;
    }
    Ok(report)
}

/// Pulls a page or a branch's scene from `from_root` onto a new sibling page `as_page` in
/// `to_root`, with assets, components and missing palette tokens.
pub fn import_pass(
    to_root: &Path,
    from_root: &Path,
    source: PassSource<'_>,
    as_page: &str,
    kind: Option<PageKind>,
) -> Result<TransferReport, String> {
    require_project(from_root)?;
    require_project(to_root)?;
    let kind = match (kind, source) {
        (Some(k), _) => k,
        (None, PassSource::Page(p)) => find_meta(&read_manifest(from_root)?, p)?.kind,
        (None, PassSource::Branch(_)) => PageKind::Canvas,
    };
    import_scene(from_root, source, to_root, as_page, kind, true)
}

fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

fn import_scene(
    from_root: &Path,
    source: PassSource<'_>,
    to_root: &Path,
    as_page: &str,
    kind: PageKind,
    fresh_identities: bool,
) -> Result<TransferReport, String> {
    let mut to_manifest = read_manifest(to_root)?;
    ensure_name_free(&to_manifest, as_page, None)?;
    let src_main = read_page_scene(from_root, &PageManifest::default().pages[0]).ok();
    let (mut scene, src_style) = match source {
        PassSource::Page(p) => {
            let meta = find_meta(&read_manifest(from_root)?, p)?;
            (read_page_scene(from_root, &meta)?, load_style(from_root)?)
        }
        PassSource::Branch(b) => {
            let bid = crate::branches::sanitize_branch_id(b)?;
            let bf = crate::branches::load_branch(from_root, &bid)?;
            (bf.scene, Some(bf.style))
        }
    };
    if fresh_identities {
        refresh_identities(&mut scene);
    }
    let donors: Vec<&Scene> = src_main.iter().collect();
    let components = fill_missing_components(&mut scene, &donors);
    let rels = scene_asset_rels(&scene);
    // Check every asset resolves before writing anything.
    for rel in &rels {
        crate::image_asset::safe_relative_path(from_root, rel)?;
    }
    let pid = project_id_of(to_root).unwrap_or_else(|| scene.project_id.clone());
    scene.root = Some(to_root.to_path_buf());
    scene.validate()?;
    let assets = copy_assets(from_root, to_root, &rels)?;
    let tokens = match src_style.as_ref() {
        Some(st) => merge_palette_tokens(st, to_root)?,
        None => Vec::new(),
    };
    let (meta, _) = create_page_with_scene(to_root, &mut to_manifest, as_page, kind, &pid, Some(scene))?;
    Ok(TransferReport {
        page: Some(meta),
        assets,
        components,
        tokens,
        removed_source: false,
    })
}

fn node_matches(scene: &Scene, id: crate::scene::Id, token: &str) -> bool {
    let n = &scene.nodes[id];
    let t = token.trim();
    crate::lint::node_id_str(id) == t
        || n.uid.as_deref() == Some(t)
        || n.label().eq_ignore_ascii_case(t)
}

/// Every node under `root` (inclusive), in `scene.order`.
fn subtree(scene: &Scene, root: crate::scene::Id) -> Vec<crate::scene::Id> {
    scene
        .order
        .iter()
        .copied()
        .filter(|&id| {
            let mut cur = Some(id);
            let mut hops = 0usize;
            while let Some(c) = cur {
                if c == root {
                    return true;
                }
                hops += 1;
                if hops > 64 {
                    return false;
                }
                cur = scene.nodes.get(c).and_then(|n| n.parent);
            }
            false
        })
        .collect()
}

/// Copies the subtree rooted at `root` from `src` into `dst`, shifted by `(dx, dy)`, with fresh
/// slot ids, uids and group ids; parent links and motion targets are remapped. Returns the new
/// root id.
pub fn copy_subtree(src: &Scene, root: crate::scene::Id, dst: &mut Scene, dx: f64, dy: f64) -> crate::scene::Id {
    use std::collections::HashMap;
    let ids = subtree(src, root);
    let mut id_map: HashMap<crate::scene::Id, crate::scene::Id> = HashMap::new();
    let mut uid_map: HashMap<String, String> = HashMap::new();
    let mut group_map: HashMap<String, String> = HashMap::new();
    for &old in &ids {
        let mut n = src.nodes[old].clone();
        let fresh = crate::scene::new_node_uid();
        if let Some(prev) = n.uid.replace(fresh.clone()) {
            uid_map.insert(prev, fresh);
        }
        for g in &mut n.groups {
            g.id = group_map
                .entry(g.id.clone())
                .or_insert_with(crate::scene::new_group_id)
                .clone();
        }
        n.x += dx;
        n.y += dy;
        n.parent = None;
        let new_id = dst.nodes.insert(n);
        dst.order.push(new_id);
        id_map.insert(old, new_id);
    }
    for &old in &ids {
        let new_id = id_map[&old];
        let parent = if old == root {
            None
        } else {
            src.nodes[old].parent.and_then(|p| id_map.get(&p).copied())
        };
        let n = &mut dst.nodes[new_id];
        n.parent = parent;
        for m in &mut n.motion {
            if let Some(t) = m.target_frame_uid.as_ref().and_then(|t| uid_map.get(t)) {
                m.target_frame_uid = Some(t.clone());
            }
        }
    }
    id_map[&root]
}

/// Cherry-picks frames (with full subtrees, components and asset refs) from sibling pages
/// into `target_page`. Frames without an explicit offset are laid out left to right, `gap`
/// apart; a source with `offset_x`/`offset_y` keeps its original layout shifted by that offset.
pub fn synthesize(
    project_dir: &Path,
    target_page: &str,
    kind: Option<PageKind>,
    sources: &[SynthSource],
    gap: f64,
    replace_target: bool,
) -> Result<(PageMeta, Vec<SynthFrame>), String> {
    require_project(project_dir)?;
    if sources.is_empty() {
        return Err("synthesize needs at least one source".into());
    }
    if !gap.is_finite() || gap < 0.0 {
        return Err("gap must be a finite number >= 0".into());
    }
    let mut manifest = read_manifest(project_dir)?;
    let existing = manifest.find(target_page).cloned();
    let pid = project_id_of(project_dir).unwrap_or_default();
    let mut target = match existing.as_ref() {
        Some(meta) if !replace_target => read_page_scene(project_dir, meta)?,
        Some(meta) => {
            let mut sc = read_page_scene(project_dir, meta)?;
            sc.nodes.clear();
            sc.order.clear();
            sc
        }
        None => {
            let mut sc = Scene::default();
            if !pid.is_empty() {
                sc.project_id = pid.clone();
            }
            sc
        }
    };
    target.root = Some(project_dir.to_path_buf());
    let mut cursor_x = if target.order.is_empty() {
        0.0
    } else {
        target.export_bounds().x1 + gap
    };

    // Load each source page once, then pick and copy frames in source order.
    let mut placed = Vec::new();
    let mut donors: Vec<Scene> = Vec::new();
    for src in sources {
        let meta = find_meta(&manifest, &src.page)?;
        if existing.as_ref().is_some_and(|t| t.id == meta.id) {
            return Err(format!("Page '{}' is the synthesis target and can't also be a source", meta.name));
        }
        let scene = read_page_scene(project_dir, &meta)?;
        let picks: Vec<crate::scene::Id> = if src.frames.is_empty() {
            scene
                .order
                .iter()
                .copied()
                .filter(|&id| scene.nodes[id].is_frame() && scene.nodes[id].parent.is_none())
                .collect()
        } else {
            let mut out = Vec::new();
            for tok in &src.frames {
                let hits: Vec<_> = scene
                    .order
                    .iter()
                    .copied()
                    .filter(|&id| scene.nodes[id].is_frame() && node_matches(&scene, id, tok))
                    .collect();
                match hits.as_slice() {
                    [one] => out.push(*one),
                    [] => return Err(format!("Frame '{tok}' not found on page '{}'", meta.name)),
                    _ => {
                        return Err(format!(
                            "Frame '{tok}' is ambiguous on page '{}' ({} matches); pass its id",
                            meta.name,
                            hits.len()
                        ));
                    }
                }
            }
            out
        };
        if picks.is_empty() {
            return Err(format!("Page '{}' has no frames to pick", meta.name));
        }
        let explicit = src.offset_x.is_some() || src.offset_y.is_some();
        for fid in picks {
            let fb = scene.nodes[fid].bounds();
            let (dx, dy) = if explicit {
                (src.offset_x.unwrap_or(0.0), src.offset_y.unwrap_or(0.0))
            } else {
                (cursor_x - fb.x0, -fb.y0)
            };
            let new_id = copy_subtree(&scene, fid, &mut target, dx, dy);
            let nb = target.nodes[new_id].bounds();
            if !explicit {
                cursor_x = nb.x1 + gap;
            } else {
                cursor_x = cursor_x.max(nb.x1 + gap);
            }
            placed.push(SynthFrame {
                source_page: meta.id.clone(),
                source_frame: scene.nodes[fid].label().to_owned(),
                new_frame_id: crate::lint::node_id_str(new_id),
                new_frame_uid: target.nodes[new_id].uid.clone().unwrap_or_default(),
                x: target.nodes[new_id].x,
                y: target.nodes[new_id].y,
            });
        }
        donors.push(scene);
    }
    let donor_refs: Vec<&Scene> = donors.iter().collect();
    fill_missing_components(&mut target, &donor_refs);
    target.validate()?;

    let meta = match existing {
        Some(mut meta) => {
            write_page_scene(project_dir, &meta.file, &target)?;
            if let Some(k) = kind
                && k != meta.kind
            {
                meta = set_page_kind(project_dir, &meta.id, k)?;
            }
            meta
        }
        None => {
            let k = kind.unwrap_or_default();
            create_page_with_scene(project_dir, &mut manifest, target_page, k, &pid, Some(target))?.0
        }
    };
    Ok((meta, placed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn page_ids_and_links_stay_inside_the_project() {
        let base = std::env::temp_dir().join(format!("atomic-pages-guard-{}", uuid::Uuid::new_v4().simple()));
        let project = base.join("a/b/project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("atomic.json"), serde_json::to_vec(&Scene::default()).unwrap()).unwrap();
        let mut manifest = load_manifest(&project);
        create_page(&project, &mut manifest, "Extra", PageKind::Canvas, "").unwrap();

        // A crafted id used to climb out of the recovery folder.
        manifest.pages[1].id = "x/../../../../../escaped".into();
        save_manifest(&project, &manifest).unwrap();
        delete_page(&project, "Extra").unwrap();
        let mut outside = vec![base.clone()];
        while let Some(dir) = outside.pop() {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                assert!(path.starts_with(&project) || project.starts_with(&path), "wrote {}", path.display());
                if path.is_dir() && path != project {
                    outside.push(path);
                }
            }
        }
        let kept = fs::read_dir(project.join(".atomic-history/deleted-pages")).unwrap().count();
        assert_eq!(kept, 1, "the recovery copy stays in the project");

        #[cfg(unix)]
        {
            let elsewhere = base.join("a/elsewhere");
            fs::create_dir_all(&elsewhere).unwrap();
            let victim = elsewhere.join("victim.json");
            fs::write(&victim, serde_json::to_vec(&Scene::default()).unwrap()).unwrap();
            fs::remove_dir_all(project.join("pages")).unwrap();
            std::os::unix::fs::symlink(&elsewhere, project.join("pages")).unwrap();
            let mut manifest = load_manifest(&project);
            manifest.pages.push(PageMeta {
                id: "victim".into(), name: "Victim".into(), kind: PageKind::Canvas,
                file: "pages/victim.json".into(), group: None,
            });
            save_manifest(&project, &manifest).unwrap();
            assert!(delete_page(&project, "victim").is_err());
            assert!(victim.is_file(), "a file outside the project must stay");
            assert!(manifest.page_path(&project, "victim").is_none());
            assert!(read_page_scene(&project, &manifest.pages[1]).is_err());
        }
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn a_page_list_that_cannot_be_read_is_an_error_and_is_never_replaced() {
        let dir = std::env::temp_dir().join(format!("atomic-bad-pages-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        create_page(&dir, &mut PageManifest::default(), "Deck", PageKind::Deck, "").unwrap();
        let path = dir.join(MANIFEST_FILE);
        let good = fs::read_to_string(&path).unwrap();
        let long = format!("{good}{}", " ".repeat(MAX_MANIFEST_BYTES as usize));
        for bad in [
            format!("<<<<<<< HEAD\n{good}"),
            long,
            good.replace("\"deck\",\n      \"file", "\"hologram\",\n      \"file"),
            good.replace("\"version\": 1", "\"version\": 2"),
            good.replace("pages/deck.json", "pages/deep/deck.json"),
        ] {
            assert_ne!(bad, good);
            fs::write(&path, &bad).unwrap();
            let mut stale = PageManifest::default();
            assert!(create_page(&dir, &mut stale, "Third", PageKind::Canvas, "").is_err());
            assert!(rename_page(&dir, "main", "Home").is_err());
            assert!(reorder_page(&dir, "main", 0).is_err());
            assert!(set_page_group(&dir, "main", Some("A".into())).is_err());
            assert!(delete_page(&dir, "deck").is_err());
            assert!(save_manifest(&dir, &PageManifest::default()).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
            assert!(dir.join("pages/deck.json").is_file() && !dir.join("pages/third.json").exists());
        }
        // Repaired: everything works again, with the page still listed.
        fs::write(&path, &good).unwrap();
        assert_eq!(rename_page(&dir, "deck", "Launch").unwrap().file, "pages/deck.json");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_page_is_only_deleted_after_its_backup() {
        let dir = std::env::temp_dir().join(format!("atomic-delete-page-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        create_page(&dir, &mut PageManifest::default(), "Deck", PageKind::Canvas, "").unwrap();
        let file = dir.join("pages/deck.json");
        let list = fs::read(dir.join(MANIFEST_FILE)).unwrap();
        let page = fs::read(&file).unwrap();
        let kept = dir.join(".atomic-history/deleted-pages");

        // Something in the way of the backup.
        fs::write(&kept, b"in the way").unwrap();
        assert!(delete_page(&dir, "deck").unwrap_err().contains("not deleted"));
        assert_eq!(fs::read(&file).unwrap(), page);
        assert_eq!(fs::read(dir.join(MANIFEST_FILE)).unwrap(), list);
        fs::remove_file(&kept).unwrap();

        // A page that can't be read: a folder in its place fails the same way on every system.
        fs::rename(&file, dir.join("aside.json")).unwrap();
        fs::create_dir(&file).unwrap();
        assert!(delete_page(&dir, "deck").unwrap_err().contains("not deleted"));
        assert_eq!(fs::read(dir.join(MANIFEST_FILE)).unwrap(), list);
        fs::remove_dir(&file).unwrap();
        fs::rename(dir.join("aside.json"), &file).unwrap();

        delete_page(&dir, "deck").unwrap();
        assert!(!file.exists());
        let copy = fs::read_dir(&kept).unwrap().flatten().next().unwrap();
        assert_eq!(fs::read(copy.path()).unwrap(), page);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn windows_that_add_pages_at_once_keep_every_page() {
        let dir = std::env::temp_dir().join(format!("atomic-two-pages-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        // Each window starts from the list it loaded before the others wrote.
        std::thread::scope(|scope| {
            for name in ["One", "Two", "Same", "Same"] {
                let dir = &dir;
                scope.spawn(move || {
                    create_page(dir, &mut PageManifest::default(), name, PageKind::Canvas, "").unwrap();
                });
            }
        });
        let list = load_manifest(&dir);
        let mut ids: Vec<_> = list.pages.iter().map(|p| p.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["main", "one", "same", "same-2", "two"]);
        assert!(list.pages[1..].iter().all(|p| dir.join(&p.file).is_file()));
        let taken = list.find("one").unwrap().clone();
        assert!(register_page(&dir, taken).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn pages_manifest_creates_switches_and_rejects_traversal() {
        assert!(validate_page_file("atomic.json").is_ok());
        assert!(validate_page_file("pages/launch-deck.json").is_ok());
        assert!(validate_page_file("../secret.json").is_err());
        assert!(validate_page_file("pages/../secret.json").is_err());
        assert!(validate_page_file("pages/sub/deck.json").is_err());

        let tmp = std::env::temp_dir().join(format!(
            "atomic-pages-test-{}",
            uuid::Uuid::new_v4().simple()
        ));
        fs::create_dir_all(&tmp).unwrap();

        let mut manifest = load_manifest(&tmp);
        assert_eq!(manifest.pages.len(), 1);
        assert_eq!(manifest.pages[0].file, "atomic.json");

        let (deck, deck_path) =
            create_page(&tmp, &mut manifest, "Launch Deck", PageKind::Deck, "proj-123").unwrap();
        assert_eq!(deck.id, "launch-deck");
        assert_eq!(deck.kind, PageKind::Deck);
        assert!(deck_path.is_file());
        assert_eq!(project_root_for(&deck_path).as_deref(), Some(tmp.as_path()));

        let (guide, guide_path) = create_page(
            &tmp,
            &mut manifest,
            "Brand Style Guide",
            PageKind::BrandGuide,
            "proj-123",
        )
        .unwrap();
        assert_eq!(guide.id, "brand-style-guide");
        assert!(guide_path.is_file());

        let reloaded = load_manifest(&tmp);
        assert_eq!(reloaded.pages.len(), 3);
        assert_eq!(reloaded.find("Launch Deck").unwrap().file, "pages/launch-deck.json");
        assert_eq!(
            reloaded.find_by_file(&tmp, &guide_path).unwrap().id,
            "brand-style-guide"
        );

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn create_page_produces_valid_scenes_for_all_page_kinds() {
        let dir = std::env::temp_dir().join(format!("atomic-pages-kinds-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).unwrap();
        let mut manifest = PageManifest::default();
        for kind in PageKind::ALL {
            let (_meta, path) = create_page(&dir, &mut manifest, &format!("Test {}", kind.label()), kind, "proj1").unwrap();
            let raw = fs::read(&path).unwrap();
            let scene: Scene = serde_json::from_slice(&raw).unwrap();
            assert!(scene.validate().is_ok(), "page kind {kind:?} must produce a valid Scene");
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn project_with_main(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("atomic-pages-{tag}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        let mut main = Scene::default();
        let mut frame = Node::new("Frame", 0.0, 0.0);
        frame.frame_title = Some("Main Frame".into());
        frame.d = "M0 0H100V100H0Z".into();
        main.add(frame);
        write_page_scene(&dir, "atomic.json", &main).unwrap();
        dir
    }

    #[test]
    fn manage_pages_rename_reorder_delete_guards() {
        let dir = project_with_main("manage");
        let mut manifest = load_manifest(&dir);
        let pid = project_id_of(&dir).unwrap();
        create_page(&dir, &mut manifest, "Deck", PageKind::Deck, &pid).unwrap();
        create_page(&dir, &mut manifest, "Guide", PageKind::BrandGuide, &pid).unwrap();
        assert!(rename_page(&dir, "deck", "Guide").is_err(), "names stay unique");
        assert_eq!(rename_page(&dir, "deck", "Launch Deck").unwrap().id, "deck");
        let order = reorder_page(&dir, "guide", 0).unwrap();
        assert_eq!(order.iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["guide", "main", "deck"]);
        let list = list_pages(&dir).unwrap();
        assert_eq!(list.len(), 3);
        assert!(list.iter().any(|p| p.is_main && p.frame_count == 1));
        assert!(delete_page(&dir, "main").is_err());
        assert!(delete_page(&dir, "../atomic").is_err());
        delete_page(&dir, "deck").unwrap();
        assert!(!dir.join("pages/deck.json").exists());
        assert_eq!(load_manifest(&dir).pages.len(), 2);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn copy_subtree_remaps_ids_parents_groups_and_motion_targets() {
        let mut src = Scene::default();
        let mut frame = Node::new("Frame", 100.0, 50.0);
        frame.frame_title = Some("Card".into());
        frame.d = "M0 0H200V100H0Z".into();
        frame.uid = Some("card-uid".into());
        let fid = src.add(frame);
        let mut inner = Node::new("Frame", 110.0, 60.0);
        inner.frame_title = Some("Inner".into());
        inner.d = "M0 0H50V50H0Z".into();
        inner.parent = Some(fid);
        let iid = src.add(inner);
        let mut dot = Node::new("Dot", 120.0, 70.0);
        dot.parent = Some(iid);
        dot.d = "M0 0H10V10H0Z".into();
        dot.groups = vec![crate::scene::Group { id: "g1".into(), name: "Pair".into() }];
        dot.motion = vec![
            serde_json::from_value(serde_json::json!({ "id": "m", "targetFrameUid": "card-uid" })).unwrap(),
        ];
        src.add(dot);

        let mut dst = Scene::default();
        let new_root = copy_subtree(&src, fid, &mut dst, -100.0, -50.0);
        let new_root_again = copy_subtree(&src, fid, &mut dst, 300.0, -50.0);
        dst.validate().unwrap();
        assert_eq!(dst.order.len(), 6);
        assert_ne!(new_root, new_root_again);
        assert_eq!((dst.nodes[new_root].x, dst.nodes[new_root].y), (0.0, 0.0));
        let uids: HashSet<_> = dst.nodes.values().filter_map(|n| n.uid.clone()).collect();
        assert_eq!(uids.len(), 6);
        assert!(!uids.contains("card-uid"));
        let dots: Vec<_> = dst.nodes.values().filter(|n| n.name == "Dot").collect();
        assert_eq!(dots.len(), 2);
        assert_ne!(dots[0].groups[0].id, dots[1].groups[0].id);
        assert_ne!(dots[0].groups[0].id, "g1");
        let root_uid = dst.nodes[new_root].uid.clone();
        assert!(dots.iter().any(|d| d.motion[0].target_frame_uid == root_uid));
        let dot = dots.iter().find(|d| d.motion[0].target_frame_uid == root_uid).unwrap();
        let inner_new = dot.parent.unwrap();
        assert_eq!(dst.nodes[inner_new].parent, Some(new_root));
        assert_eq!((dot.x, dot.y), (20.0, 20.0));
    }

    #[test]
    fn effective_page_group_buckets_and_round_trips_legacy_manifests() {
        let mk = |id: &str, name: &str, kind: PageKind, group: Option<&str>| PageMeta {
            id: id.into(),
            name: name.into(),
            kind,
            file: if id == "main" {
                "atomic.json".into()
            } else {
                format!("pages/{id}.json")
            },
            group: group.map(str::to_owned),
        };
        assert_eq!(effective_page_group(&mk("main", "Canvas", PageKind::Canvas, None)), "Screens");
        assert_eq!(
            effective_page_group(&mk("brand-guide", "Brand Guide", PageKind::BrandGuide, None)),
            "Brand & System"
        );
        assert_eq!(
            effective_page_group(&mk("design-tokens", "Tokens", PageKind::Canvas, None)),
            "Brand & System"
        );
        assert_eq!(
            effective_page_group(&mk("logo-explorations", "Logo Explorations", PageKind::Canvas, None)),
            "Explorations"
        );
        assert_eq!(
            effective_page_group(&mk("human-to-agent", "human-to-agent", PageKind::Canvas, None)),
            "Explorations"
        );
        assert_eq!(
            effective_page_group(&mk("shelf-workspace", "shelf-workspace", PageKind::Canvas, None)),
            "Explorations"
        );
        assert_eq!(
            effective_page_group(&mk("custom", "Canvas", PageKind::Canvas, Some("Launch Assets"))),
            "Launch Assets"
        );
        // Blank explicit group falls back to auto-bucketing.
        assert_eq!(
            effective_page_group(&mk("brand-guide", "Brand Guide", PageKind::BrandGuide, Some("   "))),
            "Brand & System"
        );

        // Legacy pages.json without `group` parses cleanly, and `set_page_group` round-trips.
        let dir = project_with_main("groups");
        let legacy = r#"{
            "version": 1,
            "active": "main",
            "pages": [
                { "id": "main", "name": "Canvas", "kind": "canvas", "file": "atomic.json" },
                { "id": "brand-guide", "name": "Brand Guide", "kind": "brand-guide", "file": "pages/brand-guide.json" }
            ]
        }"#;
        fs::write(dir.join(MANIFEST_FILE), legacy).unwrap();
        let loaded = load_manifest(&dir);
        assert_eq!(loaded.pages.len(), 2);
        assert_eq!(loaded.pages[0].group, None);
        assert_eq!(effective_page_group(&loaded.pages[1]), "Brand & System");

        let updated = set_page_group(&dir, "main", Some("Core Flows".into())).unwrap();
        assert_eq!(updated.find("main").unwrap().group.as_deref(), Some("Core Flows"));
        let reloaded = load_manifest(&dir);
        assert_eq!(reloaded.find("main").unwrap().group.as_deref(), Some("Core Flows"));
        let summaries = list_pages(&dir).unwrap();
        let main_sum = summaries.iter().find(|p| p.id == "main").unwrap();
        assert_eq!(main_sum.group.as_deref(), Some("Core Flows"));
        assert_eq!(main_sum.effective_group, "Core Flows");

        // Clearing group restores default bucketing and omits `group` from JSON.
        set_page_group(&dir, "main", None).unwrap();
        let raw = fs::read_to_string(dir.join(MANIFEST_FILE)).unwrap();
        assert!(!raw.contains("\"group\""), "cleared group should be omitted: {raw}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn slugify_guards_windows_ntfs_reserved_device_names() {
        assert_eq!(slugify("Con"), "page-con");
        assert_eq!(slugify("NUL"), "page-nul");
        assert_eq!(slugify("Aux"), "page-aux");
        assert_eq!(slugify("PRN"), "page-prn");
        assert_eq!(slugify("Com1"), "page-com1");
        assert_eq!(slugify("LPT9"), "page-lpt9");
        // Non-reserved similar names stay unprefixed.
        assert_eq!(slugify("Console"), "console");
        assert_eq!(slugify("Com10"), "com10");
        assert_eq!(slugify("Hero"), "hero");
    }
}
