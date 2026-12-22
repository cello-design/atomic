//! Validated custom WGSL materials for Atomic.
//!
//! A [`Material`] wraps a validated user WGSL snippet together with its SHA-256 digest,
//! assembled Rune fragment [`ShaderSpec`], and assembled offscreen compute shader source.
//! Every construction path — direct creation, bounded file load, and `serde` deserialization —
//! runs [`crate::shader_guard::validate`] followed by full Naga parse and validation of both
//! assembled host shaders.

use std::collections::VecDeque;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use naga::front::wgsl;
use naga::valid::{Capabilities, ValidationFlags, Validator};
use rune::ShaderSpec;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

const MATERIAL_CALL: &str = "material(uv.object_uv,field,pigment,phase)";
const CACHE_CAPACITY: usize = 16;

/// Validated, cheaply cloneable custom WGSL material.
#[derive(Clone, Debug)]
pub(crate) struct Material(Arc<Inner>);

#[derive(Debug)]
struct Inner {
    source: String,
    digest: String,
    spec: ShaderSpec,
    compute: String,
    moves: bool,
}

impl PartialEq for Material {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || (self.0.digest == other.0.digest && self.0.source == other.0.source)
    }
}

impl Eq for Material {}

impl Serialize for Material {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(self.source())
    }
}

impl<'de> Deserialize<'de> for Material {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        struct MaterialVisitor;

        impl serde::de::Visitor<'_> for MaterialVisitor {
            type Value = Material;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a WGSL material source string")
            }

            fn visit_str<E>(self, value: &str) -> Result<Self::Value, E>
            where
                E: serde::de::Error,
            {
                Material::new(value).map_err(E::custom)
            }
        }

        deserializer.deserialize_str(MaterialVisitor)
    }
}

struct MaterialCache {
    entries: VecDeque<Arc<Inner>>,
}

impl MaterialCache {
    fn new() -> Self {
        Self {
            entries: VecDeque::with_capacity(CACHE_CAPACITY),
        }
    }

    fn get(&mut self, source: &str) -> Option<Arc<Inner>> {
        let idx = self
            .entries
            .iter()
            .position(|entry| entry.source == source)?;
        let hit = self.entries.remove(idx)?;
        self.entries.push_front(Arc::clone(&hit));
        Some(hit)
    }

    fn insert(&mut self, inner: Arc<Inner>) -> Arc<Inner> {
        if let Some(existing) = self.get(&inner.source) {
            return existing;
        }
        self.entries.push_front(Arc::clone(&inner));
        if self.entries.len() > CACHE_CAPACITY {
            self.entries.truncate(CACHE_CAPACITY);
        }
        inner
    }
}

fn cache() -> &'static Mutex<MaterialCache> {
    static CACHE: OnceLock<Mutex<MaterialCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(MaterialCache::new()))
}

impl Material {
    /// Validates `text` and assembles both Rune fragment and compute export shaders.
    ///
    /// Successful results are cached across threads (bounded to the 16 most-recent sources)
    /// without holding the cache lock during parsing or validation.
    pub(crate) fn new(text: &str) -> Result<Self, String> {
        if text.len() <= crate::shader_guard::MAX_SOURCE_BYTES {
            let hit = {
                let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
                guard.get(text)
            };
            if let Some(inner) = hit {
                return Ok(Self(inner));
            }
        }

        let inner = Arc::new(compile_and_validate(text)?);
        let stored = {
            let mut guard = cache().lock().unwrap_or_else(|e| e.into_inner());
            guard.insert(inner)
        };
        Ok(Self(stored))
    }

    /// Reads a UTF-8 WGSL material file with a strict byte bound (`MAX_SOURCE_BYTES + 1`)
    /// and validates it via [`Self::new`].
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        let cap = crate::shader_guard::MAX_SOURCE_BYTES;
        let file = File::open(path)
            .map_err(|e| format!("failed to open material {}: {e}", path.display()))?;
        let mut buf = Vec::new();
        file.take((cap as u64).saturating_add(1))
            .read_to_end(&mut buf)
            .map_err(|e| format!("failed to read material {}: {e}", path.display()))?;
        if buf.len() > cap {
            return Err(format!(
                "material {} exceeds {cap} byte limit",
                path.display()
            ));
        }
        let text = String::from_utf8(buf)
            .map_err(|e| format!("material {} is not valid UTF-8: {e}", path.display()))?;
        Self::new(&text)
    }

    /// Returns the original validated WGSL snippet source.
    pub(crate) fn source(&self) -> &str {
        &self.0.source
    }

    /// Returns the lowercase hexadecimal SHA-256 digest of [`Self::source`].
    pub(crate) fn digest(&self) -> &str {
        &self.0.digest
    }

    /// Returns a cheaply cloned Rune fragment [`ShaderSpec`] for this material.
    pub(crate) fn spec(&self) -> ShaderSpec {
        self.0.spec.clone()
    }

    /// Whether the shader reads its `time` input. One that doesn't is the same at every moment.
    pub(crate) fn moves(&self) -> bool {
        self.0.moves
    }

    /// Returns the assembled offscreen compute shader WGSL source.
    pub(crate) fn compute(&self) -> &str {
        &self.0.compute
    }

    /// Safely writes this material's WGSL source to `root/shaders/<digest>.wgsl`.
    ///
    /// Rejects symlinks, redirected subfolders, and non-regular files, never clobbers
    /// existing files, and verifies existing file content byte-for-byte on collision.
    pub(crate) fn write_to(&self, root: &Path) -> Result<(), String> {
        let digest = self.digest();
        if !is_valid_digest(digest) {
            return Err("material digest is invalid".to_string());
        }

        let root_meta = fs::symlink_metadata(root)
            .map_err(|e| format!("failed to inspect material root {}: {e}", root.display()))?;
        if is_reparse_or_symlink(&root_meta) || !root_meta.is_dir() {
            return Err(format!(
                "material root {} must be a real directory",
                root.display()
            ));
        }
        let canon_root = fs::canonicalize(root)
            .map_err(|e| format!("failed to resolve material root {}: {e}", root.display()))?;

        let shaders_dir = root.join("shaders");
        ensure_real_shaders_dir(&shaders_dir, &canon_root)?;
        let canon_shaders = fs::canonicalize(&shaders_dir).map_err(|e| {
            format!(
                "failed to resolve shaders directory {}: {e}",
                shaders_dir.display()
            )
        })?;
        if canon_shaders != canon_root.join("shaders") {
            return Err(format!(
                "shaders directory {} resolves outside material root",
                shaders_dir.display()
            ));
        }

        let file_name = format!("{digest}.wgsl");
        let target = shaders_dir.join(&file_name);
        let expected = self.source().as_bytes();

        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
        {
            Ok(mut file) => {
                if let Err(err) = file.write_all(expected) {
                    drop(file);
                    let _ = fs::remove_file(&target);
                    return Err(format!(
                        "failed to write material sidecar {}: {err}",
                        target.display()
                    ));
                }
                Ok(())
            }
            // CREATE_NEW on a directory returns AccessDenied on Windows.
            // Inspect an existing target without ever opening it for writing.
            Err(err)
                if err.kind() == ErrorKind::AlreadyExists
                    || (err.kind() == ErrorKind::PermissionDenied
                        && fs::symlink_metadata(&target).is_ok()) =>
            {
                verify_existing_sidecar(&target, &canon_shaders, &file_name, expected)
            }
            Err(err) => Err(format!(
                "failed to create material sidecar {}: {err}",
                target.display()
            )),
        }
    }
}

/// Curated pure-WGSL starter templates for the in-app Shader Studio editor.
/// Every template satisfies `shader_guard::validate` and compiles on both live canvas & export.
pub(crate) const STARTER_TEMPLATES: [(&str, &str); 4] = [
    (
        "Bayer Dither",
        "fn bayer4(c: vec2<f32>) -> f32 {\n    let x = u32(floor(c.x - floor(c.x * 0.25) * 4.0)) & 3u;\n    let y = u32(floor(c.y - floor(c.y * 0.25) * 4.0)) & 3u;\n    let b0 = (((x & 1u) ^ (y & 1u)) << 1u) | (y & 1u);\n    let b1 = ((((x >> 1u) & 1u) ^ ((y >> 1u) & 1u)) << 1u) | ((y >> 1u) & 1u);\n    return (f32((b0 << 2u) | b1) + 0.5) / 16.0;\n}\nfn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {\n    let cell = floor(uv * 64.0);\n    let tone = clamp(0.2 + 0.65 * uv.y + 0.25 * (normal.x - 0.5) + 0.08 * sin(time), 0.0, 1.0);\n    let m = step(bayer4(cell), tone);\n    return mix(color * 0.22, min(vec3<f32>(1.0), color * 1.25 + vec3<f32>(0.12)), m);\n}\n",
    ),
    (
        "Halftone Dots",
        "fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {\n    let c = 0.7071;\n    let rot = vec2<f32>(uv.x * c - uv.y * c, uv.x * c + uv.y * c) * 28.0;\n    let d = length(fract(rot) - vec2<f32>(0.5));\n    let shade = clamp(0.15 + 0.7 * (1.0 - uv.y) + 0.2 * (normal.z - 0.5) + 0.05 * sin(time), 0.0, 1.0);\n    let dot_mask = 1.0 - smoothstep(shade * 0.52 - 0.06, shade * 0.52 + 0.06, d);\n    return mix(vec3<f32>(0.97, 0.96, 0.94), color, dot_mask);\n}\n",
    ),
    (
        "Chromatic Prism",
        "fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {\n    let ang = uv.x * 5.0 + uv.y * 2.5 + time;\n    let prism = vec3<f32>(0.5 + 0.5 * sin(ang), 0.5 + 0.5 * sin(ang + 2.094), 0.5 + 0.5 * sin(ang + 4.188));\n    let rim = pow(clamp(1.0 - normal.z, 0.0, 1.0), 2.0);\n    return clamp(mix(color, prism, 0.35 + 0.45 * rim), vec3<f32>(0.0), vec3<f32>(1.0));\n}\n",
    ),
    (
        "Wave Stripes",
        "fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {\n    let w = sin(uv.y * 42.0 + sin(uv.x * 9.0 + time) * 2.4 + (normal.x - 0.5) * 4.0);\n    let band = smoothstep(-0.15, 0.15, w);\n    return mix(color * 0.35, min(vec3<f32>(1.0), color * 1.15 + vec3<f32>(0.18)), band);\n}\n",
    ),
];

fn sanitize_preset_slug(name: &str) -> Result<String, String> {
    let mut slug = String::new();
    let mut last_dash = true;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            last_dash = false;
        } else if matches!(ch, '-' | '_' | ' ') && !last_dash {
            slug.push('-');
            last_dash = true;
        }
        if slug.len() >= 48 {
            break;
        }
    }
    let trimmed = slug.trim_matches('-').to_owned();
    if trimmed.is_empty() || is_valid_digest(&trimmed) {
        return Err("Enter a short shader preset name (letters or numbers)".into());
    }
    Ok(trimmed)
}

/// Validates `source` and writes a named custom shader preset into `<root>/shaders/<slug>.wgsl`.
pub(crate) fn save_preset(root: &Path, name: &str, source: &str) -> Result<(String, std::path::PathBuf), String> {
    let mat = Material::new(source)?;
    let slug = sanitize_preset_slug(name)?;
    let root_meta = fs::symlink_metadata(root)
        .map_err(|e| format!("failed to inspect shader root {}: {e}", root.display()))?;
    if is_reparse_or_symlink(&root_meta) || !root_meta.is_dir() {
        return Err("Project folder must be a real directory".into());
    }
    let canon_root = fs::canonicalize(root)
        .map_err(|e| format!("failed to resolve shader root {}: {e}", root.display()))?;
    let shaders_dir = root.join("shaders");
    ensure_real_shaders_dir(&shaders_dir, &canon_root)?;
    let target = shaders_dir.join(format!("{slug}.wgsl"));
    if let Ok(meta) = fs::symlink_metadata(&target)
        && (is_reparse_or_symlink(&meta) || !meta.is_file())
    {
        return Err("Target shader preset path is not a regular file".into());
    }
    crate::pack::atomic_write(&target, mat.source().as_bytes())
        .map_err(|e| format!("failed to save shader preset: {e}"))?;
    Ok((slug, target))
}

/// Lists named custom `.wgsl` shader presets stored in `<root>/shaders/` (excluding 64-hex cache files).
pub(crate) fn list_presets(root: &Path) -> Vec<(String, std::path::PathBuf)> {
    let dir = root.join("shaders");
    let Ok(rd) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|e| e.to_str()) != Some("wgsl") {
            continue;
        }
        let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if is_valid_digest(stem) {
            continue;
        }
        out.push((stem.to_owned(), p));
    }
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out.truncate(24);
    out
}

fn compile_and_validate(text: &str) -> Result<Inner, String> {
    crate::shader_guard::validate(text)?;

    let rune_body = crate::finish::compose(text, MATERIAL_CALL, crate::finish::RUNE);
    let compute = crate::finish::compose(text, MATERIAL_CALL, crate::gpu::COMPUTE);

    let rune_full = format!("{}\n{rune_body}", rune::ELEMENT_SHADER_PRELUDE_WGSL);
    let moves = validate_assembled("rune fragment", &rune_full)?;
    validate_assembled("compute export", &compute)?;

    Ok(Inner {
        source: text.to_owned(),
        digest: sha256_hex(text.as_bytes()),
        spec: ShaderSpec::new(rune_body),
        compute,
        moves,
    })
}

/// Validates one host shader. Returns whether its `material` function uses its fourth input, time.
fn validate_assembled(target: &str, code: &str) -> Result<bool, String> {
    let module =
        wgsl::parse_str(code).map_err(|err| format_assembled_parse_error(target, code, &err))?;
    let mut validator = Validator::new(ValidationFlags::all(), Capabilities::empty());
    let info = validator
        .validate(&module)
        .map_err(|err| format_assembled_validation_error(target, code, &err))?;
    Ok(module
        .functions
        .iter()
        .find(|(_, f)| f.name.as_deref() == Some("material"))
        .is_none_or(|(handle, f)| {
            f.expressions.iter().any(|(arg, e)| {
                matches!(e, naga::Expression::FunctionArgument(3)) && info[handle][arg].ref_count > 0
            })
        }))
}

fn format_assembled_parse_error(target: &str, code: &str, err: &wgsl::ParseError) -> String {
    let msg = err.message();
    let lower = msg.to_ascii_lowercase();
    let kind = if lower.contains("redefinition")
        || lower.contains("duplicate")
        || lower.contains("already defined")
    {
        "host symbol collision"
    } else {
        "assembled shader parse error"
    };
    if let Some(loc) = err.location(code) {
        format!(
            "{target}: {kind} at line {}:{}: {msg}",
            loc.line_number, loc.line_position
        )
    } else {
        format!("{target}: {kind}: {msg}")
    }
}

fn format_assembled_validation_error(
    target: &str,
    code: &str,
    err: &naga::WithSpan<naga::valid::ValidationError>,
) -> String {
    if let Some(loc) = err.location(code) {
        format!(
            "{target}: assembled shader validation error at line {}:{}: {err}",
            loc.line_number, loc.line_position
        )
    } else {
        format!("{target}: assembled shader validation error: {err}")
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

fn is_valid_digest(digest: &str) -> bool {
    digest.len() == 64
        && digest
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_reparse_or_symlink(meta: &fs::Metadata) -> bool {
    if meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        if (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return true;
        }
    }
    false
}

fn ensure_real_shaders_dir(shaders_dir: &Path, canon_root: &Path) -> Result<(), String> {
    match fs::symlink_metadata(shaders_dir) {
        Ok(meta) => {
            if is_reparse_or_symlink(&meta) {
                return Err(format!(
                    "refusing to use symlinked shaders directory {}",
                    shaders_dir.display()
                ));
            }
            if !meta.is_dir() {
                return Err(format!(
                    "shaders path {} is not a directory",
                    shaders_dir.display()
                ));
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => match fs::create_dir(shaders_dir) {
            Ok(()) => {}
            Err(create_err) if create_err.kind() == ErrorKind::AlreadyExists => {
                let meta = fs::symlink_metadata(shaders_dir).map_err(|e| {
                    format!(
                        "failed to inspect shaders directory {}: {e}",
                        shaders_dir.display()
                    )
                })?;
                if is_reparse_or_symlink(&meta) || !meta.is_dir() {
                    return Err(format!(
                        "shaders path {} must be a real directory",
                        shaders_dir.display()
                    ));
                }
            }
            Err(create_err) => {
                return Err(format!(
                    "failed to create shaders directory {}: {create_err}",
                    shaders_dir.display()
                ));
            }
        },
        Err(err) => {
            return Err(format!(
                "failed to inspect shaders directory {}: {err}",
                shaders_dir.display()
            ));
        }
    }

    let canon_shaders = fs::canonicalize(shaders_dir).map_err(|e| {
        format!(
            "failed to resolve shaders directory {}: {e}",
            shaders_dir.display()
        )
    })?;
    if canon_shaders != canon_root.join("shaders") {
        return Err(format!(
            "shaders directory {} resolves outside material root",
            shaders_dir.display()
        ));
    }
    Ok(())
}

fn verify_existing_sidecar(
    target: &Path,
    canon_shaders: &Path,
    file_name: &str,
    expected: &[u8],
) -> Result<(), String> {
    let meta = fs::symlink_metadata(target).map_err(|e| {
        format!(
            "failed to inspect existing material sidecar {}: {e}",
            target.display()
        )
    })?;
    if is_reparse_or_symlink(&meta) {
        return Err(format!(
            "refusing to use symlinked material sidecar {}",
            target.display()
        ));
    }
    if !meta.is_file() {
        return Err(format!(
            "existing material sidecar {} is not a regular file",
            target.display()
        ));
    }
    let canon_target = fs::canonicalize(target).map_err(|e| {
        format!(
            "failed to resolve existing material sidecar {}: {e}",
            target.display()
        )
    })?;
    if canon_target != canon_shaders.join(file_name) {
        return Err(format!(
            "material sidecar {} resolves outside shaders directory",
            target.display()
        ));
    }
    if meta.len() != expected.len() as u64 {
        return Err(format!(
            "existing material sidecar {} has unexpected size ({} bytes, expected {})",
            target.display(),
            meta.len(),
            expected.len()
        ));
    }

    let file = File::open(target).map_err(|e| {
        format!(
            "failed to open existing material sidecar {}: {e}",
            target.display()
        )
    })?;
    let opened_meta = file.metadata().map_err(|e| {
        format!(
            "failed to inspect opened material sidecar {}: {e}",
            target.display()
        )
    })?;
    if !opened_meta.is_file() {
        return Err(format!(
            "existing material sidecar {} is not a regular file",
            target.display()
        ));
    }

    let mut actual = Vec::with_capacity(expected.len());
    file.take((expected.len() as u64).saturating_add(1))
        .read_to_end(&mut actual)
        .map_err(|e| {
            format!(
                "failed to read existing material sidecar {}: {e}",
                target.display()
            )
        })?;
    if actual != expected {
        return Err(format!(
            "existing material sidecar {} does not match expected WGSL source",
            target.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    const VALID_SIMPLE: &str = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    let pulse = 0.5 + 0.5 * sin(time + uv.x * 6.2831853);
    let ndl = max(dot(normalize(normal), vec3<f32>(0.0, 0.0, 1.0)), 0.0);
    return clamp(color * (0.35 + 0.65 * ndl) * (0.8 + 0.2 * pulse), vec3<f32>(0.0), vec3<f32>(1.0));
}
"#;

    fn numbered_snippet(n: usize) -> String {
        format!(
            "fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {{\n\
             let k = f32({n}u) * 0.01;\n\
             return clamp(color + normal * k + vec3<f32>(uv, time) * 0.0, vec3<f32>(0.0), vec3<f32>(1.0));\n\
             }}\n"
        )
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(label: &str) -> Self {
            static SEQ: AtomicU64 = AtomicU64::new(0);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "atomic-material-test-{}-{}-{id}",
                label,
                std::process::id()
            ));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn valid_import_via_new_and_open() {
        let mat = Material::new(VALID_SIMPLE).expect("valid material should compile");
        assert_eq!(mat.source(), VALID_SIMPLE);
        assert_eq!(mat.digest(), sha256_hex(VALID_SIMPLE.as_bytes()));
        assert_eq!(mat.digest().len(), 64);
        assert!(is_valid_digest(mat.digest()));

        let spec = mat.spec();
        assert!(spec.source().contains(MATERIAL_CALL));
        assert!(
            !spec.source().contains(rune::ELEMENT_SHADER_PRELUDE_WGSL),
            "stored ShaderSpec must contain body only without prelude"
        );
        assert!(mat.compute().contains("fn surface"));
        assert!(mat.compute().contains(MATERIAL_CALL));

        let cloned = mat.clone();
        assert_eq!(mat, cloned);
        assert!(Arc::ptr_eq(&mat.0, &cloned.0));

        let dir = TempDir::new("open");
        let file_path = dir.path().join("valid.wgsl");
        fs::write(&file_path, VALID_SIMPLE).expect("write valid wgsl");
        let opened = Material::open(&file_path).expect("open valid material");
        assert_eq!(opened, mat);

        let oversized_path = dir.path().join("too_big.wgsl");
        let oversized = " ".repeat(crate::shader_guard::MAX_SOURCE_BYTES + 16);
        fs::write(&oversized_path, oversized).expect("write oversized file");
        let err = Material::open(&oversized_path).unwrap_err();
        assert!(err.contains("byte limit"), "{err}");

        let bad_utf8_path = dir.path().join("bad_utf8.wgsl");
        fs::write(&bad_utf8_path, [0xff, 0xfe, 0xfd]).expect("write invalid utf-8");
        let err = Material::open(&bad_utf8_path).unwrap_err();
        assert!(err.contains("UTF-8"), "{err}");
    }

    #[test]
    fn serde_roundtrip_and_validation() {
        let mat = Material::new(VALID_SIMPLE).expect("valid material");
        let encoded = serde_json::to_string(&mat).expect("serialize material");
        assert_eq!(
            encoded,
            serde_json::to_string(VALID_SIMPLE).expect("serialize raw string")
        );

        let decoded: Material = serde_json::from_str(&encoded).expect("deserialize material");
        assert_eq!(decoded, mat);

        let bad_loop = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    loop { break; }
    return color + normal * 0.0 + vec3<f32>(uv, time) * 0.0;
}
"#;
        let bad_json = serde_json::to_string(bad_loop).expect("encode bad wgsl");
        assert!(serde_json::from_str::<Material>(&bad_json).is_err());
        assert!(serde_json::from_str::<Material>("42").is_err());
        assert!(serde_json::from_str::<Material>("{}").is_err());
    }

    #[test]
    fn rejects_parse_signature_loop_and_host_collisions() {
        let parse_err = Material::new("fn material(uv: vec2<f32>) -> {").unwrap_err();
        assert!(parse_err.contains("parse error"), "{parse_err}");

        let bad_sig = r#"
fn material(uv: vec2<f32>, color: vec3<f32>) -> vec3<f32> {
    return color + vec3<f32>(uv, 0.0);
}
"#;
        let sig_err = Material::new(bad_sig).unwrap_err();
        assert!(sig_err.contains("4 parameters"), "{sig_err}");

        let loop_src = r#"
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    var acc = color;
    for (var i: u32 = 0u; i < 4u; i = i + 1u) {
        acc = acc + normal * 0.01;
    }
    return acc + vec3<f32>(uv, time) * 0.0;
}
"#;
        let loop_err = Material::new(loop_src).unwrap_err();
        assert!(loop_err.contains("loops are not allowed"), "{loop_err}");

        // Valid standalone snippet, but collides with host helper `atomic_stop` in RUNE/COMPUTE.
        let rune_collision = r#"
fn atomic_stop(index: u32) -> vec3<f32> {
    return vec3<f32>(f32(index));
}
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    return color + atomic_stop(0u) * 0.0 + normal * 0.0 + vec3<f32>(uv, time) * 0.0;
}
"#;
        assert!(crate::shader_guard::validate(rune_collision).is_ok());
        let err = Material::new(rune_collision).unwrap_err();
        assert!(err.contains("rune fragment"), "{err}");

        // Valid standalone snippet and valid in RUNE, but collides with `struct Env` in COMPUTE.
        let compute_collision = r#"
struct Env {
    gain: f32,
}
fn material(uv: vec2<f32>, normal: vec3<f32>, color: vec3<f32>, time: f32) -> vec3<f32> {
    let e = Env(1.0);
    return color * e.gain + normal * 0.0 + vec3<f32>(uv, time) * 0.0;
}
"#;
        assert!(crate::shader_guard::validate(compute_collision).is_ok());
        let err = Material::new(compute_collision).unwrap_err();
        assert!(err.contains("compute export"), "{err}");
    }

    #[test]
    fn cache_reuses_arc_promotes_lru_and_evicts_past_16() {
        // Deterministic test of bounded 16-entry LRU behavior.
        let mut local = MaterialCache::new();
        let items: Vec<(String, Arc<Inner>)> = (0..=CACHE_CAPACITY)
            .map(|i| {
                let src = numbered_snippet(10_000 + i);
                let inner = Arc::new(compile_and_validate(&src).expect("compile snippet"));
                (src, inner)
            })
            .collect();

        for (_, inner) in &items[..CACHE_CAPACITY] {
            local.insert(Arc::clone(inner));
        }
        assert_eq!(local.entries.len(), CACHE_CAPACITY);

        // Promote entry 0 to most-recent; entry 1 becomes least-recent.
        let hit0 = local.get(&items[0].0).expect("entry 0 should be cached");
        assert!(Arc::ptr_eq(&hit0, &items[0].1));

        // Inserting the 17th distinct item evicts entry 1 while keeping entry 0.
        local.insert(Arc::clone(&items[CACHE_CAPACITY].1));
        assert_eq!(local.entries.len(), CACHE_CAPACITY);
        assert!(local.get(&items[1].0).is_none());
        assert!(local.get(&items[0].0).is_some());
        assert!(local.get(&items[CACHE_CAPACITY].0).is_some());

        // End-to-end global cache hit + multi-threaded safety.
        let shared = numbered_snippet(20_000);
        let first = Material::new(&shared).expect("first compile");
        let second = Material::new(&shared).expect("cached hit");
        assert!(Arc::ptr_eq(&first.0, &second.0));

        let handles: Vec<_> = (0..4)
            .map(|t| {
                let s = shared.clone();
                std::thread::spawn(move || {
                    let a = Material::new(&s).expect("thread hit");
                    let b = Material::new(&numbered_snippet(20_100 + t)).expect("thread compile");
                    (a, b)
                })
            })
            .collect();
        for h in handles {
            let (a, b) = h.join().expect("thread join");
            assert_eq!(a, first);
            assert_ne!(b, first);
        }
    }

    #[test]
    fn write_to_is_no_clobber_verifies_existing_and_rejects_bad_paths() {
        let mat = Material::new(VALID_SIMPLE).expect("valid material");
        let root = TempDir::new("sidecar");

        mat.write_to(root.path()).expect("initial sidecar write");
        let sidecar = root
            .path()
            .join("shaders")
            .join(format!("{}.wgsl", mat.digest()));
        assert_eq!(
            fs::read_to_string(&sidecar).expect("read sidecar"),
            mat.source()
        );

        // Second write with identical content succeeds.
        mat.write_to(root.path())
            .expect("idempotent sidecar verification");

        // Tampered file must be rejected without clobbering.
        let tampered = "/* tampered */";
        fs::write(&sidecar, tampered).expect("tamper sidecar");
        let err = mat.write_to(root.path()).unwrap_err();
        assert!(
            err.contains("unexpected size") || err.contains("does not match"),
            "{err}"
        );
        assert_eq!(
            fs::read_to_string(&sidecar).expect("tampered content preserved"),
            tampered
        );

        // Same-length tampered content must also be rejected without clobbering.
        let same_len_tampered = "x".repeat(mat.source().len());
        fs::write(&sidecar, &same_len_tampered).expect("tamper same-length sidecar");
        let err = mat.write_to(root.path()).unwrap_err();
        assert!(err.contains("does not match"), "{err}");
        assert_eq!(
            fs::read_to_string(&sidecar).expect("same-length tampered content preserved"),
            same_len_tampered
        );

        // Directory at the sidecar file path must be rejected.
        fs::remove_file(&sidecar).expect("remove sidecar");
        fs::create_dir(&sidecar).expect("create dir at sidecar path");
        let err = mat.write_to(root.path()).unwrap_err();
        assert!(err.contains("not a regular file"), "{err}");

        // Non-directory at `root/shaders` must be rejected.
        let bad_sub = TempDir::new("bad-subfolder");
        fs::write(bad_sub.path().join("shaders"), "not a dir").expect("write shaders file");
        let err = mat.write_to(bad_sub.path()).unwrap_err();
        assert!(err.contains("not a directory"), "{err}");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            // Symlinked `shaders` directory must be rejected.
            let outside = TempDir::new("outside");
            let linked_root = TempDir::new("symlink-shaders");
            symlink(outside.path(), linked_root.path().join("shaders"))
                .expect("symlink shaders dir");
            let err = mat.write_to(linked_root.path()).unwrap_err();
            assert!(err.contains("symlink"), "{err}");

            // Symlinked sidecar file must be rejected.
            let linked_file_root = TempDir::new("symlink-file");
            fs::create_dir(linked_file_root.path().join("shaders")).expect("create shaders dir");
            let decoy = outside.path().join("decoy.wgsl");
            fs::write(&decoy, mat.source()).expect("write decoy");
            symlink(
                &decoy,
                linked_file_root
                    .path()
                    .join("shaders")
                    .join(format!("{}.wgsl", mat.digest())),
            )
            .expect("symlink sidecar file");
            let err = mat.write_to(linked_file_root.path()).unwrap_err();
            assert!(err.contains("symlink"), "{err}");

            // Symlinked root itself must be rejected.
            let root_link_parent = TempDir::new("symlink-root");
            let root_link = root_link_parent.path().join("root-link");
            symlink(outside.path(), &root_link).expect("symlink root");
            let err = mat.write_to(&root_link).unwrap_err();
            assert!(err.contains("real directory"), "{err}");
        }
    }

    #[test]
    fn starter_templates_and_project_presets_validate() {
        let dir = TempDir::new("shader-presets");
        for (name, src) in STARTER_TEMPLATES {
            let mat = Material::new(src)
                .unwrap_or_else(|e| panic!("Starter template '{name}' failed validation: {e}"));
            let (slug, path) = save_preset(dir.path(), name, mat.source())
                .unwrap_or_else(|e| panic!("save_preset '{name}' failed: {e}"));
            assert!(path.is_file(), "expected preset file for {slug}");
        }
        let listed = list_presets(dir.path());
        assert_eq!(listed.len(), STARTER_TEMPLATES.len());
        assert!(save_preset(dir.path(), "   ", STARTER_TEMPLATES[0].1).is_err());
    }
}
