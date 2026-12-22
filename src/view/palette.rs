//! Searchable Cmd/Ctrl+K & `/` command/tool palette covering the 80% expandable surface.
//!
//! Provides a reusable data model (`PaletteState`, `PaletteItem`, `PaletteCategory`,
//! `SettingsCategory`) with case-insensitive multi-token filtering, keyboard navigation
//! (`Up`/`Down`/`Enter`/`Esc`), and a Rune overlay renderer.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SettingsCategory {
    General,
    Appearance,
    Canvas,
    Export,
    Agents,
    Libraries,
    Shortcuts,
}

impl SettingsCategory {
    #[cfg(test)]
    pub(crate) const ALL: &'static [SettingsCategory] = &[
        Self::General,
        Self::Appearance,
        Self::Canvas,
        Self::Export,
        Self::Agents,
        Self::Libraries,
        Self::Shortcuts,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::General => "Settings · General",
            Self::Appearance => "Settings · Appearance",
            Self::Canvas => "Settings · Canvas",
            Self::Export => "Settings · Export",
            Self::Agents => "Settings · Agents",
            Self::Libraries => "Settings · Libraries",
            Self::Shortcuts => "Settings · Shortcuts",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum PaletteCategory {
    Tools,
    Shaders,
    Exports,
    Components,
    Branches,
    Lint,
    Preview,
    Board,
    Flows,
    StyleEditor,
    Bank,
    Settings(SettingsCategory),
}

impl PaletteCategory {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Tools => "Tools",
            Self::Shaders => "Shaders",
            Self::Exports => "Exports",
            Self::Components => "Components",
            Self::Branches => "Branches",
            Self::Lint => "Lint",
            Self::Preview => "Preview",
            Self::Board => "Board",
            Self::Flows => "Flows",
            Self::StyleEditor => "Style Editor",
            Self::Bank => "Bank",
            Self::Settings(cat) => cat.label(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PaletteItem {
    pub id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub category: PaletteCategory,
    pub shortcut: Option<&'static str>,
    pub keywords: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaletteKey {
    Up,
    Down,
    Enter,
    Escape,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaletteOutcome {
    None,
    Moved(usize),
    Execute(&'static PaletteItem),
    Closed,
}

const CATALOG: &[PaletteItem] = &[
    // Tools
    PaletteItem {
        id: "tool.move",
        title: "Move tool",
        subtitle: "Select and transform layers on canvas",
        category: PaletteCategory::Tools,
        shortcut: Some("V"),
        keywords: "select cursor pointer transform",
    },
    PaletteItem {
        id: "tool.scale",
        title: "Scale tool",
        subtitle: "Scale frames and nested contents proportionally",
        category: PaletteCategory::Tools,
        shortcut: Some("K"),
        keywords: "scale proportional resize contents",
    },
    PaletteItem {
        id: "tool.frame",
        title: "Frame tool",
        subtitle: "Draw an artboard or layout container",
        category: PaletteCategory::Tools,
        shortcut: Some("F"),
        keywords: "artboard container section",
    },
    PaletteItem {
        id: "tool.rectangle",
        title: "Rectangle tool",
        subtitle: "Draw a vector rectangle shape",
        category: PaletteCategory::Tools,
        shortcut: Some("R"),
        keywords: "box square shape draw",
    },
    PaletteItem {
        id: "tool.ellipse",
        title: "Ellipse tool",
        subtitle: "Draw a circle or oval vector shape",
        category: PaletteCategory::Tools,
        shortcut: Some("O"),
        keywords: "circle oval shape draw",
    },
    PaletteItem {
        id: "tool.line",
        title: "Line tool",
        subtitle: "Draw a straight vector line (Shift snaps 45°)",
        category: PaletteCategory::Tools,
        shortcut: Some("L"),
        keywords: "line divider rule stroke draw",
    },
    PaletteItem {
        id: "tool.pen",
        title: "Pen tool",
        subtitle: "Plot custom Bezier vector paths",
        category: PaletteCategory::Tools,
        shortcut: Some("P"),
        keywords: "bezier path vector curve",
    },
    PaletteItem {
        id: "tool.text",
        title: "Text tool",
        subtitle: "Insert token-bound typography layer",
        category: PaletteCategory::Tools,
        shortcut: Some("T"),
        keywords: "type font heading copy",
    },
    PaletteItem {
        id: "tool.eyedropper",
        title: "Eyedropper",
        subtitle: "Sample a color directly from the canvas",
        category: PaletteCategory::Tools,
        shortcut: Some("I"),
        keywords: "color picker sample loupe swatch",
    },
    PaletteItem {
        id: "layer.outline_text",
        title: "Convert text to outlines",
        subtitle: "Flatten selected text layer(s) into editable vector paths",
        category: PaletteCategory::Tools,
        shortcut: Some("⇧⌘O"),
        keywords: "outline vectorize flatten text path",
    },
    PaletteItem {
        id: "tool.autolayout",
        title: "Toggle Auto Layout",
        subtitle: "Wrap or remove flex flow on selection",
        category: PaletteCategory::Tools,
        shortcut: Some("⇧ A"),
        keywords: "flow flex stack taffy",
    },
    // Shaders
    PaletteItem {
        id: "shader.light",
        title: "Aim directional light",
        subtitle: "Adjust Horizon specular angle interactively",
        category: PaletteCategory::Shaders,
        shortcut: Some("⌥ L"),
        keywords: "horizon specular lighting angle",
    },
    PaletteItem {
        id: "shader.rehearsal",
        title: "Rehearsal wheel",
        subtitle: "Audition saved shader moments",
        category: PaletteCategory::Shaders,
        shortcut: Some("M"),
        keywords: "horizon history moments finish",
    },
    PaletteItem {
        id: "shader.alloy",
        title: "Audition Alloy finish",
        subtitle: "Apply metallic GPU material shader",
        category: PaletteCategory::Shaders,
        shortcut: Some("1"),
        keywords: "material metal gpu surface",
    },
    PaletteItem {
        id: "shader.prism",
        title: "Audition Prism finish",
        subtitle: "Apply refractive glass GPU shader",
        category: PaletteCategory::Shaders,
        shortcut: Some("2"),
        keywords: "material glass refraction gpu",
    },
    PaletteItem {
        id: "shader.flare",
        title: "Audition Flare finish",
        subtitle: "Apply emissive optical flare shader",
        category: PaletteCategory::Shaders,
        shortcut: Some("3"),
        keywords: "material glow optical gpu",
    },
    // Exports
    PaletteItem {
        id: "export.canvas",
        title: "Export canvas…",
        subtitle: "Open Exports with the whole canvas chosen",
        category: PaletteCategory::Exports,
        shortcut: Some("Mod E"),
        keywords: "png svg html render save",
    },
    PaletteItem {
        id: "export.selection",
        title: "Export selection…",
        subtitle: "Open Exports with only the selected layers chosen",
        category: PaletteCategory::Exports,
        shortcut: Some("⇧ Mod E"),
        keywords: "png svg slice selection",
    },
    PaletteItem {
        id: "export.slate_mov",
        title: "Export Slate ProRes MOV",
        subtitle: "Render transparent ProRes 4444 overlay for video",
        category: PaletteCategory::Exports,
        shortcut: None,
        keywords: "video prores alpha overlay mov slate",
    },
    PaletteItem {
        id: "export.tokens",
        title: "Export design tokens (JSON)",
        subtitle: "Write DTCG style.json palette and type scale",
        category: PaletteCategory::Exports,
        shortcut: None,
        keywords: "dtcg style json tokens variables",
    },
    // Components & Vessels
    PaletteItem {
        id: "component.create",
        title: "Create component",
        subtitle: "Promote selection to a reusable component with slots",
        category: PaletteCategory::Components,
        shortcut: Some("Mod ⌥ K"),
        keywords: "master vessel props slots",
    },
    PaletteItem {
        id: "vessel.landing_poster",
        title: "Insert Landing Poster vessel",
        subtitle: "Open typographic statement + single focal CTA",
        category: PaletteCategory::Components,
        shortcut: None,
        keywords: "landing hero poster vessel section",
    },
    PaletteItem {
        id: "vessel.landing_data_field",
        title: "Insert Landing Data Field vessel",
        subtitle: "Centered question + wide viz zone + 2-col hairline strip",
        category: PaletteCategory::Components,
        shortcut: None,
        keywords: "landing benchmark data chart vessel",
    },
    PaletteItem {
        id: "vessel.landing_split_lab",
        title: "Insert Landing Split Lab vessel",
        subtitle: "Asymmetric 7/5 visual-left workbench + prose-right",
        category: PaletteCategory::Components,
        shortcut: None,
        keywords: "landing split workbench asymmetric vessel",
    },
    PaletteItem {
        id: "vessel.landing_panorama",
        title: "Insert Landing Panorama vessel",
        subtitle: "Full-bleed tonal band with horizontal timeline track",
        category: PaletteCategory::Components,
        shortcut: None,
        keywords: "landing panorama timeline band vessel",
    },
    PaletteItem {
        id: "vessel.landing_ledger",
        title: "Insert Landing Ledger vessel",
        subtitle: "4-column hairline ledger with zero cards + closing band",
        category: PaletteCategory::Components,
        shortcut: None,
        keywords: "landing ledger hairline columns closing vessel",
    },
    // Branches
    PaletteItem {
        id: "branches.open",
        title: "Versions & Agent Branches",
        subtitle: "Compare snapshots and review agent branch diffs",
        category: PaletteCategory::Branches,
        shortcut: Some("Mod 5"),
        keywords: "history diff merge review snapshot",
    },
    PaletteItem {
        id: "branches.sync_libraries",
        title: "Pull linked libraries",
        subtitle: "Sync styles, components, and references from linked folders",
        category: PaletteCategory::Branches,
        shortcut: None,
        keywords: "library sync tokens pull",
    },
    // Lint
    PaletteItem {
        id: "lint.xray",
        title: "Toggle X-Ray Lint overlay",
        subtitle: "Inspect contrast, clipping, pacing, and layout monotony on canvas",
        category: PaletteCategory::Lint,
        shortcut: Some("⇧ L"),
        keywords: "audit contrast wcag silhouette monotony wip",
    },
    PaletteItem {
        id: "lint.run",
        title: "Run structural lint check",
        subtitle: "Evaluate all frames against WCAG and anti-slop rules",
        category: PaletteCategory::Lint,
        shortcut: None,
        keywords: "check validate errors warnings",
    },
    // Preview
    PaletteItem {
        id: "preview.inspect",
        title: "Toggle Edit / Inspect mode",
        subtitle: "Switch between authoring and token/CSS inspection",
        category: PaletteCategory::Preview,
        shortcut: Some("⇧ D"),
        keywords: "code css specs inspect dev",
    },
    PaletteItem {
        id: "preview.zoom_fit",
        title: "Zoom to fit",
        subtitle: "Frame the entire canvas inside the viewport",
        category: PaletteCategory::Preview,
        shortcut: Some("⇧ 1"),
        keywords: "viewport fit center camera",
    },
    PaletteItem {
        id: "preview.actual_size",
        title: "Actual size (100%)",
        subtitle: "Reset viewport zoom to 1:1 pixels",
        category: PaletteCategory::Preview,
        shortcut: Some("⇧ 0"),
        keywords: "zoom reset 100%",
    },
    PaletteItem {
        id: "preview.focus",
        title: "Toggle Focus mode",
        subtitle: "Hide surrounding chrome for distraction-free review",
        category: PaletteCategory::Preview,
        shortcut: Some("Mod ."),
        keywords: "zen fullscreen hide chrome",
    },
    // Settings (7 T3-Code-style categories)
    PaletteItem {
        id: "settings.general",
        title: "General settings",
        subtitle: "Project defaults, autosave, and startup workspace",
        category: PaletteCategory::Settings(SettingsCategory::General),
        shortcut: Some("Mod ,"),
        keywords: "preferences general defaults autosave",
    },
    PaletteItem {
        id: "settings.appearance",
        title: "Appearance settings",
        subtitle: "Theme presets, UI density, and chrome contrast",
        category: PaletteCategory::Settings(SettingsCategory::Appearance),
        shortcut: None,
        keywords: "preferences theme dark light preset ui",
    },
    PaletteItem {
        id: "settings.canvas",
        title: "Canvas settings",
        subtitle: "Grid snapping, rulers, pixel preview, and safe areas",
        category: PaletteCategory::Settings(SettingsCategory::Canvas),
        shortcut: None,
        keywords: "preferences grid snap rulers pixel safe area",
    },
    PaletteItem {
        id: "settings.export",
        title: "Export settings",
        subtitle: "Preview browser and visual checks",
        category: PaletteCategory::Settings(SettingsCategory::Export),
        shortcut: None,
        keywords: "preferences scale prores png svg",
    },
    PaletteItem {
        id: "settings.agents",
        title: "Agents settings",
        subtitle: "MCP bridge, branch workflow, and model routing",
        category: PaletteCategory::Settings(SettingsCategory::Agents),
        shortcut: None,
        keywords: "preferences ai mcp agent models automation",
    },
    PaletteItem {
        id: "settings.libraries",
        title: "Libraries settings",
        subtitle: "Linked design-system folders and Taste Bank cache",
        category: PaletteCategory::Settings(SettingsCategory::Libraries),
        shortcut: None,
        keywords: "preferences library tokens taste bank sync",
    },
    PaletteItem {
        id: "settings.shortcuts",
        title: "Shortcuts settings",
        subtitle: "Browse and search the complete keyboard keymap",
        category: PaletteCategory::Settings(SettingsCategory::Shortcuts),
        shortcut: Some("Mod /"),
        keywords: "preferences keys keymap hotkeys bindings",
    },
    // Board (Moodboard whiteboard)
    PaletteItem {
        id: "board.open",
        title: "Open Moodboard",
        subtitle: "Switch to the freeform references & stickies whiteboard",
        category: PaletteCategory::Board,
        shortcut: Some("Mod 3"),
        keywords: "moodboard references whiteboard canvas",
    },
    PaletteItem {
        id: "board.sticky",
        title: "Board: Add Sticky note",
        subtitle: "Drop a new sticky note on the moodboard",
        category: PaletteCategory::Board,
        shortcut: Some("S"),
        keywords: "moodboard sticky note card",
    },
    PaletteItem {
        id: "board.section",
        title: "Board: Add Section",
        subtitle: "Group moodboard items into a labelled section",
        category: PaletteCategory::Board,
        shortcut: Some("G"),
        keywords: "moodboard section group frame",
    },
    PaletteItem {
        id: "board.connect",
        title: "Board: Connect items",
        subtitle: "Draw an arrow connector between moodboard nodes",
        category: PaletteCategory::Board,
        shortcut: Some("C"),
        keywords: "moodboard connector arrow link",
    },
    PaletteItem {
        id: "board.fit",
        title: "Board: Fit everything",
        subtitle: "Zoom the moodboard viewport to frame all items",
        category: PaletteCategory::Board,
        shortcut: Some("⇧ 1"),
        keywords: "moodboard zoom fit viewport",
    },
    // Flows
    PaletteItem {
        id: "flows.open",
        title: "Open Flows workspace",
        subtitle: "Inspect user journeys, captures, and branching paths",
        category: PaletteCategory::Flows,
        shortcut: Some("Mod 6"),
        keywords: "flows journey sitemap branches captures",
    },
    PaletteItem {
        id: "flows.add_frame",
        title: "Flows: Add Frame step",
        subtitle: "Insert a new frame step in the active flow graph",
        category: PaletteCategory::Flows,
        shortcut: None,
        keywords: "flows frame step screen",
    },
    PaletteItem {
        id: "flows.add_check",
        title: "Flows: Add Decision check",
        subtitle: "Insert a conditional branch check in the active flow",
        category: PaletteCategory::Flows,
        shortcut: None,
        keywords: "flows decision check branch",
    },
    PaletteItem {
        id: "flows.export_html",
        title: "Flows: Export Journey HTML",
        subtitle: "Export the interactive flow graph to standalone HTML",
        category: PaletteCategory::Flows,
        shortcut: None,
        keywords: "flows html export journey share",
    },
    // Style Editor
    PaletteItem {
        id: "style.open",
        title: "Open Style Editor",
        subtitle: "Edit style.json tokens, typography, motion, and finish",
        category: PaletteCategory::StyleEditor,
        shortcut: Some("Mod 2"),
        keywords: "style tokens system palette typography",
    },
    PaletteItem {
        id: "style.halation",
        title: "Style finish: Film Halation",
        subtitle: "Apply warm film halation shader finish to the style pack",
        category: PaletteCategory::StyleEditor,
        shortcut: None,
        keywords: "shader finish halation film style",
    },
    PaletteItem {
        id: "style.riso",
        title: "Style finish: Risograph",
        subtitle: "Apply risograph grain & ink-offset shader finish",
        category: PaletteCategory::StyleEditor,
        shortcut: None,
        keywords: "shader finish risograph print style",
    },
    PaletteItem {
        id: "style.crt",
        title: "Style finish: CRT Scan",
        subtitle: "Apply subtle CRT scanline shader finish",
        category: PaletteCategory::StyleEditor,
        shortcut: None,
        keywords: "shader finish crt scanline style",
    },
    PaletteItem {
        id: "style.ink_wash",
        title: "Style finish: Ink Wash",
        subtitle: "Apply organic ink wash shader finish",
        category: PaletteCategory::StyleEditor,
        shortcut: None,
        keywords: "shader finish ink wash paper style",
    },
    PaletteItem {
        id: "style.dither",
        title: "Style finish: Bayer Dither",
        subtitle: "Apply ordered Bayer dithering shader finish",
        category: PaletteCategory::StyleEditor,
        shortcut: None,
        keywords: "shader finish dither bayer style",
    },
    PaletteItem {
        id: "style.export_raea_baku",
        title: "Export style pack",
        subtitle: "Export validated style tokens and bundle JSON",
        category: PaletteCategory::StyleEditor,
        shortcut: None,
        keywords: "style export tokens bundle json",
    },
    // Taste Bank & Assistant
    PaletteItem {
        id: "bank.open",
        title: "Open Taste Bank",
        subtitle: "Browse pinned visual references and taste extractions",
        category: PaletteCategory::Bank,
        shortcut: None,
        keywords: "bank taste references inspiration",
    },
    PaletteItem {
        id: "agent.ask",
        title: "Ask about selection",
        subtitle: "Open the selection thread composer when an agent is active",
        category: PaletteCategory::Lint,
        shortcut: None,
        keywords: "ask agent selection thread prompt",
    },
    PaletteItem {
        id: "app.toggle_gaming_sleep",
        title: "Toggle Gaming / Sleep Mode",
        subtitle: "Release GPU memory and pause live shaders until you click Wake",
        category: PaletteCategory::Settings(SettingsCategory::General),
        shortcut: None,
        keywords: "gaming sleep gpu pause shader memory ram wake",
    },
    PaletteItem {
        id: "app.release_gpu_memory",
        title: "Free GPU & image cache now",
        subtitle: "Drop cached GPU renderer and decoded image cache immediately",
        category: PaletteCategory::Settings(SettingsCategory::General),
        shortcut: None,
        keywords: "gpu memory ram vram free release cache clear",
    },
    PaletteItem {
        id: "app.run_onboarding",
        title: "Run onboarding",
        subtitle: "Open the 4-step first-launch setup flow",
        category: PaletteCategory::Settings(SettingsCategory::General),
        shortcut: None,
        keywords: "onboarding setup welcome theme mcp gaming skills",
    },
    PaletteItem {
        id: "app.open_skills_folder",
        title: "Open skills folder",
        subtitle: "Reveal Atomic's editable Markdown skills folder",
        category: PaletteCategory::Settings(SettingsCategory::General),
        shortcut: None,
        keywords: "skills markdown folder mcp edit custom",
    },
];

#[cfg(test)]
pub(crate) fn catalog() -> &'static [PaletteItem] {
    CATALOG
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct PaletteState {
    pub open: bool,
    pub query: String,
    pub selected: usize,
    pub category_filter: Option<PaletteCategory>,
    /// Lists Slate commands. Set from what this computer has when the palette opens.
    pub slate: bool,
}

impl PaletteState {
    #[cfg(test)]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn open(&mut self, slate: bool) {
        self.open = true;
        self.slate = slate;
        self.query.clear();
        self.selected = 0;
        self.category_filter = None;
    }

    pub(crate) fn close(&mut self) {
        self.open = false;
        self.query.clear();
        self.selected = 0;
        self.category_filter = None;
    }

    pub(crate) fn set_query(&mut self, query: impl Into<String>) {
        self.query = query.into();
        let len = self.filtered_items().len();
        if len == 0 {
            self.selected = 0;
        } else if self.selected >= len {
            self.selected = len - 1;
        }
    }

    /// Case-insensitive multi-token substring filtering, ranking title matches ahead of subtitle/keyword matches.
    pub(crate) fn filtered_items(&self) -> Vec<&'static PaletteItem> {
        let tokens: Vec<String> = self
            .query
            .split_whitespace()
            .map(|t| t.to_ascii_lowercase())
            .collect();

        let mut scored: Vec<(u8, usize, &'static PaletteItem)> = CATALOG
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| {
                if !self.slate && item.id == "export.slate_mov" {
                    return None;
                }
                if let Some(cat) = self.category_filter
                    && item.category != cat
                {
                    return None;
                }
                if tokens.is_empty() {
                    return Some((0, idx, item));
                }
                let title = item.title.to_ascii_lowercase();
                let subtitle = item.subtitle.to_ascii_lowercase();
                let cat_label = item.category.label().to_ascii_lowercase();
                let keywords = item.keywords.to_ascii_lowercase();
                let shortcut = item
                    .shortcut
                    .map(|s| s.to_ascii_lowercase())
                    .unwrap_or_default();

                let mut all_match = true;
                let mut rank = 2u8;
                for tok in &tokens {
                    if title.starts_with(tok) {
                        rank = rank.min(0);
                    } else if title.contains(tok) {
                        rank = rank.min(1);
                    } else if subtitle.contains(tok)
                        || cat_label.contains(tok)
                        || keywords.contains(tok)
                        || shortcut.contains(tok)
                    {
                        // matched in secondary metadata
                    } else {
                        all_match = false;
                        break;
                    }
                }
                all_match.then_some((rank, idx, item))
            })
            .collect();

        scored.sort_by_key(|&(rank, idx, _)| (rank, idx));
        scored.into_iter().map(|(_, _, item)| item).collect()
    }

    pub(crate) fn select_next(&mut self) -> usize {
        let len = self.filtered_items().len();
        if len == 0 {
            self.selected = 0;
        } else {
            self.selected = (self.selected + 1) % len;
        }
        self.selected
    }

    pub(crate) fn select_prev(&mut self) -> usize {
        let len = self.filtered_items().len();
        if len == 0 {
            self.selected = 0;
        } else if self.selected == 0 {
            self.selected = len - 1;
        } else {
            self.selected -= 1;
        }
        self.selected
    }

    pub(crate) fn selected_item(&self) -> Option<&'static PaletteItem> {
        let items = self.filtered_items();
        items.get(self.selected).copied()
    }

    pub(crate) fn handle_key(&mut self, key: PaletteKey) -> PaletteOutcome {
        if !self.open {
            return PaletteOutcome::None;
        }
        match key {
            PaletteKey::Up => PaletteOutcome::Moved(self.select_prev()),
            PaletteKey::Down => PaletteOutcome::Moved(self.select_next()),
            PaletteKey::Enter => {
                if let Some(item) = self.selected_item() {
                    self.close();
                    PaletteOutcome::Execute(item)
                } else {
                    PaletteOutcome::None
                }
            }
            PaletteKey::Escape => {
                self.close();
                PaletteOutcome::Closed
            }
        }
    }
}

/// Dispatch a command palette item by ID.
pub(crate) fn execute(s: &mut State, id: &str, tx: &mut Tx) {
    use editor::controls::Tool;
    s.shell.palette.close();
    if s.shell.no_tabs && !id.starts_with("app.") && !id.starts_with("settings.") {
        s.status = "Open a project first".into();
        s.tone = Tone::Quiet;
        return;
    }
    if s.editor.tab == workspace::Tab::Design && s.editor.branch_preview.is_some()
        && (id.starts_with("tool.") || id.starts_with("layer.") || id.starts_with("component.")
            || (id.starts_with("style.") && id != "style.open"))
        || s.editor.branch_preview.is_some() && (id.starts_with("vessel.") || id.starts_with("shader.")) {
        s.status = "Return to Main to edit".into();
        return;
    }
    match id {
        "tool.move" => s.editor.set_tool(Tool::Move),
        "tool.direct" => s.editor.set_tool(Tool::Direct),
        "tool.scale" => s.editor.set_tool(Tool::Scale),
        "tool.frame" => s.editor.set_tool(Tool::Frame),
        "tool.rectangle" => s.editor.set_tool(Tool::Rect),
        "tool.ellipse" => s.editor.set_tool(Tool::Ellipse),
        "tool.line" => s.editor.set_tool(Tool::Line),
        "tool.pen" => s.editor.set_tool(Tool::Pen),
        "tool.text" => s.editor.set_tool(Tool::Text),
        "tool.eyedropper" => {
            s.editor.eyedropper = !s.editor.eyedropper;
            if !s.editor.eyedropper {
                s.editor.eyedropper_hex = None;
            }
        }
        "layer.outline_text" => {
            let pack = s.pack().clone();
            let r = s.editor.convert_text_to_outlines(&pack);
            editor::report(s, r);
        }
        "tool.autolayout" => editor::layout::change_flow(s, Some(crate::arrangement::Flow::default())),
        "shader.light" | "shader.rehearsal" | "shader.alloy" | "shader.prism" | "shader.flare" => {
            if s.editor.tab != workspace::Tab::Design {
                workspace::switch(s, workspace::Tab::Design);
            }
            match id {
                "shader.light" => editor::toggle_light(s),
                "shader.rehearsal" => editor::toggle_rehearsal(s, tx),
                "shader.alloy" => editor::audition_finish(s, crate::finish::Finish::Alloy),
                "shader.prism" => editor::audition_finish(s, crate::finish::Finish::Prism),
                _ => editor::audition_finish(s, crate::finish::Finish::Flare),
            }
        }
        "export.canvas" => {
            s.editor.selected_only = false;
            workspace::switch(s, workspace::Tab::Exports);
        }
        "export.selection" => {
            if s.editor.sel.is_some() {
                s.editor.selected_only = true;
                workspace::switch(s, workspace::Tab::Exports);
            } else {
                s.status = "Select the layers to export first".into();
                s.tone = Tone::Quiet;
            }
        }
        "export.slate_mov" => {
            workspace::switch(s, workspace::Tab::Exports);
            let via_pc = s.editor.peer.as_ref().is_some_and(|p| p.is_client());
            workspace::request_slate_guarded(s, true, via_pc);
        }
        "export.tokens" => editor::output_file(s, "json"),
        "vessel.landing_poster" => insert_vessel(s, "vessel-landing-poster", "Landing Poster"),
        "vessel.landing_data_field" => insert_vessel(s, "vessel-landing-data-field", "Landing Data Field"),
        "vessel.landing_split_lab" => insert_vessel(s, "vessel-landing-split-lab", "Landing Split Lab"),
        "vessel.landing_panorama" => insert_vessel(s, "vessel-landing-panorama", "Landing Panorama"),
        "vessel.landing_ledger" => insert_vessel(s, "vessel-landing-ledger", "Landing Ledger"),
        "branches.sync_libraries" => workspace::pull_libraries(s),
        "component.create" => editor::controls::create_component_action(s),
        "branches.open" => workspace::switch(s, workspace::Tab::Versions),
        "lint.xray" => {
            s.editor.xray_lint = !s.editor.xray_lint;
        }
        "lint.run" => {
            workspace::switch(s, workspace::Tab::Design);
            s.editor.xray_lint = true;
            let pack = s.pack().clone();
            s.editor.refresh_audit_now(&pack);
        }
        "preview.inspect" => {
            s.editor.inspect();
        }
        "preview.zoom_fit" => s.editor.zoom_selected(),
        "preview.actual_size" => {
            s.editor.z = 1.0;
        }
        "preview.focus" => {
            s.shell.focus_mode = !s.shell.focus_mode;
        }
        "board.open" => workspace::switch(s, workspace::Tab::Mood),
        "board.sticky" | "board.section" | "board.connect" | "board.fit" => board::command(s, id),
        "flows.open" => workspace::switch(s, workspace::Tab::Flows),
        "flows.add_frame" => flows::add_step(s, false),
        "flows.add_check" => flows::add_step(s, true),
        "flows.export_html" => editor::output_file(s, "journey_html"),
        "style.open" => workspace::switch(s, workspace::Tab::System),
        "style.halation" => s.apply(Nudge::SetShader(ShaderPreset::FilmHalation)),
        "style.riso" => s.apply(Nudge::SetShader(ShaderPreset::Risograph)),
        "style.crt" => s.apply(Nudge::SetShader(ShaderPreset::CrtScan)),
        "style.ink_wash" => s.apply(Nudge::SetShader(ShaderPreset::InkWash)),
        "style.dither" => s.apply(Nudge::SetShader(ShaderPreset::DitherBayer)),
        "style.export_raea_baku" => s.export(),
        "bank.open" => bank::open(s, tx),
        "agent.ask" => navigation::toggle_ask(s, tx),
        "settings.general" => navigation::open_settings_section(s, SettingsCategory::General, tx),
        "settings.appearance" => navigation::open_settings_section(s, SettingsCategory::Appearance, tx),
        "settings.canvas" => navigation::open_settings_section(s, SettingsCategory::Canvas, tx),
        "settings.export" => navigation::open_settings_section(s, SettingsCategory::Export, tx),
        "settings.agents" => navigation::open_settings_section(s, SettingsCategory::Agents, tx),
        "settings.libraries" => navigation::open_settings_section(s, SettingsCategory::Libraries, tx),
        "settings.shortcuts" => navigation::open_settings_section(s, SettingsCategory::Shortcuts, tx),
        "app.toggle_gaming_sleep" => {
            if s.shell.prefs.gaming_sleep_mode {
                navigation::wake_from_gaming_sleep(s);
            } else {
                navigation::enter_gaming_sleep(s);
            }
        }
        "app.release_gpu_memory" => navigation::release_gpu_memory_now(s),
        "app.run_onboarding" => onboarding::start(s),
        "app.open_skills_folder" => match crate::skills::skills_dir() {
            Ok(dir) => {
                let _ = crate::skills::list_skills();
                if let Err(err) = crate::headless::reveal_path(&dir) {
                    s.status = format!("Could not open skills folder: {err}");
                    s.tone = Tone::Bad;
                } else {
                    s.status = format!("Opened skills folder: {}", dir.display());
                    s.tone = Tone::Good;
                }
            }
            Err(err) => {
                s.status = format!("Could not resolve skills folder: {err}");
                s.tone = Tone::Bad;
            }
        },
        _ => {
            s.status = format!("This command is not available: {id}");
            s.tone = Tone::Bad;
        }
    }
    tx.instant();
}

fn insert_vessel(s: &mut State, id: &'static str, title: &'static str) {
    if s.editor.tab != workspace::Tab::Design {
        workspace::switch(s, workspace::Tab::Design);
    }
    editor::controls::insert_vessel_action(s, id, title);
}

/// Reusable Rune overlay view for the searchable 20/80 Command Palette.
pub(crate) fn overlay(state: &PaletteState, win_w: f32, win_h: f32) -> El {
    let items = state.filtered_items();
    let width = (win_w - 48.).clamp(440., 620.);
    let height = (win_h - 96.).clamp(300., 480.);
    let left = ((win_w - width) * 0.5).round().max(12.);
    let top = ((win_h - height) * 0.34).round().max(16.);

    let query_display = if state.query.is_empty() {
        label(
            "Search tools, shaders, exports, board, flows, settings…",
            13.5,
            460.,
            DIM,
        )
    } else {
        label(state.query.clone(), 13.5, 520., INK)
    };

    let search_bar = row()
        .h(38.)
        .px(12.)
        .gap(8.)
        .center_y()
        .radius(9.)
        .continuous_corners()
        .fill(c(RAISED))
        .border(1., c(chrome::MODAL_EDGE))
        .child(chrome::glyph(chrome::SEARCH, DIM))
        .child(query_display.grow(1.).min_w(0.).truncate())
        .child(mono(format!("{}/{}", items.len(), CATALOG.len() - usize::from(!state.slate)), 11.5, DIM))
        .child(
            mono(keymap::command_palette_keys(), 11.5, chrome::KBD_INK)
                .fill(c(chrome::KBD_BG))
                .px(6.)
                .py(2.)
                .radius(4.),
        );

    let mut list = col().grow(1.).min_h(0.).gap(3.).scroll(ScrollSpec::default());
    if items.is_empty() {
        list = list.child(
            row()
                .h(48.)
                .center_y()
                .px(10.)
                .child(label("No matching commands", 12.5, 480., DIM)),
        );
    } else {
        for (idx, item) in items.iter().enumerate() {
            let is_sel = idx == state.selected;
            let item_id = item.id;
            let mut item_row = row()
                .key(format!("palette-item-{}", item.id))
                .role("option")
                .label(item.title)
                .focusable(true)
                .h(40.)
                .px(10.)
                .gap(10.)
                .center_y()
                .radius(7.)
                .hover(c(HOVER))
                .on_press(move |s: &mut State, tx: &mut Tx| execute(s, item_id, tx))
                .child(
                    col()
                        .grow(1.)
                        .min_w(0.)
                        .gap(1.)
                        .child(label(item.title, 13., if is_sel { 600. } else { 520. }, INK).truncate())
                        .child(label(item.subtitle, 11.5, 460., DIM).truncate()),
                )
                .child(
                    label(item.category.label(), 11.5, 520., FAINT)
                        .px(6.)
                        .py(2.)
                        .radius(4.)
                        .fill(c(RAISED)),
                )
                .children(item.shortcut.map(|sc| {
                    mono(keymap::format_keys(sc), 11.5, chrome::KBD_INK)
                        .fill(c(chrome::KBD_BG))
                        .px(6.)
                        .py(2.)
                        .radius(4.)
                }));
            if is_sel {
                item_row = item_row.fill(c(chrome::SELECTED_ROW));
            }
            list = list.child(item_row);
        }
    }

    let modal = col()
        .key("command-palette")
        .role("dialog")
        .label("Command palette")
        .absolute(left, top)
        .w(width)
        .h(height)
        .px(16.)
        .py(14.)
        .gap(10.)
        .fill(c(chrome::MODAL_BG).alpha(0.95))
        .backdrop_blur(rune::BackdropBlur::new(16.0).saturate(1.3))
        .border(1., c(chrome::MODAL_EDGE))
        .shadow(12., 34., Color::BLACK.alpha(0.55))
        .radius(14.)
        .continuous_corners()
        .hit()
        .on_wheel(|_: &mut State, _, _| true)
        .child(search_bar)
        .child(list)
        .child(
            row()
                .center_y()
                .gap(10.)
                .child(
                    label(
                        "↑↓ Navigate  ·  Enter Run  ·  Esc Close",
                        11.5,
                        460.,
                        DIM,
                    )
                    .grow(1.),
                ),
        );

    el().absolute(0., 0.)
        .w(win_w)
        .h(win_h)
        .fill(Color::BLACK.alpha(0.32))
        .hit()
        .on_press(|s: &mut State, tx: &mut Tx| {
            s.shell.palette.close();
            tx.instant();
        })
        .child(modal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Scene;

    #[test]
    fn catalog_covers_all_core_and_seven_settings_categories() {
        let items = catalog();
        for cat in [
            PaletteCategory::Tools,
            PaletteCategory::Shaders,
            PaletteCategory::Exports,
            PaletteCategory::Components,
            PaletteCategory::Branches,
            PaletteCategory::Lint,
            PaletteCategory::Preview,
        ] {
            assert!(
                items.iter().any(|i| i.category == cat),
                "palette catalog missing category {:?}",
                cat
            );
        }
        assert_eq!(SettingsCategory::ALL.len(), 7);
        for &scat in SettingsCategory::ALL {
            assert!(
                items
                    .iter()
                    .any(|i| i.category == PaletteCategory::Settings(scat)),
                "palette catalog missing settings category {:?}",
                scat
            );
        }
    }

    #[test]
    fn filtering_is_case_insensitive_and_supports_multi_token_queries() {
        let mut st = PaletteState::new();
        st.open(false);
        assert_eq!(st.filtered_items().len(), catalog().len() - 1);
        st.set_query("slate");
        assert!(st.filtered_items().is_empty(), "no Slate commands without Slate");
        st.open(true);
        assert_eq!(st.filtered_items().len(), catalog().len());

        // Case-insensitive substring (ranks title match ahead of keyword-only match)
        st.set_query("PRORES");
        let prores = st.filtered_items();
        assert!(!prores.is_empty());
        assert_eq!(prores[0].id, "export.slate_mov");

        // Multi-token query spanning title + category/keywords
        st.set_query("settings agents");
        let agents = st.filtered_items();
        assert_eq!(agents.len(), 1);
        assert_eq!(agents[0].id, "settings.agents");

        // Landing vessel discovery via palette
        st.set_query("landing ledger");
        let ledger = st.filtered_items();
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger[0].id, "vessel.landing_ledger");

        // Unmatched query yields empty list cleanly
        st.set_query("zzz-no-match-xyz");
        assert!(st.filtered_items().is_empty());
        assert_eq!(st.selected_item(), None);
    }

    #[test]
    fn keyboard_navigation_wraps_executes_and_closes_on_escape() {
        let mut st = PaletteState::new();
        assert_eq!(st.handle_key(PaletteKey::Down), PaletteOutcome::None);

        st.open(false);
        st.set_query("audition material");
        let count = st.filtered_items().len();
        assert_eq!(count, 3);
        assert_eq!(st.selected, 0);

        // Up from 0 wraps to last item.
        assert_eq!(st.handle_key(PaletteKey::Up), PaletteOutcome::Moved(2));
        // Down from last wraps to 0.
        assert_eq!(st.handle_key(PaletteKey::Down), PaletteOutcome::Moved(0));
        // Down to 1, then Enter executes item 1 and closes.
        assert_eq!(st.handle_key(PaletteKey::Down), PaletteOutcome::Moved(1));
        let expected_id = st.filtered_items()[1].id;
        match st.handle_key(PaletteKey::Enter) {
            PaletteOutcome::Execute(item) => assert_eq!(item.id, expected_id),
            other => panic!("expected Execute, got {other:?}"),
        }
        assert!(!st.open);
        assert!(st.query.is_empty());

        // Escape closes and clears query.
        st.open(false);
        st.set_query("lint");
        assert_eq!(st.handle_key(PaletteKey::Escape), PaletteOutcome::Closed);
        assert!(!st.open);
        assert!(st.query.is_empty());
    }

    #[test]
    fn every_palette_entry_has_its_own_handler() {
        let source = include_str!("palette.rs").replace("\r\n", "\n");
        let start = source.find("pub(crate) fn execute(").unwrap();
        let handlers = &source[start..start + source[start..].find("\n}\n").unwrap()];
        for item in catalog() {
            assert!(
                handlers.contains(&format!("\"{}\" =>", item.id))
                    || handlers.contains(&format!("\"{}\" |", item.id)),
                "{} has no handler",
                item.id
            );
        }
    }

    #[test]
    fn commands_do_what_their_names_say() {
        let dir = std::env::temp_dir().join(format!("atomic-palette-run-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut state = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        editor::open(&mut state, dir.join("atomic.json")).unwrap();
        state.editor.scene = Scene::default();
        state.editor.sel = None;
        let art = state.editor.scene.add(crate::scene::Node::new("Circle", 0., 0.));
        state.editor.reset();
        let env = rune::Env { system_dark: true, scale: 1.0 };
        let mut rt = rune::Runtime::new(state, super::view, (1280.0, 820.0), env);
        rt.frame(0.0);
        let mut run = |id: &'static str, select: bool| {
            rt.update(|s, tx| {
                if select {
                    s.editor.select_ids(vec![art]);
                }
                execute(s, id, tx)
            });
            rt.frame(1.0 / 60.0);
            assert!(!s_failed(&rt.state), "{id}: {}", rt.state.status);
            let e = &rt.state.editor;
            (e.tab, e.scene.nodes[art].finish, e.scene.nodes.len(), e.flow_cache.as_ref().map_or(0, |f| f.nodes.len()))
        };
        use crate::finish::Finish;
        assert_eq!(run("shader.alloy", true).1, Finish::Alloy);
        assert_eq!(run("shader.prism", true).1, Finish::Prism);
        assert_eq!(run("shader.flare", true).1, Finish::Flare);
        let mut layers = run("shader.light", true).2;
        for id in [
            "vessel.landing_poster",
            "vessel.landing_data_field",
            "vessel.landing_split_lab",
            "vessel.landing_panorama",
            "vessel.landing_ledger",
        ] {
            let now = run(id, false).2;
            assert!(now > layers, "{id} added nothing");
            layers = now;
        }
        let (tab, _, _, steps) = run("flows.add_frame", false);
        assert_eq!((tab, steps), (workspace::Tab::Flows, 1));
        assert_eq!(run("flows.add_check", false).3, 2);
        run("board.sticky", false);
        assert_eq!(rt.state.status, "Click the board to add a sticky note");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn s_failed(s: &State) -> bool {
        s.tone == Tone::Bad
    }

    #[test]
    fn palette_overlay_mounts_and_executes_clicked_item() {
        let dir = std::env::temp_dir().join(format!("atomic-palette-ui-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut state = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        editor::open(&mut state, dir.join("atomic.json")).unwrap();
        state.shell.palette.open(false);
        state.shell.palette.set_query("Open Flows");

        let env = rune::Env { system_dark: true, scale: 1.0 };
        let mut rt = rune::Runtime::new(state, super::view, (1280.0, 820.0), env);
        rt.frame(0.0);

        assert!(rt.find("command-palette").is_some(), "command-palette overlay must mount when open");
        let (x, y) = rt
            .find("palette-item-flows.open")
            .expect("palette-item-flows.open must be present and clickable");
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(1.0 / 60.0);

        assert!(!rt.state.shell.palette.open, "clicking an item closes the palette");
        assert_eq!(rt.state.editor.tab, workspace::Tab::Flows);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
