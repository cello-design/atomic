//! Rune Style Canvas (`atomic`): edit a Flatbed `style.json` v1 Style Pack with
//! live WCAG checks and a specimen board, then save it or export RAEA / Baku JSON.
//!
//! ```text
//! atomic [path/to/style.json]
//! atomic [path] --headless-png out.png [--tree out.tree.json] [--size 1480x1000] [--scene paper|slate|fail|snappy]
//! ```
//!
//! A path that doesn't exist opens the Editorial Warm preset, unsaved; Save writes it there.
//! `--headless-png` renders the settled window with Rune's headless renderer (no display needed)
//! and writes Rune's element/accessibility tree beside it (`out.tree.json` unless `--tree`).

#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod agent_presence;
mod animation;
mod arrangement;
mod article;
mod branches;
mod brand;
mod components;
mod deck_export;
mod decision;
mod discussion;
mod encoding;
mod finish;
mod glsl_studies;
mod gpu;
mod identity;
mod image_asset;
mod inspiration;
mod intake;
mod isometric;
mod journal;
mod journey;
mod lettering;
mod link;
mod lint;
mod material;
mod mcp;
mod media_sync;
mod mesh;
mod moodboard;
mod motion_handoff;
mod movie_sync;
mod output;
mod pack;
mod pages;
mod pdf;
#[cfg(test)]
mod perf_tests;
mod preview_server;
mod project_lookup;
mod prototype;
mod ramp;
mod receipt;
mod recent;
mod diagnostics;
mod headless;
mod history;
mod vault;
mod reconcile;
mod references;
mod scene;
mod session;
mod shader_guard;
mod shaders;
mod skills;
mod slate;
mod starter_layouts;
mod starters;
mod still;
mod system_tokens;
#[cfg(test)]
mod tokens;
mod updater;
mod vector;
mod vessels;
mod variation;
mod view;
mod voice;

use rune::{App, AppSpec};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: atomic [path/to/style.json] [--headless-png OUT.png] [--headless-script EVENTS.json] [--dialog-path PATH] [--tree OUT.json] [--size WxH] [--scene NAME]";

struct Cli {
    path: PathBuf,
    png: Option<String>,
    script: Option<String>,
    dialog_paths: Vec<PathBuf>,
    tree: Option<String>,
    size: String,
    scene: Option<String>,
    export: Option<PathBuf>,
    export_motion_manifest: Option<PathBuf>,
    scale: f64,
    clear: bool,
    shimmer: bool,
    flat: bool,
    selection: Option<String>,
    end: Option<String>,
    at: Option<u32>,
    mono: bool,
    wgsl: Option<PathBuf>,
    slate_context: Option<PathBuf>,
    slate_inbox: Option<PathBuf>,
    json_receipt: bool,
}

fn parse(args: impl Iterator<Item = String>) -> Result<Cli, String> {
    let mut cli = Cli {
        path: view::default_path(),
        png: None,
        script: None,
        dialog_paths: Vec::new(),
        tree: None,
        size: "1480x1000".into(),
        scene: None,
        export: None,
        export_motion_manifest: None,
        scale: 1.,
        clear: false,
        shimmer: false,
        flat: false,
        selection: None,
        end: None,
        at: None,
        mono: false,
        wgsl: None,
        slate_context: None,
        slate_inbox: None,
        json_receipt: false,
    };
    let mut path = None;
    let mut it = args;
    while let Some(a) = it.next() {
        let mut value = |flag: &str| it.next().ok_or_else(|| format!("{flag} needs a value"));
        match a.as_str() {
            "--headless-script" => cli.script = Some(value("--headless-script")?),
            "--dialog-path" => cli.dialog_paths.push(value("--dialog-path")?.into()),
            "--headless-png" => cli.png = Some(value("--headless-png")?),
            "--tree" => cli.tree = Some(value("--tree")?),
            "--size" => cli.size = value("--size")?,
            "--export" => cli.export = Some(value("--export")?.into()),
            "--export-motion-manifest" => {
                cli.export_motion_manifest = Some(value("--export-motion-manifest")?.into())
            }
            "--scale" => {
                cli.scale = value("--scale")?
                    .parse()
                    .map_err(|_| "Expected a numeric scale")?
            }
            "--transparent" => cli.clear = true,
            "--shimmer" => cli.shimmer = true,
            "--flat" => cli.flat = true,
            "--silhouette" => cli.mono = true,
            "--to" => cli.end = Some(value("--to")?),
            "--at-frame" => {
                cli.at = Some(
                    value("--at-frame")?
                        .parse()
                        .map_err(|_| "Expected a zero-based frame number")?,
                )
            }
            "--wgsl" => cli.wgsl = Some(value("--wgsl")?.into()),
            "--slate-context" => cli.slate_context = Some(value("--slate-context")?.into()),
            "--slate-inbox" => cli.slate_inbox = Some(value("--slate-inbox")?.into()),
            "--json-receipt" => cli.json_receipt = true,
            "--select" => cli.selection = Some(value("--select")?),
            "--scene" => cli.scene = Some(value("--scene")?),
            "-h" | "--help" => return Err(USAGE.into()),
            s if s.starts_with('-') => return Err(format!("unknown flag {s}\n{USAGE}")),
            s if path.is_none() => path = Some(PathBuf::from(s)),
            s => return Err(format!("unexpected argument {s}\n{USAGE}")),
        }
    }
    if cli.script.is_some() && (cli.png.is_none() || path.is_none() || cli.export_motion_manifest.is_some()) {
        return Err("--headless-script needs a project and --headless-png".into());
    }
    if !cli.dialog_paths.is_empty() && cli.script.is_none() {
        return Err("--dialog-path needs --headless-script".into());
    }
    if let Some(p) = path {
        cli.path = p;
    }
    if cli.tree.is_some() && cli.png.is_none() {
        return Err("--tree needs --headless-png".into());
    }
    if !(0.01..=16.).contains(&cli.scale) {
        return Err("Scale must be between 0.01 and 16".into());
    }
    if cli.export.is_some()
        && (cli.png.is_some()
            || cli.scene.is_some()
            || !cli.path.ends_with("atomic.json")
            || !cli.path.is_file())
    {
        return Err("Export needs an existing path/to/atomic.json and no screenshot flags".into());
    }
    if cli.wgsl.is_some()
        && (cli.selection.is_none()
            || cli.flat
            || cli.mono
            || cli.end.is_some())
    {
        return Err("Use --wgsl with --select and a single design".into());
    }
    if cli.at.is_some() && cli.end.is_none() {
        return Err("--at-frame needs --to".into());
    }
    if cli.end.is_some() && (cli.selection.is_none() || cli.export.is_none() && cli.png.is_none()) {
        return Err("--to needs --select and either --export or --headless-png".into());
    }
    Ok(cli)
}

fn tree_beside(png: &str) -> String {
    let p = Path::new(png);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("style-canvas");
    p.with_file_name(format!("{stem}.tree.json"))
        .to_string_lossy()
        .into_owned()
}

/// `atomic --decision-shadow <manifest.json> [--out <report.json>]`
fn run_decision_shadow(args: &[String]) -> Result<(), String> {
    const SHADOW_USAGE: &str = "usage: atomic --decision-shadow <manifest.json> [--out <report.json>]";
    let mut manifest: Option<PathBuf> = None;
    let mut out: Option<PathBuf> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--out" => out = Some(it.next().ok_or("--out needs a value")?.into()),
            "-h" | "--help" => return Err(SHADOW_USAGE.into()),
            s if manifest.is_none() && !s.starts_with("--") => manifest = Some(s.into()),
            other => return Err(format!("unexpected argument {other}\n{SHADOW_USAGE}")),
        }
    }
    let manifest = manifest.ok_or(SHADOW_USAGE)?;
    let report = decision::run_shadow(
        &manifest,
        &decision::resolve_keys(),
        &decision::EvalOptions::default(),
        &decision::CurlTransport,
    )?;
    let out = out.unwrap_or_else(|| manifest.with_extension("report.json"));
    let raw = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())? + "\n";
    pack::atomic_write(&out, raw.as_bytes()).map_err(|e| format!("could not write {}: {e}", out.display()))?;
    println!("{}", decision::shadow_summary_text(&report));
    println!("Report: {}", out.display());
    Ok(())
}

fn main() -> ExitCode {
    // Reject mixed modes before MCP, deep links, or any startup side effects.
    if std::env::args_os().skip(1).any(|arg| {
        arg == "--record-live" || arg.as_encoded_bytes().starts_with(b"--record-live=")
    }) {
        return view::project::record_live::dispatch();
    }
    // A submitted on-device request is independent of the window lifetime.
    // It can only produce a local reply. Only the editor can commit a proposal.
    let mut args = std::env::args_os().skip(1);
    if args.next().as_deref() == Some(std::ffi::OsStr::new("--atomic-assistant")) {
        return match (args.next(), args.next()) {
            (Some(folder), None) if view::agent::worker(std::path::Path::new(&folder)).is_ok() => ExitCode::SUCCESS,
            _ => ExitCode::FAILURE,
        };
    }
    if std::env::args().nth(1).as_deref() == Some("--mcp") {
        let default_project = std::env::args_os().nth(2).map(PathBuf::from);
        return match mcp::serve(default_project) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("--isometric") {
        let cli_args: Vec<String> = std::env::args().skip(2).collect();
        return match run_isometric_cli(&cli_args) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("Isometric failed: {err}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("--vault") {
        let sub = std::env::args().nth(2).unwrap_or_default();
        let res: Result<String, String> = (|| {
            let cfg = vault::load_config()
                .ok_or_else(|| "Missing or invalid vault.json in Atomic app data dir".to_string())?;
            match sub.as_str() {
                "index" => {
                    let list = vault::fetch_index(&cfg)?;
                    serde_json::to_string_pretty(&list).map_err(|e| e.to_string())
                }
                "push" => {
                    let raw = std::env::args_os()
                        .nth(3)
                        .map(PathBuf::from)
                        .ok_or_else(|| "Usage: atomic --vault push <project_dir> [--provider <name>] [--allow-lint-errors]".to_string())?;
                    let mut provider_opt: Option<String> = None;
                    let extra: Vec<String> = std::env::args().skip(4).collect();
                    if let Some(ix) = extra.iter().position(|a| a == "--provider")
                        && let Some(val) = extra.get(ix + 1)
                    {
                        provider_opt = Some(val.clone());
                    }
                    let allow_lint_errors = extra.iter().any(|a| a == "--allow-lint-errors");
                    let root = if raw.is_file() {
                        pages::project_root_for(&raw).unwrap_or(raw)
                    } else {
                        raw
                    };
                    if !allow_lint_errors {
                        let manifest = pages::read_manifest(&root)?;
                        let mut failures: Vec<String> = Vec::new();
                        for page in &manifest.pages {
                            if page.kind == pages::PageKind::Board {
                                continue;
                            }
                            let Some(page_path) = manifest.page_path(&root, &page.id) else {
                                continue;
                            };
                            if !page_path.is_file() {
                                continue;
                            }
                            if let Ok((scene, doc)) = mcp::load_project(&page_path) {
                                let report = lint::check(&scene, &doc.pack);
                                if !report.ok {
                                    let sample: Vec<String> = report
                                        .findings
                                        .iter()
                                        .filter(|f| matches!(f.severity, lint::Severity::Error))
                                        .take(4)
                                        .map(|f| format!("[{}] {}", f.code, f.message))
                                        .collect();
                                    failures.push(format!(
                                        "page '{}' ({} error(s)): {}",
                                        page.name,
                                        report.error_count,
                                        sample.join("; ")
                                    ));
                                }
                            }
                        }
                        if !failures.is_empty() {
                            return Err(format!(
                                "Vault push blocked by lint gate (pass --allow-lint-errors for WIP): {}",
                                failures.join(" | ")
                            ));
                        }
                    }
                    let rev = vault::push_project(&cfg, &root, provider_opt.as_deref())?;
                    let note = vault::take_note(&root).map(|n| format!("\n{n}")).unwrap_or_default();
                    Ok(format!("Pushed {} -> rev {rev}{note}", root.display()))
                }
                "pull" => {
                    let pid = std::env::args()
                        .nth(3)
                        .ok_or_else(|| "Usage: atomic --vault pull <projectId> [target_dir]".to_string())?;
                    let target = match std::env::args_os().nth(4).map(PathBuf::from) {
                        Some(p) => p,
                        None => {
                            let idx = vault::fetch_index(&cfg)?;
                            let summary = idx
                                .iter()
                                .find(|p| p.project_id == pid)
                                .ok_or_else(|| format!("Project '{pid}' not found in Vault"))?;
                            vault::local_target_dir_for(&cfg, summary)
                        }
                    };
                    let (file, rev, note) = vault::pull_project(&cfg, &pid, &target)?;
                    let note = note.map(|n| format!("\n{n}")).unwrap_or_default();
                    Ok(format!("Pulled rev {rev} -> {}{note}", file.display()))
                }
                _ => Err("Usage: atomic --vault <index|push <dir>|pull <projectId> [dir]>".into()),
            }
        })();
        return match res {
            Ok(out) => {
                println!("{out}");
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("--decision-status") {
        let path = decision::default_ledger_path();
        let status = decision::status_json(&decision::resolve_keys(), path.as_deref());
        println!("{}", serde_json::to_string_pretty(&status).unwrap_or_default());
        return ExitCode::SUCCESS;
    }
    if std::env::args().nth(1).as_deref() == Some("--decision-shadow") {
        let rest: Vec<String> = std::env::args().skip(2).collect();
        return match run_decision_shadow(&rest) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("Decision shadow failed: {err}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("--check-wgsl") {
        let Some(file) = std::env::args_os().nth(2) else {
            return ExitCode::from(2);
        };
        return match material::Material::open(Path::new(&file)) {
            Ok(m) => {
                println!("Validated Rune and compute shaders · {}", m.digest());
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("--atomic-logo") {
        let Some(dir) = std::env::args_os().nth(2) else {
            return ExitCode::from(2);
        };
        return match brand::project(Path::new(&dir)) {
            Ok(()) => {
                recent::record_recent(&Path::new(&dir).join("atomic.json"));
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("--observations") {
        let Some(dir) = std::env::args_os().nth(2) else {
            return ExitCode::from(2);
        };
        return match identity::observations(
            Path::new(&dir),
            std::env::args_os().nth(3).as_deref().map(Path::new),
        ) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }
    if std::env::args().nth(1).as_deref() == Some("--logo-set") {
        let Some(dir) = std::env::args_os().nth(2) else {
            return ExitCode::from(2);
        };
        return match identity::study(Path::new(&dir)) {
            Ok(()) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("{err}");
                ExitCode::FAILURE
            }
        };
    }
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let mut deep_link: Option<recent::OpenRequest> = None;
    let parsed_args: Vec<String> = if let Some(first) = raw_args.first()
        && (first.starts_with("atomic://") || first.starts_with("ATOMIC://"))
    {
        match recent::parse_atomic_url(first) {
            Ok(req) => {
                recent::record_recent(&req.path);
                if recent::try_handoff_to_running_window(&req) {
                    return ExitCode::SUCCESS;
                }
                let p = req.path.to_string_lossy().into_owned();
                deep_link = Some(req);
                let mut rest = vec![p];
                rest.extend(raw_args.iter().skip(1).cloned());
                rest
            }
            Err(e) => {
                eprintln!("{e}");
                return ExitCode::from(2);
            }
        }
    } else {
        raw_args.clone()
    };
    let explicit_style_tab = parsed_args
        .first()
        .is_some_and(|a| a.ends_with("style.json") && Path::new(a).with_file_name("atomic.json").is_file());
    let mut cli = match parse(parsed_args.into_iter()) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    if cli.png.is_some() {
        headless::begin(std::mem::take(&mut cli.dialog_paths));
    }
    if cli.path.is_dir() && cli.path.join("atomic.json").is_file() {
        cli.path = cli.path.join("atomic.json");
    }
    if cli.script.is_some() && (!cli.path.is_file() || cli.path == view::default_path()) {
        eprintln!("Headless scripts require an existing explicit project file");
        return ExitCode::from(2);
    }
    if let Some(out_path) = cli.export_motion_manifest {
        let mut project_file = cli.path.clone();
        if project_file.is_dir() {
            project_file = project_file.join("atomic.json");
        } else if project_file
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("style.json"))
        {
            project_file.set_file_name("atomic.json");
        }
        let res = (|| -> Result<serde_json::Value, String> {
            let (scene, doc) = mcp::load_project(&project_file)?;
            let root = pages::project_root_for(&project_file).unwrap_or_else(|| {
                project_file
                    .parent()
                    .unwrap_or(Path::new("."))
                    .to_path_buf()
            });
            let manifest = motion_handoff::export_motion_manifest(
                &root,
                &scene,
                &doc.pack,
                &out_path,
                true,
            )?;
            Ok(serde_json::json!({
                "ok": true,
                "manifestPath": out_path.display().to_string(),
                "componentCount": manifest.components.len(),
                "assetCount": manifest.assets.len(),
                "manifest": manifest,
            }))
        })();
        return match res {
            Ok(summary) => {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&summary).unwrap_or_else(|_| "{}".into())
                );
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("Motion manifest export failed: {err}");
                ExitCode::FAILURE
            }
        };
    }
    let initial = match cli.scene.as_deref() {
        Some(
            "flows" | "branches" | "alternative" | "compare" | "text-selection" | "multi-selection" | "settings-projects" | "settings-export" | "settings-keys" | "settings-devices" | "settings-help" | "system" | "moodboard" | "exports" | "versions" | "ask" | "shortcuts" | "hover"
            | "gradient" | "inspect" | "finish" | "layout" | "light" | "wheel" | "clearance" | "search" | "settings" | "chat" | "act" | "review" | "comments" | "bank" | "intake" | "home"
            | "threads" | "projects" | "context" | "workspaces" | "shapes" | "xray",
        ) => cli.scene.take(),
        _ => None,
    };
    let has_sibling_atomic = cli.path.with_file_name("atomic.json").is_file();
    let canvas = deep_link.is_some()
        || cli.export.is_some()
        || (cli.scene.is_none()
            && (has_sibling_atomic
                || cli.path == view::default_path()
                || cli
                    .path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.eq_ignore_ascii_case("atomic.json"))));
    let launch_to_home = raw_args.is_empty() && cli.png.is_none() && initial.is_none();
    let mut resumed = false;
    if canvas {
        if cli.path == view::default_path() {
            // If launching without a specific project, prefer the most recent existing project
            // so Home opens with your real last project ready to resume instead of a blank default.
            let latest_recent = recent::Preferences::load()
                .ok()
                .and_then(|p| p.recent.into_iter().find(|f| f.is_file()));
            if let Some(mut last) = latest_recent {
                last.set_file_name("style.json");
                cli.path = last;
                // Atomic picked this project, not the person: a damaged one must not stop the app.
                resumed = launch_to_home;
            } else {
                let root = std::env::var_os("USERPROFILE")
                    .or_else(|| std::env::var_os("HOME"))
                    .map(PathBuf::from)
                    .unwrap_or_default();
                cli.path = root.join("Documents/Atomic Projects/First mark/style.json");
            }
        } else {
            cli.path.set_file_name("style.json");
        }
    }
    let first_launch = canvas
        && std::env::args_os().len() == 1
        && !cli.path.exists()
        && !cli.path.with_file_name("atomic.json").exists();
    let mut state = if resumed {
        view::navigation::resume(&cli.path)
    } else if cli.path.exists() {
        match pack::Document::open(&cli.path) {
            // Never open a broken file into an editor whose Save would overwrite it.
            Err(e) => {
                eprintln!("FAIL: {e}");
                return ExitCode::from(1);
            }
            Ok(doc) => view::State::new(doc, true),
        }
    } else {
        view::State::new(
            pack::Document::new(
                &cli.path,
                if first_launch {
                    brand::style().expect("verified Atomic tokens")
                } else {
                    pack::editorial_warm()
                },
            ),
            false,
        )
    };

    if canvas && !resumed {
        if cli.export.is_some() && !cli.path.with_file_name("atomic.json").is_file() {
            eprintln!("The canvas file does not exist");
            return ExitCode::FAILURE;
        }
        if let Err(e) = view::editor::open(&mut state, cli.path.with_file_name("atomic.json")) {
            if cli.png.is_none() && cli.export.is_none() {
                rfd::MessageDialog::new()
                    .set_title("Atomic")
                    .set_description(&e)
                    .show();
            }
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    }
    if first_launch {
        view::editor::starter(&mut state);
    }
    if let Err(err) = view::editor::focus(&mut state, cli.selection.as_deref(), cli.mono) {
        eprintln!("{err}");
        return ExitCode::FAILURE;
    }
    if let Some(file) = cli.wgsl.as_deref() {
        if let Err(err) = view::editor::apply_wgsl(&mut state, file) {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    }
    if let Some(end) = cli.end.as_deref() {
        if let Err(err) = view::editor::pair(&mut state, end, cli.at) {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    }
    if let Some(ctx_path) = cli.slate_context.as_deref() {
        match slate::SlateContext::load(ctx_path) {
            Ok(ctx) => state.editor.slate_context = Some(ctx),
            Err(err) => {
                eprintln!("Slate context error: {err}");
                return ExitCode::FAILURE;
            }
        }
    }
    if let Some(path) = cli.export {
        return match view::editor::export_cli(
            &state,
            &path,
            cli.scale,
            cli.clear,
            cli.shimmer,
            cli.flat,
        ) {
            Ok(()) => {
                let ext = path
                    .extension()
                    .and_then(|v| v.to_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let target_scene = state
                    .editor
                    .export_scene()
                    .unwrap_or_else(|_| state.editor.scene.clone());
                let (w, h, _) = output::size(&target_scene, cli.scale).unwrap_or((0, 0, kurbo::Affine::IDENTITY));
                let frames = if matches!(ext.as_str(), "mov" | "mp4" | "gif" | "webm") {
                    if let Some(seq) = &state.editor.sequence {
                        seq.clip.frames()
                    } else {
                        output::frame_count(&target_scene, state.pack())
                    }
                } else {
                    1
                };
                let selected_node = state
                    .editor
                    .sel
                    .and_then(|id| state.editor.scene.nodes.get(id));
                let node_uid = selected_node.and_then(|n| n.uid.as_deref());
                let frame_name = selected_node.map(|n| n.label());
                let inbox_manifest = if let Some(inbox) = cli.slate_inbox.as_deref() {
                    match slate::write_inbox_drop(
                        inbox,
                        &state.editor.file,
                        &state.editor.scene.project_id,
                        node_uid,
                        frame_name,
                        cli.end.as_deref(),
                        &path,
                        &ext,
                        [w, h],
                        frames,
                        cli.scale,
                        cli.clear,
                    ) {
                        Ok(p) => Some(p.display().to_string()),
                        Err(err) => {
                            eprintln!("Slate inbox failed: {err}");
                            return ExitCode::FAILURE;
                        }
                    }
                } else {
                    None
                };
                if cli.json_receipt {
                    let sha256 = slate::file_sha256(&path).unwrap_or_default();
                    let lint_report = lint::check(&target_scene, state.pack());
                    let receipt = serde_json::json!({
                        "ok": true,
                        "projectId": state.editor.scene.project_id,
                        "nodeUid": node_uid,
                        "frameName": frame_name,
                        "format": ext,
                        "outputFile": path.display().to_string(),
                        "sha256": sha256,
                        "size": [w, h],
                        "frames": frames,
                        "alphaMode": "straight",
                        "lintOk": lint_report.ok,
                        "lintErrors": lint_report.error_count,
                        "inboxManifest": inbox_manifest,
                    });
                    println!(
                        "{}",
                        serde_json::to_string_pretty(&receipt).unwrap_or_else(|_| "{}".into())
                    );
                }
                ExitCode::SUCCESS
            }
            Err(err) => {
                eprintln!("Export failed: {err}");
                ExitCode::FAILURE
            }
        };
    }
    if cli.png.is_none() && (resumed || !state.editor.file.as_os_str().is_empty()) {
        view::navigation::initialize(&mut state);
    }
    if let Some(req) = deep_link {
        view::project::apply_open_request_initial(&mut state, req);
    } else if explicit_style_tab {
        view::show_workspace(&mut state, "system");
    } else if launch_to_home {
        view::open_home_on_launch(&mut state);
    }
    if let Some(name) = initial {
        view::show_workspace(&mut state, &name);
    }
    let mut rune_args: Vec<String> = Vec::new();
    if let Some(png) = &cli.png {
        let tree = cli.tree.clone().unwrap_or_else(|| tree_beside(png));
        rune_args.extend([
            "--snap".into(),
            png.clone(),
            "--tree".into(),
            tree,
            "--settle".into(),
            "--size".into(),
            cli.size.clone(),
        ]);
    }
    if let Some(script) = cli.script {
        rune_args.extend(["--script".into(), script]);
    }
    if let Some(scene) = &cli.scene {
        rune_args.extend(["--scene".into(), scene.clone()]);
    }

    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    // Matches tools/linux/design.cello.atomic.desktop, which is where a Linux desktop finds the icon.
    #[cfg(target_os = "linux")]
    rune::set_app_id("design.cello.atomic");
    #[cfg(target_os = "linux")]
    headless::listen_for_dialogs();

    if cli.png.is_some() {
        return match native_app(state).args(rune_args).try_run().and_then(|_| headless::finish()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("Headless run failed: {error}");
                ExitCode::from(2)
            }
        };
    }
    native_app(state)
        // The app owns its command line: Rune sees only the flags built above.
        .args(rune_args)
        .run();
    ExitCode::SUCCESS
}

fn native_app(state: view::State) -> App<view::State> {
    let app = App::new(AppSpec {
        min_size: Some((1100.0, 720.0)),
        fonts: lettering::rune_fonts(),
        families: ("Inter", "IBM Plex Mono"),
        on_key: Some(view::on_key),
        poll: Some(if state.editor.live_recording {
            view::project::record_live::poll
        } else {
            view::editor::poll
        }),
        scenes: &[
            ("paper", view::scene_paper),
            ("slate", view::scene_slate),
            ("fail", view::scene_fail),
            ("snappy", view::scene_snappy),
            ("halation", view::scene_halation),
            ("riso", view::scene_riso),
            ("crt", view::scene_crt),
            ("ink", view::scene_ink),
            ("dither", view::scene_dither),
            ("onboarding", view::scene_onboarding),
            ("onboarding-2", view::scene_onboarding_2),
            ("onboarding-3", view::scene_onboarding_3),
            ("onboarding-4", view::scene_onboarding_4),
        ],
        ..AppSpec::without_init("Atomic", (1280.0, 820.0), view::view)
    })
    .with_state(state)
    .titlebar(rune::Titlebar::new(44.0))
    .modifier_keys()
    .on_key_capture(view::editor::capture)
    .on_key_up_capture(view::editor::release)
    .on_focus(view::navigation::focus)
    .on_visibility(view::navigation::visibility)
    .on_close_request(view::editor::close)
    .on_quit(view::quitting)
    .prewarm_shaders(shaders::all_specs().into_iter().chain([finish::spec()]));
    // A Mac quits without closing the window first. The others always close it, which asks.
    if cfg!(target_os = "macos") { app.on_quit_request(view::editor::quit) } else { app }
}

fn run_isometric_cli(args: &[String]) -> Result<(), String> {
    let usage = "usage: atomic --isometric <spec.json|drawing.svg> [--project DIR|atomic.json] [--out OUT.png] [--svg-out OUT.svg] [--transparent] [--scale N] [--frame-name NAME] [--preset editorial_warm|paper_light|studio_slate] [--branch ID] [--save] [--slate-inbox DIR]";
    let mut input_path: Option<PathBuf> = None;
    let mut project_arg: Option<PathBuf> = None;
    let mut out_png: Option<PathBuf> = None;
    let mut out_svg: Option<PathBuf> = None;
    let mut transparent = false;
    let mut scale: f64 = 2.0;
    let mut frame_name: Option<String> = None;
    let mut preset = String::from("studio_slate");
    let mut branch: Option<String> = None;
    let mut save = false;
    let mut slate_inbox: Option<PathBuf> = None;

    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let next = |idx: &mut usize, name: &str| -> Result<String, String> {
            *idx += 1;
            args.get(*idx)
                .cloned()
                .ok_or_else(|| format!("{name} needs a value\n{usage}"))
        };
        match flag {
            "--project" => project_arg = Some(PathBuf::from(next(&mut i, "--project")?)),
            "--out" => out_png = Some(PathBuf::from(next(&mut i, "--out")?)),
            "--svg-out" => out_svg = Some(PathBuf::from(next(&mut i, "--svg-out")?)),
            "--transparent" => transparent = true,
            "--scale" => {
                scale = next(&mut i, "--scale")?
                    .parse::<f64>()
                    .map_err(|_| "Expected numeric --scale".to_string())?;
            }
            "--frame-name" => frame_name = Some(next(&mut i, "--frame-name")?),
            "--preset" => preset = next(&mut i, "--preset")?,
            "--branch" => branch = Some(next(&mut i, "--branch")?),
            "--save" => save = true,
            "--slate-inbox" => slate_inbox = Some(PathBuf::from(next(&mut i, "--slate-inbox")?)),
            "--json-receipt" => {}
            "-h" | "--help" => {
                println!("{usage}");
                return Ok(());
            }
            s if s.starts_with('-') => return Err(format!("unknown flag {s}\n{usage}")),
            s if input_path.is_none() => input_path = Some(PathBuf::from(s)),
            s => return Err(format!("unexpected argument {s}\n{usage}")),
        }
        i += 1;
    }

    let input_path = input_path.ok_or_else(|| format!("missing input file\n{usage}"))?;
    let raw = std::fs::read_to_string(&input_path)
        .map_err(|e| format!("Failed reading {}: {e}", input_path.display()))?;

    let project_file = project_arg.map(|p| {
        if p.file_name().is_some_and(|n| n == "atomic.json") {
            p
        } else {
            p.join("atomic.json")
        }
    });
    let (mut scene, mut pack) = if let Some(ref pf) = project_file {
        let (s, d) = mcp::load_project(pf)?;
        (s, d.pack)
    } else {
        let p = match preset.as_str() {
            "editorial_warm" | "editorial" => pack::editorial_warm(),
            "paper_light" | "paper" => pack::paper_daylight(),
            _ => pack::studio_slate(),
        };
        (scene::Scene::default(), p)
    };

    // An existing branch is drawn on, not replaced by a copy of the page.
    let mut branch_lock = None;
    if let (Some(pf), Some(raw_b)) = (&project_file, &branch) {
        let root = pf.parent().unwrap_or_else(|| Path::new("."));
        let bid = branches::sanitize_branch_id(raw_b)?;
        branch_lock = Some(branches::lock(root)?);
        if let Some(bf) = branches::load_existing(root, &bid)? {
            (scene, pack) = (bf.scene, bf.style);
        }
    }

    let is_svg = input_path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("svg"))
        || raw.trim_start().starts_with('<');
    let mat = if is_svg {
        isometric::materialize_svg(
            &mut scene,
            &pack,
            &raw,
            None,
            None,
            frame_name.as_deref(),
            [0.0, 0.0],
        )?
    } else {
        let mut spec: isometric::IsoSpec = serde_json::from_str(&raw)
            .map_err(|e| format!("Invalid isometric spec JSON: {e}"))?;
        if let Some(name) = frame_name {
            spec.frame_name = Some(name);
        }
        isometric::materialize_spec(&mut scene, &pack, &spec, None, [0.0, 0.0])?
    };

    let mut frame_subset_ids = vec![mat.frame_id];
    frame_subset_ids.extend_from_slice(&mat.node_ids);
    let target_scene = scene.subset(&frame_subset_ids);
    let lint_report = lint::check_with_options(
        &target_scene,
        &pack,
        &lint::slate_lint_options(&pack, None, false),
    );

    let mut saved_branch: Option<String> = None;
    let mut checkpoint: Option<String> = None;
    if let Some(ref pf) = project_file {
        let root = pf.parent().unwrap_or_else(|| Path::new("."));
        if let (Some(raw_b), Some(lock)) = (&branch, branch_lock.take()) {
            let bid = branches::sanitize_branch_id(raw_b)?;
            let bf = branches::BranchFile {
                schema_version: 1,
                id: bid.clone(),
                status: branches::BranchStatus::Pending,
                base_project_id: scene.project_id.clone(),
                provenance: Some(branches::ActorProvenance {
                    actor: "cli-isometric".into(),
                    ticket: None,
                    run_id: None,
                    summary: Some("isometric technical drawing".into()),
                }),
                scene: scene.clone(),
                style: pack.clone(),
                taste_conflicts: Vec::new(),
                updated_at_ms: branches::now_ms(),
            };
            saved_branch = Some(branches::save_branch_locked(root, &bf, &lock)?.display().to_string());
        } else if save {
            checkpoint = Some(mcp::commit_project(pf, &scene, &pack, "cli-isometric")?);
        }
    }

    if let Some(ref sp) = out_svg {
        if let Some(parent) = sp.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(sp, &mat.svg).map_err(|e| format!("Failed writing SVG: {e}"))?;
    }

    let mut sha256: Option<String> = None;
    let mut inbox_manifest: Option<String> = None;
    let (w, h, _) = output::size(&target_scene, scale)?;
    if let Some(ref pp) = out_png {
        let (bytes, _) = output::png_bytes_with_fallback(&target_scene, &pack, scale, transparent, true)?;
        if let Some(parent) = pp.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(pp, &bytes).map_err(|e| format!("Failed writing PNG: {e}"))?;
        sha256 = Some(slate::file_sha256(pp)?);
        if let Some(ref inbox) = slate_inbox {
            let pf = project_file.as_deref().unwrap_or(&input_path);
            let fnode = scene.nodes.get(mat.frame_id);
            let mpath = slate::write_inbox_drop(
                inbox,
                pf,
                &scene.project_id,
                fnode.and_then(|n| n.uid.as_deref()),
                fnode.map(|n| n.label()),
                None,
                pp,
                "png",
                [w, h],
                1,
                scale,
                transparent,
            )?;
            inbox_manifest = Some(mpath.display().to_string());
        }
    }

    let receipt = serde_json::json!({
        "ok": true,
        "input": input_path.display().to_string(),
        "mode": if is_svg { "svg" } else { "spec" },
        "frameName": scene.nodes.get(mat.frame_id).map(|n| n.label()),
        "nodeCount": mat.node_ids.len(),
        "viewBox": [mat.width, mat.height],
        "tokenMap": mat.palette.token_map_json(),
        "size": [w, h],
        "transparent": transparent,
        "outputFile": out_png.map(|p| p.display().to_string()),
        "svgFile": out_svg.map(|p| p.display().to_string()),
        "sha256": sha256,
        "inboxManifest": inbox_manifest,
        "branchPath": saved_branch,
        "checkpoint": checkpoint,
        "lint": lint_report,
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&receipt).unwrap_or_else(|_| "{}".into())
    );
    Ok(())
}

#[cfg(test)]
mod cli_tests {
    use super::*;

    fn args(v: &[&str]) -> Result<Cli, String> {
        parse(v.iter().map(|s| s.to_string()))
    }

    #[test]
    fn an_isometric_drawing_is_added_to_an_existing_branch() {
        let dir = std::env::temp_dir().join(format!("atomic-iso-branch-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let project = dir.join("atomic.json");
        crate::mcp::commit_project(&project, &crate::scene::Scene::default(), &crate::pack::editorial_warm(), "saved").unwrap();
        let svg = dir.join("a.svg");
        std::fs::write(&svg, "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 20 20'><path d='M0 0H20V20H0Z' fill='#334455'/></svg>").unwrap();
        let draw = |name: &str| {
            let args = [svg.to_str().unwrap(), "--project", dir.to_str().unwrap(), "--branch", "idea", "--frame-name", name];
            crate::run_isometric_cli(&args.map(str::to_owned)).unwrap();
            crate::branches::load_branch(&dir, "idea").unwrap().scene.order.len()
        };
        let first = draw("One");
        assert_eq!(draw("Two"), first * 2);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn scripted_input_requires_an_explicit_project_and_offscreen_output() {
        assert!(args(&["--headless-script", "events.json"]).is_err());
        assert!(args(&["--dialog-path", "foo"]).is_err());
        assert!(args(&["--headless-script", "events.json", "--headless-png", "out.png"]).is_err());
        let c = args(&["demo/atomic.json", "--headless-script", "events.json",
            "--headless-png", "out.png", "--dialog-path", "a", "--dialog-path", "b"]).unwrap();
        assert_eq!(c.script.as_deref(), Some("events.json"));
        assert_eq!(c.dialog_paths, [PathBuf::from("a"), PathBuf::from("b")]);
    }

    #[test]
    fn parses_path_and_headless_flags() {
        let c = args(&[
            "packs/style.json",
            "--headless-png",
            "out/a.png",
            "--scene",
            "paper",
        ])
        .unwrap();
        assert_eq!(c.path, PathBuf::from("packs/style.json"));
        assert_eq!(c.png.as_deref(), Some("out/a.png"));
        assert_eq!(c.scene.as_deref(), Some("paper"));
        assert_eq!(
            tree_beside("out/a.png"),
            Path::new("out").join("a.tree.json").to_string_lossy()
        );
        assert_eq!(args(&[]).unwrap().path, PathBuf::from("style.json"));
        assert!(args(&["--tree", "t.json"]).is_err());
        assert!(args(&["--bogus"]).is_err());
        assert!(args(&["a.json", "b.json"]).is_err());
    }
}
