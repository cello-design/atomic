//! Saved versions under `<project>/.atomic-history/`: their names and the page each belongs to.
//!
//! A version is `<micros>-<pid>-<kind>@<page>.json`. Versions from Atomic 0.1.1 and earlier have
//! no `@<page>`, and the app kept those of extra pages in `pages/.atomic-history/`.
use crate::scene::Scene;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

fn root_of(file: &Path) -> PathBuf {
    crate::pages::project_root_for(file).unwrap_or_default()
}

/// The project's one history folder, whichever page `file` is.
pub(crate) fn dir(file: &Path) -> PathBuf {
    root_of(file).join(".atomic-history")
}

/// Where 0.1.1 kept versions of this page, when that was somewhere else.
fn old_dir(file: &Path) -> Option<PathBuf> {
    (root_of(file) != file.parent()?).then(|| file.with_file_name(".atomic-history"))
}

/// The page part of a version name: `main`, or the page's file name.
fn page_tag(file: &Path) -> String {
    if old_dir(file).is_none() {
        return "main".into();
    }
    let stem = file.file_stem().unwrap_or_default().to_string_lossy();
    let plain = stem.len() <= 64 && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if plain && stem != "main" {
        stem.into_owned()
    } else {
        // Hand-named files: `=` can't appear in a plain tag, so the two never collide.
        use sha2::{Digest, Sha256};
        format!("={}", &format!("{:x}", Sha256::digest(stem.as_bytes()))[..16])
    }
}

/// A fresh version path for the page at `file`.
pub(crate) fn new_path(file: &Path, kind: &str) -> PathBuf {
    dir(file).join(format!("{}-{kind}@{}.json", crate::encoding::history_key(), page_tag(file)))
}

fn stem(version: &Path) -> &str {
    version.file_stem().and_then(|s| s.to_str()).unwrap_or_default()
}

fn label(version: &Path) -> Option<&str> {
    stem(version).rsplit_once('@').map(|(_, page)| page)
}

/// What made the version: `saved`, `export`, `mcp-edit`…
pub(crate) fn kind(version: &Path) -> Option<&str> {
    let name = stem(version);
    let name = name.rsplit_once('@').map_or(name, |(name, _)| name);
    name.splitn(3, '-').nth(2)
}

fn json_files(dir: &Path) -> impl Iterator<Item = PathBuf> {
    fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "json"))
}

/// The page id the journal noted for each agent version, for those whose name doesn't say.
fn journal_pages(root: &Path) -> HashMap<String, String> {
    crate::journal::read_recent_steps(root, usize::MAX)
        .into_iter()
        .filter(|step| !step.checkpoint.is_empty() && !step.page.is_empty())
        .map(|step| (step.checkpoint, step.page))
        .collect()
}

fn page_id(root: &Path, file: &Path) -> String {
    crate::pages::load_manifest(root)
        .find_by_file(root, file)
        .map_or_else(|| page_tag(file), |meta| meta.id.clone())
}

fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or_default()
}

/// Versions of the page at `file`, newest first. Older ones with no page on record are listed
/// for the main page.
pub(crate) fn list(file: &Path) -> Vec<PathBuf> {
    let root = root_of(file);
    let (tag, id, old) = (page_tag(file), page_id(&root, file), old_dir(file));
    let mut noted = None;
    let mut out: Vec<PathBuf> = json_files(&dir(file))
        .filter(|path| match label(path) {
            Some(page) => page == tag,
            None => match noted.get_or_insert_with(|| journal_pages(&root)).get(file_name(path)) {
                Some(page) => *page == id,
                None => old.is_none(),
            },
        })
        .collect();
    if let Some(old) = old {
        out.extend(json_files(&old));
    }
    out.sort_unstable_by(|a, b| b.file_name().cmp(&a.file_name()));
    out
}

/// The version called `name`, wherever this page's versions are kept.
pub(crate) fn find(file: &Path, name: &str) -> Option<PathBuf> {
    [Some(dir(file)), old_dir(file)]
        .into_iter()
        .flatten()
        .map(|dir| dir.join(name))
        .find(|path| path.is_file())
}

/// Refuses a version of another page. When neither its name nor the journal says which page it
/// is, its layers do: a version belongs to the page it shares the most of them with.
pub(crate) fn check_page(file: &Path, version: &Path, scene: &Scene) -> Result<(), String> {
    let root = root_of(file);
    let pages = crate::pages::load_manifest(&root).pages;
    let refuse = |name: Option<&str>| {
        Err(match name {
            Some(name) => format!("This version belongs to the page '{name}'. Open that page to restore it."),
            None => "This version belongs to another page. Open that page to restore it.".to_string(),
        })
    };
    if let Some(tag) = label(version) {
        if tag == page_tag(file) {
            return Ok(());
        }
        let owner = pages.iter().find(|p| page_tag(&root.join(&p.file)) == tag);
        return refuse(owner.map(|p| p.name.as_str()));
    }
    if version.parent() == Some(dir(file).as_path())
        && let Some(noted) = journal_pages(&root).remove(file_name(version))
    {
        if noted == page_id(&root, file) {
            return Ok(());
        }
        let owner = pages.iter().find(|p| p.id == noted);
        return refuse(owner.map(|p| p.name.as_str()));
    }
    let layers: HashSet<&str> = scene.nodes.values().filter_map(|n| n.uid.as_deref()).collect();
    let shared = |path: &Path| -> usize {
        fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Scene>(&bytes).ok())
            .map_or(0, |page| {
                page.nodes.values().filter(|n| n.uid.as_deref().is_some_and(|uid| layers.contains(uid))).count()
            })
    };
    let here = shared(file);
    for page in &pages {
        let path = root.join(&page.file);
        if path != file && shared(&path) > here {
            return refuse(Some(&page.name));
        }
    }
    // The main page's own old versions are the ones without a label in this folder.
    if here == 0 && old_dir(file).is_some() && version.parent() == Some(dir(file).as_path()) {
        return Err("This version has no page on record. Restore it from the main page.".into());
    }
    Ok(())
}

/// Newest versions kept for each page. Older ones thin out to one a day.
const KEEP_NEWEST: usize = 200;
const DAY_MICROS: u64 = 86_400_000_000;

/// Versions Atomic makes along the way. Everything else, such as conflict copies, unsaved work
/// and the copy made before a restore or sync, is somebody's way back and stays for good.
fn routine(kind: &str) -> bool {
    matches!(
        kind,
        "saved" | "export" | "before-agent" | "before-command" | "before-references" | "before-guide"
            | "cli-isometric"
    ) || kind.starts_with("mcp-")
}

/// When Atomic wrote this version of the page `tag`; `None` for any other name.
fn made_at(name: &str, tag: &str) -> Option<u64> {
    let (name, page) = name.strip_suffix(".json")?.rsplit_once('@')?;
    let mut parts = name.splitn(3, '-');
    let (at, pid, kind) = (parts.next()?, parts.next()?, parts.next()?);
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let plain = !kind.is_empty() && kind.bytes().all(|b| b.is_ascii_lowercase() || b == b'-');
    // Microseconds since 1970 have had 16 digits since 2001 and will until 2286.
    (page == tag && at.len() == 16 && digits(at) && digits(pid) && plain).then(|| at.parse().ok())?
}

/// Removes routine versions of this page past the limit and returns them. Versions without a page
/// in their name are never touched, since they could belong to any page. Call it with the save
/// lock held.
pub(crate) fn prune(file: &Path) -> Vec<PathBuf> {
    let tag = page_tag(file);
    let mut versions: Vec<(u64, PathBuf)> = fs::read_dir(dir(file))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|entry| Some((made_at(entry.file_name().to_str()?, &tag)?, entry.path())))
        .collect();
    if versions.len() <= KEEP_NEWEST {
        return Vec::new();
    }
    versions.sort_unstable_by(|a, b| b.cmp(a));
    let mut day = None;
    let mut gone = Vec::new();
    for (i, (at, path)) in versions.into_iter().enumerate() {
        let newest_of_day = day.replace(at / DAY_MICROS) != Some(at / DAY_MICROS);
        if i >= KEEP_NEWEST && !newest_of_day && kind(&path).is_some_and(routine) && fs::remove_file(&path).is_ok() {
            gone.push(path);
        }
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_routine_versions_thin_out_and_nothing_else_goes() {
        let root = std::env::temp_dir().join(format!("atomic-history-limit-{}", uuid::Uuid::new_v4()));
        let file = root.join("atomic.json");
        let history = dir(&file);
        fs::create_dir_all(history.join("deleted-pages")).unwrap();
        let put = |name: String| {
            fs::write(history.join(&name), b"{}").unwrap();
            name
        };
        const HOUR: u64 = 3_600_000_000;
        let start = 1_760_000_000_000_000 / DAY_MICROS * DAY_MICROS;
        // 20 days with one save an hour: 480 versions, the newest 200 reach back 8 days and 8 hours.
        let saves: Vec<String> =
            (0..480).map(|h| put(format!("{}-7-{}@main.json", start + h * HOUR, ["saved", "mcp-edit"][h as usize % 2]))).collect();
        let others: Vec<String> = [
            "7-conflicting-copy@main", "7-unsaved@main", "7-before-restore@main", "7-before-sync@main",
            "7-before-branch-accept@main", "7-human-gui@main", "7-saved@deck", "7-saved", "7-Saved@main", "x-saved@main",
        ]
        .iter()
        .map(|rest| put(format!("{}-{rest}.json", start + HOUR + 1)))
        .chain(["notes.json", "12-7-saved@main.json", "save.lock", "deleted-pages/1-7-deck.json"].map(|n| put(n.into())))
        .chain([put(format!("{}-7-saved@main.json.bak", start + HOUR + 1))])
        .collect();

        let gone = prune(&file);
        let left = |names: &[String]| names.iter().filter(|n| history.join(n).exists()).count();
        assert_eq!(left(&others), others.len(), "only routine versions of this page may go");
        assert_eq!(left(&saves[280..]), 200);
        // Day 12 is partly inside the newest 200, so days 1 to 11 keep their last version.
        let days: Vec<&String> = saves[..280].iter().filter(|n| history.join(n).exists()).collect();
        assert_eq!(days, (0..11).map(|d| &saves[d * 24 + 23]).collect::<Vec<_>>());
        assert_eq!(gone.len(), 480 - 200 - 11);
        assert!(prune(&file).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn names_carry_the_page_and_the_kind() {
        let root = Path::new("project");
        let main = new_path(&root.join("atomic.json"), "before-restore");
        let deck = new_path(&root.join("pages/deck.json"), "saved");
        assert_eq!(main.parent(), Some(root.join(".atomic-history").as_path()));
        assert_eq!(main.parent(), deck.parent());
        assert_eq!((kind(&main), label(&main)), (Some("before-restore"), Some("main")));
        assert_eq!((kind(&deck), label(&deck)), (Some("saved"), Some("deck")));
        assert_eq!(kind(Path::new("1700000000-42-mcp-edit.json")), Some("mcp-edit"));
        // A page file somebody named `main`, or with a name that needs care, is not the main page.
        for odd in ["main", "a@b", "Über uns"] {
            let path = new_path(&root.join(format!("pages/{odd}.json")), "saved");
            assert!(label(&path).unwrap().starts_with('='), "{}", path.display());
            assert_eq!(kind(&path), Some("saved"));
        }
    }
}
