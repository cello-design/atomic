//! One explicit design, rendered by Atomic itself. Do not run desktop startup,
//! agent recovery, Home, updater, handoff, session, undo or save paths here.
use super::{Baseline, disk_stamp, load_pages, poll_presence};
use crate::pack::{Document, editorial_warm};
use crate::scene::Scene;
use crate::view::{State, editor::Editor};
use rune::Tx;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str =
    "atomic PROJECT --record-live OUT.mp4 [--seconds 15] [--fps 30] [--size 1600x900]";

struct Recording {
    file: PathBuf,
    output: PathBuf,
    frames: usize,
    fps: u32,
    size: (u32, u32),
}

impl Recording {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut project = None;
        let mut output = None;
        let mut seconds = None;
        let mut fps = None;
        let mut size = None;
        let mut it = args.iter().map(String::as_str);
        while let Some(arg) = it.next() {
            let slot = match arg {
                "--record-live" => &mut output,
                "--seconds" => &mut seconds,
                "--fps" => &mut fps,
                "--size" => &mut size,
                path if !path.starts_with('-') && project.is_none() => {
                    project = Some(path);
                    continue;
                }
                _ => return Err(format!("Unexpected argument {arg}\n{USAGE}")),
            };
            if slot.is_some() {
                return Err(format!("Repeated {arg}"));
            }
            *slot = Some(
                it.next()
                    .filter(|s| !s.is_empty() && !s.starts_with('-'))
                    .ok_or_else(|| format!("{arg} needs a value"))?,
            );
        }
        let seconds = seconds
            .unwrap_or("15")
            .parse::<f64>()
            .ok()
            .filter(|s| s.is_finite() && (0.1..=3600.).contains(s))
            .ok_or("--seconds must be between 0.1 and 3600")?;
        let fps = fps
            .unwrap_or("30")
            .parse::<u32>()
            .ok()
            .filter(|f| (1..=60).contains(f))
            .ok_or("--fps must be an integer from 1 to 60")?;
        let frames = (seconds * f64::from(fps)).round().max(1.) as usize;
        let size = size
            .unwrap_or("1600x900")
            .split_once('x')
            .and_then(|(w, h)| Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?)))
            .filter(|&(w, h)| {
                (1100..=3840).contains(&w) && (720..=2160).contains(&h) && w % 2 == 0 && h % 2 == 0
            })
            .ok_or("--size must use even pixel dimensions from 1100x720 to 3840x2160")?;

        let project = project
            .filter(|s| !s.is_empty() && !s.contains("://"))
            .ok_or(USAGE)?;
        let mut file = PathBuf::from(project);
        if file.is_dir() {
            file.push("atomic.json");
        }
        if !file.ends_with("atomic.json") || !regular(&file)? {
            return Err("Choose an existing project folder or its atomic.json".into());
        }
        // Windows canonicalize adds `\\?\`, which the style loader refuses.
        let file = crate::recent::strip_verbatim_prefix(file.canonicalize().map_err(|e| e.to_string())?);
        if !file.ends_with("atomic.json")
            || crate::pages::project_root_for(&file).as_deref() != file.parent()
        {
            return Err("Choose the root atomic.json, not a secondary page".into());
        }

        let output = Path::new(output.ok_or(USAGE)?);
        if !output
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp4"))
            || output.to_string_lossy().contains("://")
            || output
                .file_name()
                .is_none_or(|s| s.to_string_lossy().contains(':'))
        {
            return Err("Choose a local .mp4 output file".into());
        }
        let output = std::path::absolute(output).map_err(|e| e.to_string())?;
        if !output.parent().is_some_and(Path::is_dir) {
            return Err("Output folder must already exist".into());
        }
        let parent = output
            .parent()
            .ok_or(USAGE)?
            .canonicalize()
            .map_err(|e| e.to_string())?;
        let parent = crate::recent::strip_verbatim_prefix(parent);
        if parent.starts_with(file.parent().ok_or(USAGE)?) {
            return Err("Save the recording outside the watched project".into());
        }
        match output.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(e.to_string()),
            Ok(_) => return Err(format!("Refusing to replace {}", output.display())),
        }
        Ok(Self {
            file,
            output,
            frames,
            fps,
            size,
        })
    }

    fn rune_args(&self, video: &Path) -> Result<Vec<String>, String> {
        // Rune defaults to Retina scale 2 even on headless Windows.
        Ok(vec![
            "--realtime".into(),
            // Finish layout callbacks at zero dt. Otherwise the first frame
            // uses the fallback viewport and the camera jumps on frame two.
            "--settle".into(),
            "--video".into(),
            video.to_str().ok_or("Use a Unicode output folder")?.into(),
            "--frames".into(),
            self.frames.to_string(),
            "--fps".into(),
            self.fps.to_string(),
            "--size".into(),
            format!("{}x{}", self.size.0, self.size.1),
            "--scale".into(),
            "1".into(),
        ])
    }

    fn run(&self) -> Result<(), String> {
        for key in [
            "RUNE_MOTION_GATE",
            "RUNE_FRAME_LOG",
            "RUNE_LOOP_CHECK_LOG",
            "RUNE_PAINT_KEEP_LOG",
            "RUNE_METAL_CAPTURE",
            "RUNE_READY_DIR",
            "RUNE_INSPECT_SOCKET",
            "RUNE_PIPELINE_CACHE",
            "FFREPORT",
            "OTEL_EXPORTER_OTLP_ENDPOINT",
        ] {
            if std::env::var_os(key).is_some() {
                return Err(format!("Unset {key} to record without auxiliary output"));
            }
        }
        let state = open(&self.file)?;
        let stage = Stage::new(&self.output)?;
        let args = self.rune_args(&stage.video())?;
        let report = crate::native_app(state)
            .pipeline_cache(false)
            .args(args)
            .try_run_report()?
            .ok_or("Rune did not complete a headless render")?;
        if report.frames() != self.frames
            || report.fps() != f64::from(self.fps)
            || report.scale() != 1.
            || report.size() != (self.size.0 as f32, self.size.1 as f32)
        {
            return Err("Rune reported an unexpected recording format".into());
        }
        stage.publish(&self.output)
    }
}

// Rune passes -y to ffmpeg. Give it only a fresh private destination, then
// atomically publish without replacing even a concurrently created file.
struct Stage(PathBuf);

impl Stage {
    fn new(out: &Path) -> Result<Self, String> {
        let dir = out.with_file_name(format!(".atomic-live-{}", uuid::Uuid::new_v4()));
        let builder = &mut fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder
            .create(&dir)
            .map_err(|e| format!("Cannot stage movie: {e}"))?;
        Ok(Self(dir))
    }

    fn video(&self) -> PathBuf {
        self.0.join("capture.mp4")
    }

    fn publish(&self, out: &Path) -> Result<(), String> {
        let video = self.video();
        if !regular(&video)? || video.metadata().map_err(|e| e.to_string())?.len() == 0 {
            return Err("ffmpeg produced no movie".into());
        }
        fs::hard_link(video, out).map_err(|e| {
            format!(
                "Cannot publish {} without overwriting (use a new name on APFS or NTFS): {e}",
                out.display()
            )
        })
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.video());
        let _ = fs::remove_dir(&self.0);
    }
}

fn regular(path: &Path) -> Result<bool, String> {
    match path.symlink_metadata() {
        Ok(m) if m.is_file() => Ok(true),
        Ok(_) => Err(format!("Expected a regular file: {}", path.display())),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

type Stamp = (u64, u128, u64, u128);

struct Snapshot {
    disk: Baseline,
    stamp: Stamp,
    scene: Scene,
    doc: Document,
}

fn snapshot(file: &Path) -> Result<Snapshot, String> {
    // Never acquire Atomic's SaveLock here: that creates .atomic-history
    // and save.lock. Share an existing native lock only while reading.
    let history = file.with_file_name(".atomic-history");
    let lock = history.join("save.lock");
    let excl = history.join("save.lock.excl");
    let busy = "Project is being saved or cannot be locked for reading";
    if regular(&excl)? {
        return Err(busy.into());
    }
    let guard = if regular(&lock)? {
        let handle = File::open(&lock).map_err(|e| e.to_string())?;
        handle.try_lock_shared().map_err(|_| busy)?;
        Some(handle)
    } else {
        None
    };
    let style = file.with_file_name("style.json");
    if !regular(file)? {
        return Err("Missing atomic.json".into());
    }
    let has_style = regular(&style)?;
    let stamp = disk_stamp(file);
    let disk = Baseline::read(file)?;
    let doc = if has_style {
        Document::open(&style).map_err(|e| e.to_string())?
    } else {
        Document::new(&style, editorial_warm())
    };
    if stamp != disk_stamp(file)
        || has_style != disk.style.is_some()
        || regular(&excl)?
        || (guard.is_none() && regular(&lock)?)
    {
        return Err(busy.into());
    }
    drop(guard);
    let bytes = disk.artwork.as_deref().ok_or("Missing atomic.json")?;
    // Scene's backwards-compatible default generates a fresh ID on every
    // deserialize. Such a recording would silently freeze on its first edit.
    #[derive(serde::Deserialize)]
    struct Identity {
        #[serde(rename = "projectId")]
        _id: String,
    }
    serde_json::from_slice::<Identity>(bytes)
        .map_err(|e| format!("Recording needs a valid atomic.json with a saved projectId: {e}"))?;
    let mut scene: Scene =
        serde_json::from_slice(bytes).map_err(|e| format!("Invalid atomic.json: {e}"))?;
    scene.root = crate::pages::project_root_for(file);
    if let Some(root) = &scene.root {
        crate::lettering::register_project_fonts(root);
    }
    scene.validate()?;
    Ok(Snapshot {
        disk,
        stamp,
        scene,
        doc,
    })
}

fn open(file: &Path) -> Result<State, String> {
    let Snapshot {
        disk,
        stamp,
        scene,
        doc,
    } = snapshot(file)?;
    let mut s = State::new(doc, true);
    // State::new starts in the style editor. Build only the Design tab, with
    // the same initial camera and page scope as editor::open.
    s.editor = Editor::default();
    s.editor.live_recording = true;
    s.editor.file = file.to_owned();
    s.editor.scene = scene;
    s.editor.baseline = disk;
    s.editor.last_disk_stamp = Some(stamp);
    s.editor.reset();
    let _ = load_pages(&mut s.editor);
    s.status = "Watching live project edits".into();
    Ok(s)
}

fn reload(s: &mut State) -> bool {
    let e = &mut s.editor;
    if e.last_disk_stamp == Some(disk_stamp(&e.file)) {
        return false;
    }
    // Keep the last validated revision on transient writes, deletion or a
    // different project taking over the same path. Retry on the next poll.
    let Ok(next) = snapshot(&e.file) else {
        return false;
    };
    if next.scene.project_id != e.scene.project_id {
        return false;
    }
    e.last_disk_stamp = Some(next.stamp);
    if e.baseline == next.disk {
        return false;
    }
    e.scene = next.scene;
    e.baseline = next.disk;
    e.live_motion.refresh = true;
    s.saved = Some(next.doc.pack.clone());
    s.doc = next.doc;
    true
}

pub(crate) fn poll(s: &mut State, t: f64, tx: &mut Tx) -> bool {
    // Poll every rendered frame, before consuming cursor receipts. Preserve
    // camera and LiveMotion across commits; never infer intermediate edits.
    let changed = reload(s);
    poll_presence(s, t, tx) || changed
}

pub(crate) fn dispatch() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| "Use Unicode paths".to_owned()))
        .collect::<Result<Vec<_>, _>>();
    let request = match args.and_then(|args| Recording::parse(&args)) {
        Ok(request) => request,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };
    match request.run() {
        Ok(()) => {
            println!("Recorded {}", request.output.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Live recording failed: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests;
