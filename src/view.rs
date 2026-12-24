//! The Style Canvas window: header, token controls on the left, a live specimen board on the
//! right. Every specimen is drawn from the pack's own tokens at one scale `k` (frame points per
//! 1080p pixel), so what the canvas shows is what RAEA and Baku receive.

use crate::pack::*;
use rune::tok::motion;
use rune::{
    Color, Cx, El, Family, Key, KeyEvent, LineCap, ScrollSpec, Shape, Spring, TextStyle, Tx, canvas_with, col, el,
    row, spacer, text,
};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

// ---------------------------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Quiet,
    Good,
    Bad,
}

pub mod editor;
#[cfg(test)]
mod latency;
mod chrome;
mod keymap;
pub(crate) mod navigation;
pub(crate) mod onboarding;
pub(crate) mod palette;
mod workspace;
mod board;
mod bank;
mod comments;
mod flows;
mod home;
pub(crate) mod project;
mod sequence;
pub mod agent;
pub mod peer;
pub struct State {
    refresh: project::refresh::Refresh,
    shell: navigation::Shell,
    tab_id: u64,
    // Only the generated first-launch document may close without an initial save.
    starter_snapshot: Option<Vec<u8>>,
    pub editor:editor::Editor,
    pub doc: Document,
    /// The pack as last loaded or saved (None: never saved), for the unsaved-changes mark.
    pub saved: Option<StylePack>,
    /// The palette role the colour nudges act on.
    pub role: &'static str,
    /// The motion bar's side; flipping it replays the enter motion.
    pub flip: bool,
    /// Drive the motion bar with Rune's `motion::SNAPPY` instead of the pack's spring.
    pub snappy: bool,
    pub status: String,
    pub tone: Tone,
    /// An image the person's own hook is making for a layer in this tab.
    image_take: Option<editor::ImageTake>,
    /// Sends a note when a newer Vault copy of this project has arrived.
    vault_pull: Option<std::sync::mpsc::Receiver<String>>,
    /// This tab's copy of its unsaved work.
    recovery: project::recover::Slot,
}

impl State {
    /// The tab a file window was opened for.
    pub(crate) fn dialog_tab(&self) -> u64 {
        self.tab_id
    }

    pub fn new(doc: Document, saved_on_disk: bool) -> State {
        let saved = saved_on_disk.then(|| doc.pack.clone());
        let status = if saved_on_disk {
            format!("Opened {}", file_name(&doc.path))
        } else {
            format!("New pack · Save writes {}", file_name(&doc.path))
        };
        State {
            refresh: Default::default(),
            shell: navigation::Shell::default(),
            tab_id: navigation::fresh_id(),
            editor:editor::styles(),
            doc,
            saved,
            starter_snapshot: None,
            role: "accent",
            flip: true,
            snappy: false,
            status,
            tone: Tone::Quiet,
            image_take: None,
            vault_pull: None,
            recovery: Default::default(),
        }
    }

    pub fn pack(&self) -> &StylePack {
        &self.doc.pack
    }

    pub fn dirty(&self) -> bool {
        self.saved.as_ref() != Some(&self.doc.pack)
    }

    // Font changes and the resulting auto layout belong to the same undo entry.
    fn set(&mut self, next: StylePack) -> bool {
        if next == self.doc.pack {return true}
        if !self.prepare_type(&next) {return false}
        let prev = std::mem::replace(&mut self.doc.pack, next);
        self.editor.remember(editor::Change::Tokens(Box::new(prev)));
        true
    }

    fn prepare_type(&mut self, next:&StylePack) -> bool {
        if next.typography == self.doc.pack.typography {return true}
        match editor::type_tool::rebound(&self.editor,next) {
            Ok(Some(scene)) => {
                self.editor.scene=scene;
                self.editor.publish=true;
                self.editor.changed=!self.editor.baseline.matches(&self.editor.scene);
                self.editor.sequence=None;
            }
            Ok(None)=>{}
            Err(err)=>{self.status=err;self.tone=Tone::Bad;return false}
        }
        true
    }

    pub fn apply(&mut self, n: Nudge) {
        if !self.set(self.doc.pack.nudged(n)) {return}
        if matches!(n, Nudge::Stiffness(_) | Nudge::Damping(_) | Nudge::EnterFrames(_) | Nudge::SetCurve(_)) {
            self.flip = !self.flip;
        }
        self.tone = Tone::Quiet;
        self.status = describe(n);
    }

    pub fn preset(&mut self, i: usize) {
        let p = &presets()[i];
        if !self.set(self.doc.pack.with_preset_tokens(p)) {return}
        self.flip = !self.flip;
        self.tone = Tone::Quiet;
        self.status = format!("{} tokens applied · id and name kept", p.name);
    }

    pub fn history(&mut self, redo: bool) {
        let e=&mut self.editor;
        if e.drag.is_some(){return}
        let Some(change)=(if redo{&mut e.redo}else{&mut e.undo}).pop() else{return};
        if let editor::Change::Tokens(ref old) = change && !self.prepare_type(old) {
            (if redo{&mut self.editor.redo}else{&mut self.editor.undo}).push(change);
            return
        }
        let e=&mut self.editor;
        if let editor::Change::Canvas(old, _) | editor::Change::Merge(old, _, _) = &change {
            // Allow Undo/Redo to unlock a locally locked layer; only block if remotely locked
            // or if the layer stays locked on both sides of the change.
            // Session locks are files. Snapshot once per shortcut, never per layer.
            let leases: std::collections::HashSet<_> = e.session.as_ref()
                .map(|s| s.locked_by_others().into_iter().map(|(id,_)|id).collect())
                .unwrap_or_default();
            let remote = e.peer.is_some() || !leases.is_empty();
            let busy = |id| leases.contains(&id) || e.peer.as_ref().is_some_and(|p|p.locked(id));
            // Locally, only a layer locked on both sides can block the swap.
            // Avoid comparing every path, fill and text span twice per keypress.
            let blocked = e.scene.nodes.iter().any(|(id, cur)| {
                if !remote && !cur.locked { return false; }
                let prev = old.nodes.get(id);
                (remote && busy(id)
                    || cur.locked && prev.is_some_and(|n| n.locked))
                    && prev != Some(cur)
            }) || remote && old.nodes.keys().any(|id| {
                !e.scene.nodes.contains_key(id) && busy(id)
            });
            if blocked {
                (if redo{&mut e.redo}else{&mut e.undo}).push(change);
                self.status="A layer in this change is busy".into();self.tone=Tone::Bad;return
            }
        }
        let reverse=match change{
            editor::Change::Tokens(old)=>editor::Change::Tokens(Box::new(std::mem::replace(&mut self.doc.pack,*old))),
            editor::Change::Merge(old,selection,old_pack)=>{
                let ids=e.selection();
                let scene=std::mem::replace(&mut e.scene,old);
                let pack=std::mem::replace(&mut self.doc.pack,*old_pack);
                e.reset_navigation();
                e.sel=selection.first().copied(); e.extra=selection.into_iter().skip(1).collect();
                e.publish=true;e.changed=!e.baseline.matches(&e.scene);e.agent=None;e.anchor=None;
                editor::Change::Merge(scene,ids,Box::new(pack))
            }
            editor::Change::Canvas(old,selection)=>{
                let ids=e.selection();
                let scene=std::mem::replace(&mut e.scene,old);
                e.reset_navigation();
                e.sel=selection.first().copied(); e.extra=selection.into_iter().skip(1).collect();
                e.publish=true;e.changed=!e.baseline.matches(&e.scene);e.agent=None;e.anchor=None;
                editor::Change::Canvas(scene,ids)
            }
        };
        // Let Rune present the restored scene before session file I/O.
        e.defer_history_publish = e.publish && e.session.is_some() && e.held.is_empty();
        let subject=match &reverse{editor::Change::Tokens(_)=>"design system",editor::Change::Merge(..)=>"artwork and design system",_=>"artwork"};
        (if redo{&mut e.undo}else{&mut e.redo}).push(reverse);
        self.status=format!("{} · {subject}",if redo{"Redid"}else{"Undid"});
        self.tone=Tone::Quiet;
    }

    pub fn save(&mut self) {
        match self.doc.save() {
            Ok(()) => {
                self.saved = Some(self.doc.pack.clone());
                let fails = self.doc.pack.validate();
                if fails.is_empty() {
                    self.tone = Tone::Good;
                    self.status = format!("Saved {}", file_name(&self.doc.path));
                } else {
                    self.tone = Tone::Bad;
                    self.status =
                        format!("Saved, but {} check{} fail: {}", fails.len(), plural(fails.len()), fails[0]);
                }
            }
            Err(e) => {
                self.tone = Tone::Bad;
                self.status = format!("Save failed: {e}");
            }
        }
    }

    /// Writes `<stem>.raea.json` and `<stem>.baku.json`. Like `style.py`, refuses an invalid pack.
    pub fn export(&mut self) {
        let fails = self.doc.pack.validate();
        if let Some(first) = fails.first() {
            self.tone = Tone::Bad;
            self.status = format!("Export blocked: {first}");
            return;
        }
        match self.doc.export_both() {
            Ok((raea, baku)) => {
                self.tone = Tone::Good;
                self.status = format!("Exported {} and {}", file_name(&raea), file_name(&baku));
            }
            Err(e) => {
                self.tone = Tone::Bad;
                self.status = format!("Export failed: {e}");
            }
        }
    }
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

fn file_name(p: &std::path::Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn describe(n: Nudge) -> String {
    match n {
        Nudge::Swatch(r, _) => format!("palette.{r} swatch"),
        Nudge::Lightness(r, d) => format!("palette.{r} {}", if d > 0.0 { "lighter" } else { "darker" }),
        Nudge::Warmth(r, d) => format!("palette.{r} {}", if d > 0.0 { "warmer" } else { "cooler" }),
        Nudge::FontPairing(_) => "typography pairing".into(),
        Nudge::TypeScale(_) => "typography scale".into(),
        Nudge::Radius(_) => "layout.radius_px".into(),
        Nudge::Stroke(_) => "layout.stroke_px".into(),
        Nudge::Pad(_) => "layout.pad_px".into(),
        Nudge::Grain(_) => "layout.grain_opacity".into(),
        Nudge::Stiffness(_) => "motion.spring_stiffness".into(),
        Nudge::Damping(_) => "motion.spring_damping".into(),
        Nudge::EnterFrames(_) => "motion.enter_frames".into(),
        Nudge::SetCurve(_) => "motion.curve".into(),
        Nudge::SetLook(l) => format!("scene3d.look = {}", l.as_str()),
        Nudge::FreestyleStroke(_) => "scene3d.freestyle_stroke_px".into(),
        Nudge::KeyTemp(_) => "scene3d.key_temp_k".into(),
        Nudge::KeyFill(_) => "scene3d.key_fill_ratio".into(),
        Nudge::Roughness(_) => "scene3d.roughness_base".into(),
        Nudge::WorldFromBg => "scene3d.world_bg = palette.bg".into(),
        Nudge::SetShader(sh) => format!("shader.preset = {}", sh.as_str()),
        Nudge::ShaderIntensity(_) => "shader.intensity".into(),
        Nudge::ShaderScale(_) => "shader.scale".into(),
        Nudge::ShaderAnimateToggle => "shader.animate".into(),
        Nudge::ShaderTintFromAccent => "shader.tint = palette.accent".into(),
    }
}

/// Ctrl/Cmd+S saves, +E exports, +Z / +Shift+Z / +Y undo and redo.
pub fn on_key(s: &mut State, e: &KeyEvent, _tx: &mut Tx) -> bool {
    if !s.editor.file.as_os_str().is_empty() {
        return editor::key(s,e,_tx)
    }
    let Key::Text(k) = &e.key else { return false };
    if !e.mods.cmd {
        return false;
    }
    match k.to_ascii_lowercase().as_str() {
        "s" => s.save(),
        "e" => s.export(),
        "z" => { _tx.instant(); s.history(e.mods.shift) },
        "y" => { _tx.instant(); s.history(true) },
        _ => return false,
    }
    true
}

// ---------------------------------------------------------------------------------------------
// Chrome: the editor's own neutral look (separate from the pack it edits)
// ---------------------------------------------------------------------------------------------

const BG: u32 = 0x0e1012;
const PANEL: u32 = 0x15181b;
const RAISED: u32 = 0x1e2226;
const HOVER: u32 = 0x252a2f;
const EDGE: u32 = 0x2a2f35;
const INK: u32 = 0xeceef0;
const DIM: u32 = 0x949ca4;
const FAINT: u32 = 0x858f9b;
const PASS: u32 = 0x8fd4a4;
const FAIL: u32 = 0xff8a78;

const LEFT_W: f32 = 404.0;
const HEADER_H: f32 = 68.0;

fn c(rgb: u32) -> Color {
    Color::srgb(rgb)
}

fn hexc(h: &str) -> Color {
    let [r, g, b] = parse_hex(h).unwrap_or([0, 0, 0]);
    Color::srgb_u8(r, g, b)
}

fn label(v: impl Into<String>, size: f32, weight: f32, ink: u32) -> El {
    text(v.into()).font(TextStyle::new(size, weight)).color(c(ink))
}

fn mono(v: impl Into<String>, size: f32, ink: u32) -> El {
    text(v.into()).font(TextStyle::new(size, 450.0).family(Family::SystemMono).features("'tnum' 1")).color(c(ink))
}

fn heading(title: &str) -> El {
    text(title).font(TextStyle::new(chrome::metrics::CAPTION, 560.0)).color(c(DIM))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Primary,
    Selected,
    Plain,
    Icon,
}

fn button(
    key: impl Into<String>,
    title: &str,
    kind: Kind,
    enabled: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let (fill, ink, w) = match kind {
        Kind::Primary => (INK, BG, None),
        Kind::Selected => (chrome::SELECTED_ROW, chrome::SELECTED_INK, None),
        Kind::Plain => (RAISED, INK, None),
        Kind::Icon => (RAISED, INK, Some(28.0)),
    };
    let h = if kind == Kind::Icon { 28.0 } else { chrome::metrics::ROW };
    let mut b = el()
        .key(key.into())
        .role("button")
        .label(title)
        .focusable(enabled)
        .focus_ring(1.5, 1.5, c(chrome::FOCUS_RING))
        .h(h)
        .radius(8.0)
        .center()
        .fill(c(fill))
        .child(label(title, if kind == Kind::Icon { 15.0 } else { chrome::metrics::BODY }, 550.0, ink).a11y_hidden());
    b = match w {
        Some(w) => b.w(w),
        None => b.px(16.0),
    };
    if enabled {
        b.hover(if kind == Kind::Primary { c(0xffffff) } else { c(HOVER) }).on_press(action)
    } else {
        b.opacity(0.4)
    }
}

/// Dense 24px inspector button with 11.5px text and truncation so 250px inspector rows never overflow.
fn compact_btn(
    key: impl Into<String>,
    title: &str,
    kind: Kind,
    enabled: bool,
    action: impl Fn(&mut State) + 'static,
) -> El {
    let (fill, ink) = match kind {
        Kind::Primary => (INK, BG),
        Kind::Selected => (chrome::SELECTED_ROW, chrome::SELECTED_INK),
        Kind::Plain | Kind::Icon => (RAISED, INK),
    };
    let b = el()
        .key(key.into())
        .role("button")
        .label(title)
        .focusable(enabled)
        .focus_ring(1.5, 1.5, c(chrome::FOCUS_RING))
        .h(chrome::metrics::DENSE)
        .px(6.0)
        .radius(5.0)
        .center()
        .fill(c(fill))
        .child(
            label(title, chrome::metrics::CAPTION, 540.0, ink)
                .truncate()
                .a11y_hidden(),
        );
    if enabled {
        b.hover(if kind == Kind::Primary {
            c(0xffffff)
        } else {
            c(HOVER)
        })
        .on_press(action)
    } else {
        b.opacity(0.4)
    }
}

/// A labelled value with − / + nudges.
fn stepper(key: &str, title: &str, value: String, minus: Nudge, plus: Nudge) -> El {
    row()
        .key(format!("step-{key}"))
        .h(32.0)
        .center_y()
        .gap(8.0)
        .child(label(title, 13.0, 450.0, DIM).w(118.0))
        .child(mono(value, 12.5, INK).grow(1.0).shrink().truncate())
        .child(
            button(format!("{key}-minus"), "−", Kind::Icon, true, move |s| s.apply(minus))
                .label(format!("{title} down")),
        )
        .child(
            button(format!("{key}-plus"), "+", Kind::Icon, true, move |s| s.apply(plus))
                .label(format!("{title} up")),
        )
}

type SegmentItem = (String, bool, Box<dyn Fn(&mut State)>);

/// A row of choices with one selected.
fn segmented(key: &str, items: Vec<SegmentItem>) -> El {
    let mut r =
        row().key(key.to_owned()).role("radiogroup").h(32.0).padding(2.0).radius(8.0).fill(c(RAISED)).gap(2.0);
    for (i, (title, selected, action)) in items.into_iter().enumerate() {
        let mut seg = el()
            .key(format!("{key}-{i}"))
            .role("radio")
            .label(title.clone())
            .checked(selected)
            .focusable(true)
            .grow(1.0)
            .h_full()
            .px(8.0)
            .center()
            .radius(6.0)
            .child(
                label(title, 12.5, if selected { 600.0 } else { 500.0 }, if selected { INK } else { DIM })
                    .a11y_hidden(),
            )
            .on_press(move |s: &mut State| action(s));
        seg = if selected {
            seg.fill(c(HOVER)).shadow(1.0, 2.0, Color::BLACK.alpha(0.25))
        } else {
            seg.hover(c(PANEL))
        };
        r = r.child(seg);
    }
    r.motion(motion::SNAPPY)
}

fn badge(check: &ContrastCheck) -> El {
    let ok = check.passes();
    let ink = if ok { PASS } else { FAIL };
    let words = if ok {
        format!("AA {:.1} {}", check.ratio, check.bg)
    } else {
        format!("{:.1} < {} {}", check.ratio, check.min, check.bg)
    };
    el().key(format!("aa-{}-{}", check.fg, check.bg))
        .role("status")
        .label(format!(
            "{} on {}: {:.2} to 1, {}",
            check.fg,
            check.bg,
            check.ratio,
            if ok { "passes AA" } else { "fails AA" }
        ))
        .h(20.0)
        .px(6.0)
        .center()
        .radius(5.0)
        .fill(c(ink).alpha(0.12))
        .child(mono(words, 11.0, ink).a11y_hidden())
}

// ---------------------------------------------------------------------------------------------
// Header
// ---------------------------------------------------------------------------------------------

fn header(s: &State, w: f32, leading: f32, insets: rune::ChromeInsets) -> El {
    // Where the row can't fit beside Windows' own buttons, it sits below them.
    let below = insets.trailing > 0. && w < 1360.;
    let (trailing, top_inset) = if below { (0., insets.top + insets.height) } else { (insets.trailing, insets.top) };
    let p = s.pack();
    let current = p.matching_preset();
    let presets_row = segmented(
        "preset",
        presets()
            .iter()
            .enumerate()
            .map(|(i, pr)| {
                (
                    pr.name.clone(),
                    current == Some(i),
                    Box::new(move |s: &mut State| s.preset(i)) as Box<dyn Fn(&mut State)>,
                )
            })
            .collect(),
    )
    .w(372.0);
    let name = if p.name.is_empty() { p.id.clone() } else { p.name.clone() };
    let path = match &s.doc.extends {
        Some(e) => format!("{}  ·  extends {e}", s.doc.path.display()),
        None => s.doc.path.display().to_string(),
    };
    let checks = p.contrast();
    let total = checks.len();
    let fails = checks.iter().filter(|c| !c.passes()).count();
    let pass = total.saturating_sub(fails);
    let status_ink = match s.tone {
        Tone::Quiet => DIM,
        Tone::Good => PASS,
        Tone::Bad => FAIL,
    };
    row()
        .key("header")
        .h(HEADER_H + top_inset)
        .pt(top_inset)
        .pl(24.0 + leading)
        .pr(24.0 + trailing + if trailing > 0.0 { 12.0 } else { 0.0 })
        .gap(16.0)
        .center_y()
        .fill(c(PANEL))
        .window_drag()
        .child(
            col()
                .key("identity")
                .w(LEFT_W - 44.0)
                .shrink()
                .min_w(140.0)
                .gap(3.0)
                .child(row().gap(8.0).center_y().child(label(name, 16.0, 600.0, INK).shrink().truncate()).children(
                    s.dirty().then(|| {
                        el().key("dirty")
                            .role("status")
                            .label("Unsaved changes")
                            .size(7.0, 7.0)
                            .radius(3.5)
                            .fill(c(INK))
                    }),
                ))
                .child(mono(path, 11.5, FAINT).truncate_head()),
        )
        .child(presets_row)
        .child(
            col()
                .key("status")
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    label(
                        format!("AA {pass}/{total}"),
                        12.0,
                        600.0,
                        if fails == 0 { PASS } else { FAIL },
                    )
                    .key("aa-summary")
                    .truncate(),
                )
                .child(
                    label(s.status.clone(), 12.0, 450.0, status_ink).key("status-line").role("status").truncate(),
                ),
        )
        .child(button("undo", "Undo", Kind::Plain, !s.editor.undo.is_empty(), |s| s.history(false)))
        .child(if s.editor.file.as_os_str().is_empty(){button("export", "Export tokens", Kind::Plain, true, State::export)}else{button("return","← Canvas",Kind::Plain,true,|s|{s.editor.styles=false;s.editor.tab=workspace::Tab::Design})})
        .child(button("save", "Save style.json", Kind::Primary, true, State::save))
}

// ---------------------------------------------------------------------------------------------
// Left column: token controls
// ---------------------------------------------------------------------------------------------

fn section(key: &str, title: &str, rows: Vec<El>) -> El {
    col().key(key.to_owned()).gap(10.0).child(heading(title)).children(rows)
}

fn color_section(s: &State) -> El {
    let p = s.pack();
    let checks = p.contrast();
    let compact = !s.editor.file.as_os_str().is_empty();
    let mut rows = Vec::new();
    for role in REQUIRED_PALETTE {
        let hex = p.palette.get(role).unwrap_or_default().to_owned();
        let selected = s.role == role;
        let mut r = row()
            .key(format!("swatch-{role}"))
            .role("radio")
            .label(format!("{role} {hex}"))
            .checked(selected)
            .focusable(true)
            .h(40.0)
            .px(8.0)
            .gap(12.0)
            .center_y()
            .radius(8.0)
            .on_press(move |s: &mut State| {if s.role!=role{s.editor.hex=rune::TextEdit::default();}s.role=role})
            .child(el().key("chip").size(24.0, 24.0).radius(6.0).fill(hexc(&hex)).border(1.0, c(chrome::SWATCH_EDGE)))
            .child(label(role, 13.0, 550.0, INK));
        if compact {
            r = r.h(41.).child(spacer());
            if checks.iter().any(|v|v.fg==role && !v.passes()) {r=r.child(label("AA",11.5,640.,FAIL));}
            r=chrome::tip(r,&format!("swatch-{role}"),&format!("{role}  {hex}"));
        } else {
            r=r.child(mono(hex,11.5,DIM)).child(spacer())
                .child(row().key("badges").gap(6.0).children(checks.iter().filter(|c| c.fg == role).map(badge)));
        }
        r = if selected { r.fill(c(chrome::SELECTED_ROW)) } else { r.hover(c(HOVER)) };
        rows.push(r);
    }
    rows.push(
        button(
            "fine-tune",
            if s.editor.page.nudges {
                "Adjust color ▾"
            } else {
                "Adjust color ▸"
            },
            Kind::Plain,
            true,
            |s| s.editor.page.nudges = !s.editor.page.nudges,
        )
        .mt(8.),
    );
    if !s.editor.page.nudges {
        return if compact {
            col().key("color").gap(3.).children(rows)
        } else {
            section("color", "Colour", rows)
        };
    }
    let role = s.role;
    let rgb = p.palette.rgb(role);
    let lab = oklab(rgb);
    rows.push(
        col()
            .key("color-nudges")
            .mt(6.0)
            .gap(2.0)
            .child(label(format!("Nudge {role}"), 12.0, 600.0, DIM).mb(2.0))
            .child(stepper(
                "swatch",
                "Swatch",
                p.palette.get(role).unwrap_or_default().to_owned(),
                Nudge::Swatch(role, -1),
                Nudge::Swatch(role, 1),
            ))
            .child(stepper(
                "light",
                "Lightness",
                format!("L {:.3}", lab[0]),
                Nudge::Lightness(role, -0.03),
                Nudge::Lightness(role, 0.03),
            ))
            .child(stepper(
                "warm",
                "Warmth",
                format!("b {:+.3}", lab[2]),
                Nudge::Warmth(role, -0.012),
                Nudge::Warmth(role, 0.012),
            )),
    );
    if compact {col().key("color").gap(3.).children(rows)} else {section("color", "Colour", rows)}
}

fn type_section(p: &StylePack) -> El {
    let t = &p.typography;
    let mut rows = vec![
        stepper(
            "pairing",
            "Pairing",
            format!("{} / {} / {}", t.display.family, t.body.family, t.mono.family),
            Nudge::FontPairing(-1),
            Nudge::FontPairing(1),
        ),
        stepper(
            "scale",
            "Scale",
            format!("display {} · body {}", num(&t.display.size_px), num(&t.body.size_px)),
            Nudge::TypeScale(-1),
            Nudge::TypeScale(1),
        ),
    ];
    for name in REQUIRED_TYPE_ROLES {
        let r = t.role(name).expect("role");
        let ts = pack_font(r, 15.0 / num(&r.size_px).max(1.0) as f32, name == "mono");
        rows.push(
            row()
                .key(format!("type-{name}"))
                .h(28.0)
                .center_y()
                .gap(8.0)
                .child(label(name, 12.5, 450.0, DIM).w(118.0))
                .child(text(r.family.clone()).font(ts).color(c(INK)).grow(1.0).shrink().truncate())
                .child(mono(
                    format!("{} · {}px · {}", num(&r.weight), num(&r.size_px), num(&r.line_height)),
                    11.5,
                    FAINT,
                )),
        );
    }
    section("type", "Typography", rows)
}

fn layout_section(p: &StylePack) -> El {
    let l = &p.layout;
    section(
        "layout",
        "Layout & grain",
        vec![
            stepper("radius", "Radius", format!("{} px", num(&l.radius_px)), Nudge::Radius(-2), Nudge::Radius(2)),
            stepper("stroke", "Stroke", format!("{} px", num(&l.stroke_px)), Nudge::Stroke(-1), Nudge::Stroke(1)),
            stepper("pad", "Padding", format!("{} px", num(&l.pad_px)), Nudge::Pad(-4), Nudge::Pad(4)),
            stepper(
                "grain",
                "Grain",
                format!("{:.3}", num(&l.grain_opacity)),
                Nudge::Grain(-0.01),
                Nudge::Grain(0.01),
            ),
        ],
    )
}

fn motion_section(p: &StylePack) -> El {
    let m = &p.motion;
    let (w, z) = p.spring_omega_zeta();
    let curves = Curve::ALL
        .iter()
        .map(|&cv| {
            (
                cv.as_str().to_owned(),
                m.curve == cv,
                Box::new(move |s: &mut State| s.apply(Nudge::SetCurve(cv))) as Box<dyn Fn(&mut State)>,
            )
        })
        .collect();
    section(
        "motion",
        "Motion",
        vec![
            stepper(
                "stiffness",
                "Stiffness",
                format!("{}", num(&m.spring_stiffness)),
                Nudge::Stiffness(-20),
                Nudge::Stiffness(20),
            ),
            stepper(
                "damping",
                "Damping",
                format!("{}", num(&m.spring_damping)),
                Nudge::Damping(-2),
                Nudge::Damping(2),
            ),
            stepper(
                "enter",
                "Enter",
                format!("{} frames", num(&m.enter_frames)),
                Nudge::EnterFrames(-2),
                Nudge::EnterFrames(2),
            ),
            segmented("curve", curves),
            mono(format!("ω {w:.1} rad/s · ζ {z:.2} · {}", spring_words(p)), 11.5, FAINT).mt(2.0),
        ],
    )
}

fn scene_section(p: &StylePack) -> El {
    let s3 = &p.scene3d;
    let looks = Look::ALL
        .iter()
        .map(|&l| {
            (
                l.title().to_owned(),
                s3.look == l,
                Box::new(move |s: &mut State| s.apply(Nudge::SetLook(l))) as Box<dyn Fn(&mut State)>,
            )
        })
        .collect();
    let synced = s3.world_bg.eq_ignore_ascii_case(&p.palette.bg);
    section(
        "scene3d",
        "3D look & lighting",
        vec![
            segmented("look", looks),
            stepper(
                "key-temp",
                "Key light",
                format!("{} K", num(&s3.key_temp_k)),
                Nudge::KeyTemp(-200),
                Nudge::KeyTemp(200),
            ),
            stepper(
                "key-fill",
                "Key : fill",
                format!("{} : 1", num(&s3.key_fill_ratio)),
                Nudge::KeyFill(-0.25),
                Nudge::KeyFill(0.25),
            ),
            stepper(
                "rough",
                "Roughness",
                format!("{}", num(&s3.roughness_base)),
                Nudge::Roughness(-0.05),
                Nudge::Roughness(0.05),
            ),
            stepper(
                "freestyle",
                "Freestyle line",
                format!(
                    "{} px{}",
                    num(&s3.freestyle_stroke_px),
                    if s3.look == Look::Freestyle { "" } else { " · unused by this look" }
                ),
                Nudge::FreestyleStroke(-0.25),
                Nudge::FreestyleStroke(0.25),
            ),
            row()
                .key("world-bg")
                .h(32.0)
                .center_y()
                .gap(8.0)
                .child(label("World", 13.0, 450.0, DIM).w(118.0))
                .child(el().size(16.0, 16.0).radius(4.0).fill(hexc(&s3.world_bg)).border(1.0, c(EDGE)))
                .child(mono(s3.world_bg.clone(), 12.5, INK).grow(1.0))
                .child(
                    button(
                        "world-from-bg",
                        if synced { "Matches bg" } else { "Match bg" },
                        Kind::Plain,
                        !synced,
                        |s| s.apply(Nudge::WorldFromBg),
                    )
                    .h(28.0),
                ),
        ],
    )
}

fn shader_section(p: &StylePack) -> El {
    let sh = p.shader_effective();
    let active = sh.preset != ShaderPreset::None;
    let row_a = [ShaderPreset::None, ShaderPreset::FilmHalation, ShaderPreset::Risograph]
        .iter()
        .map(|&preset| {
            (
                preset.title().to_owned(),
                sh.preset == preset,
                Box::new(move |s: &mut State| s.apply(Nudge::SetShader(preset))) as Box<dyn Fn(&mut State)>,
            )
        })
        .collect();
    let row_b = [ShaderPreset::CrtScan, ShaderPreset::InkWash, ShaderPreset::DitherBayer]
        .iter()
        .map(|&preset| {
            (
                preset.title().to_owned(),
                sh.preset == preset,
                Box::new(move |s: &mut State| s.apply(Nudge::SetShader(preset))) as Box<dyn Fn(&mut State)>,
            )
        })
        .collect();
    let synced = sh.tint.eq_ignore_ascii_case(&p.palette.accent);
    section(
        "shader",
        "GPU shader & finish",
        vec![
            segmented("shader-row-a", row_a),
            segmented("shader-row-b", row_b),
            stepper(
                "shader-intensity",
                "Intensity",
                format!("{:.2}", num(&sh.intensity)),
                Nudge::ShaderIntensity(-0.05),
                Nudge::ShaderIntensity(0.05),
            ),
            stepper(
                "shader-scale",
                "Scale",
                format!("{:.2}×", num(&sh.scale)),
                Nudge::ShaderScale(-0.15),
                Nudge::ShaderScale(0.15),
            ),
            row()
                .key("shader-tint-row")
                .h(32.0)
                .center_y()
                .gap(8.0)
                .child(label("Tint", 13.0, 450.0, DIM).w(118.0))
                .child(el().size(16.0, 16.0).radius(4.0).fill(hexc(&sh.tint)).border(1.0, c(EDGE)))
                .child(mono(sh.tint.clone(), 12.5, INK).grow(1.0))
                .child(
                    button(
                        "shader-tint-from-accent",
                        if synced { "Matches accent" } else { "Match accent" },
                        Kind::Plain,
                        !synced,
                        |s| s.apply(Nudge::ShaderTintFromAccent),
                    )
                    .h(28.0),
                ),
            row()
                .key("shader-clock-row")
                .h(32.0)
                .center_y()
                .gap(8.0)
                .child(label("Clock", 13.0, 450.0, DIM).grow(1.0))
                .child(
                    button(
                        "shader-animate",
                        if sh.animate { "Live 60 fps" } else { "Static (0 idle)" },
                        if sh.animate { Kind::Primary } else { Kind::Plain },
                        active,
                        |s| s.apply(Nudge::ShaderAnimateToggle),
                    )
                    .h(28.0),
                ),
            mono(
                if active {
                    format!("WGSL · {} · live GPU shader", sh.preset.as_str())
                } else {
                    "Bypass · 0 GPU shader passes".into()
                },
                11.5,
                FAINT,
            )
            .mt(2.0),
        ],
    )
}

fn shader_disclosure(s: &State) -> El {
    let p = s.pack();
    let sh = p.shader_effective();
    let open = s.editor.page.shader_open;
    let glyph = if open { chrome::GLYPH_OPEN } else { chrome::GLYPH_CLOSED };
    let toggle = row()
        .key("shader-disclosure")
        .role("button")
        .label(format!("Finish: {}", sh.preset.title()))
        .focusable(true)
        .h(32.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(c(if open { chrome::SELECTED_ROW } else { RAISED }))
        .hover(c(HOVER))
        .on_press(|s: &mut State| {
            s.editor.page.shader_open = !s.editor.page.shader_open;
        })
        .child(label(format!("Finish: {}", sh.preset.title()), 13.0, 560.0, INK).grow(1.0).truncate())
        .child(mono(glyph, 12.0, DIM));
    let mut out = col().key("shader-wrap").gap(10.0).child(toggle);
    if open {
        out = out.child(shader_section(p));
    }
    out
}

fn controls(s: &State) -> El {
    let p = s.pack();
    col()
        .key("controls")
        .w(LEFT_W)
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .px(20.0)
        .pt(20.0)
        .pb(32.0)
        .gap(30.0)
        .fill(c(PANEL))
        .child(shader_disclosure(s))
        .child(color_section(s))
        .child(type_section(p))
        .child(layout_section(p))
        .child(motion_section(p))
        .child(scene_section(p))
}

// ---------------------------------------------------------------------------------------------
// Pack-driven type and motion
// ---------------------------------------------------------------------------------------------

/// `Family::Named` takes a `&'static str`; families come from style.json at run time, so each
/// distinct name is interned once.
fn family(name: &str) -> Family {
    static NAMES: OnceLock<Mutex<HashMap<String, &'static str>>> = OnceLock::new();
    let mut names = NAMES.get_or_init(Default::default).lock().expect("family table");
    let s: &'static str =
        names.entry(name.to_owned()).or_insert_with(|| Box::leak(name.to_owned().into_boxed_str()));
    Family::Named(s)
}

/// A pack type role at scale `k` (points per 1080p pixel). Missing families fall back to Inter;
/// the mono role falls back to the platform mono first.
fn pack_font(r: &TypeRole, k: f32, is_mono: bool) -> TextStyle {
    let size = (num(&r.size_px) as f32 * k).max(4.0);
    let fam =
        if is_mono { family(&format!("{}, Cascadia Mono, Consolas, Menlo", r.family)) } else { family(&r.family) };
    TextStyle::new(size, num(&r.weight) as f32)
        .family(fam)
        .lh(size * num(&r.line_height).max(0.5) as f32)
        .tracking(num(&r.tracking) as f32 * size)
}

/// The spring the motion bar runs: the pack's curve, read the way RAEA reads it.
fn pack_spring(p: &StylePack) -> Spring {
    let m = &p.motion;
    let secs = (num(&m.enter_frames) / 30.0).max(0.05) as f32;
    match m.curve {
        Curve::Spring => Spring::from_stiffness_damping(
            num(&m.spring_stiffness).max(1.0) as f32,
            num(&m.spring_damping).max(0.01) as f32,
            1.0,
        ),
        Curve::CubicOut => Spring::new(secs, 0.0),
        Curve::CrispStep => Spring::new(0.06, 0.0),
    }
}

fn spring_words(p: &StylePack) -> String {
    let m = &p.motion;
    match m.curve {
        Curve::Spring => {
            let (w, z) = p.spring_omega_zeta();
            let bounce = if z < 1.0 { 1.0 - z } else { 1.0 / z - 1.0 };
            format!("Spring::new({:.2}, {:.2})", std::f64::consts::TAU / w, bounce)
        }
        Curve::CubicOut => format!("ease-out {:.2} s", num(&m.enter_frames) / 30.0),
        Curve::CrispStep => "step".into(),
    }
}

// ---------------------------------------------------------------------------------------------
// Specimens
// ---------------------------------------------------------------------------------------------

/// Frame-space geometry: virtual 1080p pixels to points.
#[derive(Clone, Copy)]
struct Frame {
    k: f32,
}

impl Frame {
    fn px(&self, v: f64) -> f32 {
        v as f32 * self.k
    }
}

fn specimen(key: &str, title: &str, detail: String, extra: Option<El>, body: El) -> El {
    col()
        .key(key.to_owned())
        .gap(10.0)
        .child(
            row()
                .h(28.0)
                .center_y()
                .gap(10.0)
                .child(label(title, 13.0, 600.0, INK))
                .child(mono(detail, 11.5, FAINT).grow(1.0).shrink().truncate())
                .children(extra),
        )
        .child(body)
}

/// Deterministic film grain: sparse light and dark specks at `grain_opacity`.
fn grain(w: f32, h: f32, opacity: f64, seed: u32) -> Option<El> {
    if opacity <= 0.0 {
        return None;
    }
    let a = (opacity as f32 * 4.0).min(1.0);
    Some(
        canvas_with(move |size: [f32; 2], _scale: f32| {
            let mut sh = Shape::new();
            let mut x = seed.wrapping_mul(2_654_435_761) | 1;
            let mut next = || {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                (x as f32) / (u32::MAX as f32)
            };
            let n = ((size[0] * size[1]) / 90.0).min(6000.0) as usize;
            for i in 0..n {
                let (px, py) = (next() * size[0], next() * size[1]);
                let s = 0.6 + next() * 0.9;
                let col = if i % 2 == 0 { Color::WHITE.alpha(a * 0.5) } else { Color::BLACK.alpha(a * 0.6) };
                sh = sh.rect([px, py, s, s], col);
            }
            sh
        })
        .key(format!("grain-{seed}"))
        .a11y_hidden()
        .size(w, h)
        .absolute(0.0, 0.0),
    )
}

fn ui_brand_specimen(p: &StylePack, f: Frame, w: f32, h: f32) -> El {
    let pal = &p.palette;
    let t = &p.typography;
    let l = &p.layout;
    let outer_m = 22.0;
    let card_pad = (num(&l.pad_px) as f32 * 0.7).clamp(18.0, 32.0);
    let card_r = (num(&l.radius_px) as f32 * 0.85).clamp(4.0, 24.0);
    let btn_r = (num(&l.radius_px) as f32 * 0.65).clamp(4.0, 18.0);
    let stroke = (num(&l.stroke_px) as f32 * 0.75).clamp(1.0, 3.0);
    let headline = if p.name.trim().is_empty() {
        "Design system specimen".to_owned()
    } else {
        p.name.clone()
    };
    let checks = p.contrast();
    let pass = checks.iter().filter(|c| c.passes()).count();
    let metric = format!(
        "AA contrast · {pass}/{} · Radius {}px · Pad {}px",
        checks.len(),
        num(&l.radius_px),
        num(&l.pad_px)
    );
    let display_scale = (36.0 / num(&t.display.size_px).max(1.0) as f32).min(f.k * 0.85);
    let body_scale = (15.0 / num(&t.body.size_px).max(1.0) as f32).min(f.k * 0.95);
    let btn_scale = (13.0 / num(&t.body.size_px).max(1.0) as f32).min(f.k * 0.85);
    let mono_scale = (11.5 / num(&t.mono.size_px).max(1.0) as f32).min(f.k * 0.95);
    let card = col()
        .key("ui-brand-card")
        .absolute(outer_m, outer_m)
        .size(w - 2.0 * outer_m, h - 2.0 * outer_m)
        .padding(card_pad)
        .justify_between()
        .fill(hexc(&pal.surface))
        .radius(card_r)
        .border(stroke, hexc(&pal.border))
        .child(
            col()
                .gap(8.0)
                .child(
                    text(headline)
                        .font(pack_font(&t.display, display_scale, false))
                        .color(hexc(&pal.ink))
                        .truncate(),
                )
                .child(
                    text("Tokens, surfaces, and interactive states from style.json.")
                        .font(pack_font(&t.body, body_scale, false))
                        .color(hexc(&pal.muted))
                        .wrap(),
                ),
        )
        .child(el().key("ui-brand-rule").w_full().h(stroke).fill(hexc(&pal.border)))
        .child(
            row()
                .key("ui-brand-controls")
                .center_y()
                .gap(10.0)
                .child(
                    row()
                        .key("ui-cta-primary")
                        .h(36.0)
                        .px(16.0)
                        .center_y()
                        .radius(btn_r)
                        .fill(hexc(&pal.accent))
                        .child(
                            text("Primary action")
                                .font(pack_font(&t.body, btn_scale, false))
                                .color(hexc(&pal.on_accent)),
                        ),
                )
                .child(
                    row()
                        .key("ui-cta-secondary")
                        .h(36.0)
                        .px(14.0)
                        .center_y()
                        .radius(btn_r)
                        .fill(hexc(&pal.surface))
                        .border(stroke, hexc(&pal.border))
                        .child(
                            text("Secondary")
                                .font(pack_font(&t.body, btn_scale, false))
                                .color(hexc(&pal.ink)),
                        ),
                )
                .child(
                    row()
                        .key("ui-status-pill")
                        .h(28.0)
                        .px(10.0)
                        .center_y()
                        .radius(btn_r.min(14.0))
                        .fill(hexc(&pal.danger).alpha(0.14))
                        .border(1.0, hexc(&pal.danger).alpha(0.35))
                        .child(
                            text("Alert")
                                .font(pack_font(&t.mono, mono_scale, true))
                                .color(hexc(&pal.danger)),
                        ),
                )
                .child(spacer())
                .child(
                    text(metric)
                        .font(pack_font(&t.mono, mono_scale, true))
                        .color(hexc(&pal.muted))
                        .truncate(),
                ),
        );
    el().key("ui-brand-frame")
        .role("img")
        .label("UI and brand specimen")
        .size(w, h)
        .fill(hexc(&pal.bg))
        .border(1.0, hexc(&pal.border))
        .clip_rounded(8.0)
        .child(card)
        .children(grain(w, h, num(&l.grain_opacity), 1))
}

fn type_surfaces_specimen(p: &StylePack, _f: Frame, w: f32, h: f32) -> El {
    let pal = &p.palette;
    let t = &p.typography;
    let l = &p.layout;
    let pad = 18.0;
    let r = (num(&l.radius_px) as f32 * 0.5).clamp(4.0, 12.0);
    let mono_tag = pack_font(&t.mono, 11.0 / num(&t.mono.size_px).max(1.0) as f32, true);
    let type_row = |role_name: &str, sample: String, style: TextStyle, color: Color| {
        row()
            .center_y()
            .gap(10.0)
            .child(text(role_name.to_owned()).font(mono_tag.clone()).color(hexc(&pal.muted)).w(62.0))
            .child(text(sample).font(style).color(color).grow(1.0).shrink().truncate())
    };
    let swatches = [
        ("bg", &pal.bg),
        ("surface", &pal.surface),
        ("border", &pal.border),
        ("accent", &pal.accent),
    ];
    let swatch_row = row().key("surface-swatches").gap(8.0).children(swatches.iter().map(|(role_name, hex)| {
        row()
            .key(format!("spec-swatch-{role_name}"))
            .grow(1.0)
            .min_w(0.0)
            .h(34.0)
            .px(8.0)
            .gap(7.0)
            .center_y()
            .radius(r)
            .fill(hexc(&pal.bg))
            .border(1.0, hexc(&pal.border))
            .child(
                el().size(14.0, 14.0)
                    .radius(4.0)
                    .fill(hexc(hex))
                    .border(1.0, hexc(&pal.border)),
            )
            .child(
                text((*role_name).to_owned())
                    .font(mono_tag.clone())
                    .color(hexc(&pal.ink))
                    .truncate(),
            )
    }));
    let body = col()
        .key("type-surfaces-content")
        .absolute(0.0, 0.0)
        .size(w, h)
        .padding(pad)
        .justify_between()
        .child(
            col()
                .gap(7.0)
                .child(type_row(
                    "Display",
                    format!("{} · {}px", t.display.family, num(&t.display.size_px)),
                    pack_font(&t.display, 21.0 / num(&t.display.size_px).max(1.0) as f32, false),
                    hexc(&pal.ink),
                ))
                .child(type_row(
                    "Headline",
                    format!("{} · {}px", t.headline.family, num(&t.headline.size_px)),
                    pack_font(&t.headline, 16.0 / num(&t.headline.size_px).max(1.0) as f32, false),
                    hexc(&pal.ink),
                ))
                .child(type_row(
                    "Body",
                    "Readable interface copy and controls".to_owned(),
                    pack_font(&t.body, 13.5 / num(&t.body.size_px).max(1.0) as f32, false),
                    hexc(&pal.muted),
                ))
                .child(type_row(
                    "Mono",
                    format!("0123456789 · {}px", num(&t.mono.size_px)),
                    pack_font(&t.mono, 12.0 / num(&t.mono.size_px).max(1.0) as f32, true),
                    hexc(&pal.muted),
                )),
        )
        .child(swatch_row);
    el().key("type-surfaces-frame")
        .role("img")
        .label("Type and surfaces specimen")
        .size(w, h)
        .fill(hexc(&pal.surface))
        .border(1.0, hexc(&pal.border))
        .clip_rounded(8.0)
        .child(body)
        .children(grain(w, h, num(&l.grain_opacity), 2))
}

fn title_card(p: &StylePack, f: Frame, w: f32, h: f32) -> El {
    ui_brand_specimen(p, f, w, h)
}

fn lower_third(p: &StylePack, f: Frame, w: f32, h: f32) -> El {
    type_surfaces_specimen(p, f, w, h)
}

fn data_callout(p: &StylePack, f: Frame, w: f32, h: f32) -> El {
    type_surfaces_specimen(p, f, w, h)
}

fn motion_board(s: &State, f: Frame, w: f32, h: f32) -> El {
    let p = s.pack();
    let pal = &p.palette;
    let t = &p.typography;
    let pad = f.px(num(&p.layout.pad_px)).max(14.0);
    let spring = if s.snappy { motion::SNAPPY } else { pack_spring(p) };
    let knob = (h * 0.2).clamp(18.0, 44.0);
    let track_w = w - 2.0 * pad;
    let x = if s.flip { track_w - knob } else { 0.0 };
    let r = f.px(num(&p.layout.radius_px)).min(knob / 2.0);
    let lane_y = h * 0.5 - knob / 2.0;
    let rail_h = f.px(num(&p.layout.stroke_px)).max(2.0);
    el().key("motion-frame")
        .role("img")
        .label("Spring motion specimen")
        .size(w, h)
        .fill(hexc(&pal.surface))
        .clip_rounded(6.0)
        .child(
            text(if s.snappy {
                "motion::SNAPPY".to_owned()
            } else {
                format!("{} · enter {}f", p.motion.curve.as_str(), num(&p.motion.enter_frames))
            })
            .font(pack_font(&t.lower_third, f.k * 1.3, false))
            .color(hexc(&pal.ink))
            .absolute(pad, pad),
        )
        .child(
            el().key("rail")
                .size(track_w, rail_h)
                .absolute(pad, lane_y + knob / 2.0 - rail_h / 2.0)
                .fill(hexc(&pal.border)),
        )
        .child(
            el().key("trail")
                .size((x + knob / 2.0).max(1.0), rail_h)
                .absolute(pad, lane_y + knob / 2.0 - rail_h / 2.0)
                .fill(hexc(&pal.accent))
                .motion(spring),
        )
        .child(
            el().key("knob")
                .size(knob, knob)
                .absolute(pad + x, lane_y)
                .radius(r)
                .fill(hexc(&pal.accent))
                .motion(spring),
        )
        .child(
            text(spring_words(p))
                .font(pack_font(&t.mono, f.k * 1.3, true))
                .color(hexc(&pal.muted))
                .absolute(pad, h - pad - f.px(num(&t.mono.size_px) * 1.3 * num(&t.mono.line_height))),
        )
}

fn circle(cx: f32, cy: f32, r: f32) -> Vec<[f32; 2]> {
    (0..72)
        .map(|i| {
            let a = i as f32 / 72.0 * std::f32::consts::TAU;
            [cx + r * a.cos(), cy + r * a.sin()]
        })
        .collect()
}

fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Vec<[f32; 2]> {
    (0..72)
        .map(|i| {
            let a = i as f32 / 72.0 * std::f32::consts::TAU;
            [cx + rx * a.cos(), cy + ry * a.sin()]
        })
        .collect()
}

fn rgb_color(rgb: [u8; 3]) -> Color {
    Color::srgb_u8(rgb[0], rgb[1], rgb[2])
}

/// Lights a base colour: `lit` 0 is the fill side, 1 the full key. Linear-light multiply.
fn shade(base: [u8; 3], key: [u8; 3], world: [u8; 3], lit: f64, fill_ratio: f64) -> [u8; 3] {
    let ambient = 1.0 / fill_ratio.max(1.0);
    let i = ambient + (1.0 - ambient) * lit.clamp(0.0, 1.0);
    let mut out = [0u8; 3];
    for ch in 0..3 {
        let b = srgb_to_linear(f64::from(base[ch]) / 255.0);
        let k = srgb_to_linear(f64::from(key[ch]) / 255.0);
        let w = srgb_to_linear(f64::from(world[ch]) / 255.0);
        let light = k * i + w * 0.15 * (1.0 - lit);
        out[ch] = (linear_to_srgb((b * light).clamp(0.0, 1.0)) * 255.0).round() as u8;
    }
    out
}

/// The 3D lighting mood: a lit sphere on a floor in the pack's look.
fn mood_shape(p: &StylePack, f: Frame, size: [f32; 2]) -> Shape {
    let s3 = &p.scene3d;
    let pal = &p.palette;
    let world = parse_hex(&s3.world_bg).unwrap_or([0, 0, 0]);
    let base = pal.rgb("accent");
    let key = kelvin_rgb(num(&s3.key_temp_k));
    let fill = num(&s3.key_fill_ratio);
    let rough = num(&s3.roughness_base).clamp(0.0, 1.0);
    let (w, h) = (size[0], size[1]);
    let r = h * 0.3;
    let (cx, cy) = (w * 0.5, h * 0.48);
    let light = [-0.55f32, -0.65];
    let world_c = rgb_color(world);
    let floor = rgb_color(shade(pal.rgb("surface"), key, world, 0.35, fill));
    let mut sh = Shape::new().rect([0.0, 0.0, w, h], world_c).rect([0.0, cy + r * 0.82, w, h], floor);
    // Contact shadow, darker the higher the key : fill ratio.
    let shadow_a = (0.25 + 0.05 * fill as f32).min(0.7);
    sh = sh.fill(ellipse(cx + r * 0.25, cy + r * 0.95, r * 1.05, r * 0.2), Color::BLACK.alpha(shadow_a));
    // Freestyle draws the horizon as a line, behind the sphere.
    let line = f.px(num(&s3.freestyle_stroke_px)).max(0.5) * 2.0;
    if s3.look == Look::Freestyle {
        sh = sh.line(
            [0.0, cy + r * 0.82],
            [w, cy + r * 0.82],
            line * 0.75,
            LineCap::Butt,
            hexc(&pal.ink).alpha(0.8),
        );
    }

    let bands: usize = match s3.look {
        Look::Pbr => 9,
        Look::Painted => 4,
        Look::Cartoon => 2,
        Look::Freestyle => 3,
        Look::Pixel => 0,
    };
    if s3.look == Look::Pixel {
        let cell = (f.px(16.0)).max(4.0);
        let n = (2.0 * r / cell).ceil() as i32;
        for gy in 0..n {
            for gx in 0..n {
                let (x0, y0) = (cx - r + gx as f32 * cell, cy - r + gy as f32 * cell);
                let (nx, ny) = ((x0 + cell / 2.0 - cx) / r, (y0 + cell / 2.0 - cy) / r);
                let d2 = nx * nx + ny * ny;
                if d2 > 1.0 {
                    continue;
                }
                let nz = (1.0 - d2).sqrt();
                let lz = (1.0 - light[0] * light[0] - light[1] * light[1]).max(0.0).sqrt();
                let lambert = (nx * light[0] + ny * light[1] + nz * lz).max(0.0);
                let q = (lambert * 4.0).floor() / 3.0;
                sh = sh.rect([x0, y0, cell, cell], rgb_color(shade(base, key, world, f64::from(q.min(1.0)), fill)));
            }
        }
    } else {
        // Toon-ball banding: each band a smaller disc pushed toward the light.
        for i in 0..bands {
            let t = i as f32 / bands as f32;
            let rr = r * (1.0 - t * 0.82);
            let off = r - rr;
            let lit = (i as f64 + if bands == 2 { 0.0 } else { 0.5 })
                / (bands as f64 - if bands == 2 { 1.0 } else { 0.0 });
            let col = rgb_color(shade(base, key, world, lit, fill));
            sh = sh.fill(circle(cx + light[0] * off, cy + light[1] * off, rr), col);
        }
        // Specular highlight: tight and bright when smooth, broad and faint when rough.
        let hr = r * (0.06 + 0.3 * rough as f32);
        let ha = ((1.0 - rough) * 0.85 + 0.05) as f32;
        let hl = rgb_color(key).alpha(if s3.look == Look::Painted { ha * 0.6 } else { ha });
        sh = sh.fill(circle(cx + light[0] * r * 0.5, cy + light[1] * r * 0.5, hr), hl);
    }
    if s3.look == Look::Freestyle {
        let mut ring = circle(cx, cy, r);
        ring.push(ring[0]);
        sh = sh.stroke(ring, line, hexc(&pal.ink));
    } else if s3.look == Look::Cartoon {
        let mut ring = circle(cx, cy, r);
        ring.push(ring[0]);
        sh = sh.stroke(ring, f.px(4.0).max(1.0), Color::BLACK.alpha(0.55));
    }
    // Key light chip, top left.
    sh = sh.fill(circle(18.0, 18.0, 7.0), rgb_color(key));
    sh
}

fn mood_board(p: &StylePack, f: Frame, w: f32, h: f32) -> El {
    let pack = p.clone();
    let s3 = &p.scene3d;
    el().key("mood-frame")
        .role("img")
        .label(format!(
            "3D lighting mood: {} look, {} K key, {} to 1 key to fill",
            s3.look.as_str(),
            num(&s3.key_temp_k),
            num(&s3.key_fill_ratio)
        ))
        .size(w, h)
        .clip_rounded(6.0)
        .child(
            canvas_with(move |size: [f32; 2], _scale: f32| mood_shape(&pack, f, size))
                .key("mood-canvas")
                .size(w, h),
        )
        .child(
            mono(
                format!(
                    "{} · {} K · {} : 1 · rough {}",
                    s3.look.title(),
                    num(&s3.key_temp_k),
                    num(&s3.key_fill_ratio),
                    num(&s3.roughness_base)
                ),
                11.0,
                INK,
            )
            .absolute(32.0, 11.0),
        )
}

fn canvas_board(s: &State, cx: &mut Cx<State>) -> El {
    let p = s.pack();
    let (win_w, _) = cx.window_size();
    let pad = 28.0;
    let avail = (win_w - LEFT_W - 1.0 - 2.0 * pad).clamp(480.0, 1180.0);
    let f = Frame { k: avail / 1920.0 };
    let (fw, fh) = (avail, (avail * 0.34).clamp(260.0, 340.0));
    let gap = 20.0;
    let (hw, hh) = ((avail - gap) / 2.0, (avail - gap) / 2.0 * 9.0 / 16.0);
    let motion_extra = row()
        .gap(8.0)
        .center_y()
        .child(
            segmented(
                "spring-source",
                vec![
                    (
                        "Pack spring".to_owned(),
                        !s.snappy,
                        Box::new(|s: &mut State| s.snappy = false) as Box<dyn Fn(&mut State)>,
                    ),
                    ("motion::SNAPPY".to_owned(), s.snappy, Box::new(|s: &mut State| s.snappy = true)),
                ],
            )
            .w(230.0),
        )
        .child(button("replay", "Replay", Kind::Plain, true, |s| s.flip = !s.flip).h(32.0));
    col()
        .key("canvas")
        .grow(1.0)
        .min_w(0.0)
        .h_full()
        .min_h(0.0)
        .scroll(ScrollSpec::default())
        .px(pad)
        .pt(18.0)
        .pb(32.0)
        .gap(22.0)
        .fill(c(BG))
        .child(specimen(
            "spec-brand",
            "UI & Brand Specimen",
            format!(
                "display {}px · body {}px · radius {}px{}",
                num(&p.typography.display.size_px),
                num(&p.typography.body.size_px),
                num(&p.layout.radius_px),
                scene_shader_tag(p),
            ),
            None,
            shaded(ui_brand_specimen(p, f, fw, fh), p),
        ))
        .child(
            row()
                .key("row-2")
                .gap(gap)
                .child(
                    specimen(
                        "spec-type-surfaces",
                        "Type & Surfaces",
                        format!(
                            "{} / {} / {}",
                            p.typography.display.family, p.typography.body.family, p.typography.mono.family
                        ),
                        None,
                        shaded(type_surfaces_specimen(p, Frame { k: f.k * 2.0 * hw / fw }, hw, hh), p),
                    )
                    .w(hw),
                )
                .child(
                    specimen(
                        "spec-motion",
                        "Motion & Spring",
                        String::new(),
                        Some(motion_extra),
                        motion_board(s, Frame { k: f.k * 2.0 * hw / fw }, hw, hh),
                    )
                    .w(hw),
                ),
        )
        .child(
            row()
                .key("row-3")
                .gap(gap)
                .child(
                    specimen(
                        "spec-mood",
                        "3D lighting mood",
                        format!("3D look · {}", p.scene3d.look.as_str()),
                        None,
                        shaded(mood_board(p, Frame { k: f.k * 2.0 * hw / fw }, hw, hh), p),
                    )
                    .w(hw),
                ),
        )
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let start = s.shell.prefs.telemetry_enabled.then(std::time::Instant::now);
    // GNOME leaves the window buttons to the app. By default they follow the desktop's light or
    // dark setting, which can leave them black on Atomic's dark bar.
    #[cfg(target_os = "linux")]
    cx.caption_color(c(INK));
    let tree = if !s.shell.no_tabs && s.editor.file.as_os_str().is_empty() {
        system(s, cx)
    } else {
        workspace::view(s, cx)
    };
    if let Some(start) = start {
        crate::diagnostics::view(start, s.shell.home.open);
    }
    if crate::headless::dialog_open() { tree.child(dialog_scrim()) } else { tree }
}
/// Holds the project still while a file window from another program is open.
fn dialog_scrim() -> El {
    let hint = if crate::headless::closing() {
        "Answer the question window, or press Esc to go back"
    } else {
        "Choose in the file window, or press Esc to go back"
    };
    el().key("dialog-scrim").role("status").label(hint)
        .absolute(0., 0.).w_full().h_full().center().hit()
        .fill(Color::BLACK.alpha(0.45))
        .on_press(|_: &mut State| {})
        .on_secondary_press(|_: &mut State, _, _| {})
        .on_wheel(|_: &mut State, _, _| true)
        .on_magnify(|_: &mut State, _, _| true)
        .child(row().h(40.).px(16.).center_y().radius(10.).fill(c(RAISED)).border(1., c(EDGE))
            .child(label(hint, 13., 520., INK)))
}
fn system(s:&State,cx:&mut Cx<State>)->El{
    let insets = cx.chrome_insets();
    let leading = cx.titlebar_inset().max(insets.leading);
    col()
        .key("window")
        .w_full()
        .h_full()
        .fill(c(BG))
        .child(header(s, cx.window_size().0, leading, insets))
        .child(el().key("header-rule").w_full().h(1.0).fill(c(EDGE)))
        .child(
            row()
                .key("body")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .child(controls(s))
                .child(el().key("column-rule").w(1.0).h_full().fill(c(EDGE)))
                .child(canvas_board(s, cx)),
        )
}

fn shaded(node: El, p: &StylePack) -> El {
    match crate::shaders::element_shader(p) {
        Some(shader) => node.shader(shader),
        None => node,
    }
}

fn scene_shader_tag(p: &StylePack) -> String {
    let sh = p.shader_effective();
    if sh.preset == ShaderPreset::None { String::new() } else { format!(" · shader {}", sh.preset.as_str()) }
}

/// Scenes for headless snapshots (`--scene NAME`).
pub fn scene_paper(s: &mut State) {
    s.preset(1);
}
pub fn scene_slate(s: &mut State) {
    s.preset(2);
}
pub fn scene_fail(s: &mut State) {
    s.role = "ink";
    for _ in 0..12 {
        s.apply(Nudge::Lightness("ink", -0.06));
    }
}
pub fn scene_snappy(s: &mut State) {
    s.snappy = true;
}
pub fn scene_halation(s: &mut State) {
    s.apply(Nudge::SetShader(ShaderPreset::FilmHalation));
}
pub fn scene_riso(s: &mut State) {
    s.apply(Nudge::SetShader(ShaderPreset::Risograph));
}
pub fn scene_crt(s: &mut State) {
    s.apply(Nudge::SetShader(ShaderPreset::CrtScan));
}
pub fn scene_ink(s: &mut State) {
    s.apply(Nudge::SetShader(ShaderPreset::InkWash));
}
pub fn scene_dither(s: &mut State) {
    s.apply(Nudge::SetShader(ShaderPreset::DitherBayer));
}
pub fn scene_onboarding(s: &mut State) {
    s.shell.no_tabs = true;
    home::enter(s, false);
    onboarding::start(s);
}
pub fn scene_onboarding_2(s: &mut State) {
    scene_onboarding(s);
    s.shell.onboarding.step = 1;
}
pub fn scene_onboarding_3(s: &mut State) {
    scene_onboarding(s);
    s.shell.onboarding.step = 2;
}
pub fn scene_onboarding_4(s: &mut State) {
    scene_onboarding(s);
    s.shell.onboarding.step = 3;
}

pub fn default_path() -> PathBuf {
    PathBuf::from("style.json")
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn press(rt: &mut Runtime<State>, key: &str) {
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("no element {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        for _ in 0..3 {
            rt.frame(1.0 / 60.0);
        }
    }

    #[test]
    fn header_and_controls_edit_save_and_undo() {
        let dir = std::env::temp_dir().join(format!("flatbed-style-ui-{}", std::process::id()));
        let path = dir.join("style.json");
        let state = State::new(Document::new(&path, editorial_warm()), false);
        let env = Env { system_dark: true, scale: 1.0 };
        let mut rt = Runtime::new(state, view, (1480.0, 940.0), env);
        rt.frame(0.0);
        assert!(rt.state.dirty(), "a new pack starts unsaved");

        press(&mut rt, "preset-2");
        assert_eq!(rt.state.pack().palette, studio_slate().palette, "preset switcher applies tokens");
        assert_eq!(rt.state.pack().id, "editorial-warm", "and keeps the pack's id");

        press(&mut rt, "undo");
        assert_eq!(rt.state.pack().palette, editorial_warm().palette);

        press(&mut rt, "swatch-muted");
        assert_eq!(rt.state.role, "muted");
        press(&mut rt, "fine-tune");
        press(&mut rt, "light-plus");
        assert_ne!(rt.state.pack().palette.muted, editorial_warm().palette.muted, "nudge edits the selected role");
        assert_eq!(rt.state.pack().palette.accent, editorial_warm().palette.accent);

        press(&mut rt, "save");
        assert!(!rt.state.dirty());
        assert_eq!(StylePack::load(&path).unwrap(), *rt.state.pack());
        press(&mut rt, "export");
        assert!(
            dir.join("style.raea.json").is_file() && dir.join("style.baku.json").is_file(),
            "{}",
            rt.state.status
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_refuses_a_failing_pack() {
        let dir = std::env::temp_dir().join(format!("flatbed-style-fail-{}", std::process::id()));
        let mut s = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        scene_fail(&mut s);
        s.export();
        assert_eq!(s.tone, Tone::Bad);
        assert!(s.status.starts_with("Export blocked: Contrast ink"), "{}", s.status);
        assert!(!dir.join("style.raea.json").exists());
    }

    #[test]
    fn inspector_secondary_groups_default_collapsed_and_expand_on_toggle_and_deeplink() {
        let dir = std::env::temp_dir().join(format!("atomic-phase2-insp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut state = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        editor::open(&mut state, dir.join("atomic.json")).unwrap();
        let frame_id = state
            .editor
            .scene
            .order
            .iter()
            .copied()
            .find(|&id| state.editor.scene.nodes[id].is_frame())
            .expect("initial frame");
        state.editor.select_layer_for_test(frame_id);

        let env = Env { system_dark: true, scale: 1.0 };
        let mut rt = Runtime::new(state, view, (1480.0, 940.0), env);
        rt.frame(0.0);

        // Core sections stay open by default.
        assert!(rt.find("app-scrub-opacity").is_some(), "Appearance/Layout must stay visible");
        assert!(rt.find("fill-menu").is_some(), "Fill must stay visible");
        assert!(rt.find("section-Stroke").is_some(), "Stroke must stay visible");

        // Secondary disclosure rows are present and collapsed by default.
        assert!(rt.find("disclosure-effects").is_some());
        assert!(rt.find("disclosure-motion").is_some());
        assert!(rt.find("disclosure-checks").is_some());
        assert!(rt.find("eff-open-gradient").is_none(), "Effects & finish should default collapsed");
        assert!(rt.find("motion-add-hover").is_none(), "Motion & prototype should default collapsed");
        assert!(rt.find("lint-status-panel").is_none(), "Checks should default collapsed");

        // Toggling disclosure rows expands them.
        press(&mut rt, "disclosure-effects");
        assert!(rt.find("eff-open-gradient").is_some(), "Effects & finish should expand on toggle");
        press(&mut rt, "disclosure-motion");
        assert!(rt.find("motion-add-hover").is_some(), "Motion & prototype should expand on toggle");
        press(&mut rt, "disclosure-checks");
        assert!(rt.find("lint-status-panel").is_some(), "Checks should expand on toggle");

        // Deeplinking via preview_controls / show_section expands the targeted group cleanly.
        rt.update(|s, _| s.editor.preview_controls("checks"));
        rt.frame(1.0 / 60.0);
        assert!(rt.find("lint-status-panel").is_some(), "show_section(\"checks\") must expand Checks");
        assert!(rt.find("motion-add-hover").is_none(), "other groups stay collapsed on deeplink");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resting_canvas_status_is_quiet_and_nested_layers_default_collapsed() {
        let dir = std::env::temp_dir().join(format!("atomic-phase2-layers-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let atomic_path = dir.join("atomic.json");

        let mut scene = crate::scene::Scene::default();
        let frame_id = scene.add(crate::scene::Node::new("Frame", 0., 0.));
        let mut child = crate::scene::Node::new("Square", 24., 24.);
        child.name = "NestedBox".into();
        child.parent = Some(frame_id);
        let child_id = scene.add(child);
        std::fs::write(&atomic_path, serde_json::to_vec(&scene).unwrap()).unwrap();

        let mut state = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        editor::open(&mut state, atomic_path).unwrap();

        // Resting canvas status must be quiet (no permanent 4-part tutorial hint string).
        assert!(
            !state.status.contains("Drag shapes to move")
                && !state.status.contains("Space+drag to pan"),
            "unexpected permanent tutorial hint in resting status: {}",
            state.status
        );
        assert!(state.status.is_empty(), "resting status should be empty, got: {}", state.status);

        // Container frame with children starts collapsed in Layers until expanded or child selected.
        assert!(
            state.editor.is_layer_collapsed(frame_id),
            "container frame with children should be collapsed by default"
        );
        state.editor.select_layer_for_test(child_id);
        assert!(
            !state.editor.is_layer_collapsed(frame_id),
            "selecting a nested child must auto-expand its ancestor frame"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn settings_preview_browser_picker_updates_prefs() {
        let dir = std::env::temp_dir().join(format!("atomic-phase2-prefs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut state = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        editor::open(&mut state, dir.join("atomic.json")).unwrap();
        assert_eq!(state.shell.prefs.preview_browser, crate::recent::PreviewBrowser::SystemDefault);

        let env = Env { system_dark: true, scale: 1.0 };
        let mut rt = Runtime::new(state, view, (1480.0, 940.0), env);
        rt.frame(0.0);

        press(&mut rt, "settings");
        press(&mut rt, "settings-ExportPreview");

        press(&mut rt, "preview-browser-chrome");
        assert_eq!(rt.state.shell.prefs.preview_browser, crate::recent::PreviewBrowser::Chrome);

        press(&mut rt, "preview-browser-arc");
        assert_eq!(rt.state.shell.prefs.preview_browser, crate::recent::PreviewBrowser::Arc);

        press(&mut rt, "preview-browser-default");
        assert_eq!(
            rt.state.shell.prefs.preview_browser,
            crate::recent::PreviewBrowser::SystemDefault
        );

        let custom = if cfg!(windows) {
            PathBuf::from(r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe")
        } else {
            PathBuf::from("/usr/bin/brave")
        };
        rt.state.shell.custom_browser_path = rune::TextEdit::new(&custom.display().to_string());
        rt.frame(1.0 / 60.0);
        press(&mut rt, "preview-browser-custom-apply");
        assert_eq!(
            rt.state.shell.prefs.preview_browser,
            crate::recent::PreviewBrowser::Custom { path: custom }
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn decision_secret_sealed_cache_updates_on_save_and_clear() {
        let dir = std::env::temp_dir().join(format!("atomic-secret-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let prev = std::env::var_os("ATOMIC_SECRET_DIR");
        // SAFETY: isolated temp secret directory restored before test returns.
        unsafe { std::env::set_var("ATOMIC_SECRET_DIR", &dir) };

        let mut state = State::new(Document::new(&dir.join("style.json"), editorial_warm()), false);
        editor::open(&mut state, dir.join("atomic.json")).unwrap();
        state.shell.prefs.decision_mode = crate::recent::DecisionComputeMode::ByoKey;

        let env = Env { system_dark: true, scale: 1.0 };
        let mut rt = Runtime::new(state, view, (1480.0, 940.0), env);
        rt.frame(0.0);

        press(&mut rt, "settings");
        press(&mut rt, "settings-ExportPreview");
        assert_eq!(rt.state.shell.decision_secret_sealed, [false, false]);

        rt.state.shell.decision_secret_input = rune::TextEdit::new("test-decision-key-12345");
        rt.frame(1.0 / 60.0);
        press(&mut rt, "decision-secret-save");
        assert!(rt.state.shell.decision_secret_sealed[0], "saving BYO key must update cached flag");

        press(&mut rt, "decision-secret-clear");
        assert!(!rt.state.shell.decision_secret_sealed[0], "clearing BYO key must clear cached flag");

        match prev {
            Some(v) => unsafe { std::env::set_var("ATOMIC_SECRET_DIR", v) },
            None => unsafe { std::env::remove_var("ATOMIC_SECRET_DIR") },
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

pub fn quitting(s: &mut State, _: &mut Tx) {
    project::recover::quitting(s);
}

pub fn open_home_on_launch(s: &mut State) {
    home::open_on_launch(s);
}

pub fn show_workspace(s:&mut State,name:&str){
 use workspace::Tab;
 workspace::switch(s,match name{"system"=>Tab::System,"moodboard"=>Tab::Mood,"exports"=>Tab::Exports,"versions"=>Tab::Versions,"flows"=>Tab::Flows,_=>Tab::Design});
 if matches!(name,"hover"|"shortcuts"|"gradient"|"inspect"|"finish"|"layout"|"light"|"wheel"|"clearance"|"xray"){s.editor.preview_controls(name);}
 if name=="xray"{let p=s.pack().clone();s.editor.refresh_audit_now(&p);}
 if name=="ask"{s.editor.ask=true;s.editor.scope=s.editor.selection();}
 if name=="branches" { s.editor.branch_menu=true; }
 if name=="alternative" {
     let e=&mut s.editor;
     if let Some(frame)=e.scene.order.iter().copied().find(|&i|e.scene.nodes[i].parent.is_none() && e.scene.nodes[i].is_frame())
         && let Ok((next,_,copies))=crate::variation::beside(&e.scene,e.scene.clone(),&[frame]) {
         e.scene=next;
         e.select_ids(copies);
     }
 }
 if name=="compare" { workspace::open_next_pending_branch(s); }
 if matches!(name,"text-selection"|"multi-selection") {
     let count=if name=="multi-selection" {2} else {1};
     let ids=s.editor.scene.order.iter().copied().filter(|id|s.editor.scene.nodes[*id].text.is_some()).take(count).collect();
     s.editor.select_ids(ids);
 }
 navigation::preview(s,name);
}
