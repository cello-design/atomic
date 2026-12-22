fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=atomic.rc");
        println!("cargo:rerun-if-changed=assets/brand/Atomic.ico");
        embed_resource::compile("atomic.rc", embed_resource::NONE)
            .manifest_required()
            .expect("compile Atomic icon resources");
    }
    // Rune's debug frame pipeline overflows Windows' default 1 MB main-thread stack (the same
    // fix as rune-music and rune-sound). MSVC linker flag; other targets keep their default.
    let msvc = std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc");
    if msvc {
        println!("cargo:rustc-link-arg-bins=/STACK:33554432");
    }
    let build_sha = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "dev".to_owned());
    println!("cargo:rustc-env=ATOMIC_BUILD_SHA={build_sha}");
    watch_git_head();
    println!("cargo:rerun-if-changed=build.rs");
}

/// Reruns the build script whenever the checked-out commit moves. `.git/HEAD` alone only changes on
/// branch switches (it stays `ref: refs/heads/main` across commits), which left a stale
/// `ATOMIC_BUILD_SHA` baked into incremental release builds; also watch the ref HEAD points at and
/// `packed-refs`. Handles worktrees, where `.git` is a `gitdir:` file.
fn watch_git_head() {
    use std::path::PathBuf;
    let dot_git = PathBuf::from(".git");
    let git_dir = if dot_git.is_file() {
        match std::fs::read_to_string(&dot_git) {
            Ok(text) => match text.trim().strip_prefix("gitdir:") {
                Some(dir) => PathBuf::from(dir.trim()),
                None => return,
            },
            Err(_) => return,
        }
    } else if dot_git.is_dir() {
        dot_git
    } else {
        return;
    };
    let head = git_dir.join("HEAD");
    println!("cargo:rerun-if-changed={}", head.display());
    // Shared refs live in the common dir for linked worktrees.
    let common_dir = std::fs::read_to_string(git_dir.join("commondir"))
        .ok()
        .map(|c| git_dir.join(c.trim()))
        .unwrap_or_else(|| git_dir.clone());
    if let Ok(text) = std::fs::read_to_string(&head)
        && let Some(reference) = text.trim().strip_prefix("ref:")
    {
        let reference = reference.trim();
        let ref_path = if git_dir.join(reference).exists() {
            git_dir.join(reference)
        } else {
            common_dir.join(reference)
        };
        println!("cargo:rerun-if-changed={}", ref_path.display());
    }
    let packed = common_dir.join("packed-refs");
    if packed.exists() {
        println!("cargo:rerun-if-changed={}", packed.display());
    }
}
