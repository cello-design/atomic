//! Native pickers are modal. Scripted QA must never wait on the user's desktop.
use crate::view::State;
use std::{
    cell::RefCell,
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, TryRecvError},
    },
    time::{Duration, Instant},
};

#[derive(Default)]
struct Session {
    paths: VecDeque<PathBuf>,
    failure: Option<String>,
}
static SESSION: OnceLock<Mutex<Session>> = OnceLock::new();

pub fn begin(paths: Vec<PathBuf>) {
    SESSION
        .set(Mutex::new(Session {
            paths: paths.into(),
            failure: None,
        }))
        .ok()
        .expect("one CLI session");
}

pub fn blocked(action: &str) -> bool {
    let Some(session) = SESSION.get() else {
        return false;
    };
    let mut s = session.lock().unwrap();
    s.failure
        .get_or_insert_with(|| format!("Headless mode cannot {action}"));
    true
}

pub fn finish() -> Result<(), String> {
    let s = SESSION.get().unwrap().lock().unwrap();
    if let Some(reason) = &s.failure {
        return Err(reason.clone());
    }
    if !s.paths.is_empty() {
        return Err(format!("{} unused --dialog-path arguments", s.paths.len()));
    }
    Ok(())
}

pub fn open_path(p: &Path) -> Result<(), String> {
    if blocked("open an external app") {
        return Err("External app disabled".into());
    }
    rune::open_path(p).map_err(|e| e.to_string())
}
pub fn reveal_path(p: &Path) -> Result<(), String> {
    if blocked("open a desktop folder") {
        return Err("Desktop disabled".into());
    }
    rune::reveal_path(p).map_err(|e| e.to_string())
}

/// Set when a desktop had no way to show a file or question window. rfd answers "cancelled" then,
/// which would leave a button that seems to do nothing.
static DIALOG_FAILED: AtomicBool = AtomicBool::new(false);

/// Whether file and question windows run on their own thread.
pub const ANSWERS_LATER: bool = cfg!(any(target_os = "linux", windows));

type Waiting = Box<dyn FnMut(&mut State) -> bool>;
thread_local! {
    /// The file window Atomic is waiting for, and what to do with its answer.
    static WAITING: RefCell<Option<Waiting>> = const { RefCell::new(None) };
}

/// Shows a file or question window and hands the choice to `then`.
///
/// A Mac shows it as part of Atomic and waits for it. Waiting freezes the others. On Linux it
/// belongs to another program, so a tiled window keeps its old size and some desktops offer to end
/// the app as "not responding". Windows shows it only once the window has nothing left to draw,
/// and a window that waits never draws: the question stays invisible. Both run it on its own
/// thread, and [`finish_dialog`] hands over the answer.
pub fn ask<D: Send + 'static, T: Send + 'static>(
    s: &mut State,
    dialog: D,
    pick: fn(D) -> Option<T>,
    then: impl FnOnce(&mut State, T) + 'static,
) {
    if !ANSWERS_LATER || SESSION.get().is_some() {
        if let Some(answer) = pick(dialog) {
            then(s, answer);
        }
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || tx.send(pick(dialog)));
    wait_for(s.dialog_tab(), rx, then);
}

fn wait_for<T: 'static>(tab: u64, rx: Receiver<Option<T>>, then: impl FnOnce(&mut State, T) + 'static) {
    let mut then = Some(then);
    WAITING.set(Some(Box::new(move |s| {
        let answer = match rx.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
            Ok(answer) => answer,
        };
        // Only a link opened from another program can change the tab meanwhile.
        if let (Some(answer), Some(then), true) = (answer, then.take(), s.dialog_tab() == tab) {
            then(s, answer);
        }
        true
    })));
}

pub fn dialog_open() -> bool {
    WAITING.with_borrow(Option::is_some)
}

/// Takes the answer of an open file window. True when it was answered or closed.
pub fn finish_dialog(s: &mut State) -> bool {
    let Some(mut waiting) = WAITING.take() else {
        return false;
    };
    let done = waiting(s);
    if !done {
        WAITING.set(Some(waiting));
    }
    done
}

/// Stops waiting. A later answer from that window is ignored.
pub fn forget_dialog() {
    WAITING.take();
    CLOSING.take();
}

/// A close that waits for "Save changes?": the tabs whose changes may be lost, how to
/// close again, and whether the last answer allows it.
#[derive(Default)]
struct Closing {
    asking: bool,
    discard: Vec<u64>,
    again: Option<fn(&mut State, &mut rune::Tx)>,
    go: bool,
}
thread_local! {
    static CLOSING: RefCell<Closing> = RefCell::default();
}

/// Asks "Save changes?" without waiting. `then` says whether the close may go on.
pub fn ask_close(s: &mut State, question: rfd::MessageDialog, then: impl FnOnce(&mut State, rfd::MessageDialogResult) -> bool + 'static) {
    ask(s, question, |q| Some(q.show()), |s, answer| answer_close(s, answer, then));
    CLOSING.with_borrow_mut(|c| c.asking = true);
}

fn answer_close<T>(s: &mut State, answer: T, then: impl FnOnce(&mut State, T) -> bool) {
    if then(s, answer) {
        CLOSING.with_borrow_mut(|c| {
            c.go = true;
            c.discard.push(s.dialog_tab());
        });
    }
}

pub fn may_discard(tab: u64) -> bool {
    CLOSING.with_borrow(|c| c.discard.contains(&tab))
}

/// Repeats this close once the open question is answered.
pub fn close_after_answer(again: fn(&mut State, &mut rune::Tx)) {
    CLOSING.with_borrow_mut(|c| {
        if c.asking {
            c.again = Some(again);
        }
    });
}

pub fn closing() -> bool {
    CLOSING.with_borrow(|c| c.asking)
}

/// Runs after each answer. What was allowed ends with this close, so a later one asks again.
pub fn finish_close(s: &mut State, tx: &mut rune::Tx) {
    let mut closing = CLOSING.take();
    if let Some(again) = closing.again.take().filter(|_| closing.go) {
        CLOSING.set(Closing { discard: closing.discard, ..Closing::default() });
        again(s, tx);
    }
    if !dialog_open() {
        CLOSING.take();
    }
}

pub const NO_FILE_WINDOW: &str = "Atomic can't open a file window on this desktop. Install zenity or your desktop's xdg-desktop-portal package, then try again.";

pub fn take_dialog_failure() -> bool {
    DIALOG_FAILED.swap(false, Ordering::Relaxed)
}

/// Linux only: rfd reports a missing dialog service to the log and nowhere else.
#[cfg(target_os = "linux")]
pub fn listen_for_dialogs() {
    struct Listener;
    impl log::Log for Listener {
        fn enabled(&self, m: &log::Metadata) -> bool {
            m.level() == log::Level::Error && m.target().starts_with("rfd")
        }
        fn log(&self, r: &log::Record) {
            // The portal failing alone is fine: rfd tries zenity next.
            if self.enabled(r.metadata()) && r.args().to_string().contains("zenity") {
                DIALOG_FAILED.store(true, Ordering::Relaxed);
            }
        }
        fn flush(&self) {}
    }
    if log::set_logger(&Listener).is_ok() {
        log::set_max_level(log::LevelFilter::Error);
    }
}

/// Closing without a question window: the first try warns, a second within ten seconds closes.
pub fn close_again(tab: u64, now: Instant) -> bool {
    static ASKED: Mutex<Vec<(u64, Instant)>> = Mutex::new(Vec::new());
    let mut asked = ASKED.lock().unwrap();
    asked.retain(|(_, at)| now.duration_since(*at) < Duration::from_secs(10));
    if asked.iter().any(|(id, _)| *id == tab) {
        return true;
    }
    asked.push((tab, now));
    false
}

fn choose(
    dialog: rfd::FileDialog,
    native: impl FnOnce(rfd::FileDialog) -> Option<PathBuf>,
) -> Option<PathBuf> {
    let Some(session) = SESSION.get() else {
        return native(dialog);
    };
    let mut s = session.lock().unwrap();
    if s.failure.is_some() {
        return None;
    }
    let path = s.paths.pop_front();
    if path.is_none() {
        s.failure = Some("A file picker needs an explicit --dialog-path".into());
    }
    path
}

pub trait Picker {
    fn select_file(self) -> Option<PathBuf>;
    fn select_files(self) -> Option<Vec<PathBuf>>;
    fn select_folder(self) -> Option<PathBuf>;
    fn select_output(self) -> Option<PathBuf>;
}
impl Picker for rfd::FileDialog {
    fn select_file(self) -> Option<PathBuf> {
        choose(self, Self::pick_file)
    }
    fn select_files(self) -> Option<Vec<PathBuf>> {
        if SESSION.get().is_none() {
            return self.pick_files();
        }
        self.select_file().map(|p| vec![p])
    }
    fn select_folder(self) -> Option<PathBuf> {
        choose(self, Self::pick_folder)
    }
    fn select_output(self) -> Option<PathBuf> {
        choose(self, Self::save_file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_without_a_question_window_takes_two_tries_per_tab() {
        let now = Instant::now();
        let (one, two) = (u64::MAX, u64::MAX - 1);
        assert!(!close_again(one, now));
        assert!(!close_again(two, now), "each tab warns for itself");
        assert!(close_again(one, now + Duration::from_secs(3)));
        assert!(!close_again(one, now + Duration::from_secs(30)), "an old warning no longer counts");
    }

    #[test]
    fn a_file_window_answers_later_and_only_to_its_own_tab() {
        let doc = crate::pack::Document::new(Path::new("/x/style.json"), crate::pack::editorial_warm());
        let mut s = State::new(doc, false);
        let got = std::rc::Rc::new(RefCell::new(Vec::new()));
        for (tab, expected) in [(s.dialog_tab(), vec![7]), (s.dialog_tab() + 1, vec![7])] {
            let (tx, rx) = std::sync::mpsc::channel();
            let seen = got.clone();
            wait_for(tab, rx, move |_, v: i32| seen.borrow_mut().push(v));
            assert!(!finish_dialog(&mut s) && dialog_open(), "no answer yet");
            tx.send(Some(7)).unwrap();
            assert!(finish_dialog(&mut s) && !dialog_open());
            assert_eq!(*got.borrow(), expected);
        }
        let (tx, rx) = std::sync::mpsc::channel::<Option<i32>>();
        wait_for(s.dialog_tab(), rx, |_, _| panic!("a closed window has no answer"));
        drop(tx);
        assert!(finish_dialog(&mut s) && !dialog_open());
    }

    #[test]
    #[cfg(any(target_os = "linux", windows))]
    fn a_question_never_holds_up_the_window() {
        let doc = crate::pack::Document::new(Path::new("/x/style.json"), crate::pack::editorial_warm());
        let mut s = State::new(doc, false);
        let (tx, rx) = std::sync::mpsc::channel::<i32>();
        // Answered only after `ask` has come back.
        ask(&mut s, rx, |rx| rx.recv_timeout(Duration::from_secs(5)).ok(), |s, _| s.status = "answered".into());
        assert!(dialog_open(), "it waited for the answer");
        tx.send(1).unwrap();
        while !finish_dialog(&mut s) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(s.status, "answered");
    }

    #[test]
    fn a_close_goes_on_only_when_its_question_allows_it() {
        let doc = crate::pack::Document::new(Path::new("/x/style.json"), crate::pack::editorial_warm());
        let mut s = State::new(doc, false);
        let again: fn(&mut State, &mut rune::Tx) = |s, _| {
            assert!(may_discard(s.dialog_tab()));
            s.status = "closed".into();
        };
        close_after_answer(again);
        assert!(!closing(), "a file window is not a question");
        for (answer, expected) in [(false, "open"), (true, "closed")] {
            s.status = "open".into();
            let (tx, rx) = std::sync::mpsc::channel();
            wait_for(s.dialog_tab(), rx, |s, yes: bool| answer_close(s, yes, |_, yes| yes));
            CLOSING.with_borrow_mut(|c| c.asking = true);
            close_after_answer(again);
            tx.send(Some(answer)).unwrap();
            assert!(finish_dialog(&mut s));
            finish_close(&mut s, &mut rune::Tx::default());
            assert_eq!(s.status, expected);
            assert!(!closing() && !may_discard(s.dialog_tab()), "the next close asks again");
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn only_a_missing_dialog_window_counts_as_a_failure() {
        listen_for_dialogs();
        take_dialog_failure();
        log::error!(target: "rfd::backend::xdg_desktop_portal::portal", "OpenFile failed: no service");
        log::error!(target: "wgpu", "zenity");
        assert!(!take_dialog_failure());
        log::error!(target: "rfd::backend::xdg_desktop_portal", "Failed to pick file with zenity: not found");
        assert!(take_dialog_failure());
        assert!(!take_dialog_failure(), "it is reported once");
    }
}
