use super::controls::Tool;
use super::*;
use crate::arrangement::Align;

macro_rules! icon {
    ($name:literal) => {
        include_str!(concat!("../../../assets/tools/", $name, ".svg"))
    };
}

use chrome::glyph;

fn dock_tool(
    key: &'static str,
    svg: &'static str,
    hint: &'static str,
    active: bool,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let mut btn = el()
        .key(key)
        .role("button")
        .label(hint)
        .focusable(true)
        .size(34., 34.)
        .center()
        .radius(8.)
        .continuous_corners()
        .hover(c(if active { chrome::ACCENT_HOVER } else { HOVER }))
        .hover_brightness(1.08)
        .press_scale(0.98)
        .focus_ring(1.5, 1.5, c(chrome::FOCUS_RING))
        .on_press(f);
    if active {
        btn = btn.child(
            el().key("dock-active-pill")
                .matched("dock-tool-active")
                .matched_in_place()
                .matched_motion(motion::SNAP)
                .absolute(0., 0.)
                .size(34., 34.)
                .radius(8.)
                .continuous_corners()
                .fill(c(chrome::ACCENT_FILL)),
        );
    }
    let btn = btn.child(glyph(svg, if active { chrome::ACCENT_INK } else { INK }));
    chrome::tip(btn, key, hint)
}

fn quick_pill(
    key: &'static str,
    text: &'static str,
    tip: &'static str,
    tint: Option<u32>,
    danger: bool,
    f: impl Fn(&mut State, &mut Tx) + 'static,
) -> El {
    let fill_col = if let Some(t) = tint {
        c(t)
    } else {
        c(RAISED).alpha(0.75)
    };
    let ink_col = if danger {
        0xff9a9e
    } else if tint.is_some() {
        chrome::SELECTED_INK
    } else {
        INK
    };
    let btn = el()
        .key(key)
        .role("button")
        .label(tip)
        .focusable(true)
        .h(28.)
        .px(8.)
        .center()
        .radius(7.)
        .continuous_corners()
        .fill(fill_col)
        .hover(c(if danger { 0x4b2428 } else { HOVER }))
        .hover_brightness(1.08)
        .press_scale(0.95)
        .focus_ring(1.5, 1.5, c(chrome::FOCUS_RING))
        .on_press(f)
        .child(label(text, 12., 550., ink_col));
    chrome::tip(btn, key, tip)
}

fn contextual_capsule(s: &State) -> Option<El> {
    let e = &s.editor;
    if e.ask || e.nav.help || e.nav.horizon.active() || s.shell.popup.is_some() {
        return None;
    }
    // 1. Drawing / Pen / Text tool armed: show crisp inline hint capsule inside the dock.
    if (e.nav.drawing() || matches!(e.nav.tool, Tool::Pen | Tool::Text | Tool::Scale))
        && e.nav.placing.is_none()
        && e.nav.typing.is_none()
    {
        let hint = match e.nav.tool {
            Tool::Pen => "Click for corners, drag for curves".to_string(),
            Tool::Text => "Click to add or edit text".to_string(),
            Tool::Scale => "Drag a corner to scale contents".to_string(),
            Tool::Line => "Hold Shift for 45° steps".to_string(),
            t => format!("Drag to draw a {}", t.title().to_lowercase()),
        };
        return Some(
            row()
                .key("tool-armed-pill")
                .h(30.)
                .px(10.)
                .center_y()
                .gap(6.)
                .radius(8.)
                .continuous_corners()
                .fill(c(0x1a2d42).alpha(0.9))
                .border(1., c(BLUE).alpha(0.55))
                .child(el().size(6., 6.).radius(3.).fill(c(BLUE)))
                .child(label(hint, 11.5, 550., 0xdceaff)),
        );
    }

    if !matches!(e.nav.tool, Tool::Move | Tool::Direct) || e.points || e.viewport[0] < 480. {
        return None;
    }
    let ids = e.selection();
    if ids.is_empty() {
        return None;
    }

    let multi = ids.len() >= 2;
    let all_non_frames = ids.iter().all(|&id| !e.scene.nodes[id].is_frame());
    let single_frame = ids.len() == 1 && e.scene.nodes[ids[0]].is_frame();
    let single_text = ids.len() == 1 && e.scene.nodes[ids[0]].text.is_some();
    let is_instance = single_frame && e.scene.nodes[ids[0]].instance.is_some();

    let mut cap = row()
        .key("quick-bar")
        .role("toolbar")
        .label("Selection contextual actions")
        .h(32.)
        .gap(4.)
        .center_y();
    let mut has_pill = false;

    if multi {
        has_pill = true;
        cap = cap.child(quick_pill(
            "qb-tidy",
            "Tidy",
            "Tidy spacing (16 px)",
            None,
            false,
            |s, _| layout::apply_tidy(s),
        ));
        if ids.len() == 2 {
            cap = cap.child(quick_pill(
                "qb-swap",
                "Swap",
                "Swap two positions",
                None,
                false,
                |s, _| layout::apply_swap(s),
            ));
        }
        cap = cap.child(quick_pill(
            "qb-match",
            "Match width",
            "Match primary width",
            None,
            false,
            |s, _| layout::apply_match(s, true, false),
        ));
        if all_non_frames {
            cap = cap.child(quick_pill(
                "qb-group",
                "Group",
                "Group  ·  ⌘G",
                None,
                false,
                |s, _| controls::group_action(s, false),
            ));
        }
    } else if is_instance {
        let iid = ids[0];
        let ov_count = e.scene.nodes[iid]
            .instance
            .as_ref()
            .map_or(0, |i| i.overrides.len());
        if ov_count > 0 {
            has_pill = true;
            cap = cap
                .child(quick_pill(
                    "qb-push",
                    "Push",
                    "Push overrides to master",
                    Some(chrome::SELECTED_ROW),
                    false,
                    move |s, _| controls::push_overrides_action(s, iid),
                ))
                .child(quick_pill(
                    "qb-reset",
                    "Reset",
                    "Reset instance overrides",
                    Some(chrome::SELECTED_ROW),
                    false,
                    move |s, _| controls::reset_instance_action(s, iid),
                ));
        }
    } else if single_frame {
        has_pill = true;
        cap = cap.child(quick_pill(
            "qb-comp",
            "Create component",
            "Create component  ·  ⌥⌘K",
            None,
            false,
            |s, _| controls::create_component_action(s),
        ));
    } else if single_text {
        has_pill = true;
        cap = cap.child(chrome::icon("qb-outline","Convert text to outlines",chrome::OUTLINE,false,|s,tx|{
            tx.instant();
            let result = s.editor.convert_text_to_outlines(&s.doc.pack);
            report(s,result);
        }));
    } else {
        has_pill = true;
        cap = cap.child(quick_pill(
            "qb-points",
            "Points",
            "Edit vector points",
            None,
            false,
            |s, _| s.editor.points = !s.editor.points,
        ));
    }

    if let [id] = ids.as_slice() && e.scene.nodes[*id].alternative_of.is_some()
        && e.scene.nodes[*id].parent.is_none() && !is_instance {
        let copy = *id;
        cap = cap.child(quick_pill("qb-replace-original", "Replace original",
            "Replace original and keep its layer IDs. Undo restores both.", None, false, move |s,_| {
                let result = crate::view::agent::alternative::replace(&mut s.editor,copy);
                report(s, result);
            }));
        has_pill = true;
    }
    has_pill.then_some(cap)
}

/// Unified frosted-glass contextual bottom dock (Wave 7B `$design-pass`).
/// Compact core when idle; smoothly spring-morphs on the GPU to show selection or tool context.
pub(super) fn rail(s: &State) -> El {
    use Tool::*;
    let e = &s.editor;
    let h = e.viewport[1];
    let active = if e.nav.space { Hand } else { e.nav.tool };
    let divider = || el().w(1.).h(20.).fill(c(0x404854).alpha(0.7));
    let tool = |mode, key, tip, svg| {
        dock_tool(key, svg, tip, mode == active, move |s, _| {
            if !s.editor.interacting() {
                s.editor.set_tool(mode)
            }
        })
    };
    let shape = match active {
        Ellipse => chrome::CIRCLE,
        Diamond => chrome::DIAMOND,
        Triangle => chrome::TRIANGLE,
        Line => chrome::LINE,
        _ => chrome::RECTANGLE,
    };
    let dock = row()
        .key("tool-rail")
        .role("toolbar")
        .label("Canvas tools")
        .h(46.)
        .px(7.)
        .gap(4.)
        .center_y()
        .fill(c(PANEL).alpha(0.84))
        .backdrop_blur(rune::BackdropBlur::new(14.0).saturate(1.35))
        .border(1., c(0x46505d).alpha(0.7))
        .shadow(6., 20., Color::BLACK.alpha(0.45))
        .radius(14.)
        .continuous_corners()
        .frame_motion(motion::MORPH)
        .hit()
        .on_wheel(|_: &mut State, _, _| true)
        .child(tool(Move, "Move", "Move  ·  V", chrome::CURSOR))
        .child(tool(
            Direct,
            "Direct",
            "Direct select (A)",
            chrome::DIRECT_CURSOR,
        ))
        .child(tool(Scale, "Scale", "Scale  ·  K", chrome::SCALE))
        .child(tool(Hand, "Hand", "Pan  ·  H or Space", chrome::HAND))
        .child(divider())
        .child(tool(Frame, "Frame", "Frame  ·  F", chrome::FRAME))
        .child(
            dock_tool(
                "shapes",
                shape,
                "Shapes  ·  R, O, or L",
                matches!(active, Rect | Ellipse | Diamond | Triangle | Line),
                |s, tx| navigation::show(s, navigation::Menu::Shapes, tx),
            )
            .child(el().absolute(26., 26.).size(3., 3.).radius(2.).fill(c(DIM))),
        )
        .child(tool(Pen, "Pen", "Pen  ·  P", chrome::NIB))
        .child(tool(Text, "Text", "Text  ·  T", chrome::LETTER))
        .child(divider())
        .child({
            let btn = dock_tool(
                "comments",
                chrome::COMMENTS,
                "Comments  ·  C",
                e.page.comments.open,
                comments::toggle,
            );
            if e.page.comments.unread {
                btn.child(el().absolute(25., 4.).size(6., 6.).radius(3.).fill(c(0xff865e)))
            } else {
                btn
            }
        })
        .child(dock_tool(
            "search",
            chrome::SEARCH,
            if cfg!(target_os = "macos") {
                "Command palette  ·  ⌘K"
            } else {
                "Command palette  ·  Ctrl K"
            },
            s.shell.popup.as_ref().is_some_and(navigation::Popup::search),
            |s, tx| navigation::show(s, navigation::Menu::All, tx),
        ));

    // Context changes never shift the location of the drawing tools.
    let mut stack = col().w_full().absolute(0.,(h-100.).max(4.)).gap(6.);
    let mut context = row().h(34.).w_full().center();
    if let Some(cap) = contextual_capsule(s) {
        context = context.child(row().center_y().h(34.).px(4.).radius(8.)
            .fill(c(PANEL)).border(1.,c(EDGE)).child(cap));
    }
    stack = stack.child(context);
    stack.child(row().w_full().center().child(dock))
}

pub(super) fn alignment(e: &Editor) -> El {
    use Align::*;
    let mut panel = row().gap(1.).center_y();
    for (action, key, hint, svg) in [
        (Left, "align-left", "Align left  ·  Alt A", icon!("left")),
        (
            CenterX,
            "align-center",
            "Center horizontally  ·  Alt H",
            icon!("middle"),
        ),
        (
            Right,
            "align-right",
            "Align right  ·  Alt D",
            icon!("right"),
        ),
        (Top, "align-top", "Align top  ·  Alt W", icon!("top")),
        (
            CenterY,
            "align-middle",
            "Center vertically  ·  Alt V",
            icon!("center"),
        ),
        (
            Bottom,
            "align-bottom",
            "Align bottom  ·  Alt S",
            icon!("bottom"),
        ),
        (
            DistributeX,
            "distribute-x",
            "Space horizontally",
            icon!("columns"),
        ),
        (
            DistributeY,
            "distribute-y",
            "Space vertically",
            icon!("rows"),
        ),
    ] {
        let enabled = !matches!(action, DistributeX | DistributeY) || e.selection().len() >= 3;
        let item = if enabled {
            dock_tool(key, svg, hint, false, move |s, _| {
                layout::apply_align(s, action)
            })
        } else {
            el().center().child(glyph(svg, 0x6e757c)).label(hint)
        };
        panel = panel.child(item.h(28.).flex_basis(0.).grow(1.).min_w(0.).radius(4.));
    }
    panel
}
