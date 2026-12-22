//! Native pickers are modal. Scripted QA must never wait on the user's desktop.
use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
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
