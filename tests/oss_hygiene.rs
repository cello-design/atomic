use std::{fs, path::Path};

fn walk_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for entry in rd.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if matches!(name, ".git" | "target" | "deps" | "out" | "work") {
            continue;
        }
        if path.is_dir() {
            walk_files(&path, out);
        } else if matches!(
            path.extension().and_then(|e| e.to_str()),
            Some("rs" | "md" | "toml" | "wgsl" | "yml" | "yaml")
        ) {
            out.push(path);
        }
    }
}

fn find_internal_ticket_tokens(text: &str) -> Vec<String> {
    const PREFIXES: &[&str] = &["CNT-", "OPS-", "GHO-", "TAB-", "KIT-", "CDEV-", "evt-"];
    let bytes = text.as_bytes();
    let mut hits = Vec::new();
    for prefix in PREFIXES {
        let mut start = 0;
        while let Some(rel) = text[start..].find(prefix) {
            let idx = start + rel;
            let prev_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
            let after = idx + prefix.len();
            if prev_ok && after < bytes.len() && bytes[after].is_ascii_digit() {
                let mut end = after;
                while end < bytes.len() && bytes[end].is_ascii_digit() {
                    end += 1;
                }
                let tok = text[idx..end].to_owned();
                if !hits.contains(&tok) {
                    hits.push(tok);
                }
            }
            start = after;
        }
    }
    hits
}

#[test]
fn oss_hygiene_no_personal_paths_or_internal_tickets() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    walk_files(root, &mut files);

    let forbidden_tokens = ["rondo", "cello_r", "kitsune", "/Users/cello/"];
    let mut violations = Vec::new();

    for path in files {
        if path.ends_with("oss_hygiene.rs") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let lower = text.to_ascii_lowercase();
        for tok in forbidden_tokens {
            let hit = if tok.chars().all(|c| !c.is_ascii_uppercase()) {
                lower.contains(tok)
            } else {
                text.contains(tok)
            };
            if hit {
                violations.push(format!("{} contains `{tok}`", path.display()));
            }
        }

        let rel_unix = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        if rel_unix.starts_with("src/") {
            for ticket in find_internal_ticket_tokens(&text) {
                violations.push(format!(
                    "{} contains internal ticket `{ticket}`",
                    path.display()
                ));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "OSS hygiene check failed:\n{}",
        violations.join("\n")
    );
}
