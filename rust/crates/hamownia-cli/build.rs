//! Tells the program which sources it was built from.

use std::env;
use std::path::Path;
use std::process::Command;

fn main() {
    let profile = env::var("PROFILE").unwrap_or_else(|_| "unknown".to_owned());
    println!("cargo::rustc-env=HAMOWNIA_PROFILE={profile}");

    // Only the Rust sources decide what the program contains.
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    for source in ["crates", "Cargo.toml", "Cargo.lock"] {
        println!(
            "cargo::rerun-if-changed={}",
            workspace.join(source).display()
        );
    }
    // A build from a source archive has no Git data and leaves both values unknown.
    let Some(commit) = git(&workspace, &["rev-parse", "HEAD"]) else {
        return;
    };
    println!("cargo::rustc-env=HAMOWNIA_COMMIT={commit}");
    for moved in ["HEAD", "logs/HEAD"] {
        if let Some(path) = git(&workspace, &["rev-parse", "--git-path", moved]) {
            println!("cargo::rerun-if-changed={}", workspace.join(path).display());
        }
    }
    let status = ["--no-optional-locks", "status", "--porcelain", "--", "."];
    if let Some(changes) = git(&workspace, &status) {
        println!("cargo::rustc-env=HAMOWNIA_DIRTY={}", !changes.is_empty());
    }
}

fn git(directory: &Path, arguments: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(directory)
        .output()
        .ok()?;
    let text = String::from_utf8(output.stdout).ok()?;
    output.status.success().then(|| text.trim().to_owned())
}
