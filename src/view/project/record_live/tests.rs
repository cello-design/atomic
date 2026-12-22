use super::*;
use crate::scene::Node;

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!("atomic live {}", uuid::Uuid::new_v4()));
        fs::create_dir(&root).unwrap();
        fs::write(
            root.join("atomic.json"),
            serde_json::to_vec(&Scene::default()).unwrap(),
        )
        .unwrap();
        Self(root)
    }

    fn args(&self) -> Vec<String> {
        vec![
            self.0.display().to_string(),
            "--record-live".into(),
            self.0.with_extension("my take.mp4").display().to_string(),
        ]
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_file(self.0.with_extension("my take.mp4"));
    }
}

#[test]
fn bounded_cli_builds_only_wall_clock_video_flags() {
    let dir = Fixture::new();
    let mut args = dir.args();
    let plan = Recording::parse(&args).unwrap();
    assert_eq!(
        plan.rune_args(Path::new("video.mp4")).unwrap(),
        [
            "--realtime",
            "--settle",
            "--video",
            "video.mp4",
            "--frames",
            "450",
            "--fps",
            "30",
            "--size",
            "1600x900",
            "--scale",
            "1",
        ]
    );
    args[0] = dir.0.join("atomic.json").display().to_string();
    args.extend(["--seconds", "2.5", "--fps", "24", "--size", "1280x720"].map(String::from));
    let plan = Recording::parse(&args).unwrap();
    assert_eq!((plan.frames, plan.fps, plan.size), (60, 24, (1280, 720)));
    for (flag, value) in [
        ("--seconds", "NaN"),
        ("--seconds", "inf"),
        ("--seconds", "1e300"),
        ("--seconds", "0"),
        ("--seconds", "3601"),
        ("--fps", "61"),
        ("--fps", "0"),
        ("--fps", "23.98"),
        ("--size", "1098x720"),
        ("--size", "1101x722"),
        ("--size", "3840x2162"),
        ("--size", "1100x720x2"),
        ("--size", "x"),
        ("--size", "999999999999999x900"),
        ("--scale", "1"),
        ("--scene", "home"),
        ("--mcp", "."),
        ("--export", "x.png"),
        ("--record-live", "x.mp4"),
        ("--headless-png", "x.png"),
        ("--select", "Main"),
        ("--tree", "file"),
        ("--settle", "yes"),
        ("--slate-inbox", "path"),
        ("--video", "out.mp4"),
    ] {
        let mut args = dir.args();
        args.extend([flag, value].map(String::from));
        assert!(Recording::parse(&args).is_err(), "{flag} {value}");
    }
    args.extend(["--fps", "30"].map(String::from));
    assert!(Recording::parse(&args).is_err());
}

#[test]
fn no_fallback_projects_or_overwrites_even_during_encoding() {
    let dir = Fixture::new();
    let mut args = dir.args();
    assert!(Recording::parse(&args[1..]).is_err());
    assert!(Recording::parse(&args[..2]).is_err());
    for invalid in ["", "atomic://open", "style.json", "missing"] {
        args[0] = invalid.to_owned();
        assert!(Recording::parse(&args).is_err());
    }
    let mut args = dir.args();
    args[2] = dir.0.join("out.mov").display().to_string();
    assert!(Recording::parse(&args).is_err());
    args[2] = dir.0.join("inside.mp4").display().to_string();
    assert!(Recording::parse(&args).is_err());
    let out = Recording::parse(&dir.args()).unwrap().output;
    let stage = Stage::new(&out).unwrap();
    let path = stage.video();
    fs::write(&path, b"new").unwrap();
    fs::write(&out, b"existing").unwrap();
    assert!(Recording::parse(&dir.args()).is_err());
    assert!(stage.publish(&out).is_err());
    assert_eq!(fs::read(&out).unwrap(), b"existing");
    let fresh = dir.0.join("fresh.mp4");
    stage.publish(&fresh).unwrap();
    drop(stage);
    assert!(!path.exists());
    assert_eq!(fs::read(fresh).unwrap(), b"new");
}

#[test]
fn real_editor_frames_follow_disk_without_creating_history_or_recents() {
    let dir = Fixture::new();
    let file = dir.0.join("atomic.json");
    let s = open(&file).unwrap();
    assert!(!s.shell.persist && !s.editor.styles && s.editor.live_recording);
    let mut scene = s.editor.scene.clone();
    let mut app =
        crate::native_app(s).into_saved_state_runtime((1280., 800.), rune::Env::new(true, 1.));
    let rt = app.runtime_mut();
    rt.verify_memos(rune::memo::MemoVerifyMode::STRICT);
    rt.frame(0.);
    rt.frame(1. / 30.);
    assert!(rt.find("stage").is_some());
    let id = scene.add(Node::new("Square", 12., 40.));
    let bytes = serde_json::to_vec_pretty(&scene).unwrap();
    fs::write(&file, &bytes).unwrap();
    rt.frame(1. / 30.);
    assert_eq!(rt.state.editor.scene.nodes[id].x, 12.);
    assert!(!rt.state.dirty() && rt.state.editor.undo.is_empty());
    assert_eq!(fs::read(&file).unwrap(), bytes);
    assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
    fs::write(&file, b"broken").unwrap();
    rt.frame(1. / 30.);
    fs::write(&file, serde_json::to_vec(&Scene::default()).unwrap()).unwrap();
    rt.frame(1. / 30.);
    assert_eq!(rt.state.editor.scene.project_id, scene.project_id);
    scene.nodes[id].x = 99.;
    fs::write(&file, serde_json::to_vec(&scene).unwrap()).unwrap();
    rt.frame(1. / 30.);
    assert_eq!(rt.state.editor.scene.nodes[id].x, 99.);
}

#[test]
fn skip_busy_projects_and_follow_style_only_commits() {
    let dir = Fixture::new();
    let file = dir.0.join("atomic.json");
    let mut s = open(&file).unwrap();
    let history = dir.0.join(".atomic-history");
    fs::create_dir(&history).unwrap();
    let lock = history.join("save.lock.excl");
    fs::write(&lock, b"busy").unwrap();
    let style = dir.0.join("style.json");
    let doc = Document::new(&style, crate::brand::style().unwrap());
    doc.save().unwrap();
    assert!(!reload(&mut s));
    assert_eq!(fs::read(&lock).unwrap(), b"busy");
    fs::remove_file(&lock).unwrap();
    assert!(reload(&mut s));
    assert_eq!(s.doc.pack, doc.pack);
    assert!(!s.dirty());
    assert_eq!(fs::read_dir(&history).unwrap().count(), 0);
}

#[test]
fn reads_live_presence_without_reaping_expired_cursors() {
    use crate::agent_presence as presence;
    let dir = Fixture::new();
    let mut s = open(&dir.0.join("atomic.json")).unwrap();
    let mut record = presence::AgentPresenceRecord {
        ephemeral: true,
        schema_version: presence::SCHEMA_VERSION,
        actor_key: "expired".into(),
        actor_id: "expired".into(),
        display_name: "Agent".into(),
        color_index: 0,
        project_id: s.editor.scene.project_id.clone(),
        page_id: "main".into(),
        mode: presence::PresenceMode::Working,
        branch_id: None,
        action: presence::PresenceAction::Select,
        target_ids: vec![],
        target_label: None,
        bounds: None,
        point: Some([20., 30.]),
        added_count: 0,
        changed_count: 0,
        targets: vec![],
        receipts: vec![],
        updated_at_ms: 10,
        expires_at_ms: 5010,
    };
    presence::write_record(&dir.0, &record).unwrap();
    let now = presence::now_ms();
    record.actor_key = "active".into();
    record.actor_id = "active".into();
    record.updated_at_ms = now;
    record.expires_at_ms = now + 5000;
    presence::write_record(&dir.0, &record).unwrap();
    let count = || {
        fs::read_dir(presence::cursors_dir_for(&dir.0))
            .unwrap()
            .count()
    };
    let before = count();
    super::super::refresh_external_cursors(&mut s.editor, false, 0., now);
    assert_eq!(s.editor.external_cursors, vec![record]);
    assert_eq!(count(), before);
    s.editor.live_recording = false;
    s.editor.live_motion.refresh = true;
    super::super::refresh_external_cursors(&mut s.editor, false, 0.5, now + 500);
    assert_eq!(count(), before - 1);
}

#[test]
fn rejects_unstable_identity_without_upgrading_the_project() {
    let dir = Fixture::new();
    let file = dir.0.join("atomic.json");
    let mut legacy = serde_json::to_value(Scene::default()).unwrap();
    legacy.as_object_mut().unwrap().remove("projectId");
    let bytes = serde_json::to_vec(&legacy).unwrap();
    fs::write(&file, &bytes).unwrap();
    assert!(matches!(open(&file), Err(e) if e.contains("projectId")));
    assert_eq!(fs::read(&file).unwrap(), bytes);
}

#[test]
fn recorder_follows_short_focus_between_desktop_polls() {
    use crate::agent_presence as presence;
    let dir = Fixture::new();
    let mut s = open(&dir.0.join("atomic.json")).unwrap();
    let now = presence::now_ms();
    super::super::refresh_external_cursors(&mut s.editor, false, 0., now);
    let mut client = crate::mcp::Server::new(Some(s.editor.file.clone()));
    let req = serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call",
        "params":{"name":"atomic_inspect","arguments":{
            "action":"presence","point":[50,60]}}});
    let reply = client.handle_line(&req.to_string()).unwrap();
    assert_eq!(reply["result"]["isError"], false, "{reply}");
    super::super::refresh_external_cursors(&mut s.editor, false, 1. / 30., presence::now_ms());
    assert_eq!(s.editor.external_cursors.len(), 1);
    assert_eq!(s.editor.external_cursors[0].point, Some([50., 60.]));
}
