use super::*;
use rune::{Env, KeyEvent, Mods};

macro_rules! app {
    ($s:expr) => { crate::native_app($s).into_saved_state_runtime((1280., 820.), Env::new(true, 1.)) };
}

struct Place(PathBuf);
impl Place {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!("atomic-recovery-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn copies(&self) -> usize {
        fs::read_dir(self.0.join("copies")).map_or(0, |d| d.flatten().filter(|e| file_name(&e.path()).ends_with(".json")).count())
    }
    /// Copies are written and removed on other threads.
    fn settles_at(&self, n: usize) {
        for _ in 0..200 {
            if self.copies() == n {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        panic!("{} copies, not {n}", self.copies());
    }
    fn project(&self, name: &str) -> PathBuf {
        self.0.join(name).join("atomic.json")
    }
    /// A window with this project open, as a start leaves it.
    fn window(&self, name: &str) -> State {
        let file = self.project(name);
        let style = file.with_file_name("style.json");
        let saved = style.is_file();
        let doc = if saved { Document::open(&style).unwrap() } else { Document::new(&style, editorial_warm()) };
        let mut s = State::new(doc, saved);
        editor::open(&mut s, file).unwrap();
        start(&mut s, self.0.join("copies"));
        s
    }
    fn saved_window(&self, name: &str) -> State {
        let mut s = self.window(name);
        save(&mut s).unwrap();
        s
    }
    fn bytes(&self, name: &str) -> [Vec<u8>; 2] {
        ["atomic.json", "style.json"].map(|f| fs::read(self.0.join(name).join(f)).unwrap())
    }
}
impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn draw(s: &mut State, name: &str) {
    let old = s.editor.scene.clone();
    let mut node = Node::new("Square", 10., 10.);
    node.name = name.into();
    s.editor.scene.add(node);
    s.editor.record(old);
}
fn has(s: &State, name: &str) -> bool {
    s.editor.scene.nodes.values().any(|n| n.name == name)
}
fn copy(s: &mut State) {
    let keeper = s.shell.keeper.clone().unwrap();
    assert!(worth_keeping(s) && write(&keeper, s, true));
}

#[test]
fn an_edit_survives_the_app_being_ended_and_the_project_stays_untouched() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Lost?");
    let before = place.bytes("Poster");
    let mut app = app!(s);
    let rt = app.runtime_mut();
    for _ in 0..4 {
        rt.frame(1.);
    }
    place.settles_at(1);
    // Ended: nothing was asked and nothing ran on the way out.
    drop(app);
    assert_eq!(place.bytes("Poster"), before);

    let s = place.window("Poster");
    assert!(!has(&s, "Lost?"));
    assert_eq!(s.shell.left.iter().map(|l| (l.name.as_str(), l.when.as_str())).collect::<Vec<_>>(), [("Poster", "Just now")]);
    let mut app = app!(s);
    let rt = app.runtime_mut();
    rt.frame(0.2);
    rt.frame(0.2);
    let (x, y) = rt.find("recovery-restore-0").expect("the offer shows");
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.2);
    assert!(has(&rt.state, "Lost?") && editor::unsaved(&rt.state) && rt.state.shell.left.is_empty());
    assert_eq!(place.bytes("Poster"), before, "only Save changes the project");
    // Still unsaved, so one copy remains: this window's own.
    place.settles_at(1);
    rt.state.history(false);
    assert!(!has(&rt.state, "Lost?"), "one undo goes back to what was saved");
    rt.state.history(true);
    save(&mut rt.state).unwrap();
    for _ in 0..3 {
        rt.frame(1.);
    }
    place.settles_at(0);
    drop(app);
    let s = place.window("Poster");
    assert!(has(&s, "Lost?") && s.shell.left.is_empty());
}

#[test]
fn deciding_later_keeps_the_offer_and_discard_ends_it() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Edit");
    copy(&mut s);
    drop(s);
    let s = place.window("Poster");
    let mut app = app!(s);
    let rt = app.runtime_mut();
    rt.state.shell.left.iter().for_each(|l| assert!(l.path.is_file()));
    rt.frame(0.2);
    rt.key(KeyEvent { key: rune::Key::Escape, mods: Mods::default() });
    rt.frame(0.2);
    assert!(rt.state.shell.left.is_empty());
    drop(app);
    let mut s = place.window("Poster");
    assert_eq!(s.shell.left.len(), 1);
    discard(&mut s, 0);
    drop(s);
    assert!(place.window("Poster").shell.left.is_empty() && place.copies() == 0);
}

#[test]
fn choosing_not_to_save_removes_the_copy_and_quitting_does_not_bring_it_back() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Dropped");
    copy(&mut s);
    // What closing does once every question is answered.
    all_closed(&mut s);
    quitting(&mut s);
    assert_eq!(place.copies(), 0);
    drop(s);
    assert!(place.window("Poster").shell.left.is_empty());
}

#[test]
fn a_sign_out_writes_edits_that_had_no_copy_yet() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    let mut parked = place.saved_window("Card");
    parked.shell = Default::default();
    draw(&mut s, "Front");
    draw(&mut parked, "Behind");
    s.shell.push_parked_for_test(Box::new(parked));
    quitting(&mut s);
    assert_eq!(place.copies(), 2);
    drop(s);
    let mut s = place.window("Poster");
    let card = s.shell.left.iter().position(|l| l.name == "Card").unwrap();
    bring_back(&mut s, card);
    assert!(has(&s, "Behind"), "{}", s.status);
    bring_back(&mut s, 0);
    assert!(has(&s, "Front") && navigation::tab_count(&s) == 2);
}

#[test]
fn two_windows_on_one_project_keep_a_copy_each() {
    let place = Place::new();
    let mut one = place.saved_window("Poster");
    let mut two = place.window("Poster");
    draw(&mut one, "One");
    draw(&mut two, "Two");
    copy(&mut one);
    copy(&mut two);
    assert_eq!(place.copies(), 2);
    assert!(place.window("Poster").shell.left.is_empty(), "both windows are still running");
    drop(one);
    let third = place.window("Poster");
    assert_eq!(third.shell.left.len(), 1);
    assert!(place.window("Poster").shell.left.is_empty(), "already on offer in another window");
    let kept = read(&third.shell.left[0].path).unwrap();
    assert!(kept.scene.nodes.values().any(|n| n.name == "One") && !kept.scene.nodes.values().any(|n| n.name == "Two"));
}

#[test]
fn edits_older_than_the_saved_project_go_to_versions() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Old edit");
    copy(&mut s);
    drop(s);
    let mut s = place.window("Poster");
    s.shell.left.clear();
    draw(&mut s, "Newer save");
    save(&mut s).unwrap();
    drop(s);
    let before = place.bytes("Poster");
    let mut s = place.window("Poster");
    bring_back(&mut s, 0);
    assert!(has(&s, "Newer save") && !has(&s, "Old edit") && s.status.contains("Versions"), "{}", s.status);
    let version = read_revision(&s.editor.versions[0]).unwrap();
    assert!(version.scene.nodes.values().any(|n| n.name == "Old edit"));
    assert_eq!((place.bytes("Poster"), place.copies()), (before, 0));
}

#[test]
fn two_copies_of_one_project_both_come_back() {
    let place = Place::new();
    let mut one = place.saved_window("Poster");
    let mut two = place.window("Poster");
    draw(&mut one, "One");
    draw(&mut two, "Two");
    copy(&mut one);
    copy(&mut two);
    drop((one, two));
    let mut s = place.window("Poster");
    assert_eq!(s.shell.left.len(), 2);
    bring_back(&mut s, 0);
    let first = if has(&s, "One") { "One" } else { "Two" };
    let other = if first == "One" { "Two" } else { "One" };
    bring_back(&mut s, 0);
    assert!(has(&s, first) && !has(&s, other) && s.status.contains("Versions"), "{}", s.status);
    let version = read_revision(&s.editor.versions[0]).unwrap();
    assert!(version.scene.nodes.values().any(|n| n.name == other));
    assert_eq!(place.copies(), 1);
}

#[test]
fn saving_just_before_the_end_leaves_nothing_to_offer() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Saved in time");
    copy(&mut s);
    save(&mut s).unwrap();
    quitting(&mut s);
    assert_eq!(place.copies(), 0);
}

// Windows won't move a folder that holds an open lock.
#[cfg(unix)]
#[test]
fn a_copy_that_could_not_be_written_is_tried_again() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Edit");
    let (copies, away) = (place.0.join("copies"), place.0.join("away"));
    // A file where the folder should be makes every write fail.
    fs::rename(&copies, &away).unwrap();
    fs::write(&copies, "").unwrap();
    let mut app = app!(s);
    let rt = app.runtime_mut();
    for _ in 0..4 {
        rt.frame(1.);
    }
    let slot = rt.state.recovery.file.clone();
    for _ in 0..200 {
        if slot.failed.load(Ordering::SeqCst) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(slot.failed.load(Ordering::SeqCst));
    fs::remove_file(&copies).unwrap();
    fs::create_dir(&copies).unwrap();
    for _ in 0..3 {
        rt.frame(1.);
    }
    place.settles_at(1);
}

#[test]
fn a_project_that_was_never_saved_comes_back() {
    let place = Place::new();
    let mut s = place.window("New");
    draw(&mut s, "First idea");
    copy(&mut s);
    drop(s);
    // Restored from a window with something else open, then from one that has the same new project open.
    for open in ["Other", "New"] {
        let mut s = place.window(open);
        bring_back(&mut s, 0);
        assert!(has(&s, "First idea") && !place.project("New").exists(), "{}", s.status);
        assert_eq!(s.editor.file, place.project("New"));
        drop(s);
    }
    let mut s = place.window("Other");
    bring_back(&mut s, 0);
    save(&mut s).unwrap();
    assert!(fs::read_to_string(place.project("New")).unwrap().contains("First idea"));
}

#[test]
fn a_late_write_cannot_bring_back_a_removed_copy() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    let keeper = s.shell.keeper.clone().unwrap();
    draw(&mut s, "Edit");
    let slot = s.recovery.file.clone();
    let held = slot.disk.lock().unwrap();
    write(&keeper, &mut s, false);
    forget(&keeper, &mut s, false);
    drop(held);
    // Both threads are done once nobody else holds the slot.
    for _ in 0..200 {
        if Arc::strong_count(&slot) == 2 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!((Arc::strong_count(&slot), place.copies()), (2, 0));
}
