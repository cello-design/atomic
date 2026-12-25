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
    assert!(worth_keeping(s) && write_now(&keeper, s));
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

/// An edit is on disk about as fast as it is drawn, not seconds later.
#[test]
fn an_edit_has_its_copy_within_a_moment() {
    let place = Place::new();
    let s = place.saved_window("Poster");
    let mut app = app!(s);
    let rt = app.runtime_mut();
    for _ in 0..4 {
        rt.frame(1.);
    }
    for name in ["One", "Two", "Three"] {
        draw(&mut rt.state, name);
        let edited = std::time::Instant::now();
        for turn in 0.. {
            assert!(turn < 100, "{name} has no copy after {turn} turns and {:?}", edited.elapsed());
            rt.frame(0.02);
            std::thread::sleep(std::time::Duration::from_millis(5));
            let kept = fs::read_dir(place.0.join("copies")).unwrap().flatten().map(|e| e.path())
                .filter(|p| file_name(p).ends_with(".json")).any(|p| read(&p).is_ok_and(|c| c.scene.nodes.values().any(|n| n.name == name)));
            if kept {
                println!("{name}: {:?}", edited.elapsed());
                break;
            }
        }
    }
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
fn a_failed_copy_is_told_without_another_edit() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    // Asleep, nothing else wakes the window or draws it again.
    s.shell.prefs.gaming_sleep_mode = true;
    draw(&mut s, "Edit");
    fs::rename(place.0.join("copies"), place.0.join("away")).unwrap();
    fs::write(place.0.join("copies"), "").unwrap();
    let mut app = app!(s);
    let rt = app.runtime_mut();
    let slot = rt.state.recovery.file.clone();
    let (mut clock, mut wait) = (0., 0.01);
    for _ in 0..200 {
        clock += wait;
        rt.frame(wait);
        for _ in 0..200 {
            if slot.writing.load(Ordering::SeqCst) == 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if slot.failed.load(Ordering::SeqCst) {
            break;
        }
        wait = (rt.wake_deadline().expect("no wake before the copy") - clock).clamp(0.01, 5.);
    }
    assert!(slot.failed.load(Ordering::SeqCst));
    let next = rt.wake_deadline().expect("no wake after the copy");
    assert!(next - clock <= PAUSE + 0.01, "{next} {clock}");
    assert!(!rt.state.status.contains(NO_COPY));
    // The window is told to draw it, once.
    assert!(navigation::poll(&mut rt.state, next + 0.01, &mut Tx::default()), "not drawn");
    assert!(rt.state.status.contains(NO_COPY), "{}", rt.state.status);
    assert!(!navigation::poll(&mut rt.state, next + 0.02, &mut Tx::default()));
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
    rt.frame(3.);
    assert!(rt.state.status.contains(NO_COPY), "{}", rt.state.status);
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
    s.recovery.last = Work::read(&s, None, None).0.map(Arc::new);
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

/// A made-up project: layers with drawn paths, text and large pictures.
fn large(s: &mut State, layers: usize, pictures: usize) {
    let mut scene = s.editor.scene.clone();
    let root = scene.root.clone().unwrap();
    let mut pics = Vec::new();
    for i in 0..pictures {
        // Noise doesn't compress, so each file is about as large as a photo.
        let mut x = 0x9e37_79b9_u32.wrapping_mul(i as u32 + 1);
        let im = image::RgbaImage::from_fn(1200, 800, |_, _| {
            x ^= x << 13; x ^= x >> 17; x ^= x << 5;
            image::Rgba([x as u8, (x >> 8) as u8, (x >> 16) as u8, 255])
        });
        let mut png = std::io::Cursor::new(Vec::new());
        im.write_to(&mut png, image::ImageFormat::Png).unwrap();
        pics.push(crate::image_asset::import_bytes(&root, png.get_ref()).unwrap().0);
    }
    for i in 0..layers {
        let mut n = Node::new("Path", (i % 80) as f64 * 50., (i / 80) as f64 * 50.);
        n.name = format!("Layer {i}");
        n.d = (0..24).fold("M0 0".into(), |d, k| format!("{d}C{k}.25 {i}.5 {}.75 {k}.125 {}.5 {}.25", k + 1, k + 2, k + 3));
        if i < pictures {
            n.image = Some(pics[i].clone());
        }
        scene.add(n);
    }
    s.editor.scene = scene;
    s.editor.changed = true;
}

#[test]
#[ignore = "timing report: cargo test --release recovery_cost -- --ignored --nocapture"]
fn recovery_cost() {
    let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.;
    for (layers, pictures) in [(2_000, 40), (10_000, 40)] {
        let place = Place::new();
        let mut s = place.window("Large");
        large(&mut s, layers, pictures);
        save(&mut s).unwrap();
        drop(s);
        let saved: usize = place.bytes("Large").iter().map(Vec::len).sum();
        let t = std::time::Instant::now();
        let mut s = place.window("Large");
        println!("\n{layers} layers, {pictures} pictures · project files {:.2} MB · opens in {:.0} ms", saved as f64 / 1e6, ms(t));
        let keeper = s.shell.keeper.clone().unwrap();
        for round in 0..6 {
            draw(&mut s, &format!("Edit {round}"));
            let t = std::time::Instant::now();
            assert!(worth_keeping(&s));
            let look = ms(t);
            // Turns of reading, with the window free to draw between them, then the hand-over.
            let mut turns = Vec::new();
            loop {
                let t = std::time::Instant::now();
                let (work, whole) = Work::read(&s, s.recovery.last.as_deref(), Some(TURN));
                if let Some(work) = work {
                    s.recovery.last = Some(Arc::new(work));
                }
                if whole {
                    write(&keeper, &mut s, false);
                }
                turns.push(ms(t));
                if whole {
                    break;
                }
            }
            let t = std::time::Instant::now();
            while s.recovery.file.writing.load(Ordering::SeqCst) > 0 {
                std::thread::yield_now();
            }
            let longest = turns.iter().copied().fold(look, f64::max);
            println!("  copy {round}: {} turns, the longest held the window {longest:.2} ms · on disk {:.0} ms later", turns.len(), ms(t));
        }
        let size = fs::metadata(keeper.path(s.tab_id)).unwrap().len();
        println!("  size {:.2} MB, {:.0}% of the project files", size as f64 / 1e6, size as f64 / saved as f64 * 100.);
    }
}

#[test]
#[ignore = "timing report: cargo test --release recovery_frames -- --ignored --nocapture"]
fn recovery_frames() {
    let place = Place::new();
    let mut s = place.window("Large");
    large(&mut s, 2_000, 40);
    save(&mut s).unwrap();
    drop(s);
    let mut all = [Vec::new(), Vec::new()];
    // Off, on, on, off, so neither gets the warmer start.
    for on in [false, true, true, false] {
        let mut s = place.window("Large");
        if !on {
            s.shell.keeper = None;
        }
        let id = s.editor.scene.order[500];
        let mut app = app!(s);
        let rt = app.runtime_mut();
        for i in 0..400 {
            // A drag's worth of edits, one a frame, over about seven seconds.
            let old = rt.state.editor.scene.clone();
            rt.state.editor.scene.nodes[id].x += 1.;
            if i % 30 == 0 {
                rt.state.editor.record(old);
            }
            let t = std::time::Instant::now();
            rt.frame(1. / 60.);
            let took = t.elapsed();
            if i > 40 {
                all[usize::from(on)].push(took.as_secs_f64() * 1000.);
            }
            std::thread::sleep(std::time::Duration::from_micros(16_600).saturating_sub(took));
        }
    }
    for (name, mut v) in ["off", "on"].into_iter().zip(all) {
        v.sort_by(f64::total_cmp);
        println!("copies {name}: middle {:.2} ms, slowest 5% from {:.2} ms, slowest {:.2} ms", v[v.len() / 2], v[v.len() * 95 / 100], v[v.len() - 1]);
    }
}

#[test]
fn a_kill_in_the_middle_of_a_write_offers_the_last_whole_copy_and_leaves_nothing_behind() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Whole");
    copy(&mut s);
    let path = s.shell.keeper.as_ref().unwrap().path(s.tab_id);
    let half = path.with_file_name(format!(".{}.1.2.tmp", file_name(&path)));
    fs::write(&half, &fs::read(&path).unwrap()[..400]).unwrap();
    let before = place.bytes("Poster");
    assert!(place.window("Poster").shell.left.is_empty() && half.is_file(), "the window that is writing still runs");
    drop(s);
    let mut s = place.window("Poster");
    assert!(!half.exists());
    assert_eq!(s.shell.left.len(), 1);
    bring_back(&mut s, 0);
    assert!(has(&s, "Whole"));
    assert_eq!(place.bytes("Poster"), before);
}

#[test]
fn a_broken_copy_is_never_offered() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Edit");
    copy(&mut s);
    let path = s.shell.keeper.as_ref().unwrap().path(s.tab_id);
    drop(s);
    let whole = fs::read(&path).unwrap();
    for broken in [&b""[..], &whole[..whole.len() / 2], b"{}"] {
        fs::write(&path, broken).unwrap();
        assert!(place.window("Poster").shell.left.is_empty());
    }
    fs::write(&path, whole).unwrap();
    assert_eq!(place.window("Poster").shell.left.len(), 1);
}

#[test]
fn a_project_changed_on_disk_after_the_copy_keeps_that_change() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Mine");
    copy(&mut s);
    drop(s);
    // Another program changed the file.
    let file = place.project("Poster");
    let mut other: Scene = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    let mut node = Node::new("Square", 5., 5.);
    node.name = "Theirs".into();
    other.add(node);
    fs::write(&file, serde_json::to_vec(&other).unwrap()).unwrap();
    let before = place.bytes("Poster");
    let mut s = place.window("Poster");
    bring_back(&mut s, 0);
    assert!(has(&s, "Theirs") && !has(&s, "Mine") && s.status.contains("Versions"), "{}", s.status);
    assert_eq!(place.bytes("Poster"), before);
    assert!(read_revision(&s.editor.versions[0]).unwrap().scene.nodes.values().any(|n| n.name == "Mine"));
}

#[test]
fn a_copy_read_in_turns_holds_the_same_project() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    for i in 0..400 {
        draw(&mut s, &format!("Layer {i}"));
    }
    // Gaps in the table, and a place used twice.
    let gone: Vec<_> = s.editor.scene.order.iter().copied().filter(|&id| !s.editor.scene.nodes[id].is_frame()).step_by(7).collect();
    s.editor.scene.order.retain(|id| !gone.contains(id));
    for id in gone {
        s.editor.scene.nodes.remove(id);
    }
    draw(&mut s, "After the gaps");
    let mut turns = 0;
    loop {
        turns += 1;
        let (work, whole) = Work::read(&s, s.recovery.last.as_deref(), Some(std::time::Duration::ZERO));
        if let Some(work) = work {
            s.recovery.last = Some(Arc::new(work));
        }
        if whole {
            break;
        }
    }
    assert!(turns > 3, "{turns}");
    let last = s.recovery.last.clone().unwrap();
    assert!(Work::read(&s, Some(&last), None).0.is_none(), "nothing changed since");
    // One edit copies one layer.
    let id = s.editor.scene.order[200];
    s.editor.scene.nodes[id].x += 5.;
    let next = Work::read(&s, Some(&last), None).0.unwrap();
    assert_eq!(next.layers.iter().zip(&last.layers).filter(|(a, b)| !Arc::ptr_eq(&a.1, &b.1)).count(), 1);
    s.recovery.last = Some(Arc::new(next));
    copy(&mut s);
    let kept = read(&s.shell.keeper.as_ref().unwrap().path(s.tab_id)).unwrap();
    assert!(same_scene(&kept.scene, &s.editor.scene) && kept.scene.nodes.keys().eq(s.editor.scene.nodes.keys()));
}

#[test]
fn deleting_everything_comes_back_as_deleted() {
    let place = Place::new();
    let mut s = place.saved_window("Poster");
    draw(&mut s, "Gone");
    save(&mut s).unwrap();
    let old = s.editor.scene.clone();
    s.editor.scene.nodes.clear();
    s.editor.scene.order.clear();
    s.editor.record(old);
    copy(&mut s);
    drop(s);
    let mut s = place.window("Poster");
    bring_back(&mut s, 0);
    assert!(s.editor.scene.nodes.is_empty() && s.editor.changed, "{}", s.status);
    s.history(false);
    assert!(has(&s, "Gone"));
}
