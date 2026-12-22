//! A transition is a preview of two versioned frames. Scrubbing never edits the document.
use super::*;
use crate::{
    animation::Clip,
    scene::{Id, Node, Scene},
};
use std::time::{Duration, Instant};

pub(crate) struct Preview {
    ids: [Id; 2],
    layers: Vec<(Id, Node)>,
    style: StylePack,
    pub(crate) clip: Clip,
    pub(super) index: u32,
    playing: Option<(Instant, u32)>,
    title: String,
}
impl Preview {
    pub(super) fn pause(&mut self){self.playing=None;}
    pub(super) fn title(&self) -> &str {
        &self.title
    }
    pub(super) fn ids(&self) -> [Id; 2] {
        self.ids
    }
    fn matches(&self, e: &editor::Editor, p: &StylePack) -> bool {
        if p != &self.style
            || !e.selected_only
            || pair(e).is_none_or(|ids| ids != self.ids && ids != [self.ids[1], self.ids[0]])
        {
            return false;
        }
        e.scene
            .scope(&self.ids)
            .into_iter()
            .eq(self.layers.iter().map(|(k, _)| *k))
            && self
                .layers
                .iter()
                .all(|(k, n)| e.scene.nodes.get(*k) == Some(n))
    }
    fn seek(&mut self, target: u32) {
        self.playing = None;
        self.index = target.min(self.clip.frames() - 1);
    }
}

pub(super) fn pair(e: &editor::Editor) -> Option<[Id; 2]> {
    let ids = e.selection();
    let &[last, first] = ids.as_slice() else {
        return None;
    };
    [first, last]
        .iter()
        .all(|k| e.scene.nodes.get(*k).is_some_and(Node::is_frame))
        .then_some([first, last])
}

pub(super) fn begin(s: &mut State, ids: [Id; 2], index: u32) -> Result<(), String> {
    let e = &mut s.editor;
    let scene = e.output_for(&ids, e.mono)?;
    let clip = Clip::new(&scene, ids[0], ids[1], &s.doc.pack)?;
    if index >= clip.frames() {
        return Err(format!("Choose a frame from 0 to {}", clip.frames() - 1));
    }
    let layers = e
        .scene
        .scope(&ids)
        .into_iter()
        .map(|id| (id, e.scene.nodes[id].clone()))
        .collect();
    let title = format!(
        "{} → {}",
        scene.nodes[ids[0]]
            .label()
            .chars()
            .take(50)
            .collect::<String>(),
        scene.nodes[ids[1]]
            .label()
            .chars()
            .take(50)
            .collect::<String>()
    );
    e.sequence = Some(Preview {
        ids,
        layers,
        style: s.doc.pack.clone(),
        clip,
        index,
        playing: None,
        title,
    });
    e.sel = Some(ids[1]);
    e.extra = vec![ids[0]];
    e.selected_only = true;
    s.status =
        "Drag the playhead to choose a still. Movie formats export the full transition.".into();
    s.tone = Tone::Quiet;
    Ok(())
}
pub(super) fn refresh(s: &mut State) {
    if let Some(p) = s.editor.sequence.take() {
        if let Err(err) = begin(s, p.ids, p.index) {
            s.status = err;
            s.tone = Tone::Bad;
        }
    }
}
pub(super) fn still(e: &editor::Editor) -> Result<Scene, String> {
    match &e.sequence {
        Some(p) => p.clip.sample(p.index),
        None => e.export_scene(),
    }
}
pub(super) fn tick(s: &mut State, tx: &mut Tx) -> bool {
    let Some(p) = s.editor.sequence.as_ref() else {
        return false;
    };
    if !p.matches(&s.editor, s.pack()) {
        s.editor.sequence = None;
        s.status = "Artwork changed. Restart the transition to use the new frames.".into();
        return true;
    }
    let Some((when, first)) = p.playing else {
        return false;
    };
    let p = s.editor.sequence.as_mut().unwrap();
    let elapsed = when.elapsed();
    let next = first
        .saturating_add((elapsed.as_secs_f64() * 30.) as u32)
        .min(p.clip.frames() - 1);
    let changed = p.index != next;
    p.index = next;
    if next + 1 == p.clip.frames() {
        p.playing = None;
    } else {
        let due = Duration::from_secs_f64((next + 1 - first) as f64 / 30.);
        tx.wake_after(due.saturating_sub(elapsed).max(Duration::from_millis(2)));
    }
    changed
}
/// Replace only the start frame in the draw list. Scene, history and leases stay untouched.
pub(super) fn on_canvas(e: &editor::Editor) -> Option<Scene> {
    let p = e.sequence.as_ref()?;
    let sample = p.clip.sample(p.index).ok()?;
    let mut view = e.scene.clone();
    for (id, n) in &sample.nodes {
        *view.nodes.get_mut(id)? = n.clone();
    }
    Some(view)
}
/// The controls that make up the bar. Their keys never reach the canvas shortcuts, which would
/// otherwise nudge or reselect the two frames behind the bar.
const BAR: [&str; 5] = ["motion-scrub", "play", "reverse", "end-preview", "start-pair"];
const SCRUB: &str = "motion-scrub";
const ACCENT: u32 = 0xff5934;
const PAD: f32 = 12.;
const TRACK_H: f32 = 48.;
const LINE_Y: f32 = 31.;

fn toggle_play(s: &mut State) {
    if let Some(p) = &mut s.editor.sequence
        && p.playing.take().is_none()
    {
        if p.index + 1 == p.clip.frames() {
            p.index = 0;
        }
        p.playing = Some((Instant::now(), p.index));
    }
}
fn step(s: &mut State, by: i64) {
    if let Some(p) = &mut s.editor.sequence {
        p.seek((p.index as i64 + by).clamp(0, u32::MAX as i64) as u32);
    }
}
fn limit(s: &mut State, end: bool) {
    if let Some(p) = &mut s.editor.sequence {
        p.seek(if end { u32::MAX } else { 0 });
    }
}
/// Keys while the bar has focus. `Some(false)` leaves the key to the focused control itself.
pub(super) fn capture(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> Option<bool> {
    let on = tx.focused().filter(|key| BAR.contains(key))? == SCRUB;
    if k.mods.cmd || k.mods.ctrl || k.mods.alt || matches!(k.key, Key::Command(_)) {
        return None;
    }
    let space = editor::controls::shortcut_char(&k.key) == Some(' ');
    if k.key == Key::Tab || (space && !on) {
        return Some(false);
    }
    s.editor.sequence.as_ref()?;
    match k.key {
        Key::Left | Key::Down => step(s, -1),
        Key::Right | Key::Up => step(s, 1),
        Key::Home => limit(s, false),
        Key::End => limit(s, true),
        _ if space => {
            if !tx.key_repeat() {
                toggle_play(s)
            }
        }
        Key::Delete | Key::Backspace | Key::Enter | Key::Text(_) => return Some(false),
        _ => return None,
    }
    tx.instant();
    Some(true)
}
/// `0:01.2`, rounded to a tenth.
fn clock(ms: u64) -> String {
    let tenths = (ms + 50) / 100;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}
impl Preview {
    fn ratio(&self) -> f32 {
        self.index as f32 / (self.clip.frames() - 1).max(1) as f32
    }
    fn time(&self) -> String {
        let total = self.clip.duration_ms();
        let now = (total as f64 * self.ratio() as f64).round() as u64;
        format!("{} / {}", clock(now), clock(total))
    }
    /// The frames' own names when both fit over their end of the track and tell the ends apart.
    fn ends(&self, width: f32) -> [String; 2] {
        let names = self.ids.map(|id| {
            self.layers
                .iter()
                .find(|(k, _)| *k == id)
                .map(|(_, n)| n.label().trim().to_owned())
                .unwrap_or_default()
        });
        let room = (width / 2. - PAD - 22.).min(180.);
        let fits = |name: &String| !name.is_empty() && name.chars().count() as f32 * 7.4 <= room;
        if names.iter().all(fits) && names[0] != names[1] {
            names
        } else {
            ["Start".into(), "End".into()]
        }
    }
}
pub(super) fn canvas_transport(s: &State, w: f32) -> El {
    row()
        .key("motion-bar")
        .center_y()
        .w_full()
        .h(60.)
        .px(14.)
        .gap(12.)
        .fill(c(PANEL))
        .child(heading("Motion").w(44.))
        .child(transport(s, w - 28. - 56., true))
}
/// The same bar as a card on the Exports page.
pub(super) fn button_or_transport(s: &State, w: f32) -> El {
    row()
        .key("motion-bar")
        .center_y()
        .w(w)
        .h(64.)
        .px(12.)
        .radius(8.)
        .fill(c(PANEL))
        .border(1., c(EDGE))
        .child(transport(s, w - 26., false))
}
fn transport(s: &State, w: f32, done: bool) -> El {
    let e = &s.editor;
    let bar = row().gap(12.).center_y().w(w.max(0.));
    let Some(p) = &e.sequence else {
        let Some(ids) = pair(e) else {
            return bar.child(label(
                "For motion, select two frames with matching layer names in Design.",
                12.,
                450.,
                DIM,
            ));
        };
        return bar
            .child(
                button("start-pair", "Animate between frames", Kind::Plain, true, |_| {}).on_press(
                    move |s: &mut State, tx: &mut Tx| match begin(s, ids, 0) {
                        Ok(()) => tx.focus(SCRUB, false),
                        Err(err) => {
                            s.tone = Tone::Bad;
                            s.status = err;
                        }
                    },
                ),
            )
            .child(
                label(
                    format!(
                        "{} → {}",
                        e.scene.nodes[ids[0]].label(),
                        e.scene.nodes[ids[1]].label()
                    ),
                    13.,
                    500.,
                    DIM,
                )
                .grow(1.)
                .min_w(0.)
                .truncate(),
            );
    };
    let count = p.clip.frames();
    let frame = format!("Frame {} of {count}", p.index + 1);
    // Every other control has a set width, so the track takes exactly what is left.
    let roomy = w >= 860.;
    let fixed = 72. + 116. + 112. + 36. + if roomy { 124. } else { 0. } + if done { 74. } else { 0. };
    let play = if p.playing.is_some() {
        "Pause"
    } else if p.index + 1 == count {
        "Replay"
    } else {
        "Play"
    };
    bar.child(button("play", play, Kind::Plain, true, toggle_play).w(72.).px(5.))
        .child(track(p, (w - fixed).max(110.), &frame))
        .child(chrome::tip(
            row()
                .key("motion-time")
                .w(116.)
                .h(28.)
                .center_y()
                .hit()
                .child(mono(p.time(), 12., INK)),
            "motion-time",
            &format!("{frame}  ·  {} fps", p.clip.fps()),
        ))
        .children(roomy.then(|| mono(frame.clone(), 12., DIM).w(112.)))
        .child(
            button("reverse", "Swap frames", Kind::Plain, true, |s| {
                let Some([a, b]) = s.editor.sequence.as_ref().map(|p| p.ids) else {
                    return;
                };
                if let Err(err) = begin(s, [b, a], 0) {
                    s.status = err;
                    s.tone = Tone::Bad;
                }
            })
            .w(112.)
            .px(5.),
        )
        .children(done.then(|| {
            button("end-preview", "Done", Kind::Plain, true, |s| {
                s.editor.sequence = None
            })
            .w(62.)
            .px(5.)
        }))
}
fn track(p: &Preview, width: f32, frame: &str) -> El {
    let last = p.clip.frames() - 1;
    let run = width - PAD * 2.;
    let x = PAD + run * p.ratio();
    let ended = p.index == last;
    let [start, end] = p.ends(width);
    let line = |x: f32, w: f32, ink: u32| {
        el().absolute(x, LINE_Y - 1.5).size(w, 3.).radius(1.5).fill(c(ink))
    };
    let marker = |x: f32, ink: u32| {
        el().absolute(x - 5.5, LINE_Y - 5.5)
            .size(11., 11.)
            .radius(2.)
            .rotate(std::f32::consts::FRAC_PI_4)
            .fill(c(ink))
    };
    // Names sit just inside their marker, clear of the playhead at rest on either end.
    let name = |v: &str, ink: u32| label(v, 12., 550., ink).a11y_hidden();
    el().key(SCRUB)
        .role("slider")
        .label(format!("Playhead, {start} to {end}"))
        .range_value(p.index as f64 + 1., 1., last as f64 + 1.)
        .range_step(1.)
        .a11y_value(format!("{frame}, {}", p.time()))
        .size(width, TRACK_H)
        .radius(8.)
        .focusable(true)
        .focus_ring(1.5, 1.5, c(chrome::FOCUS_RING))
        .cursor(rune::Cursor::Grab)
        .hit()
        .child(line(PAD, run, 0x4b515a))
        .child(line(PAD, x - PAD, ACCENT))
        .child(marker(PAD, ACCENT))
        .child(marker(width - PAD, if ended { ACCENT } else { FAINT }))
        .child(name(&start, INK).absolute(PAD + 10., 5.))
        .child(
            row()
                .absolute(width / 2., 5.)
                .w(width / 2. - PAD - 10.)
                .child(spacer())
                .child(name(&end, if ended { INK } else { DIM })),
        )
        .child(el().absolute(x - 1.25, 5.).size(2.5, TRACK_H - 8.).radius(1.25).fill(c(INK)))
        .child(el().absolute(x - 5., 1.).size(10., 10.).radius(5.).fill(c(INK)))
        .on_drag(move |s: &mut State, d: &mut rune::Drag, tx| {
            tx.instant();
            if d.phase == rune::Phase::Down {
                tx.focus(SCRUB, false);
            }
            if let Some(p) = &mut s.editor.sequence {
                p.seek((((d.x - PAD) / run).clamp(0., 1.) * last as f32).round() as u32);
            }
        })
        .on_step(|s: &mut State, by, tx| {
            step(s, by as i64);
            tx.instant();
        })
        .on_step_limit(|s: &mut State, end, tx| {
            limit(s, end);
            tx.instant();
        })
        .on_set_value(|s: &mut State, v, tx| {
            if let Some(p) = &mut s.editor.sequence {
                p.seek((v.round() as u32).saturating_sub(1));
            }
            tx.instant();
        })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compact_to_reverse_survives_scrub_without_edits() {
        let mut s = State::new(
            Document::new(
                std::path::Path::new("style.json"),
                crate::brand::style().unwrap(),
            ),
            false,
        );
        editor::starter(&mut s);
        let original = serde_json::to_vec(&s.editor.scene).unwrap();
        editor::focus(&mut s, Some("Compact"), false).unwrap();
        editor::pair(&mut s, "Reverse", Some(3)).unwrap();
        let ids = pair(&s.editor).unwrap();
        let seq = s.editor.sequence.as_ref().unwrap();
        assert!(seq.matches(&s.editor, s.pack()));
        assert_eq!(seq.title(), "Compact → Reverse");
        let art = still(&s.editor).unwrap();
        assert_eq!(art.order.len(), 4);
        assert_eq!(art.export_bounds().width(), 512.);
        let count = seq.clip.frames();
        s.editor.sequence.as_mut().unwrap().seek(count);
        assert_eq!(still(&s.editor).unwrap().nodes[ids[0]].fill, "ink");
        let shown=on_canvas(&s.editor).unwrap();
        assert_eq!(shown.nodes[ids[0]].fill,"ink");
        assert_eq!(shown.nodes[ids[1]],s.editor.scene.nodes[ids[1]]);
        assert_eq!(shown.order,s.editor.scene.order);
        assert_eq!(original, serde_json::to_vec(&s.editor.scene).unwrap());
        assert!(begin(&mut s, ids, count).is_err());
        assert!(begin(&mut s, [ids[1], ids[0]], 0).is_ok());
        s.editor.scene.nodes[ids[0]].x += 1.;
        assert!(
            !s.editor
                .sequence
                .as_ref()
                .unwrap()
                .matches(&s.editor, s.pack())
        );
    }
    fn window(w: f32, tab: workspace::Tab) -> (rune::SavedStateRuntime<State>, PathBuf) {
        let root = std::env::temp_dir().join(format!("atomic-motionbar-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&root).unwrap();
        let mut s = State::new(
            Document::new(&root.join("style.json"), crate::brand::style().unwrap()),
            false,
        );
        editor::starter(&mut s);
        s.editor.file = root.join("atomic.json");
        editor::focus(&mut s, Some("Compact"), false).unwrap();
        editor::pair(&mut s, "Reverse", Some(0)).unwrap();
        s.editor.tab = tab;
        s.editor.styles = false;
        let mut app = crate::native_app(s)
            .into_saved_state_runtime((w, 720.), rune::Env { system_dark: true, scale: 1. });
        let rt = app.runtime_mut();
        rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
        rt.frame(0.);
        rt.frame(0.02);
        (app, root)
    }
    fn index(rt: &rune::Runtime<State>) -> u32 {
        rt.state.editor.sequence.as_ref().expect("preview open").index
    }
    fn playing(rt: &rune::Runtime<State>) -> bool {
        rt.state.editor.sequence.as_ref().unwrap().playing.is_some()
    }
    fn press(rt: &mut rune::Runtime<State>, key: &str) {
        rt.frame(0.25);
        let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
    }
    fn node(rt: &rune::Runtime<State>, key: &str) -> rune::ElementInfo {
        rt.elements()
            .into_iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
    }
    #[test]
    fn bar_keys_drive_the_playhead_and_never_the_artwork() {
        for tab in [workspace::Tab::Design, workspace::Tab::Exports] {
            let (mut app, root) = window(1280., tab);
            let rt = app.runtime_mut();
            let art = serde_json::to_vec(&rt.state.editor.scene).unwrap();
            let last = rt.state.editor.sequence.as_ref().unwrap().clip.frames() - 1;
            let undo = rt.state.editor.undo.len();
            // Grab the track in the middle: focus follows, the playhead lands there.
            press(rt, "motion-scrub");
            let mid = index(rt);
            assert!(mid.abs_diff(last / 2) <= 1, "{mid} of {last}");
            assert!(node(rt, "motion-scrub").focused);
            let key = |rt: &mut rune::Runtime<State>, key: Key| {
                rt.key(KeyEvent { key, mods: rune::Mods::NONE });
                rt.frame(0.001);
            };
            key(rt, Key::Right);
            assert_eq!(index(rt), mid + 1);
            key(rt, Key::Left);
            key(rt, Key::Left);
            assert_eq!(index(rt), mid - 1);
            key(rt, Key::End);
            assert_eq!(index(rt), last);
            key(rt, Key::Right);
            assert_eq!(index(rt), last);
            key(rt, Key::Home);
            assert_eq!(index(rt), 0);
            key(rt, Key::Left);
            assert_eq!(index(rt), 0);
            key(rt, Key::Text(" ".into()));
            assert!(playing(rt));
            for _ in 0..40 {
                if index(rt) > 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(17));
                rt.frame(0.017);
            }
            assert!(index(rt) > 0, "playback moves");
            key(rt, Key::Text(" ".into()));
            assert!(!playing(rt));
            // Keys the bar has no use for must not delete or edit the two frames either.
            for idle in [Key::Delete, Key::Backspace, Key::Enter, Key::Text("r".into())] {
                key(rt, idle);
            }
            assert!(node(rt, "motion-scrub").focused);
            // Tab leaves the track for the next control instead of reselecting artwork.
            key(rt, Key::Tab);
            assert!(!node(rt, "motion-scrub").focused);
            assert!(rt.state.editor.sequence.is_some());
            assert_eq!(rt.state.editor.undo.len(), undo);
            assert_eq!(art, serde_json::to_vec(&rt.state.editor.scene).unwrap());
            drop(app);
            let _ = std::fs::remove_dir_all(root);
        }
    }
    #[test]
    fn bar_fits_from_900_and_reads_time_and_ends() {
        for (w, tab) in [
            (900., workspace::Tab::Design),
            (900., workspace::Tab::Exports),
            (1480., workspace::Tab::Design),
            (1480., workspace::Tab::Exports),
        ] {
            let (mut app, root) = window(w, tab);
            let rt = app.runtime_mut();
            let bar = node(rt, "motion-bar").rect;
            let mut right = 0.;
            let mut keys = vec!["play", "motion-scrub", "motion-time", "reverse"];
            if tab == workspace::Tab::Design {
                keys.push("end-preview");
            }
            for key in keys {
                let r = node(rt, key).rect;
                assert!(r[0] >= right, "{key} overlaps at {w}");
                right = r[0] + r[2];
            }
            assert!(right <= bar[0] + bar[2] && bar[0] + bar[2] <= w + 0.5, "{right} {bar:?} at {w}");
            let scrub = node(rt, "motion-scrub");
            assert_eq!(scrub.role, "slider");
            assert_eq!(scrub.label.as_deref(), Some("Playhead, Compact to Reverse"));
            drop(app);
            let _ = std::fs::remove_dir_all(root);
        }
        assert_eq!([0, 1_249, 2_400, 61_000].map(clock), ["0:00.0", "0:01.2", "0:02.4", "1:01.0"]);
    }
    #[test]
    fn long_or_matching_names_fall_back_to_start_and_end() {
        let (mut app, root) = window(900., workspace::Tab::Design);
        let rt = app.runtime_mut();
        let p = rt.state.editor.sequence.as_mut().unwrap();
        assert_eq!(p.ends(400.), ["Compact", "Reverse"]);
        assert_eq!(p.ends(120.), ["Start", "End"]);
        let ids = p.ids;
        for (id, n) in &mut p.layers {
            if ids.contains(id) {
                n.frame_title = Some("Frame".into());
            }
        }
        assert_eq!(p.ends(400.), ["Start", "End"]);
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }
    #[test]
    fn movie_buttons_switch_format_and_background_and_explain_missing_ffmpeg() {
        let (mut app, root) = window(1100., workspace::Tab::Exports);
        let rt = app.runtime_mut();
        // Hold the background check so this machine's own FFmpeg cannot change the answer.
        rt.state.editor.page.ffmpeg = editor::FfmpegCheck::known(false);
        rt.invalidate();
        rt.frame(0.016);
        let has = |rt: &rune::Runtime<State>, text: &str| {
            rt.elements().iter().filter(|e| !e.exiting).any(|e| {
                e.label.as_deref().is_some_and(|v| v.contains(text))
                    || e.text.as_deref().is_some_and(|v| v.contains(text))
            })
        };
        for (key, name, ext) in [
            ("movie-mp4", "MP4", "mp4"),
            ("movie-mov", "MOV", "mov"),
            ("movie-gif", "GIF", "gif"),
            ("movie-webm", "WebM", "webm"),
        ] {
            press(rt, key);
            assert_eq!(rt.state.editor.page.format, ext);
            let chip = node(rt, key);
            assert_eq!((chip.role, chip.label.as_deref()), ("radio", Some(name)));
            assert_eq!(node(rt, "export-file").label, Some(format!("Export {name}")));
            assert_eq!(rt.find("see-through").is_some(), matches!(ext, "mov" | "webm"));
            assert_eq!(has(rt, "MP4 always has a solid background"), ext == "mp4", "{ext}");
            assert_eq!(has(rt, "This GIF has a solid background"), ext == "gif");
        }
        assert!(!rt.state.editor.clear);
        assert_eq!(node(rt, "see-through").role, "switch");
        press(rt, "see-through");
        assert!(rt.state.editor.clear, "the switch is the existing frame fill setting");
        press(rt, "movie-gif");
        assert!(has(rt, "This GIF has a see-through background"));
        press(rt, "movie-mov");
        press(rt, "see-through");
        assert!(!rt.state.editor.clear);

        assert!(rt.find("ffmpeg-missing").is_none());
        assert!(node(rt, "export-file").focusable);
        rt.state.editor.page.ffmpeg = editor::FfmpegCheck::known(true);
        rt.invalidate();
        rt.frame(0.016);
        assert!(has(rt, crate::output::ffmpeg_install()));
        assert!(!node(rt, "export-file").focusable);
        press(rt, "export-file");
        assert!(rt.state.editor.job.is_none(), "nothing starts without FFmpeg");
        // A still does not need it, even with the transition open.
        rt.state.editor.page.format = "png".into();
        rt.invalidate();
        rt.frame(0.016);
        assert!(rt.find("ffmpeg-missing").is_none());
        assert!(rt.find("movie-mp4").is_some());
        // Closing the transition leaves stills with the plain menu.
        rt.state.editor.sequence = None;
        rt.invalidate();
        rt.frame(0.016);
        assert!(rt.find("movie-mp4").is_none());
        // Reopening the movie choices asks this machine again and drops the stale answer.
        let expected = crate::output::ffmpeg_missing();
        rt.state.editor.page.format = "mp4".into();
        rt.invalidate();
        rt.frame(0.016);
        for _ in 0..200 {
            if rt.state.editor.page.ffmpeg.missing == expected {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
            rt.frame(0.06);
        }
        assert_eq!(rt.state.editor.page.ffmpeg.missing, expected);
        assert_eq!(rt.find("ffmpeg-missing").is_some(), expected);
        drop(app);
        let _ = std::fs::remove_dir_all(root);
    }
}
