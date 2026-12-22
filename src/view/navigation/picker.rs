//! Commands have one implementation for the search field and the context menus.
mod runline;
use runline::{Line,Intent};
use super::display::{Section, section};
use super::*;
use chrome::PANEL as RAIL;
use chrome::*;
use editor::controls::{self, Target, Tool};
use rune::{Align, Side, TextEdit};
use std::cell::RefCell;
use std::collections::HashSet;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::view) enum Menu {
    All,
    Projects,
    Spaces,
    Shapes,
    Context([f32; 2]),
    Formats,
    Board,
    Appearance,
    Zoom,
    Files,
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Filter {
    All,
    Projects,
    Assets,
    Tokens,
    Threads,
    Actions,
}
const FILTERS: [(Filter, &str); 6] = [
    (Filter::All, "All"),
    (Filter::Projects, "Projects"),
    (Filter::Assets, "Assets"),
    (Filter::Tokens, "Tokens"),
    (Filter::Threads, "Threads"),
    (Filter::Actions, "Actions"),
];
pub(in crate::view) struct Popup {
    menu: Menu,
    filter: Filter,
    query: TextEdit,
    line: Line,
    highlight: usize,
    last: String,
    // Nothing here outlives the transient menu, including project and thread names.
    suggestions: RefCell<Option<(u64, Arc<Vec<Item>>)>>,
    projects: RefCell<Option<(u64, Arc<Vec<Item>>)>>,
    ranking: RefCell<Option<Arc<Ranking>>>,
}
impl Popup {
    pub(super) fn new(menu: Menu) -> Self {
        Self {
            menu,
            filter: if menu == Menu::Projects {
                Filter::Projects
            } else {
                Filter::All
            },
            query: TextEdit::default(),
            line: Line::default(),
            highlight: 0,
            last: String::new(),
            suggestions: RefCell::new(None),
            projects: RefCell::new(None),
            ranking: RefCell::new(None),
        }
    }
    pub(in crate::view) fn search(&self) -> bool {
        matches!(self.menu, Menu::All | Menu::Projects)
    }
    fn index(&self, len: usize) -> usize {
        if self.last != self.query.text {
            0
        } else {
            self.highlight.min(len.saturating_sub(1))
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Action {
    Space(Tab),
    Home,
    Project(u64),
    Recent(PathBuf),
    Asset(Target),
    Token(&'static str),
    Thread(String),
    Comments,
    References,
    Comment(String),
    Ask,
    NewThread,
    Draft(String),
    New,
    Open,
    Save,
    CopyProject,
    Settings(Section),
    Close,
    Tool(Tool),
    Import,
    ImportTokens,
    Material,
    Undo,
    Redo,
    Zoom(bool),
    Fit,
    FitSelection,
    Focus,
    ToggleRail,
    Enter,
    Group(bool),
    Layout(bool),
    Inspect,
    Duplicate,
    Reflect(bool),
    Rotate90(bool),
    Arrange(bool, bool),
    Rename,
    Wrap,
    Tidy,
    Swap,
    MatchWidth,
    CopyCss,
    CopyDeepLink,
    Paste,
    Copy,
    Delete,
    Mono,
    Panel(&'static str),
    Category(usize),
    Preset(usize),
    Mode,
    AddPhoto,
    NextFrame,
    BoardMode(bool),
    Files,
    Pair,
    Local,
    Render,
    Export,
    Format(&'static str),
    Output(&'static str),
    Slate(bool),
    Motion,
    Guide,
    McpManual,
}
use Action::*;

#[derive(Clone)]
struct Item {
    key: String,
    name: String,
    detail: String,
    kind: Filter,
    icon: &'static str,
    hint: String,
    action: Action,
}
fn item(
    key: impl Into<String>,
    name: impl Into<String>,
    icon: &'static str,
    hint: impl Into<String>,
    action: Action,
) -> Item {
    let hint = hint.into();
    let hint = if cfg!(target_os = "macos") {
        hint.replace("Mod ", "⌘ ").replace("Shift ", "⇧ ")
    } else {
        hint.replace("Mod ", "Ctrl ")
    };
    Item {
        key: key.into(),
        name: name.into(),
        icon,
        hint,
        detail: String::new(),
        kind: Filter::Actions,
        action,
    }
}
impl Item {
    fn meta(mut self, kind: Filter, detail: impl Into<String>) -> Self {
        self.kind = kind;
        self.detail = detail.into();
        self
    }
}
pub(in crate::view) const SPACES: [(Tab, &str, &str); 6] = [
    (Tab::Design, "Design", CANVAS),
    (Tab::System, "Design system", SWATCHES),
    (Tab::Mood, "Moodboard", IMAGES),
    (Tab::Exports, "Exports", EXPORT),
    (Tab::Versions, "Versions", HISTORY),
    (Tab::Flows, "Flows", FLOWS),
];
pub(in crate::view) const SECTIONS: [(&str, &str); 7] = [
    ("Color", SWATCHES),
    ("Type", LETTER),
    ("Layout", RAIL),
    ("Modes", COPY),
    ("Shader", EYE),
    ("Motion", HISTORY),
    ("3D", DIAMOND),
];
pub(in crate::view) const FORMATS: [(&str, &str); 14] = [
    ("svg", "SVG"),
    ("png", "PNG"),
    ("webp", "WebP"),
    ("jpg", "JPEG"),
    ("mov", "ProRes 4444"),
    ("mp4", "MP4"),
    ("gif", "GIF"),
    ("webm", "WebM"),
    ("pdf", "PDF"),
    ("html", "HTML"),
    ("deck_html", "Paged Deck HTML"),
    ("journey_html", "Journey HTML"),
    ("tsx", "Kit TSX"),
    ("json", "DTCG JSON"),
];

fn slate(s: &State) -> Vec<Item> {
    if !has_slate(s) {
        return vec![];
    }
    vec![
        item("slate-png", "Prepare Slate PNG", EXPORT, "", Slate(false)),
        item("slate-mov", "Prepare Slate MOV", EXPORT, "", Slate(true)),
    ]
}

fn workspaces() -> Vec<Item> {
    SPACES
        .iter()
        .enumerate()
        .map(|(i, &(tab, name, svg))| {
            item(
                format!("tab-{tab:?}"),
                name,
                svg,
                format!("Mod {}", i + 1),
                Space(tab),
            )
        })
        .collect()
}
fn tools() -> Vec<Item> {
    [
        (Tool::Move, "Move", CURSOR, "V"),
        (Tool::Direct, "Direct", DIRECT_CURSOR, "A"),
        (Tool::Scale, "Scale", SCALE, "K"),
        (Tool::Hand, "Hand", HAND, "H"),
        (Tool::Frame, "Frame", FRAME, "F"),
        (Tool::Rect, "Square", RECTANGLE, "R"),
        (Tool::Ellipse, "Circle", CIRCLE, "O"),
        (Tool::Line, "Line", LINE, "L"),
        (Tool::Triangle, "Triangle", TRIANGLE, ""),
        (Tool::Diamond, "Diamond", DIAMOND, ""),
        (Tool::Pen, "Pen", NIB, "P"),
        (Tool::Text, "Text", LETTER, "T"),
    ]
    .into_iter()
    .map(|(mode, key, svg, hint)| item(key, mode.title(), svg, hint, Action::Tool(mode)))
    .collect()
}
fn categories() -> Vec<Item> {
    let mut v = SECTIONS
        .iter()
        .enumerate()
        .map(|(i, &(name, svg))| item(format!("section-{i}"), name, svg, "", Category(i)))
        .collect::<Vec<_>>();
    v.push(item("section-7", "Import tokens", IMPORT, "", ImportTokens));
    v
}
fn presets_list() -> Vec<Item> {
    presets()
        .iter()
        .enumerate()
        .map(|(i, p)| {
            item(
                format!("look-{i}"),
                format!("Apply {}", p.name),
                SWATCHES,
                "",
                Preset(i),
            )
        })
        .collect()
}
fn formats(pick: bool) -> Vec<Item> {
    FORMATS
        .iter()
        .map(|&(key, name)| {
            item(
                key,
                if pick {
                    name.into()
                } else {
                    format!("Export {name}")
                },
                EXPORT,
                if matches!(key, "deck_html" | "journey_html") {
                    "html"
                } else {
                    key
                },
                if pick { Format(key) } else { Output(key) },
            )
        })
        .collect()
}
fn board() -> Vec<Item> {
    vec![
        item("bank", "Reference bank", BANK, "", References),
        item("board-0", "Reference images", IMAGES, "", BoardMode(false)),
        item("board-1", "Specimens", CANVAS, "", BoardMode(true)),
        item("pin", "Add images", PLUS, "", AddPhoto),
        item("mood-next", "Next frame", FRAME, "", NextFrame),
        item("mood-mode", "Switch mode", SWATCHES, "", Mode),
        item("references", "Show saved files", FOLDER, "", Files),
        item(
            "mood-edit",
            "Edit tokens",
            SWATCHES,
            "Mod 2",
            Space(Tab::System),
        ),
    ]
}
fn zoom_items() -> Vec<Item> {
    vec![
        item("fit", "Fit canvas", FIT, "Shift 1", Fit),
        item(
            "fit-selection",
            "Zoom to selection",
            SEARCH,
            "Shift 2",
            FitSelection,
        ),
        item("in", "Zoom in", PLUS, "+", Zoom(true)),
        item("out", "Zoom out", SEARCH, "−", Zoom(false)),
    ]
}

fn contextual(s: &State) -> Vec<Item> {
    let e = &s.editor;
    let ask = item("ask", "Ask about selection", THREADS, "", Ask);
    let export = item("svg", "Export selection", EXPORT, "Mod Shift E", Export);
    let mut v = Vec::new();
    if sequence::pair(e).is_some() {
        v.push(item("animate", "Preview motion", HISTORY, "", Motion));
    }
    let ids = e.selection();
    let group = matches!(e.current(), Some(Target::Group(_)));
    if ids.is_empty() {
        v.extend([
            item(
                "add-frame",
                "Draw frame",
                FRAME,
                "F",
                Action::Tool(Tool::Frame),
            ),
            item(
                "add-text",
                "Add text",
                LETTER,
                "T",
                Action::Tool(Tool::Text),
            ),
            item("import", "Import SVG", IMPORT, "", Import),
            item("paste", "Paste", COPY, "Mod V", Paste),
            item("fit", "Fit canvas", FIT, "Shift 1", Fit),
            item("ask", "Ask here", THREADS, "", Ask),
        ]);
        return v;
    }
    let frame = ids.len() == 1 && e.scene.nodes[ids[0]].is_frame();
    let flow = frame && e.scene.nodes[ids[0]].flow.is_some();
    if frame || group {
        v.push(item(
            "inside",
            if frame { "Enter frame" } else { "Enter group" },
            CURSOR,
            "Enter",
            Enter,
        ));
    }
    if group {
        v.push(item("ungroup", "Ungroup", RAIL, "Mod Shift G", Group(true)))
    }
    if !frame && !group && ids.len() > 1 && ids.iter().all(|i| !e.scene.nodes[*i].is_frame()) {
        v.push(item(
            "group",
            "Group selection",
            RAIL,
            "Mod G",
            Group(false),
        ));
    }
    if frame || ids.iter().all(|i| !e.scene.nodes[*i].is_frame()) {
        v.push(item(
            "auto-layout",
            if flow {
                "Remove auto layout"
            } else {
                "Auto layout"
            },
            RAIL,
            if flow { "Alt Shift A" } else { "Shift A" },
            Layout(flow),
        ));
    }
    if !frame && ids.len() == 1 {
        v.push(item(
            "gradient",
            "Edit gradient",
            SWATCHES,
            "",
            Panel("gradient"),
        ));
        v.push(item("finish", "Layer finish", EYE, "", Panel("finish")));
    }
    if ids.len() >= 2 {
        v.push(item("tidy", "Tidy spacing", RAIL, "", Tidy));
        if ids.len() == 2 {
            v.push(item("swap", "Swap positions", COPY, "", Swap));
        }
        v.push(item("match-w", "Match width", RAIL, "", MatchWidth));
    }
    if e.current().is_some() {
        v.push(item("rename", "Rename", LETTER, "F2", Rename));
    }
    v.extend([
        ask,
        item("duplicate", "Duplicate", COPY, "Mod D", Duplicate),
        item("flip-h", "Flip horizontal", RAIL, "Shift H", Reflect(true)),
        item("flip-v", "Flip vertical", RAIL, "Shift V", Reflect(false)),
        item("rot-cw", "Rotate 90° CW", HISTORY, "", Rotate90(true)),
        item("rot-ccw", "Rotate 90° CCW", HISTORY, "", Rotate90(false)),
        item("bring-front", "Bring to front", RAIL, "Mod ]", Arrange(true, true)),
        item("bring-fwd", "Bring forward", RAIL, "]", Arrange(true, false)),
        item("send-back", "Send backward", RAIL, "[", Arrange(false, false)),
        item("send-bottom", "Send to back", RAIL, "Mod [", Arrange(false, true)),
        item("copy", "Copy", COPY, "Mod C", Copy),
        item("copy-css", "Copy CSS", COPY, "Mod Shift C", CopyCss),
        item("copy-deep-link", "Copy deep link", COPY, "", CopyDeepLink),
        item("inspect", "Inspect for Kit", SLIDERS, "Shift D", Inspect),
        export,
        item("delete", "Delete", CLOSE, "Del", Delete),
    ]);
    v
}

fn recent_projects(s: &State) -> Vec<Item> {
    let mut out = vec![
        item("new", "New project", PLUS, "Mod N", New).meta(Filter::Projects, ""),
        item("open", "Open project", FOLDER, "Mod O", Open).meta(Filter::Projects, ""),
    ];
    for (_, p) in tabs(s) {
        let label = title(&p.editor.file);
        let detail = if s.tab_id == p.tab_id {
            "Current".to_owned()
        } else if p.editor.changed || p.dirty() {
            "Unsaved".to_owned()
        } else {
            "Open".to_owned()
        };
        out.push(
            item(
                format!("project-{}", p.tab_id),
                label,
                FOLDER,
                "",
                Project(p.tab_id),
            )
            .meta(
                Filter::Projects,
                format!(
                    "{detail} · {}",
                    p.editor.file.parent().unwrap_or(Path::new("")).display()
                ),
            ),
        );
    }
    for (i, p) in s.shell.prefs.recent.iter().enumerate() {
        if !tabs(s).any(|(_, q)| q.editor.file == *p) {
            out.push(
                item(
                    format!("recent-{i}"),
                    title(p),
                    HISTORY,
                    "",
                    Recent(p.clone()),
                )
                .meta(
                    Filter::Projects,
                    format!("Recent · {}", p.parent().unwrap_or(Path::new("")).display()),
                ),
            );
        }
    }
    out
}
fn meta_catalog(s: &State, menu: Menu, suggestions: bool) -> Vec<Item> {
    let e = &s.editor;
    match menu {
        Menu::Spaces => return workspaces(),
        Menu::Shapes => {
            return tools()
                .into_iter()
                .filter(|it| {
                    matches!(
                        it.action,
                        Action::Tool(
                            Tool::Rect | Tool::Ellipse | Tool::Line | Tool::Triangle | Tool::Diamond
                        )
                    )
                })
                .collect()
        }
        Menu::Context(_) => return contextual(s),
        Menu::Appearance => return presets_list(),
        Menu::Formats => return formats(true),
        Menu::Board => return board(),
        Menu::Zoom => return zoom_items(),
        Menu::Files => {
            return vec![
                item("save", "Save version", SAVE, "Mod S", Save),
                item("save-copy", "Save a copy", COPY, "Mod Shift S", CopyProject),
                item("close-project", "Close project", CLOSE, "Mod W", Close),
            ];
        }
        Menu::Projects | Menu::All => {}
    }
    let empty = suggestions;
    let mut out = Vec::new();
    {
        let mut actions = match e.tab {
            Tab::Design => contextual(s),
            Tab::System => categories(),
            Tab::Mood => board(),
            Tab::Flows => vec![
                item(
                    "export-journey",
                    "Export Journey HTML",
                    EXPORT,
                    "html",
                    Output("journey_html"),
                ),
            ],
            Tab::Versions => vec![
                item(
                    "copy-project",
                    "Save a copy",
                    COPY,
                    "Mod Shift S",
                    CopyProject,
                ),
                item("save", "Save version", SAVE, "Mod S", Save),
            ],
            Tab::Exports => slate(s),
        };
        let new_thread = item(
            "new-thread",
            format!("New thread in {}", title(&e.file)),
            THREADS,
            "Mod Shift N",
            NewThread,
        );
        if empty && e.tab == Tab::Design {
            actions.insert(0, new_thread);
        } else {
            actions.push(new_thread);
        }
        actions.extend([
            item("comments","Comments",COMMENTS,"C",Comments),
            item("bank","Reference bank",BANK,"",References),
            item("save", "Save version", SAVE, "Mod S", Save),
            item("save-copy", "Save a copy", COPY, "Mod Shift S", CopyProject),
            item("import", "Import SVG", IMPORT, "", Import),
            item(
                "settings",
                "Settings",
                SLIDERS,
                "Mod ,",
                Settings(Section::Canvas),
            ),
            item("home", "First screen", CANVAS, "", Home),
            item("shortcut-guide", "Keyboard shortcuts", RAIL, "?", Guide),
            item("mcp-manual", "Open MCP Manual", SEARCH, "", McpManual),
            item("focus", "Toggle focus mode", FIT, "Mod .", Focus),
            item("rail", "Toggle sidebar", RAIL, "Mod \\", ToggleRail),
            item("undo", "Undo", UNDO, "Mod Z", Undo),
            item("redo", "Redo", REDO, "Mod Shift Z", Redo),
            item(
                "mono",
                if e.mono {
                    "Show finishes"
                } else {
                    "Silhouette"
                },
                EYE,
                "",
                Mono,
            ),
            item("modes", "Switch token mode", SWATCHES, "", Mode),
            item(
                "live",
                if e.session.is_some() {
                    "Leave local session"
                } else {
                    "Join local session"
                },
                DEVICES,
                "",
                Local,
            ),
            item("close-project", "Close project", CLOSE, "Mod W", Close),
        ]);
        actions.extend(slate(s));
        if has_pairing(s) {
            actions.push(item(
                "pair",
                if e.peer.is_some() {
                    "Disconnect paired device"
                } else if cfg!(windows) {
                    "Share with Mac"
                } else {
                    "Join PC"
                },
                DEVICES,
                "",
                Pair,
            ));
        }
        if !cfg!(windows) && e.peer.is_some() {
            actions.push(item("offload", "Render on PC", DEVICES, "", Render));
        }
        if e.sel.is_some() {
            actions.extend([
                item(
                    "import-material",
                    "Import WGSL shader",
                    IMPORT,
                    "",
                    Material,
                ),
                item("inspect", "Inspect for Kit", SLIDERS, "Shift D", Inspect),
                item(
                    "frame-selection",
                    "Frame selection",
                    FRAME,
                    "Shift F",
                    Wrap,
                ),
                item("gradient", "Edit gradient", SWATCHES, "", Panel("gradient")),
                item("blend", "Blend mode", EYE, "", Panel("blend")),
                item("arrange", "Arrange layers", RAIL, "", Panel("arrange")),
            ]);
        }
        actions.extend(workspaces());
        actions.extend(tools());
        actions.extend(zoom_items());
        actions.extend(formats(false));
        actions.extend(categories());
        actions.extend(presets_list());
        actions.extend(board());
        actions.extend(display::SECTIONS.iter().map(|&(section, name, ico, info)| {
            item(
                format!("prefs-{section:?}"),
                format!("Settings · {name}"),
                ico,
                "",
                Settings(section),
            )
            .meta(Filter::Actions, info)
        }));
        for a in actions {
            if !out
                .iter()
                .any(|existing: &Item| existing.action == a.action)
            {
                out.push(a)
            }
        }
        if empty {
            out.sort_by_key(|a| {
                e.page
                    .recent
                    .iter()
                    .position(|r| r == &a.action)
                    .unwrap_or(1000)
            });
        }
    }
    if suggestions {
        // The blank palette is a small, contextual shelf. Defer artwork indexing
        // until a query or filter actually needs it.
        out.retain(|i|!matches!(i.action, Delete | Close | Pair | Local));
        out.truncate(12);
        return out;
    }
    out.extend(recent_projects(s));
    let project = title(&e.file);
    for (i,entry) in e.page.comments.log.all().iter().rev().enumerate(){
        if entry.resolved.is_some(){continue;}
        let id=entry.parent.as_deref().unwrap_or(&entry.id);
        out.push(item(format!("annotation-{i}"),entry.text.chars().take(120).collect::<String>(),COMMENTS,"",Comment(id.to_string()))
            .meta(Filter::Threads,format!("Comment · {}",entry.author)));
    }
    {
        for (i, (k, t)) in e.page.book.list().enumerate() {
            out.push(
                item(format!("thread-{i}"), t, THREADS, "", Thread(k.into()))
                    .meta(Filter::Threads, project.clone()),
            );
        }
    }
    {
        for role in REQUIRED_PALETTE {
            out.push(
                item(format!("token-{role}"), role, SWATCHES, "", Token(role)).meta(
                    Filter::Tokens,
                    format!("{} · {project}", s.pack().palette.get(role).unwrap_or("")),
                ),
            )
        }
        for role in REQUIRED_TYPE_ROLES {
            let Some(ty) = s.pack().typography.role(role) else {continue};
            out.push(
                item(format!("type-{role}"), role, LETTER, "", Token(role))
                    .meta(Filter::Tokens, format!("{} · {project}", ty.family)),
            );
        }
    }
    out
}

const WARM_CHUNK: usize = 256;

struct StampHasher(u64);
impl StampHasher {
    #[inline]
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }
    #[inline]
    fn mix(&mut self, v: u64) {
        self.0 = (self.0 ^ v).wrapping_mul(0x100000001b3);
    }
    #[inline]
    fn write_bytes_fast(&mut self, bytes: &[u8]) {
        self.mix(bytes.len() as u64);
        let mut chunks = bytes.chunks_exact(8);
        for c in &mut chunks {
            self.mix(u64::from_le_bytes(c.try_into().unwrap()));
        }
        let rem = chunks.remainder();
        if !rem.is_empty() {
            let mut tail = [0u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.mix(u64::from_le_bytes(tail));
        }
    }
}
impl Hasher for StampHasher {
    #[inline]
    fn finish(&self) -> u64 {
        let mut x = self.0;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51afd7ed558ccd);
        x ^= x >> 33;
        x
    }
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        self.write_bytes_fast(bytes);
    }
    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.mix(i as u64);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.mix(i as u64);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
}

fn hash_action(a: &Action, h: &mut StampHasher) {
    std::mem::discriminant(a).hash(h);
    match a {
        Space(tab) => std::mem::discriminant(tab).hash(h),
        Project(id) => id.hash(h),
        Recent(path) => path.hash(h),
        Asset(target) => target.hash(h),
        Token(s) | Panel(s) | Format(s) | Output(s) => s.hash(h),
        Thread(s) | Comment(s) | Draft(s) => s.hash(h),
        Settings(sec) => std::mem::discriminant(sec).hash(h),
        Tool(t) => std::mem::discriminant(t).hash(h),
        Zoom(b) | Group(b) | Layout(b) | BoardMode(b) | Slate(b) => b.hash(h),
        Category(i) | Preset(i) => i.hash(h),
        _ => {}
    }
}

fn scene_stamp(e: &editor::Editor) -> u64 {
    use slotmap::Key as _;
    let mut h = StampHasher::new();
    if let Some(name) = e.file.parent().and_then(Path::file_name) {
        name.hash(&mut h);
    }
    h.mix(e.scene.order.len() as u64);
    let mut last_parent: Option<(crate::scene::Id, u64)> = None;
    for &id in &e.scene.order {
        h.mix(id.data().as_ffi());
        let n = &e.scene.nodes[id];
        h.write_bytes_fast(n.label().as_bytes());
        let flags = (n.is_frame() as u64)
            | ((n.text.is_some() as u64) << 1)
            | ((n.parent.is_some() as u64) << 2)
            | ((n.groups.len() as u64) << 3);
        h.mix(flags);
        if let Some(pid) = n.parent {
            let parent_hash = match last_parent {
                Some((cached_id, cached_hash)) if cached_id == pid => cached_hash,
                _ => {
                    let mut ph = StampHasher::new();
                    ph.mix(pid.data().as_ffi());
                    if let Some(parent) = e.scene.nodes.get(pid) {
                        ph.write_bytes_fast(parent.label().as_bytes());
                    }
                    let finished = ph.finish();
                    last_parent = Some((pid, finished));
                    finished
                }
            };
            h.mix(parent_hash);
        }
        if !n.groups.is_empty() {
            for g in &n.groups {
                h.write_bytes_fast(g.id.as_bytes());
                h.write_bytes_fast(g.name.as_bytes());
            }
        }
    }
    h.mix(e.scene.media_refs.len() as u64);
    for photo in &e.scene.media_refs {
        h.write_bytes_fast(photo.title.as_bytes());
    }
    h.finish()
}

fn meta_stamp(s: &State, menu: Menu) -> u64 {
    let mut h = StampHasher::new();
    let e = &s.editor;
    std::mem::discriminant(&menu).hash(&mut h);
    s.tab_id.hash(&mut h);
    std::mem::discriminant(&e.tab).hash(&mut h);
    e.file.hash(&mut h);
    e.sel.is_some().hash(&mut h);
    let ids = e.selection();
    ids.len().hash(&mut h);
    for &id in &ids {
        id.hash(&mut h);
        if let Some(n) = e.scene.nodes.get(id) {
            n.is_frame().hash(&mut h);
            n.flow.is_some().hash(&mut h);
            n.label().hash(&mut h);
        }
    }
    e.current().hash(&mut h);
    sequence::pair(e).is_some().hash(&mut h);
    e.mono.hash(&mut h);
    e.peer.is_some().hash(&mut h);
    has_slate(s).hash(&mut h);
    has_pairing(s).hash(&mut h);
    e.session.is_some().hash(&mut h);
    e.pending.is_some().hash(&mut h);
    e.page.recent.len().hash(&mut h);
    for a in &e.page.recent {
        hash_action(a, &mut h);
    }
    tab_count(s).hash(&mut h);
    for (_, p) in tabs(s) {
        p.tab_id.hash(&mut h);
        p.editor.file.hash(&mut h);
        p.editor.changed.hash(&mut h);
        p.dirty().hash(&mut h);
    }
    s.shell.prefs.recent.len().hash(&mut h);
    for path in &s.shell.prefs.recent {
        path.hash(&mut h);
    }
    for entry in e.page.comments.log.all() {
        if entry.resolved.is_some() {
            continue;
        }
        entry.id.hash(&mut h);
        entry.parent.hash(&mut h);
        entry.author.hash(&mut h);
        entry.text.hash(&mut h);
    }
    for (k, t) in e.page.book.list() {
        k.hash(&mut h);
        t.hash(&mut h);
    }
    let pack = s.pack();
    for role in REQUIRED_PALETTE {
        pack.palette.get(role).unwrap_or("").hash(&mut h);
    }
    for role in REQUIRED_TYPE_ROLES {
        pack.typography
            .role(role)
            .map(|ty| ty.family.as_str())
            .hash(&mut h);
    }
    h.finish()
}

struct IndexedSlice {
    items: Vec<Item>,
    entries: Vec<fuzzy::Entry>,
}

fn make_entry(i: &Item) -> fuzzy::Entry {
    fuzzy::Entry::new(&i.name, &i.detail, &i.hint, synonyms(&i.action))
}

struct SceneBuilder {
    target_stamp: u64,
    project: String,
    cursor: usize,
    seen_groups: HashSet<String>,
    items: Vec<Item>,
    entries: Vec<fuzzy::Entry>,
}

impl SceneBuilder {
    fn new(e: &editor::Editor, target_stamp: u64) -> Self {
        let cap = e.scene.order.len() + e.scene.media_refs.len();
        Self {
            target_stamp,
            project: title(&e.file),
            cursor: 0,
            seen_groups: HashSet::new(),
            items: Vec::with_capacity(cap),
            entries: Vec::with_capacity(cap),
        }
    }

    fn push(&mut self, it: Item) {
        self.entries.push(make_entry(&it));
        self.items.push(it);
    }

    /// Processes up to `limit` scene nodes. Returns `true` when the entire scene
    /// (including `media_refs`) has been indexed.
    fn step(&mut self, e: &editor::Editor, limit: usize) -> bool {
        let total = e.scene.order.len();
        let end = self.cursor.saturating_add(limit).min(total);
        let project = self.project.clone();
        for idx in self.cursor..end {
            let id = e.scene.order[total - 1 - idx];
            let n = &e.scene.nodes[id];
            let frame = n
                .parent
                .and_then(|pid| e.scene.nodes.get(pid))
                .map(|p| p.label())
                .unwrap_or("");
            let mut lineage = frame.to_string();
            for g in &n.groups {
                if self.seen_groups.insert(g.id.clone()) {
                    let detail = if lineage.is_empty() {
                        format!("Group · {project}")
                    } else {
                        format!("Group · {lineage}")
                    };
                    self.push(
                        item(
                            format!("group-{}", g.id),
                            &g.name,
                            RAIL,
                            "",
                            Asset(Target::Group(g.id.clone())),
                        )
                        .meta(Filter::Assets, detail),
                    );
                }
                if !lineage.is_empty() {
                    lineage.push_str(" / ");
                }
                lineage.extend(g.name.chars().take(64));
            }
            let ty = if n.is_frame() {
                "Frame"
            } else if n.text.is_some() {
                "Text"
            } else {
                "Layer"
            };
            let detail = if lineage.is_empty() {
                format!("{ty} · {project}")
            } else {
                format!("{ty} · {lineage}")
            };
            self.push(
                item(
                    format!("layer-{id:?}"),
                    n.label(),
                    if n.is_frame() {
                        FRAME
                    } else if n.text.is_some() {
                        LETTER
                    } else {
                        CANVAS
                    },
                    "",
                    Asset(Target::Layer(id)),
                )
                .meta(Filter::Assets, detail),
            );
        }
        self.cursor = end;
        if self.cursor >= total {
            for (i, photo) in e.scene.media_refs.iter().enumerate() {
                self.push(
                    item(
                        format!("ref-{i}"),
                        &photo.title,
                        IMAGES,
                        "",
                        BoardMode(false),
                    )
                    .meta(Filter::Assets, format!("Moodboard · {project}")),
                );
            }
            true
        } else {
            false
        }
    }

    fn finish(self) -> IndexedSlice {
        IndexedSlice {
            items: self.items,
            entries: self.entries,
        }
    }
}

#[derive(Default)]
pub(super) struct WarmIndex {
    meta_stamp: u64,
    meta: Option<Arc<IndexedSlice>>,
    scene_stamp: u64,
    scene: Option<Arc<IndexedSlice>>,
    builder: Option<SceneBuilder>,
}

impl WarmIndex {
    fn ensure_meta(&mut self, s: &State, menu: Menu, stamp: u64) -> Arc<IndexedSlice> {
        if let Some(meta) = &self.meta
            && self.meta_stamp == stamp
        {
            return meta.clone();
        }
        let items = meta_catalog(s, menu, false);
        let entries = items.iter().map(make_entry).collect();
        let slice = Arc::new(IndexedSlice { items, entries });
        self.meta_stamp = stamp;
        self.meta = Some(slice.clone());
        slice
    }

    fn ensure_scene(&mut self, e: &editor::Editor, stamp: u64) -> Arc<IndexedSlice> {
        if let Some(scene) = &self.scene
            && self.scene_stamp == stamp
        {
            self.builder = None;
            return scene.clone();
        }
        let mut builder = match self.builder.take() {
            Some(b) if b.target_stamp == stamp => b,
            _ => SceneBuilder::new(e, stamp),
        };
        builder.step(e, usize::MAX);
        let slice = Arc::new(builder.finish());
        self.scene_stamp = stamp;
        self.scene = Some(slice.clone());
        slice
    }

    /// Advances idle warming by `chunk` nodes. Returns `true` if more ticks are needed.
    fn warm_step(&mut self, e: &editor::Editor, stamp: u64, chunk: usize) -> bool {
        if self.scene.is_some() && self.scene_stamp == stamp {
            self.builder = None;
            return false;
        }
        if self
            .builder
            .as_ref()
            .is_none_or(|b| b.target_stamp != stamp)
        {
            self.builder = Some(SceneBuilder::new(e, stamp));
        }
        let done = self.builder.as_mut().unwrap().step(e, chunk);
        if done {
            let built = self.builder.take().unwrap().finish();
            self.scene_stamp = stamp;
            self.scene = Some(Arc::new(built));
            false
        } else {
            true
        }
    }
}

struct Ranking {
    meta_stamp: u64,
    scene_stamp: u64,
    raw: String,
    filter: Filter,
    indices: Vec<usize>,
    ask: Option<Item>,
}
struct Rows {
    meta: Option<Arc<IndexedSlice>>,
    scene: Option<Arc<IndexedSlice>>,
    flat: Option<Arc<Vec<Item>>>,
    ranked: Option<Arc<Ranking>>,
}
impl Rows {
    fn len(&self) -> usize {
        self.ranked.as_ref().map_or_else(
            || self.flat.as_deref().map_or(0, Vec::len),
            |r| r.indices.len() + usize::from(r.ask.is_some()),
        )
    }
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
    fn get(&self, index: usize) -> Option<&Item> {
        match &self.ranked {
            None => self.flat.as_deref()?.get(index),
            Some(r) if index == r.indices.len() => r.ask.as_ref(),
            Some(r) => {
                let idx = *r.indices.get(index)?;
                let meta_len = self.meta.as_deref().map_or(0, |m| m.items.len());
                if idx < meta_len {
                    self.meta.as_deref()?.items.get(idx)
                } else {
                    self.scene.as_deref()?.items.get(idx - meta_len)
                }
            }
        }
    }
    #[cfg(test)]
    fn iter(&self) -> impl Iterator<Item = &Item> {
        (0..self.len()).filter_map(|i| self.get(i))
    }
}
fn synonyms(a:&Action)->&'static str{
    match a{
        Space(Tab::System)=>"variables design tokens brand styles",
        Space(Tab::Mood)=>"mood board stylescape inspiration references",
        Space(Tab::Flows)=>"flows user journey wireframe captures",
        Space(Tab::Versions)=>"history rollback revisions restore branches",
        Space(Tab::Exports)=>"export history downloads files",
        Space(Tab::Design)=>"workspace artboard canvas draw",
        Home=>"start welcome resume recents home first screen",
        Settings(Section::Canvas)=>"preferences options",
        Settings(Section::Devices)=>"pair devices tailscale collaborate render",
        Guide=>"hotkeys keymap keyboard commands",
        McpManual=>"mcp manual docs reference tools ops help",
        Layout(_)=>"autolayout flex stack spacing",
        Panel("blend")=>"mix blending",
        Panel("finish")=>"material shader",
        Ask|NewThread=>"agent ai chat request assist",
        Output("mov")=>"quicktime alpha video",
        Output("deck_html")=>"deck slides presentation paged html pdf",
        Output("journey_html")=>"journey user flow wireframe html captures",
        Output("tsx")=>"react component code",
        Output("json")=>"design tokens",
        Tool(Tool::Text)=>"type font typography",
        Tool(Tool::Rect)=>"rectangle box",
        Tool(Tool::Ellipse)=>"oval circle",
        FitSelection=>"center focus selection",
        Reflect(_)=>"flip mirror reflect horizontal vertical transform",
        Rotate90(_)=>"rotate turn 90 degrees transform",
        Arrange(_,_)=>"z-order front back forward backward layer order",
        Category(1)=>"font typography typeface",
        Category(0)=>"palette colour swatches",
        _=>"",
    }
}

fn choices(s: &State, p: &Popup) -> Rows {
    if !p.line.looking() {
        return Rows {
            meta: None,
            scene: None,
            flat: None,
            ranked: None,
        };
    }
    let raw = p.query.text.trim();
    let menu = !p.search();
    let m_stamp = meta_stamp(s, p.menu);
    if menu || (raw.is_empty() && p.filter == Filter::All) {
        let mut cache = p.suggestions.borrow_mut();
        let items = match &*cache {
            Some((stamp, items)) if *stamp == m_stamp => items.clone(),
            _ => {
                let built = Arc::new(meta_catalog(s, p.menu, true));
                *cache = Some((m_stamp, built.clone()));
                built
            }
        };
        return Rows {
            meta: None,
            scene: None,
            flat: Some(items),
            ranked: None,
        };
    }
    if raw.is_empty() && p.filter == Filter::Projects {
        let mut cache = p.projects.borrow_mut();
        let items = match &*cache {
            Some((stamp, items)) if *stamp == m_stamp => items.clone(),
            _ => {
                let built = Arc::new(recent_projects(s));
                *cache = Some((m_stamp, built.clone()));
                built
            }
        };
        return Rows {
            meta: None,
            scene: None,
            flat: Some(items),
            ranked: None,
        };
    }
    let needs_meta = p.filter != Filter::Assets;
    let needs_scene = matches!(p.filter, Filter::All | Filter::Assets);
    let s_stamp = if needs_scene {
        scene_stamp(&s.editor)
    } else {
        0
    };
    let (meta, scene) = {
        let mut warm = s.editor.page.index.borrow_mut();
        let meta = needs_meta.then(|| warm.ensure_meta(s, p.menu, m_stamp));
        let scene = needs_scene.then(|| warm.ensure_scene(&s.editor, s_stamp));
        (meta, scene)
    };
    let mut cached = p.ranking.borrow_mut();
    if let Some(r) = &*cached
        && r.meta_stamp == m_stamp
        && r.scene_stamp == s_stamp
        && r.raw == raw
        && r.filter == p.filter
    {
        return Rows {
            meta,
            scene,
            flat: None,
            ranked: Some(r.clone()),
        };
    }
    let request = raw
        .strip_prefix('@')
        .or_else(|| raw.strip_prefix("ask "))
        .map(str::trim);
    let ask_text = request.unwrap_or(raw);
    let can_ask = p.filter == Filter::All && !ask_text.is_empty() && s.editor.pending.is_none();
    let query = fuzzy::Query::new(raw);
    let mut ranked = Vec::new();
    const TOP_SEARCH_RESULTS: usize = 96;
    if !(can_ask && request.is_some()) {
        let raw_lower = (!query.is_empty()).then(|| raw.to_lowercase());
        let meta_len = meta.as_deref().map_or(0, |m| m.items.len());
        if let Some(m) = meta.as_deref() {
            for (offset, (choice, entry)) in m.items.iter().zip(&m.entries).enumerate() {
                if p.filter != Filter::All && p.filter != choice.kind {
                    continue;
                }
                if let Some(rl) = &raw_lower
                    && matches!(choice.action, Delete | Close)
                    && !choice.name.to_lowercase().starts_with(rl)
                {
                    continue;
                }
                if let Some(score) = query.score(entry) {
                    ranked.push((std::cmp::Reverse(score), offset));
                }
            }
        }
        if let Some(sc) = scene.as_deref() {
            // Every scene entry belongs to Filter::Assets and is never a destructive Delete/Close action.
            for (offset, entry) in sc.entries.iter().enumerate() {
                if let Some(score) = query.score(entry) {
                    ranked.push((std::cmp::Reverse(score), meta_len + offset));
                }
            }
        }
        if !query.is_empty() {
            if ranked.len() > TOP_SEARCH_RESULTS {
                ranked.select_nth_unstable(TOP_SEARCH_RESULTS);
                ranked.truncate(TOP_SEARCH_RESULTS);
            }
            ranked.sort_unstable();
        }
    }
    let ask = can_ask.then(|| {
        item(
            "ask-query",
            "Ask about this",
            THREADS,
            "Mod Enter",
            Draft(ask_text.to_string()),
        )
        .meta(
            Filter::Actions,
            s.editor
                .selection_name()
                .unwrap_or_else(|| "Current selection".into()),
        )
    });
    let r = Arc::new(Ranking {
        meta_stamp: m_stamp,
        scene_stamp: s_stamp,
        raw: raw.to_string(),
        filter: p.filter,
        indices: ranked.into_iter().map(|(_, i)| i).collect(),
        ask,
    });
    *cached = Some(r.clone());
    Rows {
        meta,
        scene,
        flat: None,
        ranked: Some(r),
    }
}

pub(in crate::view) fn show(s: &mut State, menu: Menu, tx: &mut Tx) {
    if !movable(s) {
        return;
    }
    s.editor.park();
    bank::minimize(s);
    let mut popup = Popup::new(menu);
    popup.line.owner=s.tab_id;
    popup.line.scope=s.editor.selection();
    if popup.search() {
        tx.focus("command-query", false);
    } else {
        tx.blur();
    }
    s.shell.popup = Some(popup);
    tx.instant();
}
/// Links the selected layer on the current page by its uid, or its label when it has none.
fn copy_layer_link(s: &mut State, tx: &mut Tx) {
    let Some(id) = s.editor.sel.filter(|id| s.editor.scene.nodes.contains_key(*id)) else {
        editor::report(s, Err("Select a layer to copy its deep link".into()));
        return;
    };
    let n = &s.editor.scene.nodes[id];
    let uid = n.uid.clone().unwrap_or_else(|| n.label().to_owned());
    let page = s.editor.page.pages.active.clone();
    let link = crate::recent::DeepLink { page: Some(&page), node: Some(&uid), ..Default::default() };
    project::copy_deep_link(s, &link, tx);
}

pub(in crate::view) fn context(s: &mut State, at: [f32; 2], tx: &mut Tx) {
    show(s, Menu::Context(at), tx)
}
fn design(s: &mut State) {
    s.shell.settings = false;
    s.shell.home.open = false;
    if s.editor.tab != Tab::Design {
        workspace::switch(s, Tab::Design);
    }
}
fn execute(s: &mut State, a: Action, tx: &mut Tx) {
    dismiss(s, tx);
    if s.editor.tab == Tab::Design && s.editor.branch_preview.is_some()
        && matches!(a, Tool(_) | Import | ImportTokens | Material | Undo | Redo | Enter |
            Group(_) | Layout(_) | Duplicate | Reflect(_) | Rotate90(_) | Arrange(_,_) |
            Rename | Wrap | Tidy | Swap | MatchWidth | Paste | Delete | Mono | AddPhoto | Preset(_)) {
        s.status = "Return to Main to edit".into();
        return;
    }
    if !movable(s) {
        return;
    }
    if !matches!(
        a,
        Project(_)
            | Draft(_)
            | New
            | Open
            | Recent(_)
            | Asset(_)
            | Thread(_)
            | Comment(_)
            | Token(_)
            | Delete
            | Close
            | Pair
            | Local
            | Preset(_)
            | CopyProject
    ) {
        let recent = &mut s.editor.page.recent;
        recent.retain(|v| v != &a);
        recent.insert(0, a.clone());
        recent.truncate(4);
    }
    if !matches!(a,Settings(_)){s.shell.settings=false;}
    if !matches!(a,Home|Close|New|Open|Recent(_)|Settings(_)) && !s.shell.no_tabs {s.shell.home.open=false;}
    if s.shell.no_tabs && !matches!(a, Home | Close | New | Open | Recent(_) | Settings(_)) {
        s.shell.home.open = true;
        return;
    }
    match a {
        Space(tab) => {
            s.shell.settings = false;
            workspace::switch(s, tab)
        }
        Home => home::open(s, tx),
        Project(id) => {
            let index = tabs(s).find(|(_, p)| p.tab_id == id).map(|v| v.0);
            if let Some(i) = index {
                activate(s, i);
            }
        }
        Recent(file) => {
            if let Err(err) = open_path(s, file, false) {
                editor::report(s, Err(err))
            }
        }
        New => editor::choose(s, true),
        Open => editor::choose(s, false),
        Save => editor::save(s),
        Close => close_active(s, tx),
        CopyProject => project::save_copy(s),
        Settings(id) => section(s, id, tx),
        Draft(text) => compose(s,false,&text,None,tx),
        NewThread => {
            design(s);
            threads::start(s, tx)
        }
        Ask => {
            design(s);
            if !s.editor.ask {
                threads::toggle(s, tx)
            } else {
                tx.focus("input", false)
            }
        }
        Comments=>{design(s);comments::toggle(s,tx)}
        References=>{bank::open(s,tx)}
        Comment(k)=>{design(s);comments::open(s,&k,tx)}
        Thread(k) => {
            design(s);
            threads::resume(s, &k, tx)
        }
        Token(role) => {
            s.shell.settings = false;
            workspace::switch(s, Tab::System);
            if REQUIRED_PALETTE.contains(&role) {
                s.role = role;
                s.editor.hex = TextEdit::default();
                s.editor.category = 0
            } else {
                s.editor.category = 1;
                s.status = format!("Type · {role}")
            }
        }
        Asset(target) => {
            let valid = match &target {
                Target::Layer(id) => s.editor.scene.nodes.contains_key(*id),
                Target::Group(id) => !s.editor.scene.group_members(id).is_empty(),
            };
            if valid {
                design(s);
                s.editor.focus_target(target);
                s.editor.page.threads = false;
            }
        }
        Tool(t) => {
            design(s);
            s.editor.set_tool(t);
        }
        Enter => {
            design(s);
            s.editor.enter(false)
        }
        Inspect => {
            design(s);
            s.shell.focus_mode = false;
            s.editor.inspect()
        }
        Group(un) => {
            design(s);
            controls::group_action(s, un)
        }
        Layout(remove) => {
            design(s);
            let result = s.editor.apply_layout_shortcut(remove);
            editor::report(s, result)
        }
        Rename => {
            design(s);
            editor::Editor::rename_target(s, tx)
        }
        Duplicate => {
            design(s);
            let r = s.editor.duplicate_checked();
            editor::report(s, r)
        }
        Wrap => {
            design(s);
            let r = s.editor.frame_selected_checked();
            editor::report(s, r)
        }
        Tidy => {
            design(s);
            editor::layout::apply_tidy(s)
        }
        Swap => {
            design(s);
            editor::layout::apply_swap(s)
        }
        MatchWidth => {
            design(s);
            editor::layout::apply_match(s, true, false)
        }
        CopyCss => editor::layout::copy_css(s, tx),
        CopyDeepLink => copy_layer_link(s, tx),
        Copy => controls::copy(s, tx, false),
        Paste => {
            design(s);
            controls::paste(s, tx)
        }
        Delete => {
            let r = s.editor.delete_checked();
            editor::report(s, r)
        }
        Material => {
            design(s);
            editor::import_wgsl(s)
        }
        Import => {
            design(s);
            editor::import(s)
        }
        ImportTokens => editor::import_tokens(s),
        Undo | Redo => s.history(a == Redo),
        Zoom(up) => {
            design(s);
            s.editor.zoom_middle(if up { 1.25 } else { 0.8 })
        }
        Fit => {
            design(s);
            s.editor.reset()
        }
        FitSelection => {
            design(s);
            s.editor.zoom_selected()
        }
        Focus => {
            design(s);
            s.shell.focus_mode = !s.shell.focus_mode
        }
        ToggleRail => {
            design(s);
            s.shell.rail_hidden = !s.shell.rail_hidden;
        }
        Mono => {
            design(s);
            s.editor.mono = !s.editor.mono;
            sequence::refresh(s)
        }
        Category(cat) => {
            s.shell.settings = false;
            workspace::switch(s, Tab::System);
            s.editor.category = cat;
        }
        Preset(i) => s.preset(i),
        Mode => workspace::next_mode(s),
        Panel(name) => {
            design(s);
            s.shell.focus_mode = false;
            s.editor.show_panel(name)
        }
        BoardMode(show) => {
            s.shell.settings = false;
            workspace::switch(s, Tab::Mood);
            s.editor.specimens = show;
        }
        AddPhoto => {
            s.shell.settings = false;
            workspace::switch(s, Tab::Mood);
            s.editor.specimens = false;
            board::pin(s)
        }
        NextFrame => board::next_frame(s),
        Files => {
            if let Err(err) = crate::headless::reveal_path(
                s.editor
                    .file
                    .with_file_name(".atomic-generated")
                    .join("design-system.html")
                    .as_path(),
            ) {
                editor::report(s, Err(err.to_string()))
            }
        }
        Pair => peer::toggle(s),
        Local => editor::toggle(s),
        Render => peer::request(s),
        Motion => {
            design(s);
            if let Some(ids) = sequence::pair(&s.editor)
                && let Err(err) = sequence::begin(s, ids, 0)
            {
                editor::report(s, Err(err))
            }
        }
        Export => {
            s.editor.selected_only = s.editor.sel.is_some();
            workspace::switch(s, Tab::Exports)
        }
        Format(ext) => s.editor.page.format = ext.into(),
        Output(ext) => {
            if s.editor.tab != Tab::Exports {
                s.editor.selected_only = s.editor.sel.is_some()
            }
            editor::output_file(s, ext);
        }
        Slate(movie) => {
            if s.editor.tab != Tab::Exports {
                s.editor.selected_only = s.editor.sel.is_some()
            }
            workspace::prepare(s, movie)
        }
        Guide => {
            design(s);
            s.editor.shortcuts()
        }
        McpManual => open_mcp_manual(s),
        Reflect(h) => {
            design(s);
            let r = s.editor.reflect(h);
            editor::report(s, r);
        }
        Rotate90(cw) => {
            design(s);
            let r = s.editor.rotate_selection(if cw { 90.0 } else { -90.0 });
            editor::report(s, r);
        }
        Arrange(fwd, edge) => {
            design(s);
            s.editor.arrange(fwd, edge);
        }
    }
}
pub(super) fn poll(s: &mut State, tx: &mut Tx) -> bool {
    let dirty = runline::poll(s, tx);
    let typing = s
        .shell
        .popup
        .as_ref()
        .is_some_and(|p| !p.query.text.is_empty());
    if !s.editor.interacting() && !typing {
        let stamp = scene_stamp(&s.editor);
        let more = s
            .editor
            .page
            .index
            .borrow_mut()
            .warm_step(&s.editor, stamp, WARM_CHUNK);
        if more {
            tx.wake_after(Duration::from_millis(16));
        }
    }
    dirty
}
pub(in crate::view) fn compose(s:&mut State,act:bool,text:&str,comment:Option<String>,tx:&mut Tx){
    if !movable(s){return;}
    if s.editor.pending.is_some(){agent::review(s,tx);return;}
    design(s);
    show(s,Menu::All,tx);
    if let Some(p)=s.shell.popup.as_mut(){
        p.query=TextEdit::new(text);
        p.line.intent=if act{Intent::Act}else{Intent::Chat};
        p.line.comment=comment;
    }
}
pub(super) fn present(s:&mut State,act:bool){
    let mut p=Popup::new(Menu::All);
    p.line.intent=if act{Intent::Act}else{Intent::Chat};
    p.line.owner=s.tab_id;
    p.line.scope=s.editor.selection();
    p.query=TextEdit::new(if act{"Give this wave an alloy finish"}else{"Which colors are in use?"});
    s.shell.popup=Some(p);
}
fn select(s: &mut State, tx: &mut Tx) {
    if s.shell.popup.as_ref().is_some_and(|p|!p.line.looking()||p.line.recording.is_some()){runline::submit(s,tx);return;}
    let Some(p) = &s.shell.popup else { return };
    let rows = choices(s, p);
    let i = p.index(rows.len());
    if let Some(item) = rows.get(i) {
        execute(s, item.action.clone(), tx)
    }
}
fn step(s: &mut State, dir: isize, wrap: bool) {
    let Some(p) = &s.shell.popup else { return };
    let n = choices(s, p).len();
    if n == 0 {
        return;
    }
    let i = p.index(n);
    let p = s.shell.popup.as_mut().unwrap();
    p.last = p.query.text.clone();
    p.highlight = if wrap {
        (i as isize + dir).rem_euclid(n as isize) as usize
    } else {
        i.saturating_add_signed(dir).min(n - 1)
    };
}
fn filter(s: &mut State, f: Filter, tx: &mut Tx) {
    if let Some(p) = &mut s.shell.popup {
        p.filter = f;
        p.highlight = 0;
        tx.focus("command-query", false);
        tx.instant()
    }
}
pub(in crate::view) fn capture(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    if s.shell.popup.is_none() && bank::capture(s,k,tx) { return Some(true) }
    let ch = controls::shortcut_char(&k.key);
    let cmd = k.mods.cmd || matches!(k.key, Key::Command(_));
    let shift = k.mods.shift;
    let once = !tx.key_repeat();
    if cmd && !shift && ch == Some('k') && !k.mods.alt {
        if once {
            if s.shell.popup.as_ref().is_some_and(Popup::search) {
                dismiss(s, tx)
            } else {
                show(s, Menu::All, tx)
            }
        }
        return Some(true);
    }
    if let Some(p) = &s.shell.popup {
        let search = p.search();
        let tab = p.filter;
        match k.key {
            Key::Escape => if !runline::cancel_voice(s){dismiss(s, tx)},
            Key::Tab if search && (cmd||k.mods.ctrl||!p.line.looking())=>runline::cycle(s,shift,tx),
            Key::Left|Key::Right if search && k.mods.alt =>runline::cycle(s,k.key==Key::Left,tx),
            Key::Down => step(s, 1, true),
            Key::Up => step(s, -1, true),
            Key::Enter => {
                if once {
                    let query=p.query.text.trim();
                    if !p.line.looking()||p.line.recording.is_some(){runline::submit(s,tx);}
                    else if search && cmd && !query.is_empty(){
                        let text=query.strip_prefix('@').or_else(||query.strip_prefix("ask ")).unwrap_or(query).trim();
                        if !text.is_empty(){ execute(s,Draft(text.to_string()),tx); }
                    } else {
                        select(s, tx)
                    }
                }
            }
            Key::Tab if search => {
                let i = FILTERS.iter().position(|item| item.0 == tab).unwrap_or(0);
                filter(
                    s,
                    FILTERS[(i + if shift { FILTERS.len() - 1 } else { 1 }) % FILTERS.len()].0,
                    tx,
                )
            }
            Key::Tab => step(s, if shift { -1 } else { 1 }, true),
            _ => return Some(!search),
        }
        tx.instant();
        return Some(true);
    }
    if s.editor.help_open() {
        if k.key == Key::Escape {
            if !s.editor.keymap_query.text.is_empty() {
                s.editor.keymap_query = rune::TextEdit::default();
            } else {
                s.editor.set_help(false);
            }
            return Some(true);
        }
        let toggle_help = (cmd && ch == Some('/')) || k.key == Key::Function(1);
        if toggle_help {
            if once {
                s.editor.set_help(false);
            }
            return Some(true);
        }
        return Some(false);
    }
    let open_keymap = (cmd && !k.mods.alt && ch == Some('/'))
        || k.key == Key::Function(1)
        || (!tx.text_focused() && !cmd && !k.mods.alt && ch == Some('?'));
    if open_keymap {
        if once {
            s.editor.set_help(true);
            s.editor.keymap_query = rune::TextEdit::default();
            tx.focus("keymap-search", false);
        }
        return Some(true);
    }
    if comments::capture(s,k,tx){return Some(true);}
    let cycle_tab = k.key == Key::Tab && (k.mods.ctrl || cmd);
    if cycle_tab {
        if once{cycle(s,shift,tx)}
        return Some(true);
    }
    if cmd && !k.mods.alt {
        let action = match ch {
            Some(',') if !shift => Some(Settings(Section::Canvas)),
            Some('w') if !shift => Some(Close),
            Some('n') if shift => Some(NewThread),
            Some('n') => Some(New),
            Some('o') if !shift => Some(Open),
            Some('\\') if !s.shell.settings && !tx.text_focused() => Some(ToggleRail),
            Some('.') if !shift && !s.shell.settings && !tx.text_focused() => Some(Focus),
            _ => None,
        };
        if let Some(action) = action {
            if once {
                execute(s, action, tx)
            }
            return Some(true);
        }
    }
    if s.shell.settings {
        if k.key == Key::Escape {
            display::exit_settings(s, tx);
            return Some(true);
        }
        if cmd && ch == Some('f') {
            tx.focus("settings-query", false);
            return Some(true);
        }
        if k.key == Key::Enter && tx.focused() == Some("settings-query") {
            display::first_match(s, tx);
            return Some(true);
        }
        return Some(false);
    }
    if home::capture(s, k, tx) {
        return Some(true);
    }
    if !tx.text_focused() && s.editor.tab == Tab::Design {
        if shift && k.key == Key::Function(10) {
            let [w, h] = s.editor.viewport;
            context(
                s,
                [
                    if s.shell.rail_hidden || s.shell.focus_mode {
                        w / 2.
                    } else {
                        w / 2. + 189.
                    },
                    h / 2. + 42.,
                ],
                tx,
            );
            return Some(true);
        }
        if k.key == Key::Escape && s.shell.focus_mode && !s.editor.ask {
            s.shell.focus_mode = false;
            return Some(true);
        }
    }
    None
}
fn popup_anchor(p: &Popup, active_tab: &str, body: El, w: f32, h: f32, height: f32, width: f32, design: bool) -> El {
    use Menu::*;
    match p.menu {
        All | Projects if design => body.anchored("tool-rail", Side::Top, Align::Center, 9.),
        All | Projects => body.absolute((w - width) * 0.5, ((h - height) * 0.39).max(16.)),
        Context([x, y]) => body.absolute(
            (x + 3.).clamp(8., (w - width - 8.).max(8.)),
            (y + 4.).clamp(8., (h - height - 8.).max(8.)),
        ),
        other => {
            let (key, side) = match other {
                Spaces => ("spaces", Side::Bottom),
                Shapes => ("shapes", Side::Top),
                Formats => ("format", Side::Bottom),
                Board => ("board-menu", Side::Bottom),
                Appearance => ("presets", Side::Bottom),
                Zoom => ("zoom", Side::Bottom),
                Files => (active_tab, Side::Bottom),
                _ => unreachable!(),
            };
            body.anchored(key, side, Align::Center, 6.)
        }
    }
}

pub(super) fn dialog(s: &State, w: f32, h: f32) -> Option<El> {
    let p = s.shell.popup.as_ref()?;
    let rows = choices(s, p);
    let search = p.search();
    let index = p.index(rows.len());
    let row_height = if search { 41. } else { 34. };
    let max_rows = if search {
        if h < 800. { 7 } else { 9 }
    } else {
        14
    };
    let start = if search {
        index.saturating_sub(max_rows - 1)
    } else {
        0
    };
    let design = !s.shell.settings && !s.shell.home.open && !s.shell.focus_mode && s.editor.tab == Tab::Design;
    let width = if search {
        (w - 48.).min(568.)
    } else if matches!(p.menu, Menu::Context(_)) {
        268.
    } else {
        252.
    };
    let extra = if search { 188. } else { 14. };
    let height = if p.line.looking(){extra + row_height * rows.len().clamp(1, max_rows) as f32}else{211.} + if p.line.warning.is_some(){31.}else{0.};
    let mut body = col()
        .key("command-panel")
        .role("dialog")
        .label(if search { "Command search" } else { "Actions" })
        .w(width)
        .h(height)
        .px(7.)
        .py(7.)
        .radius(if search { 15. } else { 11. })
        .fill(c(0x191d22))
        .border(1., c(0x363c44))
        .shadow(8., 28., Color::BLACK.alpha(0.52))
        .hit()
        .on_wheel(|s: &mut State, v: rune::WheelEvent, tx| {
            if v.dy != 0. {
                step(s, if v.dy > 0. { -1 } else { 1 }, false);
                tx.instant();
            }
            true
        });
    body=chrome::arrive(s,body,if search { 5. } else { 2. });
    if search {
        let input = rune::text_input(&p.query, TextStyle::new(16., 480.))
            .key("command-query")
            .label(p.line.placeholder())
            .single_line()
            .min_w(0.)
            .grow(1.)
            .h(44.)
            .py(12.)
            .color(c(INK))
            .placeholder(p.line.placeholder(), c(0xb0bbc9))
            .on_edit_opt(|s: &mut State| s.shell.popup.as_mut().map(|p| &mut p.query))
            .on_submit(select);
        body = body.child(
            row()
                .h(46.)
                .px(12.)
                .radius(9.)
                .center_y()
                .gap(10.)
                .fill(c(0x242a30))
                .child(glyph(match p.line.intent{Intent::Find=>SEARCH,Intent::Chat=>THREADS,Intent::Act=>BRANCH},if p.line.looking(){DIM}else{0xff915e}))
                .child(input)
                .child(
                    el().key("dismiss-search")
                        .role("button")
                        .label("Close search")
                        .size(27., 27.)
                        .radius(6.)
                        .center()
                        .hover(c(EDGE))
                        .on_press(dismiss)
                        .child(glyph(CLOSE, DIM)),
                ),
        );
        if !p.line.looking(){ body=body.child(runline::hint(s,p)); }else{
        let mut filters = row().h(44.).center_y().gap(3.).px(3.);
        for (f, name) in FILTERS {
            let selected = p.filter == f;
            filters = filters.child(
                el().key(format!("filter-{name}"))
                    .role("button")
                    .label(name)
                    .h(28.)
                    .px(10.)
                    .radius(6.)
                    .center()
                    .fill(c(if selected { 0x313944 } else { 0x191d22 }))
                    .hover(c(0x333c46))
                    .on_press(move |s: &mut State, tx: &mut Tx| filter(s, f, tx))
                    .child(label(
                        name,
                        13.,
                        if selected { 630. } else { 500. },
                        if selected { INK } else { 0xb1bac3 },
                    )),
            );
        }
        let heading_text = if p.query.text.is_empty() && p.filter == Filter::All {
            if s.editor.page.recent.is_empty() {
                "Suggested"
            } else {
                "Recent and suggested"
            }
        } else if p.filter == Filter::Projects {
            "Projects"
        } else {
            "Results"
        };
        body = body.child(filters).child(
            row()
                .h(29.)
                .px(12.)
                .gap(8.)
                .center_y()
                .child(label(heading_text, 12., 570., 0xb4bdc7))
                .child(
                    label(format!(" ·  {}", title(&s.editor.file)), 12., 470., DIM)
                        .grow(1.)
                        .min_w(0.)
                        .truncate(),
                )
                .child(mono(
                    format!(
                        "{} / {}",
                        if rows.is_empty() { 0 } else { index + 1 },
                        rows.len()
                    ),
                    11.,
                    DIM,
                )),
        );
    }}
    if p.line.looking() && rows.is_empty() {
        body = body.child(
            label("No matches in this view", 14., 480., DIM)
                .pl(12.)
                .h(row_height),
        );
    }
    for i in start..rows.len().min(start+max_rows){
        let Some(choice)=rows.get(i) else{continue;};
        let chosen = i == index;
        let action = choice.action.clone();
        let key = if search {
            format!("command-{}", choice.key)
        } else {
            choice.key.clone()
        };
        let ink = if action == Delete {
            FAIL
        } else if chosen {
            0xf3f7ff
        } else {
            INK
        };
        let mut line = row()
            .key(key)
            .role("button")
            .label(&choice.name)
            .center_y()
            .px(11.)
            .gap(10.)
            .h(row_height)
            .radius(6.)
            .fill(c(if chosen { 0x2e496b } else { 0x191d22 }))
            .hover(c(0x303b47))
            .on_press(move |s: &mut State, tx: &mut Tx| execute(s, action.clone(), tx))
            .child(glyph(choice.icon, if chosen { 0xcde0fa } else { 0xabb6c3 }))
            .child(
                label(
                    &choice.name,
                    if search { 14. } else { 13. },
                    if chosen { 600. } else { 480. },
                    ink,
                )
                .min_w(0.)
                .grow(1.)
                .truncate(),
            );
        if !choice.detail.is_empty() {
            line = line.child(
                label(
                    &choice.detail,
                    12.,
                    470.,
                    if chosen { 0xd7e5f4 } else { DIM },
                )
                .max_w(216.)
                .truncate(),
            );
        }
        if !choice.hint.is_empty() {
            line = line.child(mono(
                &choice.hint,
                11.,
                if chosen { 0xd3e3f5 } else { 0xa8b2bc },
            ));
        }
        body = body.child(line);
    }
    if search {
        if let Some(warning)=&p.line.warning {
            body=body.child(label(warning,12.,540.,0xffb38e).px(9.).h(31.).truncate());
        }
        body = body.child(spacer().max_h(6.)).child(el().w_full().h(1.).fill(c(0x333941))).child(runline::footer(s,p));
    }
    let overlay = el()
        .key("popup-layer")
        .absolute(0., 0.)
        .w_full()
        .h_full()
        .child(
            el().key("popup-scrim")
                .absolute(0., 0.)
                .w_full()
                .h_full()
                .hit()
                .fill(Color::BLACK.alpha(if search { 0.20 } else { 0.001 }))
                .on_press(dismiss)
                .on_secondary_press(|s: &mut State, _, tx| dismiss(s, tx))
                .on_wheel(|_: &mut State, _, _| true)
                .on_magnify(|_: &mut State, _, _| true),
        )
        .child(popup_anchor(p, &super::tab_key(s.tab_id), body, w, h, height, width, design));
    Some(overlay)
}

#[cfg(test)]
mod search_timing {
    use super::*;
    use std::time::Instant;
    #[test]
    #[ignore="release-mode search response on the identity and a large synthetic project"]
    fn search_frame_cost(){
        let mut state=latency::identity();
        let dir=state.editor.file.parent().unwrap().to_path_buf();
        let queries=[
            ("symbl","Symbol"),("smbl","Symbol"),("nucels","Nucleus"),("ncls","Nucleus"),
            ("app icn","App icon"),("cpact","Compact"),("dsgn sys","Design system"),
            ("settigns","Settings"),("kybd sh","Keyboard shortcuts"),
            ("xprt png","Export PNG"),("slte mv","Prepare Slate MOV"),
            ("gradent","Edit gradient"),("accent","accent"),("ink","ink"),
            ("zoom sel","Zoom to selection"),("wrkspce",""),("moodbord","Moodboard"),
            ("fit","Fit canvas"),("new proj","New project"),("vrsons","Versions"),
        ];
        for large in [false,true] {
            if large {
                for i in 0..4096 {
                    state.editor.scene.add(crate::scene::Node::new(&format!("Plate {:02} • Layer {:04}",i%20,i),0.,0.));
                }
            }
            let mut opens=vec![];
            let mut first_key=vec![];
            let mut queries_us=vec![];
            let mut arrows=vec![];
            let prefix=if large {"4096"} else {"Identity"};
            for repeat in 0..15{
                let start=Instant::now();
                let mut p=Popup::new(Menu::All);
                std::hint::black_box(choices(&state,&p).len());
                if repeat>=2{opens.push(start.elapsed().as_micros());}
                let mut first=0;
                let mut top_three=0;
                let mut total=0;
                for (q,t) in queries {
                    p.query.text=q.into();
                    let start=Instant::now();
                    let rows=choices(&state,&p);
                    std::hint::black_box(rows.len());
                    if repeat>=2 {let us=start.elapsed().as_micros();if q=="symbl"{first_key.push(us);}else{queries_us.push(us);}}
                    if repeat==0 && !t.is_empty(){
                        total+=1;
                        first+=usize::from(rows.get(0).is_some_and(|v|v.name==t));
                        top_three+=usize::from(rows.iter().take(3).any(|v|v.name==t));
                        if !large {eprintln!("Query {q:?} → {:?} (want {t})",rows.iter().take(3).map(|v|v.name.as_str()).collect::<Vec<_>>());}
                    }
                    let start=Instant::now();
                    std::hint::black_box(choices(&state,&p).len());
                    if repeat>=2{arrows.push(start.elapsed().as_micros());}
                }
                if repeat==0{eprintln!("{prefix} top1 {first}/{total}, top3 {top_three}/{total}");}
            }
            latency::sample(&format!("{prefix} search open"),opens);
            latency::sample(&format!("{prefix} first query + index"),first_key);
            latency::sample(&format!("{prefix} matched queries"),queries_us);
            latency::sample(&format!("{prefix} unchanged queries"),arrows);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod warm_index_tests {
    use super::*;

    #[test]
    fn staleness_invalidation_across_scene_token_comment_tab_and_menu_changes() {
        let mut state = latency::identity();
        let dir = state.editor.file.parent().unwrap().to_path_buf();

        let mut p = Popup::new(Menu::All);
        p.query.text = "Upper wave".into();
        let rows = choices(&state, &p);
        assert!(rows.iter().any(|i| i.name == "Upper wave"));
        let scene_ptr_before = state
            .editor
            .page
            .index
            .borrow()
            .scene
            .as_ref()
            .unwrap()
            .clone();

        // Geometry-only edit must keep SceneIndex warm (zero rebuild).
        let wave_id = state
            .editor
            .scene
            .order
            .iter()
            .copied()
            .find(|&id| state.editor.scene.nodes[id].label() == "Upper wave")
            .unwrap();
        state.editor.scene.nodes[wave_id].x += 42.0;
        let _ = choices(&state, &p);
        let scene_ptr_after_move = state
            .editor
            .page
            .index
            .borrow()
            .scene
            .as_ref()
            .unwrap()
            .clone();
        assert!(Arc::ptr_eq(&scene_ptr_before, &scene_ptr_after_move));

        // Token change mid-popup invalidates MetaIndex & Ranking without rebuilding SceneIndex.
        state.doc.pack.palette.accent = "#123456".into();
        p.query.text = "accent".into();
        let rows = choices(&state, &p);
        assert!(
            rows.iter()
                .any(|i| i.name == "accent" && i.detail.contains("#123456")),
            "expected updated accent token detail mid-popup"
        );
        let scene_ptr_after_token = state
            .editor
            .page
            .index
            .borrow()
            .scene
            .as_ref()
            .unwrap()
            .clone();
        assert!(Arc::ptr_eq(&scene_ptr_before, &scene_ptr_after_token));

        // Scene rename mid-popup invalidates SceneIndex & Ranking.
        state.editor.scene.nodes[wave_id].name = "Renamed aurora".into();
        p.query.text = "Renamed aurora".into();
        let rows = choices(&state, &p);
        assert!(rows.iter().any(|i| i.action == Action::Asset(Target::Layer(wave_id)) && i.name == "Renamed aurora"));
        p.query.text = "Upper wave".into();
        let rows = choices(&state, &p);
        assert!(!rows.iter().any(|i| i.action == Action::Asset(Target::Layer(wave_id)) && i.name == "Upper wave"));

        // Scene add mid-popup invalidates SceneIndex & Ranking.
        state
            .editor
            .scene
            .add(crate::scene::Node::new("Nebula badge", 10., 20.));
        p.query.text = "Nebula badge".into();
        let rows = choices(&state, &p);
        assert!(rows.iter().any(|i| i.name == "Nebula badge"));

        // Comment post mid-popup invalidates MetaIndex & Ranking.
        comments::load(&mut state.editor);
        let project_id = state.editor.scene.project_id.clone();
        state
            .editor
            .page
            .comments
            .log
            .post(
                &dir,
                &project_id,
                "Cello",
                false,
                "Check kerning on hero",
                &[],
                [0., 0.],
                None,
                None,
            )
            .unwrap();
        p.query.text = "kerning".into();
        let rows = choices(&state, &p);
        assert!(rows.iter().any(|i| i.name.contains("Check kerning on hero")));

        // Selection & tab change mid-popup invalidate Popup.suggestions.
        let mut blank = Popup::new(Menu::All);
        state.editor.sel = None;
        state.editor.extra.clear();
        let design_rows = choices(&state, &blank);
        assert!(design_rows.iter().any(|i| i.name == "Draw frame"));
        let frame_id = state
            .editor
            .scene
            .order
            .iter()
            .copied()
            .find(|&id| state.editor.scene.nodes[id].is_frame())
            .unwrap();
        state.editor.sel = Some(frame_id);
        let selected_rows = choices(&state, &blank);
        assert!(selected_rows.iter().any(|i| i.name == "Enter frame"));
        assert!(!selected_rows.iter().any(|i| i.name == "Draw frame"));
        state.editor.tab = Tab::Exports;
        let export_rows = choices(&state, &blank);
        let private = ["Prepare Slate PNG", "Prepare Slate MOV", "Share with Mac", "Join PC"];
        assert!(!export_rows.iter().any(|i| private.contains(&i.name.as_str())));
        state.shell.setup = Setup { slate: true, pairing: true, hosted: true };
        let set_up_rows = choices(&state, &blank);
        assert_eq!(set_up_rows.iter().filter(|i| private[..2].contains(&i.name.as_str())).count(), 2);
        assert!(!export_rows.iter().any(|i| i.name == "Enter frame"));

        // Menu change invalidates meta_stamp and serves the right menu items.
        assert_ne!(
            meta_stamp(&state, Menu::Zoom),
            meta_stamp(&state, Menu::Files)
        );
        blank.menu = Menu::Zoom;
        let zoom_rows = choices(&state, &blank);
        assert!(zoom_rows.iter().any(|i| i.name == "Zoom in"));
        blank.menu = Menu::Files;
        let file_rows = choices(&state, &blank);
        assert!(file_rows.iter().any(|i| i.name == "Close project"));
        assert!(!file_rows.iter().any(|i| i.name == "Zoom in"));

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn chunked_warming_completion_and_mid_warm_suffix() {
        let mut state = latency::identity();
        let dir = state.editor.file.parent().unwrap().to_path_buf();

        for i in 0..600 {
            state.editor.scene.add(crate::scene::Node::new(
                &format!("ChunkLayer {:04}", i),
                0.,
                0.,
            ));
        }

        let stamp = scene_stamp(&state.editor);
        let mut ticks = 0usize;
        loop {
            ticks += 1;
            let more = state
                .editor
                .page
                .index
                .borrow_mut()
                .warm_step(&state.editor, stamp, WARM_CHUNK);
            if !more {
                break;
            }
            assert!(
                state.editor.page.index.borrow().scene.is_none(),
                "scene should not commit before final chunk"
            );
            assert!(ticks < 10, "warming should finish in 3 chunks");
        }
        assert!(ticks >= 3, "expected multi-tick chunked warming, got {ticks}");
        assert!(state.editor.page.index.borrow().builder.is_none());
        let warmed = state
            .editor
            .page
            .index
            .borrow()
            .scene
            .as_ref()
            .unwrap()
            .clone();

        let mut p = Popup::new(Menu::All);
        p.query.text = "ChunkLayer 0599".into();
        let rows = choices(&state, &p);
        assert_eq!(rows.get(0).map(|i| i.name.as_str()), Some("ChunkLayer 0599"));
        let after_query = state
            .editor
            .page
            .index
            .borrow()
            .scene
            .as_ref()
            .unwrap()
            .clone();
        assert!(Arc::ptr_eq(&warmed, &after_query));

        // Now invalidate and warm only 1 chunk (256 nodes), then query mid-warm.
        state
            .editor
            .scene
            .add(crate::scene::Node::new("TailLayer 9999", 0., 0.));
        let new_stamp = scene_stamp(&state.editor);
        assert_ne!(stamp, new_stamp);
        let more = state
            .editor
            .page
            .index
            .borrow_mut()
            .warm_step(&state.editor, new_stamp, WARM_CHUNK);
        assert!(more, "first chunk should leave remaining suffix");
        assert_eq!(
            state
                .editor
                .page
                .index
                .borrow()
                .builder
                .as_ref()
                .unwrap()
                .cursor,
            WARM_CHUNK
        );

        // choices() must finish only the remaining suffix and commit the full scene.
        p.query.text = "TailLayer 9999".into();
        let rows = choices(&state, &p);
        assert_eq!(rows.get(0).map(|i| i.name.as_str()), Some("TailLayer 9999"));
        assert!(state.editor.page.index.borrow().builder.is_none());
        assert_eq!(state.editor.page.index.borrow().scene_stamp, new_stamp);
        let committed_len = state
            .editor
            .page
            .index
            .borrow()
            .scene
            .as_ref()
            .unwrap()
            .items
            .len();
        assert_eq!(committed_len, warmed.items.len() + 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn top_k_search_preserves_exact_best_matches_on_large_scenes() {
        let mut state = latency::identity();
        let dir = state.editor.file.parent().unwrap().to_path_buf();
        for i in 0..800 {
            state.editor.scene.add(crate::scene::Node::new(
                &format!("Layer item {:04}", i),
                0.,
                0.,
            ));
        }
        state
            .editor
            .scene
            .add(crate::scene::Node::new("Layer", 0., 0.));

        let mut p = Popup::new(Menu::All);
        p.query.text = "Layer".into();
        let rows = choices(&state, &p);
        assert_eq!(rows.get(0).map(|i| i.name.as_str()), Some("Layer"));
        assert!(rows.len() <= 97, "top-K cap plus optional ask row, got {}", rows.len());

        let _ = std::fs::remove_dir_all(dir);
    }
}

#[cfg(test)]
mod mcp_manual_tests {
    use super::*;

    #[test]
    fn palette_finds_open_mcp_manual_and_the_help_settings_page() {
        let state = latency::identity();
        let dir = state.editor.file.parent().unwrap().to_path_buf();
        let mut p = Popup::new(Menu::All);
        for query in ["mcp manual", "Open MCP Manual", "ops reference"] {
            p.query.text = query.into();
            let rows = choices(&state, &p);
            assert!(
                rows.iter().any(|i| i.name == "Open MCP Manual" && i.action == McpManual),
                "{query:?} → {:?}",
                rows.iter().take(5).map(|i| i.name.as_str()).collect::<Vec<_>>()
            );
        }
        p.query.text = "help".into();
        let rows = choices(&state, &p);
        assert!(rows.iter().any(|i| i.name == "Settings · Help"));
        assert!(display::SECTIONS.iter().any(|&(id, name, _, hint)| {
            id == Section::Help && name == "Help" && hint.contains("mcp manual")
        }));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
