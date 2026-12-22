//! Single source of truth for all Atomic keyboard shortcuts (Wave 7B).
//! Powers both the global searchable `⌘/` (`Ctrl+/`, `?`, `F1`) Keymap overlay and Settings → Keys,
//! and stays verified in lockstep with `docs/manual/06-keymap.md`.

use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Action {
    CommandPalette,
    Keymap,
    Settings,
}

pub(crate) fn match_shortcut(cmd: bool, shift: bool, alt: bool, key: &str) -> Option<Action> {
    if cmd && !shift && !alt {
        if key.eq_ignore_ascii_case("k") {
            return Some(Action::CommandPalette);
        }
        if key == "/" {
            return Some(Action::Keymap);
        }
        if key == "," {
            return Some(Action::Settings);
        }
    }
    None
}

pub(crate) fn command_palette_keys() -> String {
    format_keys("Mod K")
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Shortcut {
    pub category: &'static str,
    pub label: &'static str,
    pub keys: &'static str,
    pub keywords: &'static str,
}

pub(super) const CATEGORIES: &[&str] = &[
    "Tools & Drawing",
    "Select & Canvas",
    "Layout & Components",
    "Materials & Horizon",
    "Review & Lint",
    "App & Workspaces",
    "Moodboard",
];

pub(super) const ALL: &[Shortcut] = &[
    Shortcut { category: "Tools & Drawing", label: "Direct selection", keys: "A", keywords: "nested layer" },
    Shortcut { category: "Tools & Drawing", label: "Scale contents", keys: "K", keywords: "resize children" },
    Shortcut { category: "Tools & Drawing", label: "Draw line", keys: "L", keywords: "divider" },
    Shortcut { category: "Tools & Drawing", label: "Eyedropper", keys: "I", keywords: "pick color" },
    Shortcut { category: "Tools & Drawing", label: "Outline text", keys: "Mod ⇧ O", keywords: "vector paths" },
    Shortcut { category: "Review & Lint", label: "Next branch", keys: "⌥ ⇧ B", keywords: "agent compare preview" },
    Shortcut { category: "Select & Canvas", label: "Select layer range", keys: "⇧ click", keywords: "layers sidebar" },
    Shortcut { category: "Select & Canvas", label: "Toggle one layer", keys: "Mod click", keywords: "layers sidebar" },
    // Tools & Drawing
    Shortcut { category: "Tools & Drawing", label: "Move / Hand tool", keys: "V / H", keywords: "select cursor pan" },
    Shortcut { category: "Tools & Drawing", label: "Frame / Rectangle / Ellipse", keys: "F / R / O", keywords: "draw shape artboard box circle" },
    Shortcut { category: "Tools & Drawing", label: "Pen / Text tool", keys: "P / T", keywords: "vector path bezier type typography" },
    Shortcut { category: "Tools & Drawing", label: "Place image asset", keys: "Mod ⇧ K", keywords: "photo png jpeg picture fill" },
    Shortcut { category: "Tools & Drawing", label: "Pan canvas", keys: "Space drag", keywords: "move viewport hand" },
    Shortcut { category: "Tools & Drawing", label: "Constrain square / from center", keys: "⇧ drag / ⌥ drag", keywords: "proportional aspect draw" },
    Shortcut { category: "Tools & Drawing", label: "Close pen path / undo anchor", keys: "↵ / ⌫", keywords: "bezier vector finish" },
    Shortcut { category: "Tools & Drawing", label: "Edit text inline / new line", keys: "↵ / ⇧ ↵", keywords: "type copy edit" },
    // Select & Canvas
    Shortcut { category: "Select & Canvas", label: "Box select (marquee)", keys: "Drag empty", keywords: "multi selection lasso" },
    Shortcut { category: "Select & Canvas", label: "Enter object / direct select", keys: "Dbl click / Mod click", keywords: "deep nested frame" },
    Shortcut { category: "Select & Canvas", label: "Add to selection", keys: "⇧ click", keywords: "multi select toggle" },
    Shortcut { category: "Select & Canvas", label: "Step into child / parent", keys: "↵ / ⇧ ↵", keywords: "hierarchy navigate" },
    Shortcut { category: "Select & Canvas", label: "Next / previous sibling", keys: "Tab / ⇧ Tab", keywords: "cycle layer" },
    Shortcut { category: "Select & Canvas", label: "Select all siblings", keys: "Mod A", keywords: "all layers" },
    Shortcut { category: "Select & Canvas", label: "Distance measurement guides", keys: "⌥ hover", keywords: "measure spacing redlines alt" },
    Shortcut { category: "Select & Canvas", label: "Zoom to fit / selection", keys: "⇧ 1 / ⇧ 2", keywords: "viewport center" },
    Shortcut { category: "Select & Canvas", label: "Actual size (100%)", keys: "⇧ 0 / Mod 0", keywords: "zoom reset" },
    Shortcut { category: "Select & Canvas", label: "Zoom out / in", keys: "− / +", keywords: "scale magnify" },
    Shortcut { category: "Select & Canvas", label: "Step out / cancel tool", keys: "Esc", keywords: "exit move clear" },
    // Layout & Components
    Shortcut { category: "Layout & Components", label: "Create component (❖)", keys: "Mod ⌥ K", keywords: "vessel master props slots" },
    Shortcut { category: "Layout & Components", label: "Add / remove Auto Layout", keys: "⇧ A / ⌥ ⇧ A", keywords: "flow flex stack taffy" },
    Shortcut { category: "Layout & Components", label: "Wrap in frame", keys: "⇧ F / Mod ⌥ G", keywords: "container artboard" },
    Shortcut { category: "Layout & Components", label: "Group / ungroup", keys: "Mod G / ⇧ Mod G", keywords: "combine layers" },
    Shortcut { category: "Layout & Components", label: "Align ← / center / →", keys: "⌥ A / H / D", keywords: "horizontal left right" },
    Shortcut { category: "Layout & Components", label: "Align ↑ / center / ↓", keys: "⌥ W / V / S", keywords: "vertical top bottom" },
    Shortcut { category: "Layout & Components", label: "Flip horizontal / vertical", keys: "⇧ H / ⇧ V", keywords: "reflect mirror transform" },
    Shortcut { category: "Layout & Components", label: "Use layer as clipping mask", keys: "Mod ⌥ M", keywords: "clip mask silhouette" },
    Shortcut { category: "Layout & Components", label: "Eyedropper (sample canvas color)", keys: "⌥ I", keywords: "color picker sample loupe" },
    Shortcut { category: "Layout & Components", label: "Lower / raise layer", keys: "[ / ]", keywords: "z-order stack reorder" },
    Shortcut { category: "Layout & Components", label: "Send to back / front", keys: "Mod [ / Mod ]", keywords: "z-order bottom top" },
    Shortcut { category: "Layout & Components", label: "Duplicate / drag copy", keys: "Mod D / ⌥ drag", keywords: "clone copy" },
    Shortcut { category: "Layout & Components", label: "Cut / copy / paste", keys: "Mod X / C / V", keywords: "clipboard image" },
    Shortcut { category: "Layout & Components", label: "Copy CSS", keys: "⇧ Mod C", keywords: "code style export" },
    Shortcut { category: "Layout & Components", label: "Rename layer", keys: "Mod R / F2", keywords: "title label" },
    Shortcut { category: "Layout & Components", label: "Nudge 1 px / 10 px", keys: "Arrows / ⇧ Arrows", keywords: "move micro" },
    Shortcut { category: "Layout & Components", label: "Delete selection", keys: "Del / ⌫", keywords: "remove frame layer" },
    // Materials & Horizon
    Shortcut { category: "Materials & Horizon", label: "Aim directional light", keys: "L", keywords: "horizon angle specular shader" },
    Shortcut { category: "Materials & Horizon", label: "Rehearsal wheel (history)", keys: "M", keywords: "horizon moments audition" },
    Shortcut { category: "Materials & Horizon", label: "Audition Alloy / Prism / Flare", keys: "1 / 2 / 3", keywords: "finish gpu material" },
    Shortcut { category: "Materials & Horizon", label: "Rotate light ±1° / ±10°", keys: "Arrows / ⇧ Arrows", keywords: "horizon degrees" },
    // Review & Lint
    Shortcut { category: "Review & Lint", label: "Toggle X-Ray Lint overlay", keys: "⇧ L", keywords: "audit contrast safe area wip 3%" },
    Shortcut { category: "Review & Lint", label: "Toggle Edit / Inspect mode", keys: "⇧ D", keywords: "code spec tokens" },
    Shortcut { category: "Review & Lint", label: "Toggle Comments panel", keys: "C", keywords: "review notes feedback" },
    Shortcut { category: "Review & Lint", label: "Command palette (Find / Chat / Act)", keys: "Mod K", keywords: "search agent ask prompt" },
    Shortcut { category: "Review & Lint", label: "Start new agent thread", keys: "⇧ Mod N", keywords: "ai conversation" },
    Shortcut { category: "Review & Lint", label: "Context menu", keys: "⇧ F10", keywords: "right click actions" },
    // App & Workspaces
    Shortcut { category: "App & Workspaces", label: "Keyboard shortcuts keymap", keys: "Mod /  ·  ?  ·  F1", keywords: "help keys guide" },
    Shortcut { category: "App & Workspaces", label: "Switch workspaces (1–6)", keys: "Mod 1 – 6", keywords: "design system mood exports versions flows" },
    Shortcut { category: "App & Workspaces", label: "Toggle left sidebar", keys: "Mod \\", keywords: "rail panel collapse hide" },
    Shortcut { category: "App & Workspaces", label: "Focus mode (hide chrome)", keys: "Mod .", keywords: "zen fullscreen clean" },
    Shortcut { category: "App & Workspaces", label: "Settings", keys: "Mod ,", keywords: "preferences keys" },
    Shortcut { category: "App & Workspaces", label: "Cycle project tabs", keys: "Ctrl Tab", keywords: "switch window" },
    Shortcut { category: "App & Workspaces", label: "Close project tab", keys: "Mod W", keywords: "quit tab" },
    Shortcut { category: "App & Workspaces", label: "Save / Save a copy", keys: "Mod S / ⇧ Mod S", keywords: "checkpoint disk" },
    Shortcut { category: "App & Workspaces", label: "New / Open project", keys: "Mod N / Mod O", keywords: "folder file" },
    Shortcut { category: "App & Workspaces", label: "Export / Export selection", keys: "Mod E / ⇧ Mod E", keywords: "png svg mov slate" },
    Shortcut { category: "App & Workspaces", label: "Undo / Redo", keys: "Mod Z / ⇧ Mod Z", keywords: "history revert" },
    // Moodboard (References whiteboard)
    Shortcut { category: "Moodboard", label: "Board select / hand", keys: "V / H", keywords: "moodboard whiteboard move pan figjam" },
    Shortcut { category: "Moodboard", label: "Sticky note / section", keys: "S / G", keywords: "moodboard note group frame" },
    Shortcut { category: "Moodboard", label: "Connect / pen marker", keys: "C / P", keywords: "moodboard arrow link draw freehand highlighter" },
    Shortcut { category: "Moodboard", label: "Fit board", keys: "⇧ 1", keywords: "moodboard zoom everything" },
    Shortcut { category: "Moodboard", label: "Label connector", keys: "↵ / Dbl click", keywords: "moodboard arrow text" },
    Shortcut { category: "Moodboard", label: "Delete / undo board item", keys: "⌫ / Mod Z", keywords: "moodboard stroke sticky remove" },
];

pub(super) fn format_keys(raw: &str) -> String {
    if cfg!(target_os = "macos") {
        raw.replace("Mod", "⌘")
    } else {
        raw.replace("Mod", "Ctrl")
            .replace('⌥', "Alt")
            .replace('⇧', "Shift")
            .replace('↵', "Enter")
            .replace('⌫', "Bksp")
    }
}

fn manual_path() -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        for anc in exe.ancestors().take(6) {
            let p = anc.join("docs/manual/index.md");
            if p.is_file() {
                return Some(p);
            }
        }
    }
    let cwd = std::path::PathBuf::from("docs/manual/index.md");
    cwd.is_file().then_some(cwd)
}

pub(super) fn open_manual(s: &mut State) {
    if let Some(p) = manual_path() {
        if let Err(err) = crate::headless::open_path(&p) {
            s.status = format!("Could not open manual · {err}");
            s.tone = Tone::Bad;
        } else {
            s.status = format!("Opened {}", p.display());
            s.tone = Tone::Quiet;
        }
    } else {
        s.status = "Manual lives at docs/manual/index.md in the Atomic repo".into();
        s.tone = Tone::Quiet;
    }
}

pub(super) fn overlay(s: &State, win_w: f32, win_h: f32) -> El {
    let q = s.editor.keymap_query.text.trim().to_ascii_lowercase();
    let width = (win_w - 48.).clamp(480., 680.);
    let height = (win_h - 64.).clamp(340., 540.);
    let left = ((win_w - width) * 0.5).round().max(12.);
    let top = ((win_h - height) * 0.5).round().max(12.);

    let matches = |entry: &Shortcut| -> bool {
        if q.is_empty() {
            return true;
        }
        entry.label.to_ascii_lowercase().contains(&q)
            || entry.keys.to_ascii_lowercase().contains(&q)
            || entry.category.to_ascii_lowercase().contains(&q)
            || entry.keywords.to_ascii_lowercase().contains(&q)
    };

    let build_col = |cats: &[&str]| {
        let mut column = col().grow(1.).min_w(0.).gap(12.);
        for &cat in cats {
            let items: Vec<&Shortcut> = ALL
                .iter()
                .filter(|item| item.category == cat && matches(item))
                .collect();
            if items.is_empty() {
                continue;
            }
            let mut group = col().gap(5.).child(heading(cat).pb(2.));
            for item in items {
                group = group.child(
                    row()
                        .center_y()
                        .gap(6.)
                        .h(22.)
                        .child(label(item.label, 12.5, 480., INK).grow(1.).min_w(0.).truncate())
                        .child(
                            mono(format_keys(item.keys), 11.5, chrome::KBD_INK)
                                .fill(c(chrome::KBD_BG))
                                .px(6.)
                                .py(2.)
                                .radius(4.),
                        ),
                );
            }
            column = column.child(group);
        }
        column
    };

    let left_col = build_col(&CATEGORIES[0..3]);
    let right_col = build_col(&CATEGORIES[3..]);
    let total_shown = ALL.iter().filter(|i| matches(i)).count();

    let search_bar = row()
        .h(34.)
        .px(10.)
        .gap(8.)
        .center_y()
        .radius(8.)
        .continuous_corners()
        .fill(c(RAISED))
        .border(1., c(chrome::MODAL_EDGE))
        .focus_within_ring(1.5, -1.0, c(chrome::FOCUS_RING))
        .child(chrome::glyph(chrome::SEARCH, DIM))
        .child(
            rune::text_input(&s.editor.keymap_query, TextStyle::new(13., 480.))
                .key("keymap-search")
                .label("Filter keyboard shortcuts")
                .single_line()
                .grow(1.)
                .min_w(0.)
                .color(c(INK))
                .placeholder("Filter shortcuts (e.g. X-Ray, component, align)…", c(0x8893a2))
                .on_edit(|s: &mut State| &mut s.editor.keymap_query),
        )
        .child(mono(format!("{total_shown}/{}", ALL.len()), 11., DIM));

    let modal = col()
        .key("key-guide")
        .role("dialog")
        .label("Keyboard shortcuts keymap")
        .absolute(left, top)
        .w(width)
        .h(height)
        .px(20.)
        .py(18.)
        .gap(12.)
        .fill(c(chrome::MODAL_BG).alpha(0.94))
        .backdrop_blur(rune::BackdropBlur::new(16.0).saturate(1.3))
        .border(1., c(chrome::MODAL_EDGE))
        .shadow(12., 34., Color::BLACK.alpha(0.55))
        .radius(14.)
        .continuous_corners()
        .hit()
        .on_wheel(|_: &mut State, _, _| true)
        .child(
            row()
                .center_y()
                .gap(8.)
                .child(label("Keyboard shortcuts", 16., 620., INK).grow(1.))
                .child(
                    button("keymap-open-manual", "Manual", Kind::Plain, true, open_manual)
                        .h(26.)
                        .px(9.),
                )
                .child(
                    chrome::icon("keymap-close", "Close  ·  Esc", chrome::CLOSE, false, |s, _| {
                        s.editor.set_help(false);
                    })
                    .size(26., 26.),
                ),
        )
        .child(search_bar)
        .child(
            row()
                .grow(1.)
                .min_h(0.)
                .gap(22.)
                .scroll(ScrollSpec::default())
                .child(left_col)
                .child(right_col),
        )
        .child(
            row()
                .center_y()
                .gap(10.)
                .child(
                    label(
                        if cfg!(target_os = "macos") {
                            "⌘/ or ? opens anywhere  ·  Esc closes"
                        } else {
                            "Ctrl / or ? opens anywhere  ·  Esc closes"
                        },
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
        .on_press(|s: &mut State| {
            s.editor.set_help(false);
        })
        .child(chrome::arrive(s, modal, 6.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_covers_all_core_wave1_to_wave7_shortcuts() {
        let joined: String = ALL
            .iter()
            .map(|s| format!("{} {}", s.label, s.keys))
            .collect::<Vec<_>>()
            .join("\n");
        for must_have in [
            "Mod ⌥ K",
            "⇧ L",
            "Mod /",
            "Mod K",
            "⌥ hover",
            "⇧ A",
            "⇧ F",
            "Mod \\",
            "I",
            "L",
            "M",
            "C / P",
        ] {
            assert!(joined.contains(must_have), "Keymap missing '{must_have}'");
        }
        assert!(ALL.len() >= 50);
    }

    #[test]
    fn keymap_docs_file_stays_in_sync_with_single_source_of_truth() {
        let doc = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/manual/06-keymap.md"),
        )
        .expect("docs/manual/06-keymap.md must exist");
        for &cat in CATEGORIES {
            let ok = doc.contains(cat)
                || (cat == "Review & Lint" && doc.contains("Review, Lint & AI"));
            assert!(ok, "06-keymap.md missing category '{cat}'");
        }
        for entry in ALL {
            assert!(
                doc.contains(entry.label),
                "06-keymap.md missing shortcut label '{}'",
                entry.label
            );
        }
    }

    #[test]
    fn cmd_or_ctrl_k_matches_command_palette_action() {
        assert_eq!(
            match_shortcut(true, false, false, "k"),
            Some(Action::CommandPalette)
        );
        assert_eq!(
            match_shortcut(true, false, false, "K"),
            Some(Action::CommandPalette)
        );
        // Cmd+Alt+K is Create Component, not Command Palette.
        assert_eq!(match_shortcut(true, false, true, "k"), None);
        // Plain 'k' without modifier must not open Command Palette.
        assert_eq!(match_shortcut(false, false, false, "k"), None);
        assert_eq!(match_shortcut(true, false, false, "/"), Some(Action::Keymap));
        assert_eq!(match_shortcut(true, false, false, ","), Some(Action::Settings));
    }
}
