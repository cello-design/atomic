//! Bundled toggleable and user-editable Markdown skills stored in Atomic's config folder.
//!
//! Layout inside the config directory (alongside `theme.json`):
//! - `skills/*.md`: 5 bundled default skills materialized on first access without ever overwriting
//!   existing files on disk so user and agent edits are preserved.
//! - `skills.json`: toggle state (`enabled`) and optional user `customDirs`.

use crate::encoding::{ensure_non_symlink_dir, is_unc_or_device_path, read_file_bounded, reject_symlink_chain};
use crate::pack::atomic_write;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Hard read cap per skill Markdown file and `skills.json` (64 KiB).
pub(crate) const MAX_SKILL_BYTES: u64 = 64 * 1024;
const MAX_CUSTOM_DIRS: usize = 16;
const MAX_CUSTOM_FILES_PER_DIR: usize = 64;
const SKILLS_SUBDIR: &str = "skills";
const SKILLS_CONFIG_FILE: &str = "skills.json";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SkillSource {
    Bundled,
    Custom,
}

impl SkillSource {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Bundled => "bundled",
            Self::Custom => "custom",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SkillEntry {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub source: SkillSource,
    pub enabled: bool,
    pub path: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SkillsConfig {
    pub enabled: BTreeMap<String, bool>,
    pub custom_dirs: Vec<String>,
}

pub(crate) struct BundledSkill {
    pub id: &'static str,
    pub title: &'static str,
    pub summary: &'static str,
    pub content: &'static str,
}

pub(crate) const BUNDLED_SKILLS: &[BundledSkill] = &[
    BundledSkill {
        id: "onboard-design-system",
        title: "Onboard Design System",
        summary: "Project-type greenfield interview and existing-frontend intake via scan_frontend.",
        content: r#"# Onboard Design System

Use this skill before drawing full screens so the visual system matches the actual product.

## Path A: Greenfield Interview (2 to 3 Questions)
Ask concise, project-tailored questions before picking tokens:
1. What is the primary job of the interface and who reads it first?
2. Where should it sit on density, surface warmth, contrast, typographic voice, and motion energy?
3. Are there existing brand colors, fonts, or clichés you want to forbid in `style.json`?

Convert the answers into polarity axes, update the customizable banlist in `style.json`, and build 2 to 3 genuinely divergent `vessel-style-tile` candidates. Verify divergence with `atomic_lint({ checkDivergence: true })`.

Avoid converging on a single fallback palette or typeface: pick genuinely diverse accent hues suited to the domain (do not default every project to vermilion orange).
Vary display, body, and monospace families across sibling concepts rather than reusing the same neo-grotesk everywhere.

## Path B: Existing Frontend Intake
When a repository already exists, run:
```json
{ "action": "scan_frontend", "path": "/path/to/repo" }
```
via `atomic_inspect` to detect framework stacks, CSS custom properties, hex palette values, and local font files. Register the discovered tokens in `style.json` with `set_token` and local fonts with `register_font` before composing new screens.
"#,
    },
    BundledSkill {
        id: "anti-slop-defaults",
        title: "Anti-Slop Defaults",
        summary: "Customizable anti-pattern guardrails for fonts, copy, hierarchy, and card variety.",
        content: r#"# Anti-Slop Defaults

## Show the result
- Start with the task and the visible result. Try removing four out of five words of explanatory copy. This is an editing exercise, never a quota.
- Replace a description of a feature with a working control, a real example, or a before and after view. Label simulated data. Never invent a measurement.
- Remove prompt fragments, implementation notes, decorative section numbers, repeated labels and instructions that restate a visible action. Keep names, units, errors, consequences, recovery steps, accessibility labels and necessary context.
- Example: replace “Click the button below to export your project” with an “Export project” button. Show progress, the saved filename and a retry action on failure.
- Run atomic_lint, inspect each copy_review warning in context, then render and check the result at its actual reading size. Never silently rewrite pinned copy.

## Guardrails to Check
- **Typography**: Avoid falling back to default system or overused placeholder fonts unless the brand explicitly asks for them. Start with one type family and three sizes. Use weight, serif faces or extra families where they clarify the hierarchy or serve the brand.
- **Copy**: Cut empty marketing clichés, filler subtitles, and repetitive uppercase eyebrow badges stacked above every heading.
- **Hierarchy**: Keep clear scale contrast between display headings, section titles, and body copy. Avoid flat near-equal font sizes.
- **Card Variety**: Do not stamp identical rectangular cards across every section. Vary rhythm, alignment, and information density to fit the content.

Edit `guardrails.anti_slop_banlist` in `style.json` whenever a project intentionally wants a different rule set.
"#,
    },
    BundledSkill {
        id: "modern-layout-craft",
        title: "Modern Layout Craft",
        summary: "Contemporary spacing, optical centering, whitespace, contrast, and layout variety.",
        content: r#"# Modern Layout Craft

Align related controls to the same edges. Use one icon family. Prefer neutral surfaces and reserve accent colors for actions and state. Name tokens by function. Omit decorative arrows and middle dots when spacing works. Keep meaningful navigation, notation and shortcuts.

## State review
Render realistic default, hover, focus, pressed, selected, disabled, empty, loading, success and error states where applicable. Check narrow widths, long names, keyboard use and reduced motion. Reserve space for changing labels, loaded media and status messages. Compare matching controls across renders for layout shifts. Record any state you could not verify.

## Core Principles
- **Spacing Scale**: Use a consistent rhythm (for example 4 / 8 / 12 / 16 / 24 / 32 / 48 px) so related elements group tightly and distinct sections breathe.
- **Optical Centering**: Align icons, badges, and buttons optically rather than blindly trusting bounding boxes.
- **Whitespace**: Treat empty space as an active structural element. Give primary headlines and controls room to land without crowding edges.
- **Contrast**: Keep body text at 4.5:1 or higher against its surface and large headings or UI controls at 3.0:1 or higher.
- **Break Dated Templates**: Avoid defaulting to centered hero + three identical icon cards + generic footer when the product needs a stronger editorial or tool-first layout.
"#,
    },
    BundledSkill {
        id: "motion-and-shaders",
        title: "Motion & Shaders",
        summary: "Purposeful GPU shaders and spring motion versus calm flat reading surfaces.",
        content: r#"# Motion & Shaders

Use motion and GPU surface treatments with restraint so they reinforce hierarchy instead of competing with reading.

## When to Use Shaders and Motion
- **Ambient Surface Depth**: Subtle grain gradients, paper texture, or soft chromatic glass work well on hero frames, media cards, and brand moments.
- **Spring Feedback**: Use crisp spring curves for state changes, focus transitions, and interactive reveals.
- **Calm Reading Surfaces**: Keep dense tables, documentation, inspectors, and long-form reading flat, quiet, and distraction-free.
- **Accessibility**: Respect reduced-motion preferences and ensure every shader surface preserves legible text contrast.
"#,
    },
    BundledSkill {
        id: "code-handoff",
        title: "Code Handoff",
        summary: "Clean semantic token handoff across HTML/CSS, React/Tailwind, SwiftUI, Svelte, and Three.js.",
        content: r#"# Code Handoff

Export designs cleanly using semantic tokens instead of raw hardcoded magic values.

## Handoff Checklist
- **Semantic Tokens**: Map fills, inks, surfaces, borders, radii, and type scales through `style.json` tokens (`bg`, `surface`, `ink`, `accent`, `dim`).
- **Fonts**: Keep bundled font files in `<project>/fonts/` with clear provenance and matching family names.
- **Target Stacks**: Support clean handoff across HTML/CSS custom properties, React/Tailwind utility classes, SwiftUI styles, Svelte components, and Three.js scene parameters.
- **Verification**: Run `atomic_lint` before handoff so spacing, clipping, overflow, and WCAG contrast issues are resolved before code generation.
"#,
    },
];

/// Validates a skill ID: non-empty, `<= 64` bytes, lowercase ASCII `[a-z0-9_-]`.
pub(crate) fn validate_skill_id(id: &str) -> Result<(), String> {
    if id.is_empty() || id.len() > 64 {
        return Err("Skill ID must be 1 to 64 characters".into());
    }
    if !id
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
    {
        return Err(format!(
            "Invalid skill ID '{id}': only [a-z0-9_-] characters are allowed"
        ));
    }
    Ok(())
}

fn validate_config_dir(dir: &Path) -> Result<(), String> {
    if dir.as_os_str().is_empty() || dir.as_os_str().as_encoded_bytes().contains(&0) {
        return Err("Config directory path is empty or contains NUL bytes".into());
    }
    if is_unc_or_device_path(dir) {
        return Err(format!(
            "Refusing UNC or device path for skills config directory: {}",
            dir.display()
        ));
    }
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "Refusing symlinked skills config directory: {}",
                dir.display()
            ));
        }
        if !meta.is_dir() {
            return Err(format!(
                "Skills config path is not a directory: {}",
                dir.display()
            ));
        }
    }
    Ok(())
}

/// Resolves Atomic's config directory, honoring `ATOMIC_CONFIG_DIR` when set.
pub(crate) fn config_dir() -> Result<PathBuf, String> {
    if let Some(raw) = std::env::var_os("ATOMIC_CONFIG_DIR")
        && !raw.is_empty()
    {
        let dir = PathBuf::from(raw);
        validate_config_dir(&dir)?;
        return Ok(dir);
    }
    if cfg!(test) {
        let dir = std::env::temp_dir().join(format!("atomic-test-config-{}", std::process::id()));
        validate_config_dir(&dir)?;
        return Ok(dir);
    }
    let dir = crate::recent::app_data_dir()?;
    validate_config_dir(&dir)?;
    Ok(dir)
}

/// Returns the local `skills/` directory inside Atomic's config folder.
pub(crate) fn skills_dir() -> Result<PathBuf, String> {
    skills_dir_in(&config_dir()?)
}

pub(crate) fn skills_dir_in(cfg_dir: &Path) -> Result<PathBuf, String> {
    validate_config_dir(cfg_dir)?;
    Ok(cfg_dir.join(SKILLS_SUBDIR))
}

fn config_file_in(cfg_dir: &Path) -> PathBuf {
    cfg_dir.join(SKILLS_CONFIG_FILE)
}

/// Ensures `skills/` exists and materializes any missing bundled default Markdown files.
/// Never overwrites an existing file on disk so user and agent edits are preserved.
pub(crate) fn ensure_materialized_in(cfg_dir: &Path) -> Result<PathBuf, String> {
    validate_config_dir(cfg_dir)?;
    fs::create_dir_all(cfg_dir)
        .map_err(|e| format!("Could not create config directory {}: {e}", cfg_dir.display()))?;
    let dir = ensure_non_symlink_dir(cfg_dir, Path::new(SKILLS_SUBDIR))?;

    for bundled in BUNDLED_SKILLS {
        let path = dir.join(format!("{}.md", bundled.id));
        reject_symlink_chain(&dir, &path)?;
        match fs::symlink_metadata(&path) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!("Refusing symlinked skill file: {}", path.display()));
                }
                // Existing file on disk: preserve user/agent edits.
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                atomic_write(&path, bundled.content.as_bytes()).map_err(|e| {
                    format!("Could not materialize skill {}: {e}", path.display())
                })?;
            }
            Err(err) => {
                return Err(format!("Could not inspect skill {}: {err}", path.display()));
            }
        }
    }
    Ok(dir)
}

fn default_skills_config() -> SkillsConfig {
    let mut enabled = BTreeMap::new();
    for b in BUNDLED_SKILLS {
        enabled.insert(b.id.to_owned(), true);
    }
    SkillsConfig {
        enabled,
        custom_dirs: Vec::new(),
    }
}

pub(crate) fn load_config_in(cfg_dir: &Path) -> Result<SkillsConfig, String> {
    validate_config_dir(cfg_dir)?;
    let path = config_file_in(cfg_dir);
    reject_symlink_chain(cfg_dir, &path)?;
    let mut cfg = match fs::symlink_metadata(&path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_file() {
                return Err(format!(
                    "Skills config must be a regular non-symlink file: {}",
                    path.display()
                ));
            }
            let bytes = read_file_bounded(&path, MAX_SKILL_BYTES)?;
            serde_json::from_slice::<SkillsConfig>(&bytes)
                .map_err(|e| format!("Invalid JSON in {}: {e}", path.display()))?
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => default_skills_config(),
        Err(err) => return Err(format!("Cannot inspect {}: {err}", path.display())),
    };
    for b in BUNDLED_SKILLS {
        cfg.enabled.entry(b.id.to_owned()).or_insert(true);
    }
    Ok(cfg)
}

pub(crate) fn save_config_in(cfg_dir: &Path, cfg: &SkillsConfig) -> Result<(), String> {
    validate_config_dir(cfg_dir)?;
    fs::create_dir_all(cfg_dir)
        .map_err(|e| format!("Could not create config directory {}: {e}", cfg_dir.display()))?;
    let path = config_file_in(cfg_dir);
    reject_symlink_chain(cfg_dir, &path)?;
    if let Ok(meta) = fs::symlink_metadata(&path)
        && (meta.file_type().is_symlink() || !meta.is_file())
    {
        return Err(format!(
            "Refusing to overwrite non-regular or symlinked file: {}",
            path.display()
        ));
    }
    let mut bytes = serde_json::to_vec_pretty(cfg)
        .map_err(|e| format!("Could not serialize skills config: {e}"))?;
    bytes.push(b'\n');
    if bytes.len() as u64 > MAX_SKILL_BYTES {
        return Err("Serialized skills.json exceeds 64 KiB limit".into());
    }
    atomic_write(&path, &bytes)
        .map_err(|e| format!("Could not write {}: {e}", path.display()))
}

fn parse_markdown_meta(id: &str, text: &str, fallback_title: Option<&str>, fallback_summary: Option<&str>) -> (String, String) {
    let mut title: Option<String> = None;
    let mut summary: Option<String> = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if title.is_none()
            && let Some(h) = trimmed.strip_prefix("# ")
        {
            let clean = h.trim();
            if !clean.is_empty() {
                title = Some(clean.chars().take(80).collect());
                continue;
            }
        }
        if !trimmed.starts_with('#') && !trimmed.starts_with("```") && summary.is_none() {
            summary = Some(trimmed.chars().take(140).collect());
            if title.is_some() {
                break;
            }
        }
    }
    let resolved_title = title
        .or_else(|| fallback_title.map(str::to_owned))
        .unwrap_or_else(|| humanize_id(id));
    let resolved_summary = summary
        .or_else(|| fallback_summary.map(str::to_owned))
        .unwrap_or_else(|| "Custom Markdown skill.".into());
    (resolved_title, resolved_summary)
}

fn humanize_id(id: &str) -> String {
    id.split(['-', '_'])
        .filter(|s| !s.is_empty())
        .map(|part| {
            let mut chars = part.chars();
            match chars.next() {
                Some(first) => {
                    let mut s = first.to_uppercase().to_string();
                    s.push_str(chars.as_str());
                    s
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn scan_markdown_dir(
    dir: &Path,
    source: SkillSource,
    cfg: &SkillsConfig,
    existing_ids: &mut std::collections::HashSet<String>,
    out: &mut Vec<SkillEntry>,
) -> Result<(), String> {
    if is_unc_or_device_path(dir) {
        return Err(format!("Refusing UNC or device path: {}", dir.display()));
    }
    let meta = match fs::symlink_metadata(dir) {
        Ok(m) => m,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(format!("Cannot inspect {}: {err}", dir.display())),
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err(format!(
            "Skills directory must be a regular non-symlink directory: {}",
            dir.display()
        ));
    }
    let canon_dir = fs::canonicalize(dir)
        .map_err(|e| format!("Cannot canonicalize {}: {e}", dir.display()))?;
    let rd = fs::read_dir(dir)
        .map_err(|e| format!("Cannot read skills directory {}: {e}", dir.display()))?;

    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in rd.flatten() {
        if files.len() >= MAX_CUSTOM_FILES_PER_DIR {
            break;
        }
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("md")) != Some(true) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let id = stem.to_ascii_lowercase();
        if validate_skill_id(&id).is_err() || existing_ids.contains(&id) {
            continue;
        }
        if reject_symlink_chain(dir, &path).is_err() {
            continue;
        }
        let Ok(fmeta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if fmeta.file_type().is_symlink() || !fmeta.is_file() || fmeta.len() > MAX_SKILL_BYTES {
            continue;
        }
        let Ok(canon_file) = fs::canonicalize(&path) else {
            continue;
        };
        if !canon_file.starts_with(&canon_dir) {
            continue;
        }
        files.push((id, path));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));

    for (id, path) in files {
        if existing_ids.contains(&id) {
            continue;
        }
        let Ok(bytes) = read_file_bounded(&path, MAX_SKILL_BYTES) else {
            continue;
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue;
        };
        let (title, summary) = parse_markdown_meta(&id, &text, None, None);
        let enabled = *cfg.enabled.get(&id).unwrap_or(&true);
        existing_ids.insert(id.clone());
        out.push(SkillEntry {
            id,
            title,
            summary,
            source,
            enabled,
            path,
        });
    }
    Ok(())
}

/// Lists all bundled and custom skills (materializing bundled defaults if missing).
pub(crate) fn list_skills() -> Result<Vec<SkillEntry>, String> {
    list_skills_in(&config_dir()?)
}

pub(crate) fn list_skills_in(cfg_dir: &Path) -> Result<Vec<SkillEntry>, String> {
    let local_dir = ensure_materialized_in(cfg_dir)?;
    let cfg = load_config_in(cfg_dir)?;
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for bundled in BUNDLED_SKILLS {
        let path = local_dir.join(format!("{}.md", bundled.id));
        let (title, summary) = match read_file_bounded(&path, MAX_SKILL_BYTES)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
        {
            Some(text) => parse_markdown_meta(
                bundled.id,
                &text,
                Some(bundled.title),
                Some(bundled.summary),
            ),
            None => (bundled.title.to_owned(), bundled.summary.to_owned()),
        };
        let enabled = *cfg.enabled.get(bundled.id).unwrap_or(&true);
        seen.insert(bundled.id.to_owned());
        out.push(SkillEntry {
            id: bundled.id.to_owned(),
            title,
            summary,
            source: SkillSource::Bundled,
            enabled,
            path,
        });
    }

    // Any extra user-dropped `.md` files inside `<config_dir>/skills/`.
    let _ = scan_markdown_dir(&local_dir, SkillSource::Custom, &cfg, &mut seen, &mut out);

    // Additional user-configured custom directories.
    for raw_dir in cfg.custom_dirs.iter().take(MAX_CUSTOM_DIRS) {
        let trimmed = raw_dir.trim();
        if trimmed.is_empty() {
            continue;
        }
        let dir = Path::new(trimmed);
        let _ = scan_markdown_dir(dir, SkillSource::Custom, &cfg, &mut seen, &mut out);
    }

    Ok(out)
}

/// Lists only currently enabled skills (bundled + custom).
#[allow(dead_code)]
pub(crate) fn list_enabled_skills() -> Result<Vec<SkillEntry>, String> {
    list_enabled_skills_in(&config_dir()?)
}

pub(crate) fn list_enabled_skills_in(cfg_dir: &Path) -> Result<Vec<SkillEntry>, String> {
    Ok(list_skills_in(cfg_dir)?
        .into_iter()
        .filter(|s| s.enabled)
        .collect())
}

/// Reads the live Markdown file for an enabled skill ID from disk (`<= 64 KiB`).
/// Returns a clear error if the skill is disabled, unknown, or violates security checks.
pub(crate) fn read_skill(id: &str) -> Result<String, String> {
    read_skill_in(&config_dir()?, id)
}

pub(crate) fn read_skill_in(cfg_dir: &Path, id: &str) -> Result<String, String> {
    validate_skill_id(id)?;
    let all = list_skills_in(cfg_dir)?;
    let Some(entry) = all.into_iter().find(|s| s.id == id) else {
        return Err(format!("Unknown skill '{id}'"));
    };
    if !entry.enabled {
        return Err(format!("Skill '{id}' is currently disabled in skills.json"));
    }
    let parent = entry
        .path
        .parent()
        .ok_or_else(|| format!("Invalid skill path for '{id}'"))?;
    reject_symlink_chain(parent, &entry.path)?;
    let bytes = read_file_bounded(&entry.path, MAX_SKILL_BYTES)?;
    // Upgrade only unchanged first-run content in memory. Preserve local edits on disk.
    let old = match id {
        "anti-slop-defaults" => Some(include_str!("anti-slop-defaults.v1.md")),
        "modern-layout-craft" => Some(include_str!("modern-layout-craft.v1.md")),
        _ => None,
    };
    if old.is_some_and(|text| text.as_bytes() == bytes)
        && let Some(skill) = BUNDLED_SKILLS.iter().find(|skill| skill.id == id)
    {
        return Ok(skill.content.to_owned());
    }
    String::from_utf8(bytes).map_err(|_| format!("Skill '{id}' is not valid UTF-8"))
}

/// Enables or disables a skill ID and persists `skills.json`.
pub(crate) fn set_skill_enabled(id: &str, enabled: bool) -> Result<(), String> {
    set_skill_enabled_in(&config_dir()?, id, enabled)
}

pub(crate) fn set_skill_enabled_in(cfg_dir: &Path, id: &str, enabled: bool) -> Result<(), String> {
    validate_skill_id(id)?;
    let _ = ensure_materialized_in(cfg_dir)?;
    let mut cfg = load_config_in(cfg_dir)?;
    cfg.enabled.insert(id.to_owned(), enabled);
    save_config_in(cfg_dir, &cfg)
}

/// Sets or clears the primary user custom skills directory in `skills.json`.
#[allow(dead_code)]
pub(crate) fn set_custom_dir(dir: Option<String>) -> Result<(), String> {
    set_custom_dir_in(&config_dir()?, dir)
}

pub(crate) fn set_custom_dir_in(cfg_dir: &Path, dir: Option<String>) -> Result<(), String> {
    let _ = ensure_materialized_in(cfg_dir)?;
    let mut cfg = load_config_in(cfg_dir)?;
    match dir.map(|d| d.trim().to_owned()).filter(|d| !d.is_empty()) {
        Some(clean) => {
            let p = Path::new(&clean);
            if is_unc_or_device_path(p) {
                return Err(format!("Refusing UNC or device path for custom skills dir: {clean}"));
            }
            let meta = fs::symlink_metadata(p)
                .map_err(|e| format!("Custom skills directory not accessible ({clean}): {e}"))?;
            if meta.file_type().is_symlink() || !meta.is_dir() {
                return Err(format!(
                    "Custom skills directory must be a real non-symlink folder: {clean}"
                ));
            }
            cfg.custom_dirs = vec![clean];
        }
        None => {
            cfg.custom_dirs.clear();
        }
    }
    save_config_in(cfg_dir, &cfg)
}

/// Formats the Markdown index served by `atomic://skills/index`.
pub(crate) fn render_skills_index_in(cfg_dir: &Path) -> Result<String, String> {
    let dir = skills_dir_in(cfg_dir)?;
    let enabled = list_enabled_skills_in(cfg_dir)?;
    let mut out = String::new();
    out.push_str("# Atomic Enabled Skills (`atomic://skills/index`)\n\n");
    out.push_str(&format!(
        "Local skills folder: `{}`\n",
        dir.display()
    ));
    out.push_str("Edit any Markdown file in place or toggle skills in `skills.json` or onboarding.\n\n");
    if enabled.is_empty() {
        out.push_str("_No skills are currently enabled._\n");
    } else {
        for skill in &enabled {
            out.push_str(&format!(
                "- `atomic://skills/{}` ({}) - {}: {}\n",
                skill.id,
                skill.source.as_str(),
                skill.title,
                skill.summary
            ));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_cfg_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "atomic-skills-{tag}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn materializes_all_five_defaults_and_preserves_manual_edits() {
        let cfg = temp_cfg_dir("materialize");
        let skills = list_skills_in(&cfg).expect("list skills");
        assert_eq!(skills.len(), 5);
        for s in &skills {
            assert_eq!(s.source, SkillSource::Bundled);
            assert!(s.enabled);
            assert!(s.path.is_file());
        }

        // Manually edit a bundled skill file on disk.
        let edited_path = skills_dir_in(&cfg).unwrap().join("anti-slop-defaults.md");
        let legacy = include_str!("anti-slop-defaults.v1.md");
        fs::write(&edited_path, legacy).unwrap();
        assert!(read_skill_in(&cfg, "anti-slop-defaults").unwrap().contains("Show the result"));
        assert_eq!(fs::read_to_string(&edited_path).unwrap(), legacy);
        let custom_body = "# Anti-Slop Defaults\n\nCustom project rule: preserve IBM Plex Mono.\n";
        fs::write(&edited_path, custom_body).unwrap();

        // Calling list/ensure again must NEVER overwrite manual edits.
        let again = list_skills_in(&cfg).expect("re-list skills");
        assert_eq!(again.len(), 5);
        let read_back = read_skill_in(&cfg, "anti-slop-defaults").expect("read edited skill");
        assert_eq!(read_back, custom_body);

        let _ = fs::remove_dir_all(&cfg);
    }

    #[test]
    fn persists_toggle_off_and_on() {
        let cfg = temp_cfg_dir("toggle");
        let _ = list_skills_in(&cfg).unwrap();

        set_skill_enabled_in(&cfg, "motion-and-shaders", false).expect("disable skill");
        let enabled = list_enabled_skills_in(&cfg).unwrap();
        assert_eq!(enabled.len(), 4);
        assert!(!enabled.iter().any(|s| s.id == "motion-and-shaders"));
        assert!(read_skill_in(&cfg, "motion-and-shaders").is_err());

        set_skill_enabled_in(&cfg, "motion-and-shaders", true).expect("re-enable skill");
        let enabled = list_enabled_skills_in(&cfg).unwrap();
        assert_eq!(enabled.len(), 5);
        assert!(read_skill_in(&cfg, "motion-and-shaders").is_ok());

        let _ = fs::remove_dir_all(&cfg);
    }

    #[test]
    fn loads_custom_skill_from_user_custom_dir() {
        let cfg = temp_cfg_dir("custom");
        let custom_dir = temp_cfg_dir("custom-user-skills");
        let custom_file = custom_dir.join("brand-grid.md");
        fs::write(
            &custom_file,
            "# Brand Grid\n\nUse a 12-column editorial grid with 24px gutters.\n",
        )
        .unwrap();

        set_custom_dir_in(&cfg, Some(custom_dir.to_string_lossy().into_owned()))
            .expect("set custom dir");
        let all = list_skills_in(&cfg).expect("list with custom dir");
        let found = all
            .iter()
            .find(|s| s.id == "brand-grid")
            .expect("custom skill loaded");
        assert_eq!(found.source, SkillSource::Custom);
        assert!(found.enabled);
        assert_eq!(found.title, "Brand Grid");
        let body = read_skill_in(&cfg, "brand-grid").expect("read custom skill");
        assert!(body.contains("12-column editorial grid"));

        let _ = fs::remove_dir_all(&cfg);
        let _ = fs::remove_dir_all(&custom_dir);
    }

    #[test]
    fn rejects_unc_paths_invalid_ids_and_symlink_escapes() {
        let cfg = temp_cfg_dir("sec");
        assert!(set_custom_dir_in(&cfg, Some(r"\\server\share\skills".into())).is_err());
        assert!(set_custom_dir_in(&cfg, Some("//server/share/skills".into())).is_err());
        assert!(validate_skill_id("../escape").is_err());
        assert!(validate_skill_id("BadCase").is_err());
        assert!(validate_skill_id("").is_err());

        // Symlinked custom file should be skipped/rejected.
        let custom_dir = temp_cfg_dir("sec-custom");
        let outside = temp_cfg_dir("sec-outside");
        let secret = outside.join("secret.md");
        fs::write(&secret, "# Secret\n\nDo not read.\n").unwrap();
        let link = custom_dir.join("escaped.md");
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&secret, &link).is_ok();
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&secret, &link).is_ok();
        if linked {
            set_custom_dir_in(&cfg, Some(custom_dir.to_string_lossy().into_owned())).unwrap();
            let all = list_skills_in(&cfg).unwrap();
            assert!(
                !all.iter().any(|s| s.id == "escaped"),
                "symlinked custom skill must not be loaded"
            );
        }

        let _ = fs::remove_dir_all(&cfg);
        let _ = fs::remove_dir_all(&custom_dir);
        let _ = fs::remove_dir_all(&outside);
    }
}
