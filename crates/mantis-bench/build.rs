//! Record the commit the benchmark binary was built from, so a report names the
//! code that actually ran rather than whatever HEAD is when the run ends.
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

fn main() {
    // Declaring any rerun-if-changed turns off Cargo's default "rerun when the
    // package changes", so list the sources too: an edit must refresh `-dirty`.
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for p in ["crates", "migrations", "Cargo.toml", "Cargo.lock"] {
        println!("cargo:rerun-if-changed={}", root.join(p).display());
    }
    if let Some(dir) = git(&["rev-parse", "--git-dir"]) {
        println!("cargo:rerun-if-changed={dir}/HEAD");
        println!("cargo:rerun-if-changed={dir}/index");
        if let Some(head_ref) = git(&["symbolic-ref", "-q", "HEAD"]) {
            println!("cargo:rerun-if-changed={dir}/{head_ref}");
        }
    }
    if let Some(sha) = git(&["rev-parse", "--short", "HEAD"]) {
        let dirty = git(&["status", "--porcelain", "--untracked-files=no"]).is_some_and(|s| !s.is_empty());
        println!("cargo:rustc-env=MANTIS_BUILD_COMMIT={sha}{}", if dirty { "-dirty" } else { "" });
    }
}
