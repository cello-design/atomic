//! Tests for how agent tools treat hostile paths, links and concurrent writes.

use super::*;

/// A throwaway folder two levels below the temp folder, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("atomic-guard-{tag}-{}", uuid::Uuid::new_v4().simple()));
        fs::create_dir_all(&dir).unwrap();
        // Windows canonicalize adds `\\?\`, which agent tools refuse.
        Self(crate::recent::strip_verbatim_prefix(fs::canonicalize(&dir).unwrap()))
    }

    /// Creates `<scratch>/<name>` as a small saved project with one frame.
    fn project(&self, server: &mut Server, name: &str) -> PathBuf {
        let proj = self.0.join(name);
        ok(
            server,
            "atomic_create",
            json!({
                "project": proj.display().to_string(),
                "allowNewProject": true,
                "ops": [{ "op": "add_frame", "label": "Card", "width": 320, "height": 200, "fill": "surface" }]
            }),
        );
        proj
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn call(server: &mut Server, name: &str, args: Value) -> Value {
    let req = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": name, "arguments": args }
    });
    server.handle_line(&req.to_string()).expect("reply")
}

fn ok(server: &mut Server, name: &str, args: Value) -> Value {
    let raw = call(server, name, args);
    assert_eq!(raw["result"]["isError"], false, "{name} failed: {raw}");
    serde_json::from_str(raw["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
}

fn err(server: &mut Server, name: &str, args: Value) -> String {
    let raw = call(server, name, args);
    assert_eq!(raw["result"]["isError"], true, "{name} should fail: {raw}");
    raw["result"]["content"][0]["text"].as_str().unwrap_or_default().to_owned()
}

fn storyboard() -> Value {
    json!({
        "schemaVersion": "storyboard.v1",
        "title": "Guard",
        "format": "launch-video",
        "ratio": "wide",
        "fps": 30,
        "masterLufs": -14.0,
        "beats": [{
            "id": "beat-01", "kind": "hook", "title": "Hook", "durationSec": 3.5,
            "lane": "filming-software", "copy": "Hi", "visualNote": "", "spokenVo": "",
            "pullShort": "", "componentId": null, "states": [], "motionRecipes": [],
            "focusBounds": [0.1, 0.1, 0.5, 0.5], "assetPath": null
        }]
    })
}

#[test]
fn storyboard_paths_follow_the_tool_path_rules() {
    let dir = Scratch::new("storyboard");
    let mut server = Server::new(None);
    let proj = dir.project(&mut server, "work/proj");
    let p = |p: &Path| p.display().to_string();
    let page = |action: &str, path: &str| json!({ "project": p(&proj), "action": action, "storyboardPath": path });

    // A path inside the project works, and is relative to the project.
    fs::write(proj.join("in.json"), storyboard().to_string()).unwrap();
    ok(&mut server, "atomic_page", page("import_storyboard", "in.json"));
    ok(&mut server, "atomic_page", page("export_storyboard", "exports/out.json"));
    assert!(proj.join("exports/out.json").is_file());

    // Export never leaves the project.
    let outside = dir.0.join("elsewhere/notes.txt");
    fs::create_dir_all(outside.parent().unwrap()).unwrap();
    fs::write(&outside, "keep me").unwrap();
    for bad in [p(&outside), "../../elsewhere/notes.txt".to_owned(), r"\\host.invalid\share\x.json".to_owned()] {
        err(&mut server, "atomic_page", page("export_storyboard", &bad));
        err(&mut server, "atomic_page", json!({ "project": p(&proj), "action": "export_storyboard", "storyboard_path": bad }));
    }
    assert_eq!(fs::read_to_string(&outside).unwrap(), "keep me");
    let fresh = dir.0.join("made/by/agent.json");
    err(&mut server, "atomic_page", page("export_storyboard", &p(&fresh)));
    assert!(!dir.0.join("made").exists());

    // Import refuses climbing out, private folders, network paths and huge files.
    fs::write(dir.0.join("work/up.json"), storyboard().to_string()).unwrap();
    err(&mut server, "atomic_page", page("import_storyboard", "../up.json"));
    let private = dir.0.join(".ssh/board.json");
    fs::create_dir_all(private.parent().unwrap()).unwrap();
    fs::write(&private, storyboard().to_string()).unwrap();
    err(&mut server, "atomic_page", page("import_storyboard", &p(&private)));
    err(&mut server, "atomic_page", page("import_storyboard", "//host.invalid/share/x.json"));
    let huge = proj.join("huge.json");
    fs::File::create(&huge).unwrap().set_len(MAX_PROJECT_JSON_BYTES + 1).unwrap();
    assert!(err(&mut server, "atomic_page", page("import_storyboard", "huge.json")).contains("limit"));

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, proj.join("link.json")).unwrap();
        err(&mut server, "atomic_page", page("export_storyboard", "link.json"));
        err(&mut server, "atomic_page", page("import_storyboard", "link.json"));
        assert_eq!(fs::read_to_string(&outside).unwrap(), "keep me");
    }
}

/// Every tool argument that names a file or folder has to be in `PATH_ARG_KEYS`, or the shared
/// checks at the tool boundary skip it. Looks at the published schemas and at the argument
/// names the tool code reads, so an undocumented alias counts too.
#[test]
fn every_path_argument_is_in_the_checked_list() {
    /// Names that look like a path but are not one.
    const NOT_PATHS: &[&str] = &["allowNewProject"];
    fn looks_like_path(name: &str) -> bool {
        let n = name.to_ascii_lowercase().replace('_', "");
        ["path", "paths", "dir", "folder", "file", "inbox", "project"].iter().any(|s| n.ends_with(s))
    }
    fn schema(v: &Value, out: &mut std::collections::BTreeSet<String>) {
        match v {
            Value::Object(map) => {
                if let Some(props) = map.get("properties").and_then(Value::as_object) {
                    for (name, prop) in props {
                        let text = prop["description"].as_str().unwrap_or("").to_ascii_lowercase();
                        let described = prop["type"] == "string"
                            && (text.starts_with("path ") || text.contains("directory path") || text.contains("file path"));
                        if looks_like_path(name) || described {
                            out.insert(name.clone());
                        }
                    }
                }
                map.values().for_each(|c| schema(c, out));
            }
            Value::Array(items) => items.iter().for_each(|c| schema(c, out)),
            _ => {}
        }
    }
    let mut names = std::collections::BTreeSet::new();
    schema(&tool_schemas(), &mut names);

    let source = include_str!("../mcp.rs");
    let source = &source[..source.find("\nmod tests {").unwrap()];
    for reader in ["get(\"", " s(\"", "(s(\"", "need(\"", "(op, \""] {
        for (at, _) in source.match_indices(reader) {
            let name = source[at + reader.len()..].split('"').next().unwrap_or("");
            if looks_like_path(name) {
                names.insert(name.to_owned());
            }
        }
    }

    for known in ["storyboardPath", "storyboard_path", "outPath", "path", "fromProject"] {
        assert!(names.contains(known), "the scan no longer sees {known}");
    }
    let missing: Vec<_> = names
        .iter()
        .filter(|n| !PATH_ARG_KEYS.contains(&n.as_str()) && !NOT_PATHS.contains(&n.as_str()))
        .collect();
    assert!(missing.is_empty(), "add to PATH_ARG_KEYS: {missing:?}");
}

fn write_png(path: &Path, w: u32, h: u32) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    image::RgbaImage::from_pixel(w, h, image::Rgba([240, 120, 40, 255])).save(path).unwrap();
}

#[test]
fn decide_only_sends_files_from_inside_the_project() {
    let dir = Scratch::new("decide");
    let mut server = Server::new(None);
    let proj = dir.project(&mut server, "proj");
    write_png(&proj.join("images/in.png"), 8, 8);
    write_png(&dir.0.join("Pictures/out.png"), 8, 8);
    let decide = |project: Option<&Path>, path: String| {
        let mut args = json!({
            "inputs": [{ "type": "file", "path": path }],
            "questions": [{ "id": "q", "type": "noul", "instructions": "Is it orange?" }]
        });
        if let Some(p) = project {
            args["project"] = json!(p.display().to_string());
        }
        args
    };
    // Tests have no keys, so an accepted file ends in "missing_key" and nothing is sent.
    let body = ok(&mut server, "atomic_decide", decide(Some(&proj), "images/in.png".into()));
    assert!(body.to_string().contains("missing_key"), "{body}");

    let outside = dir.0.join("Pictures/out.png").display().to_string();
    let why = err(&mut server, "atomic_decide", decide(Some(&proj), outside.clone()));
    assert!(why.contains("inside the project"), "{why}");
    err(&mut server, "atomic_decide", decide(None, outside.clone()));
    // A plain folder is not a project.
    err(&mut server, "atomic_decide", decide(Some(&dir.0), outside));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.0.join("Pictures"), proj.join("shots")).unwrap();
        err(&mut server, "atomic_decide", decide(Some(&proj), "shots/out.png".into()));
    }
}

#[test]
fn pictures_import_from_outside_but_not_from_private_folders_or_links() {
    let dir = Scratch::new("import");
    let mut server = Server::new(None);
    let proj = dir.project(&mut server, "proj");
    let project = proj.display().to_string();
    let edit = |path: &Path| {
        json!({
            "project": project,
            "ops": [{ "op": "add_image", "path": path.display().to_string(), "x": 0, "y": 0, "width": 40, "height": 40 }]
        })
    };
    let picture = dir.0.join("Pictures/photo.png");
    write_png(&picture, 20, 10);
    ok(&mut server, "atomic_edit", edit(&picture));

    for private in [".config/app/a.png", ".ssh/a.png", ".password-store/a.png", "Library/Messages/a.png"] {
        let file = dir.0.join(private);
        write_png(&file, 8, 8);
        err(&mut server, "atomic_edit", edit(&file));
        err(&mut server, "atomic_board", json!({ "project": project, "action": "add_image", "path": file.display().to_string() }));
    }
    err(&mut server, "atomic_edit", edit(Path::new("//host.invalid/share/a.png")));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.0.join("Pictures"), dir.0.join("Linked")).unwrap();
        let why = err(&mut server, "atomic_edit", edit(&dir.0.join("Linked/photo.png")));
        assert!(why.contains("is a link"), "{why}");
    }
}

#[test]
fn board_pictures_are_measured_from_the_checked_path() {
    let dir = Scratch::new("aspect");
    let mut server = Server::new(None);
    let proj = dir.project(&mut server, "proj");
    write_png(&proj.join("shots/tall.png"), 10, 40);
    // Relative to the project, not to the folder the server runs in.
    ok(
        &mut server,
        "atomic_board",
        json!({ "project": proj.display().to_string(), "action": "add_image", "path": "shots/tall.png", "w": 100 }),
    );
    let board: Value = serde_json::from_slice(&fs::read(proj.join("board.json")).unwrap()).unwrap();
    let place = board["placements"].as_object().unwrap().values().next().unwrap();
    assert_eq!(place["h"].as_f64(), Some(400.0), "{place}");
}

#[test]
fn scan_frontend_skips_private_folders_and_links() {
    let dir = Scratch::new("scan");
    let mut server = Server::new(None);
    let css = ":root { --accent: #3b82f6; }\n";
    for file in ["repo/app.css", "repo/.config/secret.css", ".config/site/app.css"] {
        let path = dir.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, css).unwrap();
    }
    let scan = |path: PathBuf| json!({ "action": "scan_frontend", "path": path.display().to_string() });
    let body = ok(&mut server, "atomic_inspect", scan(dir.0.join("repo")));
    assert_eq!(body["scannedFiles"], json!(["app.css"]), "{body}");
    err(&mut server, "atomic_inspect", scan(dir.0.join(".config/site")));
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&dir.0, dir.0.join("way")).unwrap();
        err(&mut server, "atomic_inspect", scan(dir.0.join("way/repo")));
    }
}

#[test]
fn flow_captures_must_be_inside_the_project() {
    let dir = Scratch::new("captures");
    let mut server = Server::new(None);
    let proj = dir.project(&mut server, "proj");
    let node = |light: &str| {
        json!({
            "project": proj.display().to_string(),
            "upsertNodes": [{ "id": "n", "title": "N", "kind": "capture", "x": 0, "y": 0, "captures": { "light": light } }]
        })
    };
    for bad in ["../../secret.png", "/etc/secret.png", r"\\host.invalid\share\x.png", "C:/x.png"] {
        let why = err(&mut server, "atomic_flow_edit", node(bad));
        assert!(why.contains("inside the project"), "{why}");
    }
    ok(&mut server, "atomic_flow_edit", node(".atomic-captures/n-light.png"));
}

#[test]
fn damaged_gradients_are_an_error_when_a_project_is_read() {
    let dir = Scratch::new("gradient");
    let mut server = Server::new(None);
    let proj = dir.project(&mut server, "proj");
    let file = proj.join("atomic.json");
    let (mut scene, _) = load_project(&file).unwrap();
    let id = scene.order[0];
    for stops in [vec![], vec![crate::ramp::Stop { offset: 0., color: "accent".into() }]] {
        scene.nodes[id].fills = vec![crate::scene::FillLayer {
            kind: crate::scene::FillKind::Gradient { ramp: crate::ramp::Ramp { radial: false, degrees: 0., stops } },
            opacity: 1.0,
            blend: crate::scene::ShaderBlend::Normal,
            visible: true,
        }];
        fs::write(&file, serde_json::to_vec(&scene).unwrap()).unwrap();
        assert!(load_project(&file).unwrap_err().contains("stops"));
    }
}

#[test]
fn damaged_branches_are_an_error_and_are_not_written_over() {
    let dir = Scratch::new("branch");
    let mut server = Server::new(None);
    let proj = dir.project(&mut server, "proj");
    let edit = json!({
        "project": proj.display().to_string(),
        "branch": "draft",
        "ops": [{ "op": "add_frame", "label": "More", "x": 600, "y": 0, "width": 100, "height": 100 }]
    });
    ok(&mut server, "atomic_edit", edit.clone());
    let path = proj.join(".atomic-branches/draft.json");
    let mut branch: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    // The drawing order names a layer that does not exist.
    branch["scene"]["order"].as_array_mut().unwrap().push(json!({ "idx": 900, "version": 1 }));
    let damaged = serde_json::to_vec(&branch).unwrap();
    fs::write(&path, &damaged).unwrap();

    assert!(crate::branches::read_review(&proj, "draft").is_err());
    let why = err(&mut server, "atomic_edit", edit);
    assert!(why.contains("damaged"), "{why}");
    assert_eq!(fs::read(&path).unwrap(), damaged);
}

#[test]
fn non_english_text_does_not_crash_links_or_project_ids() {
    // Byte 7 and byte 8 fall inside a character in these.
    assert!(crate::preview_server::validate_preview_url("fileééé").is_err());
    let candidate = |id: &str| crate::project_lookup::ProjectCandidate::for_test(id);
    let choices = crate::project_lookup::duplicate_guard_choices(&[candidate("プロジェクト"), candidate("b")], None);
    assert!(choices[0].to_string().contains("プロジェクト"));
}

#[cfg(unix)]
#[test]
fn copies_and_project_paths_do_not_follow_links_out() {
    use std::os::unix::fs::symlink;
    let dir = Scratch::new("links");
    let mut server = Server::new(None);
    let from = dir.project(&mut server, "from");
    let to = dir.project(&mut server, "to");
    let outside = dir.0.join("outside");
    fs::create_dir_all(&outside).unwrap();
    let picture = dir.0.join("Pictures/a.png");
    write_png(&picture, 8, 8);
    let path = |p: &Path| p.display().to_string();
    let add = |project: &Path| {
        json!({
            "project": path(project),
            "ops": [{ "op": "add_image", "path": path(&picture), "x": 0, "y": 0, "width": 40, "height": 40 }]
        })
    };
    ok(&mut server, "atomic_edit", add(&from));

    // `images` in the target leads somewhere else.
    symlink(&outside, to.join("images")).unwrap();
    err(&mut server, "atomic_edit", add(&to));
    let copy = |target: &Path| json!({ "project": path(&from), "action": "move", "page": "main", "asName": "Copy", "toProject": path(target) });
    err(&mut server, "atomic_page", copy(&to));
    let (scene, _) = load_project(&from.join("atomic.json")).unwrap();
    assert!(crate::image_asset::copy_all(&from, &to, &scene).is_err());
    assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);

    // The other project follows the same rules as `project`.
    symlink(&to, dir.0.join("alias")).unwrap();
    let why = err(&mut server, "atomic_page", copy(&dir.0.join("alias")));
    assert!(why.contains("symlink"), "{why}");
    symlink(dir.0.join(".ssh"), dir.0.join("nice")).unwrap();
    let hidden = dir.project(&mut server, "hold");
    fs::rename(&hidden, dir.0.join(".ssh")).unwrap();
    fs::create_dir_all(dir.0.join(".ssh/proj")).unwrap();
    fs::copy(from.join("atomic.json"), dir.0.join(".ssh/proj/atomic.json")).unwrap();
    let why = err(&mut server, "atomic_inspect", json!({ "project": path(&dir.0.join("nice/proj")) }));
    assert!(why.contains("Sensitive"), "{why}");
}

/// Runs `tool` while another writer holds the save lock, makes `change` as that writer, then lets
/// go. The tool must wait and build on the change.
fn against_another_writer(proj: &Path, tool: &str, args: Value, change: impl FnOnce()) {
    while_locked(acquire_mcp_save_lock(proj).unwrap(), tool, args, change);
}

fn while_locked(lock: crate::pack::SaveLock, tool: &str, args: Value, change: impl FnOnce()) {
    let (tx, rx) = std::sync::mpsc::channel();
    let name = tool.to_owned();
    let worker = std::thread::spawn(move || {
        ok(&mut Server::new(None), &name, args);
        let _ = tx.send(());
    });
    // A tool that does not wait is done long before this; one that does sits at the lock.
    let _ = rx.recv_timeout(std::time::Duration::from_secs(2));
    change();
    drop(lock);
    worker.join().unwrap();
}

#[test]
fn page_and_board_tools_build_on_what_others_saved() {
    let dir = Scratch::new("lock-page");
    let proj = dir.project(&mut Server::new(None), "proj");
    let project = proj.display().to_string();

    let mut pages = crate::pages::load_manifest(&proj);
    against_another_writer(
        &proj,
        "atomic_page",
        json!({ "project": project, "action": "create", "name": "Theirs" }),
        || drop(crate::pages::create_page(&proj, &mut pages, "Ours", crate::pages::PageKind::Canvas, "").unwrap()),
    );
    let mut pages = crate::pages::load_manifest(&proj);
    assert!(pages.find("Theirs").is_some() && pages.find("Ours").is_some(), "{pages:?}");

    against_another_writer(
        &proj,
        "atomic_create",
        json!({ "project": project, "page": "Drawn" }),
        || drop(crate::pages::create_page(&proj, &mut pages, "Ours 2", crate::pages::PageKind::Canvas, "").unwrap()),
    );
    let pages = crate::pages::load_manifest(&proj);
    assert!(pages.find("Drawn").is_some() && pages.find("Ours 2").is_some(), "{pages:?}");

    let mut board = crate::moodboard::load(&proj).unwrap();
    against_another_writer(
        &proj,
        "atomic_board",
        json!({ "project": project, "action": "add_sticky", "text": "theirs" }),
        || {
            board.add_sticky(900., 900., crate::moodboard::STICKY_COLORS[0]);
            crate::moodboard::save(&proj, &board).unwrap();
        },
    );
    assert_eq!(crate::moodboard::load(&proj).unwrap().stickies.len(), 2);
}

#[test]
fn flow_and_import_tools_build_on_what_others_saved() {
    let dir = Scratch::new("lock-flow");
    let proj = dir.project(&mut Server::new(None), "proj");
    let project = proj.display().to_string();
    let flow_args = |id: &str| json!({ "project": project, "upsertNodes": [{ "id": id, "title": id, "kind": "note", "x": 0, "y": 0 }] });
    ok(&mut Server::new(None), "atomic_flow_edit", flow_args("first"));

    let mut flow = crate::journey::load_flow(&proj).unwrap();
    against_another_writer(&proj, "atomic_flow_edit", flow_args("theirs"), || {
        let mut node = flow.nodes[0].clone();
        node.id = "ours".into();
        flow.nodes.push(node);
        fs::write(proj.join("flow.json"), serde_json::to_vec(&flow).unwrap()).unwrap();
    });
    assert_eq!(crate::journey::load_flow(&proj).unwrap().nodes.len(), 3);

    let file = proj.join("atomic.json");
    let picture = dir.0.join("Pictures/a.png");
    write_png(&picture, 8, 8);
    let import = json!({ "project": project, "path": picture.display().to_string(), "sourceMap": { "title": "A" } });
    let iso = json!({
        "project": project, "strict": false, "renderPng": false,
        "svg": "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'><path d='M0 0H20V20H0Z' fill='#334455'/></svg>"
    });
    for (tool, args, name) in [("atomic_source_import", import, "Ours 1"), ("atomic_isometric", iso, "Ours 2")] {
        let (mut scene, _) = load_project(&file).unwrap();
        against_another_writer(&proj, tool, args, || {
            let first = scene.order[0];
            scene.nodes[first].frame_title = Some(name.into());
            fs::write(&file, serde_json::to_vec(&scene).unwrap()).unwrap();
        });
        let (scene, _) = load_project(&file).unwrap();
        assert_eq!(scene.nodes[scene.order[0]].frame_title.as_deref(), Some(name), "{tool}");
    }
}

#[test]
fn branch_tools_build_on_what_others_saved() {
    use crate::branches::{self, BranchStatus};
    let dir = Scratch::new("lock-branch");
    let proj = dir.project(&mut Server::new(None), "proj");
    let project = proj.display().to_string();
    let edit = |name: &str| json!({
        "project": project, "branch": "idea", "strict": false, "renderPng": false,
        "ops": [{ "op": "add_frame", "label": name, "x": 600, "y": 0, "width": 100, "height": 100 }]
    });
    ok(&mut Server::new(None), "atomic_edit", edit("first"));

    let picture = dir.0.join("Pictures/a.png");
    write_png(&picture, 8, 8);
    let import = json!({ "project": project, "branch": "idea", "path": picture.display().to_string(), "sourceMap": { "title": "A" } });
    let iso = json!({
        "project": project, "branch": "idea", "strict": false, "renderPng": false,
        "svg": "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'><path d='M0 0H20V20H0Z' fill='#334455'/></svg>"
    });
    let accept = json!({ "project": project, "branch": "idea", "action": "accept" });
    let dismiss = json!({ "project": project, "branch": "idea", "action": "dismiss" });
    for (i, (tool, args)) in [
        ("atomic_edit", edit("theirs")),
        ("atomic_source_import", import),
        ("atomic_isometric", iso),
        ("atomic_branch", dismiss),
        ("atomic_branch", accept),
    ]
    .into_iter()
    .enumerate()
    {
        let mut branch = branches::load_branch(&proj, "idea").unwrap();
        let layers = branch.scene.order.len();
        let name = format!("Ours {i}");
        while_locked(acquire_mcp_branch_lock(&proj).unwrap(), tool, args, || {
            let mut node = Node::new("Square", 500., 0.);
            node.name = name.clone();
            branch.scene.add(node);
            fs::write(branches::branch_path(&proj, "idea").unwrap(), serde_json::to_vec(&branch).unwrap()).unwrap();
        });
        let after = branches::load_branch(&proj, "idea").unwrap();
        match i {
            0 | 2 => assert!(after.scene.order.len() > layers + 1, "{tool} added nothing"),
            1 => assert_eq!(after.scene.media_refs.len(), 1),
            _ => {}
        }
        assert!(after.scene.nodes.values().any(|n| n.name == name), "{tool} {i}");
        match i {
            3 => assert_eq!(after.status, BranchStatus::Dismissed),
            4 => {
                assert_eq!(after.status, BranchStatus::Accepted);
                let (main, _) = load_project(&proj.join("atomic.json")).unwrap();
                assert!(main.nodes.values().any(|n| n.name == name));
            }
            _ => {}
        }
    }
}
