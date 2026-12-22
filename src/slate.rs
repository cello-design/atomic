//! Local full-resolution picture handoff. Slate gets a self-contained job, never the live file.
use crate::{
    output,
    pack::{Document, StylePack, atomic_write},
    scene::Scene,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Driver {
    #[default]
    Passthrough,
    Baku,
    Raea,
}

impl Driver {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Passthrough => "passthrough",
            Self::Baku => "baku",
            Self::Raea => "raea",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Passthrough => "Exact",
            Self::Baku => "Baku 3D",
            Self::Raea => "RAEA",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::Passthrough => Self::Baku,
            Self::Baku => Self::Raea,
            Self::Raea => Self::Passthrough,
        }
    }
}

pub struct Job {
    root: PathBuf,
    id: String,
    scene: Scene,
    style: StylePack,
    scale: f64,
    clear: bool,
    movie: bool,
    driver: Driver,
    clip: Option<crate::animation::Clip>,
    dims: [u32; 2],
    frames: u32,
}
pub fn file_sha256(path: &Path) -> Result<String, String> {
    digest(path)
}

/// Safe project-local relative filename check (rejects drive letters, UNC, `..`, symlinks, control chars).
fn safe_relative_file(dir: &Path, raw: &str) -> Result<PathBuf, String> {
    if raw.is_empty()
        || raw.len() > 240
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.contains(':')
        || raw.chars().any(char::is_control)
    {
        return Err("Slate context file must be a safe local relative path".into());
    }
    let rel = Path::new(raw);
    for comp in rel.components() {
        match comp {
            std::path::Component::Normal(_) => {}
            _ => return Err("Slate context path cannot escape its folder".into()),
        }
    }
    let full = dir.join(rel);
    let meta = fs::symlink_metadata(&full).map_err(|_| format!("Missing Slate context file: {raw}"))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err("Slate context file must be a regular non-symlink file".into());
    }
    let canon_dir = fs::canonicalize(dir).map_err(|e| e.to_string())?;
    let canon_file = fs::canonicalize(&full).map_err(|e| e.to_string())?;
    if !canon_file.starts_with(&canon_dir) {
        return Err("Slate context file escaped context directory".into());
    }
    Ok(full)
}

/// Transient non-exporting Slate playhead backdrop + safe-area overlay (`--slate-context`).
/// Never written into `atomic.json` and never exported.
#[derive(Clone)]
pub struct SlateContext {
    pub backdrop_pixels: Option<rune::Pixels>,
    pub size: [u32; 2],
    pub safe_margin_px: f64,
    pub playhead_ms: Option<u64>,
    pub opacity: f32,
}

impl SlateContext {
    pub fn load(path: &Path) -> Result<Self, String> {
        let dir = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .ok_or("Invalid Slate context path")?;
        let raw = crate::encoding::read_limited(path, 1024 * 1024)
            .map_err(|e| format!("Cannot read Slate context: {e}"))?;
        let doc: Value = serde_json::from_slice(&raw)
            .map_err(|e| format!("Invalid Slate context JSON: {e}"))?;
        if doc.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
            return Err("Slate context requires schemaVersion 1".into());
        }
        let size_arr = doc
            .get("size")
            .and_then(Value::as_array)
            .filter(|a| a.len() == 2)
            .ok_or("Slate context requires size: [width, height]")?;
        let w = size_arr[0].as_u64().ok_or("Invalid width")? as u32;
        let h = size_arr[1].as_u64().ok_or("Invalid height")? as u32;
        if !(64..=8192).contains(&w) || !(64..=8192).contains(&h) {
            return Err("Slate context size out of range".into());
        }
        let safe_margin_px = doc
            .get("safeMarginPx")
            .and_then(Value::as_f64)
            .unwrap_or(0.0);
        if !safe_margin_px.is_finite() || !(0.0..=512.0).contains(&safe_margin_px) {
            return Err("Slate context safeMarginPx must be between 0 and 512".into());
        }
        let backdrop_path = match doc.get("backdropFile").and_then(Value::as_str) {
            Some(f) if !f.is_empty() => Some(safe_relative_file(dir, f)?),
            _ => None,
        };
        let backdrop_pixels = match &backdrop_path {
            Some(p) => {
                let bytes = crate::encoding::read_limited(p, 64 * 1024 * 1024)
                    .map_err(|e| format!("Cannot read Slate backdrop: {e}"))?;
                let im = crate::image_asset::decode_preview(&bytes)
                    .map_err(|e| format!("Invalid Slate backdrop image: {e}"))?
                    .into_rgba8();
                Some(rune::Pixels::from_rgba(im.width(), im.height(), im.into_raw()))
            }
            None => None,
        };
        let playhead_ms = doc.get("playheadMs").and_then(Value::as_u64);
        Ok(Self {
            backdrop_pixels,
            size: [w, h],
            safe_margin_px,
            playhead_ms,
            opacity: 0.75,
        })
    }
}

/// Plain-file `.slate-inbox/<id>.json` drop manifest carrying portable `atomic_link` metadata.
pub fn write_inbox_drop(
    inbox_dir: &Path,
    project_file: &Path,
    project_id: &str,
    frame_uid: Option<&str>,
    frame_name: Option<&str>,
    to_frame_name: Option<&str>,
    output_file: &Path,
    format: &str,
    dims: [u32; 2],
    frames: u32,
    scale: f64,
    transparent: bool,
) -> Result<PathBuf, String> {
    fs::create_dir_all(inbox_dir).map_err(|e| format!("Cannot create Slate inbox: {e}"))?;
    if fs::symlink_metadata(inbox_dir)
        .map_err(|e| e.to_string())?
        .is_symlink()
    {
        return Err("Slate inbox cannot be a symlink".into());
    }
    let sha256 = digest(output_file)?;
    let drop_id = format!("drop-{}", uuid::Uuid::new_v4().simple());
    let project_name = project_file
        .parent()
        .and_then(Path::file_name)
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "Atomic".into());
    let manifest = json!({
        "schemaVersion": 1,
        "id": drop_id,
        "outputFile": output_file.display().to_string(),
        "format": format,
        "alphaMode": "straight",
        "size": dims,
        "frames": frames,
        "sha256": sha256,
        "atomicLink": {
            "projectId": project_id,
            "projectName": project_name,
            "pcPath": if cfg!(windows) { Some(project_file.display().to_string()) } else { None },
            "macPath": if cfg!(target_os = "macos") { Some(project_file.display().to_string()) } else { None },
            "frameUid": frame_uid,
            "frameName": frame_name,
            "toFrameName": to_frame_name,
            "scale": scale,
            "transparent": transparent,
            "sha256": sha256
        }
    });
    let manifest_path = inbox_dir.join(format!("{drop_id}.json"));
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?;
    atomic_write(&manifest_path, &bytes).map_err(|e| e.to_string())?;
    Ok(manifest_path)
}

fn digest(path: &Path) -> Result<String, String> {
    let mut stream = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut stream, &mut hasher).map_err(|e| e.to_string())?;
    Ok(format!("{:x}", hasher.finalize()))
}
fn runner() -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("Programs").join("Slate").join("Slate.exe"))
        .filter(|x| x.is_absolute() && x.is_file())
}
/// True when the Slate runner is installed on this computer.
pub fn installed() -> bool {
    runner().is_some()
}
impl Job {
    pub fn new(
        root: &Path,
        scene: Scene,
        style: &StylePack,
        scale: f64,
        clear: bool,
        movie: bool,
    ) -> Result<Self, String> {
        scene.validate()?;
        if let Some(problem) = style.validate().first() {
            return Err(problem.clone());
        }
        if scene.nodes.values().all(|n| clear && n.is_frame()) {
            return Err("Choose artwork to send to Slate".into());
        }
        let (w, h, _) = output::size(&scene, scale)?;
        if !(64..=3840).contains(&w) || !(64..=3840).contains(&h) {
            return Err(
                "Slate needs each side between 64 and 3840 pixels. Adjust the export scale.".into(),
            );
        }
        if movie && ((w | h) & 1) != 0 {
            return Err("Slate video needs even dimensions. Choose 2× or resize the frame.".into());
        }
        let frames = if movie {
            output::frame_count(&scene, style)
        } else {
            1
        };
        let id = format!("atomic-{}", uuid::Uuid::new_v4().simple());
        Ok(Self {
            root: std::path::absolute(root).map_err(|e| e.to_string())?,
            id,
            scene,
            style: style.clone(),
            scale,
            clear,
            movie,
            driver: Driver::Passthrough,
            clip: None,
            dims: [w, h],
            frames,
        })
    }
    pub fn with_driver(mut self, driver: Driver) -> Self {
        self.driver = driver;
        self
    }
    pub fn between(
        root: &Path,
        clip: crate::animation::Clip,
        style: &StylePack,
        scale: f64,
        clear: bool,
    ) -> Result<Self, String> {
        let mut job = Self::new(root, clip.sample(0)?, style, scale, clear, true)?;
        job.frames = clip.frames();
        job.clip = Some(clip);
        Ok(job)
    }
    fn dir(&self) -> PathBuf {
        self.root.join("Slate").join(&self.id)
    }
    fn ext(&self) -> &'static str {
        if self.movie { "mov" } else { "png" }
    }
    fn format(&self) -> &'static str {
        if self.movie { "prores4444_mov" } else { "png" }
    }
    fn original(&self) -> PathBuf {
        self.dir().join(format!("artwork.{}", self.ext()))
    }
    fn request(&self) -> Value {
        let payload = match self.driver {
            Driver::Passthrough => json!({}),
            Driver::Baku | Driver::Raea => {
                let light_deg = self
                    .scene
                    .nodes
                    .values()
                    .find_map(|n| n.light_deg)
                    .or_else(|| {
                        self.style
                            .extra
                            .get("lighting")
                            .and_then(|v| v.get("azimuthDeg"))
                            .and_then(Value::as_f64)
                    });
                let safe_margin = self
                    .style
                    .extra
                    .get("safeArea")
                    .and_then(|v| v.get("marginPx"))
                    .and_then(Value::as_f64);
                json!({
                    "activeMode": crate::system_tokens::active(&self.style),
                    "lightDeg": light_deg,
                    "safeMarginPx": safe_margin,
                })
            }
        };
        json!({"id":self.id,"sceneRevision":1,"kind":"picture_plate","driver":self.driver.as_str(),"mode":"create",
            "size":self.dims,"fps":30,"frames":self.frames,"alpha":true,"outputFormat":self.format(),
            "styleFile":"style.json","artworkFile":format!("artwork.{}",self.ext()),"payload":payload})
    }
    fn package(&self) -> Result<PathBuf, String> {
        let dir = self.dir();
        let path = dir.join("atomic.json");
        let pending = dir.parent().unwrap();
        fs::create_dir_all(pending).map_err(|e| e.to_string())?;
        if fs::symlink_metadata(pending)
            .map_err(|e| e.to_string())?
            .is_symlink()
        {
            return Err("Slate must be a local project folder".into());
        }
        fs::create_dir(&dir).map_err(|e| e.to_string())?;
        let mut data = serde_json::to_value(&self.scene).map_err(|e| e.to_string())?;
        data["slate"] = json!({"schemaVersion":1,"request":self.request()});
        let contents = serde_json::to_vec_pretty(&data).map_err(|e| e.to_string())?;
        crate::references::copy_all(&self.root, &dir, &self.scene.media_refs)?;
        crate::image_asset::copy_all(&self.root, &dir, &self.scene)?;
        self.scene.write_materials(&dir)?;
        Document::new(&dir.join("style.json"), self.style.clone())
            .save()
            .map_err(|e| e.to_string())?;
        // Keep vector and token references even when delivering moving raster artwork.
        output::file(
            &self.scene,
            &self.style,
            &dir.join("mark.svg"),
            "svg",
            1.,
            self.clear,
        )?;
        crate::article::refresh(&dir, &self.scene, &self.style)?;
        let board = dir.join(".atomic-generated").join("stylescape.svg");
        fs::copy(board, dir.join("stylescape.svg")).map_err(|e| e.to_string())?;
        if let Some(clip) = &self.clip {
            output::transition(
                clip,
                &self.style,
                &self.original(),
                "mov",
                self.scale,
                self.clear,
            )?;
        } else {
            output::file(
                &self.scene,
                &self.style,
                &self.original(),
                self.ext(),
                self.scale,
                self.clear,
            )?;
        }
        atomic_write(&path, &contents).map_err(|e| e.to_string())?;
        Ok(path)
    }
    fn verify(&self, doc: &Value, expected: &str) -> Result<PathBuf, String> {
        let slate = &doc["slate"];
        let result = &slate["result"];
        if slate["request"] != self.request()
            || result["requestId"] != self.id
            || result["sceneRevision"] != 1
        {
            return Err("Slate responded to a different version".into());
        }
        if result["status"] != "done" {
            let err = result["error"]
                .as_str()
                .unwrap_or("Unknown render error")
                .chars()
                .take(240)
                .collect::<String>();
            return Err(format!("Slate could not finish · {err}"));
        }
        let name = format!("{}-r1.{}", self.id, self.ext());
        let out = self.dir().join("renders").join(&name);
        let passthrough = self.driver == Driver::Passthrough;
        let mode_ok = if passthrough {
            result["artworkMode"] == "bit_exact"
        } else {
            matches!(
                result["artworkMode"].as_str(),
                Some("generated" | "bit_exact")
            )
        };
        let reported_sha = result["sha256"].as_str().unwrap_or("");
        let sha_matches_request = if passthrough {
            reported_sha == expected
        } else {
            reported_sha.len() == 64 && reported_sha.bytes().all(|b| b.is_ascii_hexdigit())
        };
        if result["driver"] != self.driver.as_str()
            || !mode_ok
            || result["alphaMode"] != "straight"
            || result["outputFormat"] != self.format()
            || result["outputFile"] != format!("renders/{name}")
            || result["size"] != json!(self.dims)
            || result["frames"] != self.frames
            || !sha_matches_request
        {
            return Err("Slate returned different artwork or settings".into());
        }
        let parent = fs::canonicalize(self.dir()).map_err(|e| e.to_string())?;
        let actual_sha = digest(&out)?;
        if fs::canonicalize(&out).map_err(|e| e.to_string())? != parent.join("renders").join(&name)
            || !fs::symlink_metadata(&out).is_ok_and(|m| m.is_file())
            || actual_sha != reported_sha
        {
            return Err("Slate output could not be verified".into());
        }
        Ok(out)
    }
    pub fn run(self) -> Result<(PathBuf, String), String> {
        let path = self.package()?;
        let Some(exe) = runner() else {
            return Ok((path, "Slate picture job ready for the PC".into()));
        };
        let expected = digest(&self.original())?;
        let mut command = Command::new(&exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let status = command
            .arg("--atomic-render")
            .arg(&path)
            .status()
            .map_err(|e| e.to_string())?;
        let doc: Value = serde_json::from_slice(&fs::read(&path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
        let out = self.verify(&doc, &expected)?;
        if !status.success() {
            return Err("Slate stopped before confirming the export".into());
        }
        Ok((
            out,
            format!(
                "Slate verified the original {} · {} × {} · {} frames",
                self.ext().to_uppercase(),
                self.dims[0],
                self.dims[1],
                self.frames
            ),
        ))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{pack::editorial_warm, scene::Node};
    fn job() -> Job {
        let mut s = Scene::default();
        s.add(Node::new("Circle", 1., 2.));
        let root = std::env::temp_dir().join(format!("atomic-slate-{}", uuid::Uuid::new_v4()));
        Job::new(&root, s, &editorial_warm(), 1., true, false).unwrap()
    }
    #[test]
    fn writes_isolated_request_and_verifies_actual_bytes() {
        let j = job();
        let path = j.package().unwrap();
        assert!(path.with_file_name("mark.svg").is_file());
        assert!(path.with_file_name("stylescape.svg").is_file());
        assert!(!j.root.join("atomic.json").exists());
        let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let hash = digest(&j.original()).unwrap();
        let name = format!("renders/{}-r1.png", j.id);
        let copy = j.dir().join(&name);
        fs::create_dir(copy.parent().unwrap()).unwrap();
        fs::copy(j.original(), &copy).unwrap();
        doc["slate"]["result"] = json!({"requestId":j.id,"sceneRevision":1,"status":"done","alphaMode":"straight","driver":"passthrough","artworkMode":"bit_exact","outputFile":name,"outputFormat":"png","size":j.dims,"frames":1,"sha256":hash});
        assert_eq!(j.verify(&doc, &hash).unwrap(), copy);
        for (key, val) in [
            ("outputFile", json!("../../evil.png")),
            ("frames", json!(90)),
            ("requestId", json!("other")),
            ("sceneRevision", json!(2)),
            ("sha256", json!("other")),
            ("artworkMode", json!("generated")),
        ] {
            let mut wrong = doc.clone();
            wrong["slate"]["result"][key] = val;
            assert!(j.verify(&wrong, &hash).is_err(), "{key}");
        }
        fs::write(copy, b"changed after response").unwrap();
        assert!(j.verify(&doc, &hash).is_err());
        fs::remove_dir_all(&j.root).unwrap();
    }
    #[test]
    fn baku_and_raea_driver_requests_and_generated_verification() {
        for drv in [Driver::Baku, Driver::Raea] {
            let j = job().with_driver(drv);
            let req = j.request();
            assert_eq!(req["driver"], drv.as_str());
            assert!(req["payload"]["activeMode"].is_string());
            let path = j.package().unwrap();
            let input_hash = digest(&j.original()).unwrap();
            let out_name = format!("{}-r1.png", j.id);
            let out_file = j.dir().join("renders").join(&out_name);
            fs::create_dir_all(out_file.parent().unwrap()).unwrap();
            fs::write(&out_file, b"generated-gpu-png-bytes").unwrap();
            let gen_hash = digest(&out_file).unwrap();
            let mut doc: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            doc["slate"]["result"] = json!({
                "requestId": j.id,
                "sceneRevision": 1,
                "status": "done",
                "driver": drv.as_str(),
                "artworkMode": "generated",
                "alphaMode": "straight",
                "outputFormat": "png",
                "outputFile": format!("renders/{out_name}"),
                "size": j.dims,
                "frames": 1,
                "sha256": gen_hash,
            });
            assert_eq!(j.verify(&doc, &input_hash).unwrap(), out_file);
            // Tampering with generated file after response must fail verification.
            fs::write(&out_file, b"tampered").unwrap();
            assert!(j.verify(&doc, &input_hash).is_err());
            fs::remove_dir_all(&j.root).unwrap();
        }
    }
    #[test]
    #[ignore = "requires local Slate and GPU"]
    fn installed_picture_roundtrip() {
        assert!(runner().is_some());
        let s = crate::identity::observation_board();
        let p = crate::identity::observation_palette();
        let id = s
            .order
            .iter()
            .copied()
            .find(|&i| s.nodes[i].label() == "Rise")
            .unwrap();
        let mut art = s.subset(&[id]);
        for n in art.nodes.values_mut() {
            n.shimmer = n.shaded()
        }
        let root = std::env::temp_dir().join(format!("atomic-slate-{}", uuid::Uuid::new_v4()));
        for motion in [false, true] {
            let job = Job::new(&root, art.clone(), &p, 1., true, motion).unwrap();
            let (file, msg) = job.run().unwrap();
            assert!(file.is_file());
            println!("{msg}");
            assert!(msg.contains("verified"));
        }
        fs::remove_dir_all(root).unwrap()
    }
}
