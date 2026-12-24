use super::*;
use rune::{Env, Mods};

#[test]
#[ignore = "profile the desktop palette and two fully loaded projects in a release build"]
fn navigation_frame_cost() {
    use std::time::Instant;
    let mut s = latency::identity();
    let parked = latency::identity();
    let roots = [&s,&parked].map(|s|s.editor.file.parent().unwrap().to_path_buf());
    s.shell.prefs.recent = roots.iter().map(|p|p.join("atomic.json")).collect();
    s.shell.parked.push(Box::new(parked));
    let mut app=crate::native_app(s).into_saved_state_runtime((1280.,820.),Env::new(true,1.));
    let rt=app.runtime_mut();
    rt.frame(0.);
    rt.frame(0.02);
    let mut tabs =vec![];
    let mut palette=vec![];
    for rep in 0..33 {
        let prev=rt.state.tab_id;
        let start=Instant::now();
        rt.key(KeyEvent{key:Key::Tab,mods:Mods::CMD});
        rt.frame(1./120.);
        if rep>=3{tabs.push(start.elapsed().as_micros());}
        assert_ne!(prev,rt.state.tab_id);
        rt.frame(0.2);
        let start=Instant::now();
        rt.key(KeyEvent{key:Key::Command('k'),mods:Mods::CMD});
        rt.frame(1./120.);
        if rep>=3{palette.push(start.elapsed().as_micros());}
        assert!(rt.state.shell.popup.is_some());
        rt.frame(0.2);
        rt.key(KeyEvent{key:Key::Escape,mods:Mods::default()});
        rt.frame(0.2);
    }
    latency::sample("Project",tabs);
    latency::sample("Palette",palette);
    drop(app);
    for root in roots {std::fs::remove_dir_all(root).unwrap();}
}

fn key(rt:&mut rune::Runtime<State>,key:Key,mods:Mods){
    rt.key(KeyEvent{key,mods});
    rt.frame(0.016);
}
fn press(rt:&mut rune::Runtime<State>,id:&str){
    rt.frame(0.15);
    let (x,y)=rt.find(id).unwrap_or_else(||panic!("Missing {id}"));
    rt.pointer_down(x,y);
    rt.pointer_up(x,y);
    rt.frame(0.016);
}
#[test]
fn native_command_input_switches_modes_and_reviews_only_owning_tab(){
    let mut s=latency::identity();
    let mut parked=latency::identity();
    project::save(&mut s).unwrap();
    project::save(&mut parked).unwrap();
    let roots=[&s,&parked].map(|s|s.editor.file.parent().unwrap().to_path_buf());
    let first=s.tab_id;
    let stamp=serde_json::to_vec(&parked.editor.scene).unwrap();
    let id=s.editor.scene.order.iter().copied().find(|i|s.editor.scene.nodes[*i].label()=="Upper wave").unwrap();
    s.editor.select_ids(vec![id]);
    s.shell.parked.push(Box::new(parked));
    let mut app=crate::native_app(s).into_saved_state_runtime((1100.,720.),Env::new(true,1.));
    let rt=app.runtime_mut();
    rt.frame(0.);rt.frame(0.016);
    key(rt,Key::Command('k'),Mods::CMD);
    key(rt,Key::Text("Use accent".into()),Mods::NONE);
    press(rt,"intent-Chat");
    press(rt,"intent-Act");
    key(rt,Key::Enter,Mods::NONE);
    assert!(rt.state.shell.popup.is_none(),"{}",rt.state.status);
    assert_eq!(rt.state.editor.prompt.text,"Use accent");
    let folder=rt.state.editor.pending.as_ref().unwrap().path().parent().unwrap().to_owned();
    key(rt,Key::Tab,Mods::CMD);
    assert_ne!(rt.state.tab_id,first);
    agent::worker(&folder).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(485));
    rt.frame(0.6);rt.frame(0.02);
    assert!(rt.state.editor.pending.is_none());
    assert_eq!(serde_json::to_vec(&rt.state.editor.scene).unwrap(),stamp);
    press(rt,"ready-nudge");
    assert_eq!(rt.state.tab_id,first);
    assert_eq!(rt.state.editor.scene.nodes[id].fill,"ink");
    press(rt,"compare-preview");
    assert!(rt.find("wipe").is_some());
    press(rt,"accept");
    assert!(rt.state.editor.pending.is_none(),"{}",rt.state.status);
    assert_eq!(rt.state.editor.scene.nodes[id].fill,"accent");
    key(rt,Key::Command('z'),Mods::CMD);
    assert_eq!(rt.state.editor.scene.nodes[id].fill,"ink");
    drop(app);
    for root in roots{let _=std::fs::remove_dir_all(root);}
}
#[test]
fn save_and_restart_saves_every_tab_and_stops_when_one_fails(){
    let mut s=latency::identity();
    let mut parked=latency::identity();
    project::save(&mut s).unwrap();
    project::save(&mut parked).unwrap();
    let roots=[&s,&parked].map(|s|s.editor.file.parent().unwrap().to_path_buf());
    let edit=|s:&mut State,name:&str|{
        s.editor.scene.add(crate::scene::Node::new(name,0.,0.));
        s.editor.changed=true;
    };
    edit(&mut s,"front edit");
    edit(&mut parked,"background edit");
    let background=parked.tab_id;
    s.shell.parked.push(Box::new(parked));
    assert!(save_all(&mut s),"{}",s.status);
    assert!(tabs(&s).all(|(_,t)|!t.dirty()&&!t.editor.changed));
    for (root,name) in roots.iter().zip(["front edit","background edit"]){
        assert!(std::fs::read_to_string(root.join("atomic.json")).unwrap().contains(name),"{name} was not saved");
    }
    // A background tab that cannot be saved comes to the front and blocks the restart.
    edit(&mut s.shell.parked[0],"clashing edit");
    std::fs::write(roots[1].join("atomic.json"),b"{\"changed\":\"elsewhere\"}").unwrap();
    assert!(!save_all(&mut s));
    assert_eq!(s.tab_id,background);
    assert!(s.editor.changed);
    assert!(s.status.contains("Project changed on disk"),"{}",s.status);
    for root in roots{let _=std::fs::remove_dir_all(root);}
}
#[test]
fn project_tabs_and_saved_threads_follow_folders(){
    let mut s=latency::identity();
    project::save(&mut s).unwrap();
    let a=s.editor.file.clone();
    let b=a.parent().unwrap().join("New folder/atomic.json");
    let first=s.tab_id;
    let selection=s.editor.selection();
    let tokens=s.doc.pack.clone();
    Notebook::start(&mut s.editor);
    s.editor.prompt=rune::TextEdit::new("First conversation");
    Notebook::finish(&mut s.editor,"First result");
    s.editor.pan=[11.,22.];
    s.editor.z=1.2;
    open_path(&mut s,b.clone(),true).unwrap();
    assert_ne!(s.tab_id,first);
    assert_eq!(s.editor.page.book.list().count(),0);
    assert!(s.editor.scene.nodes.is_empty());
    assert!(s.editor.selection().is_empty());
    s.doc.pack.palette.accent="#ff0022".into();
    let id=s.editor.scene.add(crate::scene::Node::new("Rectangle",0.,0.));
    s.editor.select_ids(vec![id]);
    project::save(&mut s).unwrap();
    open_path(&mut s,a.clone(),false).unwrap();
    assert_eq!(s.tab_id,first);
    assert_eq!(s.editor.selection(),selection);
    assert_eq!(s.editor.z,1.2);
    assert_eq!(s.editor.pan,[11.,22.]);
    assert_eq!(s.doc.pack,tokens);
    assert_eq!(s.editor.page.book.list().count(),1);
    assert_eq!(s.shell.parked.len(),1);
    assert!(open_path(&mut s,b,true).is_err());
    assert_eq!(s.tab_id,first);
    let _=std::fs::remove_dir_all(a.parent().unwrap());
}

#[test]
fn human_comment_agent_preview_and_resolution_use_separate_actions(){
    let mut s=latency::identity();
    project::save(&mut s).unwrap();
    let path=s.editor.file.parent().unwrap().to_path_buf();
    let id=s.editor.scene.order.iter().copied().find(|i|s.editor.scene.nodes[*i].label()=="Upper wave").unwrap();
    s.editor.select_ids(vec![id]);
    let mut app=crate::native_app(s).into_saved_state_runtime((1100.,720.),Env::new(true,1.));
    let rt=app.runtime_mut(); rt.frame(0.);rt.frame(0.02);
    press(rt,"comments");
    key(rt,Key::Text("/edit Use accent".into()),Mods::NONE);
    key(rt,Key::Enter,Mods::NONE);
    let comments=&rt.state.editor.page.comments;
    assert_eq!(comments.log.all().len(),1,"{}",rt.state.status);
    let root=comments.log.all()[0].id.clone();
    assert!(rt.state.editor.pending.is_none());
    press(rt,&format!("run-{root}"));
    assert!(rt.find("intent-Act").is_some());
    assert!(rt.state.editor.pending.is_none());
    key(rt,Key::Enter,Mods::NONE);
    let folder=rt.state.editor.pending.as_ref().unwrap().path().parent().unwrap().to_owned();
    agent::worker(&folder).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(480));
    rt.frame(0.6);rt.frame(0.03);
    assert_eq!(rt.state.editor.scene.nodes[id].fill,"ink");
    press(rt,"ready-nudge");
    press(rt,"accept");
    assert_eq!(rt.state.editor.scene.nodes[id].fill,"accent");
    let c=&rt.state.editor.page.comments;
    assert!(!c.log.resolved(&root));
    assert!(c.log.all().iter().any(|e|e.parent.as_ref()==Some(&root)&&e.agent));
    press(rt,"comments");press(rt,&format!("resolve-{root}"));
    assert!(rt.state.editor.page.comments.log.resolved(&root));
    press(rt,"comments-Resolved");
    press(rt,&format!("resolve-{root}"));
    assert!(!rt.state.editor.page.comments.log.resolved(&root));
    assert!(serde_json::to_string(&rt.state.editor.scene).unwrap().find("/edit").is_none());
    drop(app);
    let _=std::fs::remove_dir_all(path);
}

#[test]
fn closing_last_tab_keeps_home_open_until_quit_or_open() {
    let mut s = latency::identity();
    project::save(&mut s).unwrap();
    let saved_file = s.editor.file.clone();
    let dir = saved_file.parent().unwrap().to_path_buf();
    s.shell.prefs.recent = vec![saved_file.clone()];
    let mut app = crate::native_app(s).into_saved_state_runtime((1100., 720.), Env::new(true, 1.));
    let rt = app.runtime_mut();
    rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
    rt.frame(0.);
    rt.frame(0.02);

    assert_eq!(tab_count(&rt.state), 1);
    assert!(rt.find("close-tab").is_some());

    // Closing the last open tab via Cmd+W keeps the window alive on Home with 0 open tabs.
    key(rt, Key::Command('w'), Mods::CMD);
    rt.frame(0.15);
    assert!(rt.state.shell.no_tabs);
    assert!(rt.state.shell.home.open);
    assert_eq!(tab_count(&rt.state), 0);
    assert!(rt.find("home-screen").is_some(), "home-primary-action={:?}", rt.find("home-primary-action"));

    // Pressing Esc or Cmd+W again keeps Home open until the user opens a project or quits.
    key(rt, Key::Escape, Mods::NONE);
    assert!(rt.state.shell.home.open);
    assert!(rt.state.shell.no_tabs);
    key(rt, Key::Command('w'), Mods::CMD);
    assert!(rt.state.shell.home.open);
    assert!(rt.state.shell.no_tabs);

    // Explicit quit (close_all) exits cleanly with zero prompt when no tabs remain.
    assert_eq!(close_all(&mut rt.state), rune::CloseResponse::Close);

    // Re-opening the recent project from Home restores a single active tab cleanly.
    key(rt, Key::Enter, Mods::NONE);
    assert!(!rt.state.shell.no_tabs);
    assert!(!rt.state.shell.home.open);
    assert_eq!(tab_count(&rt.state), 1);
    assert_eq!(rt.state.editor.file, saved_file);

    drop(app);
    let _ = std::fs::remove_dir_all(dir);
}

/// Windows draws its minimize, maximize and close buttons over the top right corner and they take
/// the click, so nothing of ours may sit there.
#[test]
fn nothing_to_click_sits_under_the_window_buttons() {
    use workspace::Tab;
    // Three 46-point buttons over the 44-point title bar.
    let (wide, tall) = (138_f32, 44_f32);
    let mut insets = rune::ChromeInsets::default();
    (insets.trailing, insets.height) = (wide, tall);
    let tabs = [Tab::Design, Tab::System, Tab::Flows, Tab::Mood, Tab::Versions, Tab::Exports];
    let panels = [
        "", "threads", "comments", "bank", "intake", "home", "onboarding", "review", "chat", "act", "search", "projects",
        "shapes", "workspaces", "context", "corner", "low corner", "settings", "settings-projects", "settings-export", "settings-keys",
        "settings-devices", "settings-help", "keys", "palette", "update", "curate", "system",
    ];
    // Every page on its own, then every panel and dialog over the canvas and over the Moodboard.
    let mut cases: Vec<_> = tabs.map(|t| (t, "")).into();
    cases.extend(panels.iter().skip(1).filter(|p| **p != "curate").map(|p| (Tab::Design, *p)));
    cases.extend(["threads", "comments", "bank", "curate"].map(|p| (Tab::Mood, p)));
    // The smallest window, the size Atomic opens at, a large one, and a 1080p screen at 125% and 150%.
    let sizes = [(1100., 720.), (1280., 820.), (1920., 1040.), (1536., 824.), (1280., 680.)];
    let look = |(w, h): (f32, f32)| {
        let (mut seen, mut under) = (0, std::collections::BTreeSet::new());
        for (tab, panel) in cases.iter().copied() {
            let mut s = State::new(Document::new(Path::new("test/style.json"), editorial_warm()), false);
            s.shell.persist = false;
            s.editor.scene = crate::brand::board().unwrap();
            if panel != "system" {
                s.editor.file = PathBuf::from("test/atomic.json");
            }
            s.editor.tab = tab;
            match panel {
                "keys" => s.editor.set_help(true),
                "palette" => s.shell.palette.open(false),
                "curate" => s.editor.curate_open = true,
                // Right-clicks as near the buttons as the canvas goes: just under the title bar, and at the bottom.
                "corner" => s.shell.popup = Some(Popup::new(Menu::Context([w - 4., tall + 1.]))),
                "low corner" => s.shell.popup = Some(Popup::new(Menu::Context([w - 4., h - 4.]))),
                "update" => {
                    s.shell.update = Some(crate::updater::UpdateStatus { available_version: "9.9.9".into(), ..Default::default() });
                    s.shell.update_dialog = true;
                }
                name => preview(&mut s, name),
            }
            let mut rt = rune::Runtime::new(s, super::super::view, (w, h), rune::Env { system_dark: true, scale: 1. });
            rt.set_chrome_insets(insets);
            // Long enough for what opens to arrive.
            for _ in 0..4 {
                rt.frame(0.25);
            }
            for e in rt.elements() {
                let [x, y, ew, eh] = e.visible;
                let control = e.focusable || matches!(e.role, "button" | "tab" | "switch" | "slider");
                // A backdrop behind a dialog fills the window, so it can be clicked anywhere else.
                let backdrop = ew > w - 1. && eh > h - 1.;
                if !control || backdrop || e.exiting || ew < 1. || eh < 1. {
                    continue;
                }
                seen += 1;
                if x + ew > w - wide + 0.5 && y < tall - 0.5 {
                    under.insert(format!("{panel} {tab:?} at {w:.0}x{h:.0}: {} at {x:.0},{y:.0}, {ew:.0}x{eh:.0}", e.path));
                }
            }
        }
        (seen, under)
    };
    let look = &look;
    std::thread::scope(|t| {
        let mut under = Vec::new();
        for job in sizes.map(|size| t.spawn(move || look(size))) {
            let (seen, found) = job.join().unwrap();
            assert!(seen > 1_000, "{seen}");
            under.extend(found);
        }
        assert!(under.is_empty(), "under the window buttons:\n{}", under.join("\n"));
    });
}
