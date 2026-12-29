// The version the title screen shows. Included by the build scripts of the PS1
// game and of the PC port, so both say the same thing.
//
// A release says `V1.4.0`. Any other build says the commit it was made from,
// `DEV 51C76DA` (capitals: the font's small c looks like an o), with a `+` when the tree had changes that were not committed.

/// Tell cargo what `VOXIDE_VERSION` is. `repo` is the repository root,
/// `version` the crate's.
fn emit_version(repo: &std::path::Path, version: &str) {
    let git = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("git").arg("-C").arg(repo).args(args).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    println!("cargo:rerun-if-env-changed=VOXIDE_RELEASE");
    // What the `+` looks at, and git's own record of every commit and checkout.
    let watched = ["game", "pc", "assets", "pgo", "Makefile", "components.lock.json"];
    for path in ["game/src", "game/version.rs", "pc/src", "pc/host", "assets", "pgo", "Makefile", "components.lock.json"] {
        if repo.join(path).exists() {
            println!("cargo:rerun-if-changed={}", repo.join(path).display());
        }
    }
    for name in ["logs/HEAD", "HEAD"] {
        if let Some(path) = git(&["rev-parse", "--git-path", name]) {
            let path = repo.join(path);
            if path.exists() {
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
    }

    let release = format!("V{version}");
    let asked = std::env::var_os("VOXIDE_RELEASE").is_some_and(|v| !v.is_empty() && v != "0");
    let shown = match git(&["rev-parse", "HEAD"]) {
        Some(commit) if !asked && commit.len() >= 7 => {
            let mut status = vec!["status", "--porcelain", "--untracked-files=no", "--"];
            status.extend(watched.iter().filter(|p| repo.join(p).exists()));
            let changed = git(&status).is_some_and(|s| !s.is_empty());
            let tagged = git(&["tag", "--points-at", "HEAD"])
                .is_some_and(|t| t.lines().any(|t| t == format!("v{version}")));
            if tagged && !changed {
                release
            } else {
                format!("DEV {}{}", commit[..7].to_uppercase(), if changed { "+" } else { "" })
            }
        }
        // A release, or a source archive without git.
        _ => release,
    };
    println!("cargo:rustc-env=VOXIDE_VERSION={shown}");
}
