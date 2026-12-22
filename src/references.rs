//! Local study images. Each source stays at its original resolution and has a portable,
//! content-addressed filename. Project data can neither request a download nor name a path.
use crate::pack::atomic_write;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Cursor,
    path::{Path, PathBuf},
};

pub const LIMIT: usize = 64;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Reference {
    pub file: String,
    pub title: String,
    #[serde(default)]
    pub credit: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub note: String,
    /// Optional Source Map creator attribution.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub creator: String,
    /// Media kind (`image | ui-screen | flow | brand | artwork | reference`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub media_kind: String,
    /// RFC-3339 UTC ISO-8601 timestamp when sourced locally.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fetched_at: String,
    /// Curation / board filter tags (Wave 10B).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Project or ticket reference (`projectRef`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub project_ref: String,
    /// Rights / use basis (`design-reference | public-domain | cc-licensed | editorial-reference | transformative-sample | own-footage`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub use_basis: String,
    /// Explicit license label (e.g. `CC-BY-4.0`, `CC0`, `Public Domain`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub license: String,
    /// Source adapter (`local | taste-bank | tabor-feeder | inspicado | mobbin | arena | wikimedia | url`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub adapter: String,
    /// Optional Tabor Mobile Capture Feeder inbox item ID for idempotent dedupe/ack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tabor_inbox_id: Option<String>,
}
fn ordinary(path: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return false;
    };
    if meta.is_symlink() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    true
}
pub fn validate(photos: &[Reference]) -> Result<(), String> {
    if photos.len() > LIMIT {
        return Err(format!("This board can hold up to {LIMIT} images"));
    }
    for photo in photos {
        let Some((stem, ext)) = photo.file.split_once('.') else {
            return Err("Invalid reference file".into());
        };
        if stem.len() != 64
            || !stem
                .bytes()
                .all(|x| x.is_ascii_hexdigit() && !x.is_ascii_uppercase())
            || !matches!(ext, "png" | "jpg" | "webp")
            || photo.title.len() > 360
            || photo.note.len() > 1024
            || photo.credit.len() > 512
            || photo.source.len() > 2048
            || (!photo.source.is_empty() && !photo.source.starts_with("https://"))
        {
            return Err("Invalid image reference".into());
        }
    }
    Ok(())
}
pub(crate) fn bytes(path: &Path) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| "Original image unavailable")?;
    if !ordinary(path) || !meta.is_file() || meta.len() > MAX_BYTES {
        return Err("Choose a PNG, JPEG or WebP up to 32 MB".into());
    }
    fs::read(path).map_err(|e| e.to_string())
}
pub(crate) fn identify(data: &[u8]) -> Result<String, String> {
    let suffix = match image::guess_format(data) {
        Ok(image::ImageFormat::Png) => "png",
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::WebP) => "webp",
        _ => return Err("Expected a PNG, JPEG or WebP image".into()),
    };
    Ok(format!("{:x}.{suffix}", Sha256::digest(data)))
}
pub(crate) fn decode(data: &[u8]) -> Result<image::DynamicImage, String> {
    let reader = || {
        image::ImageReader::new(Cursor::new(data))
            .with_guessed_format()
            .map_err(|e| e.to_string())
    };
    let (w, h) = reader()?.into_dimensions().map_err(|e| e.to_string())?;
    if w == 0 || h == 0 || w > 16384 || h > 16384 || u64::from(w) * u64::from(h) > 40_000_000 {
        return Err("Choose an image up to 40 megapixels".into());
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    let mut r = reader()?;
    r.limits(limits);
    r.decode().map_err(|e| e.to_string())
}
pub fn resolve(root: &Path, photo: &Reference) -> Result<PathBuf, String> {
    validate(std::slice::from_ref(photo))?;
    let dir = root.join("references");
    let path = dir.join(&photo.file);
    if !ordinary(&dir) || !ordinary(&path) {
        return Err("Reference missing".into());
    }
    Ok(path)
}
pub(crate) fn read(root: &Path, photo: &Reference) -> Result<Vec<u8>, String> {
    let data = bytes(&resolve(root, photo)?)?;
    if identify(&data)? != photo.file {
        return Err("The reference file changed".into());
    }
    Ok(data)
}
pub(crate) fn accept(root: &Path, photo: &Reference, data: &[u8]) -> Result<(), String> {
    validate(std::slice::from_ref(photo))?;
    if data.len() > MAX_BYTES as usize || identify(data)? != photo.file {
        return Err("Reference bytes do not match the board".into());
    }
    decode(data)?;
    store(root, &photo.file, data)
}
fn store(root: &Path, name: &str, data: &[u8]) -> Result<(), String> {
    let dir = root.join("references");
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    if !ordinary(&dir) {
        return Err("Use a local references folder".into());
    }
    let dest = dir.join(name);
    if dest.exists() {
        if bytes(&dest)? == data {
            return Ok(());
        }
        return Err("Reference filename conflict".into());
    }
    atomic_write(&dest, data).map_err(|e| e.to_string())
}
pub fn pin(root: &Path, source: &Path) -> Result<Reference, String> {
    let data = bytes(source)?;
    let file = identify(&data)?;
    decode(&data)?;
    store(root, &file, &data)?;
    Ok(Reference {
        file,
        title: source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .take(88)
            .collect(),
        credit: String::new(),
        source: String::new(),
        note: String::new(),
        adapter: "local".into(),
        use_basis: "design-reference".into(),
        fetched_at: crate::inspiration::now_iso8601(),
        ..Default::default()
    })
}
pub fn copy_all(from: &Path, to: &Path, photos: &[Reference]) -> Result<(), String> {
    for photo in photos {
        store(to, &photo.file, &read(from, photo)?)?;
    }
    Ok(())
}
#[cfg(test)]
pub fn thumbnail(root: &Path, photo: &Reference) -> Result<rune::Pixels, String> {
    let im = decode(&read(root, photo)?)?;
    let im = if im.width() > 1080 || im.height() > 800 {
        im.thumbnail(1080, 800)
    } else {
        im
    }
    .into_rgba8();
    Ok(rune::Pixels::from_rgba(
        im.width(),
        im.height(),
        im.into_raw(),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn references_are_portable_and_cannot_traverse() {
        let temp = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let src = temp.join("private source");
        let dest = temp.join("copy");
        fs::create_dir_all(&src).unwrap();
        let path = src.join("study.png");
        image::RgbaImage::from_pixel(32, 24, image::Rgba([255, 205, 60, 255]))
            .save(&path)
            .unwrap();
        let mut photo = pin(&src, &path).unwrap();
        assert_eq!(thumbnail(&src, &photo).unwrap().size(), (32, 24));
        copy_all(&src, &dest, std::slice::from_ref(&photo)).unwrap();
        assert_eq!(read(&dest, &photo).unwrap(), fs::read(&path).unwrap());
        fs::write(resolve(&dest, &photo).unwrap(), b"changed").unwrap();
        assert!(thumbnail(&dest, &photo).is_err());
        photo.file = "../study.png".into();
        assert!(resolve(&src, &photo).is_err());
        fs::remove_dir_all(temp).unwrap();
    }
}
